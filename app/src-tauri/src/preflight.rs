//! Preflight v1 («Предполётная проверка»): checks of the active profile before «Играть», with
//! Russian explanations and, where it is safe, a fix.
//!
//! * Quick checks ([`checks`]) run on every `preflightReport`: MO2 and Root state, SKSE loader,
//!   plugin masters / order / limits, executables, Crash Logger, game INI traps, disk space.
//! * Heavy scans ([`scan`]) run in the background (task `preflight-scan`) after the conflict
//!   index of the current list is ready: SKSE plugin DLLs (exports, version data, natives the
//!   scripts need, `skse64.log`), Address Library, SKSE scripts overridden by old copies,
//!   requirements of every enabled mod, SPID / KID / BOS INIs, LE / XML / empty animations, LE
//!   actor meshes, generator outputs older than their inputs, Engine Fixes, long paths. Only
//!   files that win in the VFS are read; results are cached by size + mtime in
//!   `<data>\cache\preflight`. The report keeps the last scan's issues and says `scanning`
//!   while a new one runs; the `preflight` event pushes the report when it is done.
//! * Fixes ([`fixes`]) back up the profile first (`backup::reason::PREFLIGHT`); fixes that
//!   change mod files only hide files the MO2 way (`.mohidden`) or restore them from the mod's
//!   own archive, and write a manifest of what they did into the backup folder.
//! * Mode and ignores live in `<instance>\dxmod\preflight.json` ([`store`]); an ignore keeps
//!   the issue id and a hash of its items, so a hidden issue comes back when they change.

pub(crate) mod checks;
mod fixes;
pub(crate) mod scan;
mod store;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::api::{
    PREFLIGHT_BLOCKED, PreflightFixResult, PreflightIssue, PreflightItem, PreflightMode,
    PreflightReport,
};
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};

pub use checks::{root_plan_title, skse_dll_for};
pub(crate) use fixes::FixPlan;
pub use scan::ScanStats;

/// Items listed per issue (the total is in `itemCount`).
pub const MAX_ITEMS: usize = 200;
/// Examples named in a detail text.
const EXAMPLES: usize = 5;
/// The `preflight` event (`PreflightReport`).
pub const EV_PREFLIGHT: &str = "preflight";
/// Task id of the background scan.
pub const TASK_SCAN: &str = "preflight-scan";
/// How long a launch in mode `block` waits for the scan of the current list.
const GATE_WAIT: Duration = Duration::from_secs(30);

/// Stable issue ids (used by `fixPreflight` / `ignorePreflight`). Ids with a subject end
/// with `:<subject>` (a mod or a framework).
pub mod ids {
    pub const NO_INSTANCE: &str = "no-instance";
    pub const MO2_RUNNING: &str = "mo2-running";
    pub const MO2_ROOT_BUILD: &str = "mo2-root-build";
    pub const ROOT_STALE: &str = "root-stale";
    pub const ROOT_IN_USE: &str = "root-in-use";
    pub const ROOT_PLAN: &str = "root-plan";
    pub const SKSE_MISSING: &str = "skse-missing";
    pub const SKSE_VERSION: &str = "skse-version";
    pub const MISSING_MASTERS: &str = "plugins-missing-masters";
    /// «Включены плагины без файла: N» (checked in `plugins.txt`, the file is nowhere).
    pub const PLUGINS_WITHOUT_FILE: &str = "plugins-missing-files";
    pub const MASTER_ORDER: &str = "plugins-master-order";
    pub const NON_MASTER_ORDER: &str = "plugins-nonmaster-order";
    pub const UNREADABLE: &str = "plugins-unreadable";
    pub const LOCKS: &str = "plugins-locks";
    pub const FULL_LIMIT: &str = "plugins-full-limit";
    pub const LIGHT_LIMIT: &str = "plugins-light-limit";
    pub const EXE_PRIMARY_MISSING: &str = "exe-primary-missing";
    pub const EXE_TOOLS_MISSING: &str = "exe-tools-missing";
    // v1
    pub const ADDRESS_LIBRARY: &str = "address-library-missing";
    pub const CRASH_LOGGER: &str = "crash-logger-missing";
    /// `skse-dll-missing:<mod>`: scripts with natives (or debug symbols) but no DLL.
    pub const SKSE_DLL_MISSING: &str = "skse-dll-missing";
    pub const SKSE_DLL_RUNTIME: &str = "skse-dll-runtime";
    pub const SKSE_SCRIPTS_OVERRIDDEN: &str = "skse-scripts-overridden";
    pub const REQUIREMENTS_MISSING: &str = "requirements-missing";
    /// Frameworks only scripts refer to (the mod loads, the calls fail).
    pub const REQUIREMENTS_SCRIPTS: &str = "requirements-scripts";
    /// `requirements-disabled:<provider mod>`.
    pub const REQUIREMENTS_DISABLED: &str = "requirements-disabled";
    pub const DISTR_ERRORS: &str = "distributions-errors";
    pub const DISTR_WARNINGS: &str = "distributions-warnings";
    pub const DISTR_PLUGINS: &str = "distributions-plugins";
    pub const ANIMATIONS_LE: &str = "animations-le";
    pub const ANIMATIONS_EMPTY: &str = "animations-empty";
    /// Empty skeleton / behaviour / character `.hkx` (they break the actor).
    pub const ANIMATIONS_EMPTY_CORE: &str = "animations-empty-core";
    pub const MESHES_LE: &str = "meshes-le";
    /// `generator-outdated:<pandora|bodyslide|dyndolod>` (before «Автоперегенерация»; old
    /// ignores of these ids are read as `regen:<tool>`).
    pub const GENERATOR_OUTDATED: &str = "generator-outdated";
    /// `regen:<tool>`: «Автоперегенерация» (output of a generator stale against its inputs).
    pub const REGEN: &str = "regen";
    pub const INI_ARCHIVE_INVALIDATION: &str = "ini-archive-invalidation";
    pub const INI_MAX_STDIO: &str = "ini-maxstdio";
    pub const DISK_SPACE: &str = "disk-space-low";
    pub const LONG_PATHS: &str = "paths-too-long";
    /// «Советы LOOT: N ошибок, M патчей» (Info, from the last evaluation of the current list).
    pub const LOOT_ADVICE: &str = "loot-advice";
    /// «Карта мира: N ячеек с потерянными правками» (Info, from the last scan of the current
    /// lists; never scanned for the preflight).
    pub const WORLD_MAP: &str = "world-map";
}

/// `PreflightCategory` values, in report order.
pub mod category {
    pub const GAME: &str = "game";
    pub const SKSE: &str = "skse";
    pub const PLUGINS: &str = "plugins";
    pub const REQUIREMENTS: &str = "requirements";
    pub const DISTRIBUTIONS: &str = "distributions";
    pub const ANIMATIONS: &str = "animations";
    pub const MESHES: &str = "meshes";
    pub const GENERATORS: &str = "generators";
    pub const INI: &str = "ini";
    pub const ENVIRONMENT: &str = "environment";
    /// Report order.
    pub const ORDER: [&str; 10] = [
        GAME,
        SKSE,
        PLUGINS,
        REQUIREMENTS,
        DISTRIBUTIONS,
        ANIMATIONS,
        MESHES,
        GENERATORS,
        INI,
        ENVIRONMENT,
    ];
}

/// `fixRisk` values.
pub mod risk {
    pub const SAFE: &str = "safe";
    pub const CHANGES_FILES: &str = "changes-files";
}

/// One finding: the issue as the UI sees it, the hash of all its items (for ignores) and the
/// fix it offers.
#[derive(Debug, Clone)]
pub(crate) struct Check {
    pub issue: PreflightIssue,
    pub hash: u64,
    pub fix: Option<FixPlan>,
}

impl Check {
    pub fn new(
        id: impl Into<String>,
        category: &'static str,
        severity: &'static str,
        title: impl Into<String>,
        detail: impl Into<String>,
    ) -> Check {
        let id = id.into();
        Check {
            hash: fnv1a(id.as_bytes()),
            issue: PreflightIssue {
                id,
                severity,
                title: title.into(),
                detail: detail.into(),
                fix_label: None,
                category,
                items: Vec::new(),
                item_count: 0,
                ignorable: true,
                fix_risk: None,
                regen_tool: None,
            },
            fix: None,
        }
    }

    /// Sets the items (at most [`MAX_ITEMS`] are kept; the hash covers all of them, by label
    /// and mod — notes such as line numbers may change without bringing an ignored issue back).
    pub fn items(mut self, items: Vec<PreflightItem>) -> Check {
        let mut h = Fnv::new();
        h.write(self.issue.id.as_bytes());
        let mut keys: Vec<String> = items
            .iter()
            .map(|i| {
                format!(
                    "{}\u{1}{}",
                    i.label.to_lowercase(),
                    i.mod_name.as_deref().unwrap_or("").to_lowercase()
                )
            })
            .collect();
        keys.sort();
        for k in &keys {
            h.write(k.as_bytes());
            h.write(&[0]);
        }
        self.hash = h.finish();
        self.issue.item_count = items.len();
        self.issue.items = items;
        self.issue.items.truncate(MAX_ITEMS);
        self
    }

    /// An automatic fix.
    pub fn fix(mut self, label: impl Into<String>, risk: &'static str, plan: FixPlan) -> Check {
        self.issue.fix_label = Some(label.into());
        self.issue.fix_risk = Some(risk);
        self.fix = Some(plan);
        self
    }

    /// The user cannot hide it (MO2 running, a Root deployment in use...).
    pub fn sticky(mut self) -> Check {
        self.issue.ignorable = false;
        self
    }
}

/// An item.
pub(crate) fn item(
    label: impl Into<String>,
    mod_name: Option<&str>,
    path: Option<&Path>,
    note: Option<String>,
) -> PreflightItem {
    PreflightItem {
        label: label.into(),
        mod_name: mod_name.map(str::to_owned),
        path: path.map(|p| p.display().to_string()),
        note,
    }
}

/// Up to [`EXAMPLES`] entries joined with `sep`, plus «и ещё N».
pub(crate) fn examples(v: &[String], sep: &str) -> String {
    let mut s = v
        .iter()
        .take(EXAMPLES)
        .cloned()
        .collect::<Vec<_>>()
        .join(sep);
    if v.len() > EXAMPLES {
        s.push_str(&format!("{sep}и ещё {}", v.len() - EXAMPLES));
    }
    s
}

/// FNV-1a 64 (stable across Rust versions, unlike `DefaultHasher`).
pub(crate) struct Fnv(u64);

impl Fnv {
    pub fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    pub fn write(&mut self, data: &[u8]) {
        for &b in data {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    pub fn finish(&self) -> u64 {
        self.0
    }
}

pub(crate) fn fnv1a(data: &[u8]) -> u64 {
    let mut h = Fnv::new();
    h.write(data);
    h.finish()
}

/// Heavy results of the last finished scan.
#[derive(Debug, Clone)]
pub(crate) struct Heavy {
    pub session: u64,
    pub generation: u64,
    pub checks: Vec<Check>,
}

#[derive(Debug, Default)]
struct PfState {
    /// The scan thread is alive.
    thread: bool,
    /// A scan of the current list is wanted.
    want: bool,
    /// `(session, generation)` being scanned.
    scanning: Option<(u64, u64)>,
    /// Its progress (0..1).
    progress: Option<f64>,
    heavy: Option<Heavy>,
}

/// Preflight state of the core.
pub(crate) struct PreflightRuntime {
    state: Mutex<PfState>,
    wake: Condvar,
    /// Background scans after list changes (off in unit tests, which scan on demand).
    auto: AtomicBool,
    /// The file cache of the last scan, kept in memory between scans.
    pub(crate) cache: Mutex<Option<scan::DiskCache>>,
}

impl Default for PreflightRuntime {
    fn default() -> Self {
        PreflightRuntime {
            state: Mutex::new(PfState::default()),
            wake: Condvar::new(),
            auto: AtomicBool::new(!cfg!(test)),
            cache: Mutex::new(None),
        }
    }
}

impl PreflightRuntime {
    /// Turns the background scans on or off (tests).
    #[cfg(test)]
    pub fn set_auto(&self, on: bool) {
        self.auto.store(on, Ordering::Relaxed);
    }

    fn auto(&self) -> bool {
        self.auto.load(Ordering::Relaxed)
    }
}

/// `"error" > "warning" > "info"`.
fn severity_rank(s: &str) -> u8 {
    match s {
        "error" => 0,
        "warning" => 1,
        _ => 2,
    }
}

fn category_rank(c: &str) -> usize {
    category::ORDER
        .iter()
        .position(|x| *x == c)
        .unwrap_or(category::ORDER.len())
}

impl Core {
    /// `preflight` (v0, kept for compatibility): the issues of [`Core::preflight_report`].
    pub fn preflight(self: &Arc<Self>) -> AppResult<Vec<PreflightIssue>> {
        Ok(self.preflight_report()?.issues)
    }

    /// `preflightReport`: quick checks now, heavy ones from the last background scan.
    pub fn preflight_report(self: &Arc<Self>) -> AppResult<PreflightReport> {
        let t = Instant::now();
        self.wait_ready();
        let checks = self.preflight_checks()?;
        Ok(self.assemble(checks, t))
    }

    /// Quick checks plus the heavy results of the current session.
    pub(crate) fn preflight_checks(self: &Arc<Self>) -> AppResult<Vec<Check>> {
        let Some(mut out) = self.quick_checks() else {
            return Ok(vec![
                Check::new(
                    ids::NO_INSTANCE,
                    category::ENVIRONMENT,
                    "error",
                    "Сборка не открыта",
                    "Откройте папку сборки Mod Organizer 2 (там, где ModOrganizer.ini).",
                )
                .sticky(),
            ]);
        };
        let session = self.with_session(|s| Ok(s.id)).ok();
        {
            let st = lock(&self.preflight.state);
            if let Some(h) = st.heavy.as_ref().filter(|h| Some(h.session) == session) {
                out.extend(h.checks.iter().cloned());
            }
        }
        // «Автоперегенерация»: `regen:<tool>` from the last evaluation of this session.
        out.extend(self.regen_checks());
        // «Склад без дублей»: `dedup-recovery` (blocks) and `dedup-changed`.
        out.extend(self.dedup_checks());
        // «Карта клавиш»: «Конфликты клавиш: N» from the last built map (never built here).
        out.extend(self.keymap_preflight());
        // «Советы LOOT»: the last evaluation of this list (evaluated after the heavy scan).
        out.extend(self.loot_advice_preflight());
        // «Карта мира»: the last scan of this list (the screen scans when it opens).
        out.extend(self.world_map_preflight());
        Ok(out)
    }

    /// Sorts, splits ignored issues off and fills the report fields.
    fn assemble(&self, mut checks: Vec<Check>, started: Instant) -> PreflightReport {
        checks.sort_by(|a, b| {
            severity_rank(a.issue.severity)
                .cmp(&severity_rank(b.issue.severity))
                .then(category_rank(a.issue.category).cmp(&category_rank(b.issue.category)))
                .then(a.issue.id.cmp(&b.issue.id))
        });
        let store = self.preflight_store();
        let (mut issues, mut ignored) = (Vec::new(), Vec::new());
        for c in checks {
            let hidden = c.issue.ignorable
                && store
                    .as_ref()
                    .is_some_and(|s| s.is_ignored(&c.issue.id, c.hash));
            if hidden {
                ignored.push(c.issue);
            } else {
                issues.push(c.issue);
            }
        }
        let mode = store.map(|s| s.mode).unwrap_or_default();
        let current = self.with_session(|s| Ok((s.id, s.generation))).ok();
        let (scanning, progress) = {
            let st = lock(&self.preflight.state);
            let fresh = st
                .heavy
                .as_ref()
                .is_some_and(|h| Some((h.session, h.generation)) == current);
            let pending = self.preflight.auto() && current.is_some() && (st.want || !fresh);
            (
                st.scanning.is_some() || pending,
                st.progress.filter(|_| st.scanning.is_some()),
            )
        };
        let blocking = mode == PreflightMode::Block && issues.iter().any(|i| i.severity == "error");
        PreflightReport {
            issues,
            ignored,
            checked_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            scanning,
            scan_progress: progress,
            blocking,
            duration_ms: started.elapsed().as_millis() as u64,
        }
    }

    /// Sends the `preflight` event with a fresh report.
    pub(crate) fn emit_preflight(self: &Arc<Self>) {
        match self.preflight_report() {
            Ok(r) => self
                .events
                .emit(EV_PREFLIGHT, serde_json::to_value(&r).unwrap_or_default()),
            Err(e) => self.log(&format!("preflight report failed: {e}")),
        }
    }

    /// `ignorePreflight`: hides (or shows again) an issue; it comes back by itself when its
    /// items change.
    pub fn ignore_preflight(
        self: &Arc<Self>,
        issue_id: &str,
        ignore: bool,
    ) -> AppResult<PreflightReport> {
        self.wait_ready();
        let checks = self.preflight_checks()?;
        let inst = self.with_session(|s| Ok(s.instance.clone()))?;
        let mut st = store::Store::load(&inst);
        if ignore {
            let c = checks
                .iter()
                .find(|c| c.issue.id == issue_id)
                .ok_or_else(|| AppError::new("Такой проблемы уже нет — обновите проверку."))?;
            if !c.issue.ignorable {
                return Err(AppError::new(
                    "Эту проблему нельзя скрыть: с ней игра не запустится как надо.",
                ));
            }
            st.ignore(issue_id, c.hash);
        } else {
            st.unignore(issue_id);
        }
        st.save(&inst)?;
        let report = self.assemble(checks, Instant::now());
        self.events.emit(
            EV_PREFLIGHT,
            serde_json::to_value(&report).unwrap_or_default(),
        );
        Ok(report)
    }

    /// `getPreflightMode` (per instance, default `warn`).
    pub fn get_preflight_mode(&self) -> AppResult<PreflightMode> {
        self.wait_ready();
        let inst = self.with_session(|s| Ok(s.instance.clone()))?;
        Ok(store::Store::load(&inst).mode)
    }

    /// `setPreflightMode`.
    pub fn set_preflight_mode(self: &Arc<Self>, mode: PreflightMode) -> AppResult<()> {
        self.wait_ready();
        let inst = self.with_session(|s| Ok(s.instance.clone()))?;
        let mut st = store::Store::load(&inst);
        if st.mode != mode {
            st.mode = mode;
            st.save(&inst)?;
            self.log(&format!("preflight mode: {mode:?}"));
        }
        self.emit_preflight();
        Ok(())
    }

    /// The store of the open instance (`None` without one).
    fn preflight_store(&self) -> Option<store::Store> {
        self.with_session(|s| Ok(s.instance.clone()))
            .ok()
            .map(|i| store::Store::load(&i))
    }

    /// Launch gate: mode `block` refuses a game launch while errors remain
    /// ([`PREFLIGHT_BLOCKED`]); mode `off` and `warn` never refuse. Tools (xEdit, LOOT, ...)
    /// are not refused: they are what fixes the errors. Waits up to [`GATE_WAIT`] for the scan
    /// of the current list.
    pub(crate) fn preflight_gate(self: &Arc<Self>, title: &str) -> AppResult<()> {
        let Some(st) = self.preflight_store() else {
            return Ok(());
        };
        if st.mode != PreflightMode::Block {
            return Ok(());
        }
        let is_game = self.with_session(|s| {
            Ok(s.instance.executables.iter().any(|e| {
                doryx_core::text::eq_fold(&e.title, title)
                    && crate::launch::guess_icon(&e.title, &e.binary) == "game"
            }))
        })?;
        if !is_game {
            return Ok(());
        }
        if self.preflight.auto() {
            self.wait_preflight(GATE_WAIT);
        }
        let checks = self.preflight_checks()?;
        let report = self.assemble(checks, Instant::now());
        if report.blocking {
            let errors: Vec<String> = report
                .issues
                .iter()
                .filter(|i| i.severity == "error")
                .map(|i| i.id.clone())
                .collect();
            self.log(&format!(
                "launch of {title} blocked by preflight: {errors:?}"
            ));
            return Err(AppError::new(PREFLIGHT_BLOCKED));
        }
        Ok(())
    }

    // ------------------------------------------------------------- background scan

    /// The list (mods, plugins, locks) or the session changed: scan again in the background.
    pub(crate) fn preflight_list_changed(self: &Arc<Self>) {
        lock(&self.preflight.state).want = true;
        self.preflight.wake.notify_all();
        self.preflight_spawn();
    }

    /// The conflict index of a list is ready: a waiting scan may start.
    pub(crate) fn preflight_index_ready(self: &Arc<Self>) {
        lock(&self.preflight.state).want = true;
        self.preflight.wake.notify_all();
        self.preflight_spawn();
    }

    fn preflight_spawn(self: &Arc<Self>) {
        if !self.preflight.auto() {
            return;
        }
        let mut st = lock(&self.preflight.state);
        if st.thread || !st.want {
            return;
        }
        st.thread = true;
        drop(st);
        let core = self.clone();
        let spawned = std::thread::Builder::new()
            .name("dxmod-preflight".into())
            .spawn(move || core.preflight_loop());
        if spawned.is_err() {
            lock(&self.preflight.state).thread = false;
        }
    }

    fn preflight_loop(self: Arc<Self>) {
        loop {
            // Wait for a wanted scan whose list has a fresh conflict index. The session is
            // never locked while the preflight state is (lock order: session, then state).
            loop {
                let fresh = self
                    .with_session(|s| Ok(s.index.is_some() && s.index_generation == s.generation));
                let mut st = lock(&self.preflight.state);
                if !st.want {
                    st.thread = false;
                    return;
                }
                match fresh {
                    Ok(true) => {
                        st.want = false;
                        break;
                    }
                    Ok(false) => {
                        // Woken by `preflight_index_ready`; the timeout covers a missed wake.
                        drop(
                            self.preflight
                                .wake
                                .wait_timeout(st, Duration::from_millis(250)),
                        );
                    }
                    Err(_) => {
                        st.want = false;
                        st.thread = false;
                        return;
                    }
                }
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.run_preflight_scan()
            }));
            match result {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => self.log(&format!("preflight scan failed: {e}")),
                Err(_) => {
                    let mut st = lock(&self.preflight.state);
                    st.scanning = None;
                    st.progress = None;
                    drop(st);
                    self.log("preflight scan panicked");
                }
            }
            self.emit_preflight();
        }
    }

    /// Runs the heavy scan of the current list now, on this thread, and keeps its results.
    /// Uses the conflict index of the current list (builds one when it is missing).
    pub fn run_preflight_scan(self: &Arc<Self>) -> AppResult<ScanStats> {
        let input = scan::ScanInput::snapshot(self)?;
        let key = (input.session, input.generation);
        {
            let mut st = lock(&self.preflight.state);
            st.scanning = Some(key);
            st.progress = Some(0.0);
        }
        let task = self.events.task_with_outcome(
            TASK_SCAN,
            "Предполётная проверка",
            crate::api::TaskOutcome::Failed,
        );
        let progress = |p: f64, detail: &str| {
            task.progress(Some(p), Some(detail.to_string()));
            lock(&self.preflight.state).progress = Some(p);
        };
        let result = scan::run(self, &input, &progress);
        let out = match result {
            Ok((checks, stats)) => {
                task.set_outcome(Some(crate::api::TaskOutcome::Done));
                task.set_final_detail(Some(format!(
                    "{} за {:.1} с",
                    crate::ru::count(checks.len(), ["замечание", "замечания", "замечаний"]),
                    stats.total_ms as f64 / 1000.0
                )));
                self.log(&format!("preflight scan: {stats:?}"));
                lock(&self.preflight.state).heavy = Some(Heavy {
                    session: key.0,
                    generation: key.1,
                    checks,
                });
                // «Карта клавиш»: the scripts' key flags may have changed.
                self.keymap_after_scan();
                // «Автоперегенерация»: the verdicts of the new snapshot.
                let t = Instant::now();
                self.regen_after_scan();
                self.log(&format!("regen: evaluated in {} ms", t.elapsed().as_millis()));
                // «Советы LOOT»: the advice of this list, unless it is kept already (~1 s).
                self.loot_advice_after_scan();
                Ok(stats)
            }
            Err(e) => {
                // Keep the last findings, labelled with this list, so the report does not
                // say «scanning» forever.
                if let Some(h) = lock(&self.preflight.state).heavy.as_mut()
                    && h.session == key.0
                {
                    h.generation = key.1;
                }
                Err(e)
            }
        };
        {
            let mut st = lock(&self.preflight.state);
            st.scanning = None;
            st.progress = None;
        }
        drop(task);
        out
    }

    /// Background scans run after list changes (off in unit tests).
    pub(crate) fn preflight_auto(&self) -> bool {
        self.preflight.auto()
    }

    /// A heavy scan runs now.
    pub(crate) fn preflight_scanning(&self) -> bool {
        lock(&self.preflight.state).scanning.is_some()
    }

    /// Waits until the heavy results are for the current list and no scan runs or waits (at
    /// most `timeout`). Returns whether that happened.
    pub fn wait_preflight(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        loop {
            let current = self.with_session(|s| Ok((s.id, s.generation))).ok();
            {
                let st = lock(&self.preflight.state);
                let fresh = st
                    .heavy
                    .as_ref()
                    .is_some_and(|h| Some((h.session, h.generation)) == current);
                if st.scanning.is_none() && !st.want && (fresh || !st.thread) {
                    return true;
                }
            }
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    // ----------------------------------------------------------------------- fixes

    /// `fixPreflight`.
    pub fn fix_preflight(self: &Arc<Self>, issue_id: &str) -> AppResult<PreflightFixResult> {
        self.wait_ready();
        let checks = self.preflight_checks()?;
        let check = checks
            .iter()
            .find(|c| c.issue.id == issue_id)
            .ok_or_else(|| AppError::new("Такой проблемы уже нет — обновите проверку."))?;
        let Some(plan) = check.fix.clone() else {
            return Err(AppError::new(
                "Это исправляется вручную: автоматического исправления для этой проблемы нет.",
            ));
        };
        let (message, backup) = self.apply_fixes(&[(check.issue.title.clone(), plan)])?;
        self.after_fix(&[issue_id.to_string()]);
        Ok(PreflightFixResult {
            message,
            backup: backup.map(|b| b.display().to_string()),
            report: self.preflight_report()?,
        })
    }

    /// `fixAllSafePreflight`: every shown issue with `fixRisk` `safe`, after one backup.
    pub fn fix_all_safe_preflight(self: &Arc<Self>) -> AppResult<PreflightFixResult> {
        self.wait_ready();
        let checks = self.preflight_checks()?;
        let store = self.preflight_store();
        let safe: Vec<&Check> = checks
            .iter()
            .filter(|c| c.issue.fix_risk == Some(risk::SAFE))
            .filter(|c| {
                !store
                    .as_ref()
                    .is_some_and(|s| s.is_ignored(&c.issue.id, c.hash))
            })
            .filter(|c| c.fix.is_some())
            .collect();
        if safe.is_empty() {
            return Ok(PreflightFixResult {
                message: "Безопасных исправлений нет.".into(),
                backup: None,
                report: self.preflight_report()?,
            });
        }
        let plans: Vec<(String, FixPlan)> = safe
            .iter()
            .filter_map(|c| c.fix.clone().map(|f| (c.issue.title.clone(), f)))
            .collect();
        let fixed: Vec<String> = safe.iter().map(|c| c.issue.id.clone()).collect();
        let (message, backup) = self.apply_fixes(&plans)?;
        self.after_fix(&fixed);
        Ok(PreflightFixResult {
            message,
            backup: backup.map(|b| b.display().to_string()),
            report: self.preflight_report()?,
        })
    }

    /// After a fix: the files or lists changed — the heavy results are stale. The fixed issues
    /// leave the report at once; the background scan runs again and pushes the full report.
    fn after_fix(self: &Arc<Self>, fixed: &[String]) {
        if self.preflight.auto() {
            if let Some(h) = lock(&self.preflight.state).heavy.as_mut() {
                h.checks.retain(|c| !fixed.contains(&c.issue.id));
            }
            self.preflight_list_changed();
        } else {
            // On-demand mode (tests): drop the stale heavy part; the caller scans again.
            lock(&self.preflight.state).heavy = None;
        }
        self.emit_preflight();
    }
}
