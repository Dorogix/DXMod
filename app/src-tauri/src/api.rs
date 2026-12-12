//! Data shapes of the UI contract (`app/src/api/contract.ts`). Field names and tagged
//! unions serialise exactly as the TypeScript types expect.

use serde::{Deserialize, Serialize};

/// `Requirement`, `SectionTarget`, `AutoSectionsSettings` (shapes of `doryx-insight`).
pub use doryx_insight::{AutoSectionsSettings, Requirement, SectionMapEntry, SectionTarget};

/// `InstanceSummary`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceSummary {
    pub path: String,
    pub game_name: String,
    pub game_path: String,
    pub game_version: Option<String>,
    /// `"steam" | "gog" | "epic" | "unknown"`.
    pub variant: &'static str,
    pub portable: bool,
    pub profiles: Vec<String>,
    pub active_profile: String,
    pub mo2_running: bool,
    /// The owner's own build name for the stage (`setBuildName`), kept per instance in the
    /// DXMod settings, never in the MO2 instance. `null` = not named yet. The modlist
    /// author's name (MO2's primary executable title) is never used here.
    pub build_title: Option<String>,
    /// Second line under the build name; `null` = show the active profile name.
    pub build_subtitle: Option<String>,
    /// DXMod's own test profiles that exist («DXMod — Охотник», «DXMod — Примерочная»): hidden in
    /// the profile dropdown.
    pub test_profiles: Vec<String>,
}

/// `ModRow`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModRow {
    pub id: u32,
    pub priority: u32,
    pub name: String,
    pub display_name: String,
    pub enabled: bool,
    pub is_separator: bool,
    pub section_id: Option<u32>,
    pub category: Option<String>,
    /// MO2 parity part 2: `meta.ini` `category` ids in MO2's order (primary first); `[]` when
    /// none is set, for separators and rows without a folder.
    pub category_ids: Vec<i32>,
    pub version: Option<String>,
    pub newest_version: Option<String>,
    pub nexus_id: Option<i64>,
    pub url: Option<String>,
    pub author: Option<String>,
    pub size_bytes: Option<u64>,
    pub overwrites: u32,
    pub overwritten: u32,
    pub fully_overwritten: bool,
    pub has_plugins: u32,
    pub has_root: bool,
    pub locked: bool,
    /// Long note: `meta.ini` `notes` as plain text (MO2's HTML stripped, a plain note as written).
    pub notes: Option<String>,
    /// Short note: `meta.ini` `comments` (MO2's «Notes» column).
    pub comments: Option<String>,
    /// `#rrggbb` of `meta.ini` `color` (MO2's `QColor`; separators and regular mods); `None` = default.
    pub color: Option<String>,
    /// MO2 parity part 3: `meta.ini` `endorsed` (0 «no», 1 «yes», 3 «never»); `None` = unknown (no
    /// key, MO2's 2, a separator or a row without a folder).
    pub endorsed: Option<EndorseState>,
    /// MO2 parity part 3: `meta.ini` `tracked`; `None` = unknown (no key).
    pub tracked: Option<bool>,
    /// The known update is ignored (`ignoredVersion` = the newest version known).
    pub update_ignored: bool,
    /// A copy «<name>_backup<N>» (MO2's backup): `<name>`.
    pub backup_of: Option<String>,
    /// «Склад без дублей»: bytes of this mod stored once together with other copies (deleting
    /// the mod frees `sizeBytes − sharedBytes`); `None` before the store was used.
    pub shared_bytes: Option<u64>,
    /// «Примерочная»: this mod's role in the active try-on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub try_on: Option<crate::tryon::model::TryOnRole>,
}

/// `ModEditResult` (MO2 parity, part 1: list actions, see [`crate::listedit`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModEditResult {
    /// The row this call created or renamed, as `listMods` returns it now.
    pub id: Option<u32>,
    /// Russian, e.g. «Переименован: «Old» → «New»».
    pub message: String,
    pub timeline_event_id: Option<String>,
}

/// `ModInfoEdit` («Сведения»): an empty string clears a field; `nexusId` `null` = not from Nexus.
/// `getModInfo` answers the same shape with `meta.ini`'s own values (see
/// [`crate::listedit`]'s `get_mod_info`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModInfoEdit {
    pub version: String,
    pub author: String,
    pub url: String,
    pub nexus_id: Option<i64>,
}

/// `EndorseState` (MO2 parity part 3): `meta.ini` `endorsed` 1 / 0 / 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EndorseState {
    Yes,
    No,
    Never,
}

/// `NexusMarkAction` (MO2 parity part 3): `setNexusMark`'s action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NexusMarkAction {
    /// Nexus `endorse`.
    Endorse,
    /// Nexus `abstain` (the answer's status decides: «Abstained» → never, else no).
    Unendorse,
    /// «Не буду одобрять»: local only, no request (MO2 «Won't endorse»).
    Never,
    Track,
    Untrack,
}

/// One mod `setNexusMark` could not mark (Russian reason).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NexusMarkFailure {
    /// The row id (`ModRow.id`).
    pub mod_id: u32,
    /// Its display name.
    pub name: String,
    pub reason: String,
}

/// `NexusMarkResult` (MO2 parity part 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NexusMarkResult {
    /// Rows whose `meta.ini` mark changed (rows sharing one Nexus mod all follow).
    pub changed: u32,
    /// `setNexusMark`: Nexus mods already so — nothing sent (rows of «не буду» one by one); 0 for
    /// `syncNexusMarks`.
    pub unchanged: u32,
    pub failed: Vec<NexusMarkFailure>,
    /// Display names left alone: no Nexus id, separators, rows without a folder, copies.
    pub skipped: Vec<String>,
    /// Russian summary.
    pub message: String,
}

/// `GameInstall` (MO2 parity part 3, stage 4 «Новая сборка»): a Skyrim SE / AE folder found on
/// this PC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameInstall {
    /// The folder with `SkyrimSE.exe`.
    pub path: String,
    /// `GameStore`: `"steam" | "gog" | "epic" | "unknown"` (by files, as MO2).
    pub store: &'static str,
    /// `SkyrimSE.exe` file version, e.g. `1.6.1170.0`.
    pub version: Option<String>,
    /// Russian: where it was found.
    pub source: String,
    /// `skse64_loader.exe` is next to the game.
    pub skse: bool,
}

/// `NewInstanceOptions`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewInstanceOptions {
    pub name: String,
    pub folder: String,
    pub game_path: String,
    pub profile: String,
    pub local_saves: bool,
    pub local_settings: bool,
    pub archive_invalidation: bool,
}

/// `NewInstanceCheck`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewInstanceCheck {
    /// The normalised full path of the build folder (as typed when it is not a full path).
    pub folder: String,
    /// Russian, blocking.
    pub problems: Vec<String>,
    /// Russian, not blocking.
    pub warnings: Vec<String>,
    /// Free space on the folder's drive.
    pub free_bytes: Option<u64>,
    /// `GameStore` of `gamePath`.
    pub store: &'static str,
    pub version: Option<String>,
    /// The titles of MO2's list the build gets, in its order.
    pub executables: Vec<String>,
}

/// `ModListExportFormat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModListExportFormat {
    Text,
    Csv,
}

/// `FileConflict`. `otherModId` is `-1` for the game's Data folder and `overwrite`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileConflict {
    pub path: String,
    pub other_mod_id: i64,
    pub other_mod_name: String,
}

/// `ModConflicts`. The two lists are capped at [`crate::mods::CONFLICT_LIST_CAP`];
/// `overwritesTotal` / `overwrittenByTotal` (extra fields, ignored by older UIs) tell
/// how many files there are in total.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModConflicts {
    pub mod_id: u32,
    pub overwrites: Vec<FileConflict>,
    pub overwritten_by: Vec<FileConflict>,
    pub non_conflicting: u32,
    pub overwrites_total: u32,
    pub overwritten_by_total: u32,
    pub truncated: bool,
}

/// `RemoveModsResult` («Удалить мод», see [`crate::uninstall`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveModsResult {
    pub removed: Vec<RemovedMod>,
    /// Plugins of the removed mods that another mod (or the game's Data, Overwrite) still
    /// provides: left in the lists.
    pub kept_plugins: Vec<String>,
    /// The profile backup made before the lists were written.
    pub backup: Option<String>,
    pub timeline_event_id: Option<String>,
    /// Russian: «Удалён «X»: папка перенесена в dxmod\replaced, плагинов убрано: 1».
    pub message: String,
}

/// `RemoveModsResult.removed[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovedMod {
    pub name: String,
    /// The folder now under `dxmod\replaced` (or the hidden `.dxmod-replaced` of the mods folder
    /// when `dxmod\replaced` is on another volume); empty when the folder was gone already.
    pub moved_to: String,
    /// Plugins taken out of `plugins.txt` / `loadorder.txt`.
    pub plugins: Vec<String>,
}

/// `PluginProblem`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginProblem {
    /// `"missingMaster" | "masterBelowDependent" | "nonMasterAboveMaster" | "dirty" | "message"`.
    pub kind: &'static str,
    /// `"info" | "warning" | "error"`.
    pub severity: &'static str,
    pub text: String,
}

/// `PluginRow`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRow {
    pub name: String,
    pub load_index: Option<String>,
    pub enabled: bool,
    pub is_primary: bool,
    pub is_master: bool,
    pub is_light: bool,
    pub light_eligible: bool,
    pub provider_mod_id: Option<u32>,
    pub provider_mod_name: Option<String>,
    pub masters: Vec<String>,
    pub locked: bool,
    pub problems: Vec<PluginProblem>,
}

/// `PluginLimits`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginLimits {
    pub full: usize,
    pub full_max: usize,
    pub light: usize,
    pub light_max: usize,
}

/// `Executable`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Executable {
    pub title: String,
    pub binary: String,
    pub arguments: String,
    /// `"game" | "xedit" | "bodyslide" | "pandora" | "dyndolod" | "synthesis" | "loot" | "tool"`.
    pub icon: &'static str,
    pub is_primary: bool,
    pub missing: bool,
    /// `"data:image/png;base64,..."` (64x64) from the binary itself; `null` = use `icon`.
    pub icon_url: Option<String>,
}

/// `ProgramEntry` (MO2 parity part 2): an entry of MO2's list for the «Свои программы» editor,
/// hidden ones included (`listExecutables` leaves them out).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramEntry {
    #[serde(flatten)]
    pub exe: Executable,
    pub hidden: bool,
}

/// `FolderKind`: entries of the «Открыть папку» menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderKind {
    Game,
    MyGames,
    Ini,
    Saves,
    SkseLogs,
    CrashLogs,
    Instance,
    Mods,
    Profile,
    Overwrite,
    Downloads,
    Mo2,
    Mo2Plugins,
    Mo2Styles,
    Mo2Logs,
    Dxmod,
    DxmodData,
    DxmodLogs,
    DxmodBackups,
}

/// `FolderLink`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderLink {
    pub kind: FolderKind,
    pub title: String,
    /// Empty when it cannot be determined (no instance open, MO2 not found).
    pub path: String,
    /// `"game" | "instance" | "mo2" | "dxmod"`.
    pub group: &'static str,
    pub exists: bool,
}

/// `SortMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SortMode {
    Auto,
    Suggest,
    #[default]
    Manual,
}

// Smart sort shapes that `doryx-sort` already serialises exactly as the contract:
// `SortMove`, `SortWarning`, `SortRule`, `MasterlistInfo`, `PluginSortStyle` ("fix" | "loot").
pub use doryx_sort::plugins::{MasterlistInfo, PluginStyle as PluginSortStyle};
pub use doryx_sort::{SortMove, SortRule, SortWarning};

/// `SortScope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortScope {
    #[default]
    All,
    Mods,
    Plugins,
}

impl SortScope {
    /// The mod list takes part.
    pub fn mods(self) -> bool {
        self != SortScope::Plugins
    }

    /// The plugin list takes part.
    pub fn plugins(self) -> bool {
        self != SortScope::Mods
    }
}

/// `SortPreview.stats`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SortStats {
    /// Mods checked (separators not counted; 0 when the scope has no mods).
    pub mods: usize,
    /// Plugins checked (0 when the scope has no plugins).
    pub plugins: usize,
    /// Constraints / rules the engines used.
    pub rules: usize,
    pub duration_ms: u64,
}

/// `SortPreview`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SortPreview {
    pub scope: SortScope,
    pub plugin_style: PluginSortStyle,
    /// Mods first (by `toIndex`), then plugins (by `toIndex`).
    pub moves: Vec<SortMove>,
    pub warnings: Vec<SortWarning>,
    pub masterlist: MasterlistInfo,
    pub stats: SortStats,
}

/// `SortApplyResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SortApplyResult {
    pub applied: usize,
    /// Locked or no longer in the list.
    pub skipped: usize,
    /// Folder of the backup made before applying (`null` when nothing was written).
    pub backup: Option<String>,
}

/// `SortStatus.lastAuto`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SortAutoInfo {
    pub mods: usize,
    pub plugins: usize,
    pub text: String,
    /// When the placement was written (RFC 3339, UTC), so the UI can tell a recent one.
    pub time: String,
}

/// `SortStatus` (payload of the `sort-status` event).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SortStatus {
    pub mode: SortMode,
    /// Suggest mode: moves found by the last background check. `None` = not checked:
    /// manual or auto mode, a check is pending or running, or the last check failed fully.
    pub hints: Option<usize>,
    pub busy: bool,
    pub last_auto: Option<SortAutoInfo>,
    /// The last background check failed fully (`hints` is `None`) or in part (`hints`
    /// counts only what was checked). Russian, one line per failed part.
    pub error: Option<String>,
}

/// One move sent back by `applySort`. Lenient on purpose: only what placing needs
/// (`kind`, `name`, `fromIndex`, `toIndex`, `after`) is required; the rest of a preview
/// move may be left out.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SortMoveInput {
    pub kind: doryx_sort::ItemKind,
    pub name: String,
    pub from_index: usize,
    pub to_index: usize,
    pub after: Option<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub confidence: Option<doryx_sort::Confidence>,
    #[serde(default)]
    pub related: Vec<String>,
    #[serde(default)]
    pub rule_id: Option<String>,
    #[serde(default)]
    pub selected: bool,
}

impl From<SortMoveInput> for SortMove {
    fn from(m: SortMoveInput) -> SortMove {
        SortMove {
            kind: m.kind,
            name: m.name,
            from_index: m.from_index,
            to_index: m.to_index,
            after: m.after,
            reason: m.reason,
            confidence: m.confidence.unwrap_or(doryx_sort::Confidence::Low),
            related: m.related,
            rule_id: m.rule_id,
            selected: m.selected,
        }
    }
}

/// `applySort(moves: SortMove[] | "all")`.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum SortSelection {
    Moves(Vec<SortMoveInput>),
    All(String),
}

/// `addSortRule(rule)`. Kind and relation are strings so that bad values get a Russian
/// message from the core instead of a deserialisation error.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSortRule {
    pub kind: String,
    pub subject: String,
    pub relation: String,
    pub target: String,
    #[serde(default)]
    pub note: Option<String>,
}

/// `PreflightItem`: a concrete subject of an issue (mod, plugin or file).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightItem {
    /// Mod name, plugin or file (path relative to the mod).
    pub label: String,
    /// Mod folder, for «Открыть папку» / jump to the mod in the list.
    #[serde(rename = "mod")]
    pub mod_name: Option<String>,
    /// Absolute file path for «Открыть файл», when meaningful.
    pub path: Option<String>,
    /// Russian, e.g. «строка 12: неизвестный тип "Spel"».
    pub note: Option<String>,
}

/// `PreflightIssue`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightIssue {
    /// Stable: kind + subject (used by `fixPreflight` / `ignorePreflight`).
    pub id: String,
    /// `"info" | "warning" | "error"`.
    pub severity: &'static str,
    pub title: String,
    pub detail: String,
    pub fix_label: Option<String>,
    /// `PreflightCategory`: `"game" | "skse" | "plugins" | "requirements" | "distributions" |
    /// "animations" | "meshes" | "generators" | "ini" | "environment"`.
    pub category: &'static str,
    /// At most [`crate::preflight::MAX_ITEMS`].
    pub items: Vec<PreflightItem>,
    /// Total count, even when `items` is cut.
    pub item_count: usize,
    /// The user may hide it; it comes back when its items change.
    pub ignorable: bool,
    /// `"safe"` (profile lists / INI with a backup) | `"changes-files"` (hides or restores files
    /// in mods, with a backup) | `null` (no automatic fix).
    pub fix_risk: Option<&'static str>,
    /// «Автоперегенерация»: issues `regen:<tool>` open `planRebuild`; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub regen_tool: Option<crate::regen::model::RegenTool>,
}

/// `PreflightReport`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightReport {
    /// Not ignored; sorted error > warning > info, then by category.
    pub issues: Vec<PreflightIssue>,
    /// Hidden by the user.
    pub ignored: Vec<PreflightIssue>,
    /// RFC 3339.
    pub checked_at: String,
    /// Heavy scans still running: more issues may appear (pushed by the `preflight` event).
    pub scanning: bool,
    /// 0..1 while scanning.
    pub scan_progress: Option<f64>,
    /// Mode `block` and at least one error: «Играть» refuses to launch.
    pub blocking: bool,
    /// Of this call.
    pub duration_ms: u64,
}

/// `PreflightFixResult`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightFixResult {
    /// Russian, what was done.
    pub message: String,
    /// Backup folder, when one was made.
    pub backup: Option<String>,
    /// Fresh report after the fix.
    pub report: PreflightReport,
}

/// `PreflightMode`: before «Играть»: `off` = no check, `warn` = the dialog shows problems (the
/// user may still play), `block` = no launch while errors remain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PreflightMode {
    Off,
    #[default]
    Warn,
    Block,
}

/// Error message of `launch` refused in mode `block` while preflight errors remain
/// (`PREFLIGHT_BLOCKED` of the contract).
pub const PREFLIGHT_BLOCKED: &str =
    "Запуск остановлен предполётной проверкой: в сборке есть ошибки.";

/// `TaskInfo`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskInfo {
    pub id: String,
    pub title: String,
    pub progress: Option<f64>,
    pub detail: Option<String>,
    /// Set on a finished task's final snapshot (a notice); `null` while the task runs. A task
    /// that disappears without one has no known outcome (the UI must not call it done).
    pub outcome: Option<TaskOutcome>,
}

/// `TaskInfo.outcome`: `"done" | "cancelled" | "failed"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskOutcome {
    Done,
    /// Stopped by the user, or stopped early after an error.
    Cancelled,
    Failed,
}

/// `GameState`: `{"state":"idle"}`, `{"state":"preparing","step":...}`,
/// `{"state":"running","exe":...,"pid":...,"sinceMs":...}`,
/// `{"state":"exited","exe":...,"code":...,"crashed":...}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum GameState {
    Idle,
    Preparing {
        step: String,
    },
    Running {
        exe: String,
        pid: u32,
        since_ms: i64,
    },
    Exited {
        exe: String,
        code: i64,
        crashed: bool,
    },
}

impl GameState {
    /// A launch is being prepared or a program is running.
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            GameState::Preparing { .. } | GameState::Running { .. }
        )
    }
}

/// `CrashSummary`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashSummary {
    pub file: String,
    pub time: String,
    pub probable_cause: Option<String>,
    pub suspects: Vec<String>,
}

/// `CrashSuspect`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashSuspect {
    /// `"dll" | "plugin" | "mesh" | "script" | "form" | "mod"`.
    pub kind: doryx_insight::crashlog::SuspectKind,
    pub name: String,
    /// The enabled mod that provides it (VFS winner), when known.
    pub r#mod: Option<String>,
    pub weight: f64,
    pub evidence: String,
}

/// `CrashReport`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashReport {
    pub id: String,
    pub file: String,
    pub time: String,
    pub game_version: Option<String>,
    pub signature: String,
    pub exception: Option<String>,
    pub probable_cause: Option<String>,
    pub suspects: Vec<CrashSuspect>,
    pub timeline_event_id: Option<String>,
    /// «Пульс Papyrus» of that session, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pulse: Option<PulseBadge>,
    /// Crash Logger: `Overstressed` with a frozen VM (not in the contract; the hunter's rule).
    #[serde(skip)]
    pub papyrus_overload: bool,
    /// «Примерочная»: the crash happened during a try-on run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub try_on: Option<crate::tryon::model::TryOnTag>,
}

/// `CrashStartedAfter`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashStartedAfter {
    pub event_id: String,
    pub at: String,
    pub title: String,
    pub mods: Vec<String>,
    pub score: f64,
    pub reason: String,
}

/// `CrashGroup`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashGroup {
    pub signature: String,
    pub count: usize,
    pub first: String,
    pub last: String,
    pub crash_ids: Vec<String>,
    pub probable_cause: Option<String>,
    pub suspects: Vec<CrashSuspect>,
    pub started_after: Vec<CrashStartedAfter>,
    pub last_good_event_id: Option<String>,
    pub history_note: Option<String>,
}

/// `SaveSummary`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSummary {
    pub file: String,
    pub name: String,
    pub time: String,
    pub size_bytes: u64,
    pub character: Option<String>,
    pub level: Option<u32>,
    pub location: Option<String>,
}

// ------------------------------------------------------------- «Доктор сейвов» / «Сейвы»

/// `SaveInfo["health"]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveHealth {
    Ok,
    Warning,
    Bad,
    Unknown,
}

/// `SaveInfo` (= `SaveSummary` + header, thumbnail, co-save, health).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveInfo {
    pub file: String,
    pub name: String,
    pub time: String,
    pub size_bytes: u64,
    pub character: Option<String>,
    pub level: Option<u32>,
    pub location: Option<String>,
    pub number: Option<u32>,
    pub race: Option<String>,
    pub game_date: Option<String>,
    /// `data:image/png;base64,...`, about 256 px wide.
    pub screenshot: Option<String>,
    pub co_save_bytes: Option<u64>,
    pub plugins: Option<u32>,
    pub health: SaveHealth,
    pub health_note: Option<String>,
    pub has_backup: bool,
    /// Made by «Поднять уровень»: from the record `<stem>.dxmod.json` next to the save, else
    /// from an old `…_DXModLv<T>` name.
    pub level_up: Option<SaveLevelUp>,
}

/// `SaveInfo["levelUp"]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveLevelUp {
    /// The source save's file name (`Save41_….ess`); for an old name whose source is not in the
    /// folder any more, `Save<its number>`.
    pub source: String,
    pub target_level: u32,
}

/// `SaveThreadGroup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveThreadGroup {
    pub script: String,
    pub event: Option<String>,
    pub count: u32,
    pub suspended: u32,
    #[serde(rename = "mod")]
    pub r#mod: Option<String>,
}

/// `SaveFix`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SaveFix {
    ZeroThreads,
    RemoveUnattached,
    RemoveUndefined,
}

/// `SaveProblem.severity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProblemSeverity {
    Info,
    Warning,
    Error,
}

/// `SaveProblem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProblem {
    pub id: String,
    pub severity: ProblemSeverity,
    pub title: String,
    pub detail: String,
    pub fix: Option<SaveFix>,
}

/// `SaveCounts`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCounts {
    pub script_instances: u32,
    pub unattached_instances: u32,
    pub references: u32,
    pub arrays: u32,
    pub active_threads: u32,
    pub suspended_stacks: u32,
    pub function_messages: u32,
    pub undefined_scripts: u32,
}

/// `SaveDiagnosis.undefinedScripts[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UndefinedScript {
    pub script: String,
    pub instances: u32,
}

/// `SaveDiagnosis.growth`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveGrowth {
    pub prev_file: String,
    pub size_delta: i64,
    pub threads_delta: i64,
    pub instances_delta: i64,
}

/// `SaveDiagnosis`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveDiagnosis {
    pub file: String,
    pub size_bytes: u64,
    pub papyrus_bytes: u64,
    pub counts: SaveCounts,
    pub thread_groups: Vec<SaveThreadGroup>,
    pub undefined_scripts: Vec<UndefinedScript>,
    pub missing_plugins: Vec<String>,
    pub growth: Option<SaveGrowth>,
    pub problems: Vec<SaveProblem>,
}

/// `SaveCleanPlan.fixes[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveCleanFix {
    pub fix: SaveFix,
    pub count: u32,
    pub detail: String,
}

/// `SaveCleanPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCleanPlan {
    pub file: String,
    pub fixes: Vec<SaveCleanFix>,
    pub thread_scripts: Vec<String>,
    pub warnings: Vec<String>,
    pub blocked: Option<String>,
}

/// `SaveCleanResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCleanResult {
    pub file: String,
    pub backup: String,
    pub before: SaveCounts,
    pub after: SaveCounts,
    pub message: String,
}

/// `LevelUpPlan` («Поднять уровень»).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelUpPlan {
    pub file: String,
    pub current_level: u32,
    pub current_xp: f64,
    pub threshold: f64,
    pub target_level: u32,
    pub xp_to_add: u64,
    pub new_xp: f64,
    pub level_ups: u32,
    pub new_file: String,
    pub warnings: Vec<String>,
    pub blocked: Option<String>,
}

/// `HuntOutcome`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HuntOutcome {
    Crash,
    NoCrash,
    Unsure,
}

/// `HuntStep`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HuntStep {
    pub step: u32,
    pub disabled: Vec<String>,
    pub outcome: Option<HuntOutcome>,
    pub detected: Option<HuntOutcome>,
    pub at: String,
}

/// `HuntState`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HuntState {
    pub active: bool,
    pub signature: Option<String>,
    pub profile: Option<String>,
    pub save: Option<String>,
    pub candidates: Vec<String>,
    pub cleared: Vec<String>,
    pub step: u32,
    pub steps_left_estimate: u32,
    pub current: Option<HuntStep>,
    pub history: Vec<HuntStep>,
    pub culprit: Option<Vec<String>>,
    pub message: String,
}

/// `HuntOptions.candidates`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HuntCandidates {
    SinceLastGood,
    Suspects,
    AllEnabled,
}

/// `HuntOptions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HuntOptions {
    pub signature: Option<String>,
    pub candidates: HuntCandidates,
    pub save: Option<String>,
}

/// `StarterModRow`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StarterModRow {
    pub id: String,
    pub name: String,
    /// `"required" | "recommended" | "optional"`.
    pub tier: &'static str,
    pub installed: bool,
    pub description: String,
}

// ------------------------------------------------------------------- «Машина времени»

/// `TimelineEventKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TimelineEventKind {
    Install,
    Update,
    Uninstall,
    Enable,
    Disable,
    Order,
    Plugins,
    Sort,
    Tool,
    PreflightFix,
    Starter,
    Restore,
    External,
    Game,
    Manual,
    /// «Склад без дублей»: files linked or split.
    Dedup,
    /// «Примерочная»: a try-on discarded (a note without a snapshot).
    TryOn,
    /// Вкладка «INI»: key-level edits of one INI saved (or undone).
    Ini,
    /// «Рецепты» D2: a recipe installed into a new profile (that profile's first event).
    Recipe,
    /// MO2 parity, part 1: list edits (rename, separators, empty mod, mod copies).
    Edit,
}

/// `TimelineGame.outcome`: `crash` = a new crash log appeared during the session (or the
/// process ended with a crash code), `unknown` = DXMod could not see how it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameOutcome {
    Ok,
    Crash,
    Running,
    Unknown,
}

/// `TimelineGame`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineGame {
    /// Executable title.
    pub exe: String,
    pub duration_ms: Option<u64>,
    pub outcome: GameOutcome,
    /// Path of the crash log of a `crash`.
    pub crash_log: Option<String>,
    /// «Пульс Papyrus» of this session, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pulse: Option<PulseBadge>,
    /// «Примерочная»: the try-on title of this session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub try_on: Option<String>,
}

/// `TimelineEvent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEvent {
    pub id: String,
    /// ISO time.
    pub at: String,
    pub kind: TimelineEventKind,
    pub title: String,
    pub detail: Option<String>,
    /// The state after this event; `null` for game events (the snapshot current at a launch is
    /// the `snapshotId` of the nearest older event with one: the core records a change event
    /// before every launch whose state differs from the last snapshot).
    pub snapshot_id: Option<String>,
    pub game: Option<TimelineGame>,
    pub pinned: bool,
    pub label: Option<String>,
    /// «Автоперегенерация»: a rebuild (`TimelineEvent.regen`), absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub regen: Option<crate::regen::model::TimelineRegen>,
    /// Kind `ini`: the INIs of mods / Overwrite / My Games it edited (profile INIs are in the
    /// snapshot); absent otherwise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub file_edits: Vec<TimelineFileEdit>,
}

/// `TimelineEvent.fileEdits[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TimelineFileEdit {
    pub path: String,
    /// Russian: «SSEDisplayTweaks.ini мода «SSE Display Tweaks»».
    pub label: String,
    /// The file still holds what this edit wrote («Вернуть» applies).
    pub undoable: bool,
}

/// `SnapshotDiff.modsUpdated[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModVersionChange {
    #[serde(rename = "mod")]
    pub name: String,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// `SnapshotDiff`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotDiff {
    pub from: String,
    pub to: String,
    pub mods_added: Vec<String>,
    pub mods_removed: Vec<String>,
    pub mods_enabled: Vec<String>,
    pub mods_disabled: Vec<String>,
    pub mods_updated: Vec<ModVersionChange>,
    /// Entries (mods and separators) whose relative order changed: the common entries minus
    /// the longest run that kept its order (the minimal number of single moves).
    pub mods_moved: usize,
    pub plugins_added: Vec<String>,
    pub plugins_removed: Vec<String>,
    pub plugins_enabled: Vec<String>,
    pub plugins_disabled: Vec<String>,
    /// Same count as `modsMoved`, over the load order.
    pub plugins_moved: usize,
    /// `settings.ini`, the profile INIs and `lockedorder.txt` (plugin pins) whose content
    /// changed (compared by keys and values, not bytes).
    pub ini_changed: Vec<String>,
    /// Mod folders renamed by DXMod between the two states (`renameMod`), not counted as removed
    /// and added. An extra field (the contract's `SnapshotDiff` has none yet), sent only when
    /// not empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mods_renamed: Vec<ModRename>,
    pub identical: bool,
}

/// `SnapshotDiff.modsRenamed[]`: the folder name on the `from` side and on the `to` side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModRename {
    pub from: String,
    pub to: String,
}

/// `RestorePlan.modsToBringBack[].from`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BringBackFrom {
    Replaced,
    Archive,
    Missing,
}

/// `RestorePlan.modsToBringBack[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BringBack {
    #[serde(rename = "mod")]
    pub name: String,
    pub from: BringBackFrom,
}

/// `RestorePlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePlan {
    pub snapshot_id: String,
    /// Current state → the snapshot (`from` is `"current"`).
    pub diff: SnapshotDiff,
    pub mods_to_disable: Vec<String>,
    pub mods_to_bring_back: Vec<BringBack>,
    pub warnings: Vec<String>,
    pub blocked: Option<String>,
}

/// `listTimeline` options.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineQuery {
    pub limit: u32,
    #[serde(default)]
    pub before: Option<String>,
}

// ------------------------------------------------------------ «Рецепты», stage A «Сравнение»

/// `CompareSide`: a profile as it is on disk now, or a «Машина времени» snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CompareSide {
    Profile {
        profile: String,
    },
    #[serde(rename_all = "camelCase")]
    Snapshot {
        snapshot_id: String,
    },
}

/// `CompareSnapshotOption`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareSnapshotOption {
    pub snapshot_id: String,
    pub event_id: String,
    pub profile: String,
    /// ISO.
    pub at: String,
    /// The event's title (Russian).
    pub title: String,
    pub pinned: bool,
    pub label: Option<String>,
}

/// `CompareSources.profiles[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompareProfile {
    pub name: String,
    /// The profile's mods as a comparison counts them: mod lines of `modlist.txt` (no
    /// separators or the game's own entries) plus the mod folders without a line (disabled).
    pub mods: usize,
    pub enabled: usize,
}

/// `CompareSources`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareSources {
    pub active_profile: String,
    /// DXMod's test profiles are left out (unless one is the active profile).
    pub profiles: Vec<CompareProfile>,
    /// Every offered profile (as `profiles`), newest first, at most 500.
    pub snapshots: Vec<CompareSnapshotOption>,
}

/// `CompareSideInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareSideInfo {
    pub side: CompareSide,
    /// Russian: «Профиль «V5.4 LORE» сейчас», «Снимок 24.11 14:03 — Установлен «X»».
    pub title: String,
    pub profile: String,
    /// ISO for a snapshot; `null` = now.
    pub at: Option<String>,
    /// The mods of the side by the contract's rule: its mod lines of `modlist.txt` (no
    /// separators, backups or the game's own entries) plus, when the side has a mod set (a
    /// profile now, a snapshot with one), the mod folders without a line (counted disabled).
    pub mods: usize,
    pub enabled: usize,
    /// Enabled plugins (`*` lines of `plugins.txt`).
    pub plugins: usize,
}

/// `ModMove`: places are the priorities the «Моды» screen shows (0-based, «0042» there; the top
/// row = 0 = the lowest priority).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModMove {
    #[serde(rename = "mod")]
    pub name: String,
    pub from: usize,
    pub to: usize,
    /// The separator it sits under (name without «_separator»); `null` = none.
    pub from_section: Option<String>,
    pub to_section: Option<String>,
}

/// `PluginMove`: 0-based load order places (`Skyrim.esm` = 0), as MO2's plugin priority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PluginMove {
    pub plugin: String,
    pub from: usize,
    pub to: usize,
}

/// `IniKeyChange`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniKeyChange {
    pub section: String,
    pub key: String,
    /// `null` = no such key on that side.
    pub left: Option<String>,
    pub right: Option<String>,
}

/// `BuildCompare.ini[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IniFileChanges {
    pub file: String,
    pub changes: Vec<IniKeyChange>,
}

/// `BuildCompare`: left → right.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildCompare {
    pub left: CompareSideInfo,
    pub right: CompareSideInfo,
    pub mods_added: Vec<String>,
    pub mods_removed: Vec<String>,
    pub mods_enabled: Vec<String>,
    pub mods_disabled: Vec<String>,
    pub mods_updated: Vec<ModVersionChange>,
    pub mods_moved: Vec<ModMove>,
    pub plugins_added: Vec<String>,
    pub plugins_removed: Vec<String>,
    pub plugins_enabled: Vec<String>,
    pub plugins_disabled: Vec<String>,
    pub plugins_moved: Vec<PluginMove>,
    /// Only files with changes; `settings.ini` included.
    pub ini: Vec<IniFileChanges>,
    pub identical: bool,
    /// Russian.
    pub notes: Vec<String>,
    pub ms: u64,
}

// ------------------------------------------------------- «Рецепты», stage B «Экспорт рецепта»

/// `RecipeScope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecipeScope {
    Full,
    Addon,
}

/// `RecipeModClass` (in the order the totals list them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecipeModClass {
    Nexus,
    Generated,
    Game,
    Dxmod,
    OtherSite,
    Unknown,
    Base,
}

/// `RecipeModDecision` (in the order the totals list them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecipeModDecision {
    Link,
    Bundle,
    Manual,
    Rebuild,
    Requirement,
    Dxmod,
    Base,
    LeaveOut,
}

fn yes() -> bool {
    true
}

/// `RecipeExportOptions`. Maps are keyed by mod folder (matched case-insensitively).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeExportOptions {
    pub profile: String,
    pub scope: RecipeScope,
    /// `"YYYY-MM-DD"` for `"addon"`; `null` = the detected day.
    #[serde(default)]
    pub base_day: Option<String>,
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    /// The user's decision per mod; one that is not among the row's `choices` is ignored.
    #[serde(default)]
    pub decisions: std::collections::HashMap<String, RecipeModDecision>,
    #[serde(default)]
    pub manual_links: std::collections::HashMap<String, String>,
    /// The Nexus file id the user picked (stage C): stronger than what is found.
    #[serde(default)]
    pub files: std::collections::HashMap<String, i64>,
    #[serde(default)]
    pub only_enabled: bool,
    #[serde(default = "yes")]
    pub profile_ini: bool,
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default)]
    pub name: String,
    /// `"addon"`: the base build the player installs first; `""` = not named.
    #[serde(default)]
    pub base_name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub version: String,
}

/// `RecipeModRow.nexus.fileIdFrom`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecipeFileIdFrom {
    InstalledFiles,
    DownloadMeta,
}

/// `RecipeModRow.nexus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeNexus {
    pub mod_id: i64,
    pub file_id: Option<i64>,
    pub file_id_from: Option<RecipeFileIdFrom>,
    /// The archive's name (`meta.ini` `installationFile`, the file name only).
    pub file_name: Option<String>,
    pub version: Option<String>,
}

/// `RecipeModRow.fomod`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecipeFomod {
    Recorded,
    None,
}

/// `RecipeModRow.foreignCopies.examples[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeForeignExample {
    pub file: String,
    /// «<mod>\<file>».
    pub same_as: String,
}

/// `RecipeModRow.foreignCopies`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeForeignCopies {
    pub files: u64,
    pub bytes: u64,
    pub examples: Vec<RecipeForeignExample>,
}

/// `RecipeModRow.editedFiles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeEditedFiles {
    pub files: u64,
    pub examples: Vec<String>,
}

/// `RecipeModRow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeModRow {
    #[serde(rename = "mod")]
    pub name: String,
    /// As the «Моды» screen shows it.
    pub priority: u32,
    pub section: Option<String>,
    pub enabled: bool,
    pub cls: RecipeModClass,
    pub decision: RecipeModDecision,
    pub default_decision: RecipeModDecision,
    pub choices: Vec<RecipeModDecision>,
    pub nexus: Option<RecipeNexus>,
    /// `meta.ini` `url`, or the user's manual link.
    pub url: Option<String>,
    /// ISO: when the folder appeared.
    pub installed_at: Option<String>,
    pub bytes: u64,
    pub files: u64,
    pub fomod: RecipeFomod,
    pub foreign_copies: Option<RecipeForeignCopies>,
    pub edited_files: Option<RecipeEditedFiles>,
    /// Russian.
    pub notes: Vec<String>,
}

/// `RecipeExportPlan.days[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeDay {
    pub day: String,
    pub mods: usize,
}

/// `RecipeExportPlan.game`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeGame {
    pub runtime: Option<String>,
    pub needs_anniversary: bool,
}

/// `RecipeExportPlan.totals[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeClassTotal {
    pub cls: RecipeModClass,
    pub mods: usize,
    pub bytes: u64,
}

/// `RecipeExportPlan.decided[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeDecisionTotal {
    pub decision: RecipeModDecision,
    pub mods: usize,
    pub bytes: u64,
}

/// `RecipeExportPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeExportPlan {
    pub profile: String,
    pub scope: RecipeScope,
    /// In use for `"addon"`.
    pub base_day: Option<String>,
    pub detected_base_day: Option<String>,
    /// Mod folders that appeared per day, the most first (≤ 12).
    pub days: Vec<RecipeDay>,
    pub game: RecipeGame,
    /// Every mod of the profile in priority order (separators left out).
    pub rows: Vec<RecipeModRow>,
    pub totals: Vec<RecipeClassTotal>,
    pub decided: Vec<RecipeDecisionTotal>,
    /// `"manual"` mods without a link.
    pub linkless_manual: usize,
    /// The user's own files going into the recipe.
    pub bundle_bytes: u64,
    pub overwrite_bytes: u64,
    /// Plugins in the recipe's load order.
    pub plugins: usize,
    /// Russian.
    pub warnings: Vec<String>,
    pub ms: u64,
}

/// `RecipeExportResult.counts[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeDecisionCount {
    pub decision: RecipeModDecision,
    pub mods: usize,
}

/// `RecipeExportResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeExportResult {
    pub path: String,
    pub bytes: u64,
    /// Lines (mods, no separators) in the recipe.
    pub mods: usize,
    pub counts: Vec<RecipeDecisionCount>,
    /// BBCode for the Nexus page: what the recipe needs, with links.
    pub nexus_page: String,
    /// Russian.
    pub warnings: Vec<String>,
    pub ms: u64,
}

// -------------------------------------------- «Рецепты», stage C «Проверка перед публикацией»

/// `RecipeCheckState` (in the order the counts list them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecipeCheckState {
    /// On the page: main, update, optional or miscellaneous.
    Ok,
    /// Among the page's old versions: can still be downloaded.
    Old,
    /// Archived by the author: not on the page any more.
    Archived,
    /// The known file is not among the page's files (or is marked removed).
    Removed,
    /// Several files fit: the user picks.
    Choose,
    /// No file of the page fits.
    NotFound,
    /// Nexus does not return the page.
    PageGone,
    /// Not asked yet (or the answer is older than 7 days).
    Unchecked,
}

/// `RecipeCheckRow.how`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecipeFoundHow {
    User,
    FileId,
    ArchiveName,
    NameVersion,
    Version,
}

/// `RecipeFileOption`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeFileOption {
    pub file_id: i64,
    /// The file's title on the page.
    pub name: String,
    /// The archive's name.
    pub file_name: String,
    pub version: Option<String>,
    /// `"main"`, `"update"`, `"optional"`, `"old"`, `"misc"`, `"archived"`, `"removed"`, `"other"`.
    pub category: String,
    pub bytes: Option<u64>,
    /// ISO.
    pub uploaded_at: Option<String>,
}

/// `RecipeCheckRow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeCheckRow {
    /// Mod folder.
    #[serde(rename = "mod")]
    pub name: String,
    pub mod_id: i64,
    pub section: Option<String>,
    /// The mod's name on Nexus.
    pub page_name: Option<String>,
    pub adult: bool,
    pub state: RecipeCheckState,
    pub how: Option<RecipeFoundHow>,
    /// The file meant, when one is found.
    pub file: Option<RecipeFileOption>,
    /// What the user may pick: the files that fit first, then the page's current ones, the newest
    /// first (≤ 30).
    pub options: Vec<RecipeFileOption>,
    /// The file DXMod would take instead of one that is gone or not found; only a suggestion.
    pub suggested: Option<i64>,
    /// Russian.
    pub notes: Vec<String>,
}

/// `RecipeCheck.counts[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeCheckCount {
    pub state: RecipeCheckState,
    pub mods: usize,
}

/// `RecipeCheck.stopped`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecipeCheckStop {
    Budget,
    RateLimit,
    Cancelled,
    Network,
    Auth,
}

/// `RecipeCheck`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeCheck {
    /// Every mod the export links to Nexus, in priority order.
    pub rows: Vec<RecipeCheckRow>,
    pub counts: Vec<RecipeCheckCount>,
    /// Distinct Nexus pages, and those of them with a kept answer.
    pub pages: usize,
    pub pages_checked: usize,
    /// Estimate for the rest.
    pub requests_needed: u32,
    /// By the last press.
    pub requests_used: u32,
    pub adult_mods: usize,
    /// The recipe's 18+ mark: a linked page is 18+ / every linked page was seen and none is / not
    /// known.
    pub adult: Option<bool>,
    /// Of the found files that can be downloaded, each once.
    pub download_bytes: u64,
    pub download_files: usize,
    /// At 3 MB/s, a free account's speed.
    pub free_seconds: u64,
    /// `"manual"` mods of the export.
    pub manual_mods: usize,
    /// Why the last press ended early.
    pub stopped: Option<RecipeCheckStop>,
    /// ISO, the oldest kept answer in use.
    pub checked_at: Option<String>,
    /// Russian.
    pub warnings: Vec<String>,
}

// --------------------------------------------- «Рецепты», stage D1 «План установки»

/// `RecipeInstallAction` (in the order the counts list them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecipeInstallAction {
    /// The build has it (the same Nexus file, archive or files; a base line: the folder).
    Have,
    /// Its archive is in Downloads.
    Install,
    /// A Nexus file to fetch.
    Download,
    /// A Nexus mod whose file the recipe does not name.
    Choose,
    /// The player gets the file by hand.
    Manual,
    /// The author's own files inside the recipe.
    Bundled,
    /// A generator's output, made again after the install.
    Generate,
    /// The game's own content.
    Game,
    /// Made by DXMod itself.
    Dxmod,
    /// An addon's base mod this build does not have.
    Missing,
    Separator,
}

/// `RecipeInstallRow.nexus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeInstallNexus {
    pub mod_id: i64,
    pub file_id: Option<i64>,
    pub file_name: Option<String>,
    pub version: Option<String>,
    pub page_name: Option<String>,
    /// What the author's check (stage C) said; `null` = not checked.
    pub state: Option<RecipeCheckState>,
}

/// `RecipeInstallRow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeInstallRow {
    /// The recipe's folder name (a separator's without `_separator`).
    pub name: String,
    /// The folder it has / will have in this build.
    pub folder: String,
    /// `folder` is «<name> (рецепт)»: the name was taken by another file.
    pub renamed: bool,
    /// The separator above it.
    pub section: Option<String>,
    pub enabled: bool,
    pub action: RecipeInstallAction,
    pub nexus: Option<RecipeInstallNexus>,
    /// `"manual"`: the recipe's link.
    pub url: Option<String>,
    /// `"manual"`: the author's instructions for getting the file (a collection's `direct` / `browse` /
    /// `manual` source); `null` = none.
    #[serde(default)]
    pub instructions: Option<String>,
    /// `"install"`: the archive found in Downloads (its file name).
    pub archive: Option<String>,
    /// To download (`"download"`, `"manual"`); `null` = not known.
    pub bytes: Option<u64>,
    /// The mod's folder once installed (the recipe's print / bundle); `null` = not known.
    pub installed_bytes: Option<u64>,
    /// The recipe carries the author's FOMOD choices.
    pub fomod: bool,
    /// Russian.
    pub notes: Vec<String>,
}

/// `RecipeInstallOptions`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeInstallOptions {
    /// The `.dxrecipe`.
    pub path: String,
    /// The new profile's name; `""` = the recipe's name.
    #[serde(default)]
    pub profile_name: String,
    /// E3 «Скачивание»: after what is there is installed, the recipe's missing Nexus files
    /// («download» lines with a file id) are downloaded and each takes its place in the profile.
    #[serde(default)]
    pub fetch: bool,
    /// E3: an archive DXMod downloaded for this install is deleted once its mod is installed.
    #[serde(default)]
    pub delete_archives: bool,
}

/// `RecipeInstallPlan.recipe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeInstallInfo {
    pub name: String,
    pub version: String,
    pub author: String,
    /// ISO.
    pub created: String,
    /// DXMod version that made it.
    pub dxmod: String,
    pub scope: RecipeScope,
    /// The base build an addon needs (as the author named it).
    pub base_name: Option<String>,
    /// Its lines from the base build.
    pub base_mods: usize,
    pub adult: Option<bool>,
    /// The game version it was made on.
    pub runtime: Option<String>,
    /// `README.txt` of the recipe (capped).
    pub readme: Option<String>,
}

/// `RecipeInstallPlan.game`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeInstallGame {
    /// This build's game version.
    pub runtime: Option<String>,
    /// Against the recipe's; `null` = one of them is not known.
    pub same: Option<bool>,
    /// Russian.
    pub note: Option<String>,
}

/// `RecipeInstallPlan.profile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeInstallProfile {
    pub name: String,
    /// A profile of that name exists (case-insensitive).
    pub taken: bool,
    /// Why the name cannot be used (Russian), or `null`.
    pub problem: Option<String>,
}

/// `RecipeInstallPlan.counts[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeInstallCount {
    pub action: RecipeInstallAction,
    pub mods: usize,
    /// To download (`"download"`, `"manual"`), else installed.
    pub bytes: u64,
}

/// `RecipeInstallPlan.download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeInstallDownload {
    /// `"download"` + `"choose"`, each file once: presses on a free account.
    pub files: usize,
    /// Of the files with a known size.
    pub bytes: u64,
    /// Files without a known size (`bytes` and the time are then «не меньше»).
    pub unknown: usize,
    /// At 3 MB/s, of `bytes`.
    pub free_seconds: u64,
    /// The last account check of this session; `null` = not known.
    pub premium: Option<bool>,
}

/// `RecipeInstallPlan.space`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeInstallSpace {
    /// Archives to download + mods to install (the known sizes).
    pub need_bytes: u64,
    /// Lines counted in `need_bytes` whose size is not known (it is then «не меньше»).
    pub unknown: usize,
    /// Of the drive of the mods folder; `null` = not known.
    pub free_bytes: Option<u64>,
    /// `D:`.
    pub drive: String,
    pub enough: Option<bool>,
}

/// `RecipeInstallPlan.plugins`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeInstallPlugins {
    pub total: usize,
    pub active: usize,
    pub locked: usize,
}

/// `RecipeInstallPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeInstallPlan {
    pub path: String,
    pub recipe: RecipeInstallInfo,
    pub game: RecipeInstallGame,
    pub profile: RecipeInstallProfile,
    /// The recipe's order: lowest priority first, as on «Моды».
    pub rows: Vec<RecipeInstallRow>,
    pub counts: Vec<RecipeInstallCount>,
    pub download: RecipeInstallDownload,
    pub space: RecipeInstallSpace,
    pub plugins: RecipeInstallPlugins,
    /// The profile's INI files the recipe carries.
    pub ini: Vec<String>,
    /// The recipe carries Overwrite files.
    pub overwrite: bool,
    /// «Коллекции Nexus» E2: what the install does beyond a plain recipe; `null` for other recipes.
    pub collection: Option<RecipeInstallCollection>,
    /// Russian.
    pub warnings: Vec<String>,
    pub ms: u64,
}

/// `RecipeInstallPlan.collection.iniTweaks[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeIniTweak {
    /// The tweak's file name.
    pub name: String,
    /// The profile INI it changes (`Skyrim.ini`); what its name names when that is no profile INI
    /// (`Что-то.ini`), empty when it names none.
    pub target: String,
    /// Not applied (as Vortex by default).
    pub optional: bool,
    /// Applied by the install: required, its target is a profile INI and the profile gets its
    /// own INIs.
    pub applies: bool,
}

/// `RecipeInstallPlan.collection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeInstallCollection {
    pub name: String,
    pub revision: u32,
    pub ini_tweaks: Vec<RecipeIniTweak>,
    /// The new profile gets its own INIs (the recipe's flag; a collection's: on unless it says off).
    pub local_settings: bool,
    /// …and its own saves.
    pub local_saves: bool,
    /// The collection's plugin «after» rules kept for this profile only.
    pub plugin_rules: usize,
    /// Plugins of the profile's mods the author's list does not name (counted for the mods this
    /// build has and the bundled ones; an archive still to install is not looked into).
    pub plugins_outside: usize,
    /// E4: the collection's binary patches of the mods this install makes; `None`: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patches: Option<RecipePlanPatches>,
    /// E4: mods installed «как у автора» (Replicate: no installer, the author's file list);
    /// `None`: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replicate: Option<Vec<String>>,
    /// E4: mods to download whose author asked for a newer file than the one named; `None`: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newer: Option<RecipePlanNewer>,
}

/// `RecipeInstallPlan.collection.patches`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipePlanPatches {
    /// The mods (lines) with patches.
    pub mods: Vec<String>,
    /// The patched files of all of them.
    pub files: usize,
}

/// `RecipeInstallPlan.collection.newer`: mod names by policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipePlanNewer {
    pub latest: Vec<String>,
    pub prefer: Vec<String>,
}

// ------------------------------------- «Рецепты», stage D2 «Установка из скачанного»

/// `RecipeInstallRunState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecipeInstallRunState {
    Running,
    Done,
    /// Stopped before the next mod (or cut off): what is done stays, «Продолжить» goes on.
    Stopped,
    /// Ended early by a problem (Russian in `warnings`); «Продолжить» goes on.
    Failed,
    Undone,
}

/// `RecipeInstallRun.left[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeInstallLeft {
    pub action: RecipeInstallAction,
    pub mods: usize,
}

/// `RecipeInstallRun.failed[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeInstallFailure {
    pub name: String,
    /// Russian.
    pub error: String,
}

/// `RecipeInstallRun.plugins`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeInstallRunPlugins {
    pub written: usize,
    /// The recipe's plugins nobody gives (at most 50 names).
    pub left_out: Vec<String>,
}

/// `RecipeInstallRun`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeInstallRun {
    /// The journal's id.
    pub id: String,
    pub path: String,
    pub recipe: String,
    pub profile: String,
    pub state: RecipeInstallRunState,
    /// ISO.
    pub started_at: String,
    pub ended_at: Option<String>,
    /// Folders made now (archives, bundled, Overwrite).
    pub installed: usize,
    /// «have» lines used as they are.
    pub kept: usize,
    /// Mods (not separators) the profile names.
    pub in_profile: usize,
    pub left: Vec<RecipeInstallLeft>,
    pub failed: Vec<RecipeInstallFailure>,
    pub fomod_auto: Vec<String>,
    pub plugins: RecipeInstallRunPlugins,
    pub bytes: u64,
    pub can_resume: bool,
    pub can_undo: bool,
    pub active: bool,
    /// E3 «Скачивание»: the download part (`opts.fetch`); `null` when not asked for.
    pub fetch: Option<RecipeFetch>,
    /// «Коллекции Nexus» E2; `null` for other recipes.
    pub collection: Option<RecipeInstallRunCollection>,
    /// Russian.
    pub warnings: Vec<String>,
    pub ms: u64,
}

/// `RecipeFetchState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecipeFetchState {
    Downloading,
    /// A free account: the page of `waiting` is open, DXMod waits for «Slow download».
    WaitingClick,
    Done,
    Stopped,
    Failed,
}

/// `RecipeFetch.failed[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeFetchFailure {
    pub name: String,
    /// Russian.
    pub reason: String,
}

/// `RecipeFetch.waiting`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeFetchWaiting {
    pub name: String,
    pub mod_id: i64,
    pub file_id: i64,
    /// The file's page (opened in the browser).
    pub page: String,
    /// 1-based of `total`.
    pub index: usize,
}

/// `RecipeFetch.rate`: Nexus API calls left (from the last answer).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeFetchRate {
    pub daily: Option<i64>,
    pub hourly: Option<i64>,
}

/// `RecipeFetch` (`RecipeInstallRun.fetch`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeFetch {
    pub state: RecipeFetchState,
    /// The account checked at the start.
    pub premium: bool,
    /// Nexus files to fetch (each once).
    pub total: usize,
    /// Their size when known (`null`: some sizes not known).
    pub total_bytes: Option<u64>,
    /// Of them already in Downloads: not downloaded again.
    pub from_downloads: usize,
    /// Archives ready (downloaded now or found).
    pub downloaded: usize,
    /// Of them installed into their folders (laid into the profile at the next layout).
    pub installed: usize,
    /// Downloaded now.
    pub bytes: u64,
    pub speed_bps: Option<u64>,
    /// Premium only; `null`: not known.
    pub eta_seconds: Option<u64>,
    pub failed: Vec<RecipeFetchFailure>,
    /// Free account: files the user skipped.
    pub skipped: Vec<String>,
    pub waiting: Option<RecipeFetchWaiting>,
    pub delete_archives: bool,
    pub rate: RecipeFetchRate,
}

/// `RecipeInstallRun.collection.iniTweaks.failed[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeIniTweakFailure {
    pub name: String,
    /// Russian.
    pub reason: String,
}

/// `RecipeInstallRun.collection.iniTweaks`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeIniTweaksRun {
    pub applied: Vec<String>,
    pub optional_skipped: Vec<String>,
    pub failed: Vec<RecipeIniTweakFailure>,
}

/// `RecipeInstallRun.collection`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeInstallRunCollection {
    pub ini_tweaks: RecipeIniTweaksRun,
    /// Plugins outside the author's list switched on (at most 50 names).
    pub plugins_enabled: Vec<String>,
    /// Of them, placed by «Умная сортировка» (the rest kept the place the list gave).
    pub plugins_placed: usize,
    /// The collection's plugin rules kept for this profile (`profiles\<name>\dxmod-sort-rules.json`).
    pub rules: usize,
    /// Mods whose recorded FOMOD option was found by its position, not its name.
    pub fomod_by_index: Vec<String>,
    /// E4: the binary patches; `None`: no mod of the install had any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patches: Option<RecipeRunPatches>,
    /// E4: Replicate; `None`: no mod was laid out by the author's list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replicate: Option<RecipeRunReplicate>,
    /// E4: mods installed from a newer file than the one named; `None`: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newer: Option<Vec<RecipeRunNewer>>,
}

/// `RecipeInstallRun.collection.patches`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeRunPatches {
    pub applied: usize,
    /// The file is not the one the author patched: the mod stays as installed.
    pub skipped: Vec<RecipeRunPatchFile>,
    /// The file or the patch is missing, or the patch is damaged: the file stays unchanged.
    pub failed: Vec<RecipeRunPatchFile>,
}

/// One patch of `RecipeRunPatches.skipped` / `failed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeRunPatchFile {
    /// The profile's mod name.
    #[serde(rename = "mod")]
    pub mod_name: String,
    /// The path inside the mod.
    pub file: String,
    /// Russian.
    pub reason: String,
}

/// `RecipeInstallRun.collection.replicate`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeRunReplicate {
    pub mods: Vec<String>,
    /// Files of the author's list the archive did not have (the mod is installed without them).
    pub missing: Vec<RecipeRunReplicateMissing>,
}

/// One of `RecipeRunReplicate.missing`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeRunReplicateMissing {
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub file: String,
}

/// One of `RecipeInstallRun.collection.newer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeRunNewer {
    #[serde(rename = "mod")]
    pub mod_name: String,
    /// "latest" / "prefer".
    pub policy: String,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    /// The file installed.
    pub file_id: i64,
}

/// `RecipeVerifyState` (in the order the counts list them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecipeVerifyState {
    /// Every file of the print is there with its size, and nothing more.
    Same,
    /// Files missing, of another size, or extra.
    Differs,
    /// No print to lay it against (generated, game content, DXMod's own, the base's).
    NoPrint,
    /// Not in the profile yet.
    Absent,
}

/// `RecipeVerifyRow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeVerifyRow {
    /// The recipe's folder name.
    pub name: String,
    /// The folder in this build (`None`: not in the profile).
    pub folder: Option<String>,
    pub state: RecipeVerifyState,
    pub missing: usize,
    pub sized: usize,
    pub extra: usize,
    /// At most 5, Russian («нет: …», «размер: …», «лишний: …»).
    pub examples: Vec<String>,
    /// Installed with FOMOD options.
    pub fomod: bool,
    /// Russian.
    pub notes: Vec<String>,
}

/// `RecipeVerifyGenerator`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeVerifyGenerator {
    pub tool: String,
    pub label: String,
    /// The recipe's output folders of it.
    pub mods: Vec<String>,
    /// «Автоперегенерация» knows it; `None`: by hand.
    pub regen_tool: Option<crate::regen::model::RegenTool>,
    /// Russian.
    pub note: String,
}

/// `RecipeVerify.counts[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeVerifyCount {
    pub state: RecipeVerifyState,
    pub mods: usize,
}

/// `RecipeVerify.files`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeVerifyFiles {
    /// Files of the prints (and of the bundled mods) laid against the folders.
    pub checked: usize,
    pub missing: usize,
    pub sized: usize,
    pub extra: usize,
}

/// `RecipeVerify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeVerify {
    pub path: String,
    /// The profile of the recipe's last install.
    pub profile: String,
    /// That profile is the session's active one.
    pub active: bool,
    pub rows: Vec<RecipeVerifyRow>,
    pub counts: Vec<RecipeVerifyCount>,
    pub files: RecipeVerifyFiles,
    pub generators: Vec<RecipeVerifyGenerator>,
    /// Russian.
    pub warnings: Vec<String>,
    pub ms: u64,
}

// ------------------------------------------------------------------------ «Пульс Papyrus»

/// `PulseLevel` (ordered: a higher level wins the fusion of log and save).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PulseLevel {
    Unknown,
    Calm,
    Busy,
    Overloaded,
}

/// `PulsePhase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PulsePhase {
    Idle,
    WaitingLog,
    MainMenu,
    Loading,
    Saving,
    Playing,
    Ended,
}

/// `PulseScript`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseScript {
    pub script: String,
    pub event: Option<String>,
    pub r#mod: Option<String>,
    pub plugin: Option<String>,
    pub dumps: u32,
    pub dump_share: f64,
    pub suspended: Option<u32>,
    pub errors: u32,
    pub every_sec: Option<u32>,
    pub sample: Option<String>,
    pub is_new: bool,
}

/// `PulseSignal["id"]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PulseSignalId {
    StackDumps,
    DominantEvent,
    QueueGrowth,
    SaveBad,
    SavedOverloaded,
    SaveFailed,
    RepeatOffender,
    LoadNoise,
    NewErrors,
    LoggingOff,
    LogMissing,
}

/// `PulseSignal["level"]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PulseSignalLevel {
    Info,
    Warning,
    Danger,
}

/// `PulseSignal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseSignal {
    pub id: PulseSignalId,
    pub level: PulseSignalLevel,
    pub title: String,
    pub detail: String,
    pub scripts: Vec<String>,
    pub save: Option<String>,
    pub at: String,
}

/// `PulseMinute["marks"]` items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PulseMark {
    Load,
    Save,
    Crash,
}

/// `PulseMinute`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseMinute {
    pub at: String,
    pub lines: u32,
    pub errors: u32,
    pub dumps: u32,
    pub marks: Vec<PulseMark>,
}

/// `PulseSnapshot["top"]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseSnapshotTop {
    pub script: String,
    pub event: Option<String>,
    pub count: u32,
    pub r#mod: Option<String>,
}

/// `PulseSnapshot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseSnapshot {
    pub file: String,
    pub at: String,
    pub threads: u32,
    pub suspended: u32,
    pub top: Option<PulseSnapshotTop>,
    pub health: SaveHealth,
}

/// `PulseState["rates"]`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseRates {
    pub lines_per_min: f64,
    pub errors_per_min: f64,
    pub dumps_per_min: f64,
}

/// `PulseState["levelSource"]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PulseLevelSource {
    Log,
    Save,
    Both,
}

/// `"dxmod" | "other"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PulseLaunchedBy {
    Dxmod,
    Other,
}

/// `PulseState["logging"]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PulseLogging {
    On,
    Off,
    Unknown,
}

/// `PulseState`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseState {
    pub session_id: Option<String>,
    pub phase: PulsePhase,
    pub level: PulseLevel,
    pub level_source: Option<PulseLevelSource>,
    pub started_at: Option<String>,
    pub log_opened_at: Option<String>,
    pub launched_by: Option<PulseLaunchedBy>,
    pub logging: PulseLogging,
    pub live: bool,
    pub rates: PulseRates,
    pub minutes: Vec<PulseMinute>,
    pub holders: Vec<PulseScript>,
    pub errors: Vec<PulseScript>,
    pub snapshots: Vec<PulseSnapshot>,
    pub signals: Vec<PulseSignal>,
    pub message: String,
}

/// `PulseSessionSummary["outcome"]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PulseOutcome {
    Ok,
    Crash,
    Unknown,
}

/// `PulseSessionSummary`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseSessionSummary {
    pub id: String,
    pub timeline_event_id: Option<String>,
    pub profile: Option<String>,
    pub launched_by: PulseLaunchedBy,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub outcome: PulseOutcome,
    pub crash_id: Option<String>,
    pub level: PulseLevel,
    pub loads: u32,
    pub saves: u32,
    pub lines: u64,
    /// Error / warning entries in the play phase (the list is `PulseSessionDetail.errors`).
    pub error_count: u64,
    pub dumps: u64,
    pub max_dumps_per_min: u32,
    pub max_suspended: Option<u32>,
    pub top_holder: Option<PulseScript>,
    pub new_error_kinds: u32,
    pub log_archived: bool,
    /// «Примерочная»: a try-on session (its title; kept out of the baselines, like a hunt step).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub try_on: Option<String>,
}

/// `PulseSessionDetail["loadNoise"]` items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseLoadNoise {
    pub entries: u32,
    pub seconds: u32,
}

/// `PulseSessionDetail` (= `PulseSessionSummary` + its lists).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseSessionDetail {
    #[serde(flatten)]
    pub summary: PulseSessionSummary,
    pub minutes: Vec<PulseMinute>,
    pub holders: Vec<PulseScript>,
    pub errors: Vec<PulseScript>,
    pub snapshots: Vec<PulseSnapshot>,
    pub signals: Vec<PulseSignal>,
    pub load_noise: Vec<PulseLoadNoise>,
}

/// `PulseBadge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseBadge {
    pub session_id: String,
    pub level: PulseLevel,
    pub dumps: u64,
    pub top_holder: Option<String>,
}

/// `listPulseSessions` options.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PulseSessionsQuery {
    pub limit: u32,
    #[serde(default)]
    pub before: Option<String>,
}

/// `PapyrusLoggingLink["kind"]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PapyrusLoggingKind {
    Profile,
    MyGames,
    PluginIni,
    PapyrusTweaks,
}

/// `PapyrusLoggingLink`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PapyrusLoggingLink {
    pub file: String,
    pub kind: PapyrusLoggingKind,
    pub r#mod: Option<String>,
    pub values: std::collections::BTreeMap<String, String>,
}

/// `PapyrusLogging`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PapyrusLogging {
    pub logging: Option<bool>,
    pub trace: Option<bool>,
    pub debug_info: Option<bool>,
    pub chain: Vec<PapyrusLoggingLink>,
    pub decided_by: Option<String>,
    pub log_dir: Option<String>,
    pub note: String,
}

/// `PapyrusLoggingPlan["want"]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PapyrusLoggingWant {
    pub logging: bool,
    pub trace: Option<bool>,
}

/// `PapyrusLoggingPlan["action"]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PapyrusLoggingAction {
    ProfileIni,
    MyGamesIni,
    OverrideMod,
    Nothing,
}

/// `PapyrusLoggingPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PapyrusLoggingPlan {
    pub want: PapyrusLoggingWant,
    pub action: PapyrusLoggingAction,
    pub file: Option<String>,
    pub backup: Option<String>,
    pub warnings: Vec<String>,
    pub blocked: Option<String>,
}

// ---------------------------------------------------------------- MO2 parity, part 2 (profiles,
// categories by hand, own programs; see `crate::profiles`, `crate::listedit::categories`,
// `crate::programs`)

/// `ProfileInfo`: a profile folder of the instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileInfo {
    pub name: String,
    /// DXMod's active profile.
    pub active: bool,
    /// `ModOrganizer.ini` `selected_profile` (what MO2 opens).
    pub mo2_selected: bool,
    /// DXMod's own service profile («Охотник», «Примерочная»).
    pub test: bool,
    pub local_saves: bool,
    pub local_settings: bool,
    pub automatic_archive_invalidation: bool,
    pub enabled_mods: u32,
    pub active_plugins: u32,
    /// Own saves when `localSaves`, else `null`.
    pub saves: Option<u32>,
    /// ISO, the newest list change.
    pub modified: Option<String>,
}

/// `ProfileCreate` («Новый профиль»).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileCreate {
    pub name: String,
    pub from: Option<String>,
    pub local_saves: bool,
    pub local_settings: bool,
    pub copy_saves: bool,
}

/// `ProfileOptions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileOptions {
    pub local_saves: bool,
    pub local_settings: bool,
}

/// `CategoryInfo`: a category of MO2's `categories.dat` (MO2's default list when it is missing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryInfo {
    pub id: i32,
    pub name: String,
    /// 0 = top level.
    pub parent_id: i32,
    pub nexus_ids: Vec<i32>,
}

/// `ExecutableEdit`: a program of MO2's list as the editor sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutableEdit {
    pub title: String,
    pub binary: String,
    pub arguments: String,
    /// "" = the exe's folder.
    pub working_directory: String,
    /// MO2 «Create files in mod instead of overwrite»; `null` = Overwrite.
    pub output_mod: Option<String>,
    pub hide: bool,
    pub toolbar: bool,
}

/// `CollectionInfo`: a Nexus collection's revision as the window «Коллекция Nexus» shows it
/// («Коллекции Nexus» E1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionInfo {
    pub domain: String,
    pub slug: String,
    /// The revision asked for; a link without one = the latest published.
    pub revision: u32,
    /// The latest published revision (`null`: not known).
    pub latest_revision: Option<u32>,
    pub status: CollectionStatus,
    pub name: String,
    pub author: String,
    pub summary: Option<String>,
    /// The collection's page on nexusmods.com.
    pub url: String,
    pub adult: bool,
    /// As the author wrote them.
    pub game_versions: Vec<String>,
    /// This build's game version against `gameVersions` (as `RecipeInstallPlan.game`).
    pub game: RecipeInstallGame,
    /// Required mod files.
    pub mods: usize,
    pub optional_mods: usize,
    pub total_bytes: Option<u64>,
    pub install_notes: Option<String>,
    /// The stored account as the last check found it (`null`: no key / not checked).
    pub premium: Option<bool>,
}

/// `CollectionInfo.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CollectionStatus {
    Published,
    Draft,
    Retracted,
    Unknown,
}

/// `CollectionImportOptions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionImportOptions {
    pub link: String,
    /// The revision shown: the archive of exactly this one.
    pub revision: u32,
    pub optional: CollectionOptional,
}

/// `CollectionImportOptions.optional`: the collection's optional mods left out or taken as lines
/// switched off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CollectionOptional {
    None,
    All,
}

/// `CollectionImport.converted`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionConverted {
    /// Recipe lines made (without the section line).
    pub mods: usize,
    pub nexus: usize,
    pub bundled: usize,
    pub manual: usize,
    pub fomod_choices: usize,
    pub optional_left_out: usize,
    pub plugins: usize,
    pub rules: usize,
    pub rules_skipped: usize,
    /// Rule cycles broken (mod names).
    pub cycles: Vec<Vec<String>>,
    /// The «INI Tweaks» file names carried in the recipe.
    pub ini_tweaks: Vec<String>,
    /// Russian: what E1–E2 do not do yet.
    pub later: Vec<String>,
}

/// `CollectionImport`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionImport {
    pub info: CollectionInfo,
    /// The `.dxrecipe` written.
    pub recipe: String,
    /// The collection's own archive kept beside it.
    pub archive: String,
    pub converted: CollectionConverted,
    /// Russian.
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_state_matches_contract() {
        let v = serde_json::to_value(GameState::Running {
            exe: "Skyrim".into(),
            pid: 7,
            since_ms: 5,
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({"state": "running", "exe": "Skyrim", "pid": 7, "sinceMs": 5})
        );
        assert_eq!(
            serde_json::to_value(GameState::Idle).unwrap(),
            serde_json::json!({"state": "idle"})
        );
        assert_eq!(
            serde_json::to_value(GameState::Exited {
                exe: "x".into(),
                code: 3,
                crashed: true
            })
            .unwrap(),
            serde_json::json!({"state": "exited", "exe": "x", "code": 3, "crashed": true})
        );
        assert_eq!(serde_json::to_value(SortMode::Suggest).unwrap(), "suggest");
    }

    #[test]
    fn sort_shapes_match_contract() {
        use doryx_sort::{Confidence, ItemKind, Severity, WarningKind};
        let all: SortSelection = serde_json::from_value(serde_json::json!("all")).unwrap();
        assert!(matches!(all, SortSelection::All(s) if s == "all"));
        // A full preview move round-trips; a minimal one is accepted too.
        let mv = SortMove {
            kind: ItemKind::Plugin,
            name: "A.esp".into(),
            from_index: 3,
            to_index: 5,
            after: Some("B.esm".into()),
            reason: "r".into(),
            confidence: Confidence::Medium,
            related: vec!["B.esm".into()],
            rule_id: None,
            selected: true,
        };
        let v = serde_json::to_value(&mv).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"kind": "plugin", "name": "A.esp", "fromIndex": 3, "toIndex": 5,
                "after": "B.esm", "reason": "r", "confidence": "medium", "related": ["B.esm"],
                "ruleId": null, "selected": true})
        );
        let back: SortSelection = serde_json::from_value(serde_json::json!([v])).unwrap();
        let SortSelection::Moves(m) = back else {
            panic!("moves expected")
        };
        assert_eq!(SortMove::from(m[0].clone()), mv);
        let minimal: SortSelection = serde_json::from_value(serde_json::json!([
            {"kind": "mod", "name": "X", "fromIndex": 1, "toIndex": 2, "after": null}
        ]))
        .unwrap();
        assert!(matches!(minimal, SortSelection::Moves(m) if m.len() == 1 && m[0].after.is_none()));

        assert_eq!(serde_json::to_value(SortScope::Plugins).unwrap(), "plugins");
        assert_eq!(
            serde_json::from_value::<PluginSortStyle>(serde_json::json!("loot")).unwrap(),
            PluginSortStyle::Loot
        );
        let w = SortWarning {
            kind: WarningKind::MissingMaster,
            severity: Severity::Error,
            text: "t".into(),
            names: vec![],
        };
        assert_eq!(
            serde_json::to_value(w).unwrap(),
            serde_json::json!({"kind": "missingMaster", "severity": "error", "text": "t", "names": []})
        );
        let status = SortStatus {
            mode: SortMode::Auto,
            hints: None,
            busy: false,
            last_auto: Some(SortAutoInfo {
                mods: 1,
                plugins: 2,
                text: "x".into(),
                time: "2026-11-14T10:00:00Z".into(),
            }),
            error: None,
        };
        assert_eq!(
            serde_json::to_value(status).unwrap(),
            serde_json::json!({"mode": "auto", "hints": null, "busy": false,
                "lastAuto": {"mods": 1, "plugins": 2, "text": "x", "time": "2026-11-14T10:00:00Z"},
                "error": null})
        );
        let partial = SortStatus {
            mode: SortMode::Suggest,
            hints: Some(3),
            busy: false,
            last_auto: None,
            error: Some("Плагины не проверены: e".into()),
        };
        assert_eq!(
            serde_json::to_value(partial).unwrap(),
            serde_json::json!({"mode": "suggest", "hints": 3, "busy": false, "lastAuto": null,
                "error": "Плагины не проверены: e"})
        );
        assert_eq!(
            serde_json::to_value(SortStatus::default()).unwrap(),
            serde_json::json!({"mode": "manual", "hints": null, "busy": false, "lastAuto": null,
                "error": null})
        );
        let stats = SortStats {
            mods: 1,
            plugins: 2,
            rules: 3,
            duration_ms: 4,
        };
        assert_eq!(
            serde_json::to_value(stats).unwrap(),
            serde_json::json!({"mods": 1, "plugins": 2, "rules": 3, "durationMs": 4})
        );
        let res = SortApplyResult {
            applied: 1,
            skipped: 0,
            backup: None,
        };
        assert_eq!(
            serde_json::to_value(res).unwrap(),
            serde_json::json!({"applied": 1, "skipped": 0, "backup": null})
        );
        let rule = SortRule {
            id: "u1".into(),
            kind: ItemKind::Mod,
            subject: "A".into(),
            relation: doryx_sort::Relation::Below,
            target: "B".into(),
            source: doryx_sort::RuleSource::User,
            note: None,
        };
        assert_eq!(
            serde_json::to_value(rule).unwrap(),
            serde_json::json!({"id": "u1", "kind": "mod", "subject": "A", "relation": "below",
                "target": "B", "source": "user", "note": null})
        );
        let ml = MasterlistInfo {
            present: false,
            source: "s".into(),
            updated: None,
            revision: None,
        };
        assert_eq!(
            serde_json::to_value(ml).unwrap(),
            serde_json::json!({"present": false, "source": "s", "updated": null, "revision": null})
        );
    }

    #[test]
    fn preflight_shapes_match_contract() {
        let issue = PreflightIssue {
            id: "x".into(),
            severity: "error",
            title: "t".into(),
            detail: "d".into(),
            fix_label: None,
            category: "skse",
            items: vec![PreflightItem {
                label: "a.dll".into(),
                mod_name: Some("M".into()),
                path: None,
                note: Some("n".into()),
            }],
            item_count: 3,
            ignorable: true,
            fix_risk: Some("changes-files"),
            regen_tool: None,
        };
        assert_eq!(
            serde_json::to_value(&issue).unwrap(),
            serde_json::json!({"id": "x", "severity": "error", "title": "t", "detail": "d",
                "fixLabel": null, "category": "skse",
                "items": [{"label": "a.dll", "mod": "M", "path": null, "note": "n"}],
                "itemCount": 3, "ignorable": true, "fixRisk": "changes-files"})
        );
        let report = PreflightReport {
            issues: vec![issue],
            ignored: vec![],
            checked_at: "2026-11-15T00:00:00Z".into(),
            scanning: true,
            scan_progress: Some(0.5),
            blocking: false,
            duration_ms: 7,
        };
        let v = serde_json::to_value(&report).unwrap();
        for key in [
            "issues",
            "ignored",
            "checkedAt",
            "scanning",
            "scanProgress",
            "blocking",
            "durationMs",
        ] {
            assert!(v.get(key).is_some(), "{key}");
        }
        assert_eq!(serde_json::to_value(PreflightMode::Block).unwrap(), "block");
        assert_eq!(
            serde_json::from_value::<PreflightMode>(serde_json::json!("off")).unwrap(),
            PreflightMode::Off
        );
        assert_eq!(PreflightMode::default(), PreflightMode::Warn);
        let fix = PreflightFixResult {
            message: "m".into(),
            backup: None,
            report,
        };
        assert!(serde_json::to_value(fix).unwrap().get("report").is_some());
    }

    #[test]
    fn folders_and_icons_match_contract() {
        for (kind, name) in [
            (FolderKind::Game, "game"),
            (FolderKind::MyGames, "myGames"),
            (FolderKind::SkseLogs, "skseLogs"),
            (FolderKind::CrashLogs, "crashLogs"),
            (FolderKind::Mo2, "mo2"),
            (FolderKind::Mo2Plugins, "mo2Plugins"),
            (FolderKind::Mo2Styles, "mo2Styles"),
            (FolderKind::Mo2Logs, "mo2Logs"),
            (FolderKind::Dxmod, "dxmod"),
            (FolderKind::DxmodData, "dxmodData"),
            (FolderKind::DxmodLogs, "dxmodLogs"),
            (FolderKind::DxmodBackups, "dxmodBackups"),
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), name);
            let back: FolderKind = serde_json::from_value(serde_json::json!(name)).unwrap();
            assert_eq!(back, kind);
        }
        assert!(serde_json::from_value::<FolderKind>(serde_json::json!("C:\\")).is_err());
        let link = FolderLink {
            kind: FolderKind::Ini,
            title: "Папка с INI".into(),
            path: r"D:\x".into(),
            group: "game",
            exists: true,
        };
        assert_eq!(
            serde_json::to_value(link).unwrap(),
            serde_json::json!({"kind": "ini", "title": "Папка с INI", "path": "D:\\x", "group": "game", "exists": true})
        );
        let exe = Executable {
            title: "t".into(),
            binary: "b".into(),
            arguments: String::new(),
            icon: "tool",
            is_primary: false,
            missing: true,
            icon_url: None,
        };
        let v = serde_json::to_value(exe).unwrap();
        assert_eq!(v["iconUrl"], serde_json::Value::Null);
        assert_eq!(v["isPrimary"], false);
    }
}
