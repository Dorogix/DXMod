//! Stage D «Русские названия» through Dynamic String Distributor (design note §12): the pure part.
//!
//! - DSD JSON files: [`parse_file`] (a JSON array of `{form_id, type, string, conditions?}`; only
//!   `<REC> FULL` entries with a `<FormID>|<plugin>` form id are kept), [`merge`] (the files the game
//!   reads, in DSD's order: the folder plugin's load order, `overwrite` last, file names
//!   alphabetically; the last entry of a name wins) and [`DsdOverrides`] (what the final-name pass
//!   asks: does another DSD file change this name);
//! - what DXMod writes: [`wanted`] (per included winning plugin the regressions with their exact
//!   Russian name, the skipped ones counted by reason) and [`write_file`] (UTF-8 without a BOM);
//! - the contract types `RuNamesDsd`, `RuNamesState`, `RuNamesPlan`, `RuNamesPlanPlugin` and their
//!   computation: [`names_state`] (on every scan: `fixed` / `pending` / `extra` / `stale`, and
//!   `RuRegression.fixed` / `included`) and [`plan`] (`planRussianNames`).
//!
//! The local id of a FormID is `value & 0xFFFFFF`, or `& 0xFFF` when the origin plugin loads light
//! ([`local_id`]); DXMod writes it as 6 hex digits. Names compare case-insensitively
//! ([`fold_case`]); the owner's spelling is kept.

use std::collections::{BTreeMap, HashMap, HashSet};

use doryx_core::text::fold_case;
use serde::{Deserialize, Serialize};

use super::names::RegressionRecord;
use super::text::{StrClass, classify, count, type_str};
use super::{RuRegression, RuRegressionExample, RuRegressionType};

/// The DXMod-made mod with the DSD files (§12.3).
pub const NAMES_MOD: &str = "DXMod - Русские названия (DSD)";
/// The one file DXMod writes in each winning plugin's folder.
pub const NAMES_FILE: &str = "DXMod - Русские названия.json";
/// DSD's folder under Data.
pub const DSD_DIR: &str = r"SKSE\Plugins\DynamicStringDistributor";
/// DSD itself: «installed» when this file is in the winning loose Data.
pub const DSD_DLL: &str = r"SKSE\Plugins\DynamicStringDistributor.dll";
/// A DSD folder applied after every plugin's folder.
pub const OVERWRITE_FOLDER: &str = "overwrite";
/// The biggest DSD file read.
pub const MAX_FILE_BYTES: u64 = 64 << 20;

/// `blocked`: DSD is not in the winning Data.
pub const NEED_DSD: &str = "Нужен Dynamic String Distributor (Nexus 107676) — установите и включите его";
/// `blocked`: no regressions.
pub const NOTHING: &str = "Нечего возвращать — английских названий поверх русских нет";
/// `blocked`: every winning plugin unticked.
pub const NONE_TICKED: &str = "Не выбрано ни одного плагина — отметьте хотя бы один";
/// `blocked`: the ticked plugins have regressions, but every one is skipped.
pub const NOTHING_TO_WRITE: &str = "Нечего записывать — все такие названия пропущены (причины в списке)";
/// `warnings`: the mod is in the list but nothing is left to write — a rebuild empties its files
/// (else its old entries would keep the old Russian names over whatever the build has now).
pub const CLEARING: &str = "Записей не останется: DXMod очистит файлы своего мода. Чтобы убрать мод совсем, нажмите «Убрать»";
/// `skipped`: the record's origin plugin is not active (DSD cannot find the record).
pub const SKIP_MASTER: &str = "Мастер записи не активен";
/// `skipped`: another mod's DSD file changes this name (Latin, or with `conditions`).
pub const SKIP_OTHER_DSD: &str = "Это название уже меняет другой файл DSD";
/// `skipped`: the Russian name is blank.
pub const SKIP_EMPTY: &str = "Пустое русское название";

/// The local id as DSD resolves it against its plugin.
pub fn local_id(value: u32, light: bool) -> u32 {
    if light { value & 0xFFF } else { value & 0x00FF_FFFF }
}

/// `form_id` as DXMod writes it: `<6 hex digits>|<origin plugin>`.
pub fn form_id(local: u32, origin: &str) -> String {
    format!("{local:06X}|{origin}")
}

// ------------------------------------------------------------------------------ contract types

/// `RuNamesDsd`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuNamesDsd {
    pub installed: bool,
    #[serde(rename = "mod")]
    pub mod_name: Option<String>,
    pub version: Option<String>,
}

/// `RuNamesState` (`RuRadarReport.names`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuNamesState {
    #[serde(rename = "mod")]
    pub mod_name: Option<String>,
    pub enabled: bool,
    pub entries: u32,
    pub built_at: Option<String>,
    pub fixed: u32,
    pub pending: u32,
    pub extra: u32,
    pub stale: bool,
    pub excluded: Vec<String>,
    pub dsd: RuNamesDsd,
}

/// `RuNamesPlanPlugin`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuNamesPlanPlugin {
    pub plugin: String,
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub records: u32,
    pub by_type: Vec<RuRegressionType>,
    pub examples: Vec<RuRegressionExample>,
    pub tool_output: Option<String>,
    pub included: bool,
}

/// `RuNamesPlan.skipped` item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuNamesSkip {
    pub reason: String,
    pub count: u32,
}

/// `RuNamesPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuNamesPlan {
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub exists: bool,
    pub dsd: RuNamesDsd,
    pub plugins: Vec<RuNamesPlanPlugin>,
    pub entries: u32,
    pub files: u32,
    pub skipped: Vec<RuNamesSkip>,
    pub blocked: Option<String>,
    pub warnings: Vec<String>,
}

// ------------------------------------------------------------------------------ DSD files

/// One `… FULL` entry of a DSD file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DsdEntry {
    /// The plugin of the `form_id`, as written.
    pub origin: String,
    /// The hex value of the `form_id` (not masked yet: that needs the origin's light flag).
    pub raw_id: u32,
    /// The record signature of `type` (`CELL` of `CELL FULL`).
    pub ty: [u8; 4],
    pub string: String,
    /// `conditions` is set: DSD changes the name only sometimes.
    pub conditional: bool,
}

/// `<FormID>|<plugin>`: the hex value (`050176CD`, `0x0176CD`, `176CD`, `FE0176CD`, `0x6CD`) and
/// the plugin name.
pub fn parse_form_id(s: &str) -> Option<(u32, &str)> {
    let (id, plugin) = s.split_once('|')?;
    let (id, plugin) = (id.trim(), plugin.trim());
    if plugin.is_empty() {
        return None;
    }
    let hex = id.strip_prefix("0x").or_else(|| id.strip_prefix("0X")).unwrap_or(id);
    if hex.is_empty() || hex.len() > 8 {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().map(|v| (v, plugin))
}

/// The signature of a `<REC> FULL` type; `None` for any other subrecord.
pub fn full_type(t: &str) -> Option<[u8; 4]> {
    let mut it = t.split_whitespace();
    let (sig, sub) = (it.next()?, it.next()?);
    if it.next().is_some() || !sub.eq_ignore_ascii_case("FULL") || sig.len() != 4 || !sig.is_ascii() {
        return None;
    }
    let b = sig.to_ascii_uppercase().into_bytes();
    Some([b[0], b[1], b[2], b[3]])
}

fn has_conditions(v: Option<&serde_json::Value>) -> bool {
    use serde_json::Value;
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(_) => true,
    }
}

/// The `… FULL` entries of a DSD file; `None` when it is not a JSON array (DSD skips such a file).
/// Entries without a usable `form_id` (an `editor_id` alone), `type` or `string` are left out.
pub fn parse_file(data: &[u8]) -> Option<Vec<DsdEntry>> {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let v: Vec<serde_json::Value> = serde_json::from_slice(data).ok()?;
    let mut out = Vec::new();
    for e in &v {
        let Some(o) = e.as_object() else { continue };
        let Some((raw_id, origin)) = o.get("form_id").and_then(|x| x.as_str()).and_then(parse_form_id) else { continue };
        let Some(ty) = o.get("type").and_then(|x| x.as_str()).and_then(full_type) else { continue };
        let Some(string) = o.get("string").and_then(|x| x.as_str()) else { continue };
        out.push(DsdEntry { origin: origin.to_string(), raw_id, ty, string: string.to_string(), conditional: has_conditions(o.get("conditions")) });
    }
    Some(out)
}

/// One DSD file of the build (a winning loose file under `SKSE\Plugins\DynamicStringDistributor\<folder>\`).
#[derive(Debug, Clone)]
pub struct DsdFileIn {
    /// The folder name (a plugin, or `overwrite`).
    pub folder: String,
    /// The file name.
    pub name: String,
    /// Parsed; `None` = it does not parse (ignored, counted).
    pub entries: Option<Vec<DsdEntry>>,
}

/// What the other DSD files of the build gave.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DsdStats {
    /// Files DSD reads (folder plugin active, or `overwrite`).
    pub files: u32,
    /// Of them, files that do not parse.
    pub broken: u32,
    /// Files in folders of plugins that are not active (DSD does not read them).
    pub inactive: u32,
    /// `… FULL` entries applied.
    pub entries: u32,
    /// `… FULL` entries whose origin plugin is not active (DSD cannot find the record).
    pub unresolved: u32,
}

/// The last DSD entry of one name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DsdOverride {
    pub string: String,
    pub conditional: bool,
}

impl DsdOverride {
    /// The game shows a Russian name always: Cyrillic, no `conditions`.
    pub fn russian(&self) -> bool {
        !self.conditional && classify(&self.string) == Some(StrClass::Cyr)
    }
}

/// The names other DSD files change: (folded origin, local id, signature) → the last entry.
#[derive(Debug, Clone, Default)]
pub struct DsdOverrides {
    map: HashMap<(String, u32, [u8; 4]), DsdOverride>,
    pub stats: DsdStats,
}

impl DsdOverrides {
    /// The entry that changes this record's name (`local`: already masked).
    pub fn get(&self, origin: &str, local: u32, ty: &[u8; 4]) -> Option<&DsdOverride> {
        self.map.get(&(fold_case(origin).into_owned(), local, *ty))
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// Folded active plugin name → (load-order index, loads light).
pub fn load_map(active: &[(String, bool)]) -> HashMap<String, (usize, bool)> {
    let mut m = HashMap::with_capacity(active.len());
    for (i, (n, light)) in active.iter().enumerate() {
        m.entry(fold_case(n).into_owned()).or_insert((i, *light));
    }
    m
}

/// DSD's order of the files it reads: (folder rank, folded file name); files of inactive folders
/// are left out (counted in `inactive`).
fn ordered(files: Vec<DsdFileIn>, load: &HashMap<String, (usize, bool)>, stats: &mut DsdStats) -> Vec<DsdFileIn> {
    let mut ranked: Vec<(usize, String, DsdFileIn)> = Vec::with_capacity(files.len());
    for f in files {
        let folder = fold_case(f.folder.trim()).into_owned();
        let rank = if folder == OVERWRITE_FOLDER {
            usize::MAX
        } else if let Some((i, _)) = load.get(&folder) {
            *i
        } else {
            stats.inactive += 1;
            continue;
        };
        ranked.push((rank, fold_case(&f.name).into_owned(), f));
    }
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    ranked.into_iter().map(|(_, _, f)| f).collect()
}

/// The names the other DSD files change, in DSD's order (the last one wins).
pub fn merge(files: Vec<DsdFileIn>, active: &[(String, bool)]) -> DsdOverrides {
    let load = load_map(active);
    let mut out = DsdOverrides::default();
    for f in ordered(files, &load, &mut out.stats) {
        out.stats.files += 1;
        let Some(entries) = f.entries else {
            out.stats.broken += 1;
            continue;
        };
        for e in entries {
            let folded = fold_case(&e.origin).into_owned();
            let Some(&(_, light)) = load.get(&folded) else {
                out.stats.unresolved += 1;
                continue;
            };
            out.stats.entries += 1;
            out.map.insert((folded, local_id(e.raw_id, light), e.ty), DsdOverride { string: e.string, conditional: e.conditional });
        }
    }
    out
}

// ------------------------------------------------------------------------------ what DXMod writes

/// One entry DXMod writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutEntry {
    pub origin: String,
    /// Masked local id.
    pub id: u32,
    pub ty: [u8; 4],
    pub string: String,
}

/// One file DXMod writes: `<winning plugin>\DXMod - Русские названия.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutFile {
    /// The winning plugin as loaded (the folder name).
    pub folder: String,
    /// Sorted by origin (folded) and id.
    pub entries: Vec<OutEntry>,
}

/// What a build would write now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wanted {
    /// One per included winning plugin with something to write, by folded folder name.
    pub files: BTreeMap<String, OutFile>,
    /// Skipped records of included plugins by reason.
    pub skipped: BTreeMap<&'static str, u32>,
}

impl Wanted {
    pub fn entries(&self) -> u32 {
        self.files.values().map(|f| f.entries.len() as u32).sum()
    }
}

/// Why a regression record is not written (`None`: it is).
pub fn skip_reason(r: &RegressionRecord) -> Option<&'static str> {
    if !r.origin_active {
        Some(SKIP_MASTER)
    } else if r.other_dsd {
        Some(SKIP_OTHER_DSD)
    } else if r.russian.trim().is_empty() {
        Some(SKIP_EMPTY)
    } else {
        None
    }
}

/// Folded excluded names.
pub fn excluded_set(excluded: &[String]) -> HashSet<String> {
    excluded.iter().map(|e| fold_case(e.trim()).into_owned()).filter(|e| !e.is_empty()).collect()
}

/// The owner's unticked plugins as they are kept: trimmed, without blanks and case-insensitive
/// repeats (the first spelling stays).
pub fn clean_excluded(excluded: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    excluded
        .iter()
        .map(|e| e.trim())
        .filter(|e| !e.is_empty() && seen.insert(fold_case(e).into_owned()))
        .map(str::to_string)
        .collect()
}

/// What a build writes for these regression records with these plugins unticked.
pub fn wanted(records: &[RegressionRecord], excluded: &[String]) -> Wanted {
    let ex = excluded_set(excluded);
    let mut out = Wanted::default();
    let mut keys: HashSet<(String, String, u32, [u8; 4])> = HashSet::new();
    for r in records {
        let w = fold_case(&r.winner).into_owned();
        if ex.contains(&w) {
            continue;
        }
        if let Some(why) = skip_reason(r) {
            *out.skipped.entry(why).or_default() += 1;
            continue;
        }
        // Two ids of a light origin that DSD reads as one: the first one is written.
        if !keys.insert((w.clone(), fold_case(&r.origin).into_owned(), r.id, r.ty)) {
            continue;
        }
        out.files
            .entry(w)
            .or_insert_with(|| OutFile { folder: r.winner.to_string(), entries: Vec::new() })
            .entries
            .push(OutEntry { origin: r.origin.to_string(), id: r.id, ty: r.ty, string: r.russian.to_string() });
    }
    for f in out.files.values_mut() {
        f.entries.sort_by(|a, b| fold_case(&a.origin).cmp(&fold_case(&b.origin)).then(a.id.cmp(&b.id)).then(a.ty.cmp(&b.ty)));
    }
    out
}

#[derive(Serialize)]
struct OutJson<'a> {
    form_id: String,
    #[serde(rename = "type")]
    ty: String,
    string: &'a str,
}

/// The JSON DXMod writes: an array of `{form_id, type, string}`, UTF-8 without a BOM.
pub fn write_file(entries: &[OutEntry]) -> Vec<u8> {
    let v: Vec<OutJson<'_>> = entries
        .iter()
        .map(|e| OutJson { form_id: form_id(e.id, &e.origin), ty: format!("{} FULL", type_str(&e.ty)), string: &e.string })
        .collect();
    let mut out = serde_json::to_vec_pretty(&v).unwrap_or_else(|_| b"[]".to_vec());
    out.push(b'\n');
    out
}

// ------------------------------------------------------------------------------ the state

/// One of DXMod's own files as found in its mod.
#[derive(Debug, Clone)]
pub struct OwnFile {
    /// The folder (the winning plugin it was written for).
    pub folder: String,
    /// `None`: it does not parse.
    pub entries: Option<Vec<DsdEntry>>,
}

/// DXMod's mod as the profile has it.
#[derive(Debug, Clone, Default)]
pub struct OwnMod {
    /// Listed in the profile.
    pub listed: bool,
    pub enabled: bool,
    /// Its `DXMod - Русские названия.json` files.
    pub files: Vec<OwnFile>,
}

/// What the state needs besides the regressions.
#[derive(Debug, Clone)]
pub struct StateIn<'a> {
    pub records: &'a [RegressionRecord],
    pub active: &'a [(String, bool)],
    pub own: &'a OwnMod,
    /// As kept per profile (the owner's spelling).
    pub excluded: &'a [String],
    pub built_at: Option<String>,
    pub dsd: RuNamesDsd,
}

type OwnKey = (String, String, u32, [u8; 4]);

/// `report.names` on a scan; sets `fixed` and `included` of `regressions` (§12.4):
/// - `fixed`: what a build would write now that DXMod's enabled files hold with the same key and
///   the same string (they bring it back in game);
/// - `pending`: what a build would write now that they do not hold (skipped records never count:
///   no build covers them);
/// - `extra`: entries of those files that a build would not write now (and a file that does not
///   parse);
/// - `stale`: the mod is listed and `pending + extra > 0`.
pub fn names_state(regressions: &mut [RuRegression], s: &StateIn<'_>) -> RuNamesState {
    let ex = excluded_set(s.excluded);
    let want = wanted(s.records, s.excluded);
    let load = load_map(s.active);
    let mut own: HashMap<OwnKey, (&str, bool)> = HashMap::new();
    let (mut entries, mut broken) = (0u32, 0u32);
    for f in &s.own.files {
        let Some(list) = &f.entries else {
            broken += 1;
            continue;
        };
        entries += list.len() as u32;
        if !(s.own.listed && s.own.enabled) {
            continue;
        }
        let w = fold_case(&f.folder).into_owned();
        for e in list {
            let o = fold_case(&e.origin).into_owned();
            let light = load.get(&o).is_some_and(|x| x.1);
            own.entry((w.clone(), o, local_id(e.raw_id, light), e.ty)).or_insert((e.string.as_str(), false));
        }
    }
    let mut fixed_by: HashMap<String, u32> = HashMap::new();
    let (mut fixed, mut pending) = (0u32, 0u32);
    for (w, f) in &want.files {
        for e in &f.entries {
            let key = (w.clone(), fold_case(&e.origin).into_owned(), e.id, e.ty);
            match own.get_mut(&key) {
                Some((text, used)) if *text == e.string => {
                    *used = true;
                    fixed += 1;
                    *fixed_by.entry(w.clone()).or_default() += 1;
                }
                _ => pending += 1,
            }
        }
    }
    let extra = own.values().filter(|(_, used)| !used).count() as u32 + if s.own.listed && s.own.enabled { broken } else { 0 };
    for g in regressions.iter_mut() {
        let w = fold_case(&g.plugin).into_owned();
        g.included = !ex.contains(&w);
        g.fixed = fixed_by.get(&w).copied().unwrap_or(0);
    }
    RuNamesState {
        mod_name: s.own.listed.then(|| NAMES_MOD.to_string()),
        enabled: s.own.listed && s.own.enabled,
        entries,
        built_at: s.built_at.clone(),
        fixed,
        pending,
        extra,
        stale: s.own.listed && pending + extra > 0,
        excluded: s.excluded.to_vec(),
        dsd: s.dsd.clone(),
    }
}

// ------------------------------------------------------------------------------ the plan

/// What `planRussianNames` needs.
#[derive(Debug, Clone, Default)]
pub struct PlanIn<'a> {
    /// The scan's regressions (grouped by winning plugin, most records first).
    pub regressions: &'a [RuRegression],
    pub records: &'a [RegressionRecord],
    /// The plugins unticked in this plan.
    pub excluded: &'a [String],
    pub dsd: RuNamesDsd,
    /// The mod is in the list (its files are rewritten).
    pub exists: bool,
    /// Entries its files hold now (a clearing rebuild is offered only when there is something to clear).
    pub own_entries: u32,
    /// Why a write is refused now (MO2, the game, a tool…).
    pub refusal: Option<String>,
}

/// The tool a generated plugin comes from, as the warning names it.
fn tool_name(t: &str) -> &str {
    match t {
        "synthesis" => "Synthesis",
        "dyndolod" => "DynDOLOD",
        "eslifier" => "ESLifier",
        other => other,
    }
}

/// `planRussianNames` (read-only).
pub fn plan(p: &PlanIn<'_>) -> RuNamesPlan {
    let ex = excluded_set(p.excluded);
    let plugins: Vec<RuNamesPlanPlugin> = p
        .regressions
        .iter()
        .map(|g| RuNamesPlanPlugin {
            plugin: g.plugin.clone(),
            mod_name: g.mod_name.clone(),
            records: g.records,
            by_type: g.by_type.clone(),
            examples: g.examples.clone(),
            tool_output: g.tool_output.clone(),
            included: !ex.contains(fold_case(&g.plugin).as_ref()),
        })
        .collect();
    let want = wanted(p.records, p.excluded);
    let entries = want.entries();
    let skipped: Vec<RuNamesSkip> = [SKIP_MASTER, SKIP_OTHER_DSD, SKIP_EMPTY]
        .iter()
        .filter_map(|r| want.skipped.get(r).map(|&count| RuNamesSkip { reason: (*r).to_string(), count }))
        .collect();
    let mut warnings: Vec<String> = plugins
        .iter()
        .filter(|x| x.included)
        .filter_map(|x| {
            let t = tool_name(x.tool_output.as_deref()?);
            Some(format!("{} — вывод {t}: если пересобрать {t} после переводов, эти названия станут русскими и без DSD", x.plugin))
        })
        .collect();
    // The mod is there and nothing is left to write: the rebuild empties its files (its old
    // entries would otherwise stay «extra» for good — DSD would keep applying them).
    let clearing = p.exists && p.own_entries > 0 && entries == 0;
    if clearing && p.dsd.installed {
        warnings.insert(0, CLEARING.to_string());
    }
    let blocked = if !p.dsd.installed {
        Some(NEED_DSD.to_string())
    } else if clearing {
        p.refusal.clone()
    } else if plugins.is_empty() {
        Some(NOTHING.to_string())
    } else if !plugins.iter().any(|x| x.included) {
        Some(NONE_TICKED.to_string())
    } else if entries == 0 {
        Some(NOTHING_TO_WRITE.to_string())
    } else {
        p.refusal.clone()
    };
    RuNamesPlan {
        mod_name: NAMES_MOD.to_string(),
        exists: p.exists,
        dsd: p.dsd.clone(),
        plugins,
        entries,
        files: want.files.len() as u32,
        skipped,
        blocked,
        warnings,
    }
}

/// «Русские названия: 1 234 записи».
pub fn event_title(entries: u32) -> String {
    format!("Русские названия: {}", count(u64::from(entries), ["запись", "записи", "записей"]))
}
