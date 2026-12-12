//! A tiny Nexus Mods look-alike for tests: HTTP/1.1 on `127.0.0.1`, the API v1 endpoints DXMod
//! uses (`users/validate`, mod, files, file, `download_link`, `mods/updated`), the API v2
//! GraphQL query of a mod's requirements (`POST /v2/graphql`, answered from
//! [`MockServer::set_requirements`]) and a download server with byte ranges and an optional
//! slow pace. No real network, no real key.
//!
//! The translation search's queries are read back with its own parser
//! (`translations::gql::parse`) and answered from the v2 pages ([`MockServer::add_page`], plus
//! every v1 mod without a language): `mods(filter, count, offset)` with Nexus's filter rules
//! (several values of one list AND-ed, nested `filter: [{ op: OR, … }]`, `modId` refused without
//! `gameId` in the same object, `count` capped at 80, `nameStemmed` as "every word of the key in
//! the name"), `mod(modId, gameId)`, `modFiles(modId, gameId)` (the v1 files), requirements both
//! ways, the complexity limit (`QUERY_TOO_COMPLEX` above [`MockConfig::max_complexity`]), a 429
//! after N GraphQL requests, errors of one alias (no data for it, an error inside its data, or one
//! that takes the whole answer).
//!
//! Endorsements and tracking (`crate::marks`) are kept per (domain, mod id) for any game domain:
//! `POST games/<domain>/mods/<id>/endorse|abstain.json` (`{"Version"}` required), `POST` / `DELETE
//! user/tracked_mods.json?domain_name=` (`{"mod_id"}`), `GET user/endorsements.json` and
//! `user/tracked_mods.json`; answers in Nexus's shape (`{"message", "status"}`, MO2's tracking
//! messages); a mod can be given a Nexus refusal ([`MockConfig::mark_refusals`]) or a status
//! ([`MockConfig::mark_status`]: 401, 429…).
//!
//! Collections ([`MockServer::add_collection`]): the public `collectionRevision` query (answered
//! without a key), `GET /v2/collections/<slug>/revisions/<n>/download_link` (with the key) and the
//! archive on the download server.
//!
//! Built for the crate's tests and, with the `mock` feature, for the app's tests.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{Value, json};

mod v2;

/// A mod known to the mock.
#[derive(Debug, Clone)]
pub struct MockMod {
    pub mod_id: i64,
    pub name: String,
    pub version: String,
    pub category_id: i64,
    pub author: String,
    pub summary: String,
}

/// A mod page of API v2 (what the translation search reads).
#[derive(Debug, Clone, Default)]
pub struct MockPage {
    pub mod_id: i64,
    pub name: String,
    pub version: String,
    pub author: String,
    /// `languageName` («Russian»…); `None` = not set.
    pub language: Option<String>,
    pub adult: bool,
    pub created_at: String,
    pub updated_at: String,
    pub downloads: i64,
}

impl MockPage {
    /// A Russian page.
    pub fn russian(mod_id: i64, name: &str, version: &str, updated_at: &str) -> MockPage {
        MockPage {
            mod_id,
            name: name.into(),
            version: version.into(),
            author: "Mock Translator".into(),
            language: Some("Russian".into()),
            adult: false,
            created_at: "2025-01-01T00:00:00Z".into(),
            updated_at: updated_at.into(),
            downloads: 100,
        }
    }

    /// An English page.
    pub fn english(mod_id: i64, name: &str, version: &str) -> MockPage {
        MockPage {
            mod_id,
            name: name.into(),
            version: version.into(),
            author: "Mock Author".into(),
            language: Some("English".into()),
            adult: false,
            created_at: "2024-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            downloads: 5000,
        }
    }
}

/// A file known to the mock.
#[derive(Debug, Clone)]
pub struct MockFile {
    pub mod_id: i64,
    pub file_id: i64,
    /// File title.
    pub name: String,
    /// File name on the download server.
    pub file_name: String,
    pub version: String,
    /// 1 main, 2 update, 3 optional…
    pub category_id: i64,
    pub data: Vec<u8>,
}

/// A collection known to the mock (any game domain): revisions `1..=latest`, all published unless
/// [`MockCollection::statuses`] says otherwise; every revision's archive is [`MockCollection::archive`].
#[derive(Debug, Clone)]
pub struct MockCollection {
    pub domain: String,
    pub slug: String,
    pub name: String,
    pub author: String,
    pub summary: Option<String>,
    pub latest: u32,
    /// `revisionStatus` of single revisions (`retracted`, `draft`); `null` latest when the latest
    /// one is not published is not modelled.
    pub statuses: HashMap<u32, String>,
    pub adult: bool,
    pub game_versions: Vec<String>,
    pub total_size: Option<u64>,
    pub install_notes: Option<String>,
    pub mods: usize,
    pub optional_mods: usize,
    /// The `download_link` answer as `{"download_link": {...}}` instead of `download_links`.
    pub single_link: bool,
    pub archive: Vec<u8>,
}

impl MockCollection {
    pub fn new(domain: &str, slug: &str, name: &str, author: &str, latest: u32, archive: Vec<u8>) -> MockCollection {
        MockCollection {
            domain: domain.into(),
            slug: slug.into(),
            name: name.into(),
            author: author.into(),
            summary: Some("Тестовая коллекция.".into()),
            latest,
            statuses: HashMap::new(),
            adult: false,
            game_versions: vec!["1.6.1170.0".into()],
            total_size: Some(1 << 30),
            install_notes: None,
            mods: 3,
            optional_mods: 1,
            single_link: false,
            archive,
        }
    }
}

/// `modFiles[].sqid` of a file.
pub fn sqid(file_id: i64) -> String {
    format!("Sq{file_id:07}")
}

/// `modFiles[].date` / `uploaded_timestamp` of a file (Unix seconds).
pub fn file_date(file_id: i64) -> i64 {
    1_763_000_000 + file_id
}

/// Behaviour of the mock (change it with [`MockServer::set`]).
#[derive(Debug, Clone)]
pub struct MockConfig {
    /// The only API key the mock accepts.
    pub api_key: String,
    pub user_id: i64,
    pub user_name: String,
    pub premium: bool,
    /// The nxm `key` free downloads must carry.
    pub nxm_key: String,
    /// Bytes per write of the download server.
    pub cdn_chunk: usize,
    /// Pause after every chunk (slow downloads for pause / cancel tests).
    pub cdn_delay: Duration,
    /// Byte ranges supported.
    pub ranges: bool,
    /// The next N download requests get 403 (an expired download link).
    pub refuse_cdn: u32,
    pub daily_remaining: i64,
    pub hourly_remaining: i64,
    /// Every API call answers 429.
    pub rate_limited: bool,
    /// `Retry-After` (seconds) sent with a 429.
    pub retry_after: Option<u64>,
    /// `mods/updated.json`: (mod id, latest file update).
    pub updated: Vec<(i64, i64)>,
    /// Download servers per `download_link` answer (all serve the same file).
    pub mirrors: usize,
    /// The first N download servers answer 503.
    pub failing_mirrors: usize,
    /// Mods whose info answers 403 (hidden by the author, for example).
    pub forbidden_mods: Vec<i64>,
    /// `download_link` gives the file name in the CDN path as it is (spaces, Cyrillic), as
    /// Nexus does for older files; else percent-encoded.
    pub raw_cdn_names: bool,
    /// GraphQL queries above this complexity are refused (`QUERY_TOO_COMPLEX`).
    pub max_complexity: u32,
    /// After this many GraphQL requests, every further one answers 429.
    pub graphql_429_after: Option<usize>,
    /// `modFiles[].date` as ISO text instead of Unix seconds.
    pub iso_file_dates: bool,
    /// Pause before every GraphQL answer (stop tests).
    pub graphql_delay: Duration,
    /// GraphQL aliases answered with an error of their own (no data for them).
    pub fail_aliases: Vec<String>,
    /// GraphQL aliases answered with data whose last list item is null, and an error inside.
    pub nested_aliases: Vec<String>,
    /// GraphQL aliases whose error takes the whole answer with it (`data: null`).
    pub null_aliases: Vec<String>,
    /// Files whose `sizeInBytes` is null.
    pub null_sizes: Vec<i64>,
    /// Files whose API v1 `size_in_bytes` and `size_kb` are 0 (as Nexus lists some tiny files).
    pub zero_sizes: Vec<i64>,
    /// `status` of API v2 pages that are not «published».
    pub page_status: HashMap<i64, String>,
    /// Endorse / abstain of these mods (any domain) is refused with 403 and this Nexus code in
    /// `message` (`NOT_DOWNLOADED_MOD`, `TOO_SOON_AFTER_DOWNLOAD`, `IS_OWN_MOD`).
    pub mark_refusals: HashMap<i64, String>,
    /// Every mark request of these mods (endorse, abstain, track, untrack) answers this status
    /// (401 as a refused key, 429 as the limit, 5xx as a server error).
    pub mark_status: HashMap<i64, u16>,
    /// `files.json` → `file_updates`: (mod id, old file id, new file id), in this order; the link's
    /// `uploaded_timestamp` is the new file's [`file_date`].
    pub file_updates: Vec<(i64, i64, i64)>,
    /// `files.json` of these mods answers this status (the files themselves still download).
    pub files_status: HashMap<i64, u16>,
    /// `download_link` of these files answers this status (404 removed, 410 gone, 403 hidden) while
    /// `files.json` still lists them.
    pub refused_files: HashMap<i64, u16>,
}

impl Default for MockConfig {
    fn default() -> MockConfig {
        MockConfig {
            api_key: "mock-api-key-0001".into(),
            user_id: 4242,
            user_name: "MockUser".into(),
            premium: false,
            nxm_key: "mock-nxm-key".into(),
            cdn_chunk: 64 * 1024,
            cdn_delay: Duration::ZERO,
            ranges: true,
            refuse_cdn: 0,
            daily_remaining: 19_000,
            hourly_remaining: 480,
            rate_limited: false,
            retry_after: None,
            updated: Vec::new(),
            mirrors: 1,
            failing_mirrors: 0,
            forbidden_mods: Vec::new(),
            raw_cdn_names: false,
            max_complexity: crate::translations::gql::COMPLEXITY_LIMIT,
            graphql_429_after: None,
            iso_file_dates: false,
            graphql_delay: Duration::ZERO,
            fail_aliases: Vec::new(),
            nested_aliases: Vec::new(),
            null_aliases: Vec::new(),
            null_sizes: Vec::new(),
            zero_sizes: Vec::new(),
            page_status: HashMap::new(),
            mark_refusals: HashMap::new(),
            mark_status: HashMap::new(),
            file_updates: Vec::new(),
            files_status: HashMap::new(),
            refused_files: HashMap::new(),
        }
    }
}

/// One request the mock answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestLog {
    /// `GET`, `POST`, `DELETE`…
    pub method: String,
    /// Path without the query.
    pub path: String,
    /// The query (`key=...&expires=...` for nxm downloads).
    pub query: String,
    pub had_api_key: bool,
    pub range: Option<String>,
    pub status: u16,
    /// The request body (lossy UTF-8).
    pub body: String,
}

struct State {
    cfg: MockConfig,
    mods: HashMap<i64, MockMod>,
    files: Vec<MockFile>,
    /// API v2 requirement nodes per mod (as GraphQL sends them).
    requirements: HashMap<i64, Vec<Value>>,
    /// API v2 pages.
    pages: HashMap<i64, MockPage>,
    /// GraphQL query texts, in order.
    queries: Vec<String>,
    /// GraphQL requests answered (not refused by the key or a 429).
    graphql_count: usize,
    log: Vec<RequestLog>,
    /// Endorsement status per (domain, mod id).
    endorsements: HashMap<(String, i64), String>,
    /// Tracked mods (domain, mod id).
    tracked: std::collections::BTreeSet<(String, i64)>,
    collections: Vec<MockCollection>,
}

/// The running mock; stopped on drop.
pub struct MockServer {
    /// `http://127.0.0.1:<port>`.
    pub base: String,
    /// `<base>/v1` (for `DXMOD_NEXUS_API_BASE` / [`crate::ClientConfig`]).
    pub api_base: String,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl MockServer {
    pub fn start(cfg: MockConfig) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the mock server");
        let port = listener.local_addr().expect("mock address").port();
        let base = format!("http://127.0.0.1:{port}");
        let state = Arc::new(Mutex::new(State {
            cfg,
            mods: HashMap::new(),
            files: Vec::new(),
            requirements: HashMap::new(),
            pages: HashMap::new(),
            queries: Vec::new(),
            graphql_count: 0,
            log: Vec::new(),
            endorsements: HashMap::new(),
            tracked: std::collections::BTreeSet::new(),
            collections: Vec::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (st, sp, b) = (state.clone(), stop.clone(), base.clone());
        let thread = std::thread::spawn(move || {
            for conn in listener.incoming() {
                if sp.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                let (st, sp, b) = (st.clone(), sp.clone(), b.clone());
                std::thread::spawn(move || {
                    let _ = handle(conn, &st, &sp, &b);
                });
            }
        });
        MockServer {
            api_base: format!("{base}/v1"),
            base,
            state,
            stop,
            thread: Some(thread),
        }
    }

    pub fn add_mod(&self, m: MockMod) {
        lock(&self.state).mods.insert(m.mod_id, m);
    }

    pub fn add_file(&self, f: MockFile) {
        lock(&self.state).files.push(f);
    }

    /// A collection (replaces one of the same domain and slug).
    pub fn add_collection(&self, c: MockCollection) {
        let mut st = lock(&self.state);
        st.collections.retain(|x| !(x.domain == c.domain && x.slug == c.slug));
        st.collections.push(c);
    }

    /// Changes a collection added before.
    pub fn set_collection(&self, slug: &str, f: impl FnOnce(&mut MockCollection)) {
        if let Some(c) = lock(&self.state).collections.iter_mut().find(|c| c.slug == slug) {
            f(c);
        }
    }

    /// The requirements the mod's page lists (API v2): (required mod id, its name, notes); id 0
    /// makes an external requirement (a LoversLab page).
    pub fn set_requirements(&self, mod_id: i64, reqs: &[(i64, &str, &str)]) {
        let nodes = reqs
            .iter()
            .enumerate()
            .map(|(i, (id, name, notes))| {
                let external = *id == 0;
                json!({
                    "id": (i + 1).to_string(),
                    "modId": if external { Value::Null } else { Value::String(id.to_string()) },
                    "modName": name,
                    "url": if external { "https://www.loverslab.com/topic/184743-osl-aroused/".to_string() } else { format!("https://www.nexusmods.com/skyrimspecialedition/mods/{id}") },
                    "notes": notes,
                    "externalRequirement": external,
                    "gameId": if external { Value::Null } else { Value::String("1704".into()) },
                })
            })
            .collect();
        lock(&self.state).requirements.insert(mod_id, nodes);
    }

    /// An API v2 page (the translation search; a v1 mod of the same id is not changed).
    pub fn add_page(&self, p: MockPage) {
        lock(&self.state).pages.insert(p.mod_id, p);
    }

    /// The GraphQL query texts received so far (refused ones included).
    pub fn graphql_queries(&self) -> Vec<String> {
        lock(&self.state).queries.clone()
    }

    /// The account's endorsement of a mod (`Endorsed`, `Abstained`, `Undecided`…; `None` removes it).
    pub fn set_endorsement(&self, domain: &str, mod_id: i64, status: Option<&str>) {
        let mut st = lock(&self.state);
        match status {
            Some(s) => st.endorsements.insert((domain.to_string(), mod_id), s.to_string()),
            None => st.endorsements.remove(&(domain.to_string(), mod_id)),
        };
    }

    /// The account's endorsement status of a mod.
    pub fn endorsement(&self, domain: &str, mod_id: i64) -> Option<String> {
        lock(&self.state).endorsements.get(&(domain.to_string(), mod_id)).cloned()
    }

    /// Tracks a mod (or not).
    pub fn set_tracked(&self, domain: &str, mod_id: i64, tracked: bool) {
        let mut st = lock(&self.state);
        let key = (domain.to_string(), mod_id);
        if tracked {
            st.tracked.insert(key);
        } else {
            st.tracked.remove(&key);
        }
    }

    /// Whether the account tracks a mod.
    pub fn is_tracked(&self, domain: &str, mod_id: i64) -> bool {
        lock(&self.state).tracked.contains(&(domain.to_string(), mod_id))
    }

    /// Changes the behaviour.
    pub fn set(&self, f: impl FnOnce(&mut MockConfig)) {
        f(&mut lock(&self.state).cfg);
    }

    /// Every request so far.
    pub fn requests(&self) -> Vec<RequestLog> {
        lock(&self.state).log.clone()
    }

    /// Requests whose path ends with `suffix`.
    pub fn count(&self, suffix: &str) -> usize {
        lock(&self.state)
            .log
            .iter()
            .filter(|r| r.path.ends_with(suffix))
            .count()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accept loop.
        let _ = TcpStream::connect(self.base.trim_start_matches("http://"));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Request {
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_request(conn: &TcpStream) -> std::io::Result<Request> {
    let mut reader = BufReader::new(conn.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let method = line.split_whitespace().next().unwrap_or("GET").to_ascii_uppercase();
    let target = line.split_whitespace().nth(1).unwrap_or("/").to_string();
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let mut body = Vec::new();
    if let Some(n) = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()) {
        body.resize(n.min(1 << 20), 0);
        reader.read_exact(&mut body)?;
    }
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    Ok(Request {
        method,
        path: path.to_string(),
        query: query.to_string(),
        headers,
        body,
    })
}

fn respond(
    conn: &mut TcpStream,
    status: u16,
    headers: &[(String, String)],
    body: &[u8],
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        206 => "Partial Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        416 => "Range Not Satisfiable",
        429 => "Too Many Requests",
        _ => "Status",
    };
    let mut head = format!("HTTP/1.1 {status} {reason}\r\nConnection: close\r\n");
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    conn.write_all(head.as_bytes())?;
    conn.write_all(body)?;
    conn.flush()
}

fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query
        .split('&')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
}

fn encode_path(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn file_json(f: &MockFile, zero_size: bool) -> Value {
    let (size_kb, size_in_bytes) = if zero_size {
        (0, 0)
    } else {
        ((f.data.len() as u64).div_ceil(1024), f.data.len() as u64)
    };
    json!({
        "file_id": f.file_id,
        "name": f.name,
        "version": f.version,
        "category_id": f.category_id,
        "category_name": match f.category_id { 1 => "MAIN", 2 => "UPDATE", 3 => "OPTIONAL", 4 => "OLD_VERSION", 7 => "ARCHIVED", _ => "MISCELLANEOUS" },
        "is_primary": f.category_id == 1,
        "file_name": f.file_name,
        "uploaded_timestamp": file_date(f.file_id),
        "description": format!("[b]{}[/b] for tests", f.name),
        "size_kb": size_kb,
        "size_in_bytes": size_in_bytes,
        "mod_version": f.version,
    })
}

fn handle(
    mut conn: TcpStream,
    state: &Arc<Mutex<State>>,
    stop: &AtomicBool,
    base: &str,
) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(10)))?;
    let req = read_request(&conn)?;
    let had_api_key = req.headers.contains_key("apikey");
    let range = req.headers.get("range").cloned();
    let log = |state: &Arc<Mutex<State>>, status: u16| {
        lock(state).log.push(RequestLog {
            method: req.method.clone(),
            path: req.path.clone(),
            query: req.query.clone(),
            had_api_key,
            range: range.clone(),
            status,
            body: String::from_utf8_lossy(&req.body).into_owned(),
        });
    };
    if let Some(rest) = req.path.strip_prefix("/cdn/") {
        let mirror = query_value(&req.query, "mirror").and_then(|m| m.parse::<usize>().ok());
        return serve_cdn(&mut conn, state, stop, rest, mirror, range.as_deref(), &log);
    }
    let json_ok = |v: Value| (200u16, serde_json::to_vec(&v).unwrap_or_default());
    let error = |code: u16, m: &str| (code, serde_json::to_vec(&json!({"code": code, "message": m})).unwrap_or_default());
    let graphql = req.path == "/v2/graphql";
    let (status, body, rate, retry_after, delay) = {
        let mut st = lock(state);
        let cfg = st.cfg.clone();
        if graphql {
            let q: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            st.queries.push(q["query"].as_str().unwrap_or("").to_string());
        }
        let public = graphql && is_collection_query(&req.body);
        let (status, body) = if public {
            // The public collection query: answered with or without a key.
            if cfg.rate_limited {
                error(429, "Rate limit exceeded")
            } else {
                st.graphql_count += 1;
                json_ok(collection_revision_answer(&st, &req.body, base))
            }
        } else if req.headers.get("apikey").map(String::as_str) != Some(cfg.api_key.as_str()) {
            error(401, "Please provide a valid API Key")
        } else if cfg.rate_limited || (graphql && cfg.graphql_429_after.is_some_and(|n| st.graphql_count >= n)) {
            error(429, "Rate limit exceeded")
        } else {
            st.cfg.daily_remaining -= 1;
            st.cfg.hourly_remaining -= 1;
            if graphql {
                st.graphql_count += 1;
            }
            match route_marks(&mut st, &req) {
                Some(answer) => answer,
                None => route(&st, &req, base, json_ok, error),
            }
        };
        let delay = if graphql { cfg.graphql_delay } else { Duration::ZERO };
        (status, body, (st.cfg.daily_remaining, st.cfg.hourly_remaining), cfg.retry_after, delay)
    };
    if !delay.is_zero() {
        std::thread::sleep(delay);
    }
    log(state, status);
    let mut headers = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("x-rl-daily-limit".to_string(), "20000".to_string()),
        ("x-rl-daily-remaining".to_string(), rate.0.to_string()),
        ("x-rl-hourly-limit".to_string(), "500".to_string()),
        ("x-rl-hourly-remaining".to_string(), rate.1.to_string()),
    ];
    if status == 429
        && let Some(secs) = retry_after
    {
        headers.push(("Retry-After".to_string(), secs.to_string()));
    }
    respond(&mut conn, status, &headers, &body)
}

/// Endorsements and tracking (see the module docs); `None` for other paths.
fn route_marks(st: &mut State, req: &Request) -> Option<(u16, Vec<u8>)> {
    let answer = |code: u16, v: Value| Some((code, serde_json::to_vec(&v).unwrap_or_default()));
    let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
    let user = st.cfg.user_id;
    let path = req.path.trim_end_matches(".json");
    let forced = |st: &State, id: i64| {
        st.cfg.mark_status.get(&id).map(|&code| match code {
            401 => (401, serde_json::to_vec(&json!({"code": 401, "message": "Please provide a valid API Key"})).unwrap_or_default()),
            429 => (429, serde_json::to_vec(&json!({"code": 429, "message": "Rate limit exceeded"})).unwrap_or_default()),
            c => (c, serde_json::to_vec(&json!({"code": c, "message": "Mock failure"})).unwrap_or_default()),
        })
    };
    if path == "/v1/user/endorsements" && req.method == "GET" {
        let list: Vec<Value> = st
            .endorsements
            .iter()
            .map(|((d, id), status)| json!({"mod_id": id, "domain_name": d, "date": 1_763_000_000, "version": "1.0", "status": status}))
            .collect();
        return answer(200, Value::Array(list));
    }
    if path == "/v1/user/tracked_mods" {
        if req.method == "GET" {
            let list: Vec<Value> = st.tracked.iter().map(|(d, id)| json!({"mod_id": id, "domain_name": d})).collect();
            return answer(200, Value::Array(list));
        }
        let domain = query_value(&req.query, "domain_name").unwrap_or("").to_string();
        let Some(id) = body["mod_id"].as_i64() else {
            return answer(400, json!({"code": 400, "message": "mod_id is required"}));
        };
        if domain.is_empty() {
            return answer(400, json!({"code": 400, "message": "domain_name is required"}));
        }
        if let Some(r) = forced(st, id) {
            return Some(r);
        }
        let key = (domain, id);
        return match req.method.as_str() {
            "POST" if st.tracked.contains(&key) => answer(200, json!({"message": format!("User {user} is already Tracking Mod: {id}")})),
            "POST" => {
                st.tracked.insert(key);
                answer(201, json!({"message": format!("User {user} is now Tracking Mod: {id}")}))
            }
            "DELETE" if st.tracked.remove(&key) => answer(200, json!({"message": format!("User {user} is no longer tracking {id}")})),
            "DELETE" => answer(404, json!({"code": 404, "message": "Users is not tracking mod. Unable to untrack."})),
            _ => answer(405, json!({"code": 405, "message": "Method not allowed"})),
        };
    }
    let rest = path.strip_prefix("/v1/games/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [domain, "mods", id, verb @ ("endorse" | "abstain")] = parts.as_slice() else {
        return None;
    };
    let Ok(id) = id.parse::<i64>() else {
        return answer(404, json!({"code": 404, "message": "Mod not found"}));
    };
    if req.method != "POST" {
        return answer(405, json!({"code": 405, "message": "Method not allowed"}));
    }
    if let Some(r) = forced(st, id) {
        return Some(r);
    }
    if let Some(code) = st.cfg.mark_refusals.get(&id) {
        return answer(403, json!({"code": 403, "message": code}));
    }
    if body["Version"].as_str().is_none_or(|v| v.trim().is_empty()) {
        return answer(400, json!({"code": 400, "message": "You must provide a version"}));
    }
    let status = if *verb == "endorse" { "Endorsed" } else { "Abstained" };
    st.endorsements.insert((domain.to_string(), id), status.to_string());
    answer(200, json!({"message": "Updated endorse status", "status": status}))
}

/// A GraphQL body asking for `collectionRevision`.
fn is_collection_query(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|q| q["query"].as_str().map(|s| s.contains("collectionRevision")))
        .unwrap_or(false)
}

/// `collectionRevision(slug, domainName, revision?)` from the mock's collections.
fn collection_revision_answer(st: &State, body: &[u8], _base: &str) -> Value {
    let q: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let v = &q["variables"];
    let slug = v["slug"].as_str().unwrap_or("");
    let domain = v["domainName"].as_str().unwrap_or("");
    let not_found = || {
        json!({"data": {"collectionRevision": null}, "errors": [{"message": "Collection revision not found", "extensions": {"code": "NOT_FOUND"}, "path": ["collectionRevision"]}]})
    };
    let Some(c) = st.collections.iter().find(|c| c.slug == slug && c.domain.eq_ignore_ascii_case(domain)) else {
        return not_found();
    };
    let n = match v["revision"].as_u64() {
        Some(n) if n >= 1 && n <= u64::from(c.latest) => n as u32,
        Some(_) => return not_found(),
        None => c.latest,
    };
    let status = c.statuses.get(&n).cloned().unwrap_or_else(|| "published".into());
    let mut files: Vec<Value> = (0..c.mods).map(|_| json!({"optional": false})).collect();
    files.extend((0..c.optional_mods).map(|_| json!({"optional": true})));
    json!({"data": {"collectionRevision": {
        "revisionNumber": n,
        "revisionStatus": status,
        "adultContent": c.adult,
        "totalSize": c.total_size,
        "installationInfo": c.install_notes,
        "downloadLink": format!("/v2/collections/{}/revisions/{n}/download_link", c.slug),
        "gameVersions": c.game_versions.iter().map(|g| json!({"reference": g})).collect::<Vec<_>>(),
        "collection": {
            "name": c.name,
            "summary": c.summary,
            "user": {"name": c.author},
            "latestPublishedRevision": {"revisionNumber": c.latest},
        },
        "modFiles": files,
    }}})
}

/// `GET /v2/collections/<slug>/revisions/<n>/download_link` (with the key).
fn collection_link(st: &State, path: &str, base: &str) -> Option<(u16, Value)> {
    let rest = path.strip_prefix("/v2/collections/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [slug, "revisions", n, "download_link"] = parts.as_slice() else {
        return Some((404, json!({"code": 404, "message": "Not found"})));
    };
    let n: u32 = n.parse().ok()?;
    let Some(c) = st.collections.iter().find(|c| c.slug == *slug && n >= 1 && n <= c.latest) else {
        return Some((404, json!({"code": 404, "message": "Collection revision not found"})));
    };
    if c.statuses.get(&n).is_some_and(|s| s == "retracted") {
        return Some((404, json!({"code": 404, "message": "Revision retracted"})));
    }
    let link = json!({"name": "Mock CDN", "short_name": "Mock", "URI": format!("{base}/cdn/collection/{slug}/{n}.7z")});
    Some((
        200,
        if c.single_link { json!({"download_link": link}) } else { json!({"download_links": [link]}) },
    ))
}

fn route(
    st: &State,
    req: &Request,
    base: &str,
    ok: impl Fn(Value) -> (u16, Vec<u8>),
    error: impl Fn(u16, &str) -> (u16, Vec<u8>),
) -> (u16, Vec<u8>) {
    let cfg = &st.cfg;
    if req.path.starts_with("/v2/collections/") {
        return match collection_link(st, &req.path, base) {
            Some((200, v)) => ok(v),
            Some((code, v)) => (code, serde_json::to_vec(&v).unwrap_or_default()),
            None => error(404, "Not found"),
        };
    }
    if req.path == "/v2/graphql" {
        let q: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
        if q["variables"]["modId"].is_null() {
            // The translation search: DXMod's own queries, read back.
            return ok(v2::answer(st, q["query"].as_str().unwrap_or("")));
        }
        // A mod's requirements (`variables.modId`).
        let id = q["variables"]["modId"]
            .as_str()
            .and_then(|s| s.parse::<i64>().ok())
            .or_else(|| q["variables"]["modId"].as_i64())
            .unwrap_or(0);
        if !q["query"].as_str().is_some_and(|s| s.contains("nexusRequirements")) {
            return ok(json!({"data": null, "errors": [{"message": "Unknown query"}]}));
        }
        return match st.mods.get(&id) {
            Some(m) => {
                let nodes = st.requirements.get(&id).cloned().unwrap_or_default();
                ok(json!({"data": {"mod": {
                    "modId": id,
                    "name": m.name,
                    "modRequirements": {"nexusRequirements": {"nodes": nodes}},
                }}}))
            }
            None => ok(json!({"data": {"mod": null}, "errors": [{"message": "Mod not found"}]})),
        };
    }
    if req.path == "/v1/users/validate.json" {
        return ok(json!({
            "user_id": cfg.user_id,
            "key": "never-echoed",
            "name": cfg.user_name,
            "is_premium": cfg.premium,
            "is_supporter": cfg.premium,
            "email": "",
            "profile_url": "https://avatars.example.invalid/u.png",
        }));
    }
    let Some(rest) = req.path.strip_prefix("/v1/games/skyrimspecialedition/mods/") else {
        return error(404, "Not found");
    };
    if rest == "updated.json" {
        return ok(Value::Array(
            cfg.updated
                .iter()
                .map(|(id, t)| json!({"mod_id": id, "latest_file_update": t, "latest_mod_activity": t}))
                .collect(),
        ));
    }
    let rest = rest.trim_end_matches(".json");
    let parts: Vec<&str> = rest.split('/').collect();
    let num = |s: &str| s.parse::<i64>().ok();
    if parts.first().and_then(|m| num(m)).is_some_and(|id| cfg.forbidden_mods.contains(&id)) {
        return error(403, "This mod is not available");
    }
    match parts.as_slice() {
        [m] => match num(m).and_then(|id| st.mods.get(&id)) {
            Some(m) => ok(json!({
                "mod_id": m.mod_id,
                "name": m.name,
                "summary": m.summary,
                "picture_url": null,
                "category_id": m.category_id,
                "version": m.version,
                "endorsement_count": 77,
                "updated_timestamp": 1_763_000_000,
                "author": m.author,
                "uploaded_by": m.author,
                "uploaded_users_profile_url": "https://www.nexusmods.com/users/1",
                "contains_adult_content": false,
                "status": "published",
                "available": true,
            })),
            None => error(404, "Mod not found"),
        },
        [m, "files"] => {
            let id = num(m).unwrap_or(0);
            if !st.mods.contains_key(&id) {
                return error(404, "Mod not found");
            }
            if let Some(&code) = cfg.files_status.get(&id) {
                return error(code, "Files are not available");
            }
            let files: Vec<Value> = st.files.iter().filter(|f| f.mod_id == id)
                .map(|f| file_json(f, st.cfg.zero_sizes.contains(&f.file_id)))
                .collect();
            let name_of = |fid: i64| st.files.iter().find(|f| f.file_id == fid).map(|f| f.file_name.clone());
            let updates: Vec<Value> = cfg
                .file_updates
                .iter()
                .filter(|(m, _, _)| *m == id)
                .map(|&(_, old, new)| json!({
                    "old_file_id": old,
                    "new_file_id": new,
                    "old_file_name": name_of(old),
                    "new_file_name": name_of(new),
                    "uploaded_timestamp": file_date(new),
                    "uploaded_time": "2025-11-13T00:00:00.000+00:00",
                }))
                .collect();
            ok(json!({"files": files, "file_updates": updates}))
        }
        [m, "files", f] => match st
            .files
            .iter()
            .find(|x| Some(x.mod_id) == num(m) && Some(x.file_id) == num(f))
        {
            Some(f) => ok(file_json(f, st.cfg.zero_sizes.contains(&f.file_id))),
            None => error(404, "File not found"),
        },
        [m, "files", f, "download_link"] => {
            let Some(file) = st
                .files
                .iter()
                .find(|x| Some(x.mod_id) == num(m) && Some(x.file_id) == num(f))
            else {
                return error(404, "File not found");
            };
            if let Some(&code) = cfg.refused_files.get(&file.file_id) {
                return error(code, "This file is not available");
            }
            if !cfg.premium {
                let key = query_value(&req.query, "key");
                let expires = query_value(&req.query, "expires").and_then(|e| e.parse::<i64>().ok());
                let now = crate::now_secs();
                if key != Some(cfg.nxm_key.as_str()) || expires.is_none_or(|e| e <= now) {
                    return error(
                        403,
                        "You don't have permission to get download links from the API without visting nexusmods.com - this is for premium users only.",
                    );
                }
            }
            let name = if cfg.raw_cdn_names {
                file.file_name.clone()
            } else {
                encode_path(&file.file_name)
            };
            let uri = format!(
                "{base}/cdn/{}/{}/{name}?token=signed-cdn-token&expires=9999999999",
                file.mod_id, file.file_id,
            );
            let links: Vec<Value> = (0..cfg.mirrors.max(1))
                .map(|i| json!({"name": format!("Mock CDN {i}"), "short_name": format!("Mock{i}"), "URI": format!("{uri}&mirror={i}")}))
                .collect();
            ok(Value::Array(links))
        }
        _ => error(404, "Not found"),
    }
}

fn serve_cdn(
    conn: &mut TcpStream,
    state: &Arc<Mutex<State>>,
    stop: &AtomicBool,
    rest: &str,
    mirror: Option<usize>,
    range: Option<&str>,
    log: &dyn Fn(&Arc<Mutex<State>>, u16),
) -> std::io::Result<()> {
    let parts: Vec<&str> = rest.split('/').collect();
    let num = |i: usize| parts.get(i).and_then(|s| s.parse::<i64>().ok());
    let (data, cfg, refuse) = {
        let mut st = lock(state);
        let data = match parts.as_slice() {
            ["collection", slug, _] => st.collections.iter().find(|c| c.slug == *slug).map(|c| c.archive.clone()),
            _ => st
                .files
                .iter()
                .find(|f| Some(f.mod_id) == num(0) && Some(f.file_id) == num(1))
                .map(|f| f.data.clone()),
        };
        let refuse = st.cfg.refuse_cdn > 0;
        if refuse {
            st.cfg.refuse_cdn -= 1;
        }
        (data, st.cfg.clone(), refuse)
    };
    let Some(data) = data else {
        log(state, 404);
        return respond(conn, 404, &[], b"not found");
    };
    if refuse {
        log(state, 403);
        return respond(conn, 403, &[], b"link expired");
    }
    if mirror.is_some_and(|m| m < cfg.failing_mirrors) {
        log(state, 503);
        return respond(conn, 503, &[], b"server busy");
    }
    let len = data.len() as u64;
    let start = range
        .filter(|_| cfg.ranges)
        .and_then(|r| r.strip_prefix("bytes="))
        .and_then(|r| r.split('-').next())
        .and_then(|s| s.trim().parse::<u64>().ok());
    if let Some(s) = start
        && s >= len
    {
        log(state, 416);
        return respond(conn, 416, &[("Content-Range".into(), format!("bytes */{len}"))], b"");
    }
    let (status, from) = match start {
        Some(s) => (206u16, s),
        None => (200u16, 0),
    };
    log(state, status);
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n",
        if status == 206 { "Partial Content" } else { "OK" },
        len - from
    );
    if cfg.ranges {
        head.push_str("Accept-Ranges: bytes\r\n");
    }
    if status == 206 {
        head.push_str(&format!("Content-Range: bytes {from}-{}/{len}\r\n", len - 1));
    }
    head.push_str("\r\n");
    conn.write_all(head.as_bytes())?;
    for chunk in data[from as usize..].chunks(cfg.cdn_chunk.max(1)) {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        conn.write_all(chunk)?;
        conn.flush()?;
        if !cfg.cdn_delay.is_zero() {
            std::thread::sleep(cfg.cdn_delay);
        }
    }
    // Let the client read everything before the socket closes.
    let _ = conn.shutdown(std::net::Shutdown::Write);
    let mut sink = [0u8; 64];
    let _ = conn.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = conn.read(&mut sink);
    Ok(())
}
