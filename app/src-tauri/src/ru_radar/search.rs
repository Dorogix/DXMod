//! «Русификатор-радар», stage B: Russian translations of the radar's rows on Nexus Mods, on a
//! click (`findTranslations`), through `doryx_nexus::translations` (API v2 only). Nothing is
//! downloaded or installed, nothing is written to the build and there is no timeline event.
//!
//! - **What is searched:** rows of the current report with a Nexus id (`nexus`, not `ownPatch`),
//!   deduplicated by id; a game not in Russian or no report yet is refused with the radar's own
//!   notice; without a stored Nexus key no request leaves («Подключите аккаунт Nexus…»).
//! - **Background task** «ru-search» (`tasks`): progress «Проверено N из M», a done notice
//!   «Переводы найдены: N модов», partial or failed; `report.search` carries the run's status,
//!   `ru-radar` events at most twice a second plus one at the end. One run at a time.
//! - **Budget:** [`RUN_REQUESTS`](doryx_nexus::translations::RUN_REQUESTS) API v2 requests per
//!   run; the client's rate limits, a 429 and its pause stop a run too («Проверено N из M —
//!   нажмите ещё раз, чтобы продолжить» / «Nexus: лимит запросов — продолжите позже»).
//!   `stopTranslationSearch` sets a flag; what was found stays cached.
//! - **Cache** `<dxmod-data>\nexus\ru-search.json` (schema [`CACHE_VERSION`]): per original Nexus
//!   id the raw result (`ModSearch`: the original's page, the candidates without `installedAs` /
//!   `enabled` / `versionMatch`) and its time; fresh for 7 days (`refresh` ignores it); `error`
//!   results stay in memory for the session only; written atomically.
//! - **Merge into every report** ([`merge_rows`]): a row's `search` comes from the cache by its
//!   Nexus id, so results survive rescans and restarts; `installedAs` / `enabled` come from the
//!   current profile (a Skyrim SE mod whose Nexus page, [`crate::nexus::installed_page_id`], is
//!   the candidate's id),
//!   `versionMatch` from the row's installed version, the order from both.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use doryx_insight::ru_radar::{
    RuCandidate, RuCandidateFile, RuConfidence, RuFileCategory, RuOriginalPage, RuRadarReport,
    RuSearchResult, RuSearchState, RuSearchStatus, RuVersionMatch,
};
use doryx_nexus::translations::{
    self as tr, Candidate, CandidateFile, Confidence, FileCategory, ModSearch, SearchEvent,
    SearchMod, SearchState, Stop, VersionMatch,
};
use serde::{Deserialize, Serialize};

use crate::api::TaskOutcome;
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};

/// The search's task id.
pub const TASK_SEARCH: &str = "ru-search";
/// Cache file inside `<dxmod-data>\nexus`.
pub const CACHE_FILE: &str = "ru-search.json";
/// Schema of the cache file (another version is ignored).
pub const CACHE_VERSION: u32 = 1;
/// A cached result is fresh this long.
pub const TTL_SECS: i64 = 7 * 24 * 3600;
/// Older entries are dropped when the cache is written.
const KEEP_SECS: i64 = 60 * 24 * 3600;
/// Progress events at most this often.
const EMIT_EVERY: Duration = Duration::from_millis(500);

/// No key stored.
pub const NO_KEY: &str = "Подключите аккаунт Nexus в настройках — без него поиск недоступен";
/// A run is already going.
pub const RUNNING: &str = "Поиск уже идёт";
/// A 429 or low rate limits stopped the run.
pub const RATE: &str = "Nexus: лимит запросов — продолжите позже";
/// Nothing of the asked rows has a Nexus page.
pub const NOTHING: &str = "У выбранных модов нет страницы на Nexus — искать нечего";

/// `«Проверено N из M — нажмите ещё раз, чтобы продолжить»`.
pub fn partial_notice(done: u32, total: u32) -> String {
    format!("Проверено {done} из {total} — нажмите ещё раз, чтобы продолжить")
}

// ------------------------------------------------------------------------------ cache

/// One cached original.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheEntry {
    /// Unix seconds of the Nexus answer.
    pub checked_secs: i64,
    pub result: ModSearch,
}

/// `<dxmod-data>\nexus\ru-search.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchCache {
    pub version: u32,
    pub mods: BTreeMap<i64, CacheEntry>,
}

impl Default for SearchCache {
    fn default() -> SearchCache {
        SearchCache {
            version: CACHE_VERSION,
            mods: BTreeMap::new(),
        }
    }
}

impl SearchCache {
    /// The cache of a file (empty when missing, unreadable or of another schema).
    pub fn load(path: &Path) -> SearchCache {
        std::fs::read(path)
            .ok()
            .and_then(|d| serde_json::from_slice::<SearchCache>(&d).ok())
            .filter(|c| c.version == CACHE_VERSION)
            .unwrap_or_default()
    }

    /// Writes the cache atomically (entries older than two months dropped).
    pub fn save(&mut self, path: &Path, now: i64) -> std::io::Result<()> {
        self.mods.retain(|_, e| now - e.checked_secs < KEEP_SECS);
        let data = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        doryx_nexus::fsx::atomic_write(path, &data)
    }

    /// A result younger than [`TTL_SECS`].
    pub fn fresh(&self, id: i64, now: i64) -> Option<&ModSearch> {
        self.mods
            .get(&id)
            .filter(|e| now - e.checked_secs < TTL_SECS && e.checked_secs <= now + 60)
            .map(|e| &e.result)
    }

    /// The last result, fresh or not.
    pub fn last(&self, id: i64) -> Option<&ModSearch> {
        self.mods.get(&id).map(|e| &e.result)
    }

    /// Keeps a result (`error` ones are never kept).
    pub fn put(&mut self, id: i64, result: ModSearch, now: i64) {
        if result.state != SearchState::Error {
            self.mods.insert(
                id,
                CacheEntry {
                    checked_secs: now,
                    result,
                },
            );
        }
    }
}

// ------------------------------------------------------------------------------ merge

/// Installed Skyrim SE mods of the profile by Nexus page ([`crate::nexus::installed_page_id`]):
/// (folder, enabled).
pub type Installed = HashMap<i64, Vec<(String, bool)>>;

fn state_of(s: SearchState) -> RuSearchState {
    match s {
        SearchState::Found => RuSearchState::Found,
        SearchState::Maybe => RuSearchState::Maybe,
        SearchState::None => RuSearchState::None,
        SearchState::NotOriginal => RuSearchState::NotOriginal,
        SearchState::Error => RuSearchState::Error,
    }
}

fn category_of(c: FileCategory) -> RuFileCategory {
    match c {
        FileCategory::Main => RuFileCategory::Main,
        FileCategory::Update => RuFileCategory::Update,
        FileCategory::Optional => RuFileCategory::Optional,
        FileCategory::Old => RuFileCategory::Old,
        FileCategory::Misc => RuFileCategory::Misc,
        FileCategory::Archived => RuFileCategory::Archived,
    }
}

fn match_of(m: VersionMatch) -> RuVersionMatch {
    match m {
        VersionMatch::Same => RuVersionMatch::Same,
        VersionMatch::Older => RuVersionMatch::Older,
        VersionMatch::Newer => RuVersionMatch::Newer,
        VersionMatch::Unknown => RuVersionMatch::Unknown,
    }
}

fn file_of(f: &CandidateFile) -> RuCandidateFile {
    RuCandidateFile {
        file_id: f.file_id,
        name: f.name.clone(),
        version: f.version.clone(),
        category: category_of(f.category),
        uploaded_at: f.uploaded_at.clone(),
        size_bytes: f.size_bytes,
        description: f.description.clone(),
    }
}

fn candidate_of(
    c: &Candidate,
    installed_version: Option<&str>,
    installed: &Installed,
) -> RuCandidate {
    let inst = installed
        .get(&c.nexus_mod_id)
        .and_then(|v| v.iter().find(|(_, on)| *on).or_else(|| v.first()));
    RuCandidate {
        nexus_mod_id: c.nexus_mod_id,
        title: c.title.clone(),
        author: c.author.clone(),
        version: c.version.clone(),
        updated_at: c.updated_at.clone(),
        adult: c.adult,
        url: c.url.clone(),
        confidence: match c.confidence {
            Confidence::Translation => RuConfidence::Translation,
            Confidence::Maybe => RuConfidence::Maybe,
        },
        why: c.why.clone(),
        requires_original: c.requires_original,
        for_version: c.for_version.clone(),
        version_match: match_of(tr::version_match(
            c.for_version.as_deref(),
            installed_version,
        )),
        installed_as: inst.map(|(n, _)| n.clone()),
        enabled: inst.is_some_and(|(_, on)| *on),
        files: c.files.as_ref().map(|f| f.iter().map(file_of).collect()),
        downloads: c.downloads,
    }
}

/// A cached result as the contract shows it on a row: `installedAs` / `enabled` from the
/// profile, `versionMatch` from the installed version, candidates in the contract's order.
pub fn contract_result(
    r: &ModSearch,
    installed_version: Option<&str>,
    installed: &Installed,
) -> RuSearchResult {
    let mut candidates: Vec<RuCandidate> = r
        .candidates
        .iter()
        .map(|c| candidate_of(c, installed_version, installed))
        .collect();
    let key = |c: &RuCandidate| tr::OrderKey {
        translation: c.confidence == RuConfidence::Translation,
        installed: c.installed_as.is_some(),
        same_version: c.version_match == RuVersionMatch::Same,
        updated_secs: c
            .updated_at
            .as_deref()
            .and_then(doryx_nexus::text::parse_iso),
        downloads: c.downloads,
    };
    candidates.sort_by(|a, b| tr::order(&key(a), &key(b)));
    RuSearchResult {
        state: state_of(r.state),
        checked_at: r.checked_at.clone(),
        original: r.original.as_ref().map(|o| RuOriginalPage {
            title: o.title.clone(),
            version: o.version.clone(),
            adult: o.adult,
        }),
        candidates,
        note: r.note.clone(),
    }
}

/// Fills every row's `search` from `lookup` (by the row's Nexus id).
pub fn merge_rows(
    report: &mut RuRadarReport,
    lookup: &dyn Fn(i64) -> Option<ModSearch>,
    installed: &Installed,
) {
    for row in &mut report.mods {
        row.search = row.nexus.as_ref().filter(|_| !row.own_patch).and_then(|n| {
            lookup(n.mod_id).map(|r| contract_result(&r, n.version.as_deref(), installed))
        });
    }
}

// ------------------------------------------------------------------------------ runtime

/// State of the search in the core.
#[derive(Default)]
pub(crate) struct SearchRuntime {
    st: Mutex<SearchSt>,
    /// «Остановить».
    stop: AtomicBool,
    /// Requests per run (0: the default; tests lower it).
    budget: AtomicU32,
}

#[derive(Default)]
struct SearchSt {
    running: bool,
    /// The running or last run of this session.
    status: Option<RuSearchStatus>,
    /// Loaded on first use.
    cache: Option<SearchCache>,
    /// `error` results of this session.
    errors: HashMap<i64, ModSearch>,
    last_emit: Option<Instant>,
}

/// One row to search: its Nexus id and its folder.
#[derive(Debug, Clone)]
struct Target {
    nexus_id: i64,
    folder: String,
    /// meta.ini `gameName` when it is not Skyrim SE: never asked, a plain note.
    other_game: Option<String>,
}

/// The note of a row whose meta.ini names another game.
pub fn other_game_note(game: &str) -> String {
    format!("В meta.ini мод другой игры (gameName={game}) — на Nexus Skyrim SE его не ищу")
}

/// A cached result after a later check of this session failed: the old result, and why the
/// new one is missing.
fn with_failure(cached: &ModSearch, error: &ModSearch) -> ModSearch {
    let why = error.note.clone().unwrap_or_default();
    let fail = format!("Последняя проверка не удалась: {why}");
    let mut r = cached.clone();
    r.note = Some(match &cached.note {
        Some(old) => format!("{fail}. {old}"),
        None => fail,
    });
    r
}

impl Core {
    fn ru_search_file(&self) -> PathBuf {
        self.nexus_dir().join(CACHE_FILE)
    }

    /// The loaded cache of the state (loads it once).
    fn ru_search_cache<'a>(&self, st: &'a mut SearchSt) -> &'a mut SearchCache {
        st.cache
            .get_or_insert_with(|| SearchCache::load(&self.ru_search_file()))
    }

    /// Installed Skyrim SE mods of the active profile by their Nexus page
    /// ([`crate::nexus::installed_page_id`]).
    fn ru_installed(&self) -> Installed {
        self.with_session(|s| {
            let mut out: Installed = HashMap::new();
            for m in &s.profile.mods {
                if let Some(id) = crate::nexus::installed_page_id(m) {
                    out.entry(id).or_default().push((m.name.clone(), m.enabled));
                }
            }
            Ok(out)
        })
        .unwrap_or_default()
    }

    /// Fills stage B into a report: rows' `search`, `search`, `nexusConnected`. Takes the
    /// session: never call it while holding the radar's state lock.
    pub(crate) fn ru_merge(&self, r: &mut RuRadarReport) {
        r.nexus_connected = self.nexus_key_stored();
        let installed = self.ru_installed();
        let (status, found): (Option<RuSearchStatus>, HashMap<i64, ModSearch>) = {
            let mut st = lock(&self.ru_radar.search.st);
            self.ru_search_cache(&mut st);
            let st = &*st;
            let mut found: HashMap<i64, ModSearch> = HashMap::new();
            for id in r
                .mods
                .iter()
                .filter_map(|m| m.nexus.as_ref().map(|n| n.mod_id))
            {
                let cached = st.cache.as_ref().and_then(|c| c.last(id));
                let shown = match (cached, st.errors.get(&id)) {
                    (Some(c), Some(e)) => Some(with_failure(c, e)),
                    (Some(c), None) => Some(c.clone()),
                    (None, e) => e.cloned(),
                };
                if let Some(x) = shown {
                    found.insert(id, x);
                }
            }
            (st.status.clone(), found)
        };
        r.search = status;
        merge_rows(r, &|id| found.get(&id).cloned(), &installed);
        // Stage C: the translations DXMod installed.
        self.ru_fill_translations(r);
    }

    /// Sends the current report (merged) as a `ru-radar` event.
    fn ru_search_emit(&self, force: bool) {
        {
            let mut st = lock(&self.ru_radar.search.st);
            if !force && st.last_emit.is_some_and(|t| t.elapsed() < EMIT_EVERY) {
                return;
            }
            st.last_emit = Some(Instant::now());
        }
        if let Ok(r) = self.ru_current() {
            self.events.emit(
                super::EV_RU_RADAR,
                serde_json::to_value(&r).unwrap_or_default(),
            );
        }
    }

    fn ru_search_status(&self, f: impl FnOnce(&mut RuSearchStatus)) {
        let mut st = lock(&self.ru_radar.search.st);
        let s = st.status.get_or_insert_with(RuSearchStatus::default);
        f(s);
    }

    /// `findTranslations`: starts the background search of these rows (or joins the running
    /// one), returns the report at once.
    pub fn find_translations(
        self: &Arc<Self>,
        mod_ids: &[u32],
        refresh: bool,
    ) -> AppResult<RuRadarReport> {
        self.wait_ready();
        let report = self.ru_current()?;
        if report.language != "RUSSIAN" || report.scanned_at.is_none() {
            let why = report.notice.clone().unwrap_or_else(|| {
                "Радар ещё не проверил сборку — дождитесь конца проверки.".into()
            });
            return Err(AppError::new(why));
        }
        if lock(&self.ru_radar.search.st).running {
            let mut r = report;
            if let Some(s) = r.search.as_mut() {
                s.notice = Some(RUNNING.into());
            }
            return Ok(r);
        }
        let wanted: HashSet<u32> = mod_ids.iter().copied().collect();
        // meta.ini game names by folder (a mod of another game is never asked).
        let games: HashMap<String, String> = self
            .with_session(|s| {
                Ok(s.profile
                    .mods
                    .iter()
                    .filter_map(|m| {
                        let g = m.meta.as_ref()?.game_name.clone()?;
                        (!crate::nexus::is_skyrim_se(Some(&g)))
                            .then(|| (m.name.clone(), g.trim().to_string()))
                    })
                    .collect())
            })
            .unwrap_or_default();
        let mut seen: HashSet<i64> = HashSet::new();
        let targets: Vec<Target> = report
            .mods
            .iter()
            .filter(|m| wanted.contains(&m.mod_id) && !m.own_patch)
            .filter_map(|m| {
                m.nexus.as_ref().map(|n| Target {
                    nexus_id: n.mod_id,
                    folder: m.name.clone(),
                    other_game: games.get(&m.name).cloned(),
                })
            })
            .filter(|t| t.nexus_id > 0 && seen.insert(t.nexus_id))
            .collect();
        let total = targets.len() as u32;
        let idle = |notice: &str| RuSearchStatus {
            running: false,
            done: 0,
            total,
            requests: 0,
            notice: Some(notice.to_string()),
        };
        if !self.nexus_key_stored() {
            lock(&self.ru_radar.search.st).status = Some(idle(NO_KEY));
            let r = self.ru_current()?;
            self.ru_search_emit(true);
            return Ok(r);
        }
        if targets.is_empty() {
            lock(&self.ru_radar.search.st).status = Some(idle(NOTHING));
            let r = self.ru_current()?;
            self.ru_search_emit(true);
            return Ok(r);
        }
        {
            let mut st = lock(&self.ru_radar.search.st);
            if st.running {
                drop(st);
                let mut r = self.ru_current()?;
                if let Some(s) = r.search.as_mut() {
                    s.notice = Some(RUNNING.into());
                }
                return Ok(r);
            }
            st.running = true;
            st.status = Some(RuSearchStatus {
                running: true,
                done: 0,
                total,
                requests: 0,
                notice: None,
            });
            st.last_emit = None;
        }
        self.ru_radar.search.stop.store(false, Ordering::SeqCst);
        let core = self.clone();
        let spawned = std::thread::Builder::new()
            .name("dxmod-ru-search".into())
            .spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    core.ru_search_run(targets, refresh)
                }));
                if r.is_err() {
                    core.log("ru-search: the search panicked");
                    let mut st = lock(&core.ru_radar.search.st);
                    st.running = false;
                    if let Some(s) = st.status.as_mut() {
                        s.running = false;
                        s.notice = Some("Поиск прерван из-за ошибки DXMod".into());
                    }
                }
            });
        if spawned.is_err() {
            let mut st = lock(&self.ru_radar.search.st);
            st.running = false;
            st.status = Some(idle("Не удалось запустить поиск"));
            return Err(AppError::new("Не удалось запустить поиск переводов."));
        }
        self.ru_current()
    }

    /// `stopTranslationSearch`: the running search stops before its next request.
    pub fn stop_translation_search(&self) -> AppResult<()> {
        if lock(&self.ru_radar.search.st).running {
            self.ru_radar.search.stop.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    /// The run itself (on its own thread).
    fn ru_search_run(&self, targets: Vec<Target>, refresh: bool) {
        let rt = &self.ru_radar.search;
        let total = targets.len() as u32;
        let task = self.events.task_with_outcome(
            TASK_SEARCH,
            "Поиск переводов на Nexus",
            TaskOutcome::Failed,
        );
        let now = doryx_nexus::now_secs();
        // Rows of another game: a plain note, no request.
        let (other, targets): (Vec<Target>, Vec<Target>) =
            targets.into_iter().partition(|t| t.other_game.is_some());
        {
            let mut st = lock(&rt.st);
            for t in &other {
                let note = other_game_note(t.other_game.as_deref().unwrap_or_default());
                st.errors.insert(t.nexus_id, ModSearch::error(note));
            }
        }
        let (cached, pending): (Vec<Target>, Vec<Target>) = {
            let mut st = lock(&rt.st);
            let cache = self.ru_search_cache(&mut st);
            targets
                .into_iter()
                .partition(|t| !refresh && cache.fresh(t.nexus_id, now).is_some())
        };
        let mut done = (cached.len() + other.len()) as u32;
        self.ru_search_status(|s| s.done = done);
        let progress = |done: u32| {
            task.progress(
                Some(if total == 0 {
                    1.0
                } else {
                    f64::from(done) / f64::from(total)
                }),
                Some(format!("Проверено {done} из {total}")),
            );
        };
        progress(done);
        self.ru_search_emit(true);
        let budget = match rt.budget.load(Ordering::SeqCst) {
            0 => tr::RUN_REQUESTS,
            n => n,
        };
        let mut requests = 0u32;
        let end: Result<tr::RunEnd, AppError> = if pending.is_empty() {
            Ok(tr::RunEnd {
                requests: 0,
                done: 0,
                stopped: None,
            })
        } else {
            match self.nexus_client_raw() {
                Ok(client) => {
                    let mods: Vec<SearchMod> = pending
                        .iter()
                        .map(|t| SearchMod {
                            nexus_id: t.nexus_id,
                            folders: vec![t.folder.clone()],
                        })
                        .collect();
                    let file = self.ru_search_file();
                    let end = tr::run(client.as_ref(), &mods, budget, &rt.stop, &mut |e| match e {
                        SearchEvent::Request { requests: n } => {
                            requests = n;
                            self.ru_search_status(|s| s.requests = n);
                            self.ru_search_emit(false);
                        }
                        SearchEvent::Result { nexus_id, result } => {
                            done += 1;
                            {
                                let mut st = lock(&rt.st);
                                if result.state == SearchState::Error {
                                    st.errors.insert(nexus_id, result);
                                } else {
                                    st.errors.remove(&nexus_id);
                                    self.ru_search_cache(&mut st).put(
                                        nexus_id,
                                        result,
                                        doryx_nexus::now_secs(),
                                    );
                                }
                                if let Some(s) = st.status.as_mut() {
                                    s.done = done;
                                }
                            }
                            progress(done);
                            self.ru_search_emit(false);
                        }
                        SearchEvent::Batch => {
                            let mut st = lock(&rt.st);
                            if let Err(e) = self
                                .ru_search_cache(&mut st)
                                .save(&file, doryx_nexus::now_secs())
                            {
                                self.log(&format!("ru-search: cache not saved: {e}"));
                            }
                        }
                    });
                    Ok(end)
                }
                Err(e) => Err(e.into()),
            }
        };
        {
            let mut st = lock(&rt.st);
            let file = self.ru_search_file();
            if let Err(e) = self
                .ru_search_cache(&mut st)
                .save(&file, doryx_nexus::now_secs())
            {
                self.log(&format!("ru-search: cache not saved: {e}"));
            }
        }
        // The states of the asked mods after the run (cache hits included).
        let (found, maybe, not_found) = {
            let mut st = lock(&rt.st);
            let errors = st.errors.clone();
            let cache = self.ru_search_cache(&mut st);
            let mut c = (0usize, 0usize, 0usize);
            for t in cached.iter().chain(pending.iter()).chain(other.iter()) {
                match cache
                    .last(t.nexus_id)
                    .or_else(|| errors.get(&t.nexus_id))
                    .map(|r| r.state)
                {
                    Some(SearchState::Found) => c.0 += 1,
                    Some(SearchState::Maybe) => c.1 += 1,
                    Some(_) => c.2 += 1,
                    None => {}
                }
            }
            c
        };
        let found_text = if found == 0 {
            "Переводов не найдено".to_string()
        } else {
            format!(
                "Переводы найдены: {}",
                crate::ru::count(found, ["мод", "мода", "модов"])
            )
        };
        let found_text = if maybe > 0 {
            format!(
                "{found_text} · возможно: {}",
                crate::ru::count(maybe, ["мод", "мода", "модов"])
            )
        } else {
            found_text
        };
        let (outcome, notice, detail) = match &end {
            Err(e) => (
                TaskOutcome::Failed,
                Some(format!("Поиск не начат: {e}")),
                e.to_string(),
            ),
            Ok(end) => match &end.stopped {
                None => (TaskOutcome::Done, None, found_text.clone()),
                Some(Stop::Budget) => {
                    let n = partial_notice(done, total);
                    (
                        TaskOutcome::Done,
                        Some(n.clone()),
                        format!("{found_text}. {n}"),
                    )
                }
                Some(Stop::RateLimit(w) | Stop::LowRate(w)) => {
                    let n = match w {
                        Some(secs) => format!(
                            "{RATE} (через {} мин.)",
                            doryx_nexus::error::wait_minutes(*secs)
                        ),
                        None => RATE.to_string(),
                    };
                    (
                        TaskOutcome::Done,
                        Some(n.clone()),
                        format!("{found_text}. Проверено {done} из {total}. {n}"),
                    )
                }
                Some(Stop::Cancelled) => {
                    let n = format!("Поиск остановлен: проверено {done} из {total}");
                    (
                        TaskOutcome::Cancelled,
                        Some(n.clone()),
                        format!("{found_text}. {n}"),
                    )
                }
                Some(Stop::Error(e)) => {
                    let n = format!("Поиск прерван: {e}");
                    (
                        TaskOutcome::Failed,
                        Some(n.clone()),
                        format!("Проверено {done} из {total}. {n}"),
                    )
                }
            },
        };
        self.log(&format!(
            "ru-search: {total} mods ({} cached, {} asked, {} of another game), {requests} requests, found {found}, maybe {maybe}, other {not_found}, stop={}",
            cached.len(),
            pending.len(),
            other.len(),
            match &end {
                Err(_) => "no client".to_string(),
                Ok(e) => match &e.stopped {
                    None => "none".into(),
                    Some(Stop::Error(err)) => format!("error ({err})"),
                    Some(s) => format!("{s:?}"),
                },
            }
        ));
        {
            let mut st = lock(&rt.st);
            st.running = false;
            st.status = Some(RuSearchStatus {
                running: false,
                done,
                total,
                requests,
                notice,
            });
        }
        rt.stop.store(false, Ordering::SeqCst);
        task.set_outcome(Some(outcome));
        task.set_final_detail(Some(detail));
        drop(task);
        self.ru_search_emit(true);
    }

    /// Waits until no search runs (tests).
    pub fn wait_ru_search(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        loop {
            if !lock(&self.ru_radar.search.st).running {
                return true;
            }
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Tests: requests per run (0 = the default).
    #[cfg(test)]
    pub(crate) fn set_ru_search_budget(&self, n: u32) {
        self.ru_radar.search.budget.store(n, Ordering::SeqCst);
    }

    /// Tests: forget the cache in memory (the next use reads the file again).
    #[cfg(test)]
    pub(crate) fn forget_ru_search_cache(&self) {
        let mut st = lock(&self.ru_radar.search.st);
        st.cache = None;
        st.errors.clear();
    }
}
