//! Copies of a profile's list files and INIs taken before DXMod rewrites them, in
//! `<instance>\dxmod\backups\<yyyy-MM-dd_HH-mm-ss>\`: always before a launch, at most once
//! per [`EDIT_INTERVAL`] before mod or plugin list edits. The newest [`KEEP`] are kept.
//!
//! Two backups in the same second never share a folder: the folder is created with
//! `create_dir` (which fails when it exists, also against another thread or process) and the
//! next free `_2`, `_3`… is taken. The log names why each backup was made (`profile backup
//! (install): …`).
//!
//! **A starter-pack run makes one backup** ([`reason::STARTER`], before its first write) and
//! none for the writes of its own installs: while its [`CoveredBackups`] guard lives on the run
//! thread, a backup asked for there (install, auto section) is not made and the strict ones
//! return the run's backup — it holds the state before every write of the run. So a run of 30
//! mods adds one folder, the backup that undoes the whole run survives the run's pruning, and
//! the user's own previous backups are not pushed out by near-identical in-between copies.
//! Backups of other threads (the user's edits, a launch) are made as always.
//!
//! Both backup functions are also where «Машина времени» hears of every DXMod change of the
//! profile ([`Core::timeline_note`], before the write): see [`crate::timeline`].

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use doryx_core::Instance;

use crate::error::{AppError, AppResult};
use crate::launch::find_file_ci;
use crate::recovery::instance_data_dir;
use crate::state::{Core, Session, lock};

/// Backup folders kept per instance.
pub const KEEP: usize = 20;
/// Minimum time between two backups made for list edits.
pub const EDIT_INTERVAL: Duration = Duration::from_secs(60);
/// Profile list files.
pub const LIST_FILES: [&str; 4] = [
    "modlist.txt",
    "plugins.txt",
    "loadorder.txt",
    "lockedorder.txt",
];
/// Game INIs (in the profile, and in My Games for profiles without local settings).
const INI_FILES: [&str; 3] = ["Skyrim.ini", "SkyrimPrefs.ini", "SkyrimCustom.ini"];
/// Subfolder of a backup for the My Games INIs.
pub const MY_GAMES_SUBDIR: &str = "My Games";

/// `<instance>\dxmod\backups`.
pub fn backups_dir(inst: &Instance) -> PathBuf {
    instance_data_dir(inst).join("backups")
}

/// Copies the profile's list files and INIs (and the INIs in `my_games`, if given) into a
/// new folder below `backups`, then prunes old folders. Returns the new folder, or `None`
/// when none of the files exist.
pub fn write_backup(
    backups: &Path,
    profile_dir: &Path,
    my_games: Option<&Path>,
) -> io::Result<Option<PathBuf>> {
    let mut files: Vec<(PathBuf, PathBuf)> = Vec::new();
    for name in LIST_FILES.iter().chain(INI_FILES.iter()) {
        if let Some(src) = find_file_ci(profile_dir, name) {
            let rel = PathBuf::from(src.file_name().unwrap_or_default());
            files.push((src, rel));
        }
    }
    if let Some(dir) = my_games {
        for name in INI_FILES {
            if let Some(src) = find_file_ci(dir, name) {
                let rel = Path::new(MY_GAMES_SUBDIR).join(src.file_name().unwrap_or_default());
                files.push((src, rel));
            }
        }
    }
    if files.is_empty() {
        return Ok(None);
    }
    let dir = new_backup_dir(backups)?;
    let copied = files.iter().try_for_each(|(src, rel)| {
        let dest = dir.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, &dest).map(|_| ())
    });
    if let Err(e) = copied {
        let _ = fs::remove_dir_all(&dir);
        return Err(e);
    }
    prune(backups, KEEP)?;
    Ok(Some(dir))
}

/// Creates `<backups>\<timestamp>` (`_2`, `_3`, ... when that second is taken).
fn new_backup_dir(backups: &Path) -> io::Result<PathBuf> {
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
    new_backup_dir_at(backups, &stamp)
}

/// Creates `<backups>\<stamp>`, else the first free `<stamp>_<n>`. `create_dir` is atomic, so
/// a folder another backup has just made is never reused.
fn new_backup_dir_at(backups: &Path, stamp: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(backups)?;
    let mut n = 1u32;
    loop {
        let name = if n == 1 {
            stamp.to_string()
        } else {
            format!("{stamp}_{n}")
        };
        let dir = backups.join(name);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Sort key of a backup folder name `yyyy-MM-dd_HH-mm-ss[_n]`; `None` for other names.
pub(crate) fn backup_key(name: &str) -> Option<(String, u32)> {
    let b = name.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let stamp_ok = b[..19].iter().enumerate().all(|(i, c)| match i {
        4 | 7 | 13 | 16 => *c == b'-',
        10 => *c == b'_',
        _ => c.is_ascii_digit(),
    });
    if !stamp_ok {
        return None;
    }
    let n = match &name[19..] {
        "" => 1,
        rest => rest.strip_prefix('_')?.parse().ok()?,
    };
    Some((name[..19].to_string(), n))
}

/// Deletes all but the newest `keep` backup folders (other folders are left alone).
/// Returns how many were deleted.
pub fn prune(backups: &Path, keep: usize) -> io::Result<usize> {
    let mut dirs: Vec<((String, u32), PathBuf)> = fs::read_dir(backups)?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| backup_key(&e.file_name().to_string_lossy()).map(|k| (k, e.path())))
        .collect();
    dirs.sort();
    let excess = dirs.len().saturating_sub(keep);
    Ok(dirs
        .into_iter()
        .take(excess)
        .filter(|(_, p)| fs::remove_dir_all(p).is_ok())
        .count())
}

thread_local! {
    /// (profile folder, backup folder) of the covering backup of this thread, if any.
    static COVERED: RefCell<Option<(PathBuf, PathBuf)>> = const { RefCell::new(None) };
}

/// While alive, profile backups of `profile` asked for on THIS thread are not made: `backup`
/// (taken before a starter run's first write) already holds the state before them. Restores
/// the previous state when dropped (on the same thread).
pub(crate) struct CoveredBackups {
    prev: Option<(PathBuf, PathBuf)>,
}

impl CoveredBackups {
    pub(crate) fn new(profile: PathBuf, backup: PathBuf) -> CoveredBackups {
        CoveredBackups {
            prev: COVERED.with(|c| c.replace(Some((profile, backup)))),
        }
    }
}

impl Drop for CoveredBackups {
    fn drop(&mut self) {
        let prev = self.prev.take();
        COVERED.with(|c| *c.borrow_mut() = prev);
    }
}

/// The covering backup of `profile` on this thread.
fn covered(profile: &Path) -> Option<PathBuf> {
    COVERED.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|(p, _)| p == profile)
            .map(|(_, b)| b.clone())
    })
}

/// Why a backup is made (the log line `profile backup (<reason>): <folder>`).
pub mod reason {
    pub const LAUNCH: &str = "launch";
    pub const SORT: &str = "sort";
    pub const SORT_UNDO: &str = "sort undo";
    pub const INSTALL: &str = "install";
    /// «Удалить мод» (`removeMods`).
    pub const UNINSTALL: &str = "uninstall";
    pub const STARTER: &str = "starter pack";
    /// Mods on/off (before the timeline told the two apart; still read from old logs).
    pub const MOD_STATE: &str = "mods on/off";
    /// Mods enabled.
    pub const MOD_ON: &str = "mods on";
    /// Mods disabled.
    pub const MOD_OFF: &str = "mods off";
    pub const MOD_ORDER: &str = "mod order";
    pub const PLUGIN_STATE: &str = "plugins on/off";
    pub const PLUGIN_ORDER: &str = "plugin order";
    pub const PLUGIN_LOCKS: &str = "plugin locks";
    pub const SECTION: &str = "auto section";
    pub const TOOL_OUTPUT: &str = "tool output mod";
    /// A preflight fix (`fixPreflight` / `fixAllSafePreflight`).
    pub const PREFLIGHT: &str = "preflight";
    /// «Машина времени»: before a restore of a snapshot.
    pub const RESTORE: &str = "restore";
    /// «Пульс Papyrus»: the Papyrus log turned on or off (`setPapyrusLogging`).
    pub const PAPYRUS: &str = "papyrus logging";
    /// «Примерочная»: before «Оставить» writes the try-on set into the real profile.
    pub const TRYON: &str = "try-on keep";
    /// Вкладка «INI»: before key-level edits of a profile INI (or their undo).
    pub const INI: &str = "ini edit";
    /// MO2 parity, part 1: before a list edit (rename, separators, empty mod, mod copies).
    pub const LIST_EDIT: &str = "list edit";
}

impl Core {
    /// Backs up the session's profile files. `force` (before a launch) always does; edits
    /// do at most once per [`EDIT_INTERVAL`] and profile. Never fails: problems are logged.
    /// `why`: one of [`reason`].
    pub(crate) fn backup_profile(&self, s: &Session, force: bool, why: &str) -> Option<PathBuf> {
        // Every DXMod write of the profile comes here first: the timeline notes the change
        // (a burst of edits, or the operation in progress on this thread).
        self.timeline_note(s, why);
        let key = s.profile.dir.clone();
        if !force && let Some(run) = covered(&key).filter(|b| b.is_dir()) {
            self.log(&format!("profile backup ({why}) not made: covered by {}", run.display()));
            return None;
        }
        if !force
            && lock(&self.last_backup)
                .get(&key)
                .is_some_and(|t| t.elapsed() < EDIT_INTERVAL)
        {
            return None;
        }
        let my_games = self.backup_my_games(s);
        match write_backup(
            &backups_dir(&s.instance),
            &s.profile.dir,
            my_games.as_deref(),
        ) {
            Ok(Some(dir)) => {
                lock(&self.last_backup).insert(key, Instant::now());
                self.log(&format!("profile backup ({why}): {}", dir.display()));
                Some(dir)
            }
            Ok(None) => None,
            Err(e) => {
                self.log(&format!(
                    "profile backup ({why}) of {} failed: {e}",
                    s.profile.dir.display()
                ));
                None
            }
        }
    }

    /// The My Games INI folder to back up with the profile (profiles with local settings
    /// keep their INIs in the profile).
    fn backup_my_games(&self, s: &Session) -> Option<PathBuf> {
        if s.profile.settings.local_settings == Some(true) {
            None
        } else {
            s.user_dirs(self.user_dirs.as_ref())
                .ok()
                .map(|u| u.my_games)
        }
    }

    /// Backs up the session's profile files now (no throttling) for a write that must be
    /// undoable (smart sort, an install, the starter pack). Unlike [`Core::backup_profile`] a
    /// failure is an error. `why`: one of [`reason`].
    pub(crate) fn backup_profile_strict(&self, s: &Session, why: &str) -> AppResult<PathBuf> {
        self.timeline_note(s, why);
        // Inside a starter run: its backup from before the run is the undo point.
        if let Some(run) = covered(&s.profile.dir).filter(|b| b.is_dir()) {
            self.log(&format!("profile backup ({why}) not made: covered by {}", run.display()));
            return Ok(run);
        }
        let my_games = self.backup_my_games(s);
        match write_backup(
            &backups_dir(&s.instance),
            &s.profile.dir,
            my_games.as_deref(),
        ) {
            Ok(Some(dir)) => {
                lock(&self.last_backup).insert(s.profile.dir.clone(), Instant::now());
                self.log(&format!("profile backup ({why}): {}", dir.display()));
                Ok(dir)
            }
            Ok(None) => Err(AppError::new(format!(
                "Не удалось сделать резервную копию: в профиле {} нет файлов списков",
                s.profile.dir.display()
            ))),
            Err(e) => Err(AppError::new(format!(
                "Не удалось сделать резервную копию профиля в {}: {e}. Список не изменён.",
                backups_dir(&s.instance).display()
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_names() {
        assert_eq!(
            backup_key("2026-11-14_10-00-00"),
            Some(("2026-11-14_10-00-00".into(), 1))
        );
        assert_eq!(
            backup_key("2026-11-14_10-00-00_12"),
            Some(("2026-11-14_10-00-00".into(), 12))
        );
        assert_eq!(backup_key("2026-11-14_10-00-00x"), None);
        assert_eq!(backup_key("notes"), None);
        assert_eq!(backup_key("2026-11-14 10-00-00"), None);
        assert!(backup_key("2026-11-14_10-00-00_2") > backup_key("2026-11-14_10-00-00"));
        assert!(backup_key("2026-11-14_10-00-00_10") > backup_key("2026-11-14_10-00-00_2"));
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dxmod-backup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn backups_in_the_same_second_never_share_a_folder() {
        // The real test made a starter backup and an install backup in one second. The same
        // stamp from 8 threads at once (as two writers racing): 40 distinct folders.
        let root = scratch("same-second");
        let backups = root.join("backups");
        let stamp = "2026-11-14_21-27-03";
        let made: Vec<PathBuf> = std::thread::scope(|s| {
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        (0..5)
                            .map(|_| new_backup_dir_at(&backups, stamp).unwrap())
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
        });
        let unique: std::collections::BTreeSet<&PathBuf> = made.iter().collect();
        assert_eq!(unique.len(), 40, "every backup got its own folder");
        let mut names: Vec<String> = made
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort_by_key(|n| backup_key(n));
        assert_eq!(names[0], stamp);
        assert_eq!(names[1], format!("{stamp}_2"));
        assert_eq!(names[39], format!("{stamp}_40"));

        // Whole backups in a tight loop (most within one second): each keeps its own copy.
        let profile = root.join("profile");
        fs::create_dir_all(&profile).unwrap();
        let mut dirs = Vec::new();
        for i in 0..4 {
            fs::write(profile.join("modlist.txt"), format!("+Mod {i}\r\n")).unwrap();
            dirs.push(write_backup(&root.join("b2"), &profile, None).unwrap().unwrap());
        }
        for (i, d) in dirs.iter().enumerate() {
            assert_eq!(
                fs::read_to_string(d.join("modlist.txt")).unwrap(),
                format!("+Mod {i}\r\n"),
                "{} was not overwritten",
                d.display()
            );
        }
        let distinct: std::collections::BTreeSet<&PathBuf> = dirs.iter().collect();
        assert_eq!(distinct.len(), 4);
        let _ = fs::remove_dir_all(&root);
    }
}
