//! The window contract (`app\src\installer\contract.ts`) on the Rust side: the same names in
//! camelCase, the same Russian texts. Field comments live in the TypeScript file.

use serde::{Deserialize, Serialize};

/// `SetupMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SetupMode {
    Install,
    Update,
    Uninstall,
}

/// `SetupInfo.installed`: DXMod found in the registry (or next to the uninstaller).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Installed {
    pub dir: String,
    pub version: String,
}

/// `SetupInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupInfo {
    pub mode: SetupMode,
    pub version: String,
    pub installed: Option<Installed>,
    pub default_dir: String,
    pub payload_bytes: u64,
    pub files: u64,
    /// The sandbox folder of a test run (`DXMOD_SETUP_SANDBOX`), `None` for a real one.
    pub sandbox: Option<String>,
}

/// `DirCheck`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirCheck {
    pub dir: String,
    pub ok: bool,
    pub problem: Option<String>,
    pub warning: Option<String>,
    pub drive: String,
    pub free_bytes: u64,
    pub need_bytes: u64,
    pub running: bool,
}

fn yes() -> bool {
    true
}

/// `InstallOptions` (missing switches mean the window's defaults: all on).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOptions {
    pub dir: String,
    #[serde(default = "yes")]
    pub desktop_shortcut: bool,
    #[serde(default = "yes")]
    pub start_menu_shortcut: bool,
    #[serde(default = "yes")]
    pub launch_after: bool,
}

/// `SetupStage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SetupStage {
    Preparing,
    Copying,
    Shortcuts,
    Registering,
    Done,
    Failed,
    Cancelled,
}

/// `SetupProgress`, the payload of the `setup-progress` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupProgress {
    pub stage: SetupStage,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: Option<String>,
    pub error: Option<String>,
}

/// `UninstallOptions`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallOptions {
    #[serde(default = "yes")]
    pub keep_data: bool,
}

/// `UninstallResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallResult {
    pub removed_files: u64,
    pub kept_data: bool,
    pub leftovers: Vec<String>,
    /// What happened to the `nxm://` handler: `Restored` (the one DXMod replaced is back),
    /// `Removed` (DXMod's own key went, nothing to restore), `None` (not DXMod's, left alone).
    pub nxm: Option<NxmOutcome>,
}

/// `UninstallResult.nxm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NxmOutcome {
    Restored,
    Removed,
}
