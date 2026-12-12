//! Preflight fixes. Every fix run starts with one profile backup
//! ([`crate::backup::reason::PREFLIGHT`]: list files and INIs); fixes that change files write
//! `preflight-fix.json` into that backup folder (what was renamed / restored / edited), so they
//! can be undone by hand.
//!
//! * `safe`: profile lists (enable a mod, check or uncheck plugins, take the lines of plugins
//!   without a file out of `plugins.txt` / `loadorder.txt`) and game INI keys.
//! * `changes-files`: hide files in a mod the MO2 way (`<file>.mohidden`, never deleted), restore
//!   missing files from the mod's own archive (only files that are missing; nothing is
//!   overwritten), or undo a stale Root deployment.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::recovery::{instance_data_dir, other_dxmod_owner, stale_deployers};
use crate::state::Core;

/// What a fix does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FixPlan {
    /// Undo a stale DXMod Root deployment (v0 `root-stale`).
    RootRecover,
    /// Enable these mods (folder names).
    EnableMods(Vec<String>),
    /// Missing masters: enable mods that have them, check the masters, uncheck plugins whose
    /// masters are nowhere.
    Plugins {
        enable_mods: Vec<String>,
        activate: Vec<String>,
        deactivate: Vec<String>,
    },
    /// Take these plugins' lines out of `plugins.txt` and `loadorder.txt` (checked again when
    /// applied: only plugins still without a file anywhere).
    DropPluginLines(Vec<String>),
    /// Rename these files to `<file>.mohidden` (MO2's hidden files).
    HideFiles(Vec<PathBuf>),
    /// Extract `files` (archive path, path inside the mod) from the mod's own archive into its
    /// folder; files that exist are left alone.
    RestoreFromArchive {
        mod_name: String,
        mod_dir: PathBuf,
        archive: PathBuf,
        files: Vec<(String, String)>,
    },
    /// Remove `keys` of `[section]` from these INIs.
    IniRemoveKeys {
        files: Vec<PathBuf>,
        section: String,
        keys: Vec<String>,
    },
}

impl FixPlan {
    fn changes_files(&self) -> bool {
        matches!(
            self,
            FixPlan::HideFiles(_) | FixPlan::RestoreFromArchive { .. }
        )
    }
}

/// `preflight-fix.json`.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    time: String,
    fixes: Vec<ManifestFix>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct ManifestFix {
    title: String,
    /// `[from, to]` renames (undo: rename back).
    renamed: Vec<[String; 2]>,
    /// Files restored from an archive (undo: delete them).
    restored: Vec<String>,
    /// INIs edited (the originals are in this backup folder).
    ini: Vec<String>,
    enabled_mods: Vec<String>,
    activated_plugins: Vec<String>,
    deactivated_plugins: Vec<String>,
    /// Plugins whose lines left `plugins.txt` / `loadorder.txt` (the old lists are in this
    /// backup folder).
    removed_plugin_lines: Vec<String>,
}

impl Core {
    /// Applies the fixes in order after one profile backup. Returns the Russian summary and
    /// the backup folder.
    pub(crate) fn apply_fixes(
        self: &Arc<Self>,
        plans: &[(String, FixPlan)],
    ) -> AppResult<(String, Option<PathBuf>)> {
        // One timeline event for the fixes (recorded even when only mod files changed).
        let mut op = self.timeline_op(crate::api::TimelineEventKind::PreflightFix);
        op.always();
        op.set_title(match plans {
            [(title, _)] => format!("Исправление: {title}"),
            many => format!(
                "Исправления перед запуском: {}",
                crate::ru::count(many.len(), ["пункт", "пункта", "пунктов"])
            ),
        });
        self.ensure_not_busy()?;
        self.with_session(|s| Ok(s.instance.ensure_mo2_not_running()?))?;
        let backup =
            self.with_session(|s| self.backup_profile_strict(s, crate::backup::reason::PREFLIGHT))?;
        let mut manifest = Manifest {
            time: chrono::Local::now().to_rfc3339(),
            fixes: Vec::new(),
        };
        let mut messages = Vec::new();
        let mut files_changed = false;
        let mut failure: Option<AppError> = None;
        for (title, plan) in plans {
            let mut m = ManifestFix {
                title: title.clone(),
                ..ManifestFix::default()
            };
            match self.apply_one(plan, &mut m) {
                Ok(msg) => messages.push(msg),
                Err(e) => {
                    failure = Some(AppError::new(format!("«{title}»: {e}")));
                }
            }
            files_changed |= plan.changes_files();
            manifest.fixes.push(m);
            if failure.is_some() {
                break;
            }
        }
        let wrote_files = manifest
            .fixes
            .iter()
            .any(|f| !f.renamed.is_empty() || !f.restored.is_empty() || !f.ini.is_empty());
        if wrote_files {
            let data = serde_json::to_vec_pretty(&manifest).unwrap_or_default();
            if let Err(e) = std::fs::write(backup.join("preflight-fix.json"), data) {
                self.log(&format!("preflight fix manifest not written: {e}"));
            }
        }
        if files_changed {
            // The virtual Data changed: rebuild the conflict index.
            let _ = self.with_session_mut(|s| {
                s.generation += 1;
                Ok(())
            });
            self.events.mods_changed();
            self.request_rebuild();
        }
        self.log(&format!(
            "preflight fixes ({}): {messages:?}, backup {}",
            plans.len(),
            backup.display()
        ));
        op.set_detail((!messages.is_empty()).then(|| messages.join(" ")));
        if let Some(e) = failure {
            return Err(AppError::new(format!(
                "{e} Резервная копия профиля: {}.",
                backup.display()
            )));
        }
        Ok((messages.join(" "), Some(backup)))
    }

    fn apply_one(self: &Arc<Self>, plan: &FixPlan, m: &mut ManifestFix) -> AppResult<String> {
        match plan {
            FixPlan::RootRecover => {
                let inst = self.with_session(|s| Ok(s.instance.clone()))?;
                self.recovery_blocker(&inst)?;
                let stale = stale_deployers(&self.paths.data_dir, &inst);
                if let Some(pid) = stale.iter().find_map(other_dxmod_owner) {
                    return Err(AppError::new(format!(
                        "Файлы Root развернула другая копия DXMod (процесс {pid}), и она ещё \
                         работает. Дождитесь её завершения."
                    )));
                }
                let _task = self.events.task("root", "Возврат файлов игры после Root");
                for d in stale {
                    if let Some(rep) = d.recover()? {
                        self.log(&format!(
                            "preflight fix: Root recovered {}: {rep:?}",
                            d.state_path().display()
                        ));
                    }
                }
                Ok("Файлы игры после прошлого запуска возвращены.".into())
            }
            FixPlan::EnableMods(names) => {
                let n = self.enable_mods_by_name(names)?;
                m.enabled_mods = names.clone();
                Ok(format!("Включено модов: {n} ({}).", names.join(", ")))
            }
            FixPlan::Plugins {
                enable_mods,
                activate,
                deactivate,
            } => {
                let mut parts = Vec::new();
                if !enable_mods.is_empty() {
                    self.enable_mods_by_name(enable_mods)?;
                    m.enabled_mods = enable_mods.clone();
                    parts.push(format!("включены моды: {}", enable_mods.join(", ")));
                }
                if !activate.is_empty() {
                    self.set_plugins_enabled(activate, true)?;
                    m.activated_plugins = activate.clone();
                    parts.push(format!("отмечены мастера: {}", activate.join(", ")));
                }
                if !deactivate.is_empty() {
                    self.set_plugins_enabled(deactivate, false)?;
                    m.deactivated_plugins = deactivate.clone();
                    parts.push(format!("отключены плагины: {}", deactivate.join(", ")));
                }
                Ok(format!("Мастера: {}.", parts.join("; ")))
            }
            FixPlan::DropPluginLines(names) => {
                let taken = self.with_session_mut(|s| {
                    s.instance.ensure_mo2_not_running()?;
                    // Only the ones that are still nowhere (a mod may have come back since).
                    let still = super::checks::active_without_file(
                        &s.plugins,
                        &super::checks::active_listed(s),
                        &s.instance.game.primary_plugins,
                        &super::checks::other_dirs(s),
                    );
                    let now: Vec<String> = names
                        .iter()
                        .filter(|n| still.iter().any(|x| doryx_core::text::eq_fold(x, n)))
                        .cloned()
                        .collect();
                    crate::uninstall::drop_plugin_lines(self, s, &now)
                })?;
                m.removed_plugin_lines = taken.clone();
                self.events.mods_changed();
                self.sort_list_changed();
                Ok(if taken.is_empty() {
                    "Плагинов без файла в списках уже нет.".to_string()
                } else {
                    format!(
                        "Из plugins.txt и loadorder.txt убраны плагины без файла ({}): {}.",
                        taken.len(),
                        taken.join(", ")
                    )
                })
            }
            FixPlan::HideFiles(files) => {
                use crate::listedit::hidden::{hidden_path, rename_entry};
                let mut done = 0usize;
                let mut skipped = Vec::new();
                // «Склад без дублей» follows the names (`<mod>\<path>`) of the mods folder.
                let inst = self.with_session(|s| Ok(s.instance.clone()))?;
                let mut names: Vec<(String, bool)> = Vec::new();
                let mut result = Ok(());
                for f in files {
                    if !f.is_file() {
                        continue;
                    }
                    let hidden = hidden_path(f);
                    match rename_entry(f, &hidden) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                            skipped.push(f.display().to_string());
                            continue;
                        }
                        Err(e) => {
                            result = Err(AppError::new(format!(
                                "Не удалось скрыть {}: {e}",
                                f.display()
                            )));
                            break;
                        }
                    }
                    m.renamed
                        .push([f.display().to_string(), hidden.display().to_string()]);
                    if let Ok(rel) = f.strip_prefix(&inst.paths.mods) {
                        names.push((rel.display().to_string(), true));
                    }
                    done += 1;
                }
                if let Err(e) = self.dedup_follow_hidden(&inst, &names) {
                    self.log(&format!("preflight fix: «Склад» records not renamed: {e}"));
                }
                result?;
                let mut msg =
                    format!("Скрыто файлов: {done} (переименованы в .mohidden, как в MO2).");
                if !skipped.is_empty() {
                    msg.push_str(&format!(
                        " Не тронуты (рядом уже есть .mohidden): {}.",
                        skipped.join(", ")
                    ));
                }
                Ok(msg)
            }
            FixPlan::RestoreFromArchive {
                mod_name,
                mod_dir,
                archive,
                files,
            } => {
                // Every restored file goes into the manifest as soon as it is in place, so a
                // failure half-way still records what is already in the mod.
                self.restore_from_archive(mod_dir, archive, files, &mut m.restored)?;
                Ok(format!(
                    "Мод «{mod_name}»: из архива {} восстановлено файлов: {}.",
                    archive
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    m.restored.len()
                ))
            }
            FixPlan::IniRemoveKeys {
                files,
                section,
                keys,
            } => {
                // Only the INIs a profile backup holds: the profile's own (local settings) or
                // the ones in My Games (copied into the backup's «My Games» folder).
                let allowed = self.with_session(|s| {
                    let mut dirs = vec![s.profile.dir.clone()];
                    if s.profile.settings.local_settings != Some(true)
                        && let Ok(u) = s.user_dirs(self.user_dirs.as_ref())
                    {
                        dirs.push(u.my_games);
                    }
                    Ok(dirs)
                })?;
                if let Some(f) = files
                    .iter()
                    .find(|f| !allowed.iter().any(|d| f.parent() == Some(d.as_path())))
                {
                    return Err(AppError::new(format!(
                        "{} не входит в резервную копию профиля — менять его автоматически нельзя.",
                        f.display()
                    )));
                }
                // One INI writer at a time (the INI tab's saves, a launch's missing keys).
                let _ini = crate::state::lock(&self.ini.write);
                let mut changed = 0;
                let mut failed = Vec::new();
                // A file that cannot be changed does not stop the others.
                for f in files {
                    match remove_ini_keys(f, section, keys) {
                        Ok(true) => {
                            changed += 1;
                            m.ini.push(f.display().to_string());
                        }
                        Ok(false) => {}
                        Err(e) => failed.push(e.0),
                    }
                }
                let done = format!(
                    "Из INI убраны строки [{section}] {} (файлов изменено: {changed}).",
                    keys.join(", ")
                );
                if failed.is_empty() {
                    Ok(done)
                } else {
                    Err(AppError::new(format!("{done} Не изменены: {}", failed.join(" "))))
                }
            }
        }
    }

    /// Enables the mods `names` (case-insensitive); returns how many exist.
    fn enable_mods_by_name(self: &Arc<Self>, names: &[String]) -> AppResult<usize> {
        let ids: Vec<u32> =
            self.with_session(|s| Ok(names.iter().filter_map(|n| s.ids.get(n)).collect()))?;
        if ids.is_empty() {
            return Err(AppError::new(format!(
                "Моды не найдены в списке: {}",
                names.join(", ")
            )));
        }
        self.set_mods_enabled(&ids, true)?;
        Ok(ids.len())
    }

    /// Extracts the missing `files` of a mod from its archive (into a staging folder, then
    /// moved in). Existing files are never overwritten. Each file moved into the mod is added
    /// to `restored` at once; an error names the files already restored.
    pub(crate) fn restore_from_archive(
        &self,
        mod_dir: &Path,
        archive: &Path,
        files: &[(String, String)],
        restored: &mut Vec<String>,
    ) -> AppResult<()> {
        use doryx_install::archive::ArchiveSource;
        use doryx_install::source::norm;
        let todo: Vec<&(String, String)> = files
            .iter()
            .filter(|(_, rel)| !mod_dir.join(rel.replace('/', "\\")).exists())
            .collect();
        if todo.is_empty() {
            return Ok(());
        }
        let src = ArchiveSource::open(archive).map_err(AppError::new)?;
        let inst = self.with_session(|s| Ok(s.instance.clone()))?;
        let staging = instance_data_dir(&inst).join("staging").join(format!(
            "preflight-{}",
            chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")
        ));
        let only: HashSet<String> = todo.iter().map(|(a, _)| norm(a)).collect();
        let cancel = AtomicBool::new(false);
        let extracted = src.extract(&staging, Some(&only), &|_, _| {}, &cancel);
        let before = restored.len();
        let result = extracted.map_err(AppError::new).and_then(|_| {
            for (a, rel) in &todo {
                let from = staging.join(a.replace('/', "\\"));
                let to = mod_dir.join(rel.replace('/', "\\"));
                if !from.is_file() || to.exists() {
                    continue;
                }
                if let Some(p) = to.parent() {
                    std::fs::create_dir_all(p).map_err(|e| {
                        AppError::new(format!("Не удалось создать {}: {e}.", p.display()))
                    })?;
                }
                std::fs::rename(&from, &to)
                    .or_else(|_| doryx_dedup::fsops::copy_replace(&from, &to))
                    .map_err(|e| {
                        AppError::new(format!("Не удалось записать {}: {e}.", to.display()))
                    })?;
                restored.push(to.display().to_string());
            }
            Ok(())
        });
        let _ = std::fs::remove_dir_all(&staging);
        result.map_err(|e| {
            let done = &restored[before..];
            if done.is_empty() {
                AppError::new(format!("{e} Из архива ничего не восстановлено."))
            } else {
                AppError::new(format!(
                    "{e} Уже восстановлены и остались в моде ({}): {}. Список есть в \
                     preflight-fix.json резервной копии.",
                    done.len(),
                    done.join(", ")
                ))
            }
        })
    }
}

/// Removes `keys` of `[section]` (case-insensitive, every block of the section) from an INI
/// through the shared INI model, keeping everything else byte for byte. Returns whether the
/// file changed; `Ok(false)` when none of the keys is there — also for a file the model keeps
/// read-only (UTF-16, NUL bytes…), which is refused only when there is something to remove.
pub(crate) fn remove_ini_keys(path: &Path, section: &str, keys: &[String]) -> AppResult<bool> {
    use doryx_insight::ini::{Edit, IniDoc};
    let data = std::fs::read(path)
        .map_err(|e| AppError::new(format!("Не удалось прочитать {}: {e}", path.display())))?;
    let doc = IniDoc::parse(&data);
    if keys.iter().all(|k| doc.values(section, k).is_empty()) {
        return Ok(false);
    }
    let edits: Vec<Edit> = keys
        .iter()
        .map(|k| Edit::Remove { section: section.to_string(), key: k.clone() })
        .collect();
    let out = doc
        .apply(&edits)
        .map_err(|e| AppError::new(format!("{}: {e}", path.display())))?;
    if out == data {
        return Ok(false);
    }
    doryx_core::fsutil::atomic_write(path, &out)
        .map_err(|e| AppError::new(format!("Не удалось сохранить {}: {e}", path.display())))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_keys_are_removed_only_in_their_section() {
        let dir = std::env::temp_dir().join(format!("dxmod-pf-ini-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("Skyrim.ini");
        std::fs::write(
            &p,
            "\u{feff}[General]\r\nbInvalidateOlderFiles=1\r\n[Archive]\r\nbInvalidateOlderFiles=1\r\n\
             sResourceDataDirsFinal=\r\nsResourceArchiveList=Skyrim - Misc.bsa\r\n",
        )
        .unwrap();
        let keys = vec![
            "binvalidateolderfiles".to_string(),
            "sResourceDataDirsFinal".to_string(),
        ];
        assert!(remove_ini_keys(&p, "archive", &keys).unwrap());
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "\u{feff}[General]\r\nbInvalidateOlderFiles=1\r\n[Archive]\r\n\
             sResourceArchiveList=Skyrim - Misc.bsa\r\n"
        );
        assert!(
            !remove_ini_keys(&p, "Archive", &keys).unwrap(),
            "nothing left"
        );
        // A file the model keeps read-only (UTF-16): nothing to remove is no error; a key that
        // is there is refused, the file untouched.
        let utf16 = |text: &str| {
            let mut v = vec![0xFF, 0xFE];
            for c in text.encode_utf16() {
                v.extend_from_slice(&c.to_le_bytes());
            }
            v
        };
        let u = dir.join("SkyrimCustom.ini");
        let clean = utf16("[Display]\r\nfGamma=1.0\r\n");
        std::fs::write(&u, &clean).unwrap();
        assert!(!remove_ini_keys(&u, "Archive", &keys).unwrap());
        let with_key = utf16("[Archive]\r\nbInvalidateOlderFiles=1\r\n");
        std::fs::write(&u, &with_key).unwrap();
        assert!(remove_ini_keys(&u, "Archive", &keys).unwrap_err().0.contains("UTF-16"));
        assert_eq!(std::fs::read(&u).unwrap(), with_key);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
