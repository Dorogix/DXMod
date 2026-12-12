//! «База известных вылетов»: the dataset `data/crash-signatures.json` (design note §2.3) and its
//! predicate vocabulary. The predicates are a small fixed set in code; the entries are data.
//!
//! The loader only (matching is [`crate::crash_explain`]):
//! - the file may be absent (built without it, see `build.rs`): an empty base, nothing fails;
//! - it is read leniently, entry by entry: an entry that does not read (an unknown predicate, no
//!   title, a bad specificity, …) is skipped and named in [`SignatureSet::rejected`];
//! - **an entry with `checked: null`** (or missing, or without a date) **is ignored as a whole**,
//!   counted in [`SignatureSet::unchecked`] and named in `rejected`, so the app logs it: the base
//!   explains a crash only with fact-checked entries;
//! - an entry with `"dropped": true` (the fact check removed it) is ignored and counted in
//!   [`SignatureSet::dropped`];
//! - unknown fields are ignored; an action of an unknown kind is dropped (and named).
//!
//! The dataset's [`SignatureSet::hash`] (FNV-1a of the file) and `version` go into the cache key of
//! the app's explanations, so a dataset update recomputes them.
//!
//! ## `when`: the predicate tree
//!
//! `{"all": [..]}`, `{"any": [..]}`, `{"not": {..}}` and these leaves (each one key):
//!
//! | Key | Value | Holds when |
//! |---|---|---|
//! | `crashModule` | pattern or list | the crash module matches (see [`ModulePattern`]) |
//! | `crashAt` | `{module, ae: {id, off}, se: {id, off}, offsets: {"1.6.1170": "02B789A"}}` | the exact address of a runtime, or the Address Library function (AE IDs on 1.6.x, SE IDs on 1.5.x) |
//! | `frame` | `{module, top, probable, notBackground, al, symbol}` | a frame among the first `top` (by index) matches |
//! | `objectAny` | list | a type name in the relevant objects, registers or stack contains one |
//! | `symbolAny` | list | the crash function text (exception detail, first probable frames) contains one |
//! | `fileAny` | list | a file named in the log ends with / contains one (`.nif`) |
//! | `textAny` | list | a string in a register or stack slot contains one (case-insensitive) |
//! | `cppException` | `{type, thrower, info}` | the `C++ EXCEPTION` section matches |
//! | `exception` | list | the exception code is one of them |
//! | `papyrus` | `{overstressed, frozen, minStacks}` | Crash Logger's VM block matches |
//! | `memory` | `{ramAtLeast, vramAtLeast}` | RAM or VRAM in use is at least that share |
//! | `pluginSlots` | `{regularAtLeast}` | the log's regular (full) plugins |
//! | `baseRegister` | `{below}` or `{ascii: true}` | the access violation's base register |
//! | `gameVersion` | `{below, atLeast}` | the runtime of the log |
//! | `buildFact` | name | the app found that fact in the build (not in the log) |
//! | `threadRole` | list | the crashing thread's likely role contains one |
//! | `scriptAny` | list | a Papyrus stack trace names one of these scripts |

use std::sync::OnceLock;

use serde_json::{Map, Value};

include!(concat!(env!("OUT_DIR"), "/crash_signatures_data.rs"));

/// `known`: an exact known crash; `class`: a crash class recognised by its mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Known,
    Class,
}

impl Tier {
    pub fn name(self) -> &'static str {
        match self {
            Tier::Known => "known",
            Tier::Class => "class",
        }
    }
}

/// `primary`: a cause; `secondary`: a finding shown under the answer, never as the cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
}

/// `CrashActionKind` of the contract.
pub const ACTION_KINDS: [&str; 15] = [
    "hunt",
    "save-doctor",
    "pulse",
    "preflight",
    "rebuild-pandora",
    "rebuild-bodyslide",
    "show-mod",
    "vdata",
    "ini",
    "keymap",
    "try-on-without",
    "update-mod",
    "reinstall-mod",
    "folders",
    "open-url",
];

/// A «что сделать в DXMod» button: `target` may hold a placeholder (`{mod}`, `{mesh_path}`,
/// `{dll_path}`) or a literal (`General|sLanguage`, a URL).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionDef {
    pub kind: &'static str,
    pub label: String,
    pub target: Option<String>,
}

/// A fix that, when enabled now and absent from the crash log, makes the crash look fixed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixDef {
    /// An SKSE plugin DLL, optionally from a version on.
    Dll { name: String, min_version: Option<String> },
    /// A plugin (`.esp` / `.esm` / `.esl`).
    Plugin { name: String },
}

impl FixDef {
    pub fn name(&self) -> &str {
        match self {
            FixDef::Dll { name, .. } | FixDef::Plugin { name } => name,
        }
    }
}

/// A source of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub title: String,
    pub url: String,
}

/// A crash-module pattern: `SkyrimSE.exe`, `skse64_*.dll` (`*` = any text, case-insensitive), or
/// a class: `$game` (the game exe), `$mod` (a mod DLL: not the game, Windows, a driver or the SKSE
/// runtime), `$skse` (the SKSE runtime), `$driver`, `$system`, `$none` (outside every module).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModulePattern {
    Glob(String),
    Game,
    Mod,
    Skse,
    Driver,
    System,
    None,
}

impl ModulePattern {
    fn parse(s: &str) -> Result<ModulePattern, String> {
        let t = s.trim();
        Ok(match t {
            "$game" => ModulePattern::Game,
            "$mod" => ModulePattern::Mod,
            "$skse" => ModulePattern::Skse,
            "$driver" => ModulePattern::Driver,
            "$system" => ModulePattern::System,
            "$none" => ModulePattern::None,
            _ if t.starts_with('$') => return Err(format!("unknown module class {t}")),
            "" => return Err("empty module pattern".into()),
            _ => ModulePattern::Glob(t.to_ascii_lowercase()),
        })
    }
}

/// `crashAt`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CrashAt {
    pub module: Option<ModulePattern>,
    /// Address Library function on AE (1.6.x): (ID, offset inside the function).
    pub ae: Option<(u32, Option<u32>)>,
    /// The same function on SE (1.5.x).
    pub se: Option<(u32, Option<u32>)>,
    /// Exact offsets per runtime (`1.6.1170` → `02B789A`).
    pub offsets: Vec<(String, String)>,
}

/// `frame`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FramePred {
    pub module: Vec<ModulePattern>,
    /// Frames with an index below this (default 4: frames 0–3).
    pub top: u32,
    /// Only `[P]` frames (default true).
    pub probable: bool,
    /// Skip DLLs that are in the stacks of most crashes on this PC (default true).
    pub not_background: bool,
    /// The frame's Address Library ID is one of these.
    pub al: Vec<u32>,
    /// The frame's text contains one of these.
    pub symbol: Vec<String>,
}

/// `cppException`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CppPred {
    pub type_any: Vec<String>,
    pub thrower: Vec<ModulePattern>,
    pub info_any: Vec<String>,
}

/// One predicate.
#[derive(Debug, Clone, PartialEq)]
pub enum Pred {
    All(Vec<Pred>),
    Any(Vec<Pred>),
    Not(Box<Pred>),
    CrashModule(Vec<ModulePattern>),
    CrashAt(CrashAt),
    Frame(FramePred),
    ObjectAny(Vec<String>),
    SymbolAny(Vec<String>),
    FileAny(Vec<String>),
    TextAny(Vec<String>),
    Cpp(CppPred),
    Exception(Vec<String>),
    Papyrus {
        overstressed: Option<bool>,
        frozen: Option<bool>,
        min_stacks: Option<u32>,
    },
    Memory {
        ram_at_least: Option<f64>,
        vram_at_least: Option<f64>,
    },
    PluginSlots {
        regular_at_least: u32,
    },
    BaseRegister {
        below: Option<u64>,
        ascii: bool,
    },
    GameVersion {
        below: Option<String>,
        at_least: Option<String>,
    },
    BuildFact(String),
    ThreadRole(Vec<String>),
    ScriptAny(Vec<String>),
}

/// One entry of the dataset.
#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    pub id: String,
    pub tier: Tier,
    pub kind: Kind,
    /// 0..1: how specific the signature is (the score before the log's quality factors).
    pub specificity: f64,
    pub when: Pred,
    /// Russian.
    pub title: String,
    /// Russian, with placeholders (`{actor}`, `{mesh}`, `{dll}`, `{mod}`, `{stacks}`, …).
    pub text: String,
    pub actions: Vec<ActionDef>,
    pub fixed_by: Vec<FixDef>,
    pub sources: Vec<Source>,
    /// Entries this one makes redundant when both match (`plugin-dll-crash` under `ostim-dll`).
    pub supersedes: Vec<String>,
    /// The runtime an exact (`crashAt`) entry was checked on: an AL match on another runtime
    /// scores ×0.9.
    pub runtime: Option<String>,
    /// A finding about the whole build (plugin slots): shown with the newest crash only.
    pub per_build: bool,
    /// ISO date of the fact check.
    pub checked_on: Option<String>,
}

/// The loaded dataset.
#[derive(Debug, Clone, Default)]
pub struct SignatureSet {
    pub version: u64,
    /// FNV-1a 64 of the dataset text, hex (`""` without a dataset).
    pub hash: String,
    /// Checked entries, in file order.
    pub entries: Vec<Signature>,
    /// Entries that were not taken, with why (English, for the log).
    pub rejected: Vec<String>,
    /// Of them: entries waiting for the fact check (`checked: null`).
    pub unchecked: usize,
    /// Entries the fact check dropped.
    pub dropped: usize,
    /// The file did not read at all (English, for the log).
    pub error: Option<String>,
}

impl SignatureSet {
    pub fn get(&self, id: &str) -> Option<&Signature> {
        self.entries.iter().find(|e| e.id == id)
    }
}

/// FNV-1a 64 of `s`, as 16 hex digits.
pub fn fnv_hex(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    format!("{h:016x}")
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A string or a list of strings.
fn strings(v: &Value) -> Result<Vec<String>, String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Ok(vec![s.trim().to_string()]),
        Value::Array(a) if !a.is_empty() => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "a list of non-empty strings expected".to_string())
            })
            .collect(),
        _ => Err("a string or a list of strings expected".into()),
    }
}

fn modules(v: &Value) -> Result<Vec<ModulePattern>, String> {
    strings(v)?.iter().map(|s| ModulePattern::parse(s)).collect()
}

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|f: &f64| f.is_finite())
}

fn uint(v: Option<&Value>) -> Result<Option<u64>, String> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_u64().map(Some).ok_or_else(|| format!("{n} is not a whole number")),
        Some(Value::String(s)) => {
            let t = s.trim();
            let r = match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                Some(h) => u64::from_str_radix(h, 16),
                None => t.parse(),
            };
            r.map(Some).map_err(|_| format!("{t} is not a number"))
        }
        Some(other) => Err(format!("{other} is not a number")),
    }
}

/// `{"id": 18978, "off": "0x5A"}` (`off` may be null).
fn al(v: Option<&Value>) -> Result<Option<(u32, Option<u32>)>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let o = v.as_object().ok_or("an {id, off} object expected")?;
    let id = uint(o.get("id"))?.ok_or("no id")?;
    let off = uint(o.get("off"))?;
    let id = u32::try_from(id).map_err(|_| "id too big".to_string())?;
    if id == 0 {
        // The design note's template uses 0 for «not known yet».
        return Ok(None);
    }
    Ok(Some((id, off.and_then(|o| u32::try_from(o).ok()))))
}

fn bool_of(o: &Map<String, Value>, key: &str) -> Result<Option<bool>, String> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(other) => Err(format!("{key}: {other} is not true/false")),
    }
}

/// A predicate object (one key).
fn pred(v: &Value) -> Result<Pred, String> {
    let o = v.as_object().ok_or("a predicate must be an object")?;
    if o.len() != 1 {
        return Err(format!("a predicate needs exactly one key, has {}", o.len()));
    }
    let (k, v) = o.iter().next().ok_or("empty predicate")?;
    let list = |v: &Value| -> Result<Vec<Pred>, String> {
        let a = v.as_array().filter(|a| !a.is_empty()).ok_or(format!("{k}: a non-empty list expected"))?;
        a.iter().map(pred).collect()
    };
    let obj = |v: &Value| -> Result<Map<String, Value>, String> {
        v.as_object().cloned().ok_or(format!("{k}: an object expected"))
    };
    Ok(match k.as_str() {
        "all" => Pred::All(list(v)?),
        "any" => Pred::Any(list(v)?),
        "not" => Pred::Not(Box::new(pred(v)?)),
        "crashModule" => Pred::CrashModule(modules(v)?),
        "crashAt" => {
            let o = obj(v)?;
            let offsets = match o.get("offsets") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Object(m)) => m
                    .iter()
                    .map(|(rt, off)| {
                        let off = off.as_str().ok_or(format!("crashAt.offsets.{rt}: a hex string expected"))?;
                        Ok((rt.trim().to_string(), crate::crashlog::norm_offset(off)))
                    })
                    .collect::<Result<_, String>>()?,
                Some(_) => return Err("crashAt.offsets: an object expected".into()),
            };
            let c = CrashAt {
                module: o.get("module").map(|m| m.as_str().ok_or("crashAt.module: a string expected")).transpose()?.map(ModulePattern::parse).transpose()?,
                ae: al(o.get("ae"))?,
                se: al(o.get("se"))?,
                offsets,
            };
            if c.ae.is_none() && c.se.is_none() && c.offsets.is_empty() {
                return Err("crashAt: no ae / se function and no offsets".into());
            }
            Pred::CrashAt(c)
        }
        "frame" => {
            let o = obj(v)?;
            let f = FramePred {
                module: o.get("module").map(modules).transpose()?.unwrap_or_default(),
                top: uint(o.get("top"))?.map_or(4, |t| t.clamp(1, 64) as u32),
                probable: bool_of(&o, "probable")?.unwrap_or(true),
                not_background: bool_of(&o, "notBackground")?.unwrap_or(true),
                al: match o.get("al") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(Value::Array(a)) => a
                        .iter()
                        .map(|x| x.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or("frame.al: IDs expected".to_string()))
                        .collect::<Result<_, _>>()?,
                    Some(_) => return Err("frame.al: a list expected".into()),
                },
                symbol: o.get("symbol").map(strings).transpose()?.unwrap_or_default(),
            };
            if f.module.is_empty() && f.al.is_empty() && f.symbol.is_empty() {
                return Err("frame: needs module, al or symbol".into());
            }
            Pred::Frame(f)
        }
        "objectAny" => Pred::ObjectAny(strings(v)?),
        "symbolAny" => Pred::SymbolAny(strings(v)?),
        "fileAny" => Pred::FileAny(strings(v)?),
        "textAny" => Pred::TextAny(strings(v)?),
        "cppException" => {
            let o = obj(v)?;
            let c = CppPred {
                type_any: o.get("type").map(strings).transpose()?.unwrap_or_default(),
                thrower: o.get("thrower").map(modules).transpose()?.unwrap_or_default(),
                info_any: o.get("info").map(strings).transpose()?.unwrap_or_default(),
            };
            Pred::Cpp(c)
        }
        "exception" => Pred::Exception(strings(v)?),
        "papyrus" => {
            let o = obj(v)?;
            let p = Pred::Papyrus {
                overstressed: bool_of(&o, "overstressed")?,
                frozen: bool_of(&o, "frozen")?,
                min_stacks: uint(o.get("minStacks"))?.map(|n| n.min(u64::from(u32::MAX)) as u32),
            };
            if matches!(p, Pred::Papyrus { overstressed: None, frozen: None, min_stacks: None }) {
                return Err("papyrus: nothing to check".into());
            }
            p
        }
        "memory" => {
            let o = obj(v)?;
            let (r, vr) = (num(o.get("ramAtLeast")), num(o.get("vramAtLeast")));
            if r.is_none() && vr.is_none() {
                return Err("memory: ramAtLeast or vramAtLeast needed".into());
            }
            Pred::Memory { ram_at_least: r, vram_at_least: vr }
        }
        "pluginSlots" => {
            let o = obj(v)?;
            let n = uint(o.get("regularAtLeast"))?.ok_or("pluginSlots: regularAtLeast needed")?;
            Pred::PluginSlots { regular_at_least: n.min(255) as u32 }
        }
        "baseRegister" => {
            let o = obj(v)?;
            let below = uint(o.get("below"))?;
            let ascii = bool_of(&o, "ascii")?.unwrap_or(false);
            if below.is_none() && !ascii {
                return Err("baseRegister: below or ascii needed".into());
            }
            Pred::BaseRegister { below, ascii }
        }
        "gameVersion" => {
            let o = obj(v)?;
            let (below, at_least) = (text(o.get("below")), text(o.get("atLeast")));
            if below.is_none() && at_least.is_none() {
                return Err("gameVersion: below or atLeast needed".into());
            }
            Pred::GameVersion { below, at_least }
        }
        "buildFact" => Pred::BuildFact(v.as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or("buildFact: a name expected")?.to_string()),
        "threadRole" => Pred::ThreadRole(strings(v)?),
        "scriptAny" => Pred::ScriptAny(strings(v)?),
        other => return Err(format!("unknown predicate {other}")),
    })
}

/// The check date of `checked` (an object with `on`, or a date string).
fn checked_on(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Object(o) => text(o.get("on")).or_else(|| text(o.get("date"))),
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        _ => None,
    }
}

enum Reject {
    Unchecked(String),
    Dropped(String),
    Broken(String),
}

fn entry(v: &Value, trust_unchecked: bool, notes: &mut Vec<String>) -> Result<Signature, Reject> {
    let o = v.as_object().ok_or(Reject::Broken("not an object".into()))?;
    let id = text(o.get("id")).ok_or(Reject::Broken("no id".into()))?;
    let broken = |e: String| Reject::Broken(format!("{id}: {e}"));
    if o.get("dropped").and_then(Value::as_bool) == Some(true) {
        return Err(Reject::Dropped(format!("{id}: dropped by the fact check")));
    }
    let tier = match text(o.get("tier")).as_deref() {
        Some("known") => Tier::Known,
        Some("class") => Tier::Class,
        // The design note's catalog writes a secondary finding's tier as «secondary».
        Some("secondary") => Tier::Class,
        other => return Err(broken(format!("tier {other:?}"))),
    };
    let kind = match (text(o.get("kind")).as_deref(), text(o.get("tier")).as_deref()) {
        (Some("secondary"), _) | (None, Some("secondary")) => Kind::Secondary,
        (Some("primary") | None, _) => Kind::Primary,
        (Some(other), _) => return Err(broken(format!("kind {other}"))),
    };
    let specificity = num(o.get("specificity")).ok_or_else(|| broken("no specificity".into()))?;
    if !(0.0..=1.0).contains(&specificity) {
        return Err(broken(format!("specificity {specificity} is outside 0..1")));
    }
    let when = pred(o.get("when").ok_or_else(|| broken("no when".into()))?).map_err(broken)?;
    let title = text(o.get("title")).ok_or_else(|| broken("no title".into()))?;
    let body = text(o.get("text")).ok_or_else(|| broken("no text".into()))?;
    let mut actions = Vec::new();
    for a in o.get("actions").and_then(Value::as_array).into_iter().flatten() {
        let k = text(a.get("do")).unwrap_or_default();
        let Some(kind) = ACTION_KINDS.iter().find(|x| **x == k) else {
            notes.push(format!("{id}: action {k:?} is not a DXMod action, dropped"));
            continue;
        };
        let Some(label) = text(a.get("label")) else {
            notes.push(format!("{id}: action {k} without a label, dropped"));
            continue;
        };
        actions.push(ActionDef { kind, label, target: text(a.get("target")) });
    }
    let mut fixed_by = Vec::new();
    for f in o.get("fixedBy").and_then(Value::as_array).into_iter().flatten() {
        if let Some(dll) = text(f.get("dll")) {
            fixed_by.push(FixDef::Dll { name: dll, min_version: text(f.get("minVersion")) });
        } else if let Some(p) = text(f.get("plugin")) {
            fixed_by.push(FixDef::Plugin { name: p });
        } else {
            return Err(broken("fixedBy: dll or plugin needed".into()));
        }
    }
    let sources: Vec<Source> = o
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let url = text(s.get("url"))?;
            if !url.starts_with("https://") {
                return None;
            }
            Some(Source { title: text(s.get("title")).unwrap_or_else(|| url.clone()), url })
        })
        .collect();
    let checked = checked_on(o.get("checked"));
    if checked.is_none() && !trust_unchecked {
        return Err(Reject::Unchecked(format!("{id}: not fact-checked yet (checked: null)")));
    }
    if sources.is_empty() {
        return Err(broken("no public https source".into()));
    }
    Ok(Signature {
        id: id.clone(),
        tier,
        kind,
        specificity,
        when,
        title,
        text: body,
        actions,
        fixed_by,
        sources,
        supersedes: o.get("supersedes").map(strings).transpose().map_err(broken)?.unwrap_or_default(),
        runtime: text(o.get("runtime")),
        per_build: o.get("perBuild").and_then(Value::as_bool).unwrap_or(false),
        checked_on: checked,
    })
}

fn parse_inner(raw: &str, trust_unchecked: bool) -> SignatureSet {
    let mut set = SignatureSet { hash: fnv_hex(raw), ..SignatureSet::default() };
    let root: Value = match serde_json::from_str(raw.trim_start_matches('\u{feff}')) {
        Ok(v) => v,
        Err(e) => {
            set.error = Some(format!("crash-signatures.json does not read: {e}"));
            return set;
        }
    };
    set.version = root.get("version").and_then(Value::as_u64).unwrap_or(0);
    let Some(list) = root.get("entries").and_then(Value::as_array) else {
        set.error = Some("crash-signatures.json has no \"entries\" list".into());
        return set;
    };
    let mut notes = Vec::new();
    for (i, v) in list.iter().enumerate() {
        match entry(v, trust_unchecked, &mut notes) {
            Ok(e) => {
                if set.entries.iter().any(|x| x.id == e.id) {
                    set.rejected.push(format!("entry {i}: {} is listed twice, the first one is kept", e.id));
                } else {
                    set.entries.push(e);
                }
            }
            Err(Reject::Unchecked(e)) => {
                set.unchecked += 1;
                set.rejected.push(format!("entry {i}: {e}"));
            }
            Err(Reject::Dropped(e)) => {
                set.dropped += 1;
                set.rejected.push(format!("entry {i}: {e}"));
            }
            Err(Reject::Broken(e)) => set.rejected.push(format!("entry {i}: {e}")),
        }
    }
    set.rejected.extend(notes);
    set
}

/// Reads a dataset (lenient, see the module docs): unchecked entries are ignored.
pub fn parse(raw: &str) -> SignatureSet {
    parse_inner(raw, false)
}

/// Tests only: every entry counts as checked (the real-log measurement of design note §2.8).
#[cfg(test)]
pub(crate) fn parse_trusting_unchecked(raw: &str) -> SignatureSet {
    parse_inner(raw, true)
}

/// The embedded dataset, read once (empty without the file).
pub fn signatures() -> &'static SignatureSet {
    static DATA: OnceLock<SignatureSet> = OnceLock::new();
    DATA.get_or_init(|| EMBEDDED.map(parse).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{ "version": 3, "entries": [
      { "id": "ok", "tier": "class", "kind": "primary", "specificity": 0.6,
        "when": { "all": [ { "crashModule": "$game" }, { "symbolAny": ["hkb"] } ] },
        "title": "Т", "text": "Текст.", "actions": [ { "do": "hunt", "label": "Охотник" },
          { "do": "fetch-missing", "label": "Докачать" } ],
        "sources": [ { "title": "s", "url": "https://example.invalid/a" } ],
        "checked": { "by": "independent-accuracy", "on": "2026-11-20" } },
      { "id": "waits", "tier": "class", "specificity": 0.6, "when": { "crashModule": "$mod" },
        "title": "Т", "text": "Т.", "sources": [ { "url": "https://example.invalid/b" } ], "checked": null },
      { "id": "gone", "tier": "class", "specificity": 0.6, "when": { "crashModule": "$mod" },
        "title": "Т", "text": "Т.", "sources": [ { "url": "https://example.invalid/b" } ], "dropped": true,
        "checked": { "on": "2026-11-20" } },
      { "id": "bad-pred", "tier": "class", "specificity": 0.6, "when": { "crashModul": "$mod" },
        "title": "Т", "text": "Т.", "sources": [ { "url": "https://example.invalid/b" } ], "checked": { "on": "2026-11-20" } },
      { "id": "bad-spec", "tier": "class", "specificity": 1.6, "when": { "crashModule": "$mod" },
        "title": "Т", "text": "Т.", "sources": [ { "url": "https://example.invalid/b" } ], "checked": { "on": "2026-11-20" } },
      { "id": "no-source", "tier": "class", "specificity": 0.5, "when": { "crashModule": "$mod" },
        "title": "Т", "text": "Т.", "sources": [ { "url": "http://insecure.invalid" } ], "checked": { "on": "2026-11-20" } },
      { "id": "two-keys", "tier": "known", "specificity": 0.5, "when": { "crashModule": "$mod", "exception": "X" },
        "title": "Т", "text": "Т.", "sources": [ { "url": "https://example.invalid/b" } ], "checked": { "on": "2026-11-20" } },
      { "id": "ok", "tier": "class", "specificity": 0.6, "when": { "crashModule": "$mod" },
        "title": "Т", "text": "Т.", "sources": [ { "url": "https://example.invalid/b" } ], "checked": { "on": "2026-11-20" } },
      "garbage",
      { "id": "sec", "tier": "secondary", "specificity": 0.8, "when": { "papyrus": { "overstressed": true } },
        "title": "Т", "text": "Т.", "sources": [ { "url": "https://example.invalid/b" } ], "checked": "2026-11-20",
        "fixedBy": [ { "dll": "Fix.dll", "minVersion": "1.2" }, { "plugin": "Fix.esp" } ], "someNewField": 1 }
    ] }"#;

    #[test]
    fn unchecked_dropped_and_malformed_entries_are_ignored_and_named() {
        let set = parse(FIXTURE);
        assert_eq!(set.error, None);
        assert_eq!(set.version, 3);
        let ids: Vec<&str> = set.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["ok", "sec"]);
        assert_eq!(set.unchecked, 1);
        assert_eq!(set.dropped, 1);
        let rejected = set.rejected.join("\n");
        for needle in ["waits: not fact-checked", "gone: dropped", "bad-pred: unknown predicate crashModul",
            "bad-spec: specificity", "no-source: no public https source", "two-keys: a predicate needs exactly one key",
            "ok is listed twice", "entry 8: not an object", "fetch-missing\" is not a DXMod action"] {
            assert!(rejected.contains(needle), "{needle}: {rejected}");
        }
        let ok = set.get("ok").unwrap();
        assert_eq!(ok.actions.len(), 1, "the unknown action kind is dropped");
        assert_eq!(ok.kind, Kind::Primary);
        let sec = set.get("sec").unwrap();
        assert_eq!((sec.kind, sec.tier), (Kind::Secondary, Tier::Class));
        assert_eq!(sec.fixed_by, [
            FixDef::Dll { name: "Fix.dll".into(), min_version: Some("1.2".into()) },
            FixDef::Plugin { name: "Fix.esp".into() },
        ]);
        assert_eq!(set.hash, fnv_hex(FIXTURE));
        assert_eq!(set.hash.len(), 16);

        // The test-only switch takes the unchecked entry too (never the dropped or broken ones).
        let all = parse_trusting_unchecked(FIXTURE);
        let ids: Vec<&str> = all.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["ok", "waits", "sec"]);

        let bad = parse("{ nope");
        assert!(bad.error.is_some() && bad.entries.is_empty());
        assert!(parse(r#"{"version": 1}"#).error.unwrap().contains("no \"entries\""));
    }

    #[test]
    fn the_embedded_dataset_reads() {
        let Some(raw) = EMBEDDED else { return };
        let set = parse(raw);
        assert_eq!(set.error, None);
        // Every entry reads when trusted: nothing in the file is malformed.
        let all = parse_trusting_unchecked(raw);
        assert!(all.rejected.iter().all(|r| r.contains("dropped by the fact check")), "{:#?}", all.rejected);
        assert_eq!(all.entries.len() + all.dropped, set.entries.len() + set.unchecked + set.dropped);
        for e in &all.entries {
            assert!(!e.sources.is_empty(), "{}", e.id);
            assert!(e.text.chars().any(|c| ('а'..='я').contains(&c)), "{}: Russian text", e.id);
            for s in &e.supersedes {
                assert!(all.get(s).is_some(), "{} supersedes unknown {s}", e.id);
            }
        }
    }
}
