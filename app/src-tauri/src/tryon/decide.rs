//! «Примерочная»: «Оставить» (`planKeepTryOn` / `keepTryOn`, design §6.1) and «Выбросить»
//! (`discardTryOn`, §6.2), both journalled in `tryon.json` and finished forward after a power cut
//! ([`Core::tryon_recover_instance`]).
//!
//! The keep computes the placement on the CURRENT real profile ([`super::place`]) and writes it
//! like an install / enable: a strict profile backup first, then the point of no return — for an
//! archive the staged folder renamed into `mods\` (the intent `moving` is saved before the
//! rename), for an installed mod the list write (the list hashes `listsFrom` are saved right
//! before it) —, the lists under the list-write guard, `.meta installed=true`, the chosen saves
//! copied (only the number changes when taken) and new settings files carried into the real
//! Overwrite (never over an existing file), one timeline event with a snapshot. The try-on
//! profile, the runs' new / changed Overwrite files that were not carried over and the run
//! versions of the files the guard put back then go to `dxmod\replaced\tryon\<stamp> <title>`,
//! and DXMod's copies are deleted.
//!
//! «Безопасное обновление» part 4: an update try-on is kept by the installer's «Заменить» of the
//! installed mod from the staged files ([`Core::install_mod_staged`], fed with hard links so the
//! staged folder stays whole until the replace is done): the old folder to `dxmod\replaced`, the
//! place, on / off state and the user's `meta.ini` fields kept, renamed plugins in place, the
//! update batch, the FOMOD choices recorded, the downloads `.meta`. The creation time of the mod's
//! folder is saved before it (`updateFrom`): another folder there afterwards is the point of no
//! return. The set's requirements / «вместо» mods are written after it like any keep; saves and
//! files follow; one timeline event of kind `update`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{Instance, ModKind};

use super::model::*;
use super::{
    LastTryOn, TRY_ON_PROFILE, file_lock, folder_title, idle_state, io_err, overwrite, phase_message, place, replaced_dir, stamp,
};
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};

/// The creation time (Unix ms) of a mod folder; `None` when it is not there.
pub(crate) fn folder_ms(dir: &Path) -> Option<i64> {
    std::fs::metadata(dir).ok().filter(|m| m.is_dir()).and_then(|m| m.created().ok()).map(super::ms_of)
}

/// The print of a mod folder: its creation time (ns) and its top-level entries (folded name, kind,
/// size). A rename keeps it; two folders made in the same clock tick still differ by their files.
pub(crate) fn folder_print(dir: &Path) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let m = std::fs::metadata(dir).ok().filter(|m| m.is_dir())?;
    let created = m.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let mut entries: Vec<(String, bool, u64)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let md = e.metadata().ok()?;
            Some((fold_case(&e.file_name().to_string_lossy()).into_owned(), md.is_dir(), if md.is_dir() { 0 } else { md.len() }))
        })
        .collect();
    entries.sort();
    let mut h = std::hash::DefaultHasher::new();
    created.hash(&mut h);
    entries.hash(&mut h);
    Some(h.finish())
}

/// An update keep's replace happened: the mod's folder is there and another one than the one whose
/// creation time was saved before it ([`NO_FOLDER`]: there was none, so any folder counts). A
/// missing folder is no replace done (the installer failed between moving the old folder out and
/// the new one in): the keep may be tried again.
pub(crate) fn update_replaced(dir: &Path, from: Option<i64>) -> bool {
    from.is_some() && folder_ms(dir).is_some_and(|t| Some(t) != from)
}

/// `JKeep.update_from` of a replace that started with no folder (a retry after a lost one): any
/// folder that appears there is the replace done.
pub(crate) const NO_FOLDER: i64 = 0;

/// The error of an update keep whose replace left no folder.
pub(crate) fn folder_lost_text(detail: &str) -> String {
    format!(
        "Папка мода пропала во время замены ({detail}) — прежняя версия в dxmod\\replaced, повторите «Оставить обновление»."
    )
}

/// Every file of `from` hard-linked (else copied) into `to` (created): the installer then moves
/// the links, the staged folder keeps its files.
fn link_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    for (rel, abs, _) in crate::recipes::export::tree_files(from, false).map_err(std::io::Error::other)? {
        let dst = to.join(rel.replace('/', "\\"));
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p)?;
        }
        if std::fs::hard_link(&abs, &dst).is_err() {
            std::fs::copy(&abs, &dst)?;
        }
    }
    Ok(())
}

/// A folder name for `mods\`: the installer's rules (`validate_mod_name`: no `<>:"/\|?*` or
/// control characters, no device name, not `overwrite`, no `_separator` ending, trailing dots and
/// spaces trimmed), and not a hidden DXMod work folder (`.dxmod-…`). Returns the name to use.
pub(crate) fn check_mod_name(name: &str) -> Result<String, String> {
    let n = doryx_install::archive::paths::validate_mod_name(name)?;
    if n.to_lowercase().starts_with(".dxmod-") {
        return Err("Имена, начинающиеся с «.dxmod-», заняты служебными папками DXMod.".into());
    }
    Ok(n)
}

/// Moves `from` to `to` (which must not exist): a rename, else a copy through a temporary file
/// flushed to disk and renamed (another volume), so `to` never holds half a file. The source of
/// a copy stays (it goes with the work folder).
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = to.with_file_name(format!("{name}.dxmod-tmp"));
    let _ = std::fs::remove_file(&tmp);
    std::fs::copy(from, &tmp)?;
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&tmp) {
        f.sync_all()?;
    }
    crate::timeline::store::durable_rename_dir(&tmp, to)
}

/// Moves the files of the folder `from` into `to` (merged: files already there are kept). Returns
/// the ones that could be neither moved nor copied.
fn move_tree(from: &Path, to: &Path) -> Vec<String> {
    if !to.exists() {
        if let Some(p) = to.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        if std::fs::rename(from, to).is_ok() {
            return Vec::new();
        }
    }
    let mut failed = Vec::new();
    for (rel, path, _) in overwrite::list(from) {
        let dst = to.join(&rel);
        if dst.exists() {
            continue;
        }
        if let Err(e) = move_file(&path, &dst) {
            failed.push(format!("{rel} ({e})"));
        }
    }
    failed
}

impl Core {
    /// The real profile's saves folder.
    fn tryon_real_saves(&self) -> Option<PathBuf> {
        self.with_session(|s| Ok(crate::crashes::saves_dir(s, self.user_dirs.as_ref()))).ok().flatten()
    }

    /// `planKeepTryOn`: what «Оставить» will write, computed on the CURRENT real profile.
    pub fn plan_keep_try_on(self: &Arc<Self>) -> AppResult<TryOnKeepPlan> {
        self.wait_ready();
        let (inst, dxmod) = self.tryon_where()?;
        let j = self
            .tryon_load(&inst.dir, &dxmod)
            .filter(|j| matches!(j.phase, JPhase::Ready | JPhase::Deciding | JPhase::Running))
            .ok_or_else(|| AppError::new("Примерка не идёт."))?;
        self.tryon_keep_plan(&inst, &dxmod, &j, None)
    }

    #[allow(clippy::too_many_lines)]
    fn tryon_keep_plan(
        self: &Arc<Self>,
        inst: &Arc<Instance>,
        dxmod: &Path,
        j: &Journal,
        opts: Option<&TryOnKeepOptions>,
    ) -> AppResult<TryOnKeepPlan> {
        let _ = dxmod;
        let tried = j.tried().cloned().ok_or_else(|| AppError::new("Примерка повреждена: нет примеряемого мода."))?;
        let (profile_name, profile) = self.with_session(|s| Ok((s.profile.name.clone(), s.profile.clone())))?;
        let update = j.update.clone();
        let mut warnings = Vec::new();
        let mut blocked = None;
        if !eq_fold(&profile_name, &j.real_profile) {
            blocked = Some(format!(
                "Сейчас открыт профиль «{profile_name}», а примерка начата из «{}». Переключитесь на него, чтобы оставить мод.",
                j.real_profile
            ));
        }
        let mods = super::regular_mods(&profile);
        // The archive's folder name in mods\: the installer's rules (a name that would leave
        // mods\ or nest inside it, a device name… is refused; trailing dots and spaces trimmed).
        let wanted = (tried.staged && update.is_none())
            .then(|| opts.and_then(|o| o.name.clone()).filter(|n| !n.trim().is_empty()).unwrap_or(tried.name.clone()));
        let (name, name_error) = match wanted {
            Some(n) => match check_mod_name(&n) {
                Ok(v) => (Some(v), None),
                Err(e) => (Some(n.trim().to_string()), Some(e)),
            },
            None => (None, None),
        };
        let name_taken = name_error.is_none()
            && name
                .as_deref()
                .is_some_and(|n| inst.paths.mods.join(n).exists() || mods.contains_key(fold_case(n).as_ref()));
        if let Some(e) = &name_error
            && blocked.is_none()
        {
            blocked = Some(format!("Имя папки «{}» не подходит: {e}", name.clone().unwrap_or_default()));
        }
        if name_taken && blocked.is_none() {
            blocked = Some(format!("Мод с именем «{}» уже есть. Выберите другое имя.", name.clone().unwrap_or_default()));
        }
        if tried.staged && !j.staged_dir().is_some_and(|d| d.is_dir()) {
            blocked = Some("Распакованный мод примерки пропал — оставить нечего. Примерку можно только выбросить.".into());
        }
        if !tried.staged {
            match mods.get(fold_case(&tried.name).as_ref()) {
                None => {
                    blocked = Some(format!(
                        "Мод «{}» пропал из папки модов — оставлять нечего. Примерку можно только выбросить.",
                        tried.display_name
                    ))
                }
                Some(m) if m.enabled => warnings.push(format!("«{}» уже включён в «{}».", tried.display_name, j.real_profile)),
                Some(_) => {}
            }
        }
        // An update: the installed mod must still be there under its name (a rename or a removal
        // since the start refuses: the replace would hit another mod or none).
        if let Some(u) = &update {
            let now = mods.get(fold_case(&u.name).as_ref()).and_then(|m| m.path.clone()).filter(|p| p.is_dir());
            match now {
                // The folder went missing during an earlier attempt: the retry installs into it.
                None if j.update_lost.is_some() => warnings.push(format!(
                    "Папка «{}» пропала при прошлой попытке замены (прежняя версия в dxmod\\replaced) — новая версия встанет \
                     вместо неё; если сборку открывали заново, проверьте место мода в списке.",
                    u.name
                )),
                None => {
                    let renamed = j.update_folder_print.and_then(|print| {
                        mods.values().find(|m| m.path.as_deref().and_then(folder_print) == Some(print)).map(|m| m.name.clone())
                    });
                    blocked = Some(match renamed {
                        Some(n) => format!(
                            "«{}» переименован в «{n}» после начала примерки — оставить обновление нельзя: DXMod заменил бы не тот \
                             мод. Эту примерку можно только выбросить, затем примерьте обновление заново.",
                            u.name
                        ),
                        None => format!(
                            "Мод «{}» пропал из папки модов после начала примерки — оставить обновление нельзя. Примерку можно только \
                             выбросить.",
                            u.name
                        ),
                    });
                }
                Some(dir) => {
                    if j.update_folder_ms.is_some() && folder_ms(&dir) != j.update_folder_ms {
                        warnings.push(format!(
                            "Папку «{}» заменили после начала примерки (переустановка) — оставление заменит и её.",
                            u.name
                        ));
                    }
                }
            }
        }
        let section = (tried.staged && update.is_none()).then(|| match opts.map(|o| o.section.clone()) {
            Some(Some(s)) if s.trim().is_empty() => None,
            Some(Some(s)) => Some(s),
            _ => j.archive.as_ref().and_then(|a| a.section.clone()),
        }).flatten();
        // Lines of what the real profile gets.
        let mut changes = Vec::new();
        let plugins: Vec<String> = j
            .items
            .iter()
            .filter(|i| i.role != TryOnRole::Instead)
            .flat_map(|i| i.plugins.iter().map(|p| p.name.clone()))
            .collect();
        let plugin_text = if plugins.is_empty() { String::new() } else { format!(" Плагины: {}.", plugins.join(", ")) };
        if let Some(u) = &update {
            let ver = match (&u.version_from, &u.version_to) {
                (Some(a), Some(b)) => format!(" ({a} → {b})"),
                (None, Some(b)) => format!(" (новая версия {b})"),
                _ => String::new(),
            };
            let on = mods.get(fold_case(&u.name).as_ref()).is_some_and(|m| m.enabled);
            changes.push(format!(
                "«{}» будет заменён новой версией{ver}, как установщиком с «Заменить»: прежняя папка уйдёт в dxmod\\replaced, \
                 мод останется на своём месте {}, ваши поля meta.ini (заметки, категория) сохранятся.",
                u.name,
                if on { "и включённым" } else { "выключенным" }
            ));
            let own: Vec<String> = tried.plugins.iter().map(|p| p.name.clone()).collect();
            if !own.is_empty() {
                changes.push(format!(
                    "Плагины новой версии встанут на места прежних (переименованный — на место старого имени): {}.",
                    own.join(", ")
                ));
            }
        } else if tried.staged {
            changes.push(format!(
                "Мод «{}» будет перенесён в папку модов и включён в «{}»{}.{plugin_text}",
                name.clone().unwrap_or_default(),
                j.real_profile,
                match &section {
                    Some(s) => format!(" в разделе «{s}»"),
                    None => " над выводами генераторов".into(),
                }
            ));
        } else {
            changes.push(format!("Мод «{}» будет включён в «{}» на том же месте.{plugin_text}", tried.display_name, j.real_profile));
        }
        for r in j.items.iter().filter(|i| i.role == TryOnRole::Requirement) {
            changes.push(format!("Будет включён «{}» (нужен моду).", r.display_name));
        }
        let instead: Vec<String> = j
            .items
            .iter()
            .filter(|i| i.role == TryOnRole::Instead)
            .filter(|i| !update.as_ref().is_some_and(|u| eq_fold(&u.name, &i.name)))
            .map(|i| format!("«{}»", i.display_name))
            .collect();
        if !instead.is_empty() {
            changes.push(format!("Будут выключены: {}.", instead.join(", ")));
        }
        if update.is_some() {
            changes.push(match self.get_update_batch() {
                Ok(Some(b)) => format!(
                    "Замена войдёт в открытую пачку обновлений ({}) — «Откатить все обновления» вернёт сборку к снимку перед \
                     первым из них.",
                    crate::update_plan::quoted(&b.mods)
                ),
                _ => "Перед заменой DXMod сохранит копию профиля и сделает снимок «Перед обновлениями» в «Машине времени» — \
                      им можно откатить все обновления этой пачки разом."
                    .into(),
            });
            changes.push("«Машина времени» запишет событие «Обновлён» — его можно откатить.".into());
        } else {
            changes.push(
                "Перед изменением DXMod сохранит копию профиля, а «Машина времени» запишет событие — его можно откатить.".into(),
            );
        }
        let changed_base = !j.base_hashes.is_empty() && super::list_hashes(&inst.profile_dir(&j.real_profile)) != j.base_hashes;
        if changed_base {
            warnings.push("Профиль изменился после начала примерки: плагины встанут по правилам заново.".into());
        }
        // Saves with their names in the real profile.
        let tryon_saves = inst.profile_dir(TRY_ON_PROFILE).join("saves");
        let files: Vec<String> = super::new_saves(&tryon_saves, j.save.as_deref())
            .into_iter()
            .filter_map(|s| Path::new(&s.file).file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        let saves = match self.tryon_real_saves() {
            Some(real) => super::saves::targets(&real, &files)
                .into_iter()
                .filter_map(|(f, t, _)| Some(SaveTarget { file: tryon_saves.join(&f).display().to_string(), target: t? }))
                .collect(),
            None => Vec::new(),
        };
        // Carry-over candidates: new files only.
        let (rows, _) = self.tryon_files_all(j);
        let carry: Vec<TryOnFile> = rows.into_iter().filter(|f| !f.changed).collect();
        if let Some(b) = self.tryon_block_keep(inst) {
            blocked.get_or_insert(b);
        }
        Ok(TryOnKeepPlan { changes, name, name_taken, section, saves, files: carry, blocked, warnings })
    }

    /// Every new / changed Overwrite file of the runs (no cap).
    fn tryon_files_all(&self, j: &Journal) -> (Vec<TryOnFile>, usize) {
        let work = j.work();
        let Some(seed) = overwrite::load_seed(&work) else {
            return (Vec::new(), 0);
        };
        let (diffs, _) = overwrite::diff(&work.join(overwrite::COPY), &seed);
        overwrite::rows(&diffs, &self.tryon_set_dirs(j), usize::MAX)
    }

    /// Why a keep / discard cannot run now.
    fn tryon_block_keep(&self, inst: &Instance) -> Option<String> {
        if self.events.game().is_busy()
            || inst.mo2_process().ok().flatten().is_some()
            || crate::launch::GAME_PROCESSES.iter().any(|n| !self.procs.pids_by_name(n).is_empty())
        {
            return Some("Сначала закройте игру и MO2 — DXMod не меняет профиль, пока они открыты.".into());
        }
        self.ensure_not_busy().and_then(|_| self.archives_writes_allowed()).err().map(|e| e.0)
    }

    /// The runs' new and changed Overwrite files (except `skip`, folded relative paths) into
    /// `<archived>\overwrite-new`, and the run versions of the files the guard put back
    /// (`<work>\changed`) into `<archived>\changed`: renamed, else copied (never half a file).
    /// Returns what could be neither moved nor copied; nothing is deleted here.
    fn tryon_archive_files(&self, j: &Journal, archived: &Path, skip: &HashSet<String>) -> Vec<String> {
        let work = j.work();
        let mut failed = Vec::new();
        if let Some(seed) = overwrite::load_seed(&work) {
            let (diffs, _) = overwrite::diff(&work.join(overwrite::COPY), &seed);
            for f in diffs {
                if skip.contains(fold_case(&f.rel).as_ref()) {
                    continue;
                }
                let from = work.join(overwrite::COPY).join(&f.rel);
                let to = archived.join("overwrite-new").join(&f.rel);
                if to.exists() || !from.is_file() {
                    continue;
                }
                self.tryon_fault("archive-file").map_err(std::io::Error::other).and_then(|()| move_file(&from, &to)).unwrap_or_else(
                    |e| failed.push(format!("{} ({e})", f.rel)),
                );
            }
        }
        let changed = work.join("changed");
        if changed.is_dir() {
            failed.extend(move_tree(&changed, &archived.join("changed")));
        }
        if !failed.is_empty() {
            self.log(&format!("tryon: not archived into {}: {failed:?}", archived.display()));
        }
        failed
    }

    /// `keepTryOn`: the owner's click is the consent.
    pub fn keep_try_on(self: &Arc<Self>, opts: &TryOnKeepOptions) -> AppResult<TryOnResult> {
        self.wait_ready();
        let (inst, dxmod) = self.tryon_where()?;
        let _op = lock(&self.tryon.op);
        let _fl = file_lock(&dxmod)?;
        // Another DXMod window may have kept or discarded it meanwhile: the journal from disk.
        let mut j = self
            .tryon_reload(&inst.dir, &dxmod)
            .filter(|j| matches!(j.phase, JPhase::Ready | JPhase::Deciding | JPhase::Running))
            .ok_or_else(|| AppError::new("Примерка не идёт."))?;
        // A try-on Pandora build in this or another window: its result goes into this journal.
        if self.tryon_pandora_building(&j) {
            return Err(AppError::new(super::pandora::PANDORA_BUILDING));
        }
        if let Some(b) = self.tryon_block_keep(&inst) {
            return Err(AppError::new(b));
        }
        // A Root deploy a crash left: its changes go into the Overwrite copy before anything.
        self.tryon_root_settled(&inst)?;
        if let Some(r) = self.tryon_close_run(&mut j, &dxmod) {
            self.tryon_save(&inst.dir, &dxmod, &j)?;
            return Err(AppError::new(crate::hunt::guard::blocked_text(&r)));
        }
        let plan = self.tryon_keep_plan(&inst, &dxmod, &j, Some(opts))?;
        if let Some(b) = plan.blocked {
            self.tryon_save(&inst.dir, &dxmod, &j)?;
            return Err(AppError::new(b));
        }
        // The chosen saves and files.
        let real_saves = self.tryon_real_saves().ok_or_else(|| AppError::new("Не найдена папка сохранений профиля."))?;
        let want: HashSet<String> = opts
            .copy_saves
            .iter()
            .filter_map(|f| Path::new(f).file_name().map(|n| n.to_string_lossy().to_lowercase()))
            .collect();
        let tryon_saves = inst.profile_dir(TRY_ON_PROFILE).join("saves");
        let chosen: Vec<String> = super::new_saves(&tryon_saves, j.save.as_deref())
            .into_iter()
            .filter_map(|s| Path::new(&s.file).file_name().map(|n| n.to_string_lossy().into_owned()))
            .filter(|n| want.contains(&n.to_lowercase()))
            .collect();
        let saves: Vec<JSaveCopy> = super::saves::targets(&real_saves, &chosen)
            .into_iter()
            .map(|(from, target, note)| JSaveCopy { from, target, done: false, note })
            .collect();
        let carry: HashSet<String> = opts.carry_files.iter().map(|f| fold_case(&f.replace('/', "\\")).into_owned()).collect();
        let files: Vec<JFileCopy> = plan
            .files
            .iter()
            .filter(|f| carry.contains(fold_case(&f.path).as_ref()))
            .map(|f| JFileCopy { rel: f.path.clone(), done: false, skipped: false, error: None })
            .collect();
        j.phase = JPhase::Keeping;
        j.recovery = None;
        j.keep = Some(JKeep { name: plan.name.clone(), section: plan.section.clone(), saves, files, ..JKeep::default() });
        j.message = phase_message(&j);
        self.tryon_save(&inst.dir, &dxmod, &j)?;
        self.tryon_emit(&self.tryon_state(&inst, &dxmod, &j));
        match self.tryon_keep_forward(&mut j, &inst, &dxmod) {
            Ok(r) => Ok(r),
            Err(e) if e.0 == super::CUT => Err(e),
            Err(e) => {
                if super::keep_past(&mut j, &inst) {
                    // After the point of no return (the folder moved into mods\ / the lists
                    // written): finished at the next open; writes and launches wait for it.
                    let _ = self.tryon_save(&inst.dir, &dxmod, &j);
                    let msg = format!(
                        "Оставление «{}» не доведено до конца: {e} DXMod доведёт его при следующем открытии сборки.",
                        j.title
                    );
                    *lock(&self.tryon.hold) = Some(msg);
                } else {
                    // Before it: back to «решите», nothing changed but a profile backup.
                    j.keep = None;
                    j.phase = JPhase::Deciding;
                    j.message = phase_message(&j);
                    let _ = self.tryon_save(&inst.dir, &dxmod, &j);
                    self.tryon_emit(&self.tryon_state(&inst, &dxmod, &j));
                }
                Err(e)
            }
        }
    }

    /// The keep's steps from where the journal stands (idempotent: also the recovery).
    pub(crate) fn tryon_keep_forward(
        self: &Arc<Self>,
        j: &mut Journal,
        inst: &Arc<Instance>,
        dxmod: &Path,
    ) -> AppResult<TryOnResult> {
        let tried = j.tried().cloned().ok_or_else(|| AppError::new("Примерка повреждена: нет примеряемого мода."))?;
        let kind = if j.update.is_some() {
            crate::api::TimelineEventKind::Update
        } else if tried.staged {
            crate::api::TimelineEventKind::Install
        } else {
            crate::api::TimelineEventKind::Enable
        };
        // One timeline event for the keep (with a snapshot of the real profile after it).
        let mut op = Some(self.timeline_op(kind));
        if let Some(o) = op.as_mut() {
            o.always();
        }
        let r = self.tryon_keep_steps(j, inst, dxmod, &tried, &mut op);
        #[cfg(test)]
        if r.as_ref().is_err_and(|e| e.0 == super::CUT)
            && let Some(o) = op.take()
        {
            o.abandon();
        }
        drop(op);
        r
    }

    #[allow(clippy::too_many_lines)]
    fn tryon_keep_steps(
        self: &Arc<Self>,
        j: &mut Journal,
        inst: &Arc<Instance>,
        dxmod: &Path,
        tried: &JItem,
        op: &mut Option<crate::timeline::TimelineOp<'_>>,
    ) -> AppResult<TryOnResult> {
        let mut k = j.keep.clone().unwrap_or_default();
        // 1. The profile backup.
        if k.backup.is_none() {
            let b = self.with_session(|s| {
                if !eq_fold(&s.profile.name, &j.real_profile) {
                    return Err(AppError::new("Профиль сменился. Оставление отменено."));
                }
                s.instance.ensure_mo2_not_running()?;
                self.backup_profile_strict(s, crate::backup::reason::TRYON)
            })?;
            k.backup = Some(b.display().to_string());
            j.keep = Some(k.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
        } else {
            // A recovery: the operation is this keep's.
            let _ = self.with_session(|s| {
                self.timeline_note(s, crate::backup::reason::TRYON);
                Ok(())
            });
        }
        self.tryon_cut("keep-backup")?;
        // 2–4. An update: the installer's replace of the installed mod (its point of no return),
        //      then the set's requirements / «вместо» mods. Else the archive's move / the lists.
        let mut install: Option<crate::install::InstallResult> = None;
        if let Some(u) = j.update.clone() {
            install = self.tryon_keep_update(j, inst, dxmod, &u, &mut k)?;
        } else {
            // 2. An archive: the staged folder renamed into mods\ — its point of no return. The
            //    intent is saved first, so a power cut right after the rename is recognised by the
            //    folders (`super::keep_past`). The name is checked again: it never leaves mods\.
            let final_name = match &k.name {
                Some(n) if tried.staged && !k.moved => check_mod_name(n).map_err(AppError::new)?,
                Some(n) => n.clone(),
                None => tried.name.clone(),
            };
            if let Some(staged) = j.staged_dir().filter(|_| !k.moved) {
                let target = inst.paths.mods.join(&final_name);
                if !target.parent().is_some_and(|p| crate::launch::same_dir(p, &inst.paths.mods)) {
                    return Err(AppError::new(format!("Имя «{final_name}» не годится для папки в папке модов.")));
                }
                if !k.moving {
                    if target.exists() {
                        return Err(AppError::new(format!("Мод с именем «{final_name}» уже есть. Выберите другое имя.")));
                    }
                    k.moving = true;
                    j.keep = Some(k.clone());
                    self.tryon_save(&inst.dir, dxmod, j)?;
                }
                self.tryon_cut("keep-moving")?;
                if staged.is_dir() && !target.exists() {
                    crate::timeline::store::durable_rename_dir(&staged, &target).map_err(|e| io_err("мод не перенесён в папку модов", e))?;
                } else if staged.exists() || !target.is_dir() {
                    return Err(AppError::new(if staged.exists() {
                        format!("Мод с именем «{final_name}» уже есть. Выберите другое имя.")
                    } else {
                        "Распакованный мод примерки пропал — оставить нечего.".into()
                    }));
                }
                self.tryon_cut("keep-renamed")?;
                k.moved = true;
                j.keep = Some(k.clone());
                self.tryon_save(&inst.dir, dxmod, j)?;
            }
            self.tryon_cut("keep-moved")?;
            // «Рецепты»: a FOMOD install's choices under the kept name (a recovery finds them
            // recorded already); a failed write only logs.
            if tried.staged
                && let Some(a) = j.archive.as_ref().filter(|a| !a.fomod_choices.is_empty())
            {
                use crate::recipes::fomod_choices;
                let data = crate::recovery::instance_data_dir(inst);
                // Both: the same choices of another archive are of an earlier mod of this name.
                let known = fomod_choices::load(&data)
                    .get(&final_name)
                    .is_some_and(|r| r.steps == a.fomod_choices && r.is_of(&a.path));
                if !known && let Err(e) = fomod_choices::record(&data, &final_name, &a.path, a.fomod_choices.clone()) {
                    self.log(&format!("tryon: FOMOD choices of «{final_name}» not recorded: {e}"));
                }
            }
            // 3. The lists of the CURRENT real profile (an installed mod: the point of no return; the
            //    hashes of the lists are saved right before the write). Each placement is counted and
            //    saved before it on the journal's root (kept on the way back to «решите»); one that
            //    returns is not counted. A keep whose placement ended DXMod twice is placed without the
            //    sort engines (a panic aborts the release build).
            if !k.lists {
                self.tryon_fault("keep-lists")?;
                let interrupted = j.keep_attempts.max(k.attempts);
                let engines = interrupted < 2;
                j.keep_attempts = interrupted + 1;
                j.keep = Some(k.clone());
                self.tryon_save(&inst.dir, dxmod, j)?;
                self.tryon_cut("keep-placing")?;
                let snapshot = j.clone();
                let staged = tried.staged;
                let placement = {
                    let mut before_write = |hashes: Vec<(String, Option<String>)>| -> AppResult<()> {
                        if !staged && k.lists_from.is_none() {
                            k.lists_from = Some(hashes);
                            j.keep = Some(k.clone());
                            self.tryon_save(&inst.dir, dxmod, j)?;
                        }
                        Ok(())
                    };
                    self.tryon_keep_lists(&snapshot, inst, &final_name, engines, &mut before_write)
                };
                let placement = match placement {
                    Ok(p) => p,
                    Err(e) => {
                        j.keep_attempts = interrupted;
                        let _ = self.tryon_save(&inst.dir, dxmod, j);
                        return Err(e);
                    }
                };
                self.tryon_cut("keep-lists-written")?;
                k.lists = true;
                k.placement = match (placement, engines) {
                    (Some(p), true) => Some(p),
                    (p, false) => Some(format!(
                        "{}без автосортировки (оставление уже прерывалось) — проверьте порядок",
                        p.map(|p| format!("{p}; ")).unwrap_or_default()
                    )),
                    (None, true) => None,
                };
                j.keep = Some(k.clone());
                self.tryon_save(&inst.dir, dxmod, j)?;
            }
            self.tryon_cut("keep-lists")?;
            // 4. The download's .meta.
            if !k.meta {
                if let Some(a) = &j.archive {
                    let archive = PathBuf::from(&a.path);
                    if archive.parent().is_some_and(|p| crate::install::same_dir(p, &inst.paths.downloads)) && archive.is_file() {
                        if let Err(e) = doryx_install::archive::mark_download_installed(&archive) {
                            self.log(&format!("tryon: .meta not updated: {e}"));
                        }
                        self.download_installed_changed(&archive);
                    }
                }
                k.meta = true;
                j.keep = Some(k.clone());
                self.tryon_save(&inst.dir, dxmod, j)?;
            }
        }
        // 5. Saves.
        let tryon_saves = inst.profile_dir(TRY_ON_PROFILE).join("saves");
        let real_saves = self.tryon_real_saves();
        for i in 0..k.saves.len() {
            if k.saves[i].done {
                continue;
            }
            let (from, target) = (k.saves[i].from.clone(), k.saves[i].target.clone());
            if let (Some(t), Some(real)) = (target, &real_saves)
                && let Err(e) = super::saves::copy_save(&tryon_saves, &from, real, &t)
            {
                k.saves[i].note = Some(format!("«{from}» не перенесён: {e}."));
            }
            k.saves[i].done = true;
            j.keep = Some(k.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
            self.tryon_cut("keep-save")?;
        }
        // 6. New settings files into the real Overwrite (never over a file).
        for i in 0..k.files.len() {
            if k.files[i].done {
                continue;
            }
            let rel = k.files[i].rel.clone();
            let src = j.work().join(overwrite::COPY).join(&rel);
            let dst = inst.paths.overwrite.join(&rel);
            if dst.exists() {
                k.files[i].skipped = true;
            } else {
                let r = (|| -> std::io::Result<()> {
                    self.tryon_fault("keep-carry").map_err(std::io::Error::other)?;
                    if !src.is_file() {
                        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "файла нет в копии Overwrite"));
                    }
                    if let Some(p) = dst.parent() {
                        std::fs::create_dir_all(p)?;
                    }
                    let data = std::fs::read(&src)?;
                    crate::timeline::store::write_durable(&dst, &data)
                })();
                if let Err(e) = r {
                    self.log(&format!("tryon: {rel} not carried over: {e}"));
                    k.files[i].error = Some(e.to_string());
                }
            }
            k.files[i].done = true;
            j.keep = Some(k.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
        }
        // 7. The timeline event (the snapshot of the real profile now).
        let copied = k.saves.iter().filter(|s| s.done && s.target.is_some() && s.note.is_none()).count();
        let save_notes: Vec<String> = k.saves.iter().filter_map(|s| s.note.clone()).collect();
        let carried = k.files.iter().filter(|f| f.done && !f.skipped && f.error.is_none()).count();
        let not_carried: Vec<String> = k.files.iter().filter(|f| f.error.is_some()).map(|f| f.rel.clone()).collect();
        if !k.timeline
            && let Some(mut op) = op.take()
        {
            op.set_title(match &j.update {
                Some(u) => format!("Обновлён «{}» после примерки", u.name),
                None => format!("Оставлен после примерки: «{}»", j.title),
            });
            op.set_detail(Some(format!(
                "{}, {}, {}; перенесено сохранений: {copied}{}",
                super::runs_text(j.runs.len()),
                super::minutes_text(j.played_ms()),
                match j.crashes() {
                    0 => "без вылетов".to_string(),
                    n => format!("вылетов: {n}"),
                },
                if carried > 0 { format!(", файлов настроек: {carried}") } else { String::new() }
            )));
            k.event_id = op.finish().map(|e| e.id);
            k.timeline = true;
            j.keep = Some(k.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
        }
        self.tryon_cut("keep-timeline")?;
        // 8. The try-on profile to replaced (its saves were copied, not moved); the runs' new /
        //    changed Overwrite files that were not carried over and the run versions of restored
        //    files there too (after the Root sync of a crashed run); the rest of the copies gone.
        if k.archived.is_none() {
            k.archived = Some(
                crate::tools::install::free_dir(&replaced_dir(dxmod).join(format!("{} {}", stamp(), folder_title(&j.title))))
                    .display()
                    .to_string(),
            );
            j.keep = Some(k.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
        }
        let archived = PathBuf::from(k.archived.clone().unwrap_or_default());
        let profile = inst.profile_dir(TRY_ON_PROFILE);
        if profile.is_dir() {
            std::fs::create_dir_all(&archived).map_err(|e| io_err("папка replaced\\tryon", e))?;
            crate::timeline::store::durable_rename_dir(&profile, &crate::tools::install::free_dir(&archived.join("profile")))
                .map_err(|e| io_err("профиль примерки не убран", e))?;
        }
        if !k.files_archived {
            self.tryon_root_settled(inst)?;
            let skip: HashSet<String> = k
                .files
                .iter()
                .filter(|f| f.done && !f.skipped && f.error.is_none())
                .map(|f| fold_case(&f.rel).into_owned())
                .collect();
            let failed = self.tryon_archive_files(j, &archived, &skip);
            if !failed.is_empty() {
                k.left = Some(format!(
                    "Не удалось перенести в {} {} примерки ({}) — копии примерки оставлены в {}.",
                    archived.display(),
                    crate::ru::count(failed.len(), ["файл", "файла", "файлов"]),
                    crate::hunt::guard::names(&failed),
                    j.work
                ));
            }
            k.files_archived = true;
            j.keep = Some(k.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
        }
        if k.left.is_none() {
            match self.tryon_remove_work(inst, dxmod, j) {
                Ok(_) => {}
                Err(e) => self.log(&format!("tryon: work folder {} not removed: {e}", j.work)),
            }
        }
        j.keep = Some(k.clone());
        j.phase = JPhase::Done;
        let mut message = match &j.update {
            Some(u) => format!("«{}» обновлён в «{}» версией из примерки.", u.name, j.real_profile),
            None => format!("«{}» оставлен в «{}».", j.title, j.real_profile),
        };
        if let Some(p) = &k.placement {
            message.push_str(&format!(" {p}."));
        }
        if copied > 0 {
            message.push_str(&format!(" Перенесено сохранений: {copied}."));
        }
        if carried > 0 {
            message.push_str(&format!(" Перенесено файлов настроек: {carried}."));
        }
        if !not_carried.is_empty() {
            message.push_str(&format!(
                " Не перенесены файлы настроек: {} — они в {}.",
                crate::hunt::guard::names(&not_carried),
                if k.left.is_some() { j.work.clone() } else { archived.join("overwrite-new").display().to_string() }
            ));
        }
        for n in &save_notes {
            message.push(' ');
            message.push_str(n);
        }
        if let Some(l) = &k.left {
            message.push(' ');
            message.push_str(l);
        }
        message.push_str(" Если в моде есть анимации или одежда для генераторов, проверьте «Автоперегенерацию».");
        j.message = message.clone();
        let item = j.history_item(Decision::Kept, k.archived.clone());
        self.tryon_finish(&inst.dir, dxmod, j, item);
        let last = LastTryOn::Decided { title: j.title.clone(), kept: true, summary: message.clone() };
        *lock(&self.tryon.last) = Some(last.clone());
        *lock(&self.tryon.hold) = None;
        self.events.mods_changed();
        if let Some(me) = self.me.upgrade() {
            me.request_rebuild();
            me.sort_list_changed();
        }
        let state = idle_state(Some(last));
        self.tryon_emit(&state);
        self.log(&format!("tryon: «{}» kept ({})", j.title, k.placement.clone().unwrap_or_default()));
        Ok(TryOnResult { ok: true, message, event_id: k.event_id.clone(), archived: k.archived.clone(), state, install })
    }

    /// The update keep's replace and the set's other mods (steps 2–4 of an update; idempotent:
    /// also the recovery past the replace). Returns the installer's result when it ran now.
    fn tryon_keep_update(
        self: &Arc<Self>,
        j: &mut Journal,
        inst: &Arc<Instance>,
        dxmod: &Path,
        u: &TryOnUpdate,
        k: &mut JKeep,
    ) -> AppResult<Option<crate::install::InstallResult>> {
        let dir = inst.paths.mods.join(&u.name);
        let mut result = None;
        if !k.moved {
            if !k.moving {
                // The folder now (none after a replace that lost it: the retry installs into it).
                let created = folder_ms(&dir);
                if created.is_none() && j.update_lost.is_none() {
                    return Err(AppError::new(format!("Мод «{}» пропал из папки модов — оставить обновление нельзя.", u.name)));
                }
                // The mod's on / off state: the list's, or the one saved when its folder went missing.
                let enabled = match self.with_session(|s| Ok(s.profile.find_mod(&u.name).map(|m| m.enabled)))? {
                    Some(e) => e,
                    None => j.update_lost.ok_or_else(|| {
                        AppError::new(format!("Мод «{}» пропал из списка модов — оставить обновление нельзя.", u.name))
                    })?,
                };
                // No folder (a retry after a lost one): the marker, so any folder that appears
                // counts as the replace done, also on a power-cut recovery.
                k.update_from = Some(created.unwrap_or(NO_FOLDER));
                k.update_enabled = Some(enabled);
                k.moving = true;
                j.keep = Some(k.clone());
                self.tryon_save(&inst.dir, dxmod, j)?;
            }
            self.tryon_cut("keep-moving")?;
            let staged = j
                .staged_dir()
                .filter(|d| d.is_dir())
                .ok_or_else(|| AppError::new("Распакованный мод примерки пропал — оставить нечего."))?;
            let a = j.archive.clone().ok_or_else(|| AppError::new("Примерка повреждена: нет архива обновления."))?;
            let enabled = k.update_enabled.or(j.update_lost).unwrap_or(true);
            // The installer moves its files: it gets hard links, the staged folder stays whole
            // until the replace is done (a failed one is tried again from it).
            let src = j.work().join("keep-src");
            if src.exists() {
                std::fs::remove_dir_all(&src).map_err(|e| io_err("старая копия для замены не убрана", e))?;
            }
            link_tree(&staged, &src).map_err(|e| io_err("копия мода для замены не сделана", e))?;
            let req = crate::install::InstallRequest {
                archive: a.path.clone(),
                name: u.name.clone(),
                mode: crate::install::InstallModeArg::Replace,
                fomod_session: None,
                enable: enabled,
                // Never an automatic section: the mod keeps its place.
                section: Some(String::new()),
                version: None,
                card: None,
                bain_packages: None,
            };
            let staged_install = crate::install::StagedInstall {
                dir: src.clone(),
                archive: PathBuf::from(&a.path),
                choices: a.fomod.then(|| a.fomod_choices.clone()),
            };
            let r = self.install_mod_staged(req, staged_install);
            if src.exists() {
                let _ = std::fs::remove_dir_all(&src);
            }
            match r {
                Ok(res) => {
                    k.placement = res.placement.clone();
                    result = Some(res);
                    j.update_lost = None;
                }
                // The folder is replaced already (the lists failed after it): past the point.
                Err(e) if update_replaced(&dir, k.update_from) => {
                    self.log(&format!("tryon: the update of «{}» replaced the folder but failed after it: {e}", u.name));
                    k.placement = Some(format!("папка заменена, но списки не обновлены до конца ({e}) — проверьте порядок плагинов"));
                    j.update_lost = None;
                }
                // No folder at all: no replace done; the staged copy is whole, a retry is safe.
                Err(e) if folder_ms(&dir).is_none() => {
                    self.log(&format!("tryon: the update of «{}» left no folder: {e}", u.name));
                    j.update_lost = Some(enabled);
                    return Err(AppError::new(folder_lost_text(&e.0)));
                }
                Err(e) => return Err(e),
            }
            k.moved = true;
            k.meta = true;
            j.keep = Some(k.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
        }
        self.tryon_cut("keep-moved")?;
        // The set's other mods (requirements on, «вместо» off; the old version is no such mod).
        if !k.lists {
            let reqs = j.names(TryOnRole::Requirement);
            let off: Vec<String> = j.names(TryOnRole::Instead).into_iter().filter(|n| !eq_fold(n, &u.name)).collect();
            if !reqs.is_empty() || !off.is_empty() {
                let snapshot = j.clone();
                let mut none = |_: Vec<(String, Option<String>)>| -> AppResult<()> { Ok(()) };
                self.tryon_keep_lists(&snapshot, inst, &u.name, true, &mut none)?;
            }
            k.lists = true;
            j.keep = Some(k.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
        }
        Ok(result)
    }

    /// The keep's list write: the set placed on the current real profile (under the list-write
    /// guard; the write happens only when the lists did not change meanwhile, else it is
    /// recomputed, up to 3 times). `before_write` gets the hashes of the lists right before they
    /// are written (an installed mod's point of no return). Returns the placement text.
    fn tryon_keep_lists(
        self: &Arc<Self>,
        j: &Journal,
        inst: &Arc<Instance>,
        final_name: &str,
        engines: bool,
        before_write: &mut dyn FnMut(Vec<(String, Option<String>)>) -> AppResult<()>,
    ) -> AppResult<Option<String>> {
        let tried = j.tried().cloned().ok_or_else(|| AppError::new("Примерка повреждена."))?;
        let _guard = self.begin_list_write()?;
        let k = j.keep.clone().unwrap_or_default();
        for _ in 0..3 {
            let (sid, generation, profile_name, profile_dir, plugins, locked) = self.with_session(|s| {
                let locked = self.settings.read(|st| {
                    st.profile(&s.instance.dir, &s.profile.name).map(|p| p.locked_mods.clone()).unwrap_or_default()
                });
                Ok((
                    s.id,
                    s.generation,
                    s.profile.name.clone(),
                    s.profile.dir.clone(),
                    s.plugins.plugins.iter().map(|p| fold_case(&p.name).into_owned()).collect::<HashSet<String>>(),
                    locked,
                ))
            })?;
            if !eq_fold(&profile_name, &j.real_profile) {
                return Err(AppError::new("Профиль сменился во время оставления."));
            }
            let hashes = crate::sort::hash_list_files(&profile_dir);
            let mut profile = inst.load_profile(Some(&profile_name))?;
            // The folder just moved into mods\ is not in modlist.txt yet: doryx-core put it at the
            // top as MO2 does with an unknown folder; it is placed like an install instead.
            if tried.staged {
                profile.mods.retain(|m| !(eq_fold(&m.name, final_name) && !m.in_modlist));
                for (i, m) in profile.mods.iter_mut().enumerate() {
                    m.priority = i as u32;
                }
            }
            let mut enable: Vec<String> = j.names(TryOnRole::Requirement);
            let update = j.update.as_ref().map(|u| u.name.clone());
            let new_mod = if update.is_some() {
                // An update: the installer placed the mod; only the set's other mods here.
                None
            } else if tried.staged {
                let section = k.section.clone();
                Some(place::NewMod {
                    name: final_name.to_string(),
                    dir: inst.paths.mods.join(final_name),
                    section,
                    create_section: true,
                    replaces: None,
                })
            } else {
                enable.push(tried.name.clone());
                None
            };
            // A mod already in the list (a cut after the list write) stays where it is.
            let in_list = profile.mods.iter().any(|m| eq_fold(&m.name, final_name) && m.kind == ModKind::Regular);
            if tried.staged && in_list && update.is_none() {
                enable.push(final_name.to_string());
            }
            let disable: Vec<String> =
                j.names(TryOnRole::Instead).into_iter().filter(|n| !update.as_ref().is_some_and(|u| eq_fold(u, n))).collect();
            let spec = place::SetSpec { enable, disable, new_mod: if in_list { None } else { new_mod } };
            let rules = crate::sort::read_rules_for(inst, &profile_name).unwrap_or_default();
            let loot = self.loot_dir();
            let log = |m: &str| self.log(m);
            let placed = place::place_set(inst, profile, &plugins, &spec, &rules, &locked, &loot, &log, engines);
            let written = self.with_session_mut(|s| {
                if s.id != sid {
                    return Err(AppError::new("профиль сменился во время оставления"));
                }
                if s.generation != generation || crate::sort::hash_list_files(&s.profile.dir) != hashes {
                    return Ok(false);
                }
                s.instance.ensure_mo2_not_running()?;
                before_write(hashes.iter().map(|h| (h.name.clone(), h.hash.clone())).collect())?;
                if let Some(folder) = &placed.created_section {
                    doryx_insight::sections::create_section_folder(&s.instance.paths.mods, folder).map_err(AppError::new)?;
                }
                s.instance.write_modlist(&s.profile.name, &placed.mods)?;
                s.profile = s.instance.load_profile(Some(&s.profile.name))?;
                s.generation += 1;
                crate::plugins::commit_plugins(s, placed.plugins.clone())?;
                s.ids.assign(final_name);
                let dir = s.instance.paths.mods.join(final_name);
                s.quick.insert(fold_case(final_name).into_owned(), crate::install::quick_info(&dir));
                s.sizes_done = false;
                Ok(true)
            })?;
            if written {
                let names: Vec<String> = std::iter::once(final_name.to_string()).collect();
                self.sort_note_installed(&inst.dir, &j.real_profile, &names, &placed.new_plugins);
                let text = match (&placed.placement, tried.staged) {
                    (Some(p), _) => Some(p.clone()),
                    (None, false) => Some("на том же месте".into()),
                    (None, true) => None,
                };
                return Ok(text);
            }
        }
        Err(AppError::new("списки профиля всё время меняются во время оставления; повторите позже"))
    }

    /// `discardTryOn`: nothing in the real profile changes; the try-on profile (with its saves)
    /// and the runs' new / changed Overwrite files go to `dxmod\replaced\tryon\<stamp> <title>`,
    /// DXMod's copies (the staged folder — the archive stays in Загрузки —, the Overwrite copy,
    /// the Pandora output) are deleted; a timeline note. A discard that stopped (a file that
    /// could not be archived) is finished by the next click or the next open.
    pub fn discard_try_on(self: &Arc<Self>) -> AppResult<TryOnResult> {
        self.wait_ready();
        let (inst, dxmod) = self.tryon_where()?;
        let _op = lock(&self.tryon.op);
        let _fl = file_lock(&dxmod)?;
        // Another DXMod window may have kept or discarded it meanwhile: the journal from disk.
        let mut j = self
            .tryon_reload(&inst.dir, &dxmod)
            .filter(|j| matches!(j.phase, JPhase::Ready | JPhase::Deciding | JPhase::Running | JPhase::Discarding))
            .ok_or_else(|| AppError::new("Примерка не идёт."))?;
        if self.tryon_pandora_building(&j) {
            return Err(AppError::new(super::pandora::PANDORA_BUILDING));
        }
        if let Some(b) = self.tryon_block_keep(&inst) {
            return Err(AppError::new(b));
        }
        // A Root deploy a crash left: its changes go into the Overwrite copy before anything.
        self.tryon_root_settled(&inst)?;
        if j.phase != JPhase::Discarding {
            if let Some(r) = self.tryon_close_run(&mut j, &dxmod) {
                self.tryon_save(&inst.dir, &dxmod, &j)?;
                return Err(AppError::new(crate::hunt::guard::blocked_text(&r)));
            }
            let archived =
                crate::tools::install::free_dir(&replaced_dir(&dxmod).join(format!("{} {}", stamp(), folder_title(&j.title))));
            j.phase = JPhase::Discarding;
            j.recovery = None;
            j.discard = Some(JDiscard { archived: archived.display().to_string(), ..JDiscard::default() });
            j.message = phase_message(&j);
            self.tryon_save(&inst.dir, &dxmod, &j)?;
        }
        self.tryon_discard_forward(&mut j, &inst, &dxmod)
    }

    /// The discard's steps from where the journal stands (each checks existence: also the
    /// recovery). Nothing is deleted before every file of the runs is in the archive folder.
    pub(crate) fn tryon_discard_forward(self: &Arc<Self>, j: &mut Journal, inst: &Arc<Instance>, dxmod: &Path) -> AppResult<TryOnResult> {
        let mut d = j.discard.clone().ok_or_else(|| AppError::new("Примерка повреждена: нет записи выбрасывания."))?;
        let archived = PathBuf::from(&d.archived);
        // 1. The try-on profile with its saves.
        if !d.profile_moved {
            let profile = inst.profile_dir(TRY_ON_PROFILE);
            if profile.is_dir() {
                std::fs::create_dir_all(&archived).map_err(|e| io_err("папка replaced\\tryon", e))?;
                let to = crate::tools::install::free_dir(&archived.join("profile"));
                crate::timeline::store::durable_rename_dir(&profile, &to).map_err(|e| io_err("профиль примерки не убран", e))?;
            }
            d.profile_moved = true;
            j.discard = Some(d.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
        }
        self.tryon_cut("discard-profile")?;
        // 2. The runs' new and changed Overwrite files, and the run versions of restored files
        //    (after the Root sync of a crashed run). A file that can be neither moved nor copied
        //    stops the discard here: nothing is deleted, and it is finished later.
        if !d.files_moved {
            self.tryon_root_settled(inst)?;
            let failed = self.tryon_archive_files(j, &archived, &HashSet::new());
            if !failed.is_empty() {
                j.message = format!(
                    "Выбрасывание «{}» не закончено: {} не удалось перенести в {} ({}). Ничего не удалено. Закройте программы, \
                     которые могут держать эти файлы, и нажмите «Выбросить» ещё раз — или DXMod закончит при следующем открытии \
                     сборки.",
                    j.title,
                    crate::ru::count(failed.len(), ["файл", "файла", "файлов"]),
                    archived.display(),
                    crate::hunt::guard::names(&failed)
                );
                self.tryon_save(&inst.dir, dxmod, j)?;
                self.tryon_emit(&self.tryon_state(inst, dxmod, j));
                return Err(AppError::new(j.message.clone()));
            }
            d.files_moved = true;
            j.discard = Some(d.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
        }
        self.tryon_cut("discard-files")?;
        // 3. DXMod's copies.
        if !d.staging_removed {
            self.tryon_remove_work(inst, dxmod, j).map_err(|e| io_err("копии примерки не удалены", e))?;
            d.staging_removed = true;
            j.discard = Some(d.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
        }
        // 4. The note.
        if !d.timeline {
            let rel = archived.strip_prefix(&inst.dir).map(|p| p.display().to_string()).unwrap_or(d.archived.clone());
            let ev = self.timeline_note_event_of(
                inst,
                &j.real_profile,
                crate::api::TimelineEventKind::TryOn,
                &format!("Примерка: «{}» выброшен", j.title),
                Some(format!(
                    "{}, {}, вылетов: {}; сохранения — в {rel}",
                    super::runs_text(j.runs.len()),
                    super::minutes_text(j.played_ms()),
                    j.crashes()
                )),
            );
            d.event_id = ev.map(|e| e.id);
            d.timeline = true;
            j.discard = Some(d.clone());
            self.tryon_save(&inst.dir, dxmod, j)?;
        }
        j.phase = JPhase::Done;
        let mut message = format!("Профиль «{}» не менялся и не изменится.", j.real_profile);
        if archived.join("profile").is_dir() {
            message.push_str(&format!(
                " Сохранения примерки DXMod не переносит: в них записаны скрипты и данные мода, и без него такие сохранения могут \
                 сломаться. Они остаются в {} — на всякий случай.",
                d.archived
            ));
        }
        if archived.join("overwrite-new").is_dir() || archived.join("changed").is_dir() {
            message.push_str(&format!(" Файлы, которые создала или изменила игра, — там же, в {}.", d.archived));
        }
        if j.archive.is_some() {
            message.push_str(" Распакованные файлы удалены; архив остаётся в Загрузках.");
        }
        j.message = message.clone();
        let item = j.history_item(Decision::Discarded, Some(d.archived.clone()));
        self.tryon_finish(&inst.dir, dxmod, j, item);
        let last = LastTryOn::Decided { title: j.title.clone(), kept: false, summary: message.clone() };
        *lock(&self.tryon.last) = Some(last.clone());
        let state = idle_state(Some(last));
        self.tryon_emit(&state);
        self.events.mods_changed();
        self.log(&format!("tryon: «{}» discarded into {}", j.title, d.archived));
        Ok(TryOnResult { ok: true, message, event_id: d.event_id.clone(), archived: Some(d.archived.clone()), state, install: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Part 4: an update keep's replace is done only when the mod's folder is there and is another
    /// one; a missing folder is no replace (the keep may be tried again).
    #[test]
    fn an_update_replace_is_done_only_when_another_folder_is_there() {
        let base = std::env::temp_dir().join(format!("dxmod-update-replaced-{}", std::process::id()));
        let dir = base.join("Mod");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&dir).unwrap();
        let from = folder_ms(&dir);
        assert!(from.is_some());
        assert!(!update_replaced(&dir, from), "the same folder");
        assert!(!update_replaced(&dir, None), "nothing saved before it");
        std::fs::remove_dir(&dir).unwrap();
        assert!(!update_replaced(&dir, from), "a missing folder is no replace done");
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(update_replaced(&dir, from), "another folder there");
        assert!(update_replaced(&dir, Some(NO_FOLDER)), "there was none: any folder counts");
        std::fs::remove_dir(&dir).unwrap();
        assert!(!update_replaced(&dir, Some(NO_FOLDER)), "still none");
        assert!(folder_lost_text("x").starts_with("Папка мода пропала во время замены (x) — прежняя версия в dxmod\\replaced"));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The keep's folder name follows the installer: names that would leave `mods\` or nest in
    /// it, drive paths, device names are refused; a trailing dot or space is trimmed.
    #[test]
    fn keep_names_never_leave_the_mods_folder() {
        for bad in [r"AE\SE", r"..\X", r"C:\X", "CON", "nul", "COM1", "lpt9", "a/b", "..", " . ", "Mod_separator", "overwrite", ".dxmod-tryon"] {
            assert!(check_mod_name(bad).is_err(), "{bad:?} must be refused");
        }
        assert_eq!(check_mod_name("Fresh Screens. ").as_deref(), Ok("Fresh Screens"));
        assert_eq!(check_mod_name("  Мод  Икс ").as_deref(), Ok("Мод Икс"));
        let e = check_mod_name(r"AE\SE").unwrap_err();
        assert!(e.contains("символ «\\»"), "{e}");
    }

    /// A copy to another volume goes through a temporary file: the target is complete or absent.
    #[test]
    fn archive_moves_merge_and_never_leave_half_a_file() {
        let base = std::env::temp_dir().join(format!("dxmod-tryon-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let from = base.join(r"work\changed");
        std::fs::create_dir_all(from.join("run-1")).unwrap();
        std::fs::write(from.join(r"run-1\a.json"), "a").unwrap();
        std::fs::write(from.join(r"run-1\b.json"), "b").unwrap();
        let to = base.join(r"archived\changed");
        // A previous attempt archived `a` already: merged, `a` kept as it is.
        std::fs::create_dir_all(to.join("run-1")).unwrap();
        std::fs::write(to.join(r"run-1\a.json"), "a archived").unwrap();
        assert!(move_tree(&from, &to).is_empty());
        assert_eq!(std::fs::read_to_string(to.join(r"run-1\a.json")).unwrap(), "a archived");
        assert_eq!(std::fs::read_to_string(to.join(r"run-1\b.json")).unwrap(), "b");
        assert!(!to.join(r"run-1\b.json.dxmod-tmp").exists());
        // A free target: one rename.
        let f2 = base.join("x");
        std::fs::create_dir_all(f2.join("d")).unwrap();
        std::fs::write(f2.join(r"d\c.ini"), "c").unwrap();
        assert!(move_tree(&f2, &base.join("y")).is_empty());
        assert!(!f2.exists() && base.join(r"y\d\c.ini").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }
}
