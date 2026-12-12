//! «Автоперегенерация» (design note `docs\notes\auto-regen-design.md`, FEATURES §4 item 12):
//! DXMod knows when the output of Pandora, BodySlide, Synthesis, TexGen, DynDOLOD or xLODGen is
//! stale because its real inputs changed, and rebuilds it on the owner's click.
//!
//! - [`snapshot`]: the inputs the preflight walk found (built by the scan stage
//!   `preflight\scan\regen_stage.rs`, no second walk);
//! - [`eval`]: verdicts per profile against DXMod's records (exact), the tool's own logs and
//!   selection files (likely) or install times; LOD tools «может быть» at most;
//! - [`store`]: `<instance>\dxmod\regen\` (records, history, the run journal, backups, settings);
//! - [`flow`]: records at every DXMod run of a generator, the rebuild flows (Pandora without a
//!   window, BodySlide's command line, the window tools), undo, the power-cut recovery;
//! - [`model`]: the contract types.
//!
//! Commands: `get_regen_status`, `plan_rebuild`, `rebuild_output`, `cancel_rebuild`,
//! `undo_rebuild`, `set_regen_output_mod`, `get_regen_settings`, `set_regen_settings`; event
//! [`EV_REGEN`] with `RegenReport`.

pub mod eval;
pub mod flow;
pub mod model;
pub mod snapshot;
pub mod store;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use doryx_core::text::fold_case;

use crate::error::{AppError, AppResult};
use crate::preflight::{Check, category, ids, item};
use crate::recovery::instance_data_dir;
use crate::state::{Core, lock};
use model::*;
use snapshot::RegenSnapshot;

/// The `regen` event (`RegenReport`; must match `app/src/api/tauri.ts`).
pub const EV_REGEN: &str = "regen";
/// At most one toast per tool in this time.
const TOAST_EVERY: Duration = Duration::from_secs(10 * 60);
/// `autoPandora`: the list must stay unchanged this long before an automatic rebuild.
const AUTO_QUIET: Duration = Duration::from_secs(10);

/// The statuses of the last evaluation.
#[derive(Debug, Clone)]
pub(crate) struct Evaluated {
    pub session: u64,
    pub generation: u64,
    pub items: Vec<RegenStatus>,
    pub duration_ms: u64,
}

/// The running and the queued rebuild.
#[derive(Debug, Default)]
pub(crate) struct RunState {
    pub running: Option<RegenRun>,
    pub queued: Option<RegenRun>,
    /// Set by `cancelRebuild` for the queued one.
    pub queue_cancelled: bool,
    /// The running one is an undo (`undoRebuild`), which cannot be interrupted.
    pub undoing: bool,
}

/// State of «Автоперегенерация» in the core.
#[derive(Default)]
pub(crate) struct RegenRuntime {
    snapshot: Mutex<Option<Arc<RegenSnapshot>>>,
    evaluated: Mutex<Option<Evaluated>>,
    caches: Mutex<eval::Caches>,
    pub(crate) run: Mutex<RunState>,
    pub(crate) turn: Condvar,
    /// Russian, while an interrupted rebuild could not be finished or rolled back yet.
    pub(crate) recovery: Mutex<Option<String>>,
    notice: Mutex<Option<RegenNotice>>,
    toasts: Mutex<HashMap<RegenTool, Instant>>,
    verdicts: Mutex<HashMap<(String, RegenTool), RegenVerdict>>,
    /// An automatic Pandora rebuild is waiting for the list to settle.
    auto_waiting: Mutex<bool>,
}

impl Core {
    /// The scan stage's result for the current list (called by the preflight scan).
    pub(crate) fn regen_store_snapshot(&self, snap: RegenSnapshot) {
        *lock(&self.regen.snapshot) = Some(Arc::new(snap));
    }

    /// The last snapshot of the open session (any generation).
    pub(crate) fn regen_snapshot(&self) -> Option<Arc<RegenSnapshot>> {
        let sid = self.with_session(|s| Ok(s.id)).ok()?;
        lock(&self.regen.snapshot).clone().filter(|s| s.session == sid)
    }

    /// A snapshot of the CURRENT list: the last one when it is for it, else after the
    /// background scan (or a scan on this thread).
    pub(crate) fn regen_fresh_snapshot(self: &Arc<Self>) -> AppResult<Arc<RegenSnapshot>> {
        let current = || self.with_session(|s| Ok((s.id, s.generation)));
        let fresh = |k: (u64, u64)| lock(&self.regen.snapshot).clone().filter(|s| (s.session, s.generation) == k);
        if let Some(s) = fresh(current()?) {
            return Ok(s);
        }
        if self.preflight_auto() {
            self.wait_preflight(Duration::from_secs(60));
            if let Some(s) = fresh(current()?) {
                return Ok(s);
            }
        }
        self.run_preflight_scan()?;
        lock(&self.regen.snapshot)
            .clone()
            .ok_or_else(|| AppError::new("Проверка сборки не дала результата: подробности в dxmod.log."))
    }

    /// What the evaluation needs besides the snapshot.
    fn regen_env<'a>(&'a self, snap: &'a RegenSnapshot) -> AppResult<eval::Env<'a>> {
        let detected = self.tools_detected(false)?;
        let reg = crate::tools::registry::Registry::embedded();
        let mut tools = HashMap::new();
        for t in RegenTool::ALL {
            if let Some(d) = detected.iter().find(|d| d.id == t.id()) {
                tools.insert(
                    t,
                    eval::ToolFacts {
                        name: reg.get(t.id()).map(|s| s.name.clone()).unwrap_or_default(),
                        exe: d.exe.clone(),
                        version: d.version.clone(),
                        output_mod: d.output_mod.clone(),
                        needs_prepare: d.needs_prepare,
                    },
                );
            }
        }
        let (profile, instance, mods, dxmod, others) = self.with_session(|s| {
            let mods = s
                .profile
                .mods
                .iter()
                .filter(|m| m.kind == doryx_core::ModKind::Regular && !m.is_separator)
                .map(|m| eval::ModRow { name: m.name.clone(), enabled: m.enabled, path: m.path.clone() })
                .collect();
            let others: Vec<String> = s
                .instance
                .profile_names()
                .unwrap_or_default()
                .into_iter()
                .filter(|p| *p != s.profile.name)
                .collect();
            Ok((s.profile.name.clone(), s.instance.dir.clone(), mods, instance_data_dir(&s.instance), (s.instance.clone(), others)))
        })?;
        let other_profiles = others
            .1
            .iter()
            .filter_map(|p| {
                let text = std::fs::read_to_string(others.0.profile_dir(p).join("modlist.txt")).ok()?;
                let on: HashSet<String> = text
                    .lines()
                    .filter_map(|l| l.strip_prefix('+'))
                    .map(|n| fold_case(n.trim()).into_owned())
                    .collect();
                Some((p.clone(), on))
            })
            .collect();
        let last = crate::tools::store::ToolsFile::read(&dxmod).tool("pandora").last_run;
        let pandora_last_run = last.and_then(|l| {
            chrono::DateTime::parse_from_rfc3339(&l.at).ok().map(|t| (t.timestamp_millis(), l.duration_ms))
        });
        let tool_running = lock(&self.tools.running).clone().and_then(|id| reg.get(&id).map(|s| s.name.clone()));
        // DXMod's own tool runs in «Машина времени» (read only): who built an output when its
        // `lastRun` has been replaced by a later run (one that was undone, say).
        let tool_events: Vec<(i64, String)> = std::fs::read_to_string(
            dxmod.join(crate::timeline::TIMELINE_DIR).join(crate::timeline::store::LOG),
        )
        .map(|t| {
            t.lines()
                .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                .filter(|v| v["t"] == "ev" && v["kind"] == "tool")
                .filter_map(|v| Some((v["ms"].as_i64()?, v["title"].as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
        Ok(eval::Env {
            snap,
            profile: profile.clone(),
            instance,
            mods,
            tools,
            records: store::records_of(&dxmod, &profile).into_iter().collect(),
            outputs: store::OutputsFile::load(&dxmod),
            other_profiles,
            blocked: self.regen_hard_block(),
            tool_running,
            pandora_last_run,
            tool_events,
            history: store::read_history(&dxmod),
            now_ms: chrono::Utc::now().timestamp_millis(),
            caches: &self.regen.caches,
            dxmod,
        })
    }

    /// Why no rebuild may start now (game, MO2, a recovery), in Russian.
    pub(crate) fn regen_hard_block(&self) -> Option<String> {
        if let Some(r) = lock(&self.regen.recovery).clone() {
            return Some(r);
        }
        if self.timeline.restoring() {
            return Some("Идёт откат сборки: дождитесь его окончания.".into());
        }
        let inst = self.with_session(|s| Ok(s.instance.clone())).ok()?;
        if flow::game_running(&inst) || (self.events.game().is_busy() && lock(&self.tools.running).is_none()) {
            return Some("Игра запущена: пересборка начнётся только после её закрытия.".into());
        }
        if inst.mo2_running().unwrap_or(false) {
            return Some("Открыт Mod Organizer 2: закройте его, пока DXMod пересобирает вывод.".into());
        }
        None
    }

    /// Evaluates the current snapshot (`None`: no snapshot of this session yet).
    pub(crate) fn regen_evaluate(&self) -> Option<Vec<RegenStatus>> {
        let snap = self.regen_snapshot()?;
        let t = Instant::now();
        let env = match self.regen_env(&snap) {
            Ok(e) => e,
            Err(e) => {
                self.log(&format!("regen: evaluation skipped: {e}"));
                return None;
            }
        };
        let items = eval::evaluate(&env);
        let duration_ms = t.elapsed().as_millis() as u64;
        self.regen_note_verdicts(&env, &items);
        *lock(&self.regen.evaluated) = Some(Evaluated {
            session: snap.session,
            generation: snap.generation,
            items: items.clone(),
            duration_ms,
        });
        Some(items)
    }

    /// The toast (`notice`): a verdict that goes from fresh to stale / likely, Pandora and
    /// BodySlide only, at most once per tool in [`TOAST_EVERY`].
    fn regen_note_verdicts(&self, env: &eval::Env, items: &[RegenStatus]) {
        let settings = store::load_settings(&env.dxmod);
        let mut prev = lock(&self.regen.verdicts);
        for s in items {
            let key = (env.profile.clone(), s.tool);
            let was = prev.insert(key, s.verdict);
            let turned = was == Some(RegenVerdict::Fresh) && s.verdict.is_stale_or_likely();
            if !turned || !settings.toast || !matches!(s.tool, RegenTool::Pandora | RegenTool::Bodyslide) {
                continue;
            }
            let mut t = lock(&self.regen.toasts);
            if t.get(&s.tool).is_some_and(|at| at.elapsed() < TOAST_EVERY) {
                continue;
            }
            t.insert(s.tool, Instant::now());
            let first = s.reasons.first().map(|r| r.text.clone()).unwrap_or_default();
            *lock(&self.regen.notice) = Some(RegenNotice {
                tool: s.tool,
                text: format!("{}: {}. {first}", s.name, badge_label(s.verdict, s.reason_count, s.basis)),
                at: chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
            });
        }
    }

    /// The statuses of the open session (the last evaluation, any generation).
    pub(crate) fn regen_items(&self) -> Vec<RegenStatus> {
        let sid = self.with_session(|s| Ok(s.id)).ok();
        lock(&self.regen.evaluated)
            .as_ref()
            .filter(|e| Some(e.session) == sid)
            .map(|e| e.items.clone())
            .unwrap_or_default()
    }

    /// `RegenReport` from what is known now.
    pub(crate) fn regen_report(&self) -> RegenReport {
        let current = self.with_session(|s| Ok((s.id, s.generation, s.profile.name.clone()))).ok();
        let ev = lock(&self.regen.evaluated).clone().filter(|e| current.as_ref().is_some_and(|c| c.0 == e.session));
        let fresh = ev.as_ref().is_some_and(|e| current.as_ref().is_some_and(|c| c.1 == e.generation));
        let run = lock(&self.regen.run);
        RegenReport {
            profile: current.map(|c| c.2).unwrap_or_default(),
            items: ev.as_ref().map(|e| e.items.clone()).unwrap_or_default(),
            scanning: !fresh || self.preflight_scanning(),
            running: run.running.clone(),
            queued: run.queued.clone(),
            recovery: lock(&self.regen.recovery).clone(),
            notice: lock(&self.regen.notice).clone(),
            checked_at: ev
                .as_ref()
                .and_then(|e| e.items.first().map(|s| s.checked_at.clone()))
                .unwrap_or_else(|| chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)),
            duration_ms: ev.map(|e| e.duration_ms).unwrap_or(0),
        }
    }

    /// Sends `regen`.
    pub(crate) fn emit_regen(&self) {
        let r = self.regen_report();
        self.events.emit(EV_REGEN, serde_json::to_value(&r).unwrap_or_default());
    }

    /// After a preflight scan: evaluate, announce, and maybe start the automatic Pandora rebuild.
    pub(crate) fn regen_after_scan(self: &Arc<Self>) {
        self.regen_write_pending();
        let Some(items) = self.regen_evaluate() else { return };
        self.emit_regen();
        self.emit_tools();
        self.regen_maybe_auto(&items);
    }

    /// A record a recovery left for this scan (a merge it finished): written from the units the
    /// scan sees now, for the profile it was built for.
    fn regen_write_pending(&self) {
        let Some(snap) = self.regen_snapshot() else { return };
        let Ok(dxmod) = self.with_session(|s| Ok(instance_data_dir(&s.instance))) else { return };
        let Some(p) = store::read_pending(&dxmod) else { return };
        if p.profile != snap.profile {
            return;
        }
        let path = store::record_path(&dxmod, &p.profile, p.tool, &p.output_mod);
        let mut rec = store::read_record(&path).unwrap_or_default();
        let mut sets = rec.sets.clone();
        sets.extend(p.sets.iter().map(|s| s.to_lowercase()));
        sets.sort();
        sets.dedup();
        rec = store::Record {
            version: store::RECORD_VERSION,
            tool: p.tool.id().into(),
            profile: p.profile.clone(),
            output_mod: p.output_mod.clone(),
            started_at: p.ended_at.clone(),
            ended_at: p.ended_at.clone(),
            units: eval::capture_units(&snap, p.tool, None),
            sets,
            preset: p.preset.clone(),
            preset_hash: p.preset_hash,
            ..rec
        };
        match store::write_record(&path, &rec) {
            Ok(()) => {
                let _ = std::fs::remove_file(store::pending_path(&dxmod));
                self.log(&format!("regen: pending record written: {}", path.display()));
            }
            Err(e) => self.log(&format!("regen: pending record not written: {e}")),
        }
    }

    /// The badge of a tool card (`ToolInfo.regen`).
    pub(crate) fn regen_badge(&self, id: &str) -> Option<RegenBadge> {
        let t = RegenTool::from_id(id)?;
        self.regen_items().iter().find(|s| s.tool == t).map(RegenBadge::of)
    }

    /// The generator output mods of the open profile (folded name → tool), read-only, without a
    /// scan: the outputs of the last evaluation of this session first, then the evaluation's own
    /// rules — the outputs the owner declared (`setRegenOutputMod`, never the excluded ones), the
    /// tools' output setting (MO2 custom overwrite), the mods that provide `DynDOLOD.esp` /
    /// `DynDOLOD.esm` (DynDOLOD) and `Synthesis.esp` (Synthesis), and the LOD output names.
    /// «Карта мира» names the tool that rebuilds a generator winner with it.
    pub(crate) fn regen_output_tools(&self) -> HashMap<String, RegenTool> {
        let mut out: HashMap<String, RegenTool> = HashMap::new();
        for s in self.regen_items() {
            if let Some(o) = &s.output {
                out.entry(fold_case(&o.mod_name).into_owned()).or_insert(s.tool);
            }
        }
        let Ok((dxmod, mods, providers)) = self.with_session(|s| {
            let mods: Vec<(String, bool)> = s
                .profile
                .mods
                .iter()
                .filter(|m| m.kind == doryx_core::ModKind::Regular && !m.is_separator)
                .map(|m| (m.name.clone(), m.enabled))
                .collect();
            let providers: Vec<(String, String)> = s
                .plugins
                .plugins
                .iter()
                .filter(|p| p.active && p.origin_name != "Data" && p.origin_name != "Overwrite")
                .map(|p| (p.name.to_lowercase(), p.origin_name.clone()))
                .collect();
            Ok((instance_data_dir(&s.instance), mods, providers))
        }) else {
            return out;
        };
        let outputs = store::OutputsFile::load(&dxmod);
        let mut add = |tool: RegenTool, m: &str| {
            if !outputs.is_excluded(tool, m) {
                out.entry(fold_case(m).into_owned()).or_insert(tool);
            }
        };
        for tool in RegenTool::ALL {
            for m in outputs.declared.get(tool.id()).into_iter().flatten() {
                add(tool, m);
            }
        }
        if let Ok(detected) = self.tools_detected(false) {
            for tool in RegenTool::ALL {
                if let Some(m) = detected.iter().find(|d| d.id == tool.id()).and_then(|d| d.output_mod.as_deref()) {
                    add(tool, m);
                }
            }
        }
        for (plugin, tool) in [("dyndolod.esp", RegenTool::Dyndolod), ("dyndolod.esm", RegenTool::Dyndolod), ("synthesis.esp", RegenTool::Synthesis)] {
            if let Some((_, m)) = providers.iter().find(|(p, _)| p == plugin) {
                add(tool, m);
            }
        }
        for (m, enabled) in &mods {
            let l = m.to_lowercase();
            if !enabled {
                continue;
            }
            if l.contains("dyndolod") && l.contains("output") {
                add(RegenTool::Dyndolod, m);
            } else if (l.contains("lodgen") || l.contains("terrain lod")) && !l.contains("texgen") {
                add(RegenTool::Xlodgen, m);
            }
        }
        out
    }

    /// The preflight issues `regen:<tool>` (category «generators»), replacing the old check 10.
    pub(crate) fn regen_checks(&self) -> Vec<Check> {
        self.regen_items().iter().filter_map(regen_check).collect()
    }

    // ----------------------------------------------------------------------- commands

    /// `getRegenStatus`: the last evaluation (`scanning` while a newer one is on its way). Without
    /// background scans (tests) the scan runs now.
    pub fn get_regen_status(self: &Arc<Self>) -> AppResult<RegenReport> {
        self.wait_ready();
        self.with_session(|_| Ok(()))?;
        self.regen_retry_recovery();
        let current = self.with_session(|s| Ok((s.id, s.generation)))?;
        let have = lock(&self.regen.evaluated).as_ref().map(|e| (e.session, e.generation));
        if have != Some(current) {
            let snap = lock(&self.regen.snapshot).clone();
            if snap.as_ref().is_some_and(|s| (s.session, s.generation) == current) || (!self.preflight_auto() && self.run_preflight_scan().is_ok()) {
                self.regen_evaluate();
            } else if snap.as_ref().is_some_and(|s| s.session == current.0) {
                // An older list's snapshot: show it while the new scan runs.
                self.regen_evaluate();
            }
        }
        Ok(self.regen_report())
    }

    /// `planRebuild`: the status of `tool` for the current list, with the full plan.
    pub fn plan_rebuild(self: &Arc<Self>, tool: RegenTool) -> AppResult<RegenPlan> {
        self.wait_ready();
        let status = self.regen_status_fresh(tool)?;
        flow::full_plan(self, &status)
    }

    /// The status of `tool` for the current list (a scan first when needed).
    pub(crate) fn regen_status_fresh(self: &Arc<Self>, tool: RegenTool) -> AppResult<RegenStatus> {
        self.regen_fresh_snapshot()?;
        let items = self.regen_evaluate().unwrap_or_default();
        items.into_iter().find(|s| s.tool == tool).ok_or_else(|| {
            AppError::new(format!("{}: в этом профиле нет ни входных файлов, ни вывода — пересобирать нечего.", tool.short()))
        })
    }

    /// `cancelRebuild`: the queued rebuild leaves the queue; a running unattended one is
    /// closed (and its output rolled back by its flow).
    pub fn cancel_rebuild(&self) -> AppResult<()> {
        self.wait_ready();
        let mut run = lock(&self.regen.run);
        if run.undoing {
            return Err(AppError::new("Возврат прежнего вывода нельзя прервать: дождитесь его окончания."));
        }
        if run.queued.is_some() {
            run.queue_cancelled = true;
            drop(run);
            self.regen.turn.notify_all();
            return Ok(());
        }
        match &run.running {
            Some(r) if r.unattended => {
                self.tools.cancel_run.store(true, std::sync::atomic::Ordering::SeqCst);
                self.log(&format!("regen: cancel of the running {} rebuild requested", r.tool.id()));
                Ok(())
            }
            Some(r) => Err(AppError::new(format!(
                "{} открыт в своём окне: закройте окно программы, DXMod проверит результат сам.",
                r.tool.short()
            ))),
            None => Ok(()),
        }
    }

    /// `setRegenOutputMod`: declares (or un-declares) `mod` an output of `tool`.
    pub fn set_regen_output_mod(self: &Arc<Self>, tool: RegenTool, m: &str, is_output: bool) -> AppResult<RegenStatus> {
        self.wait_ready();
        let m = m.trim();
        if m.is_empty() {
            return Err(AppError::new("Не указан мод."));
        }
        let (dxmod, exists) = self.with_session(|s| {
            Ok((instance_data_dir(&s.instance), s.profile.mods.iter().any(|x| x.name.eq_ignore_ascii_case(m) || fold_case(&x.name) == fold_case(m))))
        })?;
        if !exists {
            return Err(AppError::new(format!("Мода «{m}» нет в этом профиле.")));
        }
        let mut f = store::OutputsFile::load(&dxmod);
        f.set(tool, m, is_output);
        f.save(&dxmod)?;
        self.log(&format!("regen: {m} declared {} of {}", if is_output { "an output" } else { "not an output" }, tool.id()));
        let s = self.regen_status_fresh(tool)?;
        self.emit_regen();
        Ok(s)
    }

    pub fn get_regen_settings(&self) -> AppResult<RegenSettings> {
        self.wait_ready();
        let dxmod = self.with_session(|s| Ok(instance_data_dir(&s.instance)))?;
        Ok(store::load_settings(&dxmod))
    }

    pub fn set_regen_settings(self: &Arc<Self>, s: RegenSettings) -> AppResult<RegenSettings> {
        self.wait_ready();
        let dxmod = self.with_session(|x| Ok(instance_data_dir(&x.instance)))?;
        store::save_settings(&dxmod, &s)?;
        self.log(&format!("regen: settings {s:?}"));
        self.emit_regen();
        if s.auto_pandora {
            let items = self.regen_items();
            self.regen_maybe_auto(&items);
        }
        Ok(s)
    }

    // ------------------------------------------------------------------- autoPandora

    /// `autoPandora`: after a change settles ([`AUTO_QUIET`] without list changes), rebuild
    /// Pandora by itself when it is stale or likely stale, no new patch waits for a tick, the
    /// plan is not blocked and nothing runs. Nothing else is ever automatic.
    fn regen_maybe_auto(self: &Arc<Self>, items: &[RegenStatus]) {
        let Ok(dxmod) = self.with_session(|s| Ok(instance_data_dir(&s.instance))) else { return };
        if !store::load_settings(&dxmod).auto_pandora || !self.preflight_auto() {
            return;
        }
        let Some(p) = items.iter().find(|s| s.tool == RegenTool::Pandora) else { return };
        if !auto_wanted(p) {
            return;
        }
        {
            let mut w = lock(&self.regen.auto_waiting);
            if *w {
                return;
            }
            *w = true;
        }
        let core = self.clone();
        let spawned = std::thread::Builder::new().name("dxmod-regen-auto".into()).spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| core.regen_auto_loop()));
            if r.is_err() {
                core.log("regen: the automatic Pandora rebuild panicked");
            }
            *lock(&core.regen.auto_waiting) = false;
        });
        if spawned.is_err() {
            *lock(&self.regen.auto_waiting) = false;
        }
    }

    fn regen_auto_loop(self: &Arc<Self>) {
        let generation = || self.with_session(|s| Ok((s.id, s.generation))).ok();
        let mut seen = generation();
        let mut since = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let now = generation();
            if now.is_none() {
                return;
            }
            if now != seen {
                seen = now;
                since = Instant::now();
                continue;
            }
            if since.elapsed() >= AUTO_QUIET && !self.events.game().is_busy() {
                break;
            }
        }
        let Ok(status) = self.regen_status_fresh(RegenTool::Pandora) else { return };
        if !auto_wanted(&status) {
            return;
        }
        self.log("regen: automatic Pandora rebuild (autoPandora)");
        match self.rebuild_output(RegenTool::Pandora, true, RegenOpts::default()) {
            Ok(r) => self.log(&format!("regen: automatic Pandora rebuild: ok={} {}", r.ok, r.message)),
            Err(e) => self.log(&format!("regen: automatic Pandora rebuild refused: {e}")),
        }
    }

    /// Before a launch of the game: a pending recovery refuses it; with `autoPandora` a stale
    /// Pandora output is rebuilt first («Пересобираю поведение (Pandora)…»).
    pub(crate) fn regen_before_launch(self: &Arc<Self>, title: &str) -> AppResult<()> {
        self.regen_retry_recovery();
        if let Some(r) = lock(&self.regen.recovery).clone() {
            return Err(AppError::new(r));
        }
        let is_game = self.with_session(|s| {
            Ok(s.instance.executables.iter().any(|e| {
                doryx_core::text::eq_fold(&e.title, title) && crate::launch::guess_icon(&e.title, &e.binary) == "game"
            }))
        })?;
        let dxmod = self.with_session(|s| Ok(instance_data_dir(&s.instance)))?;
        if !is_game || !store::load_settings(&dxmod).auto_pandora {
            return Ok(());
        }
        let Ok(status) = self.regen_status_fresh(RegenTool::Pandora) else { return Ok(()) };
        if !auto_wanted(&status) {
            return Ok(());
        }
        let _task = self.events.task("regen-before-launch", "Пересобираю поведение (Pandora)…");
        self.log("regen: Pandora rebuilt before the launch (autoPandora)");
        let r = self.rebuild_output(RegenTool::Pandora, true, RegenOpts::default())?;
        if !r.ok {
            return Err(AppError::new(format!("Пересборка Pandora перед запуском не удалась, игра не запущена: {}", r.message)));
        }
        Ok(())
    }
}

/// Whether `autoPandora` may rebuild now.
fn auto_wanted(p: &RegenStatus) -> bool {
    p.verdict.is_stale_or_likely()
        && p.rebuild.new_patches.is_empty()
        && p.rebuild.blocked.is_none()
        && p.rebuild.mode == "unattended"
        && p.output.as_ref().is_some_and(|o| o.enabled)
}

/// The preflight issue of a status (`None`: nothing to say).
fn regen_check(s: &RegenStatus) -> Option<Check> {
    let id = format!("{}:{}", ids::REGEN, s.tool.id());
    let out = s.output.as_ref().map(|o| o.mod_name.clone()).unwrap_or_default();
    let warn_tool = matches!(s.tool, RegenTool::Pandora | RegenTool::Bodyslide);
    let (severity, title, detail): (&'static str, String, String) = match s.verdict {
        RegenVerdict::Fresh | RegenVerdict::Unknown => return None,
        RegenVerdict::Stale | RegenVerdict::LikelyStale => {
            // BodySlide: only «невидимые» (models missing) is a warning.
            let warning = match s.tool {
                RegenTool::Pandora => true,
                RegenTool::Bodyslide => s.reasons.iter().any(|r| r.severity == "warning"),
                _ => false,
            };
            (
                if warning { "warning" } else { "info" },
                format!("{}: {}", s.name, badge_label(s.verdict, s.reason_count, s.basis).to_lowercase()),
                format!(
                    "Вывод «{out}» не совпадает с тем, что {} читает сейчас. {}",
                    s.tool.short(),
                    if s.tool == RegenTool::Pandora {
                        "Пока Pandora не пересобрана, новые анимации не заиграют, а убранные будет искать игра."
                    } else {
                        "Пересоберите его на экране «Инструменты»."
                    }
                ),
            )
        }
        RegenVerdict::MaybeStale => (
            "info",
            format!("{}: может быть устаревшим", s.name),
            format!("Вывод «{out}» может не совпадать со сборкой. Пересобирать не обязательно."),
        ),
        RegenVerdict::NoOutput if warn_tool && s.tool == RegenTool::Pandora => (
            "warning",
            format!("{}: вывода нет", s.name),
            s.notes.first().cloned().unwrap_or_default(),
        ),
        RegenVerdict::OutputOff if s.tool == RegenTool::Pandora => (
            "warning",
            format!("{}: вывод выключен в профиле", s.name),
            s.notes.first().cloned().unwrap_or_default(),
        ),
        _ => return None,
    };
    let items = s
        .reasons
        .iter()
        .map(|r| {
            item(
                r.text.chars().take(160).collect::<String>(),
                r.mods.first().map(String::as_str),
                None,
                Some(match r.certainty {
                    Certainty::Exact => "точно (по записи DXMod)".into(),
                    Certainty::Likely => "вероятно (по журналу или времени файлов)".into(),
                    Certainty::Maybe => "может быть".into(),
                }),
            )
        })
        .collect();
    let mut c = Check::new(id, category::GENERATORS, severity, title, detail).items(items);
    c.issue.regen_tool = Some(s.tool);
    if s.reason_count > s.reasons.len() {
        c.issue.item_count = s.reason_count;
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(tool: RegenTool, verdict: RegenVerdict, severity: &'static str) -> RegenStatus {
        RegenStatus {
            tool,
            name: tool.short().into(),
            profile: "P".into(),
            verdict,
            basis: RegenBasis::Record,
            output: Some(RegenOutput {
                mod_name: "Out".into(),
                enabled: true,
                built_at: None,
                built_at_source: "dxmod",
                built_by: "dxmod",
                built_for_profile: Some("P".into()),
                shared_with_profiles: Vec::new(),
                files: 1,
                bytes: 1,
            }),
            reasons: vec![RegenReason {
                id: "x".into(),
                kind: "fnis-added",
                certainty: Certainty::Exact,
                severity,
                text: "текст".into(),
                mods: vec!["M".into()],
                plugins: Vec::new(),
                count: Some(1),
                at: None,
            }],
            reason_count: 1,
            notes: Vec::new(),
            inputs: RegenInputs::default(),
            rebuild: RegenPlan { mode: "unattended", ..RegenPlan::none(None) },
            checked_at: String::new(),
            undo: RegenUndo::no("x"),
        }
    }

    #[test]
    fn auto_pandora_and_the_preflight_issue_follow_the_verdict() {
        let mut p = status(RegenTool::Pandora, RegenVerdict::Stale, "warning");
        assert!(auto_wanted(&p));
        p.rebuild.new_patches.push(NewPatch { code: "c".into(), name: "n".into(), mod_name: "m".into() });
        assert!(!auto_wanted(&p), "a new patch waits for the owner's tick");
        p.rebuild.new_patches.clear();
        p.rebuild.blocked = Some("Игра запущена".into());
        assert!(!auto_wanted(&p));
        assert!(!auto_wanted(&status(RegenTool::Pandora, RegenVerdict::MaybeStale, "info")));
        // Issues: Pandora stale is a warning with its tool; LOD tools are information only;
        // fresh says nothing.
        let c = regen_check(&status(RegenTool::Pandora, RegenVerdict::Stale, "warning")).unwrap();
        assert_eq!((c.issue.id.as_str(), c.issue.severity, c.issue.regen_tool), ("regen:pandora", "warning", Some(RegenTool::Pandora)));
        assert_eq!(c.issue.items[0].mod_name.as_deref(), Some("M"));
        let d = regen_check(&status(RegenTool::Dyndolod, RegenVerdict::MaybeStale, "info")).unwrap();
        assert_eq!(d.issue.severity, "info");
        let s = regen_check(&status(RegenTool::Synthesis, RegenVerdict::LikelyStale, "warning")).unwrap();
        assert_eq!(s.issue.severity, "info", "only Pandora and BodySlide warn");
        assert!(regen_check(&status(RegenTool::Pandora, RegenVerdict::Fresh, "info")).is_none());
        let b = RegenBadge::of(&status(RegenTool::Bodyslide, RegenVerdict::LikelyStale, "warning"));
        assert_eq!((b.label.as_str(), b.can_rebuild), ("Вероятно устарел", true));
    }

    #[test]
    fn russian_texts_have_single_spaces() {
        let sources = [
            ("regen.rs", include_str!("regen.rs")),
            ("regen/eval.rs", include_str!("regen/eval.rs")),
            ("regen/flow.rs", include_str!("regen/flow.rs")),
            ("regen/model.rs", include_str!("regen/model.rs")),
            ("regen/store.rs", include_str!("regen/store.rs")),
        ];
        let mut bad = Vec::new();
        for (name, src) in sources {
            for (i, line) in src.lines().enumerate() {
                let t = line.trim_start();
                let russian = t.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c));
                if russian && !t.starts_with("//") && t.contains("  ") {
                    bad.push(format!("{name}:{}: {t}", i + 1));
                }
            }
        }
        assert!(bad.is_empty(), "double spaces in Russian text:\n{}", bad.join("\n"));
    }
}
