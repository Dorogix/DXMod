//! Mod installation: `listDownloads`, `pickArchive` (in `commands::install`), `analyzeArchive`,
//! `fomodStart` / `fomodNext` / `fomodBack` / `fomodCancel`, `installMod`.
//!
//! - **Downloads**: the instance's downloads folder (archives + MO2 `.meta`), newest first; a
//!   download is installed when its `.meta` says so or a mod's `meta.ini` `installationFile`
//!   names it.
//! - **Install** (`installMod`): refused while the game / a tool runs, MO2 runs on the
//!   instance, another install or a sort write is busy. Runs as the task `install` with
//!   progress, cancelable through `cancelInstall` ([`Core::cancel_install`]) until the folder
//!   is in place: a cancelled install rejects with «Установка отменена.», its staging folder
//!   is removed and the mods folder and the profile lists are untouched:
//!   1. the plan: a finished FOMOD session, or the simple plan of the archive layout;
//!   2. only the planned files are extracted to `<instance>\dxmod\staging\i-<id>\src`;
//!   3. the lists are locked (sort write guard), MO2 is checked again (the extraction can be
//!      long), the profile lists backed up (`<instance>\dxmod\backups`), the mod folder built
//!      and moved into the mods folder (`doryx_install::archive::install`: new / replace /
//!      merge, old data kept in `<instance>\dxmod\replaced`, or in the hidden
//!      `<mods>\.dxmod-replaced` when that is on another volume), `meta.ini` written as MO2
//!      does (the user's fields of a replaced mod kept);
//!   4. `modlist.txt`: a new mod goes to the end of its automatic section (`doryx-insight`, see
//!      `insight.rs`; a missing section is created above the generator outputs, and taken out
//!      again if the mod then cannot be put into the list), or, without
//!      a section, where `doryx_sort::mods::place_new` puts it (above the generator outputs at
//!      the bottom); a replaced / merged mod keeps its place. With
//!      `enable` the mod is enabled and its new plugins are enabled at the place
//!      `doryx_sort::plugins::place_new` chooses ("fix" rules); without it the mod stays
//!      disabled as MO2 leaves a new mod (and MO2 adds new plugins of an enabled mod
//!      inactive at the end, which is what reloading the list does);
//!   5. the auto-sort snapshot learns the new names (auto mode must not move them again), the
//!      downloads `.meta` gets `installed=true` (archives of the downloads folder only), the
//!      session is updated and `mods-changed` sent.
//! - **FOMOD sessions**: kept in memory by id (at most [`MAX_SESSIONS`]); a session reads a
//!   zip, non-solid 7z or RAR directly and extracts a solid 7z to
//!   `<instance>\dxmod\staging\f-<id>\src` first (the install then only moves files).
//! - **BAIN** (MO2 parity part 3 stage 2, [`bain`]): `analyzeArchive` ticks the packages of the
//!   mod's last BAIN install; `installMod` installs only the packages of `bainPackages` (≥ 1, names
//!   of the analysis; `null`: the default — the mod's last choice, else «00…»), merged in name
//!   order; the choice is recorded for the next time.

pub(crate) mod bain;

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::SystemTime;

use doryx_core::text::fold_case;
use doryx_core::vfs::{profile_origins, walk_options};
use doryx_core::{ConflictIndex, ModEntry, ModKind, PluginList};
use doryx_install::archive::{
    self as arc, Analysis, AnalyzeOptions, ArchiveSource, DownloadMeta, ExistingMod, InstallMode,
    Layout, ModMeta,
};
use doryx_install::fomod::{FileState, FomodEnv, StepView, Wizard};
use doryx_install::plan::InstallPlan;
use doryx_sort::SortMove;
use doryx_sort::mods::{self as sort_mods, ModsContext};
use doryx_sort::order;
use doryx_sort::plugins::{self as sort_plugins, PluginsContext};
use serde::{Deserialize, Serialize};

use crate::api::TaskOutcome;
use crate::error::{AppError, AppResult};
use crate::insight::{NexusMeta, SectionPlacement};
use crate::plugins::commit_plugins;
use crate::recipes::fomod_choices::{self, FomodStepChoice};
use crate::recovery::instance_data_dir;
use crate::sort::{hash_list_files, read_rules_for};
use crate::state::{Core, QuickInfo, lock};

/// Task id of an install (shown in `tasks`).
pub const TASK_INSTALL: &str = "install";
/// Task id of an archive analysis / FOMOD preparation.
pub const TASK_ANALYZE: &str = "install-analyze";
/// Staging folder inside `<instance>\dxmod`.
pub const STAGING_DIR: &str = "staging";
/// Old folders / overwritten files inside `<instance>\dxmod`.
pub const REPLACED_DIR: &str = "replaced";

// ------------------------------------------------------------------------- contract types

pub use crate::api::{Requirement, SectionTarget};

/// `DownloadRow`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRow {
    pub file: String,
    pub path: String,
    pub size_bytes: u64,
    pub modified: String,
    pub name: Option<String>,
    pub mod_name: Option<String>,
    pub version: Option<String>,
    pub nexus_mod_id: Option<i64>,
    pub nexus_file_id: Option<i64>,
    pub installed: bool,
    pub installed_as: Option<String>,
}

/// `InstallAnalysis`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallAnalysis {
    #[serde(flatten)]
    pub analysis: Analysis,
    pub requirements: Vec<Requirement>,
    pub section: Option<SectionTarget>,
}

/// `InstallRequest.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallModeArg {
    New,
    Replace,
    Merge,
}

impl From<InstallModeArg> for InstallMode {
    fn from(m: InstallModeArg) -> Self {
        match m {
            InstallModeArg::New => InstallMode::New,
            InstallModeArg::Replace => InstallMode::Replace,
            InstallModeArg::Merge => InstallMode::Merge,
        }
    }
}

/// `InstallRequest`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRequest {
    pub archive: String,
    pub name: String,
    pub mode: InstallModeArg,
    #[serde(default)]
    pub fomod_session: Option<String>,
    pub enable: bool,
    /// `null` = automatic sections, `""` = none, else an existing section's display name.
    #[serde(default)]
    pub section: Option<String>,
    /// «Помощник установки»: written to `meta.ini` instead of the install date (`null` = as
    /// before: the `.meta` version or MO2's date).
    #[serde(default)]
    pub version: Option<String>,
    /// Write the mod card (default true).
    #[serde(default)]
    pub card: Option<bool>,
    /// MO2 parity part 3 stage 2: the chosen BAIN packages (layout `bain`: ≥ 1, names of the
    /// analysis; `None`: the default — the mod's last choice, else «00…», refused when there is
    /// none); recorded for the next install of this mod. Ignored for other archives.
    #[serde(default)]
    pub bain_packages: Option<Vec<String>>,
}

/// `InstallResult`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub mod_name: String,
    pub files: usize,
    pub plugins: Vec<String>,
    pub placement: Option<String>,
    pub backup: Option<String>,
    pub section: Option<String>,
    pub section_created: bool,
    pub requirements: Vec<Requirement>,
    /// «Помощник установки»: the mod card written after this install.
    pub card: Option<crate::helper::ModCard>,
    /// «Умные патчи» B: the Nexus page id of the installed mod (of the meta.ini just written,
    /// [`crate::nexus::sse_meta_page_id`]); `None` = none.
    pub nexus_mod_id: Option<i64>,
    /// «Безопасное обновление» part 3: a replaced mod's plugins the new version ships under
    /// another extension, put at the old ones' places ([`rename_in_place`]).
    pub plugin_renames: Vec<PluginRename>,
    /// part 3: the open update batch after a replace (`None` when nothing was replaced).
    pub update_batch: Option<crate::update_batch::UpdateBatch>,
}

// --------------------------------------------------------------------------------- runtime

/// Where a FOMOD session reads its files.
pub(crate) enum SessionSource {
    /// Zip, non-solid 7z or RAR read directly (shared: «Помощник установки» reads it outside
    /// the sessions lock).
    Archive(Arc<ArchiveSource>),
    /// Solid 7z extracted to `<work>\src` (the work folder is the session's).
    Extracted { work: PathBuf, src: Arc<doryx_install::source::DirSource> },
}

/// One FOMOD wizard in progress.
pub(crate) struct FomodSession {
    pub archive: PathBuf,
    /// Session of the core it was started for (a profile switch makes it stale).
    pub core_session: u64,
    pub source: SessionSource,
    pub wizard: Wizard,
    pub env: BuildEnv,
    /// Start order (the oldest sessions are dropped beyond [`MAX_SESSIONS`]).
    pub started: u64,
    /// «Безопасное обновление» part 3: the mod folder this archive replaces (`fomodStart`
    /// `previousOf`), and that mod's recorded FOMOD choices (`dxmod\fomod-choices.json`; empty
    /// when none) that every step's `previous` is matched against.
    #[allow(dead_code)] // remembered with the session (the tests read it)
    pub previous_of: Option<String>,
    pub previous: Vec<FomodStepChoice>,
}

/// FOMOD sessions kept at once (each may hold an extracted archive).
pub const MAX_SESSIONS: usize = 4;

/// Install state of the core.
#[derive(Default)]
pub struct InstallRuntime {
    /// Held while an install runs.
    pub(crate) busy: Mutex<()>,
    /// Set by [`Core::cancel_install`].
    cancel: AtomicBool,
    pub(crate) sessions: Mutex<HashMap<String, FomodSession>>,
    counter: AtomicU64,
    /// Where a replace put the old folder of a mod (folded name -> folder), for callers that
    /// keep some of its files (built-in tools updated as mods).
    pub(crate) last_replaced: Mutex<HashMap<String, PathBuf>>,
    #[cfg(test)]
    pub(crate) hooks: Mutex<InstallHooks>,
}

/// Test hooks of `installMod` (fault injection at exact points of the flow).
#[cfg(test)]
#[derive(Default)]
pub(crate) struct InstallHooks {
    /// Called with the extraction progress `(done, total)` of the planned files.
    pub extract: Option<Arc<dyn Fn(u64, u64) + Send + Sync>>,
    /// Called once the planned files are extracted, before the lists are locked.
    pub extracted: Option<Arc<dyn Fn() + Send + Sync>>,
    /// `place_installed` fails at once (after the files and the section are in place).
    pub fail_place: bool,
}

impl InstallRuntime {
    fn next_id(&self, prefix: &str) -> String {
        let n = self.counter.fetch_add(1, Ordering::Relaxed);
        let t = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        format!("{prefix}-{t:x}-{}-{n}", std::process::id())
    }
}

// --------------------------------------------------------------------------------- helpers

fn is_archive_name(name: &str) -> bool {
    let l = name.to_lowercase();
    l.ends_with(".7z") || l.ends_with(".zip") || l.ends_with(".rar")
}

/// File name part of an `installationFile` value (`E:/Downloads/x.7z` or `x.7z`).
fn file_part(p: &str) -> &str {
    p.rsplit(['/', '\\']).next().unwrap_or(p)
}

pub(crate) fn same_dir(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| {
        std::path::absolute(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_lowercase()
    };
    n(a) == n(b)
}

/// The XXH64 (seed 0) of a file as a collection writes it: its 8 bytes big-endian in base64.
pub(crate) fn xxh64_file(path: &Path) -> std::io::Result<String> {
    use base64::Engine;
    use std::hash::Hasher;
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = twox_hash::XxHash64::with_seed(0);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.write(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(h.finish().to_be_bytes()))
}

/// MO2's version of a download without `.meta`: `d<yyyy.M.d>` of its modification date.
fn date_version(archive: &Path) -> String {
    use chrono::Datelike;
    let t = std::fs::metadata(archive)
        .and_then(|m| m.modified())
        .unwrap_or_else(|_| SystemTime::now());
    let d = chrono::DateTime::<chrono::Local>::from(t);
    format!("d{}.{}.{}", d.year(), d.month(), d.day())
}

fn stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()
}

fn iso(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// Removes leftovers of earlier installs (`i-*`) and FOMOD sessions that are not alive, and the
/// «Что изменится» run folders (`u-*`) a power cut left: an hour old or older and not used by a
/// plan of this process ([`crate::update_plan::stale_run`]). Each folder is removed by its exact
/// path from the listing.
pub(crate) fn clean_staging(root: &Path, keep: &HashSet<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let leftover = (name.starts_with("i-") || name.starts_with("f-")) && !keep.contains(&p);
        if leftover || crate::update_plan::stale_run(&p, &name) {
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

/// Nexus facts of a download for categories (`category` 0 = none).
pub(crate) fn nexus_of(d: Option<&DownloadMeta>) -> Option<NexusMeta> {
    d.map(|d| NexusMeta {
        category: d.category.filter(|&c| c > 0),
        mod_id: d.mod_id,
    })
}

/// The Nexus mod id, file id and version of a download: its `.meta`, else its file name (both
/// Nexus naming styles, `Name-<id>-<ver>-<time>` and `Name <id> <ver> <time>Z <hash>`).
pub(crate) fn archive_nexus(file: &str, meta: &DownloadMeta) -> (Option<i64>, Option<i64>, Option<String>) {
    let (_, id, version) = arc::layout::parse_archive_name(file);
    (
        meta.mod_id.filter(|&i| i > 0).or(id.filter(|&i| i > 0)),
        meta.file_id.filter(|&i| i > 0),
        meta.version.clone().filter(|v| !v.trim().is_empty()).or(version),
    )
}

/// One installed mod as the Nexus match sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NexusMod {
    pub name: String,
    pub enabled: bool,
    pub version: Option<String>,
    /// The mod's Nexus page ([`crate::nexus::meta_page_id`]: `meta.ini` `modid`, unless the
    /// archive name and the page URL agree on another id).
    pub mod_id: Option<i64>,
    /// `[installedFiles]` (mod id, file id) pairs.
    pub files: Vec<(i64, i64)>,
}

/// The regular mods of a profile for [`NexusMods::find`].
#[derive(Debug, Clone, Default)]
pub(crate) struct NexusMods(pub Vec<NexusMod>);

impl NexusMods {
    pub fn of(mods: &[ModEntry]) -> NexusMods {
        NexusMods(
            mods.iter()
                .filter(|m| m.kind == ModKind::Regular && !m.is_separator)
                .filter_map(|m| {
                    let meta = m.meta.as_ref()?;
                    let files: Vec<(i64, i64)> = meta
                        .installed_files
                        .iter()
                        .filter(|f| f.mod_id > 0 && f.file_id > 0)
                        .map(|f| (f.mod_id, f.file_id))
                        .collect();
                    let mod_id = crate::nexus::meta_page_id(meta);
                    (mod_id.is_some() || !files.is_empty()).then(|| NexusMod {
                        name: m.name.clone(),
                        enabled: m.enabled,
                        version: meta.version.clone().filter(|v| !v.trim().is_empty()),
                        mod_id,
                        files,
                    })
                })
                .collect(),
        )
    }

    /// The installed mod a download of Nexus mod `id` (file `file_id`, version `version`) already
    /// is, see [`installed_by_nexus`].
    pub fn find(&self, id: Option<i64>, file_id: Option<i64>, version: Option<&str>) -> Option<&NexusMod> {
        installed_by_nexus(&self.0, id, file_id, version)
    }
}

/// Whether a download is in fact already installed (`DownloadRow.installed`, «Примерочная»'s
/// `installedAs`): a mod of the same Nexus mod (its page, [`NexusMod::mod_id`], or an
/// `[installedFiles]` entry of it) that has
/// 1. the same Nexus file (`[installedFiles]` file id), or else
/// 2. a version that is not older than the download's (the same version, or the download is an
///    older one: «RaceMenu Portraits 1.3.1» while 1.3.2 is installed); a NEWER download is an
///    update, never «installed»;
/// 3. without a version on one side: the same mod id, unless both sides name their Nexus files
///    and they differ (another file of the same page).
///
/// Enabled mods win over disabled ones; `None` without a mod id.
pub(crate) fn installed_by_nexus<'a>(
    mods: &'a [NexusMod],
    id: Option<i64>,
    file_id: Option<i64>,
    version: Option<&str>,
) -> Option<&'a NexusMod> {
    let id = id.filter(|&i| i > 0)?;
    let file_id = file_id.filter(|&f| f > 0);
    let usable = |v: &str| {
        let v = v.trim();
        !v.is_empty() && !doryx_nexus::text::is_date_version(v)
    };
    let version = version.filter(|v| usable(v));
    let candidates: Vec<&NexusMod> = mods
        .iter()
        .filter(|m| m.mod_id == Some(id) || m.files.iter().any(|f| f.0 == id))
        .collect();
    let pick = |ok: &dyn Fn(&NexusMod) -> bool| -> Option<&'a NexusMod> {
        let mut found: Vec<&&NexusMod> = candidates.iter().filter(|m| ok(m)).collect();
        found.sort_by_key(|m| !m.enabled);
        found.first().map(|m| **m)
    };
    if let Some(f) = file_id
        && let Some(m) = pick(&|m: &NexusMod| m.files.contains(&(id, f)))
    {
        return Some(m);
    }
    pick(&|m: &NexusMod| {
        let own_files: Vec<i64> = m.files.iter().filter(|x| x.0 == id).map(|x| x.1).collect();
        match (version, m.version.as_deref().filter(|v| usable(v))) {
            (Some(a), Some(b)) => !doryx_nexus::text::is_newer(a, b),
            _ => file_id.is_none() || own_files.is_empty(),
        }
    })
}

/// Contents of an archive are read for the analysis when that is cheap: random access (zip,
/// non-solid 7z) or a small archive.
pub(crate) fn cheap_contents(src: &ArchiveSource) -> bool {
    use doryx_install::source::ModSource;
    src.random_access() || src.files().iter().map(|e| e.size).sum::<u64>() <= 64 << 20
}

/// The moves of `moves` applied to `items` (named by `name`), or `None` when stale.
pub(crate) fn apply_to<T: Clone>(items: &[T], name: impl Fn(&T) -> &str, moves: &[SortMove]) -> Option<Vec<T>> {
    let names: Vec<String> = items.iter().map(|t| name(t).to_string()).collect();
    let applied = order::apply_moves(&names, moves).ok()?;
    crate::sort::reorder_by_names(items, name, &applied.order)
}

/// What a finished FOMOD session installs: (archive, planned destinations with sizes, the
/// installer's module name).
pub(crate) type FomodSessionPlan = (PathBuf, Vec<(String, u64)>, String);

/// Lists computed outside the session lock, written under it.
struct PlacedLists {
    mods: Vec<ModEntry>,
    plugins: PluginList,
    /// Plugins of the list that are new (folded names) and were placed / enabled.
    new_plugins: Vec<String>,
    write_plugins: bool,
    placement: Option<String>,
    /// Plugins of a replaced mod renamed in place.
    renames: Vec<PluginRename>,
}

impl Core {
    // ------------------------------------------------------------------------ downloads

    /// `listDownloads`: archives of the instance's downloads folder, newest first. An archive is
    /// installed when its `.meta` says so, a mod's `meta.ini` `installationFile` names it, or a
    /// mod is the same Nexus mod and file (or the same mod in the same or a newer version, see
    /// [`installed_by_nexus`]).
    pub fn list_downloads(&self) -> AppResult<Vec<DownloadRow>> {
        self.wait_ready();
        let (dir, by_file, nexus_mods) = self.with_session(|s| {
            let mut by_file: HashMap<String, String> = HashMap::new();
            for m in &s.profile.mods {
                if let Some(f) = m.meta.as_ref().and_then(|x| x.installation_file.as_deref()) {
                    by_file.entry(file_part(f).to_lowercase()).or_insert_with(|| m.name.clone());
                }
            }
            Ok((s.instance.paths.downloads.clone(), by_file, NexusMods::of(&s.profile.mods)))
        })?;
        let Ok(rd) = std::fs::read_dir(&dir) else {
            return Ok(Vec::new());
        };
        let mut rows: Vec<(SystemTime, DownloadRow)> = Vec::new();
        for e in rd.flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            let Ok(md) = e.metadata() else { continue };
            if !md.is_file() || !is_archive_name(&file) {
                continue;
            }
            let path = e.path();
            let meta = DownloadMeta::read_for(&path);
            if meta.as_ref().is_some_and(|m| m.removed) {
                continue; // hidden in MO2's downloads list
            }
            let m = meta.unwrap_or_default();
            let installed_as = by_file.get(&file.to_lowercase()).cloned().or_else(|| {
                let (id, file_id, version) = archive_nexus(&file, &m);
                nexus_mods.find(id, file_id, version.as_deref()).map(|x| x.name.clone())
            });
            let modified = md.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            rows.push((
                modified,
                DownloadRow {
                    path: path.display().to_string(),
                    size_bytes: md.len(),
                    modified: iso(modified),
                    name: m.name.clone(),
                    mod_name: m.mod_name.clone(),
                    version: m.version.clone(),
                    nexus_mod_id: m.mod_id,
                    nexus_file_id: m.file_id,
                    installed: m.installed || installed_as.is_some(),
                    installed_as,
                    file,
                },
            ));
        }
        rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.file.cmp(&b.1.file)));
        Ok(rows.into_iter().map(|(_, r)| r).collect())
    }

    /// Downloads folder of the open instance (the file dialog starts there).
    pub fn downloads_dir(&self) -> Option<PathBuf> {
        self.with_session(|s| Ok(s.instance.paths.downloads.clone())).ok()
    }

    /// Mods of the session for archive / name / Nexus id matches (the archive match agrees with
    /// `DownloadRow.installedAs`).
    pub(crate) fn existing_mods(&self) -> AppResult<Vec<ExistingMod>> {
        self.with_session(|s| {
            Ok(s.profile
                .mods
                .iter()
                .filter(|m| m.kind == ModKind::Regular && !m.is_separator)
                .map(|m| ExistingMod {
                    name: m.name.clone(),
                    mod_id: m.meta.as_ref().and_then(crate::nexus::meta_page_id),
                    game_name: m.meta.as_ref().and_then(|x| x.game_name.clone()),
                    installation_file: m.meta.as_ref().and_then(|x| x.installation_file.clone()),
                    enabled: m.enabled,
                    ..Default::default()
                })
                .collect())
        })
    }

    // ------------------------------------------------------------------------- analysis

    /// `analyzeArchive`. «Помощник установки»: the installed mod is also found by the same
    /// plugin, SKSE DLL or scripts (`existingReason`).
    pub fn analyze_archive(&self, path: &str) -> AppResult<InstallAnalysis> {
        self.wait_ready();
        let archive = PathBuf::from(path.trim());
        if !archive.is_file() {
            return Err(AppError::new(format!("Архив не найден: {}", archive.display())));
        }
        let mods = match self.helper_facts() {
            Ok(f) => f.mods.clone(),
            Err(_) => self.existing_mods()?,
        };
        let _task = self.events.task(TASK_ANALYZE, "Анализ архива");
        let src = ArchiveSource::open(&archive).map_err(AppError::new)?;
        let download = DownloadMeta::read_for(&archive);
        let mut analysis = analyze_source(&src, &archive, download.as_ref(), &mods);
        // A BAIN archive of an installed mod: the packages of its last BAIN install.
        if analysis.bain.is_some()
            && let Some(m) = analysis.existing_mod.clone()
        {
            self.bain_last_choice(&src, &mut analysis, &m);
        }
        // What the mod needs and its automatic section (a FOMOD installer: in its summary).
        let (requirements, section) = if analysis.layout == Layout::Fomod {
            (Vec::new(), None)
        } else {
            let plan = arc::simple_plan(&src, &analysis);
            self.analyze_plan(
                &src,
                &plan,
                &analysis.suggested_name,
                nexus_of(download.as_ref()),
                cheap_contents(&src),
            )
        };
        Ok(InstallAnalysis {
            analysis,
            requirements,
            section,
        })
    }

    // -------------------------------------------------------------------------- install

    /// `cancelInstall`: stops the running install at the next file (until its folder is in
    /// place), or the extraction of a solid 7z by `fomodStart`. The call returns at once; the
    /// pending `installMod` / `fomodStart` rejects with «Установка отменена.» (`CANCELLED`).
    pub fn cancel_install(&self) {
        self.install.cancel.store(true, Ordering::Relaxed);
        // A built-in tool's install (its download or the wait for an nxm link) stops too.
        self.tools.cancel.store(true, Ordering::SeqCst);
    }

    /// Builds the mod folder of a simple-layout archive (no FOMOD) as `<dest_mods>\<name>`,
    /// with its `meta.ini` as an install writes it, and returns the folder. «Машина времени»
    /// reinstalls a mod this way into its staging folder and then renames it into the mods
    /// folder under the restore journal, so a power cut never leaves a half-extracted mod there.
    /// The lists are not touched.
    pub(crate) fn stage_archive_mod(
        &self,
        archive: &Path,
        name: &str,
        dest_mods: &Path,
    ) -> AppResult<PathBuf> {
        self.stage_archive_mod_with(archive, name, dest_mods, &|_| {}).map(|(dir, _)| dir)
    }

    /// [`Core::stage_archive_mod`] with `fill` changing the `meta.ini` values before they are
    /// written («Рецепты» D2: the recipe's Nexus page, file and version for an archive without
    /// a `.meta`).
    pub(crate) fn stage_archive_mod_with(
        &self,
        archive: &Path,
        name: &str,
        dest_mods: &Path,
        fill: &dyn Fn(&mut ModMeta),
    ) -> AppResult<(PathBuf, Option<Vec<String>>)> {
        let instance = self.with_session(|s| Ok(s.instance.clone()))?;
        let src = ArchiveSource::open(archive).map_err(AppError::new)?;
        let mods = self.existing_mods()?;
        let download = DownloadMeta::read_for(archive);
        let mut analysis = analyze_source(&src, archive, download.as_ref(), &mods);
        if analysis.layout == Layout::Fomod {
            return Err(AppError::new(
                "Это установщик FOMOD: нужен ручной выбор вариантов.",
            ));
        }
        // A BAIN archive: the packages of the last BAIN install of `name`, else those starting
        // with «00» (nothing to choose here).
        let (plan, bain_chosen) = if analysis.layout == Layout::Bain {
            let chosen = self.bain_defaults(&src, &mut analysis, name)?;
            (arc::bain_plan(&src, &chosen), Some(chosen))
        } else {
            (arc::simple_plan(&src, &analysis), None)
        };
        if plan.files.is_empty() {
            return Err(AppError::new("В архиве нет файлов для установки."));
        }
        std::fs::create_dir_all(dest_mods)
            .map_err(|e| AppError::new(format!("{}: {e}", dest_mods.display())))?;
        let name = arc::check_target(dest_mods, name, InstallMode::New).map_err(AppError::new)?;
        let work = dest_mods
            .parent()
            .unwrap_or(dest_mods)
            .join(self.install.next_id("w"));
        let only: HashSet<String> = plan
            .files
            .iter()
            .map(|f| doryx_install::source::norm(&f.source))
            .collect();
        let cancel = AtomicBool::new(false);
        if let Err(e) = src.extract(&work.join("src"), Some(&only), &|_, _| {}, &cancel) {
            let _ = std::fs::remove_dir_all(&work);
            return Err(AppError::new(e));
        }
        let in_downloads = archive
            .parent()
            .is_some_and(|p| same_dir(p, &instance.paths.downloads));
        let guessed_id = arc::layout::parse_archive_name(
            &archive
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        )
        .1;
        let mut meta = ModMeta::for_archive(
            archive,
            download.as_ref(),
            in_downloads,
            guessed_id,
            &date_version(archive),
        );
        fill(&mut meta);
        let outcome = arc::install(arc::InstallRequest {
            plan: &plan,
            staging_src: &work.join("src"),
            work: &work,
            replaced_dir: &work.join("replaced"),
            mods_dir: dest_mods,
            name: &name,
            mode: InstallMode::New,
            meta: &meta,
            stamp: &stamp(),
            cancel: &cancel,
            progress: &|_, _| {},
        })
        .map_err(AppError::new);
        let _ = std::fs::remove_dir_all(&work);
        Ok((outcome?.mod_dir, bain_chosen))
    }

    /// «Коллекции Nexus» E4 «как у автора» (Replicate, `docs\notes\collections-import-design.md`
    /// §8d п. 2): the mod folder of `archive` laid out by the author's file list `list` as
    /// `<dest_mods>\<name>` with its `meta.ini` — no FOMOD, no layout detection. The whole archive
    /// is unpacked and every file hashed; a file whose hash an item names goes to the item's `path`
    /// (the same file to several paths is copied; two files of one hash: the later one, as Vortex).
    /// Files no item names are left out. The hash is md5 (hex, any case), or xxh64 (seed 0, 8 bytes
    /// big-endian, base64) when no item has an md5 and each has an xxh64. Returns the folder, the
    /// items the archive did not have and the items whose path leads out of the mod folder (`..`,
    /// absolute, a drive: never written, never «missing»).
    pub(crate) fn stage_list_mod_with(
        &self,
        archive: &Path,
        name: &str,
        dest_mods: &Path,
        list: &[crate::recipes::read::HashIn],
        fill: &dyn Fn(&mut ModMeta),
    ) -> AppResult<ListStaged> {
        use rayon::prelude::*;
        let instance = self.with_session(|s| Ok(s.instance.clone()))?;
        let src = ArchiveSource::open(archive).map_err(AppError::new)?;
        let download = DownloadMeta::read_for(archive);
        std::fs::create_dir_all(dest_mods)
            .map_err(|e| AppError::new(format!("{}: {e}", dest_mods.display())))?;
        let name = arc::check_target(dest_mods, name, InstallMode::New).map_err(AppError::new)?;
        let work = dest_mods.parent().unwrap_or(dest_mods).join(self.install.next_id("w"));
        let cleanup = WorkCleanup(work.clone());
        let cancel = AtomicBool::new(false);
        let unpacked = work.join("src");
        src.extract(&unpacked, None, &|_, _| {}, &cancel).map_err(AppError::new)?;
        let xxh = list.iter().all(|i| i.md5.is_none() && i.xxh64.is_some());
        let hashes: Vec<Result<(String, String), String>> = doryx_install::source::ModSource::files(&src)
            .par_iter()
            .map(|f| {
                let p = unpacked.join(f.path.replace('/', "\\"));
                let h = if xxh { xxh64_file(&p) } else { doryx_nexus::md5::file_md5(&p, &|| false).map(Option::unwrap_or_default) };
                h.map(|h| (h, f.path.clone())).map_err(|e| format!("Файл «{}» из архива не прочитан: {e}", f.path))
            })
            .collect();
        let mut by_hash: HashMap<String, String> = HashMap::new();
        for h in hashes {
            let (hash, path) = h.map_err(AppError::new)?;
            by_hash.insert(if xxh { hash } else { hash.to_ascii_lowercase() }, path);
        }
        let mut plan = InstallPlan::default();
        let mut missing = Vec::new();
        let mut outside = Vec::new();
        for item in list {
            let key = if xxh { item.xxh64.clone() } else { item.md5.as_deref().map(|m| m.trim().to_ascii_lowercase()) };
            let source = key.and_then(|k| by_hash.get(k.trim()));
            let dest = match arc::paths::sanitize(&item.path) {
                Ok(d) => d,
                Err(_) => {
                    outside.push(item.path.clone());
                    continue;
                }
            };
            match (source, dest) {
                (Some(source), Some(dest)) => plan.files.push(doryx_install::plan::PlannedFile {
                    source: source.clone(),
                    dest: dest.path,
                    priority: 0,
                }),
                _ => missing.push(item.path.clone()),
            }
        }
        if plan.files.is_empty() {
            return Err(AppError::new("В архиве нет ни одного файла из списка автора коллекции."));
        }
        let in_downloads = archive
            .parent()
            .is_some_and(|p| same_dir(p, &instance.paths.downloads));
        let guessed_id = arc::layout::parse_archive_name(
            &archive
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        )
        .1;
        let mut meta = ModMeta::for_archive(archive, download.as_ref(), in_downloads, guessed_id, &date_version(archive));
        fill(&mut meta);
        let outcome = arc::install(arc::InstallRequest {
            plan: &plan,
            staging_src: &unpacked,
            work: &work,
            replaced_dir: &work.join("replaced"),
            mods_dir: dest_mods,
            name: &name,
            mode: InstallMode::New,
            meta: &meta,
            stamp: &stamp(),
            cancel: &cancel,
            progress: &|_, _| {},
        })
        .map_err(AppError::new)?;
        drop(cleanup);
        Ok(ListStaged {
            dir: outcome.mod_dir,
            missing,
            outside,
        })
    }

    /// [`Core::stage_archive_mod`] for a finished FOMOD session `sid` («Примерочная»): the
    /// session's plan is extracted (a solid 7z's session folder is reused, never extracted twice)
    /// and the mod folder is built as `<dest_mods>\<name>` with its `meta.ini`. The session is
    /// used up. Returns the folder, the archive and the wizard's choices (recorded when the mod is
    /// kept).
    pub(crate) fn stage_fomod_mod(
        &self,
        sid: &str,
        name: &str,
        dest_mods: &Path,
    ) -> AppResult<(PathBuf, PathBuf, Vec<FomodStepChoice>)> {
        self.stage_fomod_mod_with(sid, name, dest_mods, "Примерочная: распаковка", &|_| {})
    }

    /// [`Core::stage_fomod_mod`] with the task's `title` and `fill` changing the `meta.ini`
    /// values before they are written (see [`Core::stage_archive_mod_with`]).
    pub(crate) fn stage_fomod_mod_with(
        &self,
        sid: &str,
        name: &str,
        dest_mods: &Path,
        title: &str,
        fill: &dyn Fn(&mut ModMeta),
    ) -> AppResult<(PathBuf, PathBuf, Vec<FomodStepChoice>)> {
        let (instance, session_id) = self.with_session(|s| Ok((s.instance.clone(), s.id)))?;
        std::fs::create_dir_all(dest_mods)
            .map_err(|e| AppError::new(format!("{}: {e}", dest_mods.display())))?;
        let name = arc::check_target(dest_mods, name, InstallMode::New).map_err(AppError::new)?;
        let staging_root = dest_mods.parent().unwrap_or(dest_mods).to_path_buf();
        let task = self.events.task(TASK_INSTALL, title);
        self.install.cancel.store(false, Ordering::Relaxed);
        let (archive, plan, work, choices) = self.fomod_take_plan(sid, session_id, &staging_root, &task)?;
        let cleanup = WorkCleanup(work.clone());
        let download = DownloadMeta::read_for(&archive);
        let in_downloads = archive
            .parent()
            .is_some_and(|p| same_dir(p, &instance.paths.downloads));
        let guessed_id = arc::layout::parse_archive_name(
            &archive
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        )
        .1;
        let mut meta = ModMeta::for_archive(&archive, download.as_ref(), in_downloads, guessed_id, &date_version(&archive));
        fill(&mut meta);
        let cancel = AtomicBool::new(false);
        let outcome = arc::install(arc::InstallRequest {
            plan: &plan,
            staging_src: &work.join("src"),
            work: &work,
            replaced_dir: &work.join("replaced"),
            mods_dir: dest_mods,
            name: &name,
            mode: InstallMode::New,
            meta: &meta,
            stamp: &stamp(),
            cancel: &cancel,
            progress: &|_, _| {},
        })
        .map_err(AppError::new)?;
        drop(cleanup);
        Ok((outcome.mod_dir, archive, choices))
    }

    /// Whether an archive is a FOMOD installer (as `analyzeArchive` judges it); nothing else of
    /// the analysis is done.
    pub(crate) fn archive_is_fomod(&self, archive: &Path) -> AppResult<bool> {
        let src = ArchiveSource::open(archive).map_err(AppError::new)?;
        let mods = self.existing_mods()?;
        let download = DownloadMeta::read_for(archive);
        Ok(analyze_source(&src, archive, download.as_ref(), &mods).layout == Layout::Fomod)
    }

    /// What a simple-layout archive would install, without extracting: (planned destinations
    /// with sizes, the suggested mod name). A FOMOD installer is refused (its wizard decides).
    pub(crate) fn archive_files(&self, archive: &Path) -> AppResult<(Vec<(String, u64)>, String)> {
        use doryx_install::source::{ModSource, norm};
        let src = ArchiveSource::open(archive).map_err(AppError::new)?;
        let mods = self.existing_mods()?;
        let analysis = analyze_source(&src, archive, DownloadMeta::read_for(archive).as_ref(), &mods);
        if analysis.layout == Layout::Fomod {
            return Err(AppError::new(
                "Этот архив — установщик FOMOD: пройдите его шаги (выбор вариантов), затем примерьте.",
            ));
        }
        if analysis.layout == Layout::Bain {
            return Err(AppError::new(bain::TRYON));
        }
        let plan = arc::simple_plan(&src, &analysis);
        if plan.files.is_empty() {
            return Err(AppError::new("В архиве нет файлов для установки."));
        }
        let sizes: HashMap<String, u64> = src.files().iter().map(|e| (norm(&e.path), e.size)).collect();
        let files = plan
            .resolved()
            .into_iter()
            .map(|f| (f.dest.clone(), sizes.get(&norm(&f.source)).copied().unwrap_or(0)))
            .collect();
        Ok((files, analysis.suggested_name.clone()))
    }

    /// The archive of a finished FOMOD session (its plan stays for [`Core::stage_fomod_mod`]):
    /// (archive, planned destinations with sizes, the session's module name).
    pub(crate) fn fomod_session_plan(&self, sid: &str) -> AppResult<FomodSessionPlan> {
        let sessions = lock(&self.install.sessions);
        let s = sessions.get(sid).ok_or_else(stale_session)?;
        if !s.wizard.is_done() {
            return Err(AppError::new("Установщик FOMOD не пройден до конца."));
        }
        let report = s.wizard.plan_report(&s.env);
        let sizes: HashMap<String, u64> = match &s.source {
            SessionSource::Archive(a) => {
                use doryx_install::source::ModSource;
                a.files().iter().map(|e| (doryx_install::source::norm(&e.path), e.size)).collect()
            }
            SessionSource::Extracted { src, .. } => {
                use doryx_install::source::ModSource;
                src.files().iter().map(|e| (doryx_install::source::norm(&e.path), e.size)).collect()
            }
        };
        let files = report
            .plan
            .resolved()
            .into_iter()
            .map(|f| (f.dest.clone(), sizes.get(&doryx_install::source::norm(&f.source)).copied().unwrap_or(0)))
            .collect();
        Ok((s.archive.clone(), files, s.wizard.module().name.clone()))
    }

    /// `installMod`.
    pub fn install_mod(self: &Arc<Self>, req: InstallRequest) -> AppResult<InstallResult> {
        self.install_mod_from(req, None)
    }

    /// `installMod` from files already unpacked (`staged`: «Безопасное обновление» part 4, the
    /// try-on's new version kept): the folder's files (its `meta.ini` left out) are the plan,
    /// moved from `staged.dir` (which the install uses up), `req.archive` is not read.
    pub(crate) fn install_mod_staged(self: &Arc<Self>, req: InstallRequest, staged: StagedInstall) -> AppResult<InstallResult> {
        self.install_mod_from(req, Some(staged))
    }

    fn install_mod_from(self: &Arc<Self>, req: InstallRequest, staged: Option<StagedInstall>) -> AppResult<InstallResult> {
        self.wait_ready();
        // One timeline event for the install (part of the outer operation in a starter run or a
        // restore); recorded when `op` is dropped, also after a late failure.
        let mut op = self.timeline_op(crate::api::TimelineEventKind::Install);
        self.ensure_not_busy()?;
        self.archives_writes_allowed()?;
        // A background hints task of «Помощник установки» stops (the install never waits for it).
        self.cancel_install_hints();
        let _busy = match self.install.busy.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => {
                return Err(AppError::new(
                    "Уже идёт установка другого мода. Дождитесь её окончания и повторите.",
                ));
            }
        };
        self.install.cancel.store(false, Ordering::Relaxed);
        let (instance, session_id) = self.with_session(|s| {
            s.instance.ensure_mo2_not_running()?;
            Ok((s.instance.clone(), s.id))
        })?;
        // Name and target refusals first: preparing the files below uses up a FOMOD session,
        // so a taken name must not cost the user the whole wizard.
        let name = arc::check_target(&instance.paths.mods, &req.name, req.mode.into())
            .map_err(AppError::new)?;
        // Fail fast when a sort write is busy (the guard is taken again before writing).
        drop(self.begin_list_write()?);
        // Failed unless it gets through (cancelled when `cancelInstall` stopped it).
        let task = self
            .events
            .task_with_outcome(TASK_INSTALL, &format!("Установка «{name}»"), TaskOutcome::Failed)
            .cancelled_by(&self.install.cancel);
        let cancel = &self.install.cancel;
        let data_dir = instance_data_dir(&instance);
        let staging_root = data_dir.join(STAGING_DIR);
        let keep: HashSet<PathBuf> = lock(&self.install.sessions)
            .values()
            .filter_map(|s| match &s.source {
                SessionSource::Extracted { work, .. } => Some(work.clone()),
                SessionSource::Archive(_) => None,
            })
            .collect();
        clean_staging(&staging_root, &keep);

        // 1-2. Plan and extracted sources (a staged folder: its files, moved from where they are).
        let staged_src = staged.as_ref().map(|s| s.dir.clone());
        // The BAIN packages installed (recorded for the next install of the mod).
        let mut bain_chosen: Option<Vec<String>> = None;
        let (archive, plan, work, choices) = match (staged, req.fomod_session.as_deref().filter(|s| !s.is_empty())) {
            (Some(st), _) => {
                let files = crate::recipes::export::tree_files(&st.dir, true).map_err(AppError::new)?;
                if files.is_empty() {
                    return Err(AppError::new("В распакованном моде нет файлов для установки."));
                }
                let plan = InstallPlan {
                    files: files
                        .into_iter()
                        .map(|(rel, _, _)| doryx_install::plan::PlannedFile { source: rel.clone(), dest: rel, priority: 0 })
                        .collect(),
                };
                // Next to the staged folder: the same volume, the files are only renamed.
                let work = st.dir.with_file_name(self.install.next_id("i"));
                (st.archive, plan, work, st.choices)
            }
            (None, Some(sid)) => {
                let (archive, plan, work, choices) = self.fomod_take_plan(sid, session_id, &staging_root, &task)?;
                (archive, plan, work, Some(choices))
            }
            (None, None) => {
                let archive = PathBuf::from(req.archive.trim());
                if !archive.is_file() {
                    return Err(AppError::new(format!("Архив не найден: {}", archive.display())));
                }
                task.progress(None, Some("Чтение архива".into()));
                let src = ArchiveSource::open(&archive).map_err(AppError::new)?;
                let mods = self.existing_mods()?;
                let mut analysis = analyze_source(&src, &archive, DownloadMeta::read_for(&archive).as_ref(), &mods);
                if analysis.layout == Layout::Fomod {
                    return Err(AppError::new(
                        "Этот архив — установщик FOMOD: пройдите его шаги (выбор вариантов), \
                         затем установите.",
                    ));
                }
                let plan = if analysis.layout == Layout::Bain {
                    // The installer always sends the choice; callers without one (the starter
                    // pack, «Русификатор») get the default: the last choice of this mod, else «00».
                    let chosen = match (req.bain_packages.as_deref(), analysis.bain.as_ref()) {
                        (Some(list), Some(info)) => bain::chosen(info, Some(list))?,
                        _ => self.bain_defaults(&src, &mut analysis, &name)?,
                    };
                    let plan = arc::bain_plan(&src, &chosen);
                    bain_chosen = Some(chosen);
                    plan
                } else {
                    arc::simple_plan(&src, &analysis)
                };
                if plan.files.is_empty() {
                    return Err(AppError::new("В архиве нет файлов для установки."));
                }
                let work = staging_root.join(self.install.next_id("i"));
                let only: HashSet<String> =
                    plan.files.iter().map(|f| doryx_install::source::norm(&f.source)).collect();
                #[cfg(test)]
                let hook = lock(&self.install.hooks).extract.clone();
                let report = |done: u64, total: u64| {
                    #[cfg(test)]
                    if let Some(h) = &hook {
                        h(done, total);
                    }
                    let f = if total == 0 { 1.0 } else { done as f64 / total as f64 };
                    task.progress(
                        Some(f * 0.85),
                        Some(format!(
                            "Распаковка: {} из {} МБ",
                            done / 1_000_000,
                            total.div_ceil(1_000_000)
                        )),
                    );
                };
                if let Err(e) = src.extract(&work.join("src"), Some(&only), &report, cancel) {
                    let _ = std::fs::remove_dir_all(&work);
                    return Err(AppError::new(e));
                }
                (archive, plan, work, None)
            }
        };
        let src_dir = staged_src.unwrap_or_else(|| work.join("src"));
        let cleanup = WorkCleanup(work.clone());
        #[cfg(test)]
        {
            let hook = lock(&self.install.hooks).extracted.clone();
            if let Some(h) = hook {
                h();
            }
        }

        // «Безопасное обновление» part 3: the first replace of the profile marks a pinned «Машина
        // времени» snapshot «Перед обновлениями · …» now, just before anything is written; the
        // batch is recorded once the folder is in place (dropped earlier, the snapshot is unpinned).
        let pending_batch = if req.mode == InstallModeArg::Replace && instance.paths.mods.join(&name).is_dir() {
            self.update_batch_prepare()
        } else {
            None
        };

        // 3. Lists locked, MO2 checked again (the extraction may have taken minutes), backup,
        //    folder.
        let guard = self.begin_list_write()?;
        let backup = self.with_session(|s| {
            if s.id != session_id {
                return Err(AppError::new("Профиль сменился во время установки. Установка отменена."));
            }
            s.instance.ensure_mo2_not_running()?;
            self.backup_profile_strict(s, crate::backup::reason::INSTALL)
        })?;
        let download = DownloadMeta::read_for(&archive);
        let in_downloads = archive.parent().is_some_and(|p| same_dir(p, &instance.paths.downloads));
        let guessed_id = arc::layout::parse_archive_name(
            &archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        )
        .1;
        let mut meta = ModMeta::for_archive(
            &archive,
            download.as_ref(),
            in_downloads,
            guessed_id,
            &date_version(&archive),
        );
        // A starter-pack mod: its newest version is the pack's file for this game version, not
        // Nexus' newest (SKSE 2.3.1 / USSEP 4.3.9c need 1.7.x).
        if crate::nexus::is_skyrim_se(Some(&meta.game_name))
            && let Some(newest) = self.pack_newest_version(meta.mod_id, &meta.version)
            && newest != meta.newest_version
        {
            self.log(&format!(
                "install: newestVersion {newest:?} instead of {:?} (starter-pack file for this game version)",
                meta.newest_version
            ));
            meta.newest_version = newest;
        }
        // «Помощник установки»: the version the user confirmed instead of the date.
        if let Some(v) = req.version.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            meta.version = v.to_string();
        }
        task.progress(Some(0.86), Some("Создание папки мода".into()));
        let progress = |done: usize, total: usize| {
            if total > 0 && done.is_multiple_of(64) {
                task.progress(Some(0.85 + 0.1 * done as f64 / total as f64), None);
            }
        };
        let outcome = arc::install(arc::InstallRequest {
            plan: &plan,
            staging_src: &src_dir,
            work: &work,
            replaced_dir: &data_dir.join(REPLACED_DIR),
            mods_dir: &instance.paths.mods,
            name: &name,
            mode: req.mode.into(),
            meta: &meta,
            stamp: &stamp(),
            cancel,
            progress: &progress,
        })
        .map_err(AppError::new)?;
        drop(cleanup);
        // The replaced folder is in place: the update batch is written (a new one or joined).
        let update_batch = match pending_batch {
            Some(p) if outcome.existed => self.update_batch_commit(p, &outcome.name),
            _ => None,
        };
        self.log(&format!(
            "install: {} -> {} ({} files, existed {}, replaced {:?})",
            archive.display(),
            outcome.mod_dir.display(),
            outcome.files,
            outcome.existed,
            outcome.replaced
        ));
        if let Some(r) = &outcome.replaced {
            lock(&self.install.last_replaced).insert(fold_case(&outcome.name).into_owned(), r.clone());
        }
        // «Рецепты»: the wizard's choices of this folder. A plain archive in a new folder of a
        // removed mod's name, or over a FOMOD install, makes an earlier record untrue. A merge
        // into the folder keeps it (the earlier files are still there): its own choices are added
        // to a record of the same archive, a record of another archive stays as it is. A failed
        // write only logs.
        let merged = req.mode == InstallModeArg::Merge && outcome.existed;
        let archive_name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let recorded = match choices {
            Some(steps) if merged => fomod_choices::record_merge(&data_dir, &outcome.name, &archive_name, steps).inspect(|&written| {
                if !written {
                    self.log(&format!("install: «{}» keeps the FOMOD choices of another archive (merge)", outcome.name));
                }
            }),
            Some(steps) => fomod_choices::record(&data_dir, &outcome.name, &archive_name, steps).map(|()| true),
            None if !merged => fomod_choices::forget(&data_dir, &outcome.name),
            None => Ok(false),
        };
        if let Err(e) = recorded {
            self.log(&format!("install: FOMOD choices of «{}» not recorded: {e}", outcome.name));
        }
        // MO2 parity part 3 stage 2: the BAIN packages, the same way (a merge adds its packages
        // to the recorded ones).
        let bain_recorded = match bain_chosen {
            Some(packages) if merged => bain::record_merge(&data_dir, &outcome.name, &archive_name, packages).map(|()| true),
            Some(packages) => bain::record(&data_dir, &outcome.name, &archive_name, packages).map(|()| true),
            None if !merged => bain::forget(&data_dir, &outcome.name),
            None => Ok(false),
        };
        if let Err(e) = bain_recorded {
            self.log(&format!("install: BAIN packages of «{}» not recorded: {e}", outcome.name));
        }
        // The folder is in place: an event even when the lists and the version did not change.
        op.always();
        if outcome.existed {
            op.set_kind(crate::api::TimelineEventKind::Update);
            op.set_title(format!("Обновлён «{}»", outcome.name));
        } else {
            op.set_title(format!("Установлен «{}»", outcome.name));
        }

        // Automatic section (`req.section`: null = automatic, "" = none, else that section):
        // the separator is created now when needed and the new mod goes to its end.
        let sec = if outcome.existed {
            SectionPlacement::default()
        } else {
            self.prepare_section(
                &outcome.name,
                &outcome.mod_dir,
                req.section.as_deref(),
                nexus_of(download.as_ref()),
            )
            .unwrap_or_else(|e| {
                self.log(&format!("install: section not applied: {e}"));
                SectionPlacement::default()
            })
        };
        let section_target = sec.target;

        // 4. Lists.
        task.progress(Some(0.96), Some("Список модов и плагинов".into()));
        let placed = self.place_installed(&outcome, req.enable, section_target);
        // A separator made for this mod is taken out again when the mod could not be placed.
        let section_undone = placed.is_err()
            && sec
                .separator
                .as_ref()
                .is_some_and(|sep| self.undo_created_section(&outcome.name, sep));
        drop(guard);
        let (placement, plugin_renames) = match placed {
            Ok((p, renames)) => (
                match (&sec.section, sec.target) {
                    (Some(name), Some(_)) => {
                        let base = format!(
                            "В конец раздела «{name}»{}",
                            if sec.created { " (раздел создан)" } else { "" }
                        );
                        // A High smart-sort rule may have moved it on (e.g. a patch below its target).
                        Some(match p.filter(|t| !t.is_empty()) {
                            Some(then) => format!("{base}, {then}"),
                            None => base,
                        })
                    }
                    _ => p,
                },
                renames,
            ),
            Err(e) => {
                self.events.mods_changed();
                self.request_rebuild();
                return Err(AppError::new(format!(
                    "Мод установлен в папку «{}», но список модов не обновлён: {e}{}",
                    outcome.mod_dir.display(),
                    match (&sec.section, section_undone) {
                        (Some(s), true) => format!(". Созданный для него раздел «{s}» убран."),
                        _ => String::new(),
                    }
                )));
            }
        };

        // 5. Downloads .meta.
        if in_downloads {
            if let Err(e) = arc::mark_download_installed(&archive) {
                self.log(&format!("install: .meta not updated: {e}"));
            }
            // The download queue shows the archive as installed (also during a starter run).
            self.download_installed_changed(&archive);
        }
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_list_changed();
        // The section the mod ended up in (a High rule may have moved it out of the chosen one).
        let section = if sec.target.is_some() {
            self.with_session(|s| Ok(doryx_insight::sections::section_containing(&s.profile.mods, &outcome.name)))
                .unwrap_or_else(|_| sec.section.clone())
        } else {
            sec.section.clone()
        };
        // What the installed mod still needs (against the lists just written).
        let requirements = self.mod_requirements_now(&outcome.name).unwrap_or_else(|e| {
            self.log(&format!("install: requirements not checked: {e}"));
            Vec::new()
        });
        // The meta.ini just written: its Nexus page («Умные патчи» B: a Skyrim SE page only, the
        // search asks game 1704) and its version.
        let written_meta = std::fs::read(outcome.mod_dir.join("meta.ini")).ok().map(|d| doryx_core::MetaIni::parse(&d));
        let nexus_mod_id = written_meta.as_ref().and_then(crate::nexus::sse_meta_page_id);
        // «Помощник установки»: the mod card (how to start, before uninstalling, rebuild).
        let card = if req.card != Some(false) {
            // The version written into `meta.ini` (MO2's date `d2026.11.19` is no version).
            let written = written_meta
                .and_then(|m| m.version)
                .filter(|v| !v.trim().is_empty() && !doryx_insight::versions::is_date_version(v));
            self.write_mod_card(&archive, &outcome.name, &outcome.mod_dir, written)
        } else {
            None
        };
        task.set_outcome(Some(TaskOutcome::Done));
        Ok(InstallResult {
            mod_name: outcome.name.clone(),
            files: outcome.files,
            plugins: outcome.plugins.clone(),
            placement,
            backup: Some(backup.display().to_string()),
            section,
            section_created: sec.created,
            requirements,
            card,
            nexus_mod_id,
            plugin_renames,
            update_batch,
        })
    }

    /// Puts the installed mod into `modlist.txt` (and its new plugins into the plugin files
    /// when `enable`), updates the session and the auto-sort snapshot. Heavy work runs off the
    /// session lock; the write happens only if the lists did not change meanwhile (else it is
    /// recomputed, up to 3 times). Returns the Russian placement text and the plugins a replace
    /// renamed in place (`InstallResult.pluginRenames`).
    fn place_installed(
        self: &Arc<Self>,
        outcome: &arc::InstallOutcome,
        enable: bool,
        section_target: Option<usize>,
    ) -> AppResult<(Option<String>, Vec<PluginRename>)> {
        #[cfg(test)]
        if lock(&self.install.hooks).fail_place {
            return Err(AppError::new("тестовый сбой записи списка"));
        }
        for _ in 0..3 {
            let (sid, generation, instance, profile_name, profile_dir, old_mods, old_plugins, locked, old_rows) =
                self.with_session(|s| {
                    let locked = self.settings.read(|st| {
                        st.profile(&s.instance.dir, &s.profile.name)
                            .map(|p| p.locked_mods.clone())
                            .unwrap_or_default()
                    });
                    Ok((
                        s.id,
                        s.generation,
                        s.instance.clone(),
                        s.profile.name.clone(),
                        s.profile.dir.clone(),
                        s.profile
                            .mods
                            .iter()
                            .filter(|m| m.in_modlist)
                            .map(|m| fold_case(&m.name).into_owned())
                            .collect::<HashSet<String>>(),
                        s.plugins
                            .plugins
                            .iter()
                            .map(|p| fold_case(&p.name).into_owned())
                            .collect::<HashSet<String>>(),
                        locked,
                        // The plugin list before the install, in load order (the replaced
                        // folder's plugins are the rows of this mod).
                        s.plugins
                            .plugins
                            .iter()
                            .map(|p| OldPlugin {
                                name: p.name.clone(),
                                active: p.active,
                                ours: doryx_core::text::eq_fold(&p.origin_name, &outcome.name),
                            })
                            .collect::<Vec<OldPlugin>>(),
                    ))
                })?;
            let hashes = hash_list_files(&profile_dir);
            let placed = self.compute_placement(
                &instance,
                &profile_name,
                outcome,
                enable,
                section_target,
                &old_mods,
                &old_plugins,
                &locked,
                &old_rows,
            )?;
            let written = self.with_session_mut(|s| {
                if s.id != sid {
                    return Err(AppError::new("профиль сменился во время установки"));
                }
                if s.generation != generation || hash_list_files(&s.profile.dir) != hashes {
                    return Ok(false); // edited meanwhile: recompute
                }
                s.instance.ensure_mo2_not_running()?;
                s.instance.write_modlist(&s.profile.name, &placed.mods)?;
                // Re-read: the same order and flags as written, with `in_modlist` and the list
                // report of a normal load.
                s.profile = s.instance.load_profile(Some(&s.profile.name))?;
                s.generation += 1;
                if placed.write_plugins {
                    commit_plugins(s, placed.plugins.clone())?;
                } else {
                    s.rebuild_plugins();
                }
                s.ids.assign(&outcome.name);
                s.quick.insert(fold_case(&outcome.name).into_owned(), quick_info(&outcome.mod_dir));
                s.sizes_done = false;
                Ok(true)
            })?;
            if written {
                lock(&self.size_cache).remove(&outcome.mod_dir);
                self.sort_note_installed(
                    &instance.dir,
                    &profile_name,
                    std::slice::from_ref(&outcome.name),
                    &placed.new_plugins,
                );
                return Ok((placed.placement, placed.renames));
            }
        }
        Err(AppError::new(
            "списки профиля всё время меняются во время установки; повторите позже",
        ))
    }

    /// The new mod list and plugin list after an install (pure computation on disk state).
    #[allow(clippy::too_many_arguments)]
    fn compute_placement(
        &self,
        instance: &Arc<doryx_core::Instance>,
        profile_name: &str,
        outcome: &arc::InstallOutcome,
        enable: bool,
        section_target: Option<usize>,
        old_mods: &HashSet<String>,
        old_plugins: &HashSet<String>,
        locked: &[String],
        old_rows: &[OldPlugin],
    ) -> AppResult<PlacedLists> {
        let mut profile = instance.load_profile(Some(profile_name))?;
        let key = fold_case(&outcome.name).into_owned();
        let pos = profile
            .mods
            .iter()
            .position(|m| fold_case(&m.name) == key)
            .ok_or_else(|| AppError::new(format!("мод «{}» не найден после установки", outcome.name)))?;
        if enable {
            profile.mods[pos].enabled = true;
        }
        let is_new = !old_mods.contains(&key);
        let rules = read_rules_for(instance, profile_name).unwrap_or_default();
        let mut placement = None;
        if is_new {
            let in_section = section_target.is_some();
            if let Some(target) = section_target {
                // Before the item at `target` (a section end chosen by the insight hook); then
                // only High rules involving the new mod may still move it (even out of there).
                let entry = profile.mods.remove(pos);
                let at = target.min(profile.mods.len());
                profile.mods.insert(at, entry);
                for (i, m) in profile.mods.iter_mut().enumerate() {
                    m.priority = i as u32;
                }
            }
            let index = ConflictIndex::build(profile_origins(instance, &profile), &walk_options(instance));
            let plugins = PluginList::load(instance, &profile, Some(&index));
            let ctx = ModsContext {
                instance,
                profile: &profile,
                conflicts: &index,
                plugins: Some(&plugins),
                locked,
                rules: &rules,
            };
            let out = catch_unwind(AssertUnwindSafe(|| {
                let new = std::slice::from_ref(&outcome.name);
                if in_section {
                    sort_mods::place_new_in_place(&ctx, new)
                } else {
                    sort_mods::place_new(&ctx, new)
                }
            }));
            match out {
                Ok(out) => {
                    let mv = out.moves.iter().find(|m| fold_case(&m.name) == key);
                    placement = match (in_section, mv) {
                        (false, mv) => mv.map(|m| m.reason.clone()),
                        // `install_mod` starts the text with «В конец раздела …».
                        (true, None) => Some(String::new()),
                        (true, Some(m)) => {
                            let after = m
                                .after
                                .as_deref()
                                .and_then(|a| profile.mods.iter().find(|x| x.name == a))
                                .map(|x| x.display_name.clone());
                            Some(match after {
                                Some(a) => format!("затем ниже «{a}»: {}", m.reason),
                                None => format!("затем в начало списка: {}", m.reason),
                            })
                        }
                    };
                    if let Some(mods) = apply_to(&profile.mods, |m| m.name.as_str(), &out.moves) {
                        profile.mods = mods;
                    }
                }
                Err(_) => {
                    self.log("install: mod engine panicked; the mod stays where it was put");
                    if in_section {
                        placement = Some(String::new());
                    }
                }
            }
            if placement.is_none() {
                let at = profile.mods.iter().position(|m| fold_case(&m.name) == key).unwrap_or(0);
                placement = Some(match at.checked_sub(1).and_then(|i| profile.mods.get(i)) {
                    Some(prev) if at + 1 >= profile.mods.iter().filter(|m| m.kind != ModKind::Backup).count() => {
                        format!("В конец списка, после «{}»", prev.display_name)
                    }
                    Some(prev) => format!("После «{}»", prev.display_name),
                    None => "В начало списка".to_string(),
                });
            }
        } else {
            placement = Some("На прежнем месте в списке (мод уже был установлен)".to_string());
        }
        // Backups last, priorities renumbered.
        let (mut mods, backups): (Vec<ModEntry>, Vec<ModEntry>) =
            profile.mods.into_iter().partition(|m| m.kind != ModKind::Backup);
        mods.extend(backups);
        for (i, m) in mods.iter_mut().enumerate() {
            m.priority = i as u32;
        }
        profile.mods = mods;

        // Plugins: a replaced mod's plugin renamed by the update (X.esp → X.esl) takes the old
        // one's place and state; the other new ones of an enabled mod are placed.
        let mut plugins = PluginList::load(instance, &profile, None);
        let mod_on = profile.mods.iter().any(|m| fold_case(&m.name) == key && m.enabled);
        let renames = if outcome.existed && mod_on {
            rename_in_place(&mut plugins, old_rows, &outcome.plugins, old_plugins)
        } else {
            Vec::new()
        };
        let renamed: HashSet<String> = renames.iter().map(|r| fold_case(&r.to).into_owned()).collect();
        let new_plugins: Vec<String> = plugins
            .plugins
            .iter()
            .filter(|p| !old_plugins.contains(fold_case(&p.name).as_ref()))
            .filter(|p| !renamed.contains(fold_case(&p.name).as_ref()))
            .map(|p| p.name.clone())
            .collect();
        let place_new = enable && !new_plugins.is_empty();
        if place_new {
            let wanted: HashSet<String> = new_plugins.iter().map(|n| fold_case(n).into_owned()).collect();
            for p in &mut plugins.plugins {
                if wanted.contains(fold_case(&p.name).as_ref()) && !p.force_loaded {
                    p.active = true;
                }
            }
            plugins.refresh();
            let loot_dir = self.loot_dir();
            let ctx = PluginsContext {
                instance,
                profile: &profile,
                plugins: &plugins,
                rules: &rules,
                loot_dir: &loot_dir,
            };
            match catch_unwind(AssertUnwindSafe(|| sort_plugins::place_new(&ctx, &new_plugins, &|_, _| {}))) {
                Ok(Ok(out)) => {
                    if let Some(ordered) = apply_to(&plugins.plugins, |p| p.name.as_str(), &out.moves) {
                        plugins.plugins = ordered;
                    }
                }
                Ok(Err(e)) => self.log(&format!("install: plugin placement: {e}")),
                Err(_) => self.log("install: plugin engine panicked; new plugins stay at the end"),
            }
        }
        let write_plugins = place_new || !renames.is_empty();
        if write_plugins {
            let moved = plugins.reapply_locks();
            if !moved.is_empty() {
                self.log(&format!("install: pinned plugins kept at their index: {moved:?}"));
            }
        }
        // The auto-sort snapshot learns the placed names (the renamed ones too).
        let mut learned = if enable { new_plugins } else { Vec::new() };
        learned.extend(renames.iter().map(|r| r.to.clone()));
        Ok(PlacedLists {
            mods: profile.mods,
            plugins,
            new_plugins: learned,
            write_plugins,
            placement,
            renames,
        })
    }
}

/// Files already unpacked that an install takes ([`Core::install_mod_staged`]).
pub(crate) struct StagedInstall {
    /// The folder as the mod folder will be (its files are moved out of it).
    pub dir: PathBuf,
    /// The archive it came from (`meta.ini`, the downloads `.meta`).
    pub archive: PathBuf,
    /// A FOMOD installer's choices (recorded for the mod).
    pub choices: Option<Vec<FomodStepChoice>>,
}

/// A mod folder laid out by the author's file list ([`Core::stage_list_mod_with`]).
pub(crate) struct ListStaged {
    pub dir: PathBuf,
    /// Items of the list the archive did not have.
    pub missing: Vec<String>,
    /// Items whose path leads out of the mod folder (not written).
    pub outside: Vec<String>,
}

/// A plugin of the list before an install ([`Core::compute_placement`]).
pub(crate) struct OldPlugin {
    pub name: String,
    pub active: bool,
    /// Provided by the mod being installed (its old folder).
    pub ours: bool,
}

/// `InstallResult.pluginRenames[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PluginRename {
    pub from: String,
    pub to: String,
}

/// File name without its extension, and the extension (lower case).
fn stem_ext(name: &str) -> (&str, String) {
    match name.rsplit_once('.') {
        Some((stem, ext)) => (stem, ext.to_ascii_lowercase()),
        None => (name, String::new()),
    }
}

/// «Безопасное обновление» part 3: every plugin of the replaced folder (`old_rows` with `ours`, in
/// the old load order) that the new version does not ship and nothing provides any more, whose
/// stem the new version ships with another plugin extension (`.esp` / `.esm` / `.esl`) not in the
/// lists yet (an unlisted plugin of `list`), gets that plugin at its place in `list` with its
/// on / off state, and its lock moves to it. A plugin that became a master and whose old place was
/// among the regular plugins after the last master goes right after that master instead (its lock
/// at the index it loads at there); one that is no master any more keeps the old place. Returns
/// the renames.
pub(crate) fn rename_in_place(
    list: &mut PluginList,
    old_rows: &[OldPlugin],
    shipped: &[String],
    old_plugins: &HashSet<String>,
) -> Vec<PluginRename> {
    use doryx_core::text::eq_fold;
    let is_plugin_ext = |e: &str| matches!(e, "esp" | "esm" | "esl");
    let mut out: Vec<PluginRename> = Vec::new();
    for (i, old) in old_rows.iter().enumerate().filter(|(_, o)| o.ours) {
        let (stem, ext) = stem_ext(&old.name);
        if !is_plugin_ext(&ext)
            || shipped.iter().any(|s| eq_fold(s, &old.name))
            || list.plugins.iter().any(|p| eq_fold(&p.name, &old.name))
        {
            continue;
        }
        let Some(to) = shipped.iter().find(|s| {
            let (s_stem, s_ext) = stem_ext(s);
            eq_fold(s_stem, stem)
                && s_ext != ext
                && is_plugin_ext(&s_ext)
                && !old_plugins.contains(fold_case(s).as_ref())
                && list.unlisted.iter().any(|u| eq_fold(u, s))
                && !out.iter().any(|r| eq_fold(&r.to, s))
        }) else {
            continue;
        };
        let Some(at) = list.plugins.iter().position(|p| eq_fold(&p.name, to)) else { continue };
        let mut entry = list.plugins.remove(at);
        if !entry.force_loaded {
            entry.active = old.active;
        }
        // The old neighbours that are still there: before the next one, else after the previous.
        let pos_of = |name: &str, plugins: &[doryx_core::PluginEntry]| plugins.iter().position(|p| eq_fold(&p.name, name));
        let mut insert_at = old_rows[i + 1..]
            .iter()
            .find_map(|n| pos_of(&n.name, &list.plugins))
            .or_else(|| old_rows[..i].iter().rev().find_map(|n| pos_of(&n.name, &list.plugins).map(|p| p + 1)))
            .unwrap_or(list.plugins.len())
            .min(list.plugins.len());
        // A plugin that became a master (.esm / .esl or the header flag) never goes among the
        // regular plugins after the last master: right after that master instead.
        let masters_end = list.plugins.iter().rposition(|p| p.is_master).map_or(0, |i| i + 1);
        let moved_up = entry.is_master && insert_at > masters_end;
        if moved_up {
            insert_at = masters_end;
        }
        let to_name = entry.name.clone();
        list.plugins.insert(insert_at, entry);
        // The lock follows the plugin; moved among the masters, it is locked where it now loads
        // (its index among the active plugins).
        let load_index = list.plugins[..insert_at].iter().filter(|p| p.active).count() as u32;
        for l in list.locks.iter_mut().filter(|l| eq_fold(&l.name, &old.name)) {
            l.name = to_name.clone();
            if moved_up {
                l.index = load_index;
            }
        }
        list.unlisted.retain(|u| !eq_fold(u, &to_name));
        out.push(PluginRename { from: old.name.clone(), to: to_name });
    }
    if !out.is_empty() {
        list.refresh();
    }
    out
}

/// Removes an install work folder on drop (also when the install fails before it runs).
struct WorkCleanup(PathBuf);

impl Drop for WorkCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Root plugins and `Root` folder of a mod folder.
pub(crate) fn quick_info(dir: &Path) -> QuickInfo {
    let mut info = QuickInfo::default();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            info.has_root |= n == "root";
        } else if n.ends_with(".esp") || n.ends_with(".esm") || n.ends_with(".esl") {
            info.plugins += 1;
        }
    }
    info
}

/// Analysis plus warnings about names the archive could not keep.
pub(crate) fn analyze_source(
    src: &ArchiveSource,
    archive: &Path,
    download: Option<&DownloadMeta>,
    mods: &[ExistingMod],
) -> Analysis {
    let mut a = arc::analyze(
        src,
        archive,
        download,
        mods,
        AnalyzeOptions {
            cheap_reads: src.random_access(),
        },
    );
    if !src.renamed().is_empty() {
        a.warnings.push(format!(
            "{} в Windows и {} (например, «{}»).",
            crate::ru::count(src.renamed().len(), ["имя файла недопустимо", "имени файлов недопустимы", "имён файлов недопустимы"]),
            crate::ru::plural(src.renamed().len(), ["будет исправлено", "будут исправлены", "будут исправлены"]),
            src.renamed()[0]
        ));
    }
    if !src.symlinks().is_empty() {
        a.warnings.push(format!(
            "Символические ссылки из архива не устанавливаются ({}).",
            src.symlinks().len()
        ));
    }
    a
}

// ------------------------------------------------------------------------------- FOMOD

/// `FomodStep`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FomodStep {
    pub session: String,
    #[serde(flatten)]
    pub step: StepView,
    /// «Безопасное обновление» part 3 «как было» (`FomodStep.previous`): the options the mod the
    /// wizard was started for (`previousOf`) had ticked last time, for the groups of this step
    /// whose step / group / option names match the recorded install (case-insensitive). Left out
    /// when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub previous: Vec<doryx_install::fomod::RecommendedGroup>,
}

/// `FomodStep.previous` of `step`: per group of the step that a recorded line names (step and
/// group, case-insensitive), the ids of its options the line ticked (by name, case-insensitive),
/// in display order. Groups without such an option are left out. Never changes `selected`.
pub(crate) fn previous_picks(step: &StepView, recorded: &[FomodStepChoice]) -> Vec<doryx_install::fomod::RecommendedGroup> {
    step.groups
        .iter()
        .filter_map(|g| {
            let lines: Vec<&FomodStepChoice> = recorded
                .iter()
                .filter(|r| doryx_core::text::eq_fold(&r.step, &step.name) && doryx_core::text::eq_fold(&r.group, &g.name))
                .collect();
            let option_ids: Vec<String> = g
                .options
                .iter()
                .filter(|o| lines.iter().any(|r| r.options.iter().any(|n| doryx_core::text::eq_fold(n, &o.name))))
                .map(|o| o.id.clone())
                .collect();
            (!option_ids.is_empty()).then(|| doryx_install::fomod::RecommendedGroup { group_id: g.id.clone(), option_ids })
        })
        .collect()
}

/// `FomodSummary`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FomodSummary {
    pub session: String,
    pub files: usize,
    pub plugins: Vec<String>,
    pub preview: Vec<String>,
    pub choices: Vec<doryx_install::fomod::Choice>,
    pub requirements: Vec<Requirement>,
    pub section: Option<SectionTarget>,
}

/// `FomodNext`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum FomodNext {
    Step { step: FomodStep },
    Done { summary: FomodSummary },
}

/// The build as FOMOD conditions see it: plugin states of the profile, files of the virtual
/// Data folder (conflict index: mods + game Data + overwrite), game and SKSE versions.
pub(crate) struct BuildEnv {
    /// Folded plugin name -> active.
    plugins: HashMap<String, bool>,
    index: Arc<ConflictIndex>,
    game_version: Option<String>,
    skse_version: Option<String>,
}

impl FomodEnv for BuildEnv {
    fn file_state(&self, path: &str) -> FileState {
        let n = doryx_install::source::norm(path);
        let is_plugin = n.ends_with(".esp") || n.ends_with(".esm") || n.ends_with(".esl");
        if is_plugin && !n.contains('/') {
            return match self.plugins.get(&n) {
                Some(true) => FileState::Active,
                Some(false) => FileState::Inactive,
                None if self.index.who_provides(&n).is_some() => FileState::Inactive,
                None => FileState::Missing,
            };
        }
        if self.index.who_provides(&n).is_some() {
            FileState::Active
        } else {
            FileState::Missing
        }
    }

    fn game_version(&self) -> Option<String> {
        self.game_version.clone()
    }

    fn script_extender_version(&self) -> Option<String> {
        self.skse_version.clone()
    }
}

/// Preview of a plan (sorted destinations, capped).
fn plan_preview(plan: &InstallPlan) -> Vec<String> {
    let mut v: Vec<String> = plan.resolved().into_iter().map(|f| f.dest.clone()).collect();
    v.sort_by_key(|p| p.to_lowercase());
    v.truncate(arc::layout::PREVIEW_MAX);
    v
}

fn stale_session() -> AppError {
    AppError::new(
        "Сеанс установщика FOMOD не найден (он закрыт или устарел). Начните установку заново.",
    )
}

/// Progress text of an extraction.
fn unpack_text(done: u64, total: u64) -> String {
    format!(
        "Распаковка: {} из {} МБ",
        done / 1_000_000,
        total.div_ceil(1_000_000)
    )
}

impl Core {
    /// The FOMOD environment of the open session (builds the conflict index when the
    /// background one is not current yet).
    pub(crate) fn build_env(&self) -> AppResult<(u64, BuildEnv)> {
        type Snap = (
            u64,
            u64,
            Arc<doryx_core::Instance>,
            doryx_core::LoadedProfile,
            Option<Arc<ConflictIndex>>,
            HashMap<String, bool>,
            Option<String>,
            Vec<PathBuf>,
        );
        let (id, generation, instance, profile, index, plugins, game_version, root_mods): Snap =
            self.with_session(|s| {
                Ok((
                    s.id,
                    s.generation,
                    s.instance.clone(),
                    s.profile.clone(),
                    s.index.clone().filter(|_| s.index_generation == s.generation),
                    s.plugins
                        .plugins
                        .iter()
                        .map(|p| (fold_case(&p.name).into_owned(), p.active))
                        .collect(),
                    s.game_version.clone(),
                    s.profile
                        .mods
                        .iter()
                        .filter(|m| m.enabled && s.quick(&m.name).has_root)
                        .filter_map(|m| m.path.clone())
                        .collect(),
                ))
            })?;
        let index = match index {
            Some(i) => i,
            None => {
                let built = Arc::new(ConflictIndex::build(
                    profile_origins(&instance, &profile),
                    &walk_options(&instance),
                ));
                self.install_index(id, generation, built.clone());
                built
            }
        };
        let loader = std::iter::once(instance.game.path.join("skse64_loader.exe"))
            .chain(
                root_mods
                    .iter()
                    .rev()
                    .map(|m| m.join("Root").join("skse64_loader.exe")),
            )
            .find(|p| p.is_file());
        let skse_version = loader.and_then(|p| crate::runtime::file_version(&p));
        Ok((
            id,
            BuildEnv {
                plugins,
                index,
                game_version,
                skse_version,
            },
        ))
    }

    fn step_or_done(&self, sid: &str, s: &FomodSession) -> FomodNext {
        match s.wizard.current() {
            Some(mut step) => {
                // «Помощник установки»: badges judged by each option's own files.
                self.fomod_option_hints(s, &mut step);
                FomodNext::Step {
                    step: FomodStep {
                        session: sid.to_string(),
                        previous: previous_picks(&step, &s.previous),
                        step,
                    },
                }
            }
            None => {
                let report = s.wizard.plan_report(&s.env);
                let plan = &report.plan;
                // What the chosen files need and their automatic section.
                let module = s.wizard.module().name;
                let name = if module.trim().is_empty() {
                    let file = s
                        .archive
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    arc::layout::parse_archive_name(&file).0
                } else {
                    module
                };
                let nexus = nexus_of(DownloadMeta::read_for(&s.archive).as_ref());
                let (requirements, section) = match &s.source {
                    SessionSource::Archive(a) => {
                        self.analyze_plan(a.as_ref(), plan, &name, nexus, a.random_access())
                    }
                    SessionSource::Extracted { src, .. } => {
                        self.analyze_plan(src.as_ref(), plan, &name, nexus, true)
                    }
                };
                FomodNext::Done {
                    summary: FomodSummary {
                        session: sid.to_string(),
                        files: plan.resolved().len(),
                        plugins: plan.plugins(),
                        preview: plan_preview(plan),
                        choices: s.wizard.summary().choices,
                        requirements,
                        section,
                    },
                }
            }
        }
    }

    /// `fomodStart` without `previousOf`.
    pub fn fomod_start(&self, path: &str) -> AppResult<FomodNext> {
        self.fomod_start_with(path, None)
    }

    /// `fomodStart`: opens the archive's FOMOD installer; a solid 7z or a RAR is extracted
    /// first (task `install-analyze` with progress). `previous_of`: the mod folder this archive
    /// replaces — its recorded FOMOD choices (read only) give every step its `previous`.
    pub fn fomod_start_with(&self, path: &str, previous_of: Option<&str>) -> AppResult<FomodNext> {
        self.wait_ready();
        let archive = PathBuf::from(path.trim());
        if !archive.is_file() {
            return Err(AppError::new(format!(
                "Архив не найден: {}",
                archive.display()
            )));
        }
        let instance = self.with_session(|s| Ok(s.instance.clone()))?;
        let task = self
            .events
            .task(TASK_ANALYZE, "Подготовка установщика FOMOD");
        let src = ArchiveSource::open(&archive).map_err(AppError::new)?;
        let sid = self.install.next_id("f");
        // Zip, non-solid 7z and RAR are read directly (FOMOD files first, then cached); a
        // solid 7z is extracted now: its blocks must be decoded anyway, extract + open took
        // within 10 % of a direct open on the real archives, and the install then only moves.
        let direct = src.random_access() || src.format() == doryx_install::archive::Format::Rar;
        let source = if direct {
            SessionSource::Archive(Arc::new(src))
        } else {
            let work = instance_data_dir(&instance).join(STAGING_DIR).join(&sid);
            let report = |done: u64, total: u64| {
                let f = if total == 0 {
                    1.0
                } else {
                    done as f64 / total as f64
                };
                task.progress(Some(f), Some(unpack_text(done, total)));
            };
            self.install.cancel.store(false, Ordering::Relaxed);
            if let Err(e) = src.extract_all(&work.join("src"), &report, &self.install.cancel) {
                let _ = std::fs::remove_dir_all(&work);
                return Err(AppError::new(e));
            }
            match doryx_install::source::DirSource::open(&work.join("src")) {
                Ok(dir) => SessionSource::Extracted { work, src: Arc::new(dir) },
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&work);
                    return Err(AppError::new(e));
                }
            }
        };
        task.progress(None, Some("Чтение ModuleConfig.xml".into()));
        let (core_session, env) = self.build_env()?;
        let opened = match &source {
            SessionSource::Archive(a) => Wizard::open(a.as_ref(), &env),
            SessionSource::Extracted { src, .. } => Wizard::open(src.as_ref(), &env),
        };
        let wizard = match opened {
            Ok(w) => w,
            Err(e) => {
                if let SessionSource::Extracted { work, .. } = &source {
                    let _ = std::fs::remove_dir_all(work);
                }
                return Err(AppError::new(e));
            }
        };
        for w in wizard.warnings() {
            self.log(&format!("fomod {}: {w}", archive.display()));
        }
        let previous_of = previous_of.map(str::trim).filter(|m| !m.is_empty()).map(str::to_string);
        let previous = previous_of
            .as_deref()
            .and_then(|m| fomod_choices::load(&instance_data_dir(&instance)).get(m).map(|r| r.steps.clone()))
            .unwrap_or_default();
        let session = FomodSession {
            archive,
            core_session,
            source,
            wizard,
            env,
            started: self.install.counter.fetch_add(1, Ordering::Relaxed),
            previous_of,
            previous,
        };
        let next = self.step_or_done(&sid, &session);
        let mut sessions = lock(&self.install.sessions);
        sessions.insert(sid, session);
        while sessions.len() > MAX_SESSIONS {
            let Some(oldest) = sessions
                .iter()
                .min_by_key(|(_, s)| s.started)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(s) = sessions.remove(&oldest) {
                drop_session(s);
            }
        }
        Ok(next)
    }

    /// `fomodNext`.
    pub fn fomod_next(
        &self,
        sid: &str,
        selections: &HashMap<String, Vec<String>>,
    ) -> AppResult<FomodNext> {
        let mut sessions = lock(&self.install.sessions);
        let s = sessions.get_mut(sid).ok_or_else(stale_session)?;
        s.wizard.next(selections, &s.env).map_err(AppError::new)?;
        Ok(self.step_or_done(sid, s))
    }

    /// `fomodBack`.
    pub fn fomod_back(&self, sid: &str) -> AppResult<FomodStep> {
        let mut sessions = lock(&self.install.sessions);
        let s = sessions.get_mut(sid).ok_or_else(stale_session)?;
        s.wizard.back().map_err(AppError::new)?;
        let mut step = s
            .wizard
            .current()
            .ok_or_else(|| AppError::new("У этого установщика нет шагов"))?;
        self.fomod_option_hints(s, &mut step);
        Ok(FomodStep {
            session: sid.to_string(),
            previous: previous_picks(&step, &s.previous),
            step,
        })
    }

    /// `fomodCancel`: forgets the session and removes its extracted files.
    pub fn fomod_cancel(&self, sid: &str) -> AppResult<()> {
        let removed = lock(&self.install.sessions).remove(sid);
        if let Some(s) = removed {
            drop_session(s);
        }
        Ok(())
    }

    /// Takes a finished session for `installMod`: its archive, plan, work folder (the
    /// session's extraction, or the planned files extracted now) and the wizard's choices («Рецепты»
    /// records them once the mod is in place).
    fn fomod_take_plan(
        &self,
        sid: &str,
        core_session: u64,
        staging_root: &Path,
        task: &crate::events::TaskGuard<'_>,
    ) -> AppResult<(PathBuf, InstallPlan, PathBuf, Vec<FomodStepChoice>)> {
        let s = lock(&self.install.sessions)
            .remove(sid)
            .ok_or_else(stale_session)?;
        if s.core_session != core_session {
            drop_session(s);
            return Err(AppError::new(
                "Профиль сменился после запуска установщика FOMOD. Начните установку заново.",
            ));
        }
        if !s.wizard.is_done() {
            lock(&self.install.sessions).insert(sid.to_string(), s);
            return Err(AppError::new("Установщик FOMOD не пройден до конца."));
        }
        let report = s.wizard.plan_report(&s.env);
        for w in &report.warnings {
            self.log(&format!("fomod plan {}: {w}", s.archive.display()));
        }
        let choices = fomod_choices::steps_of(&s.wizard.summary().choices);
        let plan = report.plan;
        if plan.files.is_empty() {
            drop_session(s);
            return Err(AppError::new(
                "Выбранные варианты не устанавливают ни одного файла.",
            ));
        }
        match s.source {
            SessionSource::Extracted { work, .. } => Ok((s.archive, plan, work, choices)),
            SessionSource::Archive(src) => {
                let work = staging_root.join(self.install.next_id("i"));
                let only: HashSet<String> = plan
                    .files
                    .iter()
                    .map(|f| doryx_install::source::norm(&f.source))
                    .collect();
                #[cfg(test)]
                let hook = lock(&self.install.hooks).extract.clone();
                let report = |done: u64, total: u64| {
                    #[cfg(test)]
                    if let Some(h) = &hook {
                        h(done, total);
                    }
                    let f = if total == 0 {
                        1.0
                    } else {
                        done as f64 / total as f64
                    };
                    task.progress(Some(f * 0.85), Some(unpack_text(done, total)));
                };
                if let Err(e) =
                    src.extract(&work.join("src"), Some(&only), &report, &self.install.cancel)
                {
                    let _ = std::fs::remove_dir_all(&work);
                    return Err(AppError::new(e));
                }
                Ok((s.archive, plan, work, choices))
            }
        }
    }
}

/// What a finished FOMOD session would install, without using it up («Русификатор» plans a
/// translation from it; `installMod` takes it later).
pub(crate) struct FomodSnapshot {
    pub archive: PathBuf,
    /// The core session it was started for (a profile switch makes it stale).
    pub core_session: u64,
    pub plan: InstallPlan,
    /// Where its files are read: the archive itself, or the session's extraction.
    pub source: FomodSnapshotSource,
    /// The installer's `fomod/info.xml` version («Безопасное обновление»: `versionTo`).
    pub module_version: Option<String>,
    /// The wizard's choices («Безопасное обновление»: against the mod's recorded ones).
    pub choices: Vec<FomodStepChoice>,
}

/// [`FomodSnapshot::source`].
pub(crate) enum FomodSnapshotSource {
    Archive(Arc<ArchiveSource>),
    Dir(Arc<doryx_install::source::DirSource>),
}

impl Core {
    /// The finished FOMOD session `sid` as a [`FomodSnapshot`] (the session stays).
    pub(crate) fn fomod_snapshot(&self, sid: &str) -> AppResult<FomodSnapshot> {
        let sessions = lock(&self.install.sessions);
        let s = sessions.get(sid).ok_or_else(stale_session)?;
        if !s.wizard.is_done() {
            return Err(AppError::new("Установщик FOMOD не пройден до конца."));
        }
        let plan = s.wizard.plan_report(&s.env).plan;
        Ok(FomodSnapshot {
            archive: s.archive.clone(),
            core_session: s.core_session,
            plan,
            source: match &s.source {
                SessionSource::Archive(a) => FomodSnapshotSource::Archive(a.clone()),
                SessionSource::Extracted { src, .. } => FomodSnapshotSource::Dir(src.clone()),
            },
            module_version: s.wizard.info().version.clone().filter(|v| !v.trim().is_empty()),
            choices: fomod_choices::steps_of(&s.wizard.summary().choices),
        })
    }
}

/// Removes the files a session extracted.
fn drop_session(s: FomodSession) {
    if let SessionSource::Extracted { work, .. } = s.source {
        let _ = std::fs::remove_dir_all(work);
    }
}

#[cfg(test)]
mod nexus_match_tests {
    use super::*;

    fn m(name: &str, enabled: bool, version: Option<&str>, id: Option<i64>, files: &[(i64, i64)]) -> NexusMod {
        NexusMod {
            name: name.into(),
            enabled,
            version: version.map(str::to_string),
            mod_id: id,
            files: files.to_vec(),
        }
    }

    /// The 27 archives of the owner's build that the downloads list called «not installed»: the
    /// same Nexus mod in the same or an older version, or the same file, is installed.
    #[test]
    fn a_download_of_an_installed_nexus_mod_is_installed() {
        let mods = vec![
            m("RaceMenu Portraits", true, Some("1.3.2"), Some(1001), &[]),
            m("Cinematic - True 3D Mouth EFM EFA", true, Some("1.3"), Some(2002), &[(2002, 9)]),
            m("Cinematic - Lifecast Prisma UI", false, Some("v1.6"), Some(3003), &[]),
            m("Succubus Race", true, Some("1.2.1"), Some(4004), &[]),
            m("Main and optional", true, Some("2.0"), Some(5005), &[(5005, 50)]),
            m("No version", true, None, Some(6006), &[(6006, 60)]),
            m("Dated", true, Some("d2026.11.14"), Some(7007), &[]),
        ];
        let find = |id, f, v| installed_by_nexus(&mods, id, f, v).map(|x| x.name.as_str());
        // Older and same versions: installed.
        assert_eq!(find(Some(1001), None, Some("1.3.1")), Some("RaceMenu Portraits"));
        assert_eq!(find(Some(2002), Some(7), Some("1.2")), Some("Cinematic - True 3D Mouth EFM EFA"));
        assert_eq!(find(Some(3003), None, Some("1.6")), Some("Cinematic - Lifecast Prisma UI"), "disabled counts too");
        assert_eq!(find(Some(4004), None, Some("1.2")), Some("Succubus Race"));
        // The same file, whatever its version says.
        assert_eq!(find(Some(2002), Some(9), Some("9.9")), Some("Cinematic - True 3D Mouth EFM EFA"));
        // A newer download is an update, never «installed».
        assert_eq!(find(Some(1001), None, Some("1.4")), None);
        assert_eq!(find(Some(4004), None, Some("1.3")), None);
        // Another file of the same page without a version: cannot be the installed one.
        assert_eq!(find(Some(6006), Some(61), None), None);
        assert_eq!(find(Some(6006), Some(60), None), Some("No version"));
        assert_eq!(find(Some(6006), None, Some("3.0")), Some("No version"), "no version on the mod: the id decides");
        // A date version (MO2's guess) is no version.
        assert_eq!(find(Some(7007), None, Some("5.0")), Some("Dated"));
        // No id or another mod: no match.
        assert_eq!(find(None, None, Some("1.0")), None);
        assert_eq!(find(Some(9999), None, None), None);
        // Enabled mods win.
        let two = vec![m("Off copy", false, Some("1.0"), Some(8), &[]), m("On copy", true, Some("1.0"), Some(8), &[])];
        assert_eq!(installed_by_nexus(&two, Some(8), None, Some("1.0")).map(|x| x.name.as_str()), Some("On copy"));
        // Both Nexus name styles give the id and the version.
        let meta = DownloadMeta::default();
        assert_eq!(
            archive_nexus("RaceMenu Portraits-1001-1-3-1-1700000000.zip", &meta),
            (Some(1001), None, Some("1.3.1".to_string()))
        );
        assert_eq!(
            archive_nexus("Succubus Race 4004 1.2 2026-11-01T10-00-00Z 0a1b.7z", &meta),
            (Some(4004), None, Some("1.2".to_string()))
        );
    }

    /// Read-only on the owner's build (`--ignored`): the downloads the old rule called «not
    /// installed», and how many of them the Nexus match finds installed (research: 27 of 40).
    /// Only `meta.ini`, `.meta` and the folder listings are read; no `Core` is opened.
    #[test]
    #[ignore]
    fn real_build_downloads_installed_by_nexus() {
        let inst = Path::new(r"D:\TrueAE\TRUEAE_V54_EXT");
        let list = std::fs::read_to_string(inst.join(r"profiles\V5.4 NO-LORE\modlist.txt")).unwrap();
        let mut mods = Vec::new();
        let mut by_file: HashSet<String> = HashSet::new();
        for l in list.lines() {
            let (enabled, name) = match (l.strip_prefix('+'), l.strip_prefix('-')) {
                (Some(n), _) => (true, n.trim()),
                (_, Some(n)) => (false, n.trim()),
                _ => continue,
            };
            if name.ends_with("_separator") {
                continue;
            }
            let Ok(data) = std::fs::read(inst.join("mods").join(name).join("meta.ini")) else { continue };
            let meta = doryx_core::MetaIni::parse(&data);
            if let Some(f) = &meta.installation_file {
                by_file.insert(file_part(f).to_lowercase());
            }
            let files: Vec<(i64, i64)> = meta.installed_files.iter().filter(|f| f.mod_id > 0 && f.file_id > 0).map(|f| (f.mod_id, f.file_id)).collect();
            mods.push(NexusMod {
                name: name.to_string(),
                enabled,
                version: meta.version.clone(),
                mod_id: crate::nexus::meta_page_id(&meta),
                files,
            });
        }
        let (mut total, mut old_not, mut new_not) = (0, 0, 0);
        for e in std::fs::read_dir(inst.join("downloads")).unwrap().flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            if !is_archive_name(&file) {
                continue;
            }
            let meta = DownloadMeta::read_for(&e.path());
            if meta.as_ref().is_some_and(|m| m.removed) {
                continue;
            }
            total += 1;
            let m = meta.unwrap_or_default();
            let old = m.installed || by_file.contains(&file.to_lowercase());
            if old {
                continue;
            }
            old_not += 1;
            let (id, fid, ver) = archive_nexus(&file, &m);
            match installed_by_nexus(&mods, id, fid, ver.as_deref()) {
                Some(x) => println!("installed: {file} -> {} ({:?})", x.name, x.version),
                None => {
                    new_not += 1;
                    println!("not installed: {file} (id {id:?}, version {ver:?})");
                }
            }
        }
        println!("{total} archives; not installed by the old rule {old_not}, by the new rule {new_not}");
        assert!(new_not < old_not);
    }
}
