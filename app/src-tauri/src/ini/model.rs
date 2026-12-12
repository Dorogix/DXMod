//! The INI tab's contract types (`app/src/api/contract.ts`, «Вкладка «INI»»).

use serde::{Deserialize, Serialize};

/// `IniFileKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IniFileKind {
    /// `Skyrim.ini`.
    Game,
    /// `SkyrimPrefs.ini`.
    Prefs,
    /// `SkyrimCustom.ini`.
    Custom,
    /// `<active plugin>.ini` at the Data root.
    PluginIni,
    Skse,
    Mcm,
    Distributor,
    Enb,
    Other,
}

impl IniFileKind {
    /// One of the three game INIs of a profile (or My Games).
    pub fn is_game(self) -> bool {
        matches!(self, IniFileKind::Game | IniFileKind::Prefs | IniFileKind::Custom)
    }
}

/// `IniFileRow.scope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IniScope {
    Profile,
    MyGames,
    Mod,
    Overwrite,
    GameData,
}

/// `IniFileRow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IniFileRow {
    pub id: String,
    pub name: String,
    pub kind: IniFileKind,
    pub scope: IniScope,
    pub mod_id: Option<u32>,
    pub mod_name: Option<String>,
    /// Relative to the mod / Data; the file name for profile INIs.
    pub rel_path: String,
    pub path: String,
    pub editable: bool,
    pub read_only_reason: Option<String>,
    /// A higher mod's copy of the same path is the one in use.
    pub overridden_by: Option<String>,
    pub rewritten_by_game: bool,
    pub keys: u32,
    pub issues: u32,
    pub encoding: IniEncoding,
    pub bom: bool,
    pub line_end: IniLineEnd,
    pub size_bytes: u64,
}

/// `IniFileRow.encoding`: `"ascii" | "utf-8" | "ansi" | "utf-16"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum IniEncoding {
    #[serde(rename = "ascii")]
    Ascii,
    #[serde(rename = "utf-8")]
    Utf8,
    #[serde(rename = "ansi")]
    Ansi,
    #[serde(rename = "utf-16")]
    Utf16,
}

impl From<doryx_insight::ini::Encoding> for IniEncoding {
    fn from(e: doryx_insight::ini::Encoding) -> IniEncoding {
        use doryx_insight::ini::Encoding;
        match e {
            Encoding::Ascii => IniEncoding::Ascii,
            Encoding::Utf8 => IniEncoding::Utf8,
            Encoding::Ansi => IniEncoding::Ansi,
            Encoding::Utf16 => IniEncoding::Utf16,
        }
    }
}

/// `IniFileRow.lineEnd`: `"crlf" | "lf" | "mixed" | "none"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum IniLineEnd {
    Crlf,
    Lf,
    Mixed,
    None,
}

impl From<doryx_insight::ini::LineEnds> for IniLineEnd {
    fn from(l: doryx_insight::ini::LineEnds) -> IniLineEnd {
        use doryx_insight::ini::LineEnds;
        match l {
            LineEnds::CrLf => IniLineEnd::Crlf,
            LineEnds::Lf => IniLineEnd::Lf,
            LineEnds::Mixed => IniLineEnd::Mixed,
            LineEnds::None => IniLineEnd::None,
        }
    }
}

/// `IniFileGroups.groups[].kind`: a file kind or `"profile"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum IniGroupKind {
    Profile,
    PluginIni,
    Skse,
    Mcm,
    Distributor,
    Enb,
    Other,
}

/// One group of `IniFileGroups`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniGroup {
    /// Russian.
    pub title: String,
    pub kind: IniGroupKind,
    pub files: Vec<IniFileRow>,
}

/// `IniFileGroups`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IniFileGroups {
    pub generation: u64,
    pub profile: String,
    pub local_settings: bool,
    pub groups: Vec<IniGroup>,
}

/// `IniHint.range`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IniRange {
    pub min: f64,
    pub max: f64,
}

/// `IniHint.values[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniHintValue {
    pub value: String,
    pub label: String,
}

/// `IniHint.sources[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniHintSource {
    pub title: String,
    pub url: String,
}

/// `IniHint`: only from a checked entry of the dataset.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IniHint {
    pub title: String,
    pub text: String,
    /// `"bool" | "int" | "uint" | "float" | "string"`.
    #[serde(rename = "type")]
    pub value_type: &'static str,
    pub range: Option<IniRange>,
    pub values: Option<Vec<IniHintValue>>,
    pub tags: Vec<String>,
    pub caution: Option<String>,
    pub sources: Vec<IniHintSource>,
    pub checked_on: String,
}

/// `IniIssueKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum IniIssueKind {
    Duplicate,
    CustomWins,
    PluginOverrides,
    PrefsWins,
    UnknownKey,
    MaybeTypo,
    WrongSection,
    Type,
    Range,
    MissingArchive,
    InlineComment,
    Protected,
}

/// `IniIssue.severity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum IniSeverity {
    Warning,
    Info,
}

/// `IniIssue`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniIssue {
    pub kind: IniIssueKind,
    pub severity: IniSeverity,
    /// Russian.
    pub text: String,
}

/// `IniChainLink`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniChainLink {
    pub file: String,
    /// Russian: «Skyrim.ini профиля», «мод «NAT-ENB»».
    pub source: String,
    pub value: String,
    pub wins: bool,
    pub uncertain: bool,
}

/// `IniEntry.effective`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IniEffective {
    pub value: String,
    pub decided_by: String,
    pub chain: Vec<IniChainLink>,
}

/// `IniEntry.default`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniDefault {
    pub value: String,
    /// «Skyrim_Default.ini», «проверенная подсказка».
    pub source: String,
}

/// `IniEntry`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IniEntry {
    pub section: String,
    pub key: String,
    pub value: String,
    /// 1-based, first occurrence.
    pub line: u32,
    pub occurrences: u32,
    pub inline_comment: Option<String>,
    pub author_comment: Option<String>,
    pub effective: Option<IniEffective>,
    pub default: Option<IniDefault>,
    pub differs_from_default: Option<bool>,
    pub hint: Option<IniHint>,
    pub issues: Vec<IniIssue>,
    pub protected: Option<String>,
    /// «Карта клавиш»: the binding of a key the map knows (from the last built map only).
    pub key_binding_id: Option<String>,
}

/// `IniDocument.sections[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniSectionRow {
    pub name: String,
    pub line: u32,
    pub keys: u32,
    pub duplicate: bool,
}

/// `IniDocument`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IniDocument {
    pub file: IniFileRow,
    pub sha256: String,
    pub sections: Vec<IniSectionRow>,
    pub entries: Vec<IniEntry>,
    /// The whole file for the read-only view (≤ 1 MiB).
    pub text: Option<String>,
}

/// `IniEdit` (the UI's edits; `reset` = set the known default).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum IniEdit {
    Set { section: String, key: String, value: String },
    Add { section: String, key: String, value: String },
    Reset { section: String, key: String },
}

impl IniEdit {
    pub fn section(&self) -> &str {
        match self {
            IniEdit::Set { section, .. } | IniEdit::Add { section, .. } | IniEdit::Reset { section, .. } => section,
        }
    }

    pub fn key(&self) -> &str {
        match self {
            IniEdit::Set { key, .. } | IniEdit::Add { key, .. } | IniEdit::Reset { key, .. } => key,
        }
    }
}

/// `IniSavePlan.changes[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IniChange {
    pub section: String,
    pub key: String,
    pub from: Option<String>,
    pub to: String,
    pub effective_after: Option<String>,
}

/// `IniSavePlan.rebased[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniRebased {
    pub section: String,
    pub key: String,
    pub theirs: String,
    pub yours: String,
}

/// `IniSavePlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IniSavePlan {
    pub file_id: String,
    pub changes: Vec<IniChange>,
    /// Russian: keys whose new value the game will not use, with who wins.
    pub no_effect: Vec<String>,
    /// Russian: «снимок «Машины времени»» | «копия в истории DXMod».
    pub undo: String,
    pub changed_on_disk: bool,
    pub rebased: Vec<IniRebased>,
    pub blocked: Option<String>,
    pub warnings: Vec<String>,
}

/// `compareIniPreset`'s preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IniPreset {
    Low,
    Medium,
    High,
    Ultra,
}

impl IniPreset {
    /// The launcher's preset file in the game folder.
    pub fn file(self) -> &'static str {
        match self {
            IniPreset::Low => "Low.ini",
            IniPreset::Medium => "Medium.ini",
            IniPreset::High => "High.ini",
            IniPreset::Ultra => "Ultra.ini",
        }
    }
}

/// `IniPresetDiff.rows[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniPresetRow {
    pub section: String,
    pub key: String,
    pub preset: String,
    pub current: Option<String>,
    pub effective: Option<String>,
}

/// `IniPresetDiff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniPresetDiff {
    pub preset: IniPreset,
    pub rows: Vec<IniPresetRow>,
}

/// `searchIni` options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct IniSearchOptions {
    pub kinds: Option<Vec<IniFileKind>>,
    pub limit: u32,
}

/// One `searchIni` hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IniSearchHit {
    pub file_id: String,
    pub section: String,
    pub key: String,
    pub value: String,
}
