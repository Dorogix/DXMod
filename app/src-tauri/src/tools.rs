//! Built-in tools («Встроенные инструменты», FEATURES step 9): `listTools`, `installTool`,
//! `runTool`, `setToolOutputMod`, `setToolPath`, `installDotnetSdk` and the `tools` event.
//!
//! - [`registry`]: `data\tools.json` (exe names, version sources, arguments, output, download,
//!   requirements, with the source URLs of every fact).
//! - [`detect`]: finds each tool (the exe picked by the user, DXMod's install, MO2 executables,
//!   `<instance>\tools\**`, the mods), reads its version, the tool's own settings and the
//!   requirements.
//! - [`args`]: the user's MO2 arguments plus the switches that point the tool at the build's
//!   game (xEdit `-D:"<Stock Game>\Data\"`, Pandora `--tesv:"<Stock Game>"`, LOD tools `-sse`,
//!   `-d:`, `-o:`).
//! - [`overwrites`]: the output mod = MO2 `custom_overwrites` in the profile `settings.ini`.
//! - [`run`]: `runTool` through the VFS, the before/after diff of the output, the refresh.
//! - [`latest`]: newest versions (GitHub releases, Nexus files), cached for a day.
//! - [`install`] / [`dotnet`]: downloads into `<instance>\tools\<Tool> <version>` or as a mod;
//!   the portable .NET SDK for Synthesis in `<instance>\tools\dotnet`.
//! - [`store`] keeps `<instance>\dxmod\tools.json` and the version cache.

pub mod args;
pub mod detect;
pub mod dotnet;
pub mod guard;
pub mod install;
pub mod latest;
pub mod overwrites;
pub mod pandora;
pub mod registry;
pub mod run;
pub mod store;
pub mod synthesis;
pub mod jsonedit;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use doryx_core::ModKind;
use doryx_core::text::{eq_fold, fold_case};
use serde::Serialize;
use serde_json::Value;

use crate::error::{AppError, AppResult};
use crate::recovery::instance_data_dir;
use crate::state::{Core, Session, lock};
use detect::{DetectInput, Detected, ModSnap, ProgramsEnv};
use registry::{Registry, ToolSpec};
use store::{LastRun, LatestCache, ToolsFile};

/// Event with the whole `ToolInfo[]` (must match `app/src/api/tauri.ts`).
pub const EV_TOOLS: &str = "tools";
/// A detection is reused this long for the same list (exes added by hand show up after it).
const DETECT_TTL: std::time::Duration = std::time::Duration::from_secs(15);

/// `ToolDownload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDownload {
    /// `"nexus" | "github" | "other"`.
    pub site: String,
    pub url: String,
    pub file_name: Option<String>,
    pub version: Option<String>,
    pub size_bytes: Option<u64>,
    /// `"tool" | "mod"`.
    pub install_as: String,
    pub premium_only: bool,
}

/// `ToolInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub id: String,
    pub name: String,
    pub purpose: String,
    /// `"ready" | "missing" | "update" | "needs-setup" | "running"`.
    pub state: &'static str,
    pub version: Option<String>,
    pub latest: Option<String>,
    pub path: Option<String>,
    /// `"mo2" | "tools" | "mod" | "dxmod" | "user"`.
    pub source: Option<&'static str>,
    pub executable_title: Option<String>,
    pub arguments: String,
    pub output_mod: Option<String>,
    pub suggested_output_mod: Option<String>,
    pub problems: Vec<String>,
    pub requires: Vec<String>,
    pub download: Option<ToolDownload>,
    pub last_run: Option<LastRun>,
    /// True only for Synthesis when its patchers must be built outside the VFS first
    /// (`prepareSynthesis`, the «Подготовить патчеры» button).
    pub needs_prepare: bool,
    /// «Автоперегенерация»: is this tool's output stale (generators only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub regen: Option<crate::regen::model::RegenBadge>,
}

/// `ToolRunResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolRunResult {
    pub exit_code: Option<i64>,
    pub duration_ms: u64,
    pub output_mod: Option<String>,
    pub new_files: usize,
    pub changed_files: usize,
    pub message: String,
    /// Files OUTSIDE the output that changed (or, from DXMod's pre-run copy, vanished) during
    /// the run: in other enabled mods, or in the game's Data (`mod` = «Data игры»). Not the
    /// output mod, not overwrite, not the mod the tool itself lives in.
    pub changed_in_other_mods: Vec<ChangedFile>,
    /// A `folder` tool's previous output, moved to `dxmod\replaced\<mod> <time>` before the run
    /// and kept there (for «Автоперегенерация»'s undo). Not in the contract.
    #[serde(skip)]
    pub previous_output: Option<PathBuf>,
}

/// `ToolRunResult.changedInOtherMods[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangedFile {
    /// The mod's list name (or «Data игры»).
    pub r#mod: String,
    /// Relative to the mod folder (= relative to Data).
    pub file: String,
}

/// Network endpoints (tests point them at a loopback server or switch them off).
#[derive(Debug, Clone)]
pub struct NetConfig {
    pub github_api: String,
    pub dotnet_index: String,
    /// Version checks in the background (off in tests unless a test turns them on).
    pub background: bool,
}

impl Default for NetConfig {
    /// Tests never reach the real servers: a closed loopback port unless a test sets its mock.
    fn default() -> NetConfig {
        if cfg!(test) {
            return NetConfig {
                github_api: "http://127.0.0.1:9".into(),
                dotnet_index: "http://127.0.0.1:9/releases-index.json".into(),
                background: false,
            };
        }
        NetConfig {
            github_api: "https://api.github.com".into(),
            dotnet_index: dotnet::RELEASES_INDEX.into(),
            background: true,
        }
    }
}

/// A detection kept for one list.
struct CachedDetection {
    session: u64,
    generation: u64,
    at: std::time::Instant,
    tools: Arc<Vec<Detected>>,
}

/// Tools state of the core.
#[derive(Default)]
pub struct ToolsRuntime {
    /// Id of the tool being run.
    pub(crate) running: Mutex<Option<String>>,
    /// Ids being installed (one install per tool).
    pub(crate) installing: Mutex<HashSet<String>>,
    pub(crate) dotnet_busy: AtomicBool,
    pub(crate) refreshing: AtomicBool,
    /// Set by `cancelInstall`: stops a tool install (download, nxm wait).
    pub(crate) cancel: AtomicBool,
    /// Set by `cancelRebuild`: closes the running unattended tool (its deadline loop).
    pub(crate) cancel_run: AtomicBool,
    cache: Mutex<Option<CachedDetection>>,
    pub(crate) net: Mutex<NetConfig>,
    /// Tests: .NET / Visual C++ facts instead of this PC's.
    pub(crate) programs: Mutex<Option<ProgramsEnv>>,
}

impl ToolsRuntime {
    pub(crate) fn net(&self) -> NetConfig {
        lock(&self.net).clone()
    }
}

/// The spec whose download a tool uses (`sameAs`).
pub(crate) fn download_spec<'a>(reg: &'a Registry, spec: &'a ToolSpec) -> &'a ToolSpec {
    spec.download
        .same_as
        .as_deref()
        .and_then(|id| reg.get(id))
        .unwrap_or(spec)
}

/// Mods of the profile for detection (regular mods only).
fn mod_snaps(s: &Session) -> Vec<ModSnap> {
    s.profile
        .mods
        .iter()
        .filter(|m| m.kind == ModKind::Regular && !m.is_separator)
        .filter_map(|m| {
            Some(ModSnap {
                name: m.name.clone(),
                path: m.path.clone()?,
                enabled: m.enabled,
                nexus_id: m.meta.as_ref().and_then(crate::nexus::meta_page_id),
                version: m.meta.as_ref().and_then(|x| x.version.clone()),
            })
        })
        .collect()
}

impl Core {
    /// `<instance>\dxmod` of the open build.
    pub(crate) fn tools_dxmod_dir(&self) -> AppResult<PathBuf> {
        self.with_session(|s| Ok(instance_data_dir(&s.instance)))
    }

    fn latest_path(&self) -> PathBuf {
        self.paths.data_dir.join("cache").join(store::LATEST_FILE)
    }

    pub(crate) fn tools_programs(&self, instance_tools: &Path) -> ProgramsEnv {
        lock(&self.tools.programs)
            .clone()
            .unwrap_or_else(|| ProgramsEnv::detect(instance_tools))
    }

    /// What detection reads, from the current session.
    pub(crate) fn tools_input(&self) -> AppResult<(DetectInput, u64, u64)> {
        let (mut input, sid, generation) = self.with_session(|s| {
            let inst = &s.instance;
            Ok((
                DetectInput {
                    instance_dir: inst.dir.clone(),
                    mods_dir: inst.paths.mods.clone(),
                    game_dir: inst.game.path.clone(),
                    data_dir: inst.game.data_dir.clone(),
                    overwrite_dir: inst.paths.overwrite.clone(),
                    executables: inst.executables.clone(),
                    mods: mod_snaps(s),
                    custom_overwrites: s
                        .profile
                        .settings
                        .custom_overwrites
                        .iter()
                        .map(|c| (c.executable.clone(), c.mod_name.clone()))
                        .collect(),
                    store: ToolsFile::read(&instance_data_dir(inst)),
                    programs: ProgramsEnv::default(),
                },
                s.id,
                s.generation,
            ))
        })?;
        input.programs = self.tools_programs(&input.tools_dir());
        Ok((input, sid, generation))
    }

    /// Detection of the current list (cached per list generation).
    pub(crate) fn tools_detected(&self, fresh: bool) -> AppResult<Arc<Vec<Detected>>> {
        let key = self.with_session(|s| Ok((s.id, s.generation)))?;
        if !fresh
            && let Some(c) = lock(&self.tools.cache).as_ref()
            && (c.session, c.generation) == key
            && c.at.elapsed() < DETECT_TTL
        {
            return Ok(c.tools.clone());
        }
        let (input, sid, generation) = self.tools_input()?;
        let started = std::time::Instant::now();
        let d = Arc::new(detect::detect_all(Registry::embedded(), &input));
        self.log(&format!(
            "tools: detection in {} ms: {}",
            started.elapsed().as_millis(),
            d.iter()
                .map(|t| format!(
                    "{}={}",
                    t.id,
                    t.exe.as_ref().map_or("-".into(), |p| p.display().to_string())
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        *lock(&self.tools.cache) = Some(CachedDetection {
            session: sid,
            generation,
            at: std::time::Instant::now(),
            tools: d.clone(),
        });
        Ok(d)
    }

    /// Forgets the cached detection (after a setting, an install or a run).
    pub(crate) fn tools_changed(&self) {
        *lock(&self.tools.cache) = None;
    }

    /// `ToolInfo` of a detected tool.
    fn tool_info(&self, reg: &Registry, d: &Detected, cache: &LatestCache, programs: &ProgramsEnv) -> ToolInfo {
        let spec = reg.get(&d.id).expect("registry tool");
        let dl_spec = download_spec(reg, spec);
        let cached = latest::cached_for(dl_spec, cache);
        let latest = cached.as_ref().and_then(|c| c.version.clone());
        let running = lock(&self.tools.running).as_deref() == Some(d.id.as_str());
        let update = matches!(
            (&d.version, &latest),
            (Some(v), Some(l)) if doryx_nexus::text::is_newer(l, v)
        );
        let state = if running {
            "running"
        } else if d.exe.is_none() {
            "missing"
        } else if !d.problems.is_empty() {
            "needs-setup"
        } else if update {
            "update"
        } else {
            "ready"
        };
        let download = (d.exe.is_none() || update)
            .then(|| latest::download_of(dl_spec, cached.as_ref(), programs));
        ToolInfo {
            id: d.id.clone(),
            name: spec.name.clone(),
            purpose: spec.purpose.clone(),
            state,
            version: d.version.clone(),
            latest,
            path: d.exe.as_ref().map(|p| p.display().to_string()),
            source: d.source.map(|s| s.as_str()),
            executable_title: d.mo2_title.clone(),
            arguments: d.args.args.clone(),
            output_mod: d.output_mod.clone(),
            suggested_output_mod: d.suggested_output.clone(),
            problems: d.problems.clone(),
            requires: d.requires.clone(),
            download,
            last_run: d.last_run.clone(),
            needs_prepare: d.needs_prepare,
            regen: self.regen_badge(&d.id),
        }
    }

    /// The infos of every tool, in the registry's order.
    pub(crate) fn tool_infos(&self, fresh: bool) -> AppResult<Vec<ToolInfo>> {
        let detected = self.tools_detected(fresh)?;
        let reg = Registry::embedded();
        let cache = LatestCache::read(&self.latest_path());
        let tools = self.with_session(|s| Ok(s.instance.dir.join("tools")))?;
        let programs = self.tools_programs(&tools);
        Ok(registry::TOOL_IDS
            .iter()
            .filter_map(|id| detected.iter().find(|d| d.id == *id))
            .map(|d| self.tool_info(reg, d, &cache, &programs))
            .collect())
    }

    /// Announces the tools (`tools` event); errors only go to the log.
    pub(crate) fn emit_tools(&self) {
        match self.tool_infos(false) {
            Ok(list) => self.events.emit(
                EV_TOOLS,
                serde_json::to_value(&list).unwrap_or(Value::Array(Vec::new())),
            ),
            Err(e) => self.log(&format!("tools: cannot announce the list: {e}")),
        }
    }

    /// `listTools`: detection (cached per list) and the cached versions; newer versions are
    /// read in the background and announced through `tools`.
    pub fn list_tools(self: &Arc<Self>) -> AppResult<Vec<ToolInfo>> {
        self.wait_ready();
        let list = self.tool_infos(false)?;
        self.refresh_latest_in_background(false);
        Ok(list)
    }

    fn tool_spec(id: &str) -> AppResult<&'static ToolSpec> {
        Registry::embedded()
            .get(id)
            .ok_or_else(|| AppError::new(format!("Неизвестный инструмент «{id}»")))
    }

    fn info_of(&self, id: &str) -> AppResult<ToolInfo> {
        self.tool_infos(true)?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| AppError::new(format!("Неизвестный инструмент «{id}»")))
    }

    /// `setToolPath`: the user points to an existing exe; it wins over everything found.
    pub fn set_tool_path(self: &Arc<Self>, id: &str, exe_path: &str) -> AppResult<ToolInfo> {
        self.wait_ready();
        let spec = Self::tool_spec(id)?;
        let path = PathBuf::from(exe_path.trim().trim_matches('"'));
        if !path.is_file() {
            return Err(AppError::new(format!("Файл {} не найден.", path.display())));
        }
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
            return Err(AppError::new("Укажите программу (.exe)."));
        }
        let path = doryx_core::paths::absolute(&path);
        let dir = self.tools_dxmod_dir()?;
        ToolsFile::update(&dir, |f| {
            f.tools.entry(spec.id.clone()).or_default().user_path = Some(path.display().to_string());
        })?;
        self.log(&format!("tools: {id}: path set by the user to {}", path.display()));
        self.tools_changed();
        let info = self.info_of(id)?;
        self.emit_tools();
        Ok(info)
    }

    /// `setToolOutputMod`: MO2's «Create files in mod instead of overwrite» for the tool's
    /// executable title (profile `settings.ini`, backed up first), the mod created (folder,
    /// `meta.ini`, enabled in `modlist.txt`) when it does not exist. BodySlide and Pandora
    /// write where their own settings say, so their output folder setting is pointed at the
    /// mod too (the file backed up first). `None` = overwrite.
    pub fn set_tool_output_mod(self: &Arc<Self>, id: &str, mod_name: Option<&str>) -> AppResult<ToolInfo> {
        self.wait_ready();
        let mut op = self.timeline_op(crate::api::TimelineEventKind::Tool);
        self.ensure_not_busy()?;
        let spec = Self::tool_spec(id)?;
        op.set_title(match mod_name.map(str::trim).filter(|m| !m.is_empty()) {
            Some(m) => format!("Мод вывода для {}: «{m}»", spec.name),
            None => format!("Вывод {} — в overwrite", spec.name),
        });
        let mod_name = mod_name.map(str::trim).filter(|m| !m.is_empty());
        if let Some(m) = mod_name {
            doryx_core::text::validate_list_name(m).map_err(|_| {
                AppError::new(format!("Недопустимое имя мода «{m}»."))
            })?;
            if doryx_core::Instance::is_overwrite_name(m) || m.ends_with("_separator") {
                return Err(AppError::new(format!("«{m}» нельзя сделать модом для вывода.")));
            }
        }
        let detected = self.tools_detected(true)?;
        let d = detected
            .iter()
            .find(|d| d.id == spec.id)
            .cloned()
            .ok_or_else(|| AppError::new(format!("Неизвестный инструмент «{id}»")))?;
        // TexGen / DynDOLOD / xLODGen empty their output mod before generating: no mod shared
        // with another tool.
        if let Some(m) = mod_name
            && let Some(other) = detect::output_shared_with(Registry::embedded(), &detected, &spec.id, m)
        {
            return Err(AppError::new(format!(
                "Мод «{m}» не выбран: {}.",
                detect::shared_output_problem(Registry::embedded(), &spec.id, &other.id, m)
            )));
        }
        if let Some(m) = mod_name {
            self.ensure_output_mod(m)?;
            // The list may have a new or newly enabled mod: conflicts, sort hints, preflight.
            self.request_rebuild();
            self.sort_list_changed();
            self.preflight_list_changed();
        }
        self.write_custom_overwrite(&d.title, mod_name)?;
        if let Some(exe) = &d.exe
            && spec.config.is_some()
        {
            run::point_tool_output(self, spec, exe, mod_name)?;
        }
        self.tools_changed();
        let info = self.info_of(id)?;
        self.emit_tools();
        Ok(info)
    }

    /// Writes `[custom_overwrites] <title>=<mod>` (or removes it) in the active profile's
    /// `settings.ini`, MO2's format, after a profile backup that includes `settings.ini`.
    pub(crate) fn write_custom_overwrite(&self, title: &str, mod_name: Option<&str>) -> AppResult<()> {
        self.with_session_mut(|s| {
            let path = s.profile.dir.join("settings.ini");
            let old = doryx_core::fsutil::read_optional(&path)?.unwrap_or_default();
            let Some(new) = overwrites::set_custom_overwrite(&old, title, mod_name) else {
                return Ok(());
            };
            s.instance.ensure_mo2_not_running()?;
            let backup = self.backup_profile_strict(s, crate::backup::reason::TOOL_OUTPUT)?;
            if path.is_file() {
                std::fs::copy(&path, backup.join("settings.ini")).map_err(|e| {
                    AppError::new(format!(
                        "Не удалось сохранить копию {} в {}: {e}. Ничего не изменено.",
                        path.display(),
                        backup.display()
                    ))
                })?;
            }
            s.instance.write_profile_file(&s.profile.name, "settings.ini", &new)?;
            s.profile.settings = doryx_core::profile::ProfileSettings::parse(&new);
            self.log(&format!(
                "tools: custom_overwrites {title} = {mod_name:?} in {} (backup {})",
                path.display(),
                backup.display()
            ));
            Ok(())
        })
    }

    /// Makes sure mod `name` exists and is enabled: an existing one is enabled, a new one is
    /// created like MO2's «Create empty mod» at the highest priority. Lists are backed up first.
    pub(crate) fn ensure_output_mod(&self, name: &str) -> AppResult<()> {
        self.with_session_mut(|s| {
            let existing = s.profile.mods.iter().position(|m| eq_fold(&m.name, name));
            if let Some(i) = existing
                && s.profile.mods[i].enabled
            {
                return Ok(());
            }
            s.instance.ensure_mo2_not_running()?;
            self.backup_profile_strict(s, crate::backup::reason::TOOL_OUTPUT)?;
            if existing.is_none() {
                let dir = s.instance.paths.mods.join(name);
                std::fs::create_dir_all(&dir).map_err(|e| {
                    AppError::new(format!("Не удалось создать мод {}: {e}", dir.display()))
                })?;
                let meta = dir.join("meta.ini");
                if !meta.exists() {
                    doryx_core::fsutil::atomic_write(&meta, overwrites::empty_mod_meta_ini().as_bytes())?;
                }
                self.log(&format!("tools: output mod created: {}", dir.display()));
            }
            let mut profile = s.instance.load_profile(Some(&s.profile.name))?;
            let key = fold_case(name).into_owned();
            let pos = profile
                .mods
                .iter()
                .position(|m| fold_case(&m.name) == key)
                .ok_or_else(|| AppError::new(format!("мод «{name}» не найден после создания")))?;
            let mut entry = profile.mods.remove(pos);
            entry.enabled = true;
            if existing.is_some() {
                profile.mods.insert(pos, entry);
            } else {
                // Highest priority (the top of MO2's list): outputs overwrite everything.
                profile.mods.push(entry);
            }
            s.instance.write_modlist(&s.profile.name, &profile.mods)?;
            s.profile = s.instance.load_profile(Some(&s.profile.name))?;
            s.ids.assign(name);
            if let Some(m) = s.profile.find_mod(name)
                && let Some(p) = &m.path
            {
                s.quick.insert(key, crate::install::quick_info(p));
            }
            s.generation += 1;
            s.sizes_done = false;
            s.rebuild_plugins();
            Ok(())
        })?;
        self.events.mods_changed();
        Ok(())
    }
}

/// `ToolInfo` list for tests and diagnostics: id → state.
#[cfg(test)]
pub(crate) fn states(list: &[ToolInfo]) -> Vec<(String, &'static str)> {
    list.iter().map(|t| (t.id.clone(), t.state)).collect()
}

/// Whether a refresh is already running (helper for the background thread).
pub(crate) fn try_flag(flag: &AtomicBool) -> bool {
    flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok()
}
