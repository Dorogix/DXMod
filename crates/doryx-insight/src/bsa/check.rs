//! The integrity check of one archive («Проверить архив», design note §3.4), in order:
//! 1. header: magic, version, name flags, counts consistent with the directory, the directory
//!    inside the file, every folder record pointing at its block;
//! 2. per record: the data block inside the file and after the directory; overlaps with another
//!    block (identical offsets and sizes are shared data: info);
//! 3. names: the TES hash of every file name and folder path equals the stored one, records
//!    sorted by hash (the game finds a file by its hash: a mismatch is an error);
//! 4. every entry read to its end through one handle, in offset order: the unpacked size equals
//!    the size field, the LZ4 content checksum where the frame has one (zlib checks its own),
//!    the embedded name prefix fits in the record;
//! 5. info: shared data blocks, embedded names that name another entry of a shared block (the
//!    path always comes from the directory), names outside ASCII.
//!
//! Never panics on bad data and never buffers an entry whole (the biggest real one is 234 MiB).

use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{ArchiveFile, BsaDirectory, MAX_DIRECTORY, directory_len, prefix_fits};

/// Problems kept per severity (counts are exact).
pub const MAX_PROBLEMS: usize = 500;

/// What a problem is about (the contract's `ArchiveProblemKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProblemKind {
    Header,
    Bounds,
    Overlap,
    Hash,
    Order,
    Unpack,
    Size,
    Checksum,
    Prefix,
    Shared,
    Name,
}

impl ProblemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ProblemKind::Header => "header",
            ProblemKind::Bounds => "bounds",
            ProblemKind::Overlap => "overlap",
            ProblemKind::Hash => "hash",
            ProblemKind::Order => "order",
            ProblemKind::Unpack => "unpack",
            ProblemKind::Size => "size",
            ProblemKind::Checksum => "checksum",
            ProblemKind::Prefix => "prefix",
            ProblemKind::Shared => "shared",
            ProblemKind::Name => "name",
        }
    }
}

/// Errors first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

/// One finding, with its Russian text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub kind: ProblemKind,
    pub severity: Severity,
    pub path: Option<String>,
    pub text: String,
}

/// The result of [`check`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckReport {
    /// Entries in the directory.
    pub entries: u64,
    /// Entries read to their end without an error.
    pub read_ok: u64,
    pub unpacked_bytes: u64,
    /// LZ4 frames with a content checksum that was verified.
    pub checksums: u64,
    pub errors: u64,
    pub warnings: u64,
    /// Entries that share their data block with another entry.
    pub shared: u64,
    /// At most [`MAX_PROBLEMS`], errors first.
    pub problems: Vec<Problem>,
    /// Stopped by the cancel flag before every entry was read.
    pub cancelled: bool,
}

impl CheckReport {
    /// No errors (warnings and notes are fine) and not cancelled.
    pub fn ok(&self) -> bool {
        self.errors == 0 && !self.cancelled
    }
}

#[derive(Default)]
struct Collector {
    errors: Vec<Problem>,
    warnings: Vec<Problem>,
    infos: Vec<Problem>,
    n_errors: u64,
    n_warnings: u64,
}

impl Collector {
    fn add(&mut self, kind: ProblemKind, severity: Severity, path: Option<String>, text: String) {
        let list = match severity {
            Severity::Error => {
                self.n_errors += 1;
                &mut self.errors
            }
            Severity::Warning => {
                self.n_warnings += 1;
                &mut self.warnings
            }
            Severity::Info => &mut self.infos,
        };
        if list.len() < MAX_PROBLEMS {
            list.push(Problem { kind, severity, path, text });
        }
    }

    fn finish(self, report: &mut CheckReport) {
        report.errors = self.n_errors;
        report.warnings = self.n_warnings;
        let mut all = self.errors;
        all.extend(self.warnings);
        all.extend(self.infos);
        all.truncate(MAX_PROBLEMS);
        report.problems = all;
    }
}

fn open_error(e: &std::io::Error) -> String {
    if matches!(e.raw_os_error(), Some(32) | Some(33)) {
        "Файл занят другой программой — попробуйте позже.".into()
    } else {
        format!("Файл не открывается: {e}.")
    }
}

/// An LZ4 checksum failure (the frame decoder's own error inside the I/O error).
fn is_checksum_error(e: &std::io::Error) -> bool {
    e.get_ref()
        .and_then(|x| x.downcast_ref::<lz4_flex::frame::Error>())
        .is_some_and(|x| {
            matches!(
                x,
                lz4_flex::frame::Error::ContentChecksumError | lz4_flex::frame::Error::BlockChecksumError
            )
        })
}

fn same_name(a: &str, b: &str) -> bool {
    let norm = |s: &str| -> String { s.replace('/', "\\").trim_matches('\\').to_lowercase() };
    norm(a) == norm(b)
}

/// Checks the archive at `path` (see the module docs). `progress(done, total)` in stored bytes;
/// `cancel` stops between entries and inside big ones.
pub fn check(path: &Path, cancel: &AtomicBool, progress: &dyn Fn(u64, u64)) -> CheckReport {
    let mut report = CheckReport::default();
    let mut c = Collector::default();
    let header = |c: &mut Collector, text: String| c.add(ProblemKind::Header, Severity::Error, None, text);

    // 1. Header and directory.
    let file = match ArchiveFile::open(path) {
        Ok(f) => Arc::new(f),
        Err(e) => {
            header(&mut c, open_error(&e));
            c.finish(&mut report);
            return report;
        }
    };
    let mut head = [0u8; 36];
    if file.read_exact_at(0, &mut head).is_err() {
        header(&mut c, "Файл короче заголовка архива.".into());
        c.finish(&mut report);
        return report;
    }
    let dir_len = match directory_len(&head) {
        Ok(l) => l,
        Err(e) => {
            header(&mut c, format!("Заголовок архива испорчен: {e}."));
            c.finish(&mut report);
            return report;
        }
    };
    // The allocation below is bounded twice: by the file and by MAX_DIRECTORY (a corrupt header
    // in a 4 GB archive must not allocate 4 GB: `panic = "abort"` makes that a crash).
    if dir_len > MAX_DIRECTORY {
        header(&mut c, "Заголовок архива испорчен: оглавление архива слишком большое.".into());
        c.finish(&mut report);
        return report;
    }
    if dir_len < 36 || dir_len as u64 > file.len() {
        header(&mut c, "Оглавление архива обрывается: файл короче, чем указано в заголовке.".into());
        c.finish(&mut report);
        return report;
    }
    let mut data = vec![0u8; dir_len];
    if file.read_exact_at(0, &mut data).is_err() {
        header(&mut c, "Оглавление архива не читается.".into());
        c.finish(&mut report);
        return report;
    }
    let (dir, hashes) = match BsaDirectory::parse_with_hashes(&data) {
        Ok(x) => x,
        Err(e) => {
            header(&mut c, format!("Оглавление архива испорчено: {e}."));
            c.finish(&mut report);
            return report;
        }
    };
    drop(data);
    report.entries = dir.entries.len() as u64;
    let folder_name = |i: usize| dir.folders.get(i).map_or("", String::as_str).to_string();
    for (i, (stored, real)) in hashes.folder_blocks.iter().enumerate() {
        if stored != real {
            let f = folder_name(i);
            c.add(
                ProblemKind::Header,
                Severity::Error,
                Some(f.clone()),
                format!("Запись папки «{f}» указывает не на её оглавление — игра не найдёт её файлы."),
            );
        }
    }

    // 3. Names: hashes and order.
    for (i, (stored, computed)) in hashes.folders.iter().enumerate() {
        if stored != computed {
            let f = folder_name(i);
            c.add(
                ProblemKind::Hash,
                Severity::Error,
                Some(f.clone()),
                format!("Имя папки «{f}» не совпадает с записью в оглавлении — игра не найдёт её файлы."),
            );
        }
    }
    if hashes.folders.windows(2).any(|w| w[1].0 < w[0].0) {
        c.add(
            ProblemKind::Order,
            Severity::Error,
            None,
            "Папки в оглавлении не упорядочены по хэшу имени — игра может не найти часть файлов.".into(),
        );
    }
    let mut prev: Option<(u32, u64)> = None;
    let mut unsorted_folder: Option<u32> = None;
    for (k, e) in dir.entries.iter().enumerate() {
        let Some(&(stored, computed)) = hashes.files.get(k) else { break };
        if stored != computed {
            let p = dir.path(e);
            c.add(
                ProblemKind::Hash,
                Severity::Error,
                Some(p.clone()),
                format!("Имя «{p}» не совпадает с записью в оглавлении — игра этот файл не найдёт."),
            );
        }
        if let Some((pf, ph)) = prev
            && pf == e.folder
            && stored < ph
            && unsorted_folder != Some(e.folder)
        {
            unsorted_folder = Some(e.folder);
            let f = folder_name(e.folder as usize);
            c.add(
                ProblemKind::Order,
                Severity::Error,
                Some(f.clone()),
                format!("Файлы папки «{f}» не упорядочены по хэшу имени — игра может не найти часть из них."),
            );
        }
        prev = Some((e.folder, stored));
    }

    // 2. Data blocks: bounds, overlaps, shared data.
    let file_len = file.len();
    let mut good: Vec<u32> = Vec::with_capacity(dir.entries.len());
    for (i, e) in dir.entries.iter().enumerate() {
        let start = u64::from(e.offset);
        let end = start + u64::from(e.size);
        if start < dir_len as u64 || end > file_len {
            let p = dir.path(e);
            c.add(
                ProblemKind::Bounds,
                Severity::Error,
                Some(p.clone()),
                format!("Данные файла «{p}» лежат за пределами архива или внутри его оглавления — файл не прочитать."),
            );
        } else {
            good.push(i as u32);
        }
    }
    good.sort_by_key(|&i| {
        let e = &dir.entries[i as usize];
        (e.offset, e.size)
    });
    let mut shared = vec![false; dir.entries.len()];
    let mut max_end = 0u64;
    let mut run: Option<(u32, u32, u32)> = None;
    for &i in &good {
        let e = &dir.entries[i as usize];
        match run {
            Some((o, s, first)) if o == e.offset && s == e.size && e.size > 0 => {
                shared[i as usize] = true;
                shared[first as usize] = true;
            }
            _ => {
                if u64::from(e.offset) < max_end && e.size > 0 {
                    let p = dir.path(e);
                    c.add(
                        ProblemKind::Overlap,
                        Severity::Error,
                        Some(p.clone()),
                        format!("Данные файла «{p}» налезают на данные другого файла — один из них испорчен."),
                    );
                }
                run = Some((e.offset, e.size, i));
            }
        }
        max_end = max_end.max(u64::from(e.offset) + u64::from(e.size));
    }
    report.shared = shared.iter().filter(|&&s| s).count() as u64;

    // 4. Every entry to its end.
    let total: u64 = good.iter().map(|&i| u64::from(dir.entries[i as usize].size)).sum();
    let mut done = 0u64;
    let mut buf = vec![0u8; 256 << 10];
    let mut shared_names = 0u64;
    'entries: for &i in &good {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        let e = &dir.entries[i as usize];
        done += u64::from(e.size);
        let p = dir.path(e);
        if let Err(m) = prefix_fits(&file, &dir, e) {
            c.add(
                ProblemKind::Prefix,
                Severity::Error,
                Some(p.clone()),
                format!("Файл «{p}» не распаковывается: {m}. Игра на нём может вылететь или не увидеть его."),
            );
            progress(done, total);
            continue;
        }
        let mut r = match file.entry(&dir, e) {
            Ok(r) => r,
            Err(m) => {
                c.add(
                    ProblemKind::Unpack,
                    Severity::Error,
                    Some(p.clone()),
                    format!("Файл «{p}» не распаковывается: {m}. Игра на нём может вылететь или не увидеть его."),
                );
                progress(done, total);
                continue;
            }
        };
        let declared = r.unpacked_size;
        // Plain data is exactly its record; packed data may not run far past its size field.
        let limit = if e.compressed { declared.saturating_add(1 << 20) } else { declared };
        let mut got = 0u64;
        let mut failed: Option<std::io::Error> = None;
        loop {
            if cancel.load(Ordering::Relaxed) {
                report.cancelled = true;
                break 'entries;
            }
            match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    got += n as u64;
                    if got > limit {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        report.unpacked_bytes += got.min(limit);
        if failed.is_none() && got <= limit && r.content_checksum {
            report.checksums += 1;
        }
        match failed {
            Some(err) if is_checksum_error(&err) => c.add(
                ProblemKind::Checksum,
                Severity::Error,
                Some(p.clone()),
                format!("Файл «{p}» повреждён: контрольная сумма не сходится. Игра на нём может вылететь или не увидеть его."),
            ),
            Some(err) => c.add(
                ProblemKind::Unpack,
                Severity::Error,
                Some(p.clone()),
                format!(
                    "Файл «{p}» не распаковывается: {}. Игра на нём может вылететь или не увидеть его.",
                    unpack_reason(&err)
                ),
            ),
            None if e.compressed && got != declared => c.add(
                ProblemKind::Size,
                Severity::Error,
                Some(p.clone()),
                if got > limit {
                    format!("Файл «{p}» распаковывается больше, чем записано в архиве ({declared} байт). Игра может прочитать его неверно.")
                } else {
                    format!("Файл «{p}» распаковывается в {got} байт, а в архиве записано {declared}. Игра может прочитать его неверно.")
                },
            ),
            None => report.read_ok += 1,
        }
        if let Some(raw) = &r.embedded_name {
            let embedded = super::decode_name(raw);
            if !same_name(&embedded, &p) {
                if shared[i as usize] {
                    shared_names += 1;
                } else {
                    c.add(
                        ProblemKind::Prefix,
                        Severity::Warning,
                        Some(p.clone()),
                        format!("Встроенное имя «{embedded}» не совпадает с путём «{p}» в оглавлении — DXMod берёт путь из оглавления."),
                    );
                }
            }
        }
        progress(done, total);
    }

    // 5. Notes.
    if report.shared > 0 {
        c.add(
            ProblemKind::Shared,
            Severity::Info,
            None,
            format!("Файлов с общими данными: {} (так упаковщик экономит место) — это нормально.", report.shared),
        );
    }
    if shared_names > 0 {
        c.add(
            ProblemKind::Name,
            Severity::Info,
            None,
            format!(
                "Файлов с общими данными, у которых встроенное имя называет другой файл того же блока: {shared_names} — путь берётся из оглавления, это не ошибка."
            ),
        );
    }
    if hashes.non_ascii > 0 {
        c.add(
            ProblemKind::Name,
            Severity::Info,
            None,
            format!(
                "{} имён файлов записаны не латиницей — DXMod читает их в кодировке Windows (ANSI).",
                hashes.non_ascii
            ),
        );
    }
    c.finish(&mut report);
    report
}

/// A short Russian reason of an unpacking error.
fn unpack_reason(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::UnexpectedEof => "данные обрываются".into(),
        std::io::ErrorKind::InvalidData => format!("данные испорчены ({e})"),
        _ => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{TestEntry, tes_hash, write_test_bsa};
    use super::*;

    fn payload(n: usize, seed: u8) -> Vec<u8> {
        (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed) ^ (i >> 7) as u8).collect()
    }

    struct Lab {
        dir: std::path::PathBuf,
    }

    impl Lab {
        fn new(name: &str) -> Lab {
            let dir = std::env::temp_dir().join(format!("dxmod-bsa-check-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Lab { dir }
        }

        fn run(&self, name: &str, bytes: &[u8]) -> CheckReport {
            let p = self.dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            check(&p, &AtomicBool::new(false), &|_, _| {})
        }
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn kinds(r: &CheckReport, sev: Severity) -> Vec<ProblemKind> {
        r.problems.iter().filter(|p| p.severity == sev).map(|p| p.kind).collect()
    }

    /// Positions in a written archive: (folder record i), (file record of entry k).
    struct Layout {
        rec: usize,
        folders: usize,
        /// Absolute offsets of each file record, in directory order.
        file_records: Vec<usize>,
    }

    fn layout(bytes: &[u8]) -> Layout {
        let (dir, _) = BsaDirectory::parse_with_hashes(bytes).unwrap();
        let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let rec = if version >= 105 { 24 } else { 16 };
        let folders = dir.folders.len();
        let mut pos = 36 + folders * rec;
        let mut file_records = Vec::new();
        for (fi, f) in dir.folders.iter().enumerate() {
            pos += 1 + f.len() + 1;
            for _ in dir.entries.iter().filter(|e| e.folder as usize == fi) {
                file_records.push(pos);
                pos += 16;
            }
        }
        Layout { rec, folders, file_records }
    }

    fn entries<'a>(a: &'a [u8], b: &'a [u8]) -> Vec<TestEntry<'a>> {
        vec![
            TestEntry { folder: r"textures\sky", name: "a.dds", data: a, compressed: true },
            TestEntry { folder: r"textures\sky", name: "b.txt", data: b"plain text", compressed: false },
            TestEntry { folder: "meshes", name: "c.nif", data: b, compressed: true },
        ]
    }

    #[test]
    fn a_clean_archive_is_ok_in_every_layout() {
        let lab = Lab::new("clean");
        let (a, b) = (payload(150_000, 3), payload(4000, 9));
        for (v, dc, emb) in [(105, true, false), (105, false, true), (104, true, true), (103, false, false)] {
            let bytes = write_test_bsa(v, &entries(&a, &b), dc, emb);
            let r = lab.run(&format!("c{v}{dc}{emb}.bsa"), &bytes);
            assert!(r.ok(), "v{v}: {:?}", r.problems);
            assert_eq!((r.entries, r.read_ok, r.errors, r.warnings), (3, 3, 0, 0), "v{v}");
            assert_eq!(r.unpacked_bytes, (a.len() + b.len() + 10) as u64);
            // lz4_flex's encoder writes a content checksum: verified in v105, none in zlib.
            assert_eq!(r.checksums, if v >= 105 { 2 } else { 0 }, "v{v}");
            assert!(r.problems.is_empty(), "{:?}", r.problems);
        }
    }

    #[test]
    fn hash_and_order_problems() {
        let lab = Lab::new("hash");
        let (a, b) = (payload(3000, 1), payload(500, 2));
        let base = write_test_bsa(105, &entries(&a, &b), true, false);
        let l = layout(&base);
        // A flipped file hash.
        let mut d = base.clone();
        d[l.file_records[0]] ^= 0x5A;
        let r = lab.run("filehash.bsa", &d);
        assert_eq!(kinds(&r, Severity::Error), [ProblemKind::Hash], "{:?}", r.problems);
        assert!(r.problems[0].text.contains("игра этот файл не найдёт"), "{}", r.problems[0].text);
        assert_eq!(r.read_ok, 3, "the data is fine");
        // A flipped folder hash (its low byte).
        let mut d = base.clone();
        d[36] ^= 0x01;
        let r = lab.run("folderhash.bsa", &d);
        assert!(kinds(&r, Severity::Error).contains(&ProblemKind::Hash), "{:?}", r.problems);
        assert!(r.problems.iter().any(|p| p.text.starts_with("Имя папки")));
        // Unsorted folders: swap the two folder hashes' top bytes so the order breaks.
        let mut d = base.clone();
        let (h0, h1) = (36, 36 + l.rec);
        let mut x = [0u8; 8];
        x.copy_from_slice(&d[h0..h0 + 8]);
        let mut y = [0u8; 8];
        y.copy_from_slice(&d[h1..h1 + 8]);
        d[h0..h0 + 8].copy_from_slice(&y);
        d[h1..h1 + 8].copy_from_slice(&x);
        let r = lab.run("order.bsa", &d);
        let errs = kinds(&r, Severity::Error);
        assert!(errs.contains(&ProblemKind::Order), "{:?}", r.problems);
        assert_eq!(l.folders, 2);
        // Unsorted files inside a folder: swap the two stored hashes of «textures\sky».
        let (dir, _) = BsaDirectory::parse_with_hashes(&base).unwrap();
        let sky: Vec<usize> = dir
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| dir.folders[e.folder as usize] == r"textures\sky")
            .map(|(k, _)| l.file_records[k])
            .collect();
        let mut d = base.clone();
        let (p, q) = (sky[0], sky[1]);
        let mut hp = [0u8; 8];
        hp.copy_from_slice(&d[p..p + 8]);
        let mut hq = [0u8; 8];
        hq.copy_from_slice(&d[q..q + 8]);
        d[p..p + 8].copy_from_slice(&hq);
        d[q..q + 8].copy_from_slice(&hp);
        let r = lab.run("fileorder.bsa", &d);
        assert!(r.problems.iter().any(|x| x.kind == ProblemKind::Order && x.path.as_deref() == Some(r"textures\sky")), "{:?}", r.problems);
        // The folder record pointing elsewhere.
        let mut d = base.clone();
        d[36 + 16] ^= 0x10;
        let r = lab.run("folderoff.bsa", &d);
        assert!(r.problems.iter().any(|x| x.kind == ProblemKind::Header && x.text.contains("указывает не на")), "{:?}", r.problems);
        assert!(tes_hash(b"a.dds", false) != 0);
    }

    #[test]
    fn data_problems() {
        let lab = Lab::new("data");
        let (a, b) = (payload(60_000, 4), payload(5000, 5));
        let base = write_test_bsa(105, &entries(&a, &b), true, false);
        let l = layout(&base);
        let (dir, _) = BsaDirectory::parse_with_hashes(&base).unwrap();
        let k_of = |p: &str| dir.entries.iter().position(|e| dir.path(e) == p).unwrap();
        let (ka, kb, kc) = (k_of(r"textures\sky\a.dds"), k_of(r"textures\sky\b.txt"), k_of(r"meshes\c.nif"));
        let ea = dir.entries[ka];
        // A block outside the file.
        let mut d = base.clone();
        let at = l.file_records[kb] + 12;
        d[at..at + 4].copy_from_slice(&(base.len() as u32 + 10).to_le_bytes());
        let r = lab.run("bounds.bsa", &d);
        assert_eq!(kinds(&r, Severity::Error), [ProblemKind::Bounds], "{:?}", r.problems);
        // A block inside the directory.
        let mut d = base.clone();
        d[at..at + 4].copy_from_slice(&40u32.to_le_bytes());
        let r = lab.run("indir.bsa", &d);
        assert!(kinds(&r, Severity::Error).contains(&ProblemKind::Bounds));
        // Overlapping blocks: c.nif starts in the middle of a.dds.
        let mut d = base.clone();
        let at_c = l.file_records[kc] + 12;
        d[at_c..at_c + 4].copy_from_slice(&(ea.offset + 100).to_le_bytes());
        let r = lab.run("overlap.bsa", &d);
        assert!(kinds(&r, Severity::Error).contains(&ProblemKind::Overlap), "{:?}", r.problems);
        // Shared data: c.nif points at a.dds's block with its size: info only.
        let mut d = base.clone();
        d[at_c..at_c + 4].copy_from_slice(&ea.offset.to_le_bytes());
        let sz = l.file_records[kc] + 8;
        d[sz..sz + 4].copy_from_slice(&ea.size.to_le_bytes());
        let r = lab.run("shared.bsa", &d);
        assert!(r.ok(), "{:?}", r.problems);
        assert_eq!(r.shared, 2);
        assert_eq!(kinds(&r, Severity::Info), [ProblemKind::Shared]);
        assert!(r.problems[0].text.contains("Файлов с общими данными: 2"));
        // A truncated LZ4 frame: cut the file in the middle of the last packed block (later
        // blocks fall outside the file).
        let last = dir.entries.iter().filter(|e| e.compressed).max_by_key(|e| e.offset).unwrap();
        let cut_at = last.offset as usize + last.size as usize / 2;
        let mut d = base[..cut_at].to_vec();
        // Keep the record inside the file: shrink its size to what is left.
        let k_last = dir.entries.iter().position(|e| e == last).unwrap();
        let sz = l.file_records[k_last] + 8;
        let new_size = (cut_at - last.offset as usize) as u32;
        let raw = u32::from_le_bytes(d[sz..sz + 4].try_into().unwrap());
        d[sz..sz + 4].copy_from_slice(&((raw & !0x3FFF_FFFF) | new_size).to_le_bytes());
        let r = lab.run("cut.bsa", &d);
        assert!(kinds(&r, Severity::Error).contains(&ProblemKind::Unpack), "{:?}", r.problems);
        // Corrupted LZ4 content with a checksum: flip a byte of a.dds's data → checksum.
        let mut d = base.clone();
        let mid = ea.offset as usize + 4 + 7 + 4 + 200;
        d[mid] ^= 0xFF;
        let r = lab.run("checksum.bsa", &d);
        let errs = kinds(&r, Severity::Error);
        assert!(
            errs.contains(&ProblemKind::Checksum) || errs.contains(&ProblemKind::Unpack),
            "{:?}",
            r.problems
        );
        // The size field says more than the frame holds.
        let mut d = base.clone();
        let f = ea.offset as usize;
        d[f..f + 4].copy_from_slice(&(a.len() as u32 + 7).to_le_bytes());
        let r = lab.run("size.bsa", &d);
        assert_eq!(kinds(&r, Severity::Error), [ProblemKind::Size], "{:?}", r.problems);
        assert_eq!(r.checksums, 2, "the frames themselves are fine");
        let _ = ka;
    }

    #[test]
    fn checksum_errors_are_named() {
        let lab = Lab::new("crc");
        // Plain (incompressible-ish) content: a flipped literal byte keeps the frame valid, so only
        // the content checksum notices.
        let mut a: Vec<u8> = Vec::with_capacity(20_000);
        let mut x: u32 = 0x1234_5678;
        for _ in 0..20_000 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            a.push(x as u8);
        }
        let bytes = write_test_bsa(105, &[TestEntry { folder: "t", name: "r.bin", data: &a, compressed: true }], true, false);
        let (dir, _) = BsaDirectory::parse_with_hashes(&bytes).unwrap();
        let e = dir.entries[0];
        let mut d = bytes.clone();
        // size field (4) + frame header (7) + block size (4) + a few literals in.
        let at = e.offset as usize + 4 + 7 + 4 + 50;
        d[at] ^= 0x01;
        let r = lab.run("crc.bsa", &d);
        assert_eq!(kinds(&r, Severity::Error), [ProblemKind::Checksum], "{:?}", r.problems);
        assert!(r.problems[0].text.contains("контрольная сумма"));
    }

    #[test]
    fn embedded_names_and_prefixes() {
        let lab = Lab::new("prefix");
        let (a, b) = (payload(2000, 6), payload(700, 7));
        let base = write_test_bsa(105, &entries(&a, &b), false, true);
        let l = layout(&base);
        let (dir, _) = BsaDirectory::parse_with_hashes(&base).unwrap();
        let k_of = |p: &str| dir.entries.iter().position(|e| dir.path(e) == p).unwrap();
        let (ka, kb, kc) = (k_of(r"textures\sky\a.dds"), k_of(r"textures\sky\b.txt"), k_of(r"meshes\c.nif"));
        let (ea, eb) = (dir.entries[ka], dir.entries[kb]);
        // A prefix longer than the record.
        let mut d = base.clone();
        d[eb.offset as usize] = 255;
        let r = lab.run("long.bsa", &d);
        assert!(r.problems.iter().any(|p| p.kind == ProblemKind::Prefix && p.severity == Severity::Error), "{:?}", r.problems);
        // An embedded name that names another file (not shared): a warning.
        let mut d = base.clone();
        let n = ea.offset as usize + 1;
        d[n] = b'X';
        let r = lab.run("othername.bsa", &d);
        assert!(r.ok());
        assert_eq!(kinds(&r, Severity::Warning), [ProblemKind::Prefix], "{:?}", r.problems);
        // Shared blocks whose prefix names the first owner: info, and the paths stay the directory's.
        let mut d = base.clone();
        let at_c = l.file_records[kc];
        let toggle = u32::from_le_bytes(d[at_c + 8..at_c + 12].try_into().unwrap()) & 0x4000_0000;
        d[at_c + 8..at_c + 12].copy_from_slice(&(ea.size | toggle).to_le_bytes());
        d[at_c + 12..at_c + 16].copy_from_slice(&ea.offset.to_le_bytes());
        let r = lab.run("sharedname.bsa", &d);
        assert!(r.ok(), "{:?}", r.problems);
        assert_eq!(kinds(&r, Severity::Warning), Vec::<ProblemKind>::new());
        assert!(r.problems.iter().any(|p| p.kind == ProblemKind::Name && p.text.contains("встроенное имя называет другой файл")));
        let (dir2, _) = BsaDirectory::parse_with_hashes(&d).unwrap();
        assert!(dir2.entries.iter().any(|e| dir2.path(e) == r"meshes\c.nif"), "the path comes from the directory");
    }

    #[test]
    fn header_problems_and_cancel() {
        let lab = Lab::new("header");
        let r = lab.run("short.bsa", b"BSA\0");
        assert_eq!(kinds(&r, Severity::Error), [ProblemKind::Header]);
        let r = lab.run("ba2.bsa", b"BTDX\x01\0\0\0GNRL\0\0\0\0\0\0\0\0\0\0\0\0................................");
        assert_eq!(kinds(&r, Severity::Error), [ProblemKind::Header]);
        let a = payload(100_000, 8);
        let mut base = write_test_bsa(105, &entries(&a, &a[..900]), true, false);
        // Counts that do not match.
        base[20] ^= 1;
        let r = lab.run("counts.bsa", &base);
        assert_eq!(kinds(&r, Severity::Error), [ProblemKind::Header], "{:?}", r.problems);
        // A missing file.
        let r = check(&lab.dir.join("nope.bsa"), &AtomicBool::new(false), &|_, _| {});
        assert_eq!(r.errors, 1);
        // Cancel before the first entry.
        let good = write_test_bsa(105, &entries(&a, &a[..900]), true, false);
        let p = lab.dir.join("cancel.bsa");
        std::fs::write(&p, &good).unwrap();
        let r = check(&p, &AtomicBool::new(true), &|_, _| {});
        assert!(r.cancelled && !r.ok());
        assert_eq!(r.read_ok, 0);
        // Progress reaches the total.
        let last = std::sync::Mutex::new((0u64, 0u64));
        let r = check(&p, &AtomicBool::new(false), &|d, t| *last.lock().unwrap() = (d, t));
        assert!(r.ok());
        let (d, t) = *last.lock().unwrap();
        assert!(t > 0 && d == t, "{d}/{t}");
    }
}
