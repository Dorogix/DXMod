//! «Русификатор-радар», stage A (design note `docs\notes\ru-radar-design.md` §3, decisions §8):
//! the pure part of the local, read-only scan of a Russian game — which mods show English text,
//! which MCM menus show `$keys`, and where a later plugin brings English names back over Russian
//! ones.
//!
//! - [`text`]: string classification (≥ 2 Cyrillic letters and ≥ 30 % of the letters → Cyrillic,
//!   ≥ 2 Latin letters → Latin), UTF-8 / CP1251 decoding, the visible / hidden / character-creation
//!   record types, Russian type labels, the 90 % / 10 % class bands;
//! - [`walk`]: the streaming text walk of one plugin (any size, compressed records, `XXXX`,
//!   localized plugins through their tables), with the names for the final-name pass;
//! - [`strings`]: `.strings / .dlstrings / .ilstrings` tables;
//! - [`mcm`]: translation files (`ru` / `mixed` / `english-copy` / `missing` / `other-only`, key
//!   coverage), MCM Helper `config.json` literals, the UTF-16 LE copy of an English file;
//! - [`names`]: the final-name pass and its regressions;
//! - [`cache`]: the binary form of walk results (the app's cache by path + size + mtime);
//! - [`assemble`]: owners, plugin and menu verdicts, mod statuses, weights and Russian reasons —
//!   the contract types of `app\src\api\contract.ts` («Русификатор-радар», stage A), plus the
//!   stage B types of the Nexus search (`RuSearchResult`, `RuSearchStatus`…), which the app fills
//!   (`RuModRow.search`, `RuRadarReport.search` / `nexusConnected`);
//! - stage C, «Поставить перевод»: [`compare`] (the structural comparison of a translation plugin
//!   with the build's copy: masters, HEDR count, record set, non-text hashes) and [`install`] (the
//!   contract types `RuInstallPlan`, `RuPluginCheck`, … and the plan's verdicts and texts); the app
//!   fills `RuRadarReport.translations`;
//! - stage D, «Русские названия» through Dynamic String Distributor (§12): [`dsd`] (DSD JSON files
//!   read and merged in DSD's order for the final-name pass, the files DXMod writes, the contract
//!   types `RuNamesState` / `RuNamesPlan` and their computation); the app fills
//!   `RuRadarReport.names` and `RuRegression.fixed` / `included`.
//!
//! Owner attribution (§3.1 #2): an active plugin belongs to the lowest-priority mod that ships it;
//! a menu to the provider of its `_ENGLISH.txt` (archives count below loose files), else of its
//! lowest file. Higher copies are translations when they bring Russian text over an English owner
//! copy («Перевод: …»), else copies; so a translation installed as its own mod counts for the
//! original and tool copies (`ESLifier_Output`) never become rows. Verdicts use the copy the game
//! loads.

pub mod cache;
pub mod compare;
pub mod dsd;
pub mod install;
pub mod mcm;
pub mod names;
pub mod strings;
pub mod text;
pub mod walk;

#[cfg(test)]
mod dsd_tests;
#[cfg(test)]
mod install_tests;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use install::{
    RuCheckVerdict, RuInstallPlan, RuInstallRequest, RuInstalledTranslation, RuMenuCheck, RuOtherFiles, RuPluginCheck,
    RuStringsCheck, RuTranslationSource,
};
pub use dsd::{NAMES_MOD, RuNamesDsd, RuNamesPlan, RuNamesPlanPlugin, RuNamesSkip, RuNamesState};
pub use mcm::{ConfigText, MenuMap, MenuVerdict, RuMenuState};
pub use text::RuTextClass;
pub use walk::{NameRec, PluginText, TypeText, WalkOptions};

use text::{count, num, type_label, type_str, STRINGS};

/// The DXMod-made mod with Russian copies of English MCM files (§8).
pub const COPY_MOD: &str = "DXMod - MCM на английском (вместо $ключей)";
/// Why a copy is not written over a file of the copy mod.
pub const HAND_EDITED: &str = "в моде-копии уже есть свой файл (изменён вручную) — не трогаю";
/// Weight of a «мелочь».
pub const MINOR_MAX: u32 = 3;
/// Plugin slots of full plugins.
pub const MAX_FULL: u32 = 254;

// ------------------------------------------------------------------------------ contract types

/// `RuStatus`: «Есть русский» / «Частично» / «Нет русского» / «Нечего переводить».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuStatus {
    Ru,
    Partial,
    None,
    Nothing,
}

/// `RuTypeCount`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuTypeCount {
    #[serde(rename = "type")]
    pub ty: String,
    pub label: String,
    pub latin: u32,
    pub cyrillic: u32,
}

/// `RuPlugin.strings`: the `_russian` tables of a localized plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuStrings {
    Full,
    Partial,
    Missing,
    English,
}

/// Where a file comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileSource {
    Loose,
    Bsa,
}

/// `RuPlugin`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuPlugin {
    pub name: String,
    pub localized: bool,
    pub light: bool,
    pub text: RuTextClass,
    pub cyrillic: u32,
    pub latin: u32,
    pub chargen_latin: u32,
    pub by_type: Vec<RuTypeCount>,
    pub examples: Vec<String>,
    pub strings: Option<RuStrings>,
    pub strings_in: Option<FileSource>,
    pub winner_mod: String,
    pub hidden_russian_in: Option<String>,
}

/// `RuMenu.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MenuKind {
    Txt,
    McmHelper,
    Script,
}

/// `RuMenu`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuMenu {
    pub base: String,
    pub state: RuMenuState,
    pub source: FileSource,
    pub provider: String,
    pub keys_total: u32,
    pub keys_missing: u32,
    pub plugin_match: bool,
    pub kind: MenuKind,
    pub dxmod_copy: bool,
}

/// `RuModRow.nexus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuNexus {
    pub mod_id: i64,
    pub version: Option<String>,
    pub file_id: Option<i64>,
}

/// `RuModRow`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuModRow {
    pub mod_id: u32,
    pub name: String,
    pub status: RuStatus,
    pub weight: u32,
    pub minor: bool,
    pub plugins: Vec<RuPlugin>,
    pub menus: Vec<RuMenu>,
    pub translated_by: Vec<String>,
    pub own_patch: bool,
    pub nexus: Option<RuNexus>,
    pub reasons: Vec<String>,
    pub hidden: bool,
    /// Stage B: the last Nexus search for this mod (cached); `None` = never searched. Set by the
    /// app (`ru_radar::search`), never by [`assemble`].
    #[serde(default)]
    pub search: Option<RuSearchResult>,
}

// ------------------------------------------------------------------------------ stage B types

/// `RuSearchState` (stage B, the Nexus search).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuSearchState {
    Found,
    Maybe,
    None,
    NotOriginal,
    Error,
}

/// `RuFileCategory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuFileCategory {
    Main,
    Update,
    Optional,
    Old,
    Misc,
    Archived,
}

/// `RuCandidate.confidence`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuConfidence {
    Translation,
    Maybe,
}

/// `RuCandidate.versionMatch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuVersionMatch {
    Same,
    Older,
    Newer,
    Unknown,
}

/// `RuCandidateFile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuCandidateFile {
    pub file_id: i64,
    pub name: String,
    pub version: Option<String>,
    pub category: RuFileCategory,
    pub uploaded_at: Option<String>,
    pub size_bytes: Option<u64>,
    pub description: String,
}

/// `RuCandidate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuCandidate {
    pub nexus_mod_id: i64,
    pub title: String,
    pub author: String,
    pub version: Option<String>,
    pub updated_at: Option<String>,
    pub adult: bool,
    pub url: String,
    pub confidence: RuConfidence,
    pub why: Vec<String>,
    pub requires_original: bool,
    pub for_version: Option<String>,
    pub version_match: RuVersionMatch,
    pub installed_as: Option<String>,
    pub enabled: bool,
    pub files: Option<Vec<RuCandidateFile>>,
    pub downloads: Option<i64>,
}

/// `RuSearchResult.original`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuOriginalPage {
    pub title: String,
    pub version: Option<String>,
    pub adult: bool,
}

/// `RuSearchResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuSearchResult {
    pub state: RuSearchState,
    pub checked_at: String,
    pub original: Option<RuOriginalPage>,
    pub candidates: Vec<RuCandidate>,
    pub note: Option<String>,
}

/// `RuSearchStatus`: the running or last search of this session.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuSearchStatus {
    pub running: bool,
    pub done: u32,
    pub total: u32,
    pub requests: u32,
    pub notice: Option<String>,
}

/// `RuRegression.byType` item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuRegressionType {
    #[serde(rename = "type")]
    pub ty: String,
    pub label: String,
    pub count: u32,
}

/// `RuRegression.examples` item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuRegressionExample {
    pub english: String,
    pub russian: String,
    pub russian_from: String,
}

/// `RuRegression`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuRegression {
    pub plugin: String,
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub records: u32,
    pub by_type: Vec<RuRegressionType>,
    pub examples: Vec<RuRegressionExample>,
    /// `synthesis` / `dyndolod` / `eslifier`.
    pub tool_output: Option<String>,
    /// Stage D: records of this plugin DXMod's DSD file brings back now (same Russian text).
    #[serde(default)]
    pub fixed: u32,
    /// Stage D: not unticked by the owner («Русские названия» covers this plugin).
    #[serde(default = "yes")]
    pub included: bool,
}

fn yes() -> bool {
    true
}

/// `RuRadarReport.progress`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuProgress {
    pub done: u32,
    pub total: u32,
}

/// `RuRadarReport.counts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RuCounts {
    pub ru: u32,
    pub partial: u32,
    pub none: u32,
    pub nothing: u32,
    pub minor: u32,
}

/// `RuRadarReport.slots`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuSlots {
    pub full: u32,
    pub max_full: u32,
}

/// `RuRadarReport`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuRadarReport {
    pub profile: String,
    pub language: String,
    pub notice: Option<String>,
    pub scanned_at: Option<String>,
    pub scanning: bool,
    pub progress: Option<RuProgress>,
    pub counts: RuCounts,
    pub mods: Vec<RuModRow>,
    pub regressions: Vec<RuRegression>,
    pub menus_dollar_keys: u32,
    pub menus_english: u32,
    pub slots: RuSlots,
    pub copy_mod: Option<String>,
    /// Stage B: the running or last Nexus search of this session (set by the app).
    #[serde(default)]
    pub search: Option<RuSearchStatus>,
    /// Stage B: a Nexus key is stored (set by the app).
    #[serde(default)]
    pub nexus_connected: bool,
    /// Stage C: the translations DXMod installed in this profile (set by the app).
    #[serde(default)]
    pub translations: Vec<RuInstalledTranslation>,
    /// Stage D: «Русские названия» through DSD (set by the app's scan; always `Some` from it).
    #[serde(default)]
    pub names: Option<RuNamesState>,
}

impl RuRadarReport {
    /// Recounts `counts` from the rows (hidden rows are not counted).
    pub fn recount(&mut self) {
        let mut c = RuCounts::default();
        for m in self.mods.iter().filter(|m| !m.hidden) {
            match m.status {
                RuStatus::Ru => c.ru += 1,
                RuStatus::Partial => c.partial += 1,
                RuStatus::None => c.none += 1,
                RuStatus::Nothing => c.nothing += 1,
            }
            if m.minor {
                c.minor += 1;
            }
        }
        self.counts = c;
    }

    /// Sets the «Не показывать» flags (`hidden`: folded mod names) and recounts.
    pub fn apply_hidden(&mut self, hidden: &HashSet<String>) {
        for m in &mut self.mods {
            m.hidden = hidden.contains(&doryx_core::text::fold_case(&m.name).into_owned());
        }
        self.recount();
    }
}

/// `RuMenuCopyPlan.items` item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuMenuCopyItem {
    pub base: String,
    pub from: String,
    pub from_mod: String,
    pub keys: u32,
    pub to: String,
}

/// `RuMenuCopyPlan.skipped` item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuMenuSkip {
    pub base: String,
    pub reason: String,
}

/// `RuMenuCopyPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuMenuCopyPlan {
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub exists: bool,
    pub items: Vec<RuMenuCopyItem>,
    pub skipped: Vec<RuMenuSkip>,
    pub blocked: Option<String>,
}

// ------------------------------------------------------------------------------ inputs

/// One layer of the virtual Data folder (index origin order: game Data, mods, Overwrite).
#[derive(Debug, Clone, Default)]
pub struct OriginInfo {
    /// The mod folder name, «Файлы игры (Data)», «Overwrite».
    pub label: String,
    /// `ModRow.id` of a mod; `None` for the game's Data and Overwrite (never rows).
    pub mod_id: Option<u32>,
    pub has_meta: bool,
    pub nexus: Option<RuNexus>,
    pub hidden: bool,
}

/// One copy of a plugin.
#[derive(Debug, Clone)]
pub struct PluginCopy {
    /// Index into the origins.
    pub origin: u32,
    pub text: Arc<PluginText>,
}

/// The `_russian` tables a localized plugin has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StringsFound {
    /// Tables found (0..=3).
    pub found: u8,
    /// Where the first one came from.
    pub source: Option<FileSource>,
}

/// One active plugin, in load order.
#[derive(Debug, Clone)]
pub struct PluginIn {
    pub name: String,
    /// Loads in a light slot.
    pub light: bool,
    /// Ascending priority; the last one is what the game loads.
    pub copies: Vec<PluginCopy>,
    /// Localized plugins.
    pub strings: Option<StringsFound>,
}

/// One file of a menu.
#[derive(Debug, Clone)]
pub struct MenuFileIn {
    /// `english`, `russian`, …
    pub lang: String,
    /// Of the winning copy.
    pub source: FileSource,
    /// Providers, lowest first (archives below loose files); the last one wins.
    pub origins: Vec<u32>,
    /// The parsed winning copy (Russian and English files).
    pub map: Option<Arc<MenuMap>>,
    /// A `_RUSSIAN` file whose winner is DXMod's copy: the best other copy (the highest one that
    /// is not the copy mod's), parsed. Loose files beat archives, so a translation shipped inside
    /// a BSA stays under the copy.
    pub below_copy: Option<BelowCopy>,
}

/// Another copy of a `_RUSSIAN` file under DXMod's copy.
#[derive(Debug, Clone)]
pub struct BelowCopy {
    pub origin: u32,
    pub source: FileSource,
    pub map: Arc<MenuMap>,
}

/// One menu (`Interface\Translations\<base>_*.txt`).
#[derive(Debug, Clone)]
pub struct MenuIn {
    /// Folded base name.
    pub base: String,
    pub files: Vec<MenuFileIn>,
}

/// One MCM Helper config (`MCM\Config\<name>\config.json`).
#[derive(Debug, Clone)]
pub struct ConfigIn {
    pub name: String,
    pub source: FileSource,
    pub origins: Vec<u32>,
    pub text: ConfigText,
}

/// Everything [`assemble`] needs.
#[derive(Debug, Clone, Default)]
pub struct RadarInput {
    pub profile: String,
    pub language: String,
    pub origins: Vec<OriginInfo>,
    pub plugins: Vec<PluginIn>,
    pub menus: Vec<MenuIn>,
    pub configs: Vec<ConfigIn>,
    /// Folded stems of the active plugins (SKSE loads a menu file only for those).
    pub active_stems: HashSet<String>,
    /// The copy mod, when it is in the profile.
    pub copy_mod: Option<String>,
    pub slots_full: u32,
    pub regressions: Vec<RuRegression>,
    pub scanned_at: Option<String>,
}

/// The language notice: `None` when the game is Russian.
pub fn language_notice(language: &str) -> Option<String> {
    (!language.eq_ignore_ascii_case("RUSSIAN")).then(|| format!("Игра не на русском (sLanguage={language})"))
}

// ------------------------------------------------------------------------------ verdicts

/// The verdict of one plugin from the copy the game loads.
pub fn plugin_verdict(p: &PluginIn, labels: &[OriginInfo]) -> RuPlugin {
    let label = |o: u32| labels.get(o as usize).map(|x| x.label.clone()).unwrap_or_default();
    let Some(win) = p.copies.last() else {
        return RuPlugin {
            name: p.name.clone(),
            localized: false,
            light: p.light,
            text: RuTextClass::NoText,
            cyrillic: 0,
            latin: 0,
            chargen_latin: 0,
            by_type: Vec::new(),
            examples: Vec::new(),
            strings: None,
            strings_in: None,
            winner_mod: String::new(),
            hidden_russian_in: None,
        };
    };
    let t = &win.text;
    let (mut cyr, mut lat) = t.visible();
    let mut class = text::text_class(cyr, lat);
    let mut strings = None;
    let mut strings_in = None;
    if t.localized {
        let f = p.strings.unwrap_or_default();
        strings_in = f.source;
        strings = Some(if f.found == 0 {
            // No Russian tables: the game shows no text for these ids.
            cyr = 0;
            lat = t.missing_visible.max(lat);
            class = if lat > 0 { RuTextClass::En } else { RuTextClass::NoText };
            RuStrings::Missing
        } else if f.found < 3 {
            RuStrings::Partial
        } else if class.english() {
            RuStrings::English
        } else {
            RuStrings::Full
        });
    }
    let mut by_type: Vec<&TypeText> = t.by_type.iter().filter(|x| text::is_visible(&x.ty) && (x.lat > 0 || x.cyr > 0)).collect();
    by_type.sort_by(|a, b| b.lat.cmp(&a.lat).then(b.cyr.cmp(&a.cyr)).then(a.ty.cmp(&b.ty)));
    let by_type = by_type
        .into_iter()
        .take(6)
        .map(|x| {
            let s = type_str(&x.ty);
            RuTypeCount { label: type_label(&s), ty: s, latin: x.lat, cyrillic: x.cyr }
        })
        .collect();
    let hidden_russian_in = if class.english() {
        p.copies[..p.copies.len() - 1].iter().rev().find(|c| c.text.class().russian()).map(|c| label(c.origin))
    } else {
        None
    };
    RuPlugin {
        name: p.name.clone(),
        localized: t.localized,
        light: p.light,
        text: class,
        cyrillic: cyr,
        latin: lat,
        chargen_latin: t.chargen_latin(),
        by_type,
        examples: t.examples.iter().map(|(_, s)| s.clone()).collect(),
        strings,
        strings_in,
        winner_mod: label(win.origin),
        hidden_russian_in,
    }
}

/// A menu with its owner and translator (origin indexes).
struct MenuOut {
    menu: RuMenu,
    owner: Option<u32>,
    translator: Option<u32>,
    untranslated: u32,
    /// A Russian translation under DXMod's copy: (its mod, where it lies).
    hidden_by_copy: Option<(String, FileSource)>,
}

fn menu_out(m: &MenuIn, labels: &[OriginInfo], stems: &HashSet<String>, copy_mod: Option<&str>) -> Option<MenuOut> {
    let label = |o: u32| labels.get(o as usize).map(|x| x.label.clone()).unwrap_or_default();
    let file = |lang: &str| m.files.iter().find(|f| f.lang == lang);
    let (ru, en) = (file("russian"), file("english"));
    let other = m.files.iter().any(|f| f.lang != "russian" && f.lang != "english");
    let v = mcm::menu_verdict(ru.and_then(|f| f.map.as_deref()), en.and_then(|f| f.map.as_deref()), other);
    let shown = ru.or(en).or_else(|| {
        let mut others: Vec<&MenuFileIn> = m.files.iter().collect();
        others.sort_by(|a, b| a.lang.cmp(&b.lang));
        others.into_iter().next()
    })?;
    let owner = en
        .and_then(|f| f.origins.first().copied())
        .or_else(|| m.files.iter().filter_map(|f| f.origins.first().copied()).min());
    let ru_winner = ru.and_then(|f| f.origins.last().copied());
    let is_copy = |o: u32| copy_mod.is_some_and(|c| labels.get(o as usize).is_some_and(|x| x.label.eq_ignore_ascii_case(c)));
    let dxmod_copy = ru_winner.is_some_and(is_copy);
    // A translation: another mod's `_RUSSIAN.txt` with Russian text (an English copy is no
    // translation, e.g. a settings loader that ships the English file under both names).
    let mut translator = ru_winner.filter(|&o| {
        matches!(v.state, RuMenuState::Ru | RuMenuState::Mixed)
            && Some(o) != owner
            && !is_copy(o)
            && labels.get(o as usize).is_some_and(|x| x.mod_id.is_some())
    });
    // DXMod's copy wins over a real translation inside an archive (loose files beat archives):
    // the game shows the copy, so the state stays, but the menu is no «нет русского» any more.
    let mut hidden_by_copy = None;
    if dxmod_copy
        && let Some(b) = ru.and_then(|f| f.below_copy.as_ref())
        && !is_copy(b.origin)
        && matches!(mcm::menu_verdict(Some(&b.map), en.and_then(|f| f.map.as_deref()), other).state, RuMenuState::Ru | RuMenuState::Mixed)
    {
        hidden_by_copy = Some((label(b.origin), b.source));
        if Some(b.origin) != owner && labels.get(b.origin as usize).is_some_and(|x| x.mod_id.is_some()) {
            translator = Some(b.origin);
        }
    }
    Some(MenuOut {
        menu: RuMenu {
            base: m.base.clone(),
            state: v.state,
            source: shown.source,
            provider: shown.origins.last().map(|&o| label(o)).unwrap_or_default(),
            keys_total: v.keys_total,
            keys_missing: v.keys_missing,
            plugin_match: stems.contains(&m.base),
            kind: MenuKind::Txt,
            dxmod_copy,
        },
        owner,
        translator,
        untranslated: if hidden_by_copy.is_some() { 0 } else { v.untranslated },
        hidden_by_copy,
    })
}

fn config_out(c: &ConfigIn, labels: &[OriginInfo]) -> Option<MenuOut> {
    if c.text.lat == 0 && c.text.cyr == 0 {
        return None;
    }
    let label = |o: u32| labels.get(o as usize).map(|x| x.label.clone()).unwrap_or_default();
    // English literals only: the menu is English; next to `$keys` or Russian literals: mixed.
    let state = match c.text.class() {
        RuTextClass::Ru | RuTextClass::NoText => RuMenuState::Ru,
        RuTextClass::En | RuTextClass::MostlyEn if c.text.keys == 0 => RuMenuState::EnglishCopy,
        _ => RuMenuState::Mixed,
    };
    Some(MenuOut {
        menu: RuMenu {
            base: doryx_core::text::fold_case(&c.name).into_owned(),
            state,
            source: c.source,
            provider: c.origins.last().map(|&o| label(o)).unwrap_or_default(),
            keys_total: c.text.keys + c.text.lat + c.text.cyr,
            keys_missing: 0,
            plugin_match: true,
            kind: MenuKind::McmHelper,
            dxmod_copy: false,
        },
        owner: c.origins.first().copied(),
        translator: None,
        untranslated: c.text.lat,
        hidden_by_copy: None,
    })
}

/// A judged item of a mod.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Ru,
    En,
    Other,
}

/// «Есть русский» when every item is Russian, «Нет русского» when every item is English (plugins
/// `en` / `mostly-en`, menus `missing` / `english-copy` / `other-only`), «Нечего переводить» with
/// nothing, else «Частично».
fn status_of(items: &[Item]) -> RuStatus {
    if items.is_empty() {
        RuStatus::Nothing
    } else if items.iter().all(|i| *i == Item::Ru) {
        RuStatus::Ru
    } else if items.iter().all(|i| *i == Item::En) {
        RuStatus::None
    } else {
        RuStatus::Partial
    }
}

fn type_list(by_type: &[RuTypeCount]) -> String {
    let parts: Vec<String> = by_type.iter().filter(|t| t.latin > 0).take(3).map(|t| format!("{} {}", t.label, num(u64::from(t.latin)))).collect();
    if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) }
}

fn plugin_reasons(plugins: &[RuPlugin], out: &mut Vec<String>) {
    let several = plugins.iter().filter(|p| p.text != RuTextClass::NoText).count() > 1;
    let named = |p: &RuPlugin, what: &str| if several { format!("Плагин «{}» {what}", p.name) } else { format!("Плагин {what}") };
    // Translations hidden by a higher English copy, one line per (copy, Russian copy).
    let mut hidden: Vec<((&str, &str), u64)> = Vec::new();
    for p in plugins {
        if let Some(h) = &p.hidden_russian_in {
            match hidden.iter_mut().find(|(k, _)| *k == (p.winner_mod.as_str(), h.as_str())) {
                Some((_, n)) => *n += 1,
                None => hidden.push(((p.winner_mod.as_str(), h.as_str()), 1)),
            }
        }
    }
    for ((by, ru), n) in hidden {
        out.push(if n == 1 {
            format!("Перевод скрыт копией из «{by}» (русская копия — в «{ru}»)")
        } else {
            format!("Перевод скрыт копией из «{by}»: {} (русские копии — в «{ru}»)", count(n, ["плагин", "плагина", "плагинов"]))
        });
    }
    let mut shown = 0usize;
    let mut more = 0usize;
    for p in plugins {
        let line = match (p.strings, p.text) {
            (Some(RuStrings::Missing), _) => Some(format!("{}: нет русских файлов строк (strings\\…_russian)", if several { format!("Плагин «{}»", p.name) } else { "Плагин".into() })),
            (Some(RuStrings::English), _) => Some("Русские строки есть, но в них английский текст".to_string()),
            (_, RuTextClass::En | RuTextClass::MostlyEn) => Some(format!("{}: {}{}", named(p, "на английском"), count(u64::from(p.latin), STRINGS), type_list(&p.by_type))),
            (_, RuTextClass::Mixed) => Some(format!(
                "{}: на английском {} из {}{}",
                named(p, "переведён частично"),
                count(u64::from(p.latin), STRINGS),
                num(u64::from(p.latin) + u64::from(p.cyrillic)),
                type_list(&p.by_type)
            )),
            _ => None,
        };
        if let Some(l) = line {
            if shown < 3 {
                out.push(l);
                shown += 1;
            } else {
                more += 1;
            }
        }
        if p.strings == Some(RuStrings::Partial) {
            out.push(format!("Плагин «{}»: русские файлы строк есть не все", p.name));
        }
    }
    if more > 0 {
        out.push(format!("…и ещё {} {}", more, text::plural(more as u64, ["плагин", "плагина", "плагинов"])));
    }
    let chargen: u32 = plugins.iter().map(|p| p.chargen_latin).sum();
    if chargen > 0 {
        out.push(format!("Названия причёсок, глаз и частей головы (RaceMenu) на английском: {}", num(u64::from(chargen))));
    }
}

/// A menu of a row: the menu, its entries without Russian, a translation hidden by the copy.
type MenuEntry = (RuMenu, u32, Option<(String, FileSource)>);

fn menu_reasons(menus: &[MenuEntry], out: &mut Vec<String>) {
    let several = menus.len() > 1;
    let menu = |m: &RuMenu, kind: &str| if several { format!("{kind} «{}»", m.base) } else { kind.to_string() };
    for (m, untranslated, hidden) in menus {
        if let Some((by, source)) = hidden {
            out.push(format!(
                "Перевод меню «{}» из «{by}»{} скрыт копией DXMod — уберите копию",
                m.base,
                if *source == FileSource::Bsa { " (в архиве)" } else { "" }
            ));
            continue;
        }
        if m.kind == MenuKind::McmHelper {
            if m.state != RuMenuState::Ru {
                out.push(format!(
                    "{}: английский текст прямо в config.json ({})",
                    menu(m, "Меню MCM Helper"),
                    count(u64::from(*untranslated), STRINGS)
                ));
            }
            continue;
        }
        if !m.plugin_match {
            out.push(format!("Меню MCM «{}»: загрузка не проверена (нет плагина с таким именем)", m.base));
            continue;
        }
        match m.state {
            RuMenuState::Missing => out.push(format!("{} без русского файла — будут видны $ключи", menu(m, "Меню MCM"))),
            RuMenuState::OtherOnly => out.push(format!("{} без русского и английского файлов — будут видны $ключи", menu(m, "Меню MCM"))),
            RuMenuState::EnglishCopy if m.dxmod_copy => {
                out.push(format!("{}: английский текст из копии DXMod (вместо $ключей)", menu(m, "Меню MCM")))
            }
            RuMenuState::EnglishCopy => out.push(format!("{} — копия английского", menu(m, "Русский файл MCM"))),
            RuMenuState::Mixed => out.push(format!("{} переведён частично", menu(m, "Русский файл MCM"))),
            RuMenuState::Ru => {}
        }
        if m.keys_missing > 0 && m.state != RuMenuState::Missing && m.state != RuMenuState::OtherOnly {
            out.push(format!(
                "В русском файле MCM{} нет {} — {}",
                if several { format!(" «{}»", m.base) } else { String::new() },
                count(u64::from(m.keys_missing), ["ключа", "ключей", "ключей"]),
                if m.keys_missing == 1 { "он будет виден как $ключ" } else { "они будут видны как $ключи" }
            ));
        }
    }
}

/// Owners, verdicts, statuses and reasons: the report (rows sorted by weight, then name).
pub fn assemble(input: &RadarInput) -> RuRadarReport {
    let labels = &input.origins;
    let copy_mod = input.copy_mod.as_deref();
    let is_row = |o: u32| {
        labels.get(o as usize).is_some_and(|x| x.mod_id.is_some() && !copy_mod.is_some_and(|c| x.label.eq_ignore_ascii_case(c)))
    };
    #[derive(Default)]
    struct Acc {
        plugins: Vec<RuPlugin>,
        menus: Vec<MenuEntry>,
        translated_by: Vec<String>,
    }
    let mut rows: BTreeMap<u32, Acc> = BTreeMap::new();
    for p in &input.plugins {
        let v = plugin_verdict(p, labels);
        let Some(owner) = p.copies.first().map(|c| c.origin) else { continue };
        if !is_row(owner) {
            continue;
        }
        let acc = rows.entry(owner).or_default();
        let owner_class = p.copies[0].text.class();
        if owner_class.english() {
            for c in &p.copies[1..] {
                if c.text.class().russian()
                    && let Some(l) = labels.get(c.origin as usize).filter(|x| x.mod_id.is_some())
                    && !acc.translated_by.contains(&l.label)
                {
                    acc.translated_by.push(l.label.clone());
                }
            }
        }
        acc.plugins.push(v);
    }
    let mut dollar = 0u32;
    let mut english = 0u32;
    let menus = input.menus.iter().filter_map(|m| menu_out(m, labels, &input.active_stems, copy_mod));
    let configs = input.configs.iter().filter_map(|c| config_out(c, labels));
    for mo in menus.chain(configs) {
        if mo.menu.kind == MenuKind::Txt {
            if mo.menu.state == RuMenuState::Missing && mo.menu.plugin_match {
                dollar += 1;
            }
            if mo.menu.state == RuMenuState::EnglishCopy {
                english += 1;
            }
        }
        let Some(owner) = mo.owner.filter(|&o| is_row(o)) else { continue };
        let acc = rows.entry(owner).or_default();
        if let Some(t) = mo.translator.and_then(|o| labels.get(o as usize))
            && !acc.translated_by.contains(&t.label)
        {
            acc.translated_by.push(t.label.clone());
        }
        acc.menus.push((mo.menu, mo.untranslated, mo.hidden_by_copy));
    }
    let mut mods: Vec<RuModRow> = Vec::with_capacity(rows.len());
    for (owner, mut acc) in rows {
        let o = &labels[owner as usize];
        acc.menus.sort_by(|a, b| a.0.base.cmp(&b.0.base).then((a.0.kind as u8).cmp(&(b.0.kind as u8))));
        let mut items: Vec<Item> = Vec::new();
        let mut weight = 0u32;
        for p in &acc.plugins {
            weight += p.latin;
            match p.text {
                RuTextClass::NoText => {}
                RuTextClass::Ru => items.push(Item::Ru),
                RuTextClass::En | RuTextClass::MostlyEn => items.push(Item::En),
                RuTextClass::Mixed => items.push(Item::Other),
            }
        }
        for (m, untranslated, hidden) in &acc.menus {
            // A menu SKSE does not load by a plugin name is listed, not judged (§1.3).
            if m.kind == MenuKind::Txt && !m.plugin_match {
                continue;
            }
            weight += untranslated;
            items.push(match m.state {
                // A translation is installed, only hidden by DXMod's copy: not «нет русского».
                _ if hidden.is_some() => Item::Other,
                RuMenuState::Ru => Item::Ru,
                RuMenuState::Mixed => Item::Other,
                _ => Item::En,
            });
        }
        let status = status_of(&items);
        let mut reasons = Vec::new();
        plugin_reasons(&acc.plugins, &mut reasons);
        menu_reasons(&acc.menus, &mut reasons);
        let menus: Vec<RuMenu> = acc.menus.into_iter().map(|(m, _, _)| m).collect();
        let minor = matches!(status, RuStatus::None | RuStatus::Partial) && weight <= MINOR_MAX;
        mods.push(RuModRow {
            mod_id: o.mod_id.unwrap_or_default(),
            name: o.label.clone(),
            status,
            weight,
            minor,
            plugins: acc.plugins,
            menus,
            translated_by: acc.translated_by,
            own_patch: !o.has_meta || o.nexus.is_none(),
            nexus: o.nexus.clone(),
            reasons,
            hidden: o.hidden,
            search: None,
        });
    }
    mods.sort_by(|a, b| b.weight.cmp(&a.weight).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    let mut report = RuRadarReport {
        profile: input.profile.clone(),
        language: input.language.clone(),
        notice: language_notice(&input.language),
        scanned_at: input.scanned_at.clone(),
        scanning: false,
        progress: None,
        counts: RuCounts::default(),
        mods,
        regressions: input.regressions.clone(),
        menus_dollar_keys: dollar,
        menus_english: english,
        slots: RuSlots { full: input.slots_full, max_full: MAX_FULL },
        copy_mod: input.copy_mod.clone(),
        search: None,
        nexus_connected: false,
        translations: Vec::new(),
        names: None,
    };
    report.recount();
    report
}

/// An empty report (a language other than Russian, no build, before the first scan).
pub fn empty_report(profile: &str, language: &str, notice: Option<String>) -> RuRadarReport {
    RuRadarReport {
        profile: profile.to_string(),
        language: language.to_string(),
        notice: notice.or_else(|| language_notice(language)),
        slots: RuSlots { full: 0, max_full: MAX_FULL },
        names: Some(RuNamesState::default()),
        ..RuRadarReport::default()
    }
}

// ------------------------------------------------------------------------------ menu copies

/// What `planRussianMenus` needs of one menu.
#[derive(Debug, Clone)]
pub struct CopySource {
    /// Folded base name.
    pub base: String,
    /// The English file's name as written (`TrueHUD_ENGLISH.txt`).
    pub english_name: Option<String>,
    /// Where the English file is read from (Russian text for the plan: a path or an archive entry).
    pub from: String,
    pub from_mod: String,
    pub keys: u32,
    pub verdict: Option<MenuVerdict>,
    pub plugin_match: bool,
    /// The English copy could not be read.
    pub unreadable: Option<String>,
    /// The copy mod's folder (listed or not, enabled or not) already has a `<base>_RUSSIAN.txt`
    /// that differs from the copy DXMod would write: a hand edit, never overwritten.
    pub copy_conflict: bool,
}

/// The plan of Russian copies for `bases` (folded or not): only menus in state `missing` with an
/// English `.txt` whose base is an active plugin's name.
pub fn copy_plan(sources: &[CopySource], bases: &[String], exists: bool) -> RuMenuCopyPlan {
    let by: HashMap<String, &CopySource> = sources.iter().map(|s| (s.base.clone(), s)).collect();
    let mut plan = RuMenuCopyPlan { mod_name: COPY_MOD.to_string(), exists, ..RuMenuCopyPlan::default() };
    let mut seen: HashSet<String> = HashSet::new();
    for b in bases {
        let key = doryx_core::text::fold_case(b.trim()).into_owned();
        if key.is_empty() || !seen.insert(key.clone()) {
            continue;
        }
        let skip = |plan: &mut RuMenuCopyPlan, reason: &str| plan.skipped.push(RuMenuSkip { base: b.trim().to_string(), reason: reason.into() });
        let Some(s) = by.get(&key) else {
            skip(&mut plan, "в сборке нет такого меню MCM");
            continue;
        };
        let Some(en) = s.english_name.as_deref() else {
            skip(&mut plan, "нет английского файла");
            continue;
        };
        match s.verdict.map(|v| v.state) {
            Some(RuMenuState::Missing) => {}
            Some(RuMenuState::Ru | RuMenuState::Mixed) => {
                skip(&mut plan, "русский файл уже есть");
                continue;
            }
            Some(RuMenuState::EnglishCopy) => {
                skip(&mut plan, "русский файл уже есть (копия английского)");
                continue;
            }
            _ => {
                skip(&mut plan, "нет английского файла");
                continue;
            }
        }
        if !s.plugin_match {
            skip(&mut plan, "SKSE не загрузит этот файл: нет плагина с таким именем");
            continue;
        }
        if let Some(r) = &s.unreadable {
            skip(&mut plan, r);
            continue;
        }
        if s.copy_conflict {
            skip(&mut plan, HAND_EDITED);
            continue;
        }
        let written = mcm::base_as_written(en);
        plan.items.push(RuMenuCopyItem {
            base: s.base.clone(),
            from: s.from.clone(),
            from_mod: s.from_mod.clone(),
            keys: s.keys,
            to: format!("Interface\\Translations\\{written}_RUSSIAN.txt"),
        });
    }
    plan
}

/// Plugin stems (folded) of plugin names.
pub fn stems<'a>(names: impl IntoIterator<Item = &'a str>) -> HashSet<String> {
    names
        .into_iter()
        .filter_map(|n| n.rsplit_once('.').map(|(s, _)| doryx_core::text::fold_case(s).into_owned()))
        .collect()
}
