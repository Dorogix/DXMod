//! «Разбор вылета», «База известных вылетов» (design note `docs\notes\crash-explain-design.md`
//! §2): explains a crash log in plain Russian from the checked entries of
//! [`crate::crash_signatures`], offline, without any AI.
//!
//! 1. **Facts** ([`Facts::from_log`]): what the matcher needs from a parsed log — the crash
//!    module and offset, the Address Library ID of the crash function, the call stack, object
//!    types, file names, strings, the C++ exception, the Papyrus VM, memory and plugin counts.
//!    Facts are serialisable: the app caches them per log hash (they depend on the dataset only
//!    through the fix names they keep, so the cache key holds the dataset hash).
//! 2. **Match** ([`explain`]): every checked entry's `when` tree is evaluated; each predicate gives
//!    Russian evidence lines. Score = `specificity` × the log's quality: a truncated log (no call
//!    stack) ×0.85, only stack-scan frames ×0.9, an Address Library match on another runtime than
//!    the checked one ×0.9; +0.05 when another log of the same group matched the same entry (cap
//!    0.97, and never across a label boundary: a repeat confirms the signature, not the cause).
//!    Labels: ≥ 0.8 `high` («уверенно»), ≥ 0.55 `medium` («вероятно»), else `low`
//!    («возможно — слабая зацепка»).
//! 3. **Result**: the primary match is the highest score (a tie: `known` before `class`); up to two
//!    other primaries ≥ 0.55 are «также возможно»; secondary findings are listed. An entry that
//!    `supersedes` another drops it when both match.
//! 4. **Placeholders** (`{actor}`, `{mesh}`, `{dll}`, `{mod}`, `{stacks}`, …) are filled from the
//!    facts; a sentence with an unfilled one is dropped. An action whose target cannot be filled
//!    is dropped.
//! 5. **`fixedBy`**: a listed fix that is enabled now and absent from the log's `SKSE PLUGINS` /
//!    `PLUGINS` gives «похоже, уже исправлено: после этого вылета включён X».
//!
//! Helpers over all logs of the PC: [`background_dlls`] (a mod DLL in the probable stacks of many
//! crashes with different signatures is background, not a suspect) and [`same_events`] (logs ≤ 2 s
//! apart are one event: the first one is explained).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::addrlib::AddressTable;
use crate::crash_signatures::{
    CppPred, CrashAt, FixDef, FramePred, Kind, ModulePattern, Pred, Signature, SignatureSet, Tier,
};
use crate::crashlog::{
    self, CppException, CrashLog, LogFormat, PluginCounts, SystemSpecs, VmState,
};

/// Bump when the shape or the meaning of [`Facts`] changes (the app's cache is keyed by it, with
/// [`crashlog::ANALYZER_VERSION`] and the dataset hash).
pub const FACTS_VERSION: u32 = 1;

/// The full-plugin limit of the game (0x00–0xFD).
pub const REGULAR_LIMIT: u32 = 254;

/// One frame of the call stack.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FactFrame {
    pub index: u32,
    pub probable: bool,
    pub module: Option<String>,
    pub offset: Option<String>,
    pub al_id: Option<u32>,
    pub al_off: Option<u32>,
    /// Instruction / function text after the address (≤ 300 characters).
    pub text: String,
}

/// What the matcher needs from one log.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Facts {
    pub format: LogFormat,
    pub crash_time: Option<String>,
    pub game_version: Option<String>,
    pub logger_version: Option<String>,
    pub signature: String,
    pub exception: Option<String>,
    /// The exception address (`0x…`), also when it is outside every module.
    pub address: Option<String>,
    pub module: Option<String>,
    pub offset: Option<String>,
    /// Text after the module+offset of the exception line.
    pub detail: Option<String>,
    pub access_kind: Option<String>,
    pub base_register: Option<String>,
    pub base_value: Option<u64>,
    /// Address Library ID (and offset in the function) of the crash address, from the log.
    pub crash_al: Option<(u32, Option<u32>)>,
    /// The first frames of the call stack (≤ 32).
    pub frames: Vec<FactFrame>,
    /// Type names of the relevant objects, registers and stack slots (without `*`).
    pub types: Vec<String>,
    /// Files the log names (objects, registers, stack).
    pub files: Vec<String>,
    /// Strings of registers and stack slots, absolute paths cut to the file name.
    pub texts: Vec<String>,
    /// Scripts of the Papyrus stack traces.
    pub scripts: Vec<String>,
    /// The first actor among the relevant objects (`«Кролик»`).
    pub actor: Option<String>,
    /// `Modified by` chain of that actor (or the first object with one), base masters left out.
    pub modified_by: Vec<String>,
    /// The first mesh the log names.
    pub mesh: Option<String>,
    pub cpp: Option<CppException>,
    pub vm: Option<VmState>,
    pub specs: Option<SystemSpecs>,
    pub plugin_counts: Option<PluginCounts>,
    pub skse_plugin_count: u32,
    pub thread_role: Option<String>,
    /// Fix DLLs / plugins of the dataset's `fixedBy` lists found in the log's `SKSE PLUGINS` /
    /// `PLUGINS`: (lower-case name, version).
    pub fixes_in_log: Vec<(String, Option<String>)>,
}

fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

fn push_unique(v: &mut Vec<String>, s: &str, cap: usize) {
    let s = s.trim();
    if !s.is_empty() && v.len() < cap && !v.iter().any(|x| x.eq_ignore_ascii_case(s)) {
        v.push(s.to_string());
    }
}

/// An absolute path (`X:\…`, `\\server\…`) cut to its file name; other text unchanged.
fn local_text(s: &str) -> String {
    let t = s.trim();
    let b = t.as_bytes();
    let absolute = (b.len() > 2 && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')) || t.starts_with("\\\\");
    if absolute {
        t.rsplit(['\\', '/']).next().unwrap_or("").to_string()
    } else {
        t.chars().take(200).collect()
    }
}

impl Facts {
    /// Facts of a parsed log; `set` gives the fix names to look for.
    pub fn from_log(log: &CrashLog, set: &SignatureSet) -> Facts {
        let mut f = Facts {
            format: log.format,
            crash_time: log.crash_time.clone(),
            game_version: log.game_version.clone(),
            logger_version: log.logger_version.clone(),
            signature: crashlog::signature(log),
            exception: log.exception.clone(),
            address: log.address.clone(),
            module: log.module.clone(),
            offset: log.offset.clone(),
            detail: log.detail.clone(),
            access_kind: log.access.as_ref().and_then(|a| a.kind.clone()),
            base_register: log.access.as_ref().and_then(|a| a.base_register.clone()),
            base_value: log.access.as_ref().and_then(|a| a.base_value),
            cpp: log.cpp.clone(),
            vm: log.vm.clone(),
            specs: log.specs.clone(),
            plugin_counts: crashlog::plugin_counts(log),
            skse_plugin_count: log.skse_plugins.len() as u32,
            thread_role: log.thread_role.clone(),
            ..Facts::default()
        };
        for fr in log.frames.iter().take(32) {
            f.frames.push(FactFrame {
                index: fr.index,
                probable: fr.probable,
                module: fr.module.clone(),
                offset: fr.offset.clone(),
                al_id: fr.al_id,
                al_off: fr.al_off,
                text: fr.detail.chars().take(300).collect(),
            });
        }
        // The crash function's ID: on the exception line (`-> ID+0xOFF`) or on the frame of the
        // same address (Crash Logger 1.x prints it on the frames only).
        f.crash_al = log
            .detail
            .as_deref()
            .and_then(crashlog::al_ref)
            .or_else(|| {
                let (m, off) = (log.module.as_deref()?, log.offset.as_deref()?);
                log.frames
                    .iter()
                    .find(|fr| fr.module.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(m)) && fr.offset.as_deref() == Some(off))
                    .and_then(|fr| fr.al_id.map(|id| (id, fr.al_off)))
            });
        for o in &log.objects {
            push_unique(&mut f.types, o.type_name.trim_end_matches('*'), 400);
            if let Some(p) = &o.path {
                push_unique(&mut f.files, &local_text(p), 200);
            }
            if let Some(n) = &o.name
                && crashlog::is_asset_path(n)
            {
                push_unique(&mut f.files, &local_text(n), 200);
            }
        }
        for s in log.registers.iter().chain(log.stack.iter()) {
            if let Some(t) = &s.type_name {
                push_unique(&mut f.types, t.trim_end_matches('*'), 400);
            }
            if let Some(t) = &s.text {
                push_unique(&mut f.texts, &local_text(t), 300);
            }
            for p in crashlog::slot_paths(s) {
                push_unique(&mut f.files, &local_text(&p), 200);
            }
        }
        for sf in &log.script_frames {
            push_unique(&mut f.scripts, &sf.script, 50);
        }
        // The actor and who edits it last (the background-load rule names them).
        let actor = log
            .objects
            .iter()
            .find(|o| o.type_name.starts_with("Character") || o.type_name.starts_with("Actor"));
        f.actor = actor.and_then(|o| o.name.clone());
        let chain_of = |loc: &str| crashlog::slot_at(log, loc).map(crashlog::modified_by).unwrap_or_default();
        let mut chain = actor.map(|o| chain_of(&o.location)).unwrap_or_default();
        if chain.is_empty() {
            chain = log.objects.iter().map(|o| chain_of(&o.location)).find(|c| !c.is_empty()).unwrap_or_default();
        }
        f.modified_by = chain.into_iter().filter(|p| !crashlog::is_base_plugin(p)).collect();
        f.mesh = log
            .stack
            .iter()
            .chain(log.registers.iter())
            .flat_map(crashlog::slot_paths)
            .chain(log.objects.iter().filter_map(|o| o.path.clone()))
            .find(|p| lower(p).ends_with(".nif"))
            .map(|p| local_text(&p));
        // Fix names of the dataset that the log already lists.
        for e in &set.entries {
            for fx in &e.fixed_by {
                let name = lower(fx.name());
                if f.fixes_in_log.iter().any(|(n, _)| *n == name) {
                    continue;
                }
                let found = match fx {
                    FixDef::Dll { .. } => log
                        .skse_plugins
                        .iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case(&name))
                        .map(|(_, v)| v.clone())
                        .or_else(|| log.modules.iter().any(|m| m.eq_ignore_ascii_case(&name)).then_some(None)),
                    FixDef::Plugin { .. } => log.plugins.iter().any(|p| p.name.eq_ignore_ascii_case(&name)).then_some(None),
                };
                if let Some(v) = found {
                    f.fixes_in_log.push((name, v));
                }
            }
        }
        f
    }

    /// The log has no call stack (cut short while it was written).
    pub fn truncated(&self) -> bool {
        self.frames.is_empty()
    }

    /// The call stack has frames, but none from the probable stack.
    pub fn scan_only(&self) -> bool {
        !self.frames.is_empty() && !self.frames.iter().any(|f| f.probable)
    }

    /// Mod DLLs of the probable stack (lower-case, once each; not the crash module).
    pub fn probable_mod_dlls(&self) -> Vec<String> {
        let crash = self.module.as_deref().map(lower);
        let mut out: Vec<String> = Vec::new();
        for f in self.frames.iter().filter(|f| f.probable) {
            if let Some(m) = &f.module {
                let l = lower(m);
                if is_mod_dll(m) && crash.as_deref() != Some(l.as_str()) && !out.contains(&l) {
                    out.push(l);
                }
            }
        }
        out
    }

    /// Unix seconds of `CRASH TIME` (read as UTC: only differences matter).
    pub fn crash_secs(&self) -> Option<i64> {
        crash_secs(self.crash_time.as_deref()?)
    }
}

/// `2026-10-31 01:01:08` → seconds since 1970 (as UTC).
pub fn crash_secs(t: &str) -> Option<i64> {
    let t = t.trim();
    let (date, time) = t.split_once([' ', 'T'])?;
    let d: Vec<i64> = date.split('-').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let h: Vec<i64> = time.split(':').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let ([y, mo, da], [hh, mi, ss]) = (d.as_slice(), h.as_slice()) else {
        return None;
    };
    // Days from civil (Howard Hinnant).
    let (y, m) = if *mo <= 2 { (y - 1, mo + 9) } else { (*y, mo - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + da - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mi * 60 + ss)
}

/// A mod DLL: not the game, Windows, a driver or the SKSE runtime.
fn is_mod_dll(m: &str) -> bool {
    crashlog::is_mod_module(m) && !crashlog::is_skse_runtime(m)
}

/// `*`-glob, case-insensitive (the pattern is lower-case).
fn glob(pat: &str, s: &str) -> bool {
    let s = lower(s);
    let parts: Vec<&str> = pat.split('*').collect();
    if parts.len() == 1 {
        return s == pat;
    }
    let mut rest = s.as_str();
    for (i, p) in parts.iter().enumerate() {
        if i == 0 {
            match rest.strip_prefix(p) {
                Some(r) => rest = r,
                None => return false,
            }
        } else if i == parts.len() - 1 {
            return rest.ends_with(p);
        } else {
            match rest.find(p) {
                Some(k) => rest = &rest[k + p.len()..],
                None => return false,
            }
        }
    }
    true
}

fn module_matches(p: &ModulePattern, module: Option<&str>, f: &Facts) -> bool {
    match (p, module) {
        (ModulePattern::None, None) => f.address.is_some() && f.format != LogFormat::Unknown,
        (ModulePattern::None, Some(_)) | (_, None) => false,
        (ModulePattern::Glob(g), Some(m)) => glob(g, m),
        (ModulePattern::Game, Some(m)) => crashlog::is_game_module(m),
        (ModulePattern::Mod, Some(m)) => is_mod_dll(m),
        (ModulePattern::Skse, Some(m)) => crashlog::is_skse_runtime(m),
        (ModulePattern::Driver, Some(m)) => crashlog::is_driver_module(m),
        (ModulePattern::System, Some(m)) => crashlog::is_system_module(m),
    }
}

/// `1.6.1170` < `1.6.1130`? Numeric, part by part.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| -> Vec<u64> {
        s.split(['.', '-', ' '])
            .map(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0))
            .collect()
    };
    let (mut x, mut y) = (parts(a), parts(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x.cmp(&y)
}

/// An AE runtime (1.6.x and later) — AE Address Library IDs.
fn is_ae(version: &str) -> bool {
    version_cmp(version, "1.6.0") != std::cmp::Ordering::Less
}

// ---------------------------------------------------------------------------- the context

/// Is a fix enabled now: `None` = no; `Some(version)` = yes (the version when known).
pub type EnabledNow<'a> = dyn Fn(&FixDef) -> Option<Option<String>> + 'a;
/// The mod that provides a DLL (`"dll"`, `X.dll`) or a Data file (`"file"`, `meshes\x.nif`).
pub type ModOf<'a> = dyn Fn(&str, &str) -> Option<String> + 'a;

/// What the app knows besides the log. Everything is optional: [`Context::default`] matches the
/// log alone.
#[derive(Default)]
pub struct Context<'a> {
    /// Mod DLLs (lower-case) that are in the probable stacks of many crashes on this PC
    /// ([`background_dlls`]).
    pub background: &'a [String],
    /// Entry ids matched by other logs of the same signature group (+0.05).
    pub group_hits: &'a [String],
    /// Facts about the build now, not in the log: (name, Russian evidence line), e.g.
    /// `("documents-non-ascii", "папка «Документы» … ")`.
    pub build_facts: &'a [(String, String)],
    /// The build's Address Library for the log's runtime: IDs for a log that prints none.
    pub address_table: Option<&'a AddressTable>,
    /// The explained log is the newest one (per-build findings are shown with it only).
    pub newest: bool,
    /// Is a fix enabled now: `None` = no; `Some(version)` = yes (version when known).
    pub enabled_now: Option<&'a EnabledNow<'a>>,
    /// The mod that provides a DLL (`"dll"`, `X.dll`) or a Data file (`"file"`, `meshes\x.nif`).
    pub mod_of: Option<&'a ModOf<'a>>,
    /// Logs of SKSE plugins on this PC with «fix» in the name and the Address Library IDs they
    /// name: a fact shown next to a crash in the same function, never a claimed fix.
    pub fix_logs: &'a [(String, Vec<u32>)],
}

// ---------------------------------------------------------------------------- the result

/// `CrashAction`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashAction {
    pub kind: String,
    pub label: String,
    pub target: Option<String>,
}

/// A source link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLink {
    pub title: String,
    pub url: String,
}

/// `KnownCrashMatch`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownCrashMatch {
    pub id: String,
    /// `known` | `class`.
    pub tier: String,
    pub title: String,
    pub text: String,
    pub confidence: f64,
    /// `high` | `medium` | `low`.
    pub level: String,
    pub evidence: Vec<String>,
    pub actions: Vec<CrashAction>,
    pub fixed_by: Option<String>,
    pub sources: Vec<SourceLink>,
}

/// What the base says about one log.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Explanation {
    /// `None` = «База этот вылет не знает».
    pub primary: Option<KnownCrashMatch>,
    /// ≤ 2, «также возможно».
    pub alternatives: Vec<KnownCrashMatch>,
    /// «Ещё замечено».
    pub secondary: Vec<KnownCrashMatch>,
    /// Ids of every primary entry that matched (for the repeat bonus of a group).
    pub matched: Vec<String>,
}

/// The label of a confidence.
pub fn level(confidence: f64) -> &'static str {
    if confidence >= 0.8 {
        "high"
    } else if confidence >= 0.55 {
        "medium"
    } else {
        "low"
    }
}

// ---------------------------------------------------------------------------- evaluation

/// What a predicate found.
#[derive(Default, Clone)]
struct Hit {
    evidence: Vec<String>,
    /// A mod DLL the match is about (`{dll}`).
    dll: Option<String>,
    /// Matched through the Address Library function, not the exact offset.
    by_al: bool,
}

impl Hit {
    fn line(s: String) -> Hit {
        Hit { evidence: vec![s], ..Hit::default() }
    }
    fn merge(&mut self, o: Hit) {
        for e in o.evidence {
            if !self.evidence.contains(&e) {
                self.evidence.push(e);
            }
        }
        if self.dll.is_none() {
            self.dll = o.dll;
        }
        self.by_al |= o.by_al;
    }
}

struct Eval<'a, 'c> {
    f: &'a Facts,
    cx: &'a Context<'c>,
    /// The crash function ID (from the log, else translated by the build's Address Library).
    crash_al: Option<(u32, Option<u32>)>,
    /// Frame IDs, translated where the log has none.
    frame_al: Vec<Option<(u32, Option<u32>)>>,
}

/// The Address Library ID of a game address by the build's table: the crash address exactly, a
/// frame below the top as a return address.
fn translate(cx: &Context, module: Option<&str>, offset: Option<&str>, return_address: bool) -> Option<(u32, Option<u32>)> {
    let t = cx.address_table?;
    if !crashlog::is_game_module(module?) {
        return None;
    }
    let off = u64::from_str_radix(offset?, 16).ok()?;
    let found = if return_address { t.id_of_return(off) } else { t.id_of(off) };
    found.map(|(id, d)| (id, Some(d)))
}

fn al_text((id, off): (u32, Option<u32>)) -> String {
    match off {
        Some(o) => format!("{id}+0x{o:X}"),
        None => id.to_string(),
    }
}

/// The function word of a frame text that contains `needle` (`NiSkinPartition::LoadBinary_D422D3)`
/// → `NiSkinPartition::LoadBinary_D422D3`).
fn word_with<'t>(text: &'t str, needle: &str) -> Option<&'t str> {
    let nl = lower(needle);
    text.split(|c: char| c.is_whitespace() || c == '|' || c == '(' || c == ')' || c == ',' || c == '\\')
        .find(|w| lower(w).contains(&nl))
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != ':'))
        .filter(|w| !w.is_empty())
}

impl Eval<'_, '_> {
    fn module_text(&self) -> String {
        match (&self.f.module, &self.f.offset) {
            (Some(m), Some(o)) => format!("{m}+{o}"),
            (Some(m), None) => m.clone(),
            _ => "вне модулей".into(),
        }
    }

    fn eval(&self, p: &Pred) -> Option<Hit> {
        let f = self.f;
        match p {
            Pred::All(list) => {
                let mut hit = Hit::default();
                for x in list {
                    hit.merge(self.eval(x)?);
                }
                Some(hit)
            }
            Pred::Any(list) => list.iter().find_map(|x| self.eval(x)),
            Pred::Not(x) => match self.eval(x) {
                Some(_) => None,
                None => Some(Hit::default()),
            },
            Pred::CrashModule(pats) => {
                let m = f.module.as_deref();
                if !pats.iter().any(|p| module_matches(p, m, f)) {
                    return None;
                }
                let mut h = Hit::line(match m {
                    Some(_) => format!("вылет произошёл в {}", self.module_text()),
                    None => format!(
                        "вылет вне модулей игры (адрес {}){}",
                        f.address.as_deref().unwrap_or("?"),
                        f.frames
                            .iter()
                            .find_map(|fr| Some(format!(", вызов из {}+{}", fr.module.as_deref()?, fr.offset.as_deref()?)))
                            .unwrap_or_default()
                    ),
                });
                h.dll = m.filter(|m| is_mod_dll(m)).map(str::to_string);
                Some(h)
            }
            Pred::CrashAt(c) => self.crash_at(c),
            Pred::Frame(fp) => self.frame(fp),
            Pred::ObjectAny(needles) => {
                let found: Vec<&String> = f
                    .types
                    .iter()
                    .filter(|t| needles.iter().any(|n| t.contains(n.as_str())))
                    .take(2)
                    .collect();
                (!found.is_empty()).then(|| {
                    Hit::line(format!(
                        "в журнале {}: {}",
                        if found.len() == 1 { "объект" } else { "объекты" },
                        found.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                    ))
                })
            }
            Pred::SymbolAny(needles) => {
                let texts = self.symbol_texts();
                needles.iter().find_map(|n| {
                    let t = texts.iter().find(|t| t.contains(n.as_str()))?;
                    let w = word_with(t, n).unwrap_or(n);
                    Some(Hit::line(format!("в стеке вызовов: {w}")))
                })
            }
            Pred::FileAny(needles) => {
                let file = f.files.iter().find(|x| {
                    let l = lower(x);
                    needles.iter().any(|n| l.contains(&lower(n)))
                })?;
                Some(Hit::line(format!("в журнале назван файл {file}")))
            }
            Pred::TextAny(needles) => {
                let t = f.texts.iter().find(|t| {
                    let l = lower(t);
                    needles.iter().any(|n| l.contains(&lower(n)))
                })?;
                let shown: String = t.chars().take(80).collect();
                Some(Hit::line(format!("в регистре или стеке строка «{shown}»")))
            }
            Pred::Cpp(c) => self.cpp(c),
            Pred::Exception(codes) => {
                let e = f.exception.as_deref()?;
                codes
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case(e))
                    .then(|| Hit::line(format!("исключение {e}")))
            }
            Pred::Papyrus { overstressed, frozen, min_stacks } => {
                let vm = f.vm.as_ref()?;
                if overstressed.is_some_and(|o| vm.overstressed != Some(o))
                    || frozen.is_some_and(|z| vm.frozen != Some(z))
                    || min_stacks.is_some_and(|n| vm.running_stacks.is_none_or(|s| s < n))
                {
                    return None;
                }
                let mut parts = Vec::new();
                if let Some(o) = vm.overstressed {
                    parts.push(format!("Overstressed = {o}"));
                }
                if let Some(s) = vm.running_stacks {
                    parts.push(format!("работающих стеков {s}"));
                }
                if vm.frozen == Some(true) {
                    parts.push("Freeze State = kFrozen".into());
                }
                Some(Hit::line(format!("скриптовый движок Papyrus: {}", parts.join(", "))))
            }
            Pred::Memory { ram_at_least, vram_at_least } => {
                let s = f.specs.as_ref()?;
                let mut h = Hit::default();
                if let (Some(min), Some(sh)) = (ram_at_least, s.ram_share())
                    && sh >= *min
                {
                    h.evidence.push(format!(
                        "оперативная память: занято {:.1} из {:.1} ГБ ({:.0} %)",
                        s.ram_used_gb.unwrap_or(0.0),
                        s.ram_total_gb.unwrap_or(0.0),
                        sh * 100.0
                    ));
                }
                if let (Some(min), Some(sh)) = (vram_at_least, s.vram_share())
                    && sh >= *min
                {
                    h.evidence.push(format!(
                        "видеопамять: занято {:.1} из {:.1} ГБ ({:.0} %)",
                        s.vram_used_gb.unwrap_or(0.0),
                        s.vram_total_gb.unwrap_or(0.0),
                        sh * 100.0
                    ));
                }
                (!h.evidence.is_empty()).then_some(h)
            }
            Pred::PluginSlots { regular_at_least } => {
                let c = f.plugin_counts?;
                (c.regular >= *regular_at_least).then(|| {
                    Hit::line(format!("обычных (не лёгких) плагинов {} из {REGULAR_LIMIT} возможных", c.regular))
                })
            }
            Pred::BaseRegister { below, ascii } => {
                let v = f.base_value?;
                let reg = f.base_register.clone().unwrap_or_else(|| "регистр".into());
                if let Some(b) = below
                    && v < *b
                {
                    return Some(Hit::line(format!("базовый регистр {reg} = 0x{v:X}: пустой указатель")));
                }
                if *ascii && let Some(t) = ascii_text(v) {
                    return Some(Hit::line(format!("в регистре {reg} вместо адреса текст «{t}» (0x{v:X})")));
                }
                None
            }
            Pred::GameVersion { below, at_least } => {
                let v = f.game_version.as_deref()?;
                if below.as_deref().is_some_and(|b| version_cmp(v, b) != std::cmp::Ordering::Less)
                    || at_least.as_deref().is_some_and(|a| version_cmp(v, a) == std::cmp::Ordering::Less)
                {
                    return None;
                }
                Some(Hit::line(format!("версия игры {v}")))
            }
            Pred::BuildFact(name) => self
                .cx
                .build_facts
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, ev)| Hit::line(ev.clone())),
            Pred::ThreadRole(needles) => {
                let r = f.thread_role.as_deref()?;
                needles
                    .iter()
                    .any(|n| lower(r).contains(&lower(n)))
                    .then(|| Hit::line(format!("поток: {r}")))
            }
            Pred::ScriptAny(needles) => {
                let s = f.scripts.iter().find(|s| needles.iter().any(|n| lower(s).contains(&lower(n))))?;
                Some(Hit::line(format!("скрипт в стеке Papyrus: {s}")))
            }
        }
    }

    /// The crash function text: the exception detail and the first probable frames.
    fn symbol_texts(&self) -> Vec<&str> {
        let mut v: Vec<&str> = Vec::new();
        if let Some(d) = &self.f.detail {
            v.push(d);
        }
        v.extend(self.f.frames.iter().filter(|fr| fr.probable).take(4).map(|fr| fr.text.as_str()));
        v
    }

    fn crash_at(&self, c: &CrashAt) -> Option<Hit> {
        let f = self.f;
        let m = f.module.as_deref()?;
        if let Some(p) = &c.module
            && !module_matches(p, Some(m), f)
        {
            return None;
        }
        // The exact offset of this runtime.
        if let (Some(v), Some(off)) = (f.game_version.as_deref(), f.offset.as_deref())
            && c.offsets.iter().any(|(rt, o)| version_cmp(rt, v) == std::cmp::Ordering::Equal && o == off)
        {
            return Some(Hit::line(format!("точный адрес известного вылета: {m}+{off} (игра {v})")));
        }
        // The Address Library function: AE IDs on 1.6.x, SE IDs on 1.5.x.
        let (id, off) = self.crash_al?;
        let want = match f.game_version.as_deref() {
            Some(v) if is_ae(v) => c.ae,
            Some(_) => c.se,
            None => c.ae.filter(|a| a.0 == id).or(c.se),
        }?;
        if want.0 != id || want.1.is_some_and(|w| off != Some(w)) {
            return None;
        }
        Some(Hit {
            evidence: vec![format!(
                "функция игры с известным вылетом: {} (Address Library ID {})",
                self.module_text(),
                al_text((id, off))
            )],
            by_al: true,
            dll: None,
        })
    }

    fn frame(&self, fp: &FramePred) -> Option<Hit> {
        for (k, fr) in self.f.frames.iter().enumerate() {
            if fr.index >= fp.top || (fp.probable && !fr.probable) {
                continue;
            }
            let m = fr.module.as_deref();
            if !fp.module.is_empty() && !fp.module.iter().any(|p| module_matches(p, m, self.f)) {
                continue;
            }
            if fp.not_background
                && m.is_some_and(|m| is_mod_dll(m) && self.cx.background.iter().any(|b| b.eq_ignore_ascii_case(m)))
            {
                continue;
            }
            let al = self.frame_al.get(k).copied().flatten();
            if !fp.al.is_empty() && !al.is_some_and(|(id, _)| fp.al.contains(&id)) {
                continue;
            }
            if !fp.symbol.is_empty() && !fp.symbol.iter().any(|s| fr.text.contains(s.as_str())) {
                continue;
            }
            let place = match (m, fr.offset.as_deref()) {
                (Some(m), Some(o)) => format!("{m}+{o}"),
                _ => "вне модулей".into(),
            };
            let id = al.map(|a| format!(" (ID {})", al_text(a))).unwrap_or_default();
            let kind = if fr.probable { "вероятном стеке вызовов" } else { "просмотре стека" };
            return Some(Hit {
                evidence: vec![format!("в {kind}, строка {}: {place}{id}", fr.index)],
                dll: m.filter(|m| is_mod_dll(m)).map(str::to_string),
                by_al: false,
            });
        }
        None
    }

    fn cpp(&self, c: &CppPred) -> Option<Hit> {
        let x = self.f.cpp.as_ref()?;
        let ty = x.type_name.as_deref().unwrap_or("");
        if !c.type_any.is_empty() && !c.type_any.iter().any(|t| ty.contains(t.as_str())) {
            return None;
        }
        let thrower = x.thrower.as_deref();
        if !c.thrower.is_empty() && !c.thrower.iter().any(|p| module_matches(p, thrower, self.f)) {
            return None;
        }
        let info = x.info.as_deref().unwrap_or("");
        if !c.info_any.is_empty() && !c.info_any.iter().any(|i| lower(info).contains(&lower(i))) {
            return None;
        }
        let mut line = format!("исключение C++ {}", if ty.is_empty() { "без типа" } else { ty });
        if let Some(t) = thrower {
            line.push_str(&format!(", выброшено в {t}"));
        }
        Some(Hit {
            evidence: vec![line],
            dll: thrower.filter(|t| is_mod_dll(t)).map(str::to_string),
            by_al: false,
        })
    }
}

/// `0x7361636f` → `ocas` when every non-zero byte is printable ASCII (≥ 3 of them): text where a
/// pointer should be.
fn ascii_text(v: u64) -> Option<String> {
    let bytes: Vec<u8> = v.to_le_bytes().into_iter().take_while(|b| *b != 0).collect();
    if bytes.len() < 3 || v.checked_shr(bytes.len() as u32 * 8).unwrap_or(0) != 0 {
        return None;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || b" _-.:/\\".contains(b))
        .then(|| bytes.iter().map(|b| *b as char).collect())
}

// ---------------------------------------------------------------------------- placeholders

/// Values of the placeholders for one match.
fn placeholders(f: &Facts, hit: &Hit, cx: &Context, crash_al: Option<(u32, Option<u32>)>) -> HashMap<&'static str, String> {
    let mut m: HashMap<&'static str, String> = HashMap::new();
    let mut put = |k: &'static str, v: Option<String>| {
        if let Some(v) = v.filter(|v| !v.trim().is_empty()) {
            m.insert(k, v);
        }
    };
    let dll = hit.dll.clone().or_else(|| f.module.clone().filter(|x| is_mod_dll(x)));
    put("actor", f.actor.clone());
    put("mesh", f.mesh.as_deref().map(|x| x.trim_start_matches("data\\").trim_start_matches("DATA\\").to_string()));
    put("mesh_path", f.mesh.as_deref().and_then(crashlog::asset_lookup));
    put("dll", dll.clone());
    put("dll_path", dll.as_deref().map(|d| format!("SKSE\\Plugins\\{d}")));
    put("module", f.module.clone());
    put("thrower", f.cpp.as_ref().and_then(|c| c.thrower.clone()));
    put("cpp_type", f.cpp.as_ref().and_then(|c| c.type_name.clone()));
    put("stacks", f.vm.as_ref().and_then(|v| v.running_stacks).map(|n| n.to_string()));
    put("function", crash_al.map(al_text));
    put("modified_by", (!f.modified_by.is_empty()).then(|| f.modified_by.join(" → ")));
    put("plugin", f.modified_by.last().cloned());
    put("script", f.scripts.first().cloned());
    put("regular", f.plugin_counts.map(|c| c.regular.to_string()));
    if let Some(s) = &f.specs {
        put("ram", s.ram_share().map(|x| format!("{:.0} %", x * 100.0)));
        put("vram", s.vram_share().map(|x| format!("{:.0} %", x * 100.0)));
    }
    let mod_name = cx.mod_of.and_then(|resolve| {
        dll.as_deref()
            .and_then(|d| resolve("dll", d))
            .or_else(|| f.mesh.as_deref().and_then(crashlog::asset_lookup).and_then(|p| resolve("file", &p)))
    });
    put("mod", mod_name);
    m
}

/// Fills `{name}`s; `None` when one cannot be filled.
fn fill(s: &str, vals: &HashMap<&'static str, String>) -> Option<String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('{') {
        let Some(b) = rest[a..].find('}') else { break };
        let key = &rest[a + 1..a + b];
        out.push_str(&rest[..a]);
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            out.push_str(&rest[a..=a + b]);
        } else {
            out.push_str(vals.get(key)?);
        }
        rest = &rest[a + b + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Sentences of a text (split after `.`, `!`, `?` followed by a space).
fn sentences(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let b: Vec<(usize, char)> = s.char_indices().collect();
    for (k, (i, c)) in b.iter().enumerate() {
        if matches!(c, '.' | '!' | '?') && b.get(k + 1).is_some_and(|(_, n)| n.is_whitespace()) {
            let end = i + c.len_utf8();
            out.push(s[start..end].trim());
            start = end;
        }
    }
    if start < s.len() && !s[start..].trim().is_empty() {
        out.push(s[start..].trim());
    }
    out
}

/// The text with its placeholders filled; a sentence with an unfilled one is dropped.
pub fn fill_text(text: &str, vals: &HashMap<&'static str, String>) -> String {
    sentences(text)
        .into_iter()
        .filter_map(|s| fill(s, vals))
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------- matching

/// Explains one log with the checked entries of `set`.
pub fn explain(f: &Facts, set: &SignatureSet, cx: &Context) -> Explanation {
    let crash_al = f.crash_al.or_else(|| translate(cx, f.module.as_deref(), f.offset.as_deref(), false));
    let frame_al = f
        .frames
        .iter()
        .map(|fr| {
            fr.al_id.map(|id| (id, fr.al_off)).or_else(|| {
                // The crash frame is the faulting address itself; the others are return addresses.
                let at_crash = fr.module == f.module && fr.offset == f.offset;
                translate(cx, fr.module.as_deref(), fr.offset.as_deref(), !at_crash)
            })
        })
        .collect();
    let ev = Eval { f, cx, crash_al, frame_al };
    let mut matches: Vec<(usize, &Signature, Hit)> = Vec::new();
    if f.format != LogFormat::Unknown {
        for (i, e) in set.entries.iter().enumerate() {
            if e.per_build && !cx.newest {
                continue;
            }
            if let Some(h) = ev.eval(&e.when) {
                matches.push((i, e, h));
            }
        }
    }
    // An entry that supersedes another one drops it.
    let superseded: HashSet<&str> = matches
        .iter()
        .flat_map(|(_, e, _)| e.supersedes.iter().map(String::as_str))
        .collect();
    matches.retain(|(_, e, _)| !superseded.contains(e.id.as_str()));

    let mut primaries: Vec<(usize, KnownCrashMatch, &Signature)> = Vec::new();
    let mut secondary = Vec::new();
    let mut matched = Vec::new();
    for (i, e, h) in matches {
        let mut score = e.specificity;
        if f.truncated() {
            score *= 0.85;
        } else if f.scan_only() {
            score *= 0.9;
        }
        if h.by_al
            && let (Some(rt), Some(v)) = (e.runtime.as_deref(), f.game_version.as_deref())
            && version_cmp(rt, v) != std::cmp::Ordering::Equal
        {
            score *= 0.9;
        }
        if e.kind == Kind::Primary && cx.group_hits.contains(&e.id) {
            // A repeat confirms the signature, not the cause: the bonus stays inside the label
            // the entry already has («вероятно» never turns into «уверенно» by repetition).
            let cap = if score >= 0.8 {
                0.97
            } else if score >= 0.55 {
                0.79
            } else {
                0.54
            };
            score = (score + 0.05).min(cap).max(score);
        }
        let score = round2(score);
        let m = build_match(e, &h, f, cx, crash_al, score);
        match e.kind {
            Kind::Primary => {
                matched.push(e.id.clone());
                primaries.push((i, m, e));
            }
            Kind::Secondary => secondary.push(m),
        }
    }
    primaries.sort_by(|a, b| {
        b.1.confidence
            .partial_cmp(&a.1.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| (a.2.tier == Tier::Class).cmp(&(b.2.tier == Tier::Class)))
            .then_with(|| b.2.specificity.partial_cmp(&a.2.specificity).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.0.cmp(&b.0))
    });
    let mut it = primaries.into_iter().map(|(_, m, _)| m);
    let mut primary = it.next();
    let alternatives: Vec<KnownCrashMatch> = it.filter(|m| m.confidence >= 0.55).take(2).collect();
    // DLLs near the top that are only background on this PC: said once, under the answer.
    if let Some(p) = primary.as_mut() {
        let bg: Vec<String> = f
            .frames
            .iter()
            .filter(|fr| fr.probable && fr.index < 4)
            .filter_map(|fr| fr.module.clone())
            .filter(|m| cx.background.iter().any(|b| b.eq_ignore_ascii_case(m)))
            .fold(Vec::new(), |mut acc, m| {
                if !acc.contains(&m) {
                    acc.push(m);
                }
                acc
            });
        for m in bg {
            p.evidence.push(format!("{m} часто в стеке у всех ваших вылетов — скорее фон, а не причина"));
        }
        // An SKSE plugin log of this PC names the crash function: a fact, not a claimed fix.
        if let Some((id, _)) = crash_al {
            for (log, ids) in cx.fix_logs {
                if ids.contains(&id) {
                    p.evidence.push(format!(
                        "в журнале {log} на этом ПК упомянута та же функция игры (ID {id}) — это наблюдение, а не подтверждённое исправление"
                    ));
                }
            }
        }
    }
    Explanation { primary, alternatives, secondary, matched }
}

/// Two decimals of the exact value (`0.7 × 0.85` = 0.594999… → 0.59, as the design note's table
/// has it; `× 100` and `round` would give 0.60).
fn round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap_or(x)
}

fn build_match(e: &Signature, h: &Hit, f: &Facts, cx: &Context, crash_al: Option<(u32, Option<u32>)>, score: f64) -> KnownCrashMatch {
    let vals = placeholders(f, h, cx, crash_al);
    let title = fill(&e.title, &vals).unwrap_or_else(|| e.title.replace(['{', '}'], ""));
    let text = fill_text(&e.text, &vals);
    let actions = e
        .actions
        .iter()
        .filter_map(|a| {
            let label = fill(&a.label, &vals)?;
            let target = match &a.target {
                Some(t) => Some(fill(t, &vals)?),
                None => None,
            };
            Some(CrashAction { kind: a.kind.to_string(), label, target })
        })
        .collect();
    let fixed_by = fixed_by(e, f, cx);
    KnownCrashMatch {
        id: e.id.clone(),
        tier: e.tier.name().to_string(),
        title,
        text,
        confidence: score,
        level: level(score).to_string(),
        evidence: h.evidence.clone(),
        actions,
        fixed_by,
        sources: e.sources.iter().map(|s| SourceLink { title: s.title.clone(), url: s.url.clone() }).collect(),
    }
}

/// «похоже, уже исправлено: после этого вылета включён X»: a listed fix is enabled now and the
/// log does not have it (or has an older version than the fixing one).
fn fixed_by(e: &Signature, f: &Facts, cx: &Context) -> Option<String> {
    let enabled = cx.enabled_now?;
    for fx in &e.fixed_by {
        let Some(now) = enabled(fx) else { continue };
        let in_log = f.fixes_in_log.iter().find(|(n, _)| n.eq_ignore_ascii_case(fx.name()));
        let fixed = match (fx, in_log) {
            (_, None) => true,
            (FixDef::Dll { min_version: Some(min), .. }, Some((_, old))) => {
                let old_ok = old.as_deref().is_some_and(|o| version_cmp(o, min) != std::cmp::Ordering::Less);
                let now_ok = now.as_deref().is_some_and(|n| version_cmp(n, min) != std::cmp::Ordering::Less);
                !old_ok && now_ok
            }
            _ => false,
        };
        if fixed {
            let what = match (fx, now.as_deref()) {
                (FixDef::Dll { .. }, Some(v)) => format!("{} {v}", fx.name()),
                _ => fx.name().to_string(),
            };
            return Some(format!("похоже, уже исправлено: после этого вылета в сборке включён {what}"));
        }
    }
    None
}

// ---------------------------------------------------------------------------- all logs

/// Mod DLLs that are background on this PC: in the probable stacks (not as the crash module) of
/// at least a quarter of the crash logs, across at least three different signatures, out of at
/// least four logs. Such a DLL hooks a common game loop; near the top of a stack it is not a
/// suspect (design note §2.7, step 4).
pub fn background_dlls(logs: &[&Facts]) -> Vec<String> {
    if logs.len() < 4 {
        return Vec::new();
    }
    let mut per: HashMap<String, (usize, HashSet<&str>)> = HashMap::new();
    for f in logs {
        for d in f.probable_mod_dlls() {
            let e = per.entry(d).or_default();
            e.0 += 1;
            e.1.insert(f.signature.as_str());
        }
    }
    let mut out: Vec<String> = per
        .into_iter()
        .filter(|(_, (n, sigs))| *n * 4 >= logs.len() && sigs.len() >= 3)
        .map(|(d, _)| d)
        .collect();
    out.sort();
    out
}

/// Logs ≤ 2 s apart are one event: each later log → the first log of its chain.
pub fn same_events(logs: &[(String, i64)]) -> HashMap<String, String> {
    let mut v: Vec<&(String, i64)> = logs.iter().collect();
    v.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    let mut out = HashMap::new();
    let mut first: Option<&str> = None;
    let mut prev: Option<i64> = None;
    for (id, t) in v {
        match prev {
            Some(p) if t - p <= 2 => {
                out.insert(id.clone(), first.unwrap_or(id).to_string());
            }
            _ => first = Some(id),
        }
        prev = Some(*t);
    }
    out
}

#[cfg(test)]
mod tests;
