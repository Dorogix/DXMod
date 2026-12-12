//! Contract types of the «BSA/BA2» tab (`app/src/api/contract.ts`, «Вкладка «BSA/BA2»»): the
//! same names, camelCase fields, the same nullable ones.

use serde::{Deserialize, Serialize};

use crate::vdata::model::{MeshPreview, TexturePreview, VDataFileKind, VDataWinner};

/// `ArchiveState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArchiveState {
    /// The game loads it (`loadedBy` / `loadOrder`).
    Loaded,
    /// No active plugin of that name and not in the INI lists.
    NotLoaded,
    /// A same-name copy in a higher mod is the one that loads.
    Shadowed,
    /// In a mod that is off in this profile.
    DisabledMod,
    /// BA2, or a BSA version Skyrim SE cannot read (v103/v104: shown, flagged).
    OtherGame,
}

/// `ArchiveRow.format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveFormat {
    Bsa,
    Ba2,
}

/// `ArchiveCheckSummary`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveCheckSummary {
    /// ISO.
    pub checked_at: String,
    pub ok: bool,
    pub errors: u64,
    pub warnings: u64,
    /// The file changed since the check.
    pub stale: bool,
}

/// `ArchiveRow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveRow {
    pub id: String,
    /// «3DNPC.bsa».
    pub name: String,
    /// `ModRow.id`; `None` = game Data / Overwrite.
    pub mod_id: Option<u32>,
    /// «Interesting NPCs» | «Файлы игры (Data)» | «Overwrite».
    pub origin: String,
    pub state: ArchiveState,
    /// `loaded`: the plugin, or `None` = the INI list.
    pub loaded_by: Option<String>,
    /// 1-based among loaded archives; a later one wins.
    pub load_order: Option<u32>,
    /// `shadowed`: the mod whose copy loads.
    pub shadowed_by: Option<String>,
    pub format: ArchiveFormat,
    /// 103 | 104 | 105 (BA2: its own version).
    pub version: Option<u32>,
    /// Archive default (flag 0x4).
    pub compressed: bool,
    /// Flag 0x100.
    pub embed_names: bool,
    pub files: u32,
    pub folders: u32,
    /// On disk.
    pub size_bytes: u64,
    /// Entries sharing their data with another entry.
    pub shared_entries: u32,
    /// `.pex` inside.
    pub scripts: u32,
    /// Loaded archives: entries a loose file hides.
    pub hidden_by_loose: Option<u32>,
    /// Russian: unreadable directory, other game, why it is not loaded.
    pub problem: Option<String>,
    pub check: Option<ArchiveCheckSummary>,
}

/// `ArchiveList`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveList {
    pub generation: u64,
    pub profile: String,
    /// Loaded in load order, then the rest by name.
    pub archives: Vec<ArchiveRow>,
    /// Named in the INI lists, absent.
    pub missing_in_ini: Vec<String>,
    pub building: bool,
}

/// `ArchiveEntryState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArchiveEntryState {
    Used,
    HiddenByLoose,
    HiddenByArchive,
    Unused,
}

/// `ArchiveEntry`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveEntry {
    pub name: String,
    /// Relative to Data, from the directory (never the embedded prefix).
    pub path: String,
    pub is_folder: bool,
    /// Folder: files below; file: 1.
    pub files: u32,
    /// Folder: sum below.
    pub stored_bytes: u64,
    /// `None` until read (compressed entries).
    pub unpacked_bytes: Option<u64>,
    pub packed: bool,
    pub kind: Option<VDataFileKind>,
    /// Files only.
    pub state: Option<ArchiveEntryState>,
    /// Who the game uses instead, when not `used`.
    pub winner: Option<VDataWinner>,
    /// Files: for `previewArchiveEntry` / extraction.
    #[serde(rename = "ref")]
    pub r#ref: Option<String>,
}

/// `ArchivePage`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivePage {
    pub generation: u64,
    pub archive_id: String,
    /// `""` = archive root.
    pub folder: String,
    pub total: u32,
    pub offset: u32,
    /// Folders first.
    pub entries: Vec<ArchiveEntry>,
}

/// `listArchive` options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ArchivePageOptions {
    pub offset: u32,
    /// ≤ 500.
    pub limit: u32,
    pub sort: Option<ArchiveSort>,
    pub desc: Option<bool>,
}

/// `listArchive` sort.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArchiveSort {
    #[default]
    Name,
    Size,
    State,
}

/// `searchArchives` options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ArchiveSearchOptions {
    pub archive_id: Option<String>,
    /// ≤ 1000.
    pub limit: u32,
}

/// `ArchiveSearchHit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveSearchHit {
    pub archive_id: String,
    pub archive: String,
    pub path: String,
    pub stored_bytes: u64,
    pub packed: bool,
    #[serde(rename = "ref")]
    pub r#ref: String,
}

/// `ArchiveSearchResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveSearchResult {
    pub generation: u64,
    pub total: u32,
    pub capped: bool,
    pub hits: Vec<ArchiveSearchHit>,
}

/// `ArchivePreview`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivePreview {
    pub texture: Option<TexturePreview>,
    pub mesh: Option<MeshPreview>,
    /// `.ini .txt .json .psc .xml`, the first 256 KiB.
    pub text: Option<String>,
    /// Russian.
    pub note: Option<String>,
}

/// `ArchiveProblemKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveProblemKind {
    Header,
    Bounds,
    Overlap,
    Hash,
    Order,
    Unpack,
    Size,
    Checksum,
    Prefix,
    Shared,
    Name,
}

impl From<doryx_insight::bsa::check::ProblemKind> for ArchiveProblemKind {
    fn from(k: doryx_insight::bsa::check::ProblemKind) -> Self {
        use doryx_insight::bsa::check::ProblemKind as K;
        match k {
            K::Header => Self::Header,
            K::Bounds => Self::Bounds,
            K::Overlap => Self::Overlap,
            K::Hash => Self::Hash,
            K::Order => Self::Order,
            K::Unpack => Self::Unpack,
            K::Size => Self::Size,
            K::Checksum => Self::Checksum,
            K::Prefix => Self::Prefix,
            K::Shared => Self::Shared,
            K::Name => Self::Name,
        }
    }
}

/// `ArchiveProblem.severity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveProblemSeverity {
    Error,
    Warning,
    Info,
}

impl From<doryx_insight::bsa::check::Severity> for ArchiveProblemSeverity {
    fn from(s: doryx_insight::bsa::check::Severity) -> Self {
        use doryx_insight::bsa::check::Severity as S;
        match s {
            S::Error => Self::Error,
            S::Warning => Self::Warning,
            S::Info => Self::Info,
        }
    }
}

/// `ArchiveProblem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveProblem {
    pub kind: ArchiveProblemKind,
    pub severity: ArchiveProblemSeverity,
    pub path: Option<String>,
    /// Russian.
    pub text: String,
}

/// `ArchiveCheck`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveCheck {
    pub archive_id: String,
    pub summary: ArchiveCheckSummary,
    pub entries: u64,
    pub unpacked_bytes: u64,
    /// LZ4 frames with a content checksum that was verified.
    pub checksums: u64,
    /// At most 500, errors first.
    pub problems: Vec<ArchiveProblem>,
    pub ms: u64,
}

/// `ExtractTarget`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ExtractTarget {
    /// Created disabled, directly above the archive's mod.
    NewMod { name: String },
    /// Outside the instance and Stock Game; a new subfolder is made inside it.
    Folder { path: String },
}

/// The literal `"all"` of `ExtractSelection`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AllWord {
    #[serde(rename = "all")]
    All,
}

/// `ExtractSelection`: `{ paths }` (files or folders of the archive) or `"all"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ExtractSelection {
    All(AllWord),
    Paths { paths: Vec<String> },
}

/// `ExtractPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractPlan {
    pub archive_id: String,
    pub files: u64,
    pub unpacked_bytes: u64,
    pub target: ExtractTarget,
    /// The folder that will be created.
    pub resolved_path: String,
    /// Russian, new-mod: «выключен, над «Interesting NPCs»».
    pub placement: Option<String>,
    /// Files of the selection that already exist loose in the profile.
    pub already_loose: u64,
    pub free_bytes: u64,
    /// Russian.
    pub blocked: Option<String>,
    /// Russian.
    pub warnings: Vec<String>,
}

/// One skipped file of `ExtractResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedFile {
    pub path: String,
    pub reason: String,
}

/// `ExtractResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractResult {
    pub files: u64,
    pub bytes: u64,
    pub ms: u64,
    pub path: String,
    /// new-mod.
    pub mod_id: Option<u32>,
    pub skipped: Vec<SkippedFile>,
    pub cancelled: bool,
    /// Russian.
    pub message: String,
}
