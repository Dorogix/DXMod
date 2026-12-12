//! LOOT metadata for Skyrim SE: where it comes from, the local cache and the download.
//!
//! Branch: libloot 0.29.x reads metadata syntax v0.29 (`docs/api/changelog.rst`, 0.29.0:
//! "libloot now supports v0.29 of the metadata syntax"). LOOT 0.29.2 (shipped in the
//! instance's `Tools\loot`, built on libloot 0.29.6) has `v0.29` as its default branch next
//! to the `skyrimse` repo name and the `https://raw.githubusercontent.com/loot/` prefix, while
//! older names (`v0.26`, `v0.21`, ...) only appear in its settings-migration table. GitHub:
//! `loot/skyrimse` default branch = `v0.29`; `loot/prelude` has `v0.29`.
//!
//! The masterlist is licensed CC BY-NC-SA: it is only downloaded into the user's DXMod data
//! folder and must never be committed.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::MasterlistInfo;

/// Masterlist branch matching libloot 0.29.x.
pub const MASTERLIST_BRANCH: &str = "v0.29";
/// Official Skyrim SE masterlist.
pub const MASTERLIST_URL: &str =
    "https://raw.githubusercontent.com/loot/skyrimse/v0.29/masterlist.yaml";
/// Shared prelude the masterlist refers to (common messages, anchors).
pub const PRELUDE_URL: &str = "https://raw.githubusercontent.com/loot/prelude/v0.29/prelude.yaml";

const MASTERLIST_COMMITS: &str = "https://api.github.com/repos/loot/skyrimse/commits?sha=v0.29&path=masterlist.yaml&per_page=1";
const PRELUDE_COMMITS: &str =
    "https://api.github.com/repos/loot/prelude/commits?sha=v0.29&path=prelude.yaml&per_page=1";

const MASTERLIST_FILE: &str = "masterlist.yaml";
const PRELUDE_FILE: &str = "prelude.yaml";
const INFO_FILE: &str = "info.json";
/// Download size cap (the masterlist is ~1.1 MB, the prelude ~0.2 MB).
const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// `<loot_dir>\skyrimse`: masterlist, prelude, `info.json` and per-run scratch folders.
pub fn masterlist_dir(loot_dir: &Path) -> PathBuf {
    loot_dir.join("skyrimse")
}

pub(crate) fn masterlist_path(loot_dir: &Path) -> PathBuf {
    masterlist_dir(loot_dir).join(MASTERLIST_FILE)
}

pub(crate) fn prelude_path(loot_dir: &Path) -> PathBuf {
    masterlist_dir(loot_dir).join(PRELUDE_FILE)
}

/// The LOOT userlist, if the user has one. LOOT 0.17+ and MO2's lootcli (which keeps its
/// data in `%LOCALAPPDATA%\LOOT\games\<game folder>`, outside the VFS mappings) share
/// `%LOCALAPPDATA%\LOOT\games\Skyrim Special Edition\userlist.yaml`; older LOOT versions
/// used `%LOCALAPPDATA%\LOOT\Skyrim Special Edition\` or `...\SkyrimSE\`. Read-only.
pub fn find_userlist() -> Option<PathBuf> {
    let loot = doryx_core::platform::local_app_data_dir()?.join("LOOT");
    [
        loot.join("games").join("Skyrim Special Edition"),
        loot.join("Skyrim Special Edition"),
        loot.join("SkyrimSE"),
    ]
    .into_iter()
    .map(|d| d.join("userlist.yaml"))
    .find(|p| p.is_file())
}

/// `info.json` next to the masterlist.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct InfoFile {
    source: String,
    prelude_source: String,
    branch: String,
    /// ISO time of the download (UTC).
    updated: String,
    /// Commit SHA of the last change to `masterlist.yaml` on the branch.
    revision: Option<String>,
    revision_date: Option<String>,
    prelude_revision: Option<String>,
    /// ETag of the raw download (fallback revision).
    etag: Option<String>,
}

fn read_info(loot_dir: &Path) -> Option<InfoFile> {
    let data = fs::read(masterlist_dir(loot_dir).join(INFO_FILE)).ok()?;
    serde_json::from_slice(&data).ok()
}

pub(crate) fn info(loot_dir: &Path) -> MasterlistInfo {
    let path = masterlist_path(loot_dir);
    let present = path.is_file();
    let stored = read_info(loot_dir);
    let updated = stored
        .as_ref()
        .map(|i| i.updated.clone())
        .filter(|u| !u.is_empty())
        .or_else(|| {
            present
                .then(|| fs::metadata(&path).and_then(|m| m.modified()).ok())
                .flatten()
                .map(iso_utc)
        });
    let revision = stored.as_ref().and_then(|i| {
        match (&i.revision, &i.revision_date) {
            (Some(sha), Some(date)) => Some(format!("{} ({})", short(sha), date_part(date))),
            (Some(sha), None) => Some(short(sha).to_owned()),
            _ => i.etag.as_ref().map(|e| format!("ETag {}", short(e.trim_matches('"')))),
        }
    });
    MasterlistInfo {
        present,
        source: stored
            .map(|i| i.source)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| MASTERLIST_URL.to_owned()),
        updated: if present { updated } else { None },
        revision: if present { revision } else { None },
    }
}

fn short(s: &str) -> &str {
    s.get(..7).unwrap_or(s)
}

fn date_part(iso: &str) -> &str {
    iso.get(..10).unwrap_or(iso)
}

/// Downloads masterlist + prelude, validates them with libloot, replaces the local copy.
pub(crate) fn update(loot_dir: &Path) -> Result<MasterlistInfo, String> {
    let fail = |detail: String| format!("Не удалось обновить список LOOT: {detail}");
    let dir = masterlist_dir(loot_dir);
    fs::create_dir_all(&dir)
        .map_err(|e| fail(format!("не создаётся папка «{}»: {e}", dir.display())))?;

    let agent = agent();
    let (masterlist, etag) = get(&agent, MASTERLIST_URL, "text/plain").map_err(fail)?;
    let (prelude, _) = get(&agent, PRELUDE_URL, "text/plain").map_err(fail)?;

    // No sort may read the files while they are validated and replaced.
    let guard = super::loot::lock();
    let ml_tmp = dir.join(format!("{MASTERLIST_FILE}.download"));
    let pr_tmp = dir.join(format!("{PRELUDE_FILE}.download"));
    let cleanup = || {
        let _ = fs::remove_file(&ml_tmp);
        let _ = fs::remove_file(&pr_tmp);
    };
    let write = |p: &Path, data: &[u8]| {
        fs::write(p, data).map_err(|e| fail(format!("не записывается «{}»: {e}", p.display())))
    };
    if let Err(e) = write(&ml_tmp, &masterlist).and_then(|_| write(&pr_tmp, &prelude)) {
        cleanup();
        return Err(e);
    }
    if let Err(e) = super::loot::validate_metadata(&dir, &ml_tmp, &pr_tmp) {
        cleanup();
        return Err(fail(format!("скачанный файл не читается LOOT ({e})")));
    }
    let replace = |from: &Path, to: &Path| {
        fs::rename(from, to).map_err(|e| fail(format!("не заменяется «{}»: {e}", to.display())))
    };
    if let Err(e) = replace(&pr_tmp, &prelude_path(loot_dir))
        .and_then(|_| replace(&ml_tmp, &masterlist_path(loot_dir)))
    {
        cleanup();
        return Err(e);
    }
    drop(guard);

    // Best effort: the GitHub API is rate-limited (60 requests/hour without a token).
    let (revision, revision_date) = latest_commit(&agent, MASTERLIST_COMMITS).unzip();
    let prelude_revision = latest_commit(&agent, PRELUDE_COMMITS).map(|(sha, _)| sha);
    let info = InfoFile {
        source: MASTERLIST_URL.to_owned(),
        prelude_source: PRELUDE_URL.to_owned(),
        branch: MASTERLIST_BRANCH.to_owned(),
        updated: iso_utc(SystemTime::now()),
        revision,
        revision_date,
        prelude_revision,
        etag,
    };
    let json = serde_json::to_vec_pretty(&info).map_err(|e| fail(e.to_string()))?;
    write(&dir.join(INFO_FILE), &json)?;
    Ok(self::info(loot_dir))
}

fn agent() -> plugins_http::Agent {
    plugins_http::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(concat!("DXMod/", env!("CARGO_PKG_VERSION"), " (LOOT masterlist update)"))
        .build()
        .new_agent()
}

/// GET with a size cap. Returns the body and the ETag.
fn get(agent: &plugins_http::Agent, url: &str, accept: &str) -> Result<(Vec<u8>, Option<String>), String> {
    let mut resp = agent.get(url).header("Accept", accept).call().map_err(|e| net_error(url, &e))?;
    let etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let mut body = Vec::new();
    resp.body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .reader()
        .read_to_end(&mut body)
        .map_err(|e| format!("обрыв загрузки {url}: {e}"))?;
    if body.is_empty() {
        return Err(format!("GitHub вернул пустой файл ({url})"));
    }
    Ok((body, etag))
}

fn net_error(url: &str, e: &plugins_http::Error) -> String {
    use plugins_http::Error as E;
    let what = match e {
        E::StatusCode(404) => "файл не найден на GitHub (404)".to_owned(),
        E::StatusCode(403 | 429) => "GitHub временно ограничил запросы, попробуйте позже".to_owned(),
        E::StatusCode(code) => format!("GitHub ответил кодом {code}"),
        E::Timeout(_) => "истекло время ожидания ответа".to_owned(),
        E::HostNotFound => "адрес GitHub не найден — проверьте подключение к интернету".to_owned(),
        E::ConnectionFailed => "не удалось подключиться к GitHub".to_owned(),
        E::Io(io) => format!("ошибка сети: {io}"),
        other => format!("ошибка сети: {other}"),
    };
    format!("{what} ({url})")
}

/// `(sha, ISO date)` of the newest commit returned by a GitHub "list commits" URL.
fn latest_commit(agent: &plugins_http::Agent, url: &str) -> Option<(String, String)> {
    let (body, _) = get(agent, url, "application/vnd.github+json").ok()?;
    let v: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let c = v.get(0)?;
    let sha = c.get("sha")?.as_str()?.to_owned();
    let date = c
        .pointer("/commit/committer/date")
        .and_then(|d| d.as_str())
        .unwrap_or_default()
        .to_owned();
    Some((sha, date))
}

/// `2026-11-14T08:37:00Z`.
pub(crate) fn iso_utc(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil-from-days (Howard Hinnant), proleptic Gregorian.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}
