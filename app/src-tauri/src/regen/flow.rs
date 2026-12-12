//! Records and rebuild flows of «Автоперегенерация» (design note §3.2, §5):
//!
//! - **records**: every DXMod run of a generator (`runTool`, by hand or by a rebuild) captures
//!   the tool's input units before the run and, once it succeeded, writes the record with the
//!   units at the start (and what changed while it ran);
//! - **Pandora without a window**: ticked new patches appended to `ActiveMods.json`, the output
//!   copied first, `runTool(pandora, unattended)` with the guard of item 22, the counts of
//!   `Engine.log` checked against the plan, a failed run rolled back from the copy;
//! - **BodySlide by its command line** (5.8.2 `--groupbuild` with a group file mapped into the
//!   run's VFS, 6.x `--build … --quiet`) into a staging folder, judged by `Log_BS.txt` and the
//!   expected files, then merged into the output mod with a journal;
//! - **window tools** (Synthesis, TexGen, DynDOLOD, xLODGen; Pandora and BodySlide on request):
//!   the existing tool launch, «открыть с нужными настройками»;
//! - **one at a time** with a queue of one, never while the game or MO2 runs;
//! - **power cuts**: `run.json` at every phase; at the next open the run is finished or rolled
//!   back, and until then rebuilds and the launch are refused with an honest text;
//! - **undo**: the previous output comes back from the backup / `dxmod\replaced` while the
//!   output is exactly as the rebuild left it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use doryx_core::text::fold_case;
use doryx_insight::regen as rg;

use super::eval;
use super::model::*;
use super::store::{self, BackupManifest, HistoryLine, Journal, PluginRec, Record, UnitRec};
use crate::error::{AppError, AppResult};
use crate::recovery::instance_data_dir;
use crate::state::{Core, lock};
use crate::tools::ToolRunResult;
use crate::tools::run::{CliRun, RunOptions};

/// Copies of an output larger than this are not made (a window run then has no undo).
const MAX_COPY: u64 = 2 << 30;
/// The group file of a BodySlide 5.x rebuild.
pub const BS_GROUP: &str = "DXMod Rebuild";

fn stamp_now() -> String {
    chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()
}

fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

fn now_ns() -> u64 {
    eval::ns(Ok(std::time::SystemTime::now()))
}

fn io(p: &Path, e: impl std::fmt::Display) -> AppError {
    AppError::new(format!("Не удалось записать {}: {e}", p.display()))
}

/// The running `SkyrimSE.exe` of this instance's game folder (MO2 starts that same file).
pub fn game_running(inst: &doryx_core::Instance) -> bool {
    let exe = fold_case(&inst.game.path.join("SkyrimSE.exe").to_string_lossy()).into_owned();
    doryx_core::platform::find_processes("SkyrimSE.exe")
        .unwrap_or_default()
        .into_iter()
        .any(|p| p.image.as_ref().is_some_and(|i| fold_case(&i.to_string_lossy()) == exe))
}

/// What a generator's inputs were when a run started.
#[derive(Debug, Clone)]
pub(crate) struct Capture {
    pub tool: RegenTool,
    pub profile: String,
    pub output_mod: Option<String>,
    pub output_dir: PathBuf,
    pub started_ms: i64,
    pub started_ns: u64,
    pub units: BTreeMap<String, UnitRec>,
    pub plugins: Vec<PluginRec>,
    pub tool_version: Option<String>,
    pub exe: PathBuf,
    pub unattended: bool,
}

/// What a BodySlide command-line build adds to its record.
#[derive(Debug, Clone, Default)]
pub(crate) struct BsExtra {
    pub sets: Vec<String>,
    pub preset: Option<String>,
    pub preset_hash: Option<u64>,
}

/// How a flow ended.
struct Outcome {
    ok: bool,
    message: String,
    run: Option<ToolRunResult>,
}

/// The turn of one rebuild: clears the running state when dropped.
struct Turn<'a> {
    core: &'a Core,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        {
            let mut run = lock(&self.core.regen.run);
            run.running = None;
            run.undoing = false;
        }
        self.core.tools.cancel_run.store(false, Ordering::SeqCst);
        self.core.regen.turn.notify_all();
        self.core.emit_regen();
    }
}

/// BodySlide's rebuild: what, where, with which preset.
#[derive(Debug, Clone)]
pub(crate) struct BsBuild {
    pub output_mod: String,
    pub output_dir: PathBuf,
    /// (set name, output folded, GenWeights).
    pub sets: Vec<(String, String, bool)>,
    pub presets: Vec<String>,
    pub preset: Option<String>,
    pub preset_hash: Option<u64>,
    pub major: Option<u32>,
    /// Outputs written by two sets of the build without a saved choice.
    pub conflicts: Vec<String>,
    pub morphs: bool,
    /// (set, mod): models of the build that a mod above the output wins in the game.
    pub overridden: Vec<(String, String)>,
}

/// The full plan of `planRebuild` (the status's plan plus BodySlide's details).
pub(crate) fn full_plan(core: &Arc<Core>, status: &RegenStatus) -> AppResult<RegenPlan> {
    let mut plan = status.rebuild.clone();
    if status.tool != RegenTool::Bodyslide || plan.mode == "none" {
        return Ok(plan);
    }
    let b = bodyslide_build(core, status, &RegenOpts::default())?;
    plan.presets = b.presets.clone();
    plan.preset = b.preset.clone();
    plan.outfits = Some(b.sets.len());
    plan.estimate_sec = Some(((b.sets.len() as u64) / 20).max(5));
    plan.estimate_text = format!("≈ {} с", plan.estimate_sec.unwrap_or(5));
    let unattended_ok = b.major.is_some() && b.preset.is_some() && !b.sets.is_empty() && (b.major >= Some(6) || b.conflicts.is_empty());
    if unattended_ok {
        plan.mode = "unattended";
    }
    if b.sets.is_empty() {
        plan.warnings.push("Пересобирать без окна нечего: изменённых или новых несобранных комплектов нет.".into());
    }
    if !b.overridden.is_empty() {
        let mut mods: Vec<String> = b.overridden.iter().map(|(_, m)| m.clone()).collect();
        mods.sort();
        mods.dedup();
        plan.warnings.push(format!(
            "{} перекрывает мод выше «{}» ({}): после пересборки в игре останется его версия. Чтобы победила новая, поднимите «{}» выше.",
            crate::ru::count(b.overridden.len(), ["модель", "модели", "моделей"]),
            b.output_mod,
            mods.iter().take(3).map(|m| format!("«{m}»")).collect::<Vec<_>>().join(", "),
            b.output_mod
        ));
    }
    if b.preset.is_none() {
        plan.warnings.push(format!(
            "С каким пресетом собран «{}», DXMod не знает: выберите пресет (последний выбранный в окне BodySlide — первый в списке).",
            b.output_mod
        ));
    }
    match b.major {
        Some(5) => {
            plan.warnings.push(
                "BodySlide 5.8.2 может показать окно (например, со списком наборов с ошибками): если оно появится — закройте его, DXMod дождётся."
                    .into(),
            );
            if !b.conflicts.is_empty() {
                plan.warnings.push(format!(
                    "Без окна собрать нельзя: {} пишут два набора, а сохранённого выбора в BuildSelection.xml нет ({}). BodySlide 5.8.2 спросил бы в окне.",
                    crate::ru::count(b.conflicts.len(), ["модель", "модели", "моделей"]),
                    b.conflicts.iter().take(3).map(|c| format!("«{c}»")).collect::<Vec<_>>().join(", ")
                ));
            }
        }
        Some(_) => {}
        None => plan.warnings.push("Версия BodySlide неизвестна: DXMod откроет его окно.".into()),
    }
    Ok(plan)
}

/// What a BodySlide rebuild of the main output (or `opts.outputMod`) builds.
pub(crate) fn bodyslide_build(core: &Arc<Core>, status: &RegenStatus, opts: &RegenOpts) -> AppResult<BsBuild> {
    let snap = core.regen_fresh_snapshot()?;
    let env = core.regen_env_for(&snap)?;
    let outputs = eval::bodyslide_outputs(&env);
    let name = opts
        .output_mod
        .clone()
        .or_else(|| status.output.as_ref().map(|o| o.mod_name.clone()))
        .ok_or_else(|| AppError::new("В этом профиле нет включённого вывода BodySlide."))?;
    let (out_name, out_origin) = outputs
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(&name))
        .cloned()
        .ok_or_else(|| AppError::new(format!("«{name}» — не включённый вывод BodySlide в этом профиле.")))?;
    let dir = snap.origin(out_origin).path.clone();
    let record = env.records.get(&(RegenTool::Bodyslide, out_name.to_lowercase())).map(|(_, r)| r.clone());
    // The sets to build: the recorded ones that changed or lost their model, and the new
    // projects whose models are missing (the reasons of the status).
    let mut want: Vec<&super::snapshot::SetSnap> = Vec::new();
    if let Some(r) = &record {
        for s in &snap.bodyslide.sets {
            if r.sets.contains(&s.unit.key)
                && r.units.get(&s.unit.id).is_none_or(|u| u.hash != s.unit.hash || s.winner != Some(out_origin))
            {
                want.push(s);
            }
        }
    }
    let new_mods: HashSet<&str> = status
        .reasons
        .iter()
        .filter(|r| r.kind == "set-new-unbuilt")
        .flat_map(|r| r.mods.iter().map(String::as_str))
        .collect();
    for s in &snap.bodyslide.sets {
        if new_mods.contains(snap.origin_label(s.origin).as_str())
            && eval::set_state(&env, &outputs, s) == eval::SetState::Missing
            && !want.iter().any(|w| w.unit.id == s.unit.id)
        {
            want.push(s);
        }
    }
    let sets: Vec<(String, String, bool)> = want
        .iter()
        .filter_map(|s| Some((s.unit.label.clone(), s.output.clone()?, s.gen_weights)))
        .collect();
    // A model another mod wins above the output stays that mod's in the game, rebuilt or not.
    let overridden: Vec<(String, String)> = want
        .iter()
        .filter_map(|s| {
            let w = s.winner?;
            (w != out_origin && w > out_origin).then(|| (s.unit.label.clone(), snap.origin_label(w)))
        })
        .collect();
    // Presets: the recorded one, the output's own recipe, the last one picked in the window.
    let bs_dir = env
        .tools
        .get(&RegenTool::Bodyslide)
        .and_then(|t| t.exe.as_ref())
        .and_then(|e| e.parent().map(Path::to_path_buf));
    let xml = bs_dir.as_ref().and_then(|d| std::fs::read_to_string(d.join("BodySlide.xml")).ok()).unwrap_or_default();
    let selected = crate::tools::detect::xml_tag(&xml, "SelectedPreset").filter(|s| !s.is_empty());
    let morphs = crate::tools::detect::xml_tag(&xml, "BuildMorphs").is_none_or(|v| v.eq_ignore_ascii_case("true"));
    let mut presets: Vec<String> = Vec::new();
    let recorded = record.as_ref().and_then(|r| r.preset.clone());
    let recipe = snap
        .bodyslide
        .presets
        .iter()
        .find(|(u, _, _)| u.providers.first().is_some_and(|p| p.eq_ignore_ascii_case(&out_name)))
        .map(|(u, _, _)| u.label.clone());
    for p in [opts.preset.clone(), recorded.clone(), recipe.clone(), selected.clone()].into_iter().flatten() {
        if !presets.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
            presets.push(p);
        }
    }
    for (u, _, _) in &snap.bodyslide.presets {
        if !presets.iter().any(|x| x.eq_ignore_ascii_case(&u.label)) {
            presets.push(u.label.clone());
        }
    }
    let preset = opts.preset.clone().or(recorded).or(recipe);
    if let Some(p) = &opts.preset
        && !snap.bodyslide.presets.iter().any(|(u, _, _)| u.label.eq_ignore_ascii_case(p))
    {
        return Err(AppError::new(format!("Пресета «{p}» нет в SliderPresets BodySlide.")));
    }
    let preset_hash = preset
        .as_ref()
        .and_then(|p| snap.bodyslide.presets.iter().find(|(u, _, _)| u.label.eq_ignore_ascii_case(p)).map(|(u, _, _)| u.hash));
    // Outputs written by two sets of the build, without a saved choice.
    let selection = bs_dir
        .as_ref()
        .and_then(|d| std::fs::read_to_string(d.join("BuildSelection.xml")).ok())
        .map(|t| rg::parse_build_selection(&t))
        .unwrap_or_default();
    let mut writers: HashMap<&str, usize> = HashMap::new();
    for s in &snap.bodyslide.sets {
        if let Some(o) = s.output.as_deref()
            && sets.iter().any(|(_, x, _)| x == o)
        {
            *writers.entry(o).or_default() += 1;
        }
    }
    let mut conflicts: Vec<String> = writers
        .into_iter()
        .filter(|(o, n)| *n > 1 && !selection.outputs.contains_key(*o))
        .map(|(o, _)| o.to_string())
        .collect();
    conflicts.sort();
    let major = env
        .tools
        .get(&RegenTool::Bodyslide)
        .and_then(|t| t.version.as_deref())
        .and_then(|v| v.trim_start_matches(['v', 'V']).split('.').next()?.parse().ok());
    Ok(BsBuild { output_mod: out_name, output_dir: dir, sets, presets, preset, preset_hash, major, conflicts, morphs, overridden })
}

impl Core {
    /// [`Core::regen_env`] for the flows.
    pub(crate) fn regen_env_for<'a>(&'a self, snap: &'a super::snapshot::RegenSnapshot) -> AppResult<eval::Env<'a>> {
        self.regen_env(snap)
    }

    /// Files of a mod changed outside a launch (a merge, a rollback, an undo): the list's
    /// conflict index and the scans must see them.
    pub(crate) fn regen_files_changed(self: &Arc<Self>, dir: &Path) {
        let _ = self.with_session_mut(|s| {
            s.generation += 1;
            s.sizes_done = false;
            Ok(())
        });
        lock(&self.size_cache).remove(dir);
        self.request_rebuild();
        self.preflight_list_changed();
    }

    // --------------------------------------------------------------------- records

    /// Before a generator runs: its inputs now (a scan first when the last one is for another
    /// list). `None` when they cannot be read (the run goes on; it gets no record).
    pub(crate) fn regen_capture(
        self: &Arc<Self>,
        tool: RegenTool,
        output_mod: Option<&str>,
        output_dir: &Path,
        exe: &Path,
        version: Option<String>,
        unattended: bool,
    ) -> Option<Capture> {
        let snap = match self.regen_fresh_snapshot() {
            Ok(s) => s,
            Err(e) => {
                self.log(&format!("regen: inputs of {} not captured: {e}", tool.id()));
                return None;
            }
        };
        let profile = self.with_session(|s| Ok(s.profile.name.clone())).ok()?;
        Some(Capture {
            tool,
            profile,
            output_mod: output_mod.map(str::to_string),
            output_dir: output_dir.to_path_buf(),
            started_ms: chrono::Utc::now().timestamp_millis(),
            started_ns: now_ns(),
            units: eval::capture_units(&snap, tool, Some(exe)),
            plugins: eval::capture_plugins(&snap, tool),
            tool_version: version,
            exe: exe.to_path_buf(),
            unattended,
        })
    }

    /// After a run: when it built something by the tool's own evidence, the record (§3.2).
    /// Returns the record file, or why there is none (Russian, for logs and messages).
    pub(crate) fn regen_record_run(
        self: &Arc<Self>,
        cap: &Capture,
        run: &ToolRunResult,
        bs: Option<BsExtra>,
    ) -> Result<PathBuf, String> {
        let Some(out) = cap.output_mod.clone() else {
            return Err("вывод шёл в overwrite: записи нет".into());
        };
        let dxmod = self.with_session(|s| Ok(instance_data_dir(&s.instance))).map_err(|e| e.to_string())?;
        let since = cap.started_ns.saturating_sub(2_000_000_000);
        let fresh = |p: &Path| std::fs::metadata(p).ok().map(|m| eval::ns(m.modified())).filter(|t| *t >= since);
        let mut rec = Record {
            version: store::RECORD_VERSION,
            tool: cap.tool.id().into(),
            tool_version: cap.tool_version.clone(),
            exe: Some(cap.exe.display().to_string()),
            exe_size: std::fs::metadata(&cap.exe).ok().map(|m| m.len()),
            profile: cap.profile.clone(),
            output_mod: out.clone(),
            started_at: eval::iso(cap.started_ns),
            ended_at: now_iso(),
            started_ms: cap.started_ms,
            ended_ms: chrono::Utc::now().timestamp_millis(),
            duration_ms: run.duration_ms,
            new_files: run.new_files,
            changed_files: run.changed_files,
            unattended: cap.unattended,
            units: cap.units.clone(),
            ..Record::default()
        };
        let path = store::record_path(&dxmod, &cap.profile, cap.tool, &out);
        match cap.tool {
            RegenTool::Pandora => {
                let log_p = cap.output_dir.join("Engine.log");
                let t = fresh(&log_p).ok_or("Pandora не записала новый Engine.log")?;
                let text = std::fs::read_to_string(&log_p).map_err(|e| e.to_string())?;
                let active_p = cap.output_dir.join(r"Pandora_Engine\ActiveMods.json");
                let sel = std::fs::read_to_string(&active_p).ok().and_then(|t| rg::parse_active_mods(&t));
                crate::tools::pandora::engine_log_verdict(&text, sel.as_ref().map(|s| s.iter().filter(|e| e.active).count()))?;
                if !crate::tools::pandora::previous_output_written(&cap.output_dir, std::time::UNIX_EPOCH + std::time::Duration::from_nanos(since)) {
                    return Err("Pandora не записала новый список собранных файлов".into());
                }
                let log = rg::parse_engine_log(&text);
                rec.log_mtime = Some(t);
                rec.log_fnis = Some(log.fnis.len());
                rec.log_patches = Some(log.patches.len());
                rec.selection = sel.map(|v| v.into_iter().map(|e| (e.code, e.active, e.priority)).collect());
            }
            RegenTool::Bodyslide => {
                let old = store::read_record(&path);
                let mut sets: Vec<String> = old.as_ref().map(|r| r.sets.clone()).unwrap_or_default();
                match bs {
                    Some(x) => {
                        sets.extend(x.sets.iter().map(|s| s.to_lowercase()));
                        rec.preset = x.preset;
                        rec.preset_hash = x.preset_hash;
                    }
                    None => {
                        // A window run: the sessions of Log_BS.txt since the start, into this output.
                        let dir = cap.exe.parent().map(Path::to_path_buf).unwrap_or_default();
                        let log_p = dir.join("Log_BS.txt");
                        fresh(&log_p).ok_or("BodySlide не записал журнал Log_BS.txt за этот запуск")?;
                        let text = std::fs::read_to_string(&log_p).map_err(|e| e.to_string())?;
                        let start = cap.started_ns.saturating_sub(5_000_000_000);
                        let mine: Vec<rg::BsSession> = rg::parse_log_bs(&text)
                            .into_iter()
                            .filter(|s| s.success && s.build_at.or(s.started).and_then(|t| eval::local_ns(&t)).is_some_and(|t| t + 1_000_000_000 >= start))
                            .filter(|s| {
                                s.custom_path.as_deref().is_none_or(|c| crate::tools::args::same_path(Path::new(c.trim_end_matches('\\')), &cap.output_dir))
                            })
                            .collect();
                        if mine.is_empty() {
                            return Err("в журнале BodySlide нет успешной сборки в этот вывод за этот запуск".into());
                        }
                        sets.extend(mine.iter().flat_map(|s| s.sets.iter().map(|x| x.to_lowercase())));
                        let xml = std::fs::read_to_string(dir.join("BodySlide.xml")).unwrap_or_default();
                        rec.preset = crate::tools::detect::xml_tag(&xml, "SelectedPreset").filter(|s| !s.is_empty());
                        rec.preset_hash = rec.preset.as_ref().and_then(|p| {
                            cap.units.iter().find(|(id, u)| id.starts_with("preset:") && u.label.eq_ignore_ascii_case(p)).map(|(_, u)| u.hash)
                        });
                        rec.log_mtime = fresh(&log_p);
                    }
                }
                sets.sort();
                sets.dedup();
                rec.sets = sets;
            }
            RegenTool::Synthesis => {
                fresh(&cap.output_dir.join("Synthesis.esp")).ok_or("Synthesis.esp не перезаписан за этот запуск")?;
                rec.plugins = cap.plugins.clone();
            }
            t => {
                if run.new_files + run.changed_files == 0 {
                    return Err(format!("{} не записал новых файлов", t.short()));
                }
                rec.plugins = cap.plugins.clone();
                // The tool's own log of this run names the plugins it loaded.
                if let Some(dir) = cap.exe.parent() {
                    for n in ["SSELODGen_log.txt", "xLODGen_log.txt", "DynDOLOD_SSE_log.txt", "TexGen_SSE_log.txt"] {
                        let p = dir.join(n);
                        if let Some(m) = fresh(&p)
                            && let Ok(text) = std::fs::read_to_string(&p)
                        {
                            let l = rg::parse_lod_log(&text);
                            if !l.plugins.is_empty() {
                                let by: HashMap<String, &PluginRec> = cap.plugins.iter().map(|p| (p.name.to_lowercase(), p)).collect();
                                rec.plugins = l
                                    .plugins
                                    .iter()
                                    .map(|n| {
                                        by.get(&n.to_lowercase()).map(|p| (*p).clone()).unwrap_or(PluginRec {
                                            name: n.clone(),
                                            size: 0,
                                            mtime: 0,
                                            provider: String::new(),
                                            wrld: false,
                                            land: 0,
                                            refr: 0,
                                        })
                                    })
                                    .collect();
                                rec.log_mtime = Some(m);
                            }
                        }
                    }
                }
            }
        }
        // What changed while the tool ran (the units at the end against the start).
        match self.regen_fresh_snapshot() {
            Ok(end) => {
                let after = eval::capture_units(&end, cap.tool, Some(&cap.exe));
                rec.changed_during = eval::changed_between(&cap.units, &after);
            }
            Err(e) => self.log(&format!("regen: inputs after the run not read: {e}")),
        }
        store::write_record(&path, &rec).map_err(|e| e.to_string())?;
        self.log(&format!(
            "regen: record {} ({} units, {} plugins, changed during: {:?})",
            path.display(),
            rec.units.len(),
            rec.plugins.len(),
            rec.changed_during
        ));
        if self.regen_evaluate().is_some() {
            self.emit_regen();
        }
        Ok(path)
    }

    // ----------------------------------------------------------------------- flows

    fn regen_phase(&self, phase: RunPhase, detail: Option<String>) {
        if let Some(r) = lock(&self.regen.run).running.as_mut() {
            r.phase = phase;
            r.detail = detail;
        }
        self.emit_regen();
    }

    /// One rebuild at a time: waits in the queue (one place) while another rebuild or tool
    /// runs; refused while the game runs.
    fn regen_take_turn(&self, tool: RegenTool, unattended: bool) -> AppResult<Turn<'_>> {
        let me = RegenRun { tool, unattended, phase: RunPhase::Queued, started_at: None, detail: None, event_id: None };
        let busy = |r: &super::RunState| r.running.is_some() || lock(&self.tools.running).is_some() || self.events.game().is_busy();
        let mut run = lock(&self.regen.run);
        if busy(&run) {
            if let Some(q) = &run.queued {
                return Err(AppError::new(format!(
                    "В очереди уже есть пересборка {}: дождитесь её или отмените.",
                    q.tool.short()
                )));
            }
            run.queued = Some(me.clone());
            run.queue_cancelled = false;
            drop(run);
            self.emit_regen();
            run = lock(&self.regen.run);
            loop {
                if run.queue_cancelled {
                    run.queued = None;
                    run.queue_cancelled = false;
                    drop(run);
                    self.emit_regen();
                    return Err(AppError::new(format!("Пересборка {} убрана из очереди.", tool.short())));
                }
                if !busy(&run) {
                    break;
                }
                let (g, _) = self
                    .regen
                    .turn
                    .wait_timeout(run, std::time::Duration::from_millis(300))
                    .unwrap_or_else(|e| e.into_inner());
                run = g;
                drop(run);
                // The game started (or a recovery is pending) meanwhile: no rebuild now.
                if let Some(b) = self.regen_hard_block() {
                    lock(&self.regen.run).queued = None;
                    self.emit_regen();
                    return Err(AppError::new(b));
                }
                run = lock(&self.regen.run);
            }
            run.queued = None;
        }
        run.running = Some(RegenRun { phase: RunPhase::Preparing, started_at: Some(now_iso()), ..me });
        drop(run);
        self.emit_regen();
        Ok(Turn { core: self })
    }

    /// The turn without a queue (undo): refused while a rebuild runs or waits, or a tool runs.
    fn regen_try_turn(&self, tool: RegenTool) -> AppResult<Turn<'_>> {
        let mut run = lock(&self.regen.run);
        if let Some(r) = run.running.as_ref().or(run.queued.as_ref()) {
            return Err(AppError::new(format!(
                "Сейчас идёт или ждёт пересборка {}: верните прежний вывод после неё.",
                r.tool.short()
            )));
        }
        if lock(&self.tools.running).is_some() || self.events.game().is_busy() {
            return Err(AppError::new("Сейчас запущена игра или инструмент. Дождитесь их завершения, затем повторите."));
        }
        run.running = Some(RegenRun {
            tool,
            unattended: false,
            phase: RunPhase::Running,
            started_at: Some(now_iso()),
            detail: Some("Возврат прежнего вывода".into()),
            event_id: None,
        });
        run.undoing = true;
        drop(run);
        self.emit_regen();
        Ok(Turn { core: self })
    }

    /// `rebuildOutput`: the owner's click is the consent for this run.
    pub fn rebuild_output(self: &Arc<Self>, tool: RegenTool, unattended: bool, opts: RegenOpts) -> AppResult<RegenResult> {
        self.wait_ready();
        self.regen_retry_recovery();
        if let Some(b) = self.regen_hard_block() {
            return Err(AppError::new(b));
        }
        if unattended && !matches!(tool, RegenTool::Pandora | RegenTool::Bodyslide) {
            return Err(AppError::new(format!(
                "{} нельзя запустить без окна: откроется его окно с нужными настройками, а DXMod проверит результат, когда оно закроется.",
                tool.short()
            )));
        }
        let turn = self.regen_take_turn(tool, unattended)?;
        if let Some(b) = self.regen_hard_block() {
            return Err(AppError::new(b));
        }
        let status = self.regen_status_fresh(tool)?;
        if let Some(b) = status.rebuild.blocked.clone() {
            return Err(AppError::new(b));
        }
        let mut op = self.timeline_op(crate::api::TimelineEventKind::Tool);
        op.always();
        op.set_title(format!("Пересборка: {}", status.name));
        let reasons = status.reason_count;
        op.set_regen(Some(TimelineRegen { tool, result: "failed".into(), reasons }));
        let started = std::time::Instant::now();
        let outcome = match (tool, unattended) {
            (RegenTool::Pandora, true) => self.regen_pandora(&status, &opts),
            (RegenTool::Bodyslide, true) => self.regen_bodyslide(&status, &opts),
            _ => self.regen_window(tool, &status),
        };
        let outcome = match outcome {
            Ok(o) => o,
            Err(e) => {
                // Refused before anything ran: no event (the op was not touched).
                drop(op);
                drop(turn);
                return Err(e);
            }
        };
        let fixed: Vec<String> = status.reasons.iter().take(5).map(|r| r.text.clone()).collect();
        let detail = format!(
            "{}{}",
            outcome.message,
            if fixed.is_empty() { String::new() } else { format!("\nПричины пересборки: {}", fixed.join(" ")) }
        );
        op.set_detail(Some(detail));
        op.set_regen(Some(TimelineRegen { tool, result: if outcome.ok { "ok" } else { "failed" }.into(), reasons }));
        let event = op.finish();
        let event_id = event.map(|e| e.id);
        // The record of this rebuild names its event.
        if outcome.ok
            && let (Some(id), Some(out)) = (&event_id, status.output.as_ref())
            && let Ok((dxmod, profile)) = self.with_session(|s| Ok((instance_data_dir(&s.instance), s.profile.name.clone())))
        {
            let p = store::record_path(&dxmod, &profile, tool, &out.mod_name);
            if let Some(mut r) = store::read_record(&p) {
                r.event_id = Some(id.clone());
                let _ = store::write_record(&p, &r);
            }
        }
        if let Ok(dxmod) = self.with_session(|s| Ok(instance_data_dir(&s.instance))) {
            store::append_history(
                &dxmod,
                &HistoryLine {
                    at: now_iso(),
                    tool: tool.id().into(),
                    profile: status.profile.clone(),
                    output: status.output.as_ref().map(|o| o.mod_name.clone()),
                    result: if outcome.ok { "ok" } else { "failed" }.into(),
                    duration_ms: outcome.run.as_ref().map_or(started.elapsed().as_millis() as u64, |r| r.duration_ms),
                    unattended,
                    message: outcome.message.chars().take(400).collect(),
                },
            );
        }
        drop(turn);
        let after = self.regen_status_fresh(tool).unwrap_or(status);
        self.emit_regen();
        self.emit_tools();
        Ok(RegenResult { ok: outcome.ok, message: outcome.message, run: outcome.run, event_id, status: after })
    }

    /// Pandora without a window (§5.2).
    fn regen_pandora(self: &Arc<Self>, status: &RegenStatus, opts: &RegenOpts) -> AppResult<Outcome> {
        let out = status
            .output
            .clone()
            .filter(|o| o.enabled)
            .ok_or_else(|| AppError::new("В этом профиле нет включённого мода вывода Pandora: выберите его на экране «Инструменты»."))?;
        let (dxmod, mods_dir, profile) =
            self.with_session(|s| Ok((instance_data_dir(&s.instance), s.instance.paths.mods.clone(), s.profile.name.clone())))?;
        let dir = mods_dir.join(&out.mod_name);
        let active = dir.join(r"Pandora_Engine\ActiveMods.json");
        let rel_active = format!(
            "{}\\{}",
            crate::tools::pandora::ENGINE_DIR,
            crate::tools::pandora::ACTIVE_MODS
        );
        let virtual_active = if active.is_file() { None } else { self.virtual_file(&rel_active, &dir)? };
        if !active.is_file() && virtual_active.is_none() {
            return Err(AppError::new(format!(
                "В «{}» нет выбора патчей Pandora (ActiveMods.json): без него Pandora включила бы ВСЕ патчи, в том числе выключенные вами. Откройте окно Pandora, отметьте патчи и соберите там.",
                out.mod_name
            )));
        }
        let ticks: Vec<String> = opts.tick_patches.clone().unwrap_or_default().iter().map(|c| c.trim().to_lowercase()).filter(|c| !c.is_empty()).collect();
        for c in &ticks {
            if !status.rebuild.new_patches.iter().any(|p| p.code == *c) {
                return Err(AppError::new(format!("Патч «{c}» не из новых: отмечать можно только новые патчи этой пересборки.")));
            }
        }
        // What the build should report: usable lists, active patches (+ Pandora Base).
        let snap = self.regen_fresh_snapshot()?;
        let sel_now: Vec<rg::ActiveEntry> = std::fs::read_to_string(virtual_active.as_deref().unwrap_or(&active))
            .ok()
            .and_then(|t| rg::parse_active_mods(&t))
            .unwrap_or_default();
        let expect_lists: Vec<(String, String)> = snap.pandora.fnis.iter().map(|u| (u.key.clone(), u.label.clone())).collect();
        let expect_patches: Vec<String> = snap
            .pandora
            .patches
            .iter()
            .filter(|u| u.key == "pandora" || sel_now.iter().any(|e| e.code == u.key && e.active) || ticks.contains(&u.key))
            .map(|u| u.label.clone())
            .collect();
        // Journal, then the copy of the output.
        let stamp = stamp_now();
        let backup = crate::tools::install::free_dir(&store::dir(&dxmod).join(store::BACKUPS).join(format!("pandora-{stamp}")));
        let mut j = Journal {
            tool: RegenTool::Pandora,
            profile: profile.clone(),
            output_mod: Some(out.mod_name.clone()),
            output_dir: dir.clone(),
            phase: RunPhase::Preparing,
            started_ms: chrono::Utc::now().timestamp_millis(),
            unattended: true,
            backup: Some(backup.clone()),
            staging: None,
            merge_backup: None,
            exe_name: Some("Pandora Behaviour Engine+.exe".into()),
            staged: Vec::new(),
            bs_sets: Vec::new(),
            bs_preset: None,
            bs_preset_hash: None,
            undo_of: None,
            undo_aside: None,
            undo_step: 0,
        };
        store::write_journal(&dxmod, &j)?;
        self.regen_phase(RunPhase::Preparing, Some(format!("Копия прежнего вывода «{}»", out.mod_name)));
        let prev_record = store::record_path(&dxmod, &profile, RegenTool::Pandora, &out.mod_name);
        let mut manifest = BackupManifest {
            tool: "pandora".into(),
            profile: profile.clone(),
            output_mod: Some(out.mod_name.clone()),
            output_dir: dir.clone(),
            at: now_iso(),
            kind: "copy".into(),
            ..BackupManifest::default()
        };
        if let Ok(data) = std::fs::read(&prev_record) {
            store::put(&backup.join("record.json.deflate"), &data)?;
            manifest.prev_record = Some("record.json.deflate".into());
        }
        let mut manifest = match store::backup_tree(&dir, &backup, manifest) {
            Ok(m) => m,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&backup);
                store::remove_journal(&dxmod);
                return Err(AppError::new(format!("Pandora не запущена: не удалось сделать копию прежнего вывода: {e}")));
            }
        };
        manifest.prev_built_at = prev_built_at(store::read_record(&prev_record).as_ref(), &manifest.files, Some("Engine.log"));
        if let Err(e) = store::write_manifest(&backup, &manifest) {
            let _ = std::fs::remove_dir_all(&backup);
            store::remove_journal(&dxmod);
            return Err(AppError::new(format!("Pandora не запущена: не удалось записать копию прежнего вывода: {e}")));
        }
        // Ticked new patches go into the selection (its copy is in the backup).
        if !ticks.is_empty() {
            if !active.is_file()
                && let Some(src) = &virtual_active
            {
                let data = std::fs::read(src).map_err(|e| io(src, e))?;
                store::put(&active, &data)?;
            }
            let text = std::fs::read_to_string(&active).map_err(|e| io(&active, e))?;
            if let Some(new) = rg::append_active_mods(&text, &ticks) {
                store::put(&active, new.as_bytes())?;
                self.log(&format!("regen: ticked in {}: {ticks:?}", active.display()));
            }
        }
        j.phase = RunPhase::Running;
        store::write_journal(&dxmod, &j)?;
        self.regen_phase(RunPhase::Running, Some("Pandora собирает поведение без окна".into()));
        let ran = self.run_tool_with("pandora", RunOptions { unattended: true, cli: None });
        match ran {
            Err(e) => {
                j.phase = RunPhase::Failed;
                let _ = store::write_journal(&dxmod, &j);
                let aside = dxmod.join(crate::install::REPLACED_DIR).join(format!("{} regen-failed {stamp}", out.mod_name));
                let back = store::restore_tree(&backup, &dir, &aside);
                if back.is_ok() {
                    // The output is this copy again: it is nobody's undo (the previous good
                    // rebuild's undo stays the one offered).
                    let _ = std::fs::remove_dir_all(&backup);
                }
                store::remove_journal(&dxmod);
                self.regen_files_changed(&dir);
                let msg = match back {
                    Ok((moved, _)) => format!(
                        "Пересборка Pandora не удалась: {e} Прежний вывод «{}» возвращён из копии{}.",
                        out.mod_name,
                        if moved > 0 { format!("; файлы неудачной сборки ({moved}) — в {}", aside.display()) } else { String::new() }
                    ),
                    Err(re) => format!(
                        "Пересборка Pandora не удалась: {e} Вернуть прежний вывод не удалось: {re} Копия прежнего вывода — {}.",
                        backup.display()
                    ),
                };
                self.log(&format!("regen: pandora failed: {msg}"));
                Ok(Outcome { ok: false, message: msg, run: None })
            }
            Ok(run) => {
                // From here the build is done: a write that fails is said, never a refusal (a
                // journal left in «verifying» keeps the new output at the next open).
                let mut trouble: Vec<String> = Vec::new();
                j.phase = RunPhase::Verifying;
                if let Err(e) = store::write_journal(&dxmod, &j) {
                    trouble.push(format!("Журнал пересборки не записан: {e}"));
                }
                self.regen_phase(RunPhase::Verifying, Some("Проверка Engine.log".into()));
                let log = std::fs::read_to_string(dir.join("Engine.log")).map(|t| rg::parse_engine_log(&t)).unwrap_or_default();
                let mut warn = Vec::new();
                let built: HashSet<&str> = log.fnis.iter().map(String::as_str).collect();
                let missing: Vec<String> = expect_lists.iter().filter(|(k, _)| !built.contains(k.as_str())).map(|(_, l)| l.clone()).collect();
                if !missing.is_empty() {
                    warn.push(format!(
                        "Pandora взяла {} из {} списков FNIS: нет {}.",
                        log.fnis.len(),
                        expect_lists.len(),
                        missing.iter().take(3).map(|m| format!("«{m}»")).collect::<Vec<_>>().join(", ")
                    ));
                }
                if log.patches.len() < expect_patches.len() {
                    let built: HashSet<String> = log.patches.iter().map(|p| p.to_lowercase()).collect();
                    let miss: Vec<&String> = expect_patches.iter().filter(|p| !built.contains(&p.to_lowercase())).collect();
                    warn.push(format!(
                        "Pandora собрала {} из {} отмеченных патчей: нет {}.",
                        log.patches.len(),
                        expect_patches.len(),
                        miss.iter().take(3).map(|m| format!("«{m}»")).collect::<Vec<_>>().join(", ")
                    ));
                }
                let mut m = manifest;
                m.set_after(store::list_tree(&dir));
                if let Err(e) = store::write_manifest(&backup, &m) {
                    trouble.push(format!("Отмена этой пересборки будет недоступна: {e}"));
                }
                for old in store::prune_backups(&dxmod, RegenTool::Pandora, &profile) {
                    self.log(&format!("regen: old backup removed: {}", old.display()));
                }
                store::remove_journal(&dxmod);
                if store::read_journal(&dxmod).is_some() {
                    trouble.push("Журнал пересборки не удалён: при следующем открытии DXMod оставит новый вывод.".into());
                }
                warn.extend(trouble);
                let mut message = run.message.clone();
                if !ticks.is_empty() {
                    message.push_str(&format!(" В сборку включены отмеченные патчи: {}.", ticks.join(", ")));
                }
                for w in &warn {
                    message.push(' ');
                    message.push_str(w);
                }
                Ok(Outcome { ok: true, message, run: Some(run) })
            }
        }
    }

    /// BodySlide by its command line into a staging folder, merged after the check (§5.3).
    fn regen_bodyslide(self: &Arc<Self>, status: &RegenStatus, opts: &RegenOpts) -> AppResult<Outcome> {
        let plan = full_plan(self, status)?;
        let b = bodyslide_build(self, status, opts)?;
        if b.sets.is_empty() {
            return Err(AppError::new("Пересобирать нечего: изменённых или новых несобранных комплектов нет."));
        }
        let Some(preset) = b.preset.clone() else {
            return Err(AppError::new("Выберите пресет: с каким пресетом собран этот вывод, DXMod не знает."));
        };
        let Some(major) = b.major else {
            return Err(AppError::new("Версия BodySlide неизвестна: соберите в окне BodySlide."));
        };
        if major < 6 && !b.conflicts.is_empty() {
            return Err(AppError::new(plan.warnings.last().cloned().unwrap_or_else(|| "Без окна собрать нельзя.".into())));
        }
        let (dxmod, profile, inst_dir) =
            self.with_session(|s| Ok((instance_data_dir(&s.instance), s.profile.name.clone(), s.instance.dir.clone())))?;
        let _ = inst_dir;
        let stamp = stamp_now();
        let staging = crate::tools::install::free_dir(&dxmod.join("tool-output").join(format!("bodyslide-{stamp}")));
        std::fs::create_dir_all(&staging).map_err(|e| io(&staging, e))?;
        let input = dxmod.join("tool-input").join(format!("bodyslide-{stamp}"));
        let names: Vec<String> = b.sets.iter().map(|s| s.0.clone()).collect();
        let target = if major >= 6 {
            rg::BsTarget::Sets(names.clone())
        } else {
            let g = input.join(r"CalienteTools\BodySlide\SliderGroups").join(format!("{BS_GROUP}.xml"));
            store::put(&g, rg::slider_group_xml(BS_GROUP, &names).as_bytes())?;
            rg::BsTarget::Group(BS_GROUP.into())
        };
        let args = rg::bodyslide_args(major, &target, &staging, &preset, b.morphs);
        let mut j = Journal {
            tool: RegenTool::Bodyslide,
            profile: profile.clone(),
            output_mod: Some(b.output_mod.clone()),
            output_dir: b.output_dir.clone(),
            phase: RunPhase::Running,
            started_ms: chrono::Utc::now().timestamp_millis(),
            unattended: true,
            backup: None,
            staging: Some(staging.clone()),
            merge_backup: None,
            exe_name: None,
            staged: Vec::new(),
            bs_sets: Vec::new(),
            bs_preset: None,
            bs_preset_hash: None,
            undo_of: None,
            undo_aside: None,
            undo_step: 0,
        };
        store::write_journal(&dxmod, &j)?;
        self.regen_phase(RunPhase::Running, Some(format!("BodySlide собирает {}", crate::ru::count(names.len(), ["комплект", "комплекта", "комплектов"]))));
        let exe = self.tools_detected(false)?.iter().find(|d| d.id == "bodyslide").and_then(|d| d.exe.clone());
        if !b.overridden.is_empty() {
            self.log(&format!("regen: bodyslide outputs won by a mod above the output: {:?}", b.overridden));
        }
        j.exe_name = exe.as_ref().and_then(|e| e.file_name()).map(|n| n.to_string_lossy().into_owned());
        store::write_journal(&dxmod, &j)?;
        let version = self.tools_detected(false)?.iter().find(|d| d.id == "bodyslide").and_then(|d| d.version.clone());
        let cap = exe.as_deref().and_then(|e| self.regen_capture(RegenTool::Bodyslide, Some(&b.output_mod), &b.output_dir, e, version, true));
        let started_ns = now_ns();
        let extra = if major >= 6 { Vec::new() } else { vec![input.clone()] };
        let ran = self.run_tool_with("bodyslide", RunOptions { unattended: true, cli: Some(CliRun { args, extra }) });
        let _ = std::fs::remove_dir_all(&input);
        let fail = |core: &Core, why: String, run: Option<ToolRunResult>| -> AppResult<Outcome> {
            let aside = crate::tools::install::free_dir(
                &dxmod.join(crate::install::REPLACED_DIR).join(format!("{} regen-failed {stamp}", b.output_mod)),
            );
            let moved = crate::tools::run::move_aside(&staging, &aside).ok().flatten();
            let _ = std::fs::remove_dir(&staging);
            store::remove_journal(&dxmod);
            let msg = format!(
                "Пересборка BodySlide не удалась: {why} Вывод «{}» не тронут.{}",
                b.output_mod,
                moved.map(|m| format!(" Что успело собраться — в {}.", m.display())).unwrap_or_default()
            );
            core.log(&format!("regen: bodyslide failed: {msg}"));
            Ok(Outcome { ok: false, message: msg, run })
        };
        let run = match ran {
            Ok(r) => r,
            Err(e) => return fail(self, e.to_string(), None),
        };
        // The success line of this run in Log_BS.txt, and every expected file in the staging.
        let log_p = exe.as_ref().and_then(|e| e.parent()).map(|d| d.join("Log_BS.txt")).unwrap_or_default();
        let sessions = std::fs::read_to_string(&log_p).map(|t| rg::parse_log_bs(&t)).unwrap_or_default();
        let fresh_log = std::fs::metadata(&log_p).ok().map(|m| eval::ns(m.modified())).is_some_and(|t| t + 2_000_000_000 >= started_ns);
        let last = sessions.last().filter(|_| fresh_log);
        match last {
            Some(s) if s.success && s.failed.is_empty() => {}
            Some(s) if !s.failed.is_empty() => {
                return fail(self, format!("BodySlide не собрал {}.", s.failed.iter().take(3).map(|f| format!("«{f}»")).collect::<Vec<_>>().join(", ")), Some(run));
            }
            _ => return fail(self, "в журнале BodySlide (Log_BS.txt) нет строки об успешной сборке.".into(), Some(run)),
        }
        let mut missing = Vec::new();
        for (name, out, gw) in &b.sets {
            let files: Vec<String> = if *gw { vec![format!("{out}_0.nif"), format!("{out}_1.nif")] } else { vec![format!("{out}.nif")] };
            for f in files {
                let p = staging.join(&f);
                let ok = std::fs::metadata(&p).ok().map(|m| eval::ns(m.modified())).is_some_and(|t| t + 2_000_000_000 >= started_ns);
                if !ok {
                    missing.push(format!("{name} ({f})"));
                }
            }
        }
        if !missing.is_empty() {
            return fail(self, format!("не собраны модели: {}.", missing.iter().take(3).cloned().collect::<Vec<_>>().join(", ")), Some(run));
        }
        // Merge with a journal: the output was not touched before this point. The journal holds
        // what a recovery needs to finish it (the files, the record's sets and preset).
        let merge_backup = crate::tools::install::free_dir(&dxmod.join(crate::install::REPLACED_DIR).join(format!("{} {stamp}", b.output_mod)));
        let staged: Vec<String> = store::list_tree(&staging).into_iter().map(|(r, _, _)| r).collect();
        j.phase = RunPhase::Merging;
        j.merge_backup = Some(merge_backup.clone());
        j.staged = staged.clone();
        j.bs_sets = names.clone();
        j.bs_preset = Some(preset.clone());
        j.bs_preset_hash = b.preset_hash;
        if let Err(e) = store::write_journal(&dxmod, &j) {
            return fail(self, format!("журнал переноса не записан ({e}), поэтому перенос не начат."), Some(run));
        }
        self.regen_phase(RunPhase::Merging, Some(format!("Перенос в «{}»", b.output_mod)));
        let merged = match crate::tools::run::merge_into(&staging, &b.output_dir, &merge_backup) {
            Ok(m) => m,
            Err(e) => {
                // Partly merged: the journal stays in «merging»; the next try finishes it, and
                // until then rebuilds and the launch wait.
                let text = format!(
                    "Перенос сборки BodySlide в «{}» не закончен: {e} DXMod доведёт его до конца при следующей попытке; до этого запуск игры и пересборки недоступны.",
                    b.output_mod
                );
                *lock(&self.regen.recovery) = Some(text.clone());
                self.regen_files_changed(&b.output_dir);
                return Ok(Outcome { ok: false, message: text, run: Some(run) });
            }
        };
        let _ = std::fs::remove_dir_all(&staging);
        self.regen_files_changed(&b.output_dir);
        let mut trouble = self.regen_bs_merged(&j, &merge_backup);
        store::remove_journal(&dxmod);
        if let Some(cap) = &cap {
            let extra = BsExtra { sets: names.clone(), preset: Some(preset.clone()), preset_hash: b.preset_hash };
            if let Err(e) = self.regen_record_run(cap, &run, Some(extra)) {
                self.log(&format!("regen: bodyslide record not written: {e}"));
                trouble.push(format!("Запись о сборке не сохранена: {e}"));
            }
        }
        let mut message = format!(
            "BodySlide собрал {} с пресетом «{preset}» и перенёс в «{}» ({}, заменено {}; прежние — в {}).",
            crate::ru::count(names.len(), ["комплект", "комплекта", "комплектов"]),
            b.output_mod,
            crate::ru::count(merged.moved, ["файл", "файла", "файлов"]),
            merged.replaced.len(),
            merge_backup.display()
        );
        for t in trouble {
            message.push(' ');
            message.push_str(&t);
        }
        Ok(Outcome { ok: true, message, run: Some(run) })
    }

    /// After a staged build was merged (by the flow or by a recovery): the undo manifest (what
    /// came in, where the replaced files are). Returns troubles to say.
    fn regen_bs_merged(&self, j: &Journal, merge_backup: &Path) -> Vec<String> {
        let mut trouble = Vec::new();
        let Ok(dxmod) = self.with_session(|s| Ok(instance_data_dir(&s.instance))) else { return trouble };
        let out = j.output_mod.clone().unwrap_or_default();
        let backup = crate::tools::install::free_dir(
            &store::dir(&dxmod).join(store::BACKUPS).join(format!("{}-{}", j.tool.id(), stamp_now())),
        );
        let prev = store::record_path(&dxmod, &j.profile, j.tool, &out);
        let prev_rec = store::read_record(&prev);
        let mut m = BackupManifest {
            tool: j.tool.id().into(),
            profile: j.profile.clone(),
            output_mod: j.output_mod.clone(),
            output_dir: j.output_dir.clone(),
            at: now_iso(),
            complete: true,
            kind: "merge".into(),
            merged: j.staged.clone(),
            aside: merge_backup.is_dir().then(|| merge_backup.to_path_buf()),
            prev_built_at: prev_rec.as_ref().map(|r| r.ended_at.clone()),
            ..BackupManifest::default()
        };
        if let Ok(data) = std::fs::read(&prev) {
            match store::put(&backup.join("record.json.deflate"), &data) {
                Ok(()) => m.prev_record = Some("record.json.deflate".into()),
                Err(e) => trouble.push(format!("Копия прежней записи не сохранена: {e}")),
            }
        }
        m.set_after(m.current());
        if let Err(e) = store::write_manifest(&backup, &m) {
            trouble.push(format!("Отмена этой пересборки будет недоступна: {e}"));
        }
        let _ = store::prune_backups(&dxmod, j.tool, &j.profile);
        trouble
    }

    /// A tool in its own window with the right settings (§5.4, §5.5).
    fn regen_window(self: &Arc<Self>, tool: RegenTool, status: &RegenStatus) -> AppResult<Outcome> {
        let (dxmod, mods_dir, profile) =
            self.with_session(|s| Ok((instance_data_dir(&s.instance), s.instance.paths.mods.clone(), s.profile.name.clone())))?;
        let out_name = status.output.as_ref().filter(|o| o.enabled).map(|o| o.mod_name.clone());
        let dir = out_name.as_ref().map(|m| mods_dir.join(m));
        let stamp = stamp_now();
        // The tool's exe: after a crash of DXMod with the window still open, the recovery waits
        // for it instead of restoring under it. Read before the copy, so nothing can fail between
        // the copy and its journal.
        let exe_name = self
            .tools_detected(false)?
            .iter()
            .find(|d| d.id == tool.id())
            .and_then(|d| d.exe.as_ref())
            .and_then(|e| e.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        // Tools that write straight into their output (not the folder tools): a copy first.
        let backup = match (&dir, tool.is_lod()) {
            (Some(d), false) if status.output.as_ref().is_some_and(|o| o.bytes <= MAX_COPY) => {
                let b = crate::tools::install::free_dir(&store::dir(&dxmod).join(store::BACKUPS).join(format!("{}-{stamp}", tool.id())));
                let mut m = BackupManifest {
                    tool: tool.id().into(),
                    profile: profile.clone(),
                    output_mod: out_name.clone(),
                    output_dir: d.clone(),
                    at: now_iso(),
                    kind: "copy".into(),
                    ..BackupManifest::default()
                };
                let prev = store::record_path(&dxmod, &profile, tool, out_name.as_deref().unwrap_or_default());
                if let Ok(data) = std::fs::read(&prev) {
                    store::put(&b.join("record.json.deflate"), &data)?;
                    m.prev_record = Some("record.json.deflate".into());
                }
                let prev_rec = store::read_record(&prev);
                store::backup_tree(d, &b, m)
                    .map(|mut m| {
                        m.prev_built_at = prev_built_at(prev_rec.as_ref(), &m.files, None);
                        let _ = store::write_manifest(&b, &m);
                        (b, m)
                    })
                    .ok()
            }
            _ => None,
        };
        let mut j = Journal {
            tool,
            profile: profile.clone(),
            output_mod: out_name.clone(),
            output_dir: dir.clone().unwrap_or_default(),
            phase: RunPhase::Running,
            started_ms: chrono::Utc::now().timestamp_millis(),
            unattended: false,
            backup: backup.as_ref().map(|b| b.0.clone()),
            staging: None,
            merge_backup: None,
            exe_name,
            staged: Vec::new(),
            bs_sets: Vec::new(),
            bs_preset: None,
            bs_preset_hash: None,
            undo_of: None,
            undo_aside: None,
            undo_step: 0,
        };
        if let Err(e) = store::write_journal(&dxmod, &j) {
            if let Some((b, _)) = &backup {
                let _ = std::fs::remove_dir_all(b);
            }
            return Err(e);
        }
        self.regen_phase(RunPhase::Running, Some(format!("Окно {} открыто", tool.short())));
        let started = std::time::SystemTime::now();
        let ran = self.run_tool_with(tool.id(), RunOptions::default());
        if ran.is_ok() {
            // The window closed and the run is settled: a cut from here keeps its output.
            j.phase = RunPhase::Verifying;
            let _ = store::write_journal(&dxmod, &j);
        }
        let run = match ran {
            Ok(r) => r,
            Err(e) => {
                store::remove_journal(&dxmod);
                if let Some((b, _)) = &backup {
                    let _ = std::fs::remove_dir_all(b);
                }
                return Ok(Outcome { ok: false, message: e.to_string(), run: None });
            }
        };
        // A record written by this run means the tool's own evidence of a build.
        let rec = out_name.as_ref().map(|m| store::record_path(&dxmod, &profile, tool, m));
        let recorded = rec
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok())
            .is_some_and(|t| t >= started);
        if let Some(d) = &dir {
            match backup {
                Some((b, mut m)) => {
                    m.set_after(store::list_tree(d));
                    let _ = store::write_manifest(&b, &m);
                }
                None if tool.is_lod() && run.previous_output.is_some() => {
                    let b = crate::tools::install::free_dir(&store::dir(&dxmod).join(store::BACKUPS).join(format!("{}-{stamp}", tool.id())));
                    let prev_rec = store::read_record(&store::record_path(&dxmod, &profile, tool, out_name.as_deref().unwrap_or_default()));
                    let mut m = BackupManifest {
                        tool: tool.id().into(),
                        profile: profile.clone(),
                        output_mod: out_name.clone(),
                        output_dir: d.clone(),
                        at: now_iso(),
                        complete: true,
                        kind: "aside".into(),
                        aside: run.previous_output.clone(),
                        prev_built_at: prev_rec.map(|r| r.ended_at),
                        ..BackupManifest::default()
                    };
                    m.set_after(store::list_tree(d));
                    let _ = store::write_manifest(&b, &m);
                }
                None => {}
            }
            let _ = store::prune_backups(&dxmod, tool, &profile);
        }
        store::remove_journal(&dxmod);
        let message = if recorded {
            run.message.clone()
        } else {
            format!("{} Новой сборки DXMod не увидел (по журналу и файлам программы), поэтому вывод не отмечен как пересобранный.", run.message)
        };
        Ok(Outcome { ok: recorded, message, run: Some(run) })
    }

    // ------------------------------------------------------------------------- undo

    /// `undoRebuild`: the previous output comes back while the output is exactly as the last
    /// rebuild left it.
    pub fn undo_rebuild(self: &Arc<Self>, tool: RegenTool) -> AppResult<RegenResult> {
        self.wait_ready();
        if let Some(b) = self.regen_hard_block() {
            return Err(AppError::new(b));
        }
        self.ensure_not_busy()?;
        // Never alongside a rebuild: refused while one runs or waits.
        let _turn = self.regen_try_turn(tool)?;
        let (dxmod, profile) = self.with_session(|s| Ok((instance_data_dir(&s.instance), s.profile.name.clone())))?;
        let output = self
            .regen_items()
            .into_iter()
            .find(|s| s.tool == tool)
            .and_then(|s| s.output.map(|o| o.mod_name));
        let output = output.or_else(|| {
            store::backups_of(&dxmod, tool)
                .into_iter()
                .find(|(_, m)| m.complete && !m.undone && m.profile == profile)
                .and_then(|(_, m)| m.output_mod)
        });
        let (found, state) = store::undo_state(&dxmod, &profile, tool, output.as_deref(), None);
        let Some((dir, m)) = found else {
            return Err(AppError::new(format!(
                "{} Вернуть прежний вывод {} нечего.",
                state.reason.unwrap_or_default(),
                tool.short()
            )));
        };
        let mut op = self.timeline_op(crate::api::TimelineEventKind::Tool);
        op.always();
        op.set_title(format!("Возвращён прежний вывод: {}", tool.short()));
        let stamp = stamp_now();
        let aside = crate::tools::install::free_dir(
            &dxmod.join(crate::install::REPLACED_DIR).join(format!("{} undo {stamp}", m.output_mod.clone().unwrap_or_default())),
        );
        // The profile backup marks the operation (and is the timeline's own copy).
        self.with_session(|s| self.backup_profile_strict(s, crate::backup::reason::TOOL_OUTPUT).map(|_| ()))?;
        // The journal before any write: a power cut in the middle is finished at the next open.
        let mut j = Journal {
            tool,
            profile: profile.clone(),
            output_mod: m.output_mod.clone(),
            output_dir: m.output_dir.clone(),
            phase: RunPhase::Running,
            started_ms: chrono::Utc::now().timestamp_millis(),
            unattended: false,
            backup: None,
            staging: None,
            merge_backup: None,
            exe_name: None,
            staged: Vec::new(),
            bs_sets: Vec::new(),
            bs_preset: None,
            bs_preset_hash: None,
            undo_of: Some(dir.clone()),
            undo_aside: Some(aside.clone()),
            undo_step: 1,
        };
        store::write_journal(&dxmod, &j)?;
        self.regen_apply_undo(&dxmod, &mut j, &dir, &m)?;
        store::remove_journal(&dxmod);
        let message = format!(
            "Вернул прежний вывод «{}». Вывод пересборки — в {}.",
            m.output_mod.clone().unwrap_or_default(),
            aside.display()
        );
        op.set_detail(Some(message.clone()));
        let event_id = op.finish().map(|e| e.id);
        store::append_history(
            &dxmod,
            &HistoryLine {
                at: now_iso(),
                tool: tool.id().into(),
                profile: profile.clone(),
                output: m.output_mod.clone(),
                result: "undone".into(),
                duration_ms: 0,
                unattended: false,
                message: message.clone(),
            },
        );
        self.regen_files_changed(&m.output_dir);
        let status = self.regen_status_fresh(tool)?;
        self.emit_regen();
        Ok(RegenResult { ok: true, message, run: None, event_id, status })
    }

    /// The steps of an undo from journal `j` (also its recovery; each step can be repeated):
    /// the rebuild's output out, the previous one back, the previous record back, the backup
    /// marked used.
    fn regen_apply_undo(&self, dxmod: &Path, j: &mut Journal, dir: &Path, m: &BackupManifest) -> AppResult<()> {
        let aside = j.undo_aside.clone().ok_or_else(|| AppError::new("В журнале возврата нет папки для вывода пересборки."))?;
        match m.kind.as_str() {
            "copy" => {
                store::restore_tree(dir, &m.output_dir, &aside)?;
            }
            "merge" => {
                if j.undo_step < 2 {
                    for rel in &m.merged {
                        let from = m.output_dir.join(rel);
                        let to = aside.join(rel);
                        if from.is_file() && !to.exists() {
                            if let Some(p) = to.parent() {
                                std::fs::create_dir_all(p).map_err(|e| io(p, e))?;
                            }
                            std::fs::rename(&from, &to).map_err(|e| io(&to, e))?;
                            store::prune_empty_parents(&m.output_dir, &from);
                        }
                    }
                    j.undo_step = 2;
                    store::write_journal(dxmod, j)?;
                }
                if let Some(a) = m.aside.as_ref().filter(|a| a.is_dir()) {
                    store::move_files_back(a, &m.output_dir)?;
                }
            }
            _ => {
                if j.undo_step < 2 {
                    crate::tools::run::move_aside(&m.output_dir, &aside)?;
                    j.undo_step = 2;
                    store::write_journal(dxmod, j)?;
                }
                if let Some(a) = m.aside.as_ref().filter(|a| a.is_dir()) {
                    store::move_files_back(a, &m.output_dir)?;
                }
            }
        }
        // The record of the build before comes back too (or there was none).
        let rec = store::record_path(dxmod, &j.profile, j.tool, m.output_mod.as_deref().unwrap_or_default());
        match m.prev_record.as_ref().and_then(|f| std::fs::read(dir.join(f)).ok()) {
            Some(data) => store::put(&rec, &data)?,
            None => {
                if rec.exists() {
                    std::fs::remove_file(&rec).map_err(|e| io(&rec, e))?;
                }
            }
        }
        let mut m2 = m.clone();
        m2.undone = true;
        store::write_manifest(dir, &m2)
    }

    // --------------------------------------------------------------------- recovery

    /// After a power cut or a crash: a rebuild journal that is not `done` is finished or rolled
    /// back (idempotent). Called when an instance is opened (the session is installed).
    pub(crate) fn regen_recover_instance(self: &Arc<Self>) {
        let Ok((inst, dxmod)) = self.with_session(|s| Ok((s.instance.clone(), instance_data_dir(&s.instance)))) else {
            return;
        };
        if lock(&self.regen.run).running.is_some() {
            return; // a live run of this process
        }
        let Some(j) = store::read_journal(&dxmod) else {
            *lock(&self.regen.recovery) = None;
            return;
        };
        if !inst.dir.exists() {
            return;
        }
        if j.phase == RunPhase::Done {
            store::remove_journal(&dxmod);
            *lock(&self.regen.recovery) = None;
            return;
        }
        if let Some(exe) = &j.exe_name
            && !self.procs.pids_by_name(exe).is_empty()
        {
            *lock(&self.regen.recovery) = Some(format!(
                "Пересборка {} не закончилась, а программа ещё работает: DXMod ждёт, пока она закроется, и тогда вернёт прежний вывод. До этого запуск игры и пересборки недоступны.",
                j.tool.short()
            ));
            return;
        }
        let stamp = stamp_now();
        let out = j.output_mod.clone().unwrap_or_else(|| "overwrite".into());
        let aside = crate::tools::install::free_dir(&dxmod.join(crate::install::REPLACED_DIR).join(format!("{out} regen-interrupted {stamp}")));
        let is_undo = j.undo_of.is_some();
        let result: AppResult<String> = (|| {
            if let Some(u) = j.undo_of.clone() {
                let Some(m) = store::read_manifest(&u) else {
                    return Ok(format!("Возврат прежнего вывода {} прервался, а его копии уже нет.", j.tool.short()));
                };
                let mut j2 = j.clone();
                if !m.undone {
                    self.regen_apply_undo(&dxmod, &mut j2, &u, &m)?;
                }
                return Ok(format!(
                    "Возврат прежнего вывода {} прервался (возможно, отключение света) — доведён до конца, прежний вывод «{out}» на месте.",
                    j.tool.short()
                ));
            }
            if let Some(st) = &j.staging {
                if j.phase == RunPhase::Merging {
                    let back = j.merge_backup.clone().unwrap_or_else(|| aside.clone());
                    if st.is_dir() {
                        crate::tools::run::merge_into(st, &j.output_dir, &back)?;
                        let _ = std::fs::remove_dir_all(st);
                    }
                    // The undo manifest now; the record once the next scan sees the merged files.
                    for t in self.regen_bs_merged(&j, &back) {
                        self.log(&format!("regen: recovery: {t}"));
                    }
                    if !j.bs_sets.is_empty() {
                        store::write_pending(
                            &dxmod,
                            &store::PendingRecord {
                                tool: j.tool,
                                profile: j.profile.clone(),
                                output_mod: out.clone(),
                                sets: j.bs_sets.clone(),
                                preset: j.bs_preset.clone(),
                                preset_hash: j.bs_preset_hash,
                                ended_at: now_iso(),
                            },
                        )?;
                    }
                    return Ok(format!(
                        "Пересборка {} прервалась при переносе (возможно, отключение света) — перенос доведён до конца.",
                        j.tool.short()
                    ));
                }
                if st.is_dir() {
                    crate::tools::run::move_aside(st, &aside)?;
                    let _ = std::fs::remove_dir(st);
                }
                return Ok(format!(
                    "Пересборка {} прервалась (возможно, отключение света) — вывод «{out}» не тронут.",
                    j.tool.short()
                ));
            }
            if let Some(b) = &j.backup {
                if let Some(mut m) = store::read_manifest(b).filter(|m| m.complete) {
                    if j.phase == RunPhase::Verifying {
                        // The tool finished and its run was accepted (its record written): the
                        // new output stays, the copy becomes its undo.
                        m.set_after(store::list_tree(&j.output_dir));
                        store::write_manifest(b, &m)?;
                        let _ = store::prune_backups(&dxmod, j.tool, &j.profile);
                        return Ok(format!(
                            "Пересборка {} прервалась после сборки (возможно, отключение света) — сборка закончена, новый вывод «{out}» оставлен.",
                            j.tool.short()
                        ));
                    }
                    store::restore_tree(b, &j.output_dir, &aside)?;
                    // The record follows the output: the previous one comes back (or none).
                    let rec = store::record_path(&dxmod, &j.profile, j.tool, &out);
                    match m.prev_record.as_ref().and_then(|f| std::fs::read(b.join(f)).ok()) {
                        Some(data) => store::put(&rec, &data)?,
                        None => {
                            if rec.exists() {
                                std::fs::remove_file(&rec).map_err(|e| io(&rec, e))?;
                            }
                        }
                    }
                    // This copy is the output again: it is no undo of anything.
                    m.undone = true;
                    let _ = store::write_manifest(b, &m);
                    return Ok(format!(
                        "Пересборка {} прервалась (возможно, отключение света) — прежний вывод «{out}» возвращён.",
                        j.tool.short()
                    ));
                }
                // The copy was not finished: the output was not touched yet.
                let _ = std::fs::remove_dir_all(b);
                return Ok(format!("Пересборка {} прервалась до начала — вывод «{out}» не тронут.", j.tool.short()));
            }
            if j.tool.is_lod() && j.output_mod.is_some() {
                // runTool moved the previous output to dxmod\replaced\<mod> <time> before the tool
                // started: when the output is empty, that folder comes back.
                let empty = store::list_tree(&j.output_dir).is_empty();
                let prev = newest_aside(&dxmod, &out, j.started_ms);
                if let (true, Some(p)) = (empty, prev) {
                    crate::tools::run::restore_previous(&p, &j.output_dir)?;
                    return Ok(format!(
                        "Генерация {} прервалась (возможно, отключение света) — прежний вывод «{out}» возвращён.",
                        j.tool.short()
                    ));
                }
            }
            Ok(format!("Пересборка {} прервалась (возможно, отключение света).", j.tool.short()))
        })();
        match result {
            Ok(text) => {
                store::remove_journal(&dxmod);
                *lock(&self.regen.recovery) = None;
                self.log(&format!("regen: recovered an interrupted {} rebuild: {text}", j.tool.id()));
                store::append_history(
                    &dxmod,
                    &HistoryLine {
                        at: now_iso(),
                        tool: j.tool.id().into(),
                        profile: j.profile.clone(),
                        output: j.output_mod.clone(),
                        result: if is_undo { "undone" } else { "interrupted" }.into(),
                        duration_ms: 0,
                        unattended: j.unattended,
                        message: text.clone(),
                    },
                );
                let rec = crate::timeline::Rec {
                    title: Some(text.clone()),
                    always: true,
                    regen: (!is_undo).then(|| TimelineRegen { tool: j.tool, result: "interrupted".into(), reasons: 0 }),
                    ..crate::timeline::Rec::new(crate::api::TimelineEventKind::Tool)
                };
                self.timeline_record_now(rec);
                self.regen_files_changed(&j.output_dir);
            }
            Err(e) => {
                let text = format!(
                    "Пересборка {} прервалась, и вернуть прежний вывод пока не удалось: {e} DXMod повторит при следующем открытии сборки; до этого запуск игры и пересборки недоступны.",
                    j.tool.short()
                );
                self.log(&format!("regen: recovery failed: {e}"));
                *lock(&self.regen.recovery) = Some(text);
            }
        }
        self.emit_regen();
    }

    /// Retries a pending recovery (a tool that was still running has closed since).
    pub(crate) fn regen_retry_recovery(self: &Arc<Self>) {
        if lock(&self.regen.recovery).is_some() && lock(&self.regen.run).running.is_none() {
            self.regen_recover_instance();
        }
    }
}

/// When the output being replaced was built: its record, else its log's time, else its newest
/// file (ISO; `None` when unknown).
fn prev_built_at(rec: Option<&Record>, files: &[(String, u64, u64)], log: Option<&str>) -> Option<String> {
    if let Some(r) = rec {
        return Some(r.ended_at.clone());
    }
    let t = log
        .and_then(|l| files.iter().find(|(r, _, _)| r.eq_ignore_ascii_case(l)).map(|f| f.2))
        .or_else(|| files.iter().map(|f| f.2).max())?;
    (t > 0).then(|| eval::iso(t))
}

/// The newest `dxmod\replaced\<mod> <time>` made at or after `since_ms` (a folder tool's previous
/// output moved aside by `runTool`).
fn newest_aside(dxmod: &Path, m: &str, since_ms: i64) -> Option<PathBuf> {
    let prefix = format!("{} ", m.to_lowercase());
    let since = std::time::UNIX_EPOCH + std::time::Duration::from_millis((since_ms - 5000).max(0) as u64);
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dxmod.join(crate::install::REPLACED_DIR))
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.starts_with(&prefix) && !n.contains(" failed ") && !n.contains(" regen") && !n.contains(" undo ") && !n.contains(" output ")
        })
        .filter_map(|e| Some((e.metadata().ok()?.created().ok()?, e.path())))
        .filter(|(t, _)| *t >= since)
        .collect();
    v.sort();
    v.pop().map(|x| x.1)
}
