//! Update check of installed Nexus mods, gentle on the API rate limits.
//!
//! A big build (TrueAE: about 2 990 mods with a Nexus id) would need one request per mod.
//! Instead:
//! - the `mods/updated.json?period=1m` feed (one request, kept 15 minutes) names the mods with
//!   new files in the last month;
//! - `<data>\updates-cache.json` keeps the latest version of every mod looked up, with the
//!   time of the look-up; MO2's own `newestVersion` + `lastNexusQuery` from `meta.ini` seed it
//!   when they are less than 28 days old;
//! - a mod is looked up only when it is unknown, its data is older than 28 days, or the feed
//!   shows new files after its last look-up — mods in the feed first, then unknown ones, then
//!   stale ones;
//! - at most [`Budget::per_run`] look-ups per check and [`Budget::per_hour`] per rolling hour
//!   (recorded in the cache), and none once Nexus reports few requests left or answers 429:
//!   then the cache keeps a pause until the time Nexus named (`Retry-After`, the `x-rl-*-reset`
//!   headers) or [`RATE_PAUSE`], and checks before it ask Nexus nothing;
//! - a look-up that fails for that one mod (403, 410, another status, an unreadable answer, a
//!   5xx) is recorded with a retry time [`FAILED_RETRY_AFTER`] later and skipped until then, so
//!   one bad mod never blocks the rest (the order is fixed). Only a refused key, or no
//!   connection / no answer before anything was learnt, ends a check with an error.
//!
//! The report says how many mods are known, how many still wait and how many were skipped
//! after an error, so a partial run is shown as partial ([`UpdateReport::pending`],
//! [`UpdateReport::skipped`]).
//!
//! [`check_with`] adds two things ([`CheckOptions`]):
//! - with the build's **game version**, an update whose newest files (one files list per mod
//!   with an update, within the same budget, cached with the version) all name only another
//!   game version is still reported, with a Russian `warning`
//!   ([`crate::gameversion::other_runtime_warning`]);
//! - **starter-pack mods** ([`PackPin`]: the version of the pack's file for this game version,
//!   whether the pack picks a different file per game version, whether that file is archived on
//!   Nexus). They are looked up like any mod, within the same budget (the runtime-specific ones
//!   first, and [`FILES_RESERVE`] look-ups stay for their newest files even when the version
//!   look-ups stop on the budget), then:
//!   1. installed older than the pack's file → that file's version, no warning (the safe
//!      update);
//!   2. else a newer Nexus version → for a runtime-specific item (SKSE, USSEP, Engine Fixes…)
//!      only once its newest files were READ (an unread or failed read is never cached as
//!      read, and the mod is not offered until a later check reads them): a plain update when
//!      they name this game version; NO update when they clearly name another one (SKSE 2.3.1
//!      is 1.7.104 only) or when the pack's file for this game is archived (USSEP 4.3.8a on
//!      1.6.1170: the mod moved on to newer games, and 4.3.9c's file names no version); else
//!      the update with a fixed warning that it is newer than the pack's file
//!      ([`newer_than_pack_warning`]). Any other pack item: a normal update (with the game
//!      version warning when it applies);
//!   3. else none.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::client::{NexusClient, RateLimits, RawFile, UpdatedMod};
use crate::gameversion::{
    DESCRIPTION_MAX, FileText, GameRuntime, names_runtime, other_runtime_warning,
};
use crate::text::{is_newer, parse_iso, strip_markup};
use crate::types::ModUpdate;
use crate::{NexusError, Result, mod_page_url};

/// Cache file inside DXMod's Nexus data folder.
pub const CACHE_FILE: &str = "updates-cache.json";
/// The feed is fetched again after this many seconds.
pub const FEED_MAX_AGE: i64 = 15 * 60;
/// A looked-up version is trusted this long (the feed covers one month).
pub const STALE_AFTER: i64 = 28 * 24 * 3600;
/// A mod whose look-up failed is asked again after this many seconds.
pub const FAILED_RETRY_AFTER: i64 = 24 * 3600;
/// Pause after a 429 or few requests left when Nexus did not say how long.
pub const RATE_PAUSE: i64 = 15 * 60;

/// Look-up limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub per_run: usize,
    pub per_hour: usize,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget {
            per_run: 100,
            per_hour: 200,
        }
    }
}

/// What the check needs from Nexus.
pub trait UpdateSource {
    /// `mods/updated.json`.
    fn updated(&self, period: &str) -> Result<Vec<UpdatedMod>>;
    /// The mod's current version (`None` when Nexus has none).
    fn mod_version(&self, mod_id: i64) -> Result<Option<String>>;
    /// Rate limits from the last answer.
    fn rate_limits(&self) -> RateLimits;
    /// The files of the mod's newest version `version` (see [`newest_files`]); none known by
    /// default.
    fn latest_files(&self, _mod_id: i64, _version: &str) -> Result<Vec<FileText>> {
        Ok(Vec::new())
    }
}

impl UpdateSource for NexusClient {
    fn updated(&self, period: &str) -> Result<Vec<UpdatedMod>> {
        NexusClient::updated(self, period)
    }

    fn mod_version(&self, mod_id: i64) -> Result<Option<String>> {
        let m = self.mod_raw(mod_id)?;
        Ok(m.version
            .map(|v| crate::text::decode_entities(v.trim()))
            .filter(|v| !v.is_empty()))
    }

    fn rate_limits(&self) -> RateLimits {
        NexusClient::rate_limits(self)
    }

    fn latest_files(&self, mod_id: i64, version: &str) -> Result<Vec<FileText>> {
        Ok(newest_files(&self.files_raw(mod_id)?, version))
    }
}

/// The files of a mod's newest version `version`: the current files (main, update, optional,
/// misc — not old or archived ones) whose own version is `version`; when none has it, the
/// most recently uploaded current file.
pub fn newest_files(files: &[RawFile], version: &str) -> Vec<FileText> {
    let current: Vec<&RawFile> = files
        .iter()
        .filter(|f| {
            !matches!(
                crate::types::file_category(f.category_id, f.category_name.as_deref()),
                "old" | "archived"
            )
        })
        .collect();
    let same = |v: &Option<String>| {
        v.as_deref().is_some_and(|v| {
            let v = crate::text::decode_entities(v.trim());
            v.eq_ignore_ascii_case(version.trim())
                || (!is_newer(&v, version) && !is_newer(version, &v) && !v.is_empty())
        })
    };
    let mut chosen: Vec<&RawFile> = current.iter().copied().filter(|f| same(&f.version)).collect();
    if chosen.is_empty() {
        chosen = current
            .iter()
            .copied()
            .max_by_key(|f| (f.uploaded_timestamp.unwrap_or(0), f.file_id))
            .into_iter()
            .collect();
    }
    chosen
        .into_iter()
        .map(|f| {
            let text = |s: &Option<String>| crate::text::decode_entities(s.as_deref().unwrap_or("").trim());
            FileText {
                version: f.version.as_deref().map(|v| crate::text::decode_entities(v.trim())),
                name: text(&f.name),
                file_name: f.file_name.clone().unwrap_or_default(),
                description: strip_markup(f.description.as_deref().unwrap_or(""))
                    .chars()
                    .take(DESCRIPTION_MAX)
                    .collect(),
            }
        })
        .collect()
}

/// What the starter pack says about one of its mods on the build's game version.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackPin {
    /// Version of the pack's file for this game version (`None`: not known yet).
    pub version: Option<String>,
    /// The pack picks a different file (or none) per game version: SKSE, USSEP, Engine
    /// Fixes… A newer Nexus file of such a mod may well be for another game.
    pub runtime_specific: bool,
    /// The pack's file for this game version is in the archive section of Nexus (USSEP 4.3.8a
    /// for 1.6.1170): the mod has moved on to newer game versions.
    pub archived: bool,
}

/// Look-ups kept for the newest files of runtime-specific pack mods when the version look-ups
/// would use up the budget: without those files such a mod is never offered.
pub const FILES_RESERVE: usize = 10;

/// Extra inputs of [`check_with`] (see the module docs).
#[derive(Debug, Clone, Default)]
pub struct CheckOptions {
    /// The build's game: updates get a `warning` when their newest files name only another one.
    pub runtime: Option<GameRuntime>,
    /// Starter-pack mods (Nexus mod id → [`PackPin`]); only with a known `runtime`.
    pub pack: BTreeMap<i64, PackPin>,
}

/// The warning of a runtime-specific pack mod's Nexus update whose files name no game
/// version: «2.3.2 новее, чем файл набора для вашей версии игры — проверьте, что он для
/// 1.6.1170».
pub fn newer_than_pack_warning(latest: &str, rt: &GameRuntime) -> String {
    format!(
        "{} новее, чем файл набора для вашей версии игры — проверьте, что он для {}",
        latest.trim(),
        rt.label
    )
}

/// One installed mod (a mod folder of the build).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstalledMod {
    /// Mod folder name.
    pub folder: String,
    pub mod_id: i64,
    /// `meta.ini` `version`.
    pub version: Option<String>,
    /// `ignoredVersion`.
    pub ignored_version: Option<String>,
    /// `gameName` (`SkyrimSE`; other games are skipped).
    pub game_name: Option<String>,
    /// MO2's `newestVersion` and `lastNexusQuery` (seed the cache).
    pub newest_version: Option<String>,
    pub last_query: Option<String>,
}

/// Why the check stopped before every mod was known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// The per-check budget is used up.
    RunBudget,
    /// The per-hour budget is used up.
    HourBudget,
    /// Nexus answered 429 (now or within the pause after it); seconds to wait when known.
    RateLimit(Option<u64>),
    /// Nexus reports few requests left; seconds until its quota resets when known.
    LowRate(Option<u64>),
    /// No connection or a server error after some look-ups (the results so far are kept).
    Error(NexusError),
}

/// Result of [`check`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateReport {
    /// Installed mods with a newer version on Nexus.
    pub updates: Vec<ModUpdate>,
    /// Different Nexus mods in the build.
    pub total: usize,
    /// Of those, mods whose latest version is known and fresh.
    pub known: usize,
    /// Look-ups made by this check (answered or failed).
    pub looked_up: usize,
    /// Mods still unknown or stale (next checks continue with them); includes `skipped`.
    pub pending: usize,
    /// Mods whose last look-up failed and that wait for their retry time.
    pub skipped: usize,
    pub stopped: Option<Stop>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    version: Option<String>,
    checked_at: i64,
    /// Nexus answered 404 (deleted or hidden mod).
    #[serde(default)]
    missing: bool,
    /// The newest files of `version` (for the game version warning), once looked up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files: Option<FilesHint>,
}

/// The files of one version of a mod.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FilesHint {
    version: String,
    files: Vec<FileText>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Feed {
    fetched_at: i64,
    /// Mod id → `latest_file_update`.
    files: BTreeMap<i64, i64>,
}

/// A look-up that failed for one mod.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Failure {
    at: i64,
    /// Not asked again before this time.
    retry_at: i64,
    /// Russian reason (for the log).
    #[serde(default)]
    reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Cache {
    version: u32,
    feed: Option<Feed>,
    mods: BTreeMap<i64, Entry>,
    /// Times of the look-ups of the last hour.
    lookups: Vec<i64>,
    /// Mods whose last look-up failed.
    failed: BTreeMap<i64, Failure>,
    /// After a 429 or few requests left: nothing is asked before this time.
    paused_until: i64,
}

fn load(path: &Path) -> Cache {
    std::fs::read(path)
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

/// The latest version of Nexus mod `mod_id` the cache at `path` knows (any age), read only — no
/// request. «Игнорировать обновление» takes it when only the update check knows the update.
pub fn cached_version(path: &Path, mod_id: i64) -> Option<String> {
    load(path)
        .mods
        .get(&mod_id)
        .filter(|e| !e.missing)
        .and_then(|e| e.version.clone())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn save(path: &Path, cache: &Cache) {
    if let Ok(json) = serde_json::to_vec(cache) {
        let _ = crate::fsx::atomic_write(path, &json);
    }
}

fn is_skyrim_se(game: Option<&str>) -> bool {
    match game.map(str::trim) {
        None | Some("") => true,
        Some(g) => {
            g.eq_ignore_ascii_case("SkyrimSE")
                || g.eq_ignore_ascii_case("skyrimse")
                || g.eq_ignore_ascii_case(crate::GAME_DOMAIN)
        }
    }
}

/// Checks the installed mods against Nexus (see the module docs). Errors: a refused key, and
/// no connection or no answer before anything was learnt; later network or server errors end
/// the check with [`Stop::Error`] and keep what was learnt; an error of one mod skips that mod.
pub fn check(
    source: &dyn UpdateSource,
    cache_path: &Path,
    installed: &[InstalledMod],
    now: i64,
    budget: Budget,
) -> Result<UpdateReport> {
    check_with(source, cache_path, installed, now, budget, &CheckOptions::default())
}

/// [`check`] with the game version warning and the starter-pack rules (see the module docs).
pub fn check_with(
    source: &dyn UpdateSource,
    cache_path: &Path,
    installed: &[InstalledMod],
    now: i64,
    budget: Budget,
    opts: &CheckOptions,
) -> Result<UpdateReport> {
    // Pack mods only with a known game version (the pack's file is per game version).
    let no_pack = BTreeMap::new();
    let pack = if opts.runtime.is_some() { &opts.pack } else { &no_pack };
    let mut cache = load(cache_path);
    cache.version = 1;
    let mods: Vec<&InstalledMod> = installed
        .iter()
        .filter(|m| m.mod_id > 0 && is_skyrim_se(m.game_name.as_deref()))
        .collect();
    let mut ids: Vec<i64> = Vec::new();
    for m in &mods {
        if !ids.contains(&m.mod_id) {
            ids.push(m.mod_id);
        }
    }
    // MO2's own last look-up seeds unknown mods.
    for m in &mods {
        if cache.mods.contains_key(&m.mod_id) {
            continue;
        }
        let (Some(v), Some(t)) = (
            m.newest_version.as_deref().filter(|v| !v.trim().is_empty()),
            m.last_query.as_deref().and_then(parse_iso),
        ) else {
            continue;
        };
        if now - t <= STALE_AFTER && t <= now {
            cache.mods.insert(
                m.mod_id,
                Entry {
                    version: Some(v.trim().to_string()),
                    checked_at: t,
                    missing: false,
                    files: None,
                },
            );
        }
    }
    cache.failed.retain(|_, f| f.retry_at > now && f.at <= now);

    let pause = |cache: &mut Cache, wait: Option<u64>| {
        cache.paused_until = now + wait.map_or(RATE_PAUSE, |w| (w as i64).max(1));
    };
    let mut stopped = None;
    if cache.paused_until > now {
        // Still inside the pause after a 429 / few requests left: nothing goes to Nexus.
        stopped = Some(Stop::RateLimit(Some((cache.paused_until - now) as u64)));
    }
    let feed_fresh = cache
        .feed
        .as_ref()
        .is_some_and(|f| now - f.fetched_at <= FEED_MAX_AGE && f.fetched_at <= now);
    if stopped.is_none() && !feed_fresh && !ids.is_empty() {
        match source.updated("1m") {
            Ok(list) => {
                cache.feed = Some(Feed {
                    fetched_at: now,
                    files: list
                        .into_iter()
                        .map(|u| (u.mod_id, u.latest_file_update.max(0)))
                        .collect(),
                });
            }
            Err(NexusError::RateLimited(wait)) => {
                pause(&mut cache, wait);
                stopped = Some(Stop::RateLimit(wait));
            }
            Err(e) if e.is_auth() || matches!(e, NexusError::Offline | NexusError::Timeout) => {
                save(cache_path, &cache);
                return Err(e);
            }
            // Another failure of the feed: the mods are still checked one by one (with the
            // previous feed, if any).
            Err(_) => {}
        }
    }
    let feed = cache.feed.clone().unwrap_or_default();

    let fresh = |cache: &Cache, id: i64| {
        cache.mods.get(&id).is_some_and(|e| {
            now - e.checked_at <= STALE_AFTER
                && feed.files.get(&id).is_none_or(|&t| t <= e.checked_at)
        })
    };
    let specific = |id: i64| pack.get(&id).is_some_and(|p| p.runtime_specific);
    // Runtime-specific pack mods first (their files decide whether an update is offered at
    // all), then mods in the feed, unknown ones, stale ones.
    let mut need: Vec<(u8, i64)> = ids
        .iter()
        .filter(|&&id| !fresh(&cache, id) && !cache.failed.contains_key(&id))
        .map(|&id| {
            let rank = if specific(id) {
                0
            } else if feed.files.contains_key(&id) {
                1
            } else if !cache.mods.contains_key(&id) {
                2
            } else {
                3
            };
            (rank, id)
        })
        .collect();
    need.sort_by_key(|&(rank, _)| rank);

    cache.lookups.retain(|&t| now - t < 3600 && t <= now);
    let hour_left = budget.per_hour.saturating_sub(cache.lookups.len());
    let allowed = budget.per_run.min(hour_left);
    // A few look-ups stay for the files of runtime-specific pack mods (see the files phase).
    let reserve = if opts.runtime.is_some() {
        pack.values()
            .filter(|p| p.runtime_specific)
            .count()
            .min(FILES_RESERVE)
    } else {
        0
    };
    let versions_allowed = allowed.saturating_sub(reserve);
    let mut looked_up = 0;
    let mut learnt = 0;
    if stopped.is_none() {
        for &(_, id) in &need {
            if looked_up >= versions_allowed {
                stopped = Some(if hour_left <= budget.per_run {
                    Stop::HourBudget
                } else {
                    Stop::RunBudget
                });
                break;
            }
            let rate = source.rate_limits();
            if rate.is_low() {
                let wait = rate.wait_secs(now);
                pause(&mut cache, wait);
                stopped = Some(Stop::LowRate(wait));
                break;
            }
            let fail = |cache: &mut Cache, e: &NexusError| {
                cache.failed.insert(
                    id,
                    Failure {
                        at: now,
                        retry_at: now + FAILED_RETRY_AFTER,
                        reason: e.to_string(),
                    },
                );
            };
            match source.mod_version(id) {
                Ok(version) => {
                    // The files of an unchanged version stay known.
                    let files = cache
                        .mods
                        .get(&id)
                        .and_then(|e| e.files.clone())
                        .filter(|h| version.as_deref() == Some(h.version.as_str()));
                    cache.mods.insert(
                        id,
                        Entry {
                            version,
                            checked_at: now,
                            missing: false,
                            files,
                        },
                    );
                    learnt += 1;
                }
                Err(NexusError::NotFound(_)) => {
                    cache.mods.insert(
                        id,
                        Entry {
                            version: None,
                            checked_at: now,
                            missing: true,
                            files: None,
                        },
                    );
                    learnt += 1;
                }
                Err(NexusError::RateLimited(wait)) => {
                    pause(&mut cache, wait);
                    stopped = Some(Stop::RateLimit(wait));
                    break;
                }
                Err(e) if e.is_auth() => {
                    save(cache_path, &cache);
                    return Err(e);
                }
                Err(e @ (NexusError::Offline | NexusError::Timeout)) => {
                    // The connection, not this mod: nothing is recorded against it.
                    if learnt == 0 {
                        save(cache_path, &cache);
                        return Err(e);
                    }
                    stopped = Some(Stop::Error(e));
                    break;
                }
                Err(e @ NexusError::Server(_)) => {
                    // Nexus itself is in trouble: this mod waits for its retry time (so a mod
                    // that always fails cannot block the next checks), the check stops.
                    fail(&mut cache, &e);
                    looked_up += 1;
                    cache.lookups.push(now);
                    stopped = Some(Stop::Error(e));
                    break;
                }
                Err(e) => {
                    // 403, 410, another status, an unreadable answer: only this mod.
                    fail(&mut cache, &e);
                }
            }
            looked_up += 1;
            cache.lookups.push(now);
        }
    }

    // The update candidates: (installed mod, version offered, it is the pack's own file).
    let mut candidates: Vec<(&InstalledMod, String, bool)> = Vec::new();
    let mut by_folder: HashMap<String, ()> = HashMap::new();
    for m in &mods {
        if by_folder.insert(m.folder.to_lowercase(), ()).is_some() {
            continue;
        }
        let Some(installed) = m.version.as_deref().filter(|v| !v.trim().is_empty()) else {
            continue;
        };
        let wanted = |v: &str| {
            is_newer(v, installed)
                && !m
                    .ignored_version
                    .as_deref()
                    .is_some_and(|i| i.trim().eq_ignore_ascii_case(v.trim()))
        };
        // 1. Older than the pack's file for this game version: that file (known locally).
        if let Some(p) = pack.get(&m.mod_id).and_then(|p| p.version.as_deref())
            && wanted(p)
        {
            candidates.push((*m, p.trim().to_string(), true));
            continue;
        }
        // 2. A newer version on Nexus (decided below for pack mods).
        if fresh(&cache, m.mod_id)
            && let Some(latest) = cache.mods.get(&m.mod_id).and_then(|e| e.version.clone())
            && wanted(&latest)
        {
            candidates.push((*m, latest, false));
        }
    }

    // The newest files of each Nexus update, for the game version warning (runtime-specific
    // pack mods first: without their files such a mod is not offered at all): within the same
    // budget plus the reserve kept for them, also after the version look-ups stopped on the
    // budget. Only files that were really read are kept: a failed read is tried again by a
    // later check; the connection or the rate limit stops this part only.
    let budget_stop = matches!(stopped, None | Some(Stop::RunBudget | Stop::HourBudget));
    if opts.runtime.is_some() && budget_stop {
        let mut order: Vec<&(&InstalledMod, String, bool)> =
            candidates.iter().filter(|c| !c.2).collect();
        order.sort_by_key(|c| !specific(c.0.mod_id));
        let mut asked: Vec<i64> = Vec::new();
        for (m, latest, _) in order {
            let id = m.mod_id;
            let known = cache
                .mods
                .get(&id)
                .and_then(|e| e.files.as_ref())
                .is_some_and(|h| &h.version == latest);
            if known || asked.contains(&id) {
                continue;
            }
            if looked_up >= allowed || source.rate_limits().is_low() {
                break;
            }
            asked.push(id);
            let files = match source.latest_files(id, latest) {
                Ok(f) => Some(f),
                Err(NexusError::RateLimited(wait)) => {
                    pause(&mut cache, wait);
                    break;
                }
                Err(e) if e.is_auth() || e.is_network() => break,
                // Not read (403, 404, an unreadable answer): nothing is kept, a later check
                // asks again.
                Err(_) => None,
            };
            looked_up += 1;
            cache.lookups.push(now);
            if let Some(files) = files
                && let Some(e) = cache.mods.get_mut(&id)
            {
                e.files = Some(FilesHint {
                    version: latest.clone(),
                    files,
                });
            }
        }
    }
    save(cache_path, &cache);

    let mut updates = Vec::new();
    for (m, latest, pack_file) in candidates {
        let warning = match &opts.runtime {
            // The pack's own file for this game version: safe.
            _ if pack_file => None,
            Some(rt) => {
                let files = cache
                    .mods
                    .get(&m.mod_id)
                    .and_then(|e| e.files.as_ref())
                    .filter(|h| h.version == latest);
                let other = files.and_then(|h| other_runtime_warning(&latest, &h.files, rt));
                if specific(m.mod_id) {
                    // A runtime-bound mod: never offered before its newest files were read.
                    let Some(h) = files else {
                        continue;
                    };
                    let archived = pack.get(&m.mod_id).is_some_and(|p| p.archived);
                    if names_runtime(&h.files, rt) {
                        // The newest files name this game version: a plain update.
                        None
                    } else if other.is_some() || archived {
                        // For another game, or the pack's file for this game is archived (the
                        // mod has moved on to newer game versions): no update.
                        continue;
                    } else {
                        Some(newer_than_pack_warning(&latest, rt))
                    }
                } else {
                    other
                }
            }
            None => None,
        };
        updates.push(ModUpdate {
            mod_id: m.mod_id,
            mod_name: m.folder.clone(),
            installed: m.version.clone().filter(|v| !v.trim().is_empty()),
            latest: Some(latest),
            url: mod_page_url(m.mod_id, false),
            warning,
        });
    }
    updates.sort_by_key(|a| a.mod_name.to_lowercase());
    let known = ids.iter().filter(|&&id| fresh(&cache, id)).count();
    let skipped = ids
        .iter()
        .filter(|&&id| !fresh(&cache, id) && cache.failed.contains_key(&id))
        .count();
    Ok(UpdateReport {
        updates,
        total: ids.len(),
        known,
        looked_up,
        pending: ids.len() - known,
        skipped,
        stopped: if known == ids.len() { None } else { stopped },
    })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    struct Fake {
        versions: HashMap<i64, &'static str>,
        feed: Vec<UpdatedMod>,
        calls: RefCell<Vec<i64>>,
        feed_calls: Cell<u32>,
        rate: Cell<RateLimits>,
        fail_after: Option<usize>,
        /// Mods that answer with an error.
        errors: RefCell<HashMap<i64, NexusError>>,
        /// The feed answers with this error.
        feed_error: Option<NexusError>,
        /// Newest files per mod (none: an empty list).
        files: RefCell<HashMap<i64, Vec<FileText>>>,
        file_calls: RefCell<Vec<(i64, String)>>,
        /// Mods whose files list answers with an error.
        files_errors: RefCell<HashMap<i64, NexusError>>,
    }

    impl UpdateSource for Fake {
        fn latest_files(&self, id: i64, version: &str) -> Result<Vec<FileText>> {
            self.file_calls.borrow_mut().push((id, version.to_string()));
            if let Some(e) = self.files_errors.borrow().get(&id) {
                return Err(e.clone());
            }
            Ok(self.files.borrow().get(&id).cloned().unwrap_or_default())
        }
        fn updated(&self, _: &str) -> Result<Vec<UpdatedMod>> {
            self.feed_calls.set(self.feed_calls.get() + 1);
            match &self.feed_error {
                Some(e) => Err(e.clone()),
                None => Ok(self.feed.clone()),
            }
        }
        fn mod_version(&self, id: i64) -> Result<Option<String>> {
            if self.fail_after.is_some_and(|n| self.calls.borrow().len() >= n) {
                return Err(NexusError::RateLimited(Some(600)));
            }
            self.calls.borrow_mut().push(id);
            if let Some(e) = self.errors.borrow().get(&id) {
                return Err(e.clone());
            }
            match self.versions.get(&id) {
                Some(v) => Ok(Some(v.to_string())),
                None => Err(NexusError::NotFound(format!("мод {id}"))),
            }
        }
        fn rate_limits(&self) -> RateLimits {
            self.rate.get()
        }
    }

    fn fake(n: i64) -> Fake {
        Fake {
            versions: (1..=n).map(|i| (i, "2.0")).collect(),
            feed: Vec::new(),
            calls: RefCell::new(Vec::new()),
            feed_calls: Cell::new(0),
            rate: Cell::new(RateLimits::default()),
            fail_after: None,
            errors: RefCell::new(HashMap::new()),
            feed_error: None,
            files: RefCell::new(HashMap::new()),
            file_calls: RefCell::new(Vec::new()),
            files_errors: RefCell::new(HashMap::new()),
        }
    }

    fn named(name: &str, version: &str) -> FileText {
        FileText {
            version: Some(version.into()),
            name: name.into(),
            file_name: format!("{name}.7z"),
            description: String::new(),
        }
    }

    #[test]
    fn newest_files_are_the_current_files_of_the_version() {
        let raw = |id: i64, name: &str, version: &str, cat: i64, at: i64| RawFile {
            file_id: id,
            name: Some(name.into()),
            version: Some(version.into()),
            category_id: Some(cat),
            uploaded_timestamp: Some(at),
            description: Some("[b]For[/b] runtime 1.7.104".into()),
            file_name: Some(format!("{name}.7z")),
            ..Default::default()
        };
        // SKSE as on Nexus: 2.3.1 Steam (main) and an archived 2.3.1, GOG 2.2.6 (main).
        let files = [
            raw(795963, "Skyrim Script Extender (SKSE64) Steam", "2.3.1", 7, 30),
            raw(795992, "Skyrim Script Extender (SKSE64) Steam", "2.3.1", 1, 40),
            raw(470991, "Skyrim Script Extender (SKSE64) GOG", "2.2.6", 1, 20),
            raw(792256, "Skyrim Script Extender (SKSE64) Steam", "2.2.8", 4, 25),
        ];
        let got = newest_files(&files, "2.3.1");
        assert_eq!(got.len(), 1, "the archived copy is not current: {got:?}");
        assert_eq!(got[0].name, "Skyrim Script Extender (SKSE64) Steam");
        assert_eq!(got[0].description, "For runtime 1.7.104", "markup stripped");
        // `v2.3.1` / `2.3.1.0` count as the same version.
        let mut v = files.clone();
        v[1].version = Some("v2.3.1".into());
        assert_eq!(newest_files(&v, "2.3.1.0").len(), 1);
        // No file has the mod's version: the newest current upload.
        let got = newest_files(&files, "2.4");
        assert_eq!(got.iter().map(|f| f.version.as_deref()).collect::<Vec<_>>(), [Some("2.3.1")]);
        assert!(newest_files(&[], "1").is_empty());
    }

    fn rt1170() -> GameRuntime {
        GameRuntime {
            version: [1, 6, 1170],
            label: "1.6.1170".into(),
        }
    }

    fn installed_as(list: &[(i64, &str)]) -> Vec<InstalledMod> {
        list.iter()
            .map(|&(id, v)| InstalledMod {
                folder: format!("Mod {id}"),
                mod_id: id,
                version: Some(v.into()),
                ..Default::default()
            })
            .collect()
    }

    fn rows(r: &UpdateReport) -> Vec<(i64, Option<&str>, Option<&str>)> {
        r.updates
            .iter()
            .map(|u| (u.mod_id, u.latest.as_deref(), u.warning.as_deref()))
            .collect()
    }

    #[test]
    fn game_version_warnings_for_other_mods() {
        let path = tmp("warnings");
        let mut src = fake(6);
        src.versions = HashMap::from([(4, "7.0.21"), (5, "2.0"), (6, "3.0")]);
        // The newest file of mod 4 is only for 1.7.99; mod 5 has a file for every game.
        src.files.borrow_mut().insert(4, vec![named("Engine Fixes 7.0.21 beta for Skyrim AE 1.7.99", "7.0.21")]);
        src.files.borrow_mut().insert(5, vec![named("Mod 2.0 for 1.7.104", "2.0"), named("Mod 2.0 for 1.6.1170", "2.0")]);
        let mods = installed_as(&[(4, "7.0.20"), (5, "1.0"), (6, "3.0")]);
        let opts = CheckOptions {
            runtime: Some(rt1170()),
            pack: BTreeMap::new(),
        };
        let r = check_with(&src, &path, &mods, NOW, Budget::default(), &opts).unwrap();
        assert_eq!(
            rows(&r),
            [
                (4, Some("7.0.21"), Some("7.0.21, похоже, только для Skyrim 1.7 — у вас 1.6.1170")),
                (5, Some("2.0"), None),
            ]
        );
        assert_eq!(*src.calls.borrow(), [4, 5, 6]);
        assert_eq!(*src.file_calls.borrow(), [(4, "7.0.21".to_string()), (5, "2.0".to_string())]);
        assert_eq!((r.total, r.known, r.pending, r.looked_up), (3, 3, 0, 5));
        // Serialised for the UI with `warning`.
        let json = serde_json::to_value(&r.updates[0]).unwrap();
        assert_eq!(json["warning"], "7.0.21, похоже, только для Skyrim 1.7 — у вас 1.6.1170");
        assert_eq!(serde_json::to_value(&r.updates[1]).unwrap()["warning"], serde_json::Value::Null);
        // Again: everything from the cache (versions and files), same answer.
        let again = check_with(&src, &path, &mods, NOW + 60, Budget::default(), &opts).unwrap();
        assert_eq!(again.updates, r.updates);
        assert_eq!((src.calls.borrow().len(), src.file_calls.borrow().len()), (3, 2));
        // Without the game version (plain `check`): no warnings, no files asked.
        let plain = check(&src, &path, &mods, NOW + 120, Budget::default()).unwrap();
        assert!(plain.updates.iter().all(|u| u.warning.is_none()));
        assert_eq!(src.file_calls.borrow().len(), 2);
        // On 1.7.104 the same cached files give no warning.
        let on17 = CheckOptions {
            runtime: Some(GameRuntime { version: [1, 7, 104], label: "1.7.104".into() }),
            pack: BTreeMap::new(),
        };
        let r17 = check_with(&src, &path, &mods, NOW + 180, Budget::default(), &on17).unwrap();
        assert!(r17.updates.iter().all(|u| u.warning.is_none()), "{:?}", r17.updates);
        // A new Nexus version (a build for every game version now): its files are read again.
        src.versions.insert(4, "7.0.22");
        src.files.borrow_mut().insert(4, vec![named("Engine Fixes 7.0.22", "7.0.22")]);
        let mut c = load(&path);
        c.mods.get_mut(&4).unwrap().checked_at = NOW - STALE_AFTER - 1;
        save(&path, &c);
        let r = check_with(&src, &path, &mods, NOW + 240, Budget::default(), &opts).unwrap();
        assert_eq!(src.file_calls.borrow().last(), Some(&(4, "7.0.22".to_string())));
        let ef = r.updates.iter().find(|u| u.mod_id == 4).unwrap();
        assert_eq!((ef.latest.as_deref(), ef.warning.as_deref()), (Some("7.0.22"), None));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn starter_pack_mods_are_looked_up_and_decided_by_their_files() {
        let path = tmp("pack");
        let mut src = fake(1);
        let (spid, skse, papyrusutil, ussep, po3, unknown) = (36869, 30379, 13048, 266, 51073, 77);
        src.versions = HashMap::from([
            (spid, "7.3.4"),
            (skse, "2.3.1"),
            (papyrusutil, "4.8"),
            (ussep, "4.3.9c"),
            (po3, "1.18.0"),
            (unknown, "2.0"),
        ]);
        let files = |id: i64, f: Vec<FileText>| src.files.borrow_mut().insert(id, f);
        files(spid, vec![named("Spell Perk Item Distributor", "7.3.4")]);
        files(
            skse,
            vec![FileText {
                version: Some("2.3.1".into()),
                name: "Skyrim Script Extender (SKSE64) Steam".into(),
                file_name: "skse64_2_03_01.7z".into(),
                description: "Current Anniversary Edition build 2.3.1 for runtime 1.7.104.".into(),
            }],
        );
        files(papyrusutil, vec![named("PapyrusUtil AE SE - Scripting Utility Functions", "4.8")]);
        files(po3, vec![named("powerofthree's Tweaks for Skyrim 1.7.99+", "1.18.0")]);
        files(unknown, vec![named("Some Pack Mod", "2.0")]);
        let pin = |v: Option<&str>, specific: bool| PackPin {
            version: v.map(str::to_string),
            runtime_specific: specific,
            archived: false,
        };
        let opts = CheckOptions {
            runtime: Some(rt1170()),
            pack: BTreeMap::from([
                // The same file for every game version: a normal mod.
                (spid, pin(Some("7.3.3"), false)),
                (po3, pin(Some("1.17.1"), false)),
                // A different file per game version.
                (skse, pin(Some("2.2.8"), true)),
                (papyrusutil, pin(Some("4.6"), true)),
                (ussep, pin(Some("4.3.8a"), true)),
                (unknown, pin(None, true)),
            ]),
        };
        let mods = installed_as(&[
            (spid, "7.3.3"),
            (skse, "2.2.8"),
            (papyrusutil, "4.6"),
            (ussep, "4.3.6c"),
            (po3, "1.17.1"),
            (unknown, "1.0"),
        ]);
        let r = check_with(&src, &path, &mods, NOW, Budget::default(), &opts).unwrap();
        let newer = "новее, чем файл набора для вашей версии игры — проверьте, что он для 1.6.1170";
        let got: std::collections::BTreeMap<i64, (Option<String>, Option<String>)> = r
            .updates
            .iter()
            .map(|u| (u.mod_id, (u.latest.clone(), u.warning.clone())))
            .collect();
        let want = |l: &str, w: Option<String>| (Some(l.to_string()), w);
        assert_eq!(got.get(&spid), Some(&want("7.3.4", None)), "SPID 7.3.3 -> 7.3.4 is reported");
        assert_eq!(got.get(&skse), None, "SKSE 2.3.1 is for 1.7.104: no update on 1.6.1170");
        assert_eq!(
            got.get(&papyrusutil),
            Some(&want("4.8", Some(format!("4.8 {newer}")))),
            "runtime-specific, the newest file names no game version"
        );
        assert_eq!(got.get(&ussep), Some(&want("4.3.8a", None)), "below the pack's file: the pack's file");
        assert_eq!(
            got.get(&po3),
            Some(&want("1.18.0", Some("1.18.0, похоже, только для Skyrim 1.7.99+ — у вас 1.6.1170".into())))
        );
        assert_eq!(got.get(&unknown), Some(&want("2.0", Some(format!("2.0 {newer}")))));
        assert_eq!(r.updates.len(), 5);
        // Every pack mod was looked up on Nexus, the runtime-specific ones first, and their
        // newest files before the others'; USSEP needed no files (the pack's file is offered).
        let calls = src.calls.borrow().clone();
        assert_eq!(calls.len(), 6);
        let specific: std::collections::BTreeSet<i64> = [skse, papyrusutil, ussep, unknown].into();
        assert!(calls[..4].iter().all(|id| specific.contains(id)), "{calls:?}");
        let file_calls: Vec<i64> = src.file_calls.borrow().iter().map(|(id, _)| *id).collect();
        assert_eq!(file_calls.len(), 5, "{file_calls:?}");
        assert!(!file_calls.contains(&ussep));
        assert!(file_calls[..3].iter().all(|id| specific.contains(id)), "{file_calls:?}");
        // No game version: no pack rules (plain Nexus versions, no warnings).
        let plain = check_with(&src, &path, &mods, NOW + 60, Budget::default(), &CheckOptions {
            runtime: None,
            pack: opts.pack.clone(),
        })
        .unwrap();
        assert!(plain.updates.iter().all(|u| u.warning.is_none()));
        assert_eq!(
            plain.updates.iter().find(|u| u.mod_id == ussep).and_then(|u| u.latest.as_deref()),
            Some("4.3.9c")
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    fn installed(n: i64) -> Vec<InstalledMod> {
        (1..=n)
            .map(|i| InstalledMod {
                folder: format!("Mod {i:04}"),
                mod_id: i,
                version: Some("1.0".into()),
                ..Default::default()
            })
            .collect()
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("dxmod-upd-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join(CACHE_FILE)
    }

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn a_big_build_is_checked_gradually_and_reported_as_partial() {
        let path = tmp("gradual");
        let src = fake(2990);
        let mods = installed(2990);
        let b = Budget::default();
        let r1 = check(&src, &path, &mods, NOW, b).unwrap();
        assert_eq!((r1.total, r1.looked_up, r1.known, r1.pending), (2990, 100, 100, 2890));
        assert_eq!(r1.stopped, Some(Stop::RunBudget));
        assert_eq!(r1.updates.len(), 100, "every known mod has 2.0 > 1.0");
        // Two more runs in the same hour: the hour budget (200) ends the second one early.
        let r2 = check(&src, &path, &mods, NOW + 60, b).unwrap();
        assert_eq!((r2.looked_up, r2.known), (100, 200));
        let r3 = check(&src, &path, &mods, NOW + 120, b).unwrap();
        assert_eq!(r3.looked_up, 0);
        assert_eq!(r3.stopped, Some(Stop::HourBudget));
        assert_eq!(src.feed_calls.get(), 1, "the feed is cached for 15 minutes");
        // An hour later it goes on with mods it never looked up.
        let r4 = check(&src, &path, &mods, NOW + 3700, b).unwrap();
        assert_eq!((r4.looked_up, r4.known), (100, 300));
        let calls = src.calls.borrow();
        let unique: std::collections::HashSet<_> = calls.iter().collect();
        assert_eq!(unique.len(), calls.len(), "no mod is looked up twice");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn feed_first_seeds_from_mo2_and_low_rate_limits_stop() {
        let path = tmp("feed");
        let mut src = fake(10);
        // Mod 7 got new files after MO2's last look-up.
        src.feed = vec![UpdatedMod {
            mod_id: 7,
            latest_file_update: NOW - 10,
            latest_mod_activity: NOW - 10,
        }];
        let mut mods = installed(10);
        for m in &mut mods {
            m.newest_version = Some("1.0".into());
            m.last_query = crate::text::iso_secs(NOW - 86_400);
        }
        mods[2].ignored_version = Some("2.0".into());
        mods.push(InstalledMod {
            folder: "Other game".into(),
            mod_id: 99,
            game_name: Some("Fallout4".into()),
            ..Default::default()
        });
        let r = check(&src, &path, &mods, NOW, Budget::default()).unwrap();
        assert_eq!(*src.calls.borrow(), [7], "only the mod in the feed is looked up");
        assert_eq!((r.total, r.known, r.pending), (10, 10, 0));
        assert_eq!(r.updates.len(), 1);
        assert_eq!(r.updates[0].mod_id, 7);
        assert_eq!(r.updates[0].latest.as_deref(), Some("2.0"));
        assert!(r.updates[0].url.ends_with("/skyrimspecialedition/mods/7"));

        // Few requests left: nothing is looked up, the report stays partial.
        let path2 = tmp("low");
        let src2 = fake(5);
        src2.rate.set(RateLimits {
            daily_remaining: Some(3),
            hourly_remaining: Some(2),
            ..Default::default()
        });
        let r = check(&src2, &path2, &installed(5), NOW, Budget::default()).unwrap();
        assert_eq!((r.looked_up, r.pending), (0, 5));
        assert_eq!(r.stopped, Some(Stop::LowRate(None)));
        // A 429 in the middle keeps the mods learnt so far.
        let path3 = tmp("429");
        let mut src3 = fake(5);
        src3.fail_after = Some(2);
        let r = check(&src3, &path3, &installed(5), NOW, Budget::default()).unwrap();
        assert_eq!((r.looked_up, r.known), (2, 2));
        assert_eq!(r.stopped, Some(Stop::RateLimit(Some(600))));
        for p in [path, path2, path3] {
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    #[test]
    fn a_mod_that_fails_is_skipped_and_the_check_goes_on() {
        let path = tmp("403");
        let src = fake(6);
        // The FIRST mod of the fixed order answers 403, the fourth one something unreadable.
        src.errors.borrow_mut().insert(1, NexusError::Forbidden("hidden".into()));
        src.errors.borrow_mut().insert(4, NexusError::BadResponse("JSON".into()));
        let mods = installed(6);
        let r = check(&src, &path, &mods, NOW, Budget::default()).unwrap();
        assert_eq!(*src.calls.borrow(), [1, 2, 3, 4, 5, 6], "every mod was asked once");
        assert_eq!((r.total, r.known, r.looked_up, r.pending, r.skipped), (6, 4, 6, 2, 2));
        assert_eq!(r.updates.len(), 4);
        assert_eq!(r.stopped, None, "nothing stopped the check");
        // The next check (same day) does not ask the failed mods again: no stall, no requests.
        let r2 = check(&src, &path, &mods, NOW + 60, Budget::default()).unwrap();
        assert_eq!(src.calls.borrow().len(), 6);
        assert_eq!((r2.known, r2.looked_up, r2.skipped), (4, 0, 2));
        // A day later they are asked again; mod 1 answers now, mod 4 still fails.
        src.errors.borrow_mut().remove(&1);
        let r3 = check(&src, &path, &mods, NOW + FAILED_RETRY_AFTER + 1, Budget::default()).unwrap();
        assert_eq!(src.calls.borrow()[6..], [1, 4]);
        assert_eq!((r3.known, r3.pending, r3.skipped), (5, 1, 1));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());

        // A 5xx records the mod and stops this check; the next check goes past it.
        let path = tmp("5xx");
        let src = fake(4);
        src.errors.borrow_mut().insert(1, NexusError::Server(503));
        let mods = installed(4);
        let r = check(&src, &path, &mods, NOW, Budget::default()).unwrap();
        assert_eq!((r.looked_up, r.known, r.skipped), (1, 0, 1));
        assert_eq!(r.stopped, Some(Stop::Error(NexusError::Server(503))));
        let r = check(&src, &path, &mods, NOW + 60, Budget::default()).unwrap();
        assert_eq!(src.calls.borrow()[1..], [2, 3, 4]);
        assert_eq!((r.known, r.skipped, r.pending), (3, 1, 1));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn only_a_refused_key_or_no_connection_before_any_answer_is_an_error() {
        // A refused key: always an error.
        let path = tmp("auth");
        let src = fake(3);
        src.errors.borrow_mut().insert(2, NexusError::InvalidKey);
        assert_eq!(check(&src, &path, &installed(3), NOW, Budget::default()), Err(NexusError::InvalidKey));
        // No connection on the first look-up: an error, nothing recorded against the mod.
        let path2 = tmp("offline");
        let src2 = fake(3);
        src2.errors.borrow_mut().insert(1, NexusError::Offline);
        assert_eq!(check(&src2, &path2, &installed(3), NOW, Budget::default()), Err(NexusError::Offline));
        src2.errors.borrow_mut().clear();
        let r = check(&src2, &path2, &installed(3), NOW + 60, Budget::default()).unwrap();
        assert_eq!((r.known, r.skipped), (3, 0), "mod 1 is asked again at once");
        // A timeout after something was learnt: a partial report.
        let path3 = tmp("timeout");
        let src3 = fake(3);
        src3.errors.borrow_mut().insert(2, NexusError::Timeout);
        let r = check(&src3, &path3, &installed(3), NOW, Budget::default()).unwrap();
        assert_eq!((r.known, r.skipped), (1, 0));
        assert_eq!(r.stopped, Some(Stop::Error(NexusError::Timeout)));
        // A feed that answers 403: the mods are still checked one by one.
        let path4 = tmp("feed403");
        let mut src4 = fake(2);
        src4.feed_error = Some(NexusError::Forbidden(String::new()));
        let r = check(&src4, &path4, &installed(2), NOW, Budget::default()).unwrap();
        assert_eq!((r.known, r.pending), (2, 0));
        for p in [path, path2, path3, path4] {
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    #[test]
    fn a_429_pauses_the_next_checks_until_the_time_nexus_named() {
        let path = tmp("pause");
        let mut src = fake(5);
        src.fail_after = Some(1);
        let r = check(&src, &path, &installed(5), NOW, Budget::default()).unwrap();
        assert_eq!(r.stopped, Some(Stop::RateLimit(Some(600))));
        assert_eq!(src.calls.borrow().len(), 1);
        // Five minutes later: nothing is asked, the report names the rest of the wait.
        let feed_calls = src.feed_calls.get();
        let r = check(&src, &path, &installed(5), NOW + 300, Budget::default()).unwrap();
        assert_eq!(r.stopped, Some(Stop::RateLimit(Some(300))));
        assert_eq!(r.looked_up, 0);
        assert_eq!(src.feed_calls.get(), feed_calls, "not even the feed");
        // After the pause the check goes on.
        src.fail_after = None;
        let r = check(&src, &path, &installed(5), NOW + 601, Budget::default()).unwrap();
        assert_eq!((r.known, r.pending), (5, 0));
        // Few requests left with a known reset: paused until then.
        let path2 = tmp("lowreset");
        let src2 = fake(3);
        src2.rate.set(RateLimits {
            daily_remaining: Some(0),
            hourly_remaining: Some(5),
            hourly_reset: Some(NOW + 1200),
            ..Default::default()
        });
        let r = check(&src2, &path2, &installed(3), NOW, Budget::default()).unwrap();
        assert_eq!(r.stopped, Some(Stop::LowRate(Some(1200))));
        src2.rate.set(RateLimits::default());
        let r = check(&src2, &path2, &installed(3), NOW + 60, Budget::default()).unwrap();
        assert_eq!(r.stopped, Some(Stop::RateLimit(Some(1140))));
        assert!(src2.calls.borrow().is_empty());
        for p in [path, path2] {
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    fn file(name: &str, file_name: &str, version: &str, description: &str) -> FileText {
        FileText {
            version: Some(version.into()),
            name: name.into(),
            file_name: file_name.into(),
            description: description.into(),
        }
    }

    fn pack_pin(v: &str, archived: bool) -> PackPin {
        PackPin {
            version: Some(v.into()),
            runtime_specific: true,
            archived,
        }
    }

    /// A big build (300 mods with updates): the first check stops on the budget. SKSE 2.2.8 is
    /// the pack's file for 1.6.1170, Nexus has 2.3.1 for 1.7.104: never offered, neither before
    /// its newest files were read nor after.
    #[test]
    fn a_budget_stop_never_offers_a_runtime_specific_mod_unread() {
        const SKSE: i64 = 30379;
        let path = tmp("budget-stop");
        let mut src = fake(300);
        src.versions.insert(SKSE, "2.3.1");
        src.files.borrow_mut().insert(
            SKSE,
            vec![file(
                "Skyrim Script Extender (SKSE64) Steam",
                "skse64_2_03_01.7z",
                "2.3.1",
                "Current Anniversary Edition build 2.3.1 for runtime 1.7.104.",
            )],
        );
        let mut mods = installed(300);
        mods.push(InstalledMod {
            folder: "SKSE64".into(),
            mod_id: SKSE,
            version: Some("2.2.8".into()),
            ..Default::default()
        });
        let opts = CheckOptions {
            runtime: Some(rt1170()),
            pack: BTreeMap::from([(SKSE, pack_pin("2.2.8", false))]),
        };
        let r = check_with(&src, &path, &mods, NOW, Budget::default(), &opts).unwrap();
        assert_eq!(r.stopped, Some(Stop::RunBudget));
        assert_eq!(src.calls.borrow()[0], SKSE, "runtime-specific pack mods are looked up first");
        assert_eq!(src.file_calls.borrow()[0].0, SKSE, "their files come first, from the reserve");
        assert_eq!(r.looked_up, Budget::default().per_run);
        assert!(!r.updates.iter().any(|u| u.mod_id == SKSE), "SKSE 2.3.1 is for 1.7.104");
        assert!(r.updates.len() > 90, "the other updates are listed");

        // The files cannot be read: SKSE is not offered, nothing is cached as read, and the
        // next check asks again.
        let path = tmp("budget-stop-unread");
        let mut src = fake(300);
        src.versions.insert(SKSE, "2.3.2");
        src.files_errors.borrow_mut().insert(SKSE, NexusError::Forbidden(String::new()));
        let r = check_with(&src, &path, &mods, NOW, Budget::default(), &opts).unwrap();
        assert!(!r.updates.iter().any(|u| u.mod_id == SKSE));
        assert!(load(&path).mods[&SKSE].files.is_none(), "a failed read is not kept as read");
        let asked = src.file_calls.borrow().iter().filter(|(id, _)| *id == SKSE).count();
        assert_eq!(asked, 1);
        // Read next time: a file that names no game version and a pack file that is not
        // archived → the update with the fixed warning.
        src.files_errors.borrow_mut().clear();
        src.files
            .borrow_mut()
            .insert(SKSE, vec![file("Skyrim Script Extender (SKSE64) Steam", "skse64_2_03_02.7z", "2.3.2", "")]);
        let r = check_with(&src, &path, &mods, NOW + 60, Budget::default(), &opts).unwrap();
        let skse = r.updates.iter().find(|u| u.mod_id == SKSE).expect("offered once read");
        assert_eq!(
            skse.warning.as_deref(),
            Some("2.3.2 новее, чем файл набора для вашей версии игры — проверьте, что он для 1.6.1170")
        );
        for p in [tmp("budget-stop"), path] {
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    /// The real files: USSEP 4.3.9c (needs 1.7.99+, its archive name and empty description say
    /// nothing) over the pack's archived 4.3.8a for 1.6.1170 is hidden; SKSE with a neutral
    /// newer file over a current pack file gets the warning; a file naming 1.6.1170 is a plain
    /// update.
    #[test]
    fn runtime_specific_pack_updates_by_their_real_files() {
        let path = tmp("real-files");
        let mut src = fake(1);
        let (ussep, skse, pu) = (266, 30379, 13048);
        src.versions = HashMap::from([(ussep, "4.3.9c"), (skse, "2.2.9"), (pu, "4.8")]);
        src.files.borrow_mut().insert(
            ussep,
            vec![file(
                "Unofficial Skyrim Special Edition Patch",
                "Unofficial Skyrim Special Edition Patch 266 4.3.9c 2026-09-05T22-22Z lNkz9LChN.7z",
                "4.3.9c",
                "",
            )],
        );
        src.files.borrow_mut().insert(
            skse,
            vec![file("Skyrim Script Extender (SKSE64) Steam", "skse64_2_02_09.7z", "2.2.9", "")],
        );
        src.files.borrow_mut().insert(
            pu,
            vec![file(
                "PapyrusUtil AE SE - Scripting Utility Functions for 1.6.1170",
                "PapyrusUtil AE SE - Scripting Utility Functions-13048-4-8.zip",
                "4.8",
                "",
            )],
        );
        let opts = CheckOptions {
            runtime: Some(rt1170()),
            pack: BTreeMap::from([
                (ussep, pack_pin("4.3.8a", true)),
                (skse, pack_pin("2.2.8", false)),
                (pu, pack_pin("4.6", false)),
            ]),
        };
        let mods = installed_as(&[(ussep, "4.3.8a"), (skse, "2.2.8"), (pu, "4.6")]);
        let r = check_with(&src, &path, &mods, NOW, Budget::default(), &opts).unwrap();
        assert_eq!(
            rows(&r),
            [
                // A file naming 1.6.1170: a plain update.
                (pu, Some("4.8"), None),
                (skse, Some("2.2.9"), Some("2.2.9 новее, чем файл набора для вашей версии игры — проверьте, что он для 1.6.1170")),
            ]
        );
        assert!(!r.updates.iter().any(|u| u.mod_id == ussep), "USSEP 4.3.9c is hidden");
        // The files were read (and kept): the next check gives the same answer without asking.
        let asked = src.file_calls.borrow().len();
        let again = check_with(&src, &path, &mods, NOW + 60, Budget::default(), &opts).unwrap();
        assert_eq!(again.updates, r.updates);
        assert_eq!(src.file_calls.borrow().len(), asked);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
