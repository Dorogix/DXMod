//! Newest versions of the tools: GitHub `releases/latest` (public API, no key) and Nexus files
//! (through DXMod's own client, only with a connected account), cached for a day in
//! `<data>\cache\tools-latest.json`. A check never runs twice at once; Nexus is asked at most
//! [`NEXUS_BUDGET`] times per check and not at all while its rate limit is low.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::Value;

use super::detect::ProgramsEnv;
use super::registry::{AssetRule, Registry, ToolSpec, glob_match};
use super::store::{CachedAsset, CachedLatest, LatestCache};
use super::{ToolDownload, download_spec, try_flag};
use crate::error::{AppError, AppResult};
use crate::state::Core;

/// A cached answer is used this long.
pub const TTL_SECS: i64 = 24 * 3600;
/// After a failed check, ask again after this long.
pub const ERROR_TTL_SECS: i64 = 3600;
/// Nexus requests per check (two mods: the mod and its files list each).
pub const NEXUS_BUDGET: usize = 4;

/// Cache key of a tool's download.
pub fn cache_key(spec: &ToolSpec) -> Option<String> {
    let d = &spec.download;
    match d.site.as_str() {
        "github" => d.github_repo.as_ref().map(|r| format!("github:{r}")),
        "nexus" => d.nexus_mod_id.map(|id| format!("nexus:{id}")),
        _ => None,
    }
}

pub fn cached_for(spec: &ToolSpec, cache: &LatestCache) -> Option<CachedLatest> {
    cache.entries.get(&cache_key(spec)?).cloned()
}

/// The asset of a GitHub release DXMod downloads: the first rule with a match whose .NET
/// runtime need (if any) is met on this PC.
pub fn pick_asset<'a>(rules: &[AssetRule], assets: &'a [CachedAsset], programs: &ProgramsEnv) -> Option<&'a CachedAsset> {
    rules.iter().find_map(|r| {
        if let Some(n) = &r.needs
            && !programs.has_runtime(&n.framework, n.major)
        {
            return None;
        }
        assets
            .iter()
            .find(|a| glob_match(&r.glob, &a.name) && !r.exclude.iter().any(|x| glob_match(x, &a.name)))
    })
}

/// `ToolDownload` of a tool from the cache (what is known now).
pub fn download_of(spec: &ToolSpec, cached: Option<&CachedLatest>, programs: &ProgramsEnv) -> ToolDownload {
    let d = &spec.download;
    let mut out = ToolDownload {
        site: d.site.clone(),
        url: cached
            .map(|c| c.page.clone())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| d.url.clone()),
        file_name: None,
        version: cached.and_then(|c| c.version.clone()),
        size_bytes: None,
        install_as: d.install_as.clone(),
        premium_only: d.site == "nexus",
    };
    if let Some(c) = cached {
        match d.site.as_str() {
            "github" => {
                if let Some(a) = pick_asset(&d.assets, &c.assets, programs) {
                    out.file_name = Some(a.name.clone());
                    out.size_bytes = Some(a.size);
                }
            }
            "nexus" => {
                out.file_name = c.file_name.clone();
                out.size_bytes = c.size;
            }
            _ => {}
        }
    }
    out
}

/// Parses a GitHub `releases/latest` answer.
pub fn parse_github_release(v: &Value, tag_prefix: &str, now: i64) -> Option<CachedLatest> {
    let tag = v["tag_name"].as_str()?.trim();
    let version = tag
        .strip_prefix(tag_prefix)
        .filter(|_| !tag_prefix.is_empty())
        .unwrap_or(tag)
        .trim_start_matches(['v', 'V'])
        .to_string();
    let assets = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some(CachedAsset {
                        name: x["name"].as_str()?.to_string(),
                        size: x["size"].as_u64().unwrap_or(0),
                        url: x["browser_download_url"].as_str()?.to_string(),
                        sha256: x["digest"]
                            .as_str()
                            .and_then(|d| d.strip_prefix("sha256:"))
                            .map(str::to_lowercase),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(CachedLatest {
        checked: now,
        version: (!version.is_empty()).then_some(version),
        page: v["html_url"].as_str().unwrap_or_default().to_string(),
        assets,
        ..CachedLatest::default()
    })
}

/// A plain HTTPS agent for GitHub and Microsoft (20 s connect, 60 s per read).
pub fn agent() -> ureq::Agent {
    doryx_nexus::fetch::download_agent(&format!("DXMod/{} (built-in tools)", env!("CARGO_PKG_VERSION")))
}

/// `GET <api>/repos/<repo>/releases/latest`.
pub fn fetch_github(api: &str, repo: &str, tag_prefix: &str) -> Result<CachedLatest, String> {
    let url = format!("{}/repos/{repo}/releases/latest", api.trim_end_matches('/'));
    let v = get_json(&url, "application/vnd.github+json").map_err(|e| format!("GitHub: {e}"))?;
    parse_github_release(&v, tag_prefix, doryx_nexus::now_secs())
        .ok_or_else(|| format!("GitHub: у {repo} нет выпуска"))
}

/// `GET url` as JSON (at most 8 MB).
pub fn get_json(url: &str, accept: &str) -> Result<Value, String> {
    let mut resp = agent()
        .get(url)
        .header("Accept", accept)
        .call()
        .map_err(|e| format!("нет связи ({e})"))?;
    let status = resp.status().as_u16();
    let body = resp
        .body_mut()
        .with_config()
        .limit(8 << 20)
        .read_to_vec()
        .map_err(|e| format!("обрыв ответа ({e})"))?;
    if status != 200 {
        return Err(format!("ответ {status} на {url}"));
    }
    serde_json::from_slice(&body).map_err(|e| format!("непонятный ответ ({e})"))
}

/// Whether a cached entry is still good at `now`.
pub fn fresh(c: &CachedLatest, now: i64) -> bool {
    let ttl = if c.error.is_some() { ERROR_TTL_SECS } else { TTL_SECS };
    now - c.checked < ttl
}

impl Core {
    /// Starts [`Core::refresh_latest`] on a thread unless one runs; announces `tools` after.
    pub(crate) fn refresh_latest_in_background(self: &Arc<Self>, force: bool) {
        if !self.tools.net().background || !try_flag(&self.tools.refreshing) {
            return;
        }
        let core = self.clone();
        let spawned = std::thread::Builder::new()
            .name("dxmod-tools-latest".into())
            .spawn(move || {
                let changed = core.refresh_latest(force, None);
                core.tools.refreshing.store(false, Ordering::SeqCst);
                if changed {
                    core.emit_tools();
                }
            });
        if spawned.is_err() {
            self.tools.refreshing.store(false, Ordering::SeqCst);
        }
    }

    /// Reads the newest versions that are not cached (or every one with `force`; with `only`,
    /// just that cache key, cached or not). Returns whether the cache changed.
    pub(crate) fn refresh_latest(self: &Arc<Self>, force: bool, only: Option<&str>) -> bool {
        let reg = Registry::embedded();
        let path = self.paths.data_dir.join("cache").join(super::store::LATEST_FILE);
        let mut cache = LatestCache::read(&path);
        let now = doryx_nexus::now_secs();
        let net = self.tools.net();
        let mut changed = false;
        let mut nexus_left = NEXUS_BUDGET;
        let mut seen = std::collections::HashSet::new();
        for spec in &reg.tools {
            let spec = download_spec(reg, spec);
            let Some(key) = cache_key(spec) else { continue };
            if !seen.insert(key.clone()) || only.is_some_and(|o| o != key) {
                continue;
            }
            if !force && only.is_none() && cache.entries.get(&key).is_some_and(|c| fresh(c, now)) {
                continue;
            }
            let d = &spec.download;
            let got = match d.site.as_str() {
                "github" => fetch_github(
                    &net.github_api,
                    d.github_repo.as_deref().unwrap_or_default(),
                    d.tag_prefix.as_deref().unwrap_or_default(),
                ),
                "nexus" => {
                    if nexus_left < 2 {
                        continue;
                    }
                    match self.nexus_latest(spec) {
                        Ok(Some(c)) => {
                            nexus_left -= 2;
                            Ok(c)
                        }
                        Ok(None) => continue, // not connected or rate limit low: ask later
                        Err(e) => {
                            nexus_left -= 2;
                            Err(e.0)
                        }
                    }
                }
                _ => continue,
            };
            let entry = match got {
                Ok(c) => c,
                Err(e) => {
                    self.log(&format!("tools: latest version of {key}: {e}"));
                    let mut old = cache.entries.get(&key).cloned().unwrap_or_default();
                    old.checked = now;
                    old.error = Some(e);
                    old
                }
            };
            cache.entries.insert(key, entry);
            changed = true;
        }
        if changed {
            cache.write(&path);
        }
        changed
    }

    /// The newest main file of a Nexus mod (`Ok(None)`: no account, or its rate limit is low).
    fn nexus_latest(&self, spec: &ToolSpec) -> AppResult<Option<CachedLatest>> {
        let Some(mod_id) = spec.download.nexus_mod_id else {
            return Ok(None);
        };
        let client = match self.nexus_client() {
            Ok(c) => c,
            Err(_) => return Ok(None),
        };
        if client.rate_limits().is_low() {
            return Ok(None);
        }
        let m = client.mod_raw(mod_id).map_err(AppError::from)?;
        let files = client.files_raw(mod_id).map_err(AppError::from)?;
        let glob = spec.download.file_glob.as_deref().unwrap_or("*");
        let main = files
            .iter()
            .filter(|f| {
                f.category_id == Some(1)
                    || f.category_name.as_deref().is_some_and(|c| c.eq_ignore_ascii_case("MAIN"))
            })
            .filter(|f| {
                [f.name.as_deref(), f.file_name.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|n| glob_match(glob, n))
            })
            .max_by_key(|f| f.uploaded_timestamp.unwrap_or(0));
        let version = main
            .and_then(|f| f.version.clone())
            .filter(|v| !v.trim().is_empty())
            .or(m.version.clone());
        Ok(Some(CachedLatest {
            checked: doryx_nexus::now_secs(),
            version,
            page: doryx_nexus::mod_page_url(mod_id, true),
            file_id: main.map(|f| f.file_id),
            file_name: main.and_then(|f| f.file_name.clone().or(f.name.clone())),
            size: main.and_then(|f| f.size_in_bytes.or(f.size_kb.map(|k| k * 1024))),
            ..CachedLatest::default()
        }))
    }

    /// The cached latest entry of a tool's download, read now when missing or stale.
    pub(crate) fn latest_now(self: &Arc<Self>, spec: &ToolSpec) -> Option<CachedLatest> {
        let path = self.paths.data_dir.join("cache").join(super::store::LATEST_FILE);
        let key = cache_key(spec)?;
        let now = doryx_nexus::now_secs();
        let ok = |c: &CachedLatest| fresh(c, now) && c.error.is_none() && c.version.is_some();
        if let Some(c) = LatestCache::read(&path).entries.get(&key).filter(|c| ok(c)) {
            return Some(c.clone());
        }
        // One check at a time: wait for a running background check, then read again.
        for _ in 0..300 {
            if !self.tools.refreshing.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if try_flag(&self.tools.refreshing) {
            self.refresh_latest(false, Some(&key));
            self.tools.refreshing.store(false, Ordering::SeqCst);
        }
        LatestCache::read(&path).entries.get(&key).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::registry::Registry;

    #[test]
    fn github_answers_and_asset_choice() {
        let v = serde_json::json!({
            "tag_name": "v5.0.0-beta",
            "html_url": "https://github.com/Monitor221hz/Pandora-Behaviour-Engine-Plus/releases/tag/v5.0.0-beta",
            "assets": [
                {"name": "Pandora_Behaviour_Engine_v5.0.0-beta.zip", "size": 217958168u64, "browser_download_url": "https://x/full.zip"},
                {"name": "Pandora_Behaviour_Engine_v5.0.0-beta_win-arm64_net.zip", "size": 80743960u64, "browser_download_url": "https://x/arm.zip"},
                {"name": "Pandora_Behaviour_Engine_v5.0.0-beta_win-x64_net.zip", "size": 83108908u64, "browser_download_url": "https://x/net.zip"}
            ]
        });
        let c = parse_github_release(&v, "v", 100).unwrap();
        assert_eq!(c.version.as_deref(), Some("5.0.0-beta"));
        let spec = Registry::embedded().get("pandora").unwrap();
        let none = ProgramsEnv::default();
        // No .NET 10 runtime: the self-contained build.
        assert_eq!(pick_asset(&spec.download.assets, &c.assets, &none).unwrap().url, "https://x/full.zip");
        let dir = std::env::temp_dir().join(format!("dxmod-latest-net-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(r"shared\Microsoft.NETCore.App\10.0.1")).unwrap();
        std::fs::write(dir.join("dotnet.exe"), b"").unwrap();
        let with = ProgramsEnv { dotnet_roots: vec![dir.clone()], vcredist: true };
        let a = pick_asset(&spec.download.assets, &c.assets, &with).unwrap();
        assert_eq!(a.name, "Pandora_Behaviour_Engine_v5.0.0-beta_win-x64_net.zip");
        let dl = download_of(spec, Some(&c), &with);
        assert_eq!(dl.size_bytes, Some(83108908));
        assert!(!dl.premium_only);
        assert_eq!(dl.install_as, "mod");
        let _ = std::fs::remove_dir_all(&dir);

        let x = serde_json::json!({"tag_name": "xedit-4.1.5f", "assets": [
            {"name": "xEdit.4.1.5f.7z", "size": 31345110u64, "browser_download_url": "https://x/xe.7z"}]});
        let c = parse_github_release(&x, "xedit-", 1).unwrap();
        assert_eq!(c.version.as_deref(), Some("4.1.5f"));
        let s = serde_json::json!({"tag_name": "0.36.6", "assets": []});
        assert_eq!(parse_github_release(&s, "", 1).unwrap().version.as_deref(), Some("0.36.6"));
        assert!(fresh(&CachedLatest { checked: 0, ..Default::default() }, TTL_SECS - 1));
        assert!(!fresh(&CachedLatest { checked: 0, error: Some("x".into()), ..Default::default() }, ERROR_TTL_SECS));
    }
}
