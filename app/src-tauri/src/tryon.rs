//! «Примерочная»: a mod is tried on in a separate profile and then kept or discarded
//! (design: `docs\notes\try-on-design.md`; contract: `TryOn*` in `app\src\api\contract.ts`).
//!
//! **The try-on profile** «DXMod — Примерочная» is a copy of the active profile
//! ([`crate::hunt::build_test_profile`], one save copied in) with the try-on set applied: the tried
//! mod enabled (an installed but disabled mod, or an archive unpacked by DXMod into its own work
//! folder outside `mods\`, FOMOD included), optionally the disabled mods it needs, optionally
//! enabled mods turned off «вместо» it. Its lists are computed once at the start ([`place`]) and
//! written again before every launch; a staged mod is injected into the session (MO2 and
//! doryx-core drop a list name without a folder in `mods\`).
//!
//! **Isolation** (§3.2): every try-on run sees a COPY of Overwrite ([`overwrite`]) mapped in place
//! of the real one (the real Overwrite is not mapped at all), its own saves and INIs, and an
//! isolated Root deploy (files copied, the game folder put back, changes kept in the copy's
//! `Root`). The real profile, its saves and INIs and the real Overwrite are never written until
//! «Оставить». Mod folders are NOT copied: the VFS maps them in place, as MO2 does, so the game
//! can rewrite an existing mod file where it lies. The guard (`dxmod\tryon\guard`) backs up the
//! configs of `SKSE\Plugins` / `MCM\Settings`, the learned files ([`writes`]) and small configs in
//! My Games before each run and puts them back after it; any other in-place write of the run is
//! reported by name in `guardNotes` and learned for the next run. Files that «Склад без дублей»
//! linked are marked read-only, so a write through one link never changes the other names.
//!
//! **After the game** the owner keeps the set (written into the real profile like an install /
//! enable, with a profile backup and a timeline event, optionally with the try-on saves and the
//! settings files the mod created) or discards it (the try-on profile, its saves and the runs' new
//! files go to `dxmod\replaced\tryon`, DXMod's copies are deleted, a timeline note).
//!
//! **Journal**: `<instance>\dxmod\tryon\tryon.json` ([`model::Journal`]) is written durably before
//! and after every step; [`Core::tryon_recover_instance`] settles an interrupted try-on at open
//! (§8). One try-on at a time, never during a hunt; a lock file in `dxmod\tryon` keeps two DXMod
//! windows apart.

pub mod decide;
pub mod flow;
pub mod generators;
pub mod model;
pub mod overwrite;
pub mod pandora;
pub mod place;
pub mod saves;
pub mod writes;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use chrono::{Local, SecondsFormat, TimeZone};
use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{ConflictIndex, Instance, LoadedProfile, ModKind, PluginList};

use crate::api::{PluginLimits, PreflightIssue, SaveSummary};
use crate::error::{AppError, AppResult};
use crate::state::{Core, ModIds, QuickInfo, Session, lock};
use model::*;

/// Name of the try-on profile.
pub const TRY_ON_PROFILE: &str = "DXMod — Примерочная";
/// Event name (payload `TryOnState`).
pub const EV_TRYON: &str = "tryon";
/// `<instance>\dxmod\tryon`.
pub const DIR: &str = "tryon";
/// The journal inside [`DIR`].
pub const FILE: &str = "tryon.json";
/// Version of `tryon.json`.
const FILE_VERSION: u32 = 1;
/// A crash log written this long after a run's exit still counts for it.
const LATE_CRASH_MS: i64 = 120_000;
/// The start is refused below the needs + this much free space.
pub const LOW_SPACE: u64 = 5 << 30;
/// At most this many Overwrite files in `TryOnState.files`.
const FILES_CAP: usize = 200;
/// The list files of a profile.
const LISTS: [&str; 4] = crate::hunt::LISTS;
/// The cross-volume work root inside `mods\` (skipped by doryx-core, MO2 and «Склад»).
const MODS_WORK: &str = ".dxmod-tryon";
/// Error text of a simulated power cut (tests).
pub(crate) const CUT: &str = "тестовый обрыв питания";
/// Error text of a simulated ordinary failure (tests).
#[cfg(test)]
pub(crate) const FAULT: &str = "тестовый сбой записи";

// ------------------------------------------------------------------------------- runtime

/// «Примерочная» state of the core.
#[derive(Default)]
pub struct TryOnRuntime {
    /// One try-on operation at a time (plan excepted).
    op: Mutex<()>,
    /// A try-on launch is being started (until it has registered as a launch).
    launching: AtomicBool,
    /// The try-on Pandora build runs.
    building: AtomicBool,
    /// This core in a journal's `pandoraBuilding` (with the pid).
    core: CoreMark,
    /// An interrupted try-on is being settled.
    recovering: AtomicBool,
    /// The loaded journal: (instance folder, journal or none).
    cache: Mutex<Option<(PathBuf, Option<Journal>)>>,
    /// The try-on session's build view for crash suspects: (try-on id, view).
    view: Mutex<Option<(String, Arc<doryx_insight::BuildView>)>>,
    /// A keep that could not be finished after a power cut: writes and launches wait
    /// (`pub(crate)`: other modules' tests set it).
    pub(crate) hold: Mutex<Option<String>>,
    /// What the last recovery or the last finished try-on said (shown while idle).
    last: Mutex<Option<LastTryOn>>,
    /// Test hooks: a simulated power cut at a named step; a simulated ordinary failure at a
    /// named step; injected free space (the same for every volume).
    #[cfg(test)]
    pub(crate) cut_at: Mutex<Option<&'static str>>,
    #[cfg(test)]
    pub(crate) fail_at: Mutex<Option<&'static str>>,
    #[cfg(test)]
    pub(crate) free_space: Mutex<Option<u64>>,
}

/// A number unique to each core of the process (two windows of one process in tests).
struct CoreMark(u64);

impl Default for CoreMark {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        CoreMark(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// How a try-on run ended (from [`Core::finish_launch`]).
#[derive(Debug, Clone)]
pub(crate) struct RunEnd {
    pub id: String,
    pub exit: crate::timeline::GameExit,
    pub crash_dir: PathBuf,
    pub crash_before: HashMap<String, SystemTime>,
    pub root_changed: Vec<PathBuf>,
    pub event_id: Option<String>,
    pub outcome: Option<crate::api::GameOutcome>,
}

pub(crate) fn now_ms() -> i64 {
    crate::runtime::now_ms()
}

pub(crate) fn iso(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, false))
        .unwrap_or_default()
}

pub(crate) fn stamp() -> String {
    Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()
}

pub(crate) fn io_err(what: &str, e: impl std::fmt::Display) -> AppError {
    AppError::new(format!("Примерочная: {what}: {e}"))
}

fn ms_of(t: SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// A title as a folder name (`<>:"/\|?*` and control characters → `_`).
pub(crate) fn folder_title(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let s = s.trim().trim_end_matches('.').to_string();
    if s.is_empty() { "мод".into() } else { s.chars().take(80).collect() }
}

/// `<instance>\dxmod\tryon`.
pub fn tryon_dir(dxmod: &Path) -> PathBuf {
    dxmod.join(DIR)
}

fn journal_path(dxmod: &Path) -> PathBuf {
    tryon_dir(dxmod).join(FILE)
}

fn guard_dir(dxmod: &Path) -> PathBuf {
    tryon_dir(dxmod).join("guard")
}

/// A restore of the try-on's guard is due (see [`crate::hunt::guard_pending`]).
pub(crate) fn guard_pending(dxmod: &Path) -> bool {
    crate::hunt::guard::load(&guard_dir(dxmod)).pending
}

pub(crate) fn history_dir(dxmod: &Path) -> PathBuf {
    tryon_dir(dxmod).join("history")
}

/// `dxmod\replaced\tryon`.
pub(crate) fn replaced_dir(dxmod: &Path) -> PathBuf {
    dxmod.join(crate::install::REPLACED_DIR).join(DIR)
}

/// Where the work folders live: `dxmod\tryon`, or `<mods>\.dxmod-tryon` when the mods folder
/// is on another volume (so «Оставить» moves the staged folder with one rename).
fn work_root(inst: &Instance, dxmod: &Path) -> PathBuf {
    let a = doryx_dedup::fsops::volume_root(&inst.paths.mods);
    let b = doryx_dedup::fsops::volume_root(dxmod);
    match (a, b) {
        (Some(a), Some(b)) if !a.eq_ignore_ascii_case(&b) => inst.paths.mods.join(MODS_WORK),
        _ => tryon_dir(dxmod),
    }
}

/// Whether `work` is the work folder of the try-on `id`: named exactly `id` (a time stamp), right
/// inside one of the two work roots. Nothing else is ever deleted as a work folder.
pub(crate) fn is_work_dir(inst: &Instance, dxmod: &Path, work: &Path, id: &str) -> bool {
    let id_ok = id.starts_with(|c: char| c.is_ascii_digit())
        && !id.contains(['\\', '/', ':'])
        && !id.contains("..")
        && work.file_name().is_some_and(|n| n.to_string_lossy() == id);
    id_ok
        && work.parent().is_some_and(|p| {
            crate::launch::same_dir(p, &tryon_dir(dxmod)) || crate::launch::same_dir(p, &inst.paths.mods.join(MODS_WORK))
        })
}

/// Free space needed and found for a try-on: the Overwrite copy and the unpacked archive go to
/// the work root's volume, the seed save to the instance's (`profiles\`). Returns (needs, free) of
/// the volume with the smaller margin and, when that margin is below [`LOW_SPACE`], the volume
/// root (`D:\`) for the message.
pub(crate) fn space_margin(
    work: (Option<String>, u64, u64),
    save: (Option<String>, u64, u64),
) -> (u64, u64, Option<String>) {
    let (wv, wneeds, wfree) = work;
    let (sv, sneeds, sfree) = save;
    let same = match (&wv, &sv) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => true,
    };
    let vols: Vec<(Option<String>, u64, u64)> = if same {
        vec![(wv.or(sv), wneeds + sneeds, wfree.min(sfree))]
    } else {
        vec![(wv, wneeds, wfree), (sv, sneeds, sfree)]
    };
    let margin = |(_, n, f): &(Option<String>, u64, u64)| *f as i128 - (*n as i128 + i128::from(LOW_SPACE));
    let tight = vols.into_iter().min_by_key(margin).unwrap_or((None, 0, u64::MAX));
    let low = margin(&tight) < 0;
    let (vol, needs, free) = tight;
    (needs, free, low.then(|| vol.unwrap_or_default()))
}

/// The profile to open: the real one when the try-on profile was remembered (a try-on never
/// leaves the user in its profile).
pub fn profile_on_open(inst: &Instance, profile: &str) -> String {
    if !eq_fold(profile, TRY_ON_PROFILE) {
        return profile.to_string();
    }
    let dxmod = crate::recovery::instance_data_dir(inst);
    if let Some(j) = std::fs::read(journal_path(&dxmod))
        .ok()
        .and_then(|d| serde_json::from_slice::<Journal>(&d).ok())
        && inst.profile_dir(&j.real_profile).is_dir()
    {
        return j.real_profile;
    }
    match inst.resolve_profile_name(None) {
        Ok(p) if !eq_fold(&p, TRY_ON_PROFILE) => p,
        _ => inst
            .profile_names()
            .ok()
            .and_then(|v| v.into_iter().find(|p| !eq_fold(p, TRY_ON_PROFILE) && !eq_fold(p, crate::hunt::TEST_PROFILE)))
            .unwrap_or_else(|| profile.to_string()),
    }
}

/// An exclusive lock file in `dxmod\tryon` held for start / keep / discard / recovery: two DXMod
/// windows on one build never run them at once.
pub(crate) struct FileLock(#[allow(dead_code)] std::fs::File);

pub(crate) fn file_lock(dxmod: &Path) -> AppResult<FileLock> {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tryon_dir(dxmod);
    std::fs::create_dir_all(&dir).map_err(|e| io_err("папка dxmod\\tryon", e))?;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(dir.join(".lock"))
        .map(FileLock)
        .map_err(|_| AppError::new(BUSY_ELSEWHERE))
}

/// The refusal while another DXMod window holds the try-on lock.
pub(crate) const BUSY_ELSEWHERE: &str =
    "Примерочная занята другой копией DXMod. Дождитесь окончания её работы или закройте её, затем повторите.";

/// [`file_lock`], waiting up to `wait` while another holder finishes (a step of another window
/// takes a moment; the after-launch hook must not lose its run for that).
pub(crate) fn file_lock_wait(dxmod: &Path, wait: std::time::Duration) -> AppResult<FileLock> {
    let until = std::time::Instant::now() + wait;
    loop {
        match file_lock(dxmod) {
            Ok(l) => return Ok(l),
            Err(e) if std::time::Instant::now() >= until => return Err(e),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
}

/// SHA-like hashes of the real profile's list files (`baseChanged`).
fn list_hashes(dir: &Path) -> Vec<(String, Option<String>)> {
    crate::sort::hash_list_files(dir).into_iter().map(|h| (h.name, h.hash)).collect()
}

/// The `.ess` saves of a folder without the seed save, newest first.
fn new_saves(dir: &Path, seed: Option<&str>) -> Vec<SaveSummary> {
    crate::crashes::list_saves_in(dir)
        .into_iter()
        .filter(|s| {
            seed.is_none_or(|seed| {
                !Path::new(&s.file).file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(seed))
            })
        })
        .collect()
}

impl Journal {
    fn work(&self) -> PathBuf {
        PathBuf::from(&self.work)
    }

    fn tried(&self) -> Option<&JItem> {
        self.items.iter().find(|i| i.role == TryOnRole::Tried)
    }

    fn names(&self, role: TryOnRole) -> Vec<String> {
        self.items.iter().filter(|i| i.role == role).map(|i| i.name.clone()).collect()
    }

    /// The staged mod's folder (an archive try-on).
    fn staged_dir(&self) -> Option<PathBuf> {
        self.tried().filter(|t| t.staged).map(|t| self.work().join("mods").join(&t.name))
    }

    fn open_run(&self) -> Option<&JRun> {
        self.runs.last().filter(|r| r.ended_ms.is_none())
    }

    fn played_ms(&self) -> u64 {
        self.runs
            .iter()
            .map(|r| r.game_ms.unwrap_or_else(|| r.ended_ms.map_or(0, |e| (e - r.started_ms).max(0) as u64)))
            .sum()
    }

    fn crashes(&self) -> usize {
        self.runs.iter().filter(|r| r.outcome == Some(RunOutcome::Crash)).count()
    }

    fn history_item(&self, decision: Decision, archived: Option<String>) -> TryOnHistoryItem {
        TryOnHistoryItem {
            id: self.id.clone(),
            title: self.title.clone(),
            started_at: iso(self.started_ms),
            ended_at: Some(iso(now_ms())),
            decision,
            runs: self.runs.len(),
            played_ms: self.played_ms(),
            crashes: self.crashes(),
            archived,
        }
    }
}

/// Whether a keep is past its point of no return, from the journal AND the disk:
/// - an archive: the staged folder renamed into `mods\` — `moved`, or right after the rename
///   before `moved` was saved (`moving`, the staged folder gone and `mods\<name>` there; then
///   `moved` is set here and the caller saves it). Staged folder there and no target: not moved;
/// - an installed mod: the real lists written — `lists`, or right after the write before it was
///   saved (the real lists differ from `listsFrom`, the hashes saved right before the write).
pub(crate) fn keep_past(j: &mut Journal, inst: &Instance) -> bool {
    // An update: past the installer's replace (another folder under the mod's name).
    if let Some(u) = j.update.clone() {
        let dir = inst.paths.mods.join(&u.name);
        let Some(k) = j.keep.as_mut() else { return false };
        if k.moved {
            return true;
        }
        if k.moving && decide::update_replaced(&dir, k.update_from) {
            k.moved = true;
            k.meta = true;
            return true;
        }
        // Not past it. A folder that went missing during the replace (the previous version is
        // in dxmod\replaced) is no replace done: a retry installs the new version into its place.
        if k.moving && decide::folder_ms(&dir).is_none() {
            let enabled = k.update_enabled.unwrap_or(true);
            j.update_lost.get_or_insert(enabled);
        }
        return false;
    }
    let staged = j.tried().is_some_and(|t| t.staged);
    let staged_dir = j.staged_dir();
    let tried_name = j.tried().map(|t| t.name.clone()).unwrap_or_default();
    let real_dir = inst.profile_dir(&j.real_profile);
    let Some(k) = j.keep.as_mut() else { return false };
    if staged {
        if k.moved {
            return true;
        }
        let target = inst.paths.mods.join(k.name.clone().unwrap_or(tried_name));
        if k.moving && staged_dir.is_none_or(|d| !d.exists()) && target.is_dir() {
            k.moved = true;
            return true;
        }
        false
    } else {
        k.lists || k.lists_from.as_ref().is_some_and(|from| list_hashes(&real_dir) != *from)
    }
}

/// «1 запуск», «2 запуска».
fn runs_text(n: usize) -> String {
    crate::ru::count(n, ["запуск", "запуска", "запусков"])
}

/// «12 мин», «меньше минуты».
fn minutes_text(ms: u64) -> String {
    let min = ms / 60_000;
    match min {
        0 => "меньше минуты".into(),
        m if m < 60 => format!("{m} мин"),
        m => format!("{} ч {} мин", m / 60, m % 60),
    }
}

/// What the last finished try-on said, shown while idle.
#[derive(Debug, Clone)]
pub(crate) enum LastTryOn {
    /// The owner's «Оставить» / «Выбросить»: its summary goes into `message`.
    Decided { title: String, kept: bool, summary: String },
    /// An interrupted try-on settled, or a keep / discard finished at the open: `recovery`.
    Recovered(String),
}

/// The state shown when nothing is tried on. `recovery` only after a real recovery (the UI shows
/// it as a warning); the owner's last decision is said in `message`.
fn idle_state(last: Option<LastTryOn>) -> TryOnState {
    let idle = "Сейчас ничего не примеряется.";
    let (message, recovery) = match last {
        Some(LastTryOn::Decided { title, kept, summary }) => (
            format!("{idle} Последняя примерка «{title}» — {}. {summary}", if kept { "оставлена" } else { "выброшена" }),
            None,
        ),
        Some(LastTryOn::Recovered(r)) => (idle.to_string(), Some(r)),
        None => (idle.to_string(), None),
    };
    TryOnState {
        active: false,
        id: None,
        phase: TryOnPhase::Idle,
        title: None,
        profile: None,
        real_profile: None,
        items: Vec::new(),
        save: None,
        runs: Vec::new(),
        played_ms: 0,
        new_saves: Vec::new(),
        files: Vec::new(),
        files_total: 0,
        generators: Vec::new(),
        crash: None,
        guard_notes: Vec::new(),
        base_changed: false,
        message,
        started_at: None,
        recovery,
        update: None,
    }
}

/// What the owner should do now, by phase.
fn phase_message(j: &Journal) -> String {
    let t = &j.title;
    match j.phase {
        JPhase::Preparing => format!("Готовится примерка «{t}»…"),
        JPhase::Ready => format!(
            "Примерка «{t}» готова. Нажмите «Играть в примерке». Ваш профиль не меняется, сохранения примерки — отдельно."
        ),
        JPhase::Running => format!("Идёт примерка «{t}». Сохраняться можно: сейвы останутся в примерочной."),
        JPhase::Deciding => {
            let crash = j.crashes();
            format!(
                "{}, {}, {}. Решите: оставить «{t}» или выбросить. Можно сыграть ещё раз.",
                runs_text(j.runs.len()),
                minutes_text(j.played_ms()),
                if crash == 0 { "без вылетов".to_string() } else { format!("вылетов: {crash}") }
            )
        }
        JPhase::Keeping => format!("«{t}» записывается в ваш профиль…"),
        JPhase::Discarding => format!("Примерка «{t}» убирается…"),
        JPhase::Done => "Примерка закончена.".into(),
    }
}

impl Core {
    // ------------------------------------------------------------------------ plumbing

    /// The open instance and its `dxmod` folder.
    pub(crate) fn tryon_where(&self) -> AppResult<(Arc<Instance>, PathBuf)> {
        self.with_session(|s| Ok((s.instance.clone(), crate::recovery::instance_data_dir(&s.instance))))
    }

    /// The journal of the instance (cached; `None` = no try-on).
    pub(crate) fn tryon_load(&self, inst_dir: &Path, dxmod: &Path) -> Option<Journal> {
        {
            let c = lock(&self.tryon.cache);
            if let Some((d, j)) = c.as_ref()
                && eq_fold(&d.to_string_lossy(), &inst_dir.to_string_lossy())
            {
                return j.clone();
            }
        }
        let path = journal_path(dxmod);
        let j = match std::fs::read(&path) {
            Ok(d) => match serde_json::from_slice::<Journal>(&d) {
                Ok(j) => Some(j),
                Err(e) => {
                    self.log(&format!("tryon: {} unreadable: {e}", path.display()));
                    None
                }
            },
            Err(_) => None,
        };
        *lock(&self.tryon.cache) = Some((inst_dir.to_path_buf(), j.clone()));
        j
    }

    /// The journal read again from disk (the cache dropped): called right after the try-on file
    /// lock is taken, because another DXMod window on the same build may have changed it.
    pub(crate) fn tryon_reload(&self, inst_dir: &Path, dxmod: &Path) -> Option<Journal> {
        *lock(&self.tryon.cache) = None;
        self.tryon_load(inst_dir, dxmod)
    }

    /// Deletes the work folder of `j` when it really is one ([`is_work_dir`]); a path that is
    /// not is left alone and logged. Returns whether nothing of it is left.
    pub(crate) fn tryon_remove_work(&self, inst: &Instance, dxmod: &Path, j: &Journal) -> std::io::Result<bool> {
        let work = j.work();
        if !work.exists() {
            return Ok(true);
        }
        if !is_work_dir(inst, dxmod, &work, &j.id) {
            self.log(&format!("tryon: {} is not the work folder of {}; not removed", work.display(), j.id));
            return Ok(false);
        }
        std::fs::remove_dir_all(&work)?;
        Ok(true)
    }

    /// Writes `tryon.json` durably and caches it.
    pub(crate) fn tryon_save(&self, inst_dir: &Path, dxmod: &Path, j: &Journal) -> AppResult<()> {
        let data = serde_json::to_vec_pretty(j).map_err(|e| io_err("состояние не записано", e))?;
        std::fs::create_dir_all(tryon_dir(dxmod)).map_err(|e| io_err("папка dxmod\\tryon", e))?;
        crate::timeline::store::write_durable(&journal_path(dxmod), &data)
            .map_err(|e| io_err("tryon.json не записан", e))?;
        *lock(&self.tryon.cache) = Some((inst_dir.to_path_buf(), Some(j.clone())));
        Ok(())
    }

    /// The try-on is over: its history entry is written and the journal removed.
    pub(crate) fn tryon_finish(&self, inst_dir: &Path, dxmod: &Path, j: &Journal, item: TryOnHistoryItem) {
        let hist = history_dir(dxmod);
        let _ = std::fs::create_dir_all(&hist);
        let file = HistoryFile { item, journal: j.clone() };
        if let Ok(data) = serde_json::to_vec_pretty(&file) {
            let mut p = hist.join(format!("{}-{}.json", stamp(), j.id));
            let mut k = 2;
            while p.exists() {
                p = hist.join(format!("{}-{}_{k}.json", stamp(), j.id));
                k += 1;
            }
            if let Err(e) = crate::timeline::store::write_durable(&p, &data) {
                self.log(&format!("tryon: history not written: {e}"));
            }
        }
        let _ = std::fs::remove_file(journal_path(dxmod));
        *lock(&self.tryon.cache) = Some((inst_dir.to_path_buf(), None));
        *lock(&self.tryon.view) = None;
    }

    pub(crate) fn tryon_emit(&self, st: &TryOnState) {
        self.events.emit(EV_TRYON, serde_json::to_value(st).unwrap_or(serde_json::Value::Null));
    }

    /// Forgets the cached journal (another instance was opened).
    pub(crate) fn tryon_session_changed(&self) {
        *lock(&self.tryon.cache) = None;
        *lock(&self.tryon.view) = None;
    }

    /// A simulated power cut at `at` (tests); a no-op in the app.
    pub(crate) fn tryon_cut(&self, _at: &'static str) -> AppResult<()> {
        #[cfg(test)]
        if *lock(&self.tryon.cut_at) == Some(_at) {
            return Err(AppError::new(CUT));
        }
        Ok(())
    }

    /// A simulated ordinary failure at `at` (tests: MO2 started, a file held…); a no-op in the app.
    pub(crate) fn tryon_fault(&self, _at: &'static str) -> AppResult<()> {
        #[cfg(test)]
        if *lock(&self.tryon.fail_at) == Some(_at) {
            return Err(AppError::new(FAULT));
        }
        Ok(())
    }

    /// Free space of the volume of `dir` (injected in tests).
    fn tryon_free(&self, dir: &Path) -> u64 {
        #[cfg(test)]
        if let Some(v) = *lock(&self.tryon.free_space) {
            return v;
        }
        crate::preflight::checks::free_space(dir).unwrap_or(u64::MAX)
    }

    /// The space a try-on needs (the Overwrite copy and the unpacked archive on the work root's
    /// volume, the seed save on the instance's): (needs, free, the refusal when it is short), of
    /// the volume with the smaller margin.
    pub(crate) fn tryon_space(&self, inst: &Instance, dxmod: &Path, copy_bytes: u64, save_bytes: u64) -> (u64, u64, Option<String>) {
        let root = work_root(inst, dxmod);
        let vol = |p: &Path| {
            let mut probe = p.to_path_buf();
            while !probe.exists() {
                match probe.parent() {
                    Some(x) => probe = x.to_path_buf(),
                    None => break,
                }
            }
            doryx_dedup::fsops::volume_root(&probe)
        };
        let (needs, free, low) = space_margin(
            (vol(&root), copy_bytes, self.tryon_free(&root)),
            (vol(&inst.dir), save_bytes, self.tryon_free(&inst.dir)),
        );
        let text = low.map(|v| {
            let drive = if v.is_empty() { inst.dir.to_string_lossy().chars().take(2).collect::<String>() } else { v.trim_end_matches('\\').to_string() };
            format!(
                "Мало места на диске {drive}: нужно {}, свободно {}.",
                crate::preflight::checks::gib(needs.saturating_add(LOW_SPACE)),
                crate::preflight::checks::gib(free)
            )
        });
        (needs, free, text)
    }

    /// The title of the active try-on of `inst`, if any (the hunt refuses then).
    pub(crate) fn tryon_active_title(&self, inst: &Instance) -> Option<String> {
        let dxmod = crate::recovery::instance_data_dir(inst);
        self.tryon_load(&inst.dir, &dxmod).filter(|j| j.phase != JPhase::Done).map(|j| j.title)
    }

    /// A mod folder renamed (`renameMod`): the active try-on's records naming it follow (the set's
    /// installed mods, the mod a staged one sits below, the Pandora output it stands in for).
    /// Returns whether the journal changed.
    pub(crate) fn tryon_rename_mod(&self, inst: &Instance, from: &str, to: &str) -> AppResult<bool> {
        let dxmod = crate::recovery::instance_data_dir(inst);
        let Some(mut j) = self.tryon_reload(&inst.dir, &dxmod) else {
            return Ok(false);
        };
        if j.phase == JPhase::Done {
            return Ok(false);
        }
        let mut changed = false;
        for i in j.items.iter_mut().filter(|i| !i.staged && eq_fold(&i.name, from)) {
            if eq_fold(&i.display_name, from) {
                i.display_name = to.to_string();
            }
            i.name = to.to_string();
            changed = true;
        }
        if let Some(b) = j.staged_below.as_mut().filter(|b| eq_fold(b, from)) {
            *b = to.to_string();
            changed = true;
        }
        if let Some(o) = j.pandora.as_mut().and_then(|p| p.output_mod.as_mut()).filter(|o| eq_fold(o, from)) {
            *o = to.to_string();
            changed = true;
        }
        if changed {
            self.tryon_save(&inst.dir, &dxmod, &j)?;
        }
        Ok(changed)
    }

    /// Refuses while a keep that a power cut interrupted could not be finished yet.
    pub(crate) fn tryon_writes_allowed(&self) -> AppResult<()> {
        match lock(&self.tryon.hold).clone() {
            Some(h) => Err(AppError::new(h)),
            None => Ok(()),
        }
    }

    /// `ModRow.tryOn`: (the real profile, folded mod name → role) of the active try-on.
    pub(crate) fn tryon_roles(&self) -> Option<(String, HashMap<String, TryOnRole>)> {
        let (inst, dxmod) = self.tryon_where().ok()?;
        let j = self.tryon_load(&inst.dir, &dxmod).filter(|j| !matches!(j.phase, JPhase::Done))?;
        let roles = j.items.iter().map(|i| (fold_case(&i.name).into_owned(), i.role)).collect();
        Some((j.real_profile, roles))
    }

    /// .NET Script Framework's crash folder inside the Overwrite copy of the active try-on.
    pub(crate) fn tryon_nsf_dir(&self) -> Option<PathBuf> {
        let (inst, dxmod) = self.tryon_where().ok()?;
        let j = self.tryon_load(&inst.dir, &dxmod)?;
        let d = j.work().join(overwrite::COPY).join("NetScriptFramework").join("Crash");
        d.is_dir().then_some(d)
    }

    /// The build view of the try-on session `id` (the active try-on only), for crash suspects.
    pub(crate) fn tryon_build_view(&self, id: &str) -> Option<Arc<doryx_insight::BuildView>> {
        if let Some((vid, v)) = lock(&self.tryon.view).as_ref()
            && vid == id
        {
            return Some(v.clone());
        }
        let (inst, dxmod) = self.tryon_where().ok()?;
        let j = self.tryon_load(&inst.dir, &dxmod).filter(|j| j.id == id)?;
        if !inst.profile_dir(TRY_ON_PROFILE).is_dir() {
            return None;
        }
        let s = self.tryon_session(&inst, &j).ok()?;
        let v = Arc::new(crate::insight::build_view(&s, true));
        *lock(&self.tryon.view) = Some((id.to_string(), v.clone()));
        Some(v)
    }

    /// The try-on profile's session with the staged mod injected (it has no folder in `mods\`).
    pub(crate) fn tryon_session(&self, inst: &Arc<Instance>, j: &Journal) -> AppResult<Session> {
        let mut s = self.build_session(inst.clone(), TRY_ON_PROFILE)?;
        if let (Some(t), Some(dir)) = (j.tried().filter(|t| t.staged), j.staged_dir())
            && !s.profile.mods.iter().any(|m| eq_fold(&m.name, &t.name))
        {
            let at = match &j.staged_below {
                Some(b) => s.profile.mods.iter().position(|m| eq_fold(&m.name, b)).map_or(0, |i| i + 1),
                None => 0,
            };
            s.profile.mods.insert(at, place::entry_of(&t.name, &dir, at as u32));
            for (i, m) in s.profile.mods.iter_mut().enumerate() {
                m.priority = i as u32;
            }
            s.ids.assign(&t.name);
            s.quick.insert(fold_case(&t.name).into_owned(), crate::install::quick_info(&dir));
            s.rebuild_plugins();
        }
        Ok(s)
    }

    /// Refusals of start / launch / keep / discard: MO2 or the game running, a launch, a
    /// restore or its repair, «Склад».
    fn tryon_refusals(&self, inst: &Instance) -> AppResult<()> {
        self.ensure_not_busy()?;
        self.archives_writes_allowed()?;
        if inst.mo2_process()?.is_some() || crate::launch::GAME_PROCESSES.iter().any(|n| !self.procs.pids_by_name(n).is_empty())
        {
            return Err(AppError::new(
                "Сначала закройте игру и MO2 — DXMod не готовит и не меняет примерку, пока они открыты.",
            ));
        }
        Ok(())
    }

    /// A launch is being started, a program runs through DXMod, or the game runs at all.
    fn tryon_busy(&self) -> bool {
        self.tryon.launching.load(Ordering::SeqCst)
            || self.tryon.building.load(Ordering::SeqCst)
            || self.events.game().is_busy()
            || crate::launch::GAME_PROCESSES.iter().any(|n| !self.procs.pids_by_name(n).is_empty())
    }

    // --------------------------------------------------------------------------- state

    /// `TryOnState` of a journal.
    pub(crate) fn tryon_state(&self, inst: &Arc<Instance>, dxmod: &Path, j: &Journal) -> TryOnState {
        let _ = dxmod;
        let busy = self.events.game().is_busy();
        let phase = if self.tryon.recovering.load(Ordering::SeqCst) {
            TryOnPhase::Recovering
        } else {
            match j.phase {
                JPhase::Preparing => TryOnPhase::Preparing,
                JPhase::Ready | JPhase::Deciding if self.tryon.launching.load(Ordering::SeqCst) => TryOnPhase::Launching,
                JPhase::Ready => TryOnPhase::Ready,
                JPhase::Running if busy || j.open_run().is_some() => TryOnPhase::Running,
                JPhase::Running | JPhase::Deciding => TryOnPhase::Deciding,
                JPhase::Keeping => TryOnPhase::Keeping,
                JPhase::Discarding => TryOnPhase::Discarding,
                JPhase::Done => TryOnPhase::Idle,
            }
        };
        let (ids, real_dir) = self
            .with_session(|s| {
                Ok((
                    eq_fold(&s.profile.name, &j.real_profile).then(|| s.ids.clone()),
                    inst.profile_dir(&j.real_profile),
                ))
            })
            .unwrap_or((None, inst.profile_dir(&j.real_profile)));
        let items = j
            .items
            .iter()
            .map(|i| TryOnItem {
                role: i.role,
                name: i.name.clone(),
                display_name: i.display_name.clone(),
                mod_id: if i.staged { None } else { ids.as_ref().and_then(|ids| ids.get(&i.name)) },
                staged: i.staged,
                placement: i.placement.clone(),
                plugins: i.plugins.clone(),
                has_root: i.has_root,
                size_bytes: i.size_bytes,
            })
            .collect();
        let runs = j
            .runs
            .iter()
            .map(|r| TryOnRun {
                n: r.n,
                at: iso(r.started_ms),
                duration_ms: r.game_ms.or_else(|| r.ended_ms.map(|e| (e - r.started_ms).max(0) as u64)),
                outcome: match (r.ended_ms, r.outcome) {
                    (None, _) => RunOutcome::Running,
                    (Some(_), Some(o @ (RunOutcome::Ok | RunOutcome::Crash))) => o,
                    _ => RunOutcome::Unknown,
                },
                event_id: r.event_id.clone(),
                crash_id: r.crash_log.clone(),
                note: r.note.clone(),
            })
            .collect();
        let saves_dir = inst.profile_dir(TRY_ON_PROFILE).join("saves");
        let (files, files_total) = self.tryon_files(j);
        let generators = j
            .generators
            .iter()
            .cloned()
            .map(|mut g| {
                if g.tool == GenTool::Pandora {
                    g.built = j.pandora.as_ref().is_some_and(|p| p.built);
                }
                g
            })
            .collect();
        let base_changed = !j.base_hashes.is_empty() && list_hashes(&real_dir) != j.base_hashes;
        let message = if self.tryon.building.load(Ordering::SeqCst) {
            "Pandora собирает поведение для примерки (≈ 50 с)…".to_string()
        } else {
            j.message.clone()
        };
        TryOnState {
            active: j.phase != JPhase::Done,
            id: Some(j.id.clone()),
            phase,
            title: Some(j.title.clone()),
            profile: Some(j.profile.clone()),
            real_profile: Some(j.real_profile.clone()),
            items,
            save: j.save.clone(),
            runs,
            played_ms: j.played_ms(),
            new_saves: new_saves(&saves_dir, j.save.as_deref()),
            files,
            files_total,
            generators,
            crash: self.tryon_crash(j),
            guard_notes: j.guard_notes.clone(),
            base_changed,
            message,
            started_at: Some(iso(j.started_ms)),
            recovery: j.recovery.clone(),
            // The installed mod's id in the session now (the one of the start when it is gone).
            update: j.update.as_ref().map(|u| TryOnUpdate {
                mod_id: ids.as_ref().and_then(|ids| ids.get(&u.name)).unwrap_or(u.mod_id),
                ..u.clone()
            }),
        }
    }

    /// The runs' new and changed Overwrite files (capped) and their total.
    fn tryon_files(&self, j: &Journal) -> (Vec<TryOnFile>, usize) {
        let work = j.work();
        let Some(seed) = overwrite::load_seed(&work) else {
            return (Vec::new(), 0);
        };
        let (diffs, _) = overwrite::diff(&work.join(overwrite::COPY), &seed);
        overwrite::rows(&diffs, &self.tryon_set_dirs(j), FILES_CAP)
    }

    /// The folded folders of the set's own files (a JSON written next to them is a setting).
    fn tryon_set_dirs(&self, j: &Journal) -> HashSet<String> {
        let mut out = HashSet::new();
        let dirs: Vec<PathBuf> = self
            .tryon_where()
            .ok()
            .map(|(inst, _)| {
                j.items
                    .iter()
                    .filter(|i| i.role != TryOnRole::Instead)
                    .map(|i| if i.staged { j.work().join("mods").join(&i.name) } else { inst.paths.mods.join(&i.name) })
                    .collect()
            })
            .unwrap_or_default();
        for d in dirs {
            for (rel, _, _) in overwrite::list(&d) {
                if let Some((dir, _)) = fold_case(&rel).rsplit_once('\\') {
                    out.insert(dir.to_string());
                }
            }
        }
        out
    }

    /// The newest crash of a try-on run, its suspects mapped against the try-on set.
    fn tryon_crash(&self, j: &Journal) -> Option<TryOnCrash> {
        let r = j.runs.iter().rev().find(|r| r.crash_log.is_some())?;
        let log = PathBuf::from(&r.crash_dir).join(r.crash_log.as_deref()?);
        let cache = crate::crashes::cache_dir(&self.paths.data_dir);
        let (a, mtime) = crate::crashes::analysis_cached(&cache, &log)?;
        let name = log.file_name()?.to_string_lossy().into_owned();
        let time = crate::crashes::report_time(a.crash_time.as_deref(), &name, mtime);
        let view = self.tryon_build_view(&j.id);
        let fallback = self.with_session(|s| Ok(crate::insight::build_view(s, true))).ok();
        let suspects: Vec<crate::api::CrashSuspect> = a
            .suspects
            .iter()
            .map(|s| crate::api::CrashSuspect {
                kind: s.kind,
                name: s.name.clone(),
                r#mod: view
                    .as_deref()
                    .or(fallback.as_ref())
                    .and_then(|v| crate::crashes::suspect_mod(v, s)),
                weight: s.weight,
                evidence: s.evidence.clone(),
            })
            .collect();
        let set: HashSet<String> = j
            .items
            .iter()
            .filter(|i| i.role != TryOnRole::Instead)
            .map(|i| fold_case(&i.name).into_owned())
            .collect();
        let set_suspected = suspects
            .iter()
            .any(|s| s.r#mod.as_deref().is_some_and(|m| set.contains(fold_case(m).as_ref())));
        // The same signature outside try-on runs.
        let others: Vec<crate::api::CrashReport> = self
            .list_crash_reports()
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c.signature == a.signature && c.try_on.is_none() && c.id != name)
            .collect();
        let seen_before = (!others.is_empty()).then(|| SeenBefore {
            count: others.len(),
            last: others.iter().map(|c| c.time.clone()).max().unwrap_or_default(),
        });
        Some(TryOnCrash {
            crash_id: name,
            time,
            signature: a.signature,
            probable_cause: a.probable_cause,
            suspects,
            set_suspected,
            seen_before,
        })
    }

    // ------------------------------------------------------------------------ getTryOn

    /// `getTryOn`: the active try-on; a run DXMod did not see end (a restart, a power cut) is
    /// settled from the crash logs written since it started, its in-place changes put back; a
    /// crash log written shortly after a run's exit still counts.
    pub fn get_try_on(self: &Arc<Self>) -> AppResult<TryOnState> {
        self.wait_ready();
        let Ok((inst, dxmod)) = self.tryon_where() else {
            return Ok(idle_state(None));
        };
        // A held keep recovery is tried again.
        if lock(&self.tryon.hold).is_some() {
            self.tryon_recover_instance();
        }
        let Ok(_op) = self.tryon.op.try_lock() else {
            // Another operation runs: the cached state.
            return Ok(match self.tryon_load(&inst.dir, &dxmod) {
                Some(j) => self.tryon_state(&inst, &dxmod, &j),
                None => idle_state(lock(&self.tryon.last).clone()),
            });
        };
        let Some(mut j) = self.tryon_load(&inst.dir, &dxmod) else {
            return Ok(idle_state(lock(&self.tryon.last).clone()));
        };
        if self.tryon_settle(&mut j, &dxmod, true) {
            self.tryon_save(&inst.dir, &dxmod, &j)?;
        }
        Ok(self.tryon_state(&inst, &dxmod, &j))
    }

    /// See [`Core::get_try_on`]. Returns whether `j` changed.
    fn tryon_settle(&self, j: &mut Journal, dxmod: &Path, restore: bool) -> bool {
        if self.tryon_busy() {
            return false;
        }
        let Some(r) = j.runs.last().cloned() else { return false };
        let now = now_ms();
        let since = |until: Option<i64>| -> Option<String> {
            let dir = PathBuf::from(&r.crash_dir);
            let mut logs: Vec<(String, SystemTime)> = crate::crashes::crash_log_times(&dir).into_iter().collect();
            logs.sort_by_key(|l| std::cmp::Reverse(l.1));
            logs.into_iter()
                .find(|(n, t)| {
                    let ms = ms_of(*t);
                    let fresh = r.before.iter().find(|(b, _)| b.eq_ignore_ascii_case(n)).is_none_or(|(_, old)| ms > *old);
                    fresh && ms >= r.started_ms - 2_000 && until.is_none_or(|u| ms <= u)
                })
                .map(|(n, _)| n)
        };
        match r.ended_ms {
            None => {
                let crash = since(r.cutoff_ms);
                let guarded = if restore && crate::hunt::guard::load(&guard_dir(dxmod)).pending {
                    let rep = crate::hunt::guard::restore(&guard_dir(dxmod), &j.work().join("changed"));
                    guard_notes(&rep, &[])
                } else {
                    Vec::new()
                };
                let n = guarded.len();
                j.guard_notes.extend(guarded);
                if let Some(last) = j.runs.last_mut() {
                    last.ended_ms = Some(now);
                    last.crash_log = crash.clone();
                    last.outcome = Some(if crash.is_some() { RunOutcome::Crash } else { RunOutcome::Unknown });
                    last.note = Some(if crash.is_some() {
                        "DXMod не видел конца игры, но нашёл журнал вылета.".into()
                    } else {
                        "DXMod не видел, как закончилась игра (перезапуск или отключение питания).".into()
                    });
                }
                j.phase = JPhase::Deciding;
                j.message = phase_message(j);
                j.recovery = Some(format!(
                    "Примерка прервалась (отключение света или DXMod был закрыт). Ваш профиль не менялся.{} DXMod ждёт вашего решения.",
                    if n > 0 { " DXMod вернул файлы модов, изменённые игрой." } else { "" }
                ));
                true
            }
            Some(end)
                if r.outcome != Some(RunOutcome::Crash)
                    && now - end < LATE_CRASH_MS
                    && r.cutoff_ms.is_none_or(|c| c > end) =>
            {
                let until = (end + LATE_CRASH_MS).min(r.cutoff_ms.unwrap_or(i64::MAX));
                match since(Some(until)) {
                    Some(log) => {
                        if let Some(last) = j.runs.last_mut() {
                            last.crash_log = Some(log);
                            last.outcome = Some(RunOutcome::Crash);
                            last.note = Some("Журнал вылета появился после выхода из игры.".into());
                        }
                        j.message = phase_message(j);
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }

    /// Before a launch, a keep or a discard (not busy): an unseen run end is settled, and a
    /// restore that is due is done now. Returns the failed files when a restore failed.
    fn tryon_close_run(&self, j: &mut Journal, dxmod: &Path) -> Option<crate::hunt::guard::Report> {
        if j.open_run().is_some() {
            self.tryon_settle(j, dxmod, false);
        }
        let gdir = guard_dir(dxmod);
        if !crate::hunt::guard::load(&gdir).pending {
            return None;
        }
        let rep = crate::hunt::guard::restore(&gdir, &j.work().join("changed"));
        let notes = guard_notes(&rep, &[]);
        if !notes.is_empty() {
            self.log(&format!(
                "tryon: due restore: restored {:?}, failed {:?}, no backup {:?}",
                rep.restored, rep.failed, rep.no_backup
            ));
        }
        for n in notes {
            if !j.guard_notes.contains(&n) {
                j.guard_notes.push(n);
            }
        }
        (!rep.failed.is_empty()).then_some(rep)
    }

    /// Before a normal launch (ИГРАТЬ stays the normal game): a try-on run DXMod did not see
    /// end is settled now and its in-place changes put back, and its crash-log window is closed
    /// (the normal session's crash logs never count for it). Refused while such a restore
    /// keeps failing, naming the files.
    pub(crate) fn tryon_before_normal_launch(&self) -> AppResult<()> {
        let Ok((inst, dxmod)) = self.tryon_where() else {
            return Ok(());
        };
        let _op = lock(&self.tryon.op);
        // No try-on on disk and no restore due: nothing to settle (and no lock file is made).
        if (!journal_path(&dxmod).is_file() && !crate::hunt::guard::load(&guard_dir(&dxmod)).pending) || self.tryon_busy() {
            return Ok(());
        }
        // Another DXMod window on this build may be changing the try-on: its lock, then the
        // journal as it is on disk now.
        let _fl = file_lock(&dxmod)?;
        let pending = crate::hunt::guard::load(&guard_dir(&dxmod)).pending;
        let j = self.tryon_reload(&inst.dir, &dxmod).filter(|j| j.phase != JPhase::Done);
        if j.is_none() && !pending {
            return Ok(());
        }
        let failed = match j {
            Some(mut j) => {
                let r = self.tryon_close_run(&mut j, &dxmod);
                if let Some(last) = j.runs.last_mut()
                    && last.cutoff_ms.is_none()
                {
                    last.cutoff_ms = Some(now_ms());
                }
                self.tryon_save(&inst.dir, &dxmod, &j)?;
                self.tryon_emit(&self.tryon_state(&inst, &dxmod, &j));
                r
            }
            None => {
                let r = crate::hunt::guard::restore(&guard_dir(&dxmod), &tryon_dir(&dxmod).join("changed"));
                (!r.failed.is_empty()).then_some(r)
            }
        };
        match failed {
            Some(r) => Err(AppError::new(format!(
                "Игра не запущена: DXMod не смог вернуть файлы модов, изменённые игрой в примерке: {}. Закройте программы, \
                 которые могут их держать открытыми, и повторите. Оригиналы сохранены в {}.",
                crate::hunt::guard::names(&r.failed),
                r.backups.display()
            ))),
            None => Ok(()),
        }
    }

    // ------------------------------------------------------------------------- history

    /// `listTryOnHistory`: finished try-ons, newest first.
    pub fn list_try_on_history(&self) -> AppResult<Vec<TryOnHistoryItem>> {
        self.wait_ready();
        let Ok((_, dxmod)) = self.tryon_where() else {
            return Ok(Vec::new());
        };
        let mut out: Vec<TryOnHistoryItem> = std::fs::read_dir(history_dir(&dxmod))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| std::fs::read(e.path()).ok())
            .filter_map(|d| serde_json::from_slice::<HistoryFile>(&d).ok())
            .map(|h| h.item)
            .collect();
        out.sort_by(|a, b| b.started_at.cmp(&a.started_at).then_with(|| b.id.cmp(&a.id)));
        Ok(out)
    }
}

/// The Russian guard notes of a restore (try-on wording) and of in-place writes nothing put back
/// (`unguarded`: full paths).
pub(crate) fn guard_notes(r: &crate::hunt::guard::Report, unguarded: &[String]) -> Vec<String> {
    use crate::hunt::guard::names;
    let mut out = Vec::new();
    if !r.restored.is_empty() {
        out.push(format!(
            "Во время игры {} {} в модах — DXMod вернул {} как было. Версии игры сохранены в {}.",
            crate::ru::plural(r.restored.len(), ["изменился", "изменились", "изменились"]),
            crate::ru::count(r.restored.len(), ["файл", "файла", "файлов"]),
            if r.restored.len() == 1 { "его" } else { "их" },
            r.keep.display()
        ));
    }
    if !r.failed.is_empty() {
        out.push(format!(
            "Не удалось вернуть (файл занят другой программой?): {}. Оригиналы сохранены в {}; DXMod повторит перед \
             следующим запуском и не запустит игру, пока они не вернутся.",
            names(&r.failed),
            r.backups.display()
        ));
    }
    let not_back: Vec<String> = r.no_backup.iter().chain(unguarded).cloned().collect();
    if !not_back.is_empty() {
        out.push(format!(
            "Игра изменила файлы модов, которые DXMod не сохранял перед игрой: {}. Они остались изменёнными; вернуть их можно \
             из архива мода. В следующий раз DXMod сохранит их заранее.",
            names(&not_back)
        ));
    }
    out
}

/// Limits of a plugin list.
pub(crate) fn limits_of(list: &PluginList) -> PluginLimits {
    PluginLimits {
        full: list.counts.active_full,
        full_max: list.counts.max_full,
        light: list.counts.active_light,
        light_max: list.counts.max_light,
    }
}

/// A session built in memory from a profile and a plugin list (never installed): for the
/// checks of the try-on set.
pub(crate) fn mem_session(
    inst: &Arc<Instance>,
    profile: LoadedProfile,
    plugins: PluginList,
    ids: &ModIds,
    quick: &HashMap<String, QuickInfo>,
    game_version: Option<String>,
) -> Session {
    let mut ids = ids.clone();
    let mut quick = quick.clone();
    for m in &profile.mods {
        ids.assign(&m.name);
        if let Some(p) = &m.path
            && !quick.contains_key(fold_case(&m.name).as_ref())
        {
            quick.insert(fold_case(&m.name).into_owned(), crate::install::quick_info(p));
        }
    }
    Session {
        id: 0,
        instance: inst.clone(),
        profile,
        plugins,
        ids,
        quick,
        categories: crate::categories::Categories::default(),
        game_version,
        generation: 1,
        index: None,
        index_generation: 0,
        origin_stats: HashMap::new(),
        sizes_done: true,
    }
}

/// The issues the try-on set adds to the active profile's quick checks: issues of the try-on
/// session whose id is new, or whose items differ.
pub(crate) fn added_issues(real: &[PreflightIssue], tryon: &[PreflightIssue]) -> Vec<PreflightIssue> {
    let key = |i: &PreflightIssue| {
        let mut v: Vec<String> = i.items.iter().map(|x| x.label.to_lowercase()).collect();
        v.sort();
        (i.id.clone(), i.item_count, v)
    };
    let known: HashSet<(String, usize, Vec<String>)> = real.iter().map(key).collect();
    tryon.iter().filter(|i| !known.contains(&key(i))).cloned().collect()
}

/// The conflict index of a profile built now (the plan of an installed mod).
pub(crate) fn index_of(inst: &Instance, profile: &LoadedProfile) -> ConflictIndex {
    ConflictIndex::build(doryx_core::vfs::profile_origins(inst, profile), &doryx_core::vfs::walk_options(inst))
}

/// Regular mods of a profile by folded name.
pub(crate) fn regular_mods(profile: &LoadedProfile) -> HashMap<String, &doryx_core::ModEntry> {
    profile
        .mods
        .iter()
        .filter(|m| m.kind == ModKind::Regular)
        .map(|m| (fold_case(&m.name).into_owned(), m))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Finding 8: the Overwrite copy and the unpacked archive are checked on the work root's
    /// volume, the save on the instance's; the smaller margin is reported.
    #[test]
    fn free_space_is_checked_per_volume() {
        const G: u64 = 1 << 30;
        let d = || Some("D:\\".to_string());
        let e = || Some("E:\\".to_string());
        // One volume: everything adds up.
        assert_eq!(space_margin((d(), 6 * G, 20 * G), (d(), G, 20 * G)), (7 * G, 20 * G, None));
        assert_eq!(space_margin((d(), 6 * G, 11 * G), (d(), G, 11 * G)), (7 * G, 11 * G, Some("D:\\".into())));
        // mods\ (the work root) on E:, short there; the instance volume has room.
        assert_eq!(space_margin((e(), 6 * G, 8 * G), (d(), G, 300 * G)), (6 * G, 8 * G, Some("E:\\".into())));
        // The other way round: the save does not fit on D: although E: has room.
        assert_eq!(space_margin((e(), 6 * G, 300 * G), (d(), G, 5 * G)), (G, 5 * G, Some("D:\\".into())));
        // Both fit: the smaller margin is reported, no refusal.
        assert_eq!(space_margin((e(), 6 * G, 300 * G), (d(), G, 50 * G)), (G, 50 * G, None));
    }

    /// Finding 13: only a folder named by the try-on id right inside a work root is ever removed
    /// as a work folder.
    #[test]
    fn only_a_real_work_folder_is_removed() {
        let base = std::env::temp_dir().join(format!("dxmod-tryon-work-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let inst_dir = base.join("inst");
        std::fs::create_dir_all(inst_dir.join(r"profiles\Default")).unwrap();
        std::fs::create_dir_all(inst_dir.join("mods")).unwrap();
        std::fs::create_dir_all(inst_dir.join("overwrite")).unwrap();
        std::fs::create_dir_all(inst_dir.join(r"Stock Game\Data")).unwrap();
        std::fs::write(
            inst_dir.join("ModOrganizer.ini"),
            format!(
                "[General]\r\ngameName=Skyrim Special Edition\r\nselected_profile=@ByteArray(Default)\r\ngamePath=@ByteArray({})\r\n",
                inst_dir.join("Stock Game").display().to_string().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        std::fs::write(inst_dir.join(r"Stock Game\SkyrimSE.exe"), "exe").unwrap();
        let inst = Instance::open(inst_dir.display().to_string()).unwrap();
        let dxmod = inst_dir.join("dxmod");
        let id = "2026-11-18_15-02-11";
        assert!(is_work_dir(&inst, &dxmod, &tryon_dir(&dxmod).join(id), id));
        assert!(is_work_dir(&inst, &dxmod, &inst.paths.mods.join(MODS_WORK).join(id), id));
        assert!(!is_work_dir(&inst, &dxmod, &tryon_dir(&dxmod).join(id), "2026-11-18_15-02-12"), "another id");
        assert!(!is_work_dir(&inst, &dxmod, &tryon_dir(&dxmod), "tryon"), "the try-on folder itself");
        assert!(!is_work_dir(&inst, &dxmod, &tryon_dir(&dxmod).join("guard"), "guard"), "the guard");
        assert!(!is_work_dir(&inst, &dxmod, &inst.paths.mods.join(id), id), "a mod named like an id");
        assert!(!is_work_dir(&inst, &dxmod, &inst_dir, "inst"));
        assert!(!is_work_dir(&inst, &dxmod, &tryon_dir(&dxmod).join(".."), ".."));
        let _ = std::fs::remove_dir_all(&base);
    }
}
