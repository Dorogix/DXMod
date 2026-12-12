//! Nexus Mods in the app (`doryx-nexus`): `getNexusAccount`, `setNexusApiKey`,
//! `forgetNexusApiKey`, the download queue (`listDownloadJobs`, `startNxmDownload`,
//! `downloadNexusFile`, pause / resume / cancel / retry / remove), the mod browser
//! (`getNexusMod`) and `checkModUpdates`.
//!
//! - **Key.** Only in the Windows Credential Manager (generic credential `DXMod/NexusApiKey`;
//!   in debug builds and with the `qa` feature `DXMOD_NEXUS_KEY_TARGET` may name another
//!   `DXMod/NexusApiKey…` target for test copies, a release build ignores it). It is never
//!   written to files, logs or events; a key is stored only after Nexus accepted it.
//! - **Account.** `users/validate` is cached for 5 minutes (30 s after an error); the rate-limit
//!   numbers come from the last API answer.
//! - **Downloads.** One [`DownloadManager`] per app (created on first use, job list in
//!   `<data>\nexus\downloads.json`). Its events go to the UI as `download-jobs` (whole list,
//!   ~4/s) and `downloads-changed` (a finished archive appeared or one was deleted), plus one
//!   summary task `downloads` in `tasks` while files are queued or downloading; it ends with
//!   an `outcome` (done / cancelled / failed by how its files ended, none when one was paused).
//! - **Updates.** `doryx_nexus::updates` with the cache `<data>\nexus\updates-cache.json`, the
//!   mods asked by their Nexus page ([`update_candidates`], not the raw `meta.ini` `modid`); a
//!   partial check (look-up budget, rate limits with the wait Nexus named, mods skipped after
//!   an error) is reported honestly as a notice in `tasks`, a failed one as a `failed` notice.
//!   Starter-pack mods follow the pack rules of `doryx_nexus::updates` (the pack's file for the
//!   build's game version when the installed one is older; a newer Nexus version of a
//!   runtime-specific item only when its files are not clearly for another game, with a
//!   warning); other updates whose newest files name only another game version carry a
//!   Russian `warning`.
//! - `DXMOD_NEXUS_API_BASE` points the client at a loopback test server, in debug builds and
//!   with the `qa` feature only (see `doryx_nexus::client::ClientConfig::from_env`).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use doryx_core::ModKind;
use doryx_nexus::client::{ClientConfig, User};
use doryx_nexus::credentials::{self, KEY_TARGET};
use doryx_nexus::gameversion::GameRuntime;
use doryx_nexus::nxm::{NxmLink, parse_mod_ref};
use doryx_nexus::updates::{self, Budget, InstalledMod, Stop};
use doryx_nexus::{
    ApiKey, DownloadJob, DownloadManager, DownloadState, Enqueue, JobSource, Listener,
    ManagerConfig, ModUpdate, NexusAccount, NexusClient, NexusError, NexusModInfo, ResolveRequest,
    Resolved, Resolver,
};
use serde_json::Value;

use crate::api::TaskOutcome;
use crate::error::{AppError, AppResult};
use crate::events::{EV_DOWNLOAD_JOBS, EV_DOWNLOADS_CHANGED};
use crate::state::{Core, lock};

/// Summary task of the download queue.
pub const TASK_DOWNLOADS: &str = "downloads";
/// The running update check.
pub const TASK_UPDATES: &str = "nexus-updates";
/// Notice after an update check.
pub const TASK_UPDATES_DONE: &str = "nexus-updates-done";
/// Env variable naming another credential target (`DXMod/NexusApiKey…` only).
pub const KEY_TARGET_ENV: &str = "DXMOD_NEXUS_KEY_TARGET";
/// DXMod's Nexus data inside `dxmod-data`.
pub const NEXUS_DIR: &str = "nexus";

const ACCOUNT_TTL: Duration = Duration::from_secs(5 * 60);
const ACCOUNT_ERROR_TTL: Duration = Duration::from_secs(30);
const MOD_TTL: Duration = Duration::from_secs(5 * 60);

impl From<NexusError> for AppError {
    fn from(e: NexusError) -> AppError {
        AppError(e.to_string())
    }
}

struct CachedAccount {
    at: Instant,
    ttl: Duration,
    account: NexusAccount,
    /// The account behind the key (after a network error: the last one Nexus gave).
    user: Option<User>,
    /// The last check could not reach Nexus (no connection, no answer in time, a server error).
    network: bool,
}

/// How the last check of the stored key went (for the fetch plan).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccountCheck {
    /// No key stored.
    NoKey,
    /// The key works.
    Usable,
    /// Nexus could not be reached; `known`: an earlier check gave the account (kept).
    Offline { known: bool },
    /// Nexus answered with an error (a refused key, a limit), or the key could not be read.
    Refused,
}

/// Nexus state of the core.
pub struct NexusRuntime {
    config: Mutex<ClientConfig>,
    key_target: Mutex<String>,
    client: Mutex<Option<Arc<NexusClient>>>,
    account: Mutex<Option<CachedAccount>>,
    manager: OnceLock<Arc<DownloadManager>>,
    mods: Mutex<HashMap<i64, (Instant, NexusModInfo)>>,
    updates: Mutex<()>,
    /// Title of the `downloads` task now shown.
    task_title: Mutex<Option<String>>,
    /// Jobs the shown `downloads` task covered (its outcome when it ends).
    task_jobs: Mutex<HashSet<String>>,
    /// Held while Nexus marks are set or synced (`crate::listedit::marks`): one at a time.
    pub(crate) marks: Mutex<()>,
}

/// The credential target for `env_value` (the value of `DXMOD_NEXUS_KEY_TARGET`): that value
/// when overrides are allowed (debug builds, the `qa` feature) and it names a
/// `DXMod/NexusApiKey…` target, else `DXMod/NexusApiKey` (test builds: a per-process test
/// target, never the real one).
fn key_target_from(env_value: Option<&str>, overrides_allowed: bool, test_build: bool) -> String {
    if let Some(t) = env_value.filter(|_| overrides_allowed) {
        let t = t.trim();
        if t.starts_with(KEY_TARGET) && t.len() <= 128 && !t.chars().any(char::is_control) {
            return t.to_string();
        }
    }
    if test_build {
        format!("{KEY_TARGET}-apptest-{}", std::process::id())
    } else {
        KEY_TARGET.to_string()
    }
}

/// The credential target of this process (see [`key_target_from`]).
fn key_target() -> String {
    // Tests: copies left by cut-short runs go first (once per run).
    #[cfg(test)]
    crate::tests::apptest_keys::sweep_once();
    let env = std::env::var(KEY_TARGET_ENV).ok();
    key_target_from(
        env.as_deref(),
        doryx_nexus::client::env_overrides_allowed(),
        cfg!(test),
    )
}

impl Default for NexusRuntime {
    fn default() -> NexusRuntime {
        NexusRuntime {
            config: Mutex::new(ClientConfig::from_env(env!("CARGO_PKG_VERSION"))),
            key_target: Mutex::new(key_target()),
            client: Mutex::new(None),
            account: Mutex::new(None),
            manager: OnceLock::new(),
            mods: Mutex::new(HashMap::new()),
            updates: Mutex::new(()),
            task_title: Mutex::new(None),
            task_jobs: Mutex::new(HashSet::new()),
            marks: Mutex::new(()),
        }
    }
}

impl NexusRuntime {
    /// The credential target in use.
    pub fn key_target(&self) -> String {
        lock(&self.key_target).clone()
    }

    fn config(&self) -> ClientConfig {
        lock(&self.config).clone()
    }

    /// The API base and version in use (the public requests that send no key: collections).
    pub(crate) fn client_config(&self) -> ClientConfig {
        self.config()
    }

    /// `nexus: API <base>, credential target <target>` for the log (names only, no key).
    pub fn describe(&self) -> String {
        format!(
            "nexus: API {}, credential target {}",
            self.config().api_base,
            self.key_target()
        )
    }

    /// Tests: another API base and credential target (the client is rebuilt).
    #[cfg(test)]
    pub(crate) fn use_test_server(&self, api_base: &str, key_target: &str) {
        lock(&self.config).api_base = api_base.to_string();
        *lock(&self.key_target) = key_target.to_string();
        self.forget_cached();
    }

    /// Test hook: another API base for the same key, the account cache expired but kept (the
    /// next check sees the last known account).
    #[cfg(test)]
    pub(crate) fn retarget_for_test(&self, api_base: &str) {
        lock(&self.config).api_base = api_base.to_string();
        *lock(&self.client) = None;
        if let Some(c) = lock(&self.account).as_mut() {
            c.ttl = Duration::ZERO;
        }
    }

    fn forget_cached(&self) {
        *lock(&self.client) = None;
        *lock(&self.account) = None;
        lock(&self.mods).clear();
    }
}

/// The manager asks the core's current client.
struct AppResolver(Weak<Core>);

impl Resolver for AppResolver {
    fn resolve(&self, req: &ResolveRequest) -> doryx_nexus::Result<Resolved> {
        let core = self
            .0
            .upgrade()
            .ok_or_else(|| NexusError::Message("DXMod закрывается.".into()))?;
        let client = core.nexus_client_raw()?;
        client.resolve(req)
    }
}

/// Manager events → UI events.
struct AppListener(Weak<Core>);

impl Listener for AppListener {
    fn jobs(&self, jobs: &[DownloadJob]) {
        if let Some(core) = self.0.upgrade() {
            core.events.emit(
                EV_DOWNLOAD_JOBS,
                serde_json::to_value(jobs).unwrap_or(Value::Array(Vec::new())),
            );
            core.downloads_task(jobs);
        }
    }

    fn downloads_changed(&self) {
        if let Some(core) = self.0.upgrade() {
            core.events.emit(EV_DOWNLOADS_CHANGED, Value::Null);
        }
    }

    fn log(&self, msg: &str) {
        if let Some(core) = self.0.upgrade() {
            core.log(msg);
        }
    }
}

/// `12,3 МБ`.
pub(crate) fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["Б", "КБ", "МБ", "ГБ"];
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} Б")
    } else {
        format!("{v:.1} {}", UNITS[unit]).replace('.', ",")
    }
}

/// The Nexus page of an installed mod's `meta.ini`, any game
/// ([`doryx_install::archive::layout::installed_nexus_id`]: `modid`, unless the archive name and
/// the page URL agree on another id; without `modid`, the archive's id the URL confirms or, with
/// no URL, of a Nexus download's own name).
pub(crate) fn meta_page_id(meta: &doryx_core::metaini::MetaIni) -> Option<i64> {
    doryx_install::archive::layout::installed_nexus_id(meta.mod_id, meta.installation_file.as_deref(), meta.url.as_deref())
}

/// The Skyrim SE Nexus page of mod `id` (the link `ModRow.url` shows for a mod without its own).
pub(crate) fn sse_page_url(id: i64) -> String {
    format!("https://www.nexusmods.com/skyrimspecialedition/mods/{id}")
}

/// Whether `url` is [`sse_page_url`] of `id` itself: `http://` or `https://`, with `www.` or
/// without, a trailing `/`, any case. A link to a tab or a file of the page is not.
pub(crate) fn is_sse_page_url(url: &str, id: i64) -> bool {
    let l = url.trim().to_ascii_lowercase();
    let rest = l.strip_prefix("https://").or_else(|| l.strip_prefix("http://")).unwrap_or(&l);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    rest.trim_end_matches('/') == format!("nexusmods.com/skyrimspecialedition/mods/{id}")
}

/// [`meta_page_id`] of a Skyrim SE `meta.ini` (`gameName` SkyrimSE or empty); another game's id
/// is none.
pub(crate) fn sse_meta_page_id(meta: &doryx_core::metaini::MetaIni) -> Option<i64> {
    is_skyrim_se(meta.game_name.as_deref()).then(|| meta_page_id(meta)).flatten()
}

/// MO2's own Nexus look-up (`newestVersion`, `lastNexusQuery`) was of another page than the
/// mod's ([`meta_page_id`]): its `modid` was read from the date of an archive name (`modid=10`
/// for page 151441), so what MO2 learnt belongs to another mod.
pub(crate) fn mo2_asked_another_page(meta: &doryx_core::metaini::MetaIni) -> bool {
    meta.mod_id.is_some_and(|m| meta_page_id(meta) != Some(m))
}

/// The Skyrim SE Nexus page of an installed mod (regular mods only; another game's id is none).
pub(crate) fn installed_page_id(m: &doryx_core::ModEntry) -> Option<i64> {
    if m.kind != doryx_core::ModKind::Regular || m.is_separator {
        return None;
    }
    sse_meta_page_id(m.meta.as_ref()?)
}

/// The installed mods the update check asks about: regular mods with a Nexus page
/// ([`meta_page_id`]; the Skyrim SE rule is `doryx_nexus::updates`'). MO2's `newestVersion` /
/// `lastNexusQuery` seed the check only when MO2 asked the same page
/// ([`mo2_asked_another_page`]).
pub(crate) fn update_candidates(mods: &[doryx_core::ModEntry]) -> Vec<InstalledMod> {
    mods.iter()
        .filter(|m| m.kind == ModKind::Regular && !m.is_separator)
        .filter_map(|m| {
            let meta = m.meta.as_ref()?;
            let own = !mo2_asked_another_page(meta);
            Some(InstalledMod {
                folder: m.name.clone(),
                mod_id: meta_page_id(meta)?,
                version: meta.version.clone(),
                ignored_version: meta.ignored_version.clone(),
                game_name: meta.game_name.clone(),
                newest_version: meta.newest_version.clone().filter(|_| own),
                last_query: meta.last_nexus_query.clone().filter(|_| own),
            })
        })
        .collect()
}

pub(crate) fn is_skyrim_se(game: Option<&str>) -> bool {
    match game.map(str::trim) {
        None | Some("") => true,
        Some(g) => {
            g.eq_ignore_ascii_case("SkyrimSE")
                || g.eq_ignore_ascii_case(doryx_nexus::GAME_DOMAIN)
        }
    }
}

impl Core {
    /// `<data>\nexus`.
    pub fn nexus_dir(&self) -> PathBuf {
        self.paths.data_dir.join(NEXUS_DIR)
    }

    fn nexus_key(&self) -> AppResult<Option<ApiKey>> {
        Ok(credentials::load(&self.nexus.key_target())?)
    }

    /// A key is stored in the Credential Manager (read locally, no network).
    pub(crate) fn nexus_key_stored(&self) -> bool {
        matches!(self.nexus_key(), Ok(Some(_)))
    }

    /// The client of the stored key (built once per key).
    pub(crate) fn nexus_client_raw(&self) -> doryx_nexus::Result<Arc<NexusClient>> {
        if let Some(c) = lock(&self.nexus.client).clone() {
            return Ok(c);
        }
        let key = credentials::load(&self.nexus.key_target())?.ok_or(NexusError::NoKey)?;
        let c = Arc::new(NexusClient::new(self.nexus.config(), key));
        *lock(&self.nexus.client) = Some(c.clone());
        Ok(c)
    }

    pub(crate) fn nexus_client(&self) -> AppResult<Arc<NexusClient>> {
        Ok(self.nexus_client_raw()?)
    }

    fn account_of(user: &User, client: &NexusClient) -> NexusAccount {
        let r = client.rate_limits();
        NexusAccount {
            connected: true,
            name: Some(user.name.clone()).filter(|n| !n.is_empty()),
            is_premium: user.is_premium,
            is_supporter: user.is_supporter,
            avatar: user.avatar.clone(),
            daily_remaining: r.daily_remaining,
            hourly_remaining: r.hourly_remaining,
            error: None,
        }
    }

    /// `getNexusAccount`: not connected without a stored key; with one, the account behind it
    /// (or `error` saying why the key does not work right now).
    pub fn get_nexus_account(&self) -> AppResult<NexusAccount> {
        if let Some(c) = lock(&self.nexus.account).as_ref()
            && c.at.elapsed() < c.ttl
        {
            let mut a = c.account.clone();
            if let Some(client) = lock(&self.nexus.client).as_ref() {
                let r = client.rate_limits();
                a.daily_remaining = r.daily_remaining.or(a.daily_remaining);
                a.hourly_remaining = r.hourly_remaining.or(a.hourly_remaining);
            }
            return Ok(a);
        }
        match self.nexus_key() {
            Ok(Some(_)) => {}
            Ok(None) => return Ok(NexusAccount::default()),
            Err(e) => {
                return Ok(NexusAccount {
                    error: Some(e.0),
                    ..NexusAccount::default()
                });
            }
        }
        let client = self.nexus_client()?;
        let (account, user, ttl, network) = match client.validate() {
            Ok(u) => (Self::account_of(&u, &client), Some(u), ACCOUNT_TTL, false),
            // Nexus out of reach says nothing about the key: the last known account is kept
            // (Premium stays Premium), with the error.
            Err(e) if e.is_network() => {
                let last = lock(&self.nexus.account).as_ref().and_then(|c| c.user.clone());
                let mut a = match &last {
                    Some(u) => Self::account_of(u, &client),
                    None => NexusAccount { connected: true, ..NexusAccount::default() },
                };
                a.error = Some(e.to_string());
                (a, last, ACCOUNT_ERROR_TTL, true)
            }
            Err(e) => {
                let r = client.rate_limits();
                (
                    NexusAccount {
                        connected: true,
                        daily_remaining: r.daily_remaining,
                        hourly_remaining: r.hourly_remaining,
                        error: Some(e.to_string()),
                        ..NexusAccount::default()
                    },
                    None,
                    ACCOUNT_ERROR_TTL,
                    false,
                )
            }
        };
        *lock(&self.nexus.account) = Some(CachedAccount {
            at: Instant::now(),
            ttl,
            account: account.clone(),
            user,
            network,
        });
        Ok(account)
    }

    /// [`Core::get_nexus_account`] and how its check went: no key, usable, Nexus out of reach
    /// (with or without a last known account), refused.
    pub(crate) fn nexus_account_check(&self) -> (NexusAccount, AccountCheck) {
        let account = self.get_nexus_account().unwrap_or_default();
        let check = if !account.connected {
            if account.error.is_some() { AccountCheck::Refused } else { AccountCheck::NoKey }
        } else if account.error.is_none() {
            AccountCheck::Usable
        } else {
            match lock(&self.nexus.account).as_ref() {
                Some(c) if c.network => AccountCheck::Offline { known: c.user.is_some() },
                _ => AccountCheck::Refused,
            }
        };
        (account, check)
    }

    /// Premium or not, as the last account check of this session found it (`None`: no check gave
    /// an account yet). Never asks Nexus.
    pub(crate) fn nexus_premium_known(&self) -> Option<bool> {
        lock(&self.nexus.account)
            .as_ref()
            .and_then(|c| c.user.as_ref())
            .map(|u| u.is_premium)
    }

    /// The connected account's Nexus user id, when known.
    fn nexus_user_id(&self) -> Option<i64> {
        let _ = self.get_nexus_account();
        lock(&self.nexus.account)
            .as_ref()
            .and_then(|c| c.user.as_ref())
            .map(|u| u.user_id)
    }

    /// `setNexusApiKey`: checks the key with Nexus, then stores it in the Credential Manager.
    /// A refused key is not stored; error texts never contain the key.
    pub fn set_nexus_api_key(&self, key: &str) -> AppResult<NexusAccount> {
        let key = ApiKey::parse(key)?;
        let client = NexusClient::new(self.nexus.config(), key.clone());
        let user = client.validate()?;
        credentials::store(&self.nexus.key_target(), &key)?;
        let client = Arc::new(client);
        let account = Self::account_of(&user, &client);
        self.nexus.forget_cached();
        *lock(&self.nexus.client) = Some(client);
        *lock(&self.nexus.account) = Some(CachedAccount {
            at: Instant::now(),
            ttl: ACCOUNT_TTL,
            account: account.clone(),
            user: Some(user),
            network: false,
        });
        self.log(&format!(
            "nexus: API key stored in the Credential Manager (premium={})",
            account.is_premium
        ));
        Ok(account)
    }

    /// `forgetNexusApiKey`: removes the key from the Credential Manager.
    pub fn forget_nexus_api_key(&self) -> AppResult<()> {
        credentials::delete(&self.nexus.key_target())?;
        self.nexus.forget_cached();
        self.log("nexus: API key removed from the Credential Manager");
        Ok(())
    }

    /// The download queue (created on first use).
    pub fn nexus_downloads(self: &Arc<Self>) -> Arc<DownloadManager> {
        self.nexus
            .manager
            .get_or_init(|| {
                let weak = Arc::downgrade(self);
                let ua = self.nexus.config().user_agent();
                DownloadManager::new(
                    ManagerConfig::new(self.nexus_dir(), ua),
                    Arc::new(AppResolver(weak.clone())),
                    Arc::new(AppListener(weak)),
                )
            })
            .clone()
    }

    /// An install from `archive` finished: its finished download jobs read `installed` from its
    /// `.meta` again and the queue is announced (only when the queue exists: one created later
    /// reads it while loading).
    pub(crate) fn download_installed_changed(&self, archive: &std::path::Path) {
        if let Some(m) = self.nexus.manager.get() {
            m.refresh_installed(archive);
        }
    }

    /// The summary task `downloads`: shown while files are queued or downloading.
    fn downloads_task(&self, jobs: &[DownloadJob]) {
        let active: Vec<&DownloadJob> = jobs
            .iter()
            .filter(|j| matches!(j.state, DownloadState::Queued | DownloadState::Downloading))
            .collect();
        let mut shown = lock(&self.nexus.task_title);
        let mut seen = lock(&self.nexus.task_jobs);
        if active.is_empty() {
            if shown.take().is_some() {
                // How the files of this summary ended (a paused or removed one: no outcome),
                // with a detail that says so (never the last «x из y · speed»).
                let ended: Vec<&DownloadJob> =
                    jobs.iter().filter(|j| seen.contains(&j.id)).collect();
                match downloads_end(&ended) {
                    Some((o, detail)) => self.events.task_end(TASK_DOWNLOADS, o, detail),
                    None => self.events.task_finish(TASK_DOWNLOADS),
                }
            }
            seen.clear();
            return;
        }
        seen.extend(active.iter().map(|j| j.id.clone()));
        let title = match active.as_slice() {
            [one] => format!(
                "Загрузка {}",
                one.mod_name
                    .as_deref()
                    .filter(|n| !n.is_empty())
                    .unwrap_or(if one.file_name.is_empty() { "с Nexus" } else { &one.file_name })
            ),
            many => format!(
                "Загрузки с Nexus: {}",
                crate::ru::count(many.len(), ["файл", "файла", "файлов"])
            ),
        };
        let done: u64 = active.iter().map(|j| j.done_bytes).sum();
        let total: Option<u64> = active.iter().map(|j| j.size_bytes).sum();
        let speed: f64 = active.iter().filter_map(|j| j.speed_bps).sum();
        let mut detail = match total {
            Some(t) => format!("{} из {}", size_text(done), size_text(t)),
            None => size_text(done),
        };
        if speed > 0.0 {
            detail.push_str(&format!(" · {}/с", size_text(speed as u64)));
        }
        let progress = total.filter(|&t| t > 0).map(|t| done as f64 / t as f64);
        if shown.as_deref() != Some(title.as_str()) {
            self.events.task_start(TASK_DOWNLOADS, &title, Some(detail.clone()));
            *shown = Some(title);
        }
        self.events.task_progress(TASK_DOWNLOADS, progress, Some(detail));
    }

    /// `listDownloadJobs`.
    pub fn list_download_jobs(self: &Arc<Self>) -> Vec<DownloadJob> {
        self.nexus_downloads().list()
    }

    /// Downloads folder of the open instance, or a Russian error.
    fn nexus_downloads_dir(&self) -> AppResult<PathBuf> {
        self.downloads_dir().ok_or_else(|| {
            AppError::new(
                "Сборка MO2 не открыта: загрузкам с Nexus нужна её папка downloads. Откройте \
                 сборку и повторите.",
            )
        })
    }

    /// `startNxmDownload` (also the nxm:// links of the OS integration): checks the link (game,
    /// expiry, account), then queues it. Downloads go to the open instance's downloads folder.
    pub fn start_nxm_download(self: &Arc<Core>, url: &str) -> AppResult<DownloadJob> {
        self.wait_ready();
        let link = NxmLink::parse(url, doryx_nexus::now_secs())?;
        let dir = self.nexus_downloads_dir()?;
        if self.nexus_key()?.is_none() {
            return Err(NexusError::NoKey.into());
        }
        if let (Some(from_link), Some(ours)) =
            (link.key.as_ref().and_then(|k| k.user_id), self.nexus_user_id())
            && from_link != ours
        {
            return Err(NexusError::OtherAccount.into());
        }
        let job = self.nexus_downloads().enqueue(Enqueue {
            source: JobSource::Nxm,
            mod_id: link.mod_id,
            file_id: link.file_id,
            nxm: link.key,
            dir,
        })?;
        self.log(&format!(
            "nexus: nxm download queued: mod {} file {} (job {})",
            link.mod_id, link.file_id, job.id
        ));
        Ok(job)
    }

    /// `downloadNexusFile`: Premium accounts only (a free account gets the Premium text).
    pub fn download_nexus_file(self: &Arc<Core>, mod_id: i64, file_id: i64) -> AppResult<DownloadJob> {
        self.wait_ready();
        let dir = self.nexus_downloads_dir()?;
        let account = self.get_nexus_account()?;
        if !account.connected {
            return Err(NexusError::NoKey.into());
        }
        if let Some(e) = account.error {
            return Err(AppError::new(e));
        }
        if !account.is_premium {
            return Err(NexusError::PremiumOnly.into());
        }
        let job = self.nexus_downloads().enqueue(Enqueue {
            source: JobSource::Premium,
            mod_id,
            file_id,
            nxm: None,
            dir,
        })?;
        self.log(&format!(
            "nexus: premium download queued: mod {mod_id} file {file_id} (job {})",
            job.id
        ));
        Ok(job)
    }

    pub fn pause_download(self: &Arc<Core>, id: &str) -> AppResult<()> {
        Ok(self.nexus_downloads().pause(id)?)
    }

    pub fn resume_download(self: &Arc<Core>, id: &str) -> AppResult<()> {
        Ok(self.nexus_downloads().resume(id)?)
    }

    pub fn cancel_download(self: &Arc<Core>, id: &str) -> AppResult<()> {
        Ok(self.nexus_downloads().cancel(id)?)
    }

    pub fn retry_download(self: &Arc<Core>, id: &str) -> AppResult<()> {
        Ok(self.nexus_downloads().retry(id)?)
    }

    pub fn remove_download_job(self: &Arc<Core>, id: &str, delete_file: bool) -> AppResult<()> {
        Ok(self.nexus_downloads().remove(id, delete_file)?)
    }

    /// Mod folders of the build installed from Nexus mod `mod_id` ([`installed_page_id`]).
    fn installed_from(&self, mod_id: i64) -> Vec<String> {
        self.with_session(|s| {
            Ok(s.profile
                .mods
                .iter()
                .filter(|m| installed_page_id(m) == Some(mod_id))
                .map(|m| m.name.clone())
                .collect())
        })
        .unwrap_or_default()
    }

    /// `getNexusMod`: a mod id, a nexusmods.com mod URL or an nxm link (cached 5 minutes).
    pub fn get_nexus_mod(&self, input: &str) -> AppResult<NexusModInfo> {
        let mod_id = parse_mod_ref(input)?;
        let cached = lock(&self.nexus.mods)
            .get(&mod_id)
            .filter(|(at, _)| at.elapsed() < MOD_TTL)
            .map(|(_, info)| info.clone());
        let mut info = match cached {
            Some(i) => i,
            None => {
                let info = self.nexus_client()?.mod_with_files(mod_id)?;
                lock(&self.nexus.mods).insert(mod_id, (Instant::now(), info.clone()));
                info
            }
        };
        info.installed_as = self.installed_from(mod_id);
        Ok(info)
    }

    /// `checkModUpdates` (see `doryx_nexus::updates`): installed mods with a newer version on
    /// Nexus, as far as they are known. A partial check is announced in `tasks`.
    pub fn check_mod_updates(self: &Arc<Core>) -> AppResult<Vec<ModUpdate>> {
        self.wait_ready();
        let _one = match self.nexus.updates.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                return Err(AppError::new("Проверка обновлений уже идёт."));
            }
        };
        let installed: Vec<InstalledMod> =
            self.with_session(|s| Ok(update_candidates(&s.profile.mods)))?;
        let client = self.nexus_client()?;
        let checked = {
            // The running task just disappears; the notice below says how the check ended.
            let _task = self.events.task(TASK_UPDATES, "Проверка обновлений Nexus");
            let opts = self.update_options(&installed);
            updates::check_with(
                client.as_ref(),
                &self.nexus_dir().join(updates::CACHE_FILE),
                &installed,
                doryx_nexus::now_secs(),
                Budget::default(),
                &opts,
            )
        };
        let report = match checked {
            Ok(r) => r,
            Err(e) => {
                self.log(&format!("nexus: update check failed: {e}"));
                self.announce_done(
                    TASK_UPDATES_DONE,
                    "Обновления не проверены",
                    Some(e.to_string()),
                    TaskOutcome::Failed,
                );
                return Err(e.into());
            }
        };
        self.log(&format!(
            "nexus: update check: {} mods, {} known, {} looked up, {} pending ({} skipped after an error), {} updates, stop={:?}",
            report.total,
            report.known,
            report.looked_up,
            report.pending,
            report.skipped,
            report.updates.len(),
            report.stopped
        ));
        let found = crate::ru::count(report.updates.len(), ["обновление", "обновления", "обновлений"]);
        let (title, detail) = update_notice(&report, &found);
        // Interrupted by an error after something was learnt: a partial check, not «Готово».
        let outcome = if matches!(report.stopped, Some(Stop::Error(_))) {
            TaskOutcome::Failed
        } else {
            TaskOutcome::Done
        };
        self.announce_done(TASK_UPDATES_DONE, &title, Some(detail), outcome);
        Ok(report.updates)
    }

    /// The build's game version (for the warnings) and the installed starter-pack mods: the
    /// version of the pack's file for it and whether the item is runtime-specific (see
    /// `doryx_nexus::updates` for the rules). Nothing of either when the game version is
    /// unknown.
    fn update_options(&self, installed: &[InstalledMod]) -> updates::CheckOptions {
        let Ok(rt) = self.detected_runtime() else {
            return updates::CheckOptions::default();
        };
        let Some(game) = crate::starter::game_rt(rt.key) else {
            return updates::CheckOptions::default();
        };
        let ids: HashSet<i64> = installed
            .iter()
            .filter(|m| m.mod_id > 0 && is_skyrim_se(m.game_name.as_deref()))
            .map(|m| m.mod_id)
            .collect();
        let pack = self.pack_latest_versions(rt.key, &ids, true);
        self.log(&format!(
            "nexus: update check on {}: starter-pack mods {:?}",
            rt.key, pack
        ));
        updates::CheckOptions {
            runtime: Some(GameRuntime {
                version: game.v,
                label: crate::starter::runtime_label(rt.key),
            }),
            pack,
        }
    }
}

/// The outcome and final detail of the `downloads` summary over the jobs it covered: failed
/// (the error, «Не скачано: N файлов. …» for several), cancelled, or done («161,0 МБ», «2 файла
/// · 163,6 МБ»); `None` while one of them is paused (or none is left).
fn downloads_end(jobs: &[&DownloadJob]) -> Option<(TaskOutcome, Option<String>)> {
    let failed: Vec<&&DownloadJob> = jobs
        .iter()
        .filter(|j| j.state == DownloadState::Failed)
        .collect();
    if let Some(first) = failed.first() {
        let error = first
            .error
            .clone()
            .unwrap_or_else(|| "Загрузка не удалась.".to_string());
        let detail = if failed.len() == 1 {
            error
        } else {
            format!(
                "Не скачано: {}. {error}",
                crate::ru::count(failed.len(), ["файл", "файла", "файлов"])
            )
        };
        return Some((TaskOutcome::Failed, Some(detail)));
    }
    if jobs.iter().any(|j| j.state == DownloadState::Canceled) {
        return Some((TaskOutcome::Cancelled, Some("Загрузка отменена".to_string())));
    }
    if jobs.is_empty() || jobs.iter().any(|j| j.state != DownloadState::Done) {
        return None;
    }
    let bytes: u64 = jobs
        .iter()
        .map(|j| j.size_bytes.unwrap_or(j.done_bytes))
        .sum();
    let detail = match jobs.len() {
        1 => size_text(bytes),
        n => format!(
            "{} · {}",
            crate::ru::count(n, ["файл", "файла", "файлов"]),
            size_text(bytes)
        ),
    };
    Some((TaskOutcome::Done, Some(detail)))
}

/// Title and text of the notice after an update check (`found`: «N обновлений»).
fn update_notice(report: &updates::UpdateReport, found: &str) -> (String, String) {
    let skipped = if report.skipped > 0 {
        format!(
            " Пропущено из-за ошибок Nexus: {} — DXMod спросит о {} снова через сутки.",
            crate::ru::count(report.skipped, ["мод", "мода", "модов"]),
            if report.skipped == 1 { "нём" } else { "них" }
        )
    } else {
        String::new()
    };
    if report.pending == 0 {
        (
            "Обновления проверены".to_string(),
            format!(
                "Проверены все {} с Nexus, найдено: {found}.",
                crate::ru::count(report.total, ["мод", "мода", "модов"])
            ),
        )
    } else {
        let wait = |w: &Option<u64>| match w {
            Some(secs) => doryx_nexus::error::try_again_in(*secs),
            None => "Попробуйте снова позже.".to_string(),
        };
        let why = match &report.stopped {
            Some(Stop::RateLimit(w)) => format!(
                "Nexus Mods просит подождать: лимит запросов исчерпан (429). {}",
                wait(w)
            ),
            Some(Stop::LowRate(w)) => format!(
                "Лимит запросов к Nexus Mods почти исчерпан — DXMod его бережёт. {}",
                wait(w)
            ),
            Some(Stop::Error(e)) => format!("Проверка прервана: {e}"),
            _ if report.skipped == report.pending => String::new(),
            _ => "Остальные DXMod проверит при следующих проверках — так не тратится \
                  лимит запросов Nexus."
                .to_string(),
        };
        (
            "Обновления проверены частично".to_string(),
            format!(
                "Известны версии {} из {} с Nexus, найдено: {found}. Ещё не проверено: {}.{skipped} {why}",
                report.known,
                crate::ru::count(report.total, ["мода", "модов", "модов"]),
                report.pending
            )
            .trim_end()
            .to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_target_override_needs_debug_or_qa() {
        let test_target = "DXMod/NexusApiKey-e2e-1";
        // Release build without `qa`: the variable is ignored, the real target is used.
        assert_eq!(key_target_from(Some(test_target), false, false), KEY_TARGET);
        // Debug / qa: a `DXMod/NexusApiKey…` target is used, anything else is not.
        assert_eq!(key_target_from(Some(test_target), true, false), test_target);
        assert_eq!(key_target_from(Some("Other/Target"), true, false), KEY_TARGET);
        assert_eq!(key_target_from(Some("DXMod/NexusApiKey\n2"), true, false), KEY_TARGET);
        assert_eq!(key_target_from(None, true, false), KEY_TARGET);
        // Test builds never fall back to the real target.
        let t = key_target_from(None, true, true);
        assert!(t.starts_with(KEY_TARGET) && t != KEY_TARGET, "{t}");
        assert_ne!(key_target(), KEY_TARGET);
    }

    fn report(pending: usize, skipped: usize, stopped: Option<Stop>) -> updates::UpdateReport {
        updates::UpdateReport {
            updates: Vec::new(),
            total: 10,
            known: 10 - pending,
            looked_up: 3,
            pending,
            skipped,
            stopped,
        }
    }

    #[test]
    fn update_notices_name_the_wait_and_the_skipped_mods() {
        let (t, d) = update_notice(&report(0, 0, None), "0 обновлений");
        assert_eq!(t, "Обновления проверены");
        assert_eq!(d, "Проверены все 10 модов с Nexus, найдено: 0 обновлений.");
        let (t, d) = update_notice(&report(4, 0, Some(Stop::RateLimit(Some(150)))), "1 обновление");
        assert_eq!(t, "Обновления проверены частично");
        assert!(d.contains("Ещё не проверено: 4."), "{d}");
        assert!(d.ends_with("лимит запросов исчерпан (429). Попробуйте снова через 3 мин."), "{d}");
        let (_, d) = update_notice(&report(4, 0, Some(Stop::LowRate(None))), "1 обновление");
        assert!(d.ends_with("Попробуйте снова позже."), "{d}");
        let (_, d) = update_notice(&report(2, 2, None), "1 обновление");
        assert!(
            d.ends_with("Ещё не проверено: 2. Пропущено из-за ошибок Nexus: 2 мода — DXMod спросит о них снова через сутки."),
            "{d}"
        );
        let (_, d) = update_notice(&report(5, 1, Some(Stop::RunBudget)), "1 обновление");
        assert!(d.contains("Пропущено из-за ошибок Nexus: 1 мод —") && d.contains("при следующих проверках"), "{d}");
    }

    #[test]
    fn the_downloads_notice_says_how_its_files_ended() {
        let job = |state: DownloadState, size: u64, error: Option<&str>| DownloadJob {
            id: format!("{state:?}-{size}"),
            file_name: "f.7z".into(),
            mod_name: None,
            mod_id: None,
            file_id: None,
            version: None,
            size_bytes: Some(size),
            done_bytes: size / 3,
            speed_bps: Some(1e6),
            state,
            error: error.map(str::to_string),
            path: None,
            source: doryx_nexus::JobSource::Nxm,
            started_at: String::new(),
            resumable: true,
            installed: false,
        };
        let mb = 1024 * 1024;
        let done = job(DownloadState::Done, 161 * mb, None);
        assert_eq!(downloads_end(&[&done]), Some((TaskOutcome::Done, Some("161,0 МБ".into()))));
        let done2 = job(DownloadState::Done, 2 * mb + mb / 2, None);
        assert_eq!(
            downloads_end(&[&done, &done2]),
            Some((TaskOutcome::Done, Some("2 файла · 163,5 МБ".into())))
        );
        let failed = job(DownloadState::Failed, mb, Some("Связь прервалась."));
        assert_eq!(
            downloads_end(&[&done, &failed]),
            Some((TaskOutcome::Failed, Some("Связь прервалась.".into())))
        );
        let failed2 = job(DownloadState::Failed, 2 * mb, Some("Нет места."));
        assert_eq!(
            downloads_end(&[&failed, &failed2]).unwrap().1.as_deref(),
            Some("Не скачано: 2 файла. Связь прервалась.")
        );
        let canceled = job(DownloadState::Canceled, mb, None);
        assert_eq!(downloads_end(&[&done, &canceled]).unwrap().0, TaskOutcome::Cancelled);
        // A paused file: no outcome (the summary just goes); nothing: none either.
        let paused = job(DownloadState::Paused, mb, None);
        assert_eq!(downloads_end(&[&done, &paused]), None);
        assert_eq!(downloads_end(&[]), None);
    }

    #[test]
    fn sizes_in_russian() {
        assert_eq!(size_text(512), "512 Б");
        assert_eq!(size_text(1536), "1,5 КБ");
        assert_eq!(size_text(5 * 1024 * 1024), "5,0 МБ");
    }
}
