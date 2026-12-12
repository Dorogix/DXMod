//! The core behind the Tauri commands: the opened MO2 instance, its loaded profile,
//! plugin list and conflict index, DXMod settings, the event emitter and the lazily
//! created VFS. Everything here is synchronous; commands run it on blocking threads.
//!
//! Background work (conflict index, mod sizes) runs on one worker thread that always
//! builds for the newest state: every change of the enabled mod set or their order bumps
//! `Session::generation`, and results for an older generation or session are dropped.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use doryx_core::conflicts::OriginStats;
use doryx_core::text::fold_case;
use doryx_core::vfs::{profile_origins, walk_options};
use doryx_core::{ConflictIndex, GameVariant, Instance, LoadedProfile, PluginList};
use rayon::prelude::*;

use crate::api::{GameState, InstanceSummary};
use crate::categories::Categories;
use crate::error::{AppError, AppResult};
use crate::events::{EventSink, Events};
use crate::runtime::RuntimePaths;
use crate::settings::{BuildName, SettingsStore};

/// Locks a mutex, ignoring poisoning (a panicked worker must not take the app down).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// DXMod's own test profiles («Охотник», «Примерочная»): `InstanceSummary.testProfiles` lists
/// the ones that exist; the INI tab never lists or edits their files.
pub(crate) const TEST_PROFILES: [&str; 2] = [crate::hunt::TEST_PROFILE, crate::tryon::TRY_ON_PROFILE];

/// Whether `name` is one of [`TEST_PROFILES`] (case-insensitive, as profile folders are).
pub(crate) fn is_test_profile(name: &str) -> bool {
    TEST_PROFILES.iter().any(|p| doryx_core::text::eq_fold(p, name))
}

/// The game's per-user folders. Normally resolved from the instance; tests override
/// them so nothing touches the real Documents / %LOCALAPPDATA%.
#[derive(Debug, Clone)]
pub struct UserDirs {
    /// `Documents\My Games\Skyrim Special Edition`.
    pub my_games: PathBuf,
    /// `%LOCALAPPDATA%\Skyrim Special Edition`.
    pub local_app_data: PathBuf,
}

/// Construction options of [`Core`].
#[derive(Debug, Clone)]
pub struct CoreOptions {
    pub paths: RuntimePaths,
    pub user_dirs: Option<UserDirs>,
}

/// Cheap per-mod facts read when a profile is loaded.
#[derive(Debug, Clone, Copy, Default)]
pub struct QuickInfo {
    /// `.esp/.esm/.esl` files at the mod root.
    pub plugins: u32,
    /// The mod has a `Root` folder.
    pub has_root: bool,
}

/// Session-stable mod ids (assigned in priority order when the profile is loaded).
#[derive(Debug, Clone, Default)]
pub struct ModIds {
    by_name: HashMap<String, u32>,
    names: Vec<String>,
}

impl ModIds {
    /// Id of `name`, assigned when new (installs add mods to a running session).
    pub(crate) fn assign(&mut self, name: &str) -> u32 {
        let key = fold_case(name).into_owned();
        if let Some(&id) = self.by_name.get(&key) {
            return id;
        }
        let id = self.names.len() as u32;
        self.by_name.insert(key, id);
        self.names.push(name.to_string());
        id
    }

    /// Id of a mod folder name (case-insensitive).
    pub fn get(&self, name: &str) -> Option<u32> {
        self.by_name.get(fold_case(name).as_ref()).copied()
    }

    /// Folder name of an id.
    pub fn name(&self, id: u32) -> Option<&str> {
        self.names.get(id as usize).map(String::as_str)
    }

    /// A folder renamed (`renameMod`): its id now names `new` (the old name is free again).
    /// Returns the id; `None` when `old` had none (then `new` gets a new one).
    pub(crate) fn rename(&mut self, old: &str, new: &str) -> Option<u32> {
        let Some(id) = self.by_name.remove(fold_case(old).as_ref()) else {
            self.assign(new);
            return None;
        };
        self.by_name.insert(fold_case(new).into_owned(), id);
        self.names[id as usize] = new.to_string();
        Some(id)
    }
}

/// An opened instance with its active profile.
pub struct Session {
    /// Unique per open / profile switch.
    pub id: u64,
    pub instance: Arc<Instance>,
    pub profile: LoadedProfile,
    pub plugins: PluginList,
    pub ids: ModIds,
    /// Keyed by the folded mod name.
    pub quick: HashMap<String, QuickInfo>,
    pub categories: Categories,
    /// File version of `SkyrimSE.exe`.
    pub game_version: Option<String>,
    /// Bumped on every change of the enabled mods or their order.
    pub generation: u64,
    /// Latest conflict index and the generation it was built for.
    pub index: Option<Arc<ConflictIndex>>,
    pub index_generation: u64,
    /// Per-mod conflict counters from `index`, keyed by the folded mod name.
    pub origin_stats: HashMap<String, OriginStats>,
    /// The background size pass ran for this session.
    pub sizes_done: bool,
}

impl Session {
    /// Facts of a mod.
    pub fn quick(&self, name: &str) -> QuickInfo {
        self.quick
            .get(fold_case(name).as_ref())
            .copied()
            .unwrap_or_default()
    }

    /// Rebuilds the plugin list from the current profile (mods and list files).
    pub fn rebuild_plugins(&mut self) {
        self.plugins = PluginList::load(&self.instance, &self.profile, None);
    }

    /// The game's per-user folders.
    pub fn user_dirs(&self, over: Option<&UserDirs>) -> AppResult<UserDirs> {
        if let Some(u) = over {
            return Ok(u.clone());
        }
        let g = &self.instance.game;
        let my_games = g.my_games_dir.clone().ok_or_else(|| {
            AppError::new("Не удалось определить папку «Документы» (My Games) для игры")
        })?;
        let local_app_data = g
            .local_app_data_dir
            .clone()
            .ok_or_else(|| AppError::new("Не удалось определить папку %LOCALAPPDATA% для игры"))?;
        Ok(UserDirs {
            my_games,
            local_app_data,
        })
    }
}

/// Quits the app (`AppHandle::exit(0)` in the app, a recorder in tests).
pub type ExitHandler = Arc<dyn Fn() + Send + Sync>;

/// What happens when the window is closed.
#[derive(Debug, Default)]
struct CloseState {
    /// The window was closed during a launch: quit once the launch has been cleaned up.
    after_game: bool,
    /// The app is quitting: no new launch may start.
    closing: bool,
}

/// The DXMod core. Shared as `Arc<Core>` between commands and worker threads.
pub struct Core {
    /// The core itself, for background work started from `&self` methods.
    pub(crate) me: Weak<Core>,
    pub(crate) paths: RuntimePaths,
    pub(crate) user_dirs: Option<UserDirs>,
    pub(crate) events: Events,
    pub(crate) settings: SettingsStore,
    pub(crate) session: Mutex<Option<Session>>,
    session_counter: AtomicU64,
    ready: Mutex<bool>,
    ready_cv: Condvar,
    worker_running: Mutex<bool>,
    /// The process-wide usvfs controller, created on the first launch.
    pub(crate) vfs: Mutex<Option<Arc<doryx_vfs::Vfs>>>,
    /// Mod folder sizes, keyed by folder path (kept across profile switches).
    pub(crate) size_cache: Mutex<HashMap<PathBuf, u64>>,
    /// Lock order: `close`, then the game state inside `events`.
    close: Mutex<CloseState>,
    exit_handler: Mutex<Option<ExitHandler>>,
    /// Time of the last profile backup, keyed by profile folder.
    pub(crate) last_backup: Mutex<HashMap<PathBuf, Instant>>,
    /// Smart sort: status, background job, undo record (see `sort`).
    pub(crate) sort: crate::sort::SortRuntime,
    /// Mod installs and FOMOD sessions (see `install`).
    pub(crate) install: crate::install::InstallRuntime,
    /// Nexus account, download queue, mod browser cache (see `nexus`).
    pub(crate) nexus: crate::nexus::NexusRuntime,
    /// Starter pack run and progress (see `starter`).
    pub(crate) starter: crate::starter::StarterRuntime,
    /// Preflight: background scan, its results and file cache (see `preflight`).
    pub(crate) preflight: crate::preflight::PreflightRuntime,
    /// Built-in tools: the running tool, installs, version checks (see `tools`).
    pub(crate) tools: crate::tools::ToolsRuntime,
    /// «Машина времени»: event log, snapshots, bursts, game sessions (see `timeline`).
    pub(crate) timeline: crate::timeline::TimelineRuntime,
    /// «Охотник на виновника вылета»: `hunt.json` cache, one hunt operation at a time.
    pub(crate) hunt: crate::hunt::HuntRuntime,
    /// «Доктор сейвов»: header / facts caches, the background scan, one write at a time (see
    /// `saves`).
    pub(crate) saves: crate::saves::SavesRuntime,
    /// «Пульс Papyrus»: the followed game session, the monitor, the sessions cache (see
    /// `pulse`).
    pub(crate) pulse: crate::pulse::PulseRuntime,
    /// «Автоперегенерация»: snapshot, verdicts, the running / queued rebuild (see `regen`).
    pub(crate) regen: crate::regen::RegenRuntime,
    /// «Конфликты наглядно» / «Виртуальный Data»: the tree, previews, tokens (see `vdata`).
    pub(crate) vdata: crate::vdata::VDataRuntime,
    /// «Склад без дублей»: scan, last result, the running apply/split, recovery hold (see
    /// `dedup`).
    pub(crate) dedup: crate::dedup::DedupRuntime,
    /// «Примерочная»: one try-on operation at a time, the launch flag, caches (see `tryon`).
    pub(crate) tryon: crate::tryon::TryOnRuntime,
    /// «BSA/BA2»: the archive list, folder trees, check results, the running task (see
    /// `archives`).
    pub(crate) archives: crate::archives::ArchivesRuntime,
    /// «INI»: facts cache, served contents, known setting names, the write lock (see `ini`).
    pub(crate) ini: crate::ini::IniRuntime,
    /// «Карта клавиш»: the built map, its file cache, the rebuild worker (see `keymap`).
    pub(crate) keymap: crate::keymap::KeymapRuntime,
    /// «Помощник установки»: build facts, ESL cache, the background hints task (see `helper`).
    pub(crate) helper: crate::helper::HelperRuntime,
    /// «Русификатор-радар»: the last report, the scan worker, the walk cache (see `ru_radar`).
    pub(crate) ru_radar: crate::ru_radar::RuRadarRuntime,
    /// «Советы LOOT»: the last evaluation and the one running (see `loot_advice`).
    pub(crate) loot_advice: crate::loot_advice::LootAdviceRuntime,
    /// «Умные патчи», stage B: the cache and the click asking Nexus (see `pair_patches`).
    pub(crate) pair_patches: crate::pair_patches::PairPatchRuntime,
    /// «Карта мира конфликтов»: the last scan, the one running, the per-plugin walks (see
    /// `worldmap`).
    pub(crate) world_map: crate::worldmap::WorldMapRuntime,
    /// «Удалить мод»: a session left stale by a failed removal (see `uninstall`).
    pub(crate) uninstall: crate::uninstall::UninstallRuntime,
    /// «Рецепты» B: the export's scan of the build, the running export (see `recipes`).
    pub(crate) recipes: crate::recipes::RecipesRuntime,
    /// MO2 parity, part 1: list actions (see `listedit`; test hooks).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) listedit: crate::listedit::ListEditRuntime,
    /// Running programs as the refusals see them (tests: only their own; see `procs`).
    pub(crate) procs: crate::procs::Procs,
}

impl Core {
    /// Creates the core. Call [`Core::startup`] (or [`Core::mark_ready`]) afterwards.
    pub fn new(options: CoreOptions, sink: EventSink) -> Arc<Core> {
        let _ = std::fs::create_dir_all(&options.paths.data_dir);
        Arc::new_cyclic(|me| Core {
            me: me.clone(),
            procs: crate::procs::Procs::new(&options.paths.data_dir),
            settings: SettingsStore::load(&options.paths.data_dir),
            paths: options.paths,
            user_dirs: options.user_dirs,
            events: Events::new(sink),
            session: Mutex::new(None),
            session_counter: AtomicU64::new(1),
            ready: Mutex::new(false),
            ready_cv: Condvar::new(),
            worker_running: Mutex::new(false),
            vfs: Mutex::new(None),
            size_cache: Mutex::new(HashMap::new()),
            close: Mutex::new(CloseState::default()),
            exit_handler: Mutex::new(None),
            last_backup: Mutex::new(HashMap::new()),
            sort: crate::sort::SortRuntime::default(),
            install: crate::install::InstallRuntime::default(),
            nexus: crate::nexus::NexusRuntime::default(),
            starter: crate::starter::StarterRuntime::default(),
            preflight: crate::preflight::PreflightRuntime::default(),
            tools: crate::tools::ToolsRuntime::default(),
            timeline: crate::timeline::TimelineRuntime::default(),
            hunt: crate::hunt::HuntRuntime::default(),
            saves: crate::saves::SavesRuntime::default(),
            pulse: crate::pulse::PulseRuntime::default(),
            regen: crate::regen::RegenRuntime::default(),
            vdata: crate::vdata::VDataRuntime::default(),
            dedup: crate::dedup::DedupRuntime::default(),
            tryon: crate::tryon::TryOnRuntime::default(),
            archives: crate::archives::ArchivesRuntime::default(),
            ini: crate::ini::IniRuntime::default(),
            keymap: crate::keymap::KeymapRuntime::default(),
            helper: crate::helper::HelperRuntime::default(),
            ru_radar: crate::ru_radar::RuRadarRuntime::default(),
            loot_advice: crate::loot_advice::LootAdviceRuntime::default(),
            pair_patches: crate::pair_patches::PairPatchRuntime::default(),
            world_map: crate::worldmap::WorldMapRuntime::default(),
            uninstall: crate::uninstall::UninstallRuntime::default(),
            recipes: crate::recipes::RecipesRuntime::default(),
            listedit: crate::listedit::ListEditRuntime::default(),
        })
    }

    /// Opens the last instance on a background thread and undoes a Root deployment that a
    /// crash left in its game folder; commands wait until it is done.
    pub fn startup(self: &Arc<Self>) {
        // Names only (never the key): which Nexus API and credential this copy uses.
        self.log(&self.nexus.describe());
        let core = self.clone();
        std::thread::Builder::new()
            .name("dxmod-startup".into())
            .spawn(move || {
                let last = core.settings.read(|s| s.last_instance.clone());
                if let Some(path) = last {
                    let _task = core.events.task("open", "Открытие сборки");
                    match core.open_instance_inner(&path) {
                        Ok(_) => core.recover_root_on_startup(),
                        Err(e) => core.log(&format!("auto-open of {path} failed: {e}")),
                    }
                }
                core.mark_ready();
            })
            .expect("spawn startup thread");
    }

    // --------------------------------------------------------------- closing

    /// Sets what quits the app.
    pub fn set_exit_handler(&self, handler: ExitHandler) {
        *lock(&self.exit_handler) = Some(handler);
    }

    /// The window asks to close. Returns `true` when the close must wait: a launch is being
    /// prepared or a program runs, so the app quits by itself once the launch has been
    /// cleaned up (Root removed, plugin lists re-read). Otherwise the app is closing and no
    /// new launch may start.
    pub fn request_close(&self) -> bool {
        let deferred = {
            let mut close = lock(&self.close);
            if self.events.game().is_busy() {
                if !close.after_game {
                    self.log("close requested during a launch: deferred until the program exits");
                }
                close.after_game = true;
                true
            } else {
                close.closing = true;
                false
            }
        };
        if !deferred {
            // The last burst of edits must not be lost with the window.
            self.timeline_flush_now();
        }
        deferred
    }

    /// A close waits for the running launch.
    pub fn close_pending(&self) -> bool {
        lock(&self.close).after_game
    }

    /// Switches to `preparing` unless a launch is active or the app is closing.
    pub(crate) fn begin_launch(&self) -> AppResult<()> {
        let close = lock(&self.close);
        if close.closing {
            return Err(AppError::new("DXMod закрывается, запуск отменён."));
        }
        if self.timeline.restoring() {
            return Err(AppError::new("Идёт откат сборки. Дождитесь его окончания, затем запускайте."));
        }
        self.timeline_writes_allowed()?;
        // «Склад без дублей»: never while it links or splits files, or an interrupted run waits.
        self.dedup_writes_allowed()?;
        // «Примерочная»: never while a keep is finished after a power cut and waits.
        self.tryon_writes_allowed()?;
        // «BSA/BA2»: never while an extraction is about to put a new mod into the build.
        self.archives_writes_allowed()?;
        if !self.events.try_begin_launch("Подготовка к запуску…") {
            return Err(AppError::new("Игра или инструмент уже запущены"));
        }
        Ok(())
    }

    /// Runs `f` under the lock [`Core::begin_launch`] takes, with whether a launch is active.
    pub(crate) fn under_launch_lock<R>(&self, f: impl FnOnce(bool) -> R) -> R {
        let close = lock(&self.close);
        let r = f(close.closing || self.events.game().is_busy());
        drop(close);
        r
    }

    /// «Склад без дублей»: marks `op` running unless a launch is being prepared or a program runs
    /// (under the same lock as [`Core::begin_launch`], so the two never overlap).
    pub(crate) fn dedup_mark_busy(&self, op: &'static str) -> AppResult<()> {
        let close = lock(&self.close);
        if close.closing {
            return Err(AppError::new("DXMod закрывается."));
        }
        if self.events.game().is_busy() {
            return Err(AppError::new(
                "Сначала закройте игру или программу — DXMod не трогает файлы модов, пока они открыты.",
            ));
        }
        let mut st = lock(&self.dedup.st);
        // A link check is short (≈ 0,5 s on TrueAE): wait for it.
        let t = Instant::now();
        while st.busy == Some("checking") && t.elapsed() < Duration::from_secs(15) {
            drop(st);
            std::thread::sleep(Duration::from_millis(20));
            st = lock(&self.dedup.st);
        }
        if let Some(b) = st.busy {
            return Err(AppError::new(format!(
                "Склад уже занят ({}). Дождитесь окончания.",
                match b {
                    "applying" => "связывание",
                    "splitting" => "разделение",
                    "recovering" => "доводит прерванную работу",
                    _ => "проверка",
                }
            )));
        }
        st.busy = Some(op);
        drop(close);
        Ok(())
    }

    /// Ends a launch with `state` (`exited`, or `idle` after a failed preparation) and
    /// quits the app when a close was deferred. Returns `true` when quitting.
    pub(crate) fn end_launch(&self, state: GameState) -> bool {
        let quit = {
            let mut close = lock(&self.close);
            self.events.set_game(state);
            if close.after_game {
                close.closing = true;
            }
            close.after_game
        };
        if quit {
            self.log("launch finished: quitting as the window was closed during it");
            let handler = lock(&self.exit_handler).clone();
            match handler {
                Some(exit) => exit(),
                None => self.log("no exit handler set; DXMod keeps running"),
            }
        }
        quit
    }

    /// Lets commands run (startup finished).
    pub fn mark_ready(&self) {
        *lock(&self.ready) = true;
        self.ready_cv.notify_all();
    }

    /// Blocks until startup finished.
    pub fn wait_ready(&self) {
        let mut r = lock(&self.ready);
        while !*r {
            r = self.ready_cv.wait(r).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Appends a line to `dxmod-data\logs\dxmod.log` (diagnostics, never fails).
    pub fn log(&self, msg: &str) {
        use std::io::Write;
        let dir = self.paths.data_dir.join("logs");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("dxmod.log"))
        {
            let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            let _ = writeln!(f, "[{now}] {msg}");
        }
    }

    /// Refuses while a launch is being prepared or a program runs (MO2 locks its UI too), while
    /// a restore runs, and while the repair of an interrupted restore waits (a write now would
    /// be undone by that repair), and while the session's lists are stale after a failed «Удалить
    /// мод» (read again here when possible). Every profile writer calls this.
    pub fn ensure_not_busy(&self) -> AppResult<()> {
        self.ensure_no_launch()?;
        self.ensure_not_restoring()?;
        self.timeline_writes_allowed()?;
        self.dedup_writes_allowed()?;
        self.tryon_writes_allowed()?;
        self.uninstall_writes_allowed()
    }

    /// Why a write into the build is refused now (Russian), `None` when it may go ahead: a busy
    /// core ([`Core::ensure_not_busy`]), an archive extraction into a new mod, a service profile
    /// («Охотник» / «Примерочная»: `service` says what DXMod does not do there), the game, MO2 or
    /// a tool running. The «Русификатор» writes and «Советы LOOT» share it.
    pub(crate) fn build_write_refusal(&self, service: &str) -> Option<String> {
        let (inst, profile) = self.with_session(|s| Ok((s.instance.clone(), s.profile.name.clone()))).ok()?;
        self.build_write_refusal_in(&inst, &profile, service)
    }

    /// [`Core::build_write_refusal`] for an instance and profile the caller has (also with the
    /// session lock held: it never takes it).
    pub(crate) fn build_write_refusal_in(&self, inst: &Instance, profile: &str, service: &str) -> Option<String> {
        if let Err(e) = self.ensure_not_busy() {
            return Some(e.0);
        }
        if let Err(e) = self.archives_writes_allowed() {
            return Some(e.0);
        }
        if is_test_profile(profile) {
            return Some(format!("Открыт служебный профиль DXMod («Охотник» или «Примерочная») — {service}."));
        }
        if crate::regen::flow::game_running(inst) || self.events.game().is_busy() {
            return Some("Сначала закройте игру — DXMod не меняет файлы сборки, пока она запущена.".into());
        }
        if inst.mo2_running().unwrap_or(true) {
            return Some("Сначала закройте Mod Organizer 2 — DXMod не меняет файлы сборки, пока он открыт.".into());
        }
        if let Some(t) = crate::dedup::running_tool_process(&self.procs) {
            return Some(format!("Сначала закройте {t} — DXMod не меняет файлы сборки, пока программы открыты."));
        }
        None
    }

    /// Refuses while a restore runs: opening the build again now would repair a journal that is
    /// not interrupted but live.
    pub(crate) fn ensure_not_restoring(&self) -> AppResult<()> {
        if self.timeline.restoring() {
            Err(AppError::new(
                "Идёт откат сборки. Дождитесь его окончания, затем повторите.",
            ))
        } else {
            Ok(())
        }
    }

    /// Refuses while a launch is being prepared or a program runs.
    pub(crate) fn ensure_no_launch(&self) -> AppResult<()> {
        if self.events.game().is_busy() {
            Err(AppError::new(
                "Сейчас запущена игра или инструмент. Дождитесь их завершения, затем повторите.",
            ))
        } else {
            Ok(())
        }
    }

    /// Runs `f` on the session; fails when no instance is open.
    pub fn with_session<R>(&self, f: impl FnOnce(&Session) -> AppResult<R>) -> AppResult<R> {
        let guard = lock(&self.session);
        match guard.as_ref() {
            Some(s) => f(s),
            None => Err(no_instance()),
        }
    }

    /// Runs `f` on the session mutably; fails when no instance is open.
    pub fn with_session_mut<R>(
        &self,
        f: impl FnOnce(&mut Session) -> AppResult<R>,
    ) -> AppResult<R> {
        let mut guard = lock(&self.session);
        match guard.as_mut() {
            Some(s) => f(s),
            None => Err(no_instance()),
        }
    }

    // ---------------------------------------------------------------- instance

    /// `getInstance`.
    pub fn get_instance(&self) -> AppResult<Option<InstanceSummary>> {
        self.wait_ready();
        let guard = lock(&self.session);
        guard.as_ref().map(|s| self.summary(s)).transpose()
    }

    /// `InstanceSummary` of a session, with the build name from the DXMod settings.
    fn summary(&self, s: &Session) -> AppResult<InstanceSummary> {
        let name = self.settings.read(|st| {
            st.instance(&s.instance.dir)
                .and_then(|i| i.build_name.clone())
        });
        summary(s, name.as_ref())
    }

    /// `setBuildName`: the owner's own name of the open build, shown on the stage instead
    /// of the modlist author's name. Saved per instance in the DXMod settings only (the MO2
    /// instance is not touched, so it works while MO2 or the game runs). Values are
    /// trimmed; an empty title clears the name; the title may have up to 48 characters,
    /// the subtitle up to 64 (longer values are refused). Returns the updated summary.
    pub fn set_build_name(
        &self,
        title: Option<&str>,
        subtitle: Option<&str>,
    ) -> AppResult<InstanceSummary> {
        self.wait_ready();
        let name = BuildName::normalize(title, subtitle)?;
        let guard = lock(&self.session);
        let s = guard.as_ref().ok_or_else(no_instance)?;
        let dir = s.instance.dir.clone();
        self.settings
            .update(|st| st.instance_mut(&dir).build_name = name)?;
        self.summary(s)
    }

    /// `openInstance`.
    pub fn open_instance(self: &Arc<Self>, path: &str) -> AppResult<InstanceSummary> {
        self.wait_ready();
        // Opening (again) is how a postponed restore repair is retried: not refused by it.
        self.ensure_no_launch()?;
        // An extraction into a new mod moves its folder into this session's mods folder.
        self.archives_writes_allowed()?;
        let _task = self.events.task("open", "Открытие сборки");
        let summary = self.open_instance_inner(path)?;
        // Same guarded recovery as on auto-open: undo an unfinished Root deploy of this instance.
        self.recover_root_on_startup();
        Ok(summary)
    }

    fn open_instance_inner(self: &Arc<Self>, path: &str) -> AppResult<InstanceSummary> {
        // Also the startup auto-open (which runs before any command, so before any restore).
        self.ensure_not_restoring()?;
        let instance = Arc::new(Instance::open(path.trim())?);
        // Tests: the programs of the opened build count for its refusals (see `procs`).
        self.procs.watch(&instance.dir);
        self.procs.watch(&instance.game.path);
        let remembered = self.settings.read(|s| {
            s.instance(&instance.dir)
                .and_then(|i| i.active_profile.clone())
        });
        let profile = match remembered {
            Some(p) if instance.profile_dir(&p).is_dir() => p,
            _ => instance.resolve_profile_name(None)?,
        };
        // An active crash hunt never leaves the user in its test profile; nor does a try-on.
        let profile = crate::hunt::profile_on_open(&instance, &profile);
        let profile = crate::tryon::profile_on_open(&instance, &profile);
        self.hunt_session_changed();
        self.tryon_session_changed();
        // A restore a power cut interrupted is repaired before the profile is read.
        self.timeline_recover_instance(&instance);
        let session = self.build_session(instance.clone(), &profile)?;
        let out = self.summary(&session)?;
        self.timeline_session_changing();
        *lock(&self.session) = Some(session);
        self.vdata_session_changed();
        self.settings.update(|s| {
            s.remember_instance(&instance.dir);
            s.instance_mut(&instance.dir).active_profile = Some(profile.clone());
        })?;
        self.timeline_session_opened();
        // «Автоперегенерация»: a rebuild a power cut interrupted is finished or rolled back.
        self.regen_recover_instance();
        // «Склад без дублей»: an interrupted apply/split is finished or rolled back; the links
        // are checked (runs from MO2 since the last open).
        self.dedup_session_opened();
        // «Примерочная»: an interrupted try-on is settled (cleanup, restore, or a keep finished).
        self.tryon_recover_instance();
        // «BSA/BA2»: an extraction a power cut interrupted is undone or finished.
        self.archives_recover_instance();
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_session_changed();
        self.saves_session_changed();
        self.pulse_session_changed();
        Ok(out)
    }

    /// `setActiveProfile`.
    pub fn set_active_profile(self: &Arc<Self>, profile: &str) -> AppResult<()> {
        self.wait_ready();
        self.ensure_no_launch()?;
        self.ensure_not_restoring()?;
        // An extraction into a new mod lists it in the profile it started in.
        self.archives_writes_allowed()?;
        let instance = self.with_session(|s| Ok(s.instance.clone()))?;
        let _task = self.events.task("open", "Загрузка профиля");
        self.timeline_recover_instance(&instance);
        let session = self.build_session(instance.clone(), profile)?;
        self.timeline_session_changing();
        *lock(&self.session) = Some(session);
        self.vdata_session_changed();
        self.settings.update(|s| {
            s.instance_mut(&instance.dir).active_profile = Some(profile.to_string());
        })?;
        self.timeline_session_opened();
        // «BSA/BA2»: an interrupted extraction of THIS profile waited for it to be open (its
        // list is written with the backup and the timeline event of the active profile).
        self.archives_recover_instance();
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_session_changed();
        self.saves_session_changed();
        self.pulse_session_changed();
        Ok(())
    }

    /// Loads `profile` of `instance` into a new session (not installed).
    pub(crate) fn build_session(
        &self,
        instance: Arc<Instance>,
        profile: &str,
    ) -> AppResult<Session> {
        let profile = instance.load_profile(Some(profile))?;
        let plugins = PluginList::load(&instance, &profile, None);
        let mut ids = ModIds::default();
        for m in &profile.mods {
            ids.assign(&m.name);
        }
        let quick = quick_scan(&profile);
        let game_version = crate::runtime::file_version(&instance.game.path.join("SkyrimSE.exe"));
        Ok(Session {
            id: self.session_counter.fetch_add(1, Ordering::Relaxed),
            categories: Categories::load(&instance.dir),
            instance,
            profile,
            plugins,
            ids,
            quick,
            game_version,
            generation: 1,
            index: None,
            index_generation: 0,
            origin_stats: HashMap::new(),
            sizes_done: false,
        })
    }

    // ---------------------------------------------------------- background work

    /// Makes sure the worker builds the conflict index (and mod sizes) for the newest
    /// state. Never call while holding the session lock.
    pub fn request_rebuild(self: &Arc<Self>) {
        let mut running = lock(&self.worker_running);
        if *running {
            return;
        }
        *running = true;
        drop(running);
        let core = self.clone();
        std::thread::Builder::new()
            .name("dxmod-index".into())
            .spawn(move || core.worker_loop())
            .expect("spawn index worker");
    }

    /// Blocks until the worker is idle (tests and `getModConflicts`).
    pub fn wait_background(&self, timeout: Duration) -> bool {
        let start = std::time::Instant::now();
        while *lock(&self.worker_running) {
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    fn worker_loop(self: Arc<Self>) {
        enum Job {
            Index {
                session: u64,
                generation: u64,
                origins: Vec<doryx_core::Origin>,
                opts: doryx_core::walk::WalkOptions,
            },
            Sizes {
                session: u64,
                folders: Vec<PathBuf>,
            },
        }
        loop {
            // Lock order: worker flag, then session.
            let job = {
                let mut running = lock(&self.worker_running);
                let guard = lock(&self.session);
                match guard.as_ref() {
                    Some(s) if s.index.is_none() || s.index_generation != s.generation => {
                        Job::Index {
                            session: s.id,
                            generation: s.generation,
                            origins: profile_origins(&s.instance, &s.profile),
                            opts: walk_options(&s.instance),
                        }
                    }
                    Some(s) if !s.sizes_done => Job::Sizes {
                        session: s.id,
                        folders: s
                            .profile
                            .mods
                            .iter()
                            .filter_map(|m| m.path.clone())
                            .collect(),
                    },
                    _ => {
                        *running = false;
                        return;
                    }
                }
            };
            match job {
                Job::Index {
                    session,
                    generation,
                    origins,
                    opts,
                } => {
                    let task = self.events.task("conflicts", "Построение карты конфликтов");
                    task.progress(None, Some(format!("{} источников файлов", origins.len())));
                    let index = ConflictIndex::build(origins, &opts);
                    drop(task);
                    if self.install_index(session, generation, Arc::new(index)) {
                        self.preflight_index_ready();
                    }
                }
                Job::Sizes { session, folders } => {
                    self.compute_sizes(&folders);
                    let mut guard = lock(&self.session);
                    if let Some(s) = guard.as_mut()
                        && s.id == session
                    {
                        s.sizes_done = true;
                        drop(guard);
                        self.events.mods_changed();
                    }
                }
            }
        }
    }

    /// Makes `index` (built for `generation` of session `session`) the session's conflict
    /// index unless the session moved on or already has an index for that generation.
    /// Announces `mods-changed` (the conflict counters changed). Returns whether it was
    /// installed. Never call while holding the session lock.
    pub(crate) fn install_index(
        &self,
        session: u64,
        generation: u64,
        index: Arc<ConflictIndex>,
    ) -> bool {
        let mut guard = lock(&self.session);
        let Some(s) = guard.as_mut() else {
            return false;
        };
        if s.id != session
            || s.generation != generation
            || (s.index.is_some() && s.index_generation == generation)
        {
            return false;
        }
        s.origin_stats = index
            .origins()
            .iter()
            .zip(index.all_stats())
            .filter(|(o, _)| o.kind == doryx_core::OriginKind::Mod)
            .map(|(o, st)| (fold_case(&o.name).into_owned(), *st))
            .collect();
        s.index = Some(index);
        s.index_generation = generation;
        drop(guard);
        self.events.mods_changed();
        self.vdata_index_installed();
        // «Русификатор-радар»: rerun on the new index once it was asked for.
        self.ru_radar_index_installed();
        true
    }

    fn compute_sizes(&self, folders: &[PathBuf]) {
        let todo: Vec<&PathBuf> = {
            let cache = lock(&self.size_cache);
            folders.iter().filter(|p| !cache.contains_key(*p)).collect()
        };
        if todo.is_empty() {
            return;
        }
        let task = self.events.task("sizes", "Подсчёт размеров модов");
        let done = AtomicUsize::new(0);
        let total = todo.len();
        let sizes: Vec<(PathBuf, u64)> = todo
            .par_iter()
            .map(|p| {
                let size = dir_size(p);
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                task.progress(
                    Some(n as f64 / total as f64),
                    Some(format!("{n} из {total}")),
                );
                ((*p).clone(), size)
            })
            .collect();
        lock(&self.size_cache).extend(sizes);
    }
}

fn no_instance() -> AppError {
    AppError::new("Сборка MO2 не открыта. Откройте папку сборки (там, где ModOrganizer.ini).")
}

/// `InstanceSummary` of a session; `build` is the owner's build name of its instance.
pub fn summary(s: &Session, build: Option<&BuildName>) -> AppResult<InstanceSummary> {
    let inst = &s.instance;
    let variant = if !inst.game.exe_exists {
        "unknown"
    } else {
        match inst.game.variant {
            GameVariant::Steam => "steam",
            GameVariant::Gog => "gog",
            GameVariant::Epic => "epic",
        }
    };
    Ok(InstanceSummary {
        path: inst.dir.display().to_string(),
        game_name: inst
            .game
            .name
            .clone()
            .unwrap_or_else(|| "Skyrim Special Edition".into()),
        game_path: inst.game.path.display().to_string(),
        game_version: s.game_version.clone(),
        variant,
        portable: inst.portable,
        profiles: inst.profile_names()?,
        active_profile: s.profile.name.clone(),
        mo2_running: inst.mo2_running().unwrap_or(false),
        build_title: build.map(|b| b.title.clone()),
        build_subtitle: build.and_then(|b| b.subtitle.clone()),
        test_profiles: TEST_PROFILES
            .iter()
            .filter(|p| inst.profile_dir(p).is_dir())
            .map(|p| (*p).to_string())
            .collect(),
    })
}

/// Counts root plugins and detects a `Root` folder of every mod, in parallel.
fn quick_scan(profile: &LoadedProfile) -> HashMap<String, QuickInfo> {
    profile
        .mods
        .par_iter()
        .filter_map(|m| {
            let path = m.path.as_ref()?;
            let mut info = QuickInfo::default();
            if let Ok(rd) = std::fs::read_dir(path) {
                for e in rd.flatten() {
                    let name = e.file_name();
                    let name = name.to_string_lossy();
                    let Ok(ft) = e.file_type() else { continue };
                    if ft.is_dir() {
                        if name.eq_ignore_ascii_case("root") {
                            info.has_root = true;
                        }
                    } else {
                        let lower = name.to_ascii_lowercase();
                        if lower.ends_with(".esp")
                            || lower.ends_with(".esm")
                            || lower.ends_with(".esl")
                        {
                            info.plugins += 1;
                        }
                    }
                }
            }
            Some((fold_case(&m.name).into_owned(), info))
        })
        .collect()
}

/// Total size of the files below `dir` (symlinked folders are not followed).
pub fn dir_size(dir: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file()
                && let Ok(m) = e.metadata()
            {
                total += m.len();
            }
        }
    }
    total
}
