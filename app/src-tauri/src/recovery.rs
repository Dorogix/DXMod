//! DXMod's folder inside the MO2 instance (`<instance>\dxmod`) and the recovery of a Root
//! deployment left behind by a crash.
//!
//! Root state used to live in `dxmod-data\root-state` next to the exe, so a DXMod started
//! from another folder did not see an unfinished deployment. It now lives in
//! `<instance>\dxmod\root-state` (created by the first deploy). The old folder is still
//! checked everywhere: on startup its state is moved into the instance when the process
//! that wrote it is gone, and it is recovered like the new one.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use doryx_core::Instance;
use doryx_core::text::eq_fold;
use doryx_vfs::RootDeployer;

use crate::error::{AppError, AppResult};
use crate::launch::{GAME_PROCESSES, root_deployer_in, strip_prefix_ci};
use crate::ru;
use crate::state::{Core, lock};

/// DXMod's per-instance folder, inside the instance folder.
pub const INSTANCE_DIR: &str = "dxmod";
/// Id of the finished task that reports a startup recovery.
pub const TASK_RECOVERED: &str = "root-recovered";
/// How long a finished notice stays in the task list.
const NOTICE_LINGER: Duration = Duration::from_secs(30);

/// `<instance>\dxmod`.
pub fn instance_data_dir(inst: &Instance) -> PathBuf {
    inst.dir.join(INSTANCE_DIR)
}

/// `<instance>\dxmod\root-state`: Root deployment state and backups of replaced game files.
pub fn root_state_dir(inst: &Instance) -> PathBuf {
    instance_data_dir(inst).join("root-state")
}

/// The old location next to the exe: `<data_dir>\root-state`.
pub fn legacy_root_state_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("root-state")
}

fn same_path(a: &Path, b: &Path) -> bool {
    eq_fold(&a.to_string_lossy(), &b.to_string_lossy())
}

/// Root deployments of the instance that still have state on disk: the instance's own
/// folder first, then the legacy folder next to the exe.
pub fn stale_deployers(data_dir: &Path, inst: &Instance) -> Vec<RootDeployer> {
    let current = root_deployer_in(root_state_dir(inst), inst, Vec::new());
    let legacy = root_deployer_in(legacy_root_state_dir(data_dir), inst, Vec::new());
    let distinct = !same_path(&current.state_path(), &legacy.state_path());
    std::iter::once(current)
        .chain(distinct.then_some(legacy))
        .filter(RootDeployer::is_deployed)
        .collect()
}

/// Another running DXMod process that wrote this deployment (it clears it itself).
pub fn other_dxmod_owner(d: &RootDeployer) -> Option<u32> {
    let pid = d.owner_pid()?;
    if pid == std::process::id() {
        return None;
    }
    let me = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    doryx_vfs::running_processes()
        .into_iter()
        .find(|p| p.pid == pid && is_dxmod_name(&p.name, me.as_deref()))
        .map(|p| p.pid)
}

/// A process name that can be DXMod (a reused pid of another program does not count).
fn is_dxmod_name(name: &str, me: Option<&str>) -> bool {
    let n = name.to_lowercase();
    me == Some(n.as_str()) || n.contains("dxmod") || n.contains("doryx")
}

/// Moves a deployment state (and its backup of replaced game files) to another state
/// folder. Fails without changes when the folders are on different volumes.
fn move_root_state(from: &RootDeployer, to: &RootDeployer) -> io::Result<()> {
    let to_state = to.state_path();
    let parent = to_state.parent().map(Path::to_path_buf).unwrap_or_default();
    let created = !parent.exists();
    fs::create_dir_all(&parent)?;
    // Folders this call created are removed again (when still empty) on failure.
    let undo_dirs = || {
        if created {
            let _ = fs::remove_dir(&parent);
            if let Some(dxmod) = parent.parent() {
                let _ = fs::remove_dir(dxmod);
            }
        }
    };
    let moved_backup = if from.backup_dir().exists() {
        if let Err(e) = fs::rename(from.backup_dir(), to.backup_dir()) {
            undo_dirs();
            return Err(e);
        }
        true
    } else {
        false
    };
    if let Err(e) = fs::rename(from.state_path(), &to_state) {
        if moved_backup {
            let _ = fs::rename(to.backup_dir(), from.backup_dir());
        }
        undo_dirs();
        return Err(e);
    }
    Ok(())
}

impl Core {
    /// Processes that may still use deployed Root files: programs hooked by this DXMod's
    /// VFS and `SkyrimSE.exe` / `skse64_loader.exe` started from the game folder (or whose
    /// path cannot be read).
    pub(crate) fn game_users(&self, game_dir: &Path) -> AppResult<Vec<u32>> {
        let mut pids: Vec<u32> = lock(&self.vfs)
            .as_ref()
            .map(|v| v.hooked_processes())
            .unwrap_or_default();
        let canon_game = fs::canonicalize(game_dir).ok();
        let under = |img: &Path| {
            strip_prefix_ci(img, game_dir).is_some()
                || canon_game.as_ref().is_some_and(|g| {
                    fs::canonicalize(img).is_ok_and(|i| strip_prefix_ci(&i, g).is_some())
                })
        };
        for name in GAME_PROCESSES {
            for p in self.procs.find(name)? {
                if p.image.as_deref().is_none_or(&under) {
                    pids.push(p.pid);
                }
            }
        }
        pids.sort_unstable();
        pids.dedup();
        Ok(pids)
    }

    /// Fails with the reason when a stale Root deployment must stay in place for now: the
    /// game or a hooked program may still use its files, or MO2 runs for the instance.
    pub(crate) fn recovery_blocker(&self, inst: &Instance) -> AppResult<()> {
        let users = self.game_users(&inst.game.path)?;
        if !users.is_empty() {
            let list: Vec<String> = users.iter().map(u32::to_string).collect();
            return Err(AppError::new(format!(
                "Игра или программа, запущенная через DXMod, ещё работает (процесс {}). \
                 Дождитесь её завершения, затем повторите.",
                list.join(", ")
            )));
        }
        inst.ensure_mo2_not_running()?;
        Ok(())
    }

    /// Startup: undoes a Root deployment left behind by a crash when nothing can still use
    /// it (no game or hooked process, MO2 closed, the DXMod that made it gone) and reports it
    /// as a finished task. Otherwise everything stays in place for preflight.
    pub(crate) fn recover_root_on_startup(self: &Arc<Self>) {
        let Ok(inst) = self.with_session(|s| Ok(s.instance.clone())) else {
            return;
        };
        self.migrate_legacy_root_state(&inst);
        let stale = stale_deployers(&self.paths.data_dir, &inst);
        if stale.is_empty() {
            return;
        }
        if let Err(e) = self.recovery_blocker(&inst) {
            self.log(&format!(
                "startup: stale Root deployment left in place for preflight: {e}"
            ));
            return;
        }
        let (mut removed, mut restored, mut recovered) = (0usize, 0usize, false);
        for d in &stale {
            if let Some(pid) = other_dxmod_owner(d) {
                self.log(&format!(
                    "startup: Root deployment {} belongs to running DXMod process {pid}; left alone",
                    d.state_path().display()
                ));
                continue;
            }
            match d.recover() {
                Ok(Some(rep)) => {
                    self.log(&format!(
                        "startup: recovered stale Root deployment {}: {rep:?}",
                        d.state_path().display()
                    ));
                    removed += rep.removed;
                    restored += rep.restored;
                    recovered = true;
                }
                Ok(None) => {}
                Err(e) => self.log(&format!(
                    "startup: Root recovery of {} failed: {e}",
                    d.state_path().display()
                )),
            }
        }
        if recovered {
            let verb = ru::plural(removed, ["убрана", "убраны", "убраны"]);
            let title = format!(
                "Восстановлено после незавершённого запуска: {verb} {} Root",
                ru::count(removed, ["ссылка", "ссылки", "ссылок"])
            );
            let detail = format!(
                "Файлы Root прошлого запуска убраны из папки игры {}; возвращено оригинальных \
                 файлов игры: {restored}.",
                inst.game.path.display()
            );
            self.log(&title);
            self.announce_done(TASK_RECOVERED, &title, Some(detail), crate::api::TaskOutcome::Done);
        }
    }

    /// Moves a Root state found in the legacy folder next to the exe into the instance
    /// (when the process that wrote it is gone and both folders are on one volume).
    fn migrate_legacy_root_state(&self, inst: &Instance) {
        let legacy = root_deployer_in(
            legacy_root_state_dir(&self.paths.data_dir),
            inst,
            Vec::new(),
        );
        let current = root_deployer_in(root_state_dir(inst), inst, Vec::new());
        if !legacy.is_deployed() || same_path(&legacy.state_path(), &current.state_path()) {
            return;
        }
        if let Some(pid) = other_dxmod_owner(&legacy) {
            self.log(&format!(
                "startup: legacy Root state {} belongs to running DXMod process {pid}; not moved",
                legacy.state_path().display()
            ));
            return;
        }
        if current.is_deployed() {
            self.log(&format!(
                "startup: Root state in both {} and {}; the legacy one is recovered in place",
                legacy.state_path().display(),
                current.state_path().display()
            ));
            return;
        }
        match move_root_state(&legacy, &current) {
            Ok(()) => self.log(&format!(
                "startup: legacy Root state moved {} -> {}",
                legacy.state_path().display(),
                current.state_path().display()
            )),
            Err(e) => self.log(&format!(
                "startup: legacy Root state {} not moved ({e}); it is handled in place",
                legacy.state_path().display()
            )),
        }
    }

    /// Shows a finished task (a notice in the task list, with its `outcome`) for a while, then
    /// removes it.
    pub(crate) fn announce_done(
        self: &Arc<Self>,
        id: &str,
        title: &str,
        detail: Option<String>,
        outcome: crate::api::TaskOutcome,
    ) {
        self.events.task_done(id, title, detail, outcome);
        let (weak, id) = (Arc::downgrade(self), id.to_string());
        let _ = std::thread::Builder::new()
            .name("dxmod-notice".into())
            .spawn(move || {
                std::thread::sleep(NOTICE_LINGER);
                if let Some(core) = weak.upgrade() {
                    core.events.task_finish(&id);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dxmod_process_names() {
        assert!(is_dxmod_name("doryx-app.exe", Some("doryx-app.exe")));
        assert!(is_dxmod_name("DXMod.exe", Some("doryx-app.exe")));
        assert!(is_dxmod_name("my-tests.exe", Some("my-tests.exe")));
        assert!(!is_dxmod_name("notepad.exe", Some("doryx-app.exe")));
        assert!(!is_dxmod_name("notepad.exe", None));
    }
}
