//! «Русификатор-радар», stage C (design note §3.5–3.7, decisions §8): the contract types of
//! «Поставить перевод» and the pure verdicts of a plan. The app reads the archive and the build
//! (`app\src-tauri\src\ru_radar\install.rs`) and hands the facts to [`plan`]; nothing here touches
//! the disk.
//!
//! - **Plugins** ([`check_plugin`]): the translation against the owner's copy (`target`) and,
//!   when another mod's copy wins now, against that one too (`alsoComparedWith`). The verdict is
//!   the target's, made stricter by the winner's when the translation will stand in for the winner
//!   in the game (the winner is not above the original, and it is no ESLifier output).
//! - **HEDR record count** (decision of stage C): reported as `recordCountSame`, never a verdict
//!   of its own — the record set (FormID + type of every record) supersedes it. Tools leave the
//!   count stale, and equal counts prove nothing (§1.6: kryptopyr 4.2.4 RU has the same count and
//!   other records); a different count with the same record set is «той же версии».
//! - **Hidden by a copy** (`hiddenBy`): a winner above the original hides the translation. A plain
//!   duplicate gets `aboveCopy: "offer"` («Поставить перевод выше копии»; a copy that differs
//!   outside text asks for consent, a light copy gives its flag to the translation's copy) or
//!   `"refused"` (another version of the plugin, or a copy above such a copy); ESLifier output,
//!   Overwrite and tool outputs get none.
//! - **ESL** (§8): the original is light, the translation is not, the record set is the same →
//!   `eslFix` (the flag goes on the translation's own copy). A new full plugin, or a full
//!   translation of a light original with another record set, would need a full slot: blocked
//!   «Нет свободного слота: 254 из 254» when they are all taken.
//! - **The mod name**: a mod of that name that is a translation of this original is replaced
//!   with consent; any other mod of that name, or the original's own name, blocks the plan.
//! - **Texts**: `blocked` (another record set, other masters, an unreadable plugin, no slot, a
//!   FOMOD, nothing to install, a taken name), `needsConsent` (non-text differences, a new
//!   plugin, files other than the translation, replacing the earlier translation, «выше копии»
//!   over non-text differences), `warnings` (everything else the owner should know).

use serde::{Deserialize, Serialize};

use super::MAX_FULL;
use super::compare::{Comparison, PluginShape, compare};
use super::mcm::MenuMap;
use super::strings::LocalTables;
use super::text::{StrClass, classify, count, num, text_class};
use super::walk::PluginText;

/// `RuCheckVerdict`, ordered from the mildest to the strictest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuCheckVerdict {
    /// «Перевод той же версии».
    SameVersion,
    /// «Есть отличия кроме текста»: allowed with consent.
    TextPlus,
    /// The build has no plugin of that name: added as a new plugin (consent).
    NewPlugin,
    /// «Перевод от другой версии мода»: blocked.
    OtherVersion,
    /// «Другие мастера»: blocked.
    OtherMasters,
}

impl RuCheckVerdict {
    /// The install is refused.
    pub fn blocked(self) -> bool {
        matches!(
            self,
            RuCheckVerdict::OtherVersion | RuCheckVerdict::OtherMasters
        )
    }
}

/// `RuPluginCheck.aboveCopy`: «Поставить перевод выше копии».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuAboveCopy {
    /// A plain duplicate the translation may go above (the checkbox, on by default).
    Offer,
    /// Not possible (another version of the plugin, or above such a copy); the reason is in
    /// the warnings.
    Refused,
}

/// `RuPluginCheck`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuPluginCheck {
    pub plugin: String,
    pub target: Option<String>,
    pub also_compared_with: Option<String>,
    pub verdict: RuCheckVerdict,
    pub masters_same: bool,
    pub record_count_same: bool,
    pub record_set_same: bool,
    pub non_text_diff: u32,
    pub diff_types: Vec<String>,
    pub cyrillic: u32,
    pub latin: u32,
    pub esl_fix: bool,
    pub hidden_by: Option<String>,
    /// `"eslifier"`.
    pub hidden_by_tool: Option<String>,
    /// Byte-identical to the copy the game loads now (loose files only).
    pub identical: bool,
    /// `None`: no hiding copy, or it is Overwrite / a tool output (no checkbox).
    pub above_copy: Option<RuAboveCopy>,
}

/// `RuStringsCheck`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuStringsCheck {
    pub plugin: String,
    pub files: u32,
    pub plugin_localized: bool,
    pub ids_used: u32,
    pub ids_missing: u32,
    pub russian: bool,
    /// Every table is byte-identical to the one the game loads now (set by the app).
    pub identical: bool,
}

/// `RuMenuCheck`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuMenuCheck {
    pub file: String,
    pub base: String,
    pub keys_total: u32,
    pub keys_missing: u32,
    pub encoding_ok: bool,
    pub plugin_match: bool,
    pub russian: bool,
    /// Byte-identical to the `_RUSSIAN` file the game loads now (set by the app).
    pub identical: bool,
}

/// `RuInstallPlan.otherFiles`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuOtherFiles {
    pub count: u32,
    pub examples: Vec<String>,
}

/// `RuInstallPlan`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuInstallPlan {
    pub archive: String,
    pub for_mod_id: u32,
    pub original: String,
    pub name: String,
    pub existing: Option<String>,
    pub placement: String,
    pub fomod: bool,
    /// The finished FOMOD session the plan was made with.
    pub fomod_session: Option<String>,
    /// Every file is byte-identical to what the game loads now: blocked «уже стоит».
    pub already_in_build: bool,
    pub plugins: Vec<RuPluginCheck>,
    pub strings: Vec<RuStringsCheck>,
    pub menus: Vec<RuMenuCheck>,
    pub other_files: RuOtherFiles,
    pub blocked: Option<String>,
    pub warnings: Vec<String>,
    pub needs_consent: Vec<String>,
    /// `RegenTool` values (`synthesis`, `dyndolod`).
    pub regen_after: Vec<String>,
}

/// `RuInstallRequest.source`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuTranslationSource {
    pub nexus_mod_id: i64,
    #[serde(default)]
    pub file_id: Option<i64>,
    #[serde(default)]
    pub version: Option<String>,
}

/// `RuInstallRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuInstallRequest {
    pub archive: String,
    pub for_mod_id: u32,
    pub name: String,
    #[serde(default)]
    pub accept_warnings: bool,
    /// The finished FOMOD session the plan was made with (`None` for plain archives).
    #[serde(default)]
    pub fomod_session: Option<String>,
    #[serde(default)]
    pub place_above_copies: bool,
    #[serde(default)]
    pub source: Option<RuTranslationSource>,
}

/// `RuInstalledTranslation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuInstalledTranslation {
    pub mod_name: String,
    pub for_mod: String,
    pub nexus_mod_id: Option<i64>,
    pub file_id: Option<i64>,
    pub version: Option<String>,
    pub original_version: Option<String>,
    pub installed_at: String,
    pub enabled: bool,
    pub stale: bool,
    pub original_missing: bool,
}

// ------------------------------------------------------------------------------ inputs

/// One copy of a plugin in the build.
#[derive(Debug, Clone)]
pub struct CopyIn {
    /// The mod (or «Файлы игры (Data)», «Overwrite»).
    pub mod_name: String,
    pub shape: PluginShape,
}

/// A copy above the original that would hide the translation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiderIn {
    pub mod_name: String,
    /// ESLifier output (rebuilt by its tool, never «выше копии»).
    pub eslifier: bool,
    /// A plain mod of the list the translation may go above (not Overwrite, not a tool output).
    pub can_go_above: bool,
    /// Its priority in the mod list (the highest plain copy is the one to go above).
    pub priority: u32,
}

/// What [`check_plugin`] needs of one plugin of the archive.
#[derive(Debug, Clone)]
pub struct PluginCheckIn {
    /// File name as in the archive.
    pub plugin: String,
    pub translation: PluginShape,
    /// Visible strings of the translation copy: (Cyrillic, Latin).
    pub text: (u32, u32),
    /// A localized translation without `_russian` tables in the archive or the build.
    pub tables_missing: bool,
    /// The owner's copy: the original mod's, else the lowest one in the build; `None` = no plugin
    /// of that name in the build.
    pub target: Option<CopyIn>,
    /// The copy the game loads now, when it is another mod's than the target's.
    pub winner: Option<CopyIn>,
    /// The winner is above the original: it hides the translation.
    pub hidden_by: Option<HiderIn>,
    /// Byte-identical to the copy the game loads now.
    pub identical: bool,
}

impl PluginCheckIn {
    /// Loads light: the flag, or the `.esl` extension.
    fn light(&self, shape: &PluginShape) -> bool {
        shape.light_flag() || self.plugin.to_ascii_lowercase().ends_with(".esl")
    }
}

/// [`check_plugin`]'s answer.
#[derive(Debug, Clone)]
pub struct PluginOutcome {
    pub check: RuPluginCheck,
    /// The comparison with the target (`None` for a new plugin).
    pub target_cmp: Option<Comparison>,
    /// The comparison with the winner, when there is one.
    pub winner_cmp: Option<Comparison>,
    pub target_light: bool,
    pub translation_light: bool,
}

/// The verdict of one plugin.
pub fn check_plugin(p: &PluginCheckIn) -> PluginOutcome {
    let translation_light = p.light(&p.translation);
    let target_cmp = p.target.as_ref().map(|t| compare(&t.shape, &p.translation));
    let winner_cmp = p.winner.as_ref().map(|w| compare(&w.shape, &p.translation));
    let target_light = p.target.as_ref().is_some_and(|t| p.light(&t.shape));
    // The winner decides as well when the translation will stand in for it: not hidden by it,
    // and it is no ESLifier copy (ESLifier rebuilds its copy from the translation).
    let winner_counts = p.hidden_by.is_none()
        && p.winner
            .as_ref()
            .is_some_and(|w| super::names::tool_output(&p.plugin, &w.mod_name) != Some("eslifier"));
    let decided: Option<&Comparison> = match (&target_cmp, &winner_cmp) {
        (Some(t), Some(w)) if winner_counts && w.verdict() > t.verdict() => Some(w),
        (Some(t), _) => Some(t),
        (None, _) => None,
    };
    let (verdict, masters_same, record_count_same, record_set_same, non_text_diff, diff_types) =
        match decided {
            Some(c) => (
                c.verdict(),
                c.masters_same,
                c.record_count_same,
                c.record_set_same,
                c.non_text_diff,
                c.diff_types.clone(),
            ),
            None => (RuCheckVerdict::NewPlugin, true, true, true, 0, Vec::new()),
        };
    let esl_fix = target_light
        && !translation_light
        && target_cmp
            .as_ref()
            .is_some_and(|c| c.masters_same && c.record_set_same)
        && !verdict.blocked();
    let check = RuPluginCheck {
        plugin: p.plugin.clone(),
        target: p.target.as_ref().map(|t| t.mod_name.clone()),
        also_compared_with: p.winner.as_ref().map(|w| w.mod_name.clone()),
        verdict,
        masters_same,
        record_count_same,
        record_set_same,
        non_text_diff,
        diff_types,
        cyrillic: p.text.0,
        latin: p.text.1,
        esl_fix,
        hidden_by: p.hidden_by.as_ref().map(|h| h.mod_name.clone()),
        hidden_by_tool: p
            .hidden_by
            .as_ref()
            .filter(|h| h.eslifier)
            .map(|_| "eslifier".to_string()),
        identical: p.identical,
        above_copy: None,
    };
    PluginOutcome {
        check,
        target_cmp,
        winner_cmp,
        target_light,
        translation_light,
    }
}

/// `RuStringsCheck` of one plugin's tables in the archive. `localized`: the plugin the game will
/// load is localized; `walk`: that plugin walked with these tables (`None`: no such plugin).
pub fn strings_check(
    plugin: &str,
    files: u32,
    localized: bool,
    walk: Option<&PluginText>,
    tables: &LocalTables,
) -> RuStringsCheck {
    let (mut cyr, mut lat) = (0u32, 0u32);
    for t in tables.tables.iter().flatten() {
        for s in t.values() {
            match classify(s) {
                Some(StrClass::Cyr) => cyr += 1,
                Some(StrClass::Lat) => lat += 1,
                None => {}
            }
        }
    }
    let (ids_used, ids_missing) = match walk {
        Some(w) if localized => (w.ids_used, w.ids_missing),
        _ => (0, 0),
    };
    RuStringsCheck {
        plugin: plugin.to_string(),
        files,
        plugin_localized: localized && walk.is_some(),
        ids_used,
        ids_missing,
        russian: text_class(cyr, lat).russian(),
        identical: false,
    }
}

/// `RuMenuCheck` of one `<base>_RUSSIAN.txt` of the archive against the build's English file.
pub fn menu_check(
    file: &str,
    base: &str,
    data: &[u8],
    english: Option<&MenuMap>,
    plugin_match: bool,
) -> RuMenuCheck {
    let map = crate::mcm_helper::translations(data);
    let (mut cyr, mut lat) = (0u32, 0u32);
    for v in map.values() {
        match classify(v) {
            Some(StrClass::Cyr) => cyr += 1,
            Some(StrClass::Lat) => lat += 1,
            None => {}
        }
    }
    RuMenuCheck {
        file: file.to_string(),
        base: base.to_string(),
        keys_total: english.map_or(0, |e| e.len() as u32),
        keys_missing: english.map_or(0, |e| {
            e.keys().filter(|k| !map.contains_key(*k)).count() as u32
        }),
        encoding_ok: data.starts_with(&[0xFF, 0xFE]),
        plugin_match,
        russian: text_class(cyr, lat).russian(),
        identical: false,
    }
}

/// Words a translation's archive name may consist of (no name of its own then).
const LANGUAGE_WORDS: [&str; 12] = [
    "ru",
    "rus",
    "russian",
    "translation",
    "перевод",
    "русский",
    "русская",
    "русификатор",
    "русификация",
    "rusifikator",
    "ukr",
    "ua",
];

/// The archive's name says it is Russian: Cyrillic letters, or a word `ru` / `rus` / `russian`.
pub fn says_russian(name: &str) -> bool {
    let l = name.to_lowercase();
    l.chars().any(|c| ('а'..='я').contains(&c) || c == 'ё')
        || l.split(|c: char| !c.is_alphanumeric())
            .any(|w| matches!(w, "ru" | "rus" | "russian"))
}

/// The suggested mod name: the archive's own (cleaned) name when it says RU / Russian and has a
/// name besides the language words, else «<оригинал> - RU».
pub fn translation_name(original: &str, archive_name: &str) -> String {
    let a = archive_name.trim();
    let own_words = a
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| {
            !w.is_empty() && !w.chars().all(|c| c.is_ascii_digit()) && !LANGUAGE_WORDS.contains(w)
        })
        .count();
    if says_russian(a) && own_words > 0 && !a.eq_ignore_ascii_case(original) {
        a.to_string()
    } else {
        format!("{original} - RU")
    }
}

/// The tables of one plugin in the archive.
#[derive(Debug, Clone)]
pub struct StringsIn {
    pub check: RuStringsCheck,
    /// The file name stem of the tables (`strings\<stem>_russian.*`), as written.
    pub stem: String,
    /// A plugin of that stem is in the archive or the build.
    pub plugin_found: bool,
}

/// What [`plan`] needs.
#[derive(Debug, Clone, Default)]
pub struct PlanIn {
    pub archive: String,
    pub for_mod_id: u32,
    pub original: String,
    pub original_enabled: bool,
    pub name: String,
    /// A mod or a mod folder of that name exists.
    pub existing: Option<String>,
    /// That mod is a translation of this original (DXMod installed it for the original, or the
    /// radar sees it translate the original): it may be replaced, with consent.
    pub existing_ours: bool,
    /// The name is the original's own.
    pub name_is_original: bool,
    pub fomod: bool,
    /// The finished FOMOD session the files come from (`None` with `fomod`: no checks yet).
    pub fomod_session: Option<String>,
    /// Every file of the translation is byte-identical to what the game loads now.
    pub already_in_build: bool,
    /// Other files compared byte for byte: (identical, compared).
    pub other_identical: Option<(usize, usize)>,
    /// Files the archive would install.
    pub files: usize,
    pub plugins: Vec<PluginCheckIn>,
    pub strings: Vec<StringsIn>,
    /// Tables of the archive that a higher copy (above the original) would hide: (file, mod).
    pub strings_hidden: Vec<(String, String)>,
    pub menus: Vec<RuMenuCheck>,
    /// Menu files in other languages (`…_ENGLISH.txt`): installed, never used by a Russian game.
    pub menu_others: Vec<String>,
    /// Everything else, Data paths with `\`.
    pub other_files: Vec<String>,
    /// Among them scripts (`.pex`), MCM Helper configs or SKSE files.
    pub scripts_or_settings: bool,
    /// Full plugins active now.
    pub slots_full: u32,
    pub regen_after: Vec<String>,
}

/// [`plan`]'s answer: the plan and what `installTranslation` needs beyond it.
#[derive(Debug, Clone, Default)]
pub struct PlanOut {
    pub plan: RuInstallPlan,
    /// The plain copy «Поставить перевод выше копии» puts the translation above (the highest one).
    pub above_copy: Option<String>,
    /// Why the translation cannot go above a copy (when none is offered).
    pub above_refused: Option<String>,
    /// Plugins whose installed copy gets the light flag.
    pub esl_fix: Vec<String>,
    /// With «выше копии» only: plugins whose copy gets the light flag (the copy above is light).
    pub esl_fix_above: Vec<String>,
    /// With «выше копии» only: the `needsConsent` lines that matter then (installTranslation
    /// asks for them only when the translation goes above the copy).
    pub above_consent: Vec<String>,
}

/// FOMOD archives are not planned in v1 (kept for older callers; stage C+ plans them through the
/// FOMOD wizard's session).
pub const FOMOD_BLOCKED: &str = "У этого перевода установщик FOMOD — поставьте его через обычную установку; радар узнает перевод после неё.";
/// Every file is already what the game loads.
pub const ALREADY_IN_BUILD: &str = "Этот перевод уже стоит в сборке: все файлы совпадают побайтно с тем, что загружает игра — ставить нечего";
/// The ESL warning (§8).
pub const ESL_FIX_WARNING: &str =
    "Флаг ESL как у оригинала: DXMod поставит его на копию перевода (оригинал не меняется)";

fn records(n: u32) -> String {
    count(u64::from(n), ["запись", "записи", "записей"])
}

fn files_word(n: usize) -> String {
    count(n as u64, ["файл", "файла", "файлов"])
}

/// The plan's verdicts and Russian texts.
pub fn plan(input: PlanIn) -> PlanOut {
    let mut out = PlanOut::default();
    let p = &mut out.plan;
    p.archive = input.archive.clone();
    p.for_mod_id = input.for_mod_id;
    p.original = input.original.clone();
    p.name = input.name.clone();
    p.existing = input.existing.clone();
    p.fomod = input.fomod;
    p.fomod_session = input.fomod_session.clone();
    p.already_in_build = input.already_in_build;
    p.placement = format!(
        "Сразу после «{}» (выше по приоритету), правило сортировки удержит его там",
        input.original
    );
    // A FOMOD archive without a finished session: the UI runs the wizard first.
    if input.fomod && input.fomod_session.is_none() {
        return out;
    }
    let mut blocked: Vec<String> = Vec::new();
    if input.files == 0 {
        blocked.push(if input.fomod {
            "Выбранные варианты не устанавливают ни одного файла".to_string()
        } else {
            "В архиве нет файлов для установки".to_string()
        });
    }
    if input.already_in_build {
        blocked.push(ALREADY_IN_BUILD.to_string());
    }
    let several = input.plugins.len() > 1;
    let who = |plugin: &str| {
        if several {
            format!("«{plugin}»: ")
        } else {
            String::new()
        }
    };
    if !input.original_enabled {
        p.warnings.push(format!(
            "Оригинал «{}» выключен — перевод заработает, когда вы его включите",
            input.original
        ));
    }
    if input.name_is_original {
        blocked.push(
            "Перевод ставится отдельным модом — назовите его иначе, чем оригинал".to_string(),
        );
    } else if let Some(e) = &input.existing {
        if input.existing_ours {
            p.needs_consent.push(format!(
                "Мод «{e}» уже есть — старый уйдёт в dxmod\\replaced"
            ));
        } else {
            blocked.push(format!(
                "Мод «{e}» уже есть и это не перевод «{}» — выберите другое имя",
                input.original
            ));
        }
    }
    let slots_taken = input.slots_full >= MAX_FULL;
    let no_slot = format!(
        "Нет свободного слота: {} из {}",
        num(u64::from(input.slots_full)),
        MAX_FULL
    );
    /// A plugin hidden by a plain copy: what «выше копии» would mean for it.
    struct Hidden {
        warning: usize,
        plugin: usize,
        priority: u32,
        refused: Option<String>,
        consent: Option<String>,
        esl: bool,
    }
    let mut hidden: Vec<(Hidden, String)> = Vec::new();
    for pi in &input.plugins {
        let o = check_plugin(pi);
        let c = &o.check;
        if !pi.translation.ok || !pi.translation.complete {
            blocked.push(format!(
                "Плагин «{}» в архиве повреждён или не читается",
                pi.plugin
            ));
        }
        for x in [&pi.target, &pi.winner].into_iter().flatten() {
            if !x.shape.ok || !x.shape.complete {
                blocked.push(format!(
                    "Копия «{}» в «{}» не читается — сравнить не с чем",
                    pi.plugin, x.mod_name
                ));
            }
        }
        match c.verdict {
            RuCheckVerdict::OtherMasters => blocked.push(format!(
                "{}Другие мастера — перевод сделан не для этой сборки",
                who(&c.plugin)
            )),
            RuCheckVerdict::OtherVersion => {
                let mut b = format!(
                    "{}Перевод от другой версии мода: другой набор записей — сохранения и патчи ссылаются на FormID",
                    who(&c.plugin)
                );
                if o.target_light && !o.translation_light && slots_taken {
                    b.push_str(&format!("; {no_slot}"));
                }
                blocked.push(b);
            }
            RuCheckVerdict::TextPlus => {
                let types = if c.diff_types.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", c.diff_types.join(", "))
                };
                p.needs_consent.push(format!(
                    "{}Есть отличия кроме текста: {}{types}",
                    who(&c.plugin),
                    records(c.non_text_diff)
                ));
            }
            RuCheckVerdict::NewPlugin => {
                if !o.translation_light && slots_taken {
                    blocked.push(format!(
                        "{no_slot} — новый плагин «{}» не лёгкий (ESL)",
                        c.plugin
                    ));
                }
                p.needs_consent.push(format!(
                    "Новый плагин «{}»: в сборке его нет — он будет добавлен и включён",
                    c.plugin
                ));
            }
            RuCheckVerdict::SameVersion => {}
        }
        if c.esl_fix {
            p.warnings
                .push(format!("{}{ESL_FIX_WARNING}", who(&c.plugin)));
            out.esl_fix.push(c.plugin.clone());
        }
        if o.translation_light && !o.target_light && c.target.is_some() && !c.verdict.blocked() {
            p.warnings.push(format!(
                "{}Перевод — лёгкий плагин (ESL), а оригинал — нет: сохранения, сделанные с оригиналом, могут не загрузиться",
                who(&c.plugin)
            ));
        }
        if let Some(t) = &pi.target
            && t.shape.ok
            && pi.translation.ok
            && t.shape.master_flag() != pi.translation.master_flag()
        {
            p.warnings.push(format!("{}У перевода другой флаг мастера (ESM), чем у оригинала — порядок загрузки может измениться", who(&c.plugin)));
        }
        if c.cyrillic == 0 && c.latin > 0 {
            p.warnings.push(format!(
                "{}В плагине перевода нет русского текста",
                who(&c.plugin)
            ));
        }
        if pi.tables_missing {
            p.warnings.push(format!(
                "{}Перевод локализован, но файлов строк strings\\…_russian нет ни в архиве, ни в сборке — текст будет пустым",
                who(&c.plugin)
            ));
        }
        if let Some(h) = &pi.hidden_by {
            if h.eslifier {
                p.warnings.push(format!(
                    "{}Перевод будет скрыт копией в «{}»: после установки пересоберите ESLifier",
                    who(&c.plugin),
                    h.mod_name
                ));
            } else if !h.can_go_above {
                p.warnings.push(format!(
                    "{}Перевод будет скрыт копией в «{}»",
                    who(&c.plugin),
                    h.mod_name
                ));
            } else {
                // «: поставьте перевод выше копии» is added below when it is offered.
                p.warnings.push(format!(
                    "{}Перевод будет скрыт копией в «{}»",
                    who(&c.plugin),
                    h.mod_name
                ));
                // The copy the translation would stand in for with «выше копии».
                let mut hd = Hidden {
                    warning: p.warnings.len() - 1,
                    plugin: p.plugins.len(),
                    priority: h.priority,
                    refused: None,
                    consent: None,
                    esl: false,
                };
                if let Some(w) = &o.winner_cmp {
                    let v = w.verdict();
                    if v.blocked() {
                        hd.refused = Some(format!(
                            "Копия «{}» в «{}» — другой версии, чем перевод ({}): поставить перевод выше неё нельзя",
                            c.plugin,
                            h.mod_name,
                            if v == RuCheckVerdict::OtherMasters {
                                "другие мастера"
                            } else {
                                "другой набор записей"
                            }
                        ));
                    } else {
                        if v == RuCheckVerdict::TextPlus
                            && o.target_cmp.as_ref().is_some_and(|t| t.verdict() < v)
                        {
                            hd.consent = Some(format!(
                                "Копия «{}» в «{}» отличается от перевода не только текстом ({}): если поставить перевод выше, её отличия кроме текста пропадут",
                                c.plugin,
                                h.mod_name,
                                records(w.non_text_diff)
                            ));
                        }
                        // A light copy: the translation takes its place light too (same set).
                        hd.esl = pi.winner.as_ref().is_some_and(|x| pi.light(&x.shape))
                            && !o.translation_light
                            && w.record_set_same;
                    }
                }
                hidden.push((hd, h.mod_name.clone()));
            }
        }
        p.plugins.push(o.check);
    }
    // Going above a copy goes above every lower copy too: a copy of another version at or
    // below it refuses it as well.
    let lowest_refused = hidden
        .iter()
        .filter(|(h, _)| h.refused.is_some())
        .map(|(h, m)| (h.priority, m.clone(), p.plugins[h.plugin].plugin.clone()))
        .min();
    for (h, m) in &mut hidden {
        if h.refused.is_none()
            && let Some((prio, rm, rp)) = &lowest_refused
            && h.priority >= *prio
        {
            h.refused = Some(format!(
                "Поставить перевод выше копии в «{m}» нельзя: он встанет и выше копии «{rp}» в «{rm}» другой версии"
            ));
        }
    }
    let mut anchor: Option<(u32, String)> = None;
    for (h, m) in &hidden {
        let check = &mut p.plugins[h.plugin];
        match &h.refused {
            Some(why) => {
                check.above_copy = Some(RuAboveCopy::Refused);
                if !p.warnings.contains(why) {
                    p.warnings.push(why.clone());
                }
                out.above_refused.get_or_insert_with(|| why.clone());
            }
            None => {
                check.above_copy = Some(RuAboveCopy::Offer);
                p.warnings[h.warning].push_str(": поставьте перевод выше копии");
                if anchor.as_ref().is_none_or(|(a, _)| h.priority > *a) {
                    anchor = Some((h.priority, m.clone()));
                }
                if let Some(cl) = &h.consent {
                    p.needs_consent.push(cl.clone());
                    out.above_consent.push(cl.clone());
                }
                if h.esl && !out.esl_fix.contains(&check.plugin) {
                    p.warnings.push(format!(
                        "Флаг ESL как у копии в «{m}»: если поставить перевод выше копии, DXMod поставит его на копию перевода «{}»",
                        check.plugin
                    ));
                    out.esl_fix_above.push(check.plugin.clone());
                }
            }
        }
    }
    if let Some((_, a)) = anchor {
        p.placement.push_str(&format!(
            "; с «Поставить перевод выше копии» — сразу после «{a}»"
        ));
        out.above_copy = Some(a);
    }
    // Some files are the very bytes the game loads already (all of them: blocked above).
    if !input.already_in_build {
        for c in p.plugins.iter().filter(|c| c.identical) {
            p.warnings.push(format!(
                "Плагин {} совпадает с вашей копией — ничего не изменит",
                c.plugin
            ));
        }
        for s in input.strings.iter().filter(|s| s.check.identical) {
            p.warnings.push(format!(
                "Файлы строк strings\\{}_russian.* совпадают с вашими — ничего не изменят",
                s.stem
            ));
        }
        for m in input.menus.iter().filter(|m| m.identical) {
            p.warnings.push(format!(
                "Файл меню {} совпадает с вашим — ничего не изменит",
                m.file.rsplit('\\').next().unwrap_or(&m.file)
            ));
        }
        if let Some((same, all)) = input.other_identical
            && same > 0
        {
            p.warnings.push(format!(
                "Другие файлы: {} из {} совпадают с вашими — ничего не изменят",
                num(same as u64),
                num(all as u64)
            ));
        }
    }
    for (file, m) in &input.strings_hidden {
        p.warnings
            .push(format!("Файл строк {file} будет скрыт копией в «{m}»"));
    }
    for s in &input.strings {
        let file = format!("strings\\{}_russian.*", s.stem);
        let c = &s.check;
        if !s.plugin_found {
            p.warnings.push(format!(
                "Файлы строк {file} ничего не дадут: такого плагина нет в сборке"
            ));
            continue;
        }
        if !c.plugin_localized {
            p.warnings.push(format!(
                "Файлы строк {file} ничего не дадут: плагин «{}» не локализован",
                c.plugin
            ));
            continue;
        }
        if c.ids_missing > 0 {
            p.warnings.push(format!(
                "В файлах строк {file} нет {} из {}",
                count(u64::from(c.ids_missing), ["строки", "строк", "строк"]),
                num(u64::from(c.ids_used))
            ));
        }
        if !c.russian {
            p.warnings
                .push(format!("В файлах строк {file} нет русского текста"));
        }
    }
    let menus_several = input.menus.len() > 1;
    for m in &input.menus {
        let name = m.file.rsplit('\\').next().unwrap_or(&m.file);
        if !m.encoding_ok {
            p.warnings.push(format!(
                "Файл меню «{name}» не в UTF-16 LE с BOM — SKSE его пропустит"
            ));
        }
        if m.keys_missing > 0 {
            p.warnings.push(format!(
                "Нет перевода для {} меню MCM{}",
                count(u64::from(m.keys_missing), ["ключа", "ключей", "ключей"]),
                if menus_several {
                    format!(" «{}»", m.base)
                } else {
                    String::new()
                }
            ));
        }
        if !m.plugin_match {
            p.warnings.push(format!("SKSE не загрузит этот файл, если меню не грузит его само: «{name}» — нет плагина с таким именем"));
        }
        if !m.russian {
            p.warnings
                .push(format!("В файле меню «{name}» нет русского текста"));
        }
    }
    if !input.menu_others.is_empty() {
        p.warnings.push(format!(
            "Файлы меню на других языках тоже будут поставлены ({}) — в русской игре они не используются",
            input.menu_others.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    let n = input.other_files.len();
    p.other_files = RuOtherFiles {
        count: n as u32,
        examples: input.other_files.iter().take(5).cloned().collect(),
    };
    if n > 0 {
        p.needs_consent.push(format!(
            "В архиве не только перевод: {}{}",
            files_word(n),
            if input.scripts_or_settings {
                " (скрипты и настройки не проверяются)"
            } else {
                ""
            }
        ));
    }
    p.regen_after = input.regen_after.clone();
    p.strings = input.strings.into_iter().map(|s| s.check).collect();
    p.menus = input.menus;
    blocked.dedup();
    if !blocked.is_empty() {
        p.blocked = Some(blocked.join("; "));
    }
    out
}

/// `RuInstalledTranslation` of a remembered install: `enabled` from the profile; the original's
/// (enabled, meta.ini version), `None` when it is gone.
#[allow(clippy::too_many_arguments)]
pub fn installed_view(
    mod_name: &str,
    for_mod: &str,
    nexus_mod_id: Option<i64>,
    file_id: Option<i64>,
    version: Option<String>,
    original_version: Option<String>,
    installed_at: &str,
    enabled: bool,
    original: Option<(bool, Option<String>)>,
) -> RuInstalledTranslation {
    let norm = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let stale = original
        .as_ref()
        .is_some_and(|(_, now)| norm(now.as_deref()) != norm(original_version.as_deref()));
    RuInstalledTranslation {
        mod_name: mod_name.to_string(),
        for_mod: for_mod.to_string(),
        nexus_mod_id,
        file_id,
        version,
        original_version,
        installed_at: installed_at.to_string(),
        enabled,
        stale,
        original_missing: !original.is_some_and(|(on, _)| on),
    }
}
