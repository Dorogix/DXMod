//! The download queue.
//!
//! - **Jobs.** [`DownloadManager::enqueue`] adds a job per Nexus file (mod id + file id). A
//!   queued or downloading job of the same file is reused and takes the new nxm key; so is a
//!   paused or failed one (a new «Mod Manager Download» click revives it). The file is resolved
//!   (file info, mod info, download URLs) right away on its own thread, so an nxm key cannot
//!   expire while the job waits; resolving does not count toward the limit of
//!   [`ManagerConfig::max_parallel`] transfers (2).
//! - **Already downloaded.** Where MO2 asks «Download again?», DXMod refuses with
//!   [`NexusError::AlreadyDownloaded`] (the user deletes the old archive to download it anew):
//!   at once when an archive of the same mod + file id is in the downloads folder (its `.meta`,
//!   [`crate::meta::find_download`], or a finished job of DXMod), and once the file is resolved
//!   when an archive of the same name is there. No `1_<name>` copy is made of a file the user
//!   already has.
//! - **Files.** The target name is MO2's: the sanitised Nexus file name. MO2's prefix rule
//!   `1_<name>`, `2_<name>`… (`DownloadManager::getDownloadFileName`) only steps around names
//!   still being downloaded (`.unfinished` files, other jobs' targets) or an archive that
//!   appeared while this one downloaded. The name is chosen when the transfer first starts and
//!   kept. Bytes go to `<target>.unfinished`, renamed on completion; then the MO2 `.meta` is
//!   written ([`crate::meta`]) and the listener hears `downloads_changed`.
//! - **Servers.** The download URLs are tried in order; only a network or HTTP failure moves on
//!   to the next one. A disk error (disk full, access denied) fails the job at once with a
//!   Russian explanation ([`crate::fetch::disk_error`]).
//! - **Controls.** Pause keeps the partial file (resume continues with an HTTP range), cancel
//!   deletes it, retry starts a failed or canceled job again, remove forgets a job (the partial
//!   file is deleted; a finished archive and its `.meta` only on request). A download server
//!   that refuses its link (403 / 404 / 410) makes the job ask Nexus for a new link once.
//! - **Persistence.** `<data>\downloads.json` keeps the jobs (Nexus metadata, target, state)
//!   but never nxm keys or download URLs, which live in memory only. After a restart queued and
//!   downloading jobs are paused; resuming one asks Nexus for new URLs, which needs Premium or
//!   a new nxm link (clicking «Mod Manager Download» again re-attaches it).
//! - **Events.** [`Listener::jobs`] gets the whole list on every state change at once and on
//!   progress at most every [`ManagerConfig::emit_interval`] (250 ms, ~4/s).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::client::{ResolveRequest, Resolved};
use crate::fetch::{self, CONTROL_NONE, Control, FetchEnd, Progress};
use crate::nxm::NxmKey;
use crate::text::{iso_now, sanitize_file_name};
use crate::types::{DownloadJob, DownloadState, FileMeta, JobSource};
use crate::{NexusClient, NexusError, Result};

/// The job list inside the manager's data folder.
pub const JOBS_FILE: &str = "downloads.json";

/// Suffix of a file being downloaded (as MO2).
pub const UNFINISHED: &str = ".unfinished";

/// Turns a file request into metadata and download URLs (the Nexus client in the app).
pub trait Resolver: Send + Sync {
    fn resolve(&self, req: &ResolveRequest) -> Result<Resolved>;
}

impl Resolver for NexusClient {
    fn resolve(&self, req: &ResolveRequest) -> Result<Resolved> {
        NexusClient::resolve(self, req)
    }
}

/// Where the manager reports.
pub trait Listener: Send + Sync {
    /// The whole job list (state changes at once, progress throttled).
    fn jobs(&self, jobs: &[DownloadJob]);
    /// A file was added to or removed from a downloads folder.
    fn downloads_changed(&self);
    /// Diagnostics (never contains keys or URLs).
    fn log(&self, _msg: &str) {}
}

/// Settings of a [`DownloadManager`].
#[derive(Debug, Clone)]
pub struct ManagerConfig {
    /// Folder of `downloads.json` (`<dxmod-data>\nexus`).
    pub data_dir: PathBuf,
    /// User-Agent for download servers.
    pub user_agent: String,
    /// Transfers at the same time.
    pub max_parallel: usize,
    /// Minimum time between two progress events.
    pub emit_interval: Duration,
}

impl ManagerConfig {
    pub fn new(data_dir: PathBuf, user_agent: String) -> ManagerConfig {
        ManagerConfig {
            data_dir,
            user_agent,
            max_parallel: 2,
            emit_interval: Duration::from_millis(250),
        }
    }
}

/// What to download.
#[derive(Debug, Clone)]
pub struct Enqueue {
    pub source: JobSource,
    pub mod_id: i64,
    pub file_id: i64,
    /// The signed part of an nxm link (free accounts); `None` = Premium direct download.
    pub nxm: Option<NxmKey>,
    /// Downloads folder of the instance.
    pub dir: PathBuf,
}

struct Job {
    view: DownloadJob,
    seq: u64,
    meta: Option<FileMeta>,
    dir: PathBuf,
    target: Option<PathBuf>,
    /// Memory only.
    nxm: Option<NxmKey>,
    /// Memory only.
    urls: Vec<String>,
    resolving: bool,
    running: bool,
    /// Asked Nexus for a new link after a download server refused the old one.
    re_resolved: bool,
    control: Arc<AtomicU8>,
    speed_mark: Option<(Instant, u64)>,
    /// Why a failed job failed, as the error itself (memory only; `None` unless `Failed`).
    error_kind: Option<NexusError>,
}

impl Job {
    fn partial(&self) -> Option<PathBuf> {
        self.target.as_deref().map(partial_of)
    }

    fn is_file(&self, mod_id: i64, file_id: i64) -> bool {
        self.view.mod_id == Some(mod_id) && self.view.file_id == Some(file_id)
    }

    fn set_state(&mut self, state: DownloadState) {
        self.view.state = state;
        if state != DownloadState::Failed {
            self.error_kind = None;
        }
        if state != DownloadState::Downloading {
            self.view.speed_bps = None;
            self.speed_mark = None;
        }
    }

    fn fail(&mut self, e: NexusError) {
        self.set_state(DownloadState::Failed);
        self.view.error = Some(e.to_string());
        self.error_kind = Some(e);
    }

    fn base_name(&self) -> String {
        let from_meta = self
            .meta
            .as_ref()
            .map(|m| sanitize_file_name(m.file_name.trim()))
            .filter(|n| !n.is_empty());
        let from_url = self
            .urls
            .first()
            .and_then(|u| u.split(['?', '#']).next())
            .and_then(|u| u.rsplit('/').next())
            .map(|n| sanitize_file_name(&crate::text::percent_decode(n)))
            .filter(|n| !n.is_empty());
        from_meta.or(from_url).unwrap_or_else(|| {
            format!(
                "nexus-{}-{}",
                self.view.mod_id.unwrap_or(0),
                self.view.file_id.unwrap_or(0)
            )
        })
    }

    fn record(&self) -> JobRecord {
        JobRecord {
            job: self.view.clone(),
            seq: self.seq,
            meta: self.meta.clone(),
            dir: self.dir.clone(),
            target: self.target.clone(),
        }
    }
}

/// `<target>.unfinished`.
pub fn partial_of(target: &Path) -> PathBuf {
    let mut p = target.as_os_str().to_owned();
    p.push(UNFINISHED);
    p.into()
}

/// One persisted job: public data only.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JobRecord {
    job: DownloadJob,
    seq: u64,
    meta: Option<FileMeta>,
    dir: PathBuf,
    target: Option<PathBuf>,
}

#[derive(Debug, Serialize, Deserialize)]
struct JobsFile {
    version: u32,
    jobs: Vec<JobRecord>,
}

struct State {
    jobs: Vec<Job>,
    next_seq: u64,
}

/// A resolve to start once the state lock is released.
struct ResolveWork {
    id: String,
    req: ResolveRequest,
    source: JobSource,
}

/// The download queue (see the module docs).
pub struct DownloadManager {
    cfg: ManagerConfig,
    resolver: Arc<dyn Resolver>,
    listener: Arc<dyn Listener>,
    agent: ureq::Agent,
    state: Mutex<State>,
    /// Serialises events (snapshots go out in the order they were taken) and throttles them.
    emit_gate: Mutex<Option<Instant>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn msg(text: impl Into<String>) -> NexusError {
    NexusError::Message(text.into())
}

fn no_job() -> NexusError {
    msg("Загрузка не найдена — возможно, её уже убрали из списка.")
}

fn path_key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// MO2's name for a new download in `dir`: `base`, else `1_base`, `2_base`… A name is free
/// when neither it nor its `.unfinished` file exists and no other job uses it.
pub fn choose_target(dir: &Path, base: &str, taken: &HashSet<String>) -> PathBuf {
    let free = |name: &str| {
        let p = dir.join(name);
        !p.exists() && !partial_of(&p).exists() && !taken.contains(&path_key(&p))
    };
    if free(base) {
        return dir.join(base);
    }
    let mut i = 1u32;
    loop {
        let name = format!("{i}_{base}");
        if free(&name) {
            return dir.join(name);
        }
        i += 1;
    }
}

impl DownloadManager {
    /// Loads `downloads.json` (queued and downloading jobs come back paused).
    pub fn new(
        cfg: ManagerConfig,
        resolver: Arc<dyn Resolver>,
        listener: Arc<dyn Listener>,
    ) -> Arc<DownloadManager> {
        let (jobs, next_seq) = load_jobs(&cfg.data_dir.join(JOBS_FILE), listener.as_ref());
        Arc::new(DownloadManager {
            agent: fetch::download_agent(&cfg.user_agent),
            cfg,
            resolver,
            listener,
            state: Mutex::new(State { jobs, next_seq }),
            emit_gate: Mutex::new(None),
        })
    }

    /// All jobs, oldest first.
    pub fn list(&self) -> Vec<DownloadJob> {
        lock(&self.state).jobs.iter().map(|j| j.view.clone()).collect()
    }

    /// Reads `installed` again from the `.meta` of `archive` (after an install from it) for
    /// the finished jobs of that archive, and announces the list when it changed.
    pub fn refresh_installed(&self, archive: &Path) {
        let installed = crate::meta::meta_installed(archive);
        let same = |p: &str| {
            let p = Path::new(p);
            p == archive
                || p.to_string_lossy().eq_ignore_ascii_case(&archive.to_string_lossy())
        };
        let mut st = lock(&self.state);
        let mut changed = false;
        for j in st.jobs.iter_mut().filter(|j| j.view.state == DownloadState::Done) {
            if j.view.path.as_deref().is_some_and(same) && j.view.installed != installed {
                j.view.installed = installed;
                changed = true;
            }
        }
        if changed {
            self.commit(st);
        }
    }

    /// One job.
    pub fn get(&self, id: &str) -> Option<DownloadJob> {
        lock(&self.state)
            .jobs
            .iter()
            .find(|j| j.view.id == id)
            .map(|j| j.view.clone())
    }

    /// Why a failed job failed, as the error itself (`None`: the job is not failed, or it
    /// failed before a restart and only its text is kept).
    pub fn error_kind(&self, id: &str) -> Option<NexusError> {
        lock(&self.state)
            .jobs
            .iter()
            .find(|j| j.view.id == id && j.view.state == DownloadState::Failed)
            .and_then(|j| j.error_kind.clone())
    }

    /// Nothing resolves or transfers (tests).
    pub fn is_idle(&self) -> bool {
        lock(&self.state)
            .jobs
            .iter()
            .all(|j| !j.resolving && !j.running)
    }

    /// Waits until [`DownloadManager::is_idle`] (tests).
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        while !self.is_idle() {
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    }

    // ---------------------------------------------------------------- events, persistence

    fn emit(&self, force: bool) {
        let mut last = lock(&self.emit_gate);
        if !force && last.is_some_and(|t| t.elapsed() < self.cfg.emit_interval) {
            return;
        }
        let snapshot = self.list();
        *last = Some(Instant::now());
        self.listener.jobs(&snapshot);
    }

    fn save(&self, st: &State) {
        let file = JobsFile {
            version: 1,
            jobs: st.jobs.iter().map(Job::record).collect(),
        };
        let path = self.cfg.data_dir.join(JOBS_FILE);
        let res = serde_json::to_vec_pretty(&file)
            .map_err(std::io::Error::other)
            .and_then(|json| crate::fsx::atomic_write(&path, &json));
        if let Err(e) = res {
            self.listener
                .log(&format!("nexus: cannot save {}: {e}", path.display()));
        }
    }

    /// Saves, then announces the list.
    fn commit(&self, st: MutexGuard<'_, State>) {
        self.save(&st);
        drop(st);
        self.emit(true);
    }

    /// Targets of the other jobs still downloading (queued, running, paused, failed): a
    /// finished archive is seen on disk instead, a canceled job has no file.
    fn taken_targets(st: &State, except: &str) -> HashSet<String> {
        st.jobs
            .iter()
            .filter(|j| {
                j.view.id != except
                    && !matches!(j.view.state, DownloadState::Canceled | DownloadState::Done)
            })
            .filter_map(|j| j.target.as_deref().map(path_key))
            .collect()
    }

    // ---------------------------------------------------------------- queue

    /// Marks a job as resolving; returns what the resolve thread needs (`None` when it is
    /// already resolving).
    fn begin_resolve(job: &mut Job) -> Option<ResolveWork> {
        if job.resolving {
            return None;
        }
        job.resolving = true;
        let now = crate::now_secs();
        Some(ResolveWork {
            id: job.view.id.clone(),
            req: ResolveRequest {
                mod_id: job.view.mod_id.unwrap_or(0),
                file_id: job.view.file_id.unwrap_or(0),
                nxm: job.nxm.clone().filter(|k| !k.expired(now)),
            },
            source: job.view.source,
        })
    }

    /// Picks queued, resolved jobs while fewer than `max_parallel` transfers run, chooses
    /// their target names and marks them running.
    fn plan_transfers(st: &mut State, max_parallel: usize) -> Vec<String> {
        let running = st.jobs.iter().filter(|j| j.running).count();
        let mut slots = max_parallel.saturating_sub(running);
        if slots == 0 {
            return Vec::new();
        }
        let mut order: Vec<usize> = (0..st.jobs.len())
            .filter(|&i| {
                let j = &st.jobs[i];
                j.view.state == DownloadState::Queued
                    && !j.running
                    && !j.resolving
                    && !j.urls.is_empty()
            })
            .collect();
        order.sort_by_key(|&i| st.jobs[i].seq);
        let mut starts = Vec::new();
        for i in order {
            if slots == 0 {
                break;
            }
            if st.jobs[i].target.is_none() {
                let base = st.jobs[i].base_name();
                if st.jobs[i].dir.join(&base).exists() {
                    // The same archive name is already downloaded: no `1_` copy.
                    st.jobs[i].fail(NexusError::AlreadyDownloaded(base));
                    continue;
                }
                let taken = Self::taken_targets(st, &st.jobs[i].view.id);
                let target = choose_target(&st.jobs[i].dir, &base, &taken);
                let job = &mut st.jobs[i];
                job.view.file_name = target
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(base);
                job.target = Some(target);
            }
            let job = &mut st.jobs[i];
            job.running = true;
            job.control.store(CONTROL_NONE, Ordering::SeqCst);
            job.view.error = None;
            job.set_state(DownloadState::Downloading);
            starts.push(job.view.id.clone());
            slots -= 1;
        }
        starts
    }

    /// Ends a change: starts what can start (still under the lock, so a job is never seen
    /// idle between two steps), saves, announces, then spawns the threads.
    fn run(self: &Arc<Self>, mut st: MutexGuard<'_, State>, resolve: Option<ResolveWork>) {
        let starts = Self::plan_transfers(&mut st, self.cfg.max_parallel);
        self.save(&st);
        drop(st);
        self.emit(true);
        if let Some(w) = resolve {
            self.spawn_resolve(w);
        }
        for id in starts {
            let me = self.clone();
            let thread_id = id.clone();
            let spawned = std::thread::Builder::new()
                .name("dxmod-nexus-download".into())
                .spawn(move || me.transfer(&thread_id));
            if spawned.is_err() {
                let mut st = lock(&self.state);
                if let Some(job) = st.jobs.iter_mut().find(|j| j.view.id == id) {
                    job.running = false;
                    job.fail(msg("Не удалось запустить поток загрузки."));
                }
                self.commit(st);
            }
        }
    }

    /// Index of a job of the same file in one of `states`.
    fn job_of(st: &State, mod_id: i64, file_id: i64, states: &[DownloadState]) -> Option<usize> {
        st.jobs
            .iter()
            .position(|j| j.is_file(mod_id, file_id) && states.contains(&j.view.state))
    }

    /// Reuses job `idx` for a new request of its file: takes a new nxm key, and a paused or
    /// failed job starts again (asking Nexus for new URLs when it got a key or has none).
    fn attach(
        self: &Arc<Self>,
        mut st: MutexGuard<'_, State>,
        idx: usize,
        nxm: Option<NxmKey>,
    ) -> DownloadJob {
        let job = &mut st.jobs[idx];
        let fresh_key = nxm.is_some();
        if fresh_key {
            job.nxm = nxm;
            job.view.source = JobSource::Nxm;
        }
        let mut work = None;
        if matches!(job.view.state, DownloadState::Paused | DownloadState::Failed) && !job.running {
            job.view.error = None;
            job.re_resolved = false;
            job.set_state(DownloadState::Queued);
            if fresh_key || job.urls.is_empty() {
                job.urls.clear();
                work = Self::begin_resolve(job);
            }
        }
        let view = job.view.clone();
        self.run(st, work);
        view
    }

    /// Adds a download (or reuses the job of the same file, see the module docs). A file that
    /// is already in the downloads folder is refused with [`NexusError::AlreadyDownloaded`].
    pub fn enqueue(self: &Arc<Self>, req: Enqueue) -> Result<DownloadJob> {
        use DownloadState as S;
        if req.mod_id <= 0 || req.file_id <= 0 {
            return Err(msg("Неверный номер мода или файла Nexus."));
        }
        // A job of this file that is queued or downloading: a double click, nothing new.
        {
            let st = lock(&self.state);
            if let Some(i) = Self::job_of(&st, req.mod_id, req.file_id, &[S::Queued, S::Downloading]) {
                return Ok(self.attach(st, i, req.nxm));
            }
        }
        // Already in the downloads folder (MO2's or DXMod's .meta names the file)? The folder
        // is read without holding the lock.
        if let Some(name) = crate::meta::find_download(&req.dir, req.mod_id, req.file_id) {
            return Err(NexusError::AlreadyDownloaded(name));
        }
        let mut st = lock(&self.state);
        if let Some(i) = Self::job_of(
            &st,
            req.mod_id,
            req.file_id,
            &[S::Queued, S::Downloading, S::Paused, S::Failed],
        ) {
            return Ok(self.attach(st, i, req.nxm));
        }
        // A finished job of this file whose archive is still there (even without a .meta).
        if let Some(name) = st
            .jobs
            .iter()
            .filter(|j| j.is_file(req.mod_id, req.file_id) && j.view.state == S::Done)
            .filter_map(|j| j.target.as_deref())
            .find(|t| t.is_file())
            .and_then(|t| t.file_name())
        {
            return Err(NexusError::AlreadyDownloaded(name.to_string_lossy().into_owned()));
        }
        let seq = st.next_seq;
        st.next_seq += 1;
        let id = format!("dl-{}-{seq}", crate::now_secs());
        let view = DownloadJob {
            id,
            file_name: String::new(),
            mod_name: None,
            mod_id: Some(req.mod_id),
            file_id: Some(req.file_id),
            version: None,
            size_bytes: None,
            done_bytes: 0,
            speed_bps: None,
            state: S::Queued,
            error: None,
            path: None,
            source: req.source,
            started_at: iso_now(),
            resumable: true,
            installed: false,
        };
        let mut job = Job {
            view: view.clone(),
            seq,
            meta: None,
            dir: req.dir,
            target: None,
            nxm: req.nxm,
            urls: Vec::new(),
            resolving: false,
            running: false,
            re_resolved: false,
            control: Arc::new(AtomicU8::new(CONTROL_NONE)),
            speed_mark: None,
            error_kind: None,
        };
        let work = Self::begin_resolve(&mut job);
        st.jobs.push(job);
        self.run(st, work);
        Ok(view)
    }

    /// The resolve thread of [`DownloadManager::begin_resolve`].
    fn spawn_resolve(self: &Arc<Self>, w: ResolveWork) {
        let me = self.clone();
        let id = w.id.clone();
        let spawned = std::thread::Builder::new()
            .name("dxmod-nexus-resolve".into())
            .spawn(move || {
                let res = match me.resolver.resolve(&w.req) {
                    // An nxm job without a usable key: Premium can still download, a free
                    // account needs a new link from the site.
                    Err(NexusError::PremiumOnly) if w.source == JobSource::Nxm => {
                        Err(NexusError::LinkExpired)
                    }
                    other => other,
                };
                me.resolved(&w.id, res);
            });
        if spawned.is_err() {
            let mut st = lock(&self.state);
            if let Some(job) = st.jobs.iter_mut().find(|j| j.view.id == id) {
                job.resolving = false;
                job.fail(msg("Не удалось запустить поток загрузки."));
            }
            self.commit(st);
        }
    }

    fn resolved(self: &Arc<Self>, id: &str, res: Result<Resolved>) {
        let mut st = lock(&self.state);
        let Some(job) = st.jobs.iter_mut().find(|j| j.view.id == id) else {
            return;
        };
        job.resolving = false;
        match res {
            Ok(r) => {
                let m = &r.meta;
                job.view.mod_name = Some(m.mod_name.clone()).filter(|s| !s.trim().is_empty());
                let version = if m.version.trim().is_empty() {
                    &m.mod_version
                } else {
                    &m.version
                };
                job.view.version = Some(version.trim().to_string()).filter(|s| !s.is_empty());
                if m.size_bytes.is_some_and(|s| s > 0) {
                    job.view.size_bytes = m.size_bytes;
                }
                job.meta = Some(r.meta);
                job.urls = r.urls;
                if job.target.is_none() {
                    job.view.file_name = job.base_name();
                    if job.view.state == DownloadState::Queued
                        && job.dir.join(&job.view.file_name).exists()
                    {
                        // The same archive name is already downloaded: say so now rather
                        // than when a transfer slot frees up.
                        let name = job.view.file_name.clone();
                        job.fail(NexusError::AlreadyDownloaded(name));
                    }
                }
                if job.view.state == DownloadState::Paused {
                    job.view.error = None;
                }
            }
            Err(e) => {
                self.listener.log(&format!(
                    "nexus: mod {} file {} not resolved: {e}",
                    job.view.mod_id.unwrap_or(0),
                    job.view.file_id.unwrap_or(0)
                ));
                match job.view.state {
                    DownloadState::Queued => job.fail(e),
                    DownloadState::Paused => job.view.error = Some(e.to_string()),
                    _ => {}
                }
            }
        }
        self.run(st, None);
    }

    fn on_progress(&self, id: &str, p: Progress) {
        {
            let mut st = lock(&self.state);
            let Some(job) = st.jobs.iter_mut().find(|j| j.view.id == id) else {
                return;
            };
            job.view.done_bytes = p.done;
            if p.total.is_some() {
                job.view.size_bytes = p.total;
            }
            job.view.resumable = p.resumable;
            let now = Instant::now();
            match job.speed_mark {
                Some((t, bytes)) if now.duration_since(t) >= Duration::from_millis(500) => {
                    let secs = now.duration_since(t).as_secs_f64();
                    let inst = p.done.saturating_sub(bytes) as f64 / secs;
                    job.view.speed_bps = Some(match job.view.speed_bps {
                        Some(prev) => prev * 0.4 + inst * 0.6,
                        None => inst,
                    });
                    job.speed_mark = Some((now, p.done));
                }
                Some(_) => {}
                None => job.speed_mark = Some((now, p.done)),
            }
        }
        self.emit(false);
    }

    /// One transfer thread: tries the download URLs in order (the next one only after a
    /// network or HTTP failure), then records how it ended.
    fn transfer(self: Arc<Self>, id: &str) {
        let Some((urls, partial, control)) = ({
            let st = lock(&self.state);
            st.jobs.iter().find(|j| j.view.id == id).and_then(|j| {
                Some((j.urls.clone(), j.partial()?, j.control.clone()))
            })
        }) else {
            return;
        };
        if let Some(dir) = partial.parent()
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            self.after_transfer(
                id,
                &partial,
                FetchEnd::Failed(msg(format!(
                    "Не удалось создать папку загрузок {}: {e}",
                    dir.display()
                ))),
            );
            return;
        }
        let mut end = FetchEnd::Failed(msg("Nexus Mods не дал адреса для скачивания."));
        for url in &urls {
            end = fetch::fetch(&self.agent, url, &partial, &control, &mut |p| {
                self.on_progress(id, p)
            });
            // Only a network or HTTP failure may go better on another server; a disk error
            // (disk full, access denied) fails the job at once.
            let try_next = matches!(&end, FetchEnd::Failed(e) if e.next_server_may_help())
                && Control::read(&control) == Control::None;
            if !try_next {
                break;
            }
        }
        self.after_transfer(id, &partial, end);
    }

    fn after_transfer(self: &Arc<Self>, id: &str, partial: &Path, end: FetchEnd) {
        let mut st = lock(&self.state);
        let Some(idx) = st.jobs.iter().position(|j| j.view.id == id) else {
            // Removed while it ran.
            let _ = crate::fsx::remove_if_exists(partial);
            drop(st);
            self.emit(true);
            return;
        };
        let mut work = None;
        let mut changed_files = false;
        let ctl = Control::read(&st.jobs[idx].control);
        {
            let job = &mut st.jobs[idx];
            job.running = false;
            job.view.speed_bps = None;
            job.speed_mark = None;
        }
        match (end, ctl) {
            (_, Control::Remove) => {
                let _ = crate::fsx::remove_if_exists(partial);
                st.jobs.remove(idx);
            }
            (_, Control::Cancel) => {
                let _ = crate::fsx::remove_if_exists(partial);
                let job = &mut st.jobs[idx];
                job.view.done_bytes = 0;
                job.set_state(DownloadState::Canceled);
            }
            (FetchEnd::Complete { total }, _) => {
                changed_files = self.finish(&mut st, idx, partial, total);
            }
            (_, Control::Pause) => {
                let job = &mut st.jobs[idx];
                job.view.done_bytes = crate::fsx::file_len(partial);
                job.set_state(DownloadState::Paused);
            }
            (FetchEnd::Stopped(_), Control::None) => {
                // Resumed while it was stopping: start again.
                st.jobs[idx].set_state(DownloadState::Queued);
            }
            (FetchEnd::Refused(code), _) => {
                let job = &mut st.jobs[idx];
                job.view.done_bytes = crate::fsx::file_len(partial);
                if !job.re_resolved {
                    job.re_resolved = true;
                    job.urls.clear();
                    job.set_state(DownloadState::Queued);
                    work = Self::begin_resolve(job);
                } else {
                    let expired = job.view.source == JobSource::Nxm
                        && job
                            .nxm
                            .as_ref()
                            .is_none_or(|k| k.expired(crate::now_secs()));
                    if expired {
                        job.fail(NexusError::LinkExpired);
                    } else {
                        job.fail(msg(format!(
                            "Сервер загрузки Nexus отказал (код {code}). Нажмите «Повторить» \
                             чуть позже или скачайте файл на сайте ещё раз."
                        )));
                    }
                }
            }
            (FetchEnd::Failed(e), _) => {
                let job = &mut st.jobs[idx];
                job.view.done_bytes = crate::fsx::file_len(partial);
                job.fail(e);
            }
        }
        if let Some(job) = st.jobs.get(idx).filter(|j| j.view.id == id) {
            job.control.store(CONTROL_NONE, Ordering::SeqCst);
        }
        self.run(st, work);
        if changed_files {
            self.listener.downloads_changed();
        }
    }

    /// Checks the size, renames `<target>.unfinished` to the target and writes the `.meta`.
    /// Returns whether a file appeared in the downloads folder.
    fn finish(&self, st: &mut State, idx: usize, partial: &Path, total: u64) -> bool {
        // 0 is no exact size: Nexus lists some tiny files as 0 bytes, and older saved queues
        // may still carry that 0.
        let expected = st.jobs[idx].meta.as_ref().and_then(|m| m.size_bytes).filter(|&e| e > 0);
        if expected.is_some_and(|e| e != total) || total == 0 {
            let _ = crate::fsx::remove_if_exists(partial);
            let job = &mut st.jobs[idx];
            job.view.done_bytes = 0;
            job.fail(msg(match expected {
                Some(e) if e != total => format!(
                    "Скачанный файл повреждён: {total} байт вместо {e}. Нажмите «Повторить»."
                ),
                _ => "Сервер загрузки прислал пустой файл. Нажмите «Повторить».".into(),
            }));
            return false;
        }
        let id = st.jobs[idx].view.id.clone();
        let mut target = st.jobs[idx].target.clone().unwrap_or_else(|| partial.with_extension(""));
        if target.exists() {
            // Another program created a file of that name meanwhile: next free MO2 name.
            let taken = Self::taken_targets(st, &id);
            let base = st.jobs[idx].base_name();
            target = choose_target(&st.jobs[idx].dir, &base, &taken);
        }
        let job = &mut st.jobs[idx];
        if let Err(e) = std::fs::rename(partial, &target) {
            job.fail(msg(format!(
                "Файл скачан, но его не удалось переименовать в {}: {e}",
                target.display()
            )));
            return false;
        }
        job.view.file_name = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        job.view.path = Some(target.display().to_string());
        // A new .meta says installed=false.
        job.view.installed = false;
        job.view.done_bytes = total;
        job.view.size_bytes = Some(total);
        job.view.error = None;
        if let Some(meta) = &job.meta
            && let Err(e) = crate::meta::write_meta(&target, meta, &job.urls)
        {
            job.view.error = Some(format!(
                "Файл скачан, но описание {}.meta для MO2 не записано: {e}",
                job.view.file_name
            ));
        }
        job.target = Some(target);
        job.set_state(DownloadState::Done);
        true
    }

    // ---------------------------------------------------------------- controls

    fn with_job<R>(
        &self,
        id: &str,
        f: impl FnOnce(&mut Job) -> Result<R>,
    ) -> Result<(R, MutexGuard<'_, State>)> {
        let mut st = lock(&self.state);
        let job = st
            .jobs
            .iter_mut()
            .find(|j| j.view.id == id)
            .ok_or_else(no_job)?;
        let r = f(job)?;
        Ok((r, st))
    }

    /// Pauses a queued or running download (the partial file is kept).
    pub fn pause(self: &Arc<Self>, id: &str) -> Result<()> {
        let ((), st) = self.with_job(id, |job| match job.view.state {
            DownloadState::Downloading | DownloadState::Queued => {
                if job.running {
                    job.control.store(Control::Pause.code(), Ordering::SeqCst);
                }
                job.set_state(DownloadState::Paused);
                Ok(())
            }
            DownloadState::Paused => Ok(()),
            _ => Err(msg("Эту загрузку нельзя приостановить: она уже не идёт.")),
        })?;
        self.run(st, None);
        Ok(())
    }

    /// Continues a paused download (or retries a failed one). Without download URLs (after a
    /// restart) Nexus is asked again first.
    pub fn resume(self: &Arc<Self>, id: &str) -> Result<()> {
        let (work, st) = self.with_job(id, |job| match job.view.state {
            DownloadState::Paused | DownloadState::Failed => {
                job.view.error = None;
                job.re_resolved = false;
                if job.running {
                    // Still stopping: cancel the pause.
                    job.control.store(CONTROL_NONE, Ordering::SeqCst);
                    job.set_state(DownloadState::Downloading);
                    return Ok(None);
                }
                job.set_state(DownloadState::Queued);
                Ok(if job.urls.is_empty() {
                    Self::begin_resolve(job)
                } else {
                    None
                })
            }
            DownloadState::Queued | DownloadState::Downloading => Ok(None),
            _ => Err(msg("Эту загрузку нельзя продолжить. Нажмите «Повторить».")),
        })?;
        self.run(st, work);
        Ok(())
    }

    /// Stops a download and deletes its partial file.
    pub fn cancel(self: &Arc<Self>, id: &str) -> Result<()> {
        let ((), st) = self.with_job(id, |job| match job.view.state {
            DownloadState::Done => Err(msg(
                "Загрузка уже завершена. Чтобы удалить файл, уберите её из списка.",
            )),
            DownloadState::Canceled => Ok(()),
            _ => {
                if job.running {
                    job.control.store(Control::Cancel.code(), Ordering::SeqCst);
                } else if let Some(p) = job.partial() {
                    crate::fsx::remove_if_exists(&p)
                        .map_err(|e| msg(format!("Не удалось удалить {}: {e}", p.display())))?;
                }
                job.view.done_bytes = 0;
                job.view.error = None;
                job.set_state(DownloadState::Canceled);
                Ok(())
            }
        })?;
        self.run(st, None);
        Ok(())
    }

    /// Starts a failed or canceled download again (a failed one continues its partial file).
    pub fn retry(self: &Arc<Self>, id: &str) -> Result<()> {
        let (work, st) = self.with_job(id, |job| match job.view.state {
            DownloadState::Failed | DownloadState::Canceled | DownloadState::Paused => {
                if job.running {
                    return Err(msg("Загрузка ещё останавливается. Повторите через секунду."));
                }
                job.view.error = None;
                job.re_resolved = false;
                job.set_state(DownloadState::Queued);
                Ok(if job.urls.is_empty() {
                    Self::begin_resolve(job)
                } else {
                    None
                })
            }
            DownloadState::Queued | DownloadState::Downloading => Ok(None),
            DownloadState::Done => Err(msg("Загрузка уже завершена.")),
        })?;
        self.run(st, work);
        Ok(())
    }

    /// Forgets a job. Its partial file is deleted; a finished archive and its `.meta` only
    /// with `delete_file`.
    pub fn remove(self: &Arc<Self>, id: &str, delete_file: bool) -> Result<()> {
        let mut st = lock(&self.state);
        let idx = st
            .jobs
            .iter()
            .position(|j| j.view.id == id)
            .ok_or_else(no_job)?;
        let job = &st.jobs[idx];
        let mut changed_files = false;
        if job.running {
            // The transfer thread deletes the partial file when it stops.
            job.control.store(Control::Remove.code(), Ordering::SeqCst);
        } else if job.view.state == DownloadState::Done {
            if delete_file && let Some(t) = &job.target {
                crate::fsx::remove_if_exists(t)
                    .map_err(|e| msg(format!("Не удалось удалить {}: {e}", t.display())))?;
                let _ = crate::fsx::remove_if_exists(&crate::meta::meta_path(t));
                changed_files = true;
            }
        } else if let Some(p) = job.partial() {
            crate::fsx::remove_if_exists(&p)
                .map_err(|e| msg(format!("Не удалось удалить {}: {e}", p.display())))?;
        }
        st.jobs.remove(idx);
        self.run(st, None);
        if changed_files {
            self.listener.downloads_changed();
        }
        Ok(())
    }
}

fn load_jobs(path: &Path, listener: &dyn Listener) -> (Vec<Job>, u64) {
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Vec::new(), 1),
        Err(e) => {
            listener.log(&format!("nexus: cannot read {}: {e}", path.display()));
            return (Vec::new(), 1);
        }
    };
    let file: JobsFile = match serde_json::from_slice(&data) {
        Ok(f) => f,
        Err(e) => {
            listener.log(&format!(
                "nexus: {} is damaged ({e}); the download list starts empty",
                path.display()
            ));
            let _ = std::fs::rename(path, path.with_extension("json.bad"));
            return (Vec::new(), 1);
        }
    };
    let mut next_seq = 1;
    let jobs = file
        .jobs
        .into_iter()
        .map(|r| {
            next_seq = next_seq.max(r.seq + 1);
            let mut view = r.job;
            view.speed_bps = None;
            if matches!(view.state, DownloadState::Queued | DownloadState::Downloading) {
                view.state = DownloadState::Paused;
            }
            view.installed = view.state == DownloadState::Done
                && view
                    .path
                    .as_deref()
                    .is_some_and(|p| crate::meta::meta_installed(Path::new(p)));
            if view.state != DownloadState::Done {
                view.path = None;
                view.done_bytes = r
                    .target
                    .as_deref()
                    .map(|t| crate::fsx::file_len(&partial_of(t)))
                    .unwrap_or(0);
            }
            Job {
                view,
                seq: r.seq,
                meta: r.meta,
                dir: r.dir,
                target: r.target,
                nxm: None,
                urls: Vec::new(),
                resolving: false,
                running: false,
                re_resolved: false,
                control: Arc::new(AtomicU8::new(CONTROL_NONE)),
                speed_mark: None,
                error_kind: None,
            }
        })
        .collect();
    (jobs, next_seq)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mo2_prefix_name_rule() {
        let dir = std::env::temp_dir().join(format!("dxmod-nexus-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let none = HashSet::new();
        assert_eq!(choose_target(&dir, "a.7z", &none), dir.join("a.7z"));
        std::fs::write(dir.join("a.7z"), b"x").unwrap();
        assert_eq!(choose_target(&dir, "a.7z", &none), dir.join("1_a.7z"));
        std::fs::write(dir.join("1_a.7z.unfinished"), b"x").unwrap();
        assert_eq!(choose_target(&dir, "a.7z", &none), dir.join("2_a.7z"));
        let taken: HashSet<String> = [path_key(&dir.join("2_A.7z"))].into();
        assert_eq!(choose_target(&dir, "a.7z", &taken), dir.join("3_a.7z"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
