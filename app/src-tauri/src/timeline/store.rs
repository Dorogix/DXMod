//! The timeline store in `<instance>\dxmod\timeline\`:
//!
//! - `objects\<2 hex>\<30 hex>`: content-addressed objects. The name is the first 128 bits of the
//!   SHA-256 of the content; the file is one tag byte (`z` = raw deflate, `r` = stored) plus the
//!   data. Equal content is stored once. Reads check the hash, so a damaged object is reported,
//!   never used.
//! - Blobs (a profile file, the mod table): up to [`CHUNK_MIN_BLOB`] bytes one object; bigger
//!   ones are cut at line ends chosen by the content (a line whose hash ends in 8 zero bits, so
//!   the cut points move with the text, not with offsets) into chunks of ~2–64 KiB, and stored
//!   as a chunk list object (`*<hash>`). Toggling one mod in a 3 600-line `modlist.txt` adds one
//!   chunk and one small list, not a new copy of the file.
//! - `events.jsonl`: the append-only event log ([`super::model::LogRecord`] lines).
//!
//! **Crash safety** (the power went out twice on the day this was written):
//! - an object is written to `tmp\` first, flushed to disk (`sync_all`) and only then renamed
//!   into place, so an object file is either complete or absent; a leftover temp file is removed
//!   by the next GC;
//! - an event line is written with one `write_all` and flushed (`sync_data`) after the objects
//!   it names; a torn last line (no newline, NUL padding) is skipped on read and cut off before
//!   the next append, so it never swallows the next record;
//! - a rewrite of the log (retention) goes to a temp file, is flushed and renamed over the log.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::model::LogRecord;

/// Object folder.
pub const OBJECTS: &str = "objects";
/// Event log file.
pub const LOG: &str = "events.jsonl";
/// Temp files of object writes.
const TMP: &str = "tmp";
/// Blobs from this size on are chunked.
pub const CHUNK_MIN_BLOB: usize = 16 * 1024;
/// A chunk ends after a line whose FNV hash has these bits clear (~1 line in 256)...
const CHUNK_MASK: u64 = 0xFF;
/// ...once it has at least this many bytes...
const CHUNK_MIN: usize = 2 * 1024;
/// ...and always at the first line end past this size.
const CHUNK_MAX: usize = 64 * 1024;
/// Manifest format version.
pub const MANIFEST_VERSION: u32 = 1;

/// 128-bit content hash as 32 lowercase hex digits.
pub fn hash_hex(data: &[u8]) -> String {
    let d = Sha256::digest(data);
    let mut s = String::with_capacity(32);
    for b in &d[..16] {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// A snapshot id / object hash from outside (the UI): exactly 32 lowercase hex digits, so it can
/// never name a path outside the object folder.
pub fn is_hash(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn fnv(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Cuts `data` into content-defined chunks at line ends (see the module docs).
pub fn chunks(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let (mut start, mut line_start) = (0usize, 0usize);
    for (i, &b) in data.iter().enumerate() {
        let len = i + 1 - start;
        if b == b'\n' {
            let line = &data[line_start..=i];
            line_start = i + 1;
            if (len >= CHUNK_MIN && fnv(line) & CHUNK_MASK == 0) || len >= CHUNK_MAX {
                out.push(&data[start..=i]);
                start = i + 1;
            }
        } else if len >= 4 * CHUNK_MAX {
            // No line end for a long stretch (not text): a hard cut.
            out.push(&data[start..=i]);
            start = i + 1;
            line_start = start;
        }
    }
    if start < data.len() {
        out.push(&data[start..]);
    }
    out
}

fn encode(data: &[u8]) -> Vec<u8> {
    if data.len() >= 64 {
        let mut enc = DeflateEncoder::new(vec![b'z'], Compression::default());
        if enc.write_all(data).is_ok()
            && let Ok(z) = enc.finish()
            && z.len() < data.len() * 9 / 10
        {
            return z;
        }
    }
    let mut out = Vec::with_capacity(data.len() + 1);
    out.push(b'r');
    out.extend_from_slice(data);
    out
}

fn decode(raw: &[u8]) -> io::Result<Vec<u8>> {
    match raw.split_first() {
        Some((b'r', rest)) => Ok(rest.to_vec()),
        Some((b'z', rest)) => {
            let mut out = Vec::with_capacity(rest.len() * 4);
            DeflateDecoder::new(rest).read_to_end(&mut out)?;
            Ok(out)
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unknown object format",
        )),
    }
}

/// A snapshot: the profile's files and the mod table, as blob references.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub v: u32,
    pub profile: String,
    /// File name as on disk → blob reference, sorted by name.
    pub files: Vec<(String, String)>,
    /// Blob reference of the mod table; `None` when unknown (imported from an old backup).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mods: Option<String>,
    /// Only some profile files were captured (an old backup holds the lists and the game
    /// INIs, not `settings.ini`): a file missing here is "unknown", not "absent".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

impl Manifest {
    /// Every blob reference of the snapshot.
    pub fn refs(&self) -> impl Iterator<Item = &str> {
        self.files
            .iter()
            .map(|(_, r)| r.as_str())
            .chain(self.mods.as_deref())
    }
}

/// Objects written by a store call: how many and their bytes on disk (0 when all existed).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Written {
    pub objects: u64,
    pub bytes: u64,
}

impl std::ops::AddAssign for Written {
    fn add_assign(&mut self, o: Written) {
        self.objects += o.objects;
        self.bytes += o.bytes;
    }
}

/// What a GC removed and kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GcStats {
    pub removed: u64,
    pub removed_bytes: u64,
    pub kept: u64,
    pub kept_bytes: u64,
    pub temp_removed: u64,
}

/// Size of the store.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoreSize {
    pub objects: u64,
    /// Sum of the object file sizes.
    pub bytes: u64,
    /// The same, each file rounded up to a 4 KiB cluster (what NTFS allocates for a file that
    /// does not fit into its MFT record, ~700 bytes).
    pub disk_bytes: u64,
    pub log_bytes: u64,
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `data` to `path` and flushes it to disk.
fn write_synced(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut f = fs::File::create(path)?;
    f.write_all(data)?;
    f.sync_all()
}

/// Renames a file over `to` and returns only once the rename is on disk (Windows
/// `MoveFileExW` with `MOVEFILE_WRITE_THROUGH`): nothing that depends on the new name (a GC,
/// the next phase of a restore) runs before a power cut could still undo it.
pub fn durable_rename(from: &Path, to: &Path) -> io::Result<()> {
    move_through(from, to, true)
}

/// [`durable_rename`] for a folder (it must not exist at `to`).
pub fn durable_rename_dir(from: &Path, to: &Path) -> io::Result<()> {
    move_through(from, to, false)
}

#[cfg(windows)]
fn move_through(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<u16>>()
    };
    let (a, b) = (wide(from), wide(to));
    let flags = MOVEFILE_WRITE_THROUGH
        | if replace {
            MOVEFILE_REPLACE_EXISTING
        } else {
            0
        };
    // SAFETY: both strings are NUL-terminated UTF-16 buffers that outlive the call.
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), flags) } != 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    // A path the plain API cannot take (very long): the standard rename (no write-through).
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => Err(err),
    }
}

#[cfg(not(windows))]
fn move_through(from: &Path, to: &Path, _replace: bool) -> io::Result<()> {
    fs::rename(from, to)
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A temp file next to `path` (same folder, so the rename stays on one volume).
fn temp_next_to(path: &Path) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    dir.join(format!(
        ".{name}.dxmod-tmp.{}.{}",
        std::process::id(),
        TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Writes `data` to a temp file next to `path` and flushes it (removed again on an error).
fn synced_temp(path: &Path, data: &[u8]) -> io::Result<PathBuf> {
    let tmp = temp_next_to(path);
    if let Err(e) = write_synced(&tmp, data) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(tmp)
}

/// Replaces `path` with `data` crash-safely: a temp file next to it, flushed, then a
/// write-through rename. The file is always either the old or the new content.
pub fn write_durable(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = synced_temp(path, data)?;
    durable_rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Tests: a hook given the target's path.
#[cfg(test)]
pub(crate) type PathHook = Box<dyn FnOnce(&Path)>;

#[cfg(test)]
thread_local! {
    /// Tests: runs once (then is cleared) in [`write_durable_if_unchanged`] after the temp file
    /// is on disk and before the target is read for the last time — where another program's
    /// save would land.
    pub(crate) static BEFORE_LAST_CHECK: std::cell::RefCell<Option<PathHook>> =
        const { std::cell::RefCell::new(None) };
}

/// [`write_durable`] that replaces `path` only while it still holds exactly `expected`: the new
/// bytes go to a flushed temp file first (the slow part), then the target is read and compared,
/// and only then renamed over. `Ok(false)`: the file changed (or vanished) meanwhile — nothing
/// was written and the temp file is gone. The compare and the rename are microseconds apart,
/// not a flush apart; a write landing between them is not detected (Windows has no
/// compare-and-rename).
pub fn write_durable_if_unchanged(path: &Path, expected: &[u8], data: &[u8]) -> io::Result<bool> {
    let tmp = synced_temp(path, data)?;
    #[cfg(test)]
    if let Some(hook) = BEFORE_LAST_CHECK.with(|h| h.borrow_mut().take()) {
        hook(path);
    }
    let unchanged = match fs::read(path) {
        Ok(now) => now == expected,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    };
    if !unchanged {
        let _ = fs::remove_file(&tmp);
        return Ok(false);
    }
    durable_rename(&tmp, path)
        .map(|()| true)
        .inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
}

/// Sets an object's modification time to now (git's «freshen»): a reused object then counts as
/// young for a GC, like a new one.
fn freshen(path: &Path) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .open(path)?
        .set_modified(SystemTime::now())
}

/// The store of one instance.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// `root` = `<instance>\dxmod\timeline` (created on the first write).
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn log_path(&self) -> PathBuf {
        self.root.join(LOG)
    }

    fn object_path(&self, h: &str) -> PathBuf {
        self.root.join(OBJECTS).join(&h[..2]).join(&h[2..])
    }

    /// Stores one object (deduplicated by content). Returns its hash.
    ///
    /// An existing object is reused only when its content checks out (the same bytes, or a
    /// readable object with this hash); a damaged one is written again. A reused object gets a
    /// fresh modification time: it may be garbage nothing names yet (an INI's «before» copy
    /// equal to an object of a dropped snapshot), and a GC running before the event that names
    /// it is recorded removes only objects older than its `min_age`.
    pub fn put_object(&self, data: &[u8]) -> io::Result<(String, Written)> {
        let h = hash_hex(data);
        let path = self.object_path(&h);
        let enc = encode(data);
        if let Ok(existing) = fs::read(&path) {
            let sound = existing == enc || decode(&existing).is_ok_and(|d| hash_hex(&d) == h);
            // Not freshened (a read-only file…): written again below, which makes it new too.
            if sound && freshen(&path).is_ok() {
                return Ok((h, Written::default()));
            }
        }
        let tmp_dir = self.root.join(TMP);
        fs::create_dir_all(&tmp_dir)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = tmp_dir.join(format!(
            "{h}.{}.{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        if let Err(e) = write_synced(&tmp, &enc) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        match durable_rename(&tmp, &path) {
            Ok(()) => Ok((
                h,
                Written {
                    objects: 1,
                    bytes: enc.len() as u64,
                },
            )),
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                if path.is_file() {
                    Ok((h, Written::default())) // another writer put the same object
                } else {
                    Err(e)
                }
            }
        }
    }

    /// Reads an object and checks its hash.
    pub fn get_object(&self, h: &str) -> io::Result<Vec<u8>> {
        if !is_hash(h) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("bad object id {h:?}"),
            ));
        }
        let data = decode(&fs::read(self.object_path(h))?)?;
        if hash_hex(&data) != h {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("object {h} is damaged"),
            ));
        }
        Ok(data)
    }

    /// Stores a blob: one object, or chunks plus a chunk list (`*<hash>`).
    pub fn put_blob(&self, data: &[u8]) -> io::Result<(String, Written)> {
        if data.len() < CHUNK_MIN_BLOB {
            return self.put_object(data);
        }
        let mut written = Written::default();
        let mut list = String::new();
        for c in chunks(data) {
            let (h, w) = self.put_object(c)?;
            written += w;
            list.push_str(&h);
            list.push('\n');
        }
        let (h, w) = self.put_object(list.as_bytes())?;
        written += w;
        Ok((format!("*{h}"), written))
    }

    /// Reads a blob back.
    pub fn get_blob(&self, r: &str) -> io::Result<Vec<u8>> {
        match r.strip_prefix('*') {
            None => self.get_object(r),
            Some(list) => {
                let list = self.get_object(list)?;
                let mut out = Vec::new();
                for h in String::from_utf8_lossy(&list)
                    .lines()
                    .filter(|l| !l.is_empty())
                {
                    out.extend_from_slice(&self.get_object(h)?);
                }
                Ok(out)
            }
        }
    }

    /// The objects a blob reference uses (GC).
    pub fn blob_objects(&self, r: &str) -> io::Result<Vec<String>> {
        match r.strip_prefix('*') {
            None => Ok(vec![r.to_string()]),
            Some(list) => {
                let data = self.get_object(list)?;
                let mut out = vec![list.to_string()];
                out.extend(
                    String::from_utf8_lossy(&data)
                        .lines()
                        .filter(|l| !l.is_empty())
                        .map(str::to_string),
                );
                Ok(out)
            }
        }
    }

    /// Stores a manifest; its hash is the snapshot id.
    pub fn put_manifest(&self, m: &Manifest) -> io::Result<(String, Written)> {
        let data = serde_json::to_vec(m).map_err(io::Error::other)?;
        self.put_object(&data)
    }

    pub fn get_manifest(&self, id: &str) -> io::Result<Manifest> {
        let data = self.get_object(id)?;
        serde_json::from_slice(&data).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    // ------------------------------------------------------------------ event log

    /// Appends one record (after cutting off a torn last line) and flushes it to disk.
    pub fn append(&self, rec: &LogRecord) -> io::Result<()> {
        let mut line = serde_json::to_vec(rec).map_err(io::Error::other)?;
        line.push(b'\n');
        fs::create_dir_all(&self.root)?;
        let mut f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.log_path())?;
        let len = f.metadata()?.len();
        let keep = complete_len(&mut f, len)?;
        if keep != len {
            f.set_len(keep)?;
        }
        f.seek(SeekFrom::Start(keep))?;
        f.write_all(&line)?;
        f.sync_data()
    }

    /// All readable records in log order, and how many lines were skipped (torn or unknown).
    pub fn read_log(&self) -> io::Result<(Vec<LogRecord>, usize)> {
        let data = match fs::read(self.log_path()) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        let mut skipped = 0usize;
        for line in data.split(|&b| b == b'\n') {
            let line = trim_line(line);
            if line.is_empty() {
                continue;
            }
            match serde_json::from_slice::<LogRecord>(line) {
                Ok(r) => out.push(r),
                Err(_) => skipped += 1,
            }
        }
        Ok((out, skipped))
    }

    /// Size and modification time of the log (to notice a change by another process).
    pub fn log_stamp(&self) -> Option<(u64, SystemTime)> {
        let m = fs::metadata(self.log_path()).ok()?;
        Some((m.len(), m.modified().ok()?))
    }

    /// Replaces the log with `records` (temp file, flush, rename).
    pub fn rewrite_log(&self, records: &[LogRecord]) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        let mut data = Vec::new();
        for r in records {
            data.extend_from_slice(&serde_json::to_vec(r).map_err(io::Error::other)?);
            data.push(b'\n');
        }
        let tmp = self.root.join(format!("{LOG}.tmp"));
        if let Err(e) = write_synced(&tmp, &data) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        // Durable before anything relies on it: GC deletes only after this returns.
        durable_rename(&tmp, &self.log_path()).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }

    // ------------------------------------------------------------------------ GC

    /// Removes every object not used by the snapshots `live` (and temp files), each only when it
    /// is at least `min_age` old (an object written just now may belong to an event that is
    /// being recorded). Stops without removing anything when a live snapshot cannot be read
    /// completely: its objects must not be taken for garbage.
    ///
    /// Power-cut safe by order: the caller makes the log that names `live` durable first
    /// ([`Store::rewrite_log`]), so an interrupted GC has only removed objects nothing names.
    pub fn gc(&self, live: &[String], min_age: Duration) -> io::Result<GcStats> {
        self.gc_with(live, min_age, &mut || {})
    }

    /// [`Store::gc`] that also keeps the blobs `blobs` (the before / after copies of edited INIs
    /// named by kept events). A blob that cannot be read stops the GC like a snapshot does.
    pub fn gc_keeping(&self, live: &[String], blobs: &[String], min_age: Duration) -> io::Result<GcStats> {
        self.gc_full(live, blobs, min_age, &mut || {})
    }

    /// [`Store::gc`] calling `removed` after each object removed (tests interrupt it there).
    pub(crate) fn gc_with(
        &self,
        live: &[String],
        min_age: Duration,
        removed: &mut dyn FnMut(),
    ) -> io::Result<GcStats> {
        self.gc_full(live, &[], min_age, removed)
    }

    fn gc_full(
        &self,
        live: &[String],
        blobs: &[String],
        min_age: Duration,
        removed: &mut dyn FnMut(),
    ) -> io::Result<GcStats> {
        let mut keep: HashSet<String> = HashSet::new();
        for id in live {
            keep.insert(id.clone());
            let m = self.get_manifest(id)?;
            for r in m.refs() {
                keep.extend(self.blob_objects(r)?);
            }
        }
        for r in blobs {
            keep.extend(self.blob_objects(r)?);
        }
        let now = SystemTime::now();
        let old = |p: &Path| {
            fs::metadata(p)
                .and_then(|m| m.modified())
                .map(|t| now.duration_since(t).unwrap_or_default() >= min_age)
                .unwrap_or(false)
        };
        let mut st = GcStats::default();
        if let Ok(rd) = fs::read_dir(self.root.join(OBJECTS)) {
            for d in rd.flatten() {
                let prefix = d.file_name().to_string_lossy().into_owned();
                let Ok(files) = fs::read_dir(d.path()) else {
                    continue;
                };
                for f in files.flatten() {
                    let h = format!("{prefix}{}", f.file_name().to_string_lossy());
                    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
                    if keep.contains(&h) || !old(&f.path()) {
                        st.kept += 1;
                        st.kept_bytes += size;
                    } else if fs::remove_file(f.path()).is_ok() {
                        st.removed += 1;
                        st.removed_bytes += size;
                        removed();
                    }
                }
                let _ = fs::remove_dir(d.path()); // only when empty
            }
        }
        if let Ok(rd) = fs::read_dir(self.root.join(TMP)) {
            for f in rd.flatten() {
                if old(&f.path()) && fs::remove_file(f.path()).is_ok() {
                    st.temp_removed += 1;
                }
            }
        }
        Ok(st)
    }

    /// Object count and sizes.
    pub fn size(&self) -> StoreSize {
        let mut s = StoreSize {
            log_bytes: fs::metadata(self.log_path()).map(|m| m.len()).unwrap_or(0),
            ..StoreSize::default()
        };
        if let Ok(rd) = fs::read_dir(self.root.join(OBJECTS)) {
            for d in rd.flatten() {
                let Ok(files) = fs::read_dir(d.path()) else {
                    continue;
                };
                for f in files.flatten() {
                    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
                    s.objects += 1;
                    s.bytes += len;
                    s.disk_bytes += len.div_ceil(4096) * 4096;
                }
            }
        }
        s
    }
}

/// Bytes of the log up to and including its last newline (a torn tail is not part of it).
fn complete_len(f: &mut fs::File, len: u64) -> io::Result<u64> {
    if len == 0 {
        return Ok(0);
    }
    let mut pos = len;
    let mut buf = vec![0u8; 64 * 1024];
    while pos > 0 {
        let n = buf.len().min(pos as usize);
        f.seek(SeekFrom::Start(pos - n as u64))?;
        f.read_exact(&mut buf[..n])?;
        if let Some(i) = buf[..n].iter().rposition(|&b| b == b'\n') {
            return Ok(pos - n as u64 + i as u64 + 1);
        }
        pos -= n as u64;
    }
    Ok(0)
}

fn trim_line(line: &[u8]) -> &[u8] {
    let is_pad = |b: &u8| matches!(*b, b'\r' | b' ' | b'\t' | 0);
    let start = line.iter().position(|b| !is_pad(b)).unwrap_or(line.len());
    let end = line
        .iter()
        .rposition(|b| !is_pad(b))
        .map_or(start, |i| i + 1);
    &line[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::TimelineEventKind;
    use crate::timeline::model::EventRec;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dxmod-tl-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn ev(id: &str) -> LogRecord {
        LogRecord::Event(EventRec {
            id: id.into(),
            ms: 1,
            at: "2026-11-15T10:00:00+02:00".into(),
            kind: TimelineEventKind::Manual,
            title: "Снимок вручную".into(),
            detail: None,
            profile: "Default".into(),
            snapshot: None,
            game: None,
            pinned: false,
            label: None,
            source: None,
            regen: None,
            file_edits: Vec::new(),
        })
    }

    fn modlist(n: usize, flip: Option<usize>) -> Vec<u8> {
        let mut s = String::from("# This file was automatically generated by Mod Organizer.\r\n");
        for i in 0..n {
            let on = if Some(i) == flip { '-' } else { '+' };
            s.push_str(&format!("{on}Some Mod Number {i:04} - Long Name SE\r\n"));
        }
        s.into_bytes()
    }

    #[test]
    fn objects_are_deduplicated_compressed_and_checked() {
        let d = scratch("dedupe");
        let st = Store::new(d.join("timeline"));
        let text = "abc ".repeat(1000);
        let (h1, w1) = st.put_object(text.as_bytes()).unwrap();
        let (h2, w2) = st.put_object(text.as_bytes()).unwrap();
        assert_eq!(h1, h2);
        assert_eq!(w1.objects, 1);
        assert!(w1.bytes < 200, "compressed: {} bytes", w1.bytes);
        assert_eq!(w2, Written::default(), "stored once");
        assert_eq!(st.get_object(&h1).unwrap(), text.as_bytes());
        // A small or incompressible object is stored raw.
        let (h3, _) = st.put_object(b"x").unwrap();
        assert_eq!(st.get_object(&h3).unwrap(), b"x");
        // A damaged object is refused, never used.
        let p = st.object_path(&h1);
        let mut raw = fs::read(&p).unwrap();
        raw[0] = b'r';
        fs::write(&p, &raw).unwrap();
        assert!(st.get_object(&h1).is_err());
        // Storing the same content again repairs it (never reused by name only).
        let (h1b, w) = st.put_object(text.as_bytes()).unwrap();
        assert_eq!((h1b.as_str(), w.objects), (h1.as_str(), 1));
        assert_eq!(st.get_object(&h1).unwrap(), text.as_bytes());
        // A truncated object (a power cut on a disk that lied about its flush) too.
        fs::write(&p, &raw[..raw.len() / 2]).unwrap();
        assert!(st.get_object(&h1).is_err());
        assert_eq!(st.put_object(text.as_bytes()).unwrap().1.objects, 1);
        assert_eq!(st.get_object(&h1).unwrap(), text.as_bytes());
        assert!(st.get_object("../../evil").is_err(), "ids are checked");
        assert!(!is_hash("ABCDEF0123456789abcdef0123456789"));
        assert!(is_hash(&h3));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn chunked_blobs_share_unchanged_chunks() {
        let d = scratch("chunks");
        let st = Store::new(d.join("timeline"));
        let a = modlist(3600, None);
        let b = modlist(3600, Some(1800));
        let (ra, wa) = st.put_blob(&a).unwrap();
        assert!(ra.starts_with('*'), "{ra}");
        assert_eq!(st.get_blob(&ra).unwrap(), a);
        let (rb, wb) = st.put_blob(&b).unwrap();
        assert_eq!(st.get_blob(&rb).unwrap(), b);
        // One line changed: one new chunk + one new list, a fraction of the first store.
        assert_eq!(wb.objects, 2, "{wb:?} after {wa:?}");
        assert!(wb.bytes * 3 < wa.bytes, "{wb:?} vs {wa:?}");
        // Boundaries are content-defined: an inserted line near the top changes 1-2 chunks.
        let mut c = b"+Inserted Mod\r\n".to_vec();
        c.extend_from_slice(&a);
        let (_, wc) = st.put_blob(&c).unwrap();
        assert!(wc.objects <= 3, "{wc:?}");
        // Chunks cover the data exactly.
        let parts = chunks(&a);
        assert!(parts.len() > 3);
        assert_eq!(parts.concat(), a);
        assert!(chunks(b"").is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_torn_log_tail_is_skipped_and_cut_before_the_next_append() {
        let d = scratch("torn");
        let st = Store::new(d.join("timeline"));
        st.append(&ev("a")).unwrap();
        st.append(&ev("b")).unwrap();
        // Power loss in the middle of the third line, NUL padding after it.
        let mut f = OpenOptions::new().append(true).open(st.log_path()).unwrap();
        f.write_all(br#"{"t":"ev","id":"c","ms":1,"at":"#).unwrap();
        f.write_all(&[0u8; 37]).unwrap();
        drop(f);
        let (recs, skipped) = st.read_log().unwrap();
        assert_eq!(recs.len(), 2);
        assert_eq!(skipped, 1);
        // The next append does not glue onto the torn line.
        st.append(&ev("d")).unwrap();
        let (recs, skipped) = st.read_log().unwrap();
        assert_eq!(skipped, 0, "the torn tail was cut off");
        let ids: Vec<String> = super::super::model::fold(recs)
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(ids, ["a", "b", "d"]);
        // A log of garbage only.
        fs::write(st.log_path(), b"\0\0\0garbage").unwrap();
        assert_eq!(st.read_log().unwrap().0.len(), 0);
        st.append(&ev("e")).unwrap();
        assert_eq!(st.read_log().unwrap(), (vec![ev("e")], 0));
        // Rewrite replaces the file whole.
        st.rewrite_log(&[ev("x"), ev("y")]).unwrap();
        assert_eq!(st.read_log().unwrap().0, vec![ev("x"), ev("y")]);
        assert!(!st.root().join(format!("{LOG}.tmp")).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn gc_keeps_live_snapshots_and_removes_the_rest() {
        let d = scratch("gc");
        let st = Store::new(d.join("timeline"));
        let snap = |text: &[u8]| {
            let (r, _) = st.put_blob(text).unwrap();
            let m = Manifest {
                v: MANIFEST_VERSION,
                profile: "Default".into(),
                files: vec![("modlist.txt".into(), r)],
                mods: None,
                partial: false,
            };
            st.put_manifest(&m).unwrap().0
        };
        let a = snap(&modlist(3000, None));
        let b = snap(&modlist(3000, Some(7)));
        let before = st.size();
        // A temp file left by a crash.
        fs::write(st.root().join(TMP).join("leftover.tmp"), b"x").unwrap();
        // Young objects are never removed.
        let young = st
            .gc(std::slice::from_ref(&a), Duration::from_secs(3600))
            .unwrap();
        assert_eq!(young.removed, 0);
        let gc = st.gc(std::slice::from_ref(&a), Duration::ZERO).unwrap();
        assert_eq!(gc.temp_removed, 1);
        assert!(
            gc.removed >= 3,
            "b's manifest, list and changed chunk: {gc:?}"
        );
        assert_eq!(st.size().objects, before.objects - gc.removed);
        let m = st.get_manifest(&a).unwrap();
        assert_eq!(st.get_blob(&m.files[0].1).unwrap(), modlist(3000, None));
        assert!(st.get_manifest(&b).is_err(), "b was garbage");
        // A live snapshot that cannot be read stops the GC.
        assert!(st.gc(&[b], Duration::ZERO).is_err());
        assert_eq!(st.size().objects, gc.kept);
        let _ = fs::remove_dir_all(&d);
    }

    /// The object a store call reuses is as young as a new one: a GC between `put_blob` and the
    /// event that names it (an INI's «before» copy equal to old garbage) keeps it.
    #[test]
    fn a_reused_object_is_freshened_so_gc_keeps_it() {
        let d = scratch("freshen");
        let st = Store::new(d.join("timeline"));
        let age = |h: &str| {
            fs::metadata(st.object_path(h))
                .unwrap()
                .modified()
                .unwrap()
                .elapsed()
                .unwrap_or_default()
        };
        let make_old = |h: &str| {
            let old = SystemTime::now() - Duration::from_secs(3 * 3600);
            OpenOptions::new()
                .write(true)
                .open(st.object_path(h))
                .unwrap()
                .set_modified(old)
                .unwrap();
        };
        let (reused, _) = st.put_object(b"[Display]\r\nfGamma=1.0\r\n").unwrap();
        let (garbage, _) = st.put_object(b"not named by anything").unwrap();
        make_old(&reused);
        make_old(&garbage);
        assert!(age(&reused) >= Duration::from_secs(3600));
        // Stored again (deduplicated: nothing written), and so made young.
        let (again, w) = st.put_object(b"[Display]\r\nfGamma=1.0\r\n").unwrap();
        assert_eq!((again.as_str(), w), (reused.as_str(), Written::default()));
        assert!(age(&reused) < Duration::from_secs(600), "{:?}", age(&reused));
        // The GC (one hour like the app's) before any event names it: kept; the old one goes.
        let gc = st.gc(&[], Duration::from_secs(3600)).unwrap();
        assert_eq!(gc.removed, 1, "{gc:?}");
        assert_eq!(st.get_object(&reused).unwrap(), b"[Display]\r\nfGamma=1.0\r\n");
        assert!(st.get_object(&garbage).is_err());
        // A chunked blob: its list and every chunk are freshened.
        let big = modlist(3000, None);
        let (r, _) = st.put_blob(&big).unwrap();
        let objs = st.blob_objects(&r).unwrap();
        for h in &objs {
            make_old(h);
        }
        st.put_blob(&big).unwrap();
        assert!(objs.iter().all(|h| age(h) < Duration::from_secs(600)));
        assert_eq!(st.gc(&[], Duration::from_secs(3600)).unwrap().removed, 0);
        let _ = fs::remove_dir_all(&d);
    }

    /// The compare-then-rename write: written while the file holds what was read; refused with
    /// nothing written (and no temp file left) when another program saved it in the meantime —
    /// even after the slow part (the temp file's flush) — or when it vanished.
    #[test]
    fn write_if_unchanged_never_overwrites_a_save_made_meanwhile() {
        let d = scratch("if-unchanged");
        let p = d.join("Skyrim.ini");
        fs::write(&p, b"[Display]\r\nfGamma=1.0\r\n").unwrap();
        assert!(write_durable_if_unchanged(&p, b"[Display]\r\nfGamma=1.0\r\n", b"[Display]\r\nfGamma=1.2\r\n").unwrap());
        assert_eq!(fs::read(&p).unwrap(), b"[Display]\r\nfGamma=1.2\r\n");
        // Another editor saves after DXMod's temp file is on disk.
        BEFORE_LAST_CHECK.with(|h| {
            *h.borrow_mut() = Some(Box::new(|path: &Path| fs::write(path, b"[Display]\r\nfGamma=2.0\r\n").unwrap()));
        });
        assert!(!write_durable_if_unchanged(&p, b"[Display]\r\nfGamma=1.2\r\n", b"[Display]\r\nfGamma=1.5\r\n").unwrap());
        assert_eq!(fs::read(&p).unwrap(), b"[Display]\r\nfGamma=2.0\r\n", "their save stays");
        assert!(BEFORE_LAST_CHECK.with(|h| h.borrow().is_none()), "the hook runs once");
        // A wrong expectation, and a file that is gone: nothing written either.
        assert!(!write_durable_if_unchanged(&p, b"other", b"x").unwrap());
        assert!(!write_durable_if_unchanged(&d.join("gone.ini"), b"", b"x").unwrap());
        assert!(!d.join("gone.ini").exists());
        let left: Vec<String> = fs::read_dir(&d)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["Skyrim.ini"], "no temp file left");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_power_cut_in_the_middle_of_gc_loses_no_named_object() {
        let d = scratch("gc-cut");
        let st = Store::new(d.join("timeline"));
        let snap = |text: &[u8]| {
            let (r, _) = st.put_blob(text).unwrap();
            let m = Manifest {
                v: MANIFEST_VERSION,
                profile: "Default".into(),
                files: vec![("modlist.txt".into(), r)],
                mods: None,
                partial: false,
            };
            st.put_manifest(&m).unwrap().0
        };
        let ids: Vec<String> = (0..6)
            .map(|k| snap(&modlist(2000, Some(k * 300))))
            .collect();
        // Retention keeps every other snapshot: the shortened log is durable first...
        let keep: Vec<String> = ids.iter().step_by(2).cloned().collect();
        st.rewrite_log(&[ev("kept")]).unwrap();
        // ...then GC dies after its first removal (a power cut).
        let mut n = 0;
        let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            st.gc_with(&keep, Duration::ZERO, &mut || {
                n += 1;
                if n == 1 {
                    panic!("power cut");
                }
            })
        }));
        assert!(cut.is_err());
        // Every kept snapshot is whole; the log is the new one; the next GC finishes the job.
        for id in &keep {
            let m = st.get_manifest(id).unwrap();
            assert!(st.get_blob(&m.files[0].1).is_ok(), "{id}");
        }
        assert_eq!(st.read_log().unwrap().0, vec![ev("kept")]);
        let rest = st.gc(&keep, Duration::ZERO).unwrap();
        assert!(rest.removed > 0);
        for id in &keep {
            assert!(st.get_manifest(id).is_ok());
        }
        let _ = fs::remove_dir_all(&d);
    }
}
