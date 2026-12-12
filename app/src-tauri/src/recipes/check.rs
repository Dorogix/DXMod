//! «Рецепты», stage C «Проверка перед публикацией» (`docs\notes\recipes-design.md` §5 C): are the
//! files an export links to still on Nexus, and which file exactly is meant. Nothing is downloaded
//! and nothing is written to the build.
//!
//! - `getRecipeCheck` answers from the kept answers, never with a request; `checkRecipe` (the press
//!   is the consent) asks Nexus through [`doryx_nexus::recipe_check`] about the pages of the linked
//!   mods without a fresh answer (`refresh`: about all, those never asked and the oldest first), at
//!   most 40 requests a press, task «recipe-check»; `stopRecipeCheck` ends it before its next
//!   request. A press that ends early (budget, limits, no connection, a refused key, a stop) still
//!   answers with what is known, `stopped` says why. One run at a time.
//! - **Kept answers** `<dxmod-data>\nexus\recipe-check.json` (schema [`CACHE_VERSION`]): per page
//!   its answer and time; fresh 7 days, dropped a month old; written crash-safely after every
//!   batch. A file that cannot be read is left alone until the next write, which keeps it aside.
//! - **The rows** are built on every call from the plan, the options and the kept answers: which
//!   file a mod means is [`super::match_file`].
//! - The 18+ mark: a linked page is 18+ → true; every linked page was seen and none is → false;
//!   else (a page not asked yet, or one Nexus does not show) → not known.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use doryx_core::text::fold_case;
use doryx_nexus::NexusError;
use doryx_nexus::recipe_check::{self as rc, CheckEvent, PageAnswer, PageFile};
use doryx_nexus::text::iso_secs;
use doryx_nexus::translations::Stop;
use serde::{Deserialize, Serialize};

use super::match_file::{self, Match, Want};
use crate::api::{
    RecipeCheck, RecipeCheckCount, RecipeCheckRow, RecipeCheckState as State, RecipeCheckStop,
    RecipeExportOptions, RecipeExportPlan, RecipeFileOption, RecipeFoundHow as How,
    RecipeModDecision as Dec, TaskOutcome,
};
use crate::error::{AppError, AppResult};
use crate::ru;
use crate::ru_radar::search::{NO_KEY, RATE};
use crate::state::{Core, lock};

/// The check's task id.
pub const TASK_CHECK: &str = "recipe-check";
/// The kept answers inside `<dxmod-data>\nexus`.
pub const CACHE_FILE: &str = "recipe-check.json";
/// A file of answers that could not be read is kept under this name by the next write.
pub const DAMAGED: &str = "recipe-check.damaged.json";
/// Schema of the file (another version is not read).
pub const CACHE_VERSION: u32 = 1;
/// A kept answer is fresh this long.
pub const TTL_SECS: i64 = 7 * 24 * 3600;
/// Older answers are dropped when the file is written.
pub const KEEP_SECS: i64 = 30 * 24 * 3600;
/// Options of a row.
pub const MAX_OPTIONS: usize = 30;
/// A free account's speed, bytes per second.
pub const FREE_SPEED: u64 = 3 * 1024 * 1024;
/// Another press is asking Nexus.
pub const RUNNING: &str = "Проверка уже идёт";

/// The note of a page Nexus returns with another status than «published». The statuses of a Nexus
/// mod page (`Mod.status`, as API v1 names them too) in Russian; another one as Nexus gives it.
pub fn unpublished_note(status: &str) -> String {
    let s = status.trim();
    let what = match s.to_ascii_lowercase().as_str() {
        "hidden" => "скрыта автором".to_string(),
        "removed" => "удалена".to_string(),
        "wastebinned" => "удалена в корзину".to_string(),
        "under_moderation" => "на проверке у модераторов".to_string(),
        "not_published" => "ещё не опубликована".to_string(),
        "publish_with_game" => "ждёт выхода игры на Nexus".to_string(),
        "" => "без состояния".to_string(),
        _ => format!("состояние на Nexus: «{s}»"),
    };
    format!("Страница не опубликована ({what}): игрок её не откроет.")
}

pub const NOTE_PAGE_GONE: &str =
    "Nexus не показывает страницу: её скрыли, удалили, или она 18+ и закрыта для вашего аккаунта.";

const PAGES: [&str; 3] = ["страница", "страницы", "страниц"];
const OF_FILES: [&str; 3] = ["файла", "файлов", "файлов"];

// ------------------------------------------------------------------------------ kept answers

/// One kept answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheEntry {
    /// Unix seconds of the Nexus answer.
    pub checked_secs: i64,
    pub answer: PageAnswer,
}

/// `<dxmod-data>\nexus\recipe-check.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckCache {
    pub version: u32,
    pub pages: BTreeMap<i64, CacheEntry>,
    /// The file on disk could not be read: the next write keeps it aside first.
    #[serde(skip)]
    aside: bool,
    /// Answers that are not on disk yet.
    #[serde(skip)]
    unsaved: bool,
}

impl Default for CheckCache {
    fn default() -> CheckCache {
        CheckCache {
            version: CACHE_VERSION,
            pages: BTreeMap::new(),
            aside: false,
            unsaved: false,
        }
    }
}

impl CheckCache {
    /// The answers of a file (none when it is missing, damaged or of another schema).
    pub fn load(path: &Path) -> CheckCache {
        match std::fs::read(path) {
            Ok(d) => serde_json::from_slice::<CheckCache>(&d)
                .ok()
                .filter(|c| c.version == CACHE_VERSION)
                .unwrap_or(CheckCache {
                    aside: true,
                    ..CheckCache::default()
                }),
            Err(e) => CheckCache {
                aside: e.kind() != std::io::ErrorKind::NotFound,
                ..CheckCache::default()
            },
        }
    }

    /// Writes the answers crash-safely (those older than a month dropped) when there are new ones.
    /// A file that could not be read is kept aside first; when that fails nothing is written.
    pub fn save(&mut self, path: &Path, now: i64) -> std::io::Result<()> {
        if !self.unsaved {
            return Ok(());
        }
        self.pages.retain(|_, e| now - e.checked_secs < KEEP_SECS);
        let data = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if self.aside {
            if path.exists() {
                crate::timeline::store::durable_rename(path, &path.with_file_name(DAMAGED))?;
            }
            self.aside = false;
        }
        crate::timeline::store::write_durable(path, &data)?;
        self.unsaved = false;
        Ok(())
    }

    /// An answer younger than [`TTL_SECS`].
    pub fn fresh(&self, id: i64, now: i64) -> Option<&CacheEntry> {
        self.pages
            .get(&id)
            .filter(|e| now - e.checked_secs < TTL_SECS && e.checked_secs <= now + 60)
    }

    pub fn put(&mut self, id: i64, answer: PageAnswer, now: i64) {
        self.unsaved = true;
        self.pages.insert(
            id,
            CacheEntry {
                checked_secs: now,
                answer,
            },
        );
    }
}

// ------------------------------------------------------------------------------ the rows

/// What the last press of the session left (in memory only).
#[derive(Debug, Clone, Default)]
pub struct LastPress {
    pub requests: u32,
    /// Pages it was to ask about, and those Nexus answered.
    pub asked: usize,
    pub answered: usize,
    pub stopped: Option<Stop>,
    /// Pages Nexus gave no usable answer for, and why.
    pub failed: BTreeMap<i64, String>,
    /// The kept answers could not be written.
    pub unsaved: Option<String>,
}

/// The user's picks (`RecipeExportOptions.files`) by folded mod folder.
pub fn picks(opts: &RecipeExportOptions) -> HashMap<String, i64> {
    opts.files
        .iter()
        .filter(|(_, id)| **id > 0)
        .map(|(k, id)| (fold_case(k.trim()).into_owned(), *id))
        .collect()
}

/// The rows of a check by folded mod folder.
pub fn by_mod(check: &RecipeCheck) -> HashMap<String, &RecipeCheckRow> {
    check
        .rows
        .iter()
        .map(|r| (fold_case(&r.name).into_owned(), r))
        .collect()
}

/// The pages an export links to, each once, in priority order.
pub fn pages(plan: &RecipeExportPlan) -> Vec<i64> {
    let mut seen = BTreeSet::new();
    plan.rows
        .iter()
        .filter(|r| r.decision == Dec::Link)
        .filter_map(|r| r.nexus.as_ref().map(|n| n.mod_id))
        .filter(|id| seen.insert(*id))
        .collect()
}

/// The pages a press asks about, in order: without a fresh answer; with `refresh` the others too,
/// the oldest answers first.
pub fn to_ask(plan: &RecipeExportPlan, cache: &CheckCache, refresh: bool, now: i64) -> Vec<i64> {
    let (mut fresh, mut out): (Vec<i64>, Vec<i64>) = pages(plan)
        .into_iter()
        .partition(|id| cache.fresh(*id, now).is_some());
    if refresh {
        fresh.sort_by_key(|id| cache.pages.get(id).map(|e| e.checked_secs));
        out.append(&mut fresh);
    }
    out
}

fn option_of(f: &PageFile) -> RecipeFileOption {
    RecipeFileOption {
        file_id: f.file_id,
        name: f.name.clone(),
        // A storage path is no archive name: "" (the UI shows the title).
        file_name: f.archive_name().unwrap_or_default().to_string(),
        version: f.version.clone(),
        category: f.kind.name().to_string(),
        bytes: f.bytes,
        uploaded_at: f.date.and_then(iso_secs),
    }
}

/// The options of a row: the files that fit, then the page's current ones, the newest first; a
/// suggestion is always among them.
fn options_of(files: &[PageFile], m: &Match) -> Vec<RecipeFileOption> {
    let mut rest: Vec<usize> = (0..files.len())
        .filter(|i| !files[*i].kind.is_gone() && !m.fitting.contains(i))
        .collect();
    rest.sort_by(|&a, &b| match_file::newest_first(&files[a], &files[b]));
    let mut list: Vec<usize> = m.fitting.iter().copied().chain(rest).collect();
    if let Some(at) = list
        .iter()
        .position(|&i| Some(files[i].file_id) == m.suggested)
        && at >= MAX_OPTIONS
    {
        list[MAX_OPTIONS - 1] = list[at];
    }
    list.truncate(MAX_OPTIONS);
    list.into_iter().map(|i| option_of(&files[i])).collect()
}

/// The check of a plan from the kept answers. `last`: what the last press left; `pressed`: this is
/// its own answer (later ones name its early end only while pages are left to ask about).
pub fn check(
    plan: &RecipeExportPlan,
    opts: &RecipeExportOptions,
    cache: &CheckCache,
    last: Option<&LastPress>,
    pressed: bool,
    now: i64,
) -> RecipeCheck {
    let picks = picks(opts);
    let mut rows = Vec::new();
    for r in plan.rows.iter().filter(|r| r.decision == Dec::Link) {
        let Some(n) = r.nexus.as_ref() else { continue };
        let picked = picks.get(fold_case(&r.name).as_ref()).copied();
        let mut row = RecipeCheckRow {
            name: r.name.clone(),
            mod_id: n.mod_id,
            section: r.section.clone(),
            page_name: None,
            adult: false,
            state: State::Unchecked,
            how: None,
            file: None,
            options: Vec::new(),
            suggested: None,
            notes: Vec::new(),
        };
        let Some(entry) = cache.fresh(n.mod_id, now) else {
            // A pick stays a pick: what an older answer says about it goes along.
            if let Some(id) = picked {
                row.how = Some(How::User);
                row.file = cache
                    .pages
                    .get(&n.mod_id)
                    .and_then(|e| e.answer.files.iter().find(|f| f.file_id == id))
                    .map(option_of);
            }
            if let Some(e) = last.and_then(|l| l.failed.get(&n.mod_id)) {
                row.notes.push(format!("Nexus не ответил по этой странице: {e}"));
            }
            rows.push(row);
            continue;
        };
        match &entry.answer.page {
            None => {
                row.state = State::PageGone;
                row.notes.push(NOTE_PAGE_GONE.into());
            }
            Some(p) => {
                row.page_name = Some(p.name.clone()).filter(|s| !s.is_empty());
                row.adult = p.adult;
                if p.is_published() {
                    let files = &entry.answer.files;
                    let m = match_file::match_file(
                        &Want {
                            page: n.mod_id,
                            picked,
                            file_id: n.file_id,
                            archive: n.file_name.as_deref(),
                            version: n.version.as_deref(),
                        },
                        files,
                    );
                    row.options = options_of(files, &m);
                    row.state = m.state;
                    row.how = m.how;
                    row.file = m.file.map(|i| option_of(&files[i]));
                    row.suggested = m.suggested;
                    row.notes = m.notes;
                } else {
                    row.state = State::PageGone;
                    row.notes.push(unpublished_note(p.status.as_deref().unwrap_or_default()));
                }
            }
        }
        rows.push(row);
    }

    let mut counts: BTreeMap<State, usize> = BTreeMap::new();
    for r in &rows {
        *counts.entry(r.state).or_default() += 1;
    }
    let all = pages(plan);
    let kept: Vec<&CacheEntry> = all.iter().filter_map(|id| cache.fresh(*id, now)).collect();
    let left = all.len() - kept.len();
    let adult_mods = rows.iter().filter(|r| r.adult).count();
    let adult = if adult_mods > 0 {
        Some(true)
    } else {
        let seen = !all.is_empty() && left == 0 && kept.iter().all(|e| e.answer.page.is_some());
        seen.then_some(false)
    };
    // What the player downloads: the found files still there, each once.
    let files: BTreeMap<(i64, i64), Option<u64>> = rows
        .iter()
        .filter(|r| matches!(r.state, State::Ok | State::Old))
        .filter_map(|r| r.file.as_ref().map(|f| ((r.mod_id, f.file_id), f.bytes)))
        .collect();
    let download_bytes: u64 = files.values().flatten().sum();
    let stopped = last.filter(|_| pressed || left > 0);
    let mut out = RecipeCheck {
        counts: counts
            .into_iter()
            .map(|(state, mods)| RecipeCheckCount { state, mods })
            .collect(),
        pages: all.len(),
        pages_checked: kept.len(),
        requests_needed: rc::requests_needed(left),
        requests_used: last.map_or(0, |l| l.requests),
        adult_mods,
        adult,
        download_bytes,
        download_files: files.len(),
        free_seconds: (download_bytes + FREE_SPEED / 2) / FREE_SPEED,
        manual_mods: plan.rows.iter().filter(|r| r.decision == Dec::Manual).count(),
        stopped: stopped.and_then(|l| l.stopped.as_ref()).map(stop_of),
        checked_at: kept.iter().map(|e| e.checked_secs).min().and_then(iso_secs),
        warnings: Vec::new(),
        rows,
    };
    out.warnings = warnings(&out);
    let unsized_files = files.values().filter(|b| b.is_none()).count();
    if unsized_files > 0 {
        out.warnings.push(format!(
            "Размер {unsized_files} {} на Nexus не указан: загрузка больше, чем посчитано.",
            ru::plural(unsized_files, OF_FILES)
        ));
    }
    let failed = last.map_or(0, |l| {
        all.iter()
            .filter(|id| l.failed.contains_key(id) && cache.fresh(**id, now).is_none())
            .count()
    });
    if failed > 0 {
        out.warnings.push(format!(
            "Nexus не ответил: {} — проверьте ещё раз.",
            ru::count(failed, PAGES)
        ));
    }
    if let Some(note) = stopped.and_then(stop_note) {
        out.warnings.push(note);
    }
    if let Some(e) = last.and_then(|l| l.unsaved.as_ref()) {
        out.warnings.push(format!(
            "Ответы Nexus не сохранились на диск ({e}): до выхода из DXMod они в памяти."
        ));
    }
    out
}

/// The mods of these states.
fn mods_in(c: &RecipeCheck, states: &[State]) -> usize {
    c.counts
        .iter()
        .filter(|x| states.contains(&x.state))
        .map(|x| x.mods)
        .sum()
}

/// The warnings about what is linked (Russian).
fn warnings(c: &RecipeCheck) -> Vec<String> {
    let mut out = Vec::new();
    let n = mods_in(c, &[State::Archived]);
    if n > 0 {
        out.push(format!(
            "В архиве: {n} — на странице мода этих файлов больше нет, игрок на бесплатном аккаунте их, скорее всего, не скачает."
        ));
    }
    let n = mods_in(c, &[State::Removed, State::PageGone, State::NotFound]);
    if n > 0 {
        out.push(format!(
            "Не найти на Nexus: {n} — выберите другой файл или уберите мод из рецепта."
        ));
    }
    let n = mods_in(c, &[State::Choose]);
    if n > 0 {
        out.push(format!("Нужно выбрать файл: {n}."));
    }
    let n = c.rows.iter().filter(|r| r.how == Some(How::Version)).count();
    if n > 0 {
        out.push(format!(
            "Файл найден только по версии: {n} — это догадка, проверьте, что файлы те."
        ));
    }
    if c.adult_mods > 0 {
        out.push(format!(
            "Есть моды 18+: {}. Страницу рецепта на Nexus нужно пометить «для взрослых».",
            c.adult_mods
        ));
    }
    out
}

/// The warnings of an export: about what is linked, and what was not checked.
pub fn export_warnings(c: &RecipeCheck) -> Vec<String> {
    let mut out = warnings(c);
    let n = mods_in(c, &[State::Unchecked]);
    if n > 0 {
        out.push(format!(
            "Не проверено на Nexus: {n} из {} — файлы могли удалить или убрать в архив{}.",
            c.rows.len(),
            if c.adult.is_none() { ", отметка 18+ неизвестна" } else { "" }
        ));
    } else if c.adult.is_none() && !c.rows.is_empty() {
        out.push("Отметка 18+ неизвестна: часть страниц Nexus не показывает.".into());
    }
    out
}

/// `RecipeCheck.stopped`.
fn stop_of(s: &Stop) -> RecipeCheckStop {
    match s {
        Stop::Budget => RecipeCheckStop::Budget,
        Stop::RateLimit(_) | Stop::LowRate(_) => RecipeCheckStop::RateLimit,
        Stop::Cancelled => RecipeCheckStop::Cancelled,
        Stop::Error(e) if e.is_auth() || matches!(e, NexusError::Forbidden(_)) => RecipeCheckStop::Auth,
        Stop::Error(_) => RecipeCheckStop::Network,
    }
}

/// Why a press ended early, when the window does not say it by `stopped` alone: the budget and a
/// stop have their own line there, a rate limit too unless there are minutes to name.
fn stop_note(l: &LastPress) -> Option<String> {
    let done = format!("Проверено страниц: {} из {}", l.answered, l.asked);
    Some(match l.stopped.as_ref()? {
        Stop::Budget | Stop::Cancelled | Stop::RateLimit(None) | Stop::LowRate(None) => return None,
        Stop::RateLimit(Some(w)) | Stop::LowRate(Some(w)) => {
            format!("{done}. {RATE} (через {} мин.).", doryx_nexus::error::wait_minutes(*w))
        }
        Stop::Error(NexusError::NoKey) => format!("{done}. {NO_KEY}."),
        Stop::Error(e) => {
            let e = e.to_string();
            format!("Проверка прервана: {}. {done}.", e.trim_end().trim_end_matches('.'))
        }
    })
}

// ------------------------------------------------------------------------------ runtime

/// State of the check in the core.
#[derive(Default)]
pub struct CheckRuntime {
    st: Mutex<CheckSt>,
    /// Stops asked for so far: a press ends when one came after its own start
    /// ([`Core::recipe_check_ticket`]).
    stops: AtomicU64,
    /// The running press ends before its next request.
    stop: AtomicBool,
    /// Tests: requests per press (0: the default).
    #[cfg(test)]
    budget: std::sync::atomic::AtomicU32,
}

#[derive(Default)]
struct CheckSt {
    /// A press is asking Nexus.
    running: bool,
    /// Loaded on first use.
    cache: Option<CheckCache>,
    last: Option<LastPress>,
}

/// Clears `running` when the press ends (a panic included).
struct Running<'a>(&'a Mutex<CheckSt>);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        lock(self.0).running = false;
    }
}

impl Core {
    fn recipe_check_file(&self) -> PathBuf {
        self.nexus_dir().join(CACHE_FILE)
    }

    /// The check of a plan from the kept answers.
    pub(crate) fn recipe_check_of(
        &self,
        plan: &RecipeExportPlan,
        opts: &RecipeExportOptions,
        pressed: bool,
    ) -> RecipeCheck {
        let mut st = lock(&self.recipes.check.st);
        let CheckSt { cache, last, .. } = &mut *st;
        let cache = cache.get_or_insert_with(|| CheckCache::load(&self.recipe_check_file()));
        check(plan, opts, cache, last.as_ref(), pressed, doryx_nexus::now_secs())
    }

    /// `getRecipeCheck`: from the kept answers, no request.
    pub fn get_recipe_check(&self, opts: &RecipeExportOptions) -> AppResult<RecipeCheck> {
        let plan = self.plan_recipe_export(opts)?;
        Ok(self.recipe_check_of(&plan, opts, false))
    }

    /// The moment a press starts: a stop after it ends that press, also one that still waits for
    /// the plan.
    pub fn recipe_check_ticket(&self) -> u64 {
        self.recipes.check.stops.load(Ordering::SeqCst)
    }

    /// `checkRecipe`: the press is the consent.
    pub fn check_recipe(&self, opts: &RecipeExportOptions, refresh: bool) -> AppResult<RecipeCheck> {
        self.check_recipe_since(opts, refresh, self.recipe_check_ticket())
    }

    /// [`Core::check_recipe`] started at `ticket`.
    pub fn check_recipe_since(
        &self,
        opts: &RecipeExportOptions,
        refresh: bool,
        ticket: u64,
    ) -> AppResult<RecipeCheck> {
        let rt = &self.recipes.check;
        {
            let mut st = lock(&rt.st);
            if st.running {
                return Err(AppError::new(RUNNING));
            }
            st.running = true;
        }
        let _running = Running(&rt.st);
        rt.stop.store(false, Ordering::SeqCst);
        if rt.stops.load(Ordering::SeqCst) != ticket {
            rt.stop.store(true, Ordering::SeqCst);
        }
        let plan = self.plan_recipe_export(opts)?;
        let ids = {
            let mut st = lock(&rt.st);
            let cache = st
                .cache
                .get_or_insert_with(|| CheckCache::load(&self.recipe_check_file()));
            to_ask(&plan, cache, refresh, doryx_nexus::now_secs())
        };
        if ids.is_empty() {
            lock(&rt.st).last = None;
            return Ok(self.recipe_check_of(&plan, opts, true));
        }
        if !self.nexus_key_stored() {
            return Err(AppError::new(NO_KEY));
        }
        let client = self.nexus_client_raw().map_err(|e| match e {
            NexusError::NoKey => AppError::new(NO_KEY),
            e => AppError::from(e),
        })?;
        lock(&rt.st).last = None;
        self.recipe_check_run(&client, &ids);
        Ok(self.recipe_check_of(&plan, opts, true))
    }

    /// The requests of one press (on the caller's thread).
    fn recipe_check_run(&self, client: &Arc<doryx_nexus::NexusClient>, ids: &[i64]) {
        let rt = &self.recipes.check;
        let task = self
            .events
            .task_with_outcome(TASK_CHECK, "Проверка на Nexus", TaskOutcome::Failed);
        let total = ids.len();
        let progress = |n: usize| {
            task.progress(
                Some(n as f64 / total.max(1) as f64),
                Some(format!("Страниц: {n} из {total}")),
            );
        };
        progress(0);
        #[cfg(not(test))]
        let budget = rc::RUN_REQUESTS;
        #[cfg(test)]
        let budget = match rt.budget.load(Ordering::SeqCst) {
            0 => rc::RUN_REQUESTS,
            n => n,
        };
        let file = self.recipe_check_file();
        let mut press = LastPress {
            asked: total,
            ..LastPress::default()
        };
        let mut settled = 0usize;
        let end = rc::run(client.as_ref(), ids, budget, &rt.stop, &mut |e| match e {
            CheckEvent::Request { .. } => {}
            CheckEvent::Page { mod_id, answer } => {
                let mut st = lock(&rt.st);
                st.cache
                    .get_or_insert_with(|| CheckCache::load(&file))
                    .put(mod_id, answer, doryx_nexus::now_secs());
                drop(st);
                settled += 1;
                progress(settled);
            }
            CheckEvent::Failed { mod_id, error } => {
                press.failed.insert(mod_id, error);
                settled += 1;
                progress(settled);
            }
            CheckEvent::Batch => press.unsaved = self.recipe_check_save(&file),
        });
        press.unsaved = self.recipe_check_save(&file);
        press.requests = end.requests;
        press.answered = end.done;
        press.stopped = end.stopped;
        let (outcome, detail) = match &press.stopped {
            None | Some(Stop::Budget | Stop::RateLimit(_) | Stop::LowRate(_)) => (TaskOutcome::Done, None),
            Some(Stop::Cancelled) => (TaskOutcome::Cancelled, None),
            Some(Stop::Error(e)) => (TaskOutcome::Failed, Some(e.to_string())),
        };
        self.log(&format!(
            "recipe-check: {total} pages to ask, {} requests, {} answered, {} failed, stop={}",
            end.requests,
            end.done,
            end.failed,
            match &press.stopped {
                None => "none".into(),
                Some(Stop::Error(e)) => format!("error ({e})"),
                Some(s) => format!("{s:?}"),
            }
        ));
        task.set_outcome(Some(outcome));
        task.set_final_detail(Some(
            detail.unwrap_or_else(|| format!("Проверено страниц: {} из {total}", end.done)),
        ));
        drop(task);
        lock(&rt.st).last = Some(press);
    }

    /// Writes the kept answers; the problem, when there is one.
    fn recipe_check_save(&self, file: &Path) -> Option<String> {
        let mut st = lock(&self.recipes.check.st);
        let e = st.cache.as_mut()?.save(file, doryx_nexus::now_secs()).err()?;
        self.log(&format!("recipe-check: answers not saved: {e}"));
        Some(e.to_string())
    }

    /// `stopRecipeCheck`: every press started before now ends — while it waits for the plan, or
    /// before its next request; what was answered stays.
    pub fn stop_recipe_check(&self) {
        self.recipes.check.stops.fetch_add(1, Ordering::SeqCst);
        self.recipes.check.stop.store(true, Ordering::SeqCst);
    }

    /// Tests: requests per press (0 = the default).
    #[cfg(test)]
    pub(crate) fn set_recipe_check_budget(&self, n: u32) {
        self.recipes.check.budget.store(n, Ordering::SeqCst);
    }

    /// Tests: forget what is in memory (the next use reads the file again).
    #[cfg(test)]
    pub(crate) fn forget_recipe_check(&self) {
        let mut st = lock(&self.recipes.check.st);
        st.cache = None;
        st.last = None;
    }

    /// Tests: a press is asking Nexus.
    #[cfg(test)]
    pub(crate) fn recipe_check_running(&self) -> bool {
        lock(&self.recipes.check.st).running
    }
}
