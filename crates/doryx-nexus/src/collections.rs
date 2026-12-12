//! Nexus collections (DXMod «Коллекции Nexus», stage E1): links to a collection, its revision
//! through the public API v2 GraphQL query `collectionRevision` (no key is sent: the data is
//! public), the link to the collection's own archive (`GET https://api.nexusmods.com<downloadLink>`
//! with the key, as node-nexus-api's `getCollectionDownloadLink`) and the archive's download.
//!
//! The account's 18+ setting is followed: `viewAdultContent` is never sent. Mod files are not
//! downloaded here.
//!
//! Field names (`collectionRevision(slug, revision, domainName)`, `revisionNumber`,
//! `revisionStatus`, `adultContent`, `totalSize`, `installationInfo`, `downloadLink`,
//! `gameVersions { reference }`, `collection { name summary user { name } latestPublishedRevision
//! { revisionNumber } }`, `modFiles { optional }`) follow node-nexus-api `src/types.ts` (`IRevision`,
//! `ICollection`, `IGraphUser`, `ICollectionRevisionMod`, `IGameVersion`) and its `Nexus.ts`
//! (`$slug: String!`, `$revision: Int!` only when a revision is asked for).

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::client::{ClientConfig, graphql_url, retry_after_secs};
use crate::{NexusClient, NexusError, Result};

/// A text that is no collection link.
pub const NOT_COLLECTION: &str = "Это не ссылка на коллекцию Nexus. Вставьте адрес страницы коллекции (…/collections/…) или её короткое имя.";

/// Largest GraphQL answer read.
const MAX_ANSWER: u64 = 4 << 20;
/// Read chunk of the archive download.
const CHUNK: usize = 256 * 1024;

/// A collection named by a link: the game's domain (`None`: a bare slug, the open build's game),
/// the slug, the revision (`None`: the latest published).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionRef {
    pub domain: Option<String>,
    pub slug: String,
    pub revision: Option<u32>,
}

fn slug_ok(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn domain_ok(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The game domain as Nexus spells it (`skyrimse` is an alias DXMod accepts for links).
fn canonical_domain(d: &str) -> String {
    let d = d.to_ascii_lowercase();
    if d == "skyrimse" { crate::GAME_DOMAIN.to_string() } else { d }
}

fn revision_of(s: &str) -> Option<Option<u32>> {
    if s.eq_ignore_ascii_case("latest") {
        return Some(None);
    }
    s.parse::<u32>().ok().filter(|&n| n > 0).map(Some)
}

/// `<domain>/collections/<slug>[/revisions/<n|latest>]…` as path segments after the domain's
/// position `at` (the segment `collections` is at `at + 1`).
fn from_segments(segs: &[&str], at: usize) -> Option<CollectionRef> {
    let domain = segs.get(at)?;
    if !segs.get(at + 1)?.eq_ignore_ascii_case("collections") || !domain_ok(domain) {
        return None;
    }
    let slug = segs.get(at + 2)?;
    if !slug_ok(slug) {
        return None;
    }
    let revision = match (segs.get(at + 3), segs.get(at + 4)) {
        (Some(r), Some(n)) if r.eq_ignore_ascii_case("revisions") => revision_of(n)?,
        (Some(r), None) if r.eq_ignore_ascii_case("revisions") => return None,
        _ => None,
    };
    Some(CollectionRef {
        domain: Some(canonical_domain(domain)),
        slug: slug.to_ascii_lowercase(),
        revision,
    })
}

/// Reads a collection link:
/// - `https://www.nexusmods.com/games/<domain>/collections/<slug>[/revisions/<n>]` (also without
///   `games/`, without the scheme or `www.`, and the `next.nexusmods.com/<domain>/collections/<slug>`
///   form; a query, a fragment and further segments such as `/mods` are ignored);
/// - `nxm://<domain>/collections/<slug>[/revisions/<n|latest>]`;
/// - a bare slug (letters and digits) — the open build's game.
///
/// `None`: not a collection link.
pub fn parse_collection_link(text: &str) -> Option<CollectionRef> {
    let t = text.trim();
    if t.is_empty() || t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    if t.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("nxm://")) {
        let path = t[6..].split(['?', '#']).next().unwrap_or("");
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if segs.len() > 5 {
            return None;
        }
        return from_segments(&segs, 0);
    }
    if slug_ok(t) {
        return Some(CollectionRef {
            domain: None,
            slug: t.to_ascii_lowercase(),
            revision: None,
        });
    }
    let rest = match t.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") => rest,
        Some(_) => return None,
        None => t,
    };
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (host, path) = rest.split_once('/')?;
    let host = host.to_ascii_lowercase();
    if host != "nexusmods.com" && !host.ends_with(".nexusmods.com") {
        return None;
    }
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let at = segs.iter().position(|s| s.eq_ignore_ascii_case("collections"))?;
    match at {
        1 => from_segments(&segs, 0),
        2 if segs[0].eq_ignore_ascii_case("games") => from_segments(&segs, 1),
        _ => None,
    }
}

/// Whether an `nxm://` link names a collection (`nxm://<domain>/collections/…`).
pub fn is_collection_nxm(url: &str) -> bool {
    let t = url.trim();
    t.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("nxm://"))
        && t[6..]
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .split('/')
            .filter(|s| !s.is_empty())
            .nth(1)
            .is_some_and(|s| s.eq_ignore_ascii_case("collections"))
}

/// The collection's page on the site.
pub fn page_url(domain: &str, slug: &str) -> String {
    format!("{}/games/{domain}/collections/{slug}", crate::SITE)
}

// ------------------------------------------------------------------------- the revision

/// The fields DXMod asks for.
const REVISION_FIELDS: &str = "revisionNumber revisionStatus adultContent totalSize installationInfo downloadLink \
     gameVersions { reference } \
     collection { name summary user { name } latestPublishedRevision { revisionNumber } } \
     modFiles { optional }";

/// The query and its variables: `revision` only when one is asked for (as node-nexus-api does);
/// `viewAdultContent` never (the account's setting counts).
pub fn revision_query(domain: &str, slug: &str, revision: Option<u32>) -> (String, Value) {
    match revision {
        Some(n) => (
            format!(
                "query DxmodCollectionRevision($slug: String!, $domainName: String!, $revision: Int!) \
                 {{ collectionRevision(slug: $slug, domainName: $domainName, revision: $revision) {{ {REVISION_FIELDS} }} }}"
            ),
            json!({ "slug": slug, "domainName": domain, "revision": n }),
        ),
        None => (
            format!(
                "query DxmodCollectionRevision($slug: String!, $domainName: String!) \
                 {{ collectionRevision(slug: $slug, domainName: $domainName) {{ {REVISION_FIELDS} }} }}"
            ),
            json!({ "slug": slug, "domainName": domain }),
        ),
    }
}

/// A revision as Nexus describes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RevisionInfo {
    pub revision: u32,
    /// `revisionStatus` as sent (`published`, `draft`, `retracted`…).
    pub status: String,
    pub adult: bool,
    pub total_size: Option<u64>,
    pub install_notes: Option<String>,
    /// `downloadLink`: the API path of the archive's download links.
    pub download_link: Option<String>,
    pub game_versions: Vec<String>,
    pub name: String,
    pub summary: Option<String>,
    pub author: String,
    pub latest: Option<u32>,
    /// Required and optional mod files.
    pub mods: usize,
    pub optional_mods: usize,
}

/// What a look-up found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    Found(Box<RevisionInfo>),
    /// Nexus knows no such collection or revision (or does not show it).
    NotFound,
}

fn num(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn flag(v: &Value) -> bool {
    v.as_bool()
        .or_else(|| v.as_str().map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")))
        .or_else(|| v.as_u64().map(|n| n != 0))
        .unwrap_or(false)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// A GraphQL error saying the collection or revision is not there: `extensions.code` `NOT_FOUND`,
/// or a message «not found» / «could not find» / «couldn't find» / «does not exist».
fn says_not_found(e: &Value) -> bool {
    let m = e["message"].as_str().unwrap_or("").to_lowercase().replace('\u{2019}', "'");
    let c = e["extensions"]["code"].as_str().unwrap_or("").trim().to_ascii_uppercase();
    // A broken query (schema, argument, parse) can say «does not exist» too: it must surface, not pass for «не найдена».
    let query_error = c.starts_with("GRAPHQL_") || c == "BAD_USER_INPUT";
    c == "NOT_FOUND" || (!query_error && ["not found", "could not find", "couldn't find", "does not exist"].iter().any(|t| m.contains(t)))
}

/// The revision of a GraphQL answer (`data.collectionRevision`).
pub fn revision_of_answer(v: &Value) -> Result<Lookup> {
    let r = &v["data"]["collectionRevision"];
    if r.is_null() {
        let errors = v["errors"].as_array().cloned().unwrap_or_default();
        let not_found = errors.is_empty() || errors.iter().any(says_not_found);
        if not_found {
            return Ok(Lookup::NotFound);
        }
        let msg = errors
            .first()
            .and_then(|e| e["message"].as_str())
            .map(crate::error::short)
            .unwrap_or_default();
        return Err(NexusError::BadResponse(msg));
    }
    let files = r["modFiles"].as_array().cloned().unwrap_or_default();
    let optional_mods = files.iter().filter(|f| flag(&f["optional"])).count();
    let c = &r["collection"];
    Ok(Lookup::Found(Box::new(RevisionInfo {
        revision: num(&r["revisionNumber"]).and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
        status: r["revisionStatus"].as_str().unwrap_or("").trim().to_ascii_lowercase(),
        adult: flag(&r["adultContent"]),
        total_size: num(&r["totalSize"]),
        install_notes: text(&r["installationInfo"]),
        download_link: text(&r["downloadLink"]),
        game_versions: r["gameVersions"]
            .as_array()
            .map(|a| a.iter().filter_map(|g| text(&g["reference"])).collect())
            .unwrap_or_default(),
        name: text(&c["name"]).unwrap_or_default(),
        summary: text(&c["summary"]),
        author: text(&c["user"]["name"]).unwrap_or_default(),
        latest: num(&c["latestPublishedRevision"]["revisionNumber"]).and_then(|n| u32::try_from(n).ok()),
        mods: files.len() - optional_mods,
        optional_mods,
    })))
}

/// An agent like the API client's (no redirects, so nothing goes to another host).
fn api_agent(cfg: &ClientConfig) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(45)))
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .user_agent(cfg.user_agent())
        .build()
        .new_agent()
}

/// One revision of a collection through the public GraphQL API: no key is sent.
pub fn collection_revision(cfg: &ClientConfig, domain: &str, slug: &str, revision: Option<u32>) -> Result<Lookup> {
    let (query, variables) = revision_query(domain, slug, revision);
    let body = serde_json::to_vec(&json!({ "query": query, "variables": variables }))
        .map_err(|e| NexusError::Request(crate::error::short(&e.to_string())))?;
    let resp = api_agent(cfg)
        .post(&graphql_url(&cfg.api_base))
        .header("Application-Name", "DXMod")
        .header("Application-Version", cfg.app_version.as_str())
        .header("Protocol-Version", "1.0.0")
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .send(&body[..]);
    let mut resp = resp.map_err(|e| NexusError::from_transport(&e))?;
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let data = resp
        .body_mut()
        .with_config()
        .limit(MAX_ANSWER)
        .read_to_vec()
        .map_err(|e| match NexusError::from_transport(&e) {
            NexusError::Status(_) => NexusError::BadResponse("обрыв ответа".into()),
            other => other,
        })?;
    let json = || {
        serde_json::from_slice::<Value>(&data)
            .map_err(|e| NexusError::BadResponse(format!("JSON: {}", crate::error::short(&e.to_string()))))
    };
    match status {
        200..=299 => revision_of_answer(&json()?),
        400 | 422 => match json() {
            Ok(v) if v["errors"].is_array() => revision_of_answer(&v),
            _ => Err(NexusError::Status(status)),
        },
        404 => Ok(Lookup::NotFound),
        429 => Err(NexusError::RateLimited(retry_after_secs(&headers, crate::now_secs()))),
        500..=599 => Err(NexusError::Server(status)),
        s => Err(NexusError::Status(s)),
    }
}

// ------------------------------------------------------------------------- the archive

/// `downloadLink` is an API path of Nexus's own (`/v2/collections/…/download_link`): anything else
/// (another host, a scheme, `..`) is refused, so the key never goes elsewhere.
pub fn safe_api_path(p: &str) -> bool {
    p.starts_with('/')
        && !p.starts_with("//")
        && p.len() <= 512
        && !p.contains("://")
        && !p.split(['/', '?']).any(|s| s == "..")
        && !p.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '@' | '\\' | '#'))
}

/// The archive's URL of a `download_link` answer: `download_links[0].URI`, else `download_link`
/// (an object with `URI`, or the URL itself) — as node-nexus-api reads it.
pub fn archive_uri(v: &Value) -> Option<String> {
    let uri = |x: &Value| text(&x["URI"]).or_else(|| text(x));
    v["download_links"]
        .as_array()
        .and_then(|a| a.iter().find_map(uri))
        .or_else(|| uri(&v["download_link"]))
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
}

impl NexusClient {
    /// The URL of a collection's archive: `GET <api root><downloadLink>` with the key.
    pub fn collection_archive_uri(&self, download_link: &str) -> Result<String> {
        if !safe_api_path(download_link) {
            return Err(NexusError::BadResponse("неверная ссылка на архив коллекции".into()));
        }
        let (status, body) = self.get_root(download_link)?;
        if !(200..300).contains(&status) {
            return Err(self.status_error(status, &body, "архив коллекции", NexusError::Forbidden));
        }
        let v: Value = serde_json::from_slice(&body)
            .map_err(|e| NexusError::BadResponse(format!("JSON: {}", crate::error::short(&e.to_string()))))?;
        archive_uri(&v).ok_or_else(|| NexusError::BadResponse("нет ссылки на архив коллекции".into()))
    }
}

/// How a download ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetched {
    /// The whole file, its size.
    Done(u64),
    Cancelled,
}

/// Downloads `url` into the file `to` (created; no key is sent to the download server).
/// `cancelled` is asked after every chunk; `progress(done, total)` after every chunk.
pub fn download_archive(
    user_agent: &str,
    url: &str,
    to: &Path,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Fetched> {
    let agent = crate::fetch::download_agent(user_agent);
    let resp = agent
        .get(&*crate::fetch::request_uri(url))
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(|e| NexusError::from_transport(&e))?;
    let status = resp.status().as_u16();
    match status {
        200..=299 => {}
        403 | 410 => return Err(NexusError::LinkExpired),
        404 => return Err(NexusError::NotFound("архив коллекции".into())),
        429 => return Err(NexusError::RateLimited(retry_after_secs(resp.headers(), crate::now_secs()))),
        500..=599 => return Err(NexusError::Server(status)),
        s => return Err(NexusError::Status(s)),
    }
    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok());
    let mut file = std::fs::File::create(to).map_err(|e| crate::fetch::disk_error(&e, to))?;
    let mut reader = resp.into_body().into_reader();
    let mut buf = vec![0u8; CHUNK];
    let mut done = 0u64;
    progress(0, total);
    loop {
        if cancelled() {
            return Ok(Fetched::Cancelled);
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => return Err(NexusError::Timeout),
            Err(_) => return Err(NexusError::Interrupted),
        };
        file.write_all(&buf[..n]).map_err(|e| crate::fetch::disk_error(&e, to))?;
        done += n as u64;
        if total.is_some_and(|t| done > t) {
            return Err(NexusError::BadResponse("сервер прислал больше данных, чем обещал".into()));
        }
        progress(done, total);
    }
    file.flush().and_then(|_| file.sync_all()).map_err(|e| crate::fetch::disk_error(&e, to))?;
    if total.is_some_and(|t| t != done) {
        return Err(NexusError::Interrupted);
    }
    if cancelled() {
        return Ok(Fetched::Cancelled);
    }
    Ok(Fetched::Done(done))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockCollection, MockConfig, MockServer};

    fn r(domain: Option<&str>, slug: &str, revision: Option<u32>) -> Option<CollectionRef> {
        Some(CollectionRef { domain: domain.map(str::to_string), slug: slug.into(), revision })
    }

    #[test]
    fn collection_links_of_every_form() {
        let sse = Some("skyrimspecialedition");
        assert_eq!(parse_collection_link("https://www.nexusmods.com/games/skyrimspecialedition/collections/tckf0m"), r(sse, "tckf0m", None));
        assert_eq!(
            parse_collection_link(" https://www.nexusmods.com/games/SkyrimSpecialEdition/collections/TCKF0M/revisions/10?tab=mods#x "),
            r(sse, "tckf0m", Some(10))
        );
        assert_eq!(parse_collection_link("https://www.nexusmods.com/games/skyrimspecialedition/collections/tckf0m/mods"), r(sse, "tckf0m", None));
        assert_eq!(parse_collection_link("https://next.nexusmods.com/skyrimspecialedition/collections/tckf0m"), r(sse, "tckf0m", None));
        assert_eq!(parse_collection_link("nexusmods.com/skyrimspecialedition/collections/abc123/revisions/2"), r(sse, "abc123", Some(2)));
        assert_eq!(parse_collection_link("www.nexusmods.com/games/fallout4/collections/qwe123"), r(Some("fallout4"), "qwe123", None));
        assert_eq!(parse_collection_link("nxm://skyrimspecialedition/collections/tckf0m/revisions/12"), r(sse, "tckf0m", Some(12)));
        assert_eq!(parse_collection_link("NXM://SkyrimSE/collections/tckf0m/revisions/latest"), r(sse, "tckf0m", None));
        assert_eq!(parse_collection_link("nxm://skyrimspecialedition/collections/tckf0m"), r(sse, "tckf0m", None));
        assert_eq!(parse_collection_link("tckf0m"), r(None, "tckf0m", None));
        assert_eq!(parse_collection_link("TCKF0M"), r(None, "tckf0m", None));
        for bad in [
            "",
            "   ",
            "hello world",
            "https://evil.example/games/skyrimspecialedition/collections/tckf0m",
            "https://www.nexusmods.com.evil.example/skyrimspecialedition/collections/tckf0m",
            "https://www.nexusmods.com/skyrimspecialedition/mods/266",
            "https://www.nexusmods.com/games/skyrimspecialedition/collections/",
            "https://www.nexusmods.com/x/y/skyrimspecialedition/collections/tckf0m",
            "https://www.nexusmods.com/games/skyrimspecialedition/collections/tckf0m/revisions/0",
            "https://www.nexusmods.com/games/skyrimspecialedition/collections/tckf0m/revisions/x",
            "https://www.nexusmods.com/games/skyrimspecialedition/collections/tck-f0m",
            "ftp://www.nexusmods.com/games/skyrimspecialedition/collections/tckf0m",
            "nxm://skyrimspecialedition/mods/1/files/2",
            "nxm://skyrimspecialedition/collections/tckf0m/revisions",
            "nxm://skyrimspecialedition/collections/tckf0m/revisions/12/x/y",
            "tck_f0m",
        ] {
            assert_eq!(parse_collection_link(bad), None, "{bad:?}");
        }
        assert!(is_collection_nxm("nxm://skyrimspecialedition/collections/tckf0m/revisions/3"));
        assert!(is_collection_nxm("NXM://fallout4/Collections/x"));
        assert!(!is_collection_nxm("nxm://skyrimspecialedition/mods/1/files/2?key=a&expires=1"));
        assert!(!is_collection_nxm("https://www.nexusmods.com/games/skyrimspecialedition/collections/x"));
        assert_eq!(page_url("skyrimspecialedition", "tckf0m"), "https://www.nexusmods.com/games/skyrimspecialedition/collections/tckf0m");
    }

    #[test]
    fn the_query_never_sends_view_adult_content_and_the_revision_only_when_asked() {
        let (q, v) = revision_query("skyrimspecialedition", "tckf0m", None);
        assert!(!q.contains("viewAdultContent") && !q.contains("$revision"), "{q}");
        assert_eq!(v, json!({"slug": "tckf0m", "domainName": "skyrimspecialedition"}));
        let (q, v) = revision_query("skyrimspecialedition", "tckf0m", Some(10));
        assert!(q.contains("$revision: Int!") && q.contains("revision: $revision") && !q.contains("viewAdultContent"), "{q}");
        assert_eq!(v["revision"], 10);
        for f in ["revisionNumber", "revisionStatus", "adultContent", "totalSize", "installationInfo", "downloadLink", "gameVersions { reference }", "latestPublishedRevision { revisionNumber }", "modFiles { optional }", "user { name }"] {
            assert!(q.contains(f), "{f}");
        }
    }

    #[test]
    fn answers_are_read_whatever_the_number_and_flag_types() {
        let v = json!({"data": {"collectionRevision": {
            "revisionNumber": 10, "revisionStatus": "Published", "adultContent": "true", "totalSize": "44776467712",
            "installationInfo": "  Ставьте на чистую игру.  ", "downloadLink": "/v2/collections/1/revisions/2/download_link",
            "gameVersions": [{"reference": "1.6.1170.0"}, {"reference": ""}],
            "collection": {"name": "Северная классика", "summary": "", "user": {"name": "Iskra"}, "latestPublishedRevision": {"revisionNumber": 12}},
            "modFiles": [{"optional": false}, {"optional": true}, {"optional": false}]
        }}});
        let Lookup::Found(i) = revision_of_answer(&v).unwrap() else { panic!() };
        assert_eq!((i.revision, i.status.as_str(), i.adult, i.total_size, i.latest), (10, "published", true, Some(44_776_467_712), Some(12)));
        assert_eq!((i.mods, i.optional_mods, i.summary, i.install_notes.as_deref()), (2, 1, None, Some("Ставьте на чистую игру.")));
        assert_eq!(i.game_versions, ["1.6.1170.0"]);
        assert_eq!(revision_of_answer(&json!({"data": {"collectionRevision": null}})).unwrap(), Lookup::NotFound);
        assert_eq!(
            revision_of_answer(&json!({"data": null, "errors": [{"message": "Collection revision not found"}]})).unwrap(),
            Lookup::NotFound
        );
        for e in [
            json!({"message": "Couldn't find a collection with slug x", "extensions": {}}),
            json!({"message": "The collection couldn\u{2019}t find its revision"}),
            json!({"message": "Revision 13 does not exist"}),
            json!({"message": "Could not find collection"}),
            json!({"message": "Oops", "extensions": {"code": "not_found"}}),
            json!({"message": "", "extensions": {"code": "NOT_FOUND"}}),
        ] {
            assert_eq!(
                revision_of_answer(&json!({"data": {"collectionRevision": null}, "errors": [e.clone()]})).unwrap(),
                Lookup::NotFound,
                "{e}"
            );
        }
        // A broken query is no «not found», whatever its words.
        assert!(matches!(
            revision_of_answer(&json!({"data": null, "errors": [{"message": "Unknown argument domainName: does not exist on collectionRevision", "extensions": {"code": "GRAPHQL_VALIDATION_FAILED"}}]})),
            Err(NexusError::BadResponse(_))
        ));
        // Another code is no «not found».
        assert!(matches!(
            revision_of_answer(&json!({"data": null, "errors": [{"message": "Denied", "extensions": {"code": "FORBIDDEN"}}]})),
            Err(NexusError::BadResponse(_))
        ));
        assert!(matches!(
            revision_of_answer(&json!({"data": null, "errors": [{"message": "Something else broke"}]})),
            Err(NexusError::BadResponse(m)) if m == "Something else broke"
        ));
        assert_eq!(
            archive_uri(&json!({"download_links": [{"URI": "https://cdn.example/c.7z", "name": "CDN"}]})).as_deref(),
            Some("https://cdn.example/c.7z")
        );
        assert_eq!(archive_uri(&json!({"download_link": {"URI": "https://cdn.example/d.7z"}})).as_deref(), Some("https://cdn.example/d.7z"));
        assert_eq!(archive_uri(&json!({"download_link": "https://cdn.example/e.7z"})).as_deref(), Some("https://cdn.example/e.7z"));
        assert_eq!(archive_uri(&json!({"download_links": []})), None);
        assert_eq!(archive_uri(&json!({"download_link": {"URI": "file:///C:/x.7z"}})), None);
        assert!(safe_api_path("/v2/collections/123/revisions/456/download_link"));
        for bad in ["v2/x", "//evil.example/x", "/v2/../v1/users", "https://evil.example/x", "/a@b", "/a b", "/a\\b", "/a#b"] {
            assert!(!safe_api_path(bad), "{bad}");
        }
    }

    fn cfg(server: &MockServer) -> ClientConfig {
        ClientConfig { api_base: server.api_base.clone(), app_version: "0.0.0-test".into() }
    }

    #[test]
    fn the_revision_comes_without_a_key_and_the_archive_with_it() {
        let server = MockServer::start(MockConfig::default());
        let archive: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        server.add_collection(MockCollection::new("skyrimspecialedition", "tckf0m", "Северная классика", "Iskra", 12, archive.clone()));
        let c = cfg(&server);
        let Lookup::Found(i) = collection_revision(&c, "skyrimspecialedition", "tckf0m", None).unwrap() else { panic!() };
        assert_eq!((i.revision, i.latest, i.name.as_str(), i.author.as_str(), i.status.as_str()), (12, Some(12), "Северная классика", "Iskra", "published"));
        let Lookup::Found(old) = collection_revision(&c, "skyrimspecialedition", "tckf0m", Some(10)).unwrap() else { panic!() };
        assert_eq!((old.revision, old.latest), (10, Some(12)));
        assert_eq!(collection_revision(&c, "skyrimspecialedition", "tckf0m", Some(13)).unwrap(), Lookup::NotFound);
        assert_eq!(collection_revision(&c, "skyrimspecialedition", "nope00", None).unwrap(), Lookup::NotFound);
        assert_eq!(collection_revision(&c, "fallout4", "tckf0m", None).unwrap(), Lookup::NotFound);
        let gql: Vec<_> = server.requests().into_iter().filter(|r| r.path == "/v2/graphql").collect();
        assert_eq!(gql.len(), 5);
        assert!(gql.iter().all(|r| !r.had_api_key), "no key goes with the public query");
        assert!(gql.iter().all(|r| !r.body.contains("viewAdultContent")));
        // The archive: its link with the key, the file from the CDN without it.
        let client = NexusClient::new(c.clone(), crate::ApiKey::parse("mock-api-key-0001").unwrap());
        let uri = client.collection_archive_uri(i.download_link.as_deref().unwrap()).unwrap();
        let dir = std::env::temp_dir().join(format!("dxmod-coll-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("collection.7z");
        let mut seen = 0u64;
        let end = download_archive("DXMod/test", &uri, &to, &|| false, &mut |d, _| seen = d).unwrap();
        assert_eq!((end, seen), (Fetched::Done(archive.len() as u64), archive.len() as u64));
        assert_eq!(std::fs::read(&to).unwrap(), archive);
        let log = server.requests();
        let link = log.iter().find(|r| r.path.ends_with("/download_link")).unwrap();
        assert!(link.had_api_key && link.path.starts_with("/v2/collections/"), "{link:?}");
        assert!(!log.iter().find(|r| r.path.starts_with("/cdn/")).unwrap().had_api_key);
        // A cancel stops it.
        let end = download_archive("DXMod/test", &uri, &to, &|| true, &mut |_, _| {}).unwrap();
        assert_eq!(end, Fetched::Cancelled);
        // A wrong key: refused.
        let bad = NexusClient::new(c, crate::ApiKey::parse("wrong-key-0000").unwrap());
        assert_eq!(bad.collection_archive_uri(i.download_link.as_deref().unwrap()).unwrap_err(), NexusError::InvalidKey);
        let _ = std::fs::remove_file(&to);
        let _ = std::fs::remove_dir(&dir);
        // Nexus gone: a network error.
        drop(server);
        assert!(collection_revision(&c_offline(), "skyrimspecialedition", "tckf0m", None).unwrap_err().is_network());
    }

    fn c_offline() -> ClientConfig {
        // A port nothing listens on.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        ClientConfig { api_base: format!("http://127.0.0.1:{port}/v1"), app_version: "0".into() }
    }
}
