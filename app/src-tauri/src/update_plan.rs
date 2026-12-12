//! «Безопасное обновление», part 1 «Что изменится» (`planModUpdate`; design note
//! `docs\notes\safe-update-design.md`, contract block «Безопасное обновление» in `contract.ts`).
//!
//! Before an archive replaces an installed mod, the plan compares what the installer would put
//! into the mod folder with the folder now and says what changes for the build. Read-only, so it
//! works while MO2 or the game runs: the only thing written is the run folder
//! `<instance>\dxmod\staging\u-<run>` for the plugins and DLLs it must read out of the archive,
//! removed again at the end (success or error).
//!
//! - **Refused** (Russian): an unknown id, a separator, a row without a folder of its own (DLC,
//!   Creation Club, Unmanaged), a missing folder or archive, an archive with nothing to install,
//!   a FOMOD session of another archive or of an earlier profile.
//! - **FOMOD**: without the installer's finished session the plan has only `fomod: true` (risk
//!   «careful», the reason asks to pass the installer's steps first); with it, the files that
//!   session installs ([`Core::fomod_snapshot`]: the session stays for `installMod`; the files a
//!   solid 7z's session extracted are read where they are).
//! - **Files**: the new set is the installer's plan (the plain layout or the session), paths as in
//!   the mod folder; the current set is the folder's files without `meta.ini` (the recipe print's
//!   walk, [`crate::recipes::export::tree_files`]) and DXMod's `.dxmod*` leftovers. Equal sizes
//!   are told apart by the CRC-32 the archive lists (zip, 7z, RAR) — only then is the folder's
//!   file hashed; without a listed CRC a file on disk (a session's extraction, a plugin or DLL
//!   read anyway) is compared byte for byte, any other counts as the same.
//! - **Plugins** (`.esp/.esm/.esl` at the mod root) are read with the translation check's reader
//!   ([`doryx_insight::ru_radar::compare::shape`]): masters, the light flag (or `.esl`), own
//!   records by FormID; a copy that cannot be read (or has a format error) is not compared at
//!   all and gets the note «Не удалось прочитать плагин». `active`: the profile has it active from
//!   this mod; `mastersMissing`: masters of a plugin that is or will be active (an added one when
//!   the mod is on) that are neither base game masters, nor plugins of the update that will be
//!   active, nor active from another layer (present Creation Club plugins of `Skyrim.ccc` are
//!   primary, so active); a master the current version lacks already is a «careful» note, not
//!   the update's risk; `dependents`: active plugins of other mods that list it as a master.
//! - **Scripts**: `Scripts\*.pex` the mod has now and the update does not. **DLLs**:
//!   `SKSE\Plugins\*.dll` added / removed / changed; a new one is judged by the preflight's SKSE
//!   load rules against the build's runtime ([`doryx_insight::skse::load_verdict`]).
//! - **Your changes**: of the files the update replaces or leaves out, those the owner or a tool
//!   changed — against the old archive while `meta.ini` `installationFile` still names one
//!   («archive»: not in it = added, another size / CRC = edited; a FOMOD archive by path
//!   suffix), else written after the install («time»: after the mod card's time, else more than
//!   an hour after the folder appeared — the recipe export's rule), else none («unknown»).
//! - **Conflicts**: files only the new version has that other enabled mods provide too (the
//!   conflict index): won when this mod's priority is higher, else lost.
//! - **Rebuilds** (an enabled mod only): Pandora (behaviour patches, FNIS lists and graphs) and
//!   BodySlide (projects, shape data, groups, presets) by the preflight's file kinds; Synthesis
//!   when a changed plugin loads before an active `Synthesis.esp`; DynDOLOD / xLODGen when a
//!   changed plugin has exterior references / landscape and their output is on; TexGen when LOD
//!   assets change and its output is on («Автоперегенерация» design note §3.3).
//! - **Removed files** always get a reason (examples or their common folder); from a FOMOD session
//!   it adds that the installer's choices may differ from last time, and the options the mod's
//!   recorded FOMOD install ticked that the session has not are named
//!   ([`crate::recipes::fomod_choices`], read only). Half the mod's files or more (at least 20)
//!   going away is «risky»: «пропадёт большая часть мода». The archive the mod was installed from
//!   (that file, or the same name and size) in the same version gets an info line.
//! - **Risk**: «risky» — a plugin goes away while active or with dependents, a master the update
//!   makes missing, the light flag changes on a plugin with own records that is active or has
//!   dependents, records go from a plugin with dependents, a DLL that does not fit the game;
//!   «careful» — your changes, removed scripts, rebuilds, new masters, removed records, new
//!   conflicts, an unreadable plugin, a master missing already; else «safe». `midPlaythrough`: an
//!   active plugin goes away, loses records or changes its light flag while it has own records.
//! - A long run (big folders hashed) shows as the task «update-plan». The run folder is removed at
//!   the end; one left by a power cut is removed by the installer's staging cleanup an hour later
//!   ([`stale_run`]).

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use doryx_core::game::BASE_PRIMARY_PLUGINS;
use doryx_core::text::{cmp_fold, eq_fold, fold_case};
use doryx_core::vfs::{profile_origins, walk_options};
use doryx_core::{ConflictIndex, Instance, LoadedProfile, ModKind, OriginKind};
use doryx_install::archive::{self as arc, AnalyzeOptions, ArchiveSource, DownloadMeta, Layout};
use doryx_install::source::{DirSource, ModSource, SourceEntry, norm};
use doryx_insight::ru_radar::compare::{self, OWN, PluginShape};
use doryx_insight::ru_radar::text::num;
use doryx_insight::skse;
use rayon::prelude::*;
use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::events::TaskGuard;
use crate::install::{FomodSnapshotSource, STAGING_DIR, same_dir};
use crate::preflight::scan::{Kind, kinds_of};
use crate::recipes::fomod_choices;
use crate::recovery::instance_data_dir;
use crate::regen::model::RegenTool;
use crate::ru::{count, plural};
use crate::state::{Core, lock};

/// Task id of a long plan (shown in `tasks`).
pub const TASK_UPDATE_PLAN: &str = "update-plan";
/// Example paths of a file group.
const EXAMPLES: usize = 8;
/// Names in a reason before «и ещё N».
const NAMES: usize = 3;
/// Other mods named in `conflicts.mods`.
const CONFLICT_MODS: usize = 8;
/// A plan that runs longer than this shows as a task.
const TASK_AFTER: Duration = Duration::from_millis(400);
/// A file written this long after the mod card counts as changed after the install (the card is
/// written right after the files; its time has whole seconds).
const CARD_SLACK: Duration = Duration::from_secs(60);
/// Without a card: a file written more than an hour after the folder appeared (the recipe
/// export's «edited» rule; an extraction takes a while).
const FOLDER_SLACK: Duration = Duration::from_secs(3600);
/// Refusal of a FOMOD archive without a session.
pub const FOMOD_FIRST: &str = "Сначала пройдите шаги установщика — от выбранных вариантов зависит, что изменится";

/// Tests: the task shows at once (no waiting for [`TASK_AFTER`]).
#[cfg(test)]
pub(crate) static TASK_AT_ONCE: AtomicBool = AtomicBool::new(false);

fn task_at_once() -> bool {
    #[cfg(test)]
    {
        TASK_AT_ONCE.load(Ordering::Relaxed)
    }
    #[cfg(not(test))]
    {
        false
    }
}

// ------------------------------------------------------------------------- contract types

/// `UpdateRisk`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateRisk {
    Safe,
    Careful,
    Risky,
}

/// `UpdateFileGroup`: up to [`EXAMPLES`] paths (relative to the mod folder, `/`) and the count.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UpdateFileGroup {
    pub count: usize,
    pub examples: Vec<String>,
}

/// `UpdatePluginChange.change`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileChange {
    Removed,
    Changed,
    Added,
    Same,
}

/// `UpdatePluginChange.light`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LightChange {
    pub from: bool,
    pub to: bool,
}

/// `UpdatePluginChange`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePluginChange {
    pub name: String,
    pub change: FileChange,
    pub active: bool,
    pub masters_added: Vec<String>,
    pub masters_missing: Vec<String>,
    pub masters_removed: Vec<String>,
    pub light: Option<LightChange>,
    pub records_added: usize,
    pub records_removed: usize,
    pub dependents: Vec<String>,
}

/// `UpdateDllChange`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDllChange {
    pub name: String,
    /// Never `same`.
    pub change: FileChange,
    pub problem: Option<String>,
}

/// `ModUpdatePlan.files`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UpdateFiles {
    pub added: UpdateFileGroup,
    pub removed: UpdateFileGroup,
    pub changed: UpdateFileGroup,
    pub same: usize,
}

/// `ModUpdatePlan.yourChangesBasis`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangesBasis {
    Archive,
    Time,
    Unknown,
}

/// `ModUpdatePlan.conflicts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UpdateConflicts {
    pub wins: usize,
    pub loses: usize,
    pub mods: Vec<String>,
}

/// `ModUpdatePlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModUpdatePlan {
    pub mod_id: u32,
    pub mod_name: String,
    pub archive: String,
    pub fomod: bool,
    pub fomod_session: Option<String>,
    pub version_from: Option<String>,
    pub version_to: Option<String>,
    pub risk: UpdateRisk,
    pub verdict: String,
    pub reasons: Vec<String>,
    pub files: UpdateFiles,
    pub plugins: Vec<UpdatePluginChange>,
    pub scripts_removed: UpdateFileGroup,
    pub dlls: Vec<UpdateDllChange>,
    pub your_changes: UpdateFileGroup,
    pub your_changes_basis: ChangesBasis,
    pub conflicts: UpdateConflicts,
    pub regen: Vec<RegenTool>,
    pub mid_playthrough: bool,
}

// ------------------------------------------------------------------------------ helpers

/// A plugin at the mod root (folded path).
fn is_plugin(folded: &str) -> bool {
    !folded.contains('/') && (folded.ends_with(".esp") || folded.ends_with(".esm") || folded.ends_with(".esl"))
}

/// `SKSE\Plugins\*.dll` (folded path).
fn is_dll(folded: &str) -> bool {
    folded.starts_with("skse/plugins/") && folded.matches('/').count() == 2 && folded.ends_with(".dll")
}

/// `Scripts\*.pex` (folded path).
fn is_script(folded: &str) -> bool {
    folded.starts_with("scripts/") && folded.matches('/').count() == 1 && folded.ends_with(".pex")
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Plugins first, then DLLs and scripts, then the rest; by name.
fn example_rank(path: &str) -> u8 {
    let f = norm(path);
    if is_plugin(&f) {
        0
    } else if is_dll(&f) || is_script(&f) {
        1
    } else {
        2
    }
}

fn group(mut paths: Vec<String>) -> UpdateFileGroup {
    let count = paths.len();
    paths.sort_by(|a, b| example_rank(a).cmp(&example_rank(b)).then_with(|| cmp_fold(a, b)));
    paths.truncate(EXAMPLES);
    UpdateFileGroup { count, examples: paths }
}

/// `«A», «B», «C» и ещё N`.
pub(crate) fn quoted(names: &[String]) -> String {
    quoted_of(names, names.len())
}

/// [`quoted`] of the first names of `total` (the rest counted in «и ещё N»).
fn quoted_of(names: &[String], total: usize) -> String {
    let mut s = names
        .iter()
        .take(NAMES)
        .map(|n| format!("«{n}»"))
        .collect::<Vec<_>>()
        .join(", ");
    let shown = names.len().min(NAMES);
    if total > shown {
        s.push_str(&format!(" и ещё {}", num((total - shown) as u64)));
    }
    s
}

/// `A`, `A и B`, `A, B и C`.
fn and_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} и {last}", rest.join(", ")),
    }
}

fn read_full(f: &mut std::fs::File, buf: &mut [u8]) -> usize {
    let mut got = 0;
    while got < buf.len() {
        match f.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    got
}

/// CRC-32 of a file (`None` when it cannot be read).
fn file_crc(path: &Path) -> Option<u32> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut crc = flate2::Crc::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            return Some(crc.sum());
        }
        crc.update(&buf[..n]);
    }
}

/// Two files hold the same bytes (an unreadable one never does).
fn same_bytes(a: &Path, b: &Path) -> bool {
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let (Ok(ma), Ok(mb)) = (fa.metadata(), fb.metadata()) else {
        return false;
    };
    if ma.len() != mb.len() {
        return false;
    }
    let mut ba = vec![0u8; 1 << 20];
    let mut bb = vec![0u8; 1 << 20];
    loop {
        let n = read_full(&mut fa, &mut ba);
        let m = read_full(&mut fb, &mut bb);
        if n != m || ba[..n] != bb[..m] {
            return false;
        }
        if n == 0 {
            return true;
        }
    }
}

/// Own records (not overrides) of a plugin, by object id.
fn own_records(shape: &PluginShape) -> HashSet<u32> {
    shape.records.iter().filter(|r| r.master == OWN).map(|r| r.id).collect()
}

/// Names of `a` not in `b` (case-insensitive), in `a`'s order.
fn missing_from(a: &[String], b: &[String]) -> Vec<String> {
    a.iter().filter(|x| !b.iter().any(|y| eq_fold(x, y))).cloned().collect()
}

/// The archive an `installationFile` value names: an absolute path, else relative to the
/// downloads folder, else its file name in the downloads folder.
fn old_archive_path(value: &str, downloads: &Path) -> Option<PathBuf> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    let p = PathBuf::from(v);
    if p.is_absolute() {
        if p.is_file() {
            return Some(p);
        }
    } else if downloads.join(v).is_file() {
        return Some(downloads.join(v));
    }
    let by_name = downloads.join(file_name(v));
    by_name.is_file().then_some(by_name)
}

/// The options `before` had ticked that `now` has not in the same step and group (by name,
/// case-insensitive), each once, in `before`'s order.
fn lost_options(before: &[fomod_choices::FomodStepChoice], now: &[fomod_choices::FomodStepChoice]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for b in before {
        let picked = |o: &str| {
            now.iter()
                .filter(|n| eq_fold(&n.step, &b.step) && eq_fold(&n.group, &b.group))
                .any(|n| n.options.iter().any(|x| eq_fold(x, o)))
        };
        for o in &b.options {
            if !picked(o) && !out.iter().any(|x| eq_fold(x, o)) {
                out.push(o.clone());
            }
        }
    }
    out
}

/// `versionTo`: the download's `.meta`, the FOMOD installer's info, the archive name.
pub(crate) fn version_to(file: &str, download: Option<&DownloadMeta>, module: Option<&str>) -> Option<String> {
    let usable = |v: &String| !v.trim().is_empty();
    download
        .and_then(|d| d.version.clone())
        .filter(usable)
        .or_else(|| module.map(str::to_string).filter(usable))
        .or_else(|| arc::layout::parse_archive_name(file).2.filter(usable))
}

/// A run folder `u-*` this old is a leftover (a power cut during a plan): the installer's staging
/// cleanup removes it ([`stale_run`]).
pub(crate) const STALE_RUN: Duration = Duration::from_secs(3600);

/// Names of the run folders plans of this process are using now.
static LIVE_RUNS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The run folder of one plan: known as live while it exists, removed on drop (also on errors).
pub(crate) struct RunDir(PathBuf);

impl RunDir {
    pub(crate) fn new(path: PathBuf) -> RunDir {
        if let Some(n) = path.file_name() {
            lock(&LIVE_RUNS).push(n.to_string_lossy().into_owned());
        }
        RunDir(path)
    }
}

impl Drop for RunDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        if let Some(n) = self.0.file_name() {
            let n = n.to_string_lossy();
            let mut live = lock(&LIVE_RUNS);
            if let Some(i) = live.iter().position(|x| x.eq_ignore_ascii_case(&n)) {
                live.remove(i);
            }
        }
    }
}

/// A `u-*` folder of `<instance>\dxmod\staging` (`name` as listed) that no plan of this process
/// uses and that appeared [`STALE_RUN`] ago or earlier.
pub(crate) fn stale_run(path: &Path, name: &str) -> bool {
    if !name.starts_with("u-") || lock(&LIVE_RUNS).iter().any(|x| x.eq_ignore_ascii_case(name)) {
        return false;
    }
    let Ok(m) = std::fs::symlink_metadata(path) else { return false };
    m.is_dir()
        && m.created()
            .or_else(|_| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= STALE_RUN)
}

static RUNS: AtomicU64 = AtomicU64::new(0);

/// The task of a long plan, started only once the plan takes a while.
struct Progress<'a> {
    core: &'a Core,
    start: Instant,
    task: Mutex<Option<TaskGuard<'a>>>,
    done: AtomicU64,
    total: AtomicU64,
}

impl<'a> Progress<'a> {
    fn new(core: &'a Core) -> Self {
        Progress {
            core,
            start: Instant::now(),
            task: Mutex::new(None),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
        }
    }

    /// A new stage: its own byte total (0 = progress unknown).
    fn stage(&self, total: u64, detail: &str) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
        self.tick(detail);
    }

    fn add(&self, bytes: u64, detail: &str) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
        self.tick(detail);
    }

    fn tick(&self, detail: &str) {
        if !task_at_once() && self.start.elapsed() < TASK_AFTER {
            return;
        }
        let mut t = lock(&self.task);
        let g = t.get_or_insert_with(|| self.core.events.task(TASK_UPDATE_PLAN, "Что изменится при обновлении"));
        let total = self.total.load(Ordering::Relaxed);
        let done = self.done.load(Ordering::Relaxed);
        g.progress((total > 0).then(|| done as f64 / total as f64), Some(detail.to_string()));
    }
}

// --------------------------------------------------------------------------- the inputs

/// A file the update installs.
struct NewFile {
    /// Path inside the mod folder as planned (`/`).
    dest: String,
    folded: String,
    /// Path in the archive (or the session's extraction).
    source: String,
    size: u64,
    crc: Option<u32>,
    /// Its bytes on disk: a FOMOD session's extraction, or the run folder once extracted.
    local: Option<PathBuf>,
}

/// A file of the mod folder now.
struct CurFile {
    /// Path inside the mod folder (`/`).
    rel: String,
    folded: String,
    abs: PathBuf,
    size: u64,
}

/// One mod of the profile.
struct ModBrief {
    name: String,
    display: String,
    priority: u32,
    enabled: bool,
}

/// One plugin of the profile's list.
struct PluginRow {
    name: String,
    active: bool,
    /// The providing origin's name (mod name, `Data`, `Overwrite`).
    origin: String,
    masters: Vec<String>,
    priority: u32,
}

/// What the plan needs of the session.
struct Ctx {
    session: u64,
    generation: u64,
    instance: Arc<Instance>,
    name: String,
    dir: PathBuf,
    enabled: bool,
    priority: u32,
    version: Option<String>,
    installation_file: Option<String>,
    mods: Vec<ModBrief>,
    plugins: Vec<PluginRow>,
    index: Option<Arc<ConflictIndex>>,
    /// The profile, only when there is no conflict index yet (it is built from it).
    profile: Option<LoadedProfile>,
}

/// Where the new files are listed.
enum Listing {
    Archive(Arc<ArchiveSource>),
    Dir(Arc<DirSource>),
}

impl Listing {
    fn files(&self) -> &[SourceEntry] {
        match self {
            Listing::Archive(a) => a.files(),
            Listing::Dir(d) => d.files(),
        }
    }

    fn crc(&self, source: &str) -> Option<u32> {
        match self {
            Listing::Archive(a) => a.crc32(source),
            Listing::Dir(_) => None,
        }
    }

    fn local(&self, source: &str) -> Option<PathBuf> {
        match self {
            Listing::Archive(_) => None,
            Listing::Dir(d) => Some(d.root().join(source.replace('/', "\\"))),
        }
    }
}

/// The old archive's files for «your changes».
enum OldFiles {
    /// A plain layout: mod-folder path (folded) → (size, CRC).
    Plain(HashMap<String, (u64, Option<u32>)>),
    /// A FOMOD installer: every file (folded path, size, CRC) by its folded file name.
    Fomod(HashMap<String, Vec<(String, u64, Option<u32>)>>),
}

fn read_old_archive(path: &Path) -> Option<OldFiles> {
    let src = ArchiveSource::open(path).ok()?;
    let analysis = arc::analyze(
        &src,
        path,
        DownloadMeta::read_for(path).as_ref(),
        &[],
        AnalyzeOptions { cheap_reads: src.random_access() },
    );
    // A BAIN archive: any of its files (the packages chosen then are not known for sure).
    if matches!(analysis.layout, Layout::Fomod | Layout::Bain) {
        let mut by_name: HashMap<String, Vec<(String, u64, Option<u32>)>> = HashMap::new();
        for e in src.files() {
            let f = norm(&e.path);
            by_name
                .entry(file_name(&f).to_string())
                .or_default()
                .push((f.clone(), e.size, src.crc32(&e.path)));
        }
        return Some(OldFiles::Fomod(by_name));
    }
    let sizes: HashMap<String, u64> = src.files().iter().map(|e| (norm(&e.path), e.size)).collect();
    let plan = arc::simple_plan(&src, &analysis);
    Some(OldFiles::Plain(
        plan.resolved()
            .into_iter()
            .map(|f| {
                let size = sizes.get(&norm(&f.source)).copied().unwrap_or(0);
                (norm(&f.dest), (size, src.crc32(&f.source)))
            })
            .collect(),
    ))
}

// ----------------------------------------------------------------------------- findings

/// One plugin as the plan judged it, with the facts the risk needs.
struct PluginFact {
    change: UpdatePluginChange,
    /// A removed plugin no other layer provides.
    gone: bool,
    /// A copy (old or new) could not be read: its masters, light flag and records are not
    /// compared.
    unreadable: bool,
    /// Own records of the current version (0 when there is none or it was not read).
    own_old: usize,
    /// Of `masters_missing`, those the current version needs too and the build lacks already.
    missing_before: Vec<String>,
    /// Old / new copy on disk (for the rebuild checks).
    old: Option<PathBuf>,
    new: Option<PathBuf>,
}

/// Everything the risk, reasons and verdict are made of.
struct Findings<'a> {
    plugins: &'a [PluginFact],
    dlls: &'a [UpdateDllChange],
    scripts_removed: &'a UpdateFileGroup,
    your_changes: &'a UpdateFileGroup,
    basis: ChangesBasis,
    conflicts: &'a UpdateConflicts,
    regen: &'a [RegenTool],
    files: &'a UpdateFiles,
    /// Files of the mod folder now (`meta.ini` not counted).
    cur_files: usize,
    /// The folder all removed files are in (`/`), when they share one.
    removed_folder: Option<String>,
    /// The plan was made with a FOMOD session.
    fomod: bool,
    /// Options the mod's recorded FOMOD install had that the session has not.
    lost_choices: &'a [String],
    /// The archive is the one the mod was installed from, in the same version.
    same_archive: bool,
}

/// Removed files at or above this share of the mod's files (and at least [`MOST_FILES`]):
/// «пропадёт большая часть мода», risky.
const MOST_SHARE: f64 = 0.5;
const MOST_FILES: usize = 20;

/// The folder (`/`, as spelled in the first path) every path of `paths` is in; `None` when they
/// share none.
fn common_folder(paths: &[String]) -> Option<String> {
    let first = paths.first()?;
    let parts: Vec<&str> = first.split('/').collect();
    let mut n = parts.len().saturating_sub(1);
    for p in &paths[1..] {
        let other: Vec<&str> = p.split('/').collect();
        let same = parts
            .iter()
            .zip(&other[..other.len().saturating_sub(1)])
            .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
            .count();
        n = n.min(same);
        if n == 0 {
            return None;
        }
    }
    (n > 0).then(|| parts[..n].join("/"))
}

/// (risk, verdict, reasons, midPlaythrough).
fn judge(f: &Findings<'_>) -> (UpdateRisk, String, Vec<String>, bool) {
    let mut risky: Vec<String> = Vec::new();
    let mut careful: Vec<String> = Vec::new();
    let mut risky_short: Vec<String> = Vec::new();
    let mut info: Vec<String> = Vec::new();
    let mut careful_short: Vec<String> = Vec::new();
    fn short(list: &mut Vec<String>, s: &str) {
        if !list.iter().any(|x| x == s) {
            list.push(s.to_string());
        }
    }
    let mut mid = false;
    let mut regen_short = None;
    // Files that go away: most of the mod is risky, any is worth a word.
    let removed = f.files.removed.count;
    if removed > 0 {
        let n = removed;
        let mut line = format!(
            "{} {} {}, {} сейчас есть в папке мода",
            plural(n, ["Пропадёт", "Пропадут", "Пропадут"]),
            num(n as u64),
            plural(n, ["файл", "файла", "файлов"]),
            plural(n, ["который", "которые", "которые"])
        );
        match &f.removed_folder {
            Some(dir) if n > NAMES => line.push_str(&format!(" (все в папке «{dir}»)")),
            _ => line.push_str(&format!(" ({})", quoted_of(&f.files.removed.examples, n))),
        }
        if f.fomod {
            line.push_str(
                " — похоже, в установщике выбраны не те варианты, что в прошлый раз: вернитесь к шагам и отметьте прежние, если не убирали их намеренно",
            );
        }
        let most = n >= MOST_FILES && f.cur_files > 0 && n as f64 >= f.cur_files as f64 * MOST_SHARE;
        if most {
            risky.push(line);
            short(
                &mut risky_short,
                &format!("пропадёт большая часть мода — {} из {} файлов", num(n as u64), num(f.cur_files as u64)),
            );
        } else {
            careful.push(line);
            careful_short.push(format!("{} {}", plural(n, ["пропадёт", "пропадут", "пропадут"]), count(n, ["файл", "файла", "файлов"])));
        }
    }
    if !f.lost_choices.is_empty() {
        careful.push(format!("В прошлый раз было отмечено: {} — сейчас нет", quoted(f.lost_choices)));
        careful_short.push("в установщике отмечено не то, что в прошлый раз".into());
    }
    // Plugins that go away.
    for p in f.plugins.iter().filter(|p| p.change.change == FileChange::Removed && p.gone) {
        let c = &p.change;
        let n = c.dependents.len();
        if n > 0 {
            risky.push(if n == 1 {
                format!(
                    "Пропадает плагин «{}» — от него зависит «{}» другого мода: игра не запустится, пока тот включён",
                    c.name, c.dependents[0]
                )
            } else {
                format!(
                    "Пропадает плагин «{}» — от него зависят {} других модов: {} — игра не запустится, пока они включены",
                    c.name,
                    count(n, ["плагин", "плагина", "плагинов"]),
                    quoted(&c.dependents)
                )
            });
            short(&mut risky_short, "пропадает плагин");
        } else if c.active {
            risky.push(format!(
                "Пропадает включённый плагин «{}» — то, что он добавил в игру, пропадёт из сохранений",
                c.name
            ));
            short(&mut risky_short, "пропадает плагин");
        }
        mid |= c.active;
    }
    // Masters the game will not find because of the update (one the build lacks already is a
    // note below).
    for p in f.plugins {
        let c = &p.change;
        let missing = missing_from(&c.masters_missing, &p.missing_before);
        if missing.is_empty() {
            continue;
        }
        risky.push(if missing.len() == 1 {
            format!(
                "Плагину «{}» нужен «{}», а его нет среди включённых: игра не запустится",
                c.name, missing[0]
            )
        } else {
            format!(
                "Плагину «{}» нужны {} — их нет среди включённых: игра не запустится",
                c.name,
                quoted(&missing)
            )
        });
        short(&mut risky_short, "нет нужного мастера");
    }
    // The light flag: the plugin's own records get other FormIDs in the game (a light plugin's
    // are numbered in the shared FE slot). A patch without own records loses nothing.
    for p in f.plugins.iter().filter(|p| p.own_old > 0) {
        let c = &p.change;
        let Some(l) = c.light else { continue };
        let (what, slot) = if l.to {
            ("становится лёгким (ESL)", "получат номера в общем слоте лёгких плагинов (FE)")
        } else {
            ("перестаёт быть лёгким (ESL)", "получат номера в отдельном слоте вместо общего слота лёгких плагинов (FE)")
        };
        if !c.dependents.is_empty() {
            risky.push(format!(
                "Плагин «{}» {what}: его собственные записи ({}) {slot} — сохранения и патчи других модов ({}), которые используют эти записи, сломаются",
                c.name,
                p.own_old,
                quoted(&c.dependents)
            ));
            short(&mut risky_short, "меняется флаг ESL");
        } else if c.active {
            risky.push(format!(
                "Плагин «{}» {what}: его собственные записи ({}) {slot} — сохранения, которые используют эти записи, сломаются",
                c.name, p.own_old
            ));
            short(&mut risky_short, "меняется флаг ESL");
        }
        mid |= c.active;
    }
    // Records that go away.
    for c in f.plugins.iter().map(|p| &p.change).filter(|c| c.change == FileChange::Changed && c.records_removed > 0) {
        let records = count(c.records_removed, ["запись", "записи", "записей"]);
        let verb = plural(c.records_removed, ["пропадает", "пропадают", "пропадают"]);
        if !c.dependents.is_empty() {
            risky.push(format!(
                "Из «{}» {verb} {records} — на плагин опираются {}: эти патчи могут сломаться",
                c.name,
                quoted(&c.dependents)
            ));
            short(&mut risky_short, "пропадают записи, на которые опираются патчи");
        } else if c.active {
            careful.push(format!(
                "Из «{}» {verb} {records} — сохранения, где {}, {} потеряют",
                c.name,
                plural(c.records_removed, ["она использована", "они использованы", "они использованы"]),
                plural(c.records_removed, ["её", "их", "их"])
            ));
            careful_short.push("пропадают записи".into());
        } else {
            careful.push(format!("Из «{}» {verb} {records} (плагин сейчас выключен)", c.name));
            careful_short.push("пропадают записи".into());
        }
        mid |= c.active;
    }
    // DLLs that do not fit the game.
    for d in f.dlls {
        if let Some(p) = &d.problem {
            risky.push(format!("Новая «{}»: {p}", d.name));
            short(&mut risky_short, "DLL не подходит к игре");
        }
    }
    // Plugins that could not be read.
    for p in f.plugins.iter().filter(|p| p.unreadable) {
        careful.push(format!("Не удалось прочитать плагин «{}» — проверьте его вручную", p.change.name));
        careful_short.push("плагин не прочитан".into());
    }
    // Masters the build lacks already (not the update's doing).
    for p in f.plugins.iter().filter(|p| !p.missing_before.is_empty()) {
        let m = &p.missing_before;
        careful.push(if m.len() == 1 {
            format!(
                "Плагину «{}» уже сейчас не хватает мастера «{}» — это не из-за обновления",
                p.change.name, m[0]
            )
        } else {
            format!(
                "Плагину «{}» уже сейчас не хватает мастеров {} — это не из-за обновления",
                p.change.name,
                quoted(m)
            )
        });
        careful_short.push("уже сейчас не хватает мастера".into());
    }
    // New masters the build has.
    for c in f.plugins.iter().map(|p| &p.change) {
        let present: Vec<String> = missing_from(&c.masters_added, &c.masters_missing);
        if present.is_empty() {
            continue;
        }
        careful.push(if present.len() == 1 {
            format!("Плагину «{}» теперь нужен «{}»", c.name, present[0])
        } else {
            format!("Плагину «{}» теперь нужны {}", c.name, quoted(&present))
        });
        careful_short.push("новые мастера".into());
    }
    if f.scripts_removed.count > 0 {
        let n = f.scripts_removed.count;
        let names: Vec<String> = f.scripts_removed.examples.iter().map(|p| file_name(p).to_string()).collect();
        careful.push(format!(
            "Из мода {} {}: {} — {} данные останутся в сохранениях",
            plural(n, ["пропадает", "пропадают", "пропадают"]),
            count(n, ["скрипт", "скрипта", "скриптов"]),
            quoted_of(&names, n),
            plural(n, ["его", "их", "их"])
        ));
        careful_short.push("пропадают скрипты".into());
    }
    if f.your_changes.count > 0 {
        let n = f.your_changes.count;
        let names = &f.your_changes.examples;
        careful.push(match f.basis {
            ChangesBasis::Archive => format!(
                "Ваши изменения в {} ({}) заменятся — прежняя папка останется в dxmod\\replaced",
                count(n, ["файле", "файлах", "файлах"]),
                quoted_of(names, n)
            ),
            _ => format!(
                "Похоже на ваши изменения: после установки {} {} ({}) — замена {} уберёт, прежняя папка останется в dxmod\\replaced",
                plural(n, ["менялся", "менялись", "менялись"]),
                count(n, ["файл", "файла", "файлов"]),
                quoted_of(names, n),
                plural(n, ["его", "их", "их"])
            ),
        });
        careful_short.push("ваши изменения заменятся".into());
    }
    let c = f.conflicts;
    if c.wins + c.loses > 0 {
        let files = |n: usize| count(n, ["файле", "файлах", "файлах"]);
        let how = match (c.wins, c.loses) {
            (w, 0) => format!("в {} возьмётся версия этого мода", files(w)),
            (0, l) => format!("в {} возьмётся версия других модов", files(l)),
            (w, l) => format!("в {} возьмётся версия этого мода, в {} — других модов", files(w), files(l)),
        };
        careful.push(format!("Новые файлы есть и в других модах ({}): {how}", quoted(&c.mods)));
        careful_short.push("новые конфликты".into());
    }
    if !f.regen.is_empty() {
        let tools: Vec<&str> = f.regen.iter().map(|t| t.short()).collect();
        let list = and_list(&tools);
        careful.push(format!("После обновления стоит пересобрать {list}"));
        regen_short = Some(format!("стоит пересобрать {list}"));
    }
    if f.same_archive {
        info.push("Это тот же архив, из которого мод уже установлен".into());
    }
    let risk = if !risky.is_empty() {
        UpdateRisk::Risky
    } else if !careful.is_empty() {
        UpdateRisk::Careful
    } else {
        UpdateRisk::Safe
    };
    let verdict = match risk {
        UpdateRisk::Risky => format!(
            "{}: {}",
            if mid { "Опасно посреди прохождения" } else { "Опасно" },
            risky_short.join(", ")
        ),
        UpdateRisk::Careful => {
            let mut parts: Vec<String> = Vec::new();
            for s in regen_short.into_iter().chain(careful_short) {
                if !parts.contains(&s) {
                    parts.push(s);
                }
            }
            format!("Обновление с оговорками: {}", parts.join(", "))
        }
        UpdateRisk::Safe => safe_verdict(f.files, f.plugins),
    };
    let mut reasons = risky;
    reasons.extend(careful);
    reasons.extend(info);
    (risk, verdict, reasons, mid)
}

/// «Обычное обновление: 12 файлов изменятся, плагины те же».
fn safe_verdict(files: &UpdateFiles, plugins: &[PluginFact]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let n = files.changed.count;
    if n > 0 {
        parts.push(format!(
            "{} {}",
            count(n, ["файл", "файла", "файлов"]),
            plural(n, ["изменится", "изменятся", "изменятся"])
        ));
    }
    let n = files.added.count;
    if n > 0 {
        parts.push(format!(
            "{} {}",
            count(n, ["файл", "файла", "файлов"]),
            plural(n, ["добавится", "добавятся", "добавятся"])
        ));
    }
    let n = files.removed.count;
    if n > 0 {
        parts.push(format!(
            "{} {}",
            count(n, ["файл", "файла", "файлов"]),
            plural(n, ["пропадёт", "пропадут", "пропадут"])
        ));
    }
    if parts.is_empty() {
        return "Ничего не изменится: в обновлении те же файлы, что в папке мода".into();
    }
    if !plugins.is_empty() {
        parts.push(if plugins.iter().all(|p| p.change.change == FileChange::Same) {
            "плагины те же".into()
        } else {
            "плагины без опасных изменений".into()
        });
    }
    format!("Обычное обновление: {}", parts.join(", "))
}

/// An xLODGen output mod by its lower-case name («xLODGen Output», «Seasonal SSE_LodGen»), never
/// its resource mods («xLODGen Resource SSE», «Terrain LOD Redone») nor TexGen's output.
fn xlodgen_output(l: &str) -> bool {
    !l.contains("resource") && !l.contains("texgen") && (l.contains("lodgen") || (l.contains("terrain lod") && l.contains("output")))
}

// --------------------------------------------------------------------------------- Core

impl Core {
    /// The mod `mod_id` and the build facts the plan needs (refusals in Russian).
    fn update_ctx(&self, mod_id: u32) -> AppResult<Ctx> {
        self.with_session(|s| {
            let gone = || AppError::new(crate::uninstall::GONE);
            let name = s.ids.name(mod_id).ok_or_else(gone)?;
            let m = s.profile.mods.iter().find(|m| m.name == name).ok_or_else(gone)?;
            if m.is_separator || m.kind == ModKind::Separator {
                return Err(AppError::new("Это раздел, а не мод: обновлять в нём нечего."));
            }
            let no_folder = || {
                AppError::new(format!(
                    "У «{}» нет своей папки в mods (это файл игры — DLC, Creation Club или плагин в папке Data): \
                     сравнивать обновление не с чем.",
                    m.display_name
                ))
            };
            if m.kind == ModKind::Foreign {
                return Err(no_folder());
            }
            let dir = m.path.clone().ok_or_else(no_folder)?;
            if !dir.is_dir() {
                return Err(AppError::new(format!("Папка мода «{}» не найдена: {}", m.name, dir.display())));
            }
            let meta = m.meta.as_ref();
            Ok(Ctx {
                session: s.id,
                generation: s.generation,
                instance: s.instance.clone(),
                name: m.name.clone(),
                dir,
                enabled: m.enabled,
                priority: m.priority,
                version: meta.and_then(|x| x.version.clone()).filter(|v| !v.trim().is_empty()),
                installation_file: meta.and_then(|x| x.installation_file.clone()),
                mods: s
                    .profile
                    .mods
                    .iter()
                    .filter(|x| !x.is_separator)
                    .map(|x| ModBrief {
                        name: x.name.clone(),
                        display: x.display_name.clone(),
                        priority: x.priority,
                        enabled: x.enabled,
                    })
                    .collect(),
                plugins: s
                    .plugins
                    .plugins
                    .iter()
                    .map(|p| PluginRow {
                        name: p.name.clone(),
                        active: p.active,
                        origin: p.origin_name.clone(),
                        masters: p.masters.clone(),
                        priority: p.priority,
                    })
                    .collect(),
                index: s.index.clone(),
                profile: s.index.is_none().then(|| s.profile.clone()),
            })
        })
    }

    /// `planModUpdate`: what replacing mod `mod_id` with `archive` changes (read-only; see the
    /// module docs). `fomod_session`: the installer's finished session of this archive.
    pub fn plan_mod_update(&self, archive: &str, mod_id: u32, fomod_session: Option<&str>) -> AppResult<ModUpdatePlan> {
        self.plan_mod_update_bain(archive, mod_id, fomod_session, None)
    }

    /// [`Core::plan_mod_update`] with the chosen packages of a BAIN archive (MO2 parity part 3
    /// stage 2): `None` = the default choice (the packages of the mod's last BAIN install, else
    /// those starting with `00`). Ignored for other archives.
    pub fn plan_mod_update_bain(
        &self,
        archive: &str,
        mod_id: u32,
        fomod_session: Option<&str>,
        bain_packages: Option<&[String]>,
    ) -> AppResult<ModUpdatePlan> {
        self.wait_ready();
        let mut ctx = self.update_ctx(mod_id)?;
        let archive = PathBuf::from(archive.trim());
        if !archive.is_file() {
            return Err(AppError::new(format!("Архив не найден: {}", archive.display())));
        }
        let sid = fomod_session.map(str::trim).filter(|s| !s.is_empty());
        let snapshot = match sid {
            Some(sid) => {
                let snap = self.fomod_snapshot(sid)?;
                if snap.core_session != ctx.session {
                    return Err(AppError::new(
                        "Профиль сменился после запуска установщика FOMOD. Начните установку заново.",
                    ));
                }
                if !same_dir(&snap.archive, &archive) {
                    return Err(AppError::new(
                        "Установщик FOMOD открыт для другого архива — пройдите его заново для этого обновления.",
                    ));
                }
                Some(snap)
            }
            None => None,
        };
        let progress = Progress::new(self);
        progress.stage(0, "Читаю архив");
        let download = DownloadMeta::read_for(&archive);
        let file = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let version_to = version_to(
            &file,
            download.as_ref(),
            snapshot.as_ref().and_then(|s| s.module_version.as_deref()),
        );
        let mut plan = ModUpdatePlan {
            mod_id,
            mod_name: ctx.name.clone(),
            archive: archive.display().to_string(),
            fomod: snapshot.is_some(),
            fomod_session: sid.filter(|_| snapshot.is_some()).map(str::to_string),
            version_from: ctx.version.clone(),
            version_to,
            risk: UpdateRisk::Safe,
            verdict: String::new(),
            reasons: Vec::new(),
            files: UpdateFiles::default(),
            plugins: Vec::new(),
            scripts_removed: UpdateFileGroup::default(),
            dlls: Vec::new(),
            your_changes: UpdateFileGroup::default(),
            your_changes_basis: ChangesBasis::Unknown,
            conflicts: UpdateConflicts::default(),
            regen: Vec::new(),
            mid_playthrough: false,
        };

        // The new files: the session's plan, or the plain layout's.
        let (install_plan, listing) = match &snapshot {
            Some(snap) => (
                snap.plan.clone(),
                match &snap.source {
                    FomodSnapshotSource::Archive(a) => Listing::Archive(a.clone()),
                    FomodSnapshotSource::Dir(d) => Listing::Dir(d.clone()),
                },
            ),
            None => {
                let src = ArchiveSource::open(&archive).map_err(AppError::new)?;
                let mut analysis = arc::analyze(
                    &src,
                    &archive,
                    download.as_ref(),
                    &[],
                    AnalyzeOptions { cheap_reads: src.random_access() },
                );
                if analysis.layout == Layout::Fomod {
                    plan.fomod = true;
                    plan.risk = UpdateRisk::Careful;
                    plan.verdict = FOMOD_FIRST.into();
                    plan.reasons = vec![
                        "Это установщик FOMOD: какие файлы и плагины он поставит, решают выбранные варианты".into(),
                    ];
                    return Ok(plan);
                }
                let install_plan = if analysis.layout == Layout::Bain {
                    let chosen = match bain_packages {
                        Some(list) => crate::install::bain::chosen(
                            analysis.bain.as_ref().ok_or_else(|| AppError::new(crate::install::bain::NONE_CHOSEN))?,
                            Some(list),
                        )?,
                        None => self.bain_defaults(&src, &mut analysis, &ctx.name)?,
                    };
                    if chosen.is_empty() {
                        return Err(AppError::new(crate::install::bain::NONE_CHOSEN));
                    }
                    arc::bain_plan(&src, &chosen)
                } else {
                    arc::simple_plan(&src, &analysis)
                };
                (install_plan, Listing::Archive(Arc::new(src)))
            }
        };
        let sizes: HashMap<String, u64> = listing.files().iter().map(|e| (norm(&e.path), e.size)).collect();
        let mut new_files: Vec<NewFile> = Vec::new();
        for f in install_plan.resolved() {
            let folded = norm(&f.dest);
            if folded.is_empty() || folded == "meta.ini" {
                continue;
            }
            new_files.push(NewFile {
                dest: f.dest.replace('\\', "/").trim_matches('/').to_string(),
                folded,
                source: f.source.clone(),
                size: sizes.get(&norm(&f.source)).copied().unwrap_or(0),
                crc: listing.crc(&f.source),
                local: listing.local(&f.source),
            });
        }
        if new_files.is_empty() {
            return Err(AppError::new("В архиве нет файлов для установки."));
        }

        // The folder now.
        progress.stage(0, "Читаю папку мода");
        let cur: Vec<CurFile> = crate::recipes::export::tree_files(&ctx.dir, true)
            .map_err(AppError::new)?
            .into_iter()
            .filter(|(rel, _, _)| !file_name(rel).to_ascii_lowercase().starts_with(".dxmod"))
            .map(|(rel, abs, size)| CurFile { folded: norm(&rel), rel, abs, size })
            .collect();
        let cur_by: HashMap<&str, usize> = cur.iter().enumerate().map(|(i, c)| (c.folded.as_str(), i)).collect();
        let matched: Vec<Option<usize>> = new_files.iter().map(|n| cur_by.get(n.folded.as_str()).copied()).collect();

        // Equal sizes: the listed CRC against the folder file's, else bytes on disk.
        let mut state: Vec<FileChange> = vec![FileChange::Added; new_files.len()];
        let mut crc_jobs: Vec<usize> = Vec::new();
        let mut byte_jobs: Vec<usize> = Vec::new();
        let mut late_jobs: Vec<usize> = Vec::new();
        for (i, n) in new_files.iter().enumerate() {
            let Some(j) = matched[i] else { continue };
            state[i] = if n.size != cur[j].size {
                FileChange::Changed
            } else if n.crc.is_some() {
                crc_jobs.push(i);
                FileChange::Same
            } else if n.local.is_some() {
                byte_jobs.push(i);
                FileChange::Same
            } else if is_plugin(&n.folded) || is_dll(&n.folded) {
                late_jobs.push(i);
                FileChange::Same
            } else {
                FileChange::Same
            };
        }
        let total: u64 = crc_jobs.iter().chain(&byte_jobs).map(|&i| new_files[i].size).sum();
        progress.stage(total, "Сравниваю файлы");
        let cur_crc: Mutex<HashMap<usize, Option<u32>>> = Mutex::new(HashMap::new());
        let crcs: Vec<(usize, Option<u32>)> = crc_jobs
            .par_iter()
            .map(|&i| {
                let j = matched[i].unwrap_or_default();
                let c = file_crc(&cur[j].abs);
                progress.add(cur[j].size, "Сравниваю файлы");
                (i, c)
            })
            .collect();
        for (i, c) in crcs {
            let j = matched[i].unwrap_or_default();
            lock(&cur_crc).insert(j, c);
            if c != new_files[i].crc {
                state[i] = FileChange::Changed;
            }
        }
        let bytes: Vec<(usize, bool)> = byte_jobs
            .par_iter()
            .map(|&i| {
                let j = matched[i].unwrap_or_default();
                let local = new_files[i].local.as_deref().unwrap_or(Path::new(""));
                let same = same_bytes(local, &cur[j].abs);
                progress.add(cur[j].size, "Сравниваю файлы");
                (i, same)
            })
            .collect();
        for (i, same) in bytes {
            if !same {
                state[i] = FileChange::Changed;
            }
        }

        // Plugins and DLLs that are read: extracted into the run folder (never the whole archive).
        let need: Vec<usize> = (0..new_files.len())
            .filter(|&i| new_files[i].local.is_none())
            .filter(|&i| is_plugin(&new_files[i].folded) || is_dll(&new_files[i].folded))
            .filter(|&i| state[i] != FileChange::Same || late_jobs.contains(&i))
            .collect();
        let mut _run: Option<RunDir> = None;
        if !need.is_empty()
            && let Listing::Archive(a) = &listing
        {
            let run = instance_data_dir(&ctx.instance).join(STAGING_DIR).join(format!(
                "u-{:x}-{}-{}",
                chrono::Utc::now().timestamp_millis(),
                std::process::id(),
                RUNS.fetch_add(1, Ordering::Relaxed)
            ));
            _run = Some(RunDir::new(run.clone()));
            let src_dir = run.join("src");
            let only: HashSet<String> = need.iter().map(|&i| norm(&new_files[i].source)).collect();
            progress.stage(need.iter().map(|&i| new_files[i].size).sum(), "Распаковываю плагины и DLL");
            let extracted = |done: u64, _: u64| {
                progress.done.store(done, Ordering::Relaxed);
                progress.tick("Распаковываю плагины и DLL");
            };
            a.extract(&src_dir, Some(&only), &extracted, &AtomicBool::new(false))
                .map_err(AppError::new)?;
            for &i in &need {
                let p = src_dir.join(new_files[i].source.replace('/', "\\"));
                new_files[i].local = p.is_file().then_some(p);
            }
        }
        for &i in &late_jobs {
            if let (Some(local), Some(j)) = (new_files[i].local.as_deref(), matched[i])
                && !same_bytes(local, &cur[j].abs)
            {
                state[i] = FileChange::Changed;
            }
        }

        // The file groups.
        let matched_cur: HashSet<usize> = matched.iter().flatten().copied().collect();
        let removed: Vec<usize> = (0..cur.len()).filter(|j| !matched_cur.contains(j)).collect();
        let pick = |s: FileChange| -> Vec<String> {
            (0..new_files.len()).filter(|&i| state[i] == s).map(|i| new_files[i].dest.clone()).collect()
        };
        plan.files = UpdateFiles {
            added: group(pick(FileChange::Added)),
            removed: group(removed.iter().map(|&j| cur[j].rel.clone()).collect()),
            changed: group(pick(FileChange::Changed)),
            same: state.iter().filter(|s| **s == FileChange::Same).count(),
        };
        plan.scripts_removed = group(
            removed.iter().filter(|&&j| is_script(&cur[j].folded)).map(|&j| cur[j].rel.clone()).collect(),
        );

        // The conflict index (built like the installer builds it when there is none yet).
        progress.stage(0, "Смотрю конфликты");
        let index = match ctx.index.take() {
            Some(i) => i,
            None => {
                let profile = ctx.profile.take().ok_or_else(|| AppError::new("Профиль не загружен."))?;
                let built = Arc::new(ConflictIndex::build(
                    profile_origins(&ctx.instance, &profile),
                    &walk_options(&ctx.instance),
                ));
                self.install_index(ctx.session, ctx.generation, built.clone());
                built
            }
        };
        // Another layer than this mod provides `rel` (another mod, the game's Data, Overwrite).
        let other_layer = |rel: &str| {
            index.providers(rel).is_some_and(|p| {
                p.iter().any(|&o| {
                    let org = &index.origins()[o as usize];
                    !(org.kind == OriginKind::Mod && eq_fold(&org.name, &ctx.name))
                })
            })
        };

        // Plugins.
        progress.stage(0, "Читаю плагины");
        let this = |origin: &str| eq_fold(origin, &ctx.name);
        let active_here = |name: &str| ctx.plugins.iter().any(|p| p.active && eq_fold(&p.name, name) && this(&p.origin));
        // The update's own plugins that will be active: added while the mod is on (the install
        // enables them), or active from this mod already.
        let shipped_active: HashSet<String> = new_files
            .iter()
            .enumerate()
            .filter(|(_, n)| is_plugin(&n.folded))
            .filter(|(i, n)| if state[*i] == FileChange::Added { ctx.enabled } else { active_here(&n.dest) })
            .map(|(_, n)| n.folded.clone())
            .collect();
        // Active after the update: a base game master, a plugin of the update that will be
        // active, or active from another layer (Creation Club plugins of `Skyrim.ccc` that are
        // present are primary, so active, in the plugin list).
        let present = |m: &str| {
            BASE_PRIMARY_PLUGINS.iter().any(|b| eq_fold(b, m))
                || shipped_active.contains(fold_case(m).as_ref())
                || ctx
                    .plugins
                    .iter()
                    .any(|p| p.active && eq_fold(&p.name, m) && (!this(&p.origin) || other_layer(m)))
        };
        // Active now, before the update.
        let present_now = |m: &str| {
            BASE_PRIMARY_PLUGINS.iter().any(|b| eq_fold(b, m)) || ctx.plugins.iter().any(|p| p.active && eq_fold(&p.name, m))
        };
        let mut slots: Vec<(String, FileChange, Option<PathBuf>, Option<PathBuf>)> = Vec::new();
        for (i, n) in new_files.iter().enumerate().filter(|(_, n)| is_plugin(&n.folded)) {
            slots.push((n.dest.clone(), state[i], matched[i].map(|j| cur[j].abs.clone()), n.local.clone()));
        }
        for &j in removed.iter().filter(|&&j| is_plugin(&cur[j].folded)) {
            slots.push((cur[j].rel.clone(), FileChange::Removed, Some(cur[j].abs.clone()), None));
        }
        // A plugin read whole and without a format error; `None` = it could not be read.
        let shape = |p: Option<&PathBuf>| p.and_then(|p| compare::shape_file(p).ok()).filter(|s| s.ok && s.complete);
        let mut plugins: Vec<PluginFact> = Vec::new();
        for (name, change, old, new) in slots {
            let active = change != FileChange::Added && active_here(&name);
            let dependents: Vec<String> = {
                let mut rows: Vec<&PluginRow> = ctx
                    .plugins
                    .iter()
                    .filter(|p| p.active && !this(&p.origin) && !eq_fold(&p.name, &name))
                    .filter(|p| p.masters.iter().any(|m| eq_fold(m, &name)))
                    .collect();
                rows.sort_by_key(|p| p.priority);
                rows.into_iter().map(|p| p.name.clone()).collect()
            };
            let esl = name.to_ascii_lowercase().ends_with(".esl");
            let mut c = UpdatePluginChange {
                name: name.clone(),
                change,
                active,
                masters_added: Vec::new(),
                masters_missing: Vec::new(),
                masters_removed: Vec::new(),
                light: None,
                records_added: 0,
                records_removed: 0,
                dependents,
            };
            let mut unreadable = false;
            let mut own_old = 0usize;
            // (the new version's masters, the current version's masters), when read.
            let (new_masters, old_masters): (Option<Vec<String>>, Option<Vec<String>>) = match change {
                FileChange::Changed => match (shape(old.as_ref()), shape(new.as_ref())) {
                    (Some(o), Some(n)) => {
                        c.masters_added = missing_from(&n.masters, &o.masters);
                        c.masters_removed = missing_from(&o.masters, &n.masters);
                        let (from, to) = (o.light_flag() || esl, n.light_flag() || esl);
                        c.light = (from != to).then_some(LightChange { from, to });
                        let (own_o, own_n) = (own_records(&o), own_records(&n));
                        c.records_added = own_n.difference(&own_o).count();
                        c.records_removed = own_o.difference(&own_n).count();
                        own_old = own_o.len();
                        (Some(n.masters), Some(o.masters))
                    }
                    // One side unreadable: nothing is compared (no made-up lost records or flag).
                    (o, n) => {
                        unreadable = true;
                        (n.map(|n| n.masters), o.map(|o| o.masters))
                    }
                },
                FileChange::Same => {
                    let m = old.as_deref().and_then(compare::header_masters);
                    unreadable = m.is_none();
                    (m.clone(), m)
                }
                FileChange::Added => match shape(new.as_ref()) {
                    Some(n) => {
                        c.records_added = own_records(&n).len();
                        (Some(n.masters), None)
                    }
                    None => {
                        unreadable = true;
                        (None, None)
                    }
                },
                FileChange::Removed => {
                    match shape(old.as_ref()) {
                        Some(o) => {
                            own_old = own_records(&o).len();
                            c.records_removed = own_old;
                        }
                        None => unreadable = true,
                    }
                    (None, None)
                }
            };
            let will_be_active = match change {
                FileChange::Changed | FileChange::Same => active,
                FileChange::Added => ctx.enabled,
                FileChange::Removed => false,
            };
            let mut missing_before = Vec::new();
            if will_be_active && let Some(new_masters) = &new_masters {
                c.masters_missing = new_masters.iter().filter(|m| !present(m)).cloned().collect();
                // The same master missing now already: not the update's doing.
                if let Some(old_masters) = &old_masters {
                    missing_before = c
                        .masters_missing
                        .iter()
                        .filter(|m| old_masters.iter().any(|o| eq_fold(o, m)) && !present_now(m))
                        .cloned()
                        .collect();
                }
            }
            let gone = change == FileChange::Removed && !other_layer(&name);
            plugins.push(PluginFact { change: c, gone, unreadable, own_old, missing_before, old, new });
        }
        plugins.sort_by(|a, b| a.change.change.cmp(&b.change.change).then_with(|| cmp_fold(&a.change.name, &b.change.name)));

        // SKSE DLLs.
        let mut runtime: Option<Option<skse::Runtime>> = None;
        let mut dlls: Vec<UpdateDllChange> = Vec::new();
        for (i, n) in new_files.iter().enumerate().filter(|(_, n)| is_dll(&n.folded)) {
            if state[i] == FileChange::Same {
                continue;
            }
            let rt = *runtime.get_or_insert_with(|| self.helper_runtime());
            let problem = match (n.local.as_deref().and_then(|p| std::fs::read(p).ok()), rt) {
                (Some(bytes), Some(rt)) => match skse::parse_pe(&bytes) {
                    Ok(pe) if pe.is_skse_plugin() || !pe.x64 => skse::load_verdict(&pe, &rt).map(|r| r.text),
                    _ => None,
                },
                _ => None,
            };
            dlls.push(UpdateDllChange { name: file_name(&n.dest).to_string(), change: state[i], problem });
        }
        for &j in removed.iter().filter(|&&j| is_dll(&cur[j].folded)) {
            dlls.push(UpdateDllChange { name: file_name(&cur[j].rel).to_string(), change: FileChange::Removed, problem: None });
        }
        dlls.sort_by(|a, b| a.change.cmp(&b.change).then_with(|| cmp_fold(&a.name, &b.name)));

        // Your changes: the files the update replaces or leaves out that were changed after the
        // install.
        progress.stage(0, "Ищу ваши изменения");
        let candidates: Vec<usize> = (0..new_files.len())
            .filter(|&i| state[i] == FileChange::Changed)
            .filter_map(|i| matched[i])
            .chain(removed.iter().copied())
            .collect();
        let old_path = ctx
            .installation_file
            .as_deref()
            .and_then(|v| old_archive_path(v, &ctx.instance.paths.downloads));
        let old = old_path.as_deref().and_then(read_old_archive);
        let (basis, changed_by_owner): (ChangesBasis, Vec<usize>) = match &old {
            Some(old) => {
                // The folder files whose CRC decides: hashed once (some already are).
                let want: Vec<usize> = candidates
                    .iter()
                    .copied()
                    .filter(|&j| !lock(&cur_crc).contains_key(&j))
                    .filter(|&j| match old {
                        OldFiles::Plain(m) => m.get(&cur[j].folded).is_some_and(|(s, c)| *s == cur[j].size && c.is_some()),
                        OldFiles::Fomod(m) => m.get(file_name(&cur[j].folded)).is_some_and(|v| {
                            v.iter().any(|(_, s, c)| *s == cur[j].size && c.is_some())
                        }),
                    })
                    .collect();
                progress.stage(want.iter().map(|&j| cur[j].size).sum(), "Ищу ваши изменения");
                let got: Vec<(usize, Option<u32>)> = want
                    .par_iter()
                    .map(|&j| {
                        let c = file_crc(&cur[j].abs);
                        progress.add(cur[j].size, "Ищу ваши изменения");
                        (j, c)
                    })
                    .collect();
                lock(&cur_crc).extend(got);
                let crc_of = |j: usize| lock(&cur_crc).get(&j).copied().flatten();
                let edited = |j: usize| match old {
                    OldFiles::Plain(m) => match m.get(&cur[j].folded) {
                        None => true,
                        Some((s, c)) => *s != cur[j].size || c.is_some_and(|c| crc_of(j) != Some(c)),
                    },
                    OldFiles::Fomod(m) => {
                        let f = &cur[j].folded;
                        let suffix = format!("/{f}");
                        let same_path: Vec<&(String, u64, Option<u32>)> = m
                            .get(file_name(f))
                            .map(|v| v.iter().filter(|(p, _, _)| p == f || p.ends_with(&suffix)).collect())
                            .unwrap_or_default();
                        !same_path.iter().any(|(_, s, c)| *s == cur[j].size && c.is_none_or(|c| crc_of(j) == Some(c)))
                    }
                };
                (ChangesBasis::Archive, candidates.iter().copied().filter(|&j| edited(j)).collect())
            }
            None => match self.install_time(&ctx) {
                Some(after) => (
                    ChangesBasis::Time,
                    candidates
                        .iter()
                        .copied()
                        .filter(|&j| {
                            std::fs::metadata(&cur[j].abs).and_then(|m| m.modified()).is_ok_and(|t| t > after)
                        })
                        .collect(),
                ),
                None => (ChangesBasis::Unknown, Vec::new()),
            },
        };
        plan.your_changes = group(changed_by_owner.iter().map(|&j| cur[j].rel.clone()).collect());
        plan.your_changes_basis = basis;

        // Conflicts of the files only the new version has.
        let mut wins = 0usize;
        let mut loses = 0usize;
        let mut names: HashMap<String, usize> = HashMap::new();
        let by_name: HashMap<String, &ModBrief> = ctx.mods.iter().map(|m| (fold_case(&m.name).into_owned(), m)).collect();
        for (i, n) in new_files.iter().enumerate() {
            if state[i] != FileChange::Added {
                continue;
            }
            let Some(providers) = index.providers(&n.dest) else { continue };
            let others: Vec<&ModBrief> = providers
                .iter()
                .map(|&o| &index.origins()[o as usize])
                .filter(|o| o.kind == OriginKind::Mod && !eq_fold(&o.name, &ctx.name))
                .filter_map(|o| by_name.get(fold_case(&o.name).as_ref()).copied())
                .collect();
            if others.is_empty() {
                continue;
            }
            if others.iter().all(|o| o.priority < ctx.priority) {
                wins += 1;
            } else {
                loses += 1;
            }
            for o in others {
                *names.entry(o.display.clone()).or_default() += 1;
            }
        }
        let mut names: Vec<(String, usize)> = names.into_iter().collect();
        names.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| cmp_fold(&a.0, &b.0)));
        plan.conflicts = UpdateConflicts {
            wins,
            loses,
            mods: names.into_iter().take(CONFLICT_MODS).map(|(n, _)| n).collect(),
        };

        // Rebuilds.
        if ctx.enabled {
            plan.regen = self.update_regen(&ctx, &new_files, &state, &cur, &removed, &plugins);
        }

        // The archive the mod was installed from (that very file, or the same name and size), in
        // the same version.
        let same_file = old_path.as_deref().is_some_and(|o| {
            same_dir(o, &archive)
                || (o.file_name().is_some_and(|n| eq_fold(&n.to_string_lossy(), &file))
                    && std::fs::metadata(o).ok().map(|m| m.len()) == std::fs::metadata(&archive).ok().map(|m| m.len()))
        });
        let same_version = match (&plan.version_from, &plan.version_to) {
            (Some(a), Some(b)) => eq_fold(a.trim(), b.trim()),
            _ => false,
        };
        // The options the mod's last recorded FOMOD install had that this session has not.
        let lost_choices: Vec<String> = match &snapshot {
            Some(snap) => match fomod_choices::load(&instance_data_dir(&ctx.instance)).get(&ctx.name) {
                Some(rec) => lost_options(&rec.steps, &snap.choices),
                None => Vec::new(),
            },
            None => Vec::new(),
        };
        let removed_paths: Vec<String> = removed.iter().map(|&j| cur[j].rel.clone()).collect();
        let (risk, verdict, reasons, mid) = judge(&Findings {
            plugins: &plugins,
            dlls: &dlls,
            scripts_removed: &plan.scripts_removed,
            your_changes: &plan.your_changes,
            basis: plan.your_changes_basis,
            conflicts: &plan.conflicts,
            regen: &plan.regen,
            files: &plan.files,
            cur_files: cur.len(),
            removed_folder: common_folder(&removed_paths),
            fomod: snapshot.is_some(),
            lost_choices: &lost_choices,
            same_archive: same_file && same_version,
        });
        plan.risk = risk;
        plan.verdict = verdict;
        plan.reasons = reasons;
        plan.mid_playthrough = mid;
        plan.plugins = plugins.into_iter().map(|p| p.change).collect();
        plan.dlls = dlls;
        Ok(plan)
    }

    /// When the mod was installed, as far as DXMod knows: its mod card's time (when the card
    /// is not older than the folder), else an hour after the folder appeared.
    fn install_time(&self, ctx: &Ctx) -> Option<SystemTime> {
        let created = std::fs::metadata(&ctx.dir).and_then(|m| m.created()).ok();
        let dir = crate::helper::cards::cards_dir(&instance_data_dir(&ctx.instance));
        let card = crate::helper::cards::read(&dir, &ctx.name)
            .and_then(|c| chrono::DateTime::parse_from_rfc3339(&c.saved_at).ok())
            .map(SystemTime::from);
        match (card, created) {
            (Some(c), Some(cr)) if c + CARD_SLACK >= cr => Some(c + CARD_SLACK),
            (Some(c), None) => Some(c + CARD_SLACK),
            (_, Some(cr)) => Some(cr + FOLDER_SLACK),
            (None, None) => None,
        }
    }

    /// The generators whose output copies what the update changes (an enabled mod).
    fn update_regen(
        &self,
        ctx: &Ctx,
        new_files: &[NewFile],
        state: &[FileChange],
        cur: &[CurFile],
        removed: &[usize],
        plugins: &[PluginFact],
    ) -> Vec<RegenTool> {
        let mut kinds: HashSet<Kind> = HashSet::new();
        let changed_paths = (0..new_files.len())
            .filter(|&i| state[i] != FileChange::Same)
            .map(|i| new_files[i].folded.as_str())
            .chain(removed.iter().map(|&j| cur[j].folded.as_str()));
        for p in changed_paths {
            kinds.extend(kinds_of(&p.replace('/', "\\")));
        }
        let has = |k: &[Kind]| k.iter().any(|k| kinds.contains(k));
        let output_on = |hit: &dyn Fn(&str) -> bool| {
            ctx.mods
                .iter()
                .any(|m| m.enabled && !eq_fold(&m.name, &ctx.name) && hit(&m.name.to_lowercase()))
        };
        let mut out: Vec<RegenTool> = Vec::new();
        if has(&[Kind::Patch, Kind::FnisList, Kind::FnisGraph]) {
            out.push(RegenTool::Pandora);
        }
        if has(&[Kind::Osp, Kind::BsShape, Kind::BsGroup, Kind::BsPreset]) {
            out.push(RegenTool::Bodyslide);
        }
        // Plugins whose change reaches the game: changed / removed active ones, added ones (an
        // install of an enabled mod enables them above the generator outputs).
        let moving: Vec<&PluginFact> = plugins
            .iter()
            .filter(|p| match p.change.change {
                FileChange::Same => false,
                FileChange::Added => true,
                FileChange::Changed | FileChange::Removed => p.change.active,
            })
            .collect();
        let active_row = |name: &str| ctx.plugins.iter().find(|p| p.active && eq_fold(&p.name, name));
        if let Some(synth) = active_row("Synthesis.esp")
            && moving.iter().any(|p| {
                p.change.change == FileChange::Added
                    || active_row(&p.change.name).is_some_and(|r| r.priority < synth.priority)
            })
        {
            out.push(RegenTool::Synthesis);
        }
        if has(&[Kind::LodAsset]) && output_on(&|l: &str| l.contains("texgen") && l.contains("output")) {
            out.push(RegenTool::Texgen);
        }
        let dyndolod = ["DynDOLOD.esp", "DynDOLOD.esm"].iter().any(|n| active_row(n).is_some());
        let xlodgen = output_on(&xlodgen_output);
        if (dyndolod || xlodgen) && !moving.is_empty() {
            let mut refr = false;
            let mut land = false;
            for p in &moving {
                for path in [p.old.as_deref(), p.new.as_deref()].into_iter().flatten() {
                    if let Ok(w) = doryx_insight::regen::world_facts_file(path, true) {
                        refr |= w.refr > 0;
                        land |= w.land > 0;
                    }
                }
            }
            if dyndolod && refr {
                out.push(RegenTool::Dyndolod);
            }
            if xlodgen && land {
                out.push(RegenTool::Xlodgen);
            }
        }
        out
    }
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn names_and_lists_read_well() {
        let v = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(quoted(&v(&["A.esp"])), "«A.esp»");
        assert_eq!(quoted(&v(&["A", "B", "C", "D", "E"])), "«A», «B», «C» и ещё 2");
        assert_eq!(and_list(&["Pandora"]), "Pandora");
        assert_eq!(and_list(&["Pandora", "BodySlide", "DynDOLOD"]), "Pandora, BodySlide и DynDOLOD");
        assert!(is_plugin("x.esp") && !is_plugin("sub/x.esp") && is_dll("skse/plugins/a.dll") && !is_dll("skse/plugins/x/a.dll"));
        assert!(is_script("scripts/a.pex") && !is_script("scripts/source/a.psc") && !is_script("scripts/sub/a.pex"));
        let g = group(v(&["textures/b.dds", "Scripts/a.pex", "Mod.esp", "a.txt", "b", "c", "d", "e", "f", "g"]));
        assert_eq!((g.count, g.examples.len(), g.examples[0].as_str(), g.examples[1].as_str()), (10, 8, "Mod.esp", "Scripts/a.pex"));
    }

    #[test]
    fn the_folder_removed_files_share_and_the_options_lost() {
        let v = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(common_folder(&v(&["meshes/a/x.hkx", "Meshes/A/y.hkx", "meshes/a/b/z.hkx"])).as_deref(), Some("meshes/a"));
        assert_eq!(common_folder(&v(&["meshes/a/x.hkx", "textures/y.dds"])), None);
        assert_eq!(common_folder(&v(&["a.esp"])), None);
        let c = |step: &str, group: &str, options: &[&str]| fomod_choices::FomodStepChoice {
            step: step.into(),
            group: group.into(),
            options: v(options),
        };
        let before = [c("Main", "Packs", &["Core", "Extra A", "Extra B"]), c("Patches", "P", &["SOS"])];
        let now = [c("Main", "Packs", &["core"])];
        assert_eq!(lost_options(&before, &now), ["Extra A", "Extra B", "SOS"]);
        assert!(lost_options(&before[..1], &[c("main", "packs", &["Core", "Extra A", "Extra B", "New"])]).is_empty());
    }

    #[test]
    fn only_xlodgen_output_counts_not_its_resources() {
        for out in ["xlodgen output", "seasonal sse_lodgen", "terrain lod output"] {
            assert!(xlodgen_output(out), "{out}");
        }
        for not in ["xlodgen resource sse", "terrain lod redone", "seasonal texgen_output", "dyndolod output"] {
            assert!(!xlodgen_output(not), "{not}");
        }
    }

    #[test]
    fn the_new_version_comes_from_the_meta_the_installer_or_the_name() {
        let meta = DownloadMeta { version: Some("2.0".into()), ..DownloadMeta::default() };
        assert_eq!(version_to("Mod-1-1-5-1700000000.7z", Some(&meta), Some("3")).as_deref(), Some("2.0"));
        assert_eq!(version_to("Mod-1-1-5-1700000000.7z", None, Some("3.1")).as_deref(), Some("3.1"));
        assert_eq!(version_to("Mod-12345-1-5-1700000000.7z", None, None).as_deref(), Some("1.5"));
        assert_eq!(version_to("Mod.7z", None, Some("  ")), None);
    }
}
