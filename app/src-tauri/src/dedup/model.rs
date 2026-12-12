//! «Склад без дублей»: the contract types (`app\src\api\contract.ts`, `Dedup*`) and the settings.

use doryx_dedup::policy::{self, Kind, Reason};
use serde::{Deserialize, Serialize};

/// `DedupMember`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DedupMember {
    pub mod_id: Option<u32>,
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub path: String,
    pub enabled: bool,
    pub wins: bool,
    pub keeper: bool,
    pub linked: bool,
}

/// `DedupGroup.skipped[]`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DedupSkipped {
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub path: String,
    pub reason: Reason,
}

/// `DedupGroup`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupGroup {
    pub id: String,
    pub size_bytes: u64,
    pub copies: u32,
    pub saving_bytes: u64,
    pub kind: Kind,
    pub same_path: bool,
    pub inside_one_mod: bool,
    /// `candidate` | `linked` | `partial` | `changed` | `split`.
    pub state: &'static str,
    pub members: Vec<DedupMember>,
    pub members_total: u32,
    pub skipped: Vec<DedupSkipped>,
    pub note: Option<String>,
}

/// `DedupScan`.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DedupScan {
    /// `idle` | `scanning` | `paused` | `ready` | `error`.
    pub state: &'static str,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub progress: Option<f64>,
    pub files_seen: u64,
    pub files_hashed: u64,
    pub bytes_read: u64,
    pub duration_ms: Option<u64>,
    pub message: Option<String>,
}

/// `DedupPlanOptions` (every field optional).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupPlanOptions {
    #[serde(default)]
    pub min_size_bytes: Option<u64>,
    #[serde(default)]
    pub kinds: Option<Vec<Kind>>,
    #[serde(default)]
    pub mods: Option<Vec<u32>>,
    #[serde(default)]
    pub include_disabled_mods: Option<bool>,
}

/// `Required<DedupPlanOptions>` as the plan used them.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlanOptions {
    pub min_size_bytes: u64,
    pub kinds: Vec<Kind>,
    pub mods: Option<Vec<u32>>,
    pub include_disabled_mods: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ByKind {
    pub kind: Kind,
    pub groups: u64,
    pub files: u64,
    pub saving_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ByMod {
    pub mod_id: Option<u32>,
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub files: u64,
    pub saving_bytes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LeftOutRow {
    pub reason: Reason,
    pub files: u64,
    pub bytes: u64,
}

/// `DedupPlan`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupPlan {
    pub scanned_at: String,
    pub options: PlanOptions,
    pub groups: u64,
    pub files: u64,
    pub saving_bytes: u64,
    pub already_linked_bytes: u64,
    pub same_path_bytes: u64,
    pub different_path_bytes: u64,
    pub inside_one_mod_bytes: u64,
    pub by_kind: Vec<ByKind>,
    pub by_mod: Vec<ByMod>,
    pub left_out: Vec<LeftOutRow>,
    pub top: Vec<DedupGroup>,
    pub free_space_bytes: u64,
    pub volume: String,
    pub warnings: Vec<String>,
}

/// `DedupResult.skipped[]`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultSkip {
    pub group_id: String,
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub path: String,
    pub reason: Reason,
    pub detail: String,
}

/// `DedupResult`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupResult {
    /// `apply` | `split`.
    pub op: &'static str,
    pub groups: u64,
    pub files: u64,
    pub bytes: u64,
    pub skipped: Vec<ResultSkip>,
    pub interrupted: bool,
    pub duration_ms: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WrittenVia {
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub path: String,
    /// `vfs-winner` | `directory-entry` | `tool`.
    pub how: &'static str,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Restorable {
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub path: String,
    pub archive: String,
}

/// `DedupChange`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupChange {
    pub group_id: String,
    pub detected_at: String,
    pub path: String,
    pub size_before: u64,
    pub size_after: u64,
    pub written_at: Option<String>,
    pub written_via: Option<WrittenVia>,
    pub members: Vec<DedupMember>,
    pub restorable: Vec<Restorable>,
}

/// `DedupStatus`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupStatus {
    /// `idle` | `scanning` | `applying` | `splitting` | `checking` | `recovering` | `blocked`.
    pub state: &'static str,
    pub blocked_reason: Option<String>,
    pub linked_groups: u64,
    pub linked_files: u64,
    pub saved_bytes: u64,
    pub available_bytes: Option<u64>,
    pub changes: u64,
    pub protect: bool,
    pub last_scan_at: Option<String>,
    pub last_check_at: Option<String>,
    pub journal_pending: bool,
    pub scan: Option<DedupScan>,
    /// `dxmod\dedup\kept\`: new contents saved before a restore-from-archive.
    pub kept_bytes: u64,
}

/// `applyDedup` / `splitLinks` target: group ids, `"all"`, or `{ modId }` (split only).
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum DedupTarget {
    Ids(Vec<String>),
    Word(String),
    Mod {
        #[serde(rename = "modId")]
        mod_id: u32,
    },
}

/// `checkLinks` options.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CheckOpts {
    #[serde(default)]
    pub content: Option<bool>,
}

/// `setDedupSettings` input.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsIn {
    #[serde(default)]
    pub min_size_bytes: Option<u64>,
    #[serde(default)]
    pub kinds: Option<Vec<Kind>>,
    #[serde(default)]
    pub protect: Option<bool>,
}

/// `<instance>\dxmod\dedup\settings.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DedupSettings {
    pub min_size_bytes: u64,
    pub kinds: Vec<Kind>,
    pub protect: bool,
}

impl Default for DedupSettings {
    fn default() -> Self {
        DedupSettings { min_size_bytes: policy::DEFAULT_MIN, kinds: Kind::defaults().into_iter().collect(), protect: true }
    }
}

/// `resolveDedupChange` action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResolveAction {
    RestoreFromArchive,
    KeepNew,
    Split,
}
