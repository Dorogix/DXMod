//! «Рецепты», stage D2 «Установка из скачанного»: the plan of D1 ([`super::install`]) carried out —
//! a NEW profile of this build made from the recipe with what the build and Downloads have now.
//! The click «Установить» is the consent (`installRecipe`).
//!
//! **Checks** first (Russian refusals, nothing written): one install at a time; the recipe file the
//! same as when it was planned (size and time, else «Рецепт изменился: откройте его заново.»); the
//! build may be written ([`Core::build_write_refusal`]: MO2, the game, a tool, a restore …); the
//! profile name free and usable (D1's check); the space on the drive of mods for the known sizes; an
//! unfinished install of the same recipe (something made, not undone) must be resumed or undone
//! first.
//!
//! **Journal** `<build>\dxmod\recipes\<id>\progress.json` (`id` = a slug of the recipe's name and a
//! short hash of its path), written crash-safely before and after each mod: the plan's lines (the
//! profile's layout, fixed at the start), the steps (one per folder to make: an archive of
//! Downloads, a bundled mod, the recipe's Overwrite) with their state, the separators made, the
//! profile.
//!
//! **Steps** (task «recipe-install», «<мод> · i из n»; a stop ends the run before the next one):
//! every folder is built in a staging folder (`dxmod\recipes\<id>\work`, or the hidden
//! `<mods>\.dxmod-recipe-<id>` when `dxmod` is on another drive) and renamed into the mods folder
//! whole, never over an existing folder; nothing else of the build is written:
//! - an archive: as `installMod` builds a folder ([`Core::stage_archive_mod_with`]), into the
//!   line's folder (the recipe's name or «(рецепт N)»), never into a profile; `meta.ini` names the
//!   recipe's Nexus page, file and version when the archive has no `.meta`. A FOMOD installer
//!   replays the recipe's recorded choices when they fit it (the same steps and groups, the options
//!   by name), else DXMod's automatic choice of the starter pack (the mod is then in `fomodAuto`);
//!   the choices are recorded for the new folder ([`super::fomod_choices`]);
//! - a bundled mod: its files from `files/mods/<name>/…` of the recipe (plain names only);
//! - Overwrite: `files/overwrite/…` into the mod «<рецепт> — Overwrite» (a free name), the last of
//!   the new profile's list. The build's own Overwrite is never touched.
//!
//! A mod that fails is named in `failed` (Russian) and the others go on.
//!
//! **The profile**, built aside (`dxmod\recipes\<id>\profile`) and renamed into `profiles` at once:
//! `modlist.txt` in the recipe's order (folders that exist: «have», installed, bundled, the
//! Overwrite mod, separators — a missing separator folder is made), disabled lines stay disabled;
//! `loadorder.txt` / `plugins.txt` / `lockedorder.txt` from the recipe's plugins that an enabled
//! folder of the profile, the game's Data or the build's Overwrite gives (the others are named,
//! ≤ 50); the recipe's INI files; `settings.ini` with its local saves / settings and archive
//! invalidation. One «Машина времени» event «Установка рецепта «…»» (kind `recipe`) records the new
//! profile's first snapshot. Other profiles are never touched.
//!
//! **A collection's recipe** (`recipe.json` → `collection`, «Коллекции Nexus» E2), built into the same
//! staging profile before it is renamed in: its own INIs (copies of the current ones) and `saves\`,
//! the mandatory INI tweaks (only their keys, `Edit::Ensure` with `IniDoc`'s check; an unknown
//! target INI is `failed`, the optional ones are skipped), the plugins of the profile's mods the
//! author's list does not name switched on and placed by «Умная сортировка» («fix», as a new mod's:
//! the author's order stays), the collection's plugin «after» rules in `dxmod-sort-rules.json` of
//! the profile (only its sort reads them). A FOMOD option not found by name is looked for in any
//! case, then by the collection's `optionIdx`.
//!
//! **E4** (`docs\notes\collections-import-design.md` §8d): a collection's binary patches of a
//! mod ([`patches`]) are applied to its staged folder before it is renamed in — each one applied,
//! skipped (the file is not the one the author patched) or failed, with the reason, in the step; a
//! mod with patches is always a new folder of its own (D1).
//!
//! **E3 «Скачивание»** (`opts.fetch`, [`fetch`]): after the profile is made, the recipe's missing
//! Nexus files are downloaded (Premium: the download queue; a free account: the file's page in the
//! browser and the user's «Slow download»), checked (size, MD5), installed by the same steps
//! ([`Step::fetched`]) and laid into the profile by the recipe in batches and at the end. The run
//! stays «running» meanwhile; a plan with nothing to install yet makes a profile of its separators
//! that fills as the files arrive.
//!
//! **Resume** (`resumeRecipeInstall`) goes on from the first step not done: a step a cut left
//! «working» is done when its folder is in the mods folder (the rename is whole), else it runs again
//! after its staging folder is removed; a profile renamed in before the cut is taken as made.
//! **Undo** (`undoRecipeInstall`): the folders this install made go to `dxmod\replaced` (as «Удалить
//! мод» moves them), the profile too (switched away from first when it is the active one).

use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use doryx_core::modlist::ModListPrefix;
use doryx_core::pluginlists::LockedEntry;
use doryx_core::text::{eq_fold, fold_case};
use doryx_core::Instance;
use doryx_insight::ini::{Edit, IniDoc};
use doryx_install::archive::{DownloadMeta, ModMeta};
use doryx_install::fomod::StepView;
use serde::{Deserialize, Serialize};

use super::fomod_choices::{self, FomodStepChoice};
use super::install::{FileKey, Planned, default_profile_name, drive_of};
use super::read::{self, Line, PluginsIn, RecipeFile, Source};
use crate::api::{
    RecipeIniTweakFailure, RecipeIniTweaksRun, RecipeInstallAction as Act, RecipeInstallFailure,
    RecipeInstallLeft, RecipeInstallOptions, RecipeInstallRun, RecipeInstallRunCollection,
    RecipeInstallRunPlugins, RecipeInstallRunState as RunState, RecipeRunNewer, RecipeRunPatchFile, RecipeRunPatches, RecipeRunReplicate, RecipeRunReplicateMissing,
    TaskOutcome, TimelineEventKind,
};
use crate::error::{AppError, AppResult};
use crate::install::FomodNext;
use crate::recovery::instance_data_dir;
use crate::ru;
use crate::starter::{GameRt, MANUAL_CHOICE, auto_select};
use crate::state::{Core, lock};
use crate::timeline::store::{durable_rename_dir, write_durable};

/// Task of `installRecipe` / `resumeRecipeInstall`.
pub const TASK_INSTALL: &str = "recipe-install";
/// The journal inside `<build>\dxmod\recipes\<id>`.
pub const JOURNAL: &str = "progress.json";
pub const JOURNAL_FORMAT: &str = "dxmod-recipe-install";
/// The name ending of the recipe's Overwrite mod.
pub const OVERWRITE_MOD: &str = " — Overwrite";
/// At most this many plugins left out are named.
pub const MAX_LEFT_OUT: usize = 50;
/// Largest journal read.
const MAX_JOURNAL: u64 = 256 << 20;
/// Largest profile INI taken from a recipe.
const MAX_INI: u64 = 16 << 20;
/// Most FOMOD steps walked.
const MAX_FOMOD_STEPS: usize = 64;

pub const RUNNING: &str = "Установка рецепта уже идёт.";
pub const CHANGED: &str = "Рецепт изменился: откройте его заново.";
pub const CHANGED_SINCE: &str =
    "Файл рецепта изменился после начала установки: продолжить нельзя — отмените установку и поставьте рецепт заново.";
pub const UNFINISHED: &str = "Прошлая установка этого рецепта не закончена: продолжите её или отмените.";
pub const NOTHING_TO_RESUME: &str = "Продолжать нечего.";
pub const NOTHING_TO_UNDO: &str = "Отменять нечего.";
pub const NO_RUN: &str = "Установка рецепта не найдена: откройте рецепт заново.";
pub const STOPPED_NOTE: &str = "Установка остановлена: сделанное сохранено, «Продолжить» продолжит с места остановки.";
pub const CUT_NOTE: &str = "Установка прервалась (выключение или сбой): «Продолжить» доделает её.";
pub const RESUME_NOTE: &str = "Сделанное сохранено: «Продолжить» доделает установку.";
/// What the build guard says DXMod does not do in a service profile.
const SERVICE: &str = "рецепт не ставится, пока он открыт";

mod fetch;
mod patches;

pub(crate) use fetch::{FetchJ, FetchState};
pub(crate) use patches::{PatchJ, PatchState};
pub use fetch::{CANCELED_IN_DOWNLOADS, LISTS_BEFORE, NOT_WAITING, OTHER_BUILD, paused_in_downloads};

const MODS: [&str; 3] = ["мод", "мода", "модов"];
/// «dxmod» features for texts.
fn feature_label(feature: &str) -> Option<&'static str> {
    match feature {
        "ru-names" => Some("Русские названия"),
        "mcm-english" => Some("MCM на английском"),
        _ => None,
    }
}
const FOLDERS: [&str; 3] = ["папка", "папки", "папок"];

// ------------------------------------------------------------------------------ the journal

/// What a step makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum StepKind {
    /// An archive of Downloads.
    Install,
    /// A bundled mod of the recipe.
    Bundled,
    /// The recipe's Overwrite files.
    Overwrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum StepState {
    Pending,
    /// Begun (a cut here: see the module docs).
    Working,
    Done,
    Failed,
}

/// Who chose a FOMOD installer's options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum FomodHow {
    /// The recipe's recorded choices.
    Recipe,
    /// DXMod: the recipe has no choices for it.
    Auto,
    /// DXMod: the recipe's choices did not fit the archive.
    Misfit,
    /// The recipe's choices, some option found by its position in the group (a collection's
    /// `optionIdx`), not by its name.
    Index,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Step {
    pub kind: StepKind,
    /// The recipe's name of the mod (the folder for Overwrite).
    pub name: String,
    pub folder: String,
    /// The recipe's line (install, bundled).
    #[serde(default)]
    pub line: Option<usize>,
    /// The archive's file name in Downloads.
    #[serde(default)]
    pub archive: Option<String>,
    pub state: StepState,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub fomod: Option<FomodHow>,
    #[serde(default)]
    pub bytes: u64,
    /// Made by the download part (E3, [`fetch`]): its archive was fetched for this install. Its
    /// failure is the file's (`RecipeFetch.failed`), not one of `RecipeInstallRun.failed`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fetched: bool,
    /// E4: what became of the collection's binary patches of the mod ([`patches`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<PatchJ>,
    /// E4 «как у автора»: the folder was laid out by the author's file list; the files of the
    /// list the archive did not have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replicate: Option<Vec<String>>,
    /// E4: the archive is a newer file than the recipe names (policy latest / prefer): the
    /// author's patches are skipped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub newer: bool,
}

/// What a step made ([`Core::recipe_step`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StepOut {
    pub bytes: u64,
    pub how: Option<FomodHow>,
    pub patches: Vec<PatchJ>,
    pub replicate: Option<Vec<String>>,
    /// Russian notes of the step for the run (E4: a list path leading out of the mod folder).
    pub notes: Vec<String>,
}

impl StepOut {
    /// What a cut after the folder's rename must not lose (E4: the patches' and the list's
    /// outcome, the run's notes): written into the journal before the rename.
    fn has_outcome(&self) -> bool {
        !self.patches.is_empty() || self.replicate.is_some() || !self.notes.is_empty()
    }
}

impl Step {
    /// The outcome of `out` kept on the step still «working», before its folder is renamed into
    /// mods ([`settle`] keeps it).
    fn keep_outcome(&mut self, out: &StepOut) {
        self.fomod = out.how;
        self.patches = out.patches.clone();
        self.replicate = out.replicate.clone();
    }

    /// The step done with `out`.
    fn done(&mut self, out: StepOut) {
        self.state = StepState::Done;
        self.bytes = out.bytes;
        self.fomod = out.how;
        self.patches = out.patches;
        self.replicate = out.replicate;
    }
}

/// A line of the recipe as the plan laid it out (the profile's layout).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RowJ {
    pub name: String,
    pub folder: String,
    pub action: Act,
    pub enabled: bool,
    /// «generate»: the tool, «dxmod»: the feature (for texts); «game»: what it needs
    /// (`anniversary-edition` / `base-game`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Undone {
    /// Where the folders went.
    pub folders: Vec<String>,
    /// Where the profile went.
    #[serde(default)]
    pub profile: Option<String>,
    /// Folders of the install left in place: other profiles enable them.
    #[serde(default)]
    pub kept: Vec<String>,
    /// Those profiles.
    #[serde(default)]
    pub kept_by: Vec<String>,
}

/// `progress.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Journal {
    pub format: String,
    pub version: u32,
    pub id: String,
    /// The `.dxrecipe` as given.
    pub path: String,
    pub recipe: String,
    pub recipe_len: u64,
    /// Nanoseconds since 1970 of the recipe file's time.
    #[serde(default)]
    pub recipe_modified: Option<u64>,
    pub profile: String,
    /// The session's profile when the install began.
    #[serde(default)]
    pub active_before: Option<String>,
    pub state: RunState,
    pub started_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
    /// Work time of all runs.
    #[serde(default)]
    pub ms: u64,
    pub rows: Vec<RowJ>,
    pub steps: Vec<Step>,
    /// Separator folders this install made (recorded before they are made).
    #[serde(default)]
    pub separators: Vec<String>,
    /// «game» lines whose folder this build lacks (their folders; at the start, then when the
    /// profile is made).
    #[serde(default)]
    pub game_missing: Vec<String>,
    /// The profile is being renamed into `profiles`.
    #[serde(default)]
    pub profile_pending: bool,
    #[serde(default)]
    pub profile_made: bool,
    /// The timeline event is recorded.
    #[serde(default)]
    pub event: bool,
    #[serde(default)]
    pub in_profile: usize,
    #[serde(default)]
    pub kept: usize,
    #[serde(default)]
    pub plugins_written: usize,
    /// The recipe's plugins nobody gives (all of them).
    #[serde(default)]
    pub left_out: Vec<String>,
    /// Russian notes of the run (names `plugins.txt` cannot hold …).
    #[serde(default)]
    pub notes: Vec<String>,
    /// Why the run ended early (Russian).
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub undone: Option<Undone>,
    /// Folders a failed undo could not put back: (folder, where it is). A later undo counts them
    /// as moved (never takes what is now at their old place).
    #[serde(default)]
    pub aside: Vec<(String, String)>,
    /// A recipe made from a Nexus collection: what its profile got beyond a plain recipe's (set
    /// when the profile is made); `None` for other recipes.
    #[serde(default)]
    pub collection: Option<CollJ>,
    /// E3 «Скачивание» ([`fetch`]): the recipe's Nexus files to download, when the install was
    /// asked to fetch them; `None` for a plain D2 install.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetch: Option<FetchJ>,
}

/// `Journal.collection` (see [`Core::collection_profile`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CollJ {
    /// The INI tweaks applied (file names).
    #[serde(default)]
    pub applied: Vec<String>,
    /// The optional ones (not applied).
    #[serde(default)]
    pub optional_skipped: Vec<String>,
    /// (name, why — Russian).
    #[serde(default)]
    pub failed: Vec<(String, String)>,
    /// Plugins outside the author's list switched on (all of them).
    #[serde(default)]
    pub plugins_enabled: Vec<String>,
    /// Of them, moved by «Умная сортировка».
    #[serde(default)]
    pub plugins_placed: usize,
    /// Plugin rules written into the profile.
    #[serde(default)]
    pub rules: usize,
    /// LOOT groups of the collection (not carried over).
    #[serde(default)]
    pub groups: usize,
}

impl Journal {
    fn done_folders(&self) -> HashSet<String> {
        self.steps
            .iter()
            .filter(|s| s.state == StepState::Done)
            .map(|s| fold_case(&s.folder).into_owned())
            .collect()
    }

    /// Something of the build was made (and not undone).
    fn made_something(&self) -> bool {
        self.state != RunState::Undone
            && (self.steps.iter().any(|s| s.state == StepState::Done)
                || !self.separators.is_empty()
                || self.profile_made)
    }

    /// Steps, the profile or its timeline event still to do; files to fetch, install or place.
    fn pending(&self) -> bool {
        !self.profile_made
            || !self.event
            || self
                .steps
                .iter()
                .any(|s| matches!(s.state, StepState::Pending | StepState::Working))
            || self.fetch.as_ref().is_some_and(FetchJ::unfinished)
    }
}

/// What a cut left in place counts as made (a journal read from the disk, never a live run's): a
/// step «working» whose folder is in the mods folder (it is renamed in whole), the profile being
/// renamed in when it is in `profiles` and its staging is gone. A «working» step without its folder
/// is pending again. The outcome a step kept before its rename (E4: patches, the author's list) stays.
fn settle(j: &mut Journal, ctx: &Ctx) {
    for s in j.steps.iter_mut().filter(|s| s.state == StepState::Working) {
        let dir = ctx.inst.paths.mods.join(&s.folder);
        if dir.is_dir() {
            s.state = StepState::Done;
            s.bytes = crate::state::dir_size(&dir);
        } else {
            s.state = StepState::Pending;
            s.keep_outcome(&StepOut::default());
        }
    }
    if !j.profile_made
        && j.profile_pending
        && ctx.inst.profile_dir(&j.profile).is_dir()
        && !ctx.profile_staging(&j.id).exists()
    {
        j.profile_made = true;
    }
}

/// Folded mod folder → the profiles (other than `except`) whose `modlist.txt` enables it — a
/// separator: lists it at all (MO2 writes separators disabled). A profile without `modlist.txt`
/// enables nothing; a list that cannot be read is an error (an undo must not take what it may
/// enable).
fn enabled_elsewhere(inst: &Instance, except: &str) -> Result<HashMap<String, Vec<String>>, String> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let names = inst
        .profile_names()
        .map_err(|e| format!("Не прочитан список профилей сборки: {e}. Ничего не изменено."))?;
    for p in names {
        if eq_fold(&p, except) {
            continue;
        }
        let data = match std::fs::read(inst.profile_dir(&p).join("modlist.txt")) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Не прочитан список модов профиля «{p}»: {e}. Ничего не изменено.")),
        };
        for l in doryx_core::modlist::parse_modlist(&data) {
            let separator = doryx_core::ModKind::from_folder_name(&l.name) == doryx_core::ModKind::Separator;
            if separator || matches!(l.prefix, ModListPrefix::Enabled | ModListPrefix::Bare) {
                let v = out.entry(fold_case(&l.name).into_owned()).or_default();
                if !v.iter().any(|x| eq_fold(x, &p)) {
                    v.push(p.clone());
                }
            }
        }
    }
    Ok(out)
}

/// The error is another program holding the file or folder (a sharing or lock violation, access
/// denied).
fn held(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

/// Puts the moved folders back, the newest first; returns those that did not come back.
fn put_back(moved: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, PathBuf)> {
    moved
        .iter()
        .rev()
        .filter(|(from, to)| durable_rename_dir(to, from).is_err())
        .cloned()
        .collect()
}

fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

fn nanos(t: Option<SystemTime>) -> Option<u64> {
    t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
}

/// The journal's id: a slug of the recipe's name and a short hash of its path.
pub fn run_id(name: &str, path: &Path) -> String {
    let mut slug = String::new();
    for c in name.trim().chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            if slug.chars().count() >= 40 {
                break;
            }
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "recipe" } else { slug };
    let folded = fold_case(&doryx_core::paths::absolute(path).to_string_lossy()).into_owned();
    let hash = crate::timeline::store::hash_hex(folded.as_bytes());
    format!("{slug}-{}", &hash[..8])
}

/// `<build>\dxmod\recipes`.
fn recipes_dir(inst: &Instance) -> PathBuf {
    instance_data_dir(inst).join(super::SAVE_DIR)
}

fn same_path(a: &str, b: &str) -> bool {
    let f = |p: &str| fold_case(&doryx_core::paths::absolute(Path::new(p.trim())).to_string_lossy()).into_owned();
    f(a) == f(b)
}

fn read_journal(dir: &Path) -> Result<Option<Journal>, String> {
    let p = dir.join(JOURNAL);
    let m = match std::fs::metadata(&p) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Журнал установки рецепта не прочитан: {} — {e}", p.display())),
    };
    if m.len() > MAX_JOURNAL {
        return Err(format!("Журнал установки рецепта слишком большой: {}", p.display()));
    }
    let data = std::fs::read(&p).map_err(|e| format!("Журнал установки рецепта не прочитан: {} — {e}", p.display()))?;
    serde_json::from_slice::<Journal>(&data)
        .ok()
        .filter(|j| j.format == JOURNAL_FORMAT)
        .map(Some)
        .ok_or_else(|| format!("Журнал установки рецепта повреждён: {}", p.display()))
}

// ------------------------------------------------------------------------------ runtime

/// The running install of the core.
#[derive(Default)]
pub struct RunRuntime {
    running: Mutex<bool>,
    /// The running install's journal (for `getRecipeInstall`).
    live: Mutex<Option<Journal>>,
    /// Stops asked for so far: a run ends when one came after its own start.
    stops: AtomicU64,
    /// The running install ends before its next step.
    stop: AtomicBool,
    /// E3, a free account: «Пропустить файл» asked for this file (mod id, file id) — the one
    /// whose page was open at the press.
    skip: Mutex<Option<(i64, i64)>>,
    #[cfg(test)]
    hooks: Mutex<RunHooks>,
}

/// Tests: a hook called with a step's folder.
#[cfg(test)]
pub(crate) type FolderHook = Arc<dyn Fn(&str) + Send + Sync>;

/// Test hooks of a run.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct RunHooks {
    /// Called on the run's thread after each mod step with its index.
    pub after_step: Option<Arc<dyn Fn(usize) + Send + Sync>>,
    /// Every folder staged, in order.
    pub staged: Vec<String>,
    /// Called in a failed undo right before the folders are put back.
    pub before_put_back: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Tests: «Умная сортировка» of the plugins outside a collection's list fails with it.
    pub place_error: Option<String>,
    /// Tests: E3 lays the profile out after this many installs (else [`fetch::BATCH`]).
    pub fetch_batch: Option<usize>,
    /// Tests: called on the run's thread after each file E3 installed, with its index.
    pub after_fetch_install: Option<Arc<dyn Fn(usize) + Send + Sync>>,
    /// Tests: called right before a step's folder is renamed into mods, with the folder.
    pub before_move: Option<FolderHook>,
}

/// Ends the running mark (a panic included).
struct RunGuard<'a>(&'a RunRuntime);

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        *lock(&self.0.live) = None;
        *lock(&self.0.running) = false;
    }
}

/// Where one install works.
struct Ctx {
    inst: Arc<Instance>,
    dxmod: PathBuf,
    /// `<build>\dxmod\recipes\<id>`.
    dir: PathBuf,
    rt: Option<GameRt>,
}

impl Ctx {
    /// The install `id` of `inst` (no game version: for reading and undoing).
    fn of(inst: Arc<Instance>, id: &str) -> Ctx {
        Ctx {
            dxmod: instance_data_dir(&inst),
            dir: recipes_dir(&inst).join(id),
            inst,
            rt: None,
        }
    }

    /// The staging root of the mod folders: on the drive of the mods folder.
    fn work(&self, id: &str) -> PathBuf {
        if eq_fold(&drive_of(&self.dir), &drive_of(&self.inst.paths.mods)) {
            self.dir.join("work")
        } else {
            self.inst.paths.mods.join(format!(".dxmod-recipe-{id}"))
        }
    }

    /// Where the profile is built: on the drive of `profiles`.
    fn profile_staging(&self, id: &str) -> PathBuf {
        let profiles = &self.inst.paths.profiles;
        if eq_fold(&drive_of(&self.dir), &drive_of(profiles)) {
            self.dir.join("profile")
        } else {
            profiles.with_file_name(format!(".dxmod-recipe-{id}-profile"))
        }
    }
}

// ------------------------------------------------------------------------------ the profile

/// The profile's mod list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Composed {
    /// `modlist.txt` lines, highest priority first.
    pub lines: Vec<(String, ModListPrefix)>,
    /// Enabled mod folders (their plugins count).
    pub enabled: Vec<String>,
    /// Mods (not separators) named.
    pub in_profile: usize,
    /// «have» lines among them.
    pub kept: usize,
}

/// The mod list of the new profile: the recipe's order (lowest priority first in `rows`), only
/// folders that exist — «have» and «game» (both kept as they are), made by this install (`made`,
/// folded: «install», «bundled» and the «download» lines E3 fetched), separators — and the
/// Overwrite mod at the top. «generate» and «dxmod» lines stay out
/// (made again from the new build).
pub(crate) fn compose(
    rows: &[RowJ],
    made: &HashSet<String>,
    overwrite: Option<&str>,
    exists: &dyn Fn(&str) -> bool,
) -> Composed {
    let mut out = Composed {
        lines: Vec::new(),
        enabled: Vec::new(),
        in_profile: 0,
        kept: 0,
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut put = |out: &mut Composed, folder: &str, enabled: bool, separator: bool, have: bool| {
        if !seen.insert(fold_case(folder).into_owned()) {
            return;
        }
        if !separator {
            out.in_profile += 1;
            out.kept += usize::from(have);
            if enabled {
                out.enabled.push(folder.to_string());
            }
        }
        let prefix = if enabled { ModListPrefix::Enabled } else { ModListPrefix::Disabled };
        out.lines.push((folder.to_string(), prefix));
    };
    for r in rows {
        let take = match r.action {
            Act::Separator | Act::Have | Act::Game => exists(&r.folder),
            // «download»: once the download part (E3) installed it.
            Act::Install | Act::Bundled | Act::Download => made.contains(fold_case(&r.folder).as_ref()) && exists(&r.folder),
            _ => false,
        };
        if take {
            put(&mut out, &r.folder, r.enabled, r.action == Act::Separator, matches!(r.action, Act::Have | Act::Game));
        }
    }
    if let Some(o) = overwrite.filter(|o| made.contains(fold_case(o).as_ref()) && exists(o)) {
        put(&mut out, o, true, false, false);
    }
    out.lines.reverse();
    out
}

/// The plugin lists of the new profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PluginOut {
    /// `loadorder.txt`.
    pub loadorder: Vec<String>,
    /// `plugins.txt`: non-primary plugins in load order with their active flag.
    pub lines: Vec<(String, bool)>,
    pub locked: Vec<LockedEntry>,
    /// The recipe's plugins nobody gives, in its order.
    pub left_out: Vec<String>,
}

/// The recipe's plugins that someone gives (`given`: folded names).
pub(crate) fn plugin_lists(p: &PluginsIn, given: &HashSet<String>, primary: &dyn Fn(&str) -> bool) -> PluginOut {
    let active: HashSet<String> = p.active.iter().map(|n| fold_case(n).into_owned()).collect();
    let mut seen: HashSet<String> = HashSet::new();
    let order: Vec<&String> = if p.loadorder.is_empty() { p.active.iter().collect() } else { p.loadorder.iter().chain(&p.active).collect() };
    let mut out = PluginOut {
        loadorder: Vec::new(),
        lines: Vec::new(),
        locked: Vec::new(),
        left_out: Vec::new(),
    };
    for n in order {
        let f = fold_case(n).into_owned();
        if n.trim().is_empty() || !seen.insert(f.clone()) {
            continue;
        }
        if given.contains(&f) {
            out.loadorder.push(n.clone());
            if !primary(n) {
                out.lines.push((n.clone(), active.contains(&f)));
            }
        } else {
            out.left_out.push(n.clone());
        }
    }
    out.locked = p
        .locked
        .iter()
        .filter(|l| given.contains(fold_case(&l.name).as_ref()))
        .map(|l| LockedEntry {
            name: l.name.clone(),
            index: l.index,
        })
        .collect();
    out
}

/// `.esp` / `.esm` / `.esl` files directly in `dir`, folded.
fn root_plugins(dir: &Path, into: &mut HashSet<String>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_file()) {
            let n = e.file_name().to_string_lossy().into_owned();
            if super::scan::is_plugin(&n) {
                into.insert(fold_case(&n).into_owned());
            }
        }
    }
}

/// The profile's `settings.ini`.
fn settings_ini(s: &read::ProfileSettingsIn) -> Vec<u8> {
    let mut out = String::from("[General]\r\n");
    for (k, v) in [
        ("LocalSaves", s.local_saves),
        ("LocalSettings", s.local_settings),
        ("AutomaticArchiveInvalidation", s.automatic_archive_invalidation),
    ] {
        if let Some(v) = v {
            out.push_str(&format!("{k}={v}\r\n"));
        }
    }
    out.into_bytes()
}

/// Writes one file of a profile being built (Russian why not).
pub(crate) type PutFile<'a> = dyn Fn(&str, &[u8]) -> Result<(), String> + 'a;

/// `Списки профиля не записаны: …`.
fn list_err(e: doryx_core::Error) -> String {
    format!("Списки профиля не записаны: {e}")
}

/// The profile's lists by the recipe as the build has it now: the mod list ([`compose`]), the
/// recipe's plugins someone gives ([`plugin_lists`]) and, for a collection, the plugins of the
/// profile's mods its author's list does not name, switched on at the end (returned too: they
/// are placed once the lists are on the disk). `j.game_missing` is refreshed.
fn recipe_lists(inst: &Instance, j: &mut Journal, file: &RecipeFile) -> (Composed, PluginOut, Vec<String>) {
    let mods = &inst.paths.mods;
    let overwrite = j
        .steps
        .iter()
        .find(|s| s.kind == StepKind::Overwrite)
        .map(|s| s.folder.clone());
    let composed = compose(&j.rows, &j.done_folders(), overwrite.as_deref(), &|f| mods.join(f).is_dir());
    j.game_missing = game_missing(&j.rows, mods);
    let mut given: HashSet<String> = HashSet::new();
    for f in &composed.enabled {
        root_plugins(&mods.join(f), &mut given);
    }
    root_plugins(&inst.game.data_dir, &mut given);
    root_plugins(&inst.paths.overwrite, &mut given);
    let mut pl = plugin_lists(&file.json.plugins, &given, &|p| inst.game.is_primary(p));
    let outside = match &file.json.collection {
        Some(_) => {
            let outside = outside_plugins(&composed.enabled, mods, &file.json.plugins, &pl.loadorder);
            for n in &outside {
                pl.loadorder.push(n.clone());
                if !inst.game.is_primary(n) {
                    pl.lines.push((n.clone(), true));
                }
            }
            outside
        }
        None => Vec::new(),
    };
    (composed, pl, outside)
}

// ------------------------------------------------------------------------------ collections

/// The plugins of the profile's enabled mods (`enabled`: folders, lowest priority first) that the
/// author's list does not name and `have` (the profile's list so far) does not hold: each once,
/// mod by mod, by name within a mod.
pub(crate) fn outside_plugins(enabled: &[String], mods: &Path, author: &PluginsIn, have: &[String]) -> Vec<String> {
    let mut known: HashSet<String> = author
        .loadorder
        .iter()
        .chain(&author.active)
        .chain(have)
        .map(|n| fold_case(n).into_owned())
        .collect();
    let mut out = Vec::new();
    for f in enabled {
        let mut names: Vec<String> = std::fs::read_dir(mods.join(f))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| super::scan::is_plugin(n))
            .collect();
        names.sort_by(|a, b| doryx_core::text::cmp_fold(a, b));
        for n in names {
            if known.insert(fold_case(&n).into_owned()) {
                out.push(n);
            }
        }
    }
    out
}

/// A collection's plugin rules as «Умная сортировка» rules of its profile: «A after B» = A below
/// B (it loads later).
pub(crate) fn collection_rules(c: &read::CollectionIn, recipe: &str) -> Vec<doryx_sort::SortRule> {
    let name = c.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(recipe);
    c.after_rules()
        .into_iter()
        .enumerate()
        .map(|(i, r)| doryx_sort::SortRule {
            id: format!("{}{}", crate::sort::PROFILE_RULE_ID, i + 1),
            kind: doryx_sort::ItemKind::Plugin,
            subject: r.plugin,
            relation: doryx_sort::Relation::Below,
            target: r.after,
            source: doryx_sort::RuleSource::User,
            note: Some(format!("Коллекция «{name}»")),
        })
        .collect()
}

/// «Свои INI профиля сделаны не из текущих настроек…» (Russian): `default` — the game folder has
/// `Skyrim_Default.ini`.
pub(crate) fn no_current_inis_note(default: bool) -> String {
    let what = if default {
        "Skyrim.ini взят из Skyrim_Default.ini игры, остальные INI пустые"
    } else {
        "INI пустые"
    };
    format!(
        "Свои INI профиля коллекции сделаны не из ваших текущих настроек игры (сборка не была открыта): {what}. Проверьте настройки игры в этом профиле."
    )
}

/// `list` (the author's plugins in their order, then `outside`) with the `outside` ones moved to
/// where `order` (the whole list after the placement) has them: each right after the plugin of
/// `list` that `order` puts before it. The author's plugins keep their order whatever `order` says.
pub(crate) fn merge_order(list: &[String], outside: &[String], order: &[String]) -> Vec<String> {
    let out_set: HashSet<String> = outside.iter().map(|n| fold_case(n).into_owned()).collect();
    let author: Vec<&String> = list.iter().filter(|n| !out_set.contains(fold_case(n).as_ref())).collect();
    let at: HashMap<String, usize> = author.iter().enumerate().map(|(i, n)| (fold_case(n).into_owned(), i)).collect();
    let mut result: Vec<String> = Vec::with_capacity(list.len());
    let mut next = 0usize;
    let mut placed: HashSet<String> = HashSet::new();
    for n in order {
        let f = fold_case(n).into_owned();
        if out_set.contains(&f) {
            if placed.insert(f) {
                let own = list.iter().find(|x| eq_fold(x, n)).unwrap_or(n);
                result.push(own.clone());
            }
        } else if let Some(&i) = at.get(&f)
            && i >= next
        {
            result.extend(author[next..=i].iter().map(|s| (*s).clone()));
            next = i + 1;
        }
    }
    result.extend(author[next..].iter().map(|s| (*s).clone()));
    result.extend(outside.iter().filter(|n| !placed.contains(fold_case(n).as_ref())).cloned());
    result
}

// ------------------------------------------------------------------------------ the recipe zip

type Zip = zip::ZipArchive<BufReader<std::fs::File>>;

fn open_zip(path: &Path) -> Result<Zip, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("Файл рецепта не открылся: {} — {e}", path.display()))?;
    zip::ZipArchive::new(BufReader::with_capacity(1 << 16, f)).map_err(|_| read::NOT_RECIPE.to_string())
}

/// A path inside a mod of the recipe: plain names only.
fn safe_rel(rel: &str) -> Option<PathBuf> {
    if !read::safe_entry(rel) {
        return None;
    }
    let mut p = PathBuf::new();
    for c in rel.split(['/', '\\']).filter(|c| !c.is_empty()) {
        if !read::plain_name(c) {
            return None;
        }
        p.push(c);
    }
    (!p.as_os_str().is_empty()).then_some(p)
}

/// Unpacks `entries` (entry name, path inside the mod) of the recipe into `dest`.
fn unpack(z: &mut Zip, entries: &[(String, String)], dest: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("Папка не создана: {} — {e}", dest.display()))?;
    for (entry, rel) in entries {
        let Some(sub) = safe_rel(rel) else {
            return Err(format!("В рецепте недопустимый путь «{rel}»."));
        };
        let to = dest.join(sub);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Папка не создана: {} — {e}", parent.display()))?;
        }
        let e = z
            .by_name(entry)
            .map_err(|e| read::damaged(&format!("файл «{entry}» не читается ({e})")))?;
        let size = e.size();
        let mut out = std::fs::File::create(&to).map_err(|e| format!("Файл не записан: {} — {e}", to.display()))?;
        let n = std::io::copy(&mut e.take(size.saturating_add(1)), &mut out)
            .map_err(|err| read::damaged(&format!("файл «{entry}» не распакован ({err})")))?;
        if n != size {
            return Err(read::damaged(&format!("файл «{entry}» не того размера")));
        }
        out.flush().map_err(|e| format!("Файл не записан: {} — {e}", to.display()))?;
    }
    Ok(())
}

/// The entries of the recipe's Overwrite (entry name, path inside it).
fn overwrite_entries(z: &mut Zip) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for i in 0..z.len() {
        let e = z
            .by_index_data(i)
            .map_err(|e| read::damaged(&format!("список файлов не читается ({e})")))?;
        if e.is_dir() {
            continue;
        }
        let Ok(name) = e.name() else { continue };
        if let Some(rel) = name.strip_prefix(read::OVERWRITE_PREFIX).filter(|r| !r.is_empty()) {
            out.push((name.to_string(), rel.to_string()));
        }
    }
    Ok(out)
}

/// A profile INI of the recipe (capped).
fn read_ini(z: &mut Zip, entry: &str) -> Result<Vec<u8>, String> {
    let e = z
        .by_name(entry)
        .map_err(|e| read::damaged(&format!("файл «{entry}» не читается ({e})")))?;
    if e.size() > MAX_INI {
        return Err(read::damaged(&format!("файл «{entry}» слишком большой")));
    }
    let mut data = Vec::new();
    e.take(MAX_INI + 1)
        .read_to_end(&mut data)
        .map_err(|err| read::damaged(&format!("файл «{entry}» не читается ({err})")))?;
    Ok(data)
}

// ------------------------------------------------------------------------------ FOMOD

/// The selections of one wizard step from the recorded choices from `at` on: the same step and
/// group names in order (case-insensitively), an option by its name, else by its name in any
/// case, else by its position in the group (`idx`: per record, a collection's `optionIdx`).
/// `None`: they do not fit. `by_index` is set when an option was found by its position.
fn replay_step(
    step: &StepView,
    rec: &[FomodStepChoice],
    idx: Option<&[Vec<i64>]>,
    at: &mut usize,
    by_index: &mut bool,
) -> Option<HashMap<String, Vec<String>>> {
    let mut sel = HashMap::new();
    for g in &step.groups {
        let c = rec.get(*at)?;
        if !eq_fold(&c.step, &step.name) || !eq_fold(&c.group, &g.name) {
            return None;
        }
        let positions = idx.and_then(|i| i.get(*at));
        let mut used: HashSet<usize> = HashSet::new();
        let mut ids = Vec::new();
        for (j, o) in c.options.iter().enumerate() {
            let free = |k: &usize| !used.contains(k);
            let k = g
                .options
                .iter()
                .enumerate()
                .find(|(k, x)| x.name == *o && free(k))
                .or_else(|| g.options.iter().enumerate().find(|(k, x)| eq_fold(&x.name, o) && free(k)))
                .map(|(k, _)| k)
                .or_else(|| {
                    let k = usize::try_from(*positions?.get(j)?).ok()?;
                    (k < g.options.len() && free(&k)).then(|| {
                        *by_index = true;
                        k
                    })
                })?;
            used.insert(k);
            ids.push(g.options[k].id.clone());
        }
        sel.insert(g.id.clone(), ids);
        *at += 1;
    }
    Some(sel)
}

/// The options' positions a line's record carries (a collection's), one list per record.
fn recorded_idx(line: &Line) -> Option<&[Vec<i64>]> {
    line.fomod.as_ref()?.option_idx.as_deref()
}

/// The recorded choices of a line, as the recipe carries them.
fn recorded(line: &Line) -> Option<Vec<FomodStepChoice>> {
    line.fomod.as_ref().map(|f| {
        f.steps
            .iter()
            .map(|s| FomodStepChoice {
                step: s.step.clone(),
                group: s.group.clone(),
                options: s.options.clone(),
            })
            .collect()
    })
}

/// `meta.ini` of an installed line: the recipe's Nexus page, file and version when the archive
/// has no `.meta` that names them.
fn fill_meta(m: &mut ModMeta, line: &Line, download: Option<&DownloadMeta>) {
    let Source::Nexus { mod_id, file_id, version, .. } = &line.source else {
        return;
    };
    let known = download.is_some_and(|d| d.mod_id.is_some());
    if !known {
        m.mod_id = *mod_id;
        if m.game_name.trim().is_empty() {
            m.game_name = "SkyrimSE".into();
        }
        if m.repository.trim().is_empty() {
            m.repository = "Nexus".into();
        }
        if let Some(f) = file_id {
            m.installed_file = Some((*mod_id, *f));
        }
    }
    if download.is_none_or(|d| d.version.is_none())
        && let Some(v) = version
    {
        m.version = v.clone();
    }
}

impl Core {
    /// Opens a FOMOD session of `archive` with its choices made: the recipe's (`rec`) when they
    /// fit, else DXMod's own. Returns the finished session and who chose (`None`: the installer
    /// had nothing to choose).
    fn recipe_fomod(
        &self,
        archive: &Path,
        rec: Option<&[FomodStepChoice]>,
        idx: Option<&[Vec<i64>]>,
        rt: Option<GameRt>,
    ) -> Result<(String, Option<FomodHow>), String> {
        let path = archive.display().to_string();
        if let Some(rec) = rec
            && let Some((sid, by_index)) = self.fomod_replay(&path, rec, idx)
        {
            return Ok((sid, Some(if by_index { FomodHow::Index } else { FomodHow::Recipe })));
        }
        let how = if rec.is_some() { FomodHow::Misfit } else { FomodHow::Auto };
        let mut next = self.fomod_start(&path).map_err(|e| e.0)?;
        let mut steps = 0usize;
        loop {
            match next {
                FomodNext::Done { summary } => {
                    return Ok((summary.session, (steps > 0).then_some(how)));
                }
                FomodNext::Step { step } => {
                    steps += 1;
                    let choice = match (steps > MAX_FOMOD_STEPS, rt) {
                        (true, _) => Err("у установщика слишком много шагов".to_string()),
                        (false, Some(rt)) => auto_select(&step.step, rt),
                        (false, None) => Err("версия игры не определена".to_string()),
                    };
                    let choice = match choice {
                        Ok(c) => c,
                        Err(why) => {
                            let _ = self.fomod_cancel(&step.session);
                            return Err(format!("{MANUAL_CHOICE} ({why})."));
                        }
                    };
                    next = match self.fomod_next(&step.session, &choice.selections) {
                        Ok(n) => n,
                        Err(e) => {
                            let _ = self.fomod_cancel(&step.session);
                            return Err(format!("{MANUAL_CHOICE} ({}).", e.0));
                        }
                    };
                }
            }
        }
    }

    /// The wizard walked with the recorded choices (and whether an option was found by its
    /// position); `None` (the session dropped) when they do not fit: another step or group, an
    /// option it does not have, a choice it refuses, steps of the record not reached.
    fn fomod_replay(&self, path: &str, rec: &[FomodStepChoice], idx: Option<&[Vec<i64>]>) -> Option<(String, bool)> {
        let mut next = self.fomod_start(path).ok()?;
        let mut at = 0usize;
        let mut by_index = false;
        for _ in 0..=MAX_FOMOD_STEPS {
            match next {
                FomodNext::Done { summary } => {
                    if at == rec.len() {
                        return Some((summary.session, by_index));
                    }
                    let _ = self.fomod_cancel(&summary.session);
                    return None;
                }
                FomodNext::Step { step } => {
                    let Some(sel) = replay_step(&step.step, rec, idx, &mut at, &mut by_index) else {
                        let _ = self.fomod_cancel(&step.session);
                        return None;
                    };
                    next = match self.fomod_next(&step.session, &sel) {
                        Ok(n) => n,
                        Err(_) => {
                            let _ = self.fomod_cancel(&step.session);
                            return None;
                        }
                    };
                }
            }
        }
        if let FomodNext::Step { step } = next {
            let _ = self.fomod_cancel(&step.session);
        }
        None
    }

    // -------------------------------------------------------------------------- the run

    /// The moment an install starts: a stop after it ends that install.
    pub fn recipe_install_ticket(&self) -> u64 {
        self.recipes.run.stops.load(Ordering::SeqCst)
    }

    /// `stopRecipeInstall`: the running install ends before its next step; what is done stays.
    pub fn stop_recipe_install(&self) {
        self.recipes.run.stops.fetch_add(1, Ordering::SeqCst);
        self.recipes.run.stop.store(true, Ordering::SeqCst);
    }

    /// Marks an install running (`ticket`: a run, whose stop flag starts from it).
    fn recipe_run_begin(&self, ticket: Option<u64>) -> AppResult<RunGuard<'_>> {
        let rt = &self.recipes.run;
        {
            let mut r = lock(&rt.running);
            if *r {
                return Err(AppError::new(RUNNING));
            }
            *r = true;
        }
        let guard = RunGuard(rt);
        if let Some(t) = ticket {
            rt.stop.store(rt.stops.load(Ordering::SeqCst) != t, Ordering::SeqCst);
        }
        Ok(guard)
    }

    fn recipe_save(&self, ctx: &Ctx, j: &Journal) -> Result<(), String> {
        std::fs::create_dir_all(&ctx.dir).map_err(|e| format!("Папка журнала не создана: {} — {e}", ctx.dir.display()))?;
        let data = serde_json::to_vec_pretty(j).map_err(|e| format!("Журнал не записан: {e}"))?;
        write_durable(&ctx.dir.join(JOURNAL), &data)
            .map_err(|e| format!("Журнал установки не записан: {} — {e}", ctx.dir.display()))?;
        *lock(&self.recipes.run.live) = Some(j.clone());
        Ok(())
    }

    fn recipe_ctx(&self, id: &str) -> AppResult<Ctx> {
        let inst = self.with_session(|s| Ok(s.instance.clone()))?;
        let rt = self
            .detected_runtime()
            .ok()
            .and_then(|r| crate::starter::game_rt(r.key));
        Ok(Ctx { rt, ..Ctx::of(inst, id) })
    }

    fn active_profile(&self) -> Option<String> {
        self.with_session(|s| Ok(s.profile.name.clone())).ok()
    }

    /// `installRecipe`: the click is the consent (see the module docs).
    pub fn install_recipe(&self, opts: &RecipeInstallOptions) -> AppResult<RecipeInstallRun> {
        self.install_recipe_since(opts, self.recipe_install_ticket())
    }

    /// [`Core::install_recipe`] started at `ticket`.
    pub fn install_recipe_since(&self, opts: &RecipeInstallOptions, ticket: u64) -> AppResult<RecipeInstallRun> {
        self.wait_ready();
        let t = Instant::now();
        let path = super::install::check_path(&opts.path)?;
        let _run = self.recipe_run_begin(Some(ticket))?;
        let now = FileKey::of(&path);
        if now.is_none() || self.planned_recipe(&path) != now {
            return Err(AppError::new(CHANGED));
        }
        if let Some(r) = self.build_write_refusal(SERVICE) {
            return Err(AppError::new(r));
        }
        let task = self
            .events
            .task_with_outcome(TASK_INSTALL, "Установка рецепта", TaskOutcome::Failed);
        task.progress(Some(0.0), Some("Сверка со сборкой".into()));
        let p = self.recipe_plan_with(opts, &|_, d| task.progress(Some(0.0), Some(d)))?;
        if p.file_key.is_none() || p.file_key != now {
            return Err(AppError::new(CHANGED));
        }
        if let Some(problem) = &p.plan.profile.problem {
            return Err(AppError::new(problem.clone()));
        }
        space_check(&p)?;
        let id = run_id(&p.plan.recipe.name, &path);
        let ctx = self.recipe_ctx(&id)?;
        let mut old = read_journal(&ctx.dir);
        if let Ok(Some(o)) = &mut old {
            settle(o, &ctx);
        }
        if let Ok(Some(old)) = &old
            && old.made_something()
            && old.pending()
        {
            return Err(AppError::new(UNFINISHED));
        }
        if !matches!(old, Ok(None)) {
            // A finished, undone or empty install of the recipe (or a journal that cannot be read):
            // kept beside the new one.
            let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
            let what = if old.is_ok() { "progress" } else { "progress.damaged" };
            let to = ctx.dir.join(format!("{what}-{stamp}.json"));
            crate::timeline::store::durable_rename(&ctx.dir.join(JOURNAL), &to)
                .map_err(|e| AppError::new(format!("Старый журнал установки не отложен: {e}")))?;
        }
        let key = now.expect("checked above");
        let mut j = new_journal(&id, &path, &p, &key, self.active_profile(), &ctx, opts);
        self.recipe_save(&ctx, &j).map_err(AppError::new)?;
        // The other profiles' timelines: these folders are DXMod's, not changes of theirs.
        self.timeline_folders_outside(&ctx.inst, &own_folders(&j, &ctx.inst.paths.mods));
        self.log(&format!(
            "recipes: install of «{}» into the new profile «{}» began ({} steps)",
            j.recipe,
            j.profile,
            j.steps.len()
        ));
        Ok(self.recipe_run(&ctx, &mut j, &p.file, &path, &task, t))
    }

    /// `resumeRecipeInstall`: «Продолжить» a stopped or cut install.
    pub fn resume_recipe_install(&self, id: &str) -> AppResult<RecipeInstallRun> {
        self.resume_recipe_install_since(id, self.recipe_install_ticket())
    }

    /// [`Core::resume_recipe_install`] started at `ticket`.
    pub fn resume_recipe_install_since(&self, id: &str, ticket: u64) -> AppResult<RecipeInstallRun> {
        self.wait_ready();
        let t = Instant::now();
        let _run = self.recipe_run_begin(Some(ticket))?;
        if !read::plain_name(id) {
            return Err(AppError::new(NO_RUN));
        }
        let ctx = self.recipe_ctx(id)?;
        let mut j = read_journal(&ctx.dir).map_err(AppError::new)?.ok_or_else(|| AppError::new(NO_RUN))?;
        let mut look = j.clone();
        settle(&mut look, &ctx);
        let resumable = matches!(look.state, RunState::Running | RunState::Stopped | RunState::Failed) && look.pending();
        if !resumable {
            return Err(AppError::new(NOTHING_TO_RESUME));
        }
        if let Some(r) = self.build_write_refusal(SERVICE) {
            return Err(AppError::new(r));
        }
        let path = PathBuf::from(&j.path);
        let same = FileKey::of(&path).is_some_and(|k| k.len == j.recipe_len && nanos(k.modified) == j.recipe_modified);
        if !same {
            return Err(AppError::new(CHANGED_SINCE));
        }
        let task = self
            .events
            .task_with_outcome(TASK_INSTALL, "Установка рецепта", TaskOutcome::Failed);
        task.progress(Some(0.0), Some("Чтение рецепта".into()));
        let (_, _, file) = self.recipe_file(&path, &|_, d| task.progress(Some(0.0), Some(d)))?;
        // What a cut left: the staging folders go; a step whose folder is in place is done.
        let work = ctx.work(id);
        if work.exists() {
            std::fs::remove_dir_all(&work)
                .map_err(|e| AppError::new(format!("Недоделанная папка не убрана: {} — {e}", work.display())))?;
        }
        settle(&mut j, &ctx);
        j.state = RunState::Running;
        j.error = None;
        j.ended_at = None;
        self.recipe_save(&ctx, &j).map_err(AppError::new)?;
        self.timeline_folders_outside(&ctx.inst, &own_folders(&j, &ctx.inst.paths.mods));
        self.log(&format!("recipes: install of «{}» goes on ({id})", j.recipe));
        Ok(self.recipe_run(&ctx, &mut j, &file, &path, &task, t))
    }

    /// The steps not done and the profile; never fails (a problem ends the run as `failed`).
    fn recipe_run(
        &self,
        ctx: &Ctx,
        j: &mut Journal,
        file: &RecipeFile,
        path: &Path,
        task: &crate::events::TaskGuard<'_>,
        t: Instant,
    ) -> RecipeInstallRun {
        let total = j.steps.len() + 1;
        let mut zip: Option<Zip> = None;
        let mut changed = false;
        for i in 0..j.steps.len() {
            if matches!(j.steps[i].state, StepState::Done | StepState::Failed) {
                continue;
            }
            if self.recipes.run.stop.load(Ordering::SeqCst) {
                j.state = RunState::Stopped;
                break;
            }
            if let Some(r) = self.build_write_refusal(SERVICE) {
                j.state = RunState::Failed;
                j.error = Some(r);
                break;
            }
            task.progress(
                Some(i as f64 / total as f64),
                Some(format!("{} · {} из {total}", j.steps[i].name, i + 1)),
            );
            j.steps[i].state = StepState::Working;
            if let Err(e) = self.recipe_save(ctx, j) {
                j.steps[i].state = StepState::Pending;
                j.state = RunState::Failed;
                j.error = Some(e);
                break;
            }
            let r = {
                let _busy = lock(&self.install.busy);
                let (id, step) = (j.id.clone(), j.steps[i].clone());
                self.recipe_step(ctx, &id, &step, file, path, &mut zip, &mut |out| {
                    keep_outcome(j, i, out);
                    self.recipe_save(ctx, j)
                })
            };
            let s = &mut j.steps[i];
            match r {
                Ok(out) => {
                    s.done(out);
                    changed = true;
                }
                Err(e) => {
                    self.log(&format!("recipes: «{}» not installed: {e}", s.name));
                    s.state = StepState::Failed;
                    s.error = Some(e);
                }
            }
            if let Err(e) = self.recipe_save(ctx, j) {
                j.state = RunState::Failed;
                j.error = Some(e);
                break;
            }
            #[cfg(test)]
            {
                let hook = lock(&self.recipes.run.hooks).after_step.clone();
                if let Some(h) = hook {
                    h(i);
                }
            }
        }
        if j.state == RunState::Running && !j.profile_made && self.recipes.run.stop.load(Ordering::SeqCst) {
            j.state = RunState::Stopped;
        }
        // MO2 or the game may have started during the last mod.
        if j.state == RunState::Running
            && !j.profile_made
            && let Some(r) = self.build_write_refusal(SERVICE)
        {
            j.state = RunState::Failed;
            j.error = Some(r);
        }
        if j.state == RunState::Running {
            task.progress(
                Some(j.steps.len() as f64 / total as f64),
                Some(format!("Профиль «{}» · {total} из {total}", j.profile)),
            );
            match self.recipe_profile(ctx, j, file, path) {
                Ok(()) => changed = true,
                Err(e) => {
                    j.state = RunState::Failed;
                    j.error = Some(e);
                }
            }
        }
        if j.state == RunState::Running && !j.event {
            let rec = crate::timeline::Rec {
                title: Some(format!("Установка рецепта «{}»", j.recipe)),
                detail: Some(event_detail(j)),
                always: true,
                ..crate::timeline::Rec::new(TimelineEventKind::Recipe)
            };
            if self.timeline_record_profile(&ctx.inst, &j.profile, rec).is_none() {
                self.log("recipes: the timeline event of the new profile was not recorded");
            }
            j.event = true;
        }
        // E3: the recipe's missing Nexus files, each into its place as it arrives.
        if j.state == RunState::Running && j.fetch.is_some() {
            changed |= self.recipe_fetch(ctx, j, file, path, task);
        }
        if j.state == RunState::Running {
            j.state = RunState::Done;
        }
        j.ended_at = Some(now_iso());
        j.ms = j.ms.saturating_add(t.elapsed().as_millis() as u64);
        if let Err(e) = self.recipe_save(ctx, j) {
            self.log(&format!("recipes: {e}"));
            j.notes.push(e);
        }
        task.set_outcome(Some(match j.state {
            RunState::Done => TaskOutcome::Done,
            RunState::Stopped => TaskOutcome::Cancelled,
            _ => TaskOutcome::Failed,
        }));
        if changed {
            self.recipe_reload_session();
        }
        let out = to_api(j, false, self.active_profile().as_deref());
        self.log(&format!(
            "recipes: install of «{}» ended {:?}: {} made, {} failed, {} in the profile, {} ms",
            j.recipe,
            j.state,
            out.installed,
            out.failed.len(),
            out.in_profile,
            j.ms
        ));
        out
    }

    /// Tests: one install step of archive `archive` (a file name in Downloads) into mods folder
    /// `folder`, as a recipe without a line for it runs it (no recipe file read).
    #[cfg(test)]
    pub(crate) fn recipe_archive_step_for_test(&self, archive: &str, folder: &str) -> Result<u64, String> {
        let inst = self.with_session(|s| Ok(s.instance.clone())).map_err(|e| e.0)?;
        let id = "test-step";
        let ctx = Ctx::of(inst, id);
        let step = Step {
            kind: StepKind::Install,
            name: folder.into(),
            folder: folder.into(),
            line: None,
            archive: Some(archive.into()),
            state: StepState::Working,
            error: None,
            fomod: None,
            bytes: 0,
            fetched: false,
            patches: Vec::new(),
            replicate: None,
            newer: false,
        };
        let json = serde_json::from_value(serde_json::json!({"format": "dxmod-recipe", "schema": 1, "game": {"id": "SkyrimSE"}}))
            .map_err(|e| e.to_string())?;
        let file = RecipeFile { json, lines: Vec::new(), readme: None, inis: Vec::new(), overwrite_files: 0, overwrite_bytes: 0 };
        self.recipe_step(&ctx, id, &step, &file, Path::new(""), &mut None, &mut |_| Ok(())).map(|out| out.bytes)
    }

    /// Makes the folder of one step (see the module docs); returns its size, who chose its FOMOD
    /// options and what became of the collection's patches (E4). `keep` writes the outcome into the
    /// journal right before the folder is renamed into mods (a cut after the rename keeps it); its
    /// error fails the step, nothing renamed.
    #[allow(clippy::too_many_arguments)]
    fn recipe_step(
        &self,
        ctx: &Ctx,
        id: &str,
        step: &Step,
        file: &RecipeFile,
        path: &Path,
        zip: &mut Option<Zip>,
        keep: &mut dyn FnMut(&StepOut) -> Result<(), String>,
    ) -> Result<StepOut, String> {
        let mods = &ctx.inst.paths.mods;
        let target = mods.join(&step.folder);
        if std::fs::symlink_metadata(&target).is_ok() {
            return Err(format!("Папка «{}» уже есть в сборке: мод не поставлен поверх неё.", step.folder));
        }
        let work = ctx.work(id);
        if work.exists() {
            std::fs::remove_dir_all(&work).map_err(|e| format!("Недоделанная папка не убрана: {} — {e}", work.display()))?;
        }
        std::fs::create_dir_all(&work).map_err(|e| format!("Папка не создана: {} — {e}", work.display()))?;
        if work.starts_with(mods) {
            crate::uninstall::set_hidden(&work);
        }
        let dest = work.join("mods");
        let line = step.line.and_then(|i| file.lines.get(i));
        let mut how = None;
        let mut replicate = None;
        let mut notes = Vec::new();
        let mut record: Option<(String, Vec<FomodStepChoice>)> = None;
        // MO2 parity part 3 stage 2: the BAIN packages installed (the default choice).
        let mut bain_record: Option<(String, Vec<String>)> = None;
        let staged = match step.kind {
            StepKind::Install => {
                let name = step.archive.as_deref().ok_or("В плане нет архива этого мода.")?;
                let archive = ctx.inst.paths.downloads.join(name);
                if !archive.is_file() {
                    return Err(format!("Архива «{name}» больше нет в «Загрузках»."));
                }
                let download = DownloadMeta::read_for(&archive);
                let fill = |m: &mut ModMeta| {
                    if let Some(l) = line {
                        fill_meta(m, l, download.as_ref());
                    }
                };
                if let Some(l) = line.filter(|l| !l.hashes.is_empty()) {
                    // E4 «как у автора»: by the author's list, no installer (its choices unused).
                    let staged = self
                        .stage_list_mod_with(&archive, &step.folder, &dest, &l.hashes, &fill)
                        .map_err(|e| e.0)?;
                    replicate = Some(staged.missing);
                    notes = staged
                        .outside
                        .iter()
                        .map(|p| format!("Путь «{p}» в списке автора ведёт за пределы папки мода — файл не поставлен."))
                        .collect();
                    staged.dir
                } else if self.archive_is_fomod(&archive).map_err(|e| e.0)? {
                    let rec = line.and_then(recorded);
                    let (sid, h) = self.recipe_fomod(&archive, rec.as_deref(), line.and_then(recorded_idx), ctx.rt)?;
                    how = h;
                    let r = self.stage_fomod_mod_with(&sid, &step.folder, &dest, "Установка рецепта: распаковка", &fill);
                    let _ = self.fomod_cancel(&sid);
                    let (dir, _, choices) = r.map_err(|e| e.0)?;
                    record = Some((name.to_string(), choices));
                    dir
                } else {
                    let (dir, bain) = self.stage_archive_mod_with(&archive, &step.folder, &dest, &fill).map_err(|e| e.0)?;
                    bain_record = bain.map(|packages| (name.to_string(), packages));
                    dir
                }
            }
            StepKind::Bundled => {
                let Some(Source::Bundle { files, dir, .. }) = line.map(|l| &l.source) else {
                    return Err("В рецепте нет файлов этого мода.".into());
                };
                if files.is_empty() {
                    return Err("В рецепте нет файлов этого мода.".into());
                }
                let entries: Vec<(String, String)> = files.iter().map(|f| (format!("{dir}{}", f.rel), f.rel.clone())).collect();
                if zip.is_none() {
                    *zip = Some(open_zip(path)?);
                }
                let z = zip.as_mut().expect("opened above");
                let to = dest.join(&step.folder);
                unpack(z, &entries, &to)?;
                to
            }
            StepKind::Overwrite => {
                if zip.is_none() {
                    *zip = Some(open_zip(path)?);
                }
                let z = zip.as_mut().expect("opened above");
                let entries = overwrite_entries(z)?;
                let to = dest.join(&step.folder);
                unpack(z, &entries, &to)?;
                to
            }
        };
        #[cfg(test)]
        lock(&self.recipes.run.hooks).staged.push(step.folder.clone());
        if !staged.file_name().is_some_and(|n| n.to_string_lossy() == step.folder) {
            let _ = std::fs::remove_dir_all(&work);
            return Err(format!("Папку «{}» не удалось назвать так, как в рецепте.", step.folder));
        }
        // E4: the collection's binary patches, on the staged folder (a cut here leaves only the
        // staging, made again on «Продолжить»).
        let mut patch_out = Vec::new();
        if let Some(l) = line.filter(|l| !l.patches.is_empty()) {
            if zip.is_none() {
                match open_zip(path) {
                    Ok(z) => *zip = Some(z),
                    Err(e) => {
                        let _ = std::fs::remove_dir_all(&work);
                        return Err(e);
                    }
                }
            }
            let z = zip.as_mut().expect("opened above");
            patch_out = patches::apply(&staged, &l.patches, z, step.newer, &work);
        }
        let out = StepOut {
            bytes: crate::state::dir_size(&staged),
            how,
            patches: patch_out,
            replicate,
            notes,
        };
        if out.has_outcome()
            && let Err(e) = keep(&out)
        {
            let _ = std::fs::remove_dir_all(&work);
            return Err(e);
        }
        #[cfg(test)]
        {
            let hook = lock(&self.recipes.run.hooks).before_move.clone();
            if let Some(h) = hook {
                h(&step.folder);
            }
        }
        let moved = durable_rename_dir(&staged, &target);
        let _ = std::fs::remove_dir_all(&work);
        moved.map_err(|e| format!("Папка мода не перенесена в папку модов: {e}"))?;
        if let Some((archive, steps)) = record
            && let Err(e) = fomod_choices::record(&ctx.dxmod, &step.folder, &archive, steps)
        {
            self.log(&format!("recipes: the FOMOD choices of «{}» not recorded: {e}", step.folder));
        }
        if let Some((archive, packages)) = bain_record
            && let Err(e) = crate::install::bain::record(&ctx.dxmod, &step.folder, &archive, packages)
        {
            self.log(&format!("recipes: the BAIN packages of «{}» not recorded: {e}", step.folder));
        }
        Ok(out)
    }

    /// The new profile (see the module docs).
    fn recipe_profile(&self, ctx: &Ctx, j: &mut Journal, file: &RecipeFile, path: &Path) -> Result<(), String> {
        if j.profile_made {
            return Ok(());
        }
        let inst = &ctx.inst;
        let mods = &inst.paths.mods;
        let target = inst.profile_dir(&j.profile);
        let staging = ctx.profile_staging(&j.id);
        if j.profile_pending && target.is_dir() && !staging.exists() {
            // Renamed in before a cut.
            j.profile_made = true;
            return self.recipe_save(ctx, j);
        }
        if std::fs::symlink_metadata(&target).is_ok() {
            return Err(format!("Профиль «{}» уже есть: рецепт ставится только в новый профиль.", j.profile));
        }
        // Separator folders the build lacks.
        let missing: Vec<String> = j
            .rows
            .iter()
            .filter(|r| r.action == Act::Separator)
            .filter(|r| std::fs::symlink_metadata(mods.join(&r.folder)).is_err())
            .map(|r| r.folder.clone())
            .collect();
        if !missing.is_empty() {
            for m in &missing {
                if !j.separators.iter().any(|s| eq_fold(s, m)) {
                    j.separators.push(m.clone());
                }
            }
            self.recipe_save(ctx, j)?;
            for m in &missing {
                let dir = mods.join(m);
                match std::fs::create_dir(&dir) {
                    Ok(()) => write_durable(&dir.join("meta.ini"), doryx_insight::sections::SEPARATOR_META_INI.as_bytes())
                        .map_err(|e| format!("Разделитель не создан: {} — {e}", dir.display()))?,
                    // Made by someone else meanwhile: used as it is, not this install's.
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        j.separators.retain(|s| !eq_fold(s, m));
                        self.recipe_save(ctx, j)?;
                    }
                    Err(e) => return Err(format!("Разделитель не создан: {} — {e}", dir.display())),
                }
            }
        }
        // The lists.
        let (composed, mut pl, outside) = recipe_lists(inst, j, file);
        let modlist = doryx_core::modlist::serialize_modlist(composed.lines.iter().map(|(n, p)| (n.as_str(), *p))).map_err(list_err)?;
        let plugins_txt = doryx_core::pluginlists::serialize_plugins_txt(
            pl.lines.iter().map(|(n, a)| (n.as_str(), *a)),
            doryx_core::platform::ansi_code_page(),
        )
        .map_err(list_err)?;
        let loadorder = doryx_core::pluginlists::serialize_loadorder_txt(pl.loadorder.iter().map(String::as_str)).map_err(list_err)?;
        let locked = doryx_core::pluginlists::serialize_lockedorder_txt(&pl.locked).map_err(list_err)?;
        // Built aside, renamed in at once.
        if staging.exists() {
            std::fs::remove_dir_all(&staging).map_err(|e| format!("Недоделанный профиль не убран: {} — {e}", staging.display()))?;
        }
        std::fs::create_dir_all(&staging).map_err(|e| format!("Папка профиля не создана: {} — {e}", staging.display()))?;
        if !staging.starts_with(&ctx.dir) {
            crate::uninstall::set_hidden(&staging);
        }
        let put = |name: &str, data: &[u8]| {
            write_durable(&staging.join(name), data).map_err(|e| format!("Файл профиля {name} не записан: {e}"))
        };
        put("modlist.txt", &modlist)?;
        put("plugins.txt", &plugins_txt.bytes)?;
        put("loadorder.txt", &loadorder)?;
        put("lockedorder.txt", &locked)?;
        if !file.inis.is_empty() {
            let mut z = open_zip(path)?;
            for ini in &file.inis {
                if let Some(at) = file.json.profile.files.iter().find(|(k, _)| eq_fold(k, ini)).map(|(_, v)| v) {
                    put(ini, &read_ini(&mut z, at)?)?;
                }
            }
        }
        let mut settings = file.json.profile.settings.clone();
        if let Some(c) = &file.json.collection {
            let mut done = self.collection_profile(ctx, j, file, path, c, &staging, &mut settings)?;
            done.plugins_placed = self.place_collection_outside(inst, &staging, j, c, file, &mut pl, &outside, &put)?;
            done.plugins_enabled = outside.clone();
            j.collection = Some(done);
        }
        put("settings.ini", &settings_ini(&settings))?;
        j.profile_pending = true;
        j.in_profile = composed.in_profile;
        j.kept = composed.kept;
        j.plugins_written = pl.loadorder.len();
        j.left_out = pl.left_out;
        if !plugins_txt.unencodable.is_empty() {
            j.notes.push(format!(
                "Имена плагинов, которые plugins.txt не может хранить (кодировка Windows): {} — они не включены.",
                plugins_txt.unencodable.join(", ")
            ));
        }
        self.recipe_save(ctx, j)?;
        durable_rename_dir(&staging, &target).map_err(|e| format!("Профиль не перенесён в папку профилей: {e}"))?;
        j.profile_made = true;
        self.recipe_save(ctx, j)
    }

    /// A collection's plugins `outside` the author's list placed by «Умная сортировка» in the
    /// profile whose lists are in `staging` (as `j.profile`), with the build's rules and the
    /// collection's; when the order changed, `pl` and the plugin lists in `staging` (through
    /// `put`) follow it. Returns how many moved; a sort that fails is a note (they stay at the end).
    #[allow(clippy::too_many_arguments)]
    fn place_collection_outside(
        &self,
        inst: &Instance,
        staging: &Path,
        j: &mut Journal,
        c: &read::CollectionIn,
        file: &RecipeFile,
        pl: &mut PluginOut,
        outside: &[String],
        put: &PutFile<'_>,
    ) -> Result<usize, String> {
        if outside.is_empty() {
            return Ok(0);
        }
        let rules = crate::sort::read_user_rules(inst)
            .unwrap_or_default()
            .into_iter()
            .chain(collection_rules(c, &file.json.name))
            .collect::<Vec<_>>();
        match self.place_outside(inst, staging, &j.profile, outside, &rules) {
            Ok((order, placed)) => {
                let order = merge_order(&pl.loadorder, outside, &order);
                if order != pl.loadorder {
                    let active: HashMap<String, bool> = pl.lines.iter().map(|(n, a)| (fold_case(n).into_owned(), *a)).collect();
                    pl.lines = order
                        .iter()
                        .filter_map(|n| active.get(fold_case(n).as_ref()).map(|a| (n.clone(), *a)))
                        .collect();
                    pl.loadorder = order;
                    let plugins_txt = doryx_core::pluginlists::serialize_plugins_txt(
                        pl.lines.iter().map(|(n, a)| (n.as_str(), *a)),
                        doryx_core::platform::ansi_code_page(),
                    )
                    .map_err(list_err)?;
                    put("plugins.txt", &plugins_txt.bytes)?;
                    put(
                        "loadorder.txt",
                        &doryx_core::pluginlists::serialize_loadorder_txt(pl.loadorder.iter().map(String::as_str)).map_err(list_err)?,
                    )?;
                }
                Ok(placed)
            }
            Err(e) => {
                self.log(&format!("recipes: plugins outside the collection's list not placed: {e}"));
                let note = format!(
                    "Плагины вне списка автора включены, но остались в конце списка: «Умная сортировка» их не расставила ({e})."
                );
                if !j.notes.contains(&note) {
                    j.notes.push(note);
                }
                Ok(0)
            }
        }
    }

    /// A collection's part of its new profile, written into `staging` before it is renamed in:
    /// its own INIs (copies of the INIs the game uses now: the open profile's own, else My Games,
    /// else `Skyrim_Default.ini`) and saves folder, the INI tweaks (the tweak's keys only, through
    /// [`IniDoc`] with its check; the optional ones skipped), the plugin rules
    /// (`dxmod-sort-rules.json`). `settings` gets local INIs and saves when the recipe leaves them
    /// unsaid. Every attempt starts from a fresh `staging`, so a tweak is never applied twice.
    #[allow(clippy::too_many_arguments)]
    fn collection_profile(
        &self,
        ctx: &Ctx,
        j: &mut Journal,
        file: &RecipeFile,
        path: &Path,
        c: &read::CollectionIn,
        staging: &Path,
        settings: &mut read::ProfileSettingsIn,
    ) -> Result<CollJ, String> {
        let inst = &ctx.inst;
        let mut out = CollJ { groups: c.groups(), ..CollJ::default() };
        settings.local_settings.get_or_insert(true);
        settings.local_saves.get_or_insert(true);
        if settings.local_settings == Some(true) {
            let from = self.with_session(|s| Ok(self.pf_current_inis(s))).unwrap_or_default();
            crate::profiles::files::fill_inis(staging, &from, &inst.game.path)
                .map_err(|e| format!("INI профиля не скопированы: {e}"))?;
            if from.is_empty() {
                // No open build to copy from: Skyrim_Default.ini or empty files, not the player's own.
                self.log("recipes: the collection's profile INIs made without the current ones (no session)");
                let note = no_current_inis_note(crate::launch::find_file_ci(&inst.game.path, "Skyrim_Default.ini").is_some());
                if !j.notes.contains(&note) {
                    j.notes.push(note);
                }
            }
        }
        if settings.local_saves == Some(true) {
            let saves = staging.join(crate::profiles::files::SAVES);
            std::fs::create_dir_all(&saves).map_err(|e| format!("Папка сохранений не создана: {} — {e}", saves.display()))?;
        }
        // The INI tweaks, in the recipe's order.
        let mut zip: Option<Zip> = None;
        for t in &c.ini_tweaks {
            if t.optional {
                out.optional_skipped.push(t.name.clone());
                continue;
            }
            match self.apply_tweak(t, staging, path, &mut zip) {
                Ok(()) => out.applied.push(t.name.clone()),
                Err(why) => {
                    self.log(&format!("recipes: the INI tweak «{}» not applied: {why}", t.name));
                    out.failed.push((t.name.clone(), why));
                }
            }
        }
        // The plugin rules: this profile's only.
        let rules = collection_rules(c, &file.json.name);
        if !rules.is_empty() {
            write_durable(&staging.join(crate::sort::PROFILE_RULES_FILE), &crate::sort::rules_file_bytes(&rules))
                .map_err(|e| format!("Правила коллекции для профиля «{}» не записаны: {e}", j.profile))?;
        }
        out.rules = rules.len();
        Ok(out)
    }

    /// One INI tweak applied to the profile INI it names in `staging` (Russian why not).
    fn apply_tweak(&self, t: &read::IniTweakIn, staging: &Path, path: &Path, zip: &mut Option<Zip>) -> Result<(), String> {
        let target = match read::tweak_target(&t.name) {
            Ok(target) => target,
            Err(named) if named.is_empty() => {
                return Err("В имени правки нет целевого INI (нужно «… [Skyrim].ini»).".into());
            }
            Err(named) => {
                return Err(format!(
                    "Неизвестный INI «{named}»: у профиля есть только {}.",
                    super::scan::PROFILE_INIS.join(", ")
                ));
            }
        };
        let Some(ini) = crate::launch::find_file_ci(staging, target) else {
            return Err(format!("У профиля нет своего {target}."));
        };
        if !read::safe_entry(&t.path) {
            return Err(format!("В рецепте недопустимый путь «{}».", t.path));
        }
        if zip.is_none() {
            *zip = Some(open_zip(path)?);
        }
        let tweak = read_ini(zip.as_mut().expect("opened above"), &t.path)?;
        let entries = IniDoc::parse(&tweak).entries();
        if entries.is_empty() {
            return Err("В правке нет ни одного ключа.".into());
        }
        let mut edits = Vec::with_capacity(entries.len());
        for e in entries {
            let Some(section) = e.section else {
                return Err(format!("Ключ {} записан вне раздела: DXMod не знает, куда его поставить.", e.key));
            };
            edits.push(Edit::Ensure { section, key: e.key, value: e.value });
        }
        let data = std::fs::read(&ini).map_err(|e| format!("{target} не прочитан: {e}"))?;
        let bytes = IniDoc::parse(&data).apply(&edits).map_err(|e| e.to_string())?;
        write_durable(&ini, &bytes).map_err(|e| format!("{target} не записан: {e}"))
    }

    /// The plugins `outside` of the profile built in `staging` (shown as `profile`) placed by
    /// «Умная сортировка» («fix», as a new mod's plugins: every other plugin stays where it is)
    /// with `rules`. Returns the whole list's order after it and how many of them moved.
    fn place_outside(
        &self,
        inst: &Instance,
        staging: &Path,
        profile: &str,
        outside: &[String],
        rules: &[doryx_sort::SortRule],
    ) -> Result<(Vec<String>, usize), String> {
        #[cfg(test)]
        if let Some(e) = lock(&self.recipes.run.hooks).place_error.clone() {
            return Err(e);
        }
        let (Some(parent), Some(name)) = (staging.parent(), staging.file_name()) else {
            return Err("папка профиля не найдена".into());
        };
        // The profile is read where it is built.
        let mut aside = inst.clone();
        aside.paths.profiles = parent.to_path_buf();
        let mut lp = aside.load_profile(Some(&name.to_string_lossy())).map_err(|e| e.to_string())?;
        lp.name = profile.to_string();
        let plugins = doryx_core::PluginList::load(inst, &lp, None);
        let loot_dir = self.loot_dir();
        let pctx = doryx_sort::plugins::PluginsContext {
            instance: inst,
            profile: &lp,
            plugins: &plugins,
            rules,
            loot_dir: &loot_dir,
        };
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            doryx_sort::plugins::place_new(&pctx, outside, &|_, _| {})
        }))
        .map_err(|_| "сбой сортировки".to_string())??;
        let ordered = crate::install::apply_to(&plugins.plugins, |p| p.name.as_str(), &out.moves)
            .ok_or_else(|| "порядок не применился".to_string())?;
        let moved = out
            .moves
            .iter()
            .filter(|m| outside.iter().any(|o| eq_fold(o, &m.name)))
            .count();
        Ok((ordered.into_iter().map(|p| p.name).collect(), moved))
    }

    /// The session's profile read again after folders came or went.
    fn recipe_reload_session(&self) {
        let r = self.with_session_mut(|s| {
            s.profile = s.instance.load_profile(Some(&s.profile.name))?;
            s.generation += 1;
            s.rebuild_plugins();
            let mods = s.instance.paths.mods.clone();
            for m in &s.profile.mods {
                if s.ids.get(&m.name).is_none() {
                    s.ids.assign(&m.name);
                }
                s.quick
                    .entry(fold_case(&m.name).into_owned())
                    .or_insert_with(|| crate::install::quick_info(&mods.join(&m.name)));
            }
            s.sizes_done = false;
            Ok(())
        });
        if let Err(e) = r {
            self.log(&format!("recipes: the profile was not read again: {e}"));
        }
        self.events.mods_changed();
        if let Some(core) = self.me.upgrade() {
            core.request_rebuild();
        }
    }

    // -------------------------------------------------------------------------- reading

    /// `getRecipeInstall`: the running install of this recipe, else its last journal in this
    /// build; nothing is written.
    pub fn get_recipe_install(&self, path: &str) -> AppResult<Option<RecipeInstallRun>> {
        self.wait_ready();
        if path.trim().is_empty() {
            return Ok(None);
        }
        let active = self.active_profile();
        Ok(self
            .last_recipe_install(path)?
            .map(|(j, live)| to_api(&j, live, active.as_deref())))
    }

    /// The running install of the recipe at `path` (`true`), else its newest journal in this
    /// build, settled in memory; nothing is written.
    pub(crate) fn last_recipe_install(&self, path: &str) -> AppResult<Option<(Journal, bool)>> {
        if let Some(j) = lock(&self.recipes.run.live).as_ref().filter(|j| same_path(&j.path, path)) {
            return Ok(Some((j.clone(), true)));
        }
        let inst = self.with_session(|s| Ok(s.instance.clone()))?;
        let mut best: Option<Journal> = None;
        for e in std::fs::read_dir(recipes_dir(&inst)).into_iter().flatten().flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            match read_journal(&e.path()) {
                Ok(Some(mut j)) if same_path(&j.path, path) => {
                    let ctx = Ctx::of(inst.clone(), &j.id);
                    settle(&mut j, &ctx);
                    if best.as_ref().is_none_or(|b| j.started_at > b.started_at) {
                        best = Some(j);
                    }
                }
                Ok(_) => {}
                Err(err) => self.log(&format!("recipes: {err}")),
            }
        }
        Ok(best.map(|j| (j, false)))
    }

    // -------------------------------------------------------------------------- undo

    /// `undoRecipeInstall`: the folders this install made → `dxmod\replaced` (those another
    /// profile enables stay), its profile aside; MO2 closed. Everything is checked first; the new
    /// profile, when it is the open one, is left right before the moves and opened again when they
    /// fail.
    pub fn undo_recipe_install(self: &Arc<Self>, id: &str) -> AppResult<RecipeInstallRun> {
        self.wait_ready();
        let _run = self.recipe_run_begin(None)?;
        if !read::plain_name(id) {
            return Err(AppError::new(NO_RUN));
        }
        let ctx = self.recipe_ctx(id)?;
        let mut j = read_journal(&ctx.dir).map_err(AppError::new)?.ok_or_else(|| AppError::new(NO_RUN))?;
        settle(&mut j, &ctx);
        if !j.made_something() {
            return Err(AppError::new(NOTHING_TO_UNDO));
        }
        if let Some(r) = self.build_write_refusal(SERVICE) {
            return Err(AppError::new(r));
        }
        let inst = ctx.inst.clone();
        let mods = inst.paths.mods.clone();
        // What goes: the folders this install made that no other profile enables.
        let enabled = enabled_elsewhere(&inst, &j.profile).map_err(AppError::new)?;
        let mut made: Vec<String> = j
            .steps
            .iter()
            .filter(|s| s.state == StepState::Done)
            .map(|s| s.folder.clone())
            .collect();
        made.extend(j.separators.iter().cloned());
        let (mut go, mut kept, mut kept_by): (Vec<String>, Vec<String>, Vec<String>) = Default::default();
        for f in made {
            let aside = j.aside.iter().any(|(a, _)| eq_fold(a, &f));
            if aside || !mods.join(&f).is_dir() || go.iter().chain(&kept).any(|x| eq_fold(x, &f)) {
                continue;
            }
            match enabled.get(fold_case(&f).as_ref()) {
                Some(by) => {
                    kept.push(f);
                    for p in by {
                        if !kept_by.iter().any(|x| eq_fold(x, p)) {
                            kept_by.push(p.clone());
                        }
                    }
                }
                None => go.push(f),
            }
        }
        let pdir = inst.profile_dir(&j.profile);
        let profile_goes = j.profile_made && pdir.is_dir();
        let back = if profile_goes && self.active_profile().is_some_and(|a| eq_fold(&a, &j.profile)) {
            let names = inst.profile_names().unwrap_or_default();
            Some(
                j.active_before
                    .clone()
                    .filter(|b| !eq_fold(b, &j.profile) && names.iter().any(|n| eq_fold(n, b)))
                    .or_else(|| names.iter().find(|n| !eq_fold(n, &j.profile)).cloned())
                    .ok_or_else(|| AppError::new("Нет другого профиля: переключиться с профиля рецепта не на что."))?,
            )
        } else {
            None
        };
        // The other profiles' timelines: the folders going are DXMod's (announced at the install).
        self.timeline_folders_outside(&inst, &go);
        if let Some(b) = &back {
            self.set_active_profile(b)?;
        }
        let replaced = ctx.dxmod.join(crate::install::REPLACED_DIR);
        let fallback = mods.join(doryx_install::archive::install::REPLACED_FALLBACK);
        let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut failure: Option<String> = None;
        for f in &go {
            let dir = mods.join(f);
            match crate::uninstall::move_aside(&dir, &replaced, &fallback, f, false) {
                Ok((to, _)) => moved.push((dir, to)),
                Err(e) => {
                    failure = Some(if held(&e) {
                        format!("Папка «{f}» не убрана: её держит другая программа ({e}).")
                    } else {
                        format!("Папка «{f}» не перенесена: {e}.")
                    });
                    break;
                }
            }
        }
        let mut profile_to = None;
        if failure.is_none() && profile_goes {
            // On another drive than `dxmod`: the hidden `.dxmod-replaced` next to `profiles`.
            let fallback = inst.paths.profiles.with_file_name(doryx_install::archive::install::REPLACED_FALLBACK);
            match crate::uninstall::move_aside(&pdir, &replaced, &fallback, &j.profile, false) {
                Ok((to, _)) => profile_to = Some(to.display().to_string()),
                Err(e) => {
                    failure = Some(if held(&e) {
                        format!("Профиль «{}» не отложен: его держит другая программа ({e}).", j.profile)
                    } else {
                        format!("Профиль «{}» не отложен: {e}.", j.profile)
                    });
                }
            }
        }
        if let Some(why) = failure {
            // The folders back; the recipe's profile open again when it was.
            #[cfg(test)]
            {
                let hook = lock(&self.recipes.run.hooks).before_put_back.clone();
                if let Some(h) = hook {
                    h();
                }
            }
            let stuck = put_back(&moved);
            let reopened = back.is_none() || self.set_active_profile(&j.profile).is_ok();
            let mut text = why;
            if stuck.is_empty() {
                text.push_str(if reopened { " Ничего не изменено." } else { " Папки не тронуты." });
            } else {
                let mods_of = |from: &PathBuf| from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let list: Vec<String> = stuck
                    .iter()
                    .map(|(from, to)| format!("«{}»: она в {}", mods_of(from), to.display()))
                    .collect();
                let note = match list.as_slice() {
                    [one] => format!("Не вернулась на место папка {one}."),
                    many => format!("Не вернулись на место папки: {}.", many.join("; ")),
                };
                text.push(' ');
                text.push_str(&note);
                for (from, to) in &stuck {
                    j.aside.push((mods_of(from), to.display().to_string()));
                }
                j.notes.push(format!("{note} Верните её в папку модов сами или отмените установку ещё раз."));
                if let Err(e) = self.recipe_save(&ctx, &j) {
                    self.log(&format!("recipes: {e}"));
                }
            }
            if let (false, Some(b)) = (reopened, &back) {
                text.push_str(&format!(" Открыт профиль «{b}»."));
            }
            if !stuck.is_empty() {
                self.recipe_reload_session();
            }
            return Err(AppError::new(text));
        }
        for s in j.steps.iter().filter(|s| s.state == StepState::Done && s.fomod.is_some()) {
            if go.iter().any(|g| eq_fold(g, &s.folder)) {
                let _ = fomod_choices::forget(&ctx.dxmod, &s.folder);
            }
        }
        // The BAIN packages of folders the recipe installed and its undo took away.
        for s in j.steps.iter().filter(|s| s.state == StepState::Done) {
            if go.iter().any(|g| eq_fold(g, &s.folder)) {
                let _ = crate::install::bain::forget(&ctx.dxmod, &s.folder);
            }
        }
        // What a cut may have left half-made.
        for dir in [ctx.work(id), ctx.profile_staging(id)] {
            if dir.exists() {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
        j.state = RunState::Undone;
        j.ended_at = Some(now_iso());
        // The note of an earlier failed undo is done with: those folders count as moved.
        j.notes.retain(|n| !n.starts_with("Не вернул"));
        j.undone = Some(Undone {
            folders: j
                .aside
                .iter()
                .map(|(_, to)| to.clone())
                .chain(moved.iter().map(|(_, to)| to.display().to_string()))
                .collect(),
            profile: profile_to,
            kept,
            kept_by,
        });
        self.recipe_save(&ctx, &j).map_err(AppError::new)?;
        if !moved.is_empty() {
            self.recipe_reload_session();
        }
        self.log(&format!(
            "recipes: install of «{}» undone: {} folders and the profile «{}» moved to {}",
            j.recipe,
            moved.len(),
            j.profile,
            replaced.display()
        ));
        Ok(to_api(&j, false, self.active_profile().as_deref()))
    }

    // -------------------------------------------------------------------------- tests

    /// Tests: called after each mod step with its index.
    #[cfg(test)]
    pub(crate) fn set_recipe_run_hook(&self, f: Option<Arc<dyn Fn(usize) + Send + Sync>>) {
        lock(&self.recipes.run.hooks).after_step = f;
    }

    /// Tests: «Умная сортировка» of the plugins outside a collection's list fails with `e`.
    #[cfg(test)]
    pub(crate) fn set_recipe_place_error(&self, e: Option<String>) {
        lock(&self.recipes.run.hooks).place_error = e;
    }

    /// Tests: called in a failed undo right before the folders are put back.
    #[cfg(test)]
    pub(crate) fn set_recipe_put_back_hook(&self, f: Option<Arc<dyn Fn() + Send + Sync>>) {
        lock(&self.recipes.run.hooks).before_put_back = f;
    }

    /// Tests: called after each file the download part (E3) installed, with its index.
    #[cfg(test)]
    pub(crate) fn set_recipe_fetch_hook(&self, f: Option<Arc<dyn Fn(usize) + Send + Sync>>) {
        lock(&self.recipes.run.hooks).after_fetch_install = f;
    }

    /// Tests: called right before a step's folder is renamed into mods, with the folder.
    #[cfg(test)]
    pub(crate) fn set_recipe_move_hook(&self, f: Option<FolderHook>) {
        lock(&self.recipes.run.hooks).before_move = f;
    }

    /// Tests: the download part lays the profile out after `n` installs.
    #[cfg(test)]
    pub(crate) fn set_recipe_fetch_batch(&self, n: Option<usize>) {
        lock(&self.recipes.run.hooks).fetch_batch = n;
    }

    /// Tests: every folder staged so far (all runs).
    #[cfg(test)]
    pub(crate) fn recipe_staged(&self) -> Vec<String> {
        lock(&self.recipes.run.hooks).staged.clone()
    }
}

/// The space the known sizes need on the drive of mods.
fn space_check(p: &Planned) -> AppResult<()> {
    let rows: Vec<_> = p
        .plan
        .rows
        .iter()
        .filter(|r| matches!(r.action, Act::Install | Act::Bundled))
        .collect();
    let need = rows
        .iter()
        .filter_map(|r| r.installed_bytes)
        .fold(0u64, u64::saturating_add);
    let need = need.saturating_add(p.file.overwrite_bytes);
    let unknown = rows.iter().any(|r| r.installed_bytes.is_none());
    let Some(free) = crate::preflight::checks::free_space(&p.build.mods_dir) else {
        return Ok(());
    };
    if free < need {
        return Err(AppError::new(format!(
            "Не хватает места на диске {} — нужно {}{}, свободно {}.",
            p.build.drive,
            if unknown { "не меньше " } else { "" },
            crate::nexus::size_text(need),
            crate::nexus::size_text(free)
        )));
    }
    Ok(())
}

/// The journal of a new install of the plan (`opts.fetch`: with the files to download, E3).
fn new_journal(
    id: &str,
    path: &Path,
    p: &Planned,
    key: &FileKey,
    active: Option<String>,
    ctx: &Ctx,
    opts: &RecipeInstallOptions,
) -> Journal {
    let rows: Vec<RowJ> = p
        .plan
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| RowJ {
            name: r.name.clone(),
            folder: r.folder.clone(),
            action: r.action,
            enabled: r.enabled,
            what: match (r.action, p.file.lines.get(i).map(|l| &l.source)) {
                (Act::Generate, Some(Source::Generated { tool })) => Some(match super::install::tool_label(tool) {
                    "генератор" => r.name.clone(),
                    label => label.to_string(),
                }),
                (Act::Dxmod, Some(Source::Dxmod { feature })) => {
                    Some(feature_label(feature).map_or_else(|| r.name.clone(), str::to_string))
                }
                (Act::Game, Some(Source::Game { needs })) => Some(needs.clone()),
                _ => None,
            },
        })
        .collect();
    let game_missing = game_missing(&rows, &ctx.inst.paths.mods);
    let mut steps: Vec<Step> = p
        .plan
        .rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| {
            let kind = match r.action {
                Act::Install => StepKind::Install,
                Act::Bundled => StepKind::Bundled,
                _ => return None,
            };
            Some(Step {
                kind,
                name: r.name.clone(),
                folder: r.folder.clone(),
                line: Some(i),
                archive: r.archive.clone(),
                state: StepState::Pending,
                error: None,
                fomod: None,
                bytes: 0,
                fetched: false,
                patches: Vec::new(),
                replicate: None,
                newer: false,
            })
        })
        .collect();
    if p.file.overwrite_files > 0 {
        let folder = overwrite_folder(&p.plan.recipe.name, &rows, &ctx.inst.paths.mods);
        steps.push(Step {
            kind: StepKind::Overwrite,
            name: folder.clone(),
            folder,
            line: None,
            archive: None,
            state: StepState::Pending,
            error: None,
            fomod: None,
            bytes: 0,
            fetched: false,
            patches: Vec::new(),
            replicate: None,
            newer: false,
        });
    }
    let fetch = opts.fetch.then(|| FetchJ::of_plan(p, opts.delete_archives));
    Journal {
        format: JOURNAL_FORMAT.into(),
        version: 1,
        id: id.to_string(),
        path: path.display().to_string(),
        recipe: p.plan.recipe.name.clone(),
        recipe_len: key.len,
        recipe_modified: nanos(key.modified),
        profile: p.plan.profile.name.clone(),
        active_before: active,
        state: RunState::Running,
        started_at: now_iso(),
        ended_at: None,
        ms: 0,
        rows,
        steps,
        separators: Vec::new(),
        game_missing,
        profile_pending: false,
        profile_made: false,
        event: false,
        in_profile: 0,
        kept: 0,
        plugins_written: 0,
        left_out: Vec::new(),
        notes: Vec::new(),
        error: None,
        undone: None,
        aside: Vec::new(),
        collection: p.file.json.collection.as_ref().map(|_| CollJ::default()),
        fetch,
    }
}

/// «<рецепт> — Overwrite» (« (2)» … when taken by a folder or a line of the recipe).
fn overwrite_folder(recipe: &str, rows: &[RowJ], mods: &Path) -> String {
    let base = match default_profile_name(recipe) {
        n if n.is_empty() => "Рецепт".to_string(),
        n => n,
    };
    let taken: HashSet<String> = rows
        .iter()
        .flat_map(|r| [fold_case(&r.folder).into_owned(), fold_case(&r.name).into_owned()])
        .collect();
    (1usize..)
        .map(|k| {
            if k == 1 {
                format!("{base}{OVERWRITE_MOD}")
            } else {
                format!("{base}{OVERWRITE_MOD} ({k})")
            }
        })
        .find(|c| !taken.contains(fold_case(c).as_ref()) && std::fs::symlink_metadata(mods.join(c)).is_err())
        .expect("a free name is always found")
}

/// The detail of the timeline event.
fn event_detail(j: &Journal) -> String {
    let installed = j.steps.iter().filter(|s| s.state == StepState::Done).count();
    let left = left_counts(j).iter().map(|l| l.mods).sum::<usize>();
    let mut out = format!(
        "Новый профиль «{}»: в нём {}, поставлено {}, взято из сборки {}",
        j.profile,
        ru::count(j.in_profile, MODS),
        installed,
        j.kept
    );
    if left > 0 {
        out.push_str(&format!(", ещё не в профиле {left}"));
    }
    out.push('.');
    out
}

/// The «game» lines whose folder `mods` lacks (their folders).
fn game_missing(rows: &[RowJ], mods: &Path) -> Vec<String> {
    rows.iter()
        .filter(|r| r.action == Act::Game && !mods.join(&r.folder).is_dir())
        .map(|r| r.folder.clone())
        .collect()
}

/// The lines not in the profile, by action: to fetch (but not those E3 installed), the base's, the
/// game's content the build lacks, outputs to make again.
fn left_counts(j: &Journal) -> Vec<RecipeInstallLeft> {
    // «download» lines the download part (E3) installed are in the profile.
    let made = if j.fetch.is_some() { j.done_folders() } else { HashSet::new() };
    [Act::Download, Act::Choose, Act::Manual, Act::Missing, Act::Game, Act::Generate, Act::Dxmod]
        .into_iter()
        .filter_map(|a| {
            let mods = match a {
                Act::Game => j.game_missing.len(),
                Act::Download => j
                    .rows
                    .iter()
                    .filter(|r| r.action == a && !made.contains(fold_case(&r.folder).as_ref()))
                    .count(),
                a => j.rows.iter().filter(|r| r.action == a).count(),
            };
            (mods > 0).then_some(RecipeInstallLeft { action: a, mods })
        })
        .collect()
}

/// The folders this install makes or may make (its steps, the lines it downloads, the separators
/// the build lacked): for the timeline of the other profiles ([`Core::timeline_folders_outside`]).
fn own_folders(j: &Journal, mods: &Path) -> Vec<String> {
    let mut out: Vec<String> = j.steps.iter().map(|s| s.folder.clone()).collect();
    // E3: the folders of the lines to download.
    if let Some(f) = &j.fetch {
        out.extend(f.files.iter().flat_map(|x| &x.rows).filter_map(|&r| j.rows.get(r)).map(|r| r.folder.clone()));
    }
    out.extend(j.separators.iter().cloned());
    out.extend(
        j.rows
            .iter()
            .filter(|r| r.action == Act::Separator && std::fs::symlink_metadata(mods.join(&r.folder)).is_err())
            .map(|r| r.folder.clone()),
    );
    out
}

/// «A», «B» and «C».
fn quoted(names: &[&str]) -> String {
    let q: Vec<String> = names.iter().map(|n| format!("«{n}»")).collect();
    match q.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} и {last}", head.join(", ")),
    }
}

/// E4: the outcome of step `i` kept in the journal before its folder is renamed into mods: on the
/// step (still «working»), its notes on the run (once).
fn keep_outcome(j: &mut Journal, i: usize, out: &StepOut) {
    j.steps[i].keep_outcome(out);
    for n in &out.notes {
        if !j.notes.contains(n) {
            j.notes.push(n.clone());
        }
    }
}

/// E4: the patches of the steps done; `None`: none had any.
fn run_patches(done: &[&Step]) -> Option<RecipeRunPatches> {
    let with: Vec<&&Step> = done.iter().filter(|s| !s.patches.is_empty()).collect();
    if with.is_empty() {
        return None;
    }
    let of = |state: PatchState| -> Vec<RecipeRunPatchFile> {
        with.iter()
            .flat_map(|s| s.patches.iter().filter(move |p| p.state == state).map(move |p| (s, p)))
            .map(|(s, p)| RecipeRunPatchFile {
                mod_name: s.folder.clone(),
                file: p.file.clone(),
                reason: p.reason.clone().unwrap_or_default(),
            })
            .collect()
    };
    Some(RecipeRunPatches {
        applied: with.iter().flat_map(|s| &s.patches).filter(|p| p.state == PatchState::Applied).count(),
        skipped: of(PatchState::Skipped),
        failed: of(PatchState::Failed),
    })
}

/// E4: the mods laid out by the author's list; `None`: none.
fn run_replicate(done: &[&Step]) -> Option<RecipeRunReplicate> {
    let with: Vec<&&Step> = done.iter().filter(|s| s.replicate.is_some()).collect();
    (!with.is_empty()).then(|| RecipeRunReplicate {
        mods: with.iter().map(|s| s.folder.clone()).collect(),
        missing: with
            .iter()
            .flat_map(|s| {
                s.replicate.iter().flatten().map(|file| RecipeRunReplicateMissing {
                    mod_name: s.folder.clone(),
                    file: file.clone(),
                })
            })
            .collect(),
    })
}

/// E4: the files installed from a newer file than the recipe names; `None`: none.
fn run_newer(j: &Journal) -> Option<Vec<RecipeRunNewer>> {
    let f = j.fetch.as_ref()?;
    let out: Vec<RecipeRunNewer> = f
        .files
        .iter()
        .filter(|x| x.state == FetchState::Installed)
        .filter_map(|x| {
            let n = x.newer.as_ref()?;
            Some(RecipeRunNewer {
                mod_name: x.rows.first().and_then(|&r| j.rows.get(r)).map_or_else(|| x.name.clone(), |r| r.folder.clone()),
                policy: match x.policy {
                    read::Policy::Latest => "latest",
                    _ => "prefer",
                }
                .to_string(),
                from_version: n.from_version.clone(),
                to_version: n.to_version.clone(),
                file_id: x.file_id,
            })
        })
        .collect();
    (!out.is_empty()).then_some(out)
}

/// The contract's view of a journal (`live`: the run is going on now).
pub(crate) fn to_api(j: &Journal, live: bool, active: Option<&str>) -> RecipeInstallRun {
    let cut = j.state == RunState::Running && !live;
    let state = if cut { RunState::Stopped } else { j.state };
    let done: Vec<&Step> = j.steps.iter().filter(|s| s.state == StepState::Done).collect();
    let installed = done.len();
    // A fetched file's failure is in `fetch.failed`; one of its lines that failed while another
    // was installed is named here.
    let partly: HashSet<usize> = j
        .fetch
        .as_ref()
        .map(|f| f.files.iter().filter(|x| x.state == FetchState::Installed).flat_map(|x| x.rows.iter().copied()).collect())
        .unwrap_or_default();
    let failed: Vec<RecipeInstallFailure> = j
        .steps
        .iter()
        .filter(|s| s.state == StepState::Failed && (!s.fetched || s.line.is_some_and(|l| partly.contains(&l))))
        .map(|s| RecipeInstallFailure {
            name: s.name.clone(),
            error: s.error.clone().unwrap_or_default(),
        })
        .collect();
    let fomod_auto: Vec<String> = done
        .iter()
        .filter(|s| matches!(s.fomod, Some(FomodHow::Auto | FomodHow::Misfit)))
        .map(|s| s.name.clone())
        .collect();
    let left = left_counts(j);
    let kept = if j.profile_made {
        j.kept
    } else {
        let games = j.rows.iter().filter(|r| r.action == Act::Game).count();
        j.rows.iter().filter(|r| r.action == Act::Have).count() + games.saturating_sub(j.game_missing.len())
    };
    let in_profile = if j.profile_made { j.in_profile } else { kept + installed };
    let mut warnings: Vec<String> = Vec::new();
    match state {
        RunState::Stopped => {
            warnings.push(if cut { CUT_NOTE } else { STOPPED_NOTE }.into());
            // Why the download part stopped by itself (the limit, MO2, the account …).
            warnings.extend(j.fetch.as_ref().and_then(|f| f.halt.clone()));
        }
        RunState::Failed => {
            warnings.extend(j.error.clone());
            if j.pending() {
                warnings.push(RESUME_NOTE.into());
            }
        }
        RunState::Undone => {
            let n = j.undone.as_ref().map_or(0, |u| u.folders.len());
            let profile = j.undone.as_ref().and_then(|u| u.profile.as_ref()).is_some();
            warnings.push(match (n, profile) {
                (0, true) => format!("Установка отменена: профиль «{}» убран в dxmod\\replaced.", j.profile),
                (n, true) => format!(
                    "Установка отменена: {} и профиль «{}» убраны в dxmod\\replaced.",
                    ru::count(n, FOLDERS),
                    j.profile
                ),
                (0, false) => "Установка отменена: в dxmod\\replaced ничего не убрано.".into(),
                (n, false) => format!("Установка отменена: убрано в dxmod\\replaced — {}.", ru::count(n, FOLDERS)),
            });
            if let Some(u) = j.undone.as_ref().filter(|u| !u.kept.is_empty()) {
                let by: Vec<&str> = u.kept_by.iter().map(String::as_str).collect();
                warnings.push(match u.kept.as_slice() {
                    [one] => format!("Осталась на месте папка «{one}» — её включают другие профили: {}.", quoted(&by)),
                    many => format!(
                        "Остались на месте: {} — их включают другие профили: {}.",
                        ru::count(many.len(), FOLDERS),
                        quoted(&by)
                    ),
                });
            }
        }
        RunState::Done | RunState::Running => {}
    }
    if state == RunState::Done {
        let fetch_left: Vec<&RecipeInstallLeft> = left
            .iter()
            .filter(|l| matches!(l.action, Act::Download | Act::Choose | Act::Manual | Act::Missing))
            .collect();
        let n_left: usize = fetch_left.iter().map(|l| l.mods).sum();
        if n_left > 0 {
            let missing = fetch_left.iter().any(|l| l.action == Act::Missing);
            let fetch = fetch_left.iter().any(|l| l.action != Act::Missing);
            // One mod: «скачайте его, и он встанет на своё место» (found in the live E4 check 10.12).
            let one = n_left == 1;
            let (them, tail) = if one {
                ("его", "и он встанет на своё место")
            } else {
                ("их", "и они встанут на свои места")
            };
            let how = match (fetch, missing) {
                (true, true) => format!("скачайте {them} и поставьте основу"),
                (false, true) => "поставьте основу".to_string(),
                _ => format!("скачайте {them}"),
            };
            warnings.push(format!(
                "Ещё не в профиле: {} — {how}, {tail}.",
                ru::count(n_left, MODS)
            ));
        }
        if !j.game_missing.is_empty() {
            let ae = j.rows.iter().any(|r| {
                r.action == Act::Game
                    && r.what.as_deref() == Some("anniversary-edition")
                    && j.game_missing.iter().any(|f| eq_fold(f, &r.folder))
            });
            warnings.push(format!(
                "Нет содержимого игры: {} — {}.",
                j.game_missing.len(),
                if ae { "нужна игра с Anniversary Edition" } else { "нужна полная Skyrim Special Edition" }
            ));
        }
        let mut rebuild: Vec<&str> = Vec::new();
        for r in j.rows.iter().filter(|r| matches!(r.action, Act::Generate | Act::Dxmod)) {
            let label = r.what.as_deref().unwrap_or(&r.name);
            if !rebuild.iter().any(|x| eq_fold(x, label)) {
                rebuild.push(label);
            }
        }
        if !rebuild.is_empty() {
            warnings.push(format!(
                "Пересоберите после установки: {} — DXMod подскажет в «Автоперегенерации».",
                rebuild.join(", ")
            ));
        }
        if !failed.is_empty() {
            warnings.push(format!("Не установлено: {} — причины в списке.", ru::count(failed.len(), MODS)));
        }
        if let Some(f) = &j.fetch {
            warnings.extend(f.done_notes());
        }
        let misfit: Vec<&str> = done
            .iter()
            .filter(|s| s.fomod == Some(FomodHow::Misfit))
            .map(|s| s.name.as_str())
            .collect();
        let auto: Vec<&str> = done
            .iter()
            .filter(|s| s.fomod == Some(FomodHow::Auto))
            .map(|s| s.name.as_str())
            .collect();
        for (names, why) in [
            (misfit, "выбор из рецепта не подошёл к архиву"),
            (auto, "в рецепте нет выбора для этого архива"),
        ] {
            match names.len() {
                0 => {}
                1..=3 => warnings.push(format!("FOMOD {} выбран DXMod: {why}.", quoted(&names))),
                n => warnings.push(format!("FOMOD выбран DXMod: {} — {why}.", ru::count(n, MODS))),
            }
        }
        if !j.left_out.is_empty() {
            warnings.push(format!(
                "Плагины без модов: {} — профиль их пока не включает.",
                j.left_out.len()
            ));
        }
        let missing = done.iter().flat_map(|s| s.replicate.iter().flatten()).count();
        if missing > 0 {
            warnings.push(format!(
                "В архивах нет файлов из списка автора коллекции: {missing} — моды поставлены без них, список в итоге."
            ));
        }
        let patches_failed = done.iter().flat_map(|s| &s.patches).filter(|p| p.state == PatchState::Failed).count();
        if patches_failed > 0 {
            warnings.push(format!("Патчи коллекции не применены: {patches_failed} — причины в списке."));
        }
        if let Some(c) = &j.collection {
            if !c.failed.is_empty() {
                warnings.push(format!(
                    "Правки INI коллекции не применены: {} — причины в списке.",
                    c.failed.len()
                ));
            }
            if c.groups > 0 {
                warnings.push(super::install::group_note(c.groups));
            }
        }
    }
    warnings.extend(j.notes.iter().cloned());
    let something = j.made_something();
    RecipeInstallRun {
        id: j.id.clone(),
        path: j.path.clone(),
        recipe: j.recipe.clone(),
        profile: j.profile.clone(),
        state,
        started_at: j.started_at.clone(),
        ended_at: if state == RunState::Running { None } else { j.ended_at.clone() },
        installed,
        kept,
        in_profile,
        left,
        failed,
        fomod_auto,
        plugins: RecipeInstallRunPlugins {
            written: j.plugins_written,
            left_out: j.left_out.iter().take(MAX_LEFT_OUT).cloned().collect(),
        },
        bytes: done.iter().map(|s| s.bytes).fold(0, u64::saturating_add),
        can_resume: matches!(state, RunState::Stopped | RunState::Failed) && j.pending(),
        can_undo: matches!(state, RunState::Done | RunState::Stopped | RunState::Failed) && something,
        active: j.profile_made && state != RunState::Undone && active.is_some_and(|a| eq_fold(a, &j.profile)),
        fetch: j.fetch.as_ref().map(|f| f.to_api(state, live)),
        collection: j.collection.as_ref().map(|c| RecipeInstallRunCollection {
            ini_tweaks: RecipeIniTweaksRun {
                applied: c.applied.clone(),
                optional_skipped: c.optional_skipped.clone(),
                failed: c
                    .failed
                    .iter()
                    .map(|(name, reason)| RecipeIniTweakFailure { name: name.clone(), reason: reason.clone() })
                    .collect(),
            },
            plugins_enabled: c.plugins_enabled.iter().take(MAX_LEFT_OUT).cloned().collect(),
            plugins_placed: c.plugins_placed,
            rules: c.rules,
            fomod_by_index: done
                .iter()
                .filter(|s| s.fomod == Some(FomodHow::Index))
                .map(|s| s.name.clone())
                .collect(),
            patches: run_patches(&done),
            replicate: run_replicate(&done),
            newer: run_newer(j),
        }),
        warnings,
        ms: j.ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doryx_install::fomod::{GroupType, GroupView, ModuleInfo, OptionType, OptionView};

    fn row(name: &str, folder: &str, action: Act, enabled: bool) -> RowJ {
        RowJ {
            name: name.into(),
            folder: folder.into(),
            action,
            enabled,
            what: None,
        }
    }

    #[test]
    fn ids_lists_and_texts() {
        let id = run_id("  Мой рецепт: дополнение! ", Path::new(r"D:\R\a.dxrecipe"));
        assert!(id.starts_with("мой-рецепт-дополнение-"), "{id}");
        assert_eq!(id.len(), "мой-рецепт-дополнение-".len() + 8);
        assert_eq!(run_id("", Path::new(r"D:\R\a.dxrecipe")), format!("recipe-{}", &id[id.len() - 8..]));
        assert_eq!(run_id("x", Path::new(r"d:\r\A.DXRECIPE")), run_id("x", Path::new(r"D:\R\a.dxrecipe")), "the path is folded");
        assert_ne!(run_id("x", Path::new(r"D:\R\b.dxrecipe")), run_id("x", Path::new(r"D:\R\a.dxrecipe")));
        assert!(read::plain_name(&id));

        let rows = [
            row("S", "S_separator", Act::Separator, false),
            row("A", "A", Act::Have, true),
            row("B", "B (рецепт)", Act::Install, true),
            row("C", "C", Act::Install, true),
            row("D", "D", Act::Download, true),
            row("E", "E", Act::Bundled, false),
            row("F", "F", Act::Missing, true),
            row("G", "G", Act::Generate, true),
            row("H", "H", Act::Game, true),
            row("I", "I", Act::Dxmod, true),
        ];
        let made: HashSet<String> = ["b (рецепт)", "e", "r — overwrite"].into_iter().map(String::from).collect();
        let exists = |f: &str| f != "C";
        let c = compose(&rows, &made, Some("R — Overwrite"), &exists);
        let lines: Vec<(&str, bool)> = c.lines.iter().map(|(n, p)| (n.as_str(), p.enabled())).collect();
        assert_eq!(
            lines,
            [("R — Overwrite", true), ("H", true), ("E", false), ("B (рецепт)", true), ("A", true), ("S_separator", false)]
        );
        assert_eq!((c.in_profile, c.kept), (5, 2), "a «game» line there is kept");
        assert_eq!(c.enabled, ["A", "B (рецепт)", "H", "R — Overwrite"]);

        let p = PluginsIn {
            loadorder: vec!["Skyrim.esm".into(), "A.esp".into(), "Gone.esp".into(), "B.esp".into(), "a.esp".into()],
            active: vec!["A.esp".into(), "Extra.esp".into(), "Gone.esp".into()],
            locked: vec![
                read::LockedIn { name: "B.esp".into(), index: 3 },
                read::LockedIn { name: "Gone.esp".into(), index: 1 },
            ],
        };
        let given: HashSet<String> = ["skyrim.esm", "a.esp", "b.esp", "extra.esp"].into_iter().map(String::from).collect();
        let out = plugin_lists(&p, &given, &|n| eq_fold(n, "Skyrim.esm"));
        assert_eq!(out.loadorder, ["Skyrim.esm", "A.esp", "B.esp", "Extra.esp"]);
        assert_eq!(
            out.lines,
            [("A.esp".to_string(), true), ("B.esp".to_string(), false), ("Extra.esp".to_string(), true)]
        );
        assert_eq!(out.locked, [LockedEntry { name: "B.esp".into(), index: 3 }]);
        assert_eq!(out.left_out, ["Gone.esp"]);

        let s = read::ProfileSettingsIn {
            local_saves: Some(true),
            local_settings: None,
            automatic_archive_invalidation: Some(false),
        };
        assert_eq!(settings_ini(&s), b"[General]\r\nLocalSaves=true\r\nAutomaticArchiveInvalidation=false\r\n");
        assert_eq!(quoted(&["A"]), "«A»");
        assert_eq!(quoted(&["A", "B", "C"]), "«A», «B» и «C»");
        assert!(safe_rel("textures/a b/x.dds").is_some());
        for bad in ["../x", "a/../b", "C:/x", "a/CON/b", "a/b./c", "/x", ""] {
            assert!(safe_rel(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn recorded_choices_replay_only_when_they_fit() {
        let opt = |id: &str, name: &str| OptionView {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            image: None,
            kind: OptionType::Optional,
            selected: false,
            disabled: false,
            hints: Vec::new(),
            pick: None,
        };
        let step = StepView {
            module: ModuleInfo { name: String::new(), author: None, version: None, website: None, image: None },
            index: 0,
            name: "Тело".into(),
            groups: vec![
                GroupView { id: "g0".into(), name: "Body".into(), kind: GroupType::SelectExactlyOne, options: vec![opt("o0", "CBBE"), opt("o1", "UNP")] },
                GroupView { id: "g1".into(), name: "Extra".into(), kind: GroupType::SelectAny, options: vec![opt("o2", "X"), opt("o3", "X")] },
            ],
            can_back: false,
            is_last: true,
            recommended: Vec::new(),
        };
        let c = |step: &str, group: &str, options: &[&str]| FomodStepChoice {
            step: step.into(),
            group: group.into(),
            options: options.iter().map(|o| o.to_string()).collect(),
        };
        let rec = [c("Тело", "Body", &["UNP"]), c("Тело", "Extra", &["X", "X"]), c("Next", "G", &[])];
        let mut at = 0;
        let mut by_index = false;
        let sel = replay_step(&step, &rec, None, &mut at, &mut by_index).unwrap();
        assert_eq!((at, by_index), (2, false));
        assert_eq!(sel["g0"], ["o1"]);
        assert_eq!(sel["g1"], ["o2", "o3"], "the same name twice: both options");
        for bad in [
            vec![c("Тело", "Body", &["UNP"])],
            vec![c("Тело", "Body", &["HIMBO"]), c("Тело", "Extra", &[])],
            vec![c("Другое", "Body", &["UNP"]), c("Тело", "Extra", &[])],
            vec![c("Тело", "Extra", &[]), c("Тело", "Body", &["UNP"])],
            vec![c("Тело", "Body", &["UNP"]), c("Тело", "Extra", &["X", "X", "X"])],
        ] {
            let mut at = 0;
            assert!(replay_step(&step, &bad, None, &mut at, &mut false).is_none(), "{bad:?}");
        }
        // Another case of the step, group and option names: still the same.
        let mut at = 0;
        let mut by_index = false;
        let sel = replay_step(&step, &[c("ТЕЛО", "body", &["unp"]), c("тело", "EXTRA", &[])], None, &mut at, &mut by_index).unwrap();
        assert_eq!((sel["g0"].clone(), by_index), (vec!["o1".to_string()], false));
        // A renamed option: found by its position when the record has it (in range, not taken).
        let renamed = [c("Тело", "Body", &["UNP (new)"]), c("Тело", "Extra", &["X", "Y"])];
        let mut at = 0;
        assert!(replay_step(&step, &renamed, None, &mut at, &mut false).is_none(), "no positions: no fit");
        let mut at = 0;
        let mut by_index = false;
        let sel = replay_step(&step, &renamed, Some(&[vec![1], vec![0, 1]]), &mut at, &mut by_index).unwrap();
        assert_eq!((sel["g0"].clone(), sel["g1"].clone(), by_index), (vec!["o1".to_string()], vec!["o2".to_string(), "o3".to_string()], true));
        for idx in [vec![vec![5], vec![0, 1]], vec![vec![-1], vec![0, 1]], vec![vec![1], vec![0, 0]], vec![vec![1]]] {
            let mut at = 0;
            assert!(replay_step(&step, &renamed, Some(&idx), &mut at, &mut false).is_none(), "{idx:?}");
        }
    }

    /// A collection's `idx` is the option's position in its group as Vortex shows it: the C#
    /// fomod-installer numbers `OptionGroup.Options`, a list sorted by the group's `order`
    /// (default Ascending), not the XML order. DXMod's wizard shows the options in that order too.
    #[test]
    fn a_collections_option_position_counts_in_the_shown_order() {
        struct NoEnv;
        impl doryx_install::fomod::FomodEnv for NoEnv {
            fn file_state(&self, _: &str) -> doryx_install::fomod::FileState {
                doryx_install::fomod::FileState::Missing
            }
            fn game_version(&self) -> Option<String> {
                Some("1.6.1170.0".into())
            }
        }
        let plug = |n: &str| {
            format!("<plugin name=\"{n}\"><description>d</description><files><file source=\"{n}.esp\"/></files><typeDescriptor><type name=\"Optional\"/></typeDescriptor></plugin>")
        };
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><config><moduleName>M</moduleName><installSteps order=\"Explicit\">\
             <installStep name=\"Main\"><optionalFileGroups order=\"Explicit\">\
             <group name=\"Plain\" type=\"SelectExactlyOne\"><plugins>{}{}{}</plugins></group>\
             <group name=\"Down\" type=\"SelectExactlyOne\"><plugins order=\"Descending\">{}{}{}</plugins></group>\
             </optionalFileGroups></installStep></installSteps></config>",
            plug("Zeta"),
            plug("alpha"),
            plug("Mid"),
            plug("alpha"),
            plug("Zeta"),
            plug("Mid"),
        );
        let dir = std::env::temp_dir().join(format!("dxmod-recipe-idx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("fomod")).unwrap();
        std::fs::write(dir.join(r"fomod\ModuleConfig.xml"), xml).unwrap();
        for n in ["Zeta", "alpha", "Mid"] {
            std::fs::write(dir.join(format!("{n}.esp")), n).unwrap();
        }
        let src = doryx_install::source::DirSource::open(&dir).unwrap();
        let w = doryx_install::fomod::Wizard::open(&src, &NoEnv).unwrap();
        let step = w.current().unwrap();
        let names = |g: usize| step.groups[g].options.iter().map(|o| o.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names(0), ["alpha", "Mid", "Zeta"], "no order: Ascending");
        assert_eq!(names(1), ["Zeta", "Mid", "alpha"], "Descending");
        // Both options renamed since the collection was made: found by Vortex's positions.
        let c = |group: &str, o: &str| FomodStepChoice { step: "Main".into(), group: group.into(), options: vec![o.into()] };
        let rec = [c("Plain", "Mid (old)"), c("Down", "Alpha v1")];
        let mut at = 0;
        let mut by_index = false;
        let sel = replay_step(&step, &rec, Some(&[vec![1], vec![2]]), &mut at, &mut by_index).unwrap();
        let chosen = |g: usize| {
            let id = &sel[&step.groups[g].id][0];
            step.groups[g].options.iter().find(|o| &o.id == id).unwrap().name.clone()
        };
        assert_eq!((chosen(0).as_str(), chosen(1).as_str(), by_index), ("Mid", "alpha", true));
        drop(w);
        drop(src);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plugins_outside_the_authors_list_move_but_the_authors_order_stays() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let list = v(&["Skyrim.esm", "A.esp", "B.esp", "C.esp", "X.esp", "Y.esp"]);
        let outside = v(&["X.esp", "Y.esp"]);
        // X placed above B; Y kept at the end.
        assert_eq!(merge_order(&list, &outside, &v(&["Skyrim.esm", "A.esp", "x.esp", "B.esp", "C.esp", "Y.esp"])), v(&["Skyrim.esm", "A.esp", "X.esp", "B.esp", "C.esp", "Y.esp"]));
        // The order after the placement swaps two of the author's plugins: theirs stays.
        assert_eq!(merge_order(&list, &outside, &v(&["Skyrim.esm", "C.esp", "Y.esp", "A.esp", "B.esp", "X.esp"])), v(&["Skyrim.esm", "A.esp", "B.esp", "C.esp", "Y.esp", "X.esp"]));
        // Names the order lacks keep their place at the end; others of the order are ignored.
        assert_eq!(merge_order(&list, &outside, &v(&["Other.esp", "Skyrim.esm", "Y.esp"])), v(&["Skyrim.esm", "Y.esp", "A.esp", "B.esp", "C.esp", "X.esp"]));
        assert_eq!(merge_order(&list, &[], &v(&["C.esp"])), list[..4].iter().chain(&list[4..]).cloned().collect::<Vec<_>>());
        // The sort puts a plugin outside the list above the author's first one: it goes first,
        // the author's order stays whole.
        let list = v(&["A.esp", "B.esp", "C.esp", "X.esp"]);
        let outside = v(&["X.esp"]);
        assert_eq!(merge_order(&list, &outside, &v(&["X.esp", "A.esp", "B.esp", "C.esp"])), v(&["X.esp", "A.esp", "B.esp", "C.esp"]));
        assert_eq!(merge_order(&list, &outside, &v(&["X.esp", "C.esp", "B.esp", "A.esp"])), v(&["X.esp", "A.esp", "B.esp", "C.esp"]));
        assert!(no_current_inis_note(true).contains("Skyrim_Default.ini") && !no_current_inis_note(false).contains("Skyrim_Default.ini"));
        // The collection's rules: «A after B» = A below B.
        let c: read::CollectionIn = serde_json::from_value(serde_json::json!({"name": "К", "pluginRules": {"plugins": [{"name": "A.esp", "after": ["B.esp"]}]}})).unwrap();
        let r = collection_rules(&c, "Рецепт");
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].id.as_str(), r[0].subject.as_str(), r[0].relation, r[0].target.as_str(), r[0].note.as_deref()), ("coll-1", "A.esp", doryx_sort::Relation::Below, "B.esp", Some("Коллекция «К»")));
    }

    #[test]
    fn meta_ini_values_of_the_recipe() {
        let line = Line {
            name: "M".into(),
            separator: false,
            enabled: true,
            source: Source::Nexus {
                mod_id: 300,
                file_id: Some(3001),
                file_name: Some("M-300-1-0.zip".into()),
                version: Some("1.0".into()),
                size: None,
                md5: None,
                state: None,
                page_name: None,
                policy: read::Policy::Exact,
            },
            fomod: None,
            print_bytes: None,
            print_files: None,
            patches: Vec::new(),
            hashes: Vec::new(),
        };
        let base = ModMeta::for_archive(Path::new(r"D:\dl\M-300-1-0.zip"), None, true, Some(300), "d2026.11.30");
        let mut m = base.clone();
        fill_meta(&mut m, &line, None);
        assert_eq!((m.mod_id, m.version.as_str(), m.installed_file, m.game_name.as_str(), m.repository.as_str()), (300, "1.0", Some((300, 3001)), "SkyrimSE", "Nexus"));
        assert_eq!(m.installation_file, "M-300-1-0.zip");
        // A .meta that names the page keeps its own values (its version too).
        let d = DownloadMeta { mod_id: Some(300), file_id: Some(3002), version: Some("1.1".into()), game_name: Some("skyrimse".into()), ..Default::default() };
        let base = ModMeta::for_archive(Path::new(r"D:\dl\M-300-1-0.zip"), Some(&d), true, Some(300), "d2026.11.30");
        let mut m = base.clone();
        fill_meta(&mut m, &line, Some(&d));
        assert_eq!(m, base);
        // A manual line has nothing to add.
        let manual = Line { source: Source::Manual { url: None, file_name: None, size: None, instructions: None }, ..line };
        let base = ModMeta::for_archive(Path::new(r"D:\dl\x.zip"), None, true, None, "d2026.11.30");
        let mut m = base.clone();
        fill_meta(&mut m, &manual, None);
        assert_eq!(m, base);
    }
}
