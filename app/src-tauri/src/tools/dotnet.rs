//! `installDotnetSdk`: a portable .NET SDK for Synthesis in `<instance>\tools\dotnet`.
//!
//! Why: Synthesis compiles its patchers, and «the Runtime alone is not enough for Synthesis to
//! compile patchers» (https://mutagen-modding.github.io/Synthesis/Installation/); it accepts an
//! SDK from major version 5 (`ParseNugetVersionString.MinVersion`). This PC may have only
//! runtimes.
//!
//! How (Microsoft's manual install, https://learn.microsoft.com/dotnet/core/install/windows —
//! «extract the zip, set DOTNET_ROOT and PATH»): the newest active LTS channel of the official
//! release metadata (`releases-index.json`, https://github.com/dotnet/core/blob/main/release-notes/releases-index.json
//! mirrored at builds.dotnet.microsoft.com) gives `dotnet-sdk-<v>-win-x64.zip` and its SHA-512;
//! the `.NET Runtime` zips of the older channels from 8.0 on come along, because Synthesis runs
//! patchers with `dotnet <dll>` and the portable `dotnet` only sees its own runtimes. Every
//! zip is checked against its SHA-512 before it is unpacked; a component that is there already
//! is skipped; the zips are removed afterwards. Synthesis then runs with this folder first on
//! `PATH`, `DOTNET_ROOT` set and NuGet's packages inside it (see `run::dotnet_env`).
//!
//! Where: next to the tools of the build (on its drive, outside the VFS and the game), so it
//! survives a DXMod reinstall and never lands on C:. The same official script
//! (https://learn.microsoft.com/dotnet/core/tools/dotnet-install-script, `-InstallDir`) would do
//! the same; the zip route needs no PowerShell script and verifies the hashes itself.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha512};

use super::detect::DOTNET_DIR;
use super::latest::agent;
use super::try_flag;
use crate::api::TaskOutcome;
use crate::error::{AppError, AppResult};
use crate::state::Core;

/// Official .NET release metadata.
pub const RELEASES_INDEX: &str = "https://builds.dotnet.microsoft.com/dotnet/release-metadata/releases-index.json";
/// Task id.
pub const TASK: &str = "dotnet-sdk";
/// Oldest runtime channel installed next to the SDK.
const MIN_RUNTIME_MAJOR: u32 = 8;

/// One zip to install.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Component {
    /// `sdk` | `runtime`.
    pub kind: String,
    pub version: String,
    pub url: String,
    pub sha512: String,
    /// Folder that proves it is installed (`sdk\<v>`, `shared\Microsoft.NETCore.App\<v>`).
    pub marker: PathBuf,
    pub size: Option<u64>,
}

fn major(v: &str) -> Option<u32> {
    v.split('.').next()?.parse().ok()
}

/// The win-x64 zip of `files` whose name starts with `prefix`.
fn win_zip(files: &Value, prefix: &str) -> Option<(String, String, Option<u64>)> {
    files.as_array()?.iter().find_map(|f| {
        let name = f["name"].as_str()?;
        (f["rid"].as_str() == Some("win-x64") && name.starts_with(prefix) && name.ends_with(".zip"))
            .then(|| {
                Some((
                    f["url"].as_str()?.to_string(),
                    f["hash"].as_str()?.to_lowercase(),
                    f["size"].as_u64(),
                ))
            })
            .flatten()
    })
}

/// What to install, from the release index and the channels' `releases.json`
/// (`channel(url)` reads one).
pub fn plan_components(index: &Value, channel: &dyn Fn(&str) -> Result<Value, String>) -> Result<Vec<Component>, String> {
    let list = index["releases-index"].as_array().ok_or("в releases-index.json нет списка выпусков")?;
    let active = |c: &&Value| c["support-phase"].as_str() == Some("active");
    let lts = list
        .iter()
        .filter(active)
        .filter(|c| c["release-type"].as_str() == Some("lts"))
        .max_by_key(|c| c["channel-version"].as_str().and_then(major).unwrap_or(0))
        .or_else(|| list.iter().filter(active).max_by_key(|c| c["channel-version"].as_str().and_then(major).unwrap_or(0)))
        .ok_or("нет поддерживаемого выпуска .NET")?;
    let sdk_major = lts["channel-version"].as_str().and_then(major).ok_or("нет номера выпуска")?;
    let mut out = Vec::new();
    // The SDK of the LTS channel.
    let sdk_v = lts["latest-sdk"].as_str().ok_or("нет latest-sdk")?.to_string();
    let rel = channel(lts["releases.json"].as_str().ok_or("нет releases.json")?)?;
    let sdk = rel["releases"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|r| std::iter::once(&r["sdk"]).chain(r["sdks"].as_array().into_iter().flatten()))
        .find(|s| s["version"].as_str() == Some(sdk_v.as_str()))
        .ok_or_else(|| format!("в выпуске нет SDK {sdk_v}"))?;
    let (url, sha512, size) = win_zip(&sdk["files"], "dotnet-sdk").ok_or("нет zip SDK для win-x64")?;
    out.push(Component {
        kind: "sdk".into(),
        marker: PathBuf::from("sdk").join(&sdk_v),
        version: sdk_v,
        url,
        sha512,
        size,
    });
    // Runtimes of the older channels from 8.0 on (patchers built for them run with `dotnet`).
    for c in list {
        let Some(m) = c["channel-version"].as_str().and_then(major) else { continue };
        if m < MIN_RUNTIME_MAJOR || m >= sdk_major {
            continue;
        }
        let Some(rt_v) = c["latest-runtime"].as_str() else { continue };
        let Some(url) = c["releases.json"].as_str() else { continue };
        let rel = channel(url)?;
        let found = rel["releases"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| &r["runtime"])
            .find(|r| r["version"].as_str() == Some(rt_v));
        if let Some(r) = found
            && let Some((url, sha512, size)) = win_zip(&r["files"], "dotnet-runtime")
        {
            out.push(Component {
                kind: "runtime".into(),
                marker: PathBuf::from("shared").join("Microsoft.NETCore.App").join(rt_v),
                version: rt_v.to_string(),
                url,
                sha512,
                size,
            });
        }
    }
    Ok(out)
}

/// SHA-512 of a file (lowercase hex).
pub fn sha512_file(p: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha512::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Moves everything of `from` over `to` (files of `to` with the same path are replaced:
/// side-by-side SDK and runtime folders, a newer `dotnet.exe` host).
fn overlay(from: &Path, to: &Path) -> std::io::Result<usize> {
    let mut n = 0;
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let src = e.path();
        let dest = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            if dest.is_dir() {
                n += overlay(&src, &dest)?;
            } else {
                std::fs::rename(&src, &dest)?;
                n += 1;
            }
        } else {
            if dest.is_file() {
                std::fs::remove_file(&dest)?;
            }
            std::fs::rename(&src, &dest)?;
            n += 1;
        }
    }
    Ok(n)
}

/// `DotnetSdkPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotnetSdkPlan {
    pub installed: bool,
    pub sdk_version: Option<String>,
    pub runtimes: Vec<String>,
    pub total_bytes: Option<u64>,
    pub folder: String,
    pub min_sdk: String,
    pub touches_c: Vec<String>,
}

/// What still lands on C: with DXMod's environment for Synthesis (Russian, for the
/// confirmation). Everything of .NET, NuGet, MSBuild and Synthesis's working folder is on the
/// build's drive (see `run::dotnet_env`).
pub fn touches_c() -> Vec<String> {
    vec![
        "Сам Synthesis проверяет файл %APPDATA%\\NuGet\\NuGet.Config на диске C: — только читает \
         (кнопка «исправить» в его окне записала бы туда). Сборки через DXMod берут NuGet.Config из \
         папки .NET на диске сборки (NugetConfigErrorVm.cs; NuGet читает APPDATA из окружения — \
         NuGetEnvironment.cs)."
            .to_string(),
        "Патчеры Synthesis — чужие программы: что они сами пишут при работе (например, свои \
         настройки в %LOCALAPPDATA%), DXMod не контролирует."
            .to_string(),
    ]
}

/// The planned components with their sizes, cached for a day in `<data>\cache\dotnet-plan.json`.
#[derive(Debug, Clone, Default, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CachedPlan {
    pub checked: i64,
    pub components: Vec<Component>,
}

/// File name in `<data>\cache`.
pub const PLAN_CACHE: &str = "dotnet-plan.json";

/// `Content-Length` of `url` (a `HEAD` request; nothing is downloaded).
pub fn head_size(url: &str) -> Option<u64> {
    let resp = agent().head(url).call().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.headers().get("content-length")?.to_str().ok()?.trim().parse().ok()
}

/// The highest SDK version folder with major `min` or more in `roots` (`10.0.404`).
pub fn installed_sdk(roots: &[PathBuf], min: u32) -> Option<String> {
    let mut best: Option<(Vec<u64>, String)> = None;
    for r in roots {
        let Ok(rd) = std::fs::read_dir(r.join("sdk")) else { continue };
        for e in rd.flatten().filter(|e| e.path().is_dir()) {
            let name = e.file_name().to_string_lossy().into_owned();
            let nums: Vec<u64> = name.split(['.', '-']).map_while(|p| p.parse().ok()).collect();
            if nums.first().is_some_and(|&m| m >= u64::from(min)) && best.as_ref().is_none_or(|b| nums > b.0) {
                best = Some((nums, name));
            }
        }
    }
    best.map(|b| b.1)
}

impl Core {
    /// `getDotnetSdkPlan`: what `installDotnetSdk` would do. The versions come from Microsoft's
    /// release metadata, the sizes from `HEAD` requests (both cached for a day).
    pub fn get_dotnet_sdk_plan(&self) -> AppResult<DotnetSdkPlan> {
        self.wait_ready();
        let tools = self.with_session(|s| Ok(s.instance.dir.join("tools")))?;
        let root = tools.join(DOTNET_DIR);
        let programs = self.tools_programs(&tools);
        let installed = installed_sdk(&programs.dotnet_roots, super::synthesis::MIN_SDK);
        let mut plan = DotnetSdkPlan {
            installed: installed.is_some(),
            sdk_version: installed.clone(),
            runtimes: Vec::new(),
            total_bytes: None,
            folder: root.display().to_string(),
            min_sdk: super::synthesis::MIN_SDK.to_string(),
            touches_c: touches_c(),
        };
        if installed.is_some() {
            return Ok(plan);
        }
        let path = self.paths.data_dir.join("cache").join(PLAN_CACHE);
        let now = doryx_nexus::now_secs();
        let cached: Option<CachedPlan> = std::fs::read(&path)
            .ok()
            .and_then(|d| serde_json::from_slice(&d).ok())
            .filter(|c: &CachedPlan| now - c.checked < super::latest::TTL_SECS && !c.components.is_empty());
        let comps = match cached {
            Some(c) => c.components,
            None => {
                let net = self.tools.net();
                let index = super::latest::get_json(&net.dotnet_index, "application/json")
                    .map_err(|e| AppError::new(format!("Microsoft: {e}")))?;
                let mut comps = plan_components(&index, &|url| {
                    super::latest::get_json(url, "application/json").map_err(|e| format!("Microsoft: {e}"))
                })
                .map_err(AppError::new)?;
                for c in comps.iter_mut().filter(|c| c.size.is_none()) {
                    c.size = head_size(&c.url);
                }
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let text = serde_json::to_vec_pretty(&CachedPlan { checked: now, components: comps.clone() })
                    .unwrap_or_default();
                let _ = doryx_core::fsutil::atomic_write(&path, &text);
                comps
            }
        };
        let todo: Vec<&Component> = comps.iter().filter(|c| !root.join(&c.marker).is_dir()).collect();
        plan.sdk_version = comps.iter().find(|c| c.kind == "sdk").map(|c| c.version.clone());
        plan.runtimes = comps.iter().filter(|c| c.kind == "runtime").map(|c| c.version.clone()).collect();
        plan.total_bytes = todo.iter().map(|c| c.size).sum::<Option<u64>>();
        Ok(plan)
    }

    /// `installDotnetSdk`: in the background (`tasks`, then `tools`).
    pub fn install_dotnet_sdk(self: &Arc<Self>) -> AppResult<()> {
        self.wait_ready();
        let tools = self.with_session(|s| Ok(s.instance.dir.join("tools")))?;
        if !try_flag(&self.tools.dotnet_busy) {
            return Err(AppError::new(".NET SDK уже устанавливается."));
        }
        let core = self.clone();
        let spawned = std::thread::Builder::new().name("dxmod-dotnet".into()).spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| core.install_dotnet_now(&tools)));
            core.tools.dotnet_busy.store(false, Ordering::SeqCst);
            match r {
                Ok(Ok(t)) => core.log(&format!("tools: .NET SDK: {t}")),
                Ok(Err(e)) => core.log(&format!("tools: .NET SDK failed: {e}")),
                Err(_) => core.log("tools: .NET SDK install panicked"),
            }
            core.tools_changed();
            core.emit_tools();
        });
        if let Err(e) = spawned {
            self.tools.dotnet_busy.store(false, Ordering::SeqCst);
            return Err(AppError::new(format!("Не удалось начать установку .NET SDK: {e}")));
        }
        Ok(())
    }

    /// The install on this thread; returns the Russian result.
    pub(crate) fn install_dotnet_now(&self, tools: &Path) -> AppResult<String> {
        let root = tools.join(DOTNET_DIR);
        let task = self.events.task_with_outcome(TASK, "Установка .NET SDK", TaskOutcome::Failed);
        let result = (|| -> AppResult<String> {
            let programs = self.tools_programs(tools);
            if let Some(m) = programs.sdk_majors().first().filter(|&&m| m >= 5) {
                return Ok(format!(".NET SDK {m} уже установлен — ставить ничего не нужно."));
            }
            task.progress(None, Some("Список выпусков .NET…".into()));
            let net = self.tools.net();
            let index = super::latest::get_json(&net.dotnet_index, "application/json")
                .map_err(|e| AppError::new(format!("Microsoft: {e}")))?;
            let comps = plan_components(&index, &|url| {
                super::latest::get_json(url, "application/json").map_err(|e| format!("Microsoft: {e}"))
            })
            .map_err(AppError::new)?;
            let todo: Vec<&Component> = comps.iter().filter(|c| !root.join(&c.marker).is_dir()).collect();
            if todo.is_empty() {
                return Ok(format!(".NET SDK уже установлен в {}.", root.display()));
            }
            let work = root.join(".download");
            std::fs::create_dir_all(&work).map_err(|e| AppError::new(format!("{}: {e}", work.display())))?;
            let total: u64 = todo.iter().filter_map(|c| c.size).sum();
            let mut done_before = 0u64;
            for (k, c) in todo.iter().enumerate() {
                let name = c.url.rsplit('/').next().unwrap_or("dotnet.zip").to_string();
                let zip = work.join(&name);
                let partial = work.join(format!("{name}{}", doryx_nexus::manager::UNFINISHED));
                let control = AtomicU8::new(doryx_nexus::fetch::CONTROL_NONE);
                let step = format!("{} {} ({} из {})", if c.kind == "sdk" { "SDK" } else { "среда .NET" }, c.version, k + 1, todo.len());
                if !zip.is_file() {
                    let end = doryx_nexus::fetch::fetch(&agent(), &c.url, &partial, &control, &mut |p| {
                        let all = total.max(1);
                        task.progress(
                            Some(((done_before + p.done) as f64 / all as f64).min(1.0) * 0.85),
                            Some(format!("{step}: {}", crate::nexus::size_text(p.done))),
                        );
                    });
                    match end {
                        doryx_nexus::fetch::FetchEnd::Complete { .. } => {
                            std::fs::rename(&partial, &zip).map_err(|e| AppError::new(format!("{}: {e}", zip.display())))?;
                        }
                        doryx_nexus::fetch::FetchEnd::Failed(e) => return Err(AppError::new(format!("Загрузка {name}: {e}"))),
                        doryx_nexus::fetch::FetchEnd::Refused(s) => return Err(AppError::new(format!("Загрузка {name}: ответ {s}"))),
                        doryx_nexus::fetch::FetchEnd::Stopped(_) => return Err(AppError::new("Загрузка остановлена.")),
                    }
                }
                task.progress(None, Some(format!("{step}: проверка SHA-512…")));
                let hash = sha512_file(&zip).map_err(|e| AppError::new(format!("{}: {e}", zip.display())))?;
                if hash != c.sha512 {
                    let _ = std::fs::remove_file(&zip);
                    return Err(AppError::new(format!(
                        "{name}: контрольная сумма SHA-512 не совпала с данными Microsoft — файл удалён, ничего не установлено."
                    )));
                }
                task.progress(None, Some(format!("{step}: распаковка…")));
                let staging = work.join(format!("x-{k}"));
                let _ = std::fs::remove_dir_all(&staging);
                let src = doryx_install::archive::ArchiveSource::open(&zip).map_err(AppError::new)?;
                let cancel = std::sync::atomic::AtomicBool::new(false);
                src.extract_all(&staging, &|_, _| {}, &cancel).map_err(AppError::new)?;
                overlay(&staging, &root).map_err(|e| AppError::new(format!("{}: {e}", root.display())))?;
                let _ = std::fs::remove_dir_all(&staging);
                let _ = std::fs::remove_file(&zip);
                done_before += c.size.unwrap_or(0);
            }
            let _ = std::fs::remove_dir_all(&work);
            let sdk = comps.iter().find(|c| c.kind == "sdk").map(|c| c.version.clone()).unwrap_or_default();
            let rts: Vec<String> = comps.iter().filter(|c| c.kind == "runtime").map(|c| c.version.clone()).collect();
            Ok(format!(
                ".NET SDK {sdk}{} установлен в {}. Synthesis запускается с ним; на диск C: ничего не записано.",
                if rts.is_empty() { String::new() } else { format!(" и среды выполнения {}", rts.join(", ")) },
                root.display()
            ))
        })();
        match &result {
            Ok(t) => {
                task.set_outcome(Some(TaskOutcome::Done));
                task.set_final_detail(Some(t.clone()));
            }
            Err(e) => task.set_final_detail(Some(e.0.clone())),
        }
        drop(task);
        self.tools_changed();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn index(base: &str) -> Value {
        serde_json::json!({"releases-index": [
            {"channel-version": "11.0", "latest-sdk": "11.0.100", "latest-runtime": "11.0.0", "release-type": "sts", "support-phase": "active", "releases.json": format!("{base}/11.0.json")},
            {"channel-version": "10.0", "latest-sdk": "10.0.404", "latest-runtime": "10.0.15", "release-type": "lts", "support-phase": "active", "releases.json": format!("{base}/10.0.json")},
            {"channel-version": "9.0", "latest-sdk": "9.0.321", "latest-runtime": "9.0.23", "release-type": "sts", "support-phase": "eol", "releases.json": format!("{base}/9.0.json")},
            {"channel-version": "8.0", "latest-sdk": "8.0.428", "latest-runtime": "8.0.34", "release-type": "lts", "support-phase": "eol", "releases.json": format!("{base}/8.0.json")},
            {"channel-version": "7.0", "latest-sdk": "7.0.410", "latest-runtime": "7.0.20", "release-type": "sts", "support-phase": "eol", "releases.json": format!("{base}/7.0.json")}
        ]})
    }

    #[test]
    fn the_lts_sdk_and_the_older_runtimes_are_planned() {
        let channel = |url: &str| -> Result<Value, String> {
            let v = url.rsplit('/').next().unwrap().trim_end_matches(".json").to_string();
            let files = |kind: &str, ver: &str| serde_json::json!([
                {"name": format!("dotnet-{kind}-win-x64.exe"), "rid": "win-x64", "url": format!("https://x/{kind}-{ver}.exe"), "hash": "AA"},
                {"name": format!("dotnet-{kind}-win-x64.zip"), "rid": "win-x64", "url": format!("https://x/{kind}-{ver}.zip"), "hash": "BB"},
                {"name": format!("dotnet-{kind}-win-arm64.zip"), "rid": "win-arm64", "url": "https://x/arm.zip", "hash": "CC"}
            ]);
            let (sdk, rt) = match v.as_str() {
                "10.0" => ("10.0.404", "10.0.15"),
                "9.0" => ("9.0.321", "9.0.23"),
                "8.0" => ("8.0.428", "8.0.34"),
                _ => return Err(format!("unexpected {url}")),
            };
            Ok(serde_json::json!({"releases": [
                {"release-version": rt, "sdk": {"version": sdk, "files": files("sdk", sdk)}, "runtime": {"version": rt, "files": files("runtime", rt)}}
            ]}))
        };
        let p = plan_components(&index("https://m"), &channel).unwrap();
        let got: Vec<(&str, &str, &str)> = p.iter().map(|c| (c.kind.as_str(), c.version.as_str(), c.url.as_str())).collect();
        assert_eq!(
            got,
            [
                ("sdk", "10.0.404", "https://x/sdk-10.0.404.zip"),
                ("runtime", "9.0.23", "https://x/runtime-9.0.23.zip"),
                ("runtime", "8.0.34", "https://x/runtime-8.0.34.zip"),
            ]
        );
        assert_eq!(p[0].sha512, "bb", "hashes compared in lowercase");
        assert_eq!(p[0].marker, Path::new(r"sdk\10.0.404"));
    }
}
