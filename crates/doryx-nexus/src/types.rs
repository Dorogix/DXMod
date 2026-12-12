//! Types of the UI contract (`app/src/api/contract.ts`, camelCase JSON) plus the resolved
//! metadata of a Nexus file.

use serde::{Deserialize, Serialize};

/// `NexusAccount`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NexusAccount {
    pub connected: bool,
    pub name: Option<String>,
    pub is_premium: bool,
    pub is_supporter: bool,
    pub avatar: Option<String>,
    pub daily_remaining: Option<i64>,
    pub hourly_remaining: Option<i64>,
    pub error: Option<String>,
}

/// `DownloadJobState`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DownloadState {
    Queued,
    Downloading,
    Paused,
    Done,
    Failed,
    Canceled,
}

impl DownloadState {
    /// Queued, downloading or paused.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Downloading | Self::Paused)
    }
}

/// `DownloadJob.source`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum JobSource {
    Nxm,
    Premium,
    Url,
}

/// `DownloadJob`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadJob {
    pub id: String,
    pub file_name: String,
    pub mod_name: Option<String>,
    pub mod_id: Option<i64>,
    pub file_id: Option<i64>,
    pub version: Option<String>,
    pub size_bytes: Option<u64>,
    pub done_bytes: u64,
    pub speed_bps: Option<f64>,
    pub state: DownloadState,
    pub error: Option<String>,
    pub path: Option<String>,
    pub source: JobSource,
    pub started_at: String,
    pub resumable: bool,
    /// The archive's `.meta` says `installed=true` (DXMod or MO2 installed it): read when the
    /// list is loaded and when an install from this archive finishes.
    #[serde(default)]
    pub installed: bool,
}

/// `NexusFile.category`.
pub fn file_category(category_id: Option<i64>, category_name: Option<&str>) -> &'static str {
    match category_id {
        Some(1) => return "main",
        Some(2) => return "update",
        Some(3) => return "optional",
        Some(4) => return "old",
        Some(5) => return "misc",
        Some(7) => return "archived",
        _ => {}
    }
    match category_name.map(str::to_ascii_uppercase).as_deref() {
        Some("MAIN") => "main",
        Some("UPDATE") => "update",
        Some("OPTIONAL") => "optional",
        Some("OLD_VERSION") => "old",
        Some("MISCELLANEOUS") => "misc",
        Some("ARCHIVED") => "archived",
        _ => "other",
    }
}

/// `NexusFile`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NexusFile {
    pub file_id: i64,
    pub name: String,
    pub version: Option<String>,
    pub category: String,
    pub size_bytes: Option<u64>,
    pub uploaded_at: Option<String>,
    pub description: String,
    pub file_name: String,
    pub is_primary: bool,
}

/// `NexusModInfo`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NexusModInfo {
    pub mod_id: i64,
    pub name: String,
    pub summary: String,
    pub author: Option<String>,
    pub version: Option<String>,
    pub picture_url: Option<String>,
    pub endorsements: Option<i64>,
    pub updated_at: Option<String>,
    pub adult: bool,
    pub url: String,
    pub files: Vec<NexusFile>,
    pub installed_as: Vec<String>,
}

/// `ModUpdate`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModUpdate {
    pub mod_id: i64,
    pub mod_name: String,
    pub installed: Option<String>,
    /// Newest version on Nexus; for starter-pack mods the version of the pack's file for the
    /// build's game version.
    pub latest: Option<String>,
    pub url: String,
    /// Russian, when every file of the newest version names only another game version
    /// («2.3.1, похоже, только для Skyrim 1.7 — у вас 1.6.1170»), else `None`.
    #[serde(default)]
    pub warning: Option<String>,
}

/// What MO2 knows about a Nexus download (file info + mod info): written to the `.meta`.
/// Public Nexus data only (no keys, no download URLs), so it may be persisted.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct FileMeta {
    pub mod_id: i64,
    pub file_id: i64,
    /// File title (`name`).
    pub name: String,
    /// File name on the CDN (`file_name`).
    pub file_name: String,
    /// File version (empty when Nexus has none).
    pub version: String,
    /// Mod title.
    pub mod_name: String,
    /// The mod's current version (MO2 `newestVersion`).
    pub mod_version: String,
    /// Nexus category of the mod (MO2 `.meta` `category`).
    pub category_id: i64,
    /// File category (1 main, 2 update, 3 optional, 4 old, 5 misc, 7 archived).
    pub file_category: i64,
    /// Upload time (Unix seconds), 0 = unknown.
    pub uploaded: i64,
    /// File description, plain text.
    pub description: String,
    pub author: String,
    pub uploader: String,
    pub uploader_url: String,
    /// Exact size from Nexus (`size_in_bytes`), if given.
    pub size_bytes: Option<u64>,
}
