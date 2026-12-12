//! «Примерочная»: the try-on Pandora build (design §5). One unattended Pandora run with the
//! try-on session (the set visible, the real output mod hidden, the Overwrite copy instead of
//! Overwrite) into the try-on's own folder `<work>\pandora`: Pandora's `Settings.json` points
//! there for the run (backed up and put back after it), `ActiveMods.json` is the real output's
//! with the set's new patch codes ticked. Never recorded in `dxmod\regen` or `tools.json`; the
//! real output is not touched. Try-on launches then map `<work>\pandora` in place of the real
//! output mod.
//!
//! The change of `Settings.json` is journalled (`tryon.json` `pandoraSettings`: the file, its
//! backup, the hash of what DXMod wrote) BEFORE the file is written; the file is put back right
//! after the run, and a crash or a power cut during the build is undone at the next open
//! ([`Core::tryon_pandora_settings_back`]) — only while the file still holds what DXMod wrote.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use super::model::*;
use super::{JPhase, TRY_ON_PROFILE, iso, now_ms, overwrite};
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};

/// Deadline of the try-on build.
const DEADLINE: Duration = Duration::from_secs(10 * 60);
/// A `pandoraBuilding` mark older than the deadline plus this is not live, whatever its pid.
const MARK_MARGIN: Duration = Duration::from_secs(2 * 60);

/// The refusal of keep, discard and another build while a try-on Pandora build runs.
pub(crate) const PANDORA_BUILDING: &str =
    "Pandora собирает поведение для примерки (в этом или другом окне DXMod). Дождитесь конца сборки, затем повторите.";

impl Core {
    /// Whether a try-on Pandora build runs now: this core's own by its flag; another core's or
    /// another DXMod process's by the journal's `pandoraBuilding`, while that process lives and
    /// the build's deadline has not passed (a mark a crash or an unsaved result left is not live).
    pub(crate) fn tryon_pandora_building(&self, j: &Journal) -> bool {
        if self.tryon.building.load(Ordering::SeqCst) {
            return true;
        }
        let Some(b) = &j.pandora_building else { return false };
        if b.pid == std::process::id() && b.core == self.tryon.core.0 {
            return false;
        }
        let age = now_ms().saturating_sub(b.started_ms).unsigned_abs();
        age < (DEADLINE + MARK_MARGIN).as_millis() as u64 && doryx_vfs::running_processes().iter().any(|p| p.pid == b.pid)
    }

    /// `buildTryOnPandora`: ≈ 50 s, into the try-on folder; the real output is not touched.
    pub fn build_try_on_pandora(self: &Arc<Self>) -> AppResult<TryOnState> {
        self.wait_ready();
        let (inst, dxmod) = self.tryon_where()?;
        let (j, spec_name, launch, test, out_dir, codes, output_mod, since, before, active) = {
            let _op = lock(&self.tryon.op);
            let _fl = super::file_lock(&dxmod)?;
            let mut j = self
                .tryon_reload(&inst.dir, &dxmod)
                .filter(|j| matches!(j.phase, JPhase::Ready | JPhase::Deciding))
                .ok_or_else(|| AppError::new("Собрать Pandora для примерки можно, когда примерка готова и игра не запущена."))?;
            if self.tryon_pandora_building(&j) {
                return Err(AppError::new(PANDORA_BUILDING));
            }
            if let Some(b) = self.regen_hard_block() {
                return Err(AppError::new(b));
            }
            self.tryon_refusals(&inst)?;
            let reg = crate::tools::registry::Registry::embedded();
            let spec = reg.get("pandora").ok_or_else(|| AppError::new("Pandora не найдена в списке инструментов."))?;
            let detected = self.tools_detected(true)?;
            let d = detected
                .iter()
                .find(|x| x.id == "pandora")
                .cloned()
                .ok_or_else(|| AppError::new("Pandora не найдена в сборке."))?;
            let exe = d.exe.clone().ok_or_else(|| AppError::new("Pandora не найдена в сборке: скачайте её или укажите exe."))?;
            let output_mod = d.output_mod.clone();
            // The output folder of the try-on (Pandora uses outputPath only when it exists).
            let out_dir = j.work().join("pandora");
            std::fs::create_dir_all(&out_dir).map_err(|e| super::io_err("папка вывода Pandora примерки", e))?;
            // ActiveMods.json: the real output's selection plus the set's new patch codes.
            let engine = out_dir.join(crate::tools::pandora::ENGINE_DIR);
            let active_file = engine.join(crate::tools::pandora::ACTIVE_MODS);
            let real_active = output_mod
                .as_ref()
                .map(|m| inst.paths.mods.join(m).join(crate::tools::pandora::ENGINE_DIR).join(crate::tools::pandora::ACTIVE_MODS))
                .filter(|p| p.is_file());
            let Some(real_active) = real_active else {
                return Err(AppError::new(
                    "В этом профиле нет мода вывода Pandora с выбором патчей (ActiveMods.json): без него Pandora включила бы ВСЕ \
                     патчи. Выберите мод вывода на экране «Инструменты».",
                ));
            };
            let text = std::fs::read_to_string(&real_active).map_err(|e| super::io_err("ActiveMods.json не прочитан", e))?;
            let set: Vec<(String, PathBuf)> = j
                .items
                .iter()
                .filter(|i| i.role != TryOnRole::Instead)
                .map(|i| {
                    let dir = if i.staged { j.work().join("mods").join(&i.name) } else { inst.paths.mods.join(&i.name) };
                    (i.name.clone(), dir)
                })
                .collect();
            let listed: std::collections::HashSet<String> = doryx_insight::regen::parse_active_mods(&text)
                .unwrap_or_default()
                .into_iter()
                .map(|e| e.code)
                .collect();
            let codes: Vec<String> = super::generators::patch_codes(&set).into_iter().filter(|c| !listed.contains(c)).collect();
            let new_text = doryx_insight::regen::append_active_mods(&text, &codes).unwrap_or(text);
            std::fs::create_dir_all(&engine).map_err(|e| super::io_err("папка Pandora_Engine", e))?;
            crate::timeline::store::write_durable(&active_file, new_text.as_bytes())
                .map_err(|e| super::io_err("ActiveMods.json примерки не записан", e))?;
            let active = doryx_insight::regen::parse_active_mods(&new_text).map(|v| v.iter().filter(|e| e.active).count());
            // The run: the try-on session, the real output hidden. Built before Pandora's own
            // setting is changed: nothing after that write can fail before the run.
            let session = self.tryon_session(&inst, &j)?;
            let hide: Vec<PathBuf> = output_mod.iter().map(|m| inst.paths.mods.join(m)).collect();
            let (arguments, _) = crate::tools::run::run_arguments(&d.args.args, Some(&out_dir), spec.unattended_args.as_deref());
            let binary_in_mods = crate::launch::strip_prefix_ci(&exe, &inst.paths.mods).is_some();
            let launch = crate::launch::ToolLaunch {
                exe: doryx_core::Executable {
                    title: d.title.clone(),
                    binary_raw: exe.display().to_string(),
                    binary: exe.clone(),
                    binary_exists: true,
                    binary_in_mods,
                    arguments,
                    working_directory_raw: d.working_dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
                    working_directory: d.working_dir.clone(),
                    steam_app_id: d.steam_app_id.clone(),
                    toolbar: false,
                    own_icon: true,
                    hide: false,
                    minimize_to_system_tray: false,
                },
                env: Vec::new(),
                hide: Vec::new(),
                extra: Vec::new(),
                deadline: Some(DEADLINE),
            };
            let test = crate::launch::TestLaunch {
                session,
                kind: crate::launch::TestKind::TryOn { id: j.id.clone(), title: j.title.clone() },
                overwrite: crate::launch::TestOverwrite::Replace(j.work().join(overwrite::COPY)),
                hide,
                swap: Vec::new(),
            };
            // Pandora's own setting points at the try-on folder for this run.
            let data = inst.game.data_dir.clone();
            let settings_file = crate::tools::detect::config_file(spec, &exe);
            let settings = match &settings_file {
                Some(f) => {
                    let old = match std::fs::read(f) {
                        Ok(b) => Some(b),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                        Err(e) => return Err(super::io_err("Settings.json Pandora не прочитан", e)),
                    };
                    let text = old.as_ref().map(|b| String::from_utf8_lossy(b).into_owned());
                    let new = crate::tools::run::pandora_set_output(text.as_deref(), &data, &out_dir).ok_or_else(|| {
                        AppError::new(format!("Не удалось изменить папку вывода в {}: формат файла не тот.", f.display()))
                    })?;
                    let backup = match old {
                        Some(_) => Some(crate::tools::run::backup_tool_file(&dxmod, "pandora", f)?),
                        None => None,
                    };
                    Some((f.clone(), new, backup))
                }
                None => None,
            };
            // Journalled before the write: a crash during the build is undone at the next open;
            // keep, discard and another window wait while the build is live.
            j.pandora_settings = settings.as_ref().map(|(f, new, backup)| JPandoraSettings {
                file: f.display().to_string(),
                backup: backup.as_ref().map(|b| b.display().to_string()),
                written: text_hash(new.as_bytes()),
            });
            j.pandora_building = Some(JPandoraBuilding { pid: std::process::id(), core: self.tryon.core.0, started_ms: now_ms() });
            self.tryon_save(&inst.dir, &dxmod, &j)?;
            if let Some((f, new, _)) = &settings {
                if let Err(e) = doryx_core::fsutil::atomic_write(f, new.as_bytes()) {
                    j.pandora_settings = None;
                    j.pandora_building = None;
                    let _ = self.tryon_save(&inst.dir, &dxmod, &j);
                    return Err(e.into());
                }
                self.tryon_cut("pandora-settings")?;
            }
            let before = crate::tools::run::snapshot_files(&out_dir);
            self.tryon.building.store(true, Ordering::SeqCst);
            let since = SystemTime::now();
            (j, spec.name.clone(), launch, test, out_dir, codes, output_mod, since, before, active)
        };
        self.tryon_emit(&self.tryon_state(&inst, &dxmod, &j));
        let _task = self.events.task("tryon-pandora", "Примерочная: Pandora");
        // The other mods of the set and the game's Data: what the tool changed outside its output.
        let watched: Vec<crate::tools::guard::Watched> = test
            .session
            .profile
            .enabled_mod_folders()
            .filter_map(|m| Some(crate::tools::guard::Watched { name: m.name.clone(), dir: m.path.clone()? }))
            .chain(std::iter::once(crate::tools::guard::Watched {
                name: crate::tools::run::GAME_DATA_NAME.into(),
                dir: inst.game.data_dir.clone(),
            }))
            .collect();
        let ran = self.launch_tool_blocking_in(&launch, Some(test), |exit| exit.clone());
        let outside = crate::tools::guard::changed_since(&watched, since);
        for h in &outside {
            self.log(&format!("tryon: Pandora changed outside its output: {} \\ {}", h.name, h.rel));
        }
        let _op = lock(&self.tryon.op);
        self.tryon.building.store(false, Ordering::SeqCst);
        // Pandora's own setting goes back as it was, by this build's own record and only while the
        // file still holds what DXMod wrote, whatever became of the journal meanwhile.
        let mut mine = j.clone();
        self.tryon_pandora_settings_back(&mut mine);
        // The journal is written only under the try-on file lock and only while it is still this
        // try-on, ready or deciding: another DXMod window may have kept or discarded it meanwhile.
        let fl = self.tryon_fault("pandora-end-lock").and_then(|()| super::file_lock_wait(&dxmod, Duration::from_secs(10)));
        let fresh = match &fl {
            Ok(_) => self.tryon_reload(&inst.dir, &dxmod).filter(|x| x.id == j.id && matches!(x.phase, JPhase::Ready | JPhase::Deciding)),
            Err(_) => None,
        };
        let (ok, mut message) = match ran {
            Err(e) => (false, format!("Pandora для примерки не запущена: {e}")),
            Ok((exit, _)) => {
                let after = crate::tools::run::snapshot_files(&out_dir);
                let (new, changed) = crate::tools::run::diff_files(&before, &after);
                let spec = crate::tools::registry::Registry::embedded().get("pandora");
                let failure = spec.and_then(|s| {
                    crate::tools::run::unattended_failure(s, &exit, "папку примерки", &new, &changed, since, Some((out_dir.as_path(), active)))
                });
                match failure {
                    Some(f) => (false, format!("Сборка Pandora для примерки не удалась: {f}.")),
                    None => (
                        true,
                        format!(
                            "{spec_name} собрала поведение для примерки ({} новых и {} изменённых файлов) в {}. Ваш вывод Pandora не \
                             менялся.",
                            new.len(),
                            changed.len(),
                            out_dir.display()
                        ),
                    ),
                }
            }
        };
        if !codes.is_empty() && ok {
            message.push_str(&format!(" Отмечены новые патчи: {}.", codes.join(", ")));
        }
        if !outside.is_empty() {
            message.push_str(&format!(
                " Pandora изменила файлы вне своей папки: {} (список — в dxmod.log).",
                crate::ru::count(outside.len(), ["файл", "файла", "файлов"])
            ));
        }
        let Some(mut j) = fresh else {
            message.push_str(if fl.is_err() {
                " Результат сборки не записан в примерку: её журнал занят другой копией DXMod."
            } else {
                " Результат сборки не записан в примерку: за это время её оставили, выбросили или изменили в другом окне DXMod."
            });
            if let Some(s) = &mine.pandora_settings {
                message.push_str(&format!(" Настройка Pandora {} не возвращена (см. dxmod.log).", s.file));
            }
            self.log(&format!("tryon: Pandora build not recorded: {message}"));
            let st = match self.tryon_load(&inst.dir, &dxmod) {
                Some(x) => self.tryon_state(&inst, &dxmod, &x),
                None => super::idle_state(lock(&self.tryon.last).clone()),
            };
            self.tryon_emit(&st);
            return Err(AppError::new(message));
        };
        // `None` when put back; this build's record when not (tried again at the next open).
        j.pandora_settings = mine.pandora_settings;
        j.pandora_building = None;
        j.pandora = Some(JPandora { built: ok, at: iso(now_ms()), codes, output_mod, message: Some(message.clone()) });
        j.message = format!("{message} {}", super::phase_message(&j));
        self.tryon_save(&inst.dir, &dxmod, &j)?;
        self.log(&format!("tryon: Pandora build: {message}"));
        let st = self.tryon_state(&inst, &dxmod, &j);
        self.tryon_emit(&st);
        let _ = TRY_ON_PROFILE;
        if ok { Ok(st) } else { Err(AppError::new(message)) }
    }

    /// Pandora's `Settings.json` back as it was before the try-on build (the backup, or removed
    /// when there was none), when the journal says a build changed it — only while the file still
    /// holds what DXMod wrote (a file changed since is left as it is). Returns whether the
    /// journal changed (the caller saves it); a failed put-back stays journalled.
    pub(crate) fn tryon_pandora_settings_back(&self, j: &mut Journal) -> bool {
        let Some(s) = j.pandora_settings.clone() else { return false };
        let file = PathBuf::from(&s.file);
        let ours = std::fs::read(&file).ok().is_some_and(|b| text_hash(&b) == s.written);
        if ours {
            let back = match &s.backup {
                Some(b) => std::fs::read(b)
                    .map_err(|e| e.to_string())
                    .and_then(|data| doryx_core::fsutil::atomic_write(&file, &data).map_err(|e| e.to_string())),
                None => std::fs::remove_file(&file).map_err(|e| e.to_string()),
            };
            if let Err(e) = back {
                self.log(&format!("tryon: Pandora settings {} not put back: {e}", file.display()));
                return false;
            }
            self.log(&format!("tryon: Pandora settings {} put back", file.display()));
        } else {
            self.log(&format!("tryon: Pandora settings {} changed since the try-on build; left as it is", file.display()));
        }
        j.pandora_settings = None;
        true
    }
}

/// FNV-1a of a file's bytes (stable across versions: it is stored in the journal).
pub(crate) fn text_hash(data: &[u8]) -> u64 {
    let mut h = doryx_insight::regen::Fnv::new();
    h.write(data);
    h.finish()
}
