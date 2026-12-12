//! Extraction of archive entries into a folder («Распаковать», design note §3.3): every file is
//! created with `create_new` (a name that exists is skipped and reported, never overwritten,
//! so no write ever goes through a hard link), entries are read in offset order by a few worker
//! threads with one handle each, the path of an entry comes from the directory and is checked
//! before anything is written (`..`, drive letters, device names, characters Windows refuses),
//! two names that differ only by case are written once. Cancellable between entries and inside
//! big ones; the caller removes what [`ExtractReport::created`] lists when it gives up.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::{ArchiveFile, BsaDirectory};

/// Skipped files listed at most (the count is exact).
pub const MAX_SKIPPED: usize = 500;
/// Paths this long or longer are written (with the `\\?\` form) but the game cannot read them.
pub const GAME_MAX_PATH: usize = 260;

/// What to extract.
pub struct ExtractRequest<'a> {
    pub archive: &'a Path,
    pub dir: &'a BsaDirectory,
    /// Indices into `dir.entries` (out-of-range ones are ignored).
    pub entries: &'a [u32],
    /// An existing folder: entry `textures\a.dds` goes to `<dest>\textures\a.dds`.
    pub dest: &'a Path,
    /// Worker threads (1–16).
    pub threads: usize,
    pub cancel: &'a AtomicBool,
    /// `(files done, bytes written)`; called often, the caller throttles.
    pub progress: &'a (dyn Fn(u64, u64) + Sync),
}

/// What [`extract`] did.
#[derive(Debug, Default)]
pub struct ExtractReport {
    pub files: u64,
    pub bytes: u64,
    /// `(path in the archive, Russian reason)`, at most [`MAX_SKIPPED`].
    pub skipped: Vec<(String, String)>,
    pub skipped_total: u64,
    /// Every file this run created (complete or not), for a cleanup.
    pub created: Vec<PathBuf>,
    /// Written files whose full path is [`GAME_MAX_PATH`] characters or longer.
    pub long_paths: u64,
    pub cancelled: bool,
    /// A reason that stopped the whole run (the archive cannot be opened, the disk is full).
    pub fatal: Option<String>,
}

/// Device names Windows reserves in every folder (with any extension): `COM0`–`COM9` and
/// `LPT0`–`LPT9` including the superscript digits ¹ ² ³, and the console's `CONIN$` / `CONOUT$`.
const RESERVED: [&str; 32] = [
    "con", "prn", "aux", "nul", "conin$", "conout$", "com0", "com1", "com2", "com3", "com4", "com5", "com6", "com7",
    "com8", "com9", "com¹", "com²", "com³", "lpt0", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8",
    "lpt9", "lpt¹", "lpt²", "lpt³",
];

/// A relative path from an archive's directory made safe to create below a folder: `\` or `/`
/// separated, no empty, `.` or `..` component, no drive or stream (`:`), no character Windows
/// refuses, no trailing dot or space, no device name. `Err` is a Russian reason.
pub fn safe_rel_path(path: &str) -> Result<PathBuf, &'static str> {
    let mut out = PathBuf::new();
    let parts: Vec<&str> = path.split(['\\', '/']).collect();
    let last = parts.len().saturating_sub(1);
    for (i, c) in parts.iter().enumerate() {
        if c.is_empty() {
            if i == 0 || i == last {
                return Err("пустое имя в пути");
            }
            continue;
        }
        if *c == "." || *c == ".." {
            return Err("путь выходит за пределы папки");
        }
        if c.contains(':') {
            return Err("в имени двоеточие (диск или поток)");
        }
        if c.chars().any(|ch| (ch as u32) < 0x20 || "<>\"|?*".contains(ch)) {
            return Err("в имени символы, которые Windows не разрешает");
        }
        if c.ends_with('.') || c.ends_with(' ') {
            return Err("имя кончается точкой или пробелом");
        }
        let stem = c.split('.').next().unwrap_or(c).trim_end().to_ascii_lowercase();
        if RESERVED.contains(&stem.as_str()) {
            return Err("зарезервированное имя Windows");
        }
        out.push(c);
    }
    if out.as_os_str().is_empty() {
        return Err("пустой путь");
    }
    Ok(out)
}

/// The disk is full (Windows `ERROR_DISK_FULL`, `ERROR_HANDLE_DISK_FULL`; `ENOSPC`).
fn disk_full(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(112) | Some(39) | Some(28)) || e.kind() == std::io::ErrorKind::StorageFull
}

struct Shared {
    skipped: Mutex<(Vec<(String, String)>, u64)>,
    created: Mutex<Vec<PathBuf>>,
    files: AtomicU64,
    bytes: AtomicU64,
    long_paths: AtomicU64,
    stop: AtomicBool,
    fatal: Mutex<Option<String>>,
}

impl Shared {
    fn skip(&self, path: &str, reason: String) {
        let mut s = self.skipped.lock().unwrap_or_else(|e| e.into_inner());
        if s.0.len() < MAX_SKIPPED {
            s.0.push((path.to_string(), reason));
        }
        s.1 += 1;
    }

    fn fatal(&self, reason: String) {
        let mut f = self.fatal.lock().unwrap_or_else(|e| e.into_inner());
        if f.is_none() {
            *f = Some(reason);
        }
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Extracts `req.entries` (see the module docs).
pub fn extract(req: &ExtractRequest) -> ExtractReport {
    let dir = req.dir;
    let shared = Shared {
        skipped: Mutex::new((Vec::new(), 0)),
        created: Mutex::new(Vec::new()),
        files: AtomicU64::new(0),
        bytes: AtomicU64::new(0),
        long_paths: AtomicU64::new(0),
        stop: AtomicBool::new(false),
        fatal: Mutex::new(None),
    };
    // 1. Targets: valid, once per name (case-insensitive), in offset order.
    let mut seen: HashSet<String> = HashSet::new();
    let mut jobs: Vec<(u32, PathBuf, String)> = Vec::with_capacity(req.entries.len());
    let mut unique: HashSet<u32> = HashSet::new();
    for &i in req.entries {
        let Some(e) = dir.entries.get(i as usize) else { continue };
        if !unique.insert(i) {
            continue;
        }
        let p = dir.path(e);
        match safe_rel_path(&p) {
            Ok(rel) => {
                if !seen.insert(p.to_lowercase()) {
                    shared.skip(&p, "такое имя уже есть в архиве (отличается только регистром букв)".into());
                    continue;
                }
                jobs.push((i, req.dest.join(rel), p));
            }
            Err(why) => shared.skip(&p, format!("недопустимое имя для Windows: {why}")),
        }
    }
    jobs.sort_by_key(|(i, ..)| dir.entries.get(*i as usize).map_or(0, |e| e.offset));
    // 2. Folders.
    let mut folders: Vec<&Path> = jobs.iter().filter_map(|(_, t, _)| t.parent()).collect();
    folders.sort();
    folders.dedup();
    let mut bad_folders: HashSet<PathBuf> = HashSet::new();
    for f in folders {
        if let Err(e) = std::fs::create_dir_all(f) {
            if disk_full(&e) {
                shared.fatal(format!("на диске кончилось место ({e})"));
                break;
            }
            bad_folders.insert(f.to_path_buf());
        }
    }
    // 3. Workers.
    let next = AtomicUsize::new(0);
    let threads = req.threads.clamp(1, 16).min(jobs.len().max(1));
    // Contiguous runs of the offset order, a few per worker: each worker reads its own part of
    // the archive front to back and writes into other folders than the rest (files created in
    // one folder at once by several threads wait for each other on NTFS).
    let chunk = jobs.len().div_ceil(threads * 4).max(16);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let file = match ArchiveFile::open(req.archive) {
                    Ok(f) => Arc::new(f),
                    Err(e) => {
                        let why = if matches!(e.raw_os_error(), Some(32) | Some(33)) {
                            "архив занят другой программой".to_string()
                        } else {
                            format!("архив не открывается: {e}")
                        };
                        shared.fatal(why);
                        return;
                    }
                };
                let mut buf = vec![0u8; 256 << 10];
                loop {
                    let start = next.fetch_add(chunk, Ordering::SeqCst);
                    if start >= jobs.len() {
                        break;
                    }
                    for (i, target, p) in &jobs[start..(start + chunk).min(jobs.len())] {
                        if req.cancel.load(Ordering::Relaxed) || shared.stop.load(Ordering::Relaxed) {
                            return;
                        }
                        if target.parent().is_some_and(|f| bad_folders.contains(f)) {
                            shared.skip(p, "не удалось создать папку".into());
                            continue;
                        }
                        let Some(e) = dir.entries.get(*i as usize) else { continue };
                        one_file(req, &shared, &file, dir, e, target, p, &mut buf);
                        (req.progress)(shared.files.load(Ordering::Relaxed), shared.bytes.load(Ordering::Relaxed));
                    }
                }
            });
        }
    });
    let (skipped, skipped_total) = shared.skipped.into_inner().unwrap_or_else(|e| e.into_inner());
    ExtractReport {
        files: shared.files.load(Ordering::SeqCst),
        bytes: shared.bytes.load(Ordering::SeqCst),
        skipped,
        skipped_total,
        created: shared.created.into_inner().unwrap_or_else(|e| e.into_inner()),
        long_paths: shared.long_paths.load(Ordering::SeqCst),
        cancelled: req.cancel.load(Ordering::SeqCst),
        fatal: shared.fatal.into_inner().unwrap_or_else(|e| e.into_inner()),
    }
}

#[allow(clippy::too_many_arguments)]
fn one_file(
    req: &ExtractRequest,
    shared: &Shared,
    file: &Arc<ArchiveFile>,
    dir: &BsaDirectory,
    e: &super::BsaEntry,
    target: &Path,
    p: &str,
    buf: &mut [u8],
) {
    let mut r = match file.entry(dir, e) {
        Ok(r) => r,
        Err(m) => {
            shared.skip(p, format!("не распаковывается: {m}"));
            return;
        }
    };
    let out = match std::fs::OpenOptions::new().write(true).create_new(true).open(target) {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            shared.skip(p, "файл с таким именем уже есть — не перезаписан".into());
            return;
        }
        Err(err) => {
            if disk_full(&err) {
                shared.fatal(format!("на диске кончилось место ({err})"));
            }
            shared.skip(p, format!("файл не создаётся: {err}"));
            return;
        }
    };
    shared
        .created
        .lock()
        .unwrap_or_else(|x| x.into_inner())
        .push(target.to_path_buf());
    let mut w = std::io::BufWriter::with_capacity(256 << 10, out);
    let declared = r.unpacked_size;
    let limit = if e.compressed { declared.saturating_add(1 << 20) } else { declared };
    let mut got = 0u64;
    let failure: Option<String> = loop {
        if req.cancel.load(Ordering::Relaxed) || shared.stop.load(Ordering::Relaxed) {
            break Some("остановлено".into());
        }
        let n = match r.read(buf) {
            Ok(0) => break None,
            Ok(n) => n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => break Some(format!("не распаковывается: {err}")),
        };
        got += n as u64;
        if got > limit {
            break Some("распаковывается больше, чем записано в архиве".into());
        }
        if let Err(err) = w.write_all(&buf[..n]) {
            if disk_full(&err) {
                shared.fatal(format!("на диске кончилось место ({err})"));
            }
            break Some(format!("не записывается: {err}"));
        }
    };
    let failure = failure.or_else(|| {
        (e.compressed && got != declared)
            .then(|| format!("распаковывается в {got} байт, а в архиве записано {declared}"))
    });
    let flushed = w.flush().map_err(|err| {
        if disk_full(&err) {
            shared.fatal(format!("на диске кончилось место ({err})"));
        }
        format!("не записывается: {err}")
    });
    drop(w);
    match failure.or(flushed.err()) {
        None => {
            shared.files.fetch_add(1, Ordering::Relaxed);
            shared.bytes.fetch_add(got, Ordering::Relaxed);
            if target.to_string_lossy().chars().count() >= GAME_MAX_PATH {
                shared.long_paths.fetch_add(1, Ordering::Relaxed);
            }
        }
        Some(why) => {
            // Ours (created a moment ago): an incomplete file never stays.
            if std::fs::remove_file(target).is_ok() {
                let mut c = shared.created.lock().unwrap_or_else(|x| x.into_inner());
                if let Some(k) = c.iter().rposition(|x| x == target) {
                    c.swap_remove(k);
                }
            }
            if why != "остановлено" {
                shared.skip(p, why);
            }
        }
    }
}

/// Removes the files a run created and then the folders below `root` that became empty
/// (never `root` itself, never a folder that still holds anything).
pub fn remove_created(root: &Path, created: &[PathBuf]) {
    let mut dirs: HashSet<PathBuf> = HashSet::new();
    for f in created {
        let _ = std::fs::remove_file(f);
        let mut d = f.parent();
        while let Some(x) = d {
            if x == root || !x.starts_with(root) {
                break;
            }
            dirs.insert(x.to_path_buf());
            d = x.parent();
        }
    }
    let mut dirs: Vec<PathBuf> = dirs.into_iter().collect();
    // Deepest first.
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let _ = std::fs::remove_dir(&d);
    }
}

/// Removes the empty folders below `root`, deepest first, then `root` itself when it became
/// empty — for a folder a run created (the extraction makes every target folder before the
/// first file). Only `remove_dir`, so a folder that still holds anything stays; symlinks and
/// junctions are never walked into, and a folder holding one is not empty.
pub fn remove_empty_tree(root: &Path) {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            // `file_type` does not follow links: a symlink or junction is never `is_dir`.
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(e.path());
            }
        }
        dirs.push(d);
    }
    // Deepest first (`root` last).
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let _ = std::fs::remove_dir(&d);
    }
}

/// The unpacked sizes of entries (0 for those that cannot be read), summed: one shared handle,
/// offset order, a few threads (a cold archive answers its many small reads faster in parallel;
/// plain entries without embedded names need no read at all).
pub fn unpacked_total(archive: &Path, dir: &BsaDirectory, entries: &[u32]) -> Result<u64, String> {
    let file = ArchiveFile::open(archive).map_err(|e| e.to_string())?;
    let mut sorted: Vec<&super::BsaEntry> = entries.iter().filter_map(|&i| dir.entries.get(i as usize)).collect();
    sorted.sort_by_key(|e| e.offset);
    let chunk = sorted.len().div_ceil(8).max(512);
    let file = &file;
    Ok(std::thread::scope(|s| {
        let parts: Vec<_> = sorted
            .chunks(chunk)
            .map(|c| s.spawn(move || c.iter().map(|e| super::unpacked_size(file, dir, e).unwrap_or(0)).sum::<u64>()))
            .collect();
        parts.into_iter().map(|h| h.join().unwrap_or(0)).sum()
    }))
}

/// Reads one whole entry into memory (tests).
#[cfg(test)]
fn read_all(archive: &Path, dir: &BsaDirectory, i: u32) -> Vec<u8> {
    let f = Arc::new(ArchiveFile::open(archive).unwrap());
    let mut out = Vec::new();
    f.entry(dir, &dir.entries[i as usize]).unwrap().read_to_end(&mut out).unwrap();
    out
}

#[cfg(test)]
mod tests {
    use super::super::{TestEntry, write_test_bsa};
    use super::*;

    fn lab(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dxmod-bsa-extract-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn run(archive: &Path, dir: &BsaDirectory, entries: &[u32], dest: &Path, cancel: &AtomicBool) -> ExtractReport {
        extract(&ExtractRequest {
            archive,
            dir,
            entries,
            dest,
            threads: 4,
            cancel,
            progress: &|_, _| {},
        })
    }

    #[test]
    fn safe_paths() {
        assert_eq!(safe_rel_path(r"textures\a\b.dds").unwrap(), Path::new(r"textures\a\b.dds"));
        assert_eq!(safe_rel_path("a/b").unwrap(), Path::new(r"a\b"));
        for bad in [r"..\x", r"a\..\b", r"C:\x", r"\abs", "", r"a\", r"a\.\b", "con.txt", r"a\LPT1", "a<b", "x.", "y ", "s:stream", "t\u{1}"] {
            assert!(safe_rel_path(bad).is_err(), "{bad:?}");
        }
        // Every device name, with and without an extension, in any case.
        for dev in ["COM0", "lpt0.dds", "COM¹", "com².txt", "COM³", "LPT¹.nif", "lpt²", "LPT³", "CONIN$", r"x\conout$.txt"] {
            assert_eq!(safe_rel_path(dev), Err("зарезервированное имя Windows"), "{dev:?}");
        }
        assert!(safe_rel_path("com10.txt").is_ok() && safe_rel_path("lpt.dds").is_ok() && safe_rel_path("conin.txt").is_ok());
        assert!(safe_rel_path(r"a\\b").is_ok(), "a doubled separator is just one");
        assert!(safe_rel_path("console.txt").is_ok());
        assert!(safe_rel_path("Ящик.nif").is_ok());
    }

    #[test]
    fn extracts_every_layout_byte_for_byte() {
        let d = lab("layouts");
        let big: Vec<u8> = (0..300_000u32).map(|i| (i * 13 % 251) as u8).collect();
        for (v, dc, emb) in [(105, true, false), (105, false, true), (104, true, true), (103, false, false)] {
            let entries = [
                TestEntry { folder: r"textures\sky", name: "a.dds", data: &big, compressed: true },
                TestEntry { folder: r"textures\sky", name: "b.txt", data: b"plain", compressed: false },
                TestEntry { folder: "meshes", name: "e.nif", data: b"", compressed: dc },
                TestEntry { folder: "meshes", name: "c.nif", data: &big[..999], compressed: true },
            ];
            let a = d.join(format!("x{v}{dc}{emb}.bsa"));
            std::fs::write(&a, write_test_bsa(v, &entries, dc, emb)).unwrap();
            let dir = BsaDirectory::read(&a).unwrap();
            let out = d.join(format!("out{v}{dc}{emb}"));
            std::fs::create_dir_all(&out).unwrap();
            let all: Vec<u32> = (0..dir.entries.len() as u32).collect();
            let r = run(&a, &dir, &all, &out, &AtomicBool::new(false));
            assert_eq!((r.files, r.skipped_total, r.cancelled, r.fatal.clone()), (4, 0, false, None), "v{v}: {r:?}");
            assert_eq!(r.bytes, (big.len() + 5 + 999) as u64);
            for t in &entries {
                let got = std::fs::read(out.join(t.folder).join(t.name)).unwrap();
                assert_eq!(got, t.data, "v{v} {}", t.name);
            }
            for (k, e) in dir.entries.iter().enumerate() {
                let on_disk = std::fs::read(out.join(dir.path(e))).unwrap();
                assert_eq!(on_disk, read_all(&a, &dir, k as u32));
            }
            assert_eq!(unpacked_total(&a, &dir, &all).unwrap(), r.bytes);
            // A second run skips every file and changes nothing.
            let again = run(&a, &dir, &all, &out, &AtomicBool::new(false));
            assert_eq!((again.files, again.skipped_total), (0, 4));
            assert!(again.skipped.iter().all(|(_, why)| why.contains("уже есть")));
            assert!(again.created.is_empty());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A hard link already at a target is never opened for writing: skipped, its content and
    /// its link count unchanged.
    #[test]
    fn never_writes_through_a_hard_link() {
        let d = lab("link");
        let a = d.join("l.bsa");
        std::fs::write(
            &a,
            write_test_bsa(105, &[TestEntry { folder: "t", name: "x.dds", data: b"from archive", compressed: true }], true, false),
        )
        .unwrap();
        let dir = BsaDirectory::read(&a).unwrap();
        let out = d.join("out");
        std::fs::create_dir_all(out.join("t")).unwrap();
        let keeper = d.join("keeper.dds");
        std::fs::write(&keeper, b"the other mod's bytes").unwrap();
        std::fs::hard_link(&keeper, out.join(r"t\x.dds")).unwrap();
        let r = run(&a, &dir, &[0], &out, &AtomicBool::new(false));
        assert_eq!((r.files, r.skipped_total), (0, 1));
        assert_eq!(std::fs::read(&keeper).unwrap(), b"the other mod's bytes");
        assert_eq!(std::fs::read(out.join(r"t\x.dds")).unwrap(), b"the other mod's bytes");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn case_duplicates_bad_names_and_cancel() {
        let d = lab("dups");
        let data = vec![7u8; 50_000];
        let a = d.join("d.bsa");
        std::fs::write(
            &a,
            write_test_bsa(
                105,
                &[
                    TestEntry { folder: "t", name: "Same.dds", data: &data, compressed: true },
                    TestEntry { folder: "t", name: "same.DDS", data: b"other", compressed: false },
                    TestEntry { folder: "t", name: "con.txt", data: b"x", compressed: false },
                    TestEntry { folder: r"..\escape", name: "e.txt", data: b"x", compressed: false },
                ],
                true,
                false,
            ),
        )
        .unwrap();
        let dir = BsaDirectory::read(&a).unwrap();
        let out = d.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let all: Vec<u32> = (0..dir.entries.len() as u32).collect();
        let r = run(&a, &dir, &all, &out, &AtomicBool::new(false));
        assert_eq!(r.files, 1, "{r:?}");
        assert_eq!(r.skipped_total, 3);
        assert!(r.skipped.iter().any(|(_, w)| w.contains("регистром")));
        assert!(r.skipped.iter().filter(|(_, w)| w.starts_with("недопустимое имя")).count() == 2);
        assert!(!d.join("escape").exists(), "nothing outside the folder");
        // Cancelled before it starts: nothing written.
        let out2 = d.join("out2");
        std::fs::create_dir_all(&out2).unwrap();
        let r = run(&a, &dir, &all, &out2, &AtomicBool::new(true));
        assert!(r.cancelled && r.files == 0 && r.created.is_empty());
        // Cleanup of what a run created leaves the root and foreign files.
        std::fs::write(out.join("foreign.txt"), "mine").unwrap();
        let first = run(&a, &dir, &all, &out, &AtomicBool::new(false));
        assert_eq!(first.files, 0);
        let created = vec![out.join(r"t\Same.dds")];
        remove_created(&out, &created);
        assert!(out.join("foreign.txt").is_file() && !out.join("t").exists() && out.is_dir());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A cancelled run into a new folder: the folders made up front go too, bottom-up, and a
    /// folder that holds a file (someone else's) stays with its parents.
    #[test]
    fn empty_folder_tree_is_removed_bottom_up() {
        let d = lab("tree");
        let data = vec![3u8; 40_000];
        let a = d.join("t.bsa");
        std::fs::write(
            &a,
            write_test_bsa(
                105,
                &[
                    TestEntry { folder: r"textures\deep\er", name: "a.dds", data: &data, compressed: true },
                    TestEntry { folder: r"meshes\x", name: "b.nif", data: &data, compressed: false },
                    TestEntry { folder: "scripts", name: "c.pex", data: &data, compressed: true },
                ],
                true,
                false,
            ),
        )
        .unwrap();
        let dir = BsaDirectory::read(&a).unwrap();
        let all: Vec<u32> = (0..dir.entries.len() as u32).collect();
        // Cancelled before the first file: only the folders were made.
        let out = d.join("new");
        std::fs::create_dir(&out).unwrap();
        let r = run(&a, &dir, &all, &out, &AtomicBool::new(true));
        assert!(r.cancelled && r.created.is_empty());
        assert!(out.join(r"textures\deep\er").is_dir() && out.join(r"meshes\x").is_dir(), "made up front");
        remove_created(&out, &r.created);
        remove_empty_tree(&out);
        assert!(!out.exists(), "nothing left of the new folder");
        // A file that is not the run's keeps its folder and the folders above it.
        let out = d.join("kept");
        std::fs::create_dir(&out).unwrap();
        let r = run(&a, &dir, &all, &out, &AtomicBool::new(true));
        std::fs::write(out.join(r"meshes\x\foreign.txt"), "mine").unwrap();
        remove_created(&out, &r.created);
        remove_empty_tree(&out);
        assert!(out.join(r"meshes\x\foreign.txt").is_file());
        assert!(!out.join("textures").exists() && !out.join("scripts").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
