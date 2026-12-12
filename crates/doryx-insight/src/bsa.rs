//! Skyrim `.bsa` archives (versions 103, 104 and 105), read-only: the whole directory with each
//! entry's offset, stored size and compression, and a streaming reader of one entry.
//!
//! Layout (UESP «BSA File Format», MO2 `bsatk`): a 36-byte header, the folder records (16 bytes,
//! 24 in v105), per folder its name (a length byte, the name, a NUL) and its file records
//! (hash, size, offset), then the NUL-separated file names, then the data. An entry's stored data
//! is `[name prefix when the archive embeds names (flag 0x100, v104+)] [u32 unpacked size when
//! compressed] [data]`; compression is the archive default (flag 0x4) toggled by bit 30 of the
//! size. Compressed data is an LZ4 frame in v105 (Skyrim SE) and zlib in v103/104.
//!
//! Names are bytes in the ANSI code page of the system (1251 on a Russian Windows); ASCII is
//! decoded directly. The path of an entry always comes from the directory, never from the
//! embedded prefix: an entry sharing its data block with another one carries the other one's
//! name there (seen in real archives).
//!
//! «BSA/BA2» tab additions: [`ArchiveFile`] (one handle, positional reads: every entry of an
//! archive from one handle, in any order, from several threads), [`unpacked_size`] (the 4-byte
//! field only), [`archive_kind`] (BSA / BA2 / other from the first 24 bytes), [`tes_hash`] and
//! [`BsaDirectory::read_with_hashes`] for the integrity check ([`check`]), and the extractor
//! ([`extract`]). Every count read from a file is bounded by the file's length; nothing here
//! panics on bad data (the release build aborts on a panic).

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

pub mod check;
pub mod extract;

/// Archive flag: folder names are stored.
pub const FLAG_DIR_NAMES: u32 = 0x1;
/// Archive flag: file names are stored.
pub const FLAG_FILE_NAMES: u32 = 0x2;
/// Archive flag: entries are compressed by default.
pub const FLAG_COMPRESSED: u32 = 0x4;
/// Archive flag (v104+): every entry's data starts with its full path.
pub const FLAG_EMBED_NAMES: u32 = 0x100;
/// Size bit that toggles the default compression of one entry.
const SIZE_TOGGLE: u32 = 0x4000_0000;
const SIZE_MASK: u32 = 0x3FFF_FFFF;
/// A directory larger than this is refused (the biggest real one is a few MiB).
pub const MAX_DIRECTORY: usize = 256 << 20;
/// The magic of an LZ4 frame.
const LZ4_MAGIC: [u8; 4] = [0x04, 0x22, 0x4D, 0x18];
/// LZ4 frame descriptor flag: the frame ends with a checksum of its content.
const LZ4_CONTENT_CHECKSUM: u8 = 0x04;

/// One file in an archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BsaEntry {
    /// Index into [`BsaDirectory::folders`].
    pub folder: u32,
    name_off: u32,
    name_len: u32,
    /// Absolute offset of the stored data.
    pub offset: u32,
    /// Stored bytes (name prefix, size field and packed data included).
    pub size: u32,
    /// The data is compressed.
    pub compressed: bool,
}

/// The directory of one archive.
#[derive(Debug, Clone, Default)]
pub struct BsaDirectory {
    pub version: u32,
    pub flags: u32,
    /// Folder paths relative to Data, `\` separators, as stored (usually lower case).
    pub folders: Vec<String>,
    pub entries: Vec<BsaEntry>,
    names: String,
}

/// What [`BsaDirectory::read_with_hashes`] keeps for the integrity check.
#[derive(Debug, Clone, Default)]
pub struct DirHashes {
    /// Per folder: (stored hash, hash of its stored name).
    pub folders: Vec<(u64, u64)>,
    /// Per entry (directory order): (stored hash, hash of its stored name).
    pub files: Vec<(u64, u64)>,
    /// Per folder: (where its record says its file records start, where they really start).
    pub folder_blocks: Vec<(u64, u64)>,
    /// File names with bytes outside ASCII (decoded with the system code page).
    pub non_ascii: u32,
    /// End of the directory (header, records, names).
    pub directory_len: u64,
}

fn cut() -> String {
    "оглавление архива обрывается".to_string()
}

fn le32(d: &[u8], at: usize) -> Result<u32, String> {
    d.get(at..at.checked_add(4).ok_or_else(cut)?)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(cut)
}

fn le64(d: &[u8], at: usize) -> Result<u64, String> {
    let b = d.get(at..at.checked_add(8).ok_or_else(cut)?).ok_or_else(cut)?;
    let mut a = [0u8; 8];
    a.copy_from_slice(b);
    Ok(u64::from_le_bytes(a))
}

/// Decodes a stored name: ASCII as is, anything else from the system ANSI code page.
pub fn decode_name(bytes: &[u8]) -> String {
    if bytes.is_ascii() {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    doryx_core::platform::decode_code_page(doryx_core::platform::ansi_code_page(), bytes)
}

/// The TES name hash of a file name (`folder = false`: split at the last dot, the extension
/// counts on its own) or of a folder path (`folder = true`: the whole path, no extension
/// split — MO2's `bsatk` notes that its folder hashes «seem to be wrong» for want of exactly
/// this). Lower case (ASCII), `/` read as `\`; the bytes are the stored ones (ANSI).
pub fn tes_hash(name: &[u8], folder: bool) -> u64 {
    let lower: Vec<u8> = name
        .iter()
        .map(|&b| if b == b'/' { b'\\' } else { b.to_ascii_lowercase() })
        .collect();
    let (root, ext): (&[u8], &[u8]) = if folder {
        (&lower, &[])
    } else {
        match lower.iter().rposition(|&b| b == b'.') {
            Some(i) => lower.split_at(i),
            None => (&lower, &[]),
        }
    };
    let len = root.len();
    let mut h1: u32 = 0;
    if let (Some(&first), Some(&last)) = (root.first(), root.last()) {
        let second_last = if len > 2 { root.get(len - 2).copied().unwrap_or(0) } else { 0 };
        h1 = u32::from(last) | (u32::from(second_last) << 8) | ((len as u32) << 16) | (u32::from(first) << 24);
    }
    match ext {
        b".kf" => h1 |= 0x80,
        b".nif" => h1 |= 0x8000,
        b".dds" => h1 |= 0x8080,
        b".wav" => h1 |= 0x8000_0000,
        _ => {}
    }
    let fold = |s: &[u8]| s.iter().fold(0u32, |h, &c| h.wrapping_mul(0x1003F).wrapping_add(u32::from(c)));
    let middle = if len > 2 { root.get(1..len - 2).unwrap_or(&[]) } else { &[] };
    let h2 = fold(middle).wrapping_add(fold(ext));
    (u64::from(h2) << 32) | u64::from(h1)
}

/// Bytes from the start of an archive to the end of its file names, from the 36-byte header.
pub fn directory_len(head: &[u8]) -> Result<usize, String> {
    if head.get(0..4) != Some(b"BSA\0") {
        return Err("это не архив BSA".into());
    }
    let version = le32(head, 4)?;
    if !(103..=105).contains(&version) {
        return Err(format!("версия архива {version} не поддерживается (нужна 103–105)"));
    }
    let offset = le32(head, 8)? as usize;
    let flags = le32(head, 12)?;
    let folders = le32(head, 16)? as usize;
    let files = le32(head, 20)? as usize;
    let folder_names = le32(head, 24)? as usize;
    let file_names = le32(head, 28)? as usize;
    let rec = if version >= 105 { 24 } else { 16 };
    let mut len = offset
        .checked_add(folders.checked_mul(rec).ok_or("переполнение")?)
        .and_then(|l| l.checked_add(files.checked_mul(16)?))
        .ok_or("переполнение размеров оглавления")?;
    if flags & FLAG_DIR_NAMES != 0 {
        len = len.saturating_add(folders).saturating_add(folder_names);
    }
    if flags & FLAG_FILE_NAMES != 0 {
        len = len.saturating_add(file_names);
    }
    if len > MAX_DIRECTORY {
        return Err("оглавление архива слишком большое".into());
    }
    Ok(len)
}

/// What a file is, from its first bytes (24 are enough).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    /// A Bethesda `BSA` of this version (103 Oblivion, 104 Skyrim 2011, 105 Skyrim SE).
    Bsa { version: u32 },
    /// A Fallout 4 / Fallout 76 / Starfield `BA2` (`BTDX`): Skyrim SE does not read it.
    Ba2 { version: u32, kind: Ba2Kind, files: u32 },
    Other,
}

/// The kind of a BA2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ba2Kind {
    /// `GNRL`: any files.
    General,
    /// `DX10`: textures.
    Textures,
    Other,
}

/// [`ArchiveKind`] of the first bytes of a file (never fails: too short or unknown is `Other`).
pub fn archive_kind(head: &[u8]) -> ArchiveKind {
    match head.get(0..4) {
        Some(b"BSA\0") => match le32(head, 4) {
            Ok(version) => ArchiveKind::Bsa { version },
            Err(_) => ArchiveKind::Other,
        },
        Some(b"BTDX") => {
            let (Ok(version), Some(kind), Ok(files)) = (le32(head, 4), head.get(8..12), le32(head, 12)) else {
                return ArchiveKind::Other;
            };
            let kind = match kind {
                b"GNRL" => Ba2Kind::General,
                b"DX10" => Ba2Kind::Textures,
                _ => Ba2Kind::Other,
            };
            ArchiveKind::Ba2 { version, kind, files }
        }
        _ => ArchiveKind::Other,
    }
}

impl BsaDirectory {
    /// Reads the directory of an archive (never the packed data).
    pub fn read(path: &Path) -> Result<BsaDirectory, String> {
        let data = read_directory_bytes(path)?;
        BsaDirectory::parse(&data)
    }

    /// [`BsaDirectory::read`] plus the stored and computed hashes (for the integrity check).
    pub fn read_with_hashes(path: &Path) -> Result<(BsaDirectory, DirHashes), String> {
        let data = read_directory_bytes(path)?;
        BsaDirectory::parse_with_hashes(&data)
    }

    /// Parses a directory from the start of an archive (at least [`directory_len`] bytes).
    pub fn parse(data: &[u8]) -> Result<BsaDirectory, String> {
        parse_inner(data, false).map(|(d, _)| d)
    }

    /// [`BsaDirectory::parse`] plus the stored and computed hashes.
    pub fn parse_with_hashes(data: &[u8]) -> Result<(BsaDirectory, DirHashes), String> {
        let (d, h) = parse_inner(data, true)?;
        Ok((d, h.unwrap_or_default()))
    }

    /// File name of an entry.
    pub fn name(&self, e: &BsaEntry) -> &str {
        let start = e.name_off as usize;
        let end = start.saturating_add(e.name_len as usize);
        self.names.get(start..end).unwrap_or("")
    }

    /// Folder of an entry (`\` separators).
    pub fn folder_of(&self, e: &BsaEntry) -> &str {
        self.folders.get(e.folder as usize).map_or("", String::as_str)
    }

    /// Path of an entry relative to Data (`\` separators).
    pub fn path(&self, e: &BsaEntry) -> String {
        let folder = self.folder_of(e);
        if folder.is_empty() || folder == "." {
            self.name(e).to_string()
        } else {
            format!("{folder}\\{}", self.name(e))
        }
    }

    /// Every entry's data starts with its full path.
    pub fn embeds_names(&self) -> bool {
        self.version >= 104 && self.flags & FLAG_EMBED_NAMES != 0
    }

    /// Approximate heap size.
    pub fn memory_bytes(&self) -> usize {
        self.names.capacity()
            + self.entries.capacity() * std::mem::size_of::<BsaEntry>()
            + self.folders.iter().map(|f| f.capacity() + 24).sum::<usize>()
    }
}

/// The directory bytes of an archive (header to the end of the names), never more than the file.
fn read_directory_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let mut head = [0u8; 36];
    f.read_exact(&mut head)
        .map_err(|_| "файл короче заголовка архива".to_string())?;
    let len = directory_len(&head)?;
    // A corrupt header must not make us allocate more than the file holds, nor more than
    // MAX_DIRECTORY in a big file (`directory_len` refuses that already; kept explicit here).
    let file_len = f.metadata().map_err(|e| e.to_string())?.len();
    if len > MAX_DIRECTORY || len as u64 > file_len || len < 36 {
        return Err(cut());
    }
    let mut data = head.to_vec();
    data.resize(len, 0);
    f.read_exact(&mut data[36..]).map_err(|_| cut())?;
    Ok(data)
}

fn parse_inner(data: &[u8], want_hashes: bool) -> Result<(BsaDirectory, Option<DirHashes>), String> {
    let dir_len = directory_len(data)?;
    if dir_len > data.len() {
        return Err(cut());
    }
    let version = le32(data, 4)?;
    let offset = le32(data, 8)? as usize;
    let flags = le32(data, 12)?;
    let n_folders = le32(data, 16)? as usize;
    let n_files = le32(data, 20)? as usize;
    let file_names_len = u64::from(le32(data, 28)?);
    if flags & FLAG_DIR_NAMES == 0 || flags & FLAG_FILE_NAMES == 0 {
        return Err("в архиве нет имён файлов".into());
    }
    let rec = if version >= 105 { 24 } else { 16 };
    let mut hashes = want_hashes.then(|| DirHashes {
        directory_len: dir_len as u64,
        ..DirHashes::default()
    });
    // Counts come from the file: the directory length check above bounds them by its size.
    let mut counts = Vec::with_capacity(n_folders.min(data.len() / rec));
    for i in 0..n_folders {
        let at = offset.checked_add(i.saturating_mul(rec)).ok_or_else(cut)?;
        counts.push(le32(data, at.saturating_add(8))? as usize);
        if let Some(h) = hashes.as_mut() {
            let stored = if version >= 105 {
                le64(data, at.saturating_add(16))?
            } else {
                u64::from(le32(data, at.saturating_add(12))?)
            };
            h.folders.push((le64(data, at)?, 0));
            h.folder_blocks.push((stored.wrapping_sub(file_names_len), 0));
        }
    }
    let total = counts.iter().try_fold(0usize, |a, &c| a.checked_add(c)).ok_or_else(cut)?;
    if total != n_files {
        return Err("число файлов в папках не совпадает с заголовком".into());
    }
    let default_compressed = flags & FLAG_COMPRESSED != 0;
    let mut dir = BsaDirectory {
        version,
        flags,
        folders: Vec::with_capacity(n_folders.min(1 << 16)),
        entries: Vec::with_capacity(n_files.min(1 << 20)),
        names: String::new(),
    };
    if let Some(h) = hashes.as_mut() {
        h.files.reserve(n_files.min(1 << 20));
    }
    let mut pos = offset.checked_add(n_folders.saturating_mul(rec)).ok_or_else(cut)?;
    for (fi, &count) in counts.iter().enumerate() {
        let n = *data.get(pos).ok_or("имя папки обрывается")? as usize;
        let raw = data.get(pos + 1..pos + 1 + n).ok_or("имя папки обрывается")?;
        let raw = raw.strip_suffix(&[0]).unwrap_or(raw);
        if let Some(h) = hashes.as_mut()
            && let (Some(f), Some(b)) = (h.folders.get_mut(fi), h.folder_blocks.get_mut(fi))
        {
            f.1 = tes_hash(raw, true);
            b.1 = pos as u64;
        }
        dir.folders.push(decode_name(raw).replace('/', "\\"));
        pos += 1 + n;
        for _ in 0..count {
            if let Some(h) = hashes.as_mut() {
                h.files.push((le64(data, pos)?, 0));
            }
            let raw_size = le32(data, pos + 8)?;
            let off = le32(data, pos + 12)?;
            dir.entries.push(BsaEntry {
                folder: fi as u32,
                name_off: 0,
                name_len: 0,
                offset: off,
                size: raw_size & SIZE_MASK,
                compressed: default_compressed != (raw_size & SIZE_TOGGLE != 0),
            });
            pos += 16;
        }
    }
    let mut names = data.get(pos..).ok_or("имена файлов обрываются")?.split(|&b| b == 0);
    for (k, e) in dir.entries.iter_mut().enumerate() {
        let raw = names.next().ok_or("имена файлов обрываются")?;
        if let Some(h) = hashes.as_mut() {
            if let Some(f) = h.files.get_mut(k) {
                f.1 = tes_hash(raw, false);
            }
            if !raw.is_ascii() {
                h.non_ascii += 1;
            }
        }
        let name = decode_name(raw);
        e.name_off = dir.names.len() as u32;
        e.name_len = name.len() as u32;
        dir.names.push_str(&name);
    }
    dir.names.shrink_to_fit();
    Ok((dir, hashes))
}

// ------------------------------------------------------------------------- entry readers

type Src = Box<dyn Read + Send>;

enum Body {
    Plain(Src),
    Lz4(Box<lz4_flex::frame::FrameDecoder<Src>>),
    Zlib(Box<flate2::read::ZlibDecoder<Src>>),
}

/// A streaming reader of one entry's unpacked data.
pub struct EntryReader {
    body: Body,
    /// Unpacked size (from the entry for compressed data; the stored size otherwise).
    pub unpacked_size: u64,
    /// Bytes delivered so far.
    pub position: u64,
    /// The embedded name (raw bytes) of an archive that stores one before the data.
    pub embedded_name: Option<Vec<u8>>,
    /// The LZ4 frame ends with a content checksum (verified when the reader reaches its end).
    pub content_checksum: bool,
}

impl Read for EntryReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = match &mut self.body {
            Body::Plain(r) => r.read(buf)?,
            Body::Lz4(r) => r.read(buf)?,
            Body::Zlib(r) => r.read(buf)?,
        };
        self.position += n as u64;
        Ok(n)
    }
}

impl EntryReader {
    /// Skips forward to `pos` (reading and discarding: compressed data cannot seek).
    pub fn skip_to(&mut self, pos: u64) -> std::io::Result<()> {
        if pos < self.position {
            return Err(std::io::Error::other("назад по сжатым данным не перейти"));
        }
        let mut left = pos - self.position;
        let mut buf = vec![0u8; 64 << 10];
        while left > 0 {
            let want = left.min(buf.len() as u64) as usize;
            let n = self.read(&mut buf[..want])?;
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            left -= n as u64;
        }
        Ok(())
    }
}

/// Reads up to `buf.len()` bytes (fewer only at the end).
fn read_full(r: &mut dyn Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match r.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

/// Starts reading an entry from `src` positioned at its stored data.
fn start_entry(mut src: Src, dir: &BsaDirectory, e: &BsaEntry) -> Result<EntryReader, String> {
    let short = || "данные файла обрываются".to_string();
    let mut left = u64::from(e.size);
    let mut embedded_name = None;
    if dir.embeds_names() {
        let mut n = [0u8; 1];
        src.read_exact(&mut n).map_err(|_| short())?;
        let skip = 1 + u64::from(n[0]);
        if left < skip {
            return Err("встроенное имя длиннее записи файла".into());
        }
        let mut name = vec![0u8; n[0] as usize];
        src.read_exact(&mut name).map_err(|_| short())?;
        embedded_name = Some(name);
        left -= skip;
    }
    if !e.compressed {
        return Ok(EntryReader {
            body: Body::Plain(Box::new(src.take(left))),
            unpacked_size: left,
            position: 0,
            embedded_name,
            content_checksum: false,
        });
    }
    if left < 4 {
        return Err(short());
    }
    let mut size = [0u8; 4];
    src.read_exact(&mut size).map_err(|_| short())?;
    left -= 4;
    let unpacked = u64::from(u32::from_le_bytes(size));
    let mut take = src.take(left);
    let (body, content_checksum) = if dir.version >= 105 {
        // The frame descriptor says whether a content checksum follows the data.
        let mut peek = [0u8; 5];
        let got = read_full(&mut take, &mut peek).map_err(|e| e.to_string())?;
        let flagged = got == 5 && peek[..4] == LZ4_MAGIC && peek[4] & LZ4_CONTENT_CHECKSUM != 0;
        let inner: Src = Box::new(std::io::Cursor::new(peek[..got].to_vec()).chain(take));
        (Body::Lz4(Box::new(lz4_flex::frame::FrameDecoder::new(inner))), flagged)
    } else {
        let inner: Src = Box::new(take);
        (Body::Zlib(Box::new(flate2::read::ZlibDecoder::new(inner))), false)
    };
    Ok(EntryReader {
        body,
        unpacked_size: unpacked,
        position: 0,
        embedded_name,
        content_checksum,
    })
}

/// Opens one entry of the archive at `path` for reading its unpacked data.
pub fn open_entry(path: &Path, dir: &BsaDirectory, e: &BsaEntry) -> Result<EntryReader, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut f = BufReader::with_capacity(64 << 10, file);
    f.seek(SeekFrom::Start(u64::from(e.offset)))
        .map_err(|e| e.to_string())?;
    start_entry(Box::new(f), dir, e)
}

/// Reads up to `max` unpacked bytes of one entry.
pub fn read_entry(path: &Path, dir: &BsaDirectory, e: &BsaEntry, max: u64) -> Result<Vec<u8>, String> {
    read_capped(open_entry(path, dir, e)?, max)
}

/// [`read_entry`] through a shared handle.
pub fn read_entry_shared(file: &Arc<ArchiveFile>, dir: &BsaDirectory, e: &BsaEntry, max: u64) -> Result<Vec<u8>, String> {
    read_capped(file.entry(dir, e)?, max)
}

fn read_capped(mut r: EntryReader, max: u64) -> Result<Vec<u8>, String> {
    let want = r.unpacked_size.min(max);
    // The size field comes from the file: grow as the data really arrives.
    let mut out = Vec::with_capacity(want.min(64 << 20) as usize);
    (&mut r)
        .take(want)
        .read_to_end(&mut out)
        .map_err(|e| format!("не удалось распаковать файл из архива: {e}"))?;
    if (out.len() as u64) < want {
        return Err("файл в архиве короче, чем указано в оглавлении".into());
    }
    Ok(out)
}

/// One open archive read with positional reads: one handle serves every entry, in any order
/// and from several threads (there is no shared seek position to race on).
#[derive(Debug)]
pub struct ArchiveFile {
    file: File,
    len: u64,
}

impl ArchiveFile {
    pub fn open(path: &Path) -> std::io::Result<ArchiveFile> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(ArchiveFile { file, len })
    }

    /// Bytes on disk.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Reads at `offset` (fewer bytes at the end of the file).
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileExt;
            self.file.seek_read(buf, offset)
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            self.file.read_at(buf, offset)
        }
    }

    /// Fills `buf` from `offset`.
    pub fn read_exact_at(&self, mut offset: u64, mut buf: &mut [u8]) -> std::io::Result<()> {
        while !buf.is_empty() {
            match self.read_at(offset, buf) {
                Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => {
                    offset += n as u64;
                    buf = &mut buf[n..];
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// A reader of one entry's unpacked data over this handle.
    pub fn entry(self: &Arc<Self>, dir: &BsaDirectory, e: &BsaEntry) -> Result<EntryReader, String> {
        let start = u64::from(e.offset);
        let end = start.saturating_add(u64::from(e.size)).min(self.len);
        start_entry(
            Box::new(PosReader {
                file: self.clone(),
                pos: start,
                end,
            }),
            dir,
            e,
        )
    }
}

/// A forward reader of `[pos, end)` of a shared archive.
struct PosReader {
    file: Arc<ArchiveFile>,
    pos: u64,
    end: u64,
}

impl Read for PosReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.end.saturating_sub(self.pos);
        if left == 0 || buf.is_empty() {
            return Ok(0);
        }
        let n = (buf.len() as u64).min(left) as usize;
        let got = self.file.read_at(self.pos, &mut buf[..n])?;
        self.pos += got as u64;
        Ok(got)
    }
}

/// The embedded-name prefix of an entry fits in its record (one positional read; always true
/// without embedded names).
pub(crate) fn prefix_fits(file: &ArchiveFile, dir: &BsaDirectory, e: &BsaEntry) -> Result<(), String> {
    if !dir.embeds_names() {
        return Ok(());
    }
    if e.size == 0 {
        return Err("запись файла пуста".into());
    }
    let mut n = [0u8; 1];
    file.read_exact_at(u64::from(e.offset), &mut n)
        .map_err(|_| "данные файла обрываются".to_string())?;
    if 1 + u64::from(n[0]) > u64::from(e.size) {
        return Err("встроенное имя длиннее записи файла".into());
    }
    Ok(())
}

/// The unpacked size of an entry without unpacking it: the stored size minus the name prefix
/// for plain data, the 4-byte size field for compressed data (one positional read).
pub fn unpacked_size(file: &ArchiveFile, dir: &BsaDirectory, e: &BsaEntry) -> Result<u64, String> {
    let short = || "данные файла обрываются".to_string();
    if !e.compressed && !dir.embeds_names() {
        return Ok(u64::from(e.size));
    }
    let mut head = [0u8; 1 + 255 + 4];
    let want = if dir.embeds_names() { head.len() } else { 4 };
    let want = want.min(e.size as usize);
    let mut left = u64::from(e.size);
    if want == 0 {
        return if e.compressed { Err(short()) } else { Ok(0) };
    }
    file.read_exact_at(u64::from(e.offset), &mut head[..want])
        .map_err(|_| short())?;
    let mut at = 0usize;
    if dir.embeds_names() {
        let skip = 1 + usize::from(head[0]);
        if left < skip as u64 {
            return Err("встроенное имя длиннее записи файла".into());
        }
        at = skip;
        left -= skip as u64;
    }
    if !e.compressed {
        return Ok(left);
    }
    let b = head.get(at..at + 4).filter(|_| at + 4 <= want).ok_or_else(short)?;
    Ok(u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
}

// ------------------------------------------------------------------------- test archives

/// One file for [`write_test_bsa`].
pub struct TestEntry<'a> {
    pub folder: &'a str,
    pub name: &'a str,
    pub data: &'a [u8],
    /// Stored compressed (LZ4 frame in v105, zlib before).
    pub compressed: bool,
}

/// Writes a small but complete archive with real data, for tests here and in other crates:
/// real TES hashes, folders and files sorted by them (as the game needs), folder records that
/// point at their blocks. `default_compressed` sets flag 0x4 (entries that differ get the toggle
/// bit); `embed_names` sets flag 0x100 (v104+). Entries keep their folder (and name) order of
/// `entries` only where the hashes allow it: read the result by path.
pub fn write_test_bsa(
    version: u32,
    entries: &[TestEntry<'_>],
    default_compressed: bool,
    embed_names: bool,
) -> Vec<u8> {
    use std::io::Write;
    let mut folders: Vec<&str> = Vec::new();
    for e in entries {
        if !folders.contains(&e.folder) {
            folders.push(e.folder);
        }
    }
    folders.sort_by_key(|f| tes_hash(f.as_bytes(), true));
    let by_folder: Vec<Vec<&TestEntry<'_>>> = folders
        .iter()
        .map(|f| {
            let mut v: Vec<&TestEntry<'_>> = entries.iter().filter(|e| e.folder == *f).collect();
            v.sort_by_key(|e| tes_hash(e.name.as_bytes(), false));
            v
        })
        .collect();
    let rec = if version >= 105 { 24 } else { 16 };
    let folder_names: usize = folders.iter().map(|f| f.len() + 1).sum();
    let file_names: usize = entries.iter().map(|e| e.name.len() + 1).sum();
    let mut flags = FLAG_DIR_NAMES | FLAG_FILE_NAMES;
    if default_compressed {
        flags |= FLAG_COMPRESSED;
    }
    if embed_names {
        flags |= FLAG_EMBED_NAMES;
    }
    let dir_len = 36 + folders.len() * rec + folders.len() + folder_names + entries.len() * 16 + file_names;
    // Stored data blocks, in folder order.
    let mut blobs: Vec<Vec<u8>> = Vec::new();
    for group in &by_folder {
        for e in group {
            let mut b = Vec::new();
            if embed_names {
                let full = format!("{}\\{}", e.folder, e.name);
                b.push(full.len() as u8);
                b.extend_from_slice(full.as_bytes());
            }
            if e.compressed {
                b.extend_from_slice(&(e.data.len() as u32).to_le_bytes());
                if version >= 105 {
                    // With a content checksum, as many real frames have (the check verifies it).
                    let info = lz4_flex::frame::FrameInfo::new().content_checksum(true);
                    let mut enc = lz4_flex::frame::FrameEncoder::with_frame_info(info, Vec::new());
                    enc.write_all(e.data).unwrap();
                    b.extend_from_slice(&enc.finish().unwrap());
                } else {
                    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
                    enc.write_all(e.data).unwrap();
                    b.extend_from_slice(&enc.finish().unwrap());
                }
            } else {
                b.extend_from_slice(e.data);
            }
            blobs.push(b);
        }
    }
    let mut d = Vec::new();
    d.extend_from_slice(b"BSA\0");
    for v in [
        version,
        36,
        flags,
        folders.len() as u32,
        entries.len() as u32,
        folder_names as u32,
        file_names as u32,
    ] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d.extend_from_slice(&[0, 0, 0, 0]);
    // Where each folder's block (name + file records) starts.
    let mut block = 36 + folders.len() * rec;
    for (fi, group) in by_folder.iter().enumerate() {
        d.extend_from_slice(&tes_hash(folders[fi].as_bytes(), true).to_le_bytes());
        d.extend_from_slice(&(group.len() as u32).to_le_bytes());
        let stored = (block + file_names) as u64;
        if version >= 105 {
            d.extend_from_slice(&[0; 4]);
            d.extend_from_slice(&stored.to_le_bytes());
        } else {
            d.extend_from_slice(&(stored as u32).to_le_bytes());
        }
        block += 1 + folders[fi].len() + 1 + group.len() * 16;
    }
    let mut data_off = dir_len;
    let mut k = 0;
    for (fi, group) in by_folder.iter().enumerate() {
        d.push((folders[fi].len() + 1) as u8);
        d.extend_from_slice(folders[fi].as_bytes());
        d.push(0);
        for e in group {
            d.extend_from_slice(&tes_hash(e.name.as_bytes(), false).to_le_bytes());
            let mut size = blobs[k].len() as u32;
            if e.compressed != default_compressed {
                size |= SIZE_TOGGLE;
            }
            d.extend_from_slice(&size.to_le_bytes());
            d.extend_from_slice(&(data_off as u32).to_le_bytes());
            data_off += blobs[k].len();
            k += 1;
        }
    }
    for group in &by_folder {
        for e in group {
            d.extend_from_slice(e.name.as_bytes());
            d.push(0);
        }
    }
    assert_eq!(d.len(), dir_len);
    for b in blobs {
        d.extend_from_slice(&b);
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big(n: usize) -> Vec<u8> {
        (0..n).map(|i| ((i * 7) ^ (i >> 5)) as u8).collect()
    }

    fn by_path<'a>(dir: &'a BsaDirectory, p: &str) -> &'a BsaEntry {
        dir.entries
            .iter()
            .find(|e| dir.path(e) == p)
            .unwrap_or_else(|| panic!("{p} missing"))
    }

    const LAYOUTS: [(u32, bool, bool); 6] = [
        (105, true, false),
        (105, false, true),
        (105, true, true),
        (104, true, false),
        (104, false, true),
        (103, false, false),
    ];

    #[test]
    fn read_back_every_layout() {
        let tmp = std::env::temp_dir().join(format!("dxmod-bsa-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let payload = big(300_000);
        for (version, default_compressed, embed) in LAYOUTS {
            let entries = [
                TestEntry { folder: r"textures\sky", name: "a.dds", data: &payload, compressed: true },
                TestEntry { folder: r"textures\sky", name: "b.dds", data: b"plain bytes", compressed: false },
                TestEntry { folder: r"meshes", name: "c.nif", data: b"", compressed: default_compressed },
            ];
            let bytes = write_test_bsa(version, &entries, default_compressed, embed && version >= 104);
            let path = tmp.join(format!("t{version}{default_compressed}{embed}.bsa"));
            std::fs::write(&path, &bytes).unwrap();
            let dir = BsaDirectory::read(&path).unwrap();
            assert_eq!(dir.version, version);
            assert_eq!(dir.entries.len(), 3);
            let mut paths: Vec<String> = dir.entries.iter().map(|e| dir.path(e)).collect();
            paths.sort();
            assert_eq!(paths, [r"meshes\c.nif", r"textures\sky\a.dds", r"textures\sky\b.dds"]);
            let (ea, eb, ec) = (
                by_path(&dir, r"textures\sky\a.dds"),
                by_path(&dir, r"textures\sky\b.dds"),
                by_path(&dir, r"meshes\c.nif"),
            );
            assert!(ea.compressed);
            assert!(!eb.compressed);
            let a = read_entry(&path, &dir, ea, u64::MAX).unwrap();
            assert_eq!(a, payload, "v{version} compressed entry");
            let b = read_entry(&path, &dir, eb, u64::MAX).unwrap();
            assert_eq!(b, b"plain bytes");
            let c = read_entry(&path, &dir, ec, u64::MAX).unwrap();
            assert!(c.is_empty());
            // Partial read and a forward skip through the compressed stream.
            let head = read_entry(&path, &dir, ea, 100).unwrap();
            assert_eq!(head, payload[..100]);
            let mut r = open_entry(&path, &dir, ea).unwrap();
            assert_eq!(r.unpacked_size, payload.len() as u64);
            r.skip_to(250_000).unwrap();
            let mut tail = Vec::new();
            r.read_to_end(&mut tail).unwrap();
            assert_eq!(tail, payload[250_000..]);
            assert!(r.skip_to(10).is_err(), "no going back");
            // The embedded name is read, never used for the path.
            assert_eq!(r.embedded_name.is_some(), dir.embeds_names());
            if let Some(n) = &r.embedded_name {
                assert_eq!(n, br"textures\sky\a.dds");
            }
        }
        assert!(BsaDirectory::parse(b"BTDX").is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// One shared handle: every entry of every layout, read in reverse and interleaved order,
    /// also from several threads at once; `unpacked_size` without unpacking.
    #[test]
    fn shared_handle_reads_entries_in_any_order() {
        let tmp = std::env::temp_dir().join(format!("dxmod-bsa-shared-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let payload = big(200_000);
        for (version, default_compressed, embed) in LAYOUTS {
            let entries = [
                TestEntry { folder: r"textures\sky", name: "a.dds", data: &payload, compressed: true },
                TestEntry { folder: r"textures\sky", name: "b.dds", data: b"plain bytes", compressed: false },
                TestEntry { folder: r"meshes", name: "c.nif", data: b"", compressed: default_compressed },
                TestEntry { folder: r"meshes", name: "d.nif", data: &payload[..7000], compressed: true },
            ];
            let bytes = write_test_bsa(version, &entries, default_compressed, embed && version >= 104);
            let path = tmp.join(format!("s{version}{default_compressed}{embed}.bsa"));
            std::fs::write(&path, &bytes).unwrap();
            let dir = BsaDirectory::read(&path).unwrap();
            let file = Arc::new(ArchiveFile::open(&path).unwrap());
            assert_eq!(file.len(), bytes.len() as u64);
            let expect = |p: &str| -> Vec<u8> {
                entries
                    .iter()
                    .find(|t| format!("{}\\{}", t.folder, t.name) == p)
                    .unwrap()
                    .data
                    .to_vec()
            };
            // Readers of all entries open at once, read out of order, a chunk at a time.
            let mut readers: Vec<(String, EntryReader, Vec<u8>)> = dir
                .entries
                .iter()
                .rev()
                .map(|e| (dir.path(e), file.entry(&dir, e).unwrap(), Vec::new()))
                .collect();
            loop {
                let mut progressed = false;
                for (_, r, out) in readers.iter_mut() {
                    let mut buf = [0u8; 4096];
                    let n = r.read(&mut buf).unwrap();
                    out.extend_from_slice(&buf[..n]);
                    progressed |= n > 0;
                }
                if !progressed {
                    break;
                }
            }
            for (p, r, out) in &readers {
                assert_eq!(*out, expect(p), "v{version} {p}");
                assert_eq!(r.unpacked_size, out.len() as u64);
            }
            for e in &dir.entries {
                let n = unpacked_size(&file, &dir, e).unwrap();
                assert_eq!(n, expect(&dir.path(e)).len() as u64, "unpacked size of {}", dir.path(e));
            }
            std::thread::scope(|s| {
                for e in &dir.entries {
                    let (file, dir) = (&file, &dir);
                    s.spawn(move || {
                        let got = read_entry_shared(file, dir, e, u64::MAX).unwrap();
                        assert_eq!(got.len() as u64, unpacked_size(file, dir, e).unwrap());
                    });
                }
            });
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn truncated_directory_is_an_error() {
        let bytes = write_test_bsa(
            105,
            &[TestEntry { folder: "a", name: "b.txt", data: b"x", compressed: false }],
            false,
            false,
        );
        assert!(BsaDirectory::parse(&bytes[..40]).is_err());
        assert!(BsaDirectory::parse(&bytes).is_ok());
        assert_eq!(decode_name(b"abc.dds"), "abc.dds");
    }

    /// The UESP algorithm: the bytes of a few names worked by hand, the extension flags, the
    /// folder variant without an extension split, `/` and case.
    #[test]
    fn tes_hashes() {
        // «a.dds»: root «a» (len 1): h1 = 'a' | 1 << 16 | 'a' << 24, | 0x8080 for .dds;
        // h2 = hash of «.dds» (the middle of a one-letter root is empty).
        let ext = b".dds"
            .iter()
            .fold(0u32, |h, &c| h.wrapping_mul(0x1003F).wrapping_add(u32::from(c)));
        let h1 = 0x61u32 | (1 << 16) | (0x61 << 24) | 0x8080;
        assert_eq!(tes_hash(b"a.dds", false), (u64::from(ext) << 32) | u64::from(h1));
        assert_eq!(tes_hash(b"A.DDS", false), tes_hash(b"a.dds", false));
        // «abcd.nif»: h1 = 'd' | 'c' << 8 | 4 << 16 | 'a' << 24 | 0x8000; h2 = hash("b") + hash(".nif").
        let fold = |s: &[u8]| s.iter().fold(0u32, |h, &c| h.wrapping_mul(0x1003F).wrapping_add(u32::from(c)));
        let h1 = 0x64u32 | (0x63 << 8) | (4 << 16) | (0x61 << 24) | 0x8000;
        let h2 = fold(b"b").wrapping_add(fold(b".nif"));
        assert_eq!(tes_hash(b"abcd.nif", false), (u64::from(h2) << 32) | u64::from(h1));
        // Folders: the whole path is the root (a dot is just a character).
        let p = br"meshes\a.b";
        let h1 = u32::from(b'b') | (u32::from(b'.') << 8) | ((p.len() as u32) << 16) | (u32::from(b'm') << 24);
        let h2 = fold(&p[1..p.len() - 2]);
        assert_eq!(tes_hash(p, true), (u64::from(h2) << 32) | u64::from(h1));
        assert_ne!(tes_hash(p, true), tes_hash(p, false), "the file variant splits at the dot");
        assert_eq!(tes_hash(b"meshes/a.b", true), tes_hash(p, true));
        assert_eq!(tes_hash(b"", false), 0);
        assert_eq!(tes_hash(b".wav", false) & 0x8000_0000, 0x8000_0000);
        assert_eq!(tes_hash(b"x.kf", false) & 0xFF, u64::from(b'x' | 0x80));
        // A written archive stores exactly these hashes, sorted.
        let bytes = write_test_bsa(
            105,
            &[
                TestEntry { folder: r"textures\b", name: "z.dds", data: b"1", compressed: false },
                TestEntry { folder: r"textures\b", name: "a.dds", data: b"2", compressed: false },
                TestEntry { folder: "meshes", name: "m.nif", data: b"3", compressed: false },
            ],
            false,
            false,
        );
        let (dir, h) = BsaDirectory::parse_with_hashes(&bytes).unwrap();
        assert!(h.folders.iter().all(|(s, c)| s == c));
        assert!(h.files.iter().all(|(s, c)| s == c));
        assert!(h.folder_blocks.iter().all(|(s, c)| s == c), "{:?}", h.folder_blocks);
        assert!(h.folders.windows(2).all(|w| w[0].0 <= w[1].0));
        assert_eq!(dir.entries.len(), 3);
        assert_eq!(h.directory_len, (bytes.len() - 3) as u64);
    }

    /// Names and their stored hashes from the directories of two vanilla archives
    /// (`Skyrim - Misc.bsa`, `Skyrim - Meshes0.bsa`, Skyrim SE 1.6.1170; names and hashes only).
    #[test]
    fn vanilla_vectors() {
        for (folder, h) in [
            ("seq", 0x7303_6571u64),
            ("scripts", 0x36ae_bb96_7307_7473),
            (r"meshes\dungeons\nordic\levers\pullchainanim", 0x0028_1e96_6d2b_696d),
            (r"meshes\clothes\prisoner", 0x0168_54b3_6d17_6572),
        ] {
            assert_eq!(tes_hash(folder.as_bytes(), true), h, "{folder}");
        }
        for (file, h) in [
            ("dragonborn.seq", 0x124a_1f15_640a_726eu64),
            ("dlc1_tif__0100cf5a.pex", 0x404a_5425_6412_3561),
            ("dlc2encexpspidergenericcontrolscript.pex", 0xffff_ea65_6424_7074),
            ("norpullchainanim01.nif", 0x507e_cae7_6e12_b031),
            ("000b878b.nif", 0x38e0_375e_3008_b862),
        ] {
            assert_eq!(tes_hash(file.as_bytes(), false), h, "{file}");
        }
    }

    #[test]
    fn archive_kinds() {
        let bsa = write_test_bsa(104, &[TestEntry { folder: "a", name: "b", data: b"", compressed: false }], false, false);
        assert_eq!(archive_kind(&bsa), ArchiveKind::Bsa { version: 104 });
        let mut ba2 = b"BTDX".to_vec();
        ba2.extend_from_slice(&1u32.to_le_bytes());
        ba2.extend_from_slice(b"GNRL");
        ba2.extend_from_slice(&7u32.to_le_bytes());
        ba2.extend_from_slice(&0u64.to_le_bytes());
        assert_eq!(archive_kind(&ba2), ArchiveKind::Ba2 { version: 1, kind: Ba2Kind::General, files: 7 });
        ba2[8..12].copy_from_slice(b"DX10");
        assert_eq!(archive_kind(&ba2), ArchiveKind::Ba2 { version: 1, kind: Ba2Kind::Textures, files: 7 });
        ba2[8..12].copy_from_slice(b"GNMF");
        assert!(matches!(archive_kind(&ba2), ArchiveKind::Ba2 { kind: Ba2Kind::Other, .. }));
        assert_eq!(archive_kind(&ba2[..10]), ArchiveKind::Other);
        assert_eq!(archive_kind(b"BSA"), ArchiveKind::Other);
        assert_eq!(archive_kind(b"PK\x03\x04 zip"), ArchiveKind::Other);
        assert_eq!(archive_kind(&[]), ArchiveKind::Other);
        for v in [103u32, 105] {
            let b = write_test_bsa(v, &[TestEntry { folder: "a", name: "b", data: b"", compressed: false }], false, false);
            assert_eq!(archive_kind(&b[..24]), ArchiveKind::Bsa { version: v });
        }
    }
}
