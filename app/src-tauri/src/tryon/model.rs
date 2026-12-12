//! «Примерочная»: the contract types (`app\src\api\contract.ts`, `TryOn*`) and the journal
//! `<instance>\dxmod\tryon\tryon.json` (design: `docs\notes\try-on-design.md` §4.2).

use serde::{Deserialize, Serialize};

use crate::api::{CrashSuspect, PluginLimits, PreflightIssue, SaveSummary};

// ------------------------------------------------------------------------------- contract

/// `TryOnSource`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TryOnSource {
    /// `ModRow.id` of a disabled mod of the active profile.
    Mod {
        #[serde(rename = "modId")]
        mod_id: u32,
    },
    /// An archive; a FOMOD session in kind `done`, or `null` for a simple layout.
    Archive {
        archive: String,
        #[serde(rename = "fomodSession", default)]
        fomod_session: Option<String>,
    },
    /// «Безопасное обновление» part 4: the archive as a new version of the installed mod
    /// `mod_id` (see [`TryOnUpdate`]).
    Update {
        archive: String,
        #[serde(rename = "fomodSession", default)]
        fomod_session: Option<String>,
        #[serde(rename = "modId")]
        mod_id: u32,
    },
}

/// `TryOnUpdate` («Безопасное обновление» part 4): the installed mod a try-on of kind `update`
/// replaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnUpdate {
    /// `ModRow.id` of the installed mod in the active profile (as of the plan / start; the state
    /// gives the current one).
    pub mod_id: u32,
    /// Its folder.
    pub name: String,
    /// Its name as the mod list shows it (absent in journals of an older core).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Its `meta.ini` version.
    pub version_from: Option<String>,
    /// The archive's version (as `planModUpdate` finds it).
    pub version_to: Option<String>,
}

/// `TryOnRole`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TryOnRole {
    Tried,
    Requirement,
    /// An enabled mod turned OFF for the try-on.
    Instead,
}

/// `TryOnItem.plugins[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnPlugin {
    pub name: String,
    pub light: bool,
    pub load_index: Option<String>,
    pub after: Option<String>,
}

/// `TryOnItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnItem {
    pub role: TryOnRole,
    /// Mod folder name (archive: the staged name).
    pub name: String,
    pub display_name: String,
    /// `ModRow.id` in the active profile; `null` for a staged archive.
    pub mod_id: Option<u32>,
    pub staged: bool,
    /// Russian.
    pub placement: String,
    pub plugins: Vec<TryOnPlugin>,
    pub has_root: bool,
    pub size_bytes: u64,
}

/// `TryOnSuggestion.role`: a suggestion is never the tried mod itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SuggestionRole {
    /// A disabled mod enabled for the try-on.
    Requirement,
    /// An enabled mod turned OFF for the try-on.
    Instead,
}

impl From<SuggestionRole> for TryOnRole {
    fn from(r: SuggestionRole) -> TryOnRole {
        match r {
            SuggestionRole::Requirement => TryOnRole::Requirement,
            SuggestionRole::Instead => TryOnRole::Instead,
        }
    }
}

/// `TryOnSuggestion`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnSuggestion {
    pub role: SuggestionRole,
    pub mod_id: u32,
    pub name: String,
    /// Russian.
    pub reason: String,
    pub checked: bool,
}

/// `TryOnGenerator.build`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnBuild {
    pub estimate_sec: Option<u64>,
    pub blocked: Option<String>,
}

/// `TryOnGenerator.tool`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GenTool {
    Pandora,
    Bodyslide,
    Synthesis,
    Lod,
}

/// `TryOnGenerator.need`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GenNeed {
    Needed,
    Maybe,
}

/// `TryOnGenerator`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnGenerator {
    pub tool: GenTool,
    pub need: GenNeed,
    /// Russian, with counts.
    pub text: String,
    pub build: Option<TryOnBuild>,
    pub built: bool,
}

/// `TryOnPlan.installedAs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledAs {
    pub mod_id: u32,
    pub name: String,
    pub enabled: bool,
    pub version: Option<String>,
}

/// `TryOnPlan`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnPlan {
    pub source: TryOnSource,
    pub title: String,
    pub items: Vec<TryOnItem>,
    pub suggestions: Vec<TryOnSuggestion>,
    pub installed_as: Option<InstalledAs>,
    /// Part 4: kind `update`.
    pub update: Option<TryOnUpdate>,
    pub issues: Vec<PreflightIssue>,
    pub generators: Vec<TryOnGenerator>,
    pub slots: PluginLimits,
    pub saves: Vec<SaveSummary>,
    pub default_save: Option<String>,
    pub needs_bytes: u64,
    pub free_bytes: u64,
    pub blocked: Option<String>,
    pub warnings: Vec<String>,
}

/// `TryOnOptions`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnOptions {
    pub source: TryOnSource,
    /// `SaveSummary.file` to copy in; `null` = new game.
    #[serde(default)]
    pub save: Option<String>,
    #[serde(default)]
    pub requirements: Vec<u32>,
    #[serde(default)]
    pub instead: Vec<u32>,
    #[serde(default)]
    pub pandora: bool,
}

/// `TryOnRun.outcome` (the journal stores `ok` | `crash` | `unknown`; `running` is a run without
/// its end).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunOutcome {
    Ok,
    Crash,
    Running,
    Unknown,
}

/// `TryOnRun`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnRun {
    pub n: u32,
    pub at: String,
    pub duration_ms: Option<u64>,
    pub outcome: RunOutcome,
    pub event_id: Option<String>,
    pub crash_id: Option<String>,
    pub note: Option<String>,
}

/// `TryOnCrash.seenBefore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeenBefore {
    pub count: usize,
    pub last: String,
}

/// `TryOnCrash`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnCrash {
    pub crash_id: String,
    pub time: String,
    pub signature: String,
    pub probable_cause: Option<String>,
    pub suspects: Vec<CrashSuspect>,
    pub set_suspected: bool,
    pub seen_before: Option<SeenBefore>,
}

/// `TryOnFile.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileKind {
    Settings,
    Cache,
    Log,
    SaveData,
    Other,
}

/// `TryOnFile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnFile {
    /// Relative to Overwrite.
    pub path: String,
    pub bytes: u64,
    pub kind: FileKind,
    /// `false` = new in the run; `true` = an existing Overwrite file the run changed.
    pub changed: bool,
    pub suggested: bool,
}

/// `TryOnPhase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TryOnPhase {
    Idle,
    Preparing,
    Ready,
    Launching,
    Running,
    Deciding,
    Keeping,
    Discarding,
    Recovering,
}

/// `TryOnState`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnState {
    pub active: bool,
    pub id: Option<String>,
    pub phase: TryOnPhase,
    pub title: Option<String>,
    pub profile: Option<String>,
    pub real_profile: Option<String>,
    pub items: Vec<TryOnItem>,
    pub save: Option<String>,
    pub runs: Vec<TryOnRun>,
    pub played_ms: u64,
    pub new_saves: Vec<SaveSummary>,
    pub files: Vec<TryOnFile>,
    pub files_total: usize,
    pub generators: Vec<TryOnGenerator>,
    pub crash: Option<TryOnCrash>,
    pub guard_notes: Vec<String>,
    pub base_changed: bool,
    pub message: String,
    pub started_at: Option<String>,
    pub recovery: Option<String>,
    /// Part 4: the running try-on is an update of an installed mod.
    pub update: Option<TryOnUpdate>,
}

/// `TryOnKeepPlan.saves[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveTarget {
    pub file: String,
    pub target: String,
}

/// `TryOnKeepPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnKeepPlan {
    pub changes: Vec<String>,
    pub name: Option<String>,
    pub name_taken: bool,
    pub section: Option<String>,
    pub saves: Vec<SaveTarget>,
    pub files: Vec<TryOnFile>,
    pub blocked: Option<String>,
    pub warnings: Vec<String>,
}

/// `TryOnKeepOptions`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnKeepOptions {
    /// `TryOnState.newSaves[].file`.
    #[serde(default)]
    pub copy_saves: Vec<String>,
    /// `TryOnFile.path`.
    #[serde(default)]
    pub carry_files: Vec<String>,
    /// Archive: the folder name in `mods\`.
    #[serde(default)]
    pub name: Option<String>,
    /// Archive: like `InstallRequest.section` (`null` = automatic, `""` = none, else a name).
    #[serde(default)]
    pub section: Option<String>,
}

/// `TryOnResult`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnResult {
    pub ok: bool,
    pub message: String,
    pub event_id: Option<String>,
    pub archived: Option<String>,
    pub state: TryOnState,
    /// Part 4: an update kept = the installer's replace result; `None` otherwise.
    pub install: Option<crate::install::InstallResult>,
}

/// `TryOnHistoryItem.decision`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Kept,
    Discarded,
    Interrupted,
}

/// `TryOnHistoryItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOnHistoryItem {
    pub id: String,
    pub title: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub decision: Decision,
    pub runs: usize,
    pub played_ms: u64,
    pub crashes: usize,
    pub archived: Option<String>,
}

/// `CrashReport.tryOn` and the try-on tag of a timeline game (`GameRec.try_on`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TryOnTag {
    pub id: String,
    pub title: String,
}

// -------------------------------------------------------------------------------- journal

/// `tryon.json` phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JPhase {
    Preparing,
    Ready,
    Running,
    Deciding,
    Keeping,
    Discarding,
    Done,
}

/// The step inside `preparing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JStep {
    /// Nothing written but the work folder.
    Started,
    /// The archive is unpacked into `<work>\mods\<name>`.
    Staged,
    /// The try-on profile is about to be renamed into `profiles\`.
    ProfilePending,
    /// The try-on profile is in `profiles\`.
    Profile,
    /// The Overwrite copy and its seed are complete.
    Overwrite,
    /// `phase` went to `ready`.
    Committed,
}

/// One member of the try-on set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JItem {
    pub role: TryOnRole,
    pub name: String,
    pub display_name: String,
    pub staged: bool,
    /// Russian placement text.
    #[serde(default)]
    pub placement: String,
    /// Plugins of the mod, as placed in the try-on load order at the start.
    #[serde(default)]
    pub plugins: Vec<TryOnPlugin>,
    #[serde(default)]
    pub has_root: bool,
    #[serde(default)]
    pub size_bytes: u64,
}

/// The archive a staged mod came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JArchive {
    pub path: String,
    pub size: u64,
    pub mtime_ms: i64,
    #[serde(default)]
    pub nexus: Option<i64>,
    #[serde(default)]
    pub fomod: bool,
    /// The automatic section an install would use (`exists` = it is in the list today).
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub section_exists: bool,
    /// «Рецепты»: a FOMOD installer's choices, recorded under the kept name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fomod_choices: Vec<crate::recipes::fomod_choices::FomodStepChoice>,
}

/// One game of the try-on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JRun {
    pub n: u32,
    pub started_ms: i64,
    #[serde(default)]
    pub ended_ms: Option<i64>,
    /// Crash Logger's folder.
    pub crash_dir: String,
    /// Crash logs there at the launch (name, mtime Unix ms).
    #[serde(default)]
    pub before: Vec<(String, i64)>,
    /// A normal launch started then: later crash logs belong to it.
    #[serde(default)]
    pub cutoff_ms: Option<i64>,
    #[serde(default)]
    pub event_id: Option<String>,
    /// `ok` | `crash` | `unknown` (none while running).
    #[serde(default)]
    pub outcome: Option<RunOutcome>,
    /// The newest crash log of the run (file name).
    #[serde(default)]
    pub crash_log: Option<String>,
    /// The game's own run time.
    #[serde(default)]
    pub game_ms: Option<u64>,
    #[serde(default)]
    pub note: Option<String>,
}

/// The try-on Pandora output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JPandora {
    pub built: bool,
    pub at: String,
    /// New patch codes ticked for the try-on.
    #[serde(default)]
    pub codes: Vec<String>,
    /// The real output mod it stands in for during try-on launches.
    #[serde(default)]
    pub output_mod: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

/// Pandora's own `Settings.json` while it points at the try-on output (a crash during the build
/// leaves this in the journal; the recovery puts the file back).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JPandoraSettings {
    /// The settings file.
    pub file: String,
    /// The copy of the previous file (`None`: there was no file, it is removed again).
    #[serde(default)]
    pub backup: Option<String>,
    /// FNV-1a of what DXMod wrote: only that content is put back (a file changed since stays).
    pub written: u64,
}

/// A try-on Pandora build runs (saved before Pandora's `Settings.json` is changed, removed with
/// the build's result): keep, discard, another build and the recovery wait while it is live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JPandoraBuilding {
    /// The DXMod process of the build and its core in that process.
    pub pid: u32,
    pub core: u64,
    pub started_ms: i64,
}

/// A save copied into the real profile by «Оставить».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JSaveCopy {
    /// File name in the try-on profile's `saves\`.
    pub from: String,
    /// File name in the real profile's `saves\`; `None` = skipped (see `note`).
    pub target: Option<String>,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub note: Option<String>,
}

/// A new Overwrite file carried into the real Overwrite by «Оставить».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JFileCopy {
    pub rel: String,
    #[serde(default)]
    pub done: bool,
    /// The real Overwrite already had it: never replaced.
    #[serde(default)]
    pub skipped: bool,
    /// The copy failed (Russian reason); the file stays in the archive of the try-on.
    #[serde(default)]
    pub error: Option<String>,
}

/// The journal of «Оставить».
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JKeep {
    #[serde(default)]
    pub backup: Option<String>,
    /// Archive: the folder name in `mods\`.
    #[serde(default)]
    pub name: Option<String>,
    /// Archive: `TryOnKeepOptions.section`.
    #[serde(default)]
    pub section: Option<String>,
    /// Archive: the rename of the staged folder into `mods\<name>` is about to happen (written
    /// before it: a power cut right after the rename is recognised by the folders).
    #[serde(default)]
    pub moving: bool,
    /// Archive: the staged folder was renamed into `mods\` (point of no return).
    #[serde(default)]
    pub moved: bool,
    /// Installed mod: the real profile's list hashes right before the list write (written before
    /// it: lists that differ from these were written, which is the point of no return).
    #[serde(default)]
    pub lists_from: Option<Vec<(String, Option<String>)>>,
    #[serde(default)]
    pub lists: bool,
    /// Older journals: the recovery's count of finishing attempts (read only; now
    /// [`Journal::keep_attempts`]).
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub meta: bool,
    #[serde(default)]
    pub saves: Vec<JSaveCopy>,
    #[serde(default)]
    pub files: Vec<JFileCopy>,
    #[serde(default)]
    pub timeline: bool,
    #[serde(default)]
    pub event_id: Option<String>,
    #[serde(default)]
    pub placement: Option<String>,
    #[serde(default)]
    pub archived: Option<String>,
    /// The runs' new / changed Overwrite files (not carried over) and the run versions of
    /// restored files went to `archived`.
    #[serde(default)]
    pub files_archived: bool,
    /// Russian: what could not be archived (the work folder is then left in place).
    #[serde(default)]
    pub left: Option<String>,
    /// Part 4, an update: the creation time (Unix ms) of the installed mod's folder right before
    /// the installer's replace (saved before it: another folder there afterwards means the
    /// replace happened — the point of no return).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_from: Option<i64>,
    /// Part 4, an update: the installed mod's on / off state right before the replace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_enabled: Option<bool>,
}

/// The journal of «Выбросить».
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JDiscard {
    /// `dxmod\replaced\tryon\<stamp> <title>`.
    pub archived: String,
    #[serde(default)]
    pub profile_moved: bool,
    #[serde(default)]
    pub files_moved: bool,
    #[serde(default)]
    pub staging_removed: bool,
    #[serde(default)]
    pub timeline: bool,
    #[serde(default)]
    pub event_id: Option<String>,
}

/// `<instance>\dxmod\tryon\tryon.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Journal {
    pub version: u32,
    pub id: String,
    pub instance: String,
    pub real_profile: String,
    pub profile: String,
    pub title: String,
    pub phase: JPhase,
    #[serde(default)]
    pub step: Option<JStep>,
    pub source: TryOnSource,
    pub items: Vec<JItem>,
    /// The work folder `<instance>\dxmod\tryon\<id>` (or `<mods>\.dxmod-tryon\<id>`).
    pub work: String,
    /// A staged mod is injected into the try-on session right above this mod (ascending
    /// priority; `None` = at the very bottom of the list).
    #[serde(default)]
    pub staged_below: Option<String>,
    #[serde(default)]
    pub archive: Option<JArchive>,
    /// The seed save's file name (`None` = new game).
    #[serde(default)]
    pub save: Option<String>,
    /// SHA-256 of the real profile's list files at the start (`name` → hash, absent = no file).
    #[serde(default)]
    pub base_hashes: Vec<(String, Option<String>)>,
    /// The try-on profile in `profiles\` is this try-on's (recovery removes it).
    #[serde(default)]
    pub profile_made: bool,
    #[serde(default)]
    pub pandora: Option<JPandora>,
    /// Pandora's `Settings.json` points at the try-on output right now (during the build).
    #[serde(default)]
    pub pandora_settings: Option<JPandoraSettings>,
    /// The try-on Pandora build running now (or left by a crash: not live then).
    #[serde(default)]
    pub pandora_building: Option<JPandoraBuilding>,
    #[serde(default)]
    pub generators: Vec<TryOnGenerator>,
    #[serde(default)]
    pub runs: Vec<JRun>,
    #[serde(default)]
    pub guard_notes: Vec<String>,
    #[serde(default)]
    pub keep: Option<JKeep>,
    /// The keep's list placements started and never returned (each counted and saved before it;
    /// kept on the way back to «решите»): from the third one the sort engines are off, so a
    /// panic that aborts the release build cannot repeat at every «Оставить».
    #[serde(default)]
    pub keep_attempts: u32,
    #[serde(default)]
    pub discard: Option<JDiscard>,
    pub message: String,
    pub started_ms: i64,
    #[serde(default)]
    pub recovery: Option<String>,
    /// Part 4: the installed mod a try-on of kind `update` replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<TryOnUpdate>,
    /// Part 4: the creation time (Unix ms) of that mod's folder at the start (a rename keeps it:
    /// the keep finds a renamed mod by it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_folder_ms: Option<i64>,
    /// Part 4: that folder's print (creation time and top-level entries, see
    /// `decide::folder_print`): a renamed mod is found by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_folder_print: Option<u64>,
    /// Part 4: the installed mod's folder went missing during an update keep's replace (the
    /// previous version is in `dxmod\replaced`); the value is its on / off state then. A retry
    /// installs the new version into its place; `None` = not lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_lost: Option<bool>,
}

/// `history\<stamp>-<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryFile {
    pub item: TryOnHistoryItem,
    pub journal: Journal,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The enums keep the exact strings of `contract.ts`.
    #[test]
    fn enums_serialize_as_the_contract_strings() {
        let s = |v: serde_json::Value| v.as_str().map(str::to_string).unwrap_or_default();
        assert_eq!(
            [GenTool::Pandora, GenTool::Bodyslide, GenTool::Synthesis, GenTool::Lod].map(|t| s(serde_json::to_value(t).unwrap())),
            ["pandora", "bodyslide", "synthesis", "lod"]
        );
        assert_eq!([GenNeed::Needed, GenNeed::Maybe].map(|t| s(serde_json::to_value(t).unwrap())), ["needed", "maybe"]);
        assert_eq!(
            [RunOutcome::Ok, RunOutcome::Crash, RunOutcome::Running, RunOutcome::Unknown].map(|t| s(serde_json::to_value(t).unwrap())),
            ["ok", "crash", "running", "unknown"]
        );
        assert_eq!(
            [Decision::Kept, Decision::Discarded, Decision::Interrupted].map(|t| s(serde_json::to_value(t).unwrap())),
            ["kept", "discarded", "interrupted"]
        );
        assert_eq!(
            [SuggestionRole::Requirement, SuggestionRole::Instead].map(|t| s(serde_json::to_value(t).unwrap())),
            ["requirement", "instead"]
        );
        // A generator as stored in the journal by the first version reads back.
        let g: TryOnGenerator =
            serde_json::from_str(r#"{"tool":"pandora","need":"needed","text":"t","build":null,"built":false}"#).unwrap();
        assert_eq!((g.tool, g.need), (GenTool::Pandora, GenNeed::Needed));
        let r: JRun = serde_json::from_str(r#"{"n":1,"startedMs":0,"crashDir":"c","outcome":"crash"}"#).unwrap();
        assert_eq!(r.outcome, Some(RunOutcome::Crash));
        let h: TryOnHistoryItem = serde_json::from_str(
            r#"{"id":"x","title":"t","startedAt":"a","endedAt":null,"decision":"interrupted","runs":0,"playedMs":0,"crashes":0,"archived":null}"#,
        )
        .unwrap();
        assert_eq!(h.decision, Decision::Interrupted);
    }
}
