//! «Машина времени»: a timeline of the build (`listTimeline`, `diffSnapshots`, `planRestore`,
//! `restoreSnapshot`, `pinSnapshot`, `markSnapshot`, event `timeline`).
//!
//! **Storage** (`<instance>\dxmod\timeline\`, [`store`]): content-addressed objects and an
//! append-only event log. A snapshot ([`capture`]) is a small manifest naming the profile files
//! (lists, `settings.ini`, profile INIs) and the mod table (folders with `meta.ini` version,
//! Nexus id, archive, and a metadata-only fingerprint); unchanged files and chunks are shared.
//!
//! **Recording.** Every DXMod write of the profile is preceded by a profile backup, so
//! [`Core::backup_profile`] / [`Core::backup_profile_strict`] call [`Core::timeline_note`]
//! *before* the write. Two ways a note becomes an event:
//! - **an operation** (install, sort, sort undo, auto sort, tool run, preflight fix, starter
//!   run, restore) opens a [`TimelineOp`] on its thread: the notes of that thread only mark it
//!   touched, and one event is recorded when it ends, with the state after it (nested
//!   operations — the installs of a starter run — are part of the outer one);
//! - **a burst** of UI edits (mods on / off, order, plugins): notes of the same kind within
//!   [`BURST`] of each other become one event, recorded by a worker thread once the burst is
//!   quiet. A note of another kind first records the pending burst (its state is the one before
//!   the new write), so kinds are never merged.
//!
//! An event is recorded only when the state differs by meaning ([`diff`]) from the profile's
//! last snapshot (operations that always count — restore, tool runs, preflight fixes, manual
//! snapshots — are recorded anyway). Titles and details are Russian, made from the diff.
//!
//! **Opening** an instance or a profile: a game session left `running` by an earlier DXMod is
//! settled; the very first open imports the old profile backups ([`migrate`]) and records a
//! baseline «Начало истории»; later opens record an `external` event when the files differ from
//! the last snapshot (MO2 or a hand edit). Retention and GC ([`retention`]) run at most once a
//! day in the background.
//!
//! **Game sessions** ([`Core::timeline_launch_snapshot`] and friends, wired in `launch.rs`;
//! only `skse64_loader.exe` / `SkyrimSE.exe`, a program of MO2's list becomes a `tool` event):
//! a pending burst is recorded before the launch writes anything; after DXMod's own launch
//! preparation (lists saved, missing INI keys) a change event is recorded when the state
//! differs from the last snapshot («Подготовка к запуску», or `external` when mods changed), so
//! the snapshot at a launch is always the `snapshotId` of the nearest older event of the profile
//! (the UI derives «the last working build» from that; the link is also kept internally in
//! [`model::GameRec::launch_snapshot`]). The game event starts `running`; at the exit it gets
//! its duration (`SkyrimSE.exe`'s own run time) and `crash` (a new `crash-*.log` in Crash
//! Logger's folder, or a crash exit code), `ok`, or `unknown` (exit code unknown, too short, or
//! a start that failed because of Steam, [`steam_fail`]); an `ok` session is watched for
//! [`CRASH_GRACE`] more for a late crash log.
//!
//! **Lock order:** the session lock, then the timeline lock (never the other way round). The
//! worker threads hold the core only for a step (a dropped core may own the process's VFS).

pub mod capture;
pub mod diff;
pub mod edits;
pub mod journal;
pub mod migrate;
pub mod model;
pub mod restore;
pub mod retention;
pub mod store;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime};

use chrono::{Local, SecondsFormat, TimeZone};
use doryx_core::Instance;
use doryx_core::text::eq_fold;

use self::capture::{ModCache, State, capture, load_state, store_state};
use self::model::{EventRec, GameRec, LogRecord, SteamFail, fold};
use self::store::Store;
use crate::api::{GameOutcome, SnapshotDiff, TimelineEvent, TimelineEventKind, TimelineQuery};
use crate::backup::reason;
use crate::error::{AppError, AppResult};
use crate::recovery::instance_data_dir;
use crate::state::{Core, Session, lock};

/// Event name (payload `TimelineEvent`).
pub const EV_TIMELINE: &str = "timeline";
/// Folder inside `<instance>\dxmod`.
pub const TIMELINE_DIR: &str = "timeline";
/// Edits of one kind closer than this are one event.
pub const BURST: Duration = Duration::from_secs(3);
/// A crash log written this long after an `ok` exit still marks the session a crash.
pub const CRASH_GRACE: Duration = Duration::from_secs(120);
/// A session is «игра работала нормально» only when the game itself (`SkyrimSE.exe`, not its
/// loader) exited with code 0 after at least this long. A big build like TrueAE needs minutes
/// to reach the main menu (the first launches through DXMod took about 2 and 13 minutes to the
/// menu and the loaded save), so a shorter session was no real play: an SKSE version-mismatch
/// box, a crash while loading, or a quit at the menu. Such a session is `unknown`, never a
/// «last working build».
pub const OK_MIN: Duration = Duration::from_secs(120);
/// Title of a recovery that rolled an interrupted restore back.
pub const RECOVERED_BACK_TITLE: &str =
    "Откат прерван отключением питания — восстановлено состояние до отката";
/// Title of the warning when an interrupted restore cannot be finished automatically.
pub const JOURNAL_TROUBLE_TITLE: &str = "Прерванный откат не восстановлен автоматически";
/// How often a postponed recovery is tried again.
const RETRY_EVERY: Duration = Duration::from_secs(5);
/// Refusal while the repair of an interrupted restore waits for MO2 or the game.
pub const POSTPONED_TEXT: &str = "Прерванный откат ещё не восстановлен: Mod Organizer 2 или игра \
     запущены. Закройте их — DXMod восстановит сборку сам, после этого можно продолжать.";
/// Refusal while a repair keeps failing (a folder or file in use).
pub const INCOMPLETE_TEXT: &str = "Прерванный откат не доведён до конца: часть папок или файлов \
     сборки занята другой программой. DXMod повторяет восстановление сам каждые несколько секунд. \
     Если это не проходит, откатитесь на любой снимок кнопкой «Откатить сюда». До этого изменения \
     сборки и запуск недоступны.";
/// Refusal while the journal of an interrupted restore cannot be read.
pub const UNREADABLE_TEXT: &str = "Журнал прерванного отката повреждён, и DXMod не может довести \
     откат сам. Откатитесь на любой снимок кнопкой «Откатить сюда», чтобы вернуть сборку в \
     известное состояние. До этого изменения сборки и запуск недоступны.";
/// Title of a repair, after a restore failed in this session and could not be undone at once.
pub const INCOMPLETE_BACK_TITLE: &str =
    "Откат не доведён до конца — восстановлено состояние до отката";

/// Why profile writes and launches wait for the repair of an interrupted restore. One rule
/// for all: nothing changes the build until a repair or a restore has put it into a known
/// state, so a repair that runs again never undoes the user's edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hold {
    /// MO2 or the game runs: repaired when they exit.
    Busy,
    /// A step failed (a folder or file in use): retried; a restore also ends it.
    Incomplete,
    /// The journal cannot be read: only a restore ends it.
    Unreadable,
}

impl Hold {
    pub(crate) fn text(self) -> &'static str {
        match self {
            Hold::Busy => POSTPONED_TEXT,
            Hold::Incomplete => INCOMPLETE_TEXT,
            Hold::Unreadable => UNREADABLE_TEXT,
        }
    }
}

/// Title of the warning when GC cannot run.
pub const GC_WARNING_TITLE: &str = "Очистка старой истории остановлена: снимок повреждён";
/// Retention and GC run at most this often.
const MAINTENANCE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// Objects younger than this are never collected.
const GC_MIN_AGE: Duration = Duration::from_secs(60 * 60);
/// Decoded snapshots kept in memory.
const STATE_CACHE: usize = 12;
/// `listTimeline` page size limit.
const MAX_PAGE: usize = 1000;
/// Title of an external change.
pub const EXTERNAL_TITLE: &str = "Изменено вне DXMod (MO2 или вручную)";
/// Title of the first event of a profile.
pub const BASELINE_TITLE: &str = "Начало истории";
/// Longest event detail (characters).
const DETAIL_MAX: usize = 300;

/// `s` cut to `max` characters (with «…»).
fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// `<instance>\dxmod\timeline`.
pub fn timeline_dir(inst: &Instance) -> PathBuf {
    instance_data_dir(inst).join(TIMELINE_DIR)
}

/// `<instance>\dxmod\timeline\outside.json`: mod folders DXMod itself added to or took out of
/// the shared mods folder without touching the other profiles («Рецепты» D2: the folders of a
/// recipe installed into a new profile, and its undo). For a profile that does not enable such a
/// folder in its `modlist.txt` (neither before nor after: not listed, or listed disabled as every
/// list write of DXMod and MO2 names all folders), the folder coming or going is no change of that
/// profile: [`Core::tl_record`] leaves it out of the diff — no «Изменено вне DXMod», no line in the
/// detail of the profile's next event. A folder anyone else adds or removes still counts — but the
/// names stay in the file (simple and safe: nothing of a profile is hidden while it enables the
/// folder): a later add or removal of a folder of the same name by someone else, in a profile that
/// does not enable it, is not recorded either.
pub const OUTSIDE_FILE: &str = "outside.json";
const OUTSIDE_FORMAT: &str = "dxmod-timeline-outside";

/// The names of [`OUTSIDE_FILE`] as written (none when it is missing or cannot be read).
fn outside_names(inst: &Instance) -> Vec<String> {
    std::fs::read(timeline_dir(inst).join(OUTSIDE_FILE))
        .ok()
        .and_then(|d| serde_json::from_slice::<serde_json::Value>(&d).ok())
        .and_then(|v| v.get("folders").and_then(|f| f.as_array()).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|n| n.as_str().map(str::to_string))
        .collect()
}

/// Leaves out of `d` the folders of [`OUTSIDE_FILE`] that neither state's `modlist.txt` enables.
fn leave_out_outside(inst: &Instance, from: &State, to: &State, d: &mut SnapshotDiff) {
    if d.mods_added.is_empty() && d.mods_removed.is_empty() {
        return;
    }
    let fold = |n: &str| doryx_core::text::fold_case(n).into_owned();
    let known: HashSet<String> = outside_names(inst).iter().map(|n| fold(n)).collect();
    if known.is_empty() {
        return;
    }
    let enabled: HashSet<String> = diff::modlist_entries(from)
        .into_iter()
        .chain(diff::modlist_entries(to))
        .filter(|(_, on)| *on)
        .map(|(n, _)| fold(&n))
        .collect();
    let keep = |n: &String| {
        let f = fold(n);
        !known.contains(&f) || enabled.contains(&f)
    };
    d.mods_added.retain(keep);
    d.mods_removed.retain(keep);
    d.identical = diff::is_empty(d);
}

#[cfg(test)]
thread_local! {
    /// Tests: «Машина времени» counts as off for calls on this thread.
    pub(crate) static OFF_ON_THIS_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the timeline may write into this instance. Always in the app; in tests only for
/// instances under the build folder or the temp folder, so a test that opens the live build
/// (read-only runs) never writes a timeline into it.
pub fn allowed(inst_dir: &Path) -> bool {
    #[cfg(test)]
    {
        if OFF_ON_THIS_THREAD.with(|c| c.get()) {
            return false;
        }
        let p =
            doryx_core::text::fold_case(&doryx_core::paths::absolute(inst_dir).to_string_lossy())
                .into_owned();
        let mut roots = vec![
            std::env::temp_dir(),
            PathBuf::from(env!("DXMOD_HELPERS_DIR"))
                .join("..")
                .join(".."),
        ];
        // «Склад без дублей» tests: their instances live in the hard-link lab (NTFS).
        if let Some(lab) = std::env::var_os("DXMOD_DEDUP_LAB") {
            roots.push(PathBuf::from(lab));
        }
        roots.iter().any(|r| {
            let r = doryx_core::text::fold_case(&doryx_core::paths::absolute(r).to_string_lossy())
                .into_owned();
            p.starts_with(r.trim_end_matches('\\'))
        })
    }
    #[cfg(not(test))]
    {
        let _ = inst_dir;
        true
    }
}

/// Unix ms now.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Local ISO time of Unix ms.
fn iso(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, false))
        .unwrap_or_default()
}

/// `14.11 21:40` of Unix ms.
pub fn short_time(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.format("%d.%m %H:%M").to_string())
        .unwrap_or_default()
}

fn io_err(what: &str, e: std::io::Error) -> AppError {
    AppError::new(format!("«Машина времени»: {what}: {e}"))
}

// ------------------------------------------------------------------------------- runtime

/// Timeline state of the core.
#[derive(Default)]
pub struct TimelineRuntime {
    inner: Mutex<Inner>,
    /// Wakes the burst worker. Shared with it, so the worker waits without keeping the core
    /// alive (a dropped core must go at once: it may own the process-wide VFS).
    wake: Arc<Wake>,
    worker: AtomicBool,
    /// A restore is being applied (`pub(crate)`: other modules' tests set it).
    pub(crate) restoring: AtomicBool,
    counter: AtomicU64,
}

/// A wake-up signal: (set, condvar).
#[derive(Default)]
struct Wake {
    flag: Mutex<bool>,
    cv: Condvar,
}

impl Wake {
    fn notify(&self) {
        *lock(&self.flag) = true;
        self.cv.notify_all();
    }

    fn wait(&self, timeout: Duration) {
        let guard = lock(&self.flag);
        let (mut guard, _) = self
            .cv
            .wait_timeout_while(guard, timeout, |set| !*set)
            .unwrap_or_else(|e| e.into_inner());
        *guard = false;
    }
}

impl TimelineRuntime {
    /// A restore is being applied (launches wait for it).
    pub fn restoring(&self) -> bool {
        self.restoring.load(Ordering::SeqCst)
    }
}

#[derive(Default)]
struct Inner {
    loaded: Option<Loaded>,
    pending: Option<Pending>,
    /// The open session was not checked yet (external changes, migration, stale games).
    need_check: bool,
    mods: ModCache,
    states: Vec<(String, Arc<State>)>,
    /// Test overrides of [`BURST`] / [`CRASH_GRACE`].
    burst: Option<Duration>,
    crash_grace: Option<Duration>,
    /// Game events this process follows (not stale).
    games: HashSet<String>,
    /// Instances maintained by this process.
    maintained: HashSet<PathBuf>,
    /// Test override of [`OK_MIN`].
    ok_min: Option<Duration>,
    /// Interrupted restores repaired at open, waiting for their event.
    recovered: Vec<journal::Recovered>,
    #[cfg(test)]
    pub(crate) fail_restore_at: Option<usize>,
    #[cfg(test)]
    pub(crate) crash_at: Option<restore::CrashAt>,
    #[cfg(test)]
    pub(crate) journal_fault: Option<restore::JournalFault>,
    /// A restore journal recovery cannot finish (unreadable, or a step failed): its path and
    /// the Russian reason. The next restore keeps it in `dxmod\replaced` and sets the build to
    /// a known state.
    journal_trouble: Option<(PathBuf, String)>,
    /// A repair waits ([`Hold`]): the instance, the time of the last try and why. Profile
    /// writes and launches wait; the worker tries again (unless the journal is unreadable).
    postponed: Option<(PathBuf, Instant, Hold)>,
    /// `started_ms` of a restore that failed in this session and could not be undone at once.
    failed_here: Option<i64>,
    /// Test hook told every [`restore::CrashAt`] point of a restore.
    #[cfg(test)]
    pub(crate) restore_hook: Option<Arc<dyn Fn(restore::CrashAt) + Send + Sync>>,
}

/// The event log of one instance, loaded.
struct Loaded {
    inst_dir: PathBuf,
    store: Store,
    events: Vec<EventRec>,
    /// Log size and time after our last read / write (a different value = reload).
    stamp: Option<(u64, SystemTime)>,
}

/// A burst of edits waiting to be recorded.
struct Pending {
    profile_dir: PathBuf,
    kind: TimelineEventKind,
    last: Instant,
}

/// What to record.
#[derive(Debug, Clone)]
pub(crate) struct Rec {
    pub kind: TimelineEventKind,
    pub title: Option<String>,
    pub detail: Option<String>,
    /// Record even when nothing changed by meaning.
    pub always: bool,
    pub pinned: bool,
    pub label: Option<String>,
    /// Recorded just before a game starts: a change of plugin files and INIs only is DXMod's
    /// own preparation (lists saved, missing INI keys added, as MO2 does); a change of mods was
    /// made outside DXMod.
    pub launch: bool,
    /// «Автоперегенерация»: the rebuild this event records.
    pub regen: Option<crate::regen::model::TimelineRegen>,
    /// Вкладка «INI»: the files the event changed (before / after blobs).
    pub file_edits: Vec<model::FileEditRec>,
    /// Store the state as it is even when it is the last snapshot's by meaning: the operation
    /// changed folders the diff does not count (a copy, a separator renamed, a mod folder put
    /// back from its copy), and a restore must find the folders of the snapshot before it.
    pub fresh: bool,
}

impl Rec {
    pub(crate) fn new(kind: TimelineEventKind) -> Rec {
        Rec {
            kind,
            title: None,
            detail: None,
            always: false,
            pinned: false,
            label: None,
            launch: false,
            regen: None,
            file_edits: Vec::new(),
            fresh: false,
        }
    }
}

/// Title of DXMod's own changes right before a launch (lists saved, missing INI keys).
pub const LAUNCH_PREP_TITLE: &str = "Подготовка к запуску";

thread_local! {
    /// The operation in progress on this thread: `Some(touched)`.
    static OP: RefCell<Option<bool>> = const { RefCell::new(None) };
}

/// One timeline event for a whole operation (see the module docs). Create it at the start of
/// the operation, never while holding the session lock; it records when finished or dropped.
pub(crate) struct TimelineOp<'a> {
    core: &'a Core,
    outer: bool,
    rec: Rec,
    finished: bool,
}

impl TimelineOp<'_> {
    pub(crate) fn set_kind(&mut self, kind: TimelineEventKind) {
        self.rec.kind = kind;
    }

    pub(crate) fn set_title(&mut self, title: impl Into<String>) {
        self.rec.title = Some(title.into());
    }

    pub(crate) fn set_detail(&mut self, detail: Option<String>) {
        self.rec.detail = detail;
    }

    /// Record even when the lists did not change (the operation changed mod files).
    pub(crate) fn always(&mut self) {
        self.rec.always = true;
    }

    /// [`Core::timeline_op`]'s event keeps the state as it is now ([`Rec::fresh`]).
    pub(crate) fn fresh(&mut self) {
        self.rec.always = true;
        self.rec.fresh = true;
    }

    /// «Автоперегенерация»: the rebuild badge of the event.
    pub(crate) fn set_regen(&mut self, regen: Option<crate::regen::model::TimelineRegen>) {
        self.rec.regen = regen;
    }

    /// Вкладка «INI»: the files the event changed (their before / after blobs stay live).
    pub(crate) fn set_file_edits(&mut self, edits: Vec<model::FileEditRec>) {
        self.rec.file_edits = edits;
    }

    /// Ends the operation without an event: it failed before it changed anything (a profile
    /// backup already noted it, so dropping it would record an event of a change that did not
    /// happen).
    pub(crate) fn discard(mut self) {
        self.finished = true;
        if self.outer {
            OP.with(|o| *o.borrow_mut() = None);
        }
    }

    /// Ends the operation without recording anything (a simulated power cut in tests: nothing
    /// after the cut may happen, not even the event).
    #[cfg(test)]
    pub(crate) fn abandon(mut self) {
        self.finished = true;
        if self.outer {
            OP.with(|o| *o.borrow_mut() = None);
        }
    }

    /// Ends the operation now; returns the recorded event.
    pub(crate) fn finish(mut self) -> Option<TimelineEvent> {
        self.finished = true;
        self.complete()
    }

    fn complete(&mut self) -> Option<TimelineEvent> {
        if !self.outer {
            return None;
        }
        let touched = OP.with(|o| o.borrow_mut().take()).unwrap_or(false);
        if !touched {
            return None;
        }
        self.core.timeline_record_now(self.rec.clone())
    }
}

impl Drop for TimelineOp<'_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        if std::thread::panicking() {
            if self.outer {
                OP.with(|o| *o.borrow_mut() = None);
            }
            return;
        }
        let _ = std::panic::catch_unwind(AssertUnwindSafe(|| self.complete()));
    }
}

impl Core {
    fn tl(&self) -> MutexGuard<'_, Inner> {
        lock(&self.timeline.inner)
    }

    fn tl_emit(&self, events: &[EventRec]) {
        for e in events {
            self.events.emit(
                EV_TIMELINE,
                serde_json::to_value(e.to_api()).unwrap_or(serde_json::Value::Null),
            );
        }
    }

    fn tl_new_id(&self, ms: i64) -> String {
        let n = self.timeline.counter.fetch_add(1, Ordering::Relaxed);
        format!("ev-{ms:x}-{:x}-{n:x}", std::process::id())
    }

    /// The loaded log of `inst` (re-read when another process changed it).
    fn tl_load<'a>(&self, inner: &'a mut Inner, inst: &Instance) -> AppResult<&'a mut Loaded> {
        let store = Store::new(timeline_dir(inst));
        let stamp = store.log_stamp();
        let fresh = match &inner.loaded {
            Some(l) => {
                !eq_fold(&l.inst_dir.to_string_lossy(), &inst.dir.to_string_lossy())
                    || l.stamp != stamp
            }
            None => true,
        };
        if fresh {
            let (records, skipped) = store
                .read_log()
                .map_err(|e| io_err("журнал не прочитан", e))?;
            if skipped > 0 {
                self.log(&format!(
                    "timeline: {skipped} damaged line(s) skipped in {}",
                    store.log_path().display()
                ));
            }
            if inner.loaded.as_ref().is_none_or(|l| {
                !eq_fold(&l.inst_dir.to_string_lossy(), &inst.dir.to_string_lossy())
            }) {
                inner.states.clear();
                inner.mods.clear();
            }
            inner.loaded = Some(Loaded {
                inst_dir: inst.dir.clone(),
                store,
                events: fold(records),
                stamp,
            });
        }
        Ok(inner.loaded.as_mut().expect("loaded"))
    }

    fn tl_append(&self, loaded: &mut Loaded, rec: LogRecord) -> AppResult<()> {
        loaded
            .store
            .append(&rec)
            .map_err(|e| io_err("событие не записано", e))?;
        loaded.stamp = loaded.store.log_stamp();
        match rec {
            LogRecord::Event(e) => loaded.events.push(e),
            other => {
                loaded.events = fold(
                    loaded
                        .events
                        .drain(..)
                        .map(LogRecord::Event)
                        .chain([other])
                        .collect(),
                )
            }
        }
        Ok(())
    }

    /// A stored snapshot (cached).
    fn tl_state(&self, inner: &mut Inner, id: &str) -> AppResult<Arc<State>> {
        if let Some(i) = inner.states.iter().position(|(k, _)| k == id) {
            let hit = inner.states.remove(i);
            let st = hit.1.clone();
            inner.states.push(hit);
            return Ok(st);
        }
        if !store::is_hash(id) {
            return Err(AppError::new("Неверный номер снимка."));
        }
        let store = inner
            .loaded
            .as_ref()
            .map(|l| l.store.clone())
            .ok_or_else(|| AppError::new("История сборки не загружена."))?;
        let st = Arc::new(load_state(&store, id).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                AppError::new("Снимок не найден: возможно, он удалён при очистке старой истории.")
            }
            _ => io_err("снимок не прочитан", e),
        })?);
        self.tl_cache(inner, id, st.clone());
        Ok(st)
    }

    fn tl_cache(&self, inner: &mut Inner, id: &str, st: Arc<State>) {
        inner.states.retain(|(k, _)| k != id);
        inner.states.push((id.to_string(), st));
        if inner.states.len() > STATE_CACHE {
            inner.states.remove(0);
        }
    }

    /// The newest event of `profile` that has a snapshot.
    fn tl_last(loaded: &Loaded, profile: &str) -> Option<EventRec> {
        loaded
            .events
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.snapshot.is_some() && e.kind != TimelineEventKind::Game && e.profile == profile
            })
            .max_by_key(|(i, e)| (e.ms, *i))
            .map(|(_, e)| e.clone())
    }

    /// The current state of the session's profile.
    fn tl_capture(&self, s: &Session, inner: &Inner) -> AppResult<State> {
        capture(
            &s.profile.name,
            &s.profile.dir,
            &s.instance.paths.mods,
            &inner.mods,
        )
        .map_err(|e| io_err("состояние сборки не прочитано", e))
    }

    /// Records `rec` for the current state of `s` (the caller holds the session lock). `None`
    /// when nothing changed by meaning and `rec.always` is off.
    fn tl_record(&self, s: &Session, inner: &mut Inner, rec: Rec) -> AppResult<Option<EventRec>> {
        if !allowed(&s.instance.dir) {
            return Ok(None);
        }
        let cur = self.tl_capture(s, inner)?;
        let last = Self::tl_last(self.tl_load(inner, &s.instance)?, &s.profile.name);
        let (d, last_id) = match &last {
            Some(e) => {
                let id = e.snapshot.clone().unwrap_or_default();
                let prev = self.tl_state(inner, &id);
                match prev {
                    Ok(prev) => {
                        let mut d = edits::diff_edited(
                            &prev,
                            &cur,
                            &id,
                            "current",
                            &edits::load(&s.instance),
                        );
                        leave_out_outside(&s.instance, &prev, &cur, &mut d);
                        // A rename DXMod made is no change «вне DXMod» (another profile opened
                        // after `renameMod`): the next event of that profile names it.
                        if rec.kind == TimelineEventKind::External {
                            d.mods_renamed.clear();
                            d.identical = diff::is_empty(&d);
                        }
                        (Some(d), Some(id))
                    }
                    Err(e) => {
                        self.log(&format!(
                            "timeline: last snapshot unreadable ({e}); recording a full one"
                        ));
                        (None, None)
                    }
                }
            }
            None => (None, None),
        };
        let identical = d.as_ref().is_some_and(|d| d.identical);
        if identical && !rec.always {
            return Ok(None);
        }
        let loaded = self.tl_load(inner, &s.instance)?;
        let reused = identical && !rec.fresh && last_id.is_some();
        let snapshot = match (&last_id, identical) {
            (Some(id), true) if !rec.fresh => id.clone(),
            _ => {
                store_state(&loaded.store, &cur)
                    .map_err(|e| io_err("снимок не сохранён", e))?
                    .0
            }
        };
        let mut kind = match &d {
            Some(d) => diff::refine_toggle(rec.kind, d),
            None => rec.kind,
        };
        let mut title = rec.title.clone();
        // Before a launch DXMod saves its lists (as MO2 does) and adds missing INI keys: a
        // change of plugin files and INIs only is that, a change of mods came from outside.
        if rec.launch
            && let Some(d) = &d
            && d.mods_added.is_empty()
            && d.mods_removed.is_empty()
            && d.mods_enabled.is_empty()
            && d.mods_disabled.is_empty()
            && d.mods_updated.is_empty()
            && d.mods_moved == 0
        {
            let plugins = !(d.plugins_added.is_empty()
                && d.plugins_removed.is_empty()
                && d.plugins_enabled.is_empty()
                && d.plugins_disabled.is_empty()
                && d.plugins_moved == 0);
            kind = if plugins {
                TimelineEventKind::Plugins
            } else {
                TimelineEventKind::PreflightFix
            };
            title = Some(LAUNCH_PREP_TITLE.into());
        }
        let empty = SnapshotDiff::default();
        let dd = d.as_ref().unwrap_or(&empty);
        let title = title.unwrap_or_else(|| diff::title(kind, dd));
        let from_diff = d.as_ref().and_then(diff::detail);
        let detail = match (rec.detail.clone(), from_diff) {
            (Some(a), Some(b)) => Some(format!("{a}; {b}")),
            (a, b) => a.or(b),
        }
        .map(|d| clip(&d, DETAIL_MAX));
        let ms = now_ms();
        let ev = EventRec {
            id: self.tl_new_id(ms),
            ms,
            at: iso(ms),
            kind,
            title,
            detail,
            profile: s.profile.name.clone(),
            snapshot: Some(snapshot.clone()),
            game: None,
            pinned: rec.pinned,
            label: rec.label.clone(),
            source: None,
            regen: rec.regen.clone(),
            file_edits: rec.file_edits.clone(),
        };
        let loaded = self.tl_load(inner, &s.instance)?;
        self.tl_append(loaded, LogRecord::Event(ev.clone()))?;
        // A reused snapshot keeps its own bytes: the state now is the same only by meaning
        // (`modlist.txt` may differ in a separator line), and a restore reads the cache.
        if !reused {
            self.tl_cache(inner, &snapshot, Arc::new(cur));
        }
        Ok(Some(ev))
    }

    /// Records the pending burst (only when it is due, with `only_due`). Needs the session lock.
    fn tl_flush_pending(&self, s: &Session, inner: &mut Inner, only_due: bool) -> Vec<EventRec> {
        let burst = inner.burst.unwrap_or(BURST);
        let take = inner.pending.as_ref().is_some_and(|p| {
            p.profile_dir == s.profile.dir && (!only_due || p.last.elapsed() >= burst)
        });
        if !take {
            if inner
                .pending
                .as_ref()
                .is_some_and(|p| p.profile_dir != s.profile.dir)
            {
                inner.pending = None; // the profile is gone; its burst was flushed at the switch
            }
            return Vec::new();
        }
        let Some(p) = inner.pending.take() else {
            return Vec::new();
        };
        match self.tl_record(s, inner, Rec::new(p.kind)) {
            Ok(e) => e.into_iter().collect(),
            Err(e) => {
                self.log(&format!("timeline: burst not recorded: {e}"));
                Vec::new()
            }
        }
    }

    /// The checks of a newly opened session (once per open / profile switch): stale game
    /// sessions, the first-time import and baseline, external changes.
    fn tl_ensure_checked(&self, s: &Session, inner: &mut Inner) -> Vec<EventRec> {
        if !inner.need_check || !allowed(&s.instance.dir) {
            return Vec::new();
        }
        inner.need_check = false;
        let mut out = Vec::new();
        match self.tl_check(s, inner, &mut out) {
            Ok(()) => {}
            Err(e) => self.log(&format!("timeline: check on open failed: {e}")),
        }
        out
    }

    fn tl_check(&self, s: &Session, inner: &mut Inner, out: &mut Vec<EventRec>) -> AppResult<()> {
        let following = inner.games.clone();
        let loaded = self.tl_load(inner, &s.instance)?;
        // 1. Game sessions an earlier DXMod did not see end.
        let stale: Vec<EventRec> = loaded
            .events
            .iter()
            .filter(|e| {
                e.game
                    .as_ref()
                    .is_some_and(|g| g.outcome == GameOutcome::Running)
                    && !following.contains(&e.id)
            })
            .cloned()
            .collect();
        for e in stale {
            let Some(mut g) = e.game.clone() else {
                continue;
            };
            let next_start = loaded
                .events
                .iter()
                .filter(|o| o.kind == TimelineEventKind::Game && o.ms > e.ms)
                .map(|o| o.ms)
                .min();
            let log = g.crash_dir.as_deref().and_then(|d| {
                crate::crashes::crash_log_since(Path::new(d), g.started_ms, next_start)
            });
            g.outcome = if log.is_some() {
                GameOutcome::Crash
            } else {
                GameOutcome::Unknown
            };
            g.crash_log = log.map(|p| p.display().to_string());
            let (title, detail) = game_texts(&g);
            self.tl_append(
                loaded,
                LogRecord::Game {
                    id: e.id.clone(),
                    title,
                    detail,
                    game: g,
                },
            )?;
            if let Some(updated) = loaded.events.iter().find(|x| x.id == e.id) {
                out.push(updated.clone());
            }
        }
        // 2. First open: old backups, then the baseline.
        let first = !loaded.store.log_path().exists();
        if first {
            let store = loaded.store.clone();
            let backups = crate::backup::backups_dir(&s.instance);
            let log = std::fs::read_to_string(self.paths.data_dir.join(r"logs\dxmod.log"))
                .unwrap_or_default();
            let reasons = migrate::backup_reasons(&log, &backups);
            let modlist = std::fs::read(s.profile.dir.join("modlist.txt")).ok();
            let mut ids = |ms: i64| self.tl_new_id(ms);
            let imported = migrate::import(
                &store,
                &backups,
                &reasons,
                &s.profile.name,
                modlist.as_deref(),
                &mut ids,
            )
            .map_err(|e| io_err("старые резервные копии не импортированы", e))?;
            for (name, why) in &imported.skipped {
                self.log(&format!("timeline: backup {name} not imported: {why}"));
            }
            let cur = self.tl_capture(s, inner)?;
            let (snap, written) =
                store_state(&store, &cur).map_err(|e| io_err("снимок не сохранён", e))?;
            let ms = now_ms();
            let baseline = EventRec {
                id: self.tl_new_id(ms),
                ms,
                at: iso(ms),
                kind: TimelineEventKind::Manual,
                title: BASELINE_TITLE.into(),
                detail: Some(baseline_detail(&cur, imported.events.len())),
                profile: s.profile.name.clone(),
                snapshot: Some(snap.clone()),
                game: None,
                pinned: false,
                label: None,
                source: None,
                regen: None,
                file_edits: Vec::new(),
            };
            let mut records: Vec<LogRecord> =
                imported.events.into_iter().map(LogRecord::Event).collect();
            records.push(LogRecord::Event(baseline));
            // One atomic write: a crash in the middle never leaves half an import.
            store
                .rewrite_log(&records)
                .map_err(|e| io_err("журнал не записан", e))?;
            self.log(&format!(
                "timeline: started for {} ({} old backups imported, baseline {} objects / {} bytes)",
                s.instance.dir.display(),
                records.len() - 1,
                written.objects,
                written.bytes
            ));
            inner.loaded = None;
            let loaded = self.tl_load(inner, &s.instance)?;
            out.extend(loaded.events.iter().cloned());
            self.tl_cache(inner, &snap, Arc::new(cur));
            return Ok(());
        }
        // 3. Restores a power cut interrupted, repaired before this session was built.
        let recovered: Vec<journal::Recovered> = std::mem::take(&mut inner.recovered);
        for r in recovered {
            let failed_here = inner.failed_here == Some(r.started_ms);
            let loaded = self.tl_load(inner, &s.instance)?;
            // Finished forward after its event was already written: no second event.
            let recorded = r.forward
                && loaded.events.iter().any(|e| {
                    e.kind == TimelineEventKind::Restore
                        && e.profile == r.profile
                        && e.ms >= r.started_ms
                });
            if recorded {
                continue;
            }
            let title = if r.forward {
                format!(
                    "{} завершён после перезапуска",
                    restore::restore_title(r.snapshot_ms)
                )
            } else if failed_here {
                INCOMPLETE_BACK_TITLE.to_string()
            } else {
                RECOVERED_BACK_TITLE.to_string()
            };
            let mut detail = vec![format!("Прерван на шаге «{}»", phase_text(r.phase))];
            detail.extend(r.notes.iter().cloned());
            let detail = Some(clip(&detail.join("; "), DETAIL_MAX));
            if r.profile == s.profile.name {
                let rec = Rec {
                    title: Some(title),
                    detail,
                    always: true,
                    ..Rec::new(TimelineEventKind::Restore)
                };
                if let Some(e) = self.tl_record(s, inner, rec)? {
                    out.push(e);
                }
            } else {
                // Another profile's restore: its files are repaired; the event has no snapshot.
                let ms = now_ms();
                let ev = EventRec {
                    id: self.tl_new_id(ms),
                    ms,
                    at: iso(ms),
                    kind: TimelineEventKind::Restore,
                    title,
                    detail,
                    profile: r.profile.clone(),
                    snapshot: None,
                    game: None,
                    pinned: false,
                    label: None,
                    source: None,
                    regen: None,
                    file_edits: Vec::new(),
                };
                self.tl_append(loaded, LogRecord::Event(ev.clone()))?;
                out.push(ev);
            }
        }
        // An interrupted restore that cannot be finished automatically: said once per journal.
        if let Some((path, why)) = inner.journal_trouble.clone() {
            let loaded = self.tl_load(inner, &s.instance)?;
            let detail = format!(
                "Журнал {} ({why}). Проверьте списки модов и плагинов. Чтобы вернуть сборку в \
                 известное состояние, откатитесь на любой снимок: журнал при этом будет сохранён \
                 в dxmod\\replaced.",
                path.display()
            );
            let path_text = path.display().to_string();
            let known = loaded.events.iter().any(|e| {
                e.title == JOURNAL_TROUBLE_TITLE
                    && e.detail.as_deref().is_some_and(|d| d.contains(&path_text))
            });
            if !known {
                let ms = now_ms();
                let ev = EventRec {
                    id: self.tl_new_id(ms),
                    ms,
                    at: iso(ms),
                    kind: TimelineEventKind::Manual,
                    title: JOURNAL_TROUBLE_TITLE.into(),
                    detail: Some(clip(&detail, DETAIL_MAX * 2)),
                    profile: s.profile.name.clone(),
                    snapshot: None,
                    game: None,
                    pinned: false,
                    label: None,
                    source: None,
                    regen: None,
                    file_edits: Vec::new(),
                };
                self.tl_append(loaded, LogRecord::Event(ev.clone()))?;
                out.push(ev);
            }
        }
        let loaded = self.tl_load(inner, &s.instance)?;
        // 4. A profile seen for the first time: its baseline; else changes made outside DXMod.
        let has_last = Self::tl_last(loaded, &s.profile.name).is_some();
        let rec = if has_last {
            Rec {
                title: Some(EXTERNAL_TITLE.into()),
                ..Rec::new(TimelineEventKind::External)
            }
        } else {
            Rec {
                title: Some(BASELINE_TITLE.into()),
                always: true,
                ..Rec::new(TimelineEventKind::Manual)
            }
        };
        if let Some(e) = self.tl_record(s, inner, rec)? {
            out.push(e);
        }
        Ok(())
    }

    // ------------------------------------------------------------------ hooks

    /// Called by the profile backup functions before every DXMod write of the profile (with
    /// the session lock held): marks the operation of this thread touched, or adds the write to
    /// the burst of its kind (recording a pending burst of another kind first).
    pub(crate) fn timeline_note(&self, s: &Session, why: &str) {
        if OP.with(|o| {
            let mut o = o.borrow_mut();
            match o.as_mut() {
                Some(t) => {
                    *t = true;
                    true
                }
                None => false,
            }
        }) {
            return;
        }
        if why == reason::LAUNCH || !allowed(&s.instance.dir) {
            return;
        }
        let kind = migrate::kind_of_reason(why);
        let mut out = Vec::new();
        {
            let mut inner = self.tl();
            out.extend(self.tl_ensure_checked(s, &mut inner));
            let other = inner
                .pending
                .as_ref()
                .is_some_and(|p| p.kind != kind || p.profile_dir != s.profile.dir);
            if other {
                out.extend(self.tl_flush_pending(s, &mut inner, false));
                inner.pending = None;
            }
            match inner.pending.as_mut() {
                Some(p) => p.last = Instant::now(),
                None => {
                    inner.pending = Some(Pending {
                        profile_dir: s.profile.dir.clone(),
                        kind,
                        last: Instant::now(),
                    })
                }
            }
        }
        self.timeline.wake.notify();
        self.tl_emit(&out);
    }

    /// Starts an operation of `kind` on this thread (see [`TimelineOp`]). Must not be called
    /// with the session lock held. A pending burst is recorded first.
    pub(crate) fn timeline_op(&self, kind: TimelineEventKind) -> TimelineOp<'_> {
        let outer = OP.with(|o| {
            let mut o = o.borrow_mut();
            if o.is_some() {
                false
            } else {
                *o = Some(false);
                true
            }
        });
        if outer {
            self.timeline_flush_now();
        }
        TimelineOp {
            core: self,
            outer,
            rec: Rec::new(kind),
            finished: false,
        }
    }

    /// Records `rec` now for the open session (a pending burst first). Must not be called with
    /// the session lock held.
    pub(crate) fn timeline_record_now(&self, rec: Rec) -> Option<TimelineEvent> {
        let r = self.with_session(|s| {
            let mut inner = self.tl();
            let mut out = self.tl_ensure_checked(s, &mut inner);
            out.extend(self.tl_flush_pending(s, &mut inner, false));
            let ev = self.tl_record(s, &mut inner, rec)?;
            out.extend(ev.clone());
            Ok((out, ev))
        });
        match r {
            Ok((out, ev)) => {
                self.tl_emit(&out);
                ev.map(|e| e.to_api())
            }
            Err(e) => {
                self.log(&format!("timeline: event not recorded: {e}"));
                None
            }
        }
    }

    /// Records the pending burst now (tests; before a profile switch and the app's close).
    pub fn timeline_flush_now(&self) {
        let out = self
            .with_session(|s| {
                let mut inner = self.tl();
                let mut out = self.tl_ensure_checked(s, &mut inner);
                out.extend(self.tl_flush_pending(s, &mut inner, false));
                Ok(out)
            })
            .unwrap_or_default();
        self.tl_emit(&out);
    }

    /// Records the pending burst now, with the session lock held by the caller (before a
    /// launch writes the profile).
    pub(crate) fn timeline_flush_locked(&self, s: &Session) {
        let out = {
            let mut inner = self.tl();
            let mut out = self.tl_ensure_checked(s, &mut inner);
            out.extend(self.tl_flush_pending(s, &mut inner, false));
            out
        };
        self.tl_emit(&out);
    }

    /// Before another session replaces the open one: its burst is recorded, the new one will
    /// be checked. Must not be called with the session lock held.
    pub(crate) fn timeline_session_changing(&self) {
        self.timeline_flush_now();
        let mut inner = self.tl();
        inner.pending = None;
        inner.need_check = true;
    }

    /// After a session was opened: runs the open checks now, starts the burst worker and, at
    /// most once a day, retention + GC in the background.
    pub(crate) fn timeline_session_opened(self: &Arc<Self>) {
        self.tl_start_worker();
        self.timeline_flush_now(); // runs the open checks
        let inst = self
            .with_session(|s| Ok((s.instance.clone(), s.profile.name.clone())))
            .ok();
        let Some((inst, profile)) = inst.filter(|(i, _)| allowed(&i.dir)) else {
            return;
        };
        let due = {
            let mut inner = self.tl();
            let first = inner.maintained.insert(inst.dir.clone());
            let stamp = timeline_dir(&inst).join("maintained.stamp");
            first
                && std::fs::metadata(&stamp)
                    .and_then(|m| m.modified())
                    .map_or(true, |t| {
                        t.elapsed().unwrap_or_default() >= MAINTENANCE_EVERY
                    })
        };
        if due {
            let weak = Arc::downgrade(self);
            let _ = std::thread::Builder::new()
                .name("dxmod-timeline-gc".into())
                .spawn(move || {
                    if let Some(core) = weak.upgrade() {
                        core.timeline_maintain(&inst, &profile);
                    }
                });
        }
    }

    fn tl_start_worker(self: &Arc<Self>) {
        if self.timeline.worker.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak: Weak<Core> = Arc::downgrade(self);
        let wake = self.timeline.wake.clone();
        let spawned = std::thread::Builder::new()
            .name("dxmod-timeline".into())
            .spawn(move || timeline_worker(weak, wake));
        if spawned.is_err() {
            self.timeline.worker.store(false, Ordering::SeqCst);
        }
    }

    /// One step of the burst worker: records a due burst; returns how long to wait.
    fn tl_worker_step(&self) -> Duration {
        let wait = {
            let inner = self.tl();
            let burst = inner.burst.unwrap_or(BURST);
            match &inner.pending {
                None => return Duration::from_secs(1),
                Some(p) => burst.saturating_sub(p.last.elapsed()),
            }
        };
        if !wait.is_zero() {
            return wait;
        }
        match self.with_session(|s| {
            let mut inner = self.tl();
            Ok(self.tl_flush_pending(s, &mut inner, true))
        }) {
            Ok(out) => self.tl_emit(&out),
            Err(_) => self.tl().pending = None,
        }
        Duration::from_millis(50)
    }

    /// Retention and GC of `inst`'s timeline. Power-cut safe: the shortened log is durable
    /// (write-through rename) before GC removes anything, and GC removes only objects the log
    /// no longer names. Nothing runs while a restore journal exists (its blobs are named only
    /// there). When a kept snapshot cannot be read, GC stops for good and a warning event is
    /// recorded once for `profile`.
    pub(crate) fn timeline_maintain(&self, inst: &Instance, profile: &str) {
        let mut inner = self.tl();
        let loaded = match self.tl_load(&mut inner, inst) {
            Ok(l) => l,
            Err(e) => {
                self.log(&format!("timeline: maintenance skipped: {e}"));
                return;
            }
        };
        if loaded.store.root().join(journal::JOURNAL).exists() {
            self.log("timeline: maintenance skipped: an interrupted restore is not repaired yet");
            return;
        }
        let dropped = retention::to_drop(&loaded.events, now_ms());
        if !dropped.is_empty() {
            let keep: Vec<LogRecord> = loaded
                .events
                .iter()
                .filter(|e| !dropped.contains(&e.id))
                .cloned()
                .map(LogRecord::Event)
                .collect();
            if let Err(e) = loaded.store.rewrite_log(&keep) {
                self.log(&format!("timeline: retention not applied: {e}"));
                return;
            }
            loaded.events.retain(|e| !dropped.contains(&e.id));
            loaded.stamp = loaded.store.log_stamp();
        }
        let mut live: Vec<String> = loaded
            .events
            .iter()
            .filter_map(|e| e.snapshot.clone())
            .collect();
        live.extend(retention::protected_snapshots(&loaded.events));
        live.sort();
        live.dedup();
        // Вкладка «INI»: the before / after copies of edited INIs are live while their event is.
        let mut blobs: Vec<String> = loaded
            .events
            .iter()
            .flat_map(|e| e.file_edits.iter())
            .flat_map(|f| [f.before.clone(), f.after.clone()])
            .collect();
        blobs.sort();
        blobs.dedup();
        let mut warned: Option<EventRec> = None;
        match loaded.store.gc_keeping(&live, &blobs, GC_MIN_AGE) {
            Ok(st) => {
                let stamp = loaded.store.root().join("maintained.stamp");
                let _ = std::fs::write(&stamp, iso(now_ms()));
                self.log(&format!(
                    "timeline: maintenance: {} events dropped, {} objects removed ({} bytes), {} kept",
                    dropped.len(),
                    st.removed,
                    st.removed_bytes,
                    st.kept
                ));
            }
            Err(e) => {
                self.log(&format!(
                    "timeline: GC skipped (a kept snapshot is unreadable: {e})"
                ));
                let detail = format!(
                    "Снимок истории не читается ({e}). Пока он в ленте, старые снимки не удаляются \
                     и история только растёт. Остальные снимки целы."
                );
                let known = loaded
                    .events
                    .iter()
                    .any(|x| x.title == GC_WARNING_TITLE && x.detail.as_deref() == Some(&detail));
                if !known {
                    let ms = now_ms();
                    let ev = EventRec {
                        id: self.tl_new_id(ms),
                        ms,
                        at: iso(ms),
                        kind: TimelineEventKind::Manual,
                        title: GC_WARNING_TITLE.into(),
                        detail: Some(detail),
                        profile: profile.to_string(),
                        snapshot: None,
                        game: None,
                        pinned: false,
                        label: None,
                        source: None,
                        regen: None,
                        file_edits: Vec::new(),
                    };
                    match self.tl_append(loaded, LogRecord::Event(ev.clone())) {
                        Ok(()) => warned = Some(ev),
                        Err(e) => self.log(&format!("timeline: GC warning not recorded: {e}")),
                    }
                }
            }
        }
        inner.states.clear();
        drop(inner);
        self.tl_emit(warned.as_slice());
    }

    /// Repairs a restore a power cut interrupted (see [`journal`]), before the session of
    /// `inst` is built from its files. Postponed (journal kept, profile writes and launches
    /// refused, retried by the worker) while MO2 or the game runs. A journal that cannot be read
    /// or finished is reported in the timeline (once) and left for the next restore.
    pub(crate) fn timeline_recover_instance(&self, inst: &Instance) {
        // Never while this DXMod restores: its journal is live, not interrupted.
        if !allowed(&inst.dir) || self.timeline.restoring() {
            return;
        }
        let path = timeline_dir(inst).join(journal::JOURNAL);
        let j = match journal::RestoreJournal::load(&path) {
            Ok(Some(j)) => j,
            Ok(None) => {
                // A restore that ended without its staging folder removed (a cut in between).
                journal::sweep_staging(&instance_data_dir(inst).join(crate::install::STAGING_DIR));
                let mut inner = self.tl();
                inner.postponed = None;
                inner.journal_trouble = None;
                return;
            }
            Err(e) => {
                self.log(&format!(
                    "timeline: restore journal {} unreadable ({e}); the next restore keeps it in dxmod\\replaced",
                    path.display()
                ));
                let mut inner = self.tl();
                inner.postponed = Some((inst.dir.clone(), Instant::now(), Hold::Unreadable));
                inner.journal_trouble = Some((path, format!("журнал не читается: {e}")));
                return;
            }
        };
        if inst.mo2_running().unwrap_or(true)
            || crate::launch::GAME_PROCESSES
                .iter()
                .any(|n| !self.procs.pids_by_name(n).is_empty())
        {
            self.log("timeline: interrupted restore not repaired yet: MO2 or the game is running");
            self.tl().postponed = Some((inst.dir.clone(), Instant::now(), Hold::Busy));
            return;
        }
        let mut inner = self.tl();
        let store = Store::new(timeline_dir(inst));
        let r = journal::recover(&store, &j);
        self.log(&format!(
            "timeline: interrupted restore of {} (phase {:?}) {}: {:?}",
            j.snapshot,
            j.phase,
            if r.forward { "finished" } else { "rolled back" },
            r.notes
        ));
        if r.problems == 0 {
            inner.journal_trouble = None;
            inner.postponed = None;
            if let Err(e) = journal::finish(&path, &j) {
                self.log(&format!("timeline: restore journal not removed: {e}"));
            }
        } else {
            self.log("timeline: the restore journal is kept: tried again every few seconds");
            inner.postponed = Some((inst.dir.clone(), Instant::now(), Hold::Incomplete));
            inner.journal_trouble = Some((
                path,
                format!(
                    "не удалось: {}",
                    r.notes
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            ));
        }
        inner.states.clear();
        inner.mods.clear();
        inner.recovered.push(r);
    }

    /// The reason a restore journal at `path` cannot be finished automatically, if so.
    pub(crate) fn journal_trouble(&self, path: &Path) -> Option<String> {
        self.tl()
            .journal_trouble
            .as_ref()
            .filter(|(p, _)| eq_fold(&p.to_string_lossy(), &path.to_string_lossy()))
            .map(|(_, why)| why.clone())
    }

    /// The troubled journal was set aside by a new restore: nothing waits any more.
    pub(crate) fn clear_journal_trouble(&self) {
        let mut inner = self.tl();
        inner.journal_trouble = None;
        inner.postponed = None;
    }

    /// A restore failed in this session and its rollback has problems: writes and launches
    /// wait, the worker repairs it, a restore also ends it.
    pub(crate) fn timeline_hold_incomplete(
        &self,
        inst_dir: &Path,
        journal: &Path,
        started_ms: i64,
        why: String,
    ) {
        let mut inner = self.tl();
        inner.postponed = Some((inst_dir.to_path_buf(), Instant::now(), Hold::Incomplete));
        inner.journal_trouble = Some((journal.to_path_buf(), why));
        inner.failed_here = Some(started_ms);
    }

    /// Why a repair waits, if one does.
    pub(crate) fn timeline_hold(&self) -> Option<Hold> {
        self.tl().postponed.as_ref().map(|(_, _, h)| *h)
    }

    /// Refuses profile writes and launches while a repair waits ([`Hold`]).
    pub(crate) fn timeline_writes_allowed(&self) -> AppResult<()> {
        match self.timeline_hold() {
            Some(h) => Err(AppError::new(h.text())),
            None => Ok(()),
        }
    }

    /// Tries a postponed recovery again (every [`RETRY_EVERY`]) once MO2 and the game are gone,
    /// then reloads the session from the repaired files.
    fn tl_retry_postponed(self: &Arc<Self>) {
        if self.timeline.restoring() {
            return;
        }
        let dir = {
            let mut inner = self.tl();
            match inner.postponed.as_mut() {
                // An unreadable journal does not get better by trying: a restore ends it.
                Some((dir, last, hold))
                    if *hold != Hold::Unreadable && last.elapsed() >= RETRY_EVERY =>
                {
                    *last = Instant::now();
                    dir.clone()
                }
                _ => return,
            }
        };
        let reloaded = self.with_session_mut(|s| {
            if !eq_fold(&s.instance.dir.to_string_lossy(), &dir.to_string_lossy()) {
                self.tl().postponed = None;
                return Ok(false);
            }
            self.timeline_recover_instance(&s.instance);
            if self.tl().postponed.is_some() {
                return Ok(false); // still running
            }
            *s = self.build_session(s.instance.clone(), &s.profile.name)?;
            Ok(true)
        });
        match reloaded {
            Ok(true) => {
                self.log("timeline: postponed recovery done, the build is read again");
                self.tl().need_check = true;
                self.timeline_flush_now(); // records the recovery event
                self.events.mods_changed();
                self.request_rebuild();
                self.sort_session_changed();
            }
            Ok(false) => {}
            Err(e) => self.log(&format!("timeline: postponed recovery: {e}")),
        }
    }

    // ------------------------------------------------------------------- games

    /// Before a game starts (session lock held, after the profile flush): records a pending
    /// burst and, when the state differs from the last snapshot, a change event, so the launch
    /// snapshot is the newest event's. Returns what the game event needs.
    pub(crate) fn timeline_launch_snapshot(&self, s: &Session) -> Option<GameStart> {
        if !allowed(&s.instance.dir) {
            return None;
        }
        let mut inner = self.tl();
        let mut out = self.tl_ensure_checked(s, &mut inner);
        out.extend(self.tl_flush_pending(s, &mut inner, false));
        let rec = Rec {
            title: Some(EXTERNAL_TITLE.into()),
            launch: true,
            ..Rec::new(TimelineEventKind::External)
        };
        if let Err(e) = self.tl_record(s, &mut inner, rec).map(|e| out.extend(e)) {
            self.log(&format!("timeline: launch snapshot not recorded: {e}"));
        }
        let snapshot = inner
            .loaded
            .as_ref()
            .and_then(|l| Self::tl_last(l, &s.profile.name))
            .and_then(|e| e.snapshot);
        drop(inner);
        self.tl_emit(&out);
        Some(GameStart {
            instance: s.instance.clone(),
            profile: s.profile.name.clone(),
            snapshot,
            hunt_step: None,
            try_on: None,
        })
    }

    /// The game event of a hunt step: recorded under the test profile (never the user's), with
    /// no launch snapshot, so it never counts as a «last working build» of the real profile.
    pub(crate) fn timeline_hunt_start(&self, s: &Session, step: u32) -> Option<GameStart> {
        allowed(&s.instance.dir).then(|| GameStart {
            instance: s.instance.clone(),
            profile: s.profile.name.clone(),
            snapshot: None,
            hunt_step: Some(step),
            try_on: None,
        })
    }

    /// The game event of a «Примерочная» run: recorded under the try-on profile, with no launch
    /// snapshot (never a «last working build» of the real profile), titled «Примерка «X» — …».
    pub(crate) fn timeline_tryon_start(&self, s: &Session, id: &str, title: &str) -> Option<GameStart> {
        allowed(&s.instance.dir).then(|| GameStart {
            instance: s.instance.clone(),
            profile: s.profile.name.clone(),
            snapshot: None,
            hunt_step: None,
            try_on: Some(crate::tryon::model::TryOnTag { id: id.to_string(), title: title.to_string() }),
        })
    }

    /// Records a note without a snapshot under `profile` (the crash hunter's end).
    pub(crate) fn timeline_note_event(
        &self,
        inst: &Instance,
        profile: &str,
        title: &str,
        detail: Option<String>,
    ) -> Option<TimelineEvent> {
        self.timeline_note_event_of(inst, profile, TimelineEventKind::Manual, title, detail)
    }

    /// [`Core::timeline_note_event`] of another kind («Примерочная»'s discard note: `try-on`).
    pub(crate) fn timeline_note_event_of(
        &self,
        inst: &Instance,
        profile: &str,
        kind: TimelineEventKind,
        title: &str,
        detail: Option<String>,
    ) -> Option<TimelineEvent> {
        if !allowed(&inst.dir) {
            return None;
        }
        let ms = now_ms();
        let ev = EventRec {
            id: self.tl_new_id(ms),
            ms,
            at: iso(ms),
            kind,
            title: title.to_string(),
            detail: detail.map(|d| clip(&d, DETAIL_MAX)),
            profile: profile.to_string(),
            snapshot: None,
            game: None,
            pinned: false,
            label: None,
            source: None,
            regen: None,
            file_edits: Vec::new(),
        };
        let mut inner = self.tl();
        let r = self
            .tl_load(&mut inner, inst)
            .and_then(|l| self.tl_append(l, LogRecord::Event(ev.clone())));
        drop(inner);
        match r {
            Ok(()) => {
                self.tl_emit(std::slice::from_ref(&ev));
                Some(ev.to_api())
            }
            Err(e) => {
                self.log(&format!("timeline: note not recorded: {e}"));
                None
            }
        }
    }

    /// Records `rec` with a snapshot of `profile` of `inst` as it is now — a profile DXMod made
    /// that is not the session's («Рецепты» D2: the new profile of a recipe). For a profile
    /// without events this is its first snapshot, so a later open of it compares with it (no
    /// «Начало истории», no external change). Recorded always (`rec.always` is not looked at).
    /// Takes only the timeline lock (never call it with the session lock held either way).
    pub(crate) fn timeline_record_profile(
        &self,
        inst: &Instance,
        profile: &str,
        rec: Rec,
    ) -> Option<TimelineEvent> {
        if !allowed(&inst.dir) {
            return None;
        }
        let mut inner = self.tl();
        let r = (|| -> AppResult<EventRec> {
            let cur = capture(profile, &inst.profile_dir(profile), &inst.paths.mods, &inner.mods)
                .map_err(|e| io_err("состояние профиля не прочитано", e))?;
            let loaded = self.tl_load(&mut inner, inst)?;
            let (snapshot, _) =
                store_state(&loaded.store, &cur).map_err(|e| io_err("снимок не сохранён", e))?;
            let ms = now_ms();
            let ev = EventRec {
                id: self.tl_new_id(ms),
                ms,
                at: iso(ms),
                kind: rec.kind,
                title: rec
                    .title
                    .clone()
                    .unwrap_or_else(|| diff::title(rec.kind, &SnapshotDiff::default())),
                detail: rec.detail.as_deref().map(|d| clip(d, DETAIL_MAX)),
                profile: profile.to_string(),
                snapshot: Some(snapshot.clone()),
                game: None,
                pinned: false,
                label: None,
                source: None,
                regen: None,
                file_edits: Vec::new(),
            };
            self.tl_append(loaded, LogRecord::Event(ev.clone()))?;
            self.tl_cache(&mut inner, &snapshot, Arc::new(cur));
            Ok(ev)
        })();
        drop(inner);
        match r {
            Ok(ev) => {
                self.tl_emit(std::slice::from_ref(&ev));
                Some(ev.to_api())
            }
            Err(e) => {
                self.log(&format!("timeline: event of profile {profile} not recorded: {e}"));
                None
            }
        }
    }

    /// Adds `folders` to [`OUTSIDE_FILE`]: mod folders DXMod adds to or takes out of the mods
    /// folder without touching the other profiles (their timelines do not count them as changes
    /// while they do not enable them). Written crash-safely; a failure is only logged.
    pub(crate) fn timeline_folders_outside(&self, inst: &Instance, folders: &[String]) {
        if !allowed(&inst.dir) || folders.is_empty() {
            return;
        }
        // One writer at a time: the timeline's own lock.
        let _inner = self.tl();
        let mut names = outside_names(inst);
        let mut seen: HashSet<String> = names
            .iter()
            .map(|n| doryx_core::text::fold_case(n).into_owned())
            .collect();
        let before = names.len();
        for f in folders {
            if seen.insert(doryx_core::text::fold_case(f).into_owned()) {
                names.push(f.clone());
            }
        }
        if names.len() == before {
            return;
        }
        let path = timeline_dir(inst).join(OUTSIDE_FILE);
        let data = serde_json::json!({ "format": OUTSIDE_FORMAT, "version": 1, "folders": names });
        let r = std::fs::create_dir_all(timeline_dir(inst)).and_then(|()| {
            store::write_durable(&path, &serde_json::to_vec_pretty(&data).unwrap_or_default())
        });
        if let Err(e) = r {
            self.log(&format!("timeline: {} not written: {e}", path.display()));
        }
    }

    /// A folder of [`OUTSIDE_FILE`] renamed (`renameMod`): its new name is added too.
    pub(crate) fn timeline_outside_follow(&self, inst: &Instance, from: &str, to: &str) {
        if outside_names(inst).iter().any(|n| eq_fold(n, from)) {
            self.timeline_folders_outside(inst, &[to.to_string()]);
        }
    }

    /// Adds to [`edits::FILE`] (see [`edits`]): a rename, a version set by hand or a swap of a
    /// mod folder by a copy. Written crash-safely under the timeline lock; a failure is logged.
    pub(crate) fn timeline_list_edit(&self, inst: &Instance, f: impl FnOnce(&mut edits::ListEdits)) {
        if !allowed(&inst.dir) {
            return;
        }
        let _inner = self.tl();
        let mut e = edits::load(inst);
        let before = e.clone();
        f(&mut e);
        if e == before {
            return;
        }
        e.format = edits::FORMAT.into();
        e.version = 1;
        let path = edits::path(inst);
        let r = std::fs::create_dir_all(timeline_dir(inst)).and_then(|()| {
            store::write_durable(&path, &serde_json::to_vec_pretty(&e).unwrap_or_default())
        });
        if let Err(err) = r {
            self.log(&format!("timeline: {} not written: {err}", path.display()));
        }
    }

    /// Records a folder rename ([`edits`]).
    pub(crate) fn timeline_note_rename(&self, inst: &Instance, from: &str, to: &str) {
        let ms = now_ms();
        self.timeline_list_edit(inst, |e| {
            e.renames.push(edits::RenameRec { from: from.into(), to: to.into(), ms })
        });
    }

    /// A profile renamed (`renameProfile`; its folder already has the new name): the events of
    /// `from` become `to`'s (the log rewritten at once, temp file + write-through rename, as
    /// retention does), the rename is kept in [`edits`] so a restore of a snapshot taken before it
    /// is allowed in `to`. For the open profile (`active`) a pending burst is dropped (recorded
    /// before the rename) and the next open check runs for the new session. A failure is logged:
    /// the profile is renamed either way.
    pub(crate) fn timeline_profile_renamed(&self, inst: &Instance, from: &str, to: &str, active: bool) {
        if !allowed(&inst.dir) {
            return;
        }
        {
            let mut inner = self.tl();
            let store = Store::new(timeline_dir(inst));
            if store.log_path().exists() {
                match store.read_log() {
                    Ok((records, skipped)) => {
                        let mut any = false;
                        let records: Vec<LogRecord> = records
                            .into_iter()
                            .map(|r| match r {
                                LogRecord::Event(mut e) if eq_fold(&e.profile, from) => {
                                    e.profile = to.to_string();
                                    any = true;
                                    LogRecord::Event(e)
                                }
                                other => other,
                            })
                            .collect();
                        if any {
                            match store.rewrite_log(&records) {
                                Ok(()) if skipped > 0 => self.log(&format!(
                                    "timeline: {skipped} damaged line(s) dropped renaming profile «{from}»"
                                )),
                                Ok(()) => {}
                                Err(e) => self.log(&format!("timeline: events of profile «{from}» not renamed: {e}")),
                            }
                        }
                    }
                    Err(e) => self.log(&format!("timeline: log not read to rename profile «{from}»: {e}")),
                }
            }
            inner.loaded = None;
            if active {
                inner.pending = None;
                inner.need_check = true;
            }
        }
        let ms = now_ms();
        self.timeline_list_edit(inst, |e| {
            e.profiles.push(edits::RenameRec { from: from.into(), to: to.into(), ms })
        });
    }

    /// Records a `meta.ini` version set by hand ([`edits`]); values as a snapshot holds them.
    pub(crate) fn timeline_note_version(&self, inst: &Instance, name: &str, from: Option<String>, to: Option<String>) {
        let (from, to) = (capture::clean(from), capture::clean(to));
        if from == to {
            return;
        }
        let ms = now_ms();
        self.timeline_list_edit(inst, |e| {
            e.versions.push(edits::VersionRec { name: name.into(), from, to, ms })
        });
    }

    /// Records a mod folder replaced by a copy, the old folder kept at `kept` ([`edits`]).
    pub(crate) fn timeline_note_swap(&self, inst: &Instance, name: &str, kept: &Path) {
        let ms = now_ms();
        self.timeline_list_edit(inst, |e| {
            e.swaps.push(edits::SwapRec { name: name.into(), kept: kept.display().to_string(), ms })
        });
    }

    /// Records a plugin moved inside mod folder `name` from `from` to `to` (relative, `\`;
    /// `setPluginOptional`, [`edits`]): a restore of an earlier snapshot puts it back.
    pub(crate) fn timeline_note_move(&self, inst: &Instance, name: &str, from: &str, to: &str) {
        let ms = now_ms();
        self.timeline_list_edit(inst, |e| {
            e.moves.push(edits::MoveRec { name: name.into(), from: from.into(), to: to.into(), ms })
        });
    }

    /// The shortest game that counts as «нормально» ([`OK_MIN`], shorter in tests).
    pub(crate) fn timeline_ok_min(&self) -> Duration {
        self.tl().ok_min.unwrap_or(OK_MIN)
    }

    /// The game is running: records its `running` event. Returns the event id.
    pub(crate) fn timeline_game_started(
        &self,
        start: &GameStart,
        exe: &str,
        crash_dir: &Path,
    ) -> Option<String> {
        let ms = now_ms();
        let game = GameRec {
            exe: exe.to_string(),
            started_ms: ms,
            duration_ms: None,
            outcome: GameOutcome::Running,
            crash_log: None,
            exit_code: None,
            game_seen: None,
            launch_snapshot: start.snapshot.clone(),
            crash_dir: Some(crash_dir.display().to_string()),
            hunt_step: start.hunt_step,
            try_on: start.try_on.clone(),
            steam_fail: None,
            pulse: None,
        };
        let (title, detail) = game_texts(&game);
        let ev = EventRec {
            id: self.tl_new_id(ms),
            ms,
            at: iso(ms),
            kind: TimelineEventKind::Game,
            title,
            detail,
            profile: start.profile.clone(),
            snapshot: None,
            game: Some(game),
            pinned: false,
            label: None,
            source: None,
            regen: None,
            file_edits: Vec::new(),
        };
        let mut inner = self.tl();
        let r = self
            .tl_load(&mut inner, &start.instance)
            .and_then(|l| self.tl_append(l, LogRecord::Event(ev.clone())));
        if let Err(e) = r {
            self.log(&format!("timeline: game event not recorded: {e}"));
            return None;
        }
        inner.games.insert(ev.id.clone());
        drop(inner);
        self.tl_emit(std::slice::from_ref(&ev));
        Some(ev.id)
    }

    /// The game ended: duration and outcome. `exit` is the game's own exit (`SkyrimSE.exe`,
    /// not its loader); the duration is its own run time when known (not its loader's, not
    /// Steam's). `crash`: a new crash log, or a crash exit code. A start that failed because
    /// of Steam ([`steam_fail`]) is `unknown` with its own title. `ok`: the game exited with
    /// code 0 after at least [`OK_MIN`]. Anything else is `unknown` with the reason in the
    /// title. An `ok` or `unknown` session is watched for [`CRASH_GRACE`] more for a late crash
    /// log (which also changes the «Пульс» session of the game). Returns the outcome recorded
    /// (`None`: the event was not updated).
    pub(crate) fn timeline_game_finished(
        self: &Arc<Self>,
        start: &GameStart,
        id: &str,
        exit: GameExit,
        crash_dir: &Path,
        crash_before: &HashMap<String, SystemTime>,
    ) -> Option<GameOutcome> {
        let log = crate::crashes::newest_new_crash_log(crash_dir, crash_before);
        let ok_min = self.tl().ok_min.unwrap_or(OK_MIN).as_millis() as u64;
        let updated = self.tl_update_game(start, id, |g| {
            let launch_ms = (now_ms() - g.started_ms).max(0) as u64;
            let d = exit.game_ms.unwrap_or(launch_ms);
            g.duration_ms = Some(d);
            g.exit_code = exit.code.map(|c| i64::from(c as i32));
            g.game_seen = Some(exit.game_seen);
            g.crash_log = log.as_ref().map(|p| p.display().to_string());
            let (outcome, fail) = game_outcome(&exit, log.is_some(), d, ok_min);
            g.outcome = outcome;
            g.steam_fail = fail;
        });
        let outcome = updated.as_ref().map(|g| g.outcome);
        let watch = updated.as_ref().is_some_and(|g| {
            g.outcome == GameOutcome::Ok || (g.outcome == GameOutcome::Unknown && exit.game_seen)
        });
        if !watch {
            lock(&self.timeline.inner).games.remove(id);
            return outcome;
        }
        // A crash log written a bit after the exit still counts.
        let grace = self.tl().crash_grace.unwrap_or(CRASH_GRACE);
        // Holds the core only while updating: a closed DXMod (or a finished test) is not kept.
        let (weak, start2, id2, dir, before) = (
            Arc::downgrade(self),
            start.clone(),
            id.to_string(),
            crash_dir.to_path_buf(),
            crash_before.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("dxmod-crash-watch".into())
            .spawn(move || {
                let until = Instant::now() + grace;
                while Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(250).min(grace));
                    if let Some(p) = crate::crashes::newest_new_crash_log(&dir, &before) {
                        if let Some(core) = weak.upgrade() {
                            core.tl_update_game(&start2, &id2, |g| {
                                g.outcome = GameOutcome::Crash;
                                g.crash_log = Some(p.display().to_string());
                            });
                            // «Пульс» says what the timeline says (a panic there never skips the
                            // end of the watch below).
                            let synced = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                core.pulse_outcome_changed(&start2.instance, &id2)
                            }));
                            if synced.is_err() {
                                core.log("pulse: following the game's late crash panicked");
                            }
                        }
                        break;
                    }
                    if weak.strong_count() == 0 {
                        return;
                    }
                }
                if let Some(core) = weak.upgrade() {
                    lock(&core.timeline.inner).games.remove(&id2);
                }
            });
        if spawned.is_err() {
            lock(&self.timeline.inner).games.remove(id);
        }
        outcome
    }

    /// «Пульс Papyrus»: the badge of game event `id` (set when its pulse session is written).
    /// `None` removes the badge (a session that was bound to the wrong event). Nothing is
    /// appended when the event already says so, so the repair at every open stays idempotent.
    /// Returns whether a record was appended.
    pub(crate) fn timeline_set_game_pulse(
        &self,
        inst: &Arc<Instance>,
        id: &str,
        badge: Option<crate::api::PulseBadge>,
    ) -> bool {
        if !allowed(&inst.dir) {
            return false;
        }
        let same = {
            let mut inner = self.tl();
            match self.tl_load(&mut inner, inst) {
                Ok(l) => match l.events.iter().find(|e| e.id == id).and_then(|e| e.game.as_ref()) {
                    Some(g) => g.pulse == badge,
                    // No such game event: nothing to change.
                    None => true,
                },
                Err(_) => true,
            }
        };
        if same {
            return false;
        }
        let start = GameStart {
            instance: inst.clone(),
            profile: String::new(),
            snapshot: None,
            hunt_step: None,
            try_on: None,
        };
        self.tl_update_game(&start, id, |g| g.pulse = badge).is_some()
    }

    /// The badge of every game event of `inst` that has one: (event id, badge).
    pub(crate) fn timeline_game_badges(&self, inst: &Arc<Instance>) -> Vec<(String, crate::api::PulseBadge)> {
        if !allowed(&inst.dir) {
            return Vec::new();
        }
        let mut inner = self.tl();
        match self.tl_load(&mut inner, inst) {
            Ok(l) => l
                .events
                .iter()
                .filter_map(|e| Some((e.id.clone(), e.game.as_ref()?.pulse.clone()?)))
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Updates game event `id`; returns the session as written.
    fn tl_update_game(
        &self,
        start: &GameStart,
        id: &str,
        f: impl FnOnce(&mut GameRec),
    ) -> Option<GameRec> {
        let mut inner = self.tl();
        let r = (|| -> AppResult<Option<EventRec>> {
            let loaded = self.tl_load(&mut inner, &start.instance)?;
            let Some(mut g) = loaded
                .events
                .iter()
                .find(|e| e.id == id)
                .and_then(|e| e.game.clone())
            else {
                return Ok(None);
            };
            f(&mut g);
            let (title, detail) = game_texts(&g);
            self.tl_append(
                loaded,
                LogRecord::Game {
                    id: id.to_string(),
                    title,
                    detail,
                    game: g,
                },
            )?;
            Ok(loaded.events.iter().find(|e| e.id == id).cloned())
        })();
        drop(inner);
        match r {
            Ok(Some(e)) => {
                self.tl_emit(std::slice::from_ref(&e));
                e.game
            }
            Ok(None) => None,
            Err(e) => {
                self.log(&format!("timeline: game event not updated: {e}"));
                None
            }
        }
    }

    // --------------------------------------------------------------------- API

    /// `listTimeline`: the active profile's events, newest first; `before` = an event id.
    pub fn list_timeline(&self, q: &TimelineQuery) -> AppResult<Vec<TimelineEvent>> {
        self.wait_ready();
        let r = self.with_session(|s| {
            let mut inner = self.tl();
            let out = self.tl_ensure_checked(s, &mut inner);
            if !allowed(&s.instance.dir) {
                return Ok((out, Vec::new()));
            }
            let loaded = self.tl_load(&mut inner, &s.instance)?;
            let mut evs: Vec<(usize, &EventRec)> = loaded
                .events
                .iter()
                .enumerate()
                .filter(|(_, e)| e.profile == s.profile.name)
                .collect();
            evs.sort_by_key(|(i, e)| std::cmp::Reverse((e.ms, *i)));
            let start = match q.before.as_deref() {
                Some(id) => match evs.iter().position(|(_, e)| e.id == id) {
                    Some(i) => i + 1,
                    None => return Err(AppError::new("Событие не найдено: обновите ленту.")),
                },
                None => 0,
            };
            let limit = (q.limit as usize).clamp(1, MAX_PAGE);
            let page = evs
                .iter()
                .skip(start)
                .take(limit)
                .map(|(_, e)| e.to_api())
                .collect();
            Ok((out, page))
        });
        match r {
            Ok((out, page)) => {
                self.tl_emit(&out);
                Ok(page)
            }
            Err(e) if e.0.starts_with("Сборка MO2 не открыта") => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// `diffSnapshots`: `to` may be `"current"` (`from` too).
    pub fn diff_snapshots(&self, from: &str, to: &str) -> AppResult<SnapshotDiff> {
        self.wait_ready();
        self.with_session(|s| {
            let mut inner = self.tl();
            self.tl_load(&mut inner, &s.instance)?;
            let side = |id: &str, inner: &mut Inner| -> AppResult<Arc<State>> {
                if id == "current" {
                    Ok(Arc::new(self.tl_capture(s, inner)?))
                } else {
                    self.tl_state(inner, id)
                }
            };
            let a = side(from, &mut inner)?;
            let b = side(to, &mut inner)?;
            Ok(edits::diff_edited(&a, &b, from, to, &edits::load(&s.instance)))
        })
    }

    /// `pinSnapshot`.
    pub fn pin_snapshot(
        &self,
        event_id: &str,
        pinned: bool,
        label: Option<&str>,
    ) -> AppResult<TimelineEvent> {
        self.wait_ready();
        let label = label
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|l| !l.is_empty());
        if label.as_ref().is_some_and(|l| l.chars().count() > 64) {
            return Err(AppError::new(
                "Подпись снимка слишком длинная: не больше 64 символов.",
            ));
        }
        let ev = self.with_session(|s| {
            let mut inner = self.tl();
            let loaded = self.tl_load(&mut inner, &s.instance)?;
            if !loaded.events.iter().any(|e| e.id == event_id) {
                return Err(AppError::new("Событие не найдено: обновите ленту."));
            }
            let label = if pinned { label.clone() } else { None };
            self.tl_append(
                loaded,
                LogRecord::Pin {
                    id: event_id.to_string(),
                    pinned,
                    label,
                },
            )?;
            loaded
                .events
                .iter()
                .find(|e| e.id == event_id)
                .cloned()
                .ok_or_else(|| AppError::new("Событие не найдено: обновите ленту."))
        })?;
        self.tl_emit(std::slice::from_ref(&ev));
        Ok(ev.to_api())
    }

    /// `markSnapshot`: a manual event with the current state; a label pins it.
    pub fn mark_snapshot(&self, label: &str) -> AppResult<TimelineEvent> {
        self.wait_ready();
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        if label.chars().count() > 64 {
            return Err(AppError::new(
                "Подпись снимка слишком длинная: не больше 64 символов.",
            ));
        }
        let r = self.with_session(|s| {
            if !allowed(&s.instance.dir) {
                return Err(AppError::new(
                    "«Машина времени» недоступна для этой сборки.",
                ));
            }
            let mut inner = self.tl();
            let mut out = self.tl_ensure_checked(s, &mut inner);
            out.extend(self.tl_flush_pending(s, &mut inner, false));
            let rec = Rec {
                title: Some("Снимок вручную".into()),
                always: true,
                pinned: !label.is_empty(),
                label: (!label.is_empty()).then(|| label.clone()),
                ..Rec::new(TimelineEventKind::Manual)
            };
            let ev = self
                .tl_record(s, &mut inner, rec)?
                .ok_or_else(|| AppError::new("Снимок не сделан."))?;
            out.push(ev.clone());
            Ok((out, ev))
        })?;
        self.tl_emit(&r.0);
        Ok(r.1.to_api())
    }

    /// The stored events of the open instance (all profiles, log order).
    pub(crate) fn timeline_all_events(&self) -> Vec<EventRec> {
        self.with_session(|s| {
            if !allowed(&s.instance.dir) {
                return Ok(Vec::new());
            }
            let mut inner = self.tl();
            Ok(self.tl_load(&mut inner, &s.instance)?.events.clone())
        })
        .unwrap_or_default()
    }

    /// Every game session of the open instance (all profiles), oldest first: for crash
    /// reports (which session a crash belongs to) and the crash groups (the last good one).
    pub(crate) fn timeline_game_sessions(&self) -> Vec<GameSpan> {
        self.with_session(|s| {
            if !allowed(&s.instance.dir) {
                return Ok(Vec::new());
            }
            let mut inner = self.tl();
            let loaded = self.tl_load(&mut inner, &s.instance)?;
            let mut out: Vec<GameSpan> = loaded
                .events
                .iter()
                .filter_map(|e| {
                    let g = e.game.as_ref()?;
                    Some(GameSpan {
                        id: e.id.clone(),
                        profile: e.profile.clone(),
                        started_ms: g.started_ms,
                        ended_ms: g.duration_ms.map(|d| g.started_ms + d as i64),
                        outcome: g.outcome,
                        crash_log: g.crash_log.clone(),
                        launch_snapshot: g.launch_snapshot.clone(),
                        hunt_step: g.hunt_step,
                        try_on: g.try_on.clone(),
                    })
                })
                .collect();
            out.sort_by_key(|g| g.started_ms);
            Ok(out)
        })
        .unwrap_or_default()
    }

    // ------------------------------------------------- «Рецепты» «Сравнение» (read-only)

    /// The stored events of the session's instance (all profiles, log order). Only reads: no
    /// check on open, no pending burst recorded (the caller holds the session lock).
    pub(crate) fn timeline_read_events(&self, s: &Session) -> AppResult<Vec<EventRec>> {
        let mut inner = self.tl();
        Ok(self.tl_load(&mut inner, &s.instance)?.events.clone())
    }

    /// A stored snapshot of the session's instance, of any profile (read-only).
    pub(crate) fn timeline_read_snapshot(&self, s: &Session, id: &str) -> AppResult<Arc<State>> {
        let mut inner = self.tl();
        self.tl_load(&mut inner, &s.instance)?;
        self.tl_state(&mut inner, id)
    }

    /// The mod set of the session's instance as a snapshot would hold it now (read-only, with
    /// the timeline's per-folder cache).
    pub(crate) fn timeline_scan_mods(&self, s: &Session) -> AppResult<Vec<capture::ModFp>> {
        let inner = self.tl();
        capture::scan_mods(&s.instance.paths.mods, &inner.mods)
            .map_err(|e| io_err("папка модов не прочитана", e))
    }

    // ------------------------------------------------------------------- tests

    /// Shorter burst window / crash grace (tests).
    #[cfg(test)]
    pub(crate) fn timeline_set_timing(&self, burst: Duration, crash_grace: Duration) {
        let mut inner = self.tl();
        inner.burst = Some(burst);
        inner.crash_grace = Some(crash_grace);
    }

    /// Shorter [`OK_MIN`] (tests).
    #[cfg(test)]
    pub(crate) fn timeline_set_ok_min(&self, ok_min: Duration) {
        self.tl().ok_min = Some(ok_min);
    }

    /// The events of the open instance as stored (tests).
    #[cfg(test)]
    pub(crate) fn timeline_events(&self) -> Vec<EventRec> {
        self.with_session(|s| {
            let mut inner = self.tl();
            Ok(self.tl_load(&mut inner, &s.instance)?.events.clone())
        })
        .unwrap_or_default()
    }

    /// Whether a burst waits (tests).
    #[cfg(test)]
    pub(crate) fn timeline_pending(&self) -> bool {
        self.tl().pending.is_some()
    }
}

/// How the game itself ended (read from the launch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GameExit {
    /// Exit code of `SkyrimSE.exe` (when the game was started by a loader, not the loader's).
    pub code: Option<u32>,
    /// `SkyrimSE.exe` ran at all.
    pub game_seen: bool,
    /// How long `SkyrimSE.exe` itself ran (ms), when read: the session's duration. Without it,
    /// the time from the start of the launch to the end of its processes is used.
    pub game_ms: Option<u64>,
    /// A Steam process showed up among the launch's processes: the game opened Steam itself.
    pub steam_in_tree: bool,
    /// Steam right before the launch (`None`: not checked, see [`crate::steam`]).
    pub steam_at_launch: Option<crate::steam::SteamAtLaunch>,
}

/// A game that ends this quickly after opening Steam itself did not start because of Steam
/// (Skyrim SE exits with code 53 a few seconds after starting Steam). Far below [`OK_MIN`].
pub const STEAM_FAIL_MAX: Duration = Duration::from_secs(30);

/// Exit code of Skyrim SE when it had to start Steam itself (seen 16.11.2026).
const STEAM_RESTART_CODE: u32 = 53;

/// Whether a session that lasted `game_ms` did not start because of Steam, and how.
///
/// The game closed within [`STEAM_FAIL_MAX`] and either a Steam process showed up in the launch
/// (the game opened Steam itself: `NotChecked` when DXMod had not checked Steam — no
/// `steam_api64.dll` in the game folder — else `NotReady`), or it closed with Steam's restart
/// code right after DXMod opened Steam (`JustOpened`).
pub(crate) fn steam_fail(exit: &GameExit, game_ms: u64) -> Option<SteamFail> {
    if !exit.game_seen || game_ms >= STEAM_FAIL_MAX.as_millis() as u64 {
        return None;
    }
    use crate::steam::SteamAtLaunch;
    match (exit.steam_in_tree, exit.steam_at_launch) {
        (true, None) => Some(SteamFail::NotChecked),
        (true, Some(_)) => Some(SteamFail::NotReady),
        (false, Some(SteamAtLaunch::Opened)) if exit.code == Some(STEAM_RESTART_CODE) => {
            Some(SteamFail::JustOpened)
        }
        _ => None,
    }
}

/// The outcome of a game that ran `game_ms` (its own run time): `crash` with a new crash log or
/// a crash exit code; `unknown` for a start that failed because of Steam (with how); `ok` when
/// the game itself exited with code 0 after at least `ok_min_ms`; else `unknown`. The timeline's
/// game event and the «Пульс» session of the game both use this.
pub(crate) fn game_outcome(
    exit: &GameExit,
    crash_log: bool,
    game_ms: u64,
    ok_min_ms: u64,
) -> (GameOutcome, Option<SteamFail>) {
    if crash_log || exit.code.is_some_and(|c| c >= 0xC000_0000) {
        (GameOutcome::Crash, None)
    } else if let Some(f) = steam_fail(exit, game_ms) {
        (GameOutcome::Unknown, Some(f))
    } else if exit.game_seen && exit.code == Some(0) && game_ms >= ok_min_ms {
        (GameOutcome::Ok, None)
    } else {
        (GameOutcome::Unknown, None)
    }
}

/// A game session of the timeline (see [`Core::timeline_game_sessions`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GameSpan {
    pub id: String,
    pub profile: String,
    pub started_ms: i64,
    /// `None` while running or when the end was not seen.
    pub ended_ms: Option<i64>,
    pub outcome: GameOutcome,
    pub crash_log: Option<String>,
    /// The snapshot that was current at the launch.
    pub launch_snapshot: Option<String>,
    /// A crash hunter step (a game of the test profile).
    pub hunt_step: Option<u32>,
    /// A «Примерочная» run (a game of the try-on profile).
    pub try_on: Option<crate::tryon::model::TryOnTag>,
}

/// What a game event needs from the launch.
#[derive(Debug, Clone)]
pub(crate) struct GameStart {
    instance: Arc<Instance>,
    profile: String,
    snapshot: Option<String>,
    /// A crash hunter step.
    hunt_step: Option<u32>,
    /// A «Примерочная» run.
    try_on: Option<crate::tryon::model::TryOnTag>,
}

fn timeline_worker(weak: Weak<Core>, wake: Arc<Wake>) {
    loop {
        // The core is held only for a step, never while waiting.
        let wait = match weak.upgrade() {
            Some(core) => {
                core.tl_retry_postponed();
                core.tl_worker_step()
            }
            None => return,
        };
        wake.wait(wait.clamp(Duration::from_millis(20), Duration::from_secs(1)));
    }
}

/// `41 мин`, `1 ч 5 мин`, `меньше минуты`.
fn duration_text(ms: u64) -> String {
    let min = ms / 60_000;
    match min {
        0 => "меньше минуты".into(),
        m if m < 60 => format!("{m} мин"),
        m if m % 60 == 0 => format!("{} ч", m / 60),
        m => format!("{} ч {} мин", m / 60, m % 60),
    }
}

/// The step a restore was interrupted at, in Russian.
fn phase_text(p: journal::Phase) -> &'static str {
    match p {
        journal::Phase::Staging => "распаковка модов из архивов",
        journal::Phase::Moving => "перенос папок модов",
        journal::Phase::Files => "запись файлов профиля",
        journal::Phase::Committed => "запись события в ленту",
    }
}

/// `5 с` under a minute, else [`duration_text`].
fn short_duration(ms: u64) -> String {
    if ms < 60_000 {
        format!("{} с", ms / 1000)
    } else {
        duration_text(ms)
    }
}

/// An exit code as Windows shows it: small ones in decimal, NTSTATUS-like ones in hex.
fn code_text(code: i64) -> String {
    if (0..=0xFFFF).contains(&code) {
        code.to_string()
    } else {
        format!("0x{:08X}", code as i32 as u32)
    }
}

/// Title and detail of a game event.
fn game_texts(g: &GameRec) -> (String, Option<String>) {
    let (title, detail) = game_texts_plain(g);
    match (g.hunt_step, &g.try_on) {
        (Some(n), _) => (format!("Охота: шаг {n} — {title}"), detail),
        (None, Some(t)) => (format!("Примерка «{}» — {title}", t.title), detail),
        (None, None) => (title, detail),
    }
}

fn game_texts_plain(g: &GameRec) -> (String, Option<String>) {
    let file = |p: &Option<String>| {
        p.as_deref().and_then(|p| {
            Path::new(p)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        })
    };
    match g.outcome {
        GameOutcome::Running => ("Игра запущена".into(), Some(format!("Запуск: {}", g.exe))),
        GameOutcome::Ok => (
            match g.duration_ms {
                Some(d) => format!("Игра: {}, без вылета", duration_text(d)),
                None => "Игра: без вылета".into(),
            },
            None,
        ),
        GameOutcome::Crash => (
            match g.duration_ms {
                Some(d) if d >= 60_000 => format!("Игра: вылет через {}", duration_text(d)),
                Some(_) => "Игра: вылет в первую минуту".into(),
                None => "Игра: вылет".into(),
            },
            Some(match file(&g.crash_log) {
                Some(f) => format!("Журнал вылета: {f}"),
                None => "Игра завершилась с кодом ошибки, журнала вылета нет".into(),
            }),
        ),
        GameOutcome::Unknown if g.steam_fail.is_some() => {
            let code = g
                .exit_code
                .map(|c| format!(" (код {})", code_text(c)))
                .unwrap_or_default();
            match g.steam_fail {
                Some(SteamFail::NotReady) => (
                    "Игра не запустилась: Steam не был готов".into(),
                    Some(format!(
                        "Игра сама открыла Steam и закрылась{code}. Дождитесь, пока Steam \
                         войдёт в аккаунт, и запустите игру снова."
                    )),
                ),
                Some(SteamFail::JustOpened) => (
                    "Игра не запустилась: Steam не был готов".into(),
                    Some(format!(
                        "Игра закрылась{code} сразу после того, как DXMod открыл Steam. \
                         Дождитесь, пока Steam войдёт в аккаунт, и запустите игру снова."
                    )),
                ),
                // Not checked: DXMod opens Steam only for a game folder with steam_api64.dll,
                // so it promises nothing for the next launch.
                _ => (
                    "Игра не запустилась: Steam не был открыт".into(),
                    Some(format!(
                        "Игра сама открыла Steam и закрылась{code}. DXMod не открывал Steam: в \
                         папке игры не нашлось steam_api64.dll. Откройте Steam сами и запустите \
                         игру снова."
                    )),
                ),
            }
        }
        GameOutcome::Unknown => {
            let short = g.duration_ms.is_some_and(|d| d < OK_MIN.as_millis() as u64);
            let code = g.exit_code.map(code_text);
            match (g.game_seen, g.duration_ms, code) {
                // The loader ran, the game never did.
                (Some(false), Some(d), code) => (
                    format!(
                        "Игра не запустилась: загрузчик закрылся через {}{}",
                        short_duration(d),
                        code.map(|c| format!(" (код {c})")).unwrap_or_default()
                    ),
                    Some("SkyrimSE.exe не появился — проверьте SKSE и версию игры".into()),
                ),
                (Some(true), Some(d), Some(c)) if short => (
                    format!(
                        "Игра закрылась через {} (код {c}) — не похоже на нормальную игру",
                        short_duration(d)
                    ),
                    Some("Слишком короткая игра: не считается рабочей сборкой".into()),
                ),
                (Some(true), Some(d), Some(c)) => (
                    format!(
                        "Игра: {}, закрылась с кодом {c} — итог неизвестен",
                        duration_text(d)
                    ),
                    Some("Игра закрылась не сама (например, через диспетчер задач)".into()),
                ),
                (Some(true), Some(d), None) => (
                    format!("Игра: {}, итог неизвестен", duration_text(d)),
                    Some("Код выхода игры не прочитан".into()),
                ),
                (_, Some(d), _) => (
                    format!("Игра: {}, итог неизвестен", duration_text(d)),
                    Some("DXMod не видел, как закончилась игра".into()),
                ),
                (_, None, _) => (
                    "Игра: итог неизвестен".into(),
                    Some("DXMod не видел, как закончилась игра".into()),
                ),
            }
        }
    }
}

/// Detail of the baseline event.
fn baseline_detail(st: &State, imported: usize) -> String {
    let mods = diff::present(st, true).len();
    let enabled = diff::modlist_entries(st)
        .iter()
        .filter(|(n, on)| *on && diff::is_mod_name(n))
        .count();
    let mut s = format!(
        "Состояние сборки при первом открытии в DXMod: {}, включено {}",
        crate::ru::count(mods, ["мод", "мода", "модов"]),
        enabled
    );
    if imported > 0 {
        s.push_str(&format!(
            "; из старых резервных копий добавлено {}",
            crate::ru::count(imported, ["событие", "события", "событий"])
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_titles() {
        let mut g = GameRec {
            exe: "SKSE".into(),
            started_ms: 0,
            duration_ms: Some(41 * 60_000 + 5),
            outcome: GameOutcome::Ok,
            crash_log: None,
            exit_code: None,
            game_seen: None,
            launch_snapshot: None,
            crash_dir: None,
            hunt_step: None,
            try_on: None,
            steam_fail: None,
            pulse: None,
        };
        assert_eq!(game_texts(&g).0, "Игра: 41 мин, без вылета");
        g.outcome = GameOutcome::Crash;
        g.duration_ms = Some(12 * 60_000);
        g.crash_log = Some(r"C:\x\SKSE\crash-2026-11-14-22-12-00.log".into());
        assert_eq!(
            game_texts(&g),
            (
                "Игра: вылет через 12 мин".into(),
                Some("Журнал вылета: crash-2026-11-14-22-12-00.log".into())
            )
        );
        g.duration_ms = Some(65 * 60_000);
        g.outcome = GameOutcome::Unknown;
        assert_eq!(game_texts(&g).0, "Игра: 1 ч 5 мин, итог неизвестен");
        g.outcome = GameOutcome::Running;
        assert_eq!(game_texts(&g).0, "Игра запущена");
        assert_eq!(duration_text(30_000), "меньше минуты");
        assert_eq!(duration_text(120 * 60_000), "2 ч");
    }

    fn unknown(duration_ms: u64, code: Option<i64>, seen: bool) -> GameRec {
        GameRec {
            exe: "SKSE".into(),
            started_ms: 0,
            duration_ms: Some(duration_ms),
            outcome: GameOutcome::Unknown,
            crash_log: None,
            exit_code: code,
            game_seen: Some(seen),
            launch_snapshot: None,
            crash_dir: None,
            hunt_step: None,
            try_on: None,
            steam_fail: None,
            pulse: None,
        }
    }

    /// 16.11.2026: Steam was closed, the game opened it and closed after 3 s with code 53; the
    /// session was recorded as «Игра: 4 мин, закрылась с кодом 53 — итог неизвестен» (that old
    /// record has no `steamFail` and stays as it was).
    #[test]
    fn steam_failed_start_titles() {
        let mut g = unknown(3_000, Some(53), true);
        assert_eq!(
            game_texts(&g).0,
            "Игра закрылась через 3 с (код 53) — не похоже на нормальную игру",
            "without steamFail (older records): the ordinary title"
        );
        g.steam_fail = Some(SteamFail::NotChecked);
        assert_eq!(
            game_texts(&g),
            (
                "Игра не запустилась: Steam не был открыт".into(),
                Some(
                    "Игра сама открыла Steam и закрылась (код 53). DXMod не открывал Steam: в \
                     папке игры не нашлось steam_api64.dll. Откройте Steam сами и запустите \
                     игру снова."
                        .into()
                )
            )
        );
        g.exit_code = None;
        assert_eq!(
            game_texts(&g).1.as_deref(),
            Some(
                "Игра сама открыла Steam и закрылась. DXMod не открывал Steam: в папке игры не \
                 нашлось steam_api64.dll. Откройте Steam сами и запустите игру снова."
            )
        );
        // Nothing promises that DXMod will open Steam: it opens it only when it checks it.
        for f in [
            SteamFail::NotChecked,
            SteamFail::NotReady,
            SteamFail::JustOpened,
        ] {
            g.steam_fail = Some(f);
            let (t, d) = game_texts(&g);
            assert!(
                !t.contains("теперь") && !d.unwrap().contains("теперь"),
                "{f:?}"
            );
        }
        g.exit_code = Some(53);
        g.steam_fail = Some(SteamFail::NotReady);
        assert_eq!(
            game_texts(&g),
            (
                "Игра не запустилась: Steam не был готов".into(),
                Some(
                    "Игра сама открыла Steam и закрылась (код 53). Дождитесь, пока Steam \
                     войдёт в аккаунт, и запустите игру снова."
                        .into()
                )
            )
        );
        g.steam_fail = Some(SteamFail::JustOpened);
        assert_eq!(
            game_texts(&g).1.as_deref(),
            Some(
                "Игра закрылась (код 53) сразу после того, как DXMod открыл Steam. Дождитесь, \
                 пока Steam войдёт в аккаунт, и запустите игру снова."
            )
        );
        g.hunt_step = Some(2);
        assert_eq!(
            game_texts(&g).0,
            "Охота: шаг 2 — Игра не запустилась: Steam не был готов"
        );

        // The other titles read right with the game's own (short) run time.
        assert_eq!(
            game_texts(&unknown(3_000, Some(53), true)).0,
            "Игра закрылась через 3 с (код 53) — не похоже на нормальную игру"
        );
        assert_eq!(
            game_texts(&unknown(4_000, Some(0), false)).0,
            "Игра не запустилась: загрузчик закрылся через 4 с (код 0)"
        );
        assert_eq!(
            game_texts(&unknown(41 * 60_000, Some(1), true)).0,
            "Игра: 41 мин, закрылась с кодом 1 — итог неизвестен"
        );
    }

    #[test]
    fn steam_failed_start_is_told_apart() {
        use crate::steam::SteamAtLaunch::{Opened, Running};
        let exit = |code: Option<u32>, seen: bool, tree: bool, at| GameExit {
            code,
            game_seen: seen,
            game_ms: Some(3_000),
            steam_in_tree: tree,
            steam_at_launch: at,
        };
        // The game opened Steam itself.
        assert_eq!(
            steam_fail(&exit(Some(53), true, true, None), 3_000),
            Some(SteamFail::NotChecked)
        );
        assert_eq!(
            steam_fail(&exit(Some(53), true, true, Some(Running)), 3_000),
            Some(SteamFail::NotReady)
        );
        assert_eq!(
            steam_fail(&exit(Some(53), true, true, Some(Opened)), 3_000),
            Some(SteamFail::NotReady)
        );
        // Closed with Steam's code right after DXMod opened Steam (Steam not seen in the tree).
        assert_eq!(
            steam_fail(&exit(Some(53), true, false, Some(Opened)), 3_000),
            Some(SteamFail::JustOpened)
        );
        // Not Steam's doing.
        assert_eq!(
            steam_fail(&exit(Some(1), true, false, Some(Opened)), 3_000),
            None
        );
        assert_eq!(
            steam_fail(&exit(Some(53), true, false, Some(Running)), 3_000),
            None
        );
        assert_eq!(steam_fail(&exit(Some(53), true, false, None), 3_000), None);
        assert_eq!(
            steam_fail(&exit(Some(53), false, true, None), 3_000),
            None,
            "no game"
        );
        // A real session that opened Steam on the way (e.g. its error reporter) is no failed start.
        assert_eq!(steam_fail(&exit(Some(0), true, true, None), 30_000), None);
        assert_eq!(
            steam_fail(&exit(Some(0), true, true, None), 29_999),
            Some(SteamFail::NotChecked)
        );
    }
}
