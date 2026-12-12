//! Building the mod folder from extracted files.
//!
//! Everything happens in a work folder OUTSIDE the mods folder (the caller uses
//! `<instance>\dxmod\staging\<id>\`, on the instance's volume), so MO2 never sees a half
//! installed mod:
//! 1. the planned files are moved (copied when one source feeds several destinations) from the
//!    extracted archive into `<work>\mod\` (destinations are checked against `..`/absolute
//!    paths again: FOMOD destinations come from XML);
//! 2. `meta.ini` is written there ([`super::meta::build_meta_ini`]);
//! 3. the folder goes into `<mods>\<name>`:
//!    - **new**: refused if the folder exists; one rename;
//!    - **replace**: the old folder is moved to `<replaced>\<name>-<stamp>\` first (never
//!      deleted); if the new folder cannot be put in place, the old one is moved back. The old
//!      folder is only ever **renamed**, never copied and deleted, so a failure cannot leave it
//!      half removed: when `<replaced>` is on another volume than the mods folder, it goes to
//!      the hidden `<mods>\.dxmod-replaced\<name>-<stamp>\` instead ([`REPLACED_FALLBACK`]);
//!    - **merge**: every file that would be overwritten is moved to `<replaced>\<name>-<stamp>\`
//!      (same relative path) before the new one is moved in; on failure everything done is
//!      undone in reverse order (a file is renamed, or copied and then removed whole).
//!
//!    When the mods folder is on another volume than the work folder, the folder is copied
//!    into a hidden temporary folder inside the mods folder (MO2 and DXMod skip hidden folders)
//!    and renamed from there.
//! 4. The work folder is removed on success and on failure.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use super::CANCELLED;
use super::meta::{ModMeta, build_meta_ini, keep_user_state};
use super::paths;
use crate::plan::InstallPlan;

/// What to do when a mod with the name exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMode {
    New,
    Replace,
    Merge,
}

/// Inputs of [`install`].
pub struct InstallRequest<'a> {
    pub plan: &'a InstallPlan,
    /// Folder with the extracted archive (paths as the plan's `source`).
    pub staging_src: &'a Path,
    /// Work folder of this install (holds `staging_src` and the new `mod` folder); removed at
    /// the end, success or not.
    pub work: &'a Path,
    /// `<instance>\dxmod\replaced`.
    pub replaced_dir: &'a Path,
    pub mods_dir: &'a Path,
    /// Validated folder name ([`paths::validate_mod_name`]).
    pub name: &'a str,
    pub mode: InstallMode,
    pub meta: &'a ModMeta,
    /// Timestamp for backup folder names, e.g. `2026-11-14_13-05-00`.
    pub stamp: &'a str,
    pub cancel: &'a AtomicBool,
    /// `progress(done, total)` in files.
    pub progress: &'a dyn Fn(usize, usize),
}

/// Result of [`install`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    /// `<mods>\<name>` (the existing folder's spelling for replace / merge).
    pub mod_dir: PathBuf,
    pub name: String,
    /// Files installed (meta.ini not counted).
    pub files: usize,
    /// Plugins at the mod root.
    pub plugins: Vec<String>,
    /// A mod folder with that name existed (replace / merge).
    pub existed: bool,
    /// Where the old folder (replace) or the overwritten files (merge) were moved.
    pub replaced: Option<PathBuf>,
    /// Files of the old folder overwritten by a merge.
    pub overwritten: usize,
}

/// Writes `data` to `path` through a temporary file and a rename.
pub fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".dxmod-tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, data).map_err(|e| format!("Не удалось записать {}: {e}", path.display()))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Не удалось записать {}: {e}", path.display())
    })
}

const ERROR_NOT_SAME_DEVICE: i32 = 17;

/// Hidden folder of the mods folder that keeps replaced mod folders when the instance's
/// `dxmod\replaced` is on another volume (a rename instead of a copy; MO2 and DXMod skip
/// hidden folders).
pub const REPLACED_FALLBACK: &str = ".dxmod-replaced";

fn cross_device(e: &io::Error) -> bool {
    e.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE)
}

/// `fs::rename`. Tests can make folders act as separate volumes ([`test_volumes`]).
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(test)]
    if test_volumes::split(from, to) {
        return Err(io::Error::from_raw_os_error(ERROR_NOT_SAME_DEVICE));
    }
    fs::rename(from, to)
}

#[cfg(windows)]
fn set_hidden(path: &Path, hidden: bool) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, GetFileAttributesW, SetFileAttributesW,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 path that outlives both calls.
    unsafe {
        let attrs = GetFileAttributesW(wide.as_ptr());
        if attrs == u32::MAX {
            return;
        }
        let new = if hidden {
            attrs | FILE_ATTRIBUTE_HIDDEN
        } else {
            attrs & !FILE_ATTRIBUTE_HIDDEN
        };
        SetFileAttributesW(wide.as_ptr(), new | (attrs & FILE_ATTRIBUTE_DIRECTORY));
    }
}

#[cfg(not(windows))]
fn set_hidden(_path: &Path, _hidden: bool) {}

/// Recursive copy of a folder.
fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let p = e.path();
        let t = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&p, &t)?;
        } else {
            fs::copy(&p, &t)?;
        }
    }
    Ok(())
}

/// Moves a **file**; across volumes it is copied, then the source removed. A file is removed
/// whole or not at all, so a failure never leaves a half-deleted source. (Folders are never
/// moved by copy + delete: see [`stash_folder`] and [`place_folder`].)
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    match rename(from, to) {
        Err(e) if cross_device(&e) => {
            fs::copy(from, to)?;
            fs::remove_file(from)
        }
        r => r,
    }
}

/// `<mods>\.dxmod-replaced`, created hidden.
fn fallback_root(mods_dir: &Path) -> Result<PathBuf, String> {
    let root = mods_dir.join(REPLACED_FALLBACK);
    fs::create_dir_all(&root).map_err(|e| format!("Не удалось создать {}: {e}", root.display()))?;
    set_hidden(&root, true);
    Ok(root)
}

/// Moves the old mod folder `target` out of the way for a replace, with one rename and never
/// by copy + delete (a failure leaves it untouched): into `<replaced>\<name>-<stamp>`, or, when
/// `<replaced>` is on another volume, into the hidden `<mods>\.dxmod-replaced\<name>-<stamp>`
/// (the mods folder's own volume). Returns where it went.
fn stash_folder(
    target: &Path,
    replaced_dir: &Path,
    mods_dir: &Path,
    name: &str,
    stamp: &str,
) -> Result<PathBuf, String> {
    let refused = |to: &Path, e: &io::Error| {
        format!(
            "Не удалось убрать старую версию мода «{name}» в {}: {e}. Возможно, её файлы открыты \
             другой программой. Ничего не изменено: старая версия на месте.",
            to.display()
        )
    };
    fs::create_dir_all(replaced_dir)
        .map_err(|e| format!("Не удалось создать {}: {e}", replaced_dir.display()))?;
    let backup = unique_dir(replaced_dir, name, stamp);
    match rename(target, &backup) {
        Ok(()) => return Ok(backup),
        Err(e) if !cross_device(&e) => return Err(refused(&backup, &e)),
        Err(_) => {}
    }
    let root = fallback_root(mods_dir)?;
    let backup = unique_dir(&root, name, stamp);
    rename(target, &backup).map_err(|e| {
        let _ = fs::remove_dir(&root); // only when empty
        refused(&backup, &e)
    })?;
    Ok(backup)
}

/// Puts the finished folder `built` at `target` (which must not exist).
fn place_folder(built: &Path, target: &Path, mods_dir: &Path, stamp: &str) -> Result<(), String> {
    match rename(built, target) {
        Ok(()) => Ok(()),
        Err(e) if cross_device(&e) => {
            // Copy into a hidden folder of the mods folder, then one rename.
            let tmp = mods_dir.join(format!(".dxmod-installing-{stamp}"));
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir_all(&tmp).map_err(|e| format!("Не удалось создать {}: {e}", tmp.display()))?;
            set_hidden(&tmp, true);
            let copied = copy_dir(built, &tmp).and_then(|()| rename(&tmp, target));
            match copied {
                Ok(()) => {
                    set_hidden(target, false);
                    Ok(())
                }
                Err(e) => {
                    let _ = fs::remove_dir_all(&tmp);
                    Err(format!("Не удалось перенести мод в {}: {e}", target.display()))
                }
            }
        }
        Err(e) => Err(format!(
            "Не удалось перенести мод в {}: {e}. Закройте программы, которые могут держать \
             файлы в папке модов, и повторите.",
            target.display()
        )),
    }
}

/// `<dir>\<name>-<stamp>` (with `_2`, `_3`... when taken).
fn unique_dir(dir: &Path, name: &str, stamp: &str) -> PathBuf {
    let base = format!("{name}-{stamp}");
    let mut p = dir.join(&base);
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{base}_{n}"));
        n += 1;
    }
    p
}

/// The existing folder named `name` in `mods_dir`, in its own spelling (case-insensitive).
fn existing_folder(mods_dir: &Path, name: &str) -> Option<PathBuf> {
    let want = name.to_lowercase();
    fs::read_dir(mods_dir).ok()?.flatten().find_map(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        (n.to_lowercase() == want).then(|| e.path())
    })
}

/// Every file below `dir` as `/`-separated relative paths.
fn walk(dir: &Path) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d)? {
            let e = e?;
            let p = e.path();
            if e.file_type()?.is_dir() {
                stack.push(p);
            } else {
                let rel = p.strip_prefix(dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                out.push(rel);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Removes the work folder when dropped.
struct WorkGuard<'a>(&'a Path);

impl Drop for WorkGuard<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0);
    }
}

/// The validated name and the existing folder of that name, or the refusal of [`install`]
/// that depends only on the name, the mode and the mods folder.
fn target_of(mods_dir: &Path, name: &str, mode: InstallMode) -> Result<(String, Option<PathBuf>), String> {
    let name = paths::validate_mod_name(name)?;
    let existing = existing_folder(mods_dir, &name);
    if let Some(e) = &existing
        && !e.is_dir()
    {
        return Err(format!("В папке модов есть файл «{name}», а не папка: выберите другое имя."));
    }
    if mode == InstallMode::New && existing.is_some() {
        return Err(format!(
            "Мод «{name}» уже установлен. Выберите «Заменить», «Объединить» или другое имя."
        ));
    }
    Ok((name, existing))
}

/// The refusals of [`install`] known before any file is prepared (invalid name, a file in
/// the way, «new» over an existing mod): callers check them first, because preparing the
/// files may use up a FOMOD session. Returns the validated name.
pub fn check_target(mods_dir: &Path, name: &str, mode: InstallMode) -> Result<String, String> {
    target_of(mods_dir, name, mode).map(|(name, _)| name)
}

/// Installs the plan as `<mods>\<name>` (see the module docs).
pub fn install(req: InstallRequest) -> Result<InstallOutcome, String> {
    let _guard = WorkGuard(req.work);
    let (name, existing) = target_of(req.mods_dir, req.name, req.mode)?;
    let cancelled = || req.cancel.load(Ordering::Relaxed);

    // 1. The new folder in the work area.
    let built = req.work.join("mod");
    let _ = fs::remove_dir_all(&built);
    fs::create_dir_all(&built).map_err(|e| format!("Не удалось создать {}: {e}", built.display()))?;
    let files = req.plan.resolved();
    let mut uses: HashMap<String, usize> = HashMap::new();
    for f in &files {
        *uses.entry(crate::source::norm(&f.source)).or_default() += 1;
    }
    let total = files.len();
    for (k, f) in files.iter().enumerate() {
        if cancelled() {
            return Err(CANCELLED.to_string());
        }
        let dest = match paths::sanitize(&f.dest) {
            Ok(Some(d)) => d.path,
            Ok(None) => continue,
            Err(e) => return Err(e.message()),
        };
        let src_rel = paths::sanitize(&f.source)
            .map_err(|e| e.message())?
            .map(|s| s.path)
            .ok_or_else(|| format!("Пустой путь в плане установки: «{}»", f.source))?;
        let src = req.staging_src.join(src_rel.replace('/', "\\"));
        let dst = built.join(dest.replace('/', "\\"));
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Не удалось создать {}: {e}", parent.display()))?;
        }
        let left = uses.get_mut(&crate::source::norm(&f.source)).map(|n| {
            *n -= 1;
            *n
        });
        let r = if left == Some(0) { rename(&src, &dst) } else { fs::copy(&src, &dst).map(|_| ()) };
        r.map_err(|e| {
            format!("Файл «{}» из архива не удалось перенести в папку мода: {e}", f.source)
        })?;
        (req.progress)(k + 1, total);
    }

    // 2. meta.ini: the archive's own meta.ini, else the old mod's, is the starting point; when
    //    both exist, the user's fields of the old one (notes, colour, categories, Nexus state,
    //    plugin settings...) are kept over the shipped ones. The install fields are then
    //    written from the download as MO2 does.
    let built_meta = built.join("meta.ini");
    let from_archive = fs::read(&built_meta).ok();
    let from_old = existing.as_ref().and_then(|e| fs::read(e.join("meta.ini")).ok());
    let merge = req.mode == InstallMode::Merge && existing.is_some();
    let base = match (from_archive, from_old) {
        (Some(shipped), Some(old)) => Some(keep_user_state(&shipped, &old, merge)),
        (shipped, old) => shipped.or(old),
    };
    atomic_write(&built_meta, &build_meta_ini(base.as_deref(), req.meta, merge))?;
    let plugins = req.plan.plugins();
    let installed_files = files.len();
    if cancelled() {
        return Err(CANCELLED.to_string());
    }

    // 3. Into the mods folder.
    match (existing, req.mode) {
        (None, _) => {
            let target = req.mods_dir.join(&name);
            place_folder(&built, &target, req.mods_dir, req.stamp)?;
            Ok(InstallOutcome {
                mod_dir: target,
                name,
                files: installed_files,
                plugins,
                existed: false,
                replaced: None,
                overwritten: 0,
            })
        }
        (Some(target), InstallMode::Replace | InstallMode::New) => {
            let real_name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
            let backup = stash_folder(&target, req.replaced_dir, req.mods_dir, &real_name, req.stamp)?;
            if let Err(e) = place_folder(&built, &target, req.mods_dir, req.stamp) {
                // Put the old version back (the backup is on the mods folder's volume: a rename).
                return match rename(&backup, &target) {
                    Ok(()) => Err(format!("{e} Старая версия мода возвращена на место.")),
                    Err(e2) => Err(format!(
                        "{e} Старую версию не удалось вернуть ({e2}): она целиком лежит в {}.",
                        backup.display()
                    )),
                };
            }
            Ok(InstallOutcome {
                mod_dir: target,
                name: real_name,
                files: installed_files,
                plugins,
                existed: true,
                replaced: Some(backup),
                overwritten: 0,
            })
        }
        (Some(target), InstallMode::Merge) => {
            let real_name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
            let backup = unique_dir(req.replaced_dir, &real_name, req.stamp);
            let new_files = walk(&built).map_err(|e| format!("Не удалось прочитать {}: {e}", built.display()))?;
            // Journal: (moved_from, moved_to) in order, undone in reverse on failure.
            let mut journal: Vec<(PathBuf, PathBuf)> = Vec::new();
            let mut overwritten = 0usize;
            let mut result: Result<(), String> = Ok(());
            for rel in &new_files {
                let win = rel.replace('/', "\\");
                let dst = target.join(&win);
                let src = built.join(&win);
                let step = (|| -> Result<(), String> {
                    if dst.is_file() {
                        let b = backup.join(&win);
                        if let Some(p) = b.parent() {
                            fs::create_dir_all(p).map_err(|e| format!("Не удалось создать {}: {e}", p.display()))?;
                        }
                        move_file(&dst, &b).map_err(|e| {
                            format!("Не удалось сохранить старый файл {} перед заменой: {e}", dst.display())
                        })?;
                        journal.push((dst.clone(), b));
                        overwritten += 1;
                    }
                    if let Some(p) = dst.parent() {
                        fs::create_dir_all(p).map_err(|e| format!("Не удалось создать {}: {e}", p.display()))?;
                    }
                    move_file(&src, &dst).map_err(|e| format!("Не удалось записать {}: {e}", dst.display()))?;
                    journal.push((src.clone(), dst.clone()));
                    Ok(())
                })();
                if let Err(e) = step {
                    result = Err(e);
                    break;
                }
            }
            if let Err(e) = result {
                let mut lost = Vec::new();
                for (from, to) in journal.iter().rev() {
                    if move_file(to, from).is_err() {
                        lost.push(to.display().to_string());
                    }
                }
                return Err(if lost.is_empty() {
                    format!("{e} Изменения в папке мода отменены.")
                } else {
                    format!("{e} Не удалось вернуть: {}.", lost.join(", "))
                });
            }
            Ok(InstallOutcome {
                mod_dir: target,
                name: real_name,
                files: installed_files,
                plugins,
                existed: true,
                replaced: (overwritten > 0).then_some(backup),
                overwritten,
            })
        }
    }
}

/// Simulated volumes for tests (per thread): a rename between paths whose volumes differ fails
/// with `ERROR_NOT_SAME_DEVICE`, like a real move across drives.
#[cfg(test)]
pub(crate) mod test_volumes {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    thread_local! {
        static ROOTS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    }

    /// Folders that act as volumes of their own on this thread (empty = one volume).
    pub fn set(roots: Vec<PathBuf>) {
        ROOTS.with(|r| *r.borrow_mut() = roots);
    }

    /// The deepest listed root `p` is in (`None` = the common volume).
    fn volume(p: &Path) -> Option<PathBuf> {
        ROOTS.with(|r| {
            r.borrow()
                .iter()
                .filter(|root| p.starts_with(root))
                .max_by_key(|root| root.components().count())
                .cloned()
        })
    }

    pub(super) fn split(a: &Path, b: &Path) -> bool {
        volume(a) != volume(b)
    }
}
