//! MCM copies (owner's decision «Копия + поиск», design note §8): for a menu that shows `$keys`
//! (no `_RUSSIAN.txt`, an English `.txt`, an active plugin of the same name) DXMod writes
//! `Interface\Translations\<base>_RUSSIAN.txt` = the English file's text as UTF-16 LE with a BOM
//! into ONE DXMod-made mod, «DXMod - MCM на английском (вместо $ключей)», placed at the LOWEST
//! priority so that any real translation installed later wins. The original mods' files are never
//! touched.
//!
//! Both writes are clicks (the click is the consent), refuse while MO2, the game or a modding
//! tool runs (and while a launch, a restore, «Склад» or an extraction is busy), back up the
//! profile lists first and record one «Машина времени» event. `removeRussianMenus` deletes the
//! given copies from that mod; when none is left the mod leaves the list and its folder moves to
//! `<instance>\dxmod\replaced` (never deleted).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use doryx_core::ModKind;
use doryx_core::text::{eq_fold, fold_case};
use doryx_insight::ru_radar::{self as rr, RuRadarReport, mcm};

use super::collect;
use crate::api::{TaskOutcome, TimelineEventKind};
use crate::error::{AppError, AppResult};
use crate::install::InstallResult;
use crate::state::{Core, Session, lock};

/// Task id of a menu write.
pub const TASK_WRITE: &str = "ru-radar-menus";
const TRANSLATIONS: &str = r"Interface\Translations";

/// What the placement text says about translations inside archives.
pub const ARCHIVE_NOTE: &str = "Перевод внутри архива (BSA) копия перекроет — радар покажет его как скрытый копией DXMod.";

/// What `makeRussianMenus` (and `buildRussianNames`) did to a DXMod-made mod's list entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placed {
    /// Created or put into the list at the lowest priority.
    Inserted,
    /// Listed but disabled: enabled where it was.
    Reenabled,
    /// Listed and enabled already.
    Kept,
}

fn busy() -> AppError {
    AppError::new("DXMod уже меняет русские файлы MCM. Дождитесь окончания.")
}

/// The copies of `bases` in the copy mod's folder: (base, path).
fn copies_in(dir: &Path, bases: &[String]) -> Vec<(String, PathBuf)> {
    let Some(tr) = find_dir_ci(dir, TRANSLATIONS) else { return Vec::new() };
    let wanted: Vec<String> = bases.iter().map(|b| fold_case(b.trim()).into_owned()).filter(|b| !b.is_empty()).collect();
    let mut out = Vec::new();
    for e in std::fs::read_dir(&tr).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some((base, lang)) = mcm::menu_file(&name)
            && lang == "russian"
            && wanted.contains(&base)
            && e.path().is_file()
        {
            out.push((base, e.path()));
        }
    }
    out.sort();
    out
}

/// Where `removeRussianMenus` put the copies.
#[derive(Debug)]
enum Removed {
    /// Only these files, into this folder of `dxmod\replaced`.
    Files(PathBuf),
    /// The whole mod folder (the last copies in it).
    Mod(PathBuf),
    /// The folder could not be moved: the mod is disabled in place.
    Disabled,
}

/// Moves a file (a copy and a delete across volumes).
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    std::fs::remove_file(from)
}

/// A free `<instance>\dxmod\replaced\<mod> <YYYY-MM-DD_HH-MM-SS>` folder, else the same with
/// ` (2)`, ` (3)`… (not created): where a removed mod's folder or files are kept. The stamp is
/// the one every other writer into `dxmod\replaced` uses, so «Машина времени» finds a whole
/// folder there by its name ([`crate::timeline::restore::kept_stamp`]). Shared with «Убрать
/// перевод» and its rollback (stage C) and «Русские названия» (stage D).
pub(crate) fn aside_dir(dxmod: &Path, mod_name: &str) -> PathBuf {
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    crate::tools::install::free_dir(&dxmod.join(crate::install::REPLACED_DIR).join(format!("{mod_name} {stamp}")))
}

/// How a DXMod-made mod at the lowest priority stands in the list now: listed and enabled
/// (`Kept`), listed but disabled (`Reenabled` will enable it), not listed (`Inserted`).
pub(crate) fn placement_of(s: &Session, name: &str) -> Placed {
    match s.profile.mods.iter().find(|m| eq_fold(&m.name, name) && m.in_modlist) {
        Some(m) if m.enabled => Placed::Kept,
        Some(_) => Placed::Reenabled,
        None => Placed::Inserted,
    }
}

/// Puts a DXMod-made mod (folder `dir`) into the list at the LOWEST priority — the first real
/// mod line, before any separator too (the last line of `modlist.txt`) — or enables it where it
/// is when it is listed; the generation is bumped either way, so the index sees its new files.
pub(crate) fn place_lowest(s: &mut Session, name: &str, dir: &Path) -> AppResult<Placed> {
    let mut mods = s.profile.mods.clone();
    let placed = match mods.iter().position(|m| eq_fold(&m.name, name) && m.in_modlist) {
        Some(i) if mods[i].enabled => Placed::Kept,
        Some(i) => {
            mods[i].enabled = true;
            Placed::Reenabled
        }
        None => {
            mods.retain(|m| !eq_fold(&m.name, name));
            let at = mods.iter().position(|m| m.kind != ModKind::Backup).unwrap_or(0);
            mods.insert(at, crate::tryon::place::entry_of(name, dir, at as u32));
            for (i, m) in mods.iter_mut().enumerate() {
                m.priority = i as u32;
            }
            Placed::Inserted
        }
    };
    if placed != Placed::Kept {
        s.instance.write_modlist(&s.profile.name, &mods)?;
        s.profile = s.instance.load_profile(Some(&s.profile.name))?;
        s.generation += 1;
        s.rebuild_plugins();
        s.ids.assign(name);
        s.quick.insert(fold_case(name).into_owned(), crate::install::quick_info(dir));
        s.sizes_done = false;
    } else {
        // Same list, new files: the index must see them.
        s.generation += 1;
    }
    Ok(placed)
}

/// Text files left in the copy mod's translations folder.
fn txt_left(dir: &Path) -> usize {
    let Some(tr) = find_dir_ci(dir, TRANSLATIONS) else { return 0 };
    std::fs::read_dir(tr)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file() && e.file_name().to_string_lossy().to_lowercase().ends_with(".txt"))
        .count()
}

/// `rel` under `root` matching folder names case-insensitively.
fn find_dir_ci(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut cur = root.to_path_buf();
    for part in rel.split('\\') {
        let direct = cur.join(part);
        cur = if direct.is_dir() {
            direct
        } else {
            std::fs::read_dir(&cur).ok()?.flatten().find(|e| e.path().is_dir() && e.file_name().to_string_lossy().eq_ignore_ascii_case(part))?.path()
        };
    }
    Some(cur)
}

impl Core {
    /// Why the copies cannot be written now (Russian); `None` when they can.
    pub(crate) fn ru_write_refusal(&self) -> Option<String> {
        self.ru_refusal("русские файлы MCM в нём DXMod не делает")
    }

    /// Why the radar's writes are refused now; `service`: what DXMod does not do in a service
    /// profile («русские файлы MCM в нём DXMod не делает», «переводы в нём DXMod не ставит…»).
    pub(crate) fn ru_refusal(&self, service: &str) -> Option<String> {
        self.build_write_refusal(service)
    }

    /// `makeRussianMenus`: Russian copies of the English files of `bases` (only menus that show
    /// `$keys`) into the copy mod at the lowest priority.
    pub fn make_russian_menus(self: &Arc<Self>, bases: &[String]) -> AppResult<InstallResult> {
        self.wait_ready();
        let mut op = self.timeline_op(TimelineEventKind::Install);
        if let Some(r) = self.ru_write_refusal() {
            op.discard();
            return Err(AppError::new(r));
        }
        let _one = match self.ru_radar.write_lock.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                op.discard();
                return Err(busy());
            }
        };
        let (session, job) = self.ru_job(Duration::from_secs(30))?;
        let copy_dir = self.with_session(|s| Ok(s.instance.paths.mods.join(rr::COPY_MOD)))?;
        let arch = collect::ArchiveFiles::read(&job, &self.vdata.bsa_cache);
        let (sources, english) = collect::copy_sources(&job, &arch, &copy_dir);
        let plan = rr::copy_plan(&sources, bases, job.copy_mod.is_some() || copy_dir.is_dir());
        if plan.items.is_empty() {
            op.discard();
            let why: Vec<String> = plan.skipped.iter().take(5).map(|s| format!("{} — {}", s.base, s.reason)).collect();
            return Err(AppError::new(if why.is_empty() {
                "Нечего делать: не выбрано ни одного меню.".to_string()
            } else {
                format!("Нечего делать: {}.", why.join("; "))
            }));
        }
        let task = self.events.task_with_outcome(TASK_WRITE, "Русификатор: русские файлы MCM из английских", TaskOutcome::Failed);
        // The English texts, read before the lists are taken.
        let mut files: Vec<(String, String, Vec<u8>)> = Vec::with_capacity(plan.items.len());
        for it in &plan.items {
            let f = english.get(&it.base).ok_or_else(|| AppError::new(format!("Английский файл меню «{}» пропал — повторите.", it.base)))?;
            let data = collect::read_found(f, &arch, doryx_insight::mcm_helper::MAX_TRANSLATION_BYTES as u64)
                .map_err(|e| AppError::new(format!("Не удалось прочитать английский файл меню «{}»: {e}", it.base)))?;
            files.push((it.base.clone(), it.to.clone(), mcm::russian_copy(&data)));
        }
        drop(arch);
        let guard = self.begin_list_write()?;
        let (backup, placed, written, kept) = self.with_session_mut(|s| {
            if s.id != session {
                return Err(AppError::new("Профиль сменился — откройте радар заново."));
            }
            s.instance.ensure_mo2_not_running()?;
            let backup = self.backup_profile_strict(s, crate::backup::reason::INSTALL)?;
            let dir = s.instance.paths.mods.join(rr::COPY_MOD);
            std::fs::create_dir_all(&dir).map_err(|e| AppError::new(format!("Не удалось создать мод {}: {e}", dir.display())))?;
            let meta = dir.join("meta.ini");
            if !meta.exists() {
                doryx_core::fsutil::atomic_write(&meta, crate::tools::overwrites::empty_mod_meta_ini().as_bytes())?;
            }
            // A file already in the copy mod is never overwritten: the same copy stays as it is, a
            // different one (a hand edit made after the plan) is kept and reported.
            let (mut written, mut kept) = (Vec::new(), Vec::new());
            for (base, rel, data) in &files {
                match collect::copy_file_in(&dir, base) {
                    Some(existing) if std::fs::read(&existing).is_ok_and(|old| old == *data) => written.push(base.clone()),
                    Some(_) => kept.push(base.clone()),
                    None => {
                        let to = dir.join(rel);
                        if let Some(p) = to.parent() {
                            std::fs::create_dir_all(p).map_err(|e| AppError::new(format!("Не удалось создать папку {}: {e}", p.display())))?;
                        }
                        doryx_core::fsutil::atomic_write(&to, data)?;
                        written.push(base.clone());
                    }
                }
            }
            let placed = place_lowest(s, rr::COPY_MOD, &dir)?;
            Ok((backup, placed, written, kept))
        })?;
        drop(guard);
        let n = written.len();
        op.always();
        op.set_title(format!(
            "MCM: {} на английском вместо $ключей",
            rr::text::count(n as u64, ["меню", "меню", "меню"])
        ));
        op.set_detail(Some(format!(
            "В мод «{}»: {}",
            rr::COPY_MOD,
            plan.items
                .iter()
                .filter(|i| written.contains(&i.base))
                .map(|i| i.to.rsplit('\\').next().unwrap_or(&i.to).to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )));
        drop(op);
        self.log(&format!("ru-radar: {n} MCM copies into «{}» ({placed:?}; kept as they were: {kept:?})", rr::COPY_MOD));
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_list_changed();
        if let Ok((inst, profile)) = self.with_session(|s| Ok((s.instance.dir.clone(), s.profile.name.clone()))) {
            self.sort_note_installed(&inst, &profile, &[rr::COPY_MOD.to_string()], &[]);
        }
        // The radar reruns on the new index.
        lock(&self.ru_radar.st).wanted = true;
        task.set_outcome(Some(TaskOutcome::Done));
        task.set_final_detail(Some(format!("Готово: {}", rr::text::count(n as u64, ["меню", "меню", "меню"]))));
        Ok(InstallResult {
            mod_name: rr::COPY_MOD.to_string(),
            files: n,
            plugins: Vec::new(),
            placement: Some(format!(
                "{} {ARCHIVE_NOTE}{}",
                match placed {
                    Placed::Inserted => {
                        "В самом начале списка (самый низкий приоритет): перевод обычными файлами, установленный позже, будет выше и победит."
                    }
                    Placed::Reenabled => "Мод включён на прежнем месте в списке.",
                    Placed::Kept => "Мод уже был в списке — его место не менялось.",
                },
                if kept.is_empty() { String::new() } else { format!(" Не тронуты файлы, изменённые вручную: {}.", kept.join(", ")) }
            )),
            backup: Some(backup.display().to_string()),
            section: None,
            section_created: false,
            requirements: Vec::new(),
            card: None,
            nexus_mod_id: None,
            plugin_renames: Vec::new(),
            update_batch: None,
        })
    }

    /// `removeRussianMenus`: moves these copies out of the copy mod into
    /// `<instance>\dxmod\replaced\<copy mod> <time>\Interface\Translations` (a hand edit is never
    /// lost); the last ones take the mod out of the list and move its whole folder there. Returns
    /// the report after a rescan.
    pub fn remove_russian_menus(self: &Arc<Self>, bases: &[String]) -> AppResult<RuRadarReport> {
        self.wait_ready();
        let mut op = self.timeline_op(TimelineEventKind::Uninstall);
        if let Some(r) = self.ru_write_refusal() {
            op.discard();
            return Err(AppError::new(r));
        }
        let _one = match self.ru_radar.write_lock.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                op.discard();
                return Err(busy());
            }
        };
        let (dir, dxmod) = self.with_session(|s| Ok((s.instance.paths.mods.join(rr::COPY_MOD), crate::recovery::instance_data_dir(&s.instance))))?;
        if !dir.is_dir() {
            op.discard();
            return Err(AppError::new(format!("Мода «{}» нет — убирать нечего.", rr::COPY_MOD)));
        }
        let copies = copies_in(&dir, bases);
        if copies.is_empty() {
            op.discard();
            return Err(AppError::new(format!("В моде «{}» нет таких копий.", rr::COPY_MOD)));
        }
        let task = self.events.task_with_outcome(TASK_WRITE, "Русификатор: убираю копии MCM", TaskOutcome::Failed);
        let guard = self.begin_list_write()?;
        let moved = self.with_session_mut(|s| {
            s.instance.ensure_mo2_not_running()?;
            self.backup_profile_strict(s, crate::backup::reason::INSTALL)?;
            let aside = aside_dir(&dxmod, rr::COPY_MOD);
            if txt_left(&dir) > copies.len() {
                // Other copies stay: only these files leave, into dxmod\replaced.
                let to = aside.join(TRANSLATIONS);
                std::fs::create_dir_all(&to).map_err(|e| AppError::new(format!("Не удалось создать папку {}: {e}", to.display())))?;
                for (_, p) in &copies {
                    let target = to.join(p.file_name().unwrap_or_default());
                    move_file(p, &target).map_err(|e| AppError::new(format!("Не удалось перенести {} в {}: {e}", p.display(), to.display())))?;
                }
                s.generation += 1;
                return Ok(Removed::Files(aside));
            }
            // The last copies: the mod leaves the list, its whole folder (these files in it) goes
            // to dxmod\replaced.
            let mut mods = s.profile.mods.clone();
            let moved = match aside.parent().map(std::fs::create_dir_all).transpose().and_then(|_| std::fs::rename(&dir, &aside)) {
                Ok(()) => {
                    mods.retain(|m| !eq_fold(&m.name, rr::COPY_MOD));
                    Removed::Mod(aside)
                }
                Err(e) => {
                    // Another volume: the files stay where they are; the mod is only disabled.
                    self.log(&format!("ru-radar: copy mod not moved ({e}): disabled in place"));
                    if let Some(m) = mods.iter_mut().find(|m| eq_fold(&m.name, rr::COPY_MOD)) {
                        m.enabled = false;
                    }
                    Removed::Disabled
                }
            };
            for (i, m) in mods.iter_mut().enumerate() {
                m.priority = i as u32;
            }
            s.instance.write_modlist(&s.profile.name, &mods)?;
            s.profile = s.instance.load_profile(Some(&s.profile.name))?;
            s.generation += 1;
            s.rebuild_plugins();
            s.sizes_done = false;
            Ok(moved)
        })?;
        drop(guard);
        let n = copies.len();
        op.always();
        op.set_title(format!("MCM: убраны копии DXMod ({})", rr::text::count(n as u64, ["меню", "меню", "меню"])));
        op.set_detail(Some(match &moved {
            Removed::Mod(p) => format!("Копий не осталось: мод «{}» убран из списка и перенесён в {}", rr::COPY_MOD, p.display()),
            Removed::Disabled => format!("Копий не осталось: мод «{}» выключен", rr::COPY_MOD),
            Removed::Files(p) => format!(
                "{} — файлы перенесены в {}",
                copies.iter().map(|(b, _)| b.clone()).collect::<Vec<_>>().join(", "),
                p.join(TRANSLATIONS).display()
            ),
        }));
        drop(op);
        self.log(&format!("ru-radar: {n} MCM copies removed (mod moved: {moved:?})"));
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_list_changed();
        task.set_outcome(Some(TaskOutcome::Done));
        drop(task);
        // The report of the new index (walks come from the cache).
        lock(&self.ru_radar.st).wanted = true;
        self.wait_background(Duration::from_secs(120));
        self.ru_scan_now()
    }
}
