//! Verdicts (design note §3.3, texts §4): the snapshot of the walk against DXMod's records
//! ("exact"), the tool's own logs and selection files ("likely") or install times ("likely" /
//! "maybe"). Status is per profile. Reads only small files (logs, `ActiveMods.json`,
//! `BuildSelection.xml`, Synthesis' settings), cached by stamp.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use doryx_core::OriginKind;
use doryx_core::text::fold_case;
use doryx_insight::regen as rg;

use super::model::*;
use super::snapshot::{PluginSnap, RegenSnapshot, SetSnap, Unit};
use super::store::{HistoryLine, OutputsFile, PluginRec, Record, UnitRec};
use crate::preflight::scan::NEWER_MARGIN_NS;
use crate::ru;

/// Reasons kept per status (the count is in `reasonCount`).
pub const MAX_REASONS: usize = 50;
/// A tool's log newer than DXMod's record by more than this: the tool ran outside DXMod.
const LOG_SLACK_NS: u64 = 120 * 1_000_000_000;

/// What detection knows about a tool.
#[derive(Debug, Clone, Default)]
pub struct ToolFacts {
    pub name: String,
    pub exe: Option<PathBuf>,
    pub version: Option<String>,
    /// The effective output mod of this profile (MO2 custom overwrite / the tool's own setting).
    pub output_mod: Option<String>,
    pub needs_prepare: bool,
}

/// A mod of the active profile.
#[derive(Debug, Clone)]
pub struct ModRow {
    pub name: String,
    pub enabled: bool,
    pub path: Option<PathBuf>,
}

/// Parsed logs, by (path, size, mtime).
#[derive(Default)]
pub struct Caches {
    engine: HashMap<PathBuf, (u64, u64, Arc<rg::EngineLog>)>,
    bs: HashMap<PathBuf, (u64, u64, Arc<Vec<rg::BsSession>>)>,
    synth: HashMap<PathBuf, (u64, u64, Arc<rg::SynthLog>)>,
    lod: HashMap<PathBuf, (u64, u64, Arc<rg::LodLog>)>,
}

fn stamp_of(p: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), ns(m.modified())))
}

pub fn ns(t: std::io::Result<std::time::SystemTime>) -> u64 {
    t.ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

macro_rules! cached {
    ($map:expr, $path:expr, $parse:expr) => {{
        let p: &Path = $path;
        match stamp_of(p) {
            None => None,
            Some((s, t)) => match $map.get(p) {
                Some((s2, t2, v)) if *s2 == s && *t2 == t => Some(v.clone()),
                _ => {
                    let text = std::fs::read(p).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
                    text.map(|text| {
                        let v = Arc::new($parse(&text));
                        $map.insert(p.to_path_buf(), (s, t, v.clone()));
                        v
                    })
                }
            },
        }
    }};
}

/// Everything the evaluation needs besides the snapshot.
pub struct Env<'a> {
    pub snap: &'a RegenSnapshot,
    pub profile: String,
    pub instance: PathBuf,
    pub dxmod: PathBuf,
    pub mods: Vec<ModRow>,
    pub tools: HashMap<RegenTool, ToolFacts>,
    /// (tool, folded output mod) → (file, record).
    pub records: HashMap<(RegenTool, String), (PathBuf, Record)>,
    pub outputs: OutputsFile,
    /// Other profiles: (name, enabled mods folded).
    pub other_profiles: Vec<(String, HashSet<String>)>,
    /// A hard refusal for every rebuild now (game, MO2, a recovery).
    pub blocked: Option<String>,
    /// Another tool runs (a rebuild waits in the queue).
    pub tool_running: Option<String>,
    /// `dxmod\tools.json` `lastRun` of Pandora: (unix ms, duration ms).
    pub pandora_last_run: Option<(i64, u64)>,
    /// DXMod's tool events of «Машина времени»: (unix ms, title).
    pub tool_events: Vec<(i64, String)>,
    pub history: Vec<HistoryLine>,
    pub now_ms: i64,
    pub caches: &'a Mutex<Caches>,
}

impl Env<'_> {
    fn mod_row(&self, name: &str) -> Option<&ModRow> {
        self.mods.iter().find(|m| m.name.eq_ignore_ascii_case(name) || fold_case(&m.name) == fold_case(name))
    }

    fn enabled(&self, name: &str) -> bool {
        self.mod_row(name).is_some_and(|m| m.enabled)
    }

    fn record(&self, tool: RegenTool, output: &str) -> Option<&Record> {
        self.records.get(&(tool, output.to_lowercase())).map(|(_, r)| r)
    }

    fn shared_with(&self, m: &str) -> Vec<String> {
        let k = fold_case(m).into_owned();
        self.other_profiles.iter().filter(|(_, s)| s.contains(&k)).map(|(n, _)| n.clone()).collect()
    }

    fn engine_log(&self, p: &Path) -> Option<Arc<rg::EngineLog>> {
        let mut c = crate::state::lock(self.caches);
        cached!(c.engine, p, rg::parse_engine_log)
    }

    fn bs_log(&self, p: &Path) -> Option<Arc<Vec<rg::BsSession>>> {
        let mut c = crate::state::lock(self.caches);
        cached!(c.bs, p, rg::parse_log_bs)
    }

    fn synth_log(&self, p: &Path) -> Option<Arc<rg::SynthLog>> {
        let mut c = crate::state::lock(self.caches);
        cached!(c.synth, p, rg::parse_synthesis_log)
    }

    fn lod_log(&self, p: &Path) -> Option<Arc<rg::LodLog>> {
        let mut c = crate::state::lock(self.caches);
        cached!(c.lod, p, rg::parse_lod_log)
    }
}

// ----------------------------------------------------------------------------- helpers

/// `16.11 20:41` (local time) of ns since 1970.
pub fn when(ns: u64) -> String {
    let secs = (ns / 1_000_000_000) as i64;
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%d.%m %H:%M").to_string())
        .unwrap_or_else(|| "?".into())
}

/// `16.11.2026` (local date) of ns since 1970.
fn day(ns: u64) -> String {
    let secs = (ns / 1_000_000_000) as i64;
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%d.%m").to_string())
        .unwrap_or_else(|| "?".into())
}

/// ISO (local, with offset) of ns since 1970.
pub fn iso(ns: u64) -> String {
    let secs = (ns / 1_000_000_000) as i64;
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|t| t.with_timezone(&chrono::Local).to_rfc3339_opts(chrono::SecondsFormat::Secs, false))
        .unwrap_or_default()
}

/// ns since 1970 of a local time without a zone.
pub fn local_ns(t: &rg::LocalStamp) -> Option<u64> {
    use chrono::TimeZone;
    let d = chrono::NaiveDate::from_ymd_opt(t.year, t.month, t.day)?.and_hms_opt(t.hour, t.minute, t.second)?;
    let l = chrono::Local.from_local_datetime(&d).earliest()?;
    Some(l.timestamp().max(0) as u64 * 1_000_000_000)
}

fn quoted(v: &[String], max: usize) -> String {
    let mut s = v.iter().take(max).map(|x| format!("«{x}»")).collect::<Vec<_>>().join(", ");
    if v.len() > max {
        s.push_str(&format!(" и ещё {}", v.len() - max));
    }
    s
}

fn lists(n: usize) -> String {
    ru::count(n, ["список FNIS", "списка FNIS", "списков FNIS"])
}

fn anims(n: u64) -> String {
    ru::count(n as usize, ["анимация", "анимации", "анимаций"])
}

fn plugins_n(n: usize) -> String {
    ru::count(n, ["плагин", "плагина", "плагинов"])
}

#[allow(clippy::too_many_arguments)]
fn reason(
    kind: &'static str,
    id: String,
    certainty: Certainty,
    severity: &'static str,
    text: String,
    mods: Vec<String>,
    plugins: Vec<String>,
    count: Option<u64>,
    at: Option<String>,
) -> RegenReason {
    RegenReason { id, kind, certainty, severity, text, mods, plugins, count, at }
}

/// The parts of a status while it is built.
struct Draft {
    tool: RegenTool,
    name: String,
    basis: RegenBasis,
    output: Option<RegenOutput>,
    reasons: Vec<RegenReason>,
    notes: Vec<String>,
    inputs: RegenInputs,
    /// The verdict when there is no reason (`None`: decided from the reasons).
    fixed: Option<RegenVerdict>,
    /// The output's origin (for the undo check of large outputs).
    origin: Option<u32>,
    undo: RegenUndo,
}

impl Draft {
    fn new(tool: RegenTool, name: String) -> Draft {
        Draft {
            tool,
            name,
            basis: RegenBasis::None,
            output: None,
            reasons: Vec::new(),
            notes: Vec::new(),
            inputs: RegenInputs::default(),
            fixed: None,
            origin: None,
            undo: RegenUndo::no(String::new()),
        }
    }

    fn finish(mut self, env: &Env, plan: RegenPlan) -> RegenStatus {
        self.undo = undo_of(env, self.tool, self.output.as_ref().map(|o| o.mod_name.as_str()), self.origin);
        let warnings: Vec<&RegenReason> = self.reasons.iter().filter(|r| r.severity == "warning").collect();
        let verdict = match self.fixed {
            Some(v) => v,
            None if self.tool.is_lod() => {
                if self.reasons.iter().any(|r| r.kind != "built-elsewhere" && r.kind != "run-outside-dxmod") {
                    RegenVerdict::MaybeStale
                } else {
                    RegenVerdict::Fresh
                }
            }
            None if warnings.iter().any(|r| r.certainty == Certainty::Exact) => RegenVerdict::Stale,
            None if warnings.iter().any(|r| r.certainty == Certainty::Likely) => RegenVerdict::LikelyStale,
            None if !warnings.is_empty() || self.reasons.iter().any(|r| r.certainty == Certainty::Maybe) => {
                RegenVerdict::MaybeStale
            }
            None => RegenVerdict::Fresh,
        };
        self.reasons.sort_by_key(|r| (r.severity != "warning", r.certainty));
        let count = self.reasons.len();
        self.reasons.truncate(MAX_REASONS);
        if matches!(verdict, RegenVerdict::Fresh | RegenVerdict::MaybeStale | RegenVerdict::LikelyStale | RegenVerdict::Stale) {
            self.notes.push(
                "DXMod считает только то, что инструмент действительно читает. Настройки и журналы, которые игра пишет в моды, не в счёт."
                    .into(),
            );
        }
        RegenStatus {
            tool: self.tool,
            name: self.name,
            profile: env.profile.clone(),
            verdict,
            basis: self.basis,
            output: self.output,
            reasons: self.reasons,
            reason_count: count,
            notes: self.notes,
            inputs: self.inputs,
            rebuild: plan,
            checked_at: iso(env.snap.at_ms.max(0) as u64 * 1_000_000),
            undo: self.undo,
        }
    }
}

/// `RegenStatus.undo`: the same check as `undoRebuild`; outputs too large to list are compared
/// by the scan's numbers (files and bytes without `meta.ini`).
fn undo_of(env: &Env, tool: RegenTool, output: Option<&str>, origin: Option<u32>) -> RegenUndo {
    let Some(out) = output else {
        return RegenUndo::no("Вывода нет: возвращать нечего.");
    };
    let summary = origin.map(|o| {
        let so = env.snap.origin(o);
        let meta = std::fs::metadata(so.path.join("meta.ini")).ok();
        (so.files.saturating_sub(usize::from(meta.is_some())), so.bytes.saturating_sub(meta.map_or(0, |m| m.len())))
    });
    super::store::undo_state(&env.dxmod, &env.profile, tool, Some(out), summary).1
}

fn output_info(env: &Env, m: &str, origin: Option<u32>) -> RegenOutput {
    let (files, bytes) = origin.map(|o| (env.snap.origin(o).files, env.snap.origin(o).bytes)).unwrap_or_default();
    RegenOutput {
        mod_name: m.to_string(),
        enabled: env.enabled(m),
        built_at: None,
        built_at_source: "unknown",
        built_by: "unknown",
        built_for_profile: None,
        shared_with_profiles: env.shared_with(m),
        files,
        bytes,
    }
}

/// Every status of the profile: one per tool that has inputs or an output.
pub fn evaluate(env: &Env) -> Vec<RegenStatus> {
    let mut out = Vec::new();
    out.extend(pandora(env));
    out.extend(bodyslide(env));
    out.extend(synthesis(env));
    out.extend(lod(env, RegenTool::Texgen));
    out.extend(lod(env, RegenTool::Dyndolod));
    out.extend(lod(env, RegenTool::Xlodgen));
    out
}

fn tool_name(env: &Env, t: RegenTool) -> String {
    env.tools.get(&t).map(|f| f.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| t.short().to_string())
}

fn same_version(a: &str, b: &str) -> bool {
    let n = |s: &str| s.trim().trim_start_matches(['v', 'V']).to_lowercase();
    let (a, b) = (n(a), n(b));
    a == b || a.starts_with(&format!("{b}.")) || b.starts_with(&format!("{a}."))
}

// ------------------------------------------------------------------------------ Pandora

/// The Pandora output of this profile: (mod, origin when enabled and walked) or why there is none.
enum Out {
    On(String, u32),
    Off(String),
    None,
}

fn pandora_output(env: &Env) -> Out {
    let snap = env.snap;
    let det = env.tools.get(&RegenTool::Pandora).and_then(|t| t.output_mod.clone());
    if let Some(m) = det.as_deref()
        && let Some(o) = snap.mod_origin(m)
    {
        return Out::On(m.to_string(), o);
    }
    let excluded = |n: &str| env.outputs.is_excluded(RegenTool::Pandora, n);
    // The enabled output with the highest priority.
    if let Some(c) = snap.pandora.outputs.iter().find(|c| {
        let o = snap.origin(c.origin);
        o.kind == OriginKind::Mod && !excluded(&o.name)
    }) {
        return Out::On(snap.origin(c.origin).name.clone(), c.origin);
    }
    for m in env.mods.iter().filter(|m| m.enabled) {
        if (env.outputs.is_declared(RegenTool::Pandora, &m.name) || m.name.to_lowercase().starts_with("pandora_output"))
            && !excluded(&m.name)
            && let Some(o) = snap.mod_origin(&m.name)
        {
            return Out::On(m.name.clone(), o);
        }
    }
    // An output that exists but is off in this profile.
    if let Some(m) = det {
        return Out::Off(m);
    }
    if let Some(m) = env.mods.iter().find(|m| {
        !m.enabled
            && !excluded(&m.name)
            && (m.name.to_lowercase().starts_with("pandora_output") || env.outputs.is_declared(RegenTool::Pandora, &m.name))
    }) {
        return Out::Off(m.name.clone());
    }
    Out::None
}

fn pandora(env: &Env) -> Option<RegenStatus> {
    let snap = env.snap;
    let p = &snap.pandora;
    let tool = RegenTool::Pandora;
    let facts = env.tools.get(&tool).cloned().unwrap_or_default();
    let has_inputs = !p.patches.is_empty() || !p.fnis.is_empty();
    let mut d = Draft::new(tool, tool_name(env, tool));
    d.inputs = RegenInputs {
        units: p.patches.len() + p.fnis.len(),
        files: p.patches.iter().chain(&p.fnis).map(|u| u.files).sum(),
    };
    let (out_name, origin) = match pandora_output(env) {
        Out::On(m, o) => (m, o),
        Out::Off(m) => {
            if !has_inputs && facts.exe.is_none() {
                return None;
            }
            d.output = Some(output_info(env, &m, None));
            d.fixed = Some(RegenVerdict::OutputOff);
            d.notes.push(format!(
                "Мод вывода Pandora «{m}» выключен в профиле «{}»: DXMod его не включает сам. Без включённого вывода анимации из модов не заработают.",
                env.profile
            ));
            let plan = plan_for(env, tool, &d, None);
            return Some(d.finish(env, plan));
        }
        Out::None => {
            if !has_inputs {
                return None;
            }
            d.fixed = Some(RegenVerdict::NoOutput);
            d.notes.push(format!(
                "В профиле «{}» нет включённого вывода Pandora — анимации из модов не заработают, пока Pandora не собрана.",
                env.profile
            ));
            let plan = plan_for(env, tool, &d, None);
            return Some(d.finish(env, plan));
        }
    };
    let dir = snap.origin(origin).path.clone();
    d.origin = Some(origin);
    let mut o = output_info(env, &out_name, Some(origin));
    let engine_log_p = dir.join("Engine.log");
    let active_p = dir.join("Pandora_Engine").join("ActiveMods.json");
    let previous_p = dir.join("Pandora_Engine").join("PreviousOutput.txt");
    let log_stamp = stamp_of(&engine_log_p);
    let log = log_stamp.and_then(|_| env.engine_log(&engine_log_p));
    let selection: Option<Vec<rg::ActiveEntry>> =
        std::fs::read_to_string(&active_p).ok().and_then(|t| rg::parse_active_mods(&t));
    let built_ns = [log_stamp.map(|s| s.1), stamp_of(&active_p).map(|s| s.1), stamp_of(&previous_p).map(|s| s.1)]
        .into_iter()
        .flatten()
        .max();
    let foreign = std::fs::read_to_string(&previous_p)
        .ok()
        .is_some_and(|t| rg::previous_output_foreign(&t, &env.instance));
    let record = env.record(tool, &out_name);
    let outside = record.is_some_and(|r| log_stamp.is_some_and(|(_, t)| t > r.log_mtime.unwrap_or(0) + LOG_SLACK_NS));
    // Who built it and when.
    if let Some(r) = record.filter(|_| !outside) {
        o.built_at = Some(r.ended_at.clone());
        o.built_at_source = "dxmod";
        o.built_by = "dxmod";
        o.built_for_profile = Some(r.profile.clone());
    } else if let Some(t) = built_ns {
        o.built_at = Some(iso(t));
        o.built_at_source = if log_stamp.is_some() { "tool-log" } else { "selection-file" };
        // DXMod ran it: its last run, or one of its tool events right after the log was written
        // (a later run may have replaced `lastRun` and then been undone).
        let log_ms = log_stamp.map(|(_, l)| (l / 1_000_000) as i64);
        let by_dxmod = log_ms.is_some_and(|l| {
            env.pandora_last_run.is_some_and(|(ms, _)| (l - ms).abs() <= 120_000)
                || env.tool_events.iter().any(|(ms, title)| {
                    title.contains("Pandora") && (0..=300_000).contains(&(ms - l))
                })
        });
        o.built_by = if foreign {
            "elsewhere"
        } else if by_dxmod {
            "dxmod"
        } else {
            "other-on-this-pc"
        };
    }
    let active_codes: HashMap<String, bool> = selection
        .as_ref()
        .map(|v| v.iter().map(|e| (e.code.clone(), e.active)).collect())
        .unwrap_or_default();
    // No selection file: Pandora turns every patch on.
    let is_on = |code: &str| code == "pandora" || selection.is_none() || active_codes.get(code).copied().unwrap_or(false);
    // Notes: the owner's «off» patches, lists Pandora rejects, folders without info.
    let off: Vec<String> = p
        .patches
        .iter()
        .filter(|u| active_codes.get(&u.key) == Some(&false))
        .map(|u| u.label.clone())
        .collect();
    match off.len() {
        0 => {}
        1 => d.notes.push(format!("Патч «{}» выключен в Pandora — это ваш выбор, DXMod его не меняет.", off[0])),
        _ => d.notes.push(format!(
            "Патчи {} выключены в Pandora — это ваш выбор, DXMod их не меняет.",
            quoted(&off, 5)
        )),
    }
    if !p.rejected.is_empty() {
        let names: Vec<String> = p.rejected.iter().map(|(n, _)| n.clone()).collect();
        d.notes.push(format!(
            "{} Pandora не берёт: нет файла поведения FNIS_…_Behavior.hkx (например, {}). На устаревание это не влияет.",
            lists(names.len()),
            quoted(&names, 2)
        ));
    }
    for (code, mods) in &p.no_info {
        d.notes.push(format!(
            "Папка патча «{code}» ({}) без info.ini — Pandora не считает её патчем. На устаревание это не влияет.",
            mods.join(", ")
        ));
    }
    let new_codes: Vec<&Unit> = p
        .patches
        .iter()
        .filter(|u| u.key != "pandora" && selection.is_some() && !active_codes.contains_key(&u.key))
        .collect();
    let mut reasons = Vec::new();
    for u in &new_codes {
        let m = u.providers.first().cloned().unwrap_or_default();
        reasons.push(reason(
            "patch-new",
            format!("patch-new:{}", u.key),
            if record.is_some() && !outside { Certainty::Exact } else { Certainty::Likely },
            "warning",
            format!(
                "Новый патч поведения «{}» ({}) из мода «{m}» ещё не отмечен в Pandora. При пересборке без окна он не войдёт: отметьте его здесь или в окне Pandora.",
                u.label, u.key
            ),
            vec![m],
            Vec::new(),
            None,
            None,
        ));
    }
    if outside && let Some((_, t)) = log_stamp {
        reasons.push(reason(
            "run-outside-dxmod",
            "run-outside-dxmod".into(),
            Certainty::Likely,
            "info",
            format!("Pandora запускали не из DXMod ({}): проверено по её журналу.", when(t)),
            Vec::new(),
            Vec::new(),
            None,
            Some(iso(t)),
        ));
    }
    if let Some(r) = record.filter(|_| !outside) {
        d.basis = RegenBasis::Record;
        pandora_exact(env, r, &facts, &is_on, &selection, &mut reasons);
    } else if let Some(log) = &log {
        d.basis = RegenBasis::Log;
        pandora_log(env, log, built_ns, foreign, &facts, &active_codes, &is_on, &out_name, &mut reasons);
    } else if let Some(t) = built_ns {
        d.basis = RegenBasis::Times;
        for u in p.fnis.iter().chain(p.patches.iter().filter(|u| is_on(&u.key))) {
            if !foreign && u.newest > t + NEWER_MARGIN_NS {
                let m = u.providers.first().cloned().unwrap_or_default();
                reasons.push(reason(
                    if u.id.starts_with("fnis:") { "fnis-changed" } else { "patch-changed" },
                    format!("changed:{}", u.id),
                    Certainty::Likely,
                    "warning",
                    format!("«{}» из мода «{m}» новее вывода Pandora ({}, по времени файлов).", u.label, when(t)),
                    vec![m],
                    Vec::new(),
                    Some(u.files as u64),
                    Some(iso(u.newest)),
                ));
            }
        }
    } else {
        d.fixed = Some(RegenVerdict::Unknown);
        d.notes.push(format!(
            "В «{out_name}» нет журнала Pandora (Engine.log) и выбора патчей: когда и из чего собран вывод, DXMod проверить не может."
        ));
    }
    if foreign {
        let same = !reasons.iter().any(|r| r.severity == "warning");
        reasons.push(reason(
            "built-elsewhere",
            "built-elsewhere".into(),
            Certainty::Likely,
            "info",
            if same {
                format!("Вывод «{out_name}» собран не на этом ПК (автором сборки). Набор патчей и списков совпадает с нынешним, но версии файлов DXMod проверить не может.")
            } else {
                format!("Вывод «{out_name}» собран не на этом ПК (автором сборки): версии файлов DXMod проверить не может.")
            },
            Vec::new(),
            Vec::new(),
            None,
            built_ns.map(iso),
        ));
    }
    d.reasons = reasons;
    d.output = Some(o);
    let plan = plan_for(env, tool, &d, Some(origin));
    Some(d.finish(env, plan))
}

/// Pandora against DXMod's record of its last build (exact).
fn pandora_exact(
    env: &Env,
    r: &Record,
    facts: &ToolFacts,
    is_on: &dyn Fn(&str) -> bool,
    selection: &Option<Vec<rg::ActiveEntry>>,
    out: &mut Vec<RegenReason>,
) {
    let p = &env.snap.pandora;
    let at = format!("{} ({})", short_iso(&r.ended_at), "по записи DXMod");
    let rec_on = |code: &str| {
        code == "pandora"
            || r.selection.as_ref().is_some_and(|s| s.iter().any(|(c, a, _)| c == code && *a))
    };
    let now: HashMap<&str, &Unit> = p.patches.iter().chain(&p.fnis).map(|u| (u.id.as_str(), u)).collect();
    // FNIS lists: added (grouped by mod), removed, changed.
    let mut added: BTreeMap<String, Vec<&Unit>> = BTreeMap::new();
    for u in &p.fnis {
        if !r.units.contains_key(&u.id) {
            added.entry(u.providers.first().cloned().unwrap_or_default()).or_default().push(u);
        }
    }
    let rec_providers: HashSet<String> = r.units.values().flat_map(|u| u.providers.iter().cloned()).collect();
    for (m, v) in added {
        let n = v.len();
        let a: u64 = v.iter().map(|u| u.count).sum();
        let new_mod = !rec_providers.contains(&m);
        out.push(reason(
            if new_mod { "mod-enabled" } else { "fnis-added" },
            format!("fnis-added:{}", v[0].id),
            Certainty::Exact,
            "warning",
            if new_mod {
                format!("После сборки Pandora ({at}) включён мод «{m}»: {}, {}.", lists(n), anims(a))
            } else {
                format!("После сборки Pandora ({at}) в моде «{m}» появились {}: {} ({}).", lists(n), quoted(&v.iter().map(|u| u.label.clone()).collect::<Vec<_>>(), 3), anims(a))
            },
            vec![m],
            Vec::new(),
            Some(a),
            None,
        ));
    }
    let mut removed: BTreeMap<String, Vec<&UnitRec>> = BTreeMap::new();
    for (id, u) in r.units.iter().filter(|(id, _)| id.starts_with("fnis:")) {
        if !now.contains_key(id.as_str()) {
            removed.entry(u.providers.first().cloned().unwrap_or_default()).or_default().push(u);
        }
    }
    for (m, v) in removed {
        let gone = !env.enabled(&m);
        let n = v.len();
        out.push(reason(
            if gone { "mod-disabled" } else { "fnis-removed" },
            format!("fnis-removed:{m}"),
            Certainty::Exact,
            "warning",
            if gone {
                format!("Выключен мод «{m}», а его {} ещё вшиты в поведение. Пока Pandora не пересобрана, игра будет искать анимации, которых больше нет.", lists(n))
            } else {
                format!("Из мода «{m}» пропали {} ({}), а они ещё вшиты в поведение. Пока Pandora не пересобрана, игра будет искать анимации, которых больше нет.", lists(n), quoted(&v.iter().map(|u| u.label.clone()).collect::<Vec<_>>(), 3))
            },
            vec![m],
            Vec::new(),
            Some(v.iter().map(|u| u.count).sum()),
            None,
        ));
    }
    for u in &p.fnis {
        if let Some(ru_) = r.units.get(&u.id)
            && ru_.hash != u.hash
        {
            let m = u.providers.first().cloned().unwrap_or_default();
            let provider = ru_.providers != u.providers;
            out.push(reason(
                if provider { "provider-changed" } else { "fnis-changed" },
                format!("fnis-changed:{}", u.id),
                Certainty::Exact,
                "warning",
                if provider {
                    format!("Список FNIS «{}» теперь берётся из «{m}», а при сборке — из «{}».", u.label, ru_.providers.first().cloned().unwrap_or_default())
                } else {
                    format!("Изменился список FNIS «{}» в моде «{m}» ({}).", u.label, anims(u.count))
                },
                vec![m],
                Vec::new(),
                Some(u.count),
                Some(iso(u.newest)),
            ));
        }
    }
    // Patches: only the ones in the build count.
    for u in &p.patches {
        if !is_on(&u.key) {
            continue;
        }
        let m = u.providers.first().cloned().unwrap_or_default();
        match r.units.get(&u.id) {
            Some(ru_) if ru_.hash != u.hash && rec_on(&u.key) => {
                let provider = ru_.providers != u.providers;
                out.push(reason(
                    if provider { "provider-changed" } else { "patch-changed" },
                    format!("patch-changed:{}", u.key),
                    Certainty::Exact,
                    "warning",
                    if provider {
                        format!("Патч «{}» теперь берётся из «{}», а при сборке — из «{}».", u.label, u.providers.join(" + "), ru_.providers.join(" + "))
                    } else {
                        format!("Изменился патч «{}» в моде «{m}»: {}.", u.label, ru::count(u.files, ["файл", "файла", "файлов"]))
                    },
                    vec![m],
                    Vec::new(),
                    Some(u.files as u64),
                    Some(iso(u.newest)),
                ));
            }
            Some(_) if !rec_on(&u.key) => out.push(reason(
                "selection-changed",
                format!("patch-on:{}", u.key),
                Certainty::Exact,
                "warning",
                format!("Патч «{}» ({}) отмечен в Pandora после сборки, но ещё не собран.", u.label, u.key),
                vec![m],
                Vec::new(),
                None,
                None,
            )),
            None if selection.as_ref().is_some_and(|s| s.iter().any(|e| e.code == u.key)) => out.push(reason(
                "patch-new",
                format!("patch-added:{}", u.key),
                Certainty::Exact,
                "warning",
                format!("После сборки Pandora появился патч «{}» ({}) из мода «{m}».", u.label, u.key),
                vec![m],
                Vec::new(),
                None,
                None,
            )),
            _ => {}
        }
    }
    for (id, u) in r.units.iter().filter(|(id, _)| id.starts_with("patch:")) {
        if !now.contains_key(id.as_str()) && rec_on(&u.key) {
            let m = u.providers.first().cloned().unwrap_or_default();
            out.push(reason(
                "patch-removed",
                format!("patch-removed:{}", u.key),
                Certainty::Exact,
                "warning",
                format!("Патча «{}» ({}) больше нет (мод «{m}» выключен или удалён), а он ещё вшит в поведение. Пока Pandora не пересобрана, его анимации и правки останутся в игре без своих файлов.", u.label, u.key),
                vec![m],
                Vec::new(),
                None,
                None,
            ));
        }
    }
    // The selection of patches that are in the build now vs then (not new codes: those above).
    if let (Some(now_sel), Some(then)) = (selection, &r.selection) {
        let flipped: Vec<String> = now_sel
            .iter()
            .filter(|e| then.iter().any(|(c, a, _)| *c == e.code && *a && !e.active))
            .map(|e| e.code.clone())
            .collect();
        if !flipped.is_empty() {
            out.push(reason(
                "selection-changed",
                "selection-changed".into(),
                Certainty::Exact,
                "warning",
                format!("После сборки в Pandora выключены патчи {}: в поведении они ещё есть.", quoted(&flipped, 5)),
                Vec::new(),
                Vec::new(),
                Some(flipped.len() as u64),
                None,
            ));
        }
    }
    if let (Some(old), Some(new)) = (&r.tool_version, &facts.version)
        && !same_version(old, new)
    {
        out.push(reason(
            "tool-updated",
            "tool-updated".into(),
            Certainty::Exact,
            "warning",
            format!("Pandora обновлена: {old} → {new}. Вывод собран старой версией."),
            Vec::new(),
            Vec::new(),
            None,
            None,
        ));
    }
    if !r.changed_during.is_empty() {
        out.push(reason(
            "changed-during-build",
            "changed-during-build".into(),
            Certainty::Exact,
            "warning",
            format!("Во время сборки Pandora изменились её входные файлы: {}. Вывод мог их не увидеть.", quoted(&r.changed_during, 3)),
            Vec::new(),
            Vec::new(),
            Some(r.changed_during.len() as u64),
            None,
        ));
    }
}

/// `2026-11-16T20:41:44+02:00` → `16.11 20:41`.
fn short_iso(s: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&chrono::Local).format("%d.%m %H:%M").to_string())
        .unwrap_or_else(|_| s.to_string())
}

/// Pandora built outside DXMod: `Engine.log` names what was built (likely).
#[allow(clippy::too_many_arguments)]
fn pandora_log(
    env: &Env,
    log: &rg::EngineLog,
    built_ns: Option<u64>,
    foreign: bool,
    facts: &ToolFacts,
    active_codes: &HashMap<String, bool>,
    is_on: &dyn Fn(&str) -> bool,
    out_name: &str,
    out: &mut Vec<RegenReason>,
) {
    let p = &env.snap.pandora;
    let at = format!("{}, по журналу Pandora", built_ns.map(when).unwrap_or_else(|| "?".into()));
    let built_lists: HashSet<&str> = log.fnis.iter().map(String::as_str).collect();
    let built_names: HashSet<String> = log.patches.iter().map(|n| n.to_lowercase()).collect();
    // Lists now that the build does not have, by mod.
    let mut added: BTreeMap<String, Vec<&Unit>> = BTreeMap::new();
    for u in &p.fnis {
        if !built_lists.contains(u.key.as_str()) {
            added.entry(u.providers.first().cloned().unwrap_or_default()).or_default().push(u);
        }
    }
    for (m, v) in added {
        let n = v.len();
        let a: u64 = v.iter().map(|u| u.count).sum();
        // A mod none of whose lists or patches is in the build: it came after it.
        let all_new = p.fnis.iter().filter(|u| u.providers.first() == Some(&m)).all(|u| !built_lists.contains(u.key.as_str()));
        out.push(reason(
            if all_new { "mod-enabled" } else { "fnis-added" },
            format!("fnis-added:{}", v[0].id),
            Certainty::Likely,
            "warning",
            if all_new {
                format!("После сборки Pandora ({at}) включён мод «{m}»: {}, {}.", lists(n), anims(a))
            } else {
                format!("После сборки Pandora ({at}) в моде «{m}» появились {}: {} ({}).", lists(n), quoted(&v.iter().map(|u| u.label.clone()).collect::<Vec<_>>(), 3), anims(a))
            },
            vec![m],
            Vec::new(),
            Some(a),
            None,
        ));
    }
    // Lists the build has that are gone now.
    let now_lists: HashSet<&str> = p.fnis.iter().map(|u| u.key.as_str()).collect();
    let gone: Vec<String> = log.fnis.iter().filter(|k| !now_lists.contains(k.as_str())).cloned().collect();
    if !gone.is_empty() {
        out.push(reason(
            "fnis-removed",
            "fnis-removed".into(),
            Certainty::Likely,
            "warning",
            format!(
                "{} из прошлой сборки больше нет в сборке ({}), а они ещё вшиты в поведение. Пока Pandora не пересобрана, игра будет искать анимации, которых больше нет.",
                lists(gone.len()),
                quoted(&gone, 3)
            ),
            Vec::new(),
            Vec::new(),
            Some(gone.len() as u64),
            None,
        ));
    }
    // Patches: in the selection and on, but not in the build's list.
    let mut names_now: HashSet<String> = HashSet::new();
    for u in &p.patches {
        if !is_on(&u.key) {
            continue;
        }
        names_now.insert(u.label.to_lowercase());
        if u.key != "pandora" && active_codes.contains_key(&u.key) && !built_names.contains(&u.label.to_lowercase()) {
            let m = u.providers.first().cloned().unwrap_or_default();
            out.push(reason(
                "patch-new",
                format!("patch-unbuilt:{}", u.key),
                Certainty::Likely,
                "warning",
                format!("Патч «{}» ({}) из мода «{m}» отмечен в Pandora, но в прошлой сборке его нет ({at}).", u.label, u.key),
                vec![m],
                Vec::new(),
                None,
                None,
            ));
        }
    }
    let gone_patches: Vec<String> = log
        .patches
        .iter()
        .filter(|n| !names_now.contains(&n.to_lowercase()) && !n.eq_ignore_ascii_case("Pandora Base"))
        .cloned()
        .collect();
    if !gone_patches.is_empty() {
        out.push(reason(
            "patch-removed",
            "patch-removed".into(),
            Certainty::Likely,
            "warning",
            format!(
                "Из прошлой сборки Pandora пропали или выключены {}: {}. В поведении они ещё есть.",
                ru::count(gone_patches.len(), ["патч", "патча", "патчей"]),
                quoted(&gone_patches, 3)
            ),
            Vec::new(),
            Vec::new(),
            Some(gone_patches.len() as u64),
            None,
        ));
    }
    // Same names, newer files (this PC's build only: extraction gives every file a new time).
    if let Some(t) = built_ns.filter(|_| !foreign) {
        let mut by_mod: BTreeMap<String, Vec<&Unit>> = BTreeMap::new();
        for u in p.fnis.iter().filter(|u| built_lists.contains(u.key.as_str())).chain(
            p.patches.iter().filter(|u| is_on(&u.key) && built_names.contains(&u.label.to_lowercase())),
        ) {
            if u.newest > t + NEWER_MARGIN_NS {
                by_mod.entry(u.providers.first().cloned().unwrap_or_default()).or_default().push(u);
            }
        }
        for (m, v) in by_mod {
            out.push(reason(
                "mod-changed",
                format!("mod-changed:{m}"),
                Certainty::Likely,
                "warning",
                format!(
                    "После сборки Pandora ({at}) изменились файлы мода «{m}»: {} (по времени файлов).",
                    quoted(&v.iter().map(|u| u.label.clone()).collect::<Vec<_>>(), 3)
                ),
                vec![m],
                Vec::new(),
                Some(v.len() as u64),
                v.iter().map(|u| u.newest).max().map(iso),
            ));
        }
    }
    if let (Some(old), Some(new)) = (&log.version, &facts.version)
        && !same_version(old, new)
    {
        out.push(reason(
            "tool-updated",
            "tool-updated".into(),
            Certainty::Likely,
            "warning",
            format!("Pandora обновлена: {old} → {new}. Вывод «{out_name}» собран старой версией."),
            Vec::new(),
            Vec::new(),
            None,
            None,
        ));
    }
}

// ---------------------------------------------------------------------------- BodySlide

/// Where a set's model comes from now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetState {
    Built,
    Prebuilt,
    Missing,
}

/// The BodySlide output mods of this profile (enabled), with their origins.
pub fn bodyslide_outputs(env: &Env) -> Vec<(String, u32)> {
    let snap = env.snap;
    let mut v = Vec::new();
    for (i, o) in snap.origins.iter().enumerate() {
        if o.kind != OriginKind::Mod {
            continue;
        }
        let l = o.name.to_lowercase();
        let by_name = l.contains("bodyslide") && l.contains("output");
        if (by_name || env.outputs.is_declared(RegenTool::Bodyslide, &o.name)) && !env.outputs.is_excluded(RegenTool::Bodyslide, &o.name) {
            v.push((o.name.clone(), i as u32));
        }
    }
    v
}

pub fn set_state(env: &Env, outputs: &[(String, u32)], s: &SetSnap) -> SetState {
    match s.winner {
        Some(w) if outputs.iter().any(|o| o.1 == w) || env.snap.origin(w).kind == OriginKind::Overwrite => SetState::Built,
        Some(_) => SetState::Prebuilt,
        None => SetState::Missing,
    }
}

fn bodyslide(env: &Env) -> Option<RegenStatus> {
    let snap = env.snap;
    let b = &snap.bodyslide;
    let tool = RegenTool::Bodyslide;
    let facts = env.tools.get(&tool).cloned().unwrap_or_default();
    let outputs = bodyslide_outputs(env);
    if b.sets.is_empty() && outputs.is_empty() {
        return None;
    }
    let mut d = Draft::new(tool, tool_name(env, tool));
    d.inputs = RegenInputs { units: b.sets.len() + b.presets.len(), files: b.input_files };
    // Distinct outputs and their state.
    let mut by_output: BTreeMap<&str, SetState> = BTreeMap::new();
    let mut built_in: HashMap<u32, usize> = HashMap::new();
    for s in &b.sets {
        let Some(o) = s.output.as_deref() else { continue };
        let st = set_state(env, &outputs, s);
        by_output.insert(o, st);
        if st == SetState::Built
            && let Some(w) = s.winner
        {
            *built_in.entry(w).or_default() += 1;
        }
    }
    let count = |st: SetState| by_output.values().filter(|x| **x == st).count();
    let (built, prebuilt, missing) = (count(SetState::Built), count(SetState::Prebuilt), count(SetState::Missing));
    d.notes.push(format!(
        "Моделей в проектах BodySlide: {}. Собраны в выводы BodySlide: {built}; есть только готовые модели модов: {prebuilt}; нет нигде: {missing}.",
        by_output.len()
    ));
    if b.light {
        d.notes.push(
            "Проверка не уложилась во время, поэтому наборы сверены только по файлам проектов (.osp), без файлов ShapeData.".into(),
        );
    }
    // The main output: the one most sets are built into.
    let main = outputs
        .iter()
        .max_by_key(|(n, o)| (built_in.get(o).copied().unwrap_or(0), std::cmp::Reverse(n.clone())))
        .cloned();
    let Some((main_name, main_origin)) = main else {
        let off: Vec<&ModRow> = env.mods.iter().filter(|m| !m.enabled && m.name.to_lowercase().contains("bodyslide") && m.name.to_lowercase().contains("output")).collect();
        d.fixed = Some(if off.is_empty() { RegenVerdict::NoOutput } else { RegenVerdict::OutputOff });
        if let Some(m) = off.first() {
            d.output = Some(output_info(env, &m.name, None));
        }
        d.notes.push(format!("В профиле «{}» нет включённого вывода BodySlide.", env.profile));
        let plan = plan_for(env, tool, &d, None);
        return Some(d.finish(env, plan));
    };
    if outputs.len() > 1 {
        let others: Vec<String> = outputs
            .iter()
            .filter(|(n, _)| *n != main_name)
            .map(|(n, o)| format!("«{n}» ({})", built_in.get(o).copied().unwrap_or(0)))
            .collect();
        d.notes.push(format!("Другие выводы BodySlide в этом профиле: {}.", others.join(", ")));
    }
    d.origin = Some(main_origin);
    let mut o = output_info(env, &main_name, Some(main_origin));
    let mut reasons = Vec::new();
    // Recorded builds (exact), per output mod.
    let mut any_record = false;
    for (name, oid) in &outputs {
        let Some(r) = env.record(tool, name) else { continue };
        any_record = true;
        if *name == main_name {
            o.built_at = Some(r.ended_at.clone());
            o.built_at_source = "dxmod";
            o.built_by = "dxmod";
            o.built_for_profile = Some(r.profile.clone());
        }
        let now: HashMap<&str, &SetSnap> = b.sets.iter().map(|s| (s.unit.id.as_str(), s)).collect();
        let mut changed = Vec::new();
        let mut lost = Vec::new();
        for set in &r.sets {
            let id = format!("set:{set}");
            match (now.get(id.as_str()), r.units.get(&id)) {
                (Some(s), Some(u)) if s.unit.hash != u.hash => changed.push(s.unit.label.clone()),
                (Some(s), _) if s.winner != Some(*oid) && s.output.is_some() => lost.push(s.unit.label.clone()),
                (None, Some(u)) => lost.push(u.label.clone()),
                _ => {}
            }
        }
        if !changed.is_empty() {
            reasons.push(reason(
                "set-changed",
                format!("set-changed:{name}"),
                Certainty::Exact,
                "warning",
                format!(
                    "Изменились {} BodySlide в «{name}»: {}. Вещи в игре — старой формы, пока их не пересобрать.",
                    ru::count(changed.len(), ["набор", "набора", "наборов"]),
                    quoted(&changed, 3)
                ),
                vec![name.clone()],
                Vec::new(),
                Some(changed.len() as u64),
                None,
            ));
        }
        if !lost.is_empty() {
            reasons.push(reason(
                "set-changed",
                format!("set-lost:{name}"),
                Certainty::Exact,
                "warning",
                format!(
                    "{} из сборки в «{name}» больше не берутся из него (проект убран или модель перекрыта другим модом): {}.",
                    ru::count(lost.len(), ["набор", "набора", "наборов"]),
                    quoted(&lost, 3)
                ),
                vec![name.clone()],
                Vec::new(),
                Some(lost.len() as u64),
                None,
            ));
        }
        if let (Some(p), Some(h)) = (&r.preset, r.preset_hash)
            && let Some((u, _, _)) = b.presets.iter().find(|(u, _, _)| u.label.eq_ignore_ascii_case(p))
            && u.hash != h
        {
            reasons.push(reason(
                "preset-changed",
                format!("preset-changed:{name}"),
                Certainty::Exact,
                "warning",
                format!("Пресет «{p}» изменён после сборки «{name}»: модели собраны со старыми значениями."),
                vec![name.clone()],
                Vec::new(),
                None,
                Some(iso(u.newest)),
            ));
        }
    }
    // Builds from Log_BS.txt (likely): sets processed into an output, newer files since.
    let log = b.meta.get("log_bs.txt").and_then(|f| env.bs_log(&f.path));
    let mut log_preset_known = false;
    if let Some(sessions) = &log {
        let by_set: HashMap<&str, &SetSnap> = b.sets.iter().map(|s| (s.unit.key.as_str(), s)).collect();
        for (name, oid) in &outputs {
            if env.record(tool, name).is_some() {
                continue;
            }
            let dir = &snap.origin(*oid).path;
            let mine: Vec<&rg::BsSession> = sessions
                .iter()
                .filter(|s| s.success)
                .filter(|s| s.custom_path.as_deref().is_some_and(|c| crate::tools::args::same_path(Path::new(c.trim_end_matches('\\')), dir)))
                .collect();
            let Some(last) = mine.last() else { continue };
            log_preset_known |= *name == main_name;
            let t = last.build_at.or(last.started).and_then(|s| local_ns(&s));
            if *name == main_name {
                o.built_at = t.map(iso);
                o.built_at_source = "tool-log";
                o.built_by = "other-on-this-pc";
            }
            let Some(t) = t else { continue };
            let changed: Vec<String> = mine
                .iter()
                .flat_map(|s| s.sets.iter())
                .filter_map(|n| by_set.get(n.to_lowercase().as_str()))
                .filter(|s| s.unit.newest > t + NEWER_MARGIN_NS)
                .map(|s| s.unit.label.clone())
                .collect();
            if !changed.is_empty() {
                reasons.push(reason(
                    "set-changed",
                    format!("set-changed:{name}"),
                    Certainty::Likely,
                    "warning",
                    format!(
                        "Изменились {} BodySlide после сборки «{name}» ({}, по журналу BodySlide): {}. Вещи в игре — старой формы, пока их не пересобрать.",
                        ru::count(changed.len(), ["набор", "набора", "наборов"]),
                        when(t),
                        quoted(&changed, 3)
                    ),
                    vec![name.clone()],
                    Vec::new(),
                    Some(changed.len() as u64),
                    None,
                ));
            }
        }
    }
    if o.built_at.is_none() {
        let newest = snap.origin(main_origin).newest;
        o.built_at = Some(iso(newest));
        o.built_at_source = "install-time";
    }
    // New projects after the last build (the old preflight rule, with the body filter).
    let built_time = outputs.iter().map(|(_, o)| snap.origin(*o).newest).max().unwrap_or(0);
    let mut fam_built: HashMap<&str, usize> = HashMap::new();
    let mut mod_fams: HashMap<u32, HashSet<&str>> = HashMap::new();
    for s in &b.sets {
        if let Some(f) = s.family {
            mod_fams.entry(s.origin).or_default().insert(f);
            if set_state(env, &outputs, s) == SetState::Built {
                *fam_built.entry(f).or_default() += 1;
            }
        }
    }
    let main_body = fam_built.iter().max_by_key(|(f, n)| (**n, std::cmp::Reverse(**f))).map(|(f, _)| *f);
    let mut per_mod: BTreeMap<u32, (usize, usize, u64)> = BTreeMap::new();
    for s in &b.sets {
        let made = snap.origin(s.origin).created;
        if made <= built_time + NEWER_MARGIN_NS || outputs.iter().any(|o| o.1 == s.origin) {
            continue;
        }
        if let (Some(f), Some(main)) = (s.family, main_body)
            && f != main
            && (mod_fams.get(&s.origin).is_some_and(|b| b.contains(main)) || !fam_built.contains_key(f))
        {
            continue;
        }
        let e = per_mod.entry(s.origin).or_insert((0, 0, made));
        match set_state(env, &outputs, s) {
            SetState::Missing => e.0 += 1,
            SetState::Prebuilt => e.1 += 1,
            SetState::Built => {}
        }
    }
    for (oid, (miss, pre, made)) in per_mod {
        let m = snap.origin_label(oid);
        if miss > 0 {
            reasons.push(reason(
                "set-new-unbuilt",
                format!("set-new-unbuilt:{m}"),
                Certainty::Likely,
                "warning",
                format!(
                    "После последней сборки BodySlide ({}) установлен «{m}»: {} нет в сборке — пока их не собрать, эти вещи могут быть невидимыми.",
                    when(built_time),
                    ru::count(miss, ["модели", "моделей", "моделей"])
                ),
                vec![m.clone()],
                Vec::new(),
                Some(miss as u64),
                Some(iso(made)),
            ));
        }
        if pre > 0 {
            reasons.push(reason(
                "set-prebuilt",
                format!("set-prebuilt:{m}"),
                Certainty::Likely,
                "info",
                format!("У «{m}» {} автора — они под его тело, а не под ваш пресет.", ru::count(pre, ["готовая модель", "готовые модели", "готовых моделей"])),
                vec![m.clone()],
                Vec::new(),
                Some(pre as u64),
                Some(iso(made)),
            ));
        }
    }
    if let Some(v) = &facts.version
        && let Some(r) = outputs.iter().find_map(|(n, _)| env.record(tool, n))
        && let Some(old) = &r.tool_version
        && !same_version(old, v)
    {
        reasons.push(reason(
            "tool-updated",
            "tool-updated".into(),
            Certainty::Exact,
            "info",
            format!("BodySlide обновлён: {old} → {v}."),
            Vec::new(),
            Vec::new(),
            None,
            None,
        ));
    }
    // Which preset: known from a record or the output's own recipe.
    let recipe = b.presets.iter().any(|(u, _, _)| u.providers.first() == Some(&main_name));
    if !any_record && !recipe && !log_preset_known {
        d.notes.push(format!(
            "С каким пресетом собран «{main_name}», DXMod не знает: сборку делал автор. При пересборке выберите пресет."
        ));
    }
    d.basis = if any_record {
        RegenBasis::Record
    } else if log.is_some() && o.built_at_source == "tool-log" {
        RegenBasis::Log
    } else {
        RegenBasis::Times
    };
    d.reasons = reasons;
    d.output = Some(o);
    let plan = plan_for(env, tool, &d, Some(main_origin));
    Some(d.finish(env, plan))
}

// ---------------------------------------------------------------------------- Synthesis

/// `Synthesis.esp` among the active plugins: its index.
fn synthesis_index(env: &Env) -> Option<usize> {
    env.snap.plugins.iter().position(|p| p.name.eq_ignore_ascii_case("Synthesis.esp"))
}

/// Plugins before `Synthesis.esp` that count (not base masters / Creation Club).
pub fn synthesis_inputs<'a>(env: &Env<'a>) -> Vec<&'a PluginSnap> {
    let Some(i) = synthesis_index(env) else { return Vec::new() };
    env.snap.plugins[..i].iter().filter(|p| !p.primary).collect()
}

/// The patchers of Synthesis next to its exe, with the stamp of each `settings.json`.
pub fn synthesis_patchers(exe: &Path) -> Vec<(rg::SynthPatcher, Option<(u64, u64)>)> {
    let Some(dir) = exe.parent() else { return Vec::new() };
    let text = std::fs::read_to_string(dir.join("PipelineSettings.json")).unwrap_or_default();
    rg::synthesis_patchers(&text)
        .into_iter()
        .filter(|p| p.on)
        .map(|p| {
            let st = stamp_of(&dir.join("Data").join("Skyrim Special Edition").join(&p.name).join("settings.json"));
            (p, st)
        })
        .collect()
}

/// Unit ids of the patchers, unique even when two have the same nickname
/// (`patcher:<name>`, `patcher:<name>#2`, …).
pub fn patcher_ids(patchers: &[(rg::SynthPatcher, Option<(u64, u64)>)]) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    patchers
        .iter()
        .map(|(p, _)| {
            let base = format!("patcher:{}", p.name.to_lowercase());
            let n = seen.entry(base.clone()).or_default();
            *n += 1;
            if *n == 1 { base } else { format!("{base}#{n}") }
        })
        .collect()
}

pub fn patcher_hash(p: &rg::SynthPatcher, st: Option<(u64, u64)>) -> u64 {
    let mut h = rg::Fnv::new();
    h.write(p.source.as_bytes());
    h.write(p.version.as_bytes());
    let (s, t) = st.unwrap_or_default();
    h.write_u64(s);
    h.write_u64(t);
    h.finish()
}

/// The newest Synthesis log that exported a patch: (file, log).
fn synthesis_log(env: &Env, exe: &Path) -> Option<(PathBuf, Arc<rg::SynthLog>)> {
    let dir = exe.parent()?.join("logs");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("log")))
        .filter(|p| !p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Current.log")))
        .collect();
    files.sort();
    let mut best: Option<(PathBuf, Arc<rg::SynthLog>)> = None;
    for f in files {
        let Some(l) = env.synth_log(&f) else { continue };
        if l.exported.is_none() || l.load_order.is_empty() {
            continue;
        }
        let newer = match &best {
            Some((_, b)) => l.ended.map(|e| e.unix()) > b.ended.map(|e| e.unix()),
            None => true,
        };
        if newer {
            best = Some((f, l));
        }
    }
    best
}

fn synthesis(env: &Env) -> Option<RegenStatus> {
    let tool = RegenTool::Synthesis;
    let facts = env.tools.get(&tool).cloned().unwrap_or_default();
    let snap = env.snap;
    let idx = synthesis_index(env);
    let off_mod = env.mods.iter().find(|m| !m.enabled && m.name.to_lowercase().contains("synthesis") && m.name.to_lowercase().contains("output"));
    if idx.is_none() && facts.exe.is_none() && off_mod.is_none() {
        return None;
    }
    let mut d = Draft::new(tool, tool_name(env, tool));
    let Some(idx) = idx else {
        d.fixed = Some(if off_mod.is_some() { RegenVerdict::OutputOff } else { RegenVerdict::NoOutput });
        if let Some(m) = off_mod {
            d.output = Some(output_info(env, &m.name, None));
        }
        d.notes.push(format!("Synthesis.esp не включён в профиле «{}».", env.profile));
        let plan = plan_for(env, tool, &d, None);
        return Some(d.finish(env, plan));
    };
    let esp = &snap.plugins[idx];
    let origin = esp.origin;
    let out_name = snap.origin_label(origin);
    d.origin = Some(origin);
    let mut o = output_info(env, &out_name, Some(origin));
    let before = synthesis_inputs(env);
    let patchers = facts.exe.as_deref().map(synthesis_patchers).unwrap_or_default();
    d.inputs = RegenInputs { units: before.len() + patchers.len(), files: before.len() + patchers.len() };
    let types: HashSet<String> = esp
        .world
        .as_ref()
        .map(|w| w.top.iter().filter(|t| t.as_str() != "TES4").cloned().collect())
        .unwrap_or_default();
    let shares = |p: &PluginSnap| -> Vec<String> {
        p.world.as_ref().map(|w| w.top.iter().filter(|t| types.contains(*t)).cloned().collect()).unwrap_or_default()
    };
    let words = |all: &[&PluginSnap]| -> String {
        let mut freq: HashMap<String, usize> = HashMap::new();
        for p in all {
            for t in shares(p) {
                *freq.entry(t).or_default() += 1;
            }
        }
        let mut v: Vec<(String, usize)> = freq.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let w: Vec<&str> = v.iter().filter_map(|(t, _)| rg::record_type_ru(t)).take(3).collect();
        if w.is_empty() { "записями тех же типов".into() } else { w.join(", ") }
    };
    let mut reasons = Vec::new();
    let record = env.record(tool, &out_name);
    let now_names: Vec<&str> = before.iter().map(|p| p.name.as_str()).collect();
    if let Some(r) = record {
        d.basis = RegenBasis::Record;
        o.built_at = Some(r.ended_at.clone());
        o.built_at_source = "dxmod";
        o.built_by = "dxmod";
        o.built_for_profile = Some(r.profile.clone());
        let then: HashMap<String, &PluginRec> = r.plugins.iter().map(|p| (p.name.to_lowercase(), p)).collect();
        let now: HashSet<String> = now_names.iter().map(|n| n.to_lowercase()).collect();
        let added: Vec<&PluginSnap> = before.iter().copied().filter(|p| !then.contains_key(&p.name.to_lowercase())).collect();
        let removed: Vec<String> = r.plugins.iter().filter(|p| !now.contains(&p.name.to_lowercase())).map(|p| p.name.clone()).collect();
        let changed: Vec<String> = before
            .iter()
            .filter_map(|p| then.get(&p.name.to_lowercase()).filter(|x| x.size != p.size || x.mtime != p.mtime).map(|_| p.name.clone()))
            .collect();
        let breaks = order_breaks(&r.plugins.iter().map(|p| p.name.clone()).collect::<Vec<_>>(), &now_names);
        synth_order_reasons(&mut reasons, Certainty::Exact, &format!("{} (по записи DXMod)", short_iso(&r.ended_at)), &added, &removed, breaks, &shares, &words);
        if !changed.is_empty() {
            reasons.push(reason("plugin-changed", "plugin-changed".into(), Certainty::Exact, "warning",
                format!("После сборки Synthesis изменились {} перед ним: {}.", plugins_n(changed.len()), quoted(&changed, 3)),
                Vec::new(), changed.clone(), Some(changed.len() as u64), None));
        }
        let ids = patcher_ids(&patchers);
        for ((p, st), id) in patchers.iter().zip(ids.iter().cloned()) {
            match r.units.get(&id) {
                Some(u) if u.hash != patcher_hash(p, *st) => reasons.push(reason("patcher-changed", id, Certainty::Exact, "warning",
                    format!("Изменены настройки патчера «{}».", p.name), Vec::new(), Vec::new(), None, None)),
                None => reasons.push(reason("patcher-changed", id, Certainty::Exact, "warning",
                    format!("Патчер «{}» включён после сборки.", p.name), Vec::new(), Vec::new(), None, None)),
                _ => {}
            }
        }
        for (id, u) in r.units.iter().filter(|(id, _)| id.starts_with("patcher:")) {
            if !ids.contains(id) {
                reasons.push(reason("patcher-changed", id.clone(), Certainty::Exact, "warning",
                    format!("Патчер «{}» выключен или убран после сборки.", u.label), Vec::new(), Vec::new(), None, None));
            }
        }
    } else if let Some((_, log)) = facts.exe.as_deref().and_then(|e| synthesis_log(env, e)) {
        d.basis = RegenBasis::Log;
        let end_ns = log.ended.map(|e| e.unix().max(0) as u64 * 1_000_000_000);
        let foreign = log.exported.as_deref().is_some_and(|x| {
            !fold_case(x).starts_with(&format!("{}\\", fold_case(&env.instance.display().to_string()).trim_end_matches('\\')))
        });
        o.built_at = end_ns.map(iso);
        o.built_at_source = "tool-log";
        o.built_by = if foreign { "elsewhere" } else { "other-on-this-pc" };
        let primary: HashSet<String> = snap.plugins.iter().filter(|p| p.primary).map(|p| p.name.to_lowercase()).collect();
        let pos = log.load_order.iter().position(|n| n.eq_ignore_ascii_case("Synthesis.esp")).unwrap_or(log.load_order.len());
        let then: Vec<String> = log.load_order[..pos]
            .iter()
            .filter(|n| !primary.contains(&n.to_lowercase()) && !n.eq_ignore_ascii_case("_ResourcePack.esl"))
            .cloned()
            .collect();
        let then_set: HashSet<String> = then.iter().map(|n| n.to_lowercase()).collect();
        let now_set: HashSet<String> = now_names.iter().map(|n| n.to_lowercase()).collect();
        let added: Vec<&PluginSnap> = before
            .iter()
            .copied()
            .filter(|p| !then_set.contains(&p.name.to_lowercase()) && !p.name.eq_ignore_ascii_case("_ResourcePack.esl"))
            .collect();
        let removed: Vec<String> = then.iter().filter(|n| !now_set.contains(&n.to_lowercase())).cloned().collect();
        let breaks = order_breaks(&then, &now_names);
        let who = if foreign { "автором сборки" } else { "на этом ПК" };
        let at = format!("{} {who} (по журналу Synthesis)", end_ns.map(day).unwrap_or_else(|| "?".into()));
        synth_order_reasons(&mut reasons, Certainty::Likely, &at, &added, &removed, breaks, &shares, &words);
        if !foreign && let Some(t) = end_ns {
            let changed: Vec<String> = before
                .iter()
                .filter(|p| then_set.contains(&p.name.to_lowercase()) && p.mtime.max(p.ctime) > t + NEWER_MARGIN_NS)
                .map(|p| p.name.clone())
                .collect();
            if !changed.is_empty() {
                reasons.push(reason("plugin-changed", "plugin-changed".into(), Certainty::Likely, "warning",
                    format!("После сборки Synthesis {at} изменились {} перед ним (по времени файлов): {}.", plugins_n(changed.len()), quoted(&changed, 3)),
                    Vec::new(), changed.clone(), Some(changed.len() as u64), None));
            }
        }
        if let (Some(old), Some(new)) = (&log.version, &facts.version)
            && !same_version(old, new)
        {
            reasons.push(reason("tool-updated", "tool-updated".into(), Certainty::Likely, "info",
                format!("Synthesis обновлён: {old} → {new}."), Vec::new(), Vec::new(), None, None));
        }
    } else {
        d.basis = RegenBasis::Times;
        let arrival = snap.origin(origin).created.max(esp.mtime);
        o.built_at = Some(iso(arrival));
        o.built_at_source = "install-time";
        let added: Vec<&PluginSnap> = before
            .iter()
            .copied()
            .filter(|p| snap.origin(p.origin).kind == OriginKind::Mod && snap.origin(p.origin).created > arrival + NEWER_MARGIN_NS)
            .collect();
        synth_order_reasons(&mut reasons, Certainty::Likely, &format!("{} (по времени установки модов)", day(arrival)), &added, &[], 0, &shares, &words);
        d.notes.push("Журнала сборки Synthesis нет: плагины сравнены по времени установки модов (это слабее журнала).".into());
    }
    d.reasons = reasons;
    d.output = Some(o);
    let plan = plan_for(env, tool, &d, Some(origin));
    Some(d.finish(env, plan))
}

/// Places where the relative order of the common names changed (descents of `now`'s positions
/// along `then`).
pub fn order_breaks(then: &[String], now: &[&str]) -> usize {
    let pos: HashMap<String, usize> = now.iter().enumerate().map(|(i, n)| (n.to_lowercase(), i)).collect();
    let seq: Vec<usize> = then.iter().filter_map(|n| pos.get(&n.to_lowercase()).copied()).collect();
    seq.windows(2).filter(|w| w[1] < w[0]).count()
}

/// One reason for the plugins before `Synthesis.esp`: added (with those whose record types the
/// patchers change), removed and moved, said once. `at` names the build and its source («29.10
/// автором сборки (по журналу Synthesis)», «… (по записи DXMod)», «… (по времени установки
/// модов)»). `plugins` lists the relevant new ones; `count` is the number of new plugins.
#[allow(clippy::too_many_arguments)]
pub(crate) fn synth_order_reasons(
    out: &mut Vec<RegenReason>,
    certainty: Certainty,
    at: &str,
    added: &[&PluginSnap],
    removed: &[String],
    breaks: usize,
    shares: &dyn Fn(&PluginSnap) -> Vec<String>,
    words: &dyn Fn(&[&PluginSnap]) -> String,
) {
    let relevant: Vec<&PluginSnap> = added.iter().copied().filter(|p| !shares(p).is_empty()).collect();
    let moved = if breaks > 0 {
        format!(" Порядок плагинов перед ним изменился в {}.", ru::count(breaks, ["месте", "местах", "местах"]))
    } else {
        String::new()
    };
    if added.is_empty() && removed.is_empty() {
        if breaks > 0 {
            out.push(reason(
                "plugin-moved",
                "plugin-moved".into(),
                certainty,
                "warning",
                format!("Synthesis.esp собран {at}.{moved}"),
                Vec::new(),
                Vec::new(),
                Some(breaks as u64),
                None,
            ));
        }
        return;
    }
    let mut text = format!("Synthesis.esp собран {at}.");
    if !added.is_empty() {
        let ex: Vec<String> = relevant.iter().map(|p| p.name.clone()).collect();
        if relevant.is_empty() {
            text.push_str(&format!(
                " С тех пор перед ним в порядке появились {}; записей тех типов, что правят патчеры, в них нет, но патчер может читать их списки и ключевые слова.",
                plugins_n(added.len())
            ));
        } else {
            text.push_str(&format!(
                " С тех пор перед ним в порядке появились {}, из них {} с записями, которые правят патчеры ({}; например, {}). Эти вещи патчеры не видели.",
                plugins_n(added.len()),
                relevant.len(),
                words(&relevant),
                quoted(&ex, 3)
            ));
        }
    }
    match removed.len() {
        0 => {}
        1 => text.push_str(&format!(" Убран: «{}».", removed[0])),
        n => text.push_str(&format!(" Убраны: «{}» и ещё {}.", removed[0], n - 1)),
    }
    text.push_str(&moved);
    let relevant_change = !relevant.is_empty() || !removed.is_empty() || breaks > 0;
    out.push(reason(
        if added.is_empty() { "plugin-removed" } else { "plugin-added" },
        "plugin-order".into(),
        if relevant_change { certainty } else { Certainty::Maybe },
        if relevant_change { "warning" } else { "info" },
        text,
        Vec::new(),
        relevant.iter().map(|p| p.name.clone()).collect(),
        Some(added.len() as u64),
        None,
    ));
}

// ----------------------------------------------------------------------------- LOD tools

/// The output mod of a LOD tool in this profile: (name, origin) of the enabled one, or a
/// disabled one's name.
fn lod_output(env: &Env, tool: RegenTool) -> (Option<(String, u32)>, Option<String>) {
    let snap = env.snap;
    let name_hit = |n: &str| {
        let l = n.to_lowercase();
        match tool {
            RegenTool::Dyndolod => l.contains("dyndolod") && l.contains("output"),
            RegenTool::Texgen => l.contains("texgen") && l.contains("output"),
            RegenTool::Xlodgen => (l.contains("lodgen") || l.contains("terrain lod")) && !l.contains("texgen"),
            _ => false,
        }
    };
    let declared = |n: &str| env.outputs.is_declared(tool, n);
    let excluded = |n: &str| env.outputs.is_excluded(tool, n);
    if tool == RegenTool::Dyndolod {
        for p in ["DynDOLOD.esp", "DynDOLOD.esm"] {
            if let Some(pl) = snap.plugins.iter().find(|x| x.name.eq_ignore_ascii_case(p))
                && snap.origin(pl.origin).kind == OriginKind::Mod
                && !excluded(&snap.origin(pl.origin).name)
            {
                return (Some((snap.origin(pl.origin).name.clone(), pl.origin)), None);
            }
        }
    }
    if let Some(m) = env.tools.get(&tool).and_then(|t| t.output_mod.clone())
        && let Some(o) = snap.mod_origin(&m)
    {
        return (Some((m, o)), None);
    }
    let on = env
        .mods
        .iter()
        .filter(|m| m.enabled && (name_hit(&m.name) || declared(&m.name)) && !excluded(&m.name))
        .find_map(|m| snap.mod_origin(&m.name).map(|o| (m.name.clone(), o)));
    if on.is_some() {
        return (on, None);
    }
    let off = env.mods.iter().find(|m| !m.enabled && (name_hit(&m.name) || declared(&m.name)) && !excluded(&m.name)).map(|m| m.name.clone());
    (None, off)
}

/// The tool's own log next to its exe (xLODGen `SSELODGen_log.txt`; DynDOLOD / TexGen
/// `<name>_SSE_log.txt`, name not verified on a real install).
fn lod_log_path(exe: &Path, tool: RegenTool) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let names: &[&str] = match tool {
        RegenTool::Xlodgen => &["SSELODGen_log.txt", "xLODGen_log.txt"],
        RegenTool::Dyndolod => &["DynDOLOD_SSE_log.txt", r"logs\DynDOLOD_SSE_log.txt"],
        RegenTool::Texgen => &["TexGen_SSE_log.txt", r"logs\TexGen_SSE_log.txt"],
        _ => &[],
    };
    names.iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

fn lod(env: &Env, tool: RegenTool) -> Option<RegenStatus> {
    let snap = env.snap;
    let facts = env.tools.get(&tool).cloned().unwrap_or_default();
    let (on, off) = lod_output(env, tool);
    let mut d = Draft::new(tool, tool_name(env, tool));
    let Some((out_name, origin)) = on else {
        if off.is_none() && facts.exe.is_none() {
            return None;
        }
        d.fixed = Some(if off.is_some() { RegenVerdict::OutputOff } else { RegenVerdict::NoOutput });
        if let Some(m) = off {
            d.output = Some(output_info(env, &m, None));
        }
        let plan = plan_for(env, tool, &d, None);
        return Some(d.finish(env, plan));
    };
    d.origin = Some(origin);
    let mut o = output_info(env, &out_name, Some(origin));
    let world: Vec<&PluginSnap> = snap.plugins.iter().filter(|p| p.world.as_ref().is_some_and(|w| w.wrld)).collect();
    d.inputs = RegenInputs { units: world.len(), files: world.len() };
    let arrival = snap.origin(origin).created;
    let record = env.record(tool, &out_name);
    let log = facts.exe.as_deref().and_then(|e| lod_log_path(e, tool)).and_then(|p| env.lod_log(&p).map(|l| (p, l)));
    let mut reasons = Vec::new();
    let relevant = |p: &PluginSnap| -> bool {
        let w = p.world.as_ref();
        match tool {
            RegenTool::Xlodgen => w.is_some_and(|w| w.land > 0),
            _ => w.is_some_and(|w| w.wrld),
        }
    };
    // The plugin list of the build: from DXMod's record, or the tool's log.
    let list: Option<(Vec<String>, String)> = if let Some(r) = record {
        d.basis = RegenBasis::Record;
        o.built_at = Some(r.ended_at.clone());
        o.built_at_source = "dxmod";
        o.built_by = "dxmod";
        o.built_for_profile = Some(r.profile.clone());
        Some((r.plugins.iter().map(|p| p.name.clone()).collect(), format!("{} (по записи DXMod)", short_iso(&r.ended_at))))
    } else if let Some((_, l)) = log.as_ref().filter(|(_, l)| !l.plugins.is_empty()) {
        d.basis = RegenBasis::Log;
        let t = l.started.and_then(|s| local_ns(&s));
        o.built_at = t.map(iso);
        o.built_at_source = "tool-log";
        o.built_by = if l.output.as_deref().is_some_and(|x| !fold_case(x).starts_with(&fold_case(&env.instance.display().to_string()).into_owned())) {
            "elsewhere"
        } else {
            "other-on-this-pc"
        };
        Some((l.plugins.clone(), format!("{} (по журналу {})", t.map(day).unwrap_or_else(|| "?".into()), tool.short())))
    } else {
        d.basis = RegenBasis::Times;
        o.built_at = Some(iso(arrival));
        o.built_at_source = "install-time";
        d.notes.push(format!(
            "Когда собран «{out_name}», неизвестно: вывод пришёл со сборкой, журнала генерации нет. Проверено по времени установки модов."
        ));
        None
    };
    let (added, removed): (Vec<&PluginSnap>, Vec<String>) = match &list {
        Some((names, _)) => {
            let set: HashSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
            let now: HashSet<String> = snap.plugins.iter().map(|p| p.name.to_lowercase()).collect();
            (
                snap.plugins.iter().filter(|p| relevant(p) && !set.contains(&p.name.to_lowercase())).collect(),
                names.iter().filter(|n| !now.contains(&n.to_lowercase())).cloned().collect(),
            )
        }
        None => (
            snap.plugins
                .iter()
                .filter(|p| {
                    relevant(p) && snap.origin(p.origin).kind == OriginKind::Mod && snap.origin(p.origin).created > arrival + NEWER_MARGIN_NS
                })
                .collect(),
            Vec::new(),
        ),
    };
    let since = list.as_ref().map(|(_, at)| at.clone()).unwrap_or_else(|| format!("{} (по времени установки)", day(arrival)));
    if !added.is_empty() {
        let land: u64 = added.iter().map(|p| u64::from(p.world.as_ref().map_or(0, |w| w.land))).sum();
        let top = added.iter().max_by_key(|p| p.world.as_ref().map_or(0, |w| w.refr + w.land)).copied();
        let text = match tool {
            RegenTool::Xlodgen => format!(
                "LOD земли{} собран {since}{}. Сейчас землю меняют {}, которых в том запуске не было ({}).{}",
                if d.basis == RegenBasis::Record { "" } else { ", вероятно," },
                list.as_ref()
                    .map(|(n, _)| format!(" на {}", ru::count(n.len(), ["плагине", "плагинах", "плагинах"])))
                    .unwrap_or_default(),
                ru::count(added.len(), ["активный плагин", "активных плагина", "активных плагинов"]),
                ru::count(land as usize, ["участок", "участка", "участков"]),
                if d.basis == RegenBasis::Log { " Связь журнала с выводом не доказана." } else { "" }
            ),
            RegenTool::Texgen => format!(
                "После генерации TexGen {since} появились {} с объектами в открытом мире. TexGen делает текстуры для дальних моделей объектов: если среди новых объектов есть модели с LOD, их текстур в выводе нет. Проверено по плагинам, сами текстуры DXMod не сравнивает.",
                plugins_n(added.len())
            ),
            _ => format!(
                "После генерации {} {since} появились {} с объектами в открытом мире{}. Дальние объекты и земля вдали могут не совпадать с миром. Пересобирать не обязательно: сам DynDOLOD советует делать это, если заметны ошибки вдали.",
                tool.short(),
                plugins_n(added.len()),
                top.map(|p| {
                    let w = p.world.clone().unwrap_or_default();
                    format!(
                        " (больше всего — «{}»: {}, {})",
                        p.name,
                        ru::count(w.refr as usize, ["объект", "объекта", "объектов"]),
                        ru::count(w.land as usize, ["участок земли", "участка земли", "участков земли"])
                    )
                })
                .unwrap_or_default()
            ),
        };
        reasons.push(reason(
            "plugin-added",
            "plugin-added".into(),
            Certainty::Maybe,
            "info",
            text,
            added.iter().map(|p| snap.origin_label(p.origin)).collect::<HashSet<_>>().into_iter().take(MAX_REASONS).collect(),
            added.iter().map(|p| p.name.clone()).collect(),
            Some(added.len() as u64),
            None,
        ));
    }
    if !removed.is_empty() {
        reasons.push(reason("plugin-removed", "plugin-removed".into(), Certainty::Maybe, "info",
            format!("После генерации {} убраны {}: {}. Если LOD использовал их записи, вдали могут остаться лишние объекты.", tool.short(), plugins_n(removed.len()), quoted(&removed, 3)),
            Vec::new(), removed.clone(), Some(removed.len() as u64), None));
    }
    // Masters of the LOD plugins reinstalled after the output arrived; resources updated.
    if tool == RegenTool::Dyndolod && list.is_none() {
        let masters: HashSet<String> = snap
            .plugins
            .iter()
            .filter(|p| ["dyndolod.esp", "dyndolod.esm", "occlusion.esp"].contains(&p.name.to_lowercase().as_str()))
            .flat_map(|p| p.masters.iter().map(|m| m.to_lowercase()))
            .collect();
        let re: Vec<String> = snap
            .plugins
            .iter()
            .filter(|p| masters.contains(&p.name.to_lowercase()) && snap.origin(p.origin).kind == OriginKind::Mod && snap.origin(p.origin).created > arrival + NEWER_MARGIN_NS)
            .map(|p| p.name.clone())
            .collect();
        if !re.is_empty() {
            reasons.push(reason("plugin-changed", "masters-reinstalled".into(), Certainty::Maybe, "info",
                format!("Мастера плагинов DynDOLOD переустановлены после генерации: {}.", quoted(&re, 3)), Vec::new(), re.clone(), Some(re.len() as u64), None));
        }
    }
    if matches!(tool, RegenTool::Dyndolod | RegenTool::Texgen) {
        for m in env.mods.iter().filter(|m| m.enabled && m.name.to_lowercase().contains("dyndolod resources")) {
            if let Some(oid) = snap.mod_origin(&m.name) {
                let made = snap.origin(oid).created;
                let base = record.map(|r| (r.ended_ms.max(0) as u64) * 1_000_000).unwrap_or(arrival);
                if made > base + NEWER_MARGIN_NS {
                    reasons.push(reason("resources-updated", "resources-updated".into(), Certainty::Maybe, "info",
                        format!("«{}» установлен или обновлён после генерации ({}). Новые ресурсы нельзя смешивать с выводом старой версии DynDOLOD.", m.name, when(made)),
                        vec![m.name.clone()], Vec::new(), None, Some(iso(made))));
                }
            }
        }
    }
    if let (Some(r), Some(v)) = (record, &facts.version)
        && let Some(old) = &r.tool_version
        && !same_version(old, v)
    {
        reasons.push(reason("tool-updated", "tool-updated".into(), Certainty::Maybe, "info",
            format!("{} обновлён: {old} → {v}.", tool.short()), Vec::new(), Vec::new(), None, None));
    }
    // TexGen: mods with LOD models or textures after the output (§3.3: «может быть», never on
    // their own).
    if tool == RegenTool::Texgen {
        let base = record.map(|r| (r.ended_ms.max(0) as u64) * 1_000_000).unwrap_or(arrival);
        let mut lod_mods: Vec<String> = snap
            .lod_assets
            .iter()
            .filter(|(o, _)| snap.origin(*o).kind == OriginKind::Mod && snap.origin(*o).created > base + NEWER_MARGIN_NS)
            .map(|(o, _)| snap.origin_label(*o))
            .collect();
        lod_mods.sort();
        if !lod_mods.is_empty() {
            let text = format!(
                "После генерации TexGen {since} установлены моды с моделями или текстурами LOD: {}. Текстуры в выводе TexGen могут им не соответствовать.",
                quoted(&lod_mods, 3)
            );
            if reasons.is_empty() {
                d.notes.push(text);
            } else {
                reasons.push(reason("mod-installed", "lod-assets".into(), Certainty::Maybe, "info", text, lod_mods.clone(), Vec::new(), Some(lod_mods.len() as u64), None));
            }
        }
        d.notes.push("TexGen DXMod проверяет только по плагинам с объектами в открытом мире и по модам с моделями и текстурами LOD; сами текстуры не сравниваются.".into());
    }
    if tool == RegenTool::Xlodgen && d.basis == RegenBasis::Log {
        d.notes.push("Связь журнала xLODGen с этим выводом не доказана: журнал лежит рядом с программой, а не в выводе.".into());
    }
    d.notes.push("DynDOLOD сам не требует нового LOD для каждого нового мода: пересобирают, если заметны ошибки вдали.".into());
    d.reasons = reasons;
    d.output = Some(o);
    let plan = plan_for(env, tool, &d, Some(origin));
    Some(d.finish(env, plan))
}

// --------------------------------------------------------------------------------- plans

/// The average duration of the last good runs of `tool` (s).
fn estimate(env: &Env, tool: RegenTool) -> Option<u64> {
    let v: Vec<u64> = env
        .history
        .iter()
        .rev()
        .filter(|h| h.tool == tool.id() && h.result == "ok" && h.duration_ms > 0)
        .take(3)
        .map(|h| h.duration_ms)
        .collect();
    if !v.is_empty() {
        return Some((v.iter().sum::<u64>() / v.len() as u64).div_ceil(1000));
    }
    if tool == RegenTool::Pandora
        && let Some((_, ms)) = env.pandora_last_run
        && ms > 0
    {
        return Some(ms.div_ceil(1000));
    }
    match tool {
        RegenTool::Pandora => Some(40),
        _ => None,
    }
}

/// The plan of a rebuild as the status shows it ([`super::Core::plan_rebuild`] makes the full
/// one with presets and conflicts).
fn plan_for(env: &Env, tool: RegenTool, d: &Draft, origin: Option<u32>) -> RegenPlan {
    let facts = env.tools.get(&tool).cloned().unwrap_or_default();
    let mut plan = RegenPlan::none(None);
    if facts.exe.is_none() {
        plan.blocked = Some(format!("{} не найден в сборке: установите его на экране «Инструменты».", tool.short()));
        return plan;
    }
    plan.blocked = env.blocked.clone();
    if d.fixed == Some(RegenVerdict::OutputOff) {
        let m = d.output.as_ref().map(|o| o.mod_name.clone()).unwrap_or_default();
        plan.blocked.get_or_insert(format!("Мод вывода «{m}» выключен в этом профиле: включите его сами, DXMod не включает его молча."));
    }
    if let Some(t) = &env.tool_running {
        plan.warnings.push(format!("Сейчас работает «{t}»: пересборка встанет в очередь и начнётся после него."));
    }
    let bytes = origin.map(|o| env.snap.origin(o).bytes);
    match tool {
        RegenTool::Pandora => {
            plan.mode = "unattended";
            let est = estimate(env, tool);
            plan.estimate_sec = est;
            plan.estimate_text = est.map(|s| format!("≈ {s} с")).unwrap_or_default();
            plan.needs_bytes = bytes.map(|b| b * 2);
            plan.new_patches = d
                .reasons
                .iter()
                .filter(|r| r.id.starts_with("patch-new:"))
                .filter_map(|r| {
                    let code = r.id.trim_start_matches("patch-new:").to_string();
                    let u = env.snap.pandora.patches.iter().find(|u| u.key == code)?;
                    Some(NewPatch { code, name: u.label.clone(), mod_name: u.providers.first().cloned().unwrap_or_default() })
                })
                .collect();
            if !plan.new_patches.is_empty() {
                plan.warnings.push(format!(
                    "{} ещё не отмечены в Pandora: без вашей отметки сборка без окна их не включит.",
                    ru::count(plan.new_patches.len(), ["новый патч", "новых патча", "новых патчей"])
                ));
            }
        }
        RegenTool::Bodyslide => {
            plan.mode = "window";
            plan.estimate_text = "зависит от числа комплектов (44 комплекта на этом ПК — около 2 с)".into();
            plan.needs_bytes = bytes;
        }
        RegenTool::Synthesis => {
            plan.mode = "window";
            plan.estimate_text = "минуты; зависит от патчеров".into();
            plan.needs_bytes = bytes;
            if facts.needs_prepare {
                plan.blocked.get_or_insert(
                    "Сначала подготовьте патчеры Synthesis (кнопка «Подготовить патчеры» на экране «Инструменты»).".into(),
                );
            }
            plan.warnings.push("Synthesis нельзя запустить без окна: откроется Synthesis — нажмите «Run», DXMod проверит результат, когда окно закроется.".into());
        }
        _ => {
            plan.mode = "window";
            plan.estimate_text = match tool {
                RegenTool::Xlodgen => "десятки минут; на этом ПК не измерялось (у автора сборки — 26 мин)".into(),
                _ => "часы; на этом ПК не измерялось".into(),
            };
            plan.needs_bytes = bytes;
            plan.warnings.push(format!(
                "{} откроется с нужными настройками: нажмите «Generate». Прежний вывод DXMod перенесёт в dxmod\\replaced, на диске нужно не меньше места, чем он занимает.",
                tool.short()
            ));
            if tool == RegenTool::Dyndolod {
                plan.warnings.push("Порядок: сначала TexGen, потом DynDOLOD.".into());
            }
        }
    }
    if let Some(o) = &d.output
        && !o.shared_with_profiles.is_empty()
    {
        plan.warnings.push(format!(
            "Этот вывод включён и в {} {}: пересборка под «{}» изменит его и там.",
            if o.shared_with_profiles.len() == 1 { "профиле" } else { "профилях" },
            quoted(&o.shared_with_profiles, 3),
            env.profile
        ));
    }
    plan
}

// ------------------------------------------------------------------------------ capture

/// The units of `tool` for a record (§3.2), from the snapshot.
pub fn capture_units(snap: &RegenSnapshot, tool: RegenTool, exe: Option<&Path>) -> BTreeMap<String, UnitRec> {
    let rec = |u: &Unit| UnitRec {
        hash: u.hash,
        label: u.label.clone(),
        providers: u.providers.clone(),
        files: u.files,
        count: u.count,
        key: u.key.clone(),
    };
    let mut out = BTreeMap::new();
    match tool {
        RegenTool::Pandora => {
            for u in snap.pandora.patches.iter().chain(&snap.pandora.fnis) {
                out.insert(u.id.clone(), rec(u));
            }
        }
        RegenTool::Bodyslide => {
            for s in &snap.bodyslide.sets {
                out.insert(s.unit.id.clone(), rec(&s.unit));
            }
            for (u, _, _) in &snap.bodyslide.presets {
                out.insert(u.id.clone(), rec(u));
            }
        }
        RegenTool::Synthesis => {
            let patchers = exe.map(synthesis_patchers).unwrap_or_default();
            for ((p, st), id) in patchers.iter().zip(patcher_ids(&patchers)) {
                out.insert(
                    id,
                    UnitRec { hash: patcher_hash(p, *st), label: p.name.clone(), providers: Vec::new(), files: 1, count: 0, key: String::new() },
                );
            }
        }
        _ => {}
    }
    out
}

/// The plugins a Synthesis / LOD record keeps: in load order (Synthesis: only those before it).
pub fn capture_plugins(snap: &RegenSnapshot, tool: RegenTool) -> Vec<PluginRec> {
    let take: Vec<&PluginSnap> = match tool {
        RegenTool::Synthesis => match snap.plugins.iter().position(|p| p.name.eq_ignore_ascii_case("Synthesis.esp")) {
            Some(i) => snap.plugins[..i].iter().filter(|p| !p.primary).collect(),
            None => Vec::new(),
        },
        t if t.is_lod() => snap.plugins.iter().collect(),
        _ => Vec::new(),
    };
    take.into_iter()
        .map(|p| PluginRec {
            name: p.name.clone(),
            size: p.size,
            mtime: p.mtime,
            provider: snap.origin_label(p.origin),
            wrld: p.world.as_ref().is_some_and(|w| w.wrld),
            land: p.world.as_ref().map_or(0, |w| w.land),
            refr: p.world.as_ref().map_or(0, |w| w.refr),
        })
        .collect()
}

/// Units that differ between two captures (labels), for «во время сборки изменился …».
pub fn changed_between(a: &BTreeMap<String, UnitRec>, b: &BTreeMap<String, UnitRec>) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for (id, u) in a {
        match b.get(id) {
            Some(x) if x.hash == u.hash => {}
            _ => v.push(u.label.clone()),
        }
    }
    for (id, u) in b {
        if !a.contains_key(id) {
            v.push(u.label.clone());
        }
    }
    v.sort();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_breaks_count_descents() {
        let then: Vec<String> = ["A", "B", "C", "D"].iter().map(|s| s.to_string()).collect();
        assert_eq!(order_breaks(&then, &["A", "B", "C", "D"]), 0);
        assert_eq!(order_breaks(&then, &["B", "A", "C", "D", "E"]), 1);
        assert_eq!(order_breaks(&then, &["D", "C", "B", "A"]), 3);
        assert_eq!(order_breaks(&then, &["a", "x", "c"]), 0, "names fold, missing ones are skipped");
    }

    fn plugin(name: &str, top: &[&str]) -> PluginSnap {
        PluginSnap {
            name: name.into(),
            origin: 0,
            size: 1,
            mtime: 1,
            ctime: 1,
            primary: false,
            masters: Vec::new(),
            world: Some(super::super::snapshot::WorldLite { top: top.iter().map(|t| t.to_string()).collect(), ..Default::default() }),
        }
    }

    #[test]
    fn synthesis_says_its_source_once_and_folds_the_details() {
        let types: HashSet<&str> = ["ARMO", "WEAP"].into_iter().collect();
        let shares = |p: &PluginSnap| -> Vec<String> {
            p.world.as_ref().map(|w| w.top.iter().filter(|t| types.contains(t.as_str())).cloned().collect()).unwrap_or_default()
        };
        let words = |_: &[&PluginSnap]| "броня".to_string();
        let (a, b, c) = (plugin("Armor.esp", &["ARMO"]), plugin("Quest.esp", &["QUST"]), plugin("Weap.esp", &["WEAP"]));
        // Without a log: the date's source is the install time, never «по журналу».
        let mut out = Vec::new();
        synth_order_reasons(&mut out, Certainty::Likely, "31.10 (по времени установки модов)", &[&a, &b, &c], &[], 0, &shares, &words);
        assert_eq!(out.len(), 1);
        assert!(out[0].text.starts_with("Synthesis.esp собран 31.10 (по времени установки модов). С тех пор перед ним в порядке появились 3 плагина, из них 2 "), "{}", out[0].text);
        assert!(!out[0].text.contains("журнал"), "{}", out[0].text);
        assert_eq!((out[0].count, out[0].plugins.clone()), (Some(3), vec!["Armor.esp".to_string(), "Weap.esp".to_string()]));
        // From the log: removed and moved are part of the same reason.
        let mut out = Vec::new();
        synth_order_reasons(&mut out, Certainty::Likely, "29.10 автором сборки (по журналу Synthesis)", &[&b], &["Gone.esp".into(), "Gone2.esp".into()], 3, &shares, &words);
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].text.ends_with("Убраны: «Gone.esp» и ещё 1. Порядок плагинов перед ним изменился в 3 местах."), "{}", out[0].text);
        assert_eq!((out[0].severity, out[0].certainty), ("warning", Certainty::Likely));
        // Only new plugins without shared record types: «может быть».
        let mut out = Vec::new();
        synth_order_reasons(&mut out, Certainty::Likely, "x", &[&b], &[], 0, &shares, &words);
        assert_eq!((out[0].severity, out[0].certainty), ("info", Certainty::Maybe));
        // Only the order: its own reason, with the source.
        let mut out = Vec::new();
        synth_order_reasons(&mut out, Certainty::Exact, "17.11 10:00 (по записи DXMod)", &[], &[], 2, &shares, &words);
        assert_eq!((out[0].kind, out[0].text.as_str()), ("plugin-moved", "Synthesis.esp собран 17.11 10:00 (по записи DXMod). Порядок плагинов перед ним изменился в 2 местах."));
    }

    #[test]
    fn versions_compare_loosely() {
        assert!(same_version("4.4.0-beta", "4.4.0-BETA"));
        assert!(same_version("v5.8.2", "5.8.2"));
        assert!(same_version("5.8.2", "5.8.2.0"));
        assert!(!same_version("4.4.0-beta", "5.0.0-beta"));
    }
}
