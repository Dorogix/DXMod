//! «Умные патчи», stage A «Советы LOOT» (`docs\notes\smart-patches-design.md` §5.1, the owner's
//! decisions §8): what the LOOT masterlist says about the active profile, evaluated by libloot
//! itself through DXMod's [`Session`] and condition view, then classified and checked against the
//! build.
//!
//! 1. The masterlist (+ prelude, userlist) is opened; the raw metadata of every active plugin and
//!    the general messages are read with conditions not evaluated.
//! 2. The conditions LOOT would evaluate are collected: messages; requirements and
//!    incompatibilities (their conditions, constraints, and `file()` / `active()` of their names,
//!    as LOOT's own install check does); libloot's dirty-info form `checksum(...) and (...)`.
//! 3. The condition view is built, the enabled mods' `Root\` files are mapped to `../` (Root
//!    Builder, [`Session::map_root`]), plugin headers are loaded and every distinct condition is
//!    evaluated once (an error drops only what depends on that condition).
//! 4. Every message is classified by its prelude template. libloot applies `subs` while parsing,
//!    so the anchor is lost: the English text is matched against the templates, most specific
//!    first, and the `{n}` groups give the substitutions back. Text that matches no template is
//!    `custom` (a LOOT note).
//! 5. Patch messages are resolved against the build, in this order: the patch plugin LOOT looks
//!    for is in the build but off (`disabled`); an active non-generator plugin masters both mods,
//!    or another enabled mod has the patch page's Nexus id (`covered`); LOOT says the patch is in
//!    the advising mod's installer and its archive is on disk (`in-installer`); else `absent`.
//!    Patch compilations are `hub-installed` when an enabled mod has the hub's Nexus id.
//! 6. Every item gets DXMod's Russian title, LOOT's Russian text (English when LOOT has none),
//!    evidence lines and an action. Ids are stable: `<plugin>|<anchor>|<hash>` (`general|…` for
//!    general messages); the hash covers the English text and the condition, so an item the owner
//!    hid comes back when either changes.
//!
//! Only active plugins are advised (LOOT also shows messages of inactive plugins; for a build
//! that is what the game loads). Read-only: the session's scratch folder lives under the DXMod
//! LOOT folder.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Instant, SystemTime};

use doryx_core::ModEntry;
use doryx_core::plugins::{PluginEntry, read_header};
use doryx_core::text::{eq_fold, fold_case};
use libloot::metadata::{
    File, Message, MessageContent, MessageType, PluginCleaningData, PluginMetadata, select_message_content,
};
use libloot::{EvalMode, MergeMode};
use plugins_regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use super::items::{Items, has_plugin_extension};
use super::loot::Session;
use super::masterlist::{self, iso_utc, masterlist_path, prelude_path};
use super::rules::classify_generated;
use super::view::{self, PathRef};
use super::{MasterlistInfo, PluginsContext};
use crate::WarningKind;

/// `notes` when the masterlist was never downloaded.
pub const NOTE_NO_MASTERLIST: &str = "Список LOOT не загружен — обновите его в «Сортировке»";
/// `notes` when libloot cannot read the local masterlist.
pub const NOTE_UNREADABLE: &str = "Список LOOT не читается — обновите его в «Сортировке»";
/// `notes` without an open instance (the app's answer).
pub const NOTE_NO_INSTANCE: &str = "Сборка не открыта — откройте папку сборки Mod Organizer 2";

/// `LootAdviceGroup` of the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AdviceGroup {
    /// A compatibility patch for two mods of the build.
    Patch,
    /// A patch compilation for a mod of the build.
    PatchHub,
    /// A plugin already included in another active one.
    Redundant,
    /// A required plugin, file or resource is missing.
    Missing,
    /// Incompatible plugins both active.
    Conflict,
    /// An old version of a plugin.
    Outdated,
    /// The plugin's CRC is listed as dirty.
    Dirty,
    /// Anything else (shown collapsed).
    Note,
}

/// `LootPatchStatus` of the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PatchStatus {
    Absent,
    Disabled,
    Covered,
    InInstaller,
    HubInstalled,
}

/// LOOT's message type (requirements and incompatibilities: `error`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AdviceSeverity {
    Say,
    Warn,
    Error,
}

/// `LootAdviceAction` of the contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum AdviceAction {
    /// Enable the plugin (and its mod when the mod is disabled).
    EnablePlugin { plugin: String },
    /// «Выключить лишний плагин».
    DisablePlugin { plugin: String },
    /// UI: `openNexusPage(modId, true)`.
    OpenNexus {
        #[serde(rename = "modId")]
        mod_id: i64,
    },
    /// UI: the installer with this archive.
    Reinstall {
        #[serde(rename = "mod")]
        mod_name: String,
        archive: String,
    },
}

/// `LootAdviceItem` of the contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LootAdviceItem {
    pub id: String,
    pub group: AdviceGroup,
    pub severity: AdviceSeverity,
    /// The advising plugin; `None` for a general message.
    pub plugin: Option<String>,
    /// The mod folder that provides the plugin.
    #[serde(rename = "mod")]
    pub mod_name: Option<String>,
    /// Russian, DXMod's own.
    pub title: String,
    /// LOOT's Russian text (markdown kept); English when LOOT has none.
    pub text: String,
    pub english: String,
    pub links: Vec<String>,
    pub nexus_mod_id: Option<i64>,
    /// For `patch` / `patch-hub`; `None` for the other groups.
    pub status: Option<PatchStatus>,
    /// Russian lines: what in the build backs the item.
    pub evidence: Vec<String>,
    pub action: Option<AdviceAction>,
    pub hidden: bool,
}

/// `LootAdvice.counts`: items not hidden.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdviceCounts {
    /// Group `patch` with status `absent`, `disabled` or `in-installer`.
    pub patches: usize,
    /// Severity `error`.
    pub errors: usize,
    /// Group `note`.
    pub notes: usize,
    /// Hidden items (all groups).
    pub hidden: usize,
}

/// `LootAdvice` of the contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LootAdvice {
    pub masterlist: MasterlistInfo,
    /// Every fired item, hidden ones included; order: errors, patches, the rest.
    pub items: Vec<LootAdviceItem>,
    pub counts: AdviceCounts,
    /// ISO time (UTC) of this evaluation; `None` = never ran.
    pub checked_at: Option<String>,
    pub running: bool,
    /// Duration of the evaluation.
    pub ms: u64,
    /// Russian: why there is no advice, what LOOT could not check.
    pub notes: Vec<String>,
}

impl LootAdvice {
    /// No items (no masterlist, no instance, ...).
    pub fn empty(masterlist: MasterlistInfo, notes: Vec<String>) -> LootAdvice {
        LootAdvice {
            masterlist,
            items: Vec::new(),
            counts: AdviceCounts::default(),
            checked_at: None,
            running: false,
            ms: 0,
            notes,
        }
    }

    /// Flags the items whose id is in `hidden` and recounts.
    pub fn apply_hidden(&mut self, hidden: &HashSet<String>) {
        for it in &mut self.items {
            it.hidden = hidden.contains(&it.id);
        }
        self.recount();
    }

    /// `counts` from the items.
    pub fn recount(&mut self) {
        let shown = || self.items.iter().filter(|i| !i.hidden);
        self.counts = AdviceCounts {
            patches: shown().filter(|i| i.counts_as_patch()).count(),
            errors: shown().filter(|i| i.severity == AdviceSeverity::Error).count(),
            notes: shown().filter(|i| i.group == AdviceGroup::Note).count(),
            hidden: self.items.iter().filter(|i| i.hidden).count(),
        };
    }
}

impl LootAdviceItem {
    /// A missing patch the owner can get: group `patch`, status absent / disabled / in-installer (LOOT's «no patch
    /// exists yet», `patchUnavailable`, is not one).
    pub fn counts_as_patch(&self) -> bool {
        self.group == AdviceGroup::Patch
            && matches!(self.status, Some(PatchStatus::Absent | PatchStatus::Disabled | PatchStatus::InInstaller))
            && !self.id.contains("|patchUnavailable|")
    }
}

/// What the evaluation needs besides the plugin context.
pub struct AdviceInput<'a> {
    /// `Root` folders as the deployment layers them, highest priority first (`overwrite\Root`,
    /// then enabled mods by descending priority).
    pub roots: &'a [PathBuf],
    /// Nexus pages of a mod, its own page first (the page of a «patch on this plugin's page»
    /// advice when LOOT names none). The caller reads them: DXMod gives the one page of its
    /// `meta.ini` — `modid`, unless the install archive's name and the page URL agree on another
    /// id (MO2 read `modid=10` from the date of a Nexus app archive name); without `modid` the
    /// archive's id when no URL contradicts it.
    pub nexus_ids: &'a dyn Fn(&ModEntry) -> Vec<i64>,
}

/// Evaluates the LOOT advice for the active profile. `progress(fraction, Russian text)`. A
/// missing or unreadable masterlist is not an error: the result says so in `notes`.
pub fn advice(
    ctx: &PluginsContext,
    input: &AdviceInput,
    progress: &dyn Fn(f32, &str),
) -> Result<LootAdvice, String> {
    let start = Instant::now();
    let mut out = LootAdvice::empty(masterlist::info(ctx.loot_dir), Vec::new());
    out.checked_at = Some(iso_utc(SystemTime::now()));
    let done = |mut out: LootAdvice| {
        out.ms = start.elapsed().as_millis() as u64;
        out.recount();
        progress(1.0, &format!("Готово за {:.1} с", start.elapsed().as_secs_f64()));
        out
    };
    if !masterlist_path(ctx.loot_dir).is_file() {
        out.notes.push(NOTE_NO_MASTERLIST.to_owned());
        return Ok(done(out));
    }
    progress(0.05, "Загрузка списка LOOT");
    let items = Items::new(ctx.plugins);
    let mut s = Session::open(ctx, &items, &|_| {})?;
    if !s.masterlist {
        out.notes.push(NOTE_UNREADABLE.to_owned());
        out.notes.extend(s.warnings.iter().map(|w| w.text.clone()));
        return Ok(done(out));
    }
    let ts = fs::read_to_string(prelude_path(ctx.loot_dir)).map(|t| templates(&t)).unwrap_or_default();

    progress(0.15, "Чтение правил LOOT");
    let (raw, general) = {
        let db = s.game().database();
        let db = db.read().map_err(|e| format!("LOOT: {e}"))?;
        let raw: Vec<(usize, PluginMetadata)> = (0..items.len())
            .filter(|&i| items.active[i])
            .filter_map(|i| {
                db.plugin_metadata(&items.names[i], MergeMode::WithUserMetadata, EvalMode::DoNotEvaluate)
                    .ok()
                    .flatten()
                    .map(|md| (i, md))
            })
            .collect();
        let general = db.general_messages(MergeMode::WithUserMetadata, EvalMode::DoNotEvaluate).unwrap_or_default();
        (raw, general)
    };
    let mut conds = Conds::default();
    for (_, md) in &raw {
        conds.collect(md);
    }
    for c in general.iter().filter_map(Message::condition) {
        conds.add(c);
    }

    progress(0.25, "Подготовка файлов для условий LOOT");
    let refs = s.prepare_view(ctx, &conds.list, &HashSet::new())?;
    s.map_root(&refs, input.roots)?;
    progress(0.5, "Чтение заголовков плагинов");
    let all: Vec<usize> = (0..items.len()).collect();
    s.load(ctx, &all, false, &|_, _| {});
    let setup = s.warnings.len();
    progress(0.65, "Проверка условий LOOT");
    let mut truth = Vec::with_capacity(conds.list.len());
    let mut errored = Vec::with_capacity(conds.list.len());
    for c in &conds.list {
        let before = s.warnings.len();
        truth.push(s.evaluate(c, "-"));
        errored.push(s.warnings.len() > before);
    }
    let failed = errored.iter().filter(|&&e| e).count();
    // Session-wide problems (plugins.txt not read, userlist skipped); per-plugin load warnings
    // are the preflight's business.
    out.notes.extend(
        s.warnings[..setup]
            .iter()
            .filter(|w| w.kind == WarningKind::Loot && w.names.is_empty())
            .map(|w| w.text.clone()),
    );
    drop(s);
    if failed > 0 {
        out.notes.push(format!(
            "LOOT не смог проверить {} — советы, которые от них зависят, пропущены",
            count(failed, ["условие", "условия", "условий"])
        ));
    }

    progress(0.85, "Сверка советов со сборкой");
    let b = Builder::new(ctx, &items, input, &ts, &conds, &truth, &errored);
    let mut list = Vec::new();
    for (i, md) in &raw {
        b.plugin_items(*i, md, &mut list);
    }
    for m in &general {
        if b.holds(m.condition()) {
            list.push(b.message(None, None, m));
        }
    }
    let mut seen = HashSet::new();
    list.retain(|it| seen.insert(it.id.clone()));
    let order: HashMap<String, usize> =
        items.names.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
    list.sort_by_cached_key(|it| {
        (
            rank(it),
            severity_rank(it.severity),
            it.plugin.as_ref().and_then(|p| order.get(p).copied()).unwrap_or(usize::MAX),
            it.id.clone(),
        )
    });
    merge_hubs(&mut list);
    out.items = list;
    Ok(done(out))
}

/// One card per patch compilation: the same hub (Nexus page) advised by several plugins is one item; the first in
/// the sorted list (severity, then load order) keeps its id, the others are named in its evidence.
fn merge_hubs(list: &mut Vec<LootAdviceItem>) {
    let mut first: HashMap<i64, usize> = HashMap::new();
    let mut out: Vec<LootAdviceItem> = Vec::with_capacity(list.len());
    for it in list.drain(..) {
        if it.group == AdviceGroup::PatchHub
            && let Some(page) = it.nexus_mod_id
        {
            if let Some(&k) = first.get(&page) {
                if let Some(p) = &it.plugin {
                    out[k].evidence.push(format!("этот же сборник советует и «{p}»"));
                }
                continue;
            }
            first.insert(page, out.len());
        }
        out.push(it);
    }
    *list = out;
}

/// Errors first, then missing patches, then the rest by group.
fn rank(it: &LootAdviceItem) -> u8 {
    if it.severity == AdviceSeverity::Error {
        return 0;
    }
    if it.counts_as_patch() {
        return 1;
    }
    match it.group {
        AdviceGroup::Missing => 2,
        AdviceGroup::Conflict => 3,
        AdviceGroup::Redundant => 4,
        AdviceGroup::Outdated => 5,
        AdviceGroup::Dirty => 6,
        AdviceGroup::PatchHub => 7,
        AdviceGroup::Patch => 8,
        AdviceGroup::Note => 9,
    }
}

fn severity_rank(s: AdviceSeverity) -> u8 {
    match s {
        AdviceSeverity::Error => 0,
        AdviceSeverity::Warn => 1,
        AdviceSeverity::Say => 2,
    }
}

fn severity_of(t: MessageType) -> AdviceSeverity {
    match t {
        MessageType::Say => AdviceSeverity::Say,
        MessageType::Warn => AdviceSeverity::Warn,
        MessageType::Error => AdviceSeverity::Error,
    }
}

// ------------------------------------------------------------------------------ conditions

/// The conditions to evaluate, deduplicated; a condition's index is its place in `list`.
#[derive(Default)]
struct Conds {
    list: Vec<String>,
    index: HashMap<String, usize>,
}

impl Conds {
    fn add(&mut self, c: &str) -> usize {
        if let Some(&i) = self.index.get(c) {
            return i;
        }
        self.list.push(c.to_owned());
        self.index.insert(c.to_owned(), self.list.len() - 1);
        self.list.len() - 1
    }

    /// Everything one plugin's advice needs.
    fn collect(&mut self, md: &PluginMetadata) {
        for c in md.messages().iter().filter_map(Message::condition) {
            self.add(c);
        }
        for f in md.requirements().iter().chain(md.incompatibilities()) {
            for c in f.condition().into_iter().chain(f.constraint()) {
                self.add(c);
            }
            let n = f.name().as_str();
            self.add(&file_cond(n));
            if has_plugin_extension(n) {
                self.add(&active_cond(n));
            }
        }
        if !md.is_regex_plugin() {
            for d in md.dirty_info() {
                self.add(&dirty_cond(md, d));
            }
        }
    }
}

fn file_cond(name: &str) -> String {
    format!("file(\"{name}\")")
}

fn active_cond(name: &str) -> String {
    format!("active(\"{name}\")")
}

/// libloot's own form: the plugin's CRC and the entry's condition.
fn dirty_cond(md: &PluginMetadata, d: &PluginCleaningData) -> String {
    let base = format!("checksum(\"{}\", {:08X})", md.name(), d.crc());
    match d.condition() {
        Some(c) => format!("{base} and ({c})"),
        None => base,
    }
}

/// Literal path / plugin arguments inside every `not …` operand of a condition: what must be
/// absent for the message to fire (usually the patch itself).
pub(crate) fn negated(cond: &str) -> Vec<PathRef> {
    let b = cond.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(p) = cond[i..].find("not ") {
        let start = i + p;
        let word_start = start == 0 || !(b[start - 1].is_ascii_alphanumeric() || b[start - 1] == b'_');
        i = start + 4;
        if !word_start {
            continue;
        }
        let mut j = i;
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        // The operand: a parenthesised group or one function call; scan to its closing paren.
        let (mut depth, mut in_str, mut k) = (0i32, false, j);
        while k < b.len() {
            let c = b[k];
            if c == b'"' {
                in_str = !in_str;
            } else if !in_str {
                if c == b'(' {
                    depth += 1;
                } else if c == b')' {
                    depth -= 1;
                    if depth == 0 {
                        k += 1;
                        break;
                    }
                    if depth < 0 {
                        break;
                    }
                }
            }
            k += 1;
        }
        view::extract(&cond[j..k.min(b.len())], &mut out);
        i = k.max(i);
    }
    out
}

/// A condition's path arguments, split into those under a `not` and the others.
struct CondRefs {
    pos: Vec<PathRef>,
    neg: Vec<PathRef>,
}

impl CondRefs {
    fn of(cond: &str) -> CondRefs {
        let mut all = Vec::new();
        view::extract(cond, &mut all);
        let neg = negated(cond);
        let mut left = neg.clone();
        let pos = all
            .into_iter()
            .filter(|r| match left.iter().position(|n| n == r) {
                Some(k) => {
                    left.remove(k);
                    false
                }
                None => true,
            })
            .collect();
        CondRefs { pos, neg }
    }
}

// ------------------------------------------------------------------------------- templates

/// A prelude message template: `&anchor` and its English text as a regex whose groups are the
/// `{n}` substitutions.
pub(crate) struct Template {
    pub anchor: String,
    re: Regex,
    literal: usize,
    /// `{n}` index of each regex group, in order of appearance.
    index: Vec<usize>,
}

/// The English message templates of a prelude (`- &anchor` items of its `common` list with a
/// `- lang: en` / `text: …` content pair or a one-text `content: '…'`), most specific first.
pub(crate) fn templates(prelude: &str) -> Vec<Template> {
    let mut out = Vec::new();
    let mut anchor: Option<String> = None;
    let mut en_next = false;
    for line in prelude.lines() {
        let t = line.trim();
        if let Some(a) = t.strip_prefix("- &") {
            anchor = a.split_whitespace().next().map(str::to_owned);
            en_next = false;
            continue;
        }
        if let Some(lang) = t.strip_prefix("- lang:") {
            en_next = lang.trim().trim_matches(['\'', '"']) == "en";
            continue;
        }
        // The short form `content: '…'` (one English text).
        if let Some(raw) = t.strip_prefix("content:").map(str::trim).filter(|r| !r.is_empty()) {
            if let (Some(a), Some(text)) = (anchor.take(), scalar(raw))
                && let Some(tpl) = template(a, &text)
            {
                out.push(tpl);
            }
            continue;
        }
        if !en_next {
            continue;
        }
        let Some(raw) = t.strip_prefix("text:") else { continue };
        en_next = false;
        let (Some(a), Some(text)) = (anchor.take(), scalar(raw.trim())) else { continue };
        if let Some(tpl) = template(a, &text) {
            out.push(tpl);
        }
    }
    // «Use only one {0}.» before «Use {0} version.».
    out.sort_by_key(|t| std::cmp::Reverse(t.literal));
    out
}

/// A one-line YAML scalar: single-quoted, double-quoted or plain.
fn scalar(raw: &str) -> Option<String> {
    if let Some(s) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return Some(s.replace("''", "'"));
    }
    if let Some(s) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => {}
            }
        }
        return Some(out);
    }
    (!raw.is_empty() && !raw.starts_with(['|', '>'])).then(|| raw.to_owned())
}

fn template(anchor: String, text: &str) -> Option<Template> {
    let mut pat = String::from("^");
    let (mut literal, mut index) = (0, Vec::new());
    let mut rest = text;
    while let Some(k) = rest.find('{') {
        let b = rest.as_bytes();
        let mut j = k + 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > k + 1 && j < b.len() && b[j] == b'}' {
            pat.push_str(&plugins_regex::escape(&rest[..k]));
            literal += k;
            pat.push_str("(.*?)");
            index.push(rest[k + 1..j].parse().ok()?);
            rest = &rest[j + 1..];
        } else {
            pat.push_str(&plugins_regex::escape(&rest[..=k]));
            literal += k + 1;
            rest = &rest[k + 1..];
        }
    }
    pat.push_str(&plugins_regex::escape(rest));
    literal += rest.len();
    pat.push('$');
    let re = RegexBuilder::new(&pat).dot_matches_new_line(true).build().ok()?;
    Some(Template { anchor, re, literal, index })
}

/// `(anchor or "custom", substitutions by their `{n}` index)`.
pub(crate) fn classify(text: &str, ts: &[Template]) -> (String, Vec<String>) {
    for t in ts {
        let Some(c) = t.re.captures(text) else { continue };
        let n = t.index.iter().max().map_or(0, |m| m + 1);
        let mut subs: Vec<Option<String>> = vec![None; n];
        for (g, &i) in t.index.iter().enumerate() {
            if subs[i].is_none() {
                subs[i] = Some(c.get(g + 1).map_or("", |m| m.as_str()).to_owned());
            }
        }
        return (t.anchor.clone(), subs.into_iter().map(Option::unwrap_or_default).collect());
    }
    ("custom".into(), Vec::new())
}

/// The DXMod group of a prelude anchor (§5.1).
pub(crate) fn group_of(anchor: &str) -> AdviceGroup {
    use AdviceGroup::*;
    match anchor {
        "patch3rdParty" | "patchProvided" | "patchIncluded" | "patchUnavailable" | "patchUpdateAvailable" => Patch,
        "compatPatch" | "compatPatchForX" => PatchHub,
        "alreadyInX" | "alreadyInOrFixedByX" | "includesX" | "useOnlyOneX" | "deletePlugin"
        | "deleteOrDeactivateX" => Redundant,
        "requiresX" | "requiresResources" | "requiresMCM_X" | "scriptExtenderMissing"
        | "scriptExtenderRequiredScripts" => Missing,
        a if a.starts_with("missingRequirement") => Missing,
        "compatIssuesWithX" | "incompatible" => Conflict,
        "obsolete" | "patchOutdated" | "versionXIncY" | "versionOldX" | "versionXofYorGreaterRequired" => Outdated,
        a if a.starts_with("useVersion") => Outdated,
        _ => Note,
    }
}

// ----------------------------------------------------------------------------------- text

static MD_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\(([^)\s]*)\)").unwrap());
static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"https?://[^\s)\]"'<>]+"#).unwrap());
static NEXUS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)nexusmods\.com/([a-z0-9]+)/mods/(\d+)").unwrap());

fn english(content: &[MessageContent]) -> String {
    select_message_content(content, MessageContent::DEFAULT_LANGUAGE).map(|c| c.text().to_owned()).unwrap_or_default()
}

fn russian(content: &[MessageContent]) -> Option<String> {
    content.iter().find(|c| c.language() == "ru").map(|c| c.text().to_owned())
}

/// Markdown removed: `[text](url)` → text, no `**`, `__` or backticks, no trailing dot.
pub fn plain(s: &str) -> String {
    let s = MD_LINK.replace_all(s, "$1");
    let s = s.replace("**", "").replace("__", "").replace('`', "");
    s.trim().trim_end_matches(['.', ':']).trim().to_owned()
}

/// URLs in a text, in order, without duplicates.
pub(crate) fn links(text: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for m in URL.find_iter(text) {
        let u = m.as_str().trim_end_matches(['.', ',', ';']).to_owned();
        if !v.contains(&u) {
            v.push(u);
        }
    }
    v
}

/// The mod id of a Skyrim SE Nexus mod page link.
pub(crate) fn sse_id(url: &str) -> Option<i64> {
    let c = NEXUS.captures(url)?;
    c[1].eq_ignore_ascii_case("skyrimspecialedition").then(|| c[2].parse().ok()).flatten()
}

fn first_sse_id(text: &str) -> Option<i64> {
    links(text).iter().find_map(|u| sse_id(u))
}

/// Short stable hash (FNV-1a 64 folded to 32 bits) of the parts.
fn short_hash(parts: &[&str]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (i, p) in parts.iter().enumerate() {
        let sep: &[u8] = if i > 0 { &[1] } else { &[] };
        for &b in sep.iter().chain(p.as_bytes()) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{:08x}", ((h >> 32) as u32) ^ (h as u32))
}

fn plural(n: usize, forms: [&'static str; 3]) -> &'static str {
    let (d, h) = (n % 10, n % 100);
    if d == 1 && h != 11 {
        forms[0]
    } else if (2..=4).contains(&d) && !(12..=14).contains(&h) {
        forms[1]
    } else {
        forms[2]
    }
}

fn count(n: usize, forms: [&'static str; 3]) -> String {
    format!("{n} {}", plural(n, forms))
}

/// «A», «B» и «C».
fn quoted(names: &[&str]) -> String {
    let q: Vec<String> = names.iter().map(|n| format!("«{n}»")).collect();
    match q.len() {
        0 => String::new(),
        1 => q[0].clone(),
        n => format!("{} и {}", q[..n - 1].join(", "), q[n - 1]),
    }
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

// -------------------------------------------------------------------------------- builder

/// What the masters test says about a pair.
enum Masters {
    /// No other mod to test (none named, a base master, or a master of the advising plugin).
    NotApplicable,
    /// `(plugin, line)`: an active non-generator plugin masters both.
    Found(String),
    /// Nobody masters both; generators that do.
    NotFound { pair: String, generators: Vec<String> },
}

struct Builder<'a> {
    ctx: &'a PluginsContext<'a>,
    items: &'a Items,
    ts: &'a [Template],
    conds: &'a Conds,
    truth: &'a [bool],
    errored: &'a [bool],
    /// Mods by folded folder name (separators excluded).
    mods: HashMap<String, &'a ModEntry>,
    /// A mod's own Nexus page (the first of [`AdviceInput::nexus_ids`]), by folded folder name.
    pages: HashMap<String, i64>,
    /// Nexus id → (mod folder, enabled).
    by_nexus: HashMap<i64, Vec<(&'a str, bool)>>,
    /// Folded master → active non-generator plugins that have it as a master.
    deps: HashMap<String, Vec<usize>>,
    /// The same for generator outputs (Synthesis, ParallaxGen, DynDOLOD, Bashed / Smashed).
    gen_deps: HashMap<String, Vec<usize>>,
}

impl<'a> Builder<'a> {
    fn new(
        ctx: &'a PluginsContext<'a>,
        items: &'a Items,
        input: &AdviceInput,
        ts: &'a [Template],
        conds: &'a Conds,
        truth: &'a [bool],
        errored: &'a [bool],
    ) -> Builder<'a> {
        let mut mods = HashMap::new();
        let mut pages = HashMap::new();
        let mut by_nexus: HashMap<i64, Vec<(&'a str, bool)>> = HashMap::new();
        for m in ctx.profile.mods.iter().filter(|m| !m.is_separator) {
            let key = fold_case(&m.name).into_owned();
            let mut ids = (input.nexus_ids)(m);
            if let Some(&page) = ids.iter().find(|&&id| id > 0) {
                pages.insert(key.clone(), page);
            }
            mods.insert(key, m);
            ids.sort_unstable();
            ids.dedup();
            for id in ids.into_iter().filter(|&id| id > 0) {
                by_nexus.entry(id).or_default().push((m.name.as_str(), m.enabled));
            }
        }
        let (mut deps, mut gen_deps): (HashMap<String, Vec<usize>>, HashMap<String, Vec<usize>>) = Default::default();
        for (x, e) in ctx.plugins.plugins.iter().enumerate().filter(|(x, _)| items.active[*x]) {
            let map = if classify_generated(&e.name).is_some() { &mut gen_deps } else { &mut deps };
            for m in &e.masters {
                map.entry(fold_case(m).into_owned()).or_default().push(x);
            }
        }
        Builder { ctx, items, ts, conds, truth, errored, mods, pages, by_nexus, deps, gen_deps }
    }

    /// The condition holds (no condition: yes; not evaluated or failed: no).
    fn holds(&self, c: Option<&str>) -> bool {
        c.is_none_or(|c| self.value(c) == Some(true))
    }

    /// The evaluated value; `None` when it was not evaluated or failed.
    fn value(&self, c: &str) -> Option<bool> {
        let i = *self.conds.index.get(c)?;
        (!self.errored[i]).then_some(self.truth[i])
    }

    fn entry(&self, i: usize) -> &'a PluginEntry {
        &self.ctx.plugins.plugins[i]
    }

    /// The providing mod's folder name; `None` for the game's Data.
    fn mod_of(&self, i: usize) -> Option<String> {
        let o = &self.entry(i).origin_name;
        (!o.is_empty() && !eq_fold(o, "data")).then(|| o.clone())
    }

    /// A readable name for titles: the providing mod, else the plugin without its extension.
    fn readable(&self, i: usize) -> String {
        let e = self.entry(i);
        match self.mod_of(i).filter(|o| !eq_fold(o, "overwrite")) {
            Some(m) => m,
            None => stem(&e.name).to_owned(),
        }
    }

    fn mod_entry(&self, i: usize) -> Option<&'a ModEntry> {
        self.mods.get(fold_case(&self.entry(i).origin_name).as_ref()).copied()
    }

    /// A disabled mod with `name` at its root (highest priority first).
    fn in_disabled_mod(&self, name: &str) -> Option<&'a ModEntry> {
        self.ctx
            .profile
            .mods
            .iter()
            .rev()
            .filter(|m| !m.enabled && !m.is_separator)
            .find(|m| m.path.as_ref().is_some_and(|p| p.join(name).is_file()))
    }

    /// The mod's install archive when it is still on disk (`installationFile` as MO2 stored it,
    /// else that name in the instance's downloads folder).
    fn archive_on_disk(&self, m: &ModEntry) -> Option<PathBuf> {
        let f = m.meta.as_ref()?.installation_file.as_deref().filter(|f| !f.trim().is_empty())?;
        let p = PathBuf::from(f);
        if p.is_absolute() && p.is_file() {
            return Some(p);
        }
        let d = self.ctx.instance.paths.downloads.join(p.file_name()?);
        d.is_file().then_some(d)
    }

    /// An enabled mod (other than `except`) with this Nexus id.
    fn enabled_with_id(&self, id: i64, except: Option<&str>) -> Option<&'a str> {
        self.by_nexus
            .get(&id)?
            .iter()
            .find(|(m, en)| *en && except.is_none_or(|x| !eq_fold(m, x)))
            .map(|(m, _)| *m)
    }

    fn disabled_with_id(&self, id: i64) -> Option<&'a str> {
        self.by_nexus.get(&id)?.iter().find(|(_, en)| !en).map(|(m, _)| *m)
    }

    /// The Nexus page of a plugin: its LOOT location, else its mod's own page
    /// ([`AdviceInput::nexus_ids`]).
    fn own_page(&self, i: usize, md: Option<&PluginMetadata>) -> Option<i64> {
        md.and_then(|md| md.locations().iter().find_map(|l| sse_id(l.url())))
            .or_else(|| self.pages.get(fold_case(&self.entry(i).origin_name).as_ref()).copied())
    }

    /// Active plugins named outside a `not` (the other mod of a patch message), without `except`.
    fn pos_plugins(&self, refs: &CondRefs, except: Option<usize>) -> Vec<usize> {
        let mut v: Vec<usize> = Vec::new();
        let mut push = |j: usize| {
            if Some(j) != except && !v.contains(&j) {
                v.push(j);
            }
        };
        for r in refs.pos.iter().filter(|r| !r.path.contains('/')) {
            if view::is_regex_path(r.func, &r.path) {
                let Ok(re) = RegexBuilder::new(&format!("^(?:{})$", r.path)).case_insensitive(true).build() else {
                    continue;
                };
                (0..self.items.len()).filter(|&j| self.items.active[j] && re.is_match(&self.items.names[j])).for_each(&mut push);
            } else if has_plugin_extension(&r.path)
                && let Some(j) = self.items.find(&r.path)
                && self.items.active[j]
            {
                push(j);
            }
        }
        v
    }

    /// Literal plugin names under a `not` (what LOOT looks for), without the advising plugin.
    fn neg_plugins(&self, refs: &CondRefs, except: Option<&str>) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for r in &refs.neg {
            let p = r.path.as_str();
            if !has_plugin_extension(p) || p.contains('/') || view::is_regex_path(r.func, p) {
                continue;
            }
            if except.is_some_and(|e| eq_fold(e, p)) || v.iter().any(|x| eq_fold(x, p)) {
                continue;
            }
            v.push(p.to_owned());
        }
        v
    }

    /// The masters test of §1.6: an active non-generator plugin whose masters include the
    /// advising plugin and one of the other mod's plugins.
    fn masters(&self, a: usize, others: &[usize]) -> Masters {
        let ae = self.entry(a);
        let a_masters: HashSet<String> = ae.masters.iter().map(|m| fold_case(m).into_owned()).collect();
        let os: Vec<usize> = others
            .iter()
            .copied()
            .filter(|&o| !self.entry(o).primary && !a_masters.contains(fold_case(&self.entry(o).name).as_ref()))
            .collect();
        if os.is_empty() {
            return Masters::NotApplicable;
        }
        let os_f: HashSet<String> = os.iter().map(|&o| fold_case(&self.entry(o).name).into_owned()).collect();
        let both = |x: usize| x != a && !os.contains(&x) && self.entry(x).masters.iter().any(|m| os_f.contains(fold_case(m).as_ref()));
        let key = fold_case(&ae.name).into_owned();
        let found: Vec<usize> = self.deps.get(&key).into_iter().flatten().copied().filter(|&x| both(x)).collect();
        if let Some(&x) = found.first() {
            let e = self.entry(x);
            let shown: Vec<&str> = e
                .masters
                .iter()
                .filter(|m| eq_fold(m, &ae.name) || os_f.contains(fold_case(m).as_ref()))
                .map(String::as_str)
                .collect();
            let mut line = format!("активен «{}» (мастера: {})", e.name, shown.join(", "));
            if found.len() > 1 {
                line.push_str(&format!("; таких плагинов ещё {}", found.len() - 1));
            }
            return Masters::Found(line);
        }
        let generators: Vec<String> =
            self.gen_deps.get(&key).into_iter().flatten().copied().filter(|&x| both(x)).map(|x| self.entry(x).name.clone()).collect();
        let names: Vec<&str> = std::iter::once(ae.name.as_str()).chain(os.iter().map(|&o| self.entry(o).name.as_str())).collect();
        Masters::NotFound { pair: quoted(&names), generators }
    }

    // --------------------------------------------------------------------------- items

    fn plugin_items(&self, i: usize, md: &PluginMetadata, out: &mut Vec<LootAdviceItem>) {
        for m in md.messages() {
            if self.holds(m.condition()) {
                out.push(self.message(Some(i), Some(md), m));
            }
        }
        for f in md.requirements() {
            out.extend(self.requirement(i, f));
        }
        for f in md.incompatibilities() {
            out.extend(self.incompatibility(i, f));
        }
        if !md.is_regex_plugin() {
            for d in md.dirty_info() {
                out.extend(self.dirty(i, md, d));
            }
        }
    }

    fn base(&self, id: String, group: AdviceGroup, severity: AdviceSeverity, i: Option<usize>) -> LootAdviceItem {
        LootAdviceItem {
            id,
            group,
            severity,
            plugin: i.map(|i| self.items.names[i].clone()),
            mod_name: i.and_then(|i| self.mod_of(i)),
            title: String::new(),
            text: String::new(),
            english: String::new(),
            links: Vec::new(),
            nexus_mod_id: None,
            status: None,
            evidence: Vec::new(),
            action: None,
            hidden: false,
        }
    }

    /// A message of a plugin (`i`) or a general one.
    fn message(&self, i: Option<usize>, md: Option<&PluginMetadata>, m: &Message) -> LootAdviceItem {
        let english = english(m.content());
        let (anchor, subs) = classify(&english, self.ts);
        let group = group_of(&anchor);
        let cond = m.condition().unwrap_or("");
        let owner = i.map_or("general", |i| self.items.names[i].as_str());
        let id = format!("{owner}|{anchor}|{}", short_hash(&[&english, cond]));
        let mut it = self.base(id, group, severity_of(m.message_type()), i);
        it.text = russian(m.content()).unwrap_or_else(|| english.clone());
        it.links = links(&english);
        it.english = english;
        let refs = CondRefs::of(cond);
        let sub = |k: usize| subs.get(k).map(|s| plain(s)).unwrap_or_default();
        let who = i.map(|i| self.readable(i));
        let or_who = |s: String| if s.is_empty() { who.clone().unwrap_or_default() } else { s };
        match group {
            AdviceGroup::Patch => self.patch(&mut it, i, md, &anchor, &subs, &refs),
            AdviceGroup::PatchHub => self.hub(&mut it, &anchor, &subs),
            AdviceGroup::Redundant => self.redundant(&mut it, i, &anchor, &subs, &refs),
            AdviceGroup::Missing => {
                let what = match anchor.as_str() {
                    "missingRequirementXforY" if !sub(1).is_empty() => format!("{} (для {})", sub(0), sub(1)),
                    _ => or_who(sub(0)),
                };
                it.title = match anchor.as_str() {
                    "requiresResources" => format!("Не хватает ресурсов: {what}"),
                    "requiresMCM_X" => format!("Не хватает MCM: {what}"),
                    _ => format!("Не хватает: {what}"),
                };
                self.nexus_action(&mut it);
            }
            AdviceGroup::Conflict => {
                let (x, y) = match (anchor.as_str(), &who) {
                    ("incompatible", _) | (_, None) => (sub(0), sub(1)),
                    (_, Some(w)) => (w.clone(), sub(0)),
                };
                let parts: Vec<&str> = [x.as_str(), y.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
                it.title = format!("Совместимость: {}", parts.join(" и "));
            }
            AdviceGroup::Outdated => {
                it.title = match &who {
                    Some(w) => format!("Устаревшая версия: {w}"),
                    None => format!("Устаревшая версия: {}", sub(0)),
                };
                self.nexus_action(&mut it);
            }
            AdviceGroup::Note | AdviceGroup::Dirty => {
                it.title = match i {
                    Some(i) => format!("Заметка LOOT: {}", self.items.names[i]),
                    None => "Заметка LOOT: вся сборка".to_owned(),
                };
            }
        }
        if !cond.is_empty() {
            it.evidence.push(format!("условие LOOT: {cond}"));
        }
        it
    }

    /// The first Skyrim SE Nexus link becomes the page and «Открыть страницу».
    fn nexus_action(&self, it: &mut LootAdviceItem) {
        if let Some(id) = it.links.iter().find_map(|u| sse_id(u)) {
            it.nexus_mod_id = Some(id);
            it.action = Some(AdviceAction::OpenNexus { mod_id: id });
        }
    }

    /// Group `patch`: §5.1 step 5.
    fn patch(
        &self,
        it: &mut LootAdviceItem,
        i: Option<usize>,
        md: Option<&PluginMetadata>,
        anchor: &str,
        subs: &[String],
        refs: &CondRefs,
    ) {
        let a_name = i.map(|i| self.items.names[i].as_str());
        let a_mod = i.and_then(|i| self.mod_of(i));
        let others = self.pos_plugins(refs, i);
        let other_label = subs
            .first()
            .map(|s| plain(s))
            .filter(|s| !s.is_empty() && !s.starts_with("http"))
            .or_else(|| others.first().map(|&o| self.readable(o)))
            .unwrap_or_else(|| "другой мод".to_owned());
        let pair = match i {
            Some(i) => format!("{} + {other_label}", self.readable(i)),
            None => other_label,
        };
        let own_page = matches!(anchor, "patchProvided" | "patchIncluded");
        let page = if own_page {
            i.and_then(|i| self.own_page(i, md))
        } else {
            subs.iter().rev().find_map(|s| first_sse_id(s)).or_else(|| it.links.iter().find_map(|u| sse_id(u)))
        };
        it.nexus_mod_id = page;
        if let Some(a) = a_name {
            let mut names = vec![a];
            names.extend(others.iter().map(|&o| self.items.names[o].as_str()));
            it.evidence.push(match names.len() {
                1 => format!("активен «{a}»"),
                _ => format!("активны {}", quoted(&names)),
            });
        }
        let wanted: Vec<String> = self
            .neg_plugins(refs, a_name)
            .into_iter()
            .filter(|n| !others.iter().any(|&o| eq_fold(&self.items.names[o], n)))
            .collect();

        // 1. The patch LOOT looks for is in the build but off. A `not` may also name an
        // alternative that is no patch (another overhaul): only a plugin that masters one side of
        // the pair counts.
        let pair_names: Vec<&str> =
            i.into_iter().chain(others.iter().copied()).map(|j| self.items.names[j].as_str()).collect();
        let patches_pair = |masters: &[String]| {
            pair_names.is_empty() || masters.iter().any(|m| pair_names.iter().any(|p| eq_fold(p, m)))
        };
        let mut status = None;
        for n in &wanted {
            match self.items.find(n) {
                Some(j) if !self.items.active[j] && patches_pair(&self.entry(j).masters) => {
                    let e = self.entry(j);
                    it.evidence.push(format!("«{}» есть в сборке, но выключен (мод «{}»)", e.name, e.origin_name));
                    it.action = Some(AdviceAction::EnablePlugin { plugin: e.name.clone() });
                    status = Some(PatchStatus::Disabled);
                }
                None => {
                    if let Some((m, _)) = self
                        .in_disabled_mod(n)
                        .and_then(|m| Some((m, read_header(&m.path.as_ref()?.join(n)).ok()?)))
                        .filter(|(_, h)| patches_pair(&h.masters))
                    {
                        it.evidence.push(format!("«{n}» лежит в выключенном моде «{}»", m.name));
                        it.action = Some(AdviceAction::EnablePlugin { plugin: n.clone() });
                        status = Some(PatchStatus::Disabled);
                    }
                }
                Some(_) => {}
            }
            if status.is_some() {
                break;
            }
        }
        let looked_for = |it: &mut LootAdviceItem| {
            for n in wanted.iter().filter(|n| self.items.find(n).is_none()).take(3) {
                it.evidence.push(format!("LOOT проверяет «{n}» — такого плагина в сборке нет"));
            }
        };
        // 2. Covered under another name: the masters test, or another mod with the patch page's id.
        let test = match i {
            Some(a) if status.is_none() => self.masters(a, &others),
            _ => Masters::NotApplicable,
        };
        if let Masters::Found(line) = &test {
            it.evidence.push(line.clone());
            looked_for(it);
            status = Some(PatchStatus::Covered);
        }
        // A mod from the patch page is only a hint (design §5.1): LOOT's condition still found no patch plugin
        // (the page may be a compilation installed without this option), so the patch stays missing.
        let mut page_mod = false;
        if status.is_none()
            && !own_page
            && let Some(id) = page
            && let Some(m) = self.enabled_with_id(id, a_mod.as_deref())
        {
            it.evidence.push(format!(
                "мод «{m}» со страницы патча (Nexus {id}) стоит, но плагина патча нет — возможно, при установке не отметили эту опцию"
            ));
            page_mod = true;
        }
        // 3. In the advising mod's installer, whose archive is still on disk.
        if status.is_none()
            && anchor == "patchIncluded"
            && let Some(me) = i.and_then(|i| self.mod_entry(i))
            && let Some(archive) = self.archive_on_disk(me)
        {
            let file = archive.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            let dir = archive.parent().map(|p| p.display().to_string()).unwrap_or_default();
            it.evidence.push(format!("архив «{file}» есть на диске: {dir}"));
            it.action = Some(AdviceAction::Reinstall { mod_name: me.name.clone(), archive: archive.display().to_string() });
            status = Some(PatchStatus::InInstaller);
        }
        // 4. Absent.
        let status = status.unwrap_or(PatchStatus::Absent);
        if status == PatchStatus::Absent {
            looked_for(it);
            if let Masters::NotFound { pair, generators } = &test {
                let mut line = format!("ни один активный плагин не использует {pair} как мастера");
                if !generators.is_empty() {
                    let g: Vec<&str> = generators.iter().map(String::as_str).collect();
                    line.push_str(&format!(" (кроме генераторов {} — они не патчи)", quoted(&g)));
                }
                it.evidence.push(line);
            }
            // A CBBE BodySlide patch in a 3BA build: the 3BA sets often replace it (LOOT cannot tell).
            if pair_names.iter().any(|p| eq_fold(p, "CBBE.esp")) && self.items.find("3BBB.esp").is_some_and(|j| self.items.active[j]) {
                it.evidence.push(
                    "в сборке 3BA (активен «3BBB.esp»): наборы BodySlide для CBBE часто заменены наборами 3BA — если они у вас стоят, нажмите «Скрыть»"
                        .to_string(),
                );
            }
            if let Some(id) = page {
                if !own_page && !page_mod {
                    match self.disabled_with_id(id) {
                        Some(m) => it.evidence.push(format!("мод «{m}» со страницы {id} есть, но выключен")),
                        None => it.evidence.push(format!("мода со страницы {id} в сборке нет")),
                    }
                }
                it.action = Some(AdviceAction::OpenNexus { mod_id: id });
            }
        }
        it.status = Some(status);
        it.title = match (status, anchor) {
            (PatchStatus::Disabled, _) => format!("Патч выключен: {pair}"),
            (PatchStatus::Covered, _) => format!("Похоже, уже есть: {pair}"),
            (PatchStatus::InInstaller, _) => format!("Патч есть в установщике: {pair}"),
            (_, "patchUnavailable") => format!("Патча пока нет: {pair}"),
            (_, "patchUpdateAvailable") => format!("Обновите патч: {}", i.map_or(pair.clone(), |i| self.items.names[i].clone())),
            _ => format!("Нет патча: {pair}"),
        };
    }

    /// Group `patch-hub`.
    fn hub(&self, it: &mut LootAdviceItem, anchor: &str, subs: &[String]) {
        let hub = (if anchor == "compatPatchForX" { subs.get(1) } else { subs.first() }).cloned().unwrap_or_default();
        let name = plain(&hub);
        it.title = format!("Сборник патчей: {}", if name.is_empty() { "без названия" } else { &name });
        let id = first_sse_id(&hub).or_else(|| it.links.iter().find_map(|u| sse_id(u)));
        it.nexus_mod_id = id;
        match id.map(|id| (id, self.enabled_with_id(id, None))) {
            Some((id, Some(m))) => {
                it.evidence.push(format!("стоит мод «{m}» (страница {id})"));
                it.status = Some(PatchStatus::HubInstalled);
            }
            Some((id, None)) => {
                it.evidence.push(match self.disabled_with_id(id) {
                    Some(m) => format!("мод «{m}» со страницы {id} есть, но выключен"),
                    None => format!("мода со страницы {id} в сборке нет"),
                });
                it.action = Some(AdviceAction::OpenNexus { mod_id: id });
                it.status = Some(PatchStatus::Absent);
            }
            None => it.status = Some(PatchStatus::Absent),
        }
    }

    /// Group `redundant`: which plugin is the extra one, and «Выключить».
    fn redundant(&self, it: &mut LootAdviceItem, i: Option<usize>, anchor: &str, subs: &[String], refs: &CondRefs) {
        let others = self.pos_plugins(refs, i);
        let sub0 = subs.first().map(|s| plain(s)).unwrap_or_default();
        let sub_plugin = || self.items.find(&sub0).filter(|&j| self.items.active[j] && Some(j) != i);
        let (target, keeper) = if anchor == "includesX" {
            (others.first().copied().or_else(sub_plugin), i)
        } else {
            (i, others.first().copied().or_else(sub_plugin))
        };
        let name = |j: usize| self.items.names[j].clone();
        it.title = format!(
            "Лишний плагин: {}",
            target.map(name).unwrap_or_else(|| if sub0.is_empty() { i.map(name).unwrap_or_default() } else { sub0.clone() })
        );
        match (target, keeper) {
            (Some(t), Some(k)) if anchor == "useOnlyOneX" => {
                it.evidence.push(format!("активны «{}» и «{}» — нужен только один", name(t), name(k)));
            }
            (Some(t), Some(k)) => {
                it.evidence.push(format!("«{}» уже входит в «{}» — оба активны", name(t), name(k)));
            }
            (Some(t), None) => it.evidence.push(format!("активен «{}»", name(t))),
            _ => {}
        }
        if let Some(t) = target
            && self.items.active[t]
            && !self.entry(t).force_loaded
            && !self.entry(t).primary
        {
            it.action = Some(AdviceAction::DisablePlugin { plugin: name(t) });
        }
    }

    /// LOOT's install check: a requirement whose file is missing, whose plugin is inactive, or
    /// whose version constraint fails.
    fn requirement(&self, i: usize, f: &File) -> Option<LootAdviceItem> {
        if !self.holds(f.condition()) {
            return None;
        }
        let n = f.name().as_str();
        let exists = self.value(&file_cond(n))?;
        let is_plugin = has_plugin_extension(n);
        let active = is_plugin && self.value(&active_cond(n)) == Some(true);
        let constraint = match f.constraint() {
            Some(c) => self.value(c)?,
            None => true,
        };
        let kind = if !exists {
            "missing"
        } else if is_plugin && !active {
            "inactive"
        } else if !constraint {
            "version"
        } else {
            return None;
        };
        let plugin = self.items.names[i].clone();
        let cond = f.condition().unwrap_or("");
        let id = format!("{plugin}|req|{}", short_hash(&[n, cond, f.constraint().unwrap_or(""), kind]));
        let mut it = self.base(id, AdviceGroup::Missing, AdviceSeverity::Error, Some(i));
        let display = f.display_name().map(plain).filter(|d| !d.is_empty()).unwrap_or_else(|| n.to_owned());
        let (ru, en) = match kind {
            "missing" => (
                format!("Для «{plugin}» нужен «{display}», но его нет в сборке."),
                format!("This plugin requires \"{n}\" to be installed, but it is missing."),
            ),
            "inactive" => (
                format!("Для «{plugin}» нужен «{n}», но он выключен."),
                format!("This plugin requires \"{n}\" to be active, but it is inactive."),
            ),
            _ => (
                format!("Для «{plugin}» нужна подходящая версия «{display}» — установленная не подходит."),
                format!("This plugin requires a compatible version of \"{n}\"."),
            ),
        };
        it.title = match kind {
            "missing" => format!("Не хватает: {display}"),
            "inactive" => format!("Нужный плагин выключен: {n}"),
            _ => format!("Не та версия: {display}"),
        };
        self.texts(&mut it, ru, en, f.display_name().unwrap_or(""), f.detail());
        match kind {
            "missing" => match is_plugin.then(|| self.in_disabled_mod(n)).flatten() {
                Some(m) => {
                    it.evidence.push(format!("«{n}» лежит в выключенном моде «{}»", m.name));
                    it.action = Some(AdviceAction::EnablePlugin { plugin: n.to_owned() });
                }
                None => {
                    let root = if n.starts_with("../") { " (с учётом папок Root)" } else { "" };
                    it.evidence.push(format!("«{n}» нет ни в одном включённом моде и в папке игры{root}"));
                    self.nexus_action(&mut it);
                }
            },
            "inactive" => {
                let origin = self.items.find(n).map(|j| self.entry(j).origin_name.clone()).unwrap_or_default();
                it.evidence.push(format!("«{n}» есть в сборке (мод «{origin}»), но выключен"));
                it.action = Some(AdviceAction::EnablePlugin { plugin: n.to_owned() });
            }
            _ => {
                it.evidence.push(format!("условие версии LOOT не выполнено: {}", f.constraint().unwrap_or("")));
                self.nexus_action(&mut it);
            }
        }
        if !cond.is_empty() {
            it.evidence.push(format!("условие LOOT: {cond}"));
        }
        Some(it)
    }

    /// LOOT's install check: an incompatible file present (a plugin: active).
    fn incompatibility(&self, i: usize, f: &File) -> Option<LootAdviceItem> {
        if !self.holds(f.condition()) {
            return None;
        }
        let n = f.name().as_str();
        if !self.value(&file_cond(n))? {
            return None;
        }
        let is_plugin = has_plugin_extension(n);
        if is_plugin && self.value(&active_cond(n)) != Some(true) {
            return None;
        }
        if let Some(c) = f.constraint()
            && self.value(c) != Some(true)
        {
            return None;
        }
        let plugin = self.items.names[i].clone();
        let cond = f.condition().unwrap_or("");
        let id = format!("{plugin}|inc|{}", short_hash(&[n, cond, f.constraint().unwrap_or("")]));
        let mut it = self.base(id, AdviceGroup::Conflict, AdviceSeverity::Error, Some(i));
        let display = f.display_name().map(plain).filter(|d| !d.is_empty()).unwrap_or_else(|| n.to_owned());
        it.title = format!("Совместимость: {} и {display}", self.readable(i));
        self.texts(
            &mut it,
            format!("«{plugin}» несовместим с «{display}», но оба есть в сборке."),
            format!("This plugin is incompatible with \"{n}\", but both are present."),
            f.display_name().unwrap_or(""),
            f.detail(),
        );
        it.evidence.push(match self.items.find(n) {
            Some(j) if is_plugin => format!("активны «{plugin}» и «{}» (мод «{}»)", self.entry(j).name, self.entry(j).origin_name),
            _ => format!("«{n}» есть в сборке"),
        });
        if !cond.is_empty() {
            it.evidence.push(format!("условие LOOT: {cond}"));
        }
        Some(it)
    }

    /// Dirty info whose CRC (and condition) matches the plugin.
    fn dirty(&self, i: usize, md: &PluginMetadata, d: &PluginCleaningData) -> Option<LootAdviceItem> {
        if self.value(&dirty_cond(md, d)) != Some(true) {
            return None;
        }
        let plugin = self.items.names[i].clone();
        let id = format!("{plugin}|dirty|{:08X}", d.crc());
        let mut it = self.base(id, AdviceGroup::Dirty, AdviceSeverity::Warn, Some(i));
        it.title = format!("Грязный плагин: {plugin}");
        let (itm, udr, nav) =
            (d.itm_count() as usize, d.deleted_reference_count() as usize, d.deleted_navmesh_count() as usize);
        let mut ru: Vec<String> = Vec::new();
        let mut en: Vec<String> = Vec::new();
        if itm > 0 {
            ru.push(count(itm, ["ITM-запись", "ITM-записи", "ITM-записей"]));
            en.push(format!("{itm} ITM records"));
        }
        if udr > 0 {
            ru.push(count(udr, ["удалённая ссылка", "удалённые ссылки", "удалённых ссылок"]));
            en.push(format!("{udr} deleted references"));
        }
        if nav > 0 {
            ru.push(count(nav, ["удалённый навмеш", "удалённых навмеша", "удалённых навмешей"]));
            en.push(format!("{nav} deleted navmeshes"));
        }
        let util = d.cleaning_utility();
        let ru = format!(
            "LOOT знает эту версию плагина как «грязную»{}. Почистить: {util}.",
            if ru.is_empty() { String::new() } else { format!(": {}", ru.join(", ")) }
        );
        let en = format!(
            "{}. Clean with {util}.",
            if en.is_empty() { "This plugin is dirty".to_owned() } else { format!("Contains {}", en.join(", ")) }
        );
        self.texts(&mut it, ru, en, "", d.detail());
        it.evidence.push(format!("CRC файла {:08X} совпадает с «грязной» версией из masterlist", d.crc()));
        it.evidence.push(format!("файл: {}", self.entry(i).path.display()));
        Some(it)
    }

    /// Text, English and links of a DXMod-worded item, with LOOT's detail appended.
    fn texts(&self, it: &mut LootAdviceItem, ru: String, en: String, display: &str, detail: &[MessageContent]) {
        let detail_en = english(detail);
        let detail_ru = russian(detail).unwrap_or_else(|| detail_en.clone());
        let join = |a: String, b: &str| if b.is_empty() { a } else { format!("{a}\n\n{b}") };
        it.links = links(&format!("{display} {detail_en}"));
        it.text = join(ru, &detail_ru);
        it.english = join(en, &detail_en);
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    const PRELUDE: &str = "common:\n  - &useX\n    type: warn\n    content:\n      - lang: en\n        text: 'Use {0} instead.'\n  \
         - &patchX\n    type: say\n    content:\n      - lang: en\n        text: 'Seems to use **{0}**; patch: {1}'\n      \
         - lang: ru\n        text: 'x'\n  - &swap\n    type: say\n    content:\n      - lang: de\n        text: 'nein {0}'\n      \
         - lang: en\n        text: \"Install {1} after {0} (\\\"quoted\\\")\"\n";

    #[test]
    fn templates_classify_and_text_helpers() {
        let ts = templates(PRELUDE);
        assert_eq!(ts.len(), 3);
        let (k, subs) = classify(
            "Seems to use **Big Mountains**; patch: [P](https://www.nexusmods.com/skyrimspecialedition/mods/900001/)",
            &ts,
        );
        assert_eq!(k, "patchX");
        assert_eq!(subs[0], "Big Mountains");
        assert_eq!(first_sse_id(&subs[1]), Some(900_001));
        assert_eq!(plain(&subs[1]), "P");
        // `{1}` before `{0}`: substitutions by index; a double-quoted text.
        let (k, subs) = classify("Install B.esp after A.esp (\"quoted\")", &ts);
        assert_eq!((k.as_str(), subs), ("swap", vec!["A.esp".to_owned(), "B.esp".to_owned()]));
        assert_eq!(classify("Use Foo instead.", &ts).0, "useX");
        assert_eq!(classify("Something else.", &ts).0, "custom");
        let n: Vec<String> = negated(
            r#"active("A.esp") and not active("B.esp") and not (file("C.esp") or active("D.esm")) and notactive("E.esp")"#,
        )
        .into_iter()
        .map(|r| r.path)
        .collect();
        assert_eq!(n, ["B.esp", "C.esp", "D.esm"]);
        let r = CondRefs::of(r#"active("A.esp") and not active("B.esp")"#);
        assert_eq!(r.pos.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(), ["A.esp"]);
        assert_eq!(sse_id("https://www.nexusmods.com/skyrim/mods/5"), None);
        assert_eq!(links("see https://a.example/x. and [y](https://b.example/y)"), ["https://a.example/x", "https://b.example/y"]);
        assert_eq!(quoted(&["A", "B", "C"]), "«A», «B» и «C»");
        assert_eq!(count(3, ["ITM-запись", "ITM-записи", "ITM-записей"]), "3 ITM-записи");
        assert_eq!(group_of("missingRequirementXforPlugin"), AdviceGroup::Missing);
        assert_eq!(group_of("useVersionNon"), AdviceGroup::Outdated);
        assert_eq!(group_of("custom"), AdviceGroup::Note);
        assert_ne!(short_hash(&["a", "b"]), short_hash(&["ab", ""]));
        assert_eq!(short_hash(&["a", "b"]).len(), 8);
    }

    #[test]
    fn contract_json_shape() {
        let it = LootAdviceItem {
            id: "A.esp|patch3rdParty|00000000".into(),
            group: AdviceGroup::PatchHub,
            severity: AdviceSeverity::Warn,
            plugin: Some("A.esp".into()),
            mod_name: Some("A".into()),
            title: "t".into(),
            text: "x".into(),
            english: "x".into(),
            links: vec![],
            nexus_mod_id: Some(5),
            status: Some(PatchStatus::InInstaller),
            evidence: vec![],
            action: Some(AdviceAction::Reinstall { mod_name: "A".into(), archive: "C:\\a.7z".into() }),
            hidden: false,
        };
        let v = serde_json::to_value(&it).unwrap();
        assert_eq!(v["group"], "patch-hub");
        assert_eq!(v["severity"], "warn");
        assert_eq!(v["mod"], "A");
        assert_eq!(v["nexusModId"], 5);
        assert_eq!(v["status"], "in-installer");
        assert_eq!(v["action"], serde_json::json!({ "kind": "reinstall", "mod": "A", "archive": "C:\\a.7z" }));
        let open = serde_json::to_value(AdviceAction::OpenNexus { mod_id: 7 }).unwrap();
        assert_eq!(open, serde_json::json!({ "kind": "open-nexus", "modId": 7 }));
        let en = serde_json::to_value(AdviceAction::EnablePlugin { plugin: "P.esp".into() }).unwrap();
        assert_eq!(en, serde_json::json!({ "kind": "enable-plugin", "plugin": "P.esp" }));
        assert_eq!(serde_json::to_value(PatchStatus::HubInstalled).unwrap(), "hub-installed");
        let mut a = LootAdvice::empty(MasterlistInfo { present: false, source: String::new(), updated: None, revision: None }, vec![]);
        a.items.push(it);
        let v = serde_json::to_value(&a).unwrap();
        for k in ["masterlist", "items", "counts", "checkedAt", "running", "ms", "notes"] {
            assert!(v.get(k).is_some(), "{k} missing in {v}");
        }
        for k in ["patches", "errors", "notes", "hidden"] {
            assert!(v["counts"].get(k).is_some(), "counts.{k} missing");
        }
        let back: LootAdvice = serde_json::from_value(v).unwrap();
        assert_eq!(back, a);
    }

    #[test]
    fn the_same_hub_advised_by_several_plugins_is_one_item() {
        let hub = |id: &str, plugin: &str, page: Option<i64>, group: AdviceGroup| LootAdviceItem {
            id: id.into(),
            group,
            severity: AdviceSeverity::Say,
            plugin: Some(plugin.into()),
            mod_name: None,
            title: "Сборник патчей: Hub".into(),
            text: String::new(),
            english: String::new(),
            links: vec![],
            nexus_mod_id: page,
            status: Some(PatchStatus::HubInstalled),
            evidence: vec!["стоит мод «Hub»".into()],
            action: None,
            hidden: false,
        };
        let mut list = vec![
            hub("A.esp|compatPatch|1", "A.esp", Some(900101), AdviceGroup::PatchHub),
            hub("B.esp|patch3rdParty|2", "B.esp", Some(900101), AdviceGroup::Patch),
            hub("C.esp|compatPatch|3", "C.esp", Some(900101), AdviceGroup::PatchHub),
            hub("D.esp|compatPatch|4", "D.esp", Some(900102), AdviceGroup::PatchHub),
            hub("E.esp|compatPatch|5", "E.esp", None, AdviceGroup::PatchHub),
        ];
        // «No patch exists yet» is not a patch to get.
        let mut none_yet = hub("X.esp|patchUnavailable|9", "X.esp", None, AdviceGroup::Patch);
        none_yet.status = Some(PatchStatus::Absent);
        assert!(!none_yet.counts_as_patch());
        let mut absent = hub("X.esp|patch3rdParty|9", "X.esp", Some(900103), AdviceGroup::Patch);
        absent.status = Some(PatchStatus::Absent);
        assert!(absent.counts_as_patch());
        merge_hubs(&mut list);
        let ids: Vec<&str> = list.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["A.esp|compatPatch|1", "B.esp|patch3rdParty|2", "D.esp|compatPatch|4", "E.esp|compatPatch|5"], "a patch item with the same page is not a hub");
        assert_eq!(list[0].evidence, ["стоит мод «Hub»", "этот же сборник советует и «C.esp»"]);
    }
}
