//! Synthesis: its Data folder, its .NET / NuGet / temp folders off C:, and `prepareSynthesis`.
//!
//! **Why a preparation.** Synthesis compiles its Git patchers with the .NET SDK, and it treats a
//! process with `usvfs_x64.dll` loaded as "inside MO2" (`Mo2EnvironmentDetector.cs`). With
//! `BlockBuildingWithinMo2` (the owner's setting) it refuses to build there: «Build blocked: MO2's
//! virtual file system (VFS) is incompatible with .NET SDK builds» (`Build.cs`). Outside MO2 with
//! that setting on, the window is in «MO2 prep mode»: it exists only to build the patchers, the
//! run buttons are replaced with build status (`Mo2PrepModeProvider.cs`). A built patcher leaves
//! `<working dir>\<profile id>\Git\<patcher id>\Build.meta`; the next run reuses the build when the
//! meta matches the commit, the Mutagen / Synthesis versions and the exe still exists
//! (`ShouldShortCircuitCompilation.cs`, `Shortcircuit` on by default). The working dir is
//! `%TEMP%\Synthesis` (`WorkingDirectoryProvider.cs`), so both runs get the same `TEMP`.
//!
//! **No headless way.** The release ships only the GUI (`.github/workflows/publish.yml` publishes
//! `Synthesis.Bethesda.GUI` as `Synthesis.zip`; the CLI project is not in it), so `prepareSynthesis`
//! opens that window outside the VFS: Synthesis builds by itself, the user closes the window when
//! every patcher shows its build is done, then DXMod counts the `Build.meta` files. It is opened
//! only while `BlockBuildingWithinMo2` is on (that is what makes the window build-only); the
//! setting is off by default (`PipelineSettings.cs`), and then Synthesis builds inside the VFS by
//! itself and nothing needs preparing.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use serde_json::Value;

use super::detect::DOTNET_DIR;
use super::registry::Registry;
use super::run::{DotnetHome, EnvVars, dotnet_env, synthesis_fill_data};
use super::ToolRunResult;
use crate::api::GameState;
use crate::error::{AppError, AppResult};
use crate::runtime::now_ms;
use crate::state::{Core, lock};

/// Minimum SDK major Synthesis accepts (`ParseNugetVersionString.MinVersion`).
pub const MIN_SDK: u32 = 5;

/// `<instance>\tools\dotnet`.
pub fn dotnet_home(instance_dir: &Path) -> DotnetHome {
    DotnetHome::new(&instance_dir.join("tools").join(DOTNET_DIR))
}

/// Which Git patchers of the profile Synthesis opens are built (`Build.meta` with an existing exe).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PatcherState {
    /// Enabled Git patchers (in enabled groups).
    pub total: usize,
    pub prepared: usize,
    /// Nicknames of the ones not built yet.
    pub missing: Vec<String>,
    /// `BlockBuildingWithinMo2`: Synthesis will not build inside the VFS.
    pub block_inside_vfs: bool,
}

fn read_json(p: &Path) -> Option<Value> {
    let d = std::fs::read(p).ok()?;
    serde_json::from_slice(d.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&d)).ok()
}

/// The state of the patchers in `synth_dir` (Synthesis's folder) with its working folder under
/// `temp` (`<temp>\Synthesis`). `None` when the settings cannot be read.
pub fn patcher_state(synth_dir: &Path, temp: &Path) -> Option<PatcherState> {
    let pipe = read_json(&synth_dir.join("PipelineSettings.json"))?;
    let selected = read_json(&synth_dir.join("GuiSettings.json"))
        .and_then(|g| g["SelectedProfile"].as_str().map(str::to_string));
    let profiles: Vec<&Value> = pipe["Profiles"]
        .as_array()?
        .iter()
        .filter(|p| p["TargetRelease"].as_str().is_some_and(|r| r.eq_ignore_ascii_case("SkyrimSE")))
        .collect();
    let chosen: Vec<&Value> = match profiles.iter().find(|p| p["ID"].as_str() == selected.as_deref()) {
        Some(p) => vec![*p],
        None => profiles,
    };
    let mut st = PatcherState {
        block_inside_vfs: pipe["BlockBuildingWithinMo2"].as_bool().unwrap_or(false),
        ..PatcherState::default()
    };
    for p in chosen {
        let pid = p["ID"].as_str().unwrap_or_default();
        for g in p["Groups"].as_array().into_iter().flatten() {
            if g["On"].as_bool() == Some(false) {
                continue;
            }
            for x in g["Patchers"].as_array().into_iter().flatten() {
                let git = x["$type"].as_str().is_some_and(|t| t.contains("GithubPatcherSettings"));
                if !git || x["On"].as_bool() == Some(false) {
                    continue;
                }
                st.total += 1;
                let meta = temp
                    .join("Synthesis")
                    .join(pid)
                    .join("Git")
                    .join(x["ID"].as_str().unwrap_or_default())
                    .join("Build.meta");
                let built = read_json(&meta)
                    .and_then(|m| m["ExecutablePath"].as_str().map(PathBuf::from))
                    .is_some_and(|exe| exe.is_file());
                if built {
                    st.prepared += 1;
                } else {
                    st.missing.push(x["Nickname"].as_str().unwrap_or("?").to_string());
                }
            }
        }
    }
    Some(st)
}

/// Whether patchers must be built outside the VFS first (`ToolInfo.needsPrepare`): Synthesis will
/// refuse to build inside the VFS (`BlockBuildingWithinMo2` on) and some enabled Git patchers are
/// not built yet.
pub fn needs_prepare(st: &PatcherState) -> bool {
    st.block_inside_vfs && st.prepared < st.total
}

/// The problem line while patchers must be prepared (`None`: nothing to say).
pub fn unprepared_problem(st: &PatcherState) -> Option<String> {
    needs_prepare(st).then(|| {
        format!(
            "патчеры Synthesis не собраны ({} из {} готовы): внутри VFS Synthesis их не собирает \
             (настройка BlockBuildingWithinMo2). Нажмите «Подготовить патчеры»: DXMod откроет Synthesis \
             вне VFS, он сам соберёт патчеры; когда сборка у всех закончится без ошибок, закройте окно",
            st.prepared, st.total
        )
    })
}

/// `BlockBuildingWithinMo2` of `PipelineSettings.json`: `Some(true)` only when the key is there and
/// true. Synthesis's default is false (`PipelineSettings.cs` line 14), so a missing key means
/// builds inside the VFS are allowed and no build-only window exists outside it.
pub fn block_setting(synth_dir: &Path) -> Option<bool> {
    let v = read_json(&synth_dir.join("PipelineSettings.json"))?;
    Some(v.get("BlockBuildingWithinMo2").and_then(Value::as_bool).unwrap_or(false))
}

impl Core {
    /// Before a Synthesis run in the VFS: the profile's Data folder (only an empty value, backed
    /// up). Returns Russian notes for the result.
    pub(crate) fn synthesis_fill(&self, exe: &Path, data_dir: &Path, dxmod: &Path) -> AppResult<Vec<String>> {
        let mut notes = Vec::new();
        let file = exe.with_file_name("PipelineSettings.json");
        if let Ok(text) = std::fs::read_to_string(&file)
            && let Some((new, without_key)) = synthesis_fill_data(&text, data_dir)
        {
            let backup = super::run::backup_tool_file(dxmod, "synthesis", &file)?;
            doryx_core::fsutil::atomic_write(&file, new.as_bytes())?;
            self.log(&format!(
                "tools: synthesis: DataPathOverride set to {} in {} (backup {})",
                data_dir.display(),
                file.display(),
                backup.display()
            ));
            notes.push(format!("В профиле Synthesis указана папка Data сборки ({}).", data_dir.display()));
            if !without_key.is_empty() {
                notes.push(format!(
                    "В профилях {} нет поля DataPathOverride — они не изменены; укажите папку Data в их настройках.",
                    without_key.join(", ")
                ));
            }
        }
        Ok(notes)
    }

    /// The .NET environment of Synthesis (see `run::dotnet_env`), its folders created.
    pub(crate) fn synthesis_env(&self, instance_dir: &Path) -> AppResult<EnvVars> {
        let home = dotnet_home(instance_dir);
        home.create()
            .map_err(|e| AppError::new(format!("Не удалось создать {}: {e}", home.root.display())))?;
        let sdk = home.root.join("dotnet.exe").is_file().then(|| home.root.clone());
        Ok(dotnet_env(&home, sdk.as_deref(), std::env::var_os("PATH").as_deref()))
    }

    /// `prepareSynthesis`: Synthesis outside the VFS builds its patchers (see the module notes);
    /// resolves when its window is closed. The game cannot start meanwhile. It is only opened
    /// when Synthesis's MO2 mode is on, i.e. when that window is guaranteed to be build-only.
    pub fn prepare_synthesis(self: &Arc<Self>) -> AppResult<super::ToolRunResult> {
        self.wait_ready();
        self.ensure_not_busy()?;
        let reg = Registry::embedded();
        let spec = reg.get("synthesis").expect("registry tool");
        let detected = self.tools_detected(true)?;
        let d = detected.iter().find(|d| d.id == "synthesis").cloned().expect("detected");
        let Some(exe) = d.exe.clone() else {
            return Err(AppError::new("Synthesis не найден в сборке: скачайте его или укажите exe."));
        };
        let synth_dir = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
        // Prep mode = MO2 mode on and no usvfs in the process (`Mo2PrepModeProvider.cs` 35-40):
        // then the run button is hidden (`MainConfigView.xaml.cs` 74-82). Without MO2 mode the
        // window outside the VFS could run the patch against the bare game, so it is not opened.
        match block_setting(&synth_dir) {
            Some(true) => {}
            Some(false) => {
                return Err(AppError::new(
                    "Подготовка патчеров не нужна: в настройках Synthesis выключен режим MO2 \
                     (BlockBuildingWithinMo2), и Synthesis соберёт патчеры сам при запуске в VFS. Вне VFS \
                     DXMod его не открывает: там это обычное окно, и запуск патча изменил бы настоящую \
                     папку Data игры.",
                ));
            }
            None => {
                return Err(AppError::new(format!(
                    "Не удалось прочитать {}: без него нельзя убедиться, что окно Synthesis вне VFS \
                     только собирает патчеры, поэтому DXMod его не открывает.",
                    synth_dir.join("PipelineSettings.json").display()
                )));
            }
        }
        let inst_dir = self.with_session(|s| Ok(s.instance.dir.clone()))?;
        let programs = self.tools_programs(&inst_dir.join("tools"));
        if !programs.sdk_majors().iter().any(|&m| m >= MIN_SDK) {
            return Err(AppError::new(format!(
                "Чтобы собрать патчеры, Synthesis нужен .NET SDK {MIN_SDK} или новее: установите его \
                 кнопкой «Установить .NET SDK на диск сборки», затем повторите."
            )));
        }
        // Building needs no game Data: `DataPathOverride` is not touched for this run.
        let env = self.synthesis_env(&inst_dir)?;
        let notes = vec![
            "В окне Synthesis не выключайте режим MO2: только с ним оно не запускает патч вне VFS.".to_string(),
        ];

        self.begin_launch()?;
        *lock(&self.tools.running) = Some(spec.id.clone());
        self.emit_tools();
        let started = Instant::now();
        let title = "Synthesis (подготовка патчеров)".to_string();
        // Not hooked: a plain process (no usvfs), with the user's MO2 arguments (`-p <profile>`).
        let mut cmd = std::process::Command::new(&exe);
        cmd.current_dir(&synth_dir)
            .envs(env.iter().map(|(k, v)| (k, v)))
            // Synthesis treats this variable as "inside MO2" (`Mo2EnvironmentDetector.cs` 36-40):
            // the window would then show its run button.
            .env_remove("SYNTHESIS_MO2_MARKER_FOR_TESTING");
        if !d.args.args.trim().is_empty() {
            use std::os::windows::process::CommandExt;
            cmd.raw_arg(&d.args.args);
        }
        let child = cmd.spawn();
        let exit = match child {
            Ok(mut c) => {
                self.events.set_game(GameState::Running { exe: title.clone(), pid: c.id(), since_ms: now_ms() });
                c.wait().ok().and_then(|s| s.code()).map(i64::from)
            }
            Err(e) => {
                *lock(&self.tools.running) = None;
                self.end_launch(GameState::Idle);
                self.emit_tools();
                return Err(AppError::new(format!("Не удалось запустить {}: {e}", exe.display())));
            }
        };
        self.end_launch(GameState::Exited { exe: title, code: exit.unwrap_or(-1), crashed: false });
        *lock(&self.tools.running) = None;
        self.tools_changed();
        let temp = dotnet_home(&inst_dir).temp();
        let st = exe.parent().and_then(|dir| patcher_state(dir, &temp));
        let mut message = match &st {
            Some(s) if s.total == 0 => "Synthesis: в профиле нет включённых Git-патчеров — собирать нечего.".to_string(),
            Some(s) if s.prepared == s.total => format!(
                "Synthesis: все патчеры собраны вне VFS ({} из {}). Теперь «Запустить» соберёт патч в VFS.",
                s.prepared, s.total
            ),
            Some(s) => format!(
                "Synthesis: собрано {} из {} патчеров; не собраны: {}. Нажмите «Подготовить патчеры» \
                 ещё раз и дождитесь, пока сборка у всех закончится без ошибок, затем закройте окно.",
                s.prepared,
                s.total,
                s.missing.join(", ")
            ),
            None => "Synthesis закрыт; его настройки не прочитались, проверить сборку патчеров не удалось.".to_string(),
        };
        for n in notes {
            message.push(' ');
            message.push_str(&n);
        }
        self.log(&format!("tools: prepare synthesis: {message}"));
        self.emit_tools();
        Ok(ToolRunResult {
            previous_output: None,
            exit_code: exit,
            duration_ms: started.elapsed().as_millis() as u64,
            output_mod: None,
            new_files: 0,
            changed_files: 0,
            message,
            // Outside the VFS, into Synthesis's own folders only.
            changed_in_other_mods: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_patchers_are_counted_from_build_meta() {
        let base = std::env::temp_dir().join(format!("dxmod-synth-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let synth = base.join("Synthesis");
        let temp = base.join("temp");
        std::fs::create_dir_all(&synth).unwrap();
        std::fs::write(
            synth.join("PipelineSettings.json"),
            r#"{"BlockBuildingWithinMo2": true, "Profiles": [
              {"ID": "p1", "TargetRelease": "SkyrimSE", "Groups": [
                {"On": true, "Patchers": [
                  {"$type": "Synthesis.Bethesda.Execution.Settings.GithubPatcherSettings, X", "ID": "a", "Nickname": "A", "On": true},
                  {"$type": "Synthesis.Bethesda.Execution.Settings.GithubPatcherSettings, X", "ID": "b", "Nickname": "B", "On": true},
                  {"$type": "Synthesis.Bethesda.Execution.Settings.GithubPatcherSettings, X", "ID": "c", "Nickname": "C", "On": false},
                  {"$type": "Synthesis.Bethesda.Execution.Settings.SolutionPatcherSettings, X", "ID": "s", "On": true}]},
                {"On": false, "Patchers": [{"$type": "GithubPatcherSettings", "ID": "d", "On": true}]}]},
              {"ID": "p2", "TargetRelease": "Fallout4", "Groups": []}]}"#,
        )
        .unwrap();
        std::fs::write(synth.join("GuiSettings.json"), r#"{"SelectedProfile": "p1"}"#).unwrap();
        let meta = temp.join(r"Synthesis\p1\Git\a");
        std::fs::create_dir_all(&meta).unwrap();
        let exe = meta.join(r"Runner\A.dll");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"dll").unwrap();
        std::fs::write(meta.join("Build.meta"), serde_json::json!({"ExecutablePath": exe}).to_string()).unwrap();
        let st = patcher_state(&synth, &temp).unwrap();
        assert_eq!(st, PatcherState { total: 2, prepared: 1, missing: vec!["B".into()], block_inside_vfs: true });
        assert!(unprepared_problem(&st).unwrap().contains("1 из 2"));
        let off = PatcherState { block_inside_vfs: false, ..st.clone() };
        assert!(unprepared_problem(&off).is_none(), "builds inside the VFS are not blocked");
        std::fs::remove_file(&exe).unwrap();
        assert_eq!(patcher_state(&synth, &temp).unwrap().prepared, 0, "a meta without its exe does not count");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn only_mo2_mode_makes_the_prep_window_build_only() {
        let dir = std::env::temp_dir().join(format!("dxmod-synth-block-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(block_setting(&dir), None, "no settings file");
        let file = dir.join("PipelineSettings.json");
        std::fs::write(&file, "{ broken").unwrap();
        assert_eq!(block_setting(&dir), None, "unreadable");
        std::fs::write(&file, r#"{"Profiles": []}"#).unwrap();
        assert_eq!(block_setting(&dir), Some(false), "missing key: Synthesis's default is false");
        std::fs::write(&file, r#"{"BlockBuildingWithinMo2": false}"#).unwrap();
        assert_eq!(block_setting(&dir), Some(false));
        std::fs::write(&file, "\u{feff}{\"BlockBuildingWithinMo2\": true}").unwrap();
        assert_eq!(block_setting(&dir), Some(true), "with a BOM");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
