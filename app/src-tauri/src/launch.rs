//! `listExecutables` and the launch pipeline (docs/vfs-launch.md, research-mo2.md 1.7-1.9):
//!
//! refuse while MO2 or a hooked process runs → for the Steam version of the game, open Steam
//! when it is closed ([`crate::steam`]) → back up and flush the profile files → INI /
//! local-saves prep (only missing keys) → Root recover + deploy → MO2-compatible mapping
//! plan → `apply_plan_async` with progress → hooked launch (`SteamAPPId`, tools under
//! `mods\` via `doryx-launch.exe`) → `running` → wait for the whole process tree (except Steam,
//! which is never waited on and keeps running) → Root clear, plugin lists re-read, conflicts
//! rebuilt → `exited` (or quit, when the window was closed during the launch).

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::panic::AssertUnwindSafe;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use doryx_core::profile::ProfileSettings;
use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{Executable as CoreExecutable, Instance};
use doryx_vfs::{
    DEFAULT_STEAM_APP_ID, ForcedLibrary, LaunchSpec, LocalSaves, LogLevel, Mapping, MappingPlan,
    Mo2PlanInput, PluginLists, ProfileInis, ROOT_BUILDER_DEFAULT_EXCLUSIONS, RootConfig,
    RootDeployer, Vfs, VfsConfig, Virtualize, parse_exclusions,
};

use crate::api::{Executable, GameState, ProgramEntry};
use crate::error::{AppError, AppResult};
use crate::recovery::{other_dxmod_owner, root_state_dir, stale_deployers};
use crate::runtime::now_ms;
use crate::state::{Core, Session, UserDirs, lock};

/// Game processes that must not be running when a launch starts.
pub(crate) const GAME_PROCESSES: [&str; 2] = ["SkyrimSE.exe", "skse64_loader.exe"];

impl Core {
    /// `listExecutables`: MO2's executables without hidden ones. Icons are taken from the
    /// binary (or the Root copy it is deployed from; game launchers fall back to
    /// `SkyrimSE.exe`) after the session lock is released, see [`crate::icons`].
    pub fn list_executables(&self) -> AppResult<Vec<Executable>> {
        Ok(self.executable_rows(false)?.into_iter().map(|(row, _)| row).collect())
    }

    /// `listProgramEntries` (MO2 parity part 2, «Свои программы»): every entry of MO2's list,
    /// hidden ones too, so the editor can show and un-hide them. The primary entry is the same
    /// as in `listExecutables` (hidden entries are never primary).
    pub fn list_program_entries(&self) -> AppResult<Vec<ProgramEntry>> {
        Ok(self
            .executable_rows(true)?
            .into_iter()
            .map(|(exe, hidden)| ProgramEntry { exe, hidden })
            .collect())
    }

    fn executable_rows(&self, include_hidden: bool) -> AppResult<Vec<(Executable, bool)>> {
        self.wait_ready();
        let (mut rows, sources): (Vec<(Executable, bool)>, Vec<Vec<PathBuf>>) = {
            let guard = lock(&self.session);
            let Some(s) = guard.as_ref() else {
                return Ok(Vec::new());
            };
            let roots = enabled_root_dirs(s);
            let visible: Vec<&CoreExecutable> =
                s.instance.executables.iter().filter(|e| !e.hide).collect();
            let primary = primary_index(&visible).map(|i| visible[i] as *const CoreExecutable);
            let exes: Vec<&CoreExecutable> = s
                .instance
                .executables
                .iter()
                .filter(|e| include_hidden || !e.hide)
                .collect();
            let game_exe = s.instance.game.path.join("SkyrimSE.exe");
            exes.iter()
                .map(|e| {
                    let icon = guess_icon(&e.title, &e.binary);
                    let found = available_binary(e, &s.instance, &roots);
                    let mut sources: Vec<PathBuf> = found.iter().cloned().collect();
                    if icon == "game" && found.as_ref() != Some(&game_exe) {
                        sources.push(game_exe.clone());
                    }
                    let row = Executable {
                        title: e.title.clone(),
                        binary: e.binary.display().to_string(),
                        arguments: e.arguments.clone(),
                        icon,
                        is_primary: primary.is_some_and(|p| std::ptr::eq(*e, p)),
                        missing: found.is_none(),
                        icon_url: None,
                    };
                    ((row, e.hide), sources)
                })
                .unzip()
        };
        let urls = crate::icons::icon_urls(
            &crate::icons::cache_dir(&self.paths.data_dir),
            &sources,
            crate::icons::EXTRACT_BUDGET,
        );
        for ((row, _), url) in rows.iter_mut().zip(urls) {
            row.icon_url = url;
        }
        Ok(rows)
    }

    /// `launch`: prepares on the calling (blocking) thread, so preparation errors reach
    /// the UI as a rejected promise; the running program is followed on a thread.
    pub fn launch(self: &Arc<Self>, title: &str) -> AppResult<()> {
        self.wait_ready();
        self.with_session(|s| find_exe(s, title).map(|_| ()))?;
        // «Склад без дублей»: a held recovery of an interrupted apply/split is tried again.
        self.dedup_retry_recovery();
        // Mode «block»: no game launch while preflight errors remain (PREFLIGHT_BLOCKED).
        self.preflight_gate(title)?;
        // «Автоперегенерация»: an interrupted rebuild is settled first; with autoPandora a stale
        // Pandora output is rebuilt before the game.
        self.regen_before_launch(title)?;
        // A crash hunt's open run is settled first (its changes put back, its crash-log window
        // closed), so this session never counts for it.
        self.hunt_before_normal_launch()?;
        // «Примерочная»: the same for a try-on run; ИГРАТЬ stays the normal game.
        self.tryon_before_normal_launch()?;
        self.begin_launch()?;
        let t0 = crate::pulse::now_ms();
        // A panic must not leave DXMod stuck in `preparing` (a deferred close would wait
        // forever); a Root deployment it left is recovered by the next launch or preflight.
        let prepared =
            std::panic::catch_unwind(AssertUnwindSafe(|| self.prepare_launch(title, None, None)))
            .unwrap_or_else(|_| {
                Err(AppError::new(
                    "Внутренняя ошибка DXMod при подготовке запуска. Подробности в dxmod.log.",
                ))
            });
        match prepared {
            Ok(started) => {
                self.spawn_follow(started);
                Ok(())
            }
            Err(e) => {
                self.log(&format!("launch of {title} failed: {e}"));
                // A «Пульс» session this launch may have opened never stays open.
                self.pulse_launch_failed(t0);
                self.end_launch(GameState::Idle);
                Err(e)
            }
        }
    }

    /// A test run (a crash hunter step, a «Примерочная» game): the primary game executable with
    /// the test profile `h.session` (its lists already written) — the user's session and profile
    /// are not touched, and preflight does not gate it. Followed like [`Core::launch`]; at the
    /// exit the hunt's `detected` is set ([`Core::hunt_after_launch`]) or the try-on run is
    /// closed ([`Core::tryon_after_launch`]).
    pub(crate) fn launch_test(self: &Arc<Self>, title: &str, h: TestLaunch) -> AppResult<()> {
        self.wait_ready();
        self.begin_launch()?;
        let t0 = crate::pulse::now_ms();
        let prepared = std::panic::catch_unwind(AssertUnwindSafe(|| {
            self.prepare_launch(title, None, Some(h))
        }))
        .unwrap_or_else(|_| {
            Err(AppError::new(
                "Внутренняя ошибка DXMod при подготовке запуска. Подробности в dxmod.log.",
            ))
        });
        match prepared {
            Ok(started) => {
                self.spawn_follow(started);
                Ok(())
            }
            Err(e) => {
                self.log(&format!("hunt launch of {title} failed: {e}"));
                self.pulse_launch_failed(t0);
                self.end_launch(GameState::Idle);
                Err(e)
            }
        }
    }

    /// Follows the started program on its own thread; if no thread can be started, on this
    /// one, so the cleanup (Root clear) is never skipped.
    fn spawn_follow(self: &Arc<Self>, started: Started) {
        let slot = Arc::new(Mutex::new(Some(started)));
        let (core, theirs) = (self.clone(), slot.clone());
        let spawned = std::thread::Builder::new()
            .name("dxmod-launch-wait".into())
            .spawn(move || {
                let taken = lock(&theirs).take();
                if let Some(started) = taken {
                    core.follow_launch(started);
                }
            });
        if let Err(e) = spawned {
            self.log(&format!(
                "cannot start the wait thread ({e}); following on the command thread"
            ));
            let taken = lock(&slot).take();
            if let Some(started) = taken {
                self.clone().follow_launch(started);
            }
        }
    }

    fn step(&self, text: &str) {
        self.events.set_game(GameState::Preparing {
            step: text.to_string(),
        });
    }

    /// Refuses while MO2 or the game runs, the VFS is busy or another DXMod uses the build.
    fn launch_refusals(&self, s: &Session) -> AppResult<()> {
        if let Some(pid) = s.instance.mo2_process()? {
            return Err(doryx_core::Error::Mo2Running { pid }.into());
        }
        for name in GAME_PROCESSES {
            let pids = self.procs.pids_by_name(name);
            if !pids.is_empty() {
                return Err(AppError::new(format!(
                    "{name} уже запущен (процесс {pids:?}). Закройте игру и повторите."
                )));
            }
        }
        if let Some(vfs) = lock(&self.vfs).as_ref() {
            vfs.ensure_idle()?;
        }
        if let Some(pid) = stale_deployers(&self.paths.data_dir, &s.instance)
            .iter()
            .find_map(other_dxmod_owner)
        {
            return Err(AppError::new(format!(
                "Сборка сейчас используется другой копией DXMod (процесс {pid}). Дождитесь \
                 завершения её игры или закройте её, затем повторите."
            )));
        }
        Ok(())
    }

    /// Steam for a game launch ([`crate::steam`]): checked, and opened when it is closed, before
    /// the launch writes anything (backup, profile files, Root, VFS), so a refusal leaves
    /// nothing to undo. `None`: not the game, or not a Steam copy of it.
    fn steam_before_game(
        &self,
        title: &str,
        hunt: Option<&Session>,
    ) -> AppResult<Option<crate::steam::SteamAtLaunch>> {
        let needed = |s: &Session| -> AppResult<bool> {
            let exe = find_exe(s, title)?;
            if !is_game_binary(&exe.binary)
                || !crate::steam::needs_steam(&s.instance.game.path, &enabled_root_dirs(s))
            {
                return Ok(false);
            }
            // The usual refusals first: no Steam for a game that cannot start anyway.
            self.launch_refusals(s)?;
            Ok(true)
        };
        let needed = match hunt {
            Some(s) => needed(s)?,
            None => self.with_session(needed)?,
        };
        if !needed {
            return Ok(None);
        }
        crate::steam::with_env(|env| {
            crate::steam::ensure_steam(
                env,
                &|t| self.step(t),
                &|m| self.log(m),
                crate::steam::READY_TIMEOUT,
                crate::steam::SETTLE,
                crate::steam::POLL,
            )
        })
        .map(Some)
    }

    fn prepare_launch(
        self: &Arc<Self>,
        title: &str,
        tool: Option<&ToolLaunch>,
        test: Option<TestLaunch>,
    ) -> AppResult<Started> {
        // «Склад без дублей»: a program that rewrites files in place, with linked files of the
        // kinds it rewrites: a warning (protected) or a refusal (protection off). A test game
        // (hunt step, try-on) is no in-place writer; a tool run in a test session is.
        if test.is_none() || tool.is_some() {
            let exe = match tool {
                Some(t) => t.exe.clone(),
                None => self.with_session(|s| find_exe(s, title).cloned())?,
            };
            self.dedup_before_launch(&exe)?;
        }
        // 0. Steam, before anything is written.
        let steam = match tool {
            Some(_) => None,
            None => self.steam_before_game(title, test.as_ref().map(|h| &h.session))?,
        };
        self.prepare_launch_inner(title, tool, test)
            .map(|mut started| {
                started.steam = steam;
                started
            })
    }

    fn prepare_launch_inner(
        self: &Arc<Self>,
        title: &str,
        tool: Option<&ToolLaunch>,
        test: Option<TestLaunch>,
    ) -> AppResult<Started> {
        // A test run (hunt step, try-on game, a tool in the try-on session): the test profile's
        // own session; the user's is not touched.
        if let Some(mut h) = test {
            let exe = match tool {
                Some(t) => t.exe.clone(),
                None => find_exe(&h.session, title)?.clone(),
            };
            self.launch_refusals(&h.session)?;
            self.step("Подготовка тестового профиля…");
            let hs = &mut h.session;
            hs.instance.write_modlist(&hs.profile.name, &hs.profile.mods)?;
            let list = hs.plugins.clone();
            crate::plugins::commit_plugins(hs, list)?;
            let mut snap = snapshot(hs, exe, self.user_dirs.as_ref())?;
            let (dir, replace) = match &h.overwrite {
                TestOverwrite::Above(d) => (d.clone(), false),
                TestOverwrite::Replace(d) => (d.clone(), true),
            };
            std::fs::create_dir_all(&dir)
                .map_err(|e| AppError::new(format!("Не удалось создать {}: {e}", dir.display())))?;
            snap.test_overwrite = Some((dir, replace));
            snap.custom_overwrite = None;
            // A try-on Pandora output stands in for the real one at its place in the list (above
            // every mod when the real one is not enabled in the test session).
            for (from, to) in &h.swap {
                let mut swapped = false;
                for m in snap.mods.iter_mut().filter(|m| same_dir(m, from)) {
                    *m = to.clone();
                    swapped = true;
                }
                if !swapped {
                    snap.mods.push(to.clone());
                }
            }
            hide_mods(&mut snap, &h.hide);
            if let Some(t) = tool {
                snap.env = t.env.clone();
                hide_mods(&mut snap, &t.hide);
                snap.mods.extend(t.extra.iter().cloned());
                snap.pulse = None;
            }
            match (&h.kind, snap.pulse.as_mut()) {
                (TestKind::Hunt { step }, Some(p)) => p.hunt_step = Some(*step),
                (TestKind::TryOn { .. }, Some(_)) | (_, None) => {}
            }
            self.step("Подготовка INI и сохранений…");
            self.prepare_profile_files_locked(&snap)?;
            if tool.is_some() {
                return self.deploy_and_start(title, tool, snap, None, None);
            }
            let (start, done) = match &h.kind {
                TestKind::Hunt { step } => (self.timeline_hunt_start(&h.session, *step), TestDone::Hunt(*step)),
                TestKind::TryOn { id, title: t } => (
                    self.timeline_tryon_start(&h.session, id, t),
                    TestDone::TryOn { id: id.clone() },
                ),
            };
            return self.deploy_and_start(title, None, snap, start, Some(done));
        }
        // 1. Refusals and the profile flush (MO2's saveCurrentProfile), under the lock.
        let snap = self.with_session_mut(|s| {
            let exe = match tool {
                Some(t) => t.exe.clone(),
                None => find_exe(s, title)?.clone(),
            };
            self.launch_refusals(s)?;
            self.step("Сохранение профиля…");
            // «Машина времени»: the last edits are an event of their own, before the launch
            // writes anything.
            self.timeline_flush_locked(s);
            self.backup_profile(s, true, crate::backup::reason::LAUNCH);
            s.instance.write_modlist(&s.profile.name, &s.profile.mods)?;
            let list = s.plugins.clone();
            crate::plugins::commit_plugins(s, list)?;
            let game = tool.is_none() && is_game_binary(&exe.binary);
            let mut snap = snapshot(s, exe, self.user_dirs.as_ref())?;
            if let Some(t) = tool {
                snap.env = t.env.clone();
                hide_mods(&mut snap, &t.hide);
                // Ascending priority: these win over every mod (not over overwrite).
                snap.mods.extend(t.extra.iter().cloned());
            }
            Ok((snap, game))
        })?;
        let (snap, game) = snap;

        // 2. INI and local saves (only missing keys are added).
        self.step("Подготовка INI и сохранений…");
        self.prepare_profile_files_locked(&snap)?;
        // «Машина времени»: the state the game starts with (an event first when it differs
        // from the last snapshot). No edit can come in between: the launch is `preparing`.
        let game = if game {
            self.with_session(|s| Ok(self.timeline_launch_snapshot(s))).ok().flatten()
        } else {
            None
        };
        self.deploy_and_start(title, tool, snap, game, None)
    }

    /// [`prepare_profile_files`] under the INI write lock: a save of the INI tab and this
    /// preparation never interleave (the save's last compare then sees the added keys).
    fn prepare_profile_files_locked(&self, snap: &Snapshot) -> AppResult<()> {
        let _ini = lock(&self.ini.write);
        prepare_profile_files(snap)
    }

    /// Steps 3-5 of a launch: Root, the VFS mapping, the start.
    fn deploy_and_start(
        self: &Arc<Self>,
        title: &str,
        tool: Option<&ToolLaunch>,
        snap: Snapshot,
        game: Option<crate::timeline::GameStart>,
        test: Option<TestDone>,
    ) -> AppResult<Started> {
        // 3. Root: undo a stale deployment, then deploy.
        let crash_dir = crate::crashes::crash_logs_dir(&snap.user_dirs.my_games);
        let crash_before = crate::crashes::crash_log_times(&crash_dir);
        for stale in stale_deployers(&self.paths.data_dir, &snap.instance) {
            self.step("Отмена прошлого развёртывания Root…");
            let rep = stale.recover()?;
            self.log(&format!(
                "recovered stale Root deployment {}: {rep:?}",
                stale.state_path().display()
            ));
        }
        let deployer = match &snap.test_overwrite {
            // A hunt run: configuration files copied, every change kept in the step's overwrite.
            Some((h, false)) => root_deployer_isolated(&snap.instance, snap.root_dirs.clone(), h.join("Root")),
            // A try-on run: the same, with the Overwrite copy's `Root` in place of the real one.
            Some((h, true)) => root_deployer_test(&snap.instance, snap.root_dirs.clone(), h.join("Root")),
            None => root_deployer(&snap.instance, snap.root_dirs.clone()),
        };
        // «Примерочная»: what the game rewrites in place inside mods is learned
        // (`dxmod\game-writes.json`) after a normal or hunt game; a try-on run learns in its own
        // hook (it also puts the files back).
        let learn = (game.is_some() && !matches!(test, Some(TestDone::TryOn { .. }))).then(|| LearnSpec {
            dxmod: crate::recovery::instance_data_dir(&snap.instance),
            mods: snap
                .mods
                .iter()
                .filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), p.clone())))
                .collect(),
            since: SystemTime::now(),
        });
        let root = if snap.root_dirs.is_empty() && !deployer.config().overwrite_root.is_dir() {
            None
        } else {
            self.step("Развёртывание файлов Root…");
            let _task = self.events.task("root", "Развёртывание Root");
            let rep = deployer.deploy()?;
            self.log(&format!(
                "Root deployed: {} linked, {} copied, {} backed up, warnings {:?}",
                rep.linked, rep.copied, rep.backed_up, rep.warnings
            ));
            Some(deployer)
        };

        // 4-5. VFS and launch; any failure from here on clears Root again.
        match self.map_and_start(title, &snap) {
            Ok(handle) => {
                self.events.set_game(GameState::Running {
                    exe: title.to_string(),
                    pid: handle.pid(),
                    since_ms: now_ms(),
                });
                // «Пульс Papyrus» follows the game (its session = the timeline game event).
                let mut pulse = false;
                let timeline = match (game, tool) {
                    (Some(start), _) => {
                        let id = self.timeline_game_started(&start, title, &crash_dir);
                        if let Some(p) = &snap.pulse {
                            self.pulse_game_started(p, id.as_deref(), Some(handle.pid()));
                            pulse = true;
                        }
                        match id {
                            Some(id) => LaunchTimeline::Game { start, id },
                            None => LaunchTimeline::Untracked,
                        }
                    }
                    // A built-in tool run is one timeline operation of its own.
                    (None, Some(_)) => LaunchTimeline::Untracked,
                    (None, None) => LaunchTimeline::Program,
                };
                Ok(Started {
                    title: title.to_string(),
                    handle,
                    root,
                    crash_dir,
                    crash_before,
                    session_id: snap.session_id,
                    timeline,
                    test,
                    steam: None,
                    deadline: tool.and_then(|t| t.deadline),
                    pulse,
                    learn,
                })
            }
            Err(e) => {
                if let Some(r) = &root
                    && let Err(ce) = r.clear()
                {
                    self.log(&format!("Root clear after a failed launch failed: {ce}"));
                }
                Err(e)
            }
        }
    }

    fn map_and_start(
        self: &Arc<Self>,
        title: &str,
        snap: &Snapshot,
    ) -> AppResult<doryx_vfs::LaunchHandle> {
        self.step("Построение виртуальной папки…");
        let vfs = self.ensure_vfs(&snap.instance)?;
        vfs.ensure_idle()?;
        let plan = build_plan(snap)?;
        let task = self.events.task("vfs", "Построение VFS");
        let core = self.clone();
        let stats = vfs
            .apply_plan_async(plan, move |done, total| {
                core.events.task_progress(
                    "vfs",
                    Some(if total == 0 {
                        1.0
                    } else {
                        done as f64 / total as f64
                    }),
                    Some(format!("{done} из {total}")),
                );
            })
            .join()?;
        drop(task);
        self.log(&format!(
            "VFS mapped: {} dirs, {} files in {:?}, {} failures",
            stats.dirs,
            stats.files,
            stats.elapsed,
            stats.failures.len()
        ));
        for f in stats.failures.iter().take(20) {
            self.log(&format!(
                "  mapping failed: {} -> {}: {}",
                f.mapping.source.display(),
                f.mapping.destination.display(),
                f.error
            ));
        }

        self.step(&format!("Запуск: {title}"));
        let exe = &snap.exe;
        let inst = &snap.instance;
        let binary = doryx_vfs::redirect_binary(&exe.binary, &snap.root_dirs, &inst.game.path)
            .unwrap_or_else(|| exe.binary.clone());
        let mut spec = LaunchSpec::new(binary);
        spec.arguments = exe.arguments.clone();
        spec.cwd = exe.working_directory.clone();
        spec.steam_app_id = Some(
            exe.steam_app_id
                .clone()
                .or_else(|| inst.settings.app_id.clone())
                .or_else(|| inst.game.steam_app_id.clone())
                .unwrap_or_else(|| DEFAULT_STEAM_APP_ID.to_string()),
        );
        spec.forced_libraries = snap.forced.clone();
        spec.env = snap.env.clone();
        spec.virtualize = Some(Virtualize {
            mods_dir: inst.paths.mods.clone(),
            game_data_dir: inst.game.data_dir.clone(),
            helper: self.paths.helper_exe.clone(),
        });
        Ok(doryx_vfs::launch(&vfs, &spec)?)
    }

    /// The process-wide VFS, created on first use with the instance's settings.
    fn ensure_vfs(&self, inst: &Instance) -> AppResult<Arc<Vfs>> {
        let mut guard = lock(&self.vfs);
        if let Some(v) = guard.as_ref() {
            v.set_executable_blacklist(&inst.settings.executable_blacklist)?;
            v.set_skip_file_suffixes(&inst.settings.skip_file_suffixes)?;
            v.set_skip_directories(&inst.settings.skip_directories)?;
            return Ok(v.clone());
        }
        let mut cfg = VfsConfig::new(&self.paths.usvfs_dir);
        cfg.executable_blacklist = inst.settings.executable_blacklist.clone();
        cfg.skip_file_suffixes = inst.settings.skip_file_suffixes.clone();
        cfg.skip_directories = inst.settings.skip_directories.clone();
        cfg.log_file = Some(self.paths.data_dir.join("logs").join("usvfs.log"));
        cfg.params.log_level = match inst.settings.log_level {
            0 => LogLevel::Debug,
            1 => LogLevel::Info,
            2 => LogLevel::Warning,
            _ => LogLevel::Error,
        };
        let vfs = Vfs::create(cfg)?;
        *guard = Some(vfs.clone());
        Ok(vfs)
    }

    /// Waits for the program tree, cleans up and reports `exited`; quits the app afterwards
    /// when the window was closed during the launch. Each cleanup step is isolated, so a
    /// panic (or a UI that is already gone) neither skips the Root clear nor leaves DXMod
    /// in the `running` state.
    fn follow_launch(self: Arc<Self>, started: Started) {
        self.finish_launch(started, |_| ());
    }

    /// [`Core::follow_launch`] on the calling thread with `post` run after the program tree
    /// ended and Root was cleared, before `exited` is announced (so the game cannot start
    /// meanwhile). Returns how the program ended and what `post` returned (`None` when it
    /// panicked).
    pub(crate) fn finish_launch<R>(
        self: &Arc<Self>,
        started: Started,
        post: impl FnOnce(&LaunchExit) -> R,
    ) -> (LaunchExit, Option<R>) {
        let Started {
            title,
            handle,
            root,
            crash_dir,
            crash_before,
            session_id,
            timeline,
            test,
            steam,
            deadline,
            pulse,
            learn,
        } = started;
        // An unattended tool that does not close by itself is closed after its deadline, or at
        // once when its rebuild is cancelled (`cancelRebuild`).
        let mut timed_out = false;
        let mut cancelled = false;
        if let Some(d) = deadline {
            let until = std::time::Instant::now() + d;
            loop {
                if handle.wait_timeout(Duration::from_millis(250)).is_some() {
                    break;
                }
                if self.tools.cancel_run.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    cancelled = true;
                    let r = handle.terminate();
                    self.log(&format!("{title}: cancelled by the user, the process tree is closed: {r:?}"));
                    break;
                }
                if std::time::Instant::now() >= until {
                    timed_out = true;
                    let r = handle.terminate();
                    self.log(&format!("{title}: still running after {} s, the process tree is closed: {r:?}", d.as_secs()));
                    break;
                }
            }
        }
        let outcome = handle.wait();
        if !outcome.left_running.is_empty() {
            self.log(&format!(
                "{title}: Steam was in the launch's processes; not waited on, left running: {:?}{}",
                outcome
                    .left_running
                    .iter()
                    .map(|p| format!("{} ({})", p.name, p.pid))
                    .collect::<Vec<_>>(),
                if outcome.job_kept_open {
                    " (the job is kept open until they exit)"
                } else {
                    ""
                }
            ));
        }
        let mut gexit = game_exit(&outcome);
        gexit.steam_at_launch = steam;
        // Game files a hunt run changed that cannot be put back (isolated Root), for its step.
        let cleanup = std::panic::catch_unwind(AssertUnwindSafe(|| -> Vec<PathBuf> {
            let _task = self.events.task("finish", "Завершение запуска");
            if let Some(r) = &root {
                match r.clear() {
                    Ok(rep) => {
                        self.log(&format!(
                            "Root cleared: {} removed, {} restored, {} synced to mods, {} to overwrite, warnings {:?}",
                            rep.removed,
                            rep.restored,
                            rep.synced_to_source.len(),
                            rep.synced_to_overwrite.len(),
                            rep.warnings
                        ));
                        return rep.changed_game_files;
                    }
                    Err(e) => self.log(&format!("Root clear failed: {e}")),
                }
            }
            Vec::new()
        }));
        if cleanup.is_err() {
            self.log(&format!("Root cleanup after {title} panicked"));
        }
        let root_changed: Vec<PathBuf> = cleanup.unwrap_or_default();
        let reload = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let _ = self.with_session_mut(|s| {
                if s.id == session_id {
                    reload_plugin_files(s);
                    s.generation += 1; // overwrite may have new files
                }
                Ok(())
            });
        }));
        if reload.is_err() {
            self.log(&format!("plugin reload after {title} panicked"));
        }
        let crashed = crate::crashes::new_crash_log(&crash_dir, &crash_before)
            || outcome.exit_code.is_some_and(|c| c >= 0xC000_0000);
        let code = outcome.exit_code.map_or(-1, |c| i64::from(c as i32));
        self.log(&format!(
            "{title} exited: code {code}, crashed {crashed}, end {:?}, game {}, processes {:?}",
            outcome.end,
            if gexit.game_seen {
                format!(
                    "code {:?} after {}",
                    gexit.code,
                    gexit.game_ms.map_or_else(
                        || "?".to_string(),
                        |ms| format!("{:.1} s", ms as f64 / 1000.0)
                    )
                )
            } else {
                "not seen".to_string()
            },
            outcome.spawned.iter().map(|p| &p.name).collect::<Vec<_>>()
        ));
        let exit = LaunchExit {
            exit_code: outcome.exit_code.map(|c| i64::from(c as i32)),
            crashed,
            session_id,
            timed_out,
            cancelled,
        };
        // «Машина времени»: the game session's outcome, or a program run from MO2's list. The
        // game's own exit counts: `skse64_loader.exe` exits as soon as it started
        // `SkyrimSE.exe`, so the launched process's code says nothing about the game.
        let recorded = std::panic::catch_unwind(AssertUnwindSafe(|| match &timeline {
            LaunchTimeline::Game { start, id } => {
                self.timeline_game_finished(start, id, gexit, &crash_dir, &crash_before)
            }
            LaunchTimeline::Program => {
                let rec = crate::timeline::Rec {
                    title: Some(format!("Программа: {title}")),
                    always: true,
                    ..crate::timeline::Rec::new(crate::api::TimelineEventKind::Tool)
                };
                self.timeline_record_now(rec);
                None
            }
            LaunchTimeline::Untracked => None,
        }));
        if recorded.is_err() {
            self.log(&format!("timeline step after {title} panicked"));
        }
        let recorded: Option<crate::api::GameOutcome> = recorded.ok().flatten();
        let event_id = match &timeline {
            LaunchTimeline::Game { id, .. } => Some(id.clone()),
            _ => None,
        };
        // «Пульс Papyrus»: the session reads the rest of the log and is written, with the
        // timeline game event's outcome (without an event: the same rules on the game's exit).
        if pulse {
            let crash_log = crate::crashes::newest_new_crash_log(&crash_dir, &crash_before);
            let game = recorded.unwrap_or_else(|| {
                let ok_min = self.timeline_ok_min().as_millis() as u64;
                crate::timeline::game_outcome(&gexit, crash_log.is_some(), gexit.game_ms.unwrap_or(0), ok_min).0
            });
            let outcome = crate::pulse::pulse_outcome_of(game).unwrap_or(crate::api::PulseOutcome::Unknown);
            self.pulse_game_finished(event_id.as_deref(), outcome, crash_log);
        }
        match &test {
            // «Охотник»: what DXMod saw in this step (a crash log with the hunted signature...).
            Some(TestDone::Hunt(step)) => {
                let step = *step;
                let seen = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    self.hunt_after_launch(step, gexit, &crash_dir, &crash_before, &root_changed)
                }));
                if seen.is_err() {
                    self.log(&format!("hunt step {step} after {title} panicked"));
                }
            }
            // «Примерочная»: the run is closed (guard, report, learned writes), `deciding`. The
            // release build aborts on a panic (`catch_unwind` only helps in debug and tests); the
            // run is journalled open with the guard's restore pending, so the next open settles it.
            Some(TestDone::TryOn { id }) => {
                let seen = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    self.tryon_after_launch(&crate::tryon::RunEnd {
                        id: id.clone(),
                        exit: gexit,
                        crash_dir: crash_dir.clone(),
                        crash_before: crash_before.clone(),
                        root_changed: root_changed.clone(),
                        event_id: event_id.clone(),
                        outcome: recorded,
                    })
                }));
                if seen.is_err() {
                    self.log(&format!("try-on run after {title} panicked"));
                }
            }
            None => {}
        }
        // What the game rewrote in place inside mods (normal and hunt games).
        if let Some(l) = &learn
            && std::panic::catch_unwind(AssertUnwindSafe(|| {
                let n = crate::tryon::writes::learn_since(&l.dxmod, &l.mods, l.since);
                if n > 0 {
                    self.log(&format!("game writes: {n} new in-place writes of the game learned after {title}"));
                }
            }))
            .is_err()
        {
            self.log(&format!("learning the game's writes after {title} panicked"));
        }
        let posted = std::panic::catch_unwind(AssertUnwindSafe(|| post(&exit)));
        if posted.is_err() {
            self.log(&format!("post-run step of {title} panicked"));
        }
        // «Склад без дублей»: the linked files are checked after every run (in-place writes).
        let is_tool = !matches!(timeline, LaunchTimeline::Game { .. });
        if std::panic::catch_unwind(AssertUnwindSafe(|| self.dedup_after_run(&title, is_tool))).is_err() {
            self.log(&format!("dedup check after {title} panicked"));
        }
        if self.end_launch(GameState::Exited {
            exe: title,
            code,
            crashed,
        }) {
            return (exit, posted.ok()); // the app is quitting
        }
        self.events.mods_changed();
        self.request_rebuild();
        // Tools may have produced new plugins (overwrite): suggest / auto look again.
        self.sort_list_changed();
        (exit, posted.ok())
    }

    /// Starts a built-in tool through the VFS like [`Core::launch`] (busy state, profile flush,
    /// Root, mapping with its output mod) — never gated by preflight — and follows it on this
    /// thread until the whole process tree ended; `post` runs before `exited` is announced.
    pub(crate) fn launch_tool_blocking<R>(
        self: &Arc<Self>,
        tool: &ToolLaunch,
        post: impl FnOnce(&LaunchExit) -> R,
    ) -> AppResult<(LaunchExit, Option<R>)> {
        self.launch_tool_blocking_in(tool, None, post)
    }

    /// [`Core::launch_tool_blocking`] in a test session (`test`: «Примерочная»'s Pandora build
    /// sees the try-on set, the Overwrite copy and the try-on profile, never the user's session).
    pub(crate) fn launch_tool_blocking_in<R>(
        self: &Arc<Self>,
        tool: &ToolLaunch,
        test: Option<TestLaunch>,
        post: impl FnOnce(&LaunchExit) -> R,
    ) -> AppResult<(LaunchExit, Option<R>)> {
        self.wait_ready();
        self.begin_launch()?;
        let title = tool.exe.title.clone();
        let prepared = std::panic::catch_unwind(AssertUnwindSafe(|| {
            self.prepare_launch(&title, Some(tool), test)
        }))
        .unwrap_or_else(|_| {
            Err(AppError::new(
                "Внутренняя ошибка DXMod при подготовке запуска. Подробности в dxmod.log.",
            ))
        });
        match prepared {
            Ok(started) => Ok(self.finish_launch(started, post)),
            Err(e) => {
                self.log(&format!("tool launch of {title} failed: {e}"));
                self.end_launch(GameState::Idle);
                Err(e)
            }
        }
    }
}

/// A built-in tool to start: its exe entry (an MO2 executable or a DXMod one) and extra
/// environment variables.
#[derive(Debug, Clone)]
pub(crate) struct ToolLaunch {
    pub exe: CoreExecutable,
    pub env: Vec<(OsString, OsString)>,
    /// Mod folders left out of this run's VFS (they stay enabled in the profile): Pandora's
    /// output mod, so it never reads its own previous output.
    pub hide: Vec<PathBuf>,
    /// Folders mapped above every mod for this run only (a BodySlide rebuild's group file).
    pub extra: Vec<PathBuf>,
    /// An unattended run: the tree is killed when it is still running after this long.
    pub deadline: Option<Duration>,
}

/// Leaves `hide` out of a launch: its mod folders, their Root folders, and the custom overwrite
/// when it is one of them (new files then go to overwrite, as without a custom overwrite).
fn hide_mods(snap: &mut Snapshot, hide: &[PathBuf]) {
    if hide.is_empty() {
        return;
    }
    let hidden = |p: &Path| hide.iter().any(|h| p == h.as_path() || strip_prefix_ci(p, h).is_some());
    snap.mods.retain(|m| !hidden(m));
    snap.root_dirs.retain(|r| !hidden(r));
    if snap.custom_overwrite.as_deref().is_some_and(hidden) {
        snap.custom_overwrite = None;
    }
}

/// How a followed program ended.
#[derive(Debug, Clone)]
pub(crate) struct LaunchExit {
    /// `None`: the exit code could not be read.
    pub exit_code: Option<i64>,
    /// A crash code (`0xC0000000` and up) or a new crash log.
    pub crashed: bool,
    pub session_id: u64,
    /// Killed by DXMod after its deadline (see [`ToolLaunch::deadline`]).
    pub timed_out: bool,
    /// Killed by DXMod because its rebuild was cancelled.
    pub cancelled: bool,
}

/// What a test run is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TestKind {
    /// A crash hunter step.
    Hunt { step: u32 },
    /// A «Примерочная» game: the try-on id and title.
    TryOn { id: String, title: String },
}

/// Where a test run's new files land.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TestOverwrite {
    /// The hunt: a step folder (`<instance>\dxmod\hunt\overwrite\step-N`) mapped ABOVE the
    /// instance's `overwrite\`, which stays visible read-only; the step folder is the only place
    /// new files of the run land (VFS create target and the Root sync).
    Above(PathBuf),
    /// «Примерочная»: a COPY of the instance's Overwrite (`<work>\overwrite`) mapped INSTEAD of
    /// it; the real Overwrite is not mapped at all, so the game can neither create, rewrite nor
    /// delete anything there. The copy's `Root` is deployed and receives the Root sync.
    Replace(PathBuf),
}

/// A test run to launch: the test profile's session (its lists written for the run).
pub(crate) struct TestLaunch {
    pub session: Session,
    pub kind: TestKind,
    pub overwrite: TestOverwrite,
    /// Mod folders left out of the run's VFS.
    pub hide: Vec<PathBuf>,
    /// Mod folders mapped in place of others, at their priority (`(real, stand-in)`: the try-on
    /// Pandora output in place of the real output mod).
    pub swap: Vec<(PathBuf, PathBuf)>,
}

/// What [`Core::finish_launch`] does after a test game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TestDone {
    Hunt(u32),
    TryOn { id: String },
}

/// What a normal or hunt game's in-place writes are learned from (see
/// [`crate::tryon::writes::learn_since`]).
#[derive(Debug, Clone)]
pub(crate) struct LearnSpec {
    pub dxmod: PathBuf,
    /// (name, folder) of the mapped mods.
    pub mods: Vec<(String, PathBuf)>,
    pub since: SystemTime,
}

/// A started program and what is needed to clean up after it.
pub(crate) struct Started {
    title: String,
    handle: doryx_vfs::LaunchHandle,
    root: Option<RootDeployer>,
    crash_dir: PathBuf,
    crash_before: HashMap<String, SystemTime>,
    session_id: u64,
    timeline: LaunchTimeline,
    /// A test game (hunt step, try-on run).
    test: Option<TestDone>,
    /// Steam right before a game launch (`None`: not checked, see [`crate::steam`]).
    steam: Option<crate::steam::SteamAtLaunch>,
    /// See [`ToolLaunch::deadline`].
    deadline: Option<Duration>,
    /// «Пульс Papyrus» follows this game.
    pulse: bool,
    /// The game's in-place writes are learned after it (normal and hunt games).
    learn: Option<LearnSpec>,
}

/// What «Машина времени» records for a launch.
enum LaunchTimeline {
    /// The game: its event, updated at the exit.
    Game {
        start: crate::timeline::GameStart,
        id: String,
    },
    /// Another program of MO2's list: a `tool` event after it exits.
    Program,
    /// A built-in tool (its own operation records it) or no timeline.
    Untracked,
}

/// How `SkyrimSE.exe` itself ended in a launch: its exit code and its own run time from the
/// processes waited on (read while DXMod still held its handle), not the loader's or the whole
/// tree's; and whether a Steam process showed up among them (the game opened Steam itself).
/// `steam_at_launch` is left for the caller.
///
/// The game is the last `SkyrimSE.exe` DXMod waited on: one with an exit code that is not below
/// a Steam process (Steam may start the game again inside the job; that copy is not waited on
/// and may still run). Without one, the last `SkyrimSE.exe` of all.
pub(crate) fn game_exit(outcome: &doryx_vfs::LaunchOutcome) -> crate::timeline::GameExit {
    let is_game = |name: &str| name.eq_ignore_ascii_case("SkyrimSE.exe");
    let games = || {
        outcome
            .exits
            .iter()
            .rev()
            .filter(|e| is_game(&e.process.name))
    };
    let game = games()
        .find(|e| e.code.is_some() && !under_steam(outcome, e.process.pid))
        .or_else(|| games().next());
    crate::timeline::GameExit {
        code: game.and_then(|e| e.code),
        game_seen: game.is_some() || outcome.spawned.iter().any(|p| is_game(&p.name)),
        game_ms: game
            .and_then(|e| e.lifetime)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
        steam_in_tree: outcome
            .spawned
            .iter()
            .any(|p| doryx_vfs::is_steam_process(&p.name)),
        steam_at_launch: None,
    }
}

/// Whether a process of the launch has a Steam process among its parents (as the launch saw
/// them; at most 64 steps, so a pid loop cannot hang).
fn under_steam(outcome: &doryx_vfs::LaunchOutcome, pid: u32) -> bool {
    let known = |pid: u32| {
        outcome
            .spawned
            .iter()
            .chain(outcome.exits.iter().map(|e| &e.process))
            .find(|p| p.pid == pid && pid != 0)
    };
    let mut cur = known(pid).map(|p| p.ppid);
    for _ in 0..64 {
        let Some(parent) = cur.and_then(known) else {
            return false;
        };
        if doryx_vfs::is_steam_process(&parent.name) {
            return true;
        }
        cur = Some(parent.ppid);
    }
    false
}

/// The game itself (SKSE's loader or `SkyrimSE.exe`), not a tool or the settings launcher.
pub(crate) fn is_game_binary(binary: &Path) -> bool {
    binary.file_name().is_some_and(|f| {
        let f = f.to_string_lossy();
        f.eq_ignore_ascii_case("skse64_loader.exe") || f.eq_ignore_ascii_case("SkyrimSE.exe")
    })
}

/// Launch inputs taken from the session.
struct Snapshot {
    session_id: u64,
    instance: Arc<Instance>,
    profile_dir: PathBuf,
    settings: ProfileSettings,
    /// Enabled mod folders, ascending priority (separators included, as MO2 maps them).
    mods: Vec<PathBuf>,
    /// `Root` folders of enabled mods, ascending priority.
    root_dirs: Vec<PathBuf>,
    exe: CoreExecutable,
    user_dirs: UserDirs,
    custom_overwrite: Option<PathBuf>,
    forced: Vec<ForcedLibrary>,
    /// Extra environment of a built-in tool (the portable .NET SDK of Synthesis).
    env: Vec<(OsString, OsString)>,
    /// A test run: its overwrite folder and whether it REPLACES the instance's overwrite (see
    /// [`TestOverwrite`]).
    test_overwrite: Option<(PathBuf, bool)>,
    /// What «Пульс Papyrus» needs when this is the game.
    pulse: Option<crate::pulse::PulseLaunch>,
}

fn snapshot(s: &Session, exe: CoreExecutable, over: Option<&UserDirs>) -> AppResult<Snapshot> {
    let mods: Vec<PathBuf> = s
        .profile
        .enabled_mod_folders()
        .filter_map(|m| m.path.clone())
        .collect();
    let custom_overwrite = s
        .profile
        .settings
        .custom_overwrites
        .iter()
        .find(|c| eq_fold(&c.executable, &exe.title))
        .and_then(|c| {
            s.profile
                .enabled_mod_folders()
                .find(|m| eq_fold(&m.name, &c.mod_name))
                .and_then(|m| m.path.clone())
        });
    let forced = s
        .profile
        .settings
        .forced_libraries
        .iter()
        .filter(|f| f.enabled && eq_fold(&f.executable, &exe.title))
        .flat_map(|f| f.libraries.iter())
        .filter(|l| l.enabled && !l.library.trim().is_empty())
        .map(|l| ForcedLibrary {
            process: l.process.clone(),
            library: doryx_core::paths::resolve_relative(&s.instance.dir, &l.library),
        })
        .collect();
    Ok(Snapshot {
        session_id: s.id,
        instance: s.instance.clone(),
        profile_dir: s.profile.dir.clone(),
        settings: s.profile.settings.clone(),
        root_dirs: enabled_root_dirs(s),
        mods,
        exe,
        user_dirs: s.user_dirs(over)?,
        custom_overwrite,
        forced,
        env: Vec::new(),
        test_overwrite: None,
        pulse: s.user_dirs(over).ok().map(|u| {
            let (full, light) = crate::pulse::load_order(&s.plugins);
            crate::pulse::PulseLaunch {
                instance: s.instance.clone(),
                profile: s.profile.name.clone(),
                my_games: u.my_games,
                saves_dir: crate::crashes::saves_dir(s, over),
                full,
                light,
                hunt_step: None,
            }
        }),
    })
}

/// MO2's mapping list for the snapshot (research-mo2.md 1.8).
fn build_plan(snap: &Snapshot) -> AppResult<MappingPlan> {
    let inst = &snap.instance;
    let local_saves = snap.settings.local_saves == Some(true);
    let local_settings = snap.settings.local_settings == Some(true);
    let profile_inis = local_settings.then(|| ProfileInis {
        files: ["skyrim.ini", "skyrimprefs.ini", "skyrimcustom.ini"]
            .iter()
            .filter_map(|n| find_file_ci(&snap.profile_dir, n))
            .collect(),
        my_games_dir: snap.user_dirs.my_games.clone(),
    });
    // «Примерочная»: the Overwrite copy is mapped where the real Overwrite would be (the only
    // create target besides the try-on saves); the real one is not mapped at all.
    let overwrite_dir = match &snap.test_overwrite {
        Some((copy, true)) => copy.clone(),
        _ => inst.paths.overwrite.clone(),
    };
    let mut plan = MappingPlan::mo2_compatible(&Mo2PlanInput {
        game_data_dir: inst.game.data_dir.clone(),
        mods: snap.mods.clone(),
        overwrite_dir,
        local_saves: local_saves.then(|| LocalSaves {
            profile_saves_dir: snap.profile_dir.join("saves"),
            mo_saves_dir: snap.user_dirs.my_games.join("__MO_Saves"),
        }),
        plugin_lists: Some(PluginLists {
            plugins_txt: snap.profile_dir.join("plugins.txt"),
            loadorder_txt: snap.profile_dir.join("loadorder.txt"),
            local_app_data_dir: snap.user_dirs.local_app_data.clone(),
        }),
        profile_inis,
        custom_overwrite: snap.custom_overwrite.clone(),
        extra: Vec::new(),
    })?;
    if let Some((h, false)) = &snap.test_overwrite {
        // A hunt run: the instance's overwrite is read-only, the step's overwrite above it is the
        // only create target.
        let ow = doryx_vfs::normalize_path(&inst.paths.overwrite)?;
        let at = plan
            .entries
            .iter()
            .position(|m| m.is_dir && m.source == ow)
            .ok_or_else(|| AppError::new("Внутренняя ошибка: overwrite не найден в карте VFS."))?;
        for m in &mut plan.entries {
            m.create_target = false;
        }
        // Saves still go to the test profile's own saves folder.
        let saves = doryx_vfs::normalize_path(&snap.profile_dir.join("saves")).ok();
        if let Some(s) = plan
            .entries
            .iter_mut()
            .find(|m| m.is_dir && saves.as_ref() == Some(&m.source))
        {
            s.create_target = true;
        }
        plan.entries
            .insert(at + 1, Mapping::dir(h, &inst.game.data_dir, true)?);
    }
    Ok(plan)
}

/// INI Bakery / GameGamebryo pre-run steps: `[Launcher] bEnableFileSelection=1` in the
/// first game INI and, for local saves, `sLocalSavePath=__MO_Saves\` +
/// `bUseMyGamesDirectory=1` in SkyrimCustom.ini. Keys that exist are never changed.
fn prepare_profile_files(snap: &Snapshot) -> AppResult<()> {
    let local_settings = snap.settings.local_settings == Some(true);
    let ini_dir = if local_settings {
        &snap.profile_dir
    } else {
        &snap.user_dirs.my_games
    };
    let ini_err = |p: &Path, e: io::Error| {
        AppError::new(format!("Не удалось подготовить {}: {e}", p.display()))
    };
    if let Some(skyrim_ini) = find_file_ci(ini_dir, "skyrim.ini") {
        ensure_ini_keys(&skyrim_ini, &[("Launcher", "bEnableFileSelection", "1")])
            .map_err(|e| ini_err(&skyrim_ini, e))?;
    }
    if snap.settings.local_saves == Some(true) {
        let saves = snap.profile_dir.join("saves");
        std::fs::create_dir_all(&saves).map_err(|e| ini_err(&saves, e))?;
        let custom = find_file_ci(ini_dir, "skyrimcustom.ini")
            .unwrap_or_else(|| ini_dir.join("SkyrimCustom.ini"));
        ensure_ini_keys(
            &custom,
            &[
                ("General", "sLocalSavePath", "__MO_Saves\\"),
                ("General", "bUseMyGamesDirectory", "1"),
            ],
        )
        .map_err(|e| ini_err(&custom, e))?;
    }
    Ok(())
}

/// Re-reads the profile's plugin files (tools may have changed them through the VFS)
/// and rebuilds the plugin list.
fn reload_plugin_files(s: &mut Session) {
    use doryx_core::pluginlists::{parse_loadorder_txt, parse_lockedorder_txt, parse_plugins_txt};
    let dir = s.profile.dir.clone();
    let read = |name: &str| {
        doryx_core::fsutil::read_optional(&dir.join(name))
            .ok()
            .flatten()
    };
    let cp = s.profile.code_page;
    s.profile.plugins_txt = read("plugins.txt").map(|d| parse_plugins_txt(&d, cp));
    s.profile.loadorder = read("loadorder.txt").map(|d| parse_loadorder_txt(&d));
    s.profile.locked_order = read("lockedorder.txt").map(|d| parse_lockedorder_txt(&d));
    s.rebuild_plugins();
}

/// The Root deployer of an instance (Root Builder settings from `ModOrganizer.ini`,
/// state in `<instance>\dxmod\root-state`).
pub fn root_deployer(inst: &Instance, mod_roots: Vec<PathBuf>) -> RootDeployer {
    root_deployer_in(root_state_dir(inst), inst, mod_roots)
}

/// [`root_deployer`] with its state in `state_dir` (the legacy folder next to the exe).
/// [`root_deployer`] for a crash hunter run: isolated (see `doryx_vfs::RootConfig::sync_root`),
/// every change of the game folder goes to `sync_root`.
pub fn root_deployer_isolated(inst: &Instance, mod_roots: Vec<PathBuf>, sync_root: PathBuf) -> RootDeployer {
    let mut cfg = root_deployer(inst, mod_roots).config().clone();
    cfg.sync_root = Some(sync_root);
    RootDeployer::new(cfg)
}

/// [`root_deployer_isolated`] for a «Примерочная» run: `copy_root` (the Overwrite copy's `Root`)
/// is deployed in place of the real `overwrite\Root` and receives every change of the game
/// folder; the real Overwrite is never read or written by the deploy.
pub fn root_deployer_test(inst: &Instance, mod_roots: Vec<PathBuf>, copy_root: PathBuf) -> RootDeployer {
    let mut cfg = root_deployer(inst, mod_roots).config().clone();
    cfg.overwrite_root = copy_root.clone();
    cfg.sync_root = Some(copy_root);
    RootDeployer::new(cfg)
}

/// Two folder paths name the same folder (case-insensitive, `\` / `/` alike).
pub(crate) fn same_dir(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| {
        fold_case(&p.to_string_lossy().replace('/', "\\"))
            .trim_end_matches('\\')
            .to_string()
    };
    n(a) == n(b)
}

pub fn root_deployer_in(
    state_dir: PathBuf,
    inst: &Instance,
    mod_roots: Vec<PathBuf>,
) -> RootDeployer {
    let ini = inst.ini();
    let exclusions = ini
        .get_in("Plugins", "RootBuilder/exclusions")
        .map(|v| v.to_string_lossy())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| ROOT_BUILDER_DEFAULT_EXCLUSIONS.to_string());
    let hash = ini
        .get_in("Plugins", "RootBuilder/hash")
        .map(|v| v.to_bool())
        .unwrap_or(true);
    RootDeployer::new(RootConfig {
        game_dir: inst.game.path.clone(),
        mod_roots,
        overwrite_root: inst.paths.overwrite.join("Root"),
        exclusions: parse_exclusions(&exclusions),
        state_dir,
        mo2_dir: Some(inst.dir.clone()),
        hash,
        sync_root: None,
    })
}

/// `Root` folders of the enabled mods, ascending priority.
pub fn enabled_root_dirs(s: &Session) -> Vec<PathBuf> {
    s.profile
        .enabled_mod_folders()
        .filter(|m| s.quick(&m.name).has_root)
        .filter_map(|m| m.path.as_ref().map(|p| p.join("Root")))
        .collect()
}

fn find_exe<'a>(s: &'a Session, title: &str) -> AppResult<&'a CoreExecutable> {
    let exes = &s.instance.executables;
    exes.iter()
        .find(|e| e.title == title)
        .or_else(|| exes.iter().find(|e| eq_fold(&e.title, title)))
        .ok_or_else(|| AppError::new(format!("Программа «{title}» не найдена в списке MO2")))
}

/// First executable starting the game (`skse64_loader.exe` / `SkyrimSE.exe`), else the
/// first one.
pub fn primary_index(exes: &[&CoreExecutable]) -> Option<usize> {
    if exes.is_empty() {
        return None;
    }
    exes.iter()
        .position(|e| {
            e.binary.file_name().is_some_and(|f| {
                let f = f.to_string_lossy();
                f.eq_ignore_ascii_case("skse64_loader.exe")
                    || f.eq_ignore_ascii_case("SkyrimSE.exe")
            })
        })
        .or(Some(0))
}

/// Whether the binary exists or will exist after the Root deploy.
pub fn binary_available(e: &CoreExecutable, inst: &Instance, roots: &[PathBuf]) -> bool {
    available_binary(e, inst, roots).is_some()
}

/// The file the binary is (or will be after the Root deploy): the binary itself, else
/// its copy in a `Root` folder (enabled mods, then `overwrite\Root`) when it lives in the
/// game folder. The last enabled mod wins, as in the deploy.
pub fn available_binary(e: &CoreExecutable, inst: &Instance, roots: &[PathBuf]) -> Option<PathBuf> {
    if e.binary_exists {
        return Some(e.binary.clone());
    }
    let rel = strip_prefix_ci(&e.binary, &inst.game.path)?;
    let overwrite_root = inst.paths.overwrite.join("Root");
    std::iter::once(&overwrite_root)
        .chain(roots.iter().rev())
        .map(|r| r.join(&rel))
        .find(|p| p.is_file())
}

/// Icon of an executable from its file name and title.
pub fn guess_icon(title: &str, binary: &Path) -> &'static str {
    let file = binary
        .file_name()
        .map(|f| f.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let hay = format!("{file} {}", title.to_lowercase());
    let has = |words: &[&str]| words.iter().any(|w| hay.contains(w));
    if matches!(
        file.as_str(),
        "skse64_loader.exe" | "skyrimse.exe" | "skyrimselauncher.exe"
    ) {
        "game"
    } else if has(&["xedit", "sseedit", "tes5edit", "fo4edit"]) {
        "xedit"
    } else if has(&["bodyslide", "outfitstudio", "outfit studio"]) {
        "bodyslide"
    } else if has(&["pandora", "nemesis", "fnis"]) {
        "pandora"
    } else if has(&["dyndolod", "texgen", "xlodgen", "lodgen"]) {
        "dyndolod"
    } else if has(&["synthesis"]) {
        "synthesis"
    } else if file.starts_with("loot")
        || title.to_lowercase().split_whitespace().any(|w| w == "loot")
    {
        "loot"
    } else {
        "tool"
    }
}

/// `path` relative to `base`, comparing components case-insensitively.
pub fn strip_prefix_ci(path: &Path, base: &Path) -> Option<PathBuf> {
    let norm = |p: &Path| -> Vec<String> {
        p.components()
            .filter(|c| !matches!(c, Component::CurDir))
            .map(|c| fold_case(&c.as_os_str().to_string_lossy()).into_owned())
            .collect()
    };
    let (p, b) = (norm(path), norm(base));
    if p.len() <= b.len() || p[..b.len()] != b[..] {
        return None;
    }
    Some(path.components().skip(b.len()).collect())
}

/// Case-insensitive lookup of a file in a folder.
pub fn find_file_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let n = e.file_name();
        (n.to_string_lossy().eq_ignore_ascii_case(name) && e.path().is_file()).then(|| e.path())
    })
}

/// Adds `key=value` to `[section]` for every key that is missing (sections and keys
/// compared case-insensitively, in every block of the section). Existing values are never
/// changed. Every other byte of the file stays (the shared INI model: BOM, CRLF or LF, comments;
/// a new line takes the file's line end, CRLF for a new file). Returns whether the file was
/// written. A file the model keeps read-only (UTF-16, NUL bytes…) is refused only when a key
/// is actually missing.
pub fn ensure_ini_keys(path: &Path, keys: &[(&str, &str, &str)]) -> io::Result<bool> {
    use doryx_insight::ini::{Edit, IniDoc};
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let doc = IniDoc::parse(&data);
    if doc.read_only.is_some() && keys.iter().all(|(s, k, _)| !doc.values(s, k).is_empty()) {
        return Ok(false);
    }
    let edits: Vec<Edit> = keys
        .iter()
        .map(|(s, k, v)| Edit::AddIfMissing {
            section: (*s).to_string(),
            key: (*k).to_string(),
            value: (*v).to_string(),
        })
        .collect();
    let out = doc.apply(&edits).map_err(|e| io::Error::other(e.to_string()))?;
    if out == data {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    doryx_core::fsutil::atomic_write(path, &out).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_keys_are_added_only_when_missing() {
        let dir = std::env::temp_dir().join(format!("dxmod-ini-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("SkyrimCustom.ini");
        std::fs::write(
            &p,
            "\u{feff}[General]\r\nsLanguage=RUSSIAN\r\n\r\n[Display]\r\nfGamma=1.0\r\n",
        )
        .unwrap();
        let keys = [
            ("General", "sLocalSavePath", "__MO_Saves\\"),
            ("general", "SLANGUAGE", "ENGLISH"),
            ("Launcher", "bEnableFileSelection", "1"),
        ];
        assert!(ensure_ini_keys(&p, &keys).unwrap());
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(
            text,
            "\u{feff}[General]\r\nsLanguage=RUSSIAN\r\nsLocalSavePath=__MO_Saves\\\r\n\r\n\
             [Display]\r\nfGamma=1.0\r\n\r\n[Launcher]\r\nbEnableFileSelection=1\r\n"
        );
        assert!(
            !ensure_ini_keys(&p, &keys).unwrap(),
            "second run changes nothing"
        );
        let fresh = dir.join("new.ini");
        assert!(ensure_ini_keys(&fresh, &[("General", "a", "1")]).unwrap());
        assert_eq!(
            std::fs::read_to_string(&fresh).unwrap(),
            "[General]\r\na=1\r\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The behaviour fix of the INI model (design note §14): a LF file stays LF (it used to be
    /// rewritten with CRLF before every launch), a missing final newline stays missing, and a
    /// repeated section is looked at in every block.
    #[test]
    fn ini_keys_keep_lf_files_lf() {
        let dir = std::env::temp_dir().join(format!("dxmod-ini-lf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("Skyrim.ini");
        std::fs::write(&p, "[General]\nsLanguage=RUSSIAN\n\n[Display]\nfGamma=1.0").unwrap();
        assert!(ensure_ini_keys(&p, &[("Launcher", "bEnableFileSelection", "1"), ("General", "sLocalSavePath", "__MO_Saves\\")]).unwrap());
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "[General]\nsLanguage=RUSSIAN\nsLocalSavePath=__MO_Saves\\\n\n[Display]\nfGamma=1.0\n\n[Launcher]\nbEnableFileSelection=1"
        );
        let twice = dir.join("SkyrimPrefs.ini");
        std::fs::write(&twice, "[NavMesh]\nfA=1\n[Other]\nx=1\n[NavMesh]\nbEnableFileSelection=0\n").unwrap();
        assert!(!ensure_ini_keys(&twice, &[("navmesh", "bEnableFileSelection", "1")]).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn proc(pid: u32, ppid: u32, name: &str) -> doryx_vfs::ProcessInfo {
        doryx_vfs::ProcessInfo {
            pid,
            ppid,
            name: name.into(),
        }
    }

    /// (process, exit code, run time in ms)
    type Exit = (doryx_vfs::ProcessInfo, Option<u32>, Option<u64>);

    fn outcome(exits: Vec<Exit>) -> doryx_vfs::LaunchOutcome {
        doryx_vfs::LaunchOutcome {
            end: doryx_vfs::WaitEnd::Completed,
            exit_code: Some(0),
            spawned: exits.iter().map(|(p, _, _)| p.clone()).collect(),
            exits: exits
                .into_iter()
                .map(|(process, code, ms)| doryx_vfs::ProcessExit {
                    process,
                    code,
                    lifetime: ms.map(std::time::Duration::from_millis),
                })
                .collect(),
            left_running: Vec::new(),
            job_kept_open: false,
            elapsed: std::time::Duration::from_secs(5),
        }
    }

    #[test]
    fn the_game_is_the_one_dxmod_waited_on() {
        // The loader starts the game; the game opens Steam and exits 53 after 2 s; Steam starts
        // the game again (not waited on, still running when the launch ended).
        let o = outcome(vec![
            (proc(10, 1, "skse64_loader.exe"), Some(0), Some(100)),
            (proc(11, 10, "SkyrimSE.exe"), Some(53), Some(2_000)),
            (proc(12, 11, "steam.exe"), None, None),
            (proc(13, 12, "steamwebhelper.exe"), None, None),
            (proc(14, 12, "SkyrimSE.exe"), None, None),
        ]);
        let g = game_exit(&o);
        assert_eq!(
            (g.code, g.game_ms, g.game_seen, g.steam_in_tree),
            (Some(53), Some(2_000), true, true)
        );
        assert!(under_steam(&o, 14) && !under_steam(&o, 11) && !under_steam(&o, 10));

        // Only a game below Steam: the old rule (the last one).
        let o = outcome(vec![
            (proc(12, 99, "steam.exe"), None, None),
            (proc(14, 12, "SkyrimSE.exe"), Some(0), Some(60_000)),
        ]);
        let g = game_exit(&o);
        assert_eq!((g.code, g.game_ms), (Some(0), Some(60_000)));

        // An ordinary launch; a pid loop in the parents does not hang.
        let o = outcome(vec![
            (proc(20, 21, "skse64_loader.exe"), Some(0), Some(100)),
            (proc(21, 20, "SkyrimSE.exe"), Some(0), Some(600_000)),
        ]);
        let g = game_exit(&o);
        assert_eq!(
            (g.code, g.game_ms, g.steam_in_tree),
            (Some(0), Some(600_000), false)
        );
        assert!(!under_steam(&o, 21));
        // No game at all.
        let loader = (proc(30, 1, "skse64_loader.exe"), Some(0), Some(50));
        let g = game_exit(&outcome(vec![loader]));
        assert_eq!((g.code, g.game_seen, g.game_ms), (None, false, None));
    }

    #[test]
    fn icons_and_prefixes() {
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(guess_icon("SSEEdit", &p(r"D:\t\SSEEdit64.exe")), "xedit");
        assert_eq!(
            guess_icon("BodySlide x64", &p(r"D:\m\BodySlide x64.exe")),
            "bodyslide"
        );
        assert_eq!(
            guess_icon("Nemesis", &p(r"D:\t\Nemesis Unlimited Behavior Engine.exe")),
            "pandora"
        );
        assert_eq!(guess_icon("TexGen", &p(r"D:\t\TexGenx64.exe")), "dyndolod");
        assert_eq!(
            guess_icon("Synthesis", &p(r"D:\t\Synthesis.exe")),
            "synthesis"
        );
        assert_eq!(guess_icon("LOOT", &p(r"D:\t\LOOT.exe")), "loot");
        assert_eq!(guess_icon("Play", &p(r"D:\g\skse64_loader.exe")), "game");
        assert_eq!(guess_icon("Bloot tool", &p(r"D:\t\x.exe")), "tool");
        assert_eq!(
            strip_prefix_ci(
                &p(r"D:\I\stock game\skse64_loader.exe"),
                &p(r"d:\i\Stock Game")
            ),
            Some(p("skse64_loader.exe"))
        );
        assert_eq!(
            strip_prefix_ci(&p(r"D:\I\x.exe"), &p(r"D:\I\Stock Game")),
            None
        );
    }
}
