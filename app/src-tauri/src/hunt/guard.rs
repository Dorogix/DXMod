//! The guard of files a hunt run could change in place.
//!
//! usvfs (as in MO2) sends *new* files of a run to the create target — for a hunt run that is the
//! step's own overwrite folder — but a write to a file that already exists goes to the real file:
//! a mod's own config in `SKSE\Plugins`, an MCM Helper `MCM\Settings` INI, a JSON in the
//! instance's `overwrite`. A test run with half the mods disabled must not leave such changes in
//! the real build, so before each run DXMod backs these files up (`<instance>\dxmod\hunt\guard`)
//! and after the run puts back every one that changed, keeping the run's version in
//! `dxmod\hunt\changed\step-N`.
//!
//! Watched: every file of the instance's `overwrite` and the configuration files (`.ini`,
//! `.json`, `.toml`, `.yaml`, `.txt`, `.xml`, `.cfg`) under `SKSE\Plugins` and `MCM\Settings` of
//! the enabled mods, compared by size and modification time (a change that keeps both is not
//! seen). Configuration files up to [`MAX_BACKUP`] are backed up; any other watched file that
//! changes cannot be put back and is reported by name. On TrueAE (measured read-only): 15 963
//! watched files, the first backup of a hunt 5.5 s (13 201 copies), later runs 0.4 s, the check
//! after a run 0.2 s.
//!
//! **Crash safety.** [`prepare`] flushes every new backup to disk, then writes the manifest
//! durably with the `pending` mark: from then on a full [`restore`] is due. The mark is cleared
//! only by a restore that put back everything it could (files without a backup are reported,
//! files whose restore failed — locked by another program — keep the mark and their backups).
//! While the mark is set [`prepare`] refuses: a changed file must never be backed up as an
//! original. So a run DXMod did not see end (a power cut) is restored on the next start, answer,
//! stop or launch.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Largest file backed up.
pub const MAX_BACKUP: u64 = 8 << 20;
/// Largest file backed up when it is named in the `always` set of [`prepare_with`] (files the
/// game was seen rewriting in place: «Примерочная»'s learned list, configs in My Games).
pub const MAX_BACKUP_ALWAYS: u64 = 64 << 20;
/// Extensions of configuration files.
const CONFIG_EXTS: [&str; 8] = ["ini", "json", "toml", "yaml", "yml", "txt", "xml", "cfg"];
/// Manifest file name inside the guard folder.
const MANIFEST: &str = "manifest.json";
/// Error text of [`prepare`] while a restore is due.
pub const PENDING: &str = "the files of the previous run are not restored yet";

/// One watched file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub path: String,
    pub size: u64,
    /// Modification time, ns since 1970.
    pub mtime: u64,
    /// File name of the backup in `files\` (configuration files only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
}

/// The guard's manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub files: Vec<Entry>,
    /// Next backup number.
    pub next: u64,
    /// A run may have changed watched files: a full restore is due (see the module docs).
    #[serde(default)]
    pub pending: bool,
    /// The hunt step of that run (for `changed\step-N`).
    #[serde(default)]
    pub step: u32,
    /// Files whose last restore failed (their backups are kept).
    #[serde(default)]
    pub failed: Vec<String>,
    /// What a run is called in the run-version folders (`<time>-<label>-N`): `step` for the
    /// hunt (the default), `run` for «Примерочная».
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// What a restore did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Put back as they were.
    pub restored: Vec<String>,
    /// Changed, but there is no backup (not a configuration file, or too big).
    pub no_backup: Vec<String>,
    /// Changed, a backup exists, but putting it back failed (the file is locked...).
    pub failed: Vec<String>,
    /// Where the run's versions were kept.
    pub keep: PathBuf,
    /// Where the originals are.
    pub backups: PathBuf,
}

fn ns(t: io::Result<SystemTime>) -> u64 {
    t.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

fn is_config(p: &Path) -> bool {
    p.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| CONFIG_EXTS.contains(&e.as_str()))
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>, only_config: bool) {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() && (!only_config || is_config(&p)) {
                out.push(p);
            }
        }
    }
}

/// The watched files (see the module docs).
pub fn watched(overwrite: &Path, mods: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk(overwrite, &mut out, false);
    out.extend(watched_mods(mods));
    out
}

/// The configuration files under `SKSE\Plugins` and `MCM\Settings` of `mods` (without an
/// overwrite folder: «Примерочная» runs with a copy of Overwrite, which needs no guard).
pub fn watched_mods(mods: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for m in mods {
        for sub in [
            Path::new("SKSE").join("Plugins"),
            Path::new("MCM").join("Settings"),
        ] {
            walk(&m.join(sub), &mut out, true);
        }
    }
    out
}

/// Every file below `dir` up to [`MAX_BACKUP`] (SKSE plugins' own folders outside the VFS, such
/// as `<My Games>\JCUser`); `only_config` keeps configuration files only.
pub fn watched_folder(dir: &Path, only_config: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk(dir, &mut out, only_config);
    out.retain(|p| fs::metadata(p).is_ok_and(|m| m.len() <= MAX_BACKUP));
    out
}

fn manifest_path(dir: &Path) -> PathBuf {
    dir.join(MANIFEST)
}

/// The stored manifest (empty when there is none).
pub fn load(dir: &Path) -> Manifest {
    fs::read(manifest_path(dir))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

fn save(dir: &Path, m: &Manifest) -> io::Result<()> {
    let data = serde_json::to_vec(m).map_err(io::Error::other)?;
    crate::timeline::store::write_durable(&manifest_path(dir), &data)
}

/// Copies `from` to `to` and flushes the copy to disk (a power cut must never leave a backup with
/// its size but without its data).
fn copy_synced(from: &Path, to: &Path) -> io::Result<()> {
    let mut src = fs::File::open(from)?;
    let mut dst = fs::File::create(to)?;
    io::copy(&mut src, &mut dst)?;
    dst.sync_all()
}

/// Before a run of `step`: backs up new or changed watched files (each flushed to disk), then
/// writes the manifest durably with the `pending` mark. Refuses ([`PENDING`]) while an earlier
/// run is not fully restored.
pub fn prepare(dir: &Path, files: &[PathBuf], step: u32) -> io::Result<Manifest> {
    prepare_with(dir, files, &std::collections::HashSet::new(), step, None)
}

/// [`prepare`] where the files named in `always` (lower-case full paths) are backed up whatever
/// their extension, up to [`MAX_BACKUP_ALWAYS`], and the run versions of a later restore go to
/// `<time>-<label>-N` (`label` `None` = `step`).
pub fn prepare_with(
    dir: &Path,
    files: &[PathBuf],
    always: &std::collections::HashSet<String>,
    step: u32,
    label: Option<&str>,
) -> io::Result<Manifest> {
    let old = load(dir);
    if old.pending {
        return Err(io::Error::other(PENDING));
    }
    let by_path: HashMap<String, &Entry> = old
        .files
        .iter()
        .map(|e| (e.path.to_lowercase(), e))
        .collect();
    let store = dir.join("files");
    fs::create_dir_all(&store)?;
    let mut m = Manifest {
        files: Vec::with_capacity(files.len()),
        next: old.next,
        pending: true,
        step,
        failed: Vec::new(),
        label: label.map(str::to_string),
    };
    let mut to_copy: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for p in files {
        let Ok(meta) = fs::metadata(p) else { continue };
        let path = p.display().to_string();
        if !seen.insert(path.to_lowercase()) {
            continue; // named twice (a learned file that is a watched config too)
        }
        let (size, mtime) = (meta.len(), ns(meta.modified()));
        let wanted = always.contains(&path.to_lowercase());
        let known = by_path.get(&path.to_lowercase()).filter(|e| {
            e.size == size
                && e.mtime == mtime
                && e.backup.as_ref().is_none_or(|b| store.join(b).is_file())
                && (e.backup.is_some() || !wanted || size > MAX_BACKUP_ALWAYS)
        });
        if let Some(e) = known {
            m.files.push((*e).clone());
            continue;
        }
        let backup = if (is_config(p) && size <= MAX_BACKUP) || (wanted && size <= MAX_BACKUP_ALWAYS) {
            let name = format!("{:08}", m.next);
            m.next += 1;
            to_copy.push((p.clone(), store.join(&name)));
            Some(name)
        } else {
            None
        };
        m.files.push(Entry {
            path,
            size,
            mtime,
            backup,
        });
    }
    // Copied and flushed in parallel (one flush per file is what costs time), all before the
    // manifest names them.
    {
        use rayon::prelude::*;
        to_copy
            .par_iter()
            .map(|(from, to)| copy_synced(from, to))
            .collect::<io::Result<Vec<()>>>()?;
    }
    save(dir, &m)?;
    // Backups the manifest no longer names are dropped (DXMod's own copies; the previous run was
    // fully restored, so the files themselves are the originals now).
    let live: std::collections::HashSet<&str> =
        m.files.iter().filter_map(|e| e.backup.as_deref()).collect();
    if let Ok(rd) = fs::read_dir(&store) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !live.contains(n.as_str()) {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    Ok(m)
}

/// The watched files that differ from the manifest (size, time or existence).
pub fn changed(m: &Manifest) -> Vec<usize> {
    m.files
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            !fs::metadata(&e.path).is_ok_and(|x| x.len() == e.size && ns(x.modified()) == e.mtime)
        })
        .map(|(i, _)| i)
        .collect()
}

/// A new folder `<changed_root>\<time>-step-N[_k]` for the run versions of one restore: never
/// shared with an earlier restore (steps start at 1 in every hunt).
fn keep_dir(changed_root: &Path, step: u32, label: Option<&str>) -> PathBuf {
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    let base = format!("{stamp}-{}-{step}", label.unwrap_or("step"));
    let mut p = changed_root.join(&base);
    let mut k = 2;
    while p.exists() {
        p = changed_root.join(format!("{base}_{k}"));
        k += 1;
    }
    p
}

/// After a run: puts back every changed watched file that has a backup, keeping the run's
/// version in a new `changed_root\<time>-step-N` folder first (a file whose run version cannot be
/// kept is not overwritten: it counts as failed). Restored files are flushed to disk before the
/// manifest says so. Clears the `pending` mark only when no restore failed; otherwise the
/// manifest keeps only the failed entries — the others are back, and a later restore must not
/// revert what the user changes in normal play meanwhile. Safe to run again.
pub fn restore(dir: &Path, changed_root: &Path) -> Report {
    let mut m = load(dir);
    let store = dir.join("files");
    let keep = keep_dir(changed_root, m.step, m.label.as_deref());
    let mut r = Report {
        keep: keep.clone(),
        backups: store.clone(),
        ..Report::default()
    };
    for i in changed(&m) {
        let e = &m.files[i];
        let p = PathBuf::from(&e.path);
        let Some(b) = e
            .backup
            .as_ref()
            .map(|b| store.join(b))
            .filter(|b| b.is_file())
        else {
            r.no_backup.push(e.path.clone());
            continue;
        };
        if p.exists() {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let kept = fs::create_dir_all(&keep)
                .and_then(|()| fs::copy(&p, keep.join(format!("{i:05}-{name}"))));
            if kept.is_err() {
                // The run's version (maybe the user's own edit) is never lost unseen.
                r.failed.push(e.path.clone());
                continue;
            }
        }
        // A new file renamed over the config (never written in place: a hard link of it
        // elsewhere keeps its content), then its write time.
        let put = (|| -> io::Result<()> {
            doryx_dedup::fsops::copy_replace(&b, &p)?;
            let ft = e.mtime / 100 + 116_444_736_000_000_000;
            doryx_dedup::fsops::set_times(&p, None, None, Some(ft))?;
            Ok(())
        })();
        match put {
            Ok(()) => r.restored.push(e.path.clone()),
            Err(_) => r.failed.push(e.path.clone()),
        }
    }
    let was = (m.pending, m.failed.clone(), m.files.len());
    m.failed = r.failed.clone();
    if r.failed.is_empty() {
        m.pending = false;
    } else {
        let failed: std::collections::HashSet<String> =
            r.failed.iter().map(|f| f.to_lowercase()).collect();
        m.files.retain(|e| failed.contains(&e.path.to_lowercase()));
    }
    if was != (m.pending, m.failed.clone(), m.files.len()) {
        // Durable, after the restored files themselves were flushed: the mark is cleared only
        // once they are really back on disk.
        let _ = save(dir, &m);
    }
    r
}

/// Up to three file names of `list`, «и ещё N».
pub fn names(list: &[String]) -> String {
    let name = |p: &String| {
        Path::new(p)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.clone())
    };
    let shown: Vec<String> = list.iter().take(3).map(name).collect();
    let more = list.len().saturating_sub(3);
    format!(
        "{}{}",
        shown.join(", "),
        if more > 0 {
            format!(" и ещё {more}")
        } else {
            String::new()
        }
    )
}

/// Russian note about a restore, if anything changed.
pub fn note(r: &Report) -> Option<String> {
    let mut parts = Vec::new();
    if !r.restored.is_empty() {
        parts.push(format!(
            "Во время проверки {} {} в модах или Overwrite — DXMod вернул {} как было. \
             Изменённые версии сохранены в {}: если какой-то из этих файлов вы меняли сами, ваша \
             версия тоже там.",
            crate::ru::plural(r.restored.len(), ["изменился", "изменились", "изменились"]),
            crate::ru::count(
                r.restored.len(),
                ["файл настроек", "файла настроек", "файлов настроек"]
            ),
            if r.restored.len() == 1 { "его" } else { "их" },
            r.keep.display()
        ));
    }
    if !r.failed.is_empty() {
        parts.push(format!(
            "Не удалось вернуть (файл занят другой программой?): {}. Оригиналы сохранены в {}; \
             DXMod повторит перед следующим запуском и не запустит проверку, пока они не вернутся.",
            names(&r.failed),
            r.backups.display()
        ));
    }
    if !r.no_backup.is_empty() {
        parts.push(format!(
            "Изменены и не возвращены, потому что резервной копии нет (это не файл настроек или он \
             больше 8 МБ): {}.",
            names(&r.no_backup)
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The refusal text while restores keep failing.
pub fn blocked_text(r: &Report) -> String {
    format!(
        "Проверка не запущена: DXMod не смог вернуть файлы, изменённые прошлым запуском: {}. \
         Закройте программы, которые могут их держать открытыми, и повторите. Оригиналы \
         сохранены в {}.",
        names(&r.failed),
        r.backups.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn w(p: &Path, d: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, d).unwrap();
    }

    #[test]
    fn changed_configs_are_put_back_and_others_reported() {
        let base = std::env::temp_dir().join(format!("dxmod-guard-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let ow = base.join("overwrite");
        let m1 = base.join(r"mods\A");
        let cfg = m1.join(r"SKSE\Plugins\A.json");
        let mcm = m1.join(r"MCM\Settings\A.ini");
        let dll = m1.join(r"SKSE\Plugins\A.dll");
        let owbin = ow.join(r"SKSE\Plugins\cache.bin");
        let owini = ow.join("x.ini");
        w(&cfg, "original");
        w(&mcm, "[General]");
        w(&dll, "dll");
        w(&owbin, "bin");
        w(&owini, "ow");
        let files = watched(&ow, std::slice::from_ref(&m1));
        assert_eq!(
            files.len(),
            4,
            "the DLL of the mod is not watched: {files:?}"
        );
        let dir = base.join("guard");
        let m = prepare(&dir, &files, 3).unwrap();
        assert!(m.pending && load(&dir).pending, "marked before the run");
        assert_eq!(m.files.iter().filter(|e| e.backup.is_some()).count(), 3);
        let err = prepare(&dir, &files, 4).unwrap_err();
        assert_eq!(
            err.to_string(),
            PENDING,
            "no new backups while a restore is due"
        );
        let before = fs::metadata(&cfg).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        // The run: a config changed in place, an MCM INI deleted, a binary changed.
        fs::write(&cfg, "changed by the game").unwrap();
        fs::remove_file(&mcm).unwrap();
        fs::write(&owbin, "bin2").unwrap();
        let changed_root = base.join("changed");
        let r = restore(&dir, &changed_root);
        assert_eq!(r.restored.len(), 2, "{r:?}");
        assert_eq!(r.no_backup, [owbin.display().to_string()]);
        assert!(r.failed.is_empty());
        assert!(!load(&dir).pending, "cleared after a full restore");
        assert_eq!(fs::read_to_string(&cfg).unwrap(), "original");
        assert_eq!(
            fs::metadata(&cfg).unwrap().modified().unwrap(),
            before,
            "time too"
        );
        assert_eq!(fs::read_to_string(&mcm).unwrap(), "[General]");
        // One new folder per restore, named by time and step.
        let folders: Vec<PathBuf> = fs::read_dir(&changed_root)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(folders.len(), 1);
        assert!(
            folders[0].to_string_lossy().ends_with("-step-3"),
            "{folders:?}"
        );
        let kept: Vec<String> = fs::read_dir(&folders[0])
            .unwrap()
            .flatten()
            .map(|e| fs::read_to_string(e.path()).unwrap())
            .collect();
        assert_eq!(kept, ["changed by the game"]);
        let n = note(&r).unwrap();
        assert!(
            n.contains("cache.bin") && n.contains("резервной копии нет"),
            "{n}"
        );
        assert!(n.contains("вы меняли сами"), "{n}");
        // Again: nothing more to do (idempotent after a power cut).
        let again = restore(&dir, &changed_root);
        assert!(
            again.restored.is_empty() && again.failed.is_empty(),
            "{again:?}"
        );
        // A file the user changed between runs gets a fresh backup.
        fs::write(&cfg, "user edit").unwrap();
        let files = watched(&ow, std::slice::from_ref(&m1));
        prepare(&dir, &files, 4).unwrap();
        fs::write(&cfg, "run 2").unwrap();
        restore(&dir, &changed_root);
        assert_eq!(fs::read_to_string(&cfg).unwrap(), "user edit");
        let _ = fs::remove_dir_all(&base);
    }

    /// A locked file: the restore fails honestly, the original and the mark are kept, the next
    /// `prepare` refuses, and a later restore puts it back.
    #[test]
    fn a_failed_restore_keeps_the_original_and_blocks_the_next_backup() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = std::env::temp_dir().join(format!("dxmod-guard-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let m1 = base.join(r"mods\A");
        let cfg = m1.join(r"SKSE\Plugins\A.ini");
        w(&cfg, "original");
        let dir = base.join("guard");
        let files = watched(&base.join("overwrite"), std::slice::from_ref(&m1));
        prepare(&dir, &files, 1).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&cfg, "changed").unwrap();
        // Another program holds the file without sharing.
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&cfg)
            .unwrap();
        let changed_root = base.join("changed");
        let r = restore(&dir, &changed_root);
        assert_eq!(r.failed, [cfg.display().to_string()], "{r:?}");
        assert!(r.no_backup.is_empty());
        let m = load(&dir);
        assert!(m.pending && m.failed == r.failed, "still due");
        let n = note(&r).unwrap();
        assert!(
            n.contains("Не удалось вернуть") && !n.contains("резервной копии нет"),
            "{n}"
        );
        assert!(blocked_text(&r).contains("A.ini"));
        // The next run's backup is refused: «changed» must never become the original.
        assert_eq!(prepare(&dir, &files, 2).unwrap_err().to_string(), PENDING);
        let backup = dir.join("files").join(m.files[0].backup.clone().unwrap());
        assert_eq!(fs::read_to_string(&backup).unwrap(), "original");
        drop(lock);
        let r = restore(&dir, &changed_root);
        assert_eq!(r.restored.len(), 1);
        assert!(!load(&dir).pending);
        assert_eq!(fs::read_to_string(&cfg).unwrap(), "original");
        prepare(&dir, &files, 2).unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    /// Read-only timing on the owner's build (`--ignored`): the watched set, a cold and a warm
    /// `prepare` into a scratch guard folder (backups are copies; the build is only read), and the
    /// comparison `restore` does. Nothing is restored here.
    #[test]
    #[ignore]
    fn real_build_guard_timing() {
        use std::time::Instant;
        let inst = Path::new(r"D:\TrueAE\TRUEAE_V54_EXT");
        let list = fs::read_to_string(inst.join(r"profiles\V5.4 NO-LORE\modlist.txt")).unwrap();
        let mods: Vec<PathBuf> = list
            .lines()
            .filter_map(|l| l.strip_prefix('+'))
            .map(|n| inst.join("mods").join(n.trim()))
            .collect();
        let t = Instant::now();
        let files = watched(&inst.join("overwrite"), &mods);
        let walk = t.elapsed();
        // Scratch on the build volume (D:), never in the owner's build.
        let dir = PathBuf::from(env!("DXMOD_HELPERS_DIR"))
            .join("..")
            .join("..")
            .join("dxmod-tests")
            .join(format!("guard-real-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let t = Instant::now();
        let m = prepare(&dir, &files, 1).unwrap();
        let cold = t.elapsed();
        let backed = m.files.iter().filter(|e| e.backup.is_some()).count();
        let t = Instant::now();
        let diff = changed(&load(&dir));
        let compare = t.elapsed();
        // A warm prepare after a clean run (the mark cleared as a restore would).
        let mut m2 = load(&dir);
        m2.pending = false;
        save(&dir, &m2).unwrap();
        let t = Instant::now();
        prepare(&dir, &files, 2).unwrap();
        let warm = t.elapsed();
        println!(
            "watched {} files in {walk:?}; prepare cold {cold:?} ({backed} backups), warm {warm:?}; \
             restore comparison {compare:?} ({} changed)",
            files.len(),
            diff.len()
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
