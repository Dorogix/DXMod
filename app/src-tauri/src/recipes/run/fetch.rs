//! «Коллекции Nexus» E3 «Скачивание» (= «Рецепты» D3; `docs\notes\collections-import-design.md`
//! §8c): `installRecipe({ fetch: true })` first installs what there is (D2, with E2 for a
//! collection) and writes the new profile, then downloads the recipe's missing Nexus files — the
//! «download» lines whose file id the recipe names, each file once — and puts each one into its
//! place as it arrives. The run stays «running» meanwhile.
//!
//! **A file** ([`FetchFile`], in the journal: queued → downloading → downloaded → installed, or
//! failed / skipped; `ours`: DXMod downloaded it for this install):
//! - already in Downloads (its `.meta` names the Nexus file, else the recipe's archive name and
//!   size): taken from there (`fromDownloads`), never downloaded again;
//! - **Premium**: the download queue of DXMod (`manager.rs`, the job source «Premium» as
//!   `downloadNexusFile`), a few files ahead of the two transfers;
//! - **a free account**: DXMod opens the file's page in the browser (`?tab=files&file_id=…&nmm=1`,
//!   an archived file in its own section) and waits for the user's «Slow download»: the nxm link
//!   reaches the queue through the nxm handler, and a job of that very file moves the flow on — the
//!   next page opens at once, the downloads go on side by side. Links to other files are ordinary
//!   downloads. No time limit; «Пропустить файл» (`skipRecipeFetchFile`) skips the file,
//!   `openRecipeFetchPage` opens its page again. DXMod never presses anything on the site;
//! - a ready archive is checked — its size against the recipe's, its MD5 when the recipe knows it
//!   (a collection's does) — and a mismatch fails the file with a Russian reason, the archive kept;
//!   then it is installed by D2's own step (the recipe's FOMOD choices, «(рецепт)» for a taken
//!   name, `meta.ini`; [`Step::fetched`]) into each of its lines' folders;
//! - «Удалять архивы после установки» deletes an archive and its `.meta` once all its folders are
//!   made, and only when DXMod downloaded it for this install; archives found in Downloads stay.
//!
//! **The profile** is laid out again by the recipe (`modlist.txt`, `plugins.txt`, `loadorder.txt`,
//! `lockedorder.txt`; a collection's plugins outside the author's list placed as in E2) every
//! [`BATCH`] installs, after a minute without one, and at the end: only this profile, built aside
//! and written file by file through a temporary file and a rename, the lists as they were kept in
//! `dxmod\recipes\<id>\lists-before` first. One timeline event when the part ends.
//!
//! **Nexus refusals** (removed, archived or hidden, 403 / 404 / 410) fail the file and the rest goes
//! on. A 429: the client's pause is waited out when it is short, else the part stops («stopped»,
//! the reason said). No account, a refused key, no connection: it stops with the reason too.
//!
//! **E4: newer files** (a collection's `updatePolicy`, design note §8d п. 3). A file whose archive is
//! not in Downloads by the recipe's own ids, of the policy «latest» or «prefer», is looked at once
//! when the part begins with a usable account: the mod's `files.json` (one request per mod, its
//! answer kept in the journal, so a restart asks nothing again) and its update chain
//! (`file_updates`, old → new, to its end, a circle stopped). «latest»: the newest of the chain;
//! «prefer»: the newest only when Nexus has the recipe's file archived (or no longer lists it), else
//! the recipe's file — and once more the newest when Nexus refuses that one (removed, hidden, 404 /
//! 410 / 403). A failed list: the recipe's file. The newer file stands in for it everywhere (the page
//! a free account opens, the download, Downloads): its size from the list, no MD5 check, the
//! recipe's FOMOD choices replayed by names, the author's patches skipped (another file); the
//! install's `collection.newer` names it with both versions.
//!
//! **Stop and resume.** «Остановить»: no new download starts, the running ones are paused, the run
//! is «stopped» and can go on. MO2, the game, «Охотник» or another build opened meanwhile stop it
//! the same way before anything is written. «Продолжить» (a power cut too) resumes the paused
//! downloads (a free account's that cannot be resumed without a new link get their page again), a
//! file whose folders are made is never installed twice (D2's steps), the profile is laid out
//! again. «Отменить установку» takes the folders this part made with the others; Downloads stay.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use doryx_core::text::eq_fold;
use doryx_nexus::client::{CATEGORY_ARCHIVED, ModFiles, RawFile};
use doryx_nexus::error::{LINK_EXPIRED, PREMIUM_ONLY, try_again_in};
use doryx_nexus::{DownloadJob, DownloadManager, DownloadState, Enqueue, JobSource, NexusError};
use serde::{Deserialize, Serialize};

use super::{
    Act, Ctx, Journal, MODS, RunState, SERVICE, Step, StepKind, StepState, Zip, keep_outcome,
    list_err, recipe_lists,
};
use crate::api::{
    RecipeCheckState, RecipeFetch, RecipeFetchFailure, RecipeFetchRate, RecipeFetchState,
    RecipeFetchWaiting, TimelineEventKind,
};
use crate::error::{AppError, AppResult};
use crate::events::TaskGuard;
use crate::recipes::install::Planned;
use crate::recipes::read::{Policy, RecipeFile, Source};
use crate::ru;
use crate::state::{Core, lock};
use crate::timeline::store::write_durable;

/// Installs between two layouts of the profile.
pub const BATCH: usize = 25;
/// The profile is laid out after this long without a layout while installs wait to be placed.
const IDLE_LAYOUT: Duration = Duration::from_secs(60);
/// One look at the queue.
const POLL: Duration = Duration::from_millis(150);
/// Premium: the files of this install queued or downloading at once (two transfers and one
/// resolving ahead).
const AHEAD: usize = 3;
/// A pause after a 429 up to this long (seconds) is waited out; a longer one stops the part.
const RATE_WAIT_MAX: u64 = 600;
/// A free account: Downloads are searched for the waiting file every this many looks.
const FIND_EVERY: u32 = 10;
/// The live view (`getRecipeInstall`) at most this often while nothing else changes.
const LIVE_EVERY: Duration = Duration::from_millis(500);
/// The profile's lists a layout writes.
const LISTS: [&str; 4] = ["modlist.txt", "plugins.txt", "loadorder.txt", "lockedorder.txt"];
/// `dxmod\recipes\<id>\…`: the lists as they were before the last layout.
pub const LISTS_BEFORE: &str = "lists-before";
/// `dxmod\recipes\<id>\…`: where a layout builds the lists.
const RELAYOUT_DIR: &str = "relayout";

const FILES: [&str; 3] = ["файл", "файла", "файлов"];

pub const NOT_WAITING: &str = "Сейчас ни один файл не ждёт нажатия.";
pub const OTHER_BUILD: &str =
    "Открыта другая сборка: скачивание для рецепта остановлено. Откройте эту сборку и нажмите «Продолжить».";
pub const CANCELED_IN_DOWNLOADS: &str = "Загрузку отменили в «Загрузках».";

/// Why the part stopped: the download of `name` was paused in «Загрузки».
pub fn paused_in_downloads(name: &str) -> String {
    format!("Загрузка «{name}» на паузе в «Загрузках» — продолжите её там и нажмите «Продолжить» здесь.")
}

// ------------------------------------------------------------------------------ the journal

/// Where a file of the download part is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum FetchState {
    /// Not asked for yet (a free account: its page not opened yet).
    Queued,
    /// A download job of DXMod's queue has it.
    Downloading,
    /// Its archive is in Downloads, not installed yet.
    Downloaded,
    /// Its folders are made (see `placed`).
    Installed,
    /// Nexus refused it, the archive is not the recipe's, or its install failed (`error`).
    Failed,
    /// A free account: the user skipped it.
    Skipped,
}

/// One Nexus file of the recipe to fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FetchFile {
    /// The first line's name (for texts).
    pub name: String,
    pub mod_id: i64,
    pub file_id: i64,
    /// The recipe's lines installed from it (indexes of `Journal.rows`).
    pub rows: Vec<usize>,
    /// The recipe's archive name.
    #[serde(default)]
    pub file_name: Option<String>,
    /// The recipe's archive size.
    #[serde(default)]
    pub size: Option<u64>,
    /// The recipe's MD5 of the archive (a collection's).
    #[serde(default)]
    pub md5: Option<String>,
    /// In the archive section of the page's files (the author's check).
    #[serde(default)]
    pub archived: bool,
    pub state: FetchState,
    /// The archive's name in Downloads, once there.
    #[serde(default)]
    pub archive: Option<String>,
    /// The download job of DXMod's queue.
    #[serde(default)]
    pub job: Option<String>,
    /// DXMod downloaded it for this install (only such an archive may be deleted).
    #[serde(default)]
    pub ours: bool,
    /// Found in Downloads: not downloaded.
    #[serde(default)]
    pub from_downloads: bool,
    /// Bytes downloaded for it.
    #[serde(default)]
    pub bytes: u64,
    /// Why it failed (Russian).
    #[serde(default)]
    pub error: Option<String>,
    /// Installed and laid into the profile.
    #[serde(default)]
    pub placed: bool,
    /// E4: the recipe's update policy of the file (a collection's).
    #[serde(default, skip_serializing_if = "is_exact")]
    pub policy: Policy,
    /// The recipe's version of the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// E4: the policy was looked at (once).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resolved: bool,
    /// E4: a newer file stands in for the recipe's (`file_id`, `file_name`, `size`, `archived`
    /// name the new one; `md5` is dropped).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newer: Option<NewerJ>,
    /// E4 «prefer»: Nexus refused the recipe's file and the newest was tried (only once).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fell_back: bool,
}

fn is_exact(p: &Policy) -> bool {
    *p == Policy::Exact
}

/// E4: the recipe's file a newer one stands in for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NewerJ {
    pub from_file_id: i64,
    #[serde(default)]
    pub from_version: Option<String>,
    #[serde(default)]
    pub to_version: Option<String>,
}

/// E4: a mod's `files.json` as Nexus answered it (`FetchJ.mod_files`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModFilesJ {
    pub mod_id: i64,
    pub files: ModFiles,
}

impl FetchFile {
    /// Its archive was in hand at some point (downloaded now or found).
    fn ready(&self) -> bool {
        match self.state {
            FetchState::Downloaded | FetchState::Installed => true,
            FetchState::Failed => self.archive.is_some(),
            _ => false,
        }
    }

    fn key(&self) -> (i64, i64) {
        (self.mod_id, self.file_id)
    }

    fn fail(&mut self, why: impl Into<String>) {
        self.state = FetchState::Failed;
        self.error = Some(why.into());
    }

    fn found(&mut self, archive: String, ours: bool) {
        self.state = FetchState::Downloaded;
        self.archive = Some(archive);
        self.ours = ours;
        self.from_downloads = !ours;
    }
}

/// What a run of the part shows and never saves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FetchLive {
    /// A free account: the file whose page is open.
    pub waiting: Option<usize>,
    pub speed: Option<u64>,
    pub eta: Option<u64>,
    /// Bytes of the running downloads so far.
    pub active_bytes: u64,
}

/// `Journal.fetch`: the download part of an install.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FetchJ {
    #[serde(default)]
    pub delete_archives: bool,
    /// Premium, as the account was when the part last began (`None`: not asked).
    #[serde(default)]
    pub premium: Option<bool>,
    #[serde(default)]
    pub files: Vec<FetchFile>,
    /// Installs not laid into the profile yet.
    #[serde(default)]
    pub dirty: bool,
    #[serde(default)]
    pub rate: RecipeFetchRate,
    /// Why the part stopped by itself (Russian): the limit, the account, MO2 …
    #[serde(default)]
    pub halt: Option<String>,
    /// E4: the `files.json` answers of the mods whose policy was looked at (one request per mod).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mod_files: Vec<ModFilesJ>,
    #[serde(skip)]
    pub live: FetchLive,
}

impl FetchJ {
    /// The «download» lines of the plan with a Nexus file id, each file once.
    pub(super) fn of_plan(p: &Planned, delete_archives: bool) -> FetchJ {
        let mut files: Vec<FetchFile> = Vec::new();
        for (i, r) in p.plan.rows.iter().enumerate() {
            if r.action != Act::Download {
                continue;
            }
            let Some(Source::Nexus { mod_id, file_id: Some(fid), file_name, size, md5, state, version, policy, .. }) =
                p.file.lines.get(i).map(|l| &l.source)
            else {
                continue;
            };
            if let Some(f) = files.iter_mut().find(|f| f.mod_id == *mod_id && f.file_id == *fid) {
                f.rows.push(i);
                continue;
            }
            files.push(FetchFile {
                name: r.name.clone(),
                mod_id: *mod_id,
                file_id: *fid,
                rows: vec![i],
                file_name: file_name.clone(),
                size: *size,
                md5: md5.as_deref().map(str::trim).filter(|m| !m.is_empty()).map(str::to_ascii_lowercase),
                archived: *state == Some(RecipeCheckState::Archived),
                state: FetchState::Queued,
                archive: None,
                job: None,
                ours: false,
                from_downloads: false,
                bytes: 0,
                error: None,
                placed: false,
                policy: *policy,
                version: version.clone(),
                resolved: false,
                newer: None,
                fell_back: false,
            });
        }
        FetchJ {
            delete_archives,
            files,
            ..FetchJ::default()
        }
    }

    /// Files still to download, install or place.
    pub(super) fn unfinished(&self) -> bool {
        self.dirty
            || self
                .files
                .iter()
                .any(|f| matches!(f.state, FetchState::Queued | FetchState::Downloading | FetchState::Downloaded))
    }

    /// The warnings of a finished install about its download part.
    pub(super) fn done_notes(&self) -> Vec<String> {
        let mut out = Vec::new();
        let failed = self.files.iter().filter(|f| f.state == FetchState::Failed).count();
        if failed > 0 {
            out.push(format!("Не скачано или не поставлено: {} — причины в списке.", ru::count(failed, FILES)));
        }
        let skipped = self.files.iter().filter(|f| f.state == FetchState::Skipped).count();
        if skipped > 0 {
            out.push(format!("Пропущено: {} — их можно скачать позже.", ru::count(skipped, FILES)));
        }
        out
    }

    /// The contract's view (`state`: the run's as shown; `live`: the run goes on now).
    pub(super) fn to_api(&self, state: RunState, live: bool) -> RecipeFetch {
        let running = live && state == RunState::Running;
        let st = match state {
            RunState::Running if !live => RecipeFetchState::Stopped,
            RunState::Running if self.live.waiting.is_some() => RecipeFetchState::WaitingClick,
            RunState::Running => RecipeFetchState::Downloading,
            RunState::Done => RecipeFetchState::Done,
            RunState::Stopped => RecipeFetchState::Stopped,
            RunState::Failed => RecipeFetchState::Failed,
            RunState::Undone if self.unfinished() => RecipeFetchState::Stopped,
            RunState::Undone => RecipeFetchState::Done,
        };
        let total_bytes = self.files.iter().map(|f| f.size).sum::<Option<u64>>();
        let count = |p: &dyn Fn(&FetchFile) -> bool| self.files.iter().filter(|f| p(f)).count();
        RecipeFetch {
            state: st,
            premium: self.premium.unwrap_or(false),
            total: self.files.len(),
            total_bytes,
            from_downloads: count(&|f| f.from_downloads),
            downloaded: count(&FetchFile::ready),
            // Folders made, laid into the profile or not yet (`placed` lags by up to a batch).
            installed: count(&|f| f.state == FetchState::Installed),
            bytes: self
                .files
                .iter()
                .map(|f| f.bytes)
                .fold(if running { self.live.active_bytes } else { 0 }, u64::saturating_add),
            speed_bps: self.live.speed.filter(|_| running),
            eta_seconds: self.live.eta.filter(|_| running && self.premium == Some(true)),
            failed: self
                .files
                .iter()
                .filter(|f| f.state == FetchState::Failed)
                .map(|f| RecipeFetchFailure {
                    name: f.name.clone(),
                    reason: f.error.clone().unwrap_or_default(),
                })
                .collect(),
            skipped: self
                .files
                .iter()
                .filter(|f| f.state == FetchState::Skipped)
                .map(|f| f.name.clone())
                .collect(),
            waiting: self
                .live
                .waiting
                .filter(|_| running)
                .and_then(|i| self.files.get(i).map(|f| (i, f)))
                .map(|(i, f)| RecipeFetchWaiting {
                    name: f.name.clone(),
                    mod_id: f.mod_id,
                    file_id: f.file_id,
                    page: page_url(f),
                    index: i + 1,
                }),
            delete_archives: self.delete_archives,
            rate: self.rate,
        }
    }
}

/// The page of a file to press «Slow download» on (`nmm=1`: the button gives an nxm link).
pub(crate) fn page_url(f: &FetchFile) -> String {
    format!("{}&nmm=1", crate::starter::file_page_url(f.mod_id, f.file_id, f.archived))
}

fn fj(j: &mut Journal) -> &mut FetchJ {
    j.fetch.as_mut().expect("the download part has its journal")
}

/// Why a download job of the part failed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Failure {
    /// The archive of that name is already in Downloads (no `.meta`).
    Already(String),
    /// A 429.
    Rate,
    /// No connection, a timeout, a server error.
    Network,
    /// A free account's link expired (or the job has none): its page again.
    Expired,
    /// The account: no key, a refused key, no Premium any more.
    Account,
    /// Nexus refused the file (removed, hidden, 403 / 404 / 410 …) or the transfer failed.
    Refused,
}

/// Why `job` failed: from the error the queue kept (`kind`, [`DownloadManager::error_kind`]),
/// else (a job failed before a restart) from its text.
fn classify(job: &DownloadJob, kind: Option<&NexusError>, premium: bool) -> Failure {
    let Some(k) = kind else {
        return classify_text(job, premium);
    };
    match k {
        NexusError::AlreadyDownloaded(name) => Failure::Already(name.clone()),
        NexusError::RateLimited(_) => Failure::Rate,
        k if k.is_network() => Failure::Network,
        NexusError::LinkExpired | NexusError::LinkRejected | NexusError::PremiumOnly if !premium => Failure::Expired,
        NexusError::PremiumOnly | NexusError::InvalidKey | NexusError::NoKey => Failure::Account,
        _ => Failure::Refused,
    }
}

/// [`classify`] by the error text alone.
fn classify_text(job: &DownloadJob, premium: bool) -> Failure {
    let e = job.error.as_deref().unwrap_or("");
    let is = |x: NexusError| e == x.to_string();
    if !job.file_name.is_empty() && is(NexusError::AlreadyDownloaded(job.file_name.clone())) {
        Failure::Already(job.file_name.clone())
    } else if e.contains("(429)") {
        Failure::Rate
    } else if is(NexusError::Offline)
        || is(NexusError::Timeout)
        || is(NexusError::Interrupted)
        || e.starts_with("Сервер Nexus Mods временно недоступен")
    {
        Failure::Network
    } else if !premium && (e == LINK_EXPIRED || e == PREMIUM_ONLY || is(NexusError::LinkRejected)) {
        Failure::Expired
    } else if e == PREMIUM_ONLY || is(NexusError::InvalidKey) || is(NexusError::NoKey) {
        Failure::Account
    } else {
        Failure::Refused
    }
}

/// The job of a file: the recorded one, else one of the same Nexus file (a running one first).
fn job_of<'a>(list: &'a [DownloadJob], f: &FetchFile) -> Option<&'a DownloadJob> {
    let same = |j: &&DownloadJob| j.mod_id == Some(f.mod_id) && j.file_id == Some(f.file_id);
    f.job
        .as_deref()
        .and_then(|id| list.iter().find(|j| j.id == id && same(j)))
        .or_else(|| {
            list.iter()
                .filter(same)
                .find(|j| matches!(j.state, DownloadState::Queued | DownloadState::Downloading))
        })
        .or_else(|| list.iter().filter(same).find(|j| j.state == DownloadState::Done))
        .or_else(|| list.iter().filter(same).find(|j| matches!(j.state, DownloadState::Paused | DownloadState::Failed)))
}

fn active(j: &DownloadJob) -> bool {
    matches!(j.state, DownloadState::Queued | DownloadState::Downloading)
}

// ------------------------------------------------------------------------------ the flow

/// A free account's file whose page is open.
struct Waiting {
    idx: usize,
    /// The jobs of that file when the page opened, and their states.
    before: HashMap<String, DownloadState>,
    looks: u32,
}

/// One run of the download part.
struct Flow<'a, 't> {
    core: &'a Core,
    ctx: &'a Ctx,
    file: &'a RecipeFile,
    path: &'a Path,
    task: &'a TaskGuard<'t>,
    manager: Arc<DownloadManager>,
    dl_dir: PathBuf,
    zip: Option<Zip>,
    /// The account (`None`: not asked: nothing had to come from Nexus).
    premium: Option<bool>,
    waiting: Option<Waiting>,
    /// A free account's own jobs (by file index) whose link expired in this run: the job the
    /// file's new link takes over is still the install's own (in memory only: after a restart
    /// such a job is the safe side, the user's).
    expired: HashMap<usize, String>,
    since_layout: usize,
    last_layout: Instant,
    last_live: Option<Instant>,
    /// Mods laid into the profile by this run (the timeline event).
    placed_now: usize,
    /// E4: mods whose `files.json` failed in this run (not asked again until a resume), and
    /// whether the failure may pass (the network, 5xx, 429: asked again in the next run).
    lists_failed: HashMap<i64, bool>,
    changed: bool,
    batch: usize,
    /// (when, the part's downloaded bytes): the speed when the queue has none yet (see
    /// [`window_speed`]). In memory only.
    speed_window: VecDeque<(Instant, u64)>,
}

impl Core {
    /// The download part (see the module docs); returns whether folders were made or the
    /// profile changed. Ends with `j.state` still `Running` when everything is done.
    pub(super) fn recipe_fetch(
        &self,
        ctx: &Ctx,
        j: &mut Journal,
        file: &RecipeFile,
        path: &Path,
        task: &TaskGuard<'_>,
    ) -> bool {
        let Some(me) = self.me.upgrade() else {
            return false;
        };
        *lock(&self.recipes.run.skip) = None;
        #[cfg(test)]
        let batch = lock(&self.recipes.run.hooks).fetch_batch.unwrap_or(BATCH);
        #[cfg(not(test))]
        let batch = BATCH;
        let manager = me.nexus_downloads();
        let mut flow = Flow {
            core: self,
            ctx,
            file,
            path,
            task,
            manager,
            dl_dir: ctx.inst.paths.downloads.clone(),
            zip: None,
            premium: None,
            waiting: None,
            expired: HashMap::new(),
            since_layout: 0,
            last_layout: Instant::now(),
            last_live: None,
            placed_now: 0,
            lists_failed: HashMap::new(),
            changed: false,
            batch: batch.max(1),
            speed_window: VecDeque::new(),
        };
        self.events.task_start(
            super::TASK_INSTALL,
            "Скачивание для рецепта",
            Some(format!("Файлы с Nexus: {}", j.fetch.as_ref().map_or(0, |f| f.files.len()))),
        );
        self.log(&format!(
            "recipes: the download part of «{}» began ({} files)",
            j.recipe,
            j.fetch.as_ref().map_or(0, |f| f.files.len())
        ));
        if let Err(e) = flow.go(j) {
            j.state = RunState::Failed;
            j.error = Some(e);
        }
        flow.end(j);
        flow.changed
    }

    /// The live view of the running install (`getRecipeInstall`), without a write.
    fn recipe_live(&self, j: &Journal) {
        *lock(&self.recipes.run.live) = Some(j.clone());
    }

    /// The profile of the install laid out again by the recipe (see the module docs); returns how
    /// many fetched mods it placed for the first time.
    fn recipe_relayout(&self, ctx: &Ctx, j: &mut Journal, file: &RecipeFile) -> Result<usize, String> {
        let inst = &ctx.inst;
        let pdir = inst.profile_dir(&j.profile);
        if !pdir.is_dir() {
            return Err(format!("Профиля «{}» больше нет: скачанные моды не разложены.", j.profile));
        }
        let (composed, mut pl, outside) = recipe_lists(inst, j, file);
        let modlist = doryx_core::modlist::serialize_modlist(composed.lines.iter().map(|(n, p)| (n.as_str(), *p))).map_err(list_err)?;
        let plugins_txt = doryx_core::pluginlists::serialize_plugins_txt(
            pl.lines.iter().map(|(n, a)| (n.as_str(), *a)),
            doryx_core::platform::ansi_code_page(),
        )
        .map_err(list_err)?;
        let loadorder = doryx_core::pluginlists::serialize_loadorder_txt(pl.loadorder.iter().map(String::as_str)).map_err(list_err)?;
        let locked = doryx_core::pluginlists::serialize_lockedorder_txt(&pl.locked).map_err(list_err)?;
        // Built aside: «Умная сортировка» of a collection's plugins reads the profile there.
        let staging = ctx.dir.join(RELAYOUT_DIR);
        let at = staging.join("profile");
        if staging.exists() {
            std::fs::remove_dir_all(&staging).map_err(|e| format!("Недоделанные списки не убраны: {} — {e}", staging.display()))?;
        }
        std::fs::create_dir_all(&at).map_err(|e| format!("Папка не создана: {} — {e}", at.display()))?;
        let put = |name: &str, data: &[u8]| write_durable(&at.join(name), data).map_err(|e| format!("Файл профиля {name} не записан: {e}"));
        put("modlist.txt", &modlist)?;
        put("plugins.txt", &plugins_txt.bytes)?;
        put("loadorder.txt", &loadorder)?;
        put("lockedorder.txt", &locked)?;
        let mut placed_outside = None;
        if let Some(c) = &file.json.collection {
            placed_outside = Some(self.place_collection_outside(inst, &at, j, c, file, &mut pl, &outside, &put)?);
        }
        // The lists as they are, kept before they are replaced.
        let before = ctx.dir.join(LISTS_BEFORE);
        std::fs::create_dir_all(&before).map_err(|e| format!("Папка не создана: {} — {e}", before.display()))?;
        for name in LISTS {
            match std::fs::read(pdir.join(name)) {
                Ok(d) => write_durable(&before.join(name), &d).map_err(|e| format!("Копия {name} профиля не записана: {e}"))?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let _ = std::fs::remove_file(before.join(name));
                }
                Err(e) => return Err(format!("{name} профиля «{}» не прочитан: {e}", j.profile)),
            }
        }
        {
            let _busy = lock(&self.install.busy);
            for name in LISTS {
                let d = std::fs::read(at.join(name)).map_err(|e| format!("Файл профиля {name} не прочитан: {e}"))?;
                write_durable(&pdir.join(name), &d).map_err(|e| format!("Файл профиля {name} не записан: {e}"))?;
            }
        }
        let _ = std::fs::remove_dir_all(&staging);
        j.in_profile = composed.in_profile;
        j.kept = composed.kept;
        j.plugins_written = pl.loadorder.len();
        j.left_out = pl.left_out;
        if let Some(c) = j.collection.as_mut() {
            c.plugins_enabled = outside;
            if let Some(n) = placed_outside {
                c.plugins_placed = n;
            }
        }
        if !plugins_txt.unencodable.is_empty() {
            let note = format!(
                "Имена плагинов, которые plugins.txt не может хранить (кодировка Windows): {} — они не включены.",
                plugins_txt.unencodable.join(", ")
            );
            if !j.notes.contains(&note) {
                j.notes.push(note);
            }
        }
        let f = fj(j);
        let mut n = 0;
        for x in f.files.iter_mut().filter(|x| x.state == FetchState::Installed && !x.placed) {
            x.placed = true;
            n += 1;
        }
        f.dirty = false;
        Ok(n)
    }

    /// `openRecipeFetchPage`: the page of the file a free account's install waits for, again.
    pub fn open_recipe_fetch_page(&self) -> AppResult<()> {
        let page = lock(&self.recipes.run.live).as_ref().and_then(|j| {
            let f = j.fetch.as_ref()?;
            f.files.get(f.live.waiting?).map(page_url)
        });
        let page = page.ok_or_else(|| AppError::new(NOT_WAITING))?;
        self.starter
            .open_url(&page)
            .map_err(|e| AppError::new(format!("Не удалось открыть браузер ({e}): откройте страницу сами — {page}")))
    }

    /// `skipRecipeFetchFile`: the waiting file is skipped and the next page opens.
    pub fn skip_recipe_fetch_file(&self) -> AppResult<()> {
        let key = lock(&self.recipes.run.live).as_ref().and_then(|j| {
            let f = j.fetch.as_ref()?;
            f.files.get(f.live.waiting?).map(FetchFile::key)
        });
        let key = key.ok_or_else(|| AppError::new(NOT_WAITING))?;
        *lock(&self.recipes.run.skip) = Some(key);
        Ok(())
    }
}

/// How far back [`window_speed`] looks.
const SPEED_WINDOW: Duration = Duration::from_secs(4);

/// Adds the sample (`now`, `bytes`) and gives the bytes per second over the last
/// [`SPEED_WINDOW`], when the bytes grew in it and it spans at least a second.
fn window_speed(samples: &mut VecDeque<(Instant, u64)>, now: Instant, bytes: u64) -> Option<f64> {
    if samples.back().is_some_and(|&(_, b)| bytes < b) {
        // Fewer bytes than before (a file started again): the old samples say nothing.
        samples.clear();
    }
    samples.push_back((now, bytes));
    while samples.front().is_some_and(|&(t, _)| now.duration_since(t) > SPEED_WINDOW) {
        samples.pop_front();
    }
    let &(t0, b0) = samples.front()?;
    let secs = now.duration_since(t0).as_secs_f64();
    (secs >= 1.0 && bytes > b0).then(|| (bytes - b0) as f64 / secs)
}

impl Flow<'_, '_> {
    fn save(&mut self, j: &mut Journal) -> Result<(), String> {
        self.update_live(j);
        self.core.recipe_save(self.ctx, j)?;
        self.last_live = Some(Instant::now());
        Ok(())
    }

    /// The live fields from the queue (speed, bytes, the time left).
    fn update_live(&mut self, j: &mut Journal) {
        let list = self.manager.list();
        let waiting = self.waiting.as_ref().map(|w| w.idx);
        let f = fj(j);
        let mut active_bytes = 0u64;
        let mut finished_bytes = 0u64;
        let mut speed = 0f64;
        let mut left: Option<u64> = Some(0);
        for x in &f.files {
            match x.state {
                FetchState::Downloading => {
                    let job = job_of(&list, x).filter(|jb| active(jb));
                    let done = job.map_or(0, |jb| jb.done_bytes);
                    active_bytes = active_bytes.saturating_add(done);
                    speed += job.and_then(|jb| jb.speed_bps).unwrap_or(0.0);
                    let size = x.size.or(job.and_then(|jb| jb.size_bytes));
                    left = left.zip(size).map(|(l, s)| l.saturating_add(s.saturating_sub(done)));
                }
                FetchState::Queued => left = left.zip(x.size).map(|(l, s)| l.saturating_add(s)),
                _ => finished_bytes = finished_bytes.saturating_add(x.bytes),
            }
        }
        // The queue gives a job a speed only after 500 ms: small files on Premium finish
        // before that, so the part's own byte growth stands in.
        let grown = window_speed(&mut self.speed_window, Instant::now(), finished_bytes.saturating_add(active_bytes));
        if speed <= 0.0 {
            speed = grown.unwrap_or(0.0);
        }
        f.live = FetchLive {
            waiting,
            speed: (speed > 0.0).then_some(speed as u64),
            eta: left.filter(|_| speed > 0.0).map(|l| (l as f64 / speed).ceil() as u64),
            active_bytes,
        };
        if self.premium.is_some()
            && let Ok(c) = self.core.nexus_client_raw()
        {
            let r = c.rate_limits();
            f.rate = RecipeFetchRate {
                daily: r.daily_remaining,
                hourly: r.hourly_remaining,
            };
        }
    }

    /// The live view now (`force`), else at most every [`LIVE_EVERY`].
    fn live(&mut self, j: &mut Journal, force: bool) {
        if !force && self.last_live.is_some_and(|t| t.elapsed() < LIVE_EVERY) {
            return;
        }
        self.update_live(j);
        self.core.recipe_live(j);
        self.last_live = Some(Instant::now());
        self.progress(j);
    }

    fn progress(&self, j: &Journal) {
        let Some(f) = &j.fetch else { return };
        let total = f.files.len().max(1);
        let finished = f
            .files
            .iter()
            .filter(|x| matches!(x.state, FetchState::Installed | FetchState::Failed | FetchState::Skipped))
            .count();
        let detail = match self.waiting.as_ref().and_then(|w| f.files.get(w.idx).map(|x| (w.idx, x))) {
            Some((i, x)) => format!("Нажмите «Slow download»: {} · {} из {}", x.name, i + 1, f.files.len()),
            None => {
                let mut d = format!("Готово {finished} из {}", f.files.len());
                if let Some(s) = f.live.speed {
                    d.push_str(&format!(" · {}/с", crate::nexus::size_text(s)));
                }
                d
            }
        };
        self.task.progress(Some(finished as f64 / total as f64), Some(detail));
    }

    /// Stops the part by itself with `why` (Russian): no new download, no page.
    fn halt(&mut self, j: &mut Journal, why: String) {
        self.core.log(&format!("recipes: the download part stops: {why}"));
        self.waiting = None;
        let f = fj(j);
        f.live.waiting = None;
        if f.halt.is_none() {
            f.halt = Some(why);
        }
    }

    /// Ends the part now, «stopped»: the running downloads of the install are paused.
    fn stop_now(&mut self, j: &mut Journal, why: Option<String>) {
        if let Some(w) = why {
            self.halt(j, w);
        }
        self.pause_ours(j);
        j.state = RunState::Stopped;
    }

    fn pause_ours(&mut self, j: &mut Journal) {
        self.waiting = None;
        let list = self.manager.list();
        let f = fj(j);
        f.live.waiting = None;
        for x in f.files.iter().filter(|x| x.state == FetchState::Downloading) {
            if let Some(jb) = job_of(&list, x).filter(|jb| active(jb))
                && let Err(e) = self.manager.pause(&jb.id)
            {
                self.core.log(&format!("recipes: download {} not paused: {e}", jb.id));
            }
        }
    }

    /// The error the queue kept for a failed job, when it is the one `jb` shows.
    fn kind_of(&self, jb: &DownloadJob) -> Option<NexusError> {
        self.manager
            .error_kind(&jb.id)
            .filter(|k| jb.error.as_deref() == Some(k.to_string().as_str()))
    }

    fn same_build(&self) -> bool {
        self.core
            .with_session(|s| Ok(s.instance.dir.clone()))
            .is_ok_and(|d| eq_fold(&d.to_string_lossy(), &self.ctx.inst.dir.to_string_lossy()))
    }

    fn go(&mut self, j: &mut Journal) -> Result<(), String> {
        self.begin(j)?;
        loop {
            if self.core.recipes.run.stop.load(Ordering::SeqCst) {
                self.stop_now(j, None);
                break;
            }
            if !self.same_build() {
                self.stop_now(j, Some(OTHER_BUILD.into()));
                break;
            }
            self.sync_jobs(j)?;
            let f = fj(j);
            if f.dirty && (self.since_layout >= self.batch || self.last_layout.elapsed() >= IDLE_LAYOUT) && !self.layout(j)? {
                break;
            }
            let next = fj(j).files.iter().position(|x| x.state == FetchState::Downloaded);
            if let Some(i) = next {
                if let Some(r) = self.core.build_write_refusal(SERVICE) {
                    self.stop_now(j, Some(r));
                    break;
                }
                self.install(j, i)?;
                if j.state != RunState::Running {
                    break;
                }
                continue;
            }
            if fj(j).halt.is_none() {
                match self.premium {
                    Some(true) => self.feed(j)?,
                    Some(false) => self.click(j)?,
                    None => {}
                }
            }
            if self.finished(j) {
                break;
            }
            self.live(j, false);
            std::thread::sleep(POLL);
        }
        Ok(())
    }

    /// Nothing more can happen in this run: every file is final, or the part halted and nothing
    /// of it still moves.
    fn finished(&self, j: &mut Journal) -> bool {
        let list = self.manager.list();
        let f = fj(j);
        let halted = f.halt.is_some();
        if self.waiting.is_some() && !halted {
            return false;
        }
        !f.files.iter().any(|x| match x.state {
            FetchState::Queued => !halted,
            FetchState::Downloading => !halted || job_of(&list, x).is_some_and(active),
            FetchState::Downloaded => true,
            _ => false,
        })
    }

    /// The start of a run: what D2's steps already made (a resume), what Downloads hold, the
    /// account, the paused downloads of the install go on.
    fn begin(&mut self, j: &mut Journal) -> Result<(), String> {
        fj(j).halt = None;
        // A cut after the last step of a file: it is installed, its own archive handled as
        // `install` would have.
        for i in 0..fj(j).files.len() {
            if fj(j).files[i].state == FetchState::Downloaded {
                self.settle_file(j, i);
                self.own_archive(j, i);
            }
        }
        let dl = crate::recipes::install::downloads(&self.dl_dir);
        for x in fj(j).files.iter_mut().filter(|x| x.state == FetchState::Queued) {
            let mut notes = Vec::new();
            if let Some(a) = dl.find(Some(x.key()), x.file_name.as_deref(), x.size, &mut notes) {
                x.found(a, false);
            }
        }
        let needs = fj(j)
            .files
            .iter()
            .any(|x| matches!(x.state, FetchState::Queued | FetchState::Downloading));
        if needs {
            let (account, check) = self.core.nexus_account_check();
            match check {
                crate::nexus::AccountCheck::Usable => {
                    self.premium = Some(account.is_premium);
                    fj(j).premium = Some(account.is_premium);
                }
                crate::nexus::AccountCheck::NoKey => self.halt(j, NexusError::NoKey.to_string()),
                _ => {
                    let why = account
                        .error
                        .unwrap_or_else(|| "Аккаунт Nexus сейчас недоступен.".to_string());
                    self.halt(j, why);
                }
            }
        } else if fj(j).premium.is_none() {
            fj(j).premium = self.core.nexus_premium_known();
        }
        // E4: the policies, once the account answers.
        if self.premium.is_some() {
            for i in 0..fj(j).files.len() {
                self.resolve(j, i);
            }
        }
        if self.premium.is_some() {
            let list = self.manager.list();
            let premium = self.premium == Some(true);
            for x in fj(j).files.iter().filter(|x| x.state == FetchState::Downloading) {
                let Some(jb) = job_of(&list, x) else { continue };
                let r = match jb.state {
                    DownloadState::Paused => self.manager.resume(&jb.id),
                    DownloadState::Failed
                        if !matches!(classify(jb, self.kind_of(jb).as_ref(), premium), Failure::Refused | Failure::Already(_)) =>
                    {
                        self.manager.retry(&jb.id)
                    }
                    _ => Ok(()),
                };
                if let Err(e) = r {
                    self.core.log(&format!("recipes: download {} not resumed: {e}", jb.id));
                }
            }
        }
        self.save(j)
    }

    /// The downloading files against the queue.
    fn sync_jobs(&mut self, j: &mut Journal) -> Result<(), String> {
        let list = self.manager.list();
        let premium = self.premium == Some(true);
        let mut changed = false;
        for i in 0..fj(j).files.len() {
            let x = &fj(j).files[i];
            if x.state != FetchState::Downloading {
                continue;
            }
            let Some(jb) = job_of(&list, x).cloned() else {
                // Gone from the queue: its archive, else it is downloaded again.
                let found = doryx_nexus::meta::find_download(&self.dl_dir, x.mod_id, x.file_id);
                let x = &mut fj(j).files[i];
                match found {
                    Some(name) => x.found(name, false),
                    None => {
                        x.state = FetchState::Queued;
                        x.job = None;
                    }
                }
                changed = true;
                continue;
            };
            match jb.state {
                DownloadState::Done => {
                    let name = jb
                        .path
                        .as_deref()
                        .map(Path::new)
                        .filter(|p| p.is_file())
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned());
                    let x = &mut fj(j).files[i];
                    match name {
                        Some(name) => {
                            let ours = x.ours;
                            x.found(name, ours);
                            x.job = Some(jb.id.clone());
                            // The job finished while this part waited for it: downloaded now, even
                            // when it is the user's (a paused / failed job taken over) — `ours` only
                            // decides whether «удалять архивы» may delete it.
                            x.from_downloads = false;
                            x.bytes = jb.size_bytes.unwrap_or(jb.done_bytes);
                        }
                        None => x.fail("Архив скачан, но его нет в «Загрузках»."),
                    }
                    changed = true;
                }
                DownloadState::Canceled => {
                    fj(j).files[i].fail(CANCELED_IN_DOWNLOADS);
                    changed = true;
                }
                DownloadState::Failed => match classify(&jb, self.kind_of(&jb).as_ref(), premium) {
                    Failure::Already(name) => {
                        fj(j).files[i].found(name, false);
                        let _ = self.manager.remove(&jb.id, false);
                        changed = true;
                    }
                    Failure::Rate => {
                        let wait = self.core.nexus_client_raw().ok().and_then(|c| c.paused_for(doryx_nexus::now_secs()));
                        match wait {
                            Some(w) if w > RATE_WAIT_MAX => {
                                self.halt(
                                    j,
                                    format!(
                                        "Лимит запросов к Nexus Mods исчерпан: скачивание остановлено. {} Потом нажмите «Продолжить».",
                                        try_again_in(w)
                                    ),
                                );
                                changed = true;
                            }
                            // The client waits out its pause; the job goes again after it.
                            Some(_) => {}
                            None => {
                                if let Err(e) = self.manager.retry(&jb.id) {
                                    fj(j).files[i].fail(e.to_string());
                                    changed = true;
                                }
                            }
                        }
                    }
                    Failure::Network | Failure::Account => {
                        if fj(j).halt.is_none() {
                            self.halt(j, jb.error.clone().unwrap_or_default());
                            changed = true;
                        }
                    }
                    Failure::Expired => {
                        // A free account: its page again (the partial file waits in the queue).
                        let x = &mut fj(j).files[i];
                        if x.ours {
                            self.expired.insert(i, jb.id.clone());
                        }
                        x.state = FetchState::Queued;
                        x.job = None;
                        changed = true;
                    }
                    Failure::Refused => {
                        self.refused(j, i, jb.error.clone().unwrap_or_else(|| "Загрузка не удалась.".into()));
                        changed = true;
                    }
                },
                // Paused in «Загрузки» by the user (the part pauses its own only as it ends): it
                // would never come, so the part stops and says where to go on.
                DownloadState::Paused => {
                    if fj(j).halt.is_none() {
                        let why = paused_in_downloads(&fj(j).files[i].name);
                        self.halt(j, why);
                        changed = true;
                    }
                }
                DownloadState::Queued | DownloadState::Downloading => {}
            }
        }
        if changed {
            self.save(j)?;
        }
        Ok(())
    }

    /// Premium: the next files into the queue, a few ahead.
    fn feed(&mut self, j: &mut Journal) -> Result<(), String> {
        if self
            .core
            .nexus_client_raw()
            .ok()
            .and_then(|c| c.paused_for(doryx_nexus::now_secs()))
            .is_some()
        {
            // The client waits after a 429.
            return Ok(());
        }
        let list = self.manager.list();
        let mut running = fj(j)
            .files
            .iter()
            .filter(|x| x.state == FetchState::Downloading && job_of(&list, x).is_some_and(active))
            .count();
        while running < AHEAD {
            let Some(i) = fj(j).files.iter().position(|x| x.state == FetchState::Queued) else {
                break;
            };
            let (mod_id, file_id) = fj(j).files[i].key();
            // `enqueue` takes over a job of this file already in the queue (queued, downloading,
            // paused, failed): such a download is the user's, never ours to delete.
            let theirs: Vec<String> = list
                .iter()
                .filter(|jb| jb.mod_id == Some(mod_id) && jb.file_id == Some(file_id))
                .map(|jb| jb.id.clone())
                .collect();
            let r = self.manager.enqueue(Enqueue {
                source: JobSource::Premium,
                mod_id,
                file_id,
                nxm: None,
                dir: self.dl_dir.clone(),
            });
            match r {
                Ok(jb) => {
                    self.core.log(&format!("recipes: premium download queued: mod {mod_id} file {file_id} (job {})", jb.id));
                    let x = &mut fj(j).files[i];
                    x.ours = !theirs.contains(&jb.id) || x.job.as_deref() == Some(jb.id.as_str());
                    x.state = FetchState::Downloading;
                    x.job = Some(jb.id);
                    running += 1;
                }
                Err(NexusError::AlreadyDownloaded(name)) => fj(j).files[i].found(name, false),
                Err(NexusError::RateLimited(_)) => break,
                Err(e) if e.is_auth() || e.is_network() || e == NexusError::PremiumOnly => {
                    self.halt(j, e.to_string());
                    self.save(j)?;
                    break;
                }
                Err(e) => self.refused(j, i, e.to_string()),
            }
            self.save(j)?;
        }
        Ok(())
    }

    /// E4: the mod's `files.json` (with its update chain): from the journal, else asked once; a
    /// failure is not asked again in this run.
    fn mod_files(&mut self, j: &mut Journal, mod_id: i64) -> Option<ModFiles> {
        if let Some(m) = fj(j).mod_files.iter().find(|m| m.mod_id == mod_id) {
            return Some(m.files.clone());
        }
        if self.lists_failed.contains_key(&mod_id) {
            return None;
        }
        let r = self.core.nexus_client_raw().and_then(|c| c.mod_files(mod_id));
        match r {
            Ok(files) => {
                fj(j).mod_files.push(ModFilesJ { mod_id, files: files.clone() });
                Some(files)
            }
            Err(e) => {
                self.core.log(&format!("recipes: the file list of mod {mod_id} not read (the recipe's file is taken): {e}"));
                self.lists_failed.insert(mod_id, e.is_network() || matches!(e, NexusError::RateLimited(_)));
                None
            }
        }
    }

    /// E4: a queued file of the policy «latest» / «prefer» looked at once (see the module docs).
    fn resolve(&mut self, j: &mut Journal, i: usize) {
        let x = &fj(j).files[i];
        if x.policy == Policy::Exact || x.resolved || x.newer.is_some() || x.state != FetchState::Queued {
            return;
        }
        let (mod_id, file_id, policy, archived) = (x.mod_id, x.file_id, x.policy, x.archived);
        let files = self.mod_files(j, mod_id);
        if files.is_none() && self.lists_failed.get(&mod_id) == Some(&true) {
            // A failure that may pass: the recipe's file now, the list asked again in the next run
            // (a resume), never again in this one.
            return;
        }
        let pick = files.and_then(|mf| {
            let newest = match policy {
                Policy::Latest => true,
                // OLD_VERSION is no «archived»: the recipe's file.
                Policy::Prefer => archived || mf.file(file_id).is_none_or(|f| f.category_id == Some(CATEGORY_ARCHIVED)),
                Policy::Exact => false,
            };
            newest.then(|| mf.newest_update(file_id).cloned()).flatten()
        });
        fj(j).files[i].resolved = true;
        if let Some(nf) = pick {
            self.substitute(j, i, &nf);
        }
    }

    /// A refusal of Nexus for a file: «prefer» tries the newest of its update chain once (E4), any
    /// other file fails with `why`.
    fn refused(&mut self, j: &mut Journal, i: usize, why: String) {
        let x = &fj(j).files[i];
        if x.policy == Policy::Prefer && x.newer.is_none() && !x.fell_back {
            let (mod_id, file_id) = x.key();
            fj(j).files[i].fell_back = true;
            if let Some(nf) = self.mod_files(j, mod_id).and_then(|mf| mf.newest_update(file_id).cloned()) {
                self.core.log(&format!("recipes: file {file_id} of mod {mod_id} refused ({why}): its newest file instead"));
                self.substitute(j, i, &nf);
                return;
            }
        }
        fj(j).files[i].fail(why);
    }

    /// E4: `nf` stands in for the file `i` (queued again; taken from Downloads when it is there).
    fn substitute(&mut self, j: &mut Journal, i: usize, nf: &RawFile) {
        let x = &mut fj(j).files[i];
        self.core.log(&format!(
            "recipes: «{}» ({:?}): file {} of mod {} instead of {}",
            x.name, x.policy, nf.file_id, x.mod_id, x.file_id
        ));
        let text = |v: &Option<String>| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        x.newer = Some(NewerJ {
            from_file_id: x.file_id,
            from_version: x.version.clone(),
            to_version: text(&nf.version).or_else(|| text(&nf.mod_version)),
        });
        x.file_id = nf.file_id;
        x.file_name = text(&nf.file_name);
        x.size = nf.listed_size();
        x.md5 = None;
        x.archived = nf.category_id == Some(CATEGORY_ARCHIVED);
        x.state = FetchState::Queued;
        x.job = None;
        x.error = None;
        x.ours = false;
        if let Some(a) = doryx_nexus::meta::find_download(&self.dl_dir, x.mod_id, x.file_id) {
            x.found(a, false);
        }
    }

    /// A free account: the waiting file's link, a skip, else the next file's page.
    fn click(&mut self, j: &mut Journal) -> Result<(), String> {
        let skip = lock(&self.core.recipes.run.skip).take();
        if let Some(w) = self.waiting.as_mut() {
            let i = w.idx;
            let x = &fj(j).files[i];
            let (key, name) = (x.key(), x.name.clone());
            if skip == Some(key) {
                self.core.log(&format!("recipes: «{name}» skipped"));
                self.waiting = None;
                let f = fj(j);
                f.files[i].state = FetchState::Skipped;
                f.live.waiting = None;
                return self.save(j);
            }
            let list = self.manager.list();
            let arrived = list
                .iter()
                .find(|jb| jb.mod_id == Some(key.0) && jb.file_id == Some(key.1) && w.before.get(&jb.id) != Some(&jb.state));
            if let Some(jb) = arrived {
                self.core.log(&format!("recipes: the link of «{name}» arrived (job {})", jb.id));
                let id = jb.id.clone();
                // A job there before the page opened is the user's (`enqueue` takes over their
                // paused or failed one), unless it is this run's own whose link expired.
                let ours = !w.before.contains_key(&id) || self.expired.get(&i) == Some(&id);
                self.waiting = None;
                let f = fj(j);
                f.live.waiting = None;
                let x = &mut f.files[i];
                x.state = FetchState::Downloading;
                x.job = Some(id);
                x.ours = ours;
                return self.save(j);
            }
            w.looks += 1;
            if w.looks.is_multiple_of(FIND_EVERY)
                && let Some(a) = doryx_nexus::meta::find_download(&self.dl_dir, key.0, key.1)
            {
                self.waiting = None;
                let f = fj(j);
                f.live.waiting = None;
                f.files[i].found(a, false);
                return self.save(j);
            }
            return Ok(());
        }
        let Some(i) = fj(j).files.iter().position(|x| x.state == FetchState::Queued) else {
            return Ok(());
        };
        let x = fj(j).files[i].clone();
        if let Some(a) = doryx_nexus::meta::find_download(&self.dl_dir, x.mod_id, x.file_id) {
            fj(j).files[i].found(a, false);
            return self.save(j);
        }
        let list = self.manager.list();
        let same = |jb: &&DownloadJob| jb.mod_id == Some(x.mod_id) && jb.file_id == Some(x.file_id);
        if let Some(jb) = list.iter().filter(same).find(|jb| active(jb)) {
            // Already coming (a link pressed earlier).
            let ours = x.job.as_deref() == Some(jb.id.as_str());
            let y = &mut fj(j).files[i];
            y.state = FetchState::Downloading;
            y.job = Some(jb.id.clone());
            y.ours = ours;
            return self.save(j);
        }
        let before = list.iter().filter(same).map(|jb| (jb.id.clone(), jb.state)).collect();
        let page = page_url(&x);
        let opened = self.core.starter.open_url(&page);
        if let Err(e) = &opened {
            self.core.log(&format!("recipes: the page of «{}» not opened: {e}", x.name));
        }
        self.waiting = Some(Waiting { idx: i, before, looks: 0 });
        let total = fj(j).files.len();
        fj(j).live.waiting = Some(i);
        self.live(j, true);
        self.task.notice(match opened {
            Ok(()) => format!("Нажмите «Slow download» на странице файла: {} · {} из {total}", x.name, i + 1),
            Err(_) => format!("Откройте страницу файла и нажмите «Slow download»: {page}"),
        });
        Ok(())
    }

    /// A downloaded file: checked, installed into its lines' folders (D2's step), its archive
    /// deleted when asked and it is the install's own.
    fn install(&mut self, j: &mut Journal, i: usize) -> Result<(), String> {
        let x = fj(j).files[i].clone();
        let Some(archive) = x.archive.clone() else {
            fj(j).files[i].fail("Архив не найден в «Загрузках».");
            return self.save(j);
        };
        let p = self.dl_dir.join(&archive);
        let len = match std::fs::metadata(&p) {
            Ok(m) if m.is_file() => m.len(),
            _ => {
                fj(j).files[i].fail(format!("Архива «{archive}» больше нет в «Загрузках»."));
                return self.save(j);
            }
        };
        if let Some(want) = x.size
            && want != len
        {
            fj(j).files[i].fail(format!(
                "Размер архива «{archive}» не совпал с рецептом: {} вместо {} — мод не поставлен, архив оставлен в «Загрузках».",
                crate::nexus::size_text(len),
                crate::nexus::size_text(want)
            ));
            return self.save(j);
        }
        if let Some(want) = &x.md5 {
            self.task.progress(None, Some(format!("Проверка архива · {}", x.name)));
            let stop = || self.core.recipes.run.stop.load(Ordering::SeqCst);
            match doryx_nexus::md5::file_md5(&p, &stop) {
                Ok(Some(h)) if h.eq_ignore_ascii_case(want) => {}
                Ok(Some(_)) => {
                    fj(j).files[i].fail(format!(
                        "MD5 архива «{archive}» не совпал с рецептом — мод не поставлен, архив оставлен в «Загрузках»."
                    ));
                    return self.save(j);
                }
                // A stop: the file stays downloaded, the loop ends.
                Ok(None) => {
                    self.stop_now(j, None);
                    return Ok(());
                }
                Err(e) => {
                    fj(j).files[i].fail(format!("Архив «{archive}» не прочитан: {e}."));
                    return self.save(j);
                }
            }
        }
        // The steps, recorded before any folder is made.
        let mut steps = Vec::new();
        for &r in &x.rows {
            let Some(row) = j.rows.get(r) else { continue };
            let at = match j.steps.iter().position(|s| s.fetched && s.line == Some(r)) {
                Some(at) => at,
                None => {
                    j.steps.push(Step {
                        kind: StepKind::Install,
                        name: row.name.clone(),
                        folder: row.folder.clone(),
                        line: Some(r),
                        archive: Some(archive.clone()),
                        state: StepState::Pending,
                        error: None,
                        fomod: None,
                        bytes: 0,
                        fetched: true,
                        patches: Vec::new(),
                        replicate: None,
                        // E4: the author's patches are of another file.
                        newer: x.newer.is_some(),
                    });
                    j.steps.len() - 1
                }
            };
            steps.push(at);
        }
        self.save(j)?;
        let total = fj(j).files.len();
        for at in steps {
            if !matches!(j.steps[at].state, StepState::Pending | StepState::Working) {
                continue;
            }
            self.task.progress(None, Some(format!("Установка · {} · {} из {total}", j.steps[at].name, i + 1)));
            j.steps[at].state = StepState::Working;
            self.save(j)?;
            let r = {
                let _busy = lock(&self.core.install.busy);
                let (core, ctx, file, path) = (self.core, self.ctx, self.file, self.path);
                let (id, step) = (j.id.clone(), j.steps[at].clone());
                // The zip is out of `self` while the step runs: `keep` saves through `self`.
                let mut zip = self.zip.take();
                let r = core.recipe_step(ctx, &id, &step, file, path, &mut zip, &mut |out| {
                    keep_outcome(j, at, out);
                    self.save(j)
                });
                self.zip = zip;
                r
            };
            let s = &mut j.steps[at];
            match r {
                Ok(out) => {
                    s.done(out);
                    self.changed = true;
                }
                Err(e) => {
                    self.core.log(&format!("recipes: «{}» not installed: {e}", s.name));
                    s.state = StepState::Failed;
                    s.error = Some(e);
                }
            }
            self.save(j)?;
        }
        self.settle_file(j, i);
        self.own_archive(j, i);
        #[cfg(test)]
        {
            let hook = lock(&self.core.recipes.run.hooks).after_fetch_install.clone();
            if let Some(h) = hook {
                h(i);
            }
        }
        self.save(j)
    }

    /// A file whose steps all ended: installed (a folder made) or failed.
    fn settle_file(&mut self, j: &mut Journal, i: usize) {
        let rows = fj(j).files[i].rows.clone();
        let steps: Vec<&Step> = j
            .steps
            .iter()
            .filter(|s| s.fetched && s.line.is_some_and(|l| rows.contains(&l)))
            .collect();
        if steps.is_empty() || steps.iter().any(|s| matches!(s.state, StepState::Pending | StepState::Working)) {
            return;
        }
        let error = steps.iter().find_map(|s| s.error.clone());
        let any = steps.iter().any(|s| s.state == StepState::Done);
        let f = fj(j);
        let x = &mut f.files[i];
        if any {
            x.state = FetchState::Installed;
            x.placed = false;
            f.dirty = true;
            self.since_layout += 1;
        } else {
            x.fail(error.unwrap_or_else(|| "Мод не поставлен.".into()));
        }
    }

    /// An installed file's own archive (DXMod downloaded it for this install): deleted when asked
    /// and every folder of it is made, else its `.meta` says `installed=true`. Archives found in
    /// Downloads stay as they are.
    fn own_archive(&self, j: &Journal, i: usize) {
        let Some(x) = j.fetch.as_ref().and_then(|f| f.files.get(i)) else { return };
        let Some(archive) = x.archive.as_deref().filter(|_| x.state == FetchState::Installed && x.ours) else {
            return;
        };
        let p = self.dl_dir.join(archive);
        if !p.is_file() {
            return;
        }
        let all_done = j
            .steps
            .iter()
            .filter(|s| s.fetched && s.line.is_some_and(|l| x.rows.contains(&l)))
            .all(|s| s.state == StepState::Done);
        if j.fetch.as_ref().is_some_and(|f| f.delete_archives) && all_done {
            self.delete_archive(x, &p);
        } else {
            if let Err(e) = doryx_install::archive::mark_download_installed(&p) {
                self.core.log(&format!("recipes: .meta of {archive} not updated: {e}"));
            }
            self.core.download_installed_changed(&p);
        }
    }

    /// The install's own archive and its `.meta` out of Downloads (through the queue when its job
    /// is there, so the list forgets it too).
    fn delete_archive(&self, x: &FetchFile, p: &Path) {
        let by_job = x
            .job
            .as_deref()
            .and_then(|id| self.manager.get(id))
            .filter(|jb| jb.state == DownloadState::Done && jb.path.as_deref().is_some_and(|q| eq_fold(q, &p.to_string_lossy())));
        let r = match by_job {
            Some(jb) => self.manager.remove(&jb.id, true).map_err(|e| e.to_string()),
            None => {
                let r = std::fs::remove_file(p).map_err(|e| e.to_string());
                if r.is_ok() {
                    let _ = std::fs::remove_file(doryx_nexus::meta::meta_path(p));
                    self.core.events.emit(crate::events::EV_DOWNLOADS_CHANGED, serde_json::Value::Null);
                }
                r
            }
        };
        match r {
            Ok(()) => self.core.log(&format!("recipes: archive {} deleted after its install", p.display())),
            Err(e) => self.core.log(&format!("recipes: archive {} not deleted: {e}", p.display())),
        }
    }

    /// The profile laid out now; `false`: refused (the part stops).
    fn layout(&mut self, j: &mut Journal) -> Result<bool, String> {
        if let Some(r) = self.core.build_write_refusal(SERVICE) {
            self.stop_now(j, Some(r));
            return Ok(false);
        }
        self.task.progress(None, Some(format!("Профиль «{}» · раскладка по рецепту", j.profile)));
        match self.core.recipe_relayout(self.ctx, j, self.file) {
            Ok(n) => {
                self.placed_now += n;
                self.since_layout = 0;
                self.last_layout = Instant::now();
                self.changed = true;
                self.save(j)?;
                self.core.recipe_reload_session();
                Ok(true)
            }
            Err(e) => {
                self.core.log(&format!("recipes: the profile not laid out: {e}"));
                self.stop_now(j, Some(e));
                self.save(j)?;
                Ok(false)
            }
        }
    }

    /// The end of a run: the profile laid out once more, the timeline event, the state.
    fn end(&mut self, j: &mut Journal) {
        self.waiting = None;
        fj(j).live = FetchLive::default();
        // Not into another build's session: the next «Продолжить» lays it out.
        if j.state != RunState::Failed
            && fj(j).dirty
            && self.same_build()
            && let Err(e) = self.layout(j)
        {
            j.state = RunState::Failed;
            j.error = Some(e);
        }
        if j.state == RunState::Running {
            let f = fj(j);
            if f.unfinished() {
                // Halted: the limit, the account … (the reason is in `halt`).
                j.state = RunState::Stopped;
            } else {
                f.halt = None;
            }
        }
        if self.placed_now > 0 {
            let rec = crate::timeline::Rec {
                title: Some(format!("Скачивание для рецепта «{}»", j.recipe)),
                detail: Some(format!("В профиль «{}» добавлено {}.", j.profile, ru::count(self.placed_now, MODS))),
                always: true,
                ..crate::timeline::Rec::new(TimelineEventKind::Recipe)
            };
            if self.core.timeline_record_profile(&self.ctx.inst, &j.profile, rec).is_none() {
                self.core.log("recipes: the timeline event of the download part was not recorded");
            }
        }
        let (recipe, state) = (j.recipe.clone(), j.state);
        let f = fj(j);
        let count = |s: FetchState| f.files.iter().filter(|x| x.state == s).count();
        self.core.log(&format!(
            "recipes: the download part of «{recipe}» ended {state:?}: {} installed, {} failed, {} skipped, {} left{}",
            count(FetchState::Installed),
            count(FetchState::Failed),
            count(FetchState::Skipped),
            f.files.iter().filter(|x| matches!(x.state, FetchState::Queued | FetchState::Downloading | FetchState::Downloaded)).count(),
            f.halt.as_deref().map(|h| format!(" ({h})")).unwrap_or_default()
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_speed_counts_the_part_s_byte_growth() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut w = VecDeque::new();
        assert_eq!(window_speed(&mut w, at(0), 0), None, "one sample");
        assert_eq!(window_speed(&mut w, at(500), 4_000_000), None, "under a second");
        // 8 MB in 2 s.
        assert_eq!(window_speed(&mut w, at(2_000), 8_000_000), Some(4_000_000.0));
        // The oldest sample leaves the 4 s window: 12 MB - 4 MB over 4.5 - 0.5 s.
        assert_eq!(window_speed(&mut w, at(4_500), 12_000_000), Some(2_000_000.0));
        // Nothing grew over the whole window: no speed.
        for ms in [6_000, 7_000, 9_000] {
            window_speed(&mut w, at(ms), 12_000_000);
        }
        assert_eq!(window_speed(&mut w, at(9_500), 12_000_000), None);
        // Fewer bytes than before: start over.
        assert_eq!(window_speed(&mut w, at(10_000), 1_000), None);
        assert_eq!(window_speed(&mut w, at(11_000), 2_001_000), Some(2_000_000.0));
    }

    fn failed(e: &NexusError) -> DownloadJob {
        DownloadJob {
            id: "dl-1".into(),
            file_name: "A.7z".into(),
            mod_name: None,
            mod_id: Some(1),
            file_id: Some(2),
            version: None,
            size_bytes: None,
            done_bytes: 0,
            speed_bps: None,
            state: DownloadState::Failed,
            error: Some(e.to_string()),
            path: None,
            source: JobSource::Nxm,
            started_at: String::new(),
            resumable: true,
            installed: false,
        }
    }

    /// Each error by the error the queue kept and, after a restart, by its text alone.
    #[test]
    fn a_failed_job_is_classified_by_its_error_or_its_text() {
        use Failure as F;
        let cases: Vec<(NexusError, F, F)> = vec![
            // (error, a free account, Premium)
            (NexusError::AlreadyDownloaded("A.7z".into()), F::Already("A.7z".into()), F::Already("A.7z".into())),
            (NexusError::RateLimited(Some(60)), F::Rate, F::Rate),
            (NexusError::Offline, F::Network, F::Network),
            (NexusError::Timeout, F::Network, F::Network),
            (NexusError::Interrupted, F::Network, F::Network),
            (NexusError::Server(503), F::Network, F::Network),
            (NexusError::LinkExpired, F::Expired, F::Refused),
            (NexusError::LinkRejected, F::Expired, F::Refused),
            (NexusError::PremiumOnly, F::Expired, F::Account),
            (NexusError::InvalidKey, F::Account, F::Account),
            (NexusError::NoKey, F::Account, F::Account),
            (NexusError::NotFound("файл 2 мода 1".into()), F::Refused, F::Refused),
            (NexusError::Forbidden(String::new()), F::Refused, F::Refused),
            (NexusError::Message("Скачанный файл повреждён.".into()), F::Refused, F::Refused),
        ];
        for (e, free, premium) in cases {
            let jb = failed(&e);
            assert_eq!(classify(&jb, Some(&e), false), free, "{e:?}, free");
            assert_eq!(classify(&jb, Some(&e), true), premium, "{e:?}, premium");
            assert_eq!(classify(&jb, None, false), free, "{e:?}, free, by text");
            assert_eq!(classify(&jb, None, true), premium, "{e:?}, premium, by text");
        }
    }
}
