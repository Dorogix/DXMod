//! The payload: a zip of `dist-release\DXMod\` appended to `DXMod-Setup.exe` (an overlay after
//! the last PE section), closed by a fixed 64-byte trailer:
//!
//! ```text
//! [exe sections][zip][b"DXSETUP1" | offset u64 LE | length u64 LE | SHA-256 of the zip | b"DXPAYEND"]
//! ```
//!
//! The zip comment is JSON `{"format":1,"product":"DXMod","version":"0.1.0"}`. The exe without
//! the overlay (exactly the bytes up to the end of its last section) is the uninstaller.
//!
//! Reading tells three cases apart, from the PE headers: no overlay at all (the uninstaller, or a
//! setup built without packing) → no payload; an overlay that ends in a valid trailer whose hash
//! matches → the payload; anything else → damaged (a cut download, a changed byte). A future
//! Authenticode signature sits after the overlay and is described by the PE security directory;
//! the trailer is then looked up right before it (and its alignment padding).

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::paths;

/// Size of the trailer.
pub const TRAILER_LEN: u64 = 64;
const MAGIC: &[u8; 8] = b"DXSETUP1";
const MAGIC_END: &[u8; 8] = b"DXPAYEND";
/// Payload format written in the zip comment.
pub const FORMAT: u32 = 1;
/// Name of the uninstaller in the program folder.
pub const UNINSTALLER: &str = "Удалить DXMod.exe";
/// List of installed files in the program folder.
pub const MANIFEST: &str = "uninstall.json";
/// DXMod's own data next to the program (settings, window cache): never part of the payload.
pub const DATA_DIR: &str = "dxmod-data";
/// The program itself.
pub const MAIN_EXE: &str = "DXMod.exe";

/// Why the payload cannot be used. [`PayloadError::message`] is the Russian text for the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PayloadError {
    /// There is data after the exe but no (or a wrong) trailer: the download was cut.
    Truncated,
    /// The trailer is there but the zip's SHA-256 differs.
    HashMismatch,
    /// The bytes are intact but are not a payload of this format.
    BadArchive(String),
    /// The exe could not be read.
    Io(String),
}

impl PayloadError {
    pub fn message(&self) -> String {
        match self {
            PayloadError::Truncated => "Установщик повреждён: файл DXMod-Setup.exe обрезан (скорее всего, не докачался). \
                 Скачайте его заново."
                .into(),
            PayloadError::HashMismatch => "Установщик повреждён: контрольная сумма программы не сошлась. \
                 Скачайте DXMod-Setup.exe заново."
                .into(),
            PayloadError::BadArchive(why) => {
                format!("Установщик повреждён: {why}. Скачайте DXMod-Setup.exe заново.")
            }
            PayloadError::Io(why) => format!("Не удалось прочитать установщик: {why}."),
        }
    }
}

/// One file of the payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadEntry {
    /// Index in the zip.
    pub index: usize,
    /// Relative name with `\` (`usvfs\usvfs_x64.dll`).
    pub rel: String,
    /// Unpacked size.
    pub size: u64,
}

/// A verified payload inside `exe`.
#[derive(Debug, Clone)]
pub struct Payload {
    pub exe: PathBuf,
    pub offset: u64,
    pub len: u64,
    /// Length of the exe without the overlay: the uninstaller is these first bytes.
    pub pe_end: u64,
    pub version: String,
    pub entries: Vec<PayloadEntry>,
}

impl Payload {
    /// Bytes the program files take once unpacked (the uninstaller included).
    pub fn unpacked_bytes(&self) -> u64 {
        self.entries.iter().map(|e| e.size).sum::<u64>() + self.pe_end
    }

    /// Files the setup writes (the uninstaller included).
    pub fn file_count(&self) -> u64 {
        self.entries.len() as u64 + 1
    }

    /// The zip, read from inside the exe.
    pub fn open_archive(&self) -> Result<zip::ZipArchive<BufReader<Slice<File>>>, PayloadError> {
        let f = File::open(&self.exe).map_err(|e| PayloadError::Io(e.to_string()))?;
        let slice = Slice::new(f, self.offset, self.len);
        zip::ZipArchive::new(BufReader::with_capacity(1 << 16, slice))
            .map_err(|e| PayloadError::BadArchive(format!("архив не читается ({e})")))
    }
}

/// Where the PE image ends and where the overlay may end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// End of the last section (or of the headers): the exe proper.
    pub pe_end: u64,
    /// End of the overlay: the file length, or the start of an Authenticode signature.
    pub end: u64,
}

fn u16_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as u64)
}

fn u32_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as u64)
}

/// The layout from the first bytes of a PE file (`head`, at least the headers) and its length.
/// `None` when it is not a PE image.
pub fn parse_layout(head: &[u8], file_len: u64) -> Option<Layout> {
    if head.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(head, 0x3C)? as usize;
    if head.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let coff = pe + 4;
    let sections = u16_at(head, coff + 2)? as usize;
    let opt_size = u16_at(head, coff + 16)? as usize;
    let opt = coff + 20;
    let magic = u16_at(head, opt)?;
    let (dirs_count_at, dirs_at) = match magic {
        0x10b => (opt + 92, opt + 96),
        0x20b => (opt + 108, opt + 112),
        _ => return None,
    };
    let size_of_headers = u32_at(head, opt + 60)?;
    let mut pe_end = size_of_headers;
    let table = opt + opt_size;
    for i in 0..sections {
        let s = table + i * 40;
        let raw_size = u32_at(head, s + 16)?;
        let raw_ptr = u32_at(head, s + 20)?;
        if raw_size > 0 {
            pe_end = pe_end.max(raw_ptr + raw_size);
        }
    }
    // Security directory (index 4): its "address" is a file offset; the signature is the very
    // last thing in a signed file.
    let mut end = file_len;
    if u32_at(head, dirs_count_at)? > 4 {
        let cert_at = u32_at(head, dirs_at + 4 * 8)?;
        let cert_len = u32_at(head, dirs_at + 4 * 8 + 4)?;
        if cert_len > 0 && cert_at >= pe_end && cert_at <= file_len {
            end = cert_at;
        }
    }
    Some(Layout { pe_end, end })
}

/// The layout of the exe at `path` (`None`: not a PE image).
pub fn file_layout(f: &mut File) -> io::Result<Option<Layout>> {
    let len = f.metadata()?.len();
    let mut head = vec![0u8; len.min(64 * 1024) as usize];
    f.seek(SeekFrom::Start(0))?;
    f.read_exact(&mut head)?;
    Ok(parse_layout(&head, len))
}

/// The trailer fields: (offset, length, hash).
fn parse_trailer(t: &[u8; TRAILER_LEN as usize]) -> Option<(u64, u64, [u8; 32])> {
    if &t[..8] != MAGIC || &t[56..] != MAGIC_END {
        return None;
    }
    let offset = u64::from_le_bytes(t[8..16].try_into().ok()?);
    let len = u64::from_le_bytes(t[16..24].try_into().ok()?);
    let hash: [u8; 32] = t[24..56].try_into().ok()?;
    Some((offset, len, hash))
}

fn make_trailer(offset: u64, len: u64, hash: &[u8; 32]) -> [u8; TRAILER_LEN as usize] {
    let mut t = [0u8; TRAILER_LEN as usize];
    t[..8].copy_from_slice(MAGIC);
    t[8..16].copy_from_slice(&offset.to_le_bytes());
    t[16..24].copy_from_slice(&len.to_le_bytes());
    t[24..56].copy_from_slice(hash);
    t[56..].copy_from_slice(MAGIC_END);
    t
}

/// SHA-256 of `len` bytes of `f` from `offset`.
fn hash_range(f: &mut File, offset: u64, len: u64) -> io::Result<[u8; 32]> {
    f.seek(SeekFrom::Start(offset))?;
    let mut left = len;
    let mut buf = vec![0u8; 1 << 20];
    let mut h = Sha256::new();
    while left > 0 {
        let n = (left.min(buf.len() as u64)) as usize;
        f.read_exact(&mut buf[..n])?;
        h.update(&buf[..n]);
        left -= n as u64;
    }
    Ok(h.finalize().into())
}

/// Reads and verifies the payload of `exe`. `Ok(None)`: the exe carries none.
pub fn read_payload(exe: &Path) -> Result<Option<Payload>, PayloadError> {
    let io = |e: io::Error| PayloadError::Io(e.to_string());
    let mut f = File::open(exe).map_err(io)?;
    let file_len = f.metadata().map_err(io)?.len();
    let layout = file_layout(&mut f).map_err(io)?;
    let (pe_end, mut end) = match layout {
        Some(l) => (l.pe_end, l.end),
        // Not a PE image (never the case for the real exe): only a trailer can tell.
        None => (0, file_len),
    };
    // A signature starts 8-byte aligned: up to 7 zero bytes of padding may precede it.
    if layout.is_some_and(|l| l.end < file_len) {
        let pad = (end - pe_end).min(7);
        let mut tail = vec![0u8; pad as usize];
        f.seek(SeekFrom::Start(end - pad)).map_err(io)?;
        f.read_exact(&mut tail).map_err(io)?;
        end -= tail.iter().rev().take_while(|&&b| b == 0).count() as u64;
    }
    if end <= pe_end {
        return Ok(None);
    }
    if end - pe_end < TRAILER_LEN {
        return if layout.is_some() { Err(PayloadError::Truncated) } else { Ok(None) };
    }
    let mut t = [0u8; TRAILER_LEN as usize];
    f.seek(SeekFrom::Start(end - TRAILER_LEN)).map_err(io)?;
    f.read_exact(&mut t).map_err(io)?;
    let Some((offset, len, hash)) = parse_trailer(&t) else {
        return if layout.is_some() { Err(PayloadError::Truncated) } else { Ok(None) };
    };
    if offset < pe_end || offset.checked_add(len).and_then(|x| x.checked_add(TRAILER_LEN)) != Some(end) {
        return Err(PayloadError::Truncated);
    }
    if hash_range(&mut f, offset, len).map_err(io)? != hash {
        return Err(PayloadError::HashMismatch);
    }
    let pe_end = if layout.is_some() { pe_end } else { offset };
    let mut payload = Payload {
        exe: exe.to_path_buf(),
        offset,
        len,
        pe_end,
        version: String::new(),
        entries: Vec::new(),
    };
    let mut zip = payload.open_archive()?;
    let meta: serde_json::Value = serde_json::from_slice(zip.comment())
        .map_err(|_| PayloadError::BadArchive("нет описания версии".into()))?;
    if meta.get("format").and_then(|v| v.as_u64()) != Some(FORMAT as u64) {
        return Err(PayloadError::BadArchive("неизвестный формат данных".into()));
    }
    payload.version = meta
        .get("version")
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| PayloadError::BadArchive("нет версии".into()))?
        .to_string();
    for i in 0..zip.len() {
        let file = zip
            .by_index(i)
            .map_err(|e| PayloadError::BadArchive(format!("запись {i} не читается ({e})")))?;
        if file.is_dir() {
            continue;
        }
        let rel = file
            .enclosed_name()
            .filter(|_| file.is_file())
            .and_then(|p| paths::rel_of_enclosed(&p))
            .filter(|r| !is_reserved_rel(r))
            .ok_or_else(|| PayloadError::BadArchive("в архиве недопустимое имя файла".into()))?;
        payload.entries.push(PayloadEntry { index: i, rel, size: file.size() });
    }
    if !payload.entries.iter().any(|e| paths::fold(&e.rel) == paths::fold(MAIN_EXE)) {
        return Err(PayloadError::BadArchive("в архиве нет DXMod.exe".into()));
    }
    Ok(Some(payload))
}

/// Names the installer writes itself or never touches: not allowed inside the payload.
pub fn is_reserved_rel(rel: &str) -> bool {
    let f = paths::fold(rel);
    paths::is_data_rel(rel) || f == paths::fold(MANIFEST) || f == paths::fold(UNINSTALLER)
}

/// A window `[start, start + len)` of a seekable reader, itself seekable from 0.
pub struct Slice<R> {
    inner: R,
    start: u64,
    len: u64,
    pos: u64,
}

impl<R> Slice<R> {
    pub fn new(inner: R, start: u64, len: u64) -> Slice<R> {
        Slice { inner, start, len, pos: 0 }
    }
}

impl<R: Read + Seek> Read for Slice<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let n = (self.len - self.pos).min(buf.len() as u64) as usize;
        self.inner.seek(SeekFrom::Start(self.start + self.pos))?;
        let got = self.inner.read(&mut buf[..n])?;
        self.pos += got as u64;
        Ok(got)
    }
}

impl<R: Read + Seek> Seek for Slice<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        let target =
            target.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?;
        self.pos = target;
        Ok(target)
    }
}

/// What [`pack`] wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackSummary {
    pub files: usize,
    pub unpacked_bytes: u64,
    pub zip_bytes: u64,
    pub exe_bytes: u64,
    pub out_bytes: u64,
}

/// All files under `dir`, sorted, as (relative name with `\`, full path).
fn collect_files(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let rd = std::fs::read_dir(&d).map_err(|e| format!("cannot list {}: {e}", d.display()))?;
        for entry in rd {
            let entry = entry.map_err(|e| format!("cannot list {}: {e}", d.display()))?;
            let path = entry.path();
            let ft = entry.file_type().map_err(|e| format!("{}: {e}", path.display()))?;
            if ft.is_symlink() {
                return Err(format!("links are not packed: {}", path.display()));
            }
            if ft.is_dir() {
                stack.push(path);
                continue;
            }
            let rel = path
                .strip_prefix(dir)
                .ok()
                .and_then(|r| r.to_str())
                .and_then(paths::safe_rel)
                .ok_or_else(|| format!("bad file name: {}", path.display()))?;
            out.push((rel, path));
        }
    }
    out.sort_by_key(|a| paths::fold(&a.0));
    Ok(out)
}

/// Appends a payload made of `dist` (the `dist-release\DXMod\` folder) to the setup exe
/// `setup_exe` and writes the result to `out`. An overlay already in `setup_exe` is dropped. The
/// folder must hold `DXMod.exe` and none of the names the installer owns (`dxmod-data`,
/// `uninstall.json`, `Удалить DXMod.exe`). Errors are English (a build tool).
pub fn pack(setup_exe: &Path, dist: &Path, version: &str, out: &Path) -> Result<PackSummary, String> {
    if version.trim().is_empty() || version.contains(['"', '\\']) {
        return Err(format!("bad version {version:?}"));
    }
    let exe = std::fs::read(setup_exe).map_err(|e| format!("cannot read {}: {e}", setup_exe.display()))?;
    let layout = parse_layout(&exe, exe.len() as u64)
        .ok_or_else(|| format!("{} is not a PE image", setup_exe.display()))?;
    if layout.end < exe.len() as u64 {
        return Err("the setup exe is signed; sign it after packing".into());
    }
    let base = &exe[..layout.pe_end as usize];
    let files = collect_files(dist)?;
    if !files.iter().any(|(r, _)| paths::fold(r) == paths::fold(MAIN_EXE)) {
        return Err(format!("{} has no {MAIN_EXE}", dist.display()));
    }
    if let Some((r, _)) = files.iter().find(|(r, _)| is_reserved_rel(r)) {
        return Err(format!("{r} belongs to the installer, not to the payload"));
    }
    let mut zw = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(9));
    let mut unpacked = 0u64;
    for (rel, path) in &files {
        let data = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        unpacked += data.len() as u64;
        let opts = options.large_file(data.len() as u64 >= u32::MAX as u64);
        zw.start_file(rel.replace('\\', "/"), opts).map_err(|e| format!("zip {rel}: {e}"))?;
        zw.write_all(&data).map_err(|e| format!("zip {rel}: {e}"))?;
    }
    let comment = serde_json::json!({ "format": FORMAT, "product": "DXMod", "version": version.trim() });
    zw.set_comment(comment.to_string()).map_err(|e| format!("zip comment: {e}"))?;
    let zip_bytes = zw.finish().map_err(|e| format!("zip: {e}"))?.into_inner();
    let hash: [u8; 32] = Sha256::digest(&zip_bytes).into();
    let trailer = make_trailer(base.len() as u64, zip_bytes.len() as u64, &hash);

    let tmp = out.with_extension("exe.part");
    let write = || -> io::Result<()> {
        let mut f = File::create(&tmp)?;
        f.write_all(base)?;
        f.write_all(&zip_bytes)?;
        f.write_all(&trailer)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, out)
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("cannot write {}: {e}", out.display()));
    }
    // Read it back the way the installer will.
    let check = read_payload(out).map_err(|e| format!("the written setup does not read back: {e:?}"))?;
    let check = check.ok_or("the written setup has no payload")?;
    if check.entries.len() != files.len() || check.version != version.trim() {
        return Err("the written payload differs from the folder".into());
    }
    Ok(PackSummary {
        files: files.len(),
        unpacked_bytes: unpacked,
        zip_bytes: zip_bytes.len() as u64,
        exe_bytes: base.len() as u64,
        out_bytes: base.len() as u64 + zip_bytes.len() as u64 + TRAILER_LEN,
    })
}

/// Writes the first `pe_end` bytes of `exe` (the setup without its payload) to `to`.
pub fn copy_without_payload(exe: &Path, pe_end: u64, to: &mut impl Write) -> io::Result<u64> {
    let f = File::open(exe)?;
    io::copy(&mut f.take(pe_end), to)
}

#[cfg(test)]
pub(crate) mod tests;
