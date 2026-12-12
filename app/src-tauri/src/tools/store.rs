//! What DXMod remembers about the tools of a build, in `<instance>\dxmod\tools.json`: the exe the
//! user picked (`setToolPath`), the folder DXMod installed a tool into, the DXMod entry that
//! stands in for an MO2 executable, and the last run. MO2's `ModOrganizer.ini` is never written:
//! MO2 keeps its executables in memory and writes the whole file back on exit, so an entry added
//! by DXMod while MO2 is open would be lost (or would undo the user's changes).
//!
//! Latest versions (GitHub releases, Nexus files) are cached per DXMod in
//! `<data>\cache\tools-latest.json`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

/// File name inside `<instance>\dxmod`.
pub const FILE: &str = "tools.json";
/// File name inside `<data>\cache`.
pub const LATEST_FILE: &str = "tools-latest.json";

/// `ToolInfo.lastRun`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastRun {
    pub at: String,
    pub exit_code: Option<i64>,
    pub duration_ms: u64,
    pub new_files: usize,
    pub changed_files: usize,
}

/// One tool of a build.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolState {
    /// Exe picked by the user (`setToolPath`): wins over everything found.
    pub user_path: Option<String>,
    /// Exe of the copy DXMod installed (`installTool`, `tool` installs).
    pub installed_path: Option<String>,
    pub installed_version: Option<String>,
    pub last_run: Option<LastRun>,
}

/// `<instance>\dxmod\tools.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolsFile {
    pub version: u32,
    pub tools: BTreeMap<String, ToolState>,
}

impl ToolsFile {
    pub fn path(dxmod_dir: &Path) -> PathBuf {
        dxmod_dir.join(FILE)
    }

    /// Reads the file; a missing or unreadable one is empty.
    pub fn read(dxmod_dir: &Path) -> ToolsFile {
        std::fs::read(Self::path(dxmod_dir))
            .ok()
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default()
    }

    pub fn tool(&self, id: &str) -> ToolState {
        self.tools.get(id).cloned().unwrap_or_default()
    }

    /// Reads, changes and writes the file (atomically).
    pub fn update(dxmod_dir: &Path, f: impl FnOnce(&mut ToolsFile)) -> AppResult<ToolsFile> {
        let mut file = Self::read(dxmod_dir);
        f(&mut file);
        file.version = 1;
        file.tools.retain(|_, t| *t != ToolState::default());
        let text = serde_json::to_vec_pretty(&file)
            .map_err(|e| AppError::new(format!("tools.json: {e}")))?;
        std::fs::create_dir_all(dxmod_dir).map_err(|e| {
            AppError::new(format!("Не удалось создать папку {}: {e}", dxmod_dir.display()))
        })?;
        doryx_core::fsutil::atomic_write(&Self::path(dxmod_dir), &text)?;
        Ok(file)
    }
}

/// One asset of a GitHub release.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CachedAsset {
    pub name: String,
    pub size: u64,
    pub url: String,
    /// GitHub's `digest` of the asset (`sha256:<hex>`), the hex part in lowercase.
    pub sha256: Option<String>,
}

/// A GitHub release or a Nexus file as last read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CachedLatest {
    /// Unix seconds of the check.
    pub checked: i64,
    pub version: Option<String>,
    /// Release page (GitHub) or mod page (Nexus).
    pub page: String,
    pub assets: Vec<CachedAsset>,
    /// Nexus: the file DXMod would download.
    pub file_id: Option<i64>,
    pub file_name: Option<String>,
    pub size: Option<u64>,
    /// The last check failed (the old values, if any, are kept).
    pub error: Option<String>,
}

/// `<data>\cache\tools-latest.json`, keyed `github:<repo>` / `nexus:<mod id>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LatestCache {
    pub entries: BTreeMap<String, CachedLatest>,
}

impl LatestCache {
    pub fn read(path: &Path) -> LatestCache {
        std::fs::read(path)
            .ok()
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_vec_pretty(self) {
            let _ = doryx_core::fsutil::atomic_write(path, &text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_round_trips_and_drops_empty_entries() {
        let dir = std::env::temp_dir().join(format!("dxmod-tools-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(ToolsFile::read(&dir), ToolsFile::default());
        ToolsFile::update(&dir, |f| {
            f.tools.entry("xedit".into()).or_default().user_path = Some(r"D:\x\SSEEdit64.exe".into());
            f.tools.entry("pandora".into()).or_default();
        })
        .unwrap();
        let f = ToolsFile::read(&dir);
        assert_eq!(f.version, 1);
        assert_eq!(f.tools.len(), 1, "empty entries are not kept");
        assert_eq!(f.tool("xedit").user_path.as_deref(), Some(r"D:\x\SSEEdit64.exe"));
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(text.contains("\"userPath\""), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
