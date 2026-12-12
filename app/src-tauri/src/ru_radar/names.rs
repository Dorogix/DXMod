//! «Русификатор», stage D «Русские названия» through Dynamic String Distributor (design note §12,
//! the owner's decision of 22.11.2026). The pure part is `doryx_insight::ru_radar::dsd`; the scan
//! ([`super::collect`]) feeds the other mods' DSD files into the final-name pass and fills
//! `report.names`.
//!
//! - `planRussianNames(excluded)` — read-only: the regressions of the last scan when it belongs to
//!   the current conflict index (else a scan now), the plugins unticked in `excluded`.
//! - `buildRussianNames(excluded)` — the click is the consent. A fresh scan, the same plan; refused
//!   when it is blocked or while MO2, the game or a tool runs. Creates or rewrites ONE DXMod-made
//!   mod «DXMod - Русские названия (DSD)»: `SKSE\Plugins\DynamicStringDistributor\<winning
//!   plugin>\DXMod - Русские названия.json` for every included winning plugin. The new files are
//!   written into a temporary folder inside the mod, then the `DynamicStringDistributor` tree is
//!   swapped: folders of unticked plugins (and of regressions that are gone) disappear; files
//!   DXMod did not write are moved back into the new tree as they were (never changed or
//!   deleted). The mod is placed like the MCM copy mod (the lowest priority, MO2's empty
//!   `meta.ini`; enabled where it is when listed); the lists are backed up when the list changes.
//!   `excluded` and `builtAt` are kept per profile in `<dxmod-data>\ru-radar\names.json`; one
//!   «Машина времени» event «Русские названия: N записей»; the index and the radar are refreshed.
//! - `removeRussianNames()` — the mod leaves the list, its folder moves to
//!   `<instance>\dxmod\replaced\<mod> <time>` (never deleted; disabled in place when it cannot
//!   move); one event «Русские названия убраны»; returns the report after a rescan.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use doryx_core::text::{eq_fold, fold_case};
use doryx_insight::ru_radar::dsd::{self, NAMES_FILE, NAMES_MOD};
use doryx_insight::ru_radar::names::RegressionRecord;
use doryx_insight::ru_radar::{self as rr, RuNamesPlan, RuRadarReport};
use serde::{Deserialize, Serialize};

use super::collect::find_rel_ci;
use super::hidden_key;
use super::write::{Placed, aside_dir, place_lowest, placement_of};
use crate::api::{TaskOutcome, TimelineEventKind};
use crate::error::{AppError, AppResult};
use crate::install::InstallResult;
use crate::state::{Core, lock};

/// Task id of a build / a removal.
pub const TASK_NAMES: &str = "ru-names";
/// The temporary folders of a rewrite, inside the mod.
const TMP_NEW: &str = ".dxmod-names-new";
const TMP_OLD: &str = ".dxmod-names-old";
/// DSD's folder under `SKSE\Plugins`.
const DSD_FOLDER: &str = "DynamicStringDistributor";

// ------------------------------------------------------------------------------ names.json

/// One profile's «Русские названия» (`<dxmod-data>\ru-radar\names.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NamesRecord {
    /// The winning plugins the owner unticked, as written.
    #[serde(default)]
    pub excluded: Vec<String>,
    /// ISO of the last build.
    #[serde(default)]
    pub built_at: Option<String>,
}

/// «instance|profile» (folded) → the profile's record.
pub type NamesAll = BTreeMap<String, NamesRecord>;

fn names_file(data_dir: &Path) -> PathBuf {
    data_dir.join("ru-radar").join("names.json")
}

/// Every profile's record (an unreadable file reads as none).
pub fn read_names_all(data_dir: &Path) -> NamesAll {
    std::fs::read(names_file(data_dir)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

fn write_names_all(data_dir: &Path, all: &NamesAll) -> AppResult<()> {
    let file = names_file(data_dir);
    let fail = |e: String| AppError::new(format!("Не удалось сохранить настройки «Русских названий»: {e}"));
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| fail(e.to_string()))?;
    }
    let data = serde_json::to_vec_pretty(all).unwrap_or_default();
    doryx_core::fsutil::atomic_write(&file, &data).map_err(|e| fail(e.to_string()))
}

/// The record of one profile.
pub fn names_record(data_dir: &Path, inst: &Path, profile: &str) -> NamesRecord {
    read_names_all(data_dir).remove(&hidden_key(inst, profile)).unwrap_or_default()
}

// ------------------------------------------------------------------------------ the tree

/// What a rewrite of the `DynamicStringDistributor` tree did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TreeWrite {
    /// Files DXMod wrote.
    pub written: usize,
    /// Folders of DXMod's earlier files that are gone now (unticked plugins, regressions gone).
    pub removed: usize,
    /// Files DXMod did not write, moved back into the new tree as they were.
    pub kept: usize,
    /// Of them, files that could not be moved back, and the folder they stay in.
    pub stranded: Option<(usize, PathBuf)>,
}

/// `dir\name` matched case-insensitively, else `dir\name` (not created).
fn child_ci(dir: &Path, name: &str) -> PathBuf {
    find_rel_ci(dir, name).unwrap_or_else(|| dir.join(name))
}

/// A file of the tree DXMod wrote: `<folder>\DXMod - Русские названия.json` (depth 2).
fn is_ours(rel: &Path) -> bool {
    let parts: Vec<_> = rel.components().collect();
    parts.len() == 2 && eq_fold(&rel.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), NAMES_FILE)
}

/// Every file under `root`, relative.
fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_path_buf());
            }
        }
    }
    out.sort();
    out
}

/// Writes DXMod's files (`(winning plugin, JSON)`) as the whole set of its files in
/// `<mod>\SKSE\Plugins\DynamicStringDistributor`: into `<mod>\.dxmod-names-new` first, then the
/// old tree goes aside (`<mod>\.dxmod-names-old`), the new one takes its place, and every file
/// DXMod did not write moves back to where it was. The old tree is deleted only when nothing but
/// DXMod's own files is left in it. A failure before the swap leaves the old tree as it was.
pub fn write_tree(mod_dir: &Path, files: &[(String, Vec<u8>)]) -> AppResult<TreeWrite> {
    let io = |what: &str, p: &Path, e: std::io::Error| AppError::new(format!("{what} {}: {e}", p.display()));
    let skse = child_ci(mod_dir, "SKSE");
    let plugins = child_ci(&skse, "Plugins");
    std::fs::create_dir_all(&plugins).map_err(|e| io("Не удалось создать папку", &plugins, e))?;
    let tree = child_ci(&plugins, DSD_FOLDER);
    // The new files (a leftover of a failed rewrite only ever holds DXMod's files).
    let tmp = mod_dir.join(TMP_NEW);
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp).map_err(|e| io("Не удалось очистить временную папку", &tmp, e))?;
    }
    let cleanup = |e: AppError| {
        let _ = std::fs::remove_dir_all(&tmp);
        e
    };
    // Made even when nothing is written: a clearing rebuild swaps in an empty tree.
    std::fs::create_dir_all(&tmp).map_err(|e| cleanup(io("Не удалось создать папку", &tmp, e)))?;
    for (folder, data) in files {
        let d = tmp.join(folder);
        std::fs::create_dir_all(&d).map_err(|e| cleanup(io("Не удалось создать папку", &d, e)))?;
        let f = d.join(NAMES_FILE);
        std::fs::write(&f, data).map_err(|e| cleanup(io("Не удалось записать", &f, e)))?;
    }
    let mut out = TreeWrite { written: files.len(), ..TreeWrite::default() };
    let new_folders: HashSet<String> = files.iter().map(|(f, _)| fold_case(f).into_owned()).collect();
    let (old_files, foreign): (Vec<PathBuf>, Vec<PathBuf>) = if tree.is_dir() { files_under(&tree).into_iter().partition(|r| is_ours(r)) } else { (Vec::new(), Vec::new()) };
    out.removed = old_files
        .iter()
        .filter_map(|r| r.components().next().map(|c| fold_case(&c.as_os_str().to_string_lossy()).into_owned()))
        .filter(|f| !new_folders.contains(f))
        .collect::<HashSet<_>>()
        .len();
    // The swap.
    let old = if tree.is_dir() {
        let old = crate::tools::install::free_dir(&mod_dir.join(TMP_OLD));
        std::fs::rename(&tree, &old).map_err(|e| cleanup(io("Не удалось переименовать", &tree, e)))?;
        Some(old)
    } else {
        None
    };
    if let Err(e) = std::fs::rename(&tmp, &tree) {
        let err = io("Не удалось поставить новые файлы DSD в", &tree, e);
        if let Some(o) = &old
            && std::fs::rename(o, &tree).is_err()
        {
            // Neither the new tree nor the old one is in place: say where the old files are.
            return Err(cleanup(AppError::new(format!("{err}. Прежние файлы DSD остались в {} — верните папку на место вручную.", o.display()))));
        }
        return Err(cleanup(err));
    }
    let Some(old) = old else { return Ok(out) };
    // Files DXMod did not write go back where they were.
    let mut stranded = 0usize;
    for rel in &foreign {
        let (from, to) = (old.join(rel), tree.join(rel));
        let moved = !to.exists() && to.parent().is_none_or(|p| std::fs::create_dir_all(p).is_ok()) && std::fs::rename(&from, &to).is_ok();
        if moved {
            out.kept += 1;
        } else {
            stranded += 1;
        }
    }
    if stranded == 0 && files_under(&old).iter().all(|r| is_ours(r)) {
        let _ = std::fs::remove_dir_all(&old);
    } else {
        out.stranded = Some((stranded.max(1), old));
    }
    Ok(out)
}

// ------------------------------------------------------------------------------ commands

fn busy() -> AppError {
    AppError::new("DXMod уже меняет файлы русификатора. Дождитесь окончания.")
}

fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

fn placement_text(placed: Placed, tree: &TreeWrite) -> String {
    let mut s = match placed {
        Placed::Inserted => "В самом начале списка (самый низкий приоритет): файлы DSD ни с чем не пересекаются".to_string(),
        Placed::Reenabled => "Мод включён на прежнем месте в списке: файлы DSD ни с чем не пересекаются".to_string(),
        Placed::Kept => "Мод уже был в списке — его место не менялось".to_string(),
    };
    if tree.kept > 0 {
        s.push_str(&format!(". Чужие файлы в его папке DSD не тронуты: {}", tree.kept));
    }
    if let Some((n, dir)) = &tree.stranded {
        s.push_str(&format!(". Не удалось вернуть на место чужие файлы ({n}) — они в {}", dir.display()));
    }
    s
}

impl Core {
    /// Why «Русские названия» cannot be written now (Russian); `None` when they can.
    pub(crate) fn ru_names_refusal(&self) -> Option<String> {
        self.ru_refusal("русские названия в нём DXMod не делает")
    }

    /// The report and the regression records of the last scan when it belongs to the current
    /// conflict index (`fresh`: always a scan now).
    fn ru_names_scan(&self, fresh: bool) -> AppResult<(RuRadarReport, Arc<Vec<RegressionRecord>>)> {
        let (id, generation, index_fresh) = self.with_session(|s| Ok((s.id, s.index_generation, s.index.is_some() && s.index_generation == s.generation)))?;
        lock(&self.ru_radar.st).wanted = true;
        if !fresh && index_fresh {
            let st = lock(&self.ru_radar.st);
            if st.session == Some(id)
                && let (Some(r), Some(stats)) = (&st.report, &st.stats)
                && stats.generation == generation
            {
                let (mut r, records) = (r.clone(), stats.records.clone());
                drop(st);
                self.ru_merge(&mut r);
                return Ok((r, records));
            }
        }
        let r = self.ru_scan_now()?;
        let st = lock(&self.ru_radar.st);
        match &st.stats {
            Some(stats) if st.session == Some(id) => Ok((r, stats.records.clone())),
            _ => Err(AppError::new("Профиль сменился — откройте радар заново.")),
        }
    }

    /// The plan of these regressions (`refusal`: checked now unless `None` is wanted).
    fn ru_names_plan(&self, report: &RuRadarReport, records: &[RegressionRecord], excluded: &[String], refusal: Option<String>) -> AppResult<RuNamesPlan> {
        // «Exists» as the panel sees it: the mod is in the list (a leftover folder outside the list
        // is not read by the game; a build puts it back).
        let listed = self.with_session(|s| Ok(s.profile.find_mod(NAMES_MOD).is_some_and(|m| m.in_modlist)))?;
        let names = report.names.clone().unwrap_or_default();
        let mut plan = dsd::plan(&dsd::PlanIn {
            regressions: &report.regressions,
            records,
            excluded,
            own_entries: names.entries,
            dsd: names.dsd,
            exists: listed,
            refusal,
        });
        // A game that is not in Russian: nothing to compare (the radar says why).
        if let Some(n) = &report.notice
            && plan.blocked.as_deref() != Some(dsd::NEED_DSD)
        {
            plan.blocked = Some(n.clone());
        }
        Ok(plan)
    }

    /// `planRussianNames`: read-only.
    pub fn plan_russian_names(&self, excluded: &[String]) -> AppResult<RuNamesPlan> {
        self.wait_ready();
        let (report, records) = self.ru_names_scan(false)?;
        self.ru_names_plan(&report, &records, excluded, self.ru_names_refusal())
    }

    /// `buildRussianNames`: see the module docs.
    pub fn build_russian_names(self: &Arc<Self>, excluded: &[String]) -> AppResult<InstallResult> {
        self.wait_ready();
        let mut op = self.timeline_op(TimelineEventKind::Install);
        if let Some(r) = self.ru_names_refusal() {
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
        let excluded = dsd::clean_excluded(excluded);
        // What is written comes from a scan made now.
        let (report, records) = match self.ru_names_scan(true) {
            Ok(x) => x,
            Err(e) => {
                op.discard();
                return Err(e);
            }
        };
        let plan = self.ru_names_plan(&report, &records, &excluded, None)?;
        if let Some(b) = plan.blocked {
            op.discard();
            return Err(AppError::new(b));
        }
        // The scan took a while: the game or a tool may have started meanwhile.
        if let Some(r) = self.ru_names_refusal() {
            op.discard();
            return Err(AppError::new(r));
        }
        let want = dsd::wanted(&records, &excluded);
        let files: Vec<(String, Vec<u8>)> = want.files.values().map(|f| (f.folder.clone(), dsd::write_file(&f.entries))).collect();
        let entries = want.entries();
        let (session, inst, profile) = self.with_session(|s| Ok((s.id, s.instance.dir.clone(), s.profile.name.clone())))?;
        let task = self.events.task_with_outcome(TASK_NAMES, "Русификатор: русские названия через DSD", TaskOutcome::Failed);
        let guard = self.begin_list_write()?;
        let (backup, placed, tree) = self.with_session_mut(|s| {
            if s.id != session {
                return Err(AppError::new("Профиль сменился — откройте радар заново."));
            }
            s.instance.ensure_mo2_not_running()?;
            let dir = s.profile.find_mod(NAMES_MOD).and_then(|m| m.path.clone()).unwrap_or_else(|| s.instance.paths.mods.join(NAMES_MOD));
            let placed = placement_of(s, NAMES_MOD);
            // The lists are backed up when they change (the mod is created, put back or enabled).
            let backup = if placed == Placed::Kept { None } else { Some(self.backup_profile_strict(s, crate::backup::reason::INSTALL)?) };
            std::fs::create_dir_all(&dir).map_err(|e| AppError::new(format!("Не удалось создать мод {}: {e}", dir.display())))?;
            let meta = dir.join("meta.ini");
            if !meta.exists() {
                doryx_core::fsutil::atomic_write(&meta, crate::tools::overwrites::empty_mod_meta_ini().as_bytes())?;
            }
            let tree = write_tree(&dir, &files)?;
            // A rebuild that leaves the lists as they are (or a clearing one) is in the history too.
            self.timeline_note(s, crate::backup::reason::INSTALL);
            let placed = place_lowest(s, NAMES_MOD, &dir)?;
            Ok((backup, placed, tree))
        })?;
        drop(guard);
        let mut all = read_names_all(&self.paths.data_dir);
        all.insert(hidden_key(&inst, &profile), NamesRecord { excluded: excluded.clone(), built_at: Some(now_iso()) });
        if let Err(e) = write_names_all(&self.paths.data_dir, &all) {
            self.log(&format!("ru-names: {e}"));
        }
        let placement = placement_text(placed, &tree);
        let shown: Vec<&str> = want.files.values().take(10).map(|f| f.folder.as_str()).collect();
        op.always();
        if files.is_empty() {
            // A clearing rebuild: nothing left to bring back.
            op.set_title("Русские названия: файлы очищены".to_string());
            op.set_detail(Some(format!("В моде «{NAMES_MOD}» не осталось записей DSD")));
        } else {
            op.set_title(dsd::event_title(entries));
            op.set_detail(Some(format!(
                "В мод «{NAMES_MOD}»: {} для {}{}",
                rr::text::count(files.len() as u64, ["файл", "файла", "файлов"]),
                shown.join(", "),
                if want.files.len() > shown.len() { format!(" и ещё {}", want.files.len() - shown.len()) } else { String::new() }
            )));
        }
        drop(op);
        self.log(&format!(
            "ru-names: {entries} entries in {} files into «{NAMES_MOD}» ({placed:?}; removed folders {}, kept foreign files {}, stranded {:?}; unticked {excluded:?})",
            files.len(),
            tree.removed,
            tree.kept,
            tree.stranded
        ));
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_list_changed();
        if placed == Placed::Inserted {
            self.sort_note_installed(&inst, &profile, &[NAMES_MOD.to_string()], &[]);
        }
        // The radar reruns on the new index.
        lock(&self.ru_radar.st).wanted = true;
        task.set_outcome(Some(TaskOutcome::Done));
        task.set_final_detail(Some(format!("Готово: {}", rr::text::count(u64::from(entries), ["запись", "записи", "записей"]))));
        Ok(InstallResult {
            mod_name: NAMES_MOD.to_string(),
            files: files.len(),
            plugins: Vec::new(),
            placement: Some(placement),
            backup: backup.map(|b| b.display().to_string()),
            section: None,
            section_created: false,
            requirements: Vec::new(),
            card: None,
            nexus_mod_id: None,
            plugin_renames: Vec::new(),
            update_batch: None,
        })
    }

    /// `removeRussianNames`: see the module docs. Returns the report after a rescan.
    pub fn remove_russian_names(self: &Arc<Self>) -> AppResult<RuRadarReport> {
        self.wait_ready();
        let mut op = self.timeline_op(TimelineEventKind::Uninstall);
        if let Some(r) = self.ru_names_refusal() {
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
        let (dir, listed, dxmod, inst, profile) = self.with_session(|s| {
            let m = s.profile.find_mod(NAMES_MOD);
            Ok((
                m.and_then(|m| m.path.clone()).unwrap_or_else(|| s.instance.paths.mods.join(NAMES_MOD)),
                m.is_some_and(|m| m.in_modlist),
                crate::recovery::instance_data_dir(&s.instance),
                s.instance.dir.clone(),
                s.profile.name.clone(),
            ))
        })?;
        if !dir.is_dir() && !listed {
            op.discard();
            return Err(AppError::new(format!("Мода «{NAMES_MOD}» нет — убирать нечего.")));
        }
        let task = self.events.task_with_outcome(TASK_NAMES, "Русификатор: убираю русские названия", TaskOutcome::Failed);
        let guard = self.begin_list_write()?;
        let moved = self.with_session_mut(|s| {
            s.instance.ensure_mo2_not_running()?;
            self.backup_profile_strict(s, crate::backup::reason::INSTALL)?;
            let mut mods = s.profile.mods.clone();
            let aside = aside_dir(&dxmod, NAMES_MOD);
            let moved = if dir.is_dir() {
                match aside.parent().map(std::fs::create_dir_all).transpose().and_then(|_| std::fs::rename(&dir, &aside)) {
                    Ok(()) => {
                        mods.retain(|m| !eq_fold(&m.name, NAMES_MOD));
                        Some(aside)
                    }
                    Err(e) => {
                        // Another volume: the files stay; the mod is only disabled.
                        self.log(&format!("ru-names: «{NAMES_MOD}» not moved ({e}): disabled in place"));
                        if let Some(m) = mods.iter_mut().find(|m| eq_fold(&m.name, NAMES_MOD)) {
                            m.enabled = false;
                        }
                        None
                    }
                }
            } else {
                mods.retain(|m| !eq_fold(&m.name, NAMES_MOD));
                None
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
        // The owner's unticked plugins stay for the next build; the build time goes.
        let mut all = read_names_all(&self.paths.data_dir);
        let key = hidden_key(&inst, &profile);
        if let Some(rec) = all.get_mut(&key) {
            rec.built_at = None;
            if rec.excluded.is_empty() {
                all.remove(&key);
            }
            if let Err(e) = write_names_all(&self.paths.data_dir, &all) {
                self.log(&format!("ru-names: {e}"));
            }
        }
        op.always();
        op.set_title("Русские названия убраны".to_string());
        op.set_detail(Some(match &moved {
            Some(p) => format!("Мод «{NAMES_MOD}» убран из списка и перенесён в {}", p.display()),
            None => format!("Мод «{NAMES_MOD}» выключен"),
        }));
        drop(op);
        self.log(&format!("ru-names: «{NAMES_MOD}» removed (moved: {moved:?})"));
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_list_changed();
        task.set_outcome(Some(TaskOutcome::Done));
        drop(task);
        lock(&self.ru_radar.st).wanted = true;
        self.wait_background(Duration::from_secs(120));
        self.ru_scan_now()
    }
}
