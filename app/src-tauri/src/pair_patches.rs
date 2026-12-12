//! «Умные патчи», stage B (`docs\notes\smart-patches-design.md` §2, §5.2; the owner's decision
//! «Только по кнопке»): `findPairPatches` — pair patches on Nexus for ONE mod, on a click, through
//! [`doryx_nexus::pair_patches`] (API v2 only). Nothing is downloaded or installed, nothing is
//! written to the build and there is no timeline event; one line per click goes to the app log.
//!
//! - **Answers:** an id ≤ 0 is refused («У мода нет страницы на Nexus»); every other problem comes
//!   back as state `error` with its Russian note: an id only another game's mods carry in the
//!   build (meta.ini `gameName`; no request leaves), no stored key (no request leaves), Nexus does
//!   not know the id, the rate limits, no connection, a refused key, an incomplete answer,
//!   «Поиск уже идёт» while another click is asking Nexus. Never a partial «found».
//! - **The build** is the CURRENT profile on every call, also for a cached answer (a patch
//!   installed since moves to `installed`): Skyrim SE mods by their Nexus page
//!   ([`crate::nexus::installed_page_id`]: meta.ini `modid`, `installationFile`, `url`);
//!   separators and non-regular mods skipped. SKSE (Nexus
//!   page 30379) is present when `skse64_loader.exe` is in the game folder or an enabled mod's
//!   `Root`.
//! - **Cache** `<dxmod-data>\nexus\pair-patches.json` (schema [`CACHE_VERSION`]): per Nexus id the
//!   raw answer ([`PairRaw`]: no build facts) and its time; fresh 7 days, `refresh` ignores it; a
//!   fresh answer is used only while it covers the build (every requirer is in the build or was
//!   forward-checked — a mod removed since the click was never checked; every build mod a
//!   candidate requires has its Nexus requirer count — one installed since may be a common
//!   dependency such as Address Library); entries older than 60
//!   days dropped on write; written atomically; `error` is never cached. A hit answers
//!   `requests: 0`, `fromCache: true` with the cached `checkedAt`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use doryx_core::{ModEntry, ModKind};
use doryx_nexus::NexusError;
use doryx_nexus::pair_patches::{self as pp, Build, PairPatchSearch, PairRaw, PairStop};
use doryx_nexus::translations::{self as tr, Stop};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::ru_radar::search::{NO_KEY, RATE, RUNNING};
use crate::state::{Core, lock};

/// Cache file inside `<dxmod-data>\nexus`.
pub const CACHE_FILE: &str = "pair-patches.json";
/// Schema of the cache file (another version is ignored; 2 = with the requirer counts).
pub const CACHE_VERSION: u32 = 2;
/// A cached answer is fresh this long.
pub const TTL_SECS: i64 = 7 * 24 * 3600;
/// Older entries are dropped when the cache is written.
pub const KEEP_SECS: i64 = 60 * 24 * 3600;
/// The refusal of an id ≤ 0.
pub const NO_PAGE: &str = "У мода нет страницы на Nexus";

// ------------------------------------------------------------------------------ cache

/// One cached Nexus answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheEntry {
    /// Unix seconds of the Nexus answer.
    pub checked_secs: i64,
    /// The same time as the contract's `checkedAt`.
    pub checked_at: String,
    pub raw: PairRaw,
}

/// `<dxmod-data>\nexus\pair-patches.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairCache {
    pub version: u32,
    pub mods: BTreeMap<i64, CacheEntry>,
}

impl Default for PairCache {
    fn default() -> PairCache {
        PairCache { version: CACHE_VERSION, mods: BTreeMap::new() }
    }
}

impl PairCache {
    /// The cache of a file (empty when missing, unreadable or of another schema).
    pub fn load(path: &Path) -> PairCache {
        std::fs::read(path)
            .ok()
            .and_then(|d| serde_json::from_slice::<PairCache>(&d).ok())
            .filter(|c| c.version == CACHE_VERSION)
            .unwrap_or_default()
    }

    /// Writes the cache atomically (entries older than two months dropped).
    pub fn save(&mut self, path: &Path, now: i64) -> std::io::Result<()> {
        self.mods.retain(|_, e| now - e.checked_secs < KEEP_SECS);
        let data = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        doryx_nexus::fsx::atomic_write(path, &data)
    }

    /// An answer younger than [`TTL_SECS`].
    pub fn fresh(&self, id: i64, now: i64) -> Option<&CacheEntry> {
        self.mods.get(&id).filter(|e| now - e.checked_secs < TTL_SECS && e.checked_secs <= now + 60)
    }

    /// Keeps an answer.
    pub fn put(&mut self, id: i64, raw: PairRaw, now: i64, checked_at: String) {
        self.mods.insert(id, CacheEntry { checked_secs: now, checked_at, raw });
    }
}

// ------------------------------------------------------------------------------ notes

/// `«Nexus: лимит запросов — продолжите позже (через N мин.)»`.
fn rate_note(wait: Option<u64>) -> String {
    match wait {
        Some(secs) => format!("{RATE} (через {} мин.)", doryx_nexus::error::wait_minutes(secs)),
        None => RATE.to_string(),
    }
}

/// The note of a Nexus error (no key: [`NO_KEY`]).
fn error_note(e: &NexusError) -> String {
    match e {
        NexusError::NoKey => NO_KEY.to_string(),
        NexusError::RateLimited(w) => rate_note(*w),
        e => e.to_string(),
    }
}

/// The Russian note of a click without an answer.
pub fn stop_note(id: i64, s: &PairStop) -> String {
    match s {
        PairStop::Unknown => tr::unknown_note(id),
        PairStop::Failed(m) => m.clone(),
        PairStop::Stop(Stop::RateLimit(w) | Stop::LowRate(w)) => rate_note(*w),
        PairStop::Stop(Stop::Budget) => {
            "За одно нажатие не хватило запросов к Nexus — ищите патч с кнопки у второго мода".into()
        }
        PairStop::Stop(Stop::Cancelled) => "Поиск остановлен".into(),
        PairStop::Stop(Stop::Error(e)) => error_note(e),
    }
}

/// The error of an id that only another game's mods carry (never asked, never cached).
pub fn other_game_note(game: &str) -> String {
    format!("Этот мод с Nexus другой игры («{game}») — патчи ищутся только для Skyrim SE")
}

// ------------------------------------------------------------------------------ build

/// The Nexus id of a Skyrim SE mod of the build ([`crate::nexus::installed_page_id`]: `modid`,
/// unless the archive name and the page URL agree on another id; without `modid` the archive's
/// id when no URL contradicts it).
pub fn nexus_id_of(m: &ModEntry) -> Option<i64> {
    crate::nexus::installed_page_id(m)
}

// ------------------------------------------------------------------------------ runtime

/// State of the pair-patch search in the core.
#[derive(Default)]
pub(crate) struct PairPatchRuntime {
    st: Mutex<PairSt>,
}

#[derive(Default)]
struct PairSt {
    /// A click is asking Nexus.
    running: bool,
    /// Loaded on first use.
    cache: Option<PairCache>,
}

/// Clears `running` when the click ends (a panic included).
struct Running<'a>(&'a Mutex<PairSt>);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        lock(self.0).running = false;
    }
}

impl Core {
    fn pair_file(&self) -> PathBuf {
        self.nexus_dir().join(CACHE_FILE)
    }

    /// The loaded cache of the state (loads it once).
    fn pair_cache<'a>(&self, st: &'a mut PairSt) -> &'a mut PairCache {
        st.cache.get_or_insert_with(|| PairCache::load(&self.pair_file()))
    }

    /// The build of the active profile as the classification sees it.
    pub(crate) fn pair_build(&self) -> AppResult<Build> {
        let (mods, game, roots) = self.with_session(|s| {
            let mut mods: HashMap<i64, Vec<(String, bool)>> = HashMap::new();
            let mut roots: Vec<PathBuf> = Vec::new();
            for m in &s.profile.mods {
                if let Some(id) = nexus_id_of(m) {
                    mods.entry(id).or_default().push((m.name.clone(), m.enabled));
                }
                if m.enabled
                    && m.kind == ModKind::Regular
                    && s.quick(&m.name).has_root
                    && let Some(p) = &m.path
                {
                    roots.push(p.join("Root"));
                }
            }
            Ok((mods, s.instance.game.path.clone(), roots))
        })?;
        let skse = std::iter::once(game).chain(roots).any(|d| d.join("skse64_loader.exe").is_file());
        Ok(Build { mods, skse })
    }

    /// The `gameName` of a Nexus id that only mods of another game carry in the profile (their
    /// page id, [`crate::nexus::meta_page_id`]); `None` when a Skyrim SE mod carries it or none does.
    fn pair_other_game(&self, id: i64) -> Option<String> {
        self.with_session(|s| {
            let games: Vec<Option<String>> = s
                .profile
                .mods
                .iter()
                .filter(|m| !m.is_separator)
                .filter_map(|m| m.meta.as_ref())
                .filter(|meta| crate::nexus::meta_page_id(meta) == Some(id))
                .map(|meta| meta.game_name.clone())
                .collect();
            let other = !games.is_empty() && games.iter().all(|g| !crate::nexus::is_skyrim_se(g.as_deref()));
            Ok(other.then(|| games[0].clone().unwrap_or_default().trim().to_string()))
        })
        .ok()
        .flatten()
    }

    /// One log line per click (no names).
    fn pair_logged(&self, r: PairPatchSearch) -> PairPatchSearch {
        self.log(&format!(
            "pair-patches: mod {}, {:?}, {} requests{}, {} candidates, {} installed",
            r.nexus_mod_id,
            r.state,
            r.requests,
            if r.from_cache { " (cache)" } else { "" },
            r.candidates.len(),
            r.installed.len()
        ));
        r
    }

    fn pair_error(&self, id: i64, note: String, requests: u32) -> PairPatchSearch {
        self.pair_logged(PairPatchSearch::error(id, note, doryx_nexus::text::iso_now(), requests))
    }

    /// `findPairPatches`: the click is the consent. The cache (7 days) unless `refresh`; the build
    /// facts from the current profile; problems as state `error`.
    pub fn find_pair_patches(&self, nexus_mod_id: i64, refresh: bool) -> AppResult<PairPatchSearch> {
        let id = nexus_mod_id;
        if id <= 0 {
            return Err(AppError::new(NO_PAGE));
        }
        self.wait_ready();
        let build = match self.pair_build() {
            Ok(b) => b,
            Err(e) => return Ok(self.pair_error(id, e.to_string(), 0)),
        };
        // The search asks Skyrim SE's pages: an id only another game's mods carry is never asked.
        if let Some(game) = self.pair_other_game(id) {
            return Ok(self.pair_error(id, other_game_note(&game), 0));
        }
        let rt = &self.pair_patches;
        if !refresh {
            let now = doryx_nexus::now_secs();
            let hit = {
                let mut st = lock(&rt.st);
                self.pair_cache(&mut st).fresh(id, now).filter(|e| e.raw.covers(&|r| build.has(r))).cloned()
            };
            if let Some(e) = hit {
                return Ok(self.pair_logged(pp::classify(&e.raw, &build, &e.checked_at, 0, true)));
            }
        }
        if !self.nexus_key_stored() {
            return Ok(self.pair_error(id, NO_KEY.into(), 0));
        }
        {
            let mut st = lock(&rt.st);
            if st.running {
                return Ok(self.pair_error(id, RUNNING.into(), 0));
            }
            st.running = true;
        }
        let _running = Running(&rt.st);
        let client = match self.nexus_client_raw() {
            Ok(c) => c,
            Err(e) => return Ok(self.pair_error(id, error_note(&e), 0)),
        };
        let installed: HashSet<i64> = build.mods.keys().copied().collect();
        let end = pp::find(client.as_ref(), id, &installed, tr::RUN_REQUESTS);
        let raw = match end.result {
            Ok(raw) => raw,
            Err(s) => return Ok(self.pair_error(id, stop_note(id, &s), end.requests)),
        };
        let now = doryx_nexus::now_secs();
        let checked_at = doryx_nexus::text::iso_secs(now).unwrap_or_else(doryx_nexus::text::iso_now);
        {
            let mut st = lock(&rt.st);
            let cache = self.pair_cache(&mut st);
            cache.put(id, raw.clone(), now, checked_at.clone());
            if let Err(e) = cache.save(&self.pair_file(), now) {
                self.log(&format!("pair-patches: cache not saved: {e}"));
            }
        }
        Ok(self.pair_logged(pp::classify(&raw, &build, &checked_at, end.requests, false)))
    }

    /// Tests: forget the cache in memory (the next use reads the file again).
    #[cfg(test)]
    pub(crate) fn forget_pair_cache(&self) {
        lock(&self.pair_patches.st).cache = None;
    }

    /// Tests: a click is asking Nexus.
    #[cfg(test)]
    pub(crate) fn pair_running(&self) -> bool {
        lock(&self.pair_patches.st).running
    }
}
