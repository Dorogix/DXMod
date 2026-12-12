//! Installing (and updating) DXMod into a folder, all or nothing.
//!
//! 1. **Copy**: every payload file is unpacked next to its place as `<name>.dxsetup-new`, the
//!    uninstaller (this exe without its payload) too. Cancel is honoured between files and inside
//!    big files.
//! 2. **Commit**: an existing file is renamed to `<name>.dxsetup-old` (the backup sits right next
//!    to it), then the new one takes its name. Files of the previous version that the new one no
//!    longer has go to a backup as well.
//! 3. **Shortcuts** «DXMod» on the desktop and in «Пуск» (when asked), **`uninstall.json`** (the
//!    list of installed files) and the **«Программы и компоненты» entry** in HKCU.
//! 4. **Finish**: the backups are deleted.
//!
//! Any error or a cancel before the finish rolls everything back from the journal: new files are
//! removed, backups take their names again, shortcuts and the registry entry are put back as they
//! were, folders the setup made are removed when empty. `dxmod-data` is never touched.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::check::{self, CheckCtx, Probe};
use crate::env::SetupEnv;
use crate::manifest::{self, Manifest, ShortcutRecord};
use crate::model::{InstallOptions, SetupProgress, SetupStage};
use crate::paths::{fold, same_path};
use crate::payload::{self, MANIFEST, Payload, UNINSTALLER};
use crate::registry::{self, Snapshot, UninstallEntry};
use crate::shortcuts::{self, SHORTCUT_NAME};

/// Suffix of a file being written.
pub const NEW_SUFFIX: &str = ".dxsetup-new";
/// Suffix of the previous version of a file until the install is finished.
pub const OLD_SUFFIX: &str = ".dxsetup-old";

/// Test hooks: fail or act at a given point of the copy.
#[derive(Default)]
pub struct Hooks {
    /// Fail with a write error when this many files are copied.
    pub fail_after_files: Option<u64>,
    /// Called after each copied file with the count so far (tests cancel from here).
    pub after_file: Option<Box<dyn Fn(u64) + Send + Sync>>,
    /// Fail right after the registry entry is written (the last undoable step).
    pub fail_after_registry: bool,
}

/// How the install ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done(PathBuf),
    Failed(String),
    Cancelled,
}

/// What the install needs besides the payload.
pub struct Job<'a> {
    pub payload: &'a Payload,
    pub env: &'a SetupEnv,
    pub opts: &'a InstallOptions,
    /// Update: the folder of the installed DXMod (the only allowed target).
    pub update_dir: Option<&'a str>,
    pub probe: &'a dyn Probe,
    pub cancel: &'a AtomicBool,
    pub hooks: &'a Hooks,
}

enum Stop {
    Failed(String),
    Cancelled,
}

/// `<path><suffix>` (`DXMod.exe` → `DXMod.exe.dxsetup-new`).
pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// A short Russian reason for an I/O error.
pub fn io_reason(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(32) | Some(33) => "файл занят другой программой".into(),
        Some(5) => "нет доступа".into(),
        Some(39) | Some(112) => "на диске кончилось место".into(),
        _ => e.to_string(),
    }
}

/// Everything done so far, to undo.
#[derive(Default)]
struct Journal {
    created_dirs: Vec<PathBuf>,
    staged: Vec<PathBuf>,
    /// (target, backup of the previous file).
    replaced: Vec<(PathBuf, Option<PathBuf>)>,
    /// (old file the new version no longer has, its backup).
    removed: Vec<(PathBuf, PathBuf)>,
    /// (shortcut, its previous bytes).
    shortcuts: Vec<(PathBuf, Option<Vec<u8>>)>,
    /// The registry entry before we wrote it.
    registry: Option<Snapshot>,
}

impl Journal {
    fn mkdirs(&mut self, dir: &Path) -> io::Result<()> {
        let missing: Vec<PathBuf> = dir.ancestors().take_while(|d| !d.exists()).map(Path::to_path_buf).collect();
        for d in missing.into_iter().rev() {
            fs::create_dir(&d)?;
            self.created_dirs.push(d);
        }
        Ok(())
    }

    /// Undoes everything; returns what could not be undone.
    fn rollback(&mut self, env: &SetupEnv) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(snap) = self.registry.take()
            && let Err(e) = registry::restore(env, &snap)
        {
            problems.push(format!("запись в «Программы и компоненты»: {}", io_reason(&e)));
        }
        for (path, old) in self.shortcuts.drain(..).rev() {
            let r = match old {
                Some(bytes) => fs::write(&path, bytes),
                None => remove_if_exists(&path),
            };
            if let Err(e) = r {
                problems.push(format!("ярлык «{}»: {}", path.display(), io_reason(&e)));
            }
        }
        for (target, backup) in self.removed.drain(..).rev() {
            if let Err(e) = fs::rename(&backup, &target) {
                problems.push(format!("«{}»: {}", target.display(), io_reason(&e)));
            }
        }
        for (target, backup) in self.replaced.drain(..).rev() {
            let r = remove_if_exists(&target).and_then(|_| match &backup {
                Some(b) => fs::rename(b, &target),
                None => Ok(()),
            });
            if let Err(e) = r {
                problems.push(format!("«{}»: {}", target.display(), io_reason(&e)));
            }
        }
        for tmp in self.staged.drain(..) {
            if let Err(e) = remove_if_exists(&tmp) {
                problems.push(format!("«{}»: {}", tmp.display(), io_reason(&e)));
            }
        }
        for d in self.created_dirs.drain(..).rev() {
            let _ = fs::remove_dir(&d);
        }
        problems
    }

    /// Deletes the backups of a finished install (what cannot go now stays as `*.dxsetup-old`
    /// and is cleaned by the next install or the uninstaller).
    fn finish(&mut self) {
        for (_, backup) in self.replaced.drain(..) {
            if let Some(b) = backup {
                let _ = remove_file_force(&b);
            }
        }
        for (_, backup) in self.removed.drain(..) {
            let _ = remove_file_force(&backup);
        }
        self.staged.clear();
        self.shortcuts.clear();
        self.registry = None;
        self.created_dirs.clear();
    }
}

/// Removes a file; a missing one is fine.
pub fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// Removes a file, clearing «только чтение» first when that is what stops it.
pub fn remove_file_force(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let meta = fs::symlink_metadata(path)?;
            let mut perms = meta.permissions();
            if !perms.readonly() {
                return Err(e);
            }
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            fs::set_permissions(path, perms)?;
            fs::remove_file(path)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

struct Progress<'a> {
    emit: &'a mut dyn FnMut(SetupProgress),
    files_done: u64,
    files_total: u64,
    bytes_done: u64,
    bytes_total: u64,
    last_emit_bytes: u64,
}

impl Progress<'_> {
    fn send(&mut self, stage: SetupStage, current: Option<String>, error: Option<String>) {
        (self.emit)(SetupProgress {
            stage,
            files_done: self.files_done,
            files_total: self.files_total,
            bytes_done: self.bytes_done,
            bytes_total: self.bytes_total,
            current,
            error,
        });
        self.last_emit_bytes = self.bytes_done;
    }
}

/// Runs the install; every stage, the last one included (`done` / `failed` / `cancelled`), goes
/// through `emit`.
pub fn install(job: &Job, emit: &mut dyn FnMut(SetupProgress)) -> Outcome {
    let mut p = Progress {
        emit,
        files_done: 0,
        files_total: job.payload.file_count(),
        bytes_done: 0,
        bytes_total: job.payload.unpacked_bytes(),
        last_emit_bytes: 0,
    };
    p.send(SetupStage::Preparing, None, None);
    let mut journal = Journal::default();
    match run(job, &mut journal, &mut p) {
        Ok(dir) => {
            journal.finish();
            p.send(SetupStage::Done, None, None);
            Outcome::Done(dir)
        }
        Err(stop) => {
            let problems = journal.rollback(job.env);
            let tail = if problems.is_empty() {
                "Установка отменена, папка возвращена как была.".to_string()
            } else {
                format!("Установка отменена, но вернуть всё не удалось: {}.", problems.join("; "))
            };
            match stop {
                Stop::Cancelled if problems.is_empty() => {
                    p.send(SetupStage::Cancelled, None, None);
                    Outcome::Cancelled
                }
                Stop::Cancelled => {
                    let msg = format!("Установка остановлена. {tail}");
                    p.send(SetupStage::Failed, None, Some(msg.clone()));
                    Outcome::Failed(msg)
                }
                Stop::Failed(why) => {
                    let msg = format!("{why} {tail}");
                    p.send(SetupStage::Failed, None, Some(msg.clone()));
                    Outcome::Failed(msg)
                }
            }
        }
    }
}

fn cancelled(job: &Job) -> Result<(), Stop> {
    if job.cancel.load(Ordering::SeqCst) { Err(Stop::Cancelled) } else { Ok(()) }
}

fn run(job: &Job, j: &mut Journal, p: &mut Progress) -> Result<PathBuf, Stop> {
    let payload = job.payload;
    // 0. The folder, once more (the window checked it, but things change).
    let rels: Vec<&str> = payload.entries.iter().map(|e| e.rel.as_str()).collect();
    let exe_names = manifest::exe_names(rels.iter().copied().chain([UNINSTALLER]));
    let ctx = CheckCtx {
        need_bytes: payload.unpacked_bytes() + check::DATA_MARGIN,
        update_dir: job.update_dir,
        installed_version: None,
        exe_names: exe_names.clone(),
        own_files: payload_own_files(payload),
        probe: job.probe,
    };
    let checked = check::check_dir(&job.opts.dir, &ctx);
    if let Some(problem) = checked.problem {
        return Err(Stop::Failed(problem));
    }
    let dir = PathBuf::from(&checked.dir);
    if checked.running {
        return Err(Stop::Failed(
            "DXMod запущен из этой папки — закройте его и нажмите «Установить» снова.".into(),
        ));
    }
    cancelled(job)?;
    j.mkdirs(&dir).map_err(|e| Stop::Failed(format!("Не удалось создать папку «{}»: {}.", dir.display(), io_reason(&e))))?;
    let old = manifest::read(&dir).ok();

    // 1. Copy next to the places.
    let mut zip = payload.open_archive().map_err(|e| Stop::Failed(e.message()))?;
    let mut commits: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    let mut buf = vec![0u8; 1 << 20];
    for entry in &payload.entries {
        cancelled(job)?;
        let target = dir.join(&entry.rel);
        let tmp = with_suffix(&target, NEW_SUFFIX);
        if let Some(parent) = target.parent() {
            j.mkdirs(parent).map_err(|e| write_failed(&entry.rel, &e))?;
        }
        remove_if_exists(&tmp).map_err(|e| write_failed(&entry.rel, &e))?;
        j.staged.push(tmp.clone());
        if job.hooks.fail_after_files == Some(p.files_done) {
            return Err(write_failed(&entry.rel, &io::Error::from_raw_os_error(32)));
        }
        let mut src = zip.by_index(entry.index).map_err(|e| corrupt(&entry.rel, &e.to_string()))?;
        let mut out = File::create(&tmp).map_err(|e| write_failed(&entry.rel, &e))?;
        loop {
            cancelled(job)?;
            let n = src.read(&mut buf).map_err(|e| corrupt(&entry.rel, &e.to_string()))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| write_failed(&entry.rel, &e))?;
            p.bytes_done += n as u64;
            if p.bytes_done - p.last_emit_bytes >= 4 << 20 {
                p.send(SetupStage::Copying, Some(entry.rel.clone()), None);
            }
        }
        out.sync_all().map_err(|e| write_failed(&entry.rel, &e))?;
        drop(out);
        p.files_done += 1;
        p.send(SetupStage::Copying, Some(entry.rel.clone()), None);
        commits.push((entry.rel.clone(), target, tmp));
        if let Some(cb) = &job.hooks.after_file {
            cb(p.files_done);
        }
    }
    drop(zip);
    // The uninstaller: this very exe without its payload.
    cancelled(job)?;
    let target = dir.join(UNINSTALLER);
    let tmp = with_suffix(&target, NEW_SUFFIX);
    remove_if_exists(&tmp).map_err(|e| write_failed(UNINSTALLER, &e))?;
    j.staged.push(tmp.clone());
    let copied = File::create(&tmp)
        .and_then(|mut f| payload::copy_without_payload(&job.env.own_exe, payload.pe_end, &mut f).and_then(|n| f.sync_all().map(|_| n)));
    match copied {
        Ok(n) if n == payload.pe_end => {}
        Ok(_) => return Err(Stop::Failed("Не удалось записать «Удалить DXMod.exe»: установщик прочитан не полностью.".into())),
        Err(e) => return Err(write_failed(UNINSTALLER, &e)),
    }
    p.bytes_done += payload.pe_end;
    p.files_done += 1;
    p.send(SetupStage::Copying, Some(UNINSTALLER.into()), None);
    commits.push((UNINSTALLER.into(), target, tmp));
    if let Some(cb) = &job.hooks.after_file {
        cb(p.files_done);
    }
    cancelled(job)?;

    // 2. Commit.
    for (rel, target, tmp) in &commits {
        let backup = take_old(target, rel)?;
        j.replaced.push((target.clone(), backup));
        fs::rename(tmp, target).map_err(|e| write_failed(rel, &e))?;
    }
    let new_set: Vec<String> = commits.iter().map(|(r, _, _)| fold(r)).collect();
    if let Some(old) = &old {
        for rel in old.safe_files() {
            if new_set.contains(&fold(&rel)) {
                continue;
            }
            let target = dir.join(&rel);
            if !target.is_file() {
                continue;
            }
            let backup = with_suffix(&target, OLD_SUFFIX);
            remove_if_exists(&backup).map_err(|e| write_failed(&rel, &e))?;
            fs::rename(&target, &backup).map_err(|e| write_failed(&rel, &e))?;
            j.removed.push((target, backup));
        }
    }
    cancelled(job)?;

    // 3. Shortcuts.
    let mut wanted: Vec<PathBuf> = Vec::new();
    if job.opts.desktop_shortcut
        && let Some(d) = &job.env.desktop
    {
        wanted.push(d.join(SHORTCUT_NAME));
    }
    if job.opts.start_menu_shortcut
        && let Some(d) = &job.env.programs
    {
        wanted.push(d.join(SHORTCUT_NAME));
    }
    p.send(SetupStage::Shortcuts, (!wanted.is_empty()).then(|| "Ярлыки".to_string()), None);
    for link in &wanted {
        j.shortcuts.push((link.clone(), fs::read(link).ok()));
    }
    let main_exe = dir.join(payload::MAIN_EXE);
    shortcuts::create(&wanted, &main_exe, &dir)
        .map_err(|why| Stop::Failed(format!("Не удалось создать ярлык DXMod: {why}.")))?;
    let mut records: Vec<ShortcutRecord> = wanted
        .iter()
        .map(|l| ShortcutRecord {
            path: l.to_string_lossy().into_owned(),
            sha256: shortcuts::sha256_hex(l).unwrap_or_default(),
        })
        .collect();
    // Shortcuts of the previous install that are still ours stay listed.
    if let Some(old) = &old {
        for s in &old.shortcuts {
            let path = Path::new(&s.path);
            if !records.iter().any(|r| same_path(Path::new(&r.path), path))
                && shortcuts::is_ours(path, &dir, Some(&s.sha256))
            {
                records.push(s.clone());
            }
        }
    }
    cancelled(job)?;

    // 4. The list of installed files.
    let list = Manifest {
        product: manifest::PRODUCT.into(),
        version: payload.version.clone(),
        files: commits.iter().map(|(r, _, _)| r.clone()).collect(),
        shortcuts: records,
    };
    let target = dir.join(MANIFEST);
    let tmp = with_suffix(&target, NEW_SUFFIX);
    j.staged.push(tmp.clone());
    fs::write(&tmp, manifest::to_bytes(&list)).map_err(|e| write_failed(MANIFEST, &e))?;
    let backup = take_old(&target, MANIFEST)?;
    j.replaced.push((target.clone(), backup));
    fs::rename(&tmp, &target).map_err(|e| write_failed(MANIFEST, &e))?;

    // 5. «Программы и компоненты».
    p.send(SetupStage::Registering, None, None);
    let snap = registry::snapshot(job.env).map_err(|e| registry_failed(&e))?;
    j.registry = Some(snap);
    let entry = UninstallEntry {
        version: payload.version.clone(),
        dir: dir.to_string_lossy().into_owned(),
        estimated_size_kb: u32::try_from(payload.unpacked_bytes().div_ceil(1024)).unwrap_or(u32::MAX),
    };
    registry::write(job.env, &entry).map_err(|e| registry_failed(&e))?;
    if job.hooks.fail_after_registry {
        return Err(registry_failed(&io::Error::from_raw_os_error(5)));
    }
    cancelled(job)?;
    Ok(dir)
}

/// Moves an existing `target` out of the way to `<target>.dxsetup-old`.
fn take_old(target: &Path, rel: &str) -> Result<Option<PathBuf>, Stop> {
    match fs::symlink_metadata(target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(write_failed(rel, &e)),
        Ok(m) if m.is_dir() => Err(Stop::Failed(format!(
            "Не удалось записать «{rel}»: на этом месте лежит папка с таким же именем."
        ))),
        Ok(_) => {
            let backup = with_suffix(target, OLD_SUFFIX);
            remove_if_exists(&backup).map_err(|e| write_failed(rel, &e))?;
            fs::rename(target, &backup).map_err(|e| write_failed(rel, &e))?;
            Ok(Some(backup))
        }
    }
}

fn write_failed(rel: &str, e: &io::Error) -> Stop {
    Stop::Failed(format!("Не удалось записать «{rel}»: {}.", io_reason(e)))
}

fn corrupt(rel: &str, why: &str) -> Stop {
    Stop::Failed(format!(
        "Данные установщика повреждены («{rel}»: {why}) — скачайте DXMod-Setup.exe заново."
    ))
}

fn registry_failed(e: &io::Error) -> Stop {
    Stop::Failed(format!("Не удалось записать DXMod в «Программы и компоненты»: {}.", io_reason(e)))
}

/// Removes leftovers of an interrupted run next to the given files (`*.dxsetup-new`,
/// `*.dxsetup-old` of exactly these names).
pub fn clean_temp_names(dir: &Path, rels: &[String]) {
    for rel in rels {
        let target = dir.join(rel);
        let _ = remove_if_exists(&with_suffix(&target, NEW_SUFFIX));
        let _ = remove_file_force(&with_suffix(&target, OLD_SUFFIX));
    }
}

/// Shared by the window and the tests: the folder to use for an update, the payload's exe names.
pub fn payload_exe_names(payload: &Payload) -> Vec<String> {
    manifest::exe_names(payload.entries.iter().map(|e| e.rel.as_str()).chain([UNINSTALLER]))
}

/// Every relative name the setup writes into the program folder: the payload's files, the
/// uninstaller and `uninstall.json` (for [`check::clashes`]).
pub fn payload_own_files(payload: &Payload) -> Vec<String> {
    own_files(payload.entries.iter().map(|e| e.rel.as_str()))
}

/// `rels` plus the uninstaller and `uninstall.json`.
pub fn own_files<'a>(rels: impl Iterator<Item = &'a str>) -> Vec<String> {
    rels.map(str::to_string).chain([UNINSTALLER.to_string(), MANIFEST.to_string()]).collect()
}
