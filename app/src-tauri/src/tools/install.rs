//! `installTool` (in the background; the user's click is the consent):
//!
//! - **GitHub** (xEdit, Pandora, Synthesis): the asset of `releases/latest` chosen by the
//!   registry rules and this PC's .NET runtimes, downloaded with resume into the build's
//!   `downloads` folder (a `.meta` with its version and page next to it);
//! - **Nexus** (BodySlide, DynDOLOD): DXMod's download queue — Premium downloads directly; a
//!   free account gets the file page opened and DXMod waits for the «Mod Manager Download»
//!   link, as the starter pack does;
//! - **other** (xLODGen, forum only): the page is opened, the user unpacks it and points DXMod
//!   at the exe.
//!
//! `installAs: "tool"` unpacks into a new folder `<instance>\tools\<Tool> <version>` (an
//! existing folder is never touched: ` (2)`, ` (3)`… when the name is taken) and DXMod switches
//! the tool (and the tools of the same archive) to it in `<instance>\dxmod\tools.json`.
//! `installAs: "mod"` goes through the normal installer: a mod of the tool that exists is
//! replaced (its old files go to `dxmod\replaced`), else a new mod is made and enabled.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use doryx_install::archive::ArchiveSource;
use doryx_nexus::DownloadState;
use doryx_nexus::fetch::{FetchEnd, fetch};

use super::detect;
use super::latest::{agent, pick_asset};
use super::registry::{Registry, ToolSpec};
use super::store::{CachedLatest, ToolsFile};
use super::download_spec;
use crate::api::TaskOutcome;
use crate::error::{AppError, AppResult};
use crate::install::InstallModeArg;
use crate::recovery::instance_data_dir;
use crate::state::{Core, lock};

/// How long a free account's «Mod Manager Download» link is awaited.
pub const LINK_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const POLL: Duration = Duration::from_millis(200);

/// Task id of an install.
pub fn task_id(id: &str) -> String {
    format!("tool-install-{id}")
}

/// A free folder `base`, `base (2)`, `base (3)`…
pub fn free_dir(base: &Path) -> PathBuf {
    if !base.exists() {
        return base.to_path_buf();
    }
    let name = base.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    (2..1000)
        .map(|n| base.with_file_name(format!("{name} ({n})")))
        .find(|p| !p.exists())
        .unwrap_or_else(|| base.with_file_name(format!("{name} ({})", std::process::id())))
}

/// Folder-name safe text (`4.1.5f`, `5.0.0-beta`).
fn safe(s: &str) -> String {
    s.chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c })
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .to_string()
}

/// `.meta` next to a GitHub download (MO2 keys DXMod's installer reads: name, version, page).
fn github_meta(name: &str, version: &str, page: &str) -> String {
    use doryx_install::archive::ini::escape_value as e;
    format!(
        "[General]\r\ngameName=SkyrimSE\r\nmodID=0\r\nfileID=0\r\nurl={}\r\nname={}\r\nmodName={}\r\n\
         version={}\r\nrepository=GitHub\r\ninstalled=false\r\nuninstalled=false\r\npaused=false\r\nremoved=false\r\n",
        e(page),
        e(name),
        e(name),
        e(version)
    )
}

/// Unpacks `archive` into `staging`, then moves its content (a single top folder unwrapped)
/// to `dest`, which must not exist.
pub fn unpack_to(archive: &Path, staging: &Path, dest: &Path, progress: &(dyn Fn(u64, u64) + Sync)) -> AppResult<usize> {
    let src = ArchiveSource::open(archive).map_err(AppError::new)?;
    let _ = std::fs::remove_dir_all(staging);
    let cancel = AtomicBool::new(false);
    let stats = src.extract_all(staging, progress, &cancel).map_err(AppError::new)?;
    let entries: Vec<_> = std::fs::read_dir(staging)
        .map_err(|e| AppError::new(format!("{}: {e}", staging.display())))?
        .flatten()
        .collect();
    let root = match entries.as_slice() {
        [one] if one.file_type().is_ok_and(|t| t.is_dir()) => one.path(),
        _ => staging.to_path_buf(),
    };
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p).map_err(|e| AppError::new(format!("{}: {e}", p.display())))?;
    }
    if dest.exists() {
        return Err(AppError::new(format!("Папка {} уже есть.", dest.display())));
    }
    std::fs::rename(&root, dest).map_err(|e| {
        AppError::new(format!("Не удалось перенести файлы в {}: {e}", dest.display()))
    })?;
    let _ = std::fs::remove_dir_all(staging);
    Ok(stats.files)
}

impl Core {
    /// `installTool`: checks what can be checked at once (open build, account for Nexus), then
    /// downloads and installs in the background (`tasks`, `download-jobs`, then `tools`).
    pub fn install_tool(self: &Arc<Self>, id: &str) -> AppResult<()> {
        self.wait_ready();
        let reg = Registry::embedded();
        let spec = reg
            .get(id)
            .ok_or_else(|| AppError::new(format!("Неизвестный инструмент «{id}»")))?;
        let dl = download_spec(reg, spec);
        self.with_session(|_| Ok(()))?;
        if dl.download.site == "other" {
            let url = dl.download.url.clone();
            let opened = self.starter.open_url(&url);
            let detail = format!(
                "{} не скачивается автоматически: {} {url}. Распакуйте архив в отдельную папку \
                 (например, в папку tools сборки) и укажите exe кнопкой «Указать exe…».",
                spec.name,
                if opened.is_ok() { "страница загрузки открыта в браузере —" } else { "откройте страницу" }
            );
            let tid = task_id(id);
            self.events.task_start(&tid, &format!("Загрузка {}", spec.name), None);
            self.events.task_end(&tid, TaskOutcome::Cancelled, Some(detail));
            return Ok(());
        }
        if dl.download.site == "nexus" {
            let account = self.get_nexus_account()?;
            if !account.connected {
                return Err(doryx_nexus::NexusError::NoKey.into());
            }
            if let Some(e) = account.error {
                return Err(AppError::new(e));
            }
        }
        {
            let mut busy = lock(&self.tools.installing);
            if !busy.insert(dl.id.clone()) {
                return Err(AppError::new(format!("{} уже устанавливается.", dl.name)));
            }
        }
        let core = self.clone();
        let tool = spec.id.clone();
        let key = dl.id.clone();
        let spawned = std::thread::Builder::new()
            .name("dxmod-tool-install".into())
            .spawn(move || {
                let spec = Registry::embedded().get(&tool).expect("registry tool");
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| core.install_tool_now(spec)));
                lock(&core.tools.installing).remove(&key);
                match r {
                    Ok(Ok(text)) => core.log(&format!("tools: install {tool}: {text}")),
                    Ok(Err(e)) => core.log(&format!("tools: install {tool} failed: {e}")),
                    Err(_) => core.log(&format!("tools: install {tool} panicked")),
                }
                core.tools_changed();
                core.emit_tools();
            });
        if let Err(e) = spawned {
            lock(&self.tools.installing).remove(&dl.id);
            return Err(AppError::new(format!("Не удалось начать установку: {e}")));
        }
        Ok(())
    }

    /// The install itself, on the calling thread (the background thread of `installTool`, or a
    /// test). Returns the Russian result text, also shown as the task's final detail.
    pub(crate) fn install_tool_now(self: &Arc<Self>, spec: &ToolSpec) -> AppResult<String> {
        let reg = Registry::embedded();
        let dl = download_spec(reg, spec);
        // `cancelInstall` stops a tool install too (the download, the wait for an nxm link).
        self.tools.cancel.store(false, Ordering::SeqCst);
        let task = self
            .events
            .task_with_outcome(&task_id(&spec.id), &format!("Установка {}", spec.name), TaskOutcome::Failed)
            .cancelled_by(&self.tools.cancel);
        let result = (|| -> AppResult<String> {
            task.progress(None, Some("Проверка версии…".into()));
            let latest = self
                .latest_now(dl)
                .filter(|c| c.error.is_none() || c.version.is_some())
                .ok_or_else(|| AppError::new(format!("Не удалось узнать последнюю версию {}.", spec.name)))?;
            let version = latest.version.clone().unwrap_or_default();
            let archive = match dl.download.site.as_str() {
                "github" => self.github_download(dl, &latest, &task)?,
                "nexus" => self.nexus_download(dl, &latest, &task)?,
                _ => return Err(AppError::new("Этот инструмент скачивается только вручную.")),
            };
            let text = match dl.download.install_as.as_str() {
                "tool" => self.install_as_tool(reg, dl, &archive, &version, &task)?,
                _ => self.install_as_mod(reg, dl, &archive, &task)?,
            };
            if let Err(e) = doryx_install::archive::mark_download_installed(&archive) {
                self.log(&format!("tools: .meta of {} not marked installed: {e}", archive.display()));
            }
            self.download_installed_changed(&archive);
            Ok(text)
        })();
        match &result {
            Ok(text) => {
                task.set_outcome(Some(TaskOutcome::Done));
                task.set_final_detail(Some(text.clone()));
            }
            Err(e) => task.set_final_detail(Some(e.0.clone())),
        }
        drop(task);
        self.tools_changed();
        result
    }

    fn github_download(&self, dl: &ToolSpec, latest: &CachedLatest, task: &crate::events::TaskGuard<'_>) -> AppResult<PathBuf> {
        let tools = self.with_session(|s| Ok(s.instance.dir.join("tools")))?;
        let programs = self.tools_programs(&tools);
        let asset = pick_asset(&dl.download.assets, &latest.assets, &programs).ok_or_else(|| {
            AppError::new(format!(
                "В последнем выпуске {} нет подходящего файла ({}).",
                dl.name, dl.download.url
            ))
        })?;
        let dir = self
            .downloads_dir()
            .ok_or_else(|| AppError::new("Сборка MO2 не открыта: нужна её папка downloads."))?;
        std::fs::create_dir_all(&dir).map_err(|e| AppError::new(format!("{}: {e}", dir.display())))?;
        let name = doryx_nexus::text::sanitize_file_name(&asset.name);
        let target = dir.join(&name);
        // An archive already there is reused when its size and (when GitHub gives one) its
        // SHA-256 match the release asset.
        if target.is_file() && std::fs::metadata(&target).map(|m| m.len()).ok() == Some(asset.size) {
            match &asset.sha256 {
                Some(want) if sha256_file(&target).ok().as_deref() != Some(want.as_str()) => {
                    self.log(&format!("tools: {} has another SHA-256: downloaded again", target.display()));
                }
                _ => {
                    self.log(&format!("tools: {} already downloaded", target.display()));
                    return Ok(target);
                }
            }
        }
        let target = free_file(&target);
        let partial = PathBuf::from(format!("{}{}", target.display(), doryx_nexus::manager::UNFINISHED));
        let control = AtomicU8::new(doryx_nexus::fetch::CONTROL_NONE);
        let mut last = Instant::now() - Duration::from_secs(1);
        let total_text = crate::nexus::size_text(asset.size);
        let end = fetch(&agent(), &asset.url, &partial, &control, &mut |p| {
            if self.tools.cancel.load(Ordering::SeqCst) {
                control.store(doryx_nexus::fetch::CONTROL_CANCEL, Ordering::SeqCst);
            }
            if last.elapsed() >= Duration::from_millis(150) {
                last = Instant::now();
                let t = p.total.unwrap_or(asset.size).max(1);
                task.progress(
                    Some((p.done as f64 / t as f64) * 0.8),
                    Some(format!("{} из {total_text}", crate::nexus::size_text(p.done))),
                );
            }
        });
        match end {
            FetchEnd::Complete { .. } => {}
            FetchEnd::Failed(e) => {
                return Err(AppError::new(format!("Загрузка {} не удалась: {e}", asset.name)));
            }
            FetchEnd::Refused(code) => {
                return Err(AppError::new(format!("GitHub отказал в загрузке {} (код {code}).", asset.name)));
            }
            FetchEnd::Stopped(_) => {
                let _ = std::fs::remove_file(&partial);
                return Err(AppError::new("Установка отменена: загрузка остановлена."));
            }
        }
        if let Some(want) = &asset.sha256 {
            let got = sha256_file(&partial).map_err(|e| AppError::new(format!("{}: {e}", partial.display())))?;
            if &got != want {
                let _ = std::fs::remove_file(&partial);
                return Err(AppError::new(format!(
                    "{}: контрольная сумма SHA-256 не совпала с указанной на GitHub — файл удалён, ничего не установлено.",
                    asset.name
                )));
            }
        }
        std::fs::rename(&partial, &target).map_err(|e| AppError::new(format!("{}: {e}", target.display())))?;
        let meta = github_meta(&dl.name, latest.version.as_deref().unwrap_or_default(), &latest.page);
        let _ = std::fs::write(doryx_nexus::meta::meta_path(&target), meta);
        self.events.emit(crate::events::EV_DOWNLOADS_CHANGED, serde_json::Value::Null);
        Ok(target)
    }

    fn nexus_download(self: &Arc<Self>, dl: &ToolSpec, latest: &CachedLatest, task: &crate::events::TaskGuard<'_>) -> AppResult<PathBuf> {
        let mod_id = dl.download.nexus_mod_id.unwrap_or_default();
        let fid = latest
            .file_id
            .ok_or_else(|| AppError::new(format!("На Nexus не найден основной файл {}.", dl.name)))?;
        let dir = self
            .downloads_dir()
            .ok_or_else(|| AppError::new("Сборка MO2 не открыта: нужна её папка downloads."))?;
        // The Nexus API gives no hash in its files list, only the exact size: a downloaded
        // archive of this file is reused when its size matches.
        let reuse = |name: String| -> AppResult<PathBuf> {
            let p = dir.join(&name);
            match (latest.size, std::fs::metadata(&p).map(|m| m.len())) {
                (Some(want), Ok(have)) if want != have => Err(AppError::new(format!(
                    "Архив {name} в загрузках не совпадает по размеру с файлом на Nexus ({have} вместо {want} \
                     байт): удалите его в «Загрузках» и повторите."
                ))),
                _ => Ok(p),
            }
        };
        if let Some(name) = doryx_nexus::meta::find_download(&dir, mod_id, fid) {
            return reuse(name);
        }
        let manager = self.nexus_downloads();
        let account = self.get_nexus_account()?;
        let job_id = if account.is_premium {
            self.download_nexus_file(mod_id, fid)?.id
        } else {
            let before: Vec<(String, DownloadState)> = manager
                .list()
                .into_iter()
                .filter(|j| j.mod_id == Some(mod_id) && j.file_id == Some(fid))
                .map(|j| (j.id, j.state))
                .collect();
            let url = format!("{}&file_id={fid}", doryx_nexus::mod_page_url(mod_id, true));
            let opened = self.starter.open_url(&url).is_ok();
            task.notice(format!(
                "{}: нажмите «Mod Manager Download». Ссылку должен принять DXMod (обработчик \
                 nxm-ссылок в «Настройках»). Отменить ожидание: «Отменить» у установки.",
                if opened { "Страница файла открыта в браузере".to_string() } else { format!("Откройте {url}") }
            ));
            let start = Instant::now();
            loop {
                if self.tools.cancel.load(Ordering::SeqCst) {
                    return Err(AppError::new("Установка отменена: ссылку Nexus так и не получили."));
                }
                if let Some(name) = doryx_nexus::meta::find_download(&dir, mod_id, fid) {
                    return reuse(name);
                }
                if let Some(j) = manager.list().into_iter().find(|j| {
                    j.mod_id == Some(mod_id)
                        && j.file_id == Some(fid)
                        && !before.iter().any(|(id, st)| *id == j.id && *st == j.state)
                }) {
                    break j.id;
                }
                if start.elapsed() >= LINK_TIMEOUT {
                    return Err(AppError::new(format!(
                        "Ссылка Nexus для {} не пришла за {} мин.",
                        dl.name,
                        LINK_TIMEOUT.as_secs() / 60
                    )));
                }
                std::thread::sleep(POLL);
            }
        };
        loop {
            if self.tools.cancel.load(Ordering::SeqCst) {
                return Err(AppError::new("Установка отменена: загрузка осталась в очереди загрузок."));
            }
            let Some(j) = manager.get(&job_id) else {
                return Err(AppError::new("Загрузка пропала из очереди загрузок."));
            };
            match j.state {
                DownloadState::Done => {
                    return j
                        .path
                        .map(PathBuf::from)
                        .filter(|p| p.is_file())
                        .ok_or_else(|| AppError::new("Архив скачан, но его нет в загрузках."));
                }
                DownloadState::Failed => {
                    return Err(AppError::new(j.error.unwrap_or_else(|| "Загрузка не удалась.".into())));
                }
                DownloadState::Canceled => return Err(AppError::new("Загрузку отменили в очереди загрузок.")),
                _ => {
                    let p = j.size_bytes.filter(|&s| s > 0).map(|s| j.done_bytes as f64 / s as f64 * 0.8);
                    task.progress(p, Some("Загрузка с Nexus…".into()));
                }
            }
            std::thread::sleep(POLL);
        }
    }

    /// Unpacks into `<instance>\tools\<folder> <version>` and switches the tools of this archive.
    fn install_as_tool(
        &self,
        reg: &Registry,
        dl: &ToolSpec,
        archive: &Path,
        version: &str,
        task: &crate::events::TaskGuard<'_>,
    ) -> AppResult<String> {
        let (tools, dxmod) = self.with_session(|s| Ok((s.instance.dir.join("tools"), instance_data_dir(&s.instance))))?;
        let folder = dl.download.folder.clone().unwrap_or_else(|| dl.name.clone());
        let base = if version.is_empty() { tools.join(safe(&folder)) } else { tools.join(safe(&format!("{folder} {version}"))) };
        let dest = free_dir(&base);
        let staging = dxmod.join(crate::install::STAGING_DIR).join(format!("t-{}-{}", dl.id, std::process::id()));
        task.progress(Some(0.8), Some("Распаковка…".into()));
        let files = unpack_to(archive, &staging, &dest, &|done, total| {
            if total > 0 {
                task.progress(Some(0.8 + 0.2 * done as f64 / total as f64), Some("Распаковка…".into()));
            }
        })?;
        // Every tool that ships in this archive (xEdit + Quick Auto Clean, TexGen + DynDOLOD).
        let mut switched = Vec::new();
        let family: Vec<&ToolSpec> = reg.tools.iter().filter(|t| download_spec(reg, t).id == dl.id).collect();
        ToolsFile::update(&dxmod, |f| {
            for t in &family {
                // A tool without its own exe in the archive runs the exe of the tool it falls
                // back to (Quick Auto Clean: xEdit64.exe -qac).
                let exe = detect::find_exe_below(&dest, t).or_else(|| {
                    let base = reg.get(&t.fallback.as_ref()?.tool)?;
                    detect::find_exe_below(&dest, base)
                });
                if let Some(exe) = exe {
                    let st = f.tools.entry(t.id.clone()).or_default();
                    st.installed_path = Some(exe.display().to_string());
                    st.installed_version = (!version.is_empty()).then(|| version.to_string());
                    switched.push(t.name.clone());
                }
            }
        })?;
        if switched.is_empty() {
            return Err(AppError::new(format!(
                "В архиве {} нет {} — файлы распакованы в {}.",
                archive.display(),
                dl.exe.join(" / "),
                dest.display()
            )));
        }
        Ok(format!(
            "{} {version} установлен в {} ({}); DXMod запускает его оттуда: {}.",
            dl.name,
            dest.display(),
            crate::ru::count(files, ["файл", "файла", "файлов"]),
            switched.join(", ")
        ))
    }

    /// The normal installer: replace the mod of the tool that is there, else a new enabled mod.
    fn install_as_mod(self: &Arc<Self>, reg: &Registry, dl: &ToolSpec, archive: &Path, task: &crate::events::TaskGuard<'_>) -> AppResult<String> {
        let detected = self.tools_detected(true)?;
        let existing = detected
            .iter()
            .filter(|d| download_spec(reg, reg.get(&d.id).expect("tool")).id == dl.id)
            .find_map(|d| {
                let exe = d.exe.as_ref()?;
                self.with_session(|s| {
                    Ok(s.profile
                        .mods
                        .iter()
                        .filter(|m| m.kind == doryx_core::ModKind::Regular)
                        .find(|m| m.path.as_ref().is_some_and(|p| exe.starts_with(p)))
                        .map(|m| m.name.clone()))
                })
                .ok()
                .flatten()
            });
        task.progress(Some(0.85), Some("Установка мода…".into()));
        let rt = self.detected_runtime().ok().and_then(|r| crate::starter::game_rt(r.key));
        let (mode, name) = match &existing {
            Some(n) => (InstallModeArg::Replace, Some(n.as_str())),
            None => (InstallModeArg::New, None),
        };
        let (res, _) = self
            .install_archive_auto(archive, name, &dl.name, mode, true, rt)
            .map_err(|(_, t)| AppError::new(t))?;
        let Some(n) = existing else {
            return Ok(format!("{} установлен как мод «{}» и включён.", dl.name, res.mod_name));
        };
        // The installer moved the old folder away whole; the user's data comes back.
        let old = lock(&self.install.last_replaced).remove(&doryx_core::text::fold_case(&res.mod_name).into_owned());
        let mod_dir = self.with_session(|s| Ok(s.instance.paths.mods.join(&res.mod_name)))?;
        let Some(old) = old else {
            return Ok(format!("{} обновлён в моде «{n}».", dl.name));
        };
        let downloads = self.downloads_dir();
        let old_archive = old_archive_of(&old, downloads.as_deref());
        let index = old_archive.as_deref().and_then(|a| ArchiveIndex::open(a).ok());
        let user = dl.user_data.clone().unwrap_or_default();
        let kept = keep_user_files(&old, &mod_dir, &user, index.as_ref())?;
        self.log(&format!(
            "tools: {} update kept {} user files from {} (old archive {:?}): {kept:?}",
            dl.id,
            kept.len(),
            old.display(),
            old_archive
        ));
        let list = kept.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
        let more = if kept.len() > 5 { " и другие" } else { "" };
        let how = match &index {
            Some(_) => "сверено со старым архивом мода в загрузках".to_string(),
            None => "старого архива мода нет в загрузках, поэтому оставлены только настройки по известным \
                     путям, а свои добавленные файлы не угадываются"
                .to_string(),
        };
        Ok(if kept.is_empty() {
            format!(
                "{} обновлён в моде «{n}». Ваших настроек и своих файлов там не нашлось ({how}). Прежняя \
                 версия мода целиком сохранена в {}.",
                dl.name,
                old.display()
            )
        } else {
            format!(
                "{} обновлён в моде «{n}». Оставлены ваши файлы ({}): {list}{more} ({how}). Прежняя версия \
                 мода целиком сохранена в {}.",
                dl.name,
                kept.len(),
                old.display()
            )
        })
    }
}

/// The archive an installed mod came from: its `meta.ini` `installationFile` (an absolute path,
/// or a name in the downloads folder), when that file is still there.
pub fn old_archive_of(mod_dir: &Path, downloads: Option<&Path>) -> Option<PathBuf> {
    let data = std::fs::read(mod_dir.join("meta.ini")).ok()?;
    let file = doryx_core::metaini::MetaIni::parse(&data).installation_file?;
    let file = file.trim();
    if file.is_empty() {
        return None;
    }
    let p = PathBuf::from(file.replace('/', "\\"));
    if p.is_absolute() {
        return p.is_file().then_some(p);
    }
    let p = downloads?.join(p.file_name()?);
    p.is_file().then_some(p)
}

/// The files of a mod's original archive, matched to the mod's relative paths by their end (the
/// archive may have a wrapper folder or FOMOD option folders above the mod's own paths).
pub struct ArchiveIndex {
    src: ArchiveSource,
    /// Normalised archive paths (`a/b/c.xml`, lowercase) with their original spelling.
    paths: Vec<(String, String)>,
}

impl ArchiveIndex {
    pub fn open(archive: &Path) -> Result<ArchiveIndex, String> {
        use doryx_install::source::{ModSource, norm};
        let src = ArchiveSource::open(archive)?;
        let paths = src.files().iter().map(|f| (norm(&f.path), f.path.clone())).collect();
        Ok(ArchiveIndex { src, paths })
    }

    /// The archive entries that are this mod file.
    fn matches(&self, rel: &str) -> Vec<&str> {
        let r = doryx_install::source::norm(rel);
        self.paths
            .iter()
            .filter(|(n, _)| *n == r || n.ends_with(&format!("/{r}")))
            .map(|(_, orig)| orig.as_str())
            .collect()
    }

    /// Whether `rel` was in the archive, and whether `bytes` equal one of its versions there.
    fn state(&self, rel: &str, bytes: &[u8]) -> (bool, bool) {
        use doryx_install::source::ModSource;
        let hits = self.matches(rel);
        if hits.is_empty() {
            return (false, false);
        }
        let same = self.src.read_many(&hits).into_iter().flatten().any(|d| d == bytes);
        (true, same)
    }
}

fn under(rel: &str, folder: &str) -> bool {
    let r = rel.to_lowercase().replace('/', "\\");
    let f = folder.to_lowercase().replace('/', "\\");
    r.starts_with(&format!("{}\\", f.trim_end_matches('\\')))
}

/// After an update that replaced a tool's mod (`old` = the old folder, kept whole as the
/// backup), the user's data goes back into `new_dir`:
///
/// - `user.files` (exact paths, e.g. BodySlide `Config.xml`, Pandora `Settings.json`): kept over the
///   new version's file, unless the old archive shows it is the author's untouched file;
/// - files in `user.folders` (slider presets and groups): with the old archive, the ones the
///   user made or changed (not in it, or different); without it, only those the new version lacks
///   (a shipped preset of the new version is never replaced on a guess);
/// - any other file the user added: only with the old archive (not in it) and when the new
///   version has no file there. Files the author removed are not brought back.
///
/// `meta.ini` is the installer's. Returns the relative paths kept.
pub fn keep_user_files(
    old: &Path,
    new_dir: &Path,
    user: &super::registry::UserData,
    archive: Option<&ArchiveIndex>,
) -> AppResult<Vec<String>> {
    let mut kept = Vec::new();
    let mut files: Vec<String> = super::run::snapshot_files(old).into_values().map(|(r, _)| r).collect();
    files.sort();
    for rel in files {
        if rel.eq_ignore_ascii_case("meta.ini") {
            continue;
        }
        let exact = user.files.iter().any(|f| doryx_core::text::eq_fold(&f.replace('/', "\\"), &rel));
        let in_folder = user.folders.iter().any(|f| under(&rel, f));
        let src = old.join(&rel);
        let dest = new_dir.join(&rel);
        let keep = match archive {
            Some(idx) => {
                let bytes = std::fs::read(&src).map_err(|e| AppError::new(format!("{}: {e}", src.display())))?;
                let (in_archive, untouched) = idx.state(&rel, &bytes);
                if exact || in_folder {
                    !in_archive || !untouched
                } else {
                    !in_archive && !dest.exists()
                }
            }
            None => exact || (in_folder && !dest.exists()),
        };
        if keep {
            if let Some(p) = dest.parent() {
                std::fs::create_dir_all(p).map_err(|e| AppError::new(format!("{}: {e}", p.display())))?;
            }
            std::fs::copy(&src, &dest).map_err(|e| AppError::new(format!("{}: {e}", dest.display())))?;
            kept.push(rel);
        }
    }
    Ok(kept)
}

/// SHA-256 of a file (lowercase hex).
pub fn sha256_file(p: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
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

/// A free file name `x.7z`, `x (2).7z`…
pub fn free_file(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..1000)
        .map(|n| p.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|c| !c.exists())
        .unwrap_or_else(|| p.with_file_name(format!("{stem} ({}){ext}", std::process::id())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, data) in files {
                w.start_file(*name, opts).unwrap();
                w.write_all(data.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    fn bodyslide_user() -> crate::tools::registry::UserData {
        crate::tools::registry::Registry::embedded().get("bodyslide").unwrap().user_data.clone().unwrap()
    }

    /// The old BodySlide mod as the user left it, the new version as installed.
    fn old_and_new(base: &Path) -> (PathBuf, PathBuf) {
        let _ = std::fs::remove_dir_all(base);
        let (old, new) = (base.join("old"), base.join("new"));
        let w = |p: PathBuf, t: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        let bs = r"CalienteTools\BodySlide";
        w(old.join(bs).join("Config.xml"), "<GameDataPath>D:\\mine</GameDataPath>");
        w(old.join(bs).join("BuildSelection.xml"), "shipped selection");
        w(old.join(bs).join(r"SliderPresets\CBBE.xml"), "my edit");
        w(old.join(bs).join(r"SliderPresets\Shipped.xml"), "shipped preset");
        w(old.join(bs).join(r"SliderPresets\Mine.xml"), "my preset");
        w(old.join(bs).join(r"SliderGroups\MyGroup.xml"), "my group");
        w(old.join(bs).join("BodySlide.exe"), "old exe");
        w(old.join(bs).join(r"res\removed.png"), "removed by the author");
        w(old.join(bs).join(r"res\lang\config.xml"), "old bundled");
        w(old.join(bs).join(r"ShapeData\Mine\mine.nif"), "made by the user");
        w(old.join("meta.ini"), "[General]\r\ninstallationFile=BodySlide 5.8.2.7z\r\n");
        w(new.join(bs).join("Config.xml"), "<GameDataPath></GameDataPath>");
        w(new.join(bs).join(r"SliderPresets\CBBE.xml"), "shipped v2");
        w(new.join(bs).join("BodySlide.exe"), "new exe");
        w(new.join(bs).join(r"res\lang\config.xml"), "new bundled");
        w(new.join("meta.ini"), "installer meta");
        (old, new)
    }

    #[test]
    fn a_tool_mod_update_keeps_the_users_data_by_known_paths() {
        let base = std::env::temp_dir().join(format!("dxmod-keep-user-a-{}", std::process::id()));
        let (old, new) = old_and_new(&base);
        // The old archive (a wrapper folder above the mod's paths), in the downloads folder.
        let downloads = base.join("downloads");
        std::fs::create_dir_all(&downloads).unwrap();
        let p = |r: &str| format!("BodySlide 5.8.2/CalienteTools/BodySlide/{r}");
        let archive = zip_of(&[
            (&p("Config.xml"), "<GameDataPath></GameDataPath>"),
            (&p("BuildSelection.xml"), "shipped selection"),
            (&p("SliderPresets/CBBE.xml"), "shipped v1"),
            (&p("SliderPresets/Shipped.xml"), "shipped preset"),
            (&p("BodySlide.exe"), "old exe"),
            (&p("res/removed.png"), "removed by the author"),
            (&p("res/lang/config.xml"), "old bundled"),
        ]);
        std::fs::write(downloads.join("BodySlide 5.8.2.7z"), archive).unwrap();
        let found = old_archive_of(&old, Some(&downloads)).unwrap();
        let idx = ArchiveIndex::open(&found).unwrap();
        let kept = keep_user_files(&old, &new, &bodyslide_user(), Some(&idx)).unwrap();
        let read = |r: &str| std::fs::read_to_string(new.join(r)).ok();
        let bs = |r: &str| format!(r"CalienteTools\BodySlide\{r}");
        assert_eq!(read(&bs("Config.xml")).as_deref(), Some("<GameDataPath>D:\\mine</GameDataPath>"), "changed by the user");
        assert_eq!(read(&bs("BuildSelection.xml")), None, "the author's untouched file is not brought back");
        assert_eq!(read(&bs(r"SliderPresets\CBBE.xml")).as_deref(), Some("my edit"), "the user's edit wins");
        assert_eq!(read(&bs(r"SliderPresets\Shipped.xml")), None, "an untouched shipped preset the author dropped stays gone");
        assert_eq!(read(&bs(r"SliderPresets\Mine.xml")).as_deref(), Some("my preset"));
        assert_eq!(read(&bs(r"SliderGroups\MyGroup.xml")).as_deref(), Some("my group"));
        assert_eq!(read(&bs("BodySlide.exe")).as_deref(), Some("new exe"));
        assert_eq!(read(&bs(r"res\removed.png")), None, "a file the author removed stays removed");
        assert_eq!(read(&bs(r"res\lang\config.xml")).as_deref(), Some("new bundled"), "only exact paths are settings");
        assert_eq!(read(&bs(r"ShapeData\Mine\mine.nif")).as_deref(), Some("made by the user"), "never in the archive");
        assert_eq!(read("meta.ini").as_deref(), Some("installer meta"));
        assert_eq!(kept.len(), 5, "{kept:?}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn without_the_old_archive_only_known_settings_are_kept() {
        let base = std::env::temp_dir().join(format!("dxmod-keep-user-b-{}", std::process::id()));
        let (old, new) = old_and_new(&base);
        assert!(old_archive_of(&old, Some(&base.join("downloads"))).is_none());
        let kept = keep_user_files(&old, &new, &bodyslide_user(), None).unwrap();
        let read = |r: &str| std::fs::read_to_string(new.join(r)).ok();
        let bs = |r: &str| format!(r"CalienteTools\BodySlide\{r}");
        assert_eq!(read(&bs("Config.xml")).as_deref(), Some("<GameDataPath>D:\\mine</GameDataPath>"));
        assert_eq!(read(&bs("BuildSelection.xml")).as_deref(), Some("shipped selection"), "an exact settings path");
        assert_eq!(read(&bs(r"SliderPresets\CBBE.xml")).as_deref(), Some("shipped v2"), "never replaced on a guess");
        assert_eq!(read(&bs(r"SliderPresets\Mine.xml")).as_deref(), Some("my preset"), "the new version lacks it");
        assert_eq!(read(&bs(r"res\removed.png")), None);
        assert_eq!(read(&bs(r"ShapeData\Mine\mine.nif")), None, "no archive: not guessed");
        assert_eq!(read(&bs(r"res\lang\config.xml")).as_deref(), Some("new bundled"));
        assert_eq!(kept.len(), 5, "Config, BuildSelection, Shipped, Mine, MyGroup: {kept:?}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn free_names() {
        let base = std::env::temp_dir().join(format!("dxmod-free-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("xEdit 4.1.5f")).unwrap();
        assert_eq!(free_dir(&base.join("xEdit 4.1.5f")), base.join("xEdit 4.1.5f (2)"));
        assert_eq!(free_dir(&base.join("new")), base.join("new"));
        std::fs::write(base.join("a.7z"), b"").unwrap();
        assert_eq!(free_file(&base.join("a.7z")), base.join("a (2).7z"));
        assert_eq!(safe("xEdit 4.1.5f"), "xEdit 4.1.5f");
        assert_eq!(safe("a:b?"), "a_b_");
        let _ = std::fs::remove_dir_all(&base);
    }
}
