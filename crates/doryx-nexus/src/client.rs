//! Nexus Mods API v1 client (blocking, rustls), plus API v2 (GraphQL): the requirements a mod's
//! page lists ([`NexusClient::mod_requirements`]) and DXMod's own queries
//! ([`NexusClient::graphql`], the translation search of `crate::translations`).
//!
//! Every call sends `apikey`, `Application-Name: DXMod`, `Application-Version`,
//! `Protocol-Version` and a User-Agent of the form `DXMod/<version> (Windows)` (no personal
//! data). Redirects are never followed, so the key cannot leak to another host. The
//! `x-rl-daily-remaining` / `x-rl-hourly-remaining` headers of every answer are recorded.

use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;

use crate::nxm::NxmKey;
use crate::secret::{ApiKey, redact};
use crate::text::{decode_entities, iso_secs, strip_markup};
use crate::types::{FileMeta, NexusFile, NexusModInfo, file_category};
use crate::{DEFAULT_API_BASE, GAME_DOMAIN, GAME_ID, NexusError, Result, mod_page_url};

/// Env variable that points the API at a local test server: loopback hosts only, and only
/// where [`env_overrides_allowed`] (debug builds, the `qa` feature).
pub const API_BASE_ENV: &str = "DXMOD_NEXUS_API_BASE";

/// Largest API answer read (mod file lists can be long).
const MAX_BODY: u64 = 16 * 1024 * 1024;

/// Pause after a 429 that did not say how long to wait.
const RATE_PAUSE_DEFAULT: u64 = 60;
/// Longest pause taken from the server's headers (the daily quota resets within a day).
const RATE_PAUSE_MAX: u64 = 25 * 3600;

/// Whether test overrides from the environment are honoured: `DXMOD_NEXUS_API_BASE` (here) and
/// `DXMOD_NEXUS_KEY_TARGET` (the app). True in debug builds (`tauri dev`, tests, the e2e
/// copies) and with the cargo feature `qa`; a release build ignores both variables.
pub const fn env_overrides_allowed() -> bool {
    cfg!(any(debug_assertions, feature = "qa"))
}

/// Client settings.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// `https://api.nexusmods.com/v1` (no trailing slash).
    pub api_base: String,
    /// `Application-Version`.
    pub app_version: String,
}

/// Whether `url` is an `http(s)://` URL on this machine: the host is exactly `127.0.0.1`,
/// `localhost` or `[::1]` (any letter case, any valid port), with no user info (`user@`), no
/// query and no fragment. It is parsed with the same URI parser ureq connects with
/// (`http::Uri`), so the host checked here is the host a request goes to:
/// `http://127.0.0.1:1@evil.example/v1` is `evil.example` and refused.
pub fn is_loopback_url(url: &str) -> bool {
    if url.contains(['#', '\\']) || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Ok(uri) = url.parse::<ureq::http::Uri>() else {
        return false;
    };
    let scheme_ok = uri
        .scheme_str()
        .is_some_and(|s| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https"));
    let Some(authority) = uri.authority() else {
        return false;
    };
    if !scheme_ok || authority.as_str().contains('@') || uri.query().is_some() {
        return false;
    }
    // `host()` is the start of an authority without user info; what follows is `:<port>`.
    let port = &authority.as_str()[authority.host().len()..];
    if !port.is_empty()
        && port
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok())
            .is_none_or(|p| p == 0)
    {
        return false;
    }
    matches!(
        authority.host().to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "[::1]"
    )
}

/// The API base for `env_value` (the value of `DXMOD_NEXUS_API_BASE`): that value only when
/// overrides are allowed and it is a loopback URL, else the production API.
pub fn api_base_from(env_value: Option<&str>, overrides_allowed: bool) -> String {
    env_value
        .filter(|_| overrides_allowed)
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| is_loopback_url(v))
        .unwrap_or_else(|| DEFAULT_API_BASE.to_string())
}

impl ClientConfig {
    /// The production API, or `DXMOD_NEXUS_API_BASE` when it names a loopback test server and
    /// [`env_overrides_allowed`].
    pub fn from_env(app_version: &str) -> ClientConfig {
        let env = std::env::var(API_BASE_ENV).ok();
        ClientConfig {
            api_base: api_base_from(env.as_deref(), env_overrides_allowed()),
            app_version: app_version.to_string(),
        }
    }

    /// `DXMod/<version> (Windows)`.
    pub fn user_agent(&self) -> String {
        format!("DXMod/{} (Windows)", self.app_version)
    }
}

/// A time in an HTTP header as Unix seconds: RFC 3339 (`2026-11-14T13:00:00+00:00`), the
/// `2026-11-15 00:00:00 +0000` form Nexus uses for its daily reset, or an HTTP date
/// (`Sat, 14 Nov 2026 13:00:00 GMT`).
pub fn parse_header_time(v: &str) -> Option<i64> {
    let v = v.trim();
    chrono::DateTime::parse_from_rfc3339(v)
        .or_else(|_| chrono::DateTime::parse_from_str(v, "%Y-%m-%d %H:%M:%S %z"))
        .or_else(|_| chrono::DateTime::parse_from_str(v, "%Y-%m-%d %H:%M:%S%.f %z"))
        .or_else(|_| chrono::DateTime::parse_from_rfc2822(v))
        .ok()
        .map(|d| d.timestamp())
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(v, "%Y-%m-%d %H:%M:%S")
                .ok()
                .map(|d| d.and_utc().timestamp())
        })
}

/// `Retry-After` in seconds from `now` (delta seconds or an HTTP date).
pub fn retry_after_secs(headers: &ureq::http::HeaderMap, now: i64) -> Option<u64> {
    let v = headers.get("retry-after")?.to_str().ok()?.trim();
    if let Ok(secs) = v.parse::<u64>() {
        return Some(secs.min(RATE_PAUSE_MAX));
    }
    parse_header_time(v).map(|t| (t - now).clamp(0, RATE_PAUSE_MAX as i64) as u64)
}

/// Rate limits from the last answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RateLimits {
    pub daily_limit: Option<i64>,
    pub daily_remaining: Option<i64>,
    pub hourly_limit: Option<i64>,
    pub hourly_remaining: Option<i64>,
    /// `x-rl-daily-reset` / `x-rl-hourly-reset` as Unix seconds, when Nexus sent them.
    pub daily_reset: Option<i64>,
    pub hourly_reset: Option<i64>,
}

impl RateLimits {
    /// Few requests left: the daily quota is (almost) used up and so is the hourly one.
    pub fn is_low(&self) -> bool {
        match (self.daily_remaining, self.hourly_remaining) {
            (Some(d), Some(h)) => d <= 100 && h <= 20,
            (Some(d), None) => d <= 100,
            (None, Some(h)) => h <= 20,
            (None, None) => false,
        }
    }

    /// Seconds until requests are available again by the reset headers: the hourly reset
    /// (the hourly quota is what refills first), else the daily one; `None` when Nexus sent
    /// neither or both lie in the past.
    pub fn wait_secs(&self, now: i64) -> Option<u64> {
        [self.hourly_reset, self.daily_reset]
            .into_iter()
            .flatten()
            .find(|&t| t > now)
            .map(|t| ((t - now) as u64).min(RATE_PAUSE_MAX))
    }
}

/// `users/validate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub user_id: i64,
    pub name: String,
    pub is_premium: bool,
    pub is_supporter: bool,
    /// Avatar image URL (`profile_url`).
    pub avatar: Option<String>,
}

#[derive(Deserialize)]
struct RawUser {
    #[serde(default)]
    user_id: i64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    is_premium: bool,
    #[serde(default)]
    is_supporter: bool,
    #[serde(default)]
    profile_url: Option<String>,
}

/// Mod info (`games/<game>/mods/<id>`).
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RawMod {
    pub mod_id: i64,
    pub name: Option<String>,
    pub summary: Option<String>,
    pub picture_url: Option<String>,
    pub category_id: Option<i64>,
    pub version: Option<String>,
    pub endorsement_count: Option<i64>,
    pub updated_timestamp: Option<i64>,
    pub author: Option<String>,
    pub uploaded_by: Option<String>,
    pub uploaded_users_profile_url: Option<String>,
    pub contains_adult_content: Option<bool>,
    pub status: Option<String>,
    pub available: Option<bool>,
}

/// One file (`games/<game>/mods/<id>/files[/<fid>]`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RawFile {
    pub file_id: i64,
    pub name: Option<String>,
    pub version: Option<String>,
    pub category_id: Option<i64>,
    pub category_name: Option<String>,
    pub is_primary: Option<bool>,
    pub file_name: Option<String>,
    pub uploaded_timestamp: Option<i64>,
    pub description: Option<String>,
    pub size_kb: Option<u64>,
    pub size_in_bytes: Option<u64>,
    pub mod_version: Option<String>,
}

/// The ARCHIVED category of a file (`category_id`).
pub const CATEGORY_ARCHIVED: i64 = 7;
/// The OLD_VERSION category of a file.
pub const CATEGORY_OLD_VERSION: i64 = 4;

impl RawFile {
    /// The exact size Nexus lists (0 is «unknown»).
    pub fn listed_size(&self) -> Option<u64> {
        listed_size(self)
    }
}

/// One link of a mod's file update chain (`file_updates` of `files.json`): `old_file_id` was
/// replaced by `new_file_id`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RawFileUpdate {
    pub old_file_id: i64,
    pub new_file_id: i64,
    pub old_file_name: Option<String>,
    pub new_file_name: Option<String>,
    pub uploaded_timestamp: Option<i64>,
}

/// A mod's `files.json`: its files and their update chain.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ModFiles {
    pub files: Vec<RawFile>,
    pub file_updates: Vec<RawFileUpdate>,
}

impl ModFiles {
    pub fn file(&self, file_id: i64) -> Option<&RawFile> {
        self.files.iter().find(|f| f.file_id == file_id)
    }

    /// The update chain from `file_id` (`old → new`, link after link) to its end; a circle ends it
    /// at the first file seen again.
    pub fn update_chain(&self, file_id: i64) -> Vec<&RawFileUpdate> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::from([file_id]);
        let mut at = file_id;
        while let Some(u) = self.file_updates.iter().find(|u| u.old_file_id == at) {
            out.push(u);
            if !seen.insert(u.new_file_id) {
                break;
            }
            at = u.new_file_id;
        }
        out
    }

    /// The newest file of `file_id`'s update chain (as Vortex: the link uploaded last whose file
    /// the list still has; a tie — the later link); `None`: no such file, or only `file_id` itself.
    pub fn newest_update(&self, file_id: i64) -> Option<&RawFile> {
        self.update_chain(file_id)
            .into_iter()
            .filter(|u| u.new_file_id != file_id)
            .filter_map(|u| self.file(u.new_file_id).map(|f| (u.uploaded_timestamp.or(f.uploaded_timestamp).unwrap_or(0), f)))
            .max_by_key(|(t, _)| *t)
            .map(|(_, f)| f)
    }
}

#[derive(Deserialize)]
struct RawFiles {
    #[serde(default)]
    files: Vec<RawFile>,
}

/// A download server (`download_link`).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct DownloadLink {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub short_name: String,
    #[serde(rename = "URI")]
    pub uri: String,
}

/// An entry of `mods/updated.json`.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
pub struct UpdatedMod {
    pub mod_id: i64,
    #[serde(default)]
    pub latest_file_update: i64,
    #[serde(default)]
    pub latest_mod_activity: i64,
}

/// A requirement a mod's Nexus page lists (API v2 `modRequirements.nexusRequirements`). Nexus
/// has no required / optional flag: only the author's free-text `notes`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModRequirement {
    /// The required mod (None for an external requirement).
    pub mod_id: Option<i64>,
    pub mod_name: String,
    /// The page (Nexus, or the external site the author named).
    pub url: Option<String>,
    pub notes: String,
    /// Outside Nexus (`externalRequirement`).
    pub external: bool,
    /// Nexus game id of the required mod (1704 = Skyrim Special Edition).
    pub game_id: Option<i64>,
}

/// The API v2 query: the requirements of one mod (first 20).
const REQUIREMENTS_QUERY: &str = "query DxmodModRequirements($modId: ID!, $gameId: ID!) { \
    mod(modId: $modId, gameId: $gameId) { modId name modRequirements { \
    nexusRequirements(count: 20) { nodes { id modId modName url notes externalRequirement gameId } } } } }";

/// An integer GraphQL may send as a number or a string (`ID`).
fn int_of(v: &serde_json::Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// The requirements of a `modRequirements` answer (`data.mod`).
pub fn parse_requirements(m: &serde_json::Value) -> Vec<ModRequirement> {
    let nodes = &m["modRequirements"]["nexusRequirements"]["nodes"];
    nodes
        .as_array()
        .map(|a| {
            a.iter()
                .map(|n| {
                    let text = |k: &str| n[k].as_str().map(|s| decode_entities(s.trim())).unwrap_or_default();
                    ModRequirement {
                        mod_id: int_of(&n["modId"]).filter(|&i| i > 0),
                        mod_name: text("modName"),
                        url: n["url"].as_str().map(str::trim).filter(|u| u.starts_with("https://") || u.starts_with("http://")).map(str::to_string),
                        notes: strip_markup(&text("notes")),
                        external: n["externalRequirement"].as_bool().unwrap_or(false),
                        game_id: int_of(&n["gameId"]),
                    }
                })
                .filter(|r| !r.mod_name.is_empty() || r.mod_id.is_some())
                .collect()
        })
        .unwrap_or_default()
}

/// One GraphQL error of an answer (message redacted of the key).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphQlError {
    pub message: String,
    /// `extensions.code` (e.g. `QUERY_TOO_COMPLEX`), when sent.
    pub code: Option<String>,
    /// The first element of `path`: the alias the error belongs to, when it names one.
    pub alias: Option<String>,
}

/// A GraphQL answer: `data` (`Null` when absent) and `errors`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GraphQlAnswer {
    pub data: serde_json::Value,
    pub errors: Vec<GraphQlError>,
}

impl GraphQlAnswer {
    /// The answer of a GraphQL body; error texts lose `secret`.
    pub fn of(v: &serde_json::Value, secret: &str) -> GraphQlAnswer {
        let errors = v["errors"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|e| GraphQlError {
                        message: crate::error::short(&redact(e["message"].as_str().unwrap_or(""), secret)),
                        code: e["extensions"]["code"].as_str().map(|c| redact(c, secret)),
                        alias: e["path"].as_array().and_then(|p| p.first()).and_then(|p| p.as_str()).map(str::to_string),
                    })
                    .collect()
            })
            .unwrap_or_default();
        GraphQlAnswer {
            data: v.get("data").cloned().unwrap_or(serde_json::Value::Null),
            errors,
        }
    }

    /// The query was refused as too complex (`QUERY_TOO_COMPLEX`, or a message saying so).
    pub fn too_complex(&self) -> bool {
        self.errors.iter().any(|e| {
            e.code.as_deref().is_some_and(|c| c.eq_ignore_ascii_case("QUERY_TOO_COMPLEX"))
                || e.message.to_ascii_uppercase().contains("QUERY_TOO_COMPLEX")
                || e.message.to_ascii_lowercase().contains("complexity")
        })
    }

    /// The error of one alias (or a whole-query error when the alias got no data).
    pub fn error_of(&self, alias: &str) -> Option<&GraphQlError> {
        self.errors.iter().find(|e| e.alias.as_deref() == Some(alias))
    }
}

/// The API v2 GraphQL endpoint next to a v1 base (`…/v1` → `…/v2/graphql`).
pub fn graphql_url(api_base: &str) -> String {
    let base = api_base.trim_end_matches('/');
    match base.strip_suffix("/v1") {
        Some(root) => format!("{root}/v2/graphql"),
        None => format!("{base}/v2/graphql"),
    }
}

/// The API's root next to a v1 base (`…/v1` → `…`).
pub fn api_root(api_base: &str) -> String {
    let base = api_base.trim_end_matches('/');
    base.strip_suffix("/v1").unwrap_or(base).to_string()
}

/// What the download manager asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveRequest {
    pub mod_id: i64,
    pub file_id: i64,
    /// The signed part of an nxm link; `None` = a premium direct download.
    pub nxm: Option<NxmKey>,
}

/// Metadata and CDN URLs of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub meta: FileMeta,
    /// Download URLs, best server first.
    pub urls: Vec<String>,
}

/// A Nexus API client bound to one API key.
pub struct NexusClient {
    cfg: ClientConfig,
    key: ApiKey,
    agent: ureq::Agent,
    rate: Mutex<RateLimits>,
    /// After a 429: no request leaves before this Unix time (no tight retry loops).
    paused_until: Mutex<Option<i64>>,
}

impl std::fmt::Debug for NexusClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NexusClient")
            .field("api_base", &self.cfg.api_base)
            .field("key", &self.key)
            .finish()
    }
}

/// The HTTP method of [`NexusClient::send`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Get,
    Post,
    Delete,
}

/// Error body `{"code":401,"message":"..."}`.
#[derive(Deserialize, Default)]
struct RawError {
    #[serde(default)]
    message: Option<String>,
}

impl NexusClient {
    pub fn new(cfg: ClientConfig, key: ApiKey) -> NexusClient {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(45)))
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent(cfg.user_agent())
            .build()
            .new_agent();
        NexusClient {
            cfg,
            key,
            agent,
            rate: Mutex::new(RateLimits::default()),
            paused_until: Mutex::new(None),
        }
    }

    pub fn config(&self) -> &ClientConfig {
        &self.cfg
    }

    /// Rate limits from the last answer.
    pub fn rate_limits(&self) -> RateLimits {
        *self.rate.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn record_rate(&self, headers: &ureq::http::HeaderMap) {
        let num = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<i64>().ok())
        };
        let time = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_header_time)
        };
        let mut r = self.rate.lock().unwrap_or_else(|e| e.into_inner());
        let any = [
            "x-rl-daily-limit",
            "x-rl-daily-remaining",
            "x-rl-hourly-limit",
            "x-rl-hourly-remaining",
        ]
        .iter()
        .any(|h| headers.contains_key(*h));
        if any {
            *r = RateLimits {
                daily_limit: num("x-rl-daily-limit"),
                daily_remaining: num("x-rl-daily-remaining"),
                hourly_limit: num("x-rl-hourly-limit"),
                hourly_remaining: num("x-rl-hourly-remaining"),
                daily_reset: time("x-rl-daily-reset"),
                hourly_reset: time("x-rl-hourly-reset"),
            };
        }
    }

    /// Seconds left of the pause after a 429 (`None` = requests may go out).
    pub fn paused_for(&self, now: i64) -> Option<u64> {
        let until = *self.paused_until.lock().unwrap_or_else(|e| e.into_inner());
        until.filter(|&t| t > now).map(|t| (t - now) as u64)
    }

    /// A 429: how long to wait (`Retry-After`, else the reset headers), and the client pauses
    /// that long ([`RATE_PAUSE_DEFAULT`] when Nexus did not say).
    fn rate_limited(&self, headers: &ureq::http::HeaderMap) -> NexusError {
        let now = crate::now_secs();
        let wait = retry_after_secs(headers, now).or_else(|| self.rate_limits().wait_secs(now));
        let pause = wait.unwrap_or(RATE_PAUSE_DEFAULT).clamp(1, RATE_PAUSE_MAX);
        *self.paused_until.lock().unwrap_or_else(|e| e.into_inner()) = Some(now + pause as i64);
        NexusError::RateLimited(wait)
    }

    /// GET `<base>/<path>` and decode JSON. `what` names the object for a 404 (Russian).
    /// `on_forbidden` maps a 403.
    fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        what: &str,
        on_forbidden: fn(String) -> NexusError,
    ) -> Result<T> {
        if let Some(wait) = self.paused_for(crate::now_secs()) {
            // Still inside the pause after a 429: nothing goes to Nexus.
            return Err(NexusError::RateLimited(Some(wait)));
        }
        let url = format!("{}/{}", self.cfg.api_base, path);
        let resp = self
            .agent
            .get(&url)
            .header("apikey", self.key.expose())
            .header("Application-Name", "DXMod")
            .header("Application-Version", self.cfg.app_version.as_str())
            .header("Protocol-Version", "1.0.0")
            .header("Accept", "application/json")
            .call();
        self.answer(resp, what, on_forbidden)
    }

    /// POST of a GraphQL query to API v2 (same headers as v1); the JSON answer. A 400 / 422
    /// whose body is a GraphQL answer with `errors` (an invalid or too complex query) is
    /// returned as that answer, so the caller can read the errors.
    fn post_graphql(&self, query: &str, variables: serde_json::Value, what: &str) -> Result<serde_json::Value> {
        if let Some(wait) = self.paused_for(crate::now_secs()) {
            return Err(NexusError::RateLimited(Some(wait)));
        }
        let url = graphql_url(&self.cfg.api_base);
        let body = serde_json::to_vec(&serde_json::json!({ "query": query, "variables": variables }))
            .map_err(|e| NexusError::Request(crate::error::short(&e.to_string())))?;
        let resp = self
            .agent
            .post(&url)
            .header("apikey", self.key.expose())
            .header("Application-Name", "DXMod")
            .header("Application-Version", self.cfg.app_version.as_str())
            .header("Protocol-Version", "1.0.0")
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .send(&body[..]);
        self.answer_with(resp, what, NexusError::Forbidden, true)
    }

    /// A GraphQL query of DXMod's own (no variables) to API v2: same headers, pause after a
    /// 429 and rate-limit bookkeeping as every call. The answer's `data` and its `errors`
    /// (messages redacted); an answer without `data` and without errors is
    /// [`NexusError::BadResponse`]. `what` names the object for a 404 (Russian).
    pub fn graphql(&self, query: &str, what: &str) -> Result<GraphQlAnswer> {
        let v = self.post_graphql(query, serde_json::json!({}), what)?;
        let answer = GraphQlAnswer::of(&v, self.key.expose());
        if answer.data.is_null() && answer.errors.is_empty() {
            return Err(NexusError::BadResponse("пустой ответ GraphQL".into()));
        }
        Ok(answer)
    }

    /// The requirements listed on a Skyrim SE mod's Nexus page (API v2, one request). A mod
    /// Nexus does not know (or hides) is [`NexusError::NotFound`]; GraphQL errors without data
    /// are [`NexusError::BadResponse`].
    pub fn mod_requirements(&self, mod_id: i64) -> Result<Vec<ModRequirement>> {
        let what = format!("мод {mod_id}");
        let v = self.post_graphql(
            REQUIREMENTS_QUERY,
            serde_json::json!({ "modId": mod_id.to_string(), "gameId": GAME_ID.to_string() }),
            &what,
        )?;
        let m = &v["data"]["mod"];
        if m.is_null() {
            if let Some(msg) = v["errors"].as_array().and_then(|e| e.first()).and_then(|e| e["message"].as_str())
                && !msg.to_lowercase().contains("not found")
            {
                return Err(NexusError::BadResponse(crate::error::short(&redact(msg, self.key.expose()))));
            }
            return Err(NexusError::NotFound(what));
        }
        Ok(parse_requirements(m))
    }

    /// Status handling of an answer (shared by v1 GET and v2 POST).
    fn answer<T: DeserializeOwned>(
        &self,
        resp: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
        what: &str,
        on_forbidden: fn(String) -> NexusError,
    ) -> Result<T> {
        self.answer_with(resp, what, on_forbidden, false)
    }

    /// The status and body of an answer: the rate-limit headers recorded, a 429 is
    /// [`NexusError::RateLimited`] (the client pauses), transport errors as everywhere.
    fn read(&self, resp: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<(u16, Vec<u8>)> {
        let mut resp = match resp {
            Ok(r) => r,
            Err(e) => return Err(NexusError::from_transport(&e)),
        };
        self.record_rate(resp.headers());
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()
            .map_err(|e| match NexusError::from_transport(&e) {
                NexusError::Status(_) => NexusError::BadResponse("обрыв ответа".into()),
                other => other,
            })?;
        if status == 429 {
            return Err(self.rate_limited(resp.headers()));
        }
        Ok((status, body))
    }

    /// The `message` of an error body, redacted of the key and cut to one line ("" when none).
    pub(crate) fn error_message(&self, body: &[u8]) -> String {
        serde_json::from_slice::<RawError>(body)
            .ok()
            .and_then(|e| e.message)
            .map(|m| crate::error::short(&redact(&m, self.key.expose())))
            .unwrap_or_default()
    }

    /// The error of a status that is not 2xx (nor 429): 401 the key, 403 `on_forbidden` with the
    /// server's message, 404 `what`, 410 an expired link, 5xx the server, else the status.
    pub(crate) fn status_error(&self, status: u16, body: &[u8], what: &str, on_forbidden: fn(String) -> NexusError) -> NexusError {
        match status {
            401 => NexusError::InvalidKey,
            403 => on_forbidden(self.error_message(body)),
            404 => NexusError::NotFound(what.to_string()),
            410 => NexusError::LinkExpired,
            500..=599 => NexusError::Server(status),
            s => NexusError::Status(s),
        }
    }

    /// [`Self::answer`]; `graphql_errors`: a 400 / 422 with a JSON body that has `errors` is
    /// that body (GraphQL over HTTP sends invalid queries that way).
    fn answer_with<T: DeserializeOwned>(
        &self,
        resp: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
        what: &str,
        on_forbidden: fn(String) -> NexusError,
        graphql_errors: bool,
    ) -> Result<T> {
        let (status, body) = self.read(resp)?;
        if (200..300).contains(&status) {
            return serde_json::from_slice(&body)
                .map_err(|e| NexusError::BadResponse(format!("JSON: {}", crate::error::short(&e.to_string()))));
        }
        if graphql_errors
            && matches!(status, 400 | 422)
            && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&body)
            && v["errors"].is_array()
        {
            return serde_json::from_value(v)
                .map_err(|e| NexusError::BadResponse(format!("JSON: {}", crate::error::short(&e.to_string()))));
        }
        Err(self.status_error(status, &body, what, on_forbidden))
    }

    /// The headers every call sends (`apikey`, `Application-Name`, `Application-Version`,
    /// `Protocol-Version`, `Accept`).
    fn with_headers<B>(&self, r: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        r.header("apikey", self.key.expose())
            .header("Application-Name", "DXMod")
            .header("Application-Version", self.cfg.app_version.as_str())
            .header("Protocol-Version", "1.0.0")
            .header("Accept", "application/json")
    }

    /// One API v1 call `<base>/<path>` with an optional JSON body (POST, and DELETE with a body as
    /// MO2 sends it: the endorsement and tracking requests of [`crate::marks`]): the same headers,
    /// pause after a 429 and rate-limit bookkeeping as [`Self::get_json`]. The status and body of
    /// every answer but a 429 ([`NexusError::RateLimited`]); the caller reads the rest.
    pub(crate) fn send(&self, method: Method, path: &str, body: Option<&serde_json::Value>) -> Result<(u16, Vec<u8>)> {
        if let Some(wait) = self.paused_for(crate::now_secs()) {
            // Still inside the pause after a 429: nothing goes to Nexus.
            return Err(NexusError::RateLimited(Some(wait)));
        }
        let url = format!("{}/{}", self.cfg.api_base, path);
        let data = body
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|e| NexusError::Request(crate::error::short(&e.to_string())))?;
        let json = "application/json";
        let resp = match (method, data) {
            (Method::Get, _) => self.with_headers(self.agent.get(&url)).call(),
            (Method::Post, data) => self
                .with_headers(self.agent.post(&url))
                .header("Content-Type", json)
                .send(&data.unwrap_or_default()[..]),
            (Method::Delete, Some(data)) => self
                .with_headers(self.agent.delete(&url))
                .force_send_body()
                .header("Content-Type", json)
                .send(&data[..]),
            (Method::Delete, None) => self.with_headers(self.agent.delete(&url)).call(),
        };
        self.read(resp)
    }

    /// GET of an API path from the API's root (`<root><path>`, the root being the API base without
    /// its `/v1`): the API v2 paths Nexus itself hands out (a collection's `downloadLink`). The same
    /// headers, pause after a 429 and rate-limit bookkeeping as [`Self::send`]. The caller checks
    /// that `path` is one of Nexus's own (see `crate::collections::safe_api_path`).
    pub(crate) fn get_root(&self, path: &str) -> Result<(u16, Vec<u8>)> {
        if let Some(wait) = self.paused_for(crate::now_secs()) {
            return Err(NexusError::RateLimited(Some(wait)));
        }
        let url = format!("{}{path}", api_root(&self.cfg.api_base));
        let resp = self.with_headers(self.agent.get(&url)).call();
        self.read(resp)
    }

    /// `users/validate.json`: the account behind the key.
    pub fn validate(&self) -> Result<User> {
        let raw: RawUser = self.get_json("users/validate.json", "аккаунт", NexusError::Forbidden)?;
        Ok(User {
            user_id: raw.user_id,
            name: decode_entities(raw.name.trim()),
            is_premium: raw.is_premium,
            is_supporter: raw.is_supporter,
            avatar: raw.profile_url.filter(|u| u.starts_with("https://")),
        })
    }

    /// Raw mod info.
    pub fn mod_raw(&self, mod_id: i64) -> Result<RawMod> {
        self.get_json(
            &format!("games/{GAME_DOMAIN}/mods/{mod_id}.json"),
            &format!("мод {mod_id}"),
            NexusError::Forbidden,
        )
    }

    /// A mod's file list with its update chain (`file_updates`, «Коллекции Nexus» E4).
    pub fn mod_files(&self, mod_id: i64) -> Result<ModFiles> {
        self.get_json(
            &format!("games/{GAME_DOMAIN}/mods/{mod_id}/files.json"),
            &format!("список файлов мода {mod_id}"),
            NexusError::Forbidden,
        )
    }

    /// Raw file list of a mod.
    pub fn files_raw(&self, mod_id: i64) -> Result<Vec<RawFile>> {
        let r: RawFiles = self.get_json(
            &format!("games/{GAME_DOMAIN}/mods/{mod_id}/files.json"),
            &format!("список файлов мода {mod_id}"),
            NexusError::Forbidden,
        )?;
        Ok(r.files)
    }

    /// Raw info of one file.
    pub fn file_raw(&self, mod_id: i64, file_id: i64) -> Result<RawFile> {
        self.get_json(
            &format!("games/{GAME_DOMAIN}/mods/{mod_id}/files/{file_id}.json"),
            &format!("файл {file_id} мода {mod_id}"),
            NexusError::Forbidden,
        )
    }

    /// Download servers of a file. Free accounts pass the nxm key; a 403 then means another
    /// account's or a stale link, without a key it means "premium only".
    pub fn download_links(&self, mod_id: i64, file_id: i64, nxm: Option<&NxmKey>) -> Result<Vec<DownloadLink>> {
        let base = format!("games/{GAME_DOMAIN}/mods/{mod_id}/files/{file_id}/download_link.json");
        let what = format!("файл {file_id} мода {mod_id}");
        let links: Vec<DownloadLink> = match nxm {
            Some(k) => {
                if k.expired(crate::now_secs()) {
                    return Err(NexusError::LinkExpired);
                }
                let path = format!("{base}?key={}&expires={}", query_escape(&k.key), k.expires);
                self.get_json(&path, &what, |_| NexusError::LinkRejected)?
            }
            None => self.get_json(&base, &what, |_| NexusError::PremiumOnly)?,
        };
        let links: Vec<DownloadLink> = links.into_iter().filter(|l| l.uri.starts_with("http")).collect();
        if links.is_empty() {
            return Err(NexusError::Message(
                "Nexus Mods не дал ни одного сервера для скачивания. Повторите чуть позже.".into(),
            ));
        }
        Ok(links)
    }

    /// `mods/updated.json?period=<1d|1w|1m>`.
    pub fn updated(&self, period: &str) -> Result<Vec<UpdatedMod>> {
        self.get_json(
            &format!("games/{GAME_DOMAIN}/mods/updated.json?period={period}"),
            "список обновлений",
            NexusError::Forbidden,
        )
    }

    /// Mod info and its files for the mod browser (`installedAs` left empty for the caller).
    pub fn mod_with_files(&self, mod_id: i64) -> Result<NexusModInfo> {
        let m = self.mod_raw(mod_id)?;
        let files = match self.files_raw(mod_id) {
            Ok(f) => f,
            Err(NexusError::NotFound(_)) => Vec::new(),
            Err(e) => return Err(e),
        };
        Ok(mod_info(mod_id, &m, &files))
    }

    /// File info + mod info + download links: everything a download needs.
    pub fn resolve(&self, req: &ResolveRequest) -> Result<Resolved> {
        let file = self.file_raw(req.mod_id, req.file_id)?;
        let m = self.mod_raw(req.mod_id)?;
        let links = self.download_links(req.mod_id, req.file_id, req.nxm.as_ref())?;
        Ok(Resolved {
            meta: file_meta(req.mod_id, &m, &file),
            urls: links.into_iter().map(|l| l.uri).collect(),
        })
    }
}

/// Escapes a query value (`key` of an nxm link).
fn query_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn text_of(s: &Option<String>) -> String {
    s.as_deref().map(|v| decode_entities(v.trim())).unwrap_or_default()
}

fn nonempty(s: String) -> Option<String> {
    (!s.trim().is_empty()).then_some(s)
}

/// `NexusFile` of a raw file.
pub fn nexus_file(f: &RawFile) -> NexusFile {
    NexusFile {
        file_id: f.file_id,
        name: text_of(&f.name),
        version: nonempty(text_of(&f.version)),
        category: file_category(f.category_id, f.category_name.as_deref()).to_string(),
        size_bytes: listed_size(f).or(f.size_kb.filter(|&k| k > 0).map(|k| k * 1024)),
        uploaded_at: f.uploaded_timestamp.and_then(iso_secs),
        description: f.description.as_deref().map(strip_markup).unwrap_or_default(),
        file_name: f.file_name.clone().unwrap_or_default(),
        is_primary: f.is_primary.unwrap_or(false),
    }
}

/// `NexusModInfo` of raw answers. Files: main first, then update, optional, misc, old,
/// archived; newest upload first inside a category.
pub fn mod_info(mod_id: i64, m: &RawMod, files: &[RawFile]) -> NexusModInfo {
    let rank = |c: &str| match c {
        "main" => 0,
        "update" => 1,
        "optional" => 2,
        "misc" => 3,
        "old" => 4,
        "archived" => 5,
        _ => 6,
    };
    let mut list: Vec<(i64, NexusFile)> = files
        .iter()
        .map(|f| (f.uploaded_timestamp.unwrap_or(0), nexus_file(f)))
        .collect();
    list.sort_by(|(ta, a), (tb, b)| {
        rank(&a.category)
            .cmp(&rank(&b.category))
            .then(tb.cmp(ta))
            .then(a.file_id.cmp(&b.file_id))
    });
    let name = text_of(&m.name);
    NexusModInfo {
        mod_id,
        name: if name.is_empty() { format!("Мод {mod_id}") } else { name },
        summary: m.summary.as_deref().map(strip_markup).unwrap_or_default(),
        author: nonempty(text_of(&m.author)),
        version: nonempty(text_of(&m.version)),
        picture_url: m.picture_url.clone().filter(|u| u.starts_with("https://")),
        endorsements: m.endorsement_count,
        updated_at: m.updated_timestamp.and_then(iso_secs),
        adult: m.contains_adult_content.unwrap_or(false),
        url: mod_page_url(mod_id, false),
        files: list.into_iter().map(|(_, f)| f).collect(),
        installed_as: Vec::new(),
    }
}

/// What MO2 records for a download (`nxmFileInfoAvailable` + `nxmDescriptionAvailable`).
pub fn file_meta(mod_id: i64, m: &RawMod, f: &RawFile) -> FileMeta {
    let mod_version = text_of(&m.version);
    let version = text_of(&f.version);
    FileMeta {
        mod_id,
        file_id: f.file_id,
        name: text_of(&f.name),
        file_name: f.file_name.clone().unwrap_or_default(),
        // MO2: an invalid file version falls back to the mod's newest version.
        version: if version.is_empty() { mod_version.clone() } else { version },
        mod_name: text_of(&m.name),
        mod_version,
        category_id: m.category_id.unwrap_or(0),
        file_category: f.category_id.unwrap_or(0),
        uploaded: f.uploaded_timestamp.unwrap_or(0),
        description: f.description.as_deref().map(strip_markup).unwrap_or_default(),
        author: text_of(&m.author),
        uploader: text_of(&m.uploaded_by),
        uploader_url: m.uploaded_users_profile_url.clone().unwrap_or_default(),
        size_bytes: listed_size(f),
    }
}

/// The exact size Nexus lists for a file. Nexus gives `size_in_bytes: 0` (and `size_kb: 0`)
/// for some tiny files that are not empty, so 0 means "unknown", never an exact size.
fn listed_size(f: &RawFile) -> Option<u64> {
    f.size_in_bytes.filter(|&b| b > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_listed_size_means_unknown() {
        let m = RawMod::default();
        let file = |bytes: Option<u64>, kb: Option<u64>| RawFile {
            file_id: 766495,
            size_in_bytes: bytes,
            size_kb: kb,
            ..RawFile::default()
        };
        // Nexus lists some tiny, non-empty files as 0 bytes / 0 KB.
        let zero = file(Some(0), Some(0));
        assert_eq!(nexus_file(&zero).size_bytes, None);
        assert_eq!(file_meta(2482, &m, &zero).size_bytes, None);
        // size_kb is only a fallback, and its 0 is unknown too.
        assert_eq!(nexus_file(&file(Some(0), Some(3))).size_bytes, Some(3 * 1024));
        assert_eq!(nexus_file(&file(None, Some(0))).size_bytes, None);
        assert_eq!(file_meta(2482, &m, &file(Some(0), Some(3))).size_bytes, None);
        // Real sizes stay exact.
        let real = file(Some(547), Some(1));
        assert_eq!(nexus_file(&real).size_bytes, Some(547));
        assert_eq!(file_meta(2482, &m, &real).size_bytes, Some(547));
        assert_eq!((real.listed_size(), zero.listed_size()), (Some(547), None));
    }

    #[test]
    fn the_update_chain_is_followed_to_its_end_and_a_circle_stops_it() {
        // `file_updates` as Nexus sends it (unknown fields ignored).
        let mf: ModFiles = serde_json::from_value(serde_json::json!({
            "files": [
                {"file_id": 10, "version": "1.0", "category_id": 4, "uploaded_timestamp": 100},
                {"file_id": 11, "version": "1.1", "category_id": 4, "uploaded_timestamp": 200},
                {"file_id": 13, "version": "1.3", "category_id": 1, "uploaded_timestamp": 400},
                {"file_id": 20, "version": "2.0", "category_id": 1, "uploaded_timestamp": 500},
                {"file_id": 31, "version": "b", "category_id": 1},
                {"file_id": 32, "version": "c", "category_id": 1}
            ],
            "file_updates": [
                {"old_file_id": 10, "new_file_id": 11, "old_file_name": "a.7z", "new_file_name": "b.7z", "uploaded_timestamp": 200, "uploaded_time": "x"},
                {"old_file_id": 11, "new_file_id": 12, "uploaded_timestamp": 300},
                {"old_file_id": 12, "new_file_id": 13, "uploaded_timestamp": 400},
                {"old_file_id": 30, "new_file_id": 31, "uploaded_timestamp": 50},
                {"old_file_id": 31, "new_file_id": 32, "uploaded_timestamp": 60},
                {"old_file_id": 32, "new_file_id": 30, "uploaded_timestamp": 70}
            ]
        }))
        .unwrap();
        // 10 → 11 → 12 (removed) → 13: three steps, the newest the list has.
        let ids = |v: Vec<&RawFileUpdate>| v.iter().map(|u| (u.old_file_id, u.new_file_id)).collect::<Vec<_>>();
        assert_eq!(ids(mf.update_chain(10)), [(10, 11), (11, 12), (12, 13)]);
        assert_eq!(mf.newest_update(10).map(|f| f.file_id), Some(13));
        assert_eq!(mf.newest_update(11).map(|f| f.file_id), Some(13));
        assert_eq!(mf.newest_update(12).map(|f| f.file_id), Some(13), "a removed file's chain");
        // The end of a chain, a file outside any chain: nothing newer.
        assert_eq!(mf.newest_update(13), None);
        assert_eq!(mf.newest_update(20), None);
        // A circle 30 → 31 → 32 → 30 ends where it began: 32 is the newest, 30 never itself.
        assert_eq!(ids(mf.update_chain(30)), [(30, 31), (31, 32), (32, 30)]);
        assert_eq!(mf.newest_update(30).map(|f| f.file_id), Some(32));
        assert_eq!(ids(mf.update_chain(31)), [(31, 32), (32, 30), (30, 31)]);
        // From 31: 30 is not listed, 32 (60) is newer than 31 itself is not counted.
        assert_eq!(mf.newest_update(31).map(|f| f.file_id), Some(32));
        // Written and read back (the journal keeps it).
        let back: ModFiles = serde_json::from_str(&serde_json::to_string(&mf).unwrap()).unwrap();
        assert_eq!(back, mf);
        // A list without `file_updates`.
        let bare: ModFiles = serde_json::from_str(r#"{"files": [{"file_id": 1}]}"#).unwrap();
        assert_eq!((bare.files.len(), bare.newest_update(1)), (1, None));
    }

    #[test]
    fn graphql_url_and_requirement_nodes() {
        assert_eq!(graphql_url("https://api.nexusmods.com/v1"), "https://api.nexusmods.com/v2/graphql");
        assert_eq!(graphql_url("http://127.0.0.1:5000/v1/"), "http://127.0.0.1:5000/v2/graphql");
        let m = serde_json::json!({ "modRequirements": { "nexusRequirements": { "nodes": [
            { "id": "1", "modId": "13048", "modName": "PapyrusUtil SE", "url": "https://www.nexusmods.com/skyrimspecialedition/mods/13048", "notes": "[b]Required[/b]", "externalRequirement": false, "gameId": "1704" },
            { "id": "2", "modId": 0, "modName": "OSL Aroused", "url": "https://www.loverslab.com/topic/184743-x/", "notes": "", "externalRequirement": true, "gameId": null },
            { "id": "3", "modId": null, "modName": "", "url": null, "notes": "", "externalRequirement": false, "gameId": null }
        ] } } });
        let r = parse_requirements(&m);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].mod_id, r[0].mod_name.as_str(), r[0].game_id, r[0].external), (Some(13048), "PapyrusUtil SE", Some(1704), false));
        assert_eq!(r[0].notes, "Required");
        assert_eq!((r[1].mod_id, r[1].external, r[1].url.as_deref()), (None, true, Some("https://www.loverslab.com/topic/184743-x/")));
    }

    #[test]
    fn loopback_check_parses_the_real_host() {
        for ok in [
            "http://127.0.0.1:8080/v1",
            "http://127.0.0.1/v1",
            "https://127.0.0.1:443/v1",
            "http://localhost:1/v1",
            "http://LOCALHOST:65535/v1",
            "HTTP://LocalHost/v1",
            "http://[::1]:9000/v1",
            "http://[::1]/v1",
            "http://127.0.0.1:8080",
        ] {
            assert!(is_loopback_url(ok), "{ok} must be accepted");
        }
        for bad in [
            // The bypasses: the host is after `@`.
            "http://127.0.0.1:1@evil.example/v1",
            "http://[::1]@evil.example/v1",
            "http://localhost@evil.example/v1",
            "http://LOCALHOST:80@EVIL.EXAMPLE/v1",
            "http://127.0.0.1@[::2]/v1",
            // Any user info, even in front of a loopback host.
            "http://user:pw@127.0.0.1/v1",
            "http://evil.example@127.0.0.1/v1",
            "http://@localhost/v1",
            // Look-alike hosts and other forms of loopback addresses.
            "http://127.0.0.1.evil.example/v1",
            "http://localhost.evil.example/v1",
            "http://evil.example/127.0.0.1",
            "http://127.0.0.2/v1",
            "http://127.1/v1",
            "http://0x7f000001/v1",
            "http://[::ffff:127.0.0.1]/v1",
            "http://[0:0:0:0:0:0:0:1]/v1",
            "http://[::1%25eth0]/v1",
            "http://127%2e0.0.1/v1",
            // Bad ports, schemes, query, fragment, backslashes, junk.
            "http://127.0.0.1:0/v1",
            "http://127.0.0.1:99999/v1",
            "http://127.0.0.1:abc/v1",
            "ftp://127.0.0.1/v1",
            "file://localhost/v1",
            "//127.0.0.1/v1",
            "127.0.0.1:8080/v1",
            "http://127.0.0.1/v1?x=1",
            "http://127.0.0.1/v1#@evil.example",
            r"http://127.0.0.1\@evil.example/v1",
            "http://127.0.0.1 /v1",
            "https://api.nexusmods.com/v1",
            "",
        ] {
            assert!(!is_loopback_url(bad), "{bad} must be refused");
        }
    }

    #[test]
    fn the_api_base_override_needs_debug_or_qa_and_a_loopback_url() {
        let local = Some("http://127.0.0.1:4321/v1/");
        // Release build without the `qa` feature: the variable is ignored.
        assert_eq!(api_base_from(local, false), DEFAULT_API_BASE);
        // Debug / qa: a loopback URL is used (trailing slash dropped), anything else is not.
        assert_eq!(api_base_from(local, true), "http://127.0.0.1:4321/v1");
        assert_eq!(api_base_from(Some("http://127.0.0.1:1@evil.example/v1"), true), DEFAULT_API_BASE);
        assert_eq!(api_base_from(Some("http://[::1]@evil.example/v1"), true), DEFAULT_API_BASE);
        assert_eq!(api_base_from(Some("https://evil.example/v1"), true), DEFAULT_API_BASE);
        assert_eq!(api_base_from(None, true), DEFAULT_API_BASE);
        // The switch itself: on in debug builds and with `qa`, off in a plain release build.
        assert_eq!(env_overrides_allowed(), cfg!(debug_assertions) || cfg!(feature = "qa"));
    }

    #[test]
    fn rate_limit_headers_and_retry_after() {
        let now = 1_800_000_000;
        assert_eq!(parse_header_time("2027-01-15T08:00:00+00:00"), Some(1_800_000_000));
        assert_eq!(parse_header_time("2027-01-15 08:00:00 +0000"), Some(1_800_000_000));
        assert_eq!(parse_header_time("Fri, 15 Jan 2027 08:00:00 GMT"), Some(1_800_000_000));
        assert_eq!(parse_header_time("2027-01-15 08:00:00"), Some(1_800_000_000));
        assert_eq!(parse_header_time("soon"), None);
        let mut h = ureq::http::HeaderMap::new();
        assert_eq!(retry_after_secs(&h, now), None);
        h.insert("retry-after", "120".parse().unwrap());
        assert_eq!(retry_after_secs(&h, now), Some(120));
        h.insert("retry-after", "Fri, 15 Jan 2027 08:05:00 GMT".parse().unwrap());
        assert_eq!(retry_after_secs(&h, now), Some(300));
        h.insert("retry-after", "Fri, 15 Jan 2027 07:00:00 GMT".parse().unwrap());
        assert_eq!(retry_after_secs(&h, now), Some(0), "a date in the past");
        // Reset headers: the hourly one first, the daily one when the hour is unknown.
        let r = RateLimits {
            daily_remaining: Some(0),
            hourly_remaining: Some(0),
            hourly_reset: Some(now + 600),
            daily_reset: Some(now + 7200),
            ..Default::default()
        };
        assert_eq!(r.wait_secs(now), Some(600));
        let r = RateLimits {
            hourly_reset: None,
            ..r
        };
        assert_eq!(r.wait_secs(now), Some(7200));
        assert_eq!(RateLimits::default().wait_secs(now), None);
        let past = RateLimits {
            hourly_reset: Some(now - 5),
            ..Default::default()
        };
        assert_eq!(past.wait_secs(now), None);
    }
}
