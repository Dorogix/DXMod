//! «Пульс Папируса» — «Пульс Papyrus» (`getPulse`, `listPulseSessions`, `getPulseSession`,
//! `openPulseLog`, `getPapyrusLogging`, `planPapyrusLogging`, `setPapyrusLogging`, event `pulse`).
//! Design: `docs\notes\papyrus-pulse-design.md` (built on the owner's real logs and saves).
//!
//! **What it is.** While the game runs, DXMod tails the Papyrus log and parses every new save of
//! the session (the same facts as «Доктор сейвов»). It shows how loaded Papyrus is (stack dumps,
//! suspended stacks in saves), which script.events hold it and which scripts keep logging errors,
//! each with the mod that provides it. It never predicts a crash: it reports overload and growth,
//! and what happened before in this build. Before a game, the newest saves of the profile give
//! the pre-launch signals. After the game a summary is kept with the timeline game event and a
//! compressed copy of the log (the game itself keeps only 4).
//!
//! **Session binding** (§2.3). DXMod's own launches: the timeline game event (`launch.rs`) starts
//! and ends the session; its id is the session id. Games started elsewhere (MO2, a shortcut):
//! a monitor sees `SkyrimSE.exe` and follows that process (`launchedBy: "other"`, id
//! `log:<opened ISO>`). A log belongs to the session when its first line (`Papyrus log opened`)
//! is at most 5 s before the session start: until then `Papyrus.0.log` is the previous session's
//! («ждём журнал», ~90 s), never read as the current one.
//!
//! **The tail** ([`tail`]): `ReadDirectoryChangesW` on `Logs\Script` plus a 1 s poll; only new
//! bytes, at most 4 MB per tick, with full sharing and no handle kept; the parsing is the pure
//! [`doryx_insight::papyrus_log::Aggregator`] (phases, buckets, counters with caps, dumps).
//!
//! **Snapshots.** A new `.ess` (with its `.skse`) of the profile's saves folder that stays the same
//! for 3 s is parsed through the save doctor's facts cache, one at a time, on a background-priority
//! thread (a 33 MB save takes ~0.2 s of one core, measured on the owner's saves: cheap enough to
//! do during play).
//!
//! **Persistence** ([`store`], `<instance>\dxmod\pulse\`): `live.json` every 10 s and at phase
//! changes, so after a power cut or a restart the tail resumes (the game still runs) or the
//! session is finished from its log as it is; at the end `detail.json`, the archived log and a
//! `sessions.jsonl` line; retention 30 sessions / 300 MB, crash sessions and sessions of pinned
//! timeline events kept.
//!
//! **Links.** The timeline game event gets the session's [`PulseBadge`]; crash reports get the
//! badge of their session; the hunter puts «Сначала почистите сейв…» first for an overload crash
//! on a bad save (`crashes.rs`).

pub mod logging;
pub mod store;
pub mod tail;
mod view;

/// Tests: the owner-data simulation calls it.
#[cfg(test)]
pub(crate) use view::renew_new_errors;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{Local, NaiveDate, SecondsFormat, TimeZone};
use doryx_core::Instance;
use doryx_core::text::eq_fold;
use doryx_insight::ess::SaveFacts;
use doryx_insight::papyrus_log::{self as plog, Aggregator, Config};

use self::store::{LiveFile, Stored};
use self::tail::{GameProcess, LogIdentity};
use crate::api::{
    PulseBadge, PulseLaunchedBy, PulseLevel, PulseLogging, PulseOutcome, PulsePhase,
    PulseSessionDetail, PulseSessionSummary, PulseSessionsQuery, PulseSignal, PulseState,
};
use crate::error::{AppError, AppResult};
use crate::saves::sources::ScriptSources;
use crate::state::Core;

/// Event name (payload `PulseState`).
pub const EV_PULSE: &str = "pulse";
/// Folder inside `<instance>\dxmod`.
pub const PULSE_DIR: &str = "pulse";
/// `pulse` at most this often during a session.
const EMIT_EVERY: Duration = Duration::from_millis(500);
/// `live.json` at least this often.
const LIVE_EVERY: Duration = Duration::from_secs(10);
/// The tail never ticks faster than this (a load writes ~800 lines a second).
const TICK_MIN: Duration = Duration::from_millis(200);
/// The poll when no change notification comes.
const TICK_MAX: Duration = Duration::from_secs(1);
/// A new save is parsed once it stayed the same this long.
const SAVE_STABLE: Duration = Duration::from_secs(3);
/// A log opened at most this long before the session start belongs to it.
const OPEN_SLACK_MS: i64 = 5_000;
/// The monitor of games started outside DXMod.
const MONITOR_EVERY: Duration = Duration::from_secs(3);
/// A busy log is «not live» after this long.
const BUSY_GRACE: Duration = Duration::from_secs(2);
/// A quiet log for this long: the last entry is complete.
const SETTLE_AFTER: Duration = Duration::from_secs(2);
/// After the game's end, the session is finished at the latest after this long (a log that stays
/// busy, a save that keeps changing).
const END_WAIT_MS: i64 = 30_000;
/// The «ok» minimum of a game outside DXMod (as the timeline's).
const OK_MIN_MS: i64 = 120_000;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Unix ms now.
pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn ms_of(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Local ISO time of Unix ms.
pub(crate) fn iso(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, false))
        .unwrap_or_default()
}

/// Unix ms → naive local seconds (the log's clock).
pub(crate) fn naive_of_ms(ms: i64) -> i64 {
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) => {
            let n = t.naive_local();
            use chrono::{Datelike, Timelike};
            plog::naive_secs(n.year(), n.month(), n.day(), n.hour(), n.minute(), n.second())
        }
        None => ms / 1000,
    }
}

/// Naive local seconds → Unix ms (the earlier one in a DST fold).
pub(crate) fn ms_of_naive(t: i64) -> i64 {
    let (y, mo, d, h, mi, s) = plog::naive_parts(t);
    NaiveDate::from_ymd_opt(y as i32, mo, d)
        .and_then(|d| d.and_hms_opt(h, mi, s))
        .and_then(|n| Local.from_local_datetime(&n).earliest())
        .map_or(t * 1000, |l| l.timestamp_millis())
}

/// `<instance>\dxmod\pulse`.
pub fn pulse_dir(inst: &Instance) -> PathBuf {
    crate::recovery::instance_data_dir(inst).join(PULSE_DIR)
}

/// What a DXMod game launch knows (taken from the session in `launch.rs`).
#[derive(Debug, Clone)]
pub(crate) struct PulseLaunch {
    pub instance: Arc<Instance>,
    pub profile: String,
    pub my_games: PathBuf,
    pub saves_dir: Option<PathBuf>,
    /// Active full / light plugins in load order (FormID → plugin).
    pub full: Vec<String>,
    pub light: Vec<String>,
    pub hunt_step: Option<u32>,
}

/// The load order of a session (FormID → plugin) from a plugin list.
pub(crate) fn load_order(list: &doryx_core::PluginList) -> (Vec<String>, Vec<String>) {
    let mut full = Vec::new();
    let mut light = Vec::new();
    for p in list.plugins.iter().filter(|p| p.active || p.force_loaded) {
        if p.is_light {
            light.push(p.name.clone());
        } else {
            full.push(p.name.clone());
        }
    }
    (full, light)
}

/// A save of the session (or the newest one before it) with its facts.
#[derive(Clone)]
pub(crate) struct Snap {
    pub file: PathBuf,
    pub facts: Arc<SaveFacts>,
    pub api: crate::api::PulseSnapshot,
    pub level: PulseLevel,
    /// Unix ms of the save (its header, else the file time).
    pub saved_ms: i64,
    /// Written while the log showed overload or the previous snapshot was bad.
    pub overloaded_write: bool,
    /// Parsed in this session (not the newest save before it).
    pub in_session: bool,
}

/// The previous game of the same profile (never a hunt run).
#[derive(Debug, Clone, Default)]
pub(crate) struct Prev {
    /// Stack dumps of the previous session.
    pub dumps: u64,
    /// Error kinds of the previous session that loaded a save (the «Новые ошибки» baseline;
    /// empty = none, no comparison): a session that never left the main menu has a few hundred
    /// lines and almost no errors, so against it nearly everything of a real game was «new»
    /// (16.11: 273 kinds against the 18:45 main-menu session).
    pub kinds: HashSet<String>,
    /// The session `kinds` are from (kept in the new session's `detail.json`); `None` when there
    /// is no comparison (no previous play session, or its detail did not read).
    pub kinds_from: Option<String>,
}

/// The previous session of `profile` before `before_ms` (not `own_id`, never a hunt run or a
/// «Примерочная» run: a session of the try-on profile is nobody's baseline and has none);
/// `play` = only one that loaded at least one save.
pub(crate) fn prev_session<'a>(
    list: &'a [Stored],
    profile: Option<&str>,
    own_id: &str,
    before_ms: i64,
    play: bool,
) -> Option<&'a Stored> {
    if profile.is_some_and(|p| eq_fold(p, crate::tryon::TRY_ON_PROFILE)) {
        return None;
    }
    list.iter()
        .filter(|s| {
            s.hunt_step.is_none()
                && !s.summary.profile.as_deref().is_some_and(|p| eq_fold(p, crate::tryon::TRY_ON_PROFILE))
                && s.summary.id != own_id
                && s.started_ms < before_ms
                && (!play || s.summary.loads >= 1)
                && match (&s.summary.profile, profile) {
                    (Some(a), Some(b)) => eq_fold(a, b),
                    _ => false,
                }
        })
        .max_by_key(|s| s.started_ms)
}

/// The baselines of a session (see [`Prev`]): the previous session's dumps and the previous play
/// session's error kinds (from its `detail.json` in `dir`); `None` without any previous session.
pub(crate) fn prev_baseline(
    dir: &Path,
    list: &[Stored],
    profile: Option<&str>,
    own_id: &str,
    started_ms: i64,
) -> Option<Prev> {
    let last = prev_session(list, profile, own_id, started_ms, false)?;
    let play = prev_session(list, profile, own_id, started_ms, true)
        .and_then(|s| Some((s.summary.id.clone(), store::read_detail(dir, &s.folder)?)))
        .filter(|(_, d)| !d.kinds.is_empty());
    Some(match play {
        Some((id, d)) => Prev {
            dumps: last.summary.dumps,
            kinds: d.kinds.into_iter().collect(),
            kinds_from: Some(id),
        },
        // No comparison: never against nothing.
        None => Prev {
            dumps: last.summary.dumps,
            kinds: HashSet::new(),
            kinds_from: None,
        },
    })
}

/// Repair step 4: what to do with a stored session's «Новые ошибки».
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NewErrorsFix {
    /// Measured right, or nothing proves otherwise: never touched.
    Keep,
    /// A `detail.json` it needs exists but did not read: the whole step runs again next time.
    Retry,
    /// Made again against this play session's error kinds.
    Against(String, HashSet<String>),
}

/// Whether an earlier DXMod measured `s` (its stored `d`) against a main-menu-only session, and
/// the play session to measure it against instead. Only with proof, else [`NewErrorsFix::Keep`]
/// (no silent rewrite of history): `d` has no recorded baseline and a count; the session right
/// before it (the earlier rule's baseline) loaded no save and the stored count is exactly the
/// count against its kinds; the previous play session is in the list and reads. Both must be
/// newer than `oldest_regular` (the oldest session retention keeps by age): an older one is a
/// crash or pinned session kept beyond retention, and sessions dropped in between may have been
/// the real ones.
pub(crate) fn new_errors_fix(
    dir: &Path,
    list: &[Stored],
    s: &Stored,
    d: &store::StoredDetail,
    oldest_regular: Option<i64>,
) -> NewErrorsFix {
    let count = d.detail.summary.new_error_kinds;
    if d.baseline.is_some() || s.hunt_step.is_some() || count == 0 {
        return NewErrorsFix::Keep;
    }
    let Some(oldest) = oldest_regular else {
        return NewErrorsFix::Keep;
    };
    let profile = s.summary.profile.as_deref();
    let detail_of = |o: &Stored| match store::read_detail(dir, &o.folder) {
        Some(d) => Ok(Some(d)),
        None if store::session_dir(dir, &o.folder).join(store::DETAIL).exists() => Err(()),
        None => Ok(None),
    };
    let Some(old) = prev_session(list, profile, &s.summary.id, s.started_ms, false) else {
        return NewErrorsFix::Keep;
    };
    if old.summary.loads > 0 || old.started_ms < oldest {
        return NewErrorsFix::Keep;
    }
    let old_kinds: HashSet<String> = match detail_of(old) {
        Err(()) => return NewErrorsFix::Retry,
        Ok(None) => return NewErrorsFix::Keep,
        Ok(Some(od)) => od.kinds.into_iter().collect(),
    };
    let mine: HashSet<&String> = d.kinds.iter().collect();
    // The earlier rule compared only with a non-empty baseline; the stored count must be exactly
    // the count against this session's kinds.
    if old_kinds.is_empty() || mine.iter().filter(|k| !old_kinds.contains(**k)).count() != count as usize {
        return NewErrorsFix::Keep;
    }
    // Never against nothing: without a previous play session (or one older than retention's
    // window) the count stays as it is.
    let Some(play) = prev_session(list, profile, &s.summary.id, s.started_ms, true) else {
        return NewErrorsFix::Keep;
    };
    if play.started_ms < oldest {
        return NewErrorsFix::Keep;
    }
    match detail_of(play) {
        Err(()) => NewErrorsFix::Retry,
        Ok(Some(pd)) if !pd.kinds.is_empty() => {
            NewErrorsFix::Against(play.summary.id.clone(), pd.kinds.into_iter().collect())
        }
        Ok(_) => NewErrorsFix::Keep,
    }
}

/// What the background setup of a session found.
#[derive(Default, Clone)]
pub(crate) struct Setup {
    pub done: bool,
    pub logging: Option<PulseLogging>,
    pub dump_timeout_ms: Option<u32>,
    pub prev: Option<Prev>,
    /// Unix ms of the build's crashes with an overloaded, frozen VM.
    pub overload_crashes: Vec<i64>,
    pub sources: Option<Arc<ScriptSources>>,
    /// The pre-launch view (newest saves of the profile).
    pub pre: view::Prelaunch,
}

/// How a session ended.
#[derive(Debug, Clone)]
pub(crate) struct End {
    pub ended_ms: i64,
    pub outcome: PulseOutcome,
    pub crash_log: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct SaveWatch {
    stamp: (u64, i64, u64, i64),
    since: Instant,
    done: bool,
}

/// The running session.
pub(crate) struct Live {
    pub id: Option<String>,
    pub timeline_event_id: Option<String>,
    pub instance: Arc<Instance>,
    pub dir: PathBuf,
    pub profile: Option<String>,
    pub hunt_step: Option<u32>,
    pub launched_by: PulseLaunchedBy,
    pub started_ms: i64,
    process: Option<GameProcess>,
    pid: Option<u32>,
    pid_created_ms: Option<i64>,
    pub log_dir: PathBuf,
    pub saves_dir: Option<PathBuf>,
    crash_dir: PathBuf,
    pub full: Vec<String>,
    pub light: Vec<String>,
    pub identity: Option<LogIdentity>,
    pub offset: u64,
    busy_since: Option<Instant>,
    pub live_read: bool,
    log_done: bool,
    pub agg: Aggregator,
    last_bytes: Instant,
    settled: bool,
    pub snapshots: Vec<Snap>,
    queue: VecDeque<PathBuf>,
    parsing: bool,
    /// `.ess.tmp` files of 0 bytes left in the saves folder: (name, Unix ms).
    pub failed_tmp: Vec<(String, i64)>,
    tmp_seen: HashMap<PathBuf, (i64, Instant)>,
    /// Unix ms of `.ess` files written during the session.
    pub save_times: Vec<(PathBuf, i64)>,
    pub setup: Setup,
    pub max_level: PulseLevel,
    pub first_seen: HashMap<String, String>,
    pub end: Option<End>,
    last_live: Option<Instant>,
    last_phase: Option<PulsePhase>,
    changed: bool,
    /// Pending setup / parse threads hold the core weakly; the worker owns the tail.
    generation: u64,
    /// A game outside DXMod whose log is already archived: ended without writing anything.
    discard: bool,
    /// The last look for the game's own `SkyrimSE.exe` (DXMod may have started its loader).
    last_pid_check: Option<Instant>,
}

impl Live {
    /// Naive local seconds of the session start.
    fn anchor(&self) -> i64 {
        naive_of_ms(self.started_ms)
    }

    /// The folder of the session in `sessions\`.
    fn folder(&self) -> String {
        store::folder_of(&self.session_id())
    }

    /// The id it has or will have: the timeline event, `log:<opened>`, else `other:<start>`.
    pub fn session_id(&self) -> String {
        if let Some(id) = &self.id {
            return id.clone();
        }
        match (&self.launched_by, self.agg.opened) {
            (PulseLaunchedBy::Other, Some(t)) => format!("log:{}", iso(ms_of_naive(t))),
            (PulseLaunchedBy::Other, None) => format!("other:{}", iso(self.started_ms)),
            (PulseLaunchedBy::Dxmod, _) => format!("dxmod:{}", iso(self.started_ms)),
        }
    }

    fn live_file(&self) -> LiveFile {
        LiveFile {
            id: self.id.clone(),
            timeline_event_id: self.timeline_event_id.clone(),
            instance: self.instance.dir.display().to_string(),
            profile: self.profile.clone(),
            hunt_step: self.hunt_step,
            launched_by: self.launched_by,
            started_ms: self.started_ms,
            pid: self.pid,
            pid_created_ms: self.pid_created_ms,
            log_dir: self.log_dir.display().to_string(),
            saves_dir: self.saves_dir.as_ref().map(|p| p.display().to_string()),
            identity: self.identity.clone(),
            offset: self.offset,
            entries: self.agg.entries,
            dumps: self.agg.dumps,
            phase: format!("{:?}", self.last_phase),
            snapshots: self
                .snapshots
                .iter()
                .filter(|s| s.in_session)
                .map(|s| s.file.display().to_string())
                .collect(),
            full: self.full.clone(),
            light: self.light.clone(),
            updated_ms: now_ms(),
        }
    }
}

/// The pulse state of the core.
#[derive(Default)]
pub struct PulseRuntime {
    inner: Mutex<Inner>,
    /// `sessions.jsonl` of an instance, read once per change of the file.
    sessions: Mutex<Option<SessionsCache>>,
    monitor: AtomicBool,
    /// Every write of `<instance>\dxmod\pulse\` that touches more than one file (a finished
    /// session: archive → detail → `sessions.jsonl` → retention; the whole import; the repair)
    /// holds this, so retention never sees a session folder whose line is not written yet.
    store: Mutex<()>,
    /// Instances whose import of old logs (and repair) runs: a second open of the same build
    /// does not start another one; another build gets its own.
    importing: Mutex<HashSet<PathBuf>>,
    /// Games outside DXMod whose log is already archived (not followed again).
    pub(crate) skip_pids: Mutex<HashSet<u32>>,
    /// Tests: pulse sessions only where a test turns them on.
    #[cfg(test)]
    pub(crate) test_on: AtomicBool,
    /// Tests: the pid a resumed session must still be running as.
    #[cfg(test)]
    pub(crate) test_hooks: Mutex<TestHooks>,
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestHooks {
    /// Treat this pid as a running game (resume).
    pub alive_pid: Option<u32>,
    /// A shorter post-load than the real 10 s.
    pub post_load_secs: Option<i64>,
    /// The monitor of games outside DXMod may start sessions (off: other tests' fake games).
    pub monitor: bool,
}

type SessionsCache = (PathBuf, Option<(u64, SystemTime)>, Arc<Vec<Stored>>);

#[derive(Default)]
struct Inner {
    live: Option<Live>,
    ended: Option<PulseState>,
    generation: u64,
    last_emit: Option<Instant>,
    /// A background parse of the newest save for the idle view is running.
    idle_parse: bool,
    /// Ends of DXMod games that came while their session was not live yet (it waits for an
    /// older one to finish): applied as soon as it starts, so it never hangs.
    pending_ends: Vec<(PendingEnd, Instant)>,
}

/// An end that came before its session started.
#[derive(Debug, Clone)]
enum PendingEnd {
    /// `pulse_game_finished` of this timeline event (`None`: the launch had no event).
    Game(Option<String>, End),
    /// `pulse_launch_failed` of a launch that began at this Unix ms.
    Failed(i64, End),
}

impl PendingEnd {
    fn applies_to(&self, l: &Live) -> bool {
        if l.launched_by != PulseLaunchedBy::Dxmod {
            return false;
        }
        match self {
            PendingEnd::Game(Some(id), _) => l.timeline_event_id.as_deref() == Some(id.as_str()),
            PendingEnd::Game(None, e) => l.started_ms <= e.ended_ms,
            // Only a session of that launch: started after it began, before it failed.
            PendingEnd::Failed(since, e) => l.started_ms >= *since && l.started_ms <= e.ended_ms,
        }
    }

    fn end(&self) -> End {
        match self {
            PendingEnd::Game(_, e) | PendingEnd::Failed(_, e) => e.clone(),
        }
    }
}

/// Pending ends older than this are dropped (their session never came).
const PENDING_END_FOR: Duration = Duration::from_secs(600);

impl Core {
    fn pulse(&self) -> MutexGuard<'_, Inner> {
        lock(&self.pulse.inner)
    }

    /// «Пульс» is on for the open instance (`pulse.enabled`, default on).
    pub(crate) fn pulse_enabled(&self, inst: &Instance) -> bool {
        #[cfg(test)]
        if !self.pulse.test_on.load(Ordering::SeqCst) {
            return false;
        }
        self.settings
            .read(|s| s.instance(&inst.dir).and_then(|i| i.pulse_enabled))
            != Some(false)
    }

    /// Tests: turn «Пульс» on for this core (it is off in tests by default, so other tests'
    /// fake games never start sessions).
    #[cfg(test)]
    pub(crate) fn pulse_test_enable(&self) {
        self.pulse.test_on.store(true, Ordering::SeqCst);
    }

    fn pulse_emit(&self, state: &PulseState) {
        self.events.emit(
            EV_PULSE,
            serde_json::to_value(state).unwrap_or(serde_json::Value::Null),
        );
    }

    // ------------------------------------------------------------------- session hooks

    /// The open instance or profile changed: the ended view is dropped; a session left by a
    /// power cut is resumed or finished; old logs are imported; the monitor of games started
    /// outside DXMod runs.
    pub(crate) fn pulse_session_changed(self: &Arc<Self>) {
        {
            let mut p = self.pulse();
            p.ended = None;
        }
        let Ok(inst) = self.with_session(|s| Ok(s.instance.clone())) else {
            return;
        };
        if !self.pulse_enabled(&inst) {
            return;
        }
        let weak = Arc::downgrade(self);
        let _ = std::thread::Builder::new()
            .name("dxmod-pulse-open".into())
            .spawn(move || {
                if let Some(core) = weak.upgrade() {
                    core.pulse_recover(&inst);
                    // One import (and repair) at a time, however often the build is reopened.
                    let key = inst.dir.clone();
                    if lock(&core.pulse.importing).insert(key.clone()) {
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            core.pulse_repair(&inst);
                            core.pulse_import(&inst);
                        }));
                        if r.is_err() {
                            core.log("pulse: the repair or import of old logs panicked");
                        }
                        lock(&core.pulse.importing).remove(&key);
                    }
                }
            });
        if !self.pulse.monitor.swap(true, Ordering::SeqCst) {
            let weak = Arc::downgrade(self);
            let _ = std::thread::Builder::new()
                .name("dxmod-pulse-monitor".into())
                .spawn(move || pulse_monitor(weak));
        }
    }

    /// A DXMod game launch is running (its timeline event `event_id`; `pid` = the process DXMod
    /// started, kept with its start time so the tail can resume after a DXMod restart). A session
    /// that is still open (it never got its end) is ended first: it must never block the new one.
    pub(crate) fn pulse_game_started(
        self: &Arc<Self>,
        launch: &PulseLaunch,
        event_id: Option<&str>,
        pid: Option<u32>,
    ) {
        if !self.pulse_enabled(&launch.instance) {
            return;
        }
        let mut live = self.pulse_new_live(
            event_id.map(str::to_string),
            launch.instance.clone(),
            Some(launch.profile.clone()),
            launch.hunt_step,
            PulseLaunchedBy::Dxmod,
            now_ms(),
            None,
            &launch.my_games,
            launch.saves_dir.clone(),
            (launch.full.clone(), launch.light.clone()),
        );
        if let Some(p) = pid.and_then(GameProcess::open) {
            live.pid = Some(p.pid);
            live.pid_created_ms = Some(p.created_ms);
        }
        let stale = {
            let mut p = self.pulse();
            match p.live.as_mut() {
                Some(old) => {
                    if old.end.is_none() {
                        old.end = Some(End {
                            ended_ms: now_ms(),
                            outcome: PulseOutcome::Unknown,
                            crash_log: None,
                        });
                    }
                    true
                }
                None => false,
            }
        };
        if !stale {
            self.pulse_start(live, None);
            return;
        }
        self.log("pulse: an older session was still open; it is finished before the new game");
        let weak = Arc::downgrade(self);
        let _ = std::thread::Builder::new()
            .name("dxmod-pulse-next".into())
            .spawn(move || {
                let t = Instant::now();
                while t.elapsed() < Duration::from_secs(120) {
                    let Some(core) = weak.upgrade() else { return };
                    if core.pulse().live.is_none() {
                        core.pulse_start(live, None);
                        return;
                    }
                    drop(core);
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
    }

    /// A launch that began at `since_ms` failed after all: a DXMod session it opened (none
    /// older) is ended, so it never stays open and blocks the next game.
    pub(crate) fn pulse_launch_failed(&self, since_ms: i64) {
        let end = End {
            ended_ms: now_ms(),
            outcome: PulseOutcome::Unknown,
            crash_log: None,
        };
        let mut p = self.pulse();
        if let Some(l) = p.live.as_mut()
            && l.launched_by == PulseLaunchedBy::Dxmod
            && l.started_ms >= since_ms
            && l.end.is_none()
        {
            l.end = Some(end);
            return;
        }
        // Its session may still wait for an older one to finish.
        p.pending_ends.push((PendingEnd::Failed(since_ms, end), Instant::now()));
    }

    /// The DXMod game launch ended with `outcome` — the timeline game event's (`ok` / `crash` /
    /// `unknown` by the same rules), so the session's end says what «Машина времени» says: the
    /// worker reads the rest of the log and finishes the session.
    pub(crate) fn pulse_game_finished(
        &self,
        event_id: Option<&str>,
        outcome: PulseOutcome,
        crash_log: Option<PathBuf>,
    ) {
        let end = End {
            ended_ms: now_ms(),
            outcome,
            crash_log,
        };
        let mut p = self.pulse();
        if let Some(live) = p.live.as_mut()
            && live.launched_by == PulseLaunchedBy::Dxmod
            && live.end.is_none()
            && (event_id.is_none() || live.timeline_event_id.as_deref() == event_id)
        {
            live.end = Some(end);
            return;
        }
        // The game's session is not live yet (it waits for an older session to finish): it gets
        // this end as soon as it starts.
        p.pending_ends
            .push((PendingEnd::Game(event_id.map(str::to_string), end), Instant::now()));
    }

    #[allow(clippy::too_many_arguments)]
    fn pulse_new_live(
        &self,
        id: Option<String>,
        instance: Arc<Instance>,
        profile: Option<String>,
        hunt_step: Option<u32>,
        launched_by: PulseLaunchedBy,
        started_ms: i64,
        process: Option<GameProcess>,
        my_games: &Path,
        saves_dir: Option<PathBuf>,
        (full, light): (Vec<String>, Vec<String>),
    ) -> Live {
        let anchor = naive_of_ms(started_ms);
        #[allow(unused_mut)]
        let mut cfg = Config::default();
        #[cfg(test)]
        if let Some(p) = lock(&self.pulse.test_hooks).post_load_secs {
            cfg.post_load_secs = p;
        }
        Live {
            timeline_event_id: id.clone().filter(|_| launched_by == PulseLaunchedBy::Dxmod),
            id,
            dir: pulse_dir(&instance),
            instance,
            profile,
            hunt_step,
            launched_by,
            started_ms,
            pid: process.as_ref().map(|p| p.pid),
            pid_created_ms: process.as_ref().map(|p| p.created_ms),
            process,
            log_dir: my_games.join("Logs").join("Script"),
            saves_dir,
            crash_dir: crate::crashes::crash_logs_dir(my_games),
            full,
            light,
            identity: None,
            offset: 0,
            busy_since: None,
            live_read: true,
            log_done: false,
            agg: Aggregator::new(cfg, Some(anchor)),
            last_bytes: Instant::now(),
            settled: true,
            snapshots: Vec::new(),
            queue: VecDeque::new(),
            parsing: false,
            failed_tmp: Vec::new(),
            tmp_seen: HashMap::new(),
            save_times: Vec::new(),
            setup: Setup::default(),
            max_level: PulseLevel::Unknown,
            first_seen: HashMap::new(),
            end: None,
            last_live: None,
            last_phase: None,
            changed: true,
            generation: 0,
            discard: false,
            last_pid_check: None,
        }
    }

    /// Installs `live` and starts its worker and setup. `resume_offset`: re-read the log from
    /// the start up to the end (a resumed session).
    fn pulse_start(self: &Arc<Self>, mut live: Live, resume: Option<LogIdentity>) {
        let generation = {
            let mut p = self.pulse();
            if p.live.is_some() {
                self.log("pulse: a session is already running; the new game is not followed");
                return;
            }
            p.generation += 1;
            p.ended = None;
            live.generation = p.generation;
            live.identity = resume;
            p.pending_ends.retain(|(_, t)| t.elapsed() < PENDING_END_FOR);
            if live.end.is_none()
                && let Some(i) = p.pending_ends.iter().position(|(e, _)| e.applies_to(&live))
            {
                let (e, _) = p.pending_ends.remove(i);
                live.end = Some(e.end());
                self.log("pulse: the game ended before its session started; it is finished at once");
            }
            p.live = Some(live);
            p.generation
        };
        let weak = Arc::downgrade(self);
        let _ = std::thread::Builder::new()
            .name("dxmod-pulse-setup".into())
            .spawn({
                let weak = weak.clone();
                move || pulse_setup(weak, generation)
            });
        let spawned = std::thread::Builder::new()
            .name("dxmod-pulse".into())
            .spawn(move || pulse_worker(weak, generation));
        if spawned.is_err() {
            self.log("pulse: the tail thread could not start");
            self.pulse().live = None;
        }
    }

    // -------------------------------------------------------------------------- API

    /// `getPulse`: the running session, else the last one that ended (with the pre-launch
    /// signals of the next game), else the pre-launch view of the newest saves.
    pub fn get_pulse(self: &Arc<Self>) -> AppResult<PulseState> {
        self.wait_ready();
        {
            let mut p = self.pulse();
            if let Some(live) = p.live.as_mut() {
                return Ok(view::state(live, now_ms()));
            }
        }
        let pre = self.pulse_prelaunch();
        let ended = self.pulse().ended.clone();
        Ok(match ended {
            Some(mut e) => {
                for s in pre.signals {
                    if !e.signals.iter().any(|x| x.id == s.id && x.save == s.save) {
                        e.signals.push(s);
                    }
                }
                e
            }
            None => view::idle(&pre, self.pulse_logging_quick()),
        })
    }

    /// The logging state for the idle view (no waiting for the index).
    fn pulse_logging_quick(&self) -> PulseLogging {
        let ready = self
            .with_session(|s| Ok(s.index.is_some() && s.index_generation == s.generation))
            .unwrap_or(false);
        if !ready {
            return PulseLogging::Unknown;
        }
        match self.papyrus_chain().map(|c| c.effective(logging::KEY_LOGGING)) {
            Ok(Some(true)) => PulseLogging::On,
            Ok(Some(false)) => PulseLogging::Off,
            _ => PulseLogging::Unknown,
        }
    }

    /// The pre-launch view of the active profile (cached save facts only; the newest save is
    /// parsed in the background when it is not cached yet, then `pulse` is sent).
    pub(crate) fn pulse_prelaunch(self: &Arc<Self>) -> view::Prelaunch {
        let Ok(Some(dir)) = self.with_session(|s| Ok(crate::crashes::saves_dir(s, self.user_dirs.as_ref())))
        else {
            return view::Prelaunch::default();
        };
        let sources = self.saves_sources_now();
        let (pre, missing) = view::prelaunch(self, &dir, sources.as_deref(), None);
        if let Some(p) = missing {
            let start = {
                let mut g = self.pulse();
                !std::mem::replace(&mut g.idle_parse, true)
            };
            if start {
                let weak = Arc::downgrade(self);
                let _ = std::thread::Builder::new()
                    .name("dxmod-pulse-idle".into())
                    .spawn(move || {
                        tail::background_priority(true);
                        if let Some(core) = weak.upgrade() {
                            let _ = core.saves_facts(&p);
                            core.pulse().idle_parse = false;
                            if core.pulse().live.is_none()
                                && let Ok(state) = core.get_pulse()
                            {
                                core.pulse_emit(&state);
                            }
                        }
                    });
            }
        }
        pre
    }

    fn pulse_instance(&self) -> AppResult<Arc<Instance>> {
        self.with_session(|s| Ok(s.instance.clone()))
    }

    /// `sessions.jsonl` of `inst` (cached by the file's size and time).
    pub(crate) fn pulse_sessions(&self, inst: &Instance) -> Arc<Vec<Stored>> {
        let dir = pulse_dir(inst);
        let stamp = std::fs::metadata(dir.join(store::SESSIONS))
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)));
        let mut c = lock(&self.pulse.sessions);
        if let Some((d, st, list)) = c.as_ref()
            && *d == dir
            && *st == stamp
        {
            return list.clone();
        }
        let list = Arc::new(store::read_sessions(&dir));
        *c = Some((dir, stamp, list.clone()));
        list
    }

    /// The summary with the timeline's current outcome (a crash log may come after the end).
    fn pulse_overlay(&self, s: &Stored, spans: &[crate::timeline::GameSpan]) -> PulseSessionSummary {
        let mut out = s.summary.clone();
        if let Some(id) = &s.summary.timeline_event_id
            && let Some(g) = spans.iter().find(|g| &g.id == id)
        {
            use crate::api::GameOutcome;
            out.try_on = g.try_on.as_ref().map(|t| t.title.clone());
            match g.outcome {
                GameOutcome::Crash => {
                    out.outcome = PulseOutcome::Crash;
                    out.crash_id = g
                        .crash_log
                        .as_deref()
                        .and_then(|c| Path::new(c).file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .or(out.crash_id);
                }
                GameOutcome::Ok => out.outcome = PulseOutcome::Ok,
                _ => {}
            }
        }
        out
    }

    /// `listPulseSessions`: newest first; `before` = a session id.
    pub fn list_pulse_sessions(&self, q: &PulseSessionsQuery) -> AppResult<Vec<PulseSessionSummary>> {
        self.wait_ready();
        let Ok(inst) = self.pulse_instance() else {
            return Ok(Vec::new());
        };
        let list = self.pulse_sessions(&inst);
        let spans = self.timeline_game_sessions();
        let mut all: Vec<&Stored> = list.iter().collect();
        all.sort_by_key(|s| std::cmp::Reverse(s.started_ms));
        let start = match q.before.as_deref() {
            Some(id) => match all.iter().position(|s| s.summary.id == id) {
                Some(i) => i + 1,
                None => return Err(AppError::new("Сеанс не найден: обновите список.")),
            },
            None => 0,
        };
        Ok(all
            .into_iter()
            .skip(start)
            .take(q.limit.clamp(1, 200) as usize)
            .map(|s| self.pulse_overlay(s, &spans))
            .collect())
    }

    /// `getPulseSession`.
    pub fn get_pulse_session(&self, id: &str) -> AppResult<PulseSessionDetail> {
        self.wait_ready();
        let inst = self.pulse_instance()?;
        let list = self.pulse_sessions(&inst);
        let s = list
            .iter()
            .find(|s| s.summary.id == id)
            .ok_or_else(|| AppError::new("Сеанс «Пульса» не найден (возможно, он удалён по сроку хранения)."))?;
        let mut d = store::read_detail(&pulse_dir(&inst), &s.folder)
            .ok_or_else(|| AppError::new("Подробности сеанса не читаются."))?
            .detail;
        let spans = self.timeline_game_sessions();
        d.summary = self.pulse_overlay(s, &spans);
        Ok(d)
    }

    /// Unpacks the archived log of session `id` into `<data>\cache\pulse-logs\` and returns the
    /// file (older unpacked copies are removed).
    pub fn pulse_unpack_log(&self, id: &str) -> AppResult<PathBuf> {
        let inst = self.pulse_instance()?;
        let list = self.pulse_sessions(&inst);
        let s = list
            .iter()
            .find(|s| s.summary.id == id)
            .ok_or_else(|| AppError::new("Сеанс «Пульса» не найден."))?;
        if !s.summary.log_archived {
            return Err(AppError::new("Журнал этого сеанса не сохранён (его не было или он не прочитался)."));
        }
        let out_dir = self.paths.data_dir.join("cache").join("pulse-logs");
        if let Ok(rd) = std::fs::read_dir(&out_dir) {
            for e in rd.flatten() {
                let old = e
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|d| d > Duration::from_secs(3600));
                if old {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        let out = out_dir.join(format!("{}-Papyrus.log", s.folder));
        store::unpack_log(&pulse_dir(&inst), &s.folder, &out)
            .map_err(|e| AppError::new(format!("Журнал не распаковался: {e}")))?;
        Ok(out)
    }

    /// `openPulseLog`: the unpacked copy in the default text viewer.
    pub fn open_pulse_log(&self, id: &str) -> AppResult<()> {
        self.wait_ready();
        let p = self.pulse_unpack_log(id)?;
        self.log(&format!("pulse: open log {}", p.display()));
        crate::folders::open_in_explorer(&p)
    }

    /// The badges of the open instance's sessions: by timeline event id, and the sessions
    /// outside DXMod with their time spans (for crash reports).
    pub(crate) fn pulse_badges(&self) -> Badges {
        let Ok(inst) = self.pulse_instance() else {
            return Badges::default();
        };
        let list = self.pulse_sessions(&inst);
        let mut b = Badges::default();
        for s in list.iter() {
            let badge = badge_of(s);
            if let Some(id) = &s.summary.timeline_event_id {
                b.by_event.insert(id.clone(), badge.clone());
            }
            b.spans.push((s.started_ms, s.ended_ms, badge));
        }
        b
    }

    /// Whether the newest save before `ms` (cached facts) was «плохо» by the save doctor.
    pub(crate) fn pulse_save_bad_before(&self, ms: i64) -> bool {
        let Ok(Some(dir)) = self.with_session(|s| Ok(crate::crashes::saves_dir(s, self.user_dirs.as_ref())))
        else {
            return false;
        };
        view::bad_save_before(self, &dir, ms)
    }
}

/// Badges for the timeline and crash reports.
#[derive(Default)]
pub(crate) struct Badges {
    pub by_event: HashMap<String, PulseBadge>,
    pub spans: Vec<(i64, Option<i64>, PulseBadge)>,
}

impl Badges {
    /// The badge of a crash: its timeline session's, else a session that ran at that time.
    pub fn of_crash(&self, event: Option<&str>, at_ms: i64) -> Option<PulseBadge> {
        if let Some(b) = event.and_then(|e| self.by_event.get(e)) {
            return Some(b.clone());
        }
        self.spans
            .iter()
            .find(|(s, e, _)| at_ms >= s - 2_000 && e.is_none_or(|e| at_ms <= e + 120_000))
            .map(|(_, _, b)| b.clone())
    }
}

pub(crate) fn badge_of(s: &Stored) -> PulseBadge {
    PulseBadge {
        session_id: s.summary.id.clone(),
        level: s.summary.level,
        dumps: s.summary.dumps,
        top_holder: s.top_holder_text.clone(),
    }
}

// ------------------------------------------------------------------------------ threads

/// Background work at the start of a session: the logging chain, the previous session, the
/// build's overload crashes, the pre-launch view, the script sources.
fn pulse_setup(weak: Weak<Core>, generation: u64) {
    let Some(core) = weak.upgrade() else { return };
    let (inst, profile, hunt, saves_dir, id, started_ms) = {
        let p = core.pulse();
        let Some(l) = p.live.as_ref().filter(|l| l.generation == generation) else {
            return;
        };
        (
            l.instance.clone(),
            l.profile.clone(),
            l.hunt_step,
            l.saves_dir.clone(),
            l.session_id(),
            l.started_ms,
        )
    };
    let mut setup = Setup::default();
    if let Ok(chain) = core.papyrus_chain() {
        setup.logging = Some(match chain.effective(logging::KEY_LOGGING) {
            Some(true) => PulseLogging::On,
            Some(false) => PulseLogging::Off,
            None => PulseLogging::Unknown,
        });
        setup.dump_timeout_ms = chain.dump_timeout_ms();
    }
    if hunt.is_none() {
        let list = core.pulse_sessions(&inst);
        setup.prev = prev_baseline(&pulse_dir(&inst), &list, profile.as_deref(), &id, started_ms);
    }
    if let Ok(reports) = core.list_crash_reports() {
        setup.overload_crashes = reports
            .iter()
            .filter(|r| r.papyrus_overload)
            .filter_map(|r| chrono::DateTime::parse_from_rfc3339(&r.time).ok())
            .map(|t| t.timestamp_millis())
            .collect();
        setup.overload_crashes.sort_unstable();
    }
    let sources = core.saves_sources(Duration::from_secs(5));
    setup.sources = Some(sources.clone());
    if let Some(dir) = &saves_dir {
        setup.pre = view::prelaunch(&core, dir, Some(sources.as_ref()), None).0;
    }
    setup.done = true;
    let mut p = core.pulse();
    if let Some(l) = p.live.as_mut().filter(|l| l.generation == generation) {
        l.setup = setup;
        l.changed = true;
    }
}

/// The monitor of games started outside DXMod: every few seconds, when no DXMod launch runs and
/// no session is followed, a running `SkyrimSE.exe` starts an `other` session.
fn pulse_monitor(weak: Weak<Core>) {
    loop {
        std::thread::sleep(MONITOR_EVERY);
        let Some(core) = weak.upgrade() else { return };
        let Ok((inst, my_games, saves_dir, order)) = core.with_session(|s| {
            Ok((
                s.instance.clone(),
                s.user_dirs(core.user_dirs.as_ref())?.my_games,
                crate::crashes::saves_dir(s, core.user_dirs.as_ref()),
                load_order(&s.plugins),
            ))
        }) else {
            continue;
        };
        if !core.pulse_enabled(&inst) || core.events.game().is_busy() || core.pulse().live.is_some() {
            continue;
        }
        #[cfg(test)]
        if !lock(&core.pulse.test_hooks).monitor {
            continue;
        }
        let skip = lock(&core.pulse.skip_pids).clone();
        let Some(pid) = game_pids(&inst).into_iter().find(|p| !skip.contains(p)) else {
            continue;
        };
        let Some(proc_) = GameProcess::open(pid) else {
            continue;
        };
        core.log(&format!("pulse: SkyrimSE.exe {pid} runs outside DXMod; following it"));
        let started = if proc_.created_ms > 0 { proc_.created_ms } else { now_ms() };
        let live = core.pulse_new_live(
            None,
            inst,
            None,
            None,
            PulseLaunchedBy::Other,
            started,
            Some(proc_),
            &my_games,
            saves_dir,
            order,
        );
        core.pulse_start(live, None);
    }
}

/// The tail of one session: wakes on a change in `Logs\Script` or every second.
fn pulse_worker(weak: Weak<Core>, generation: u64) {
    let mut watch: Option<tail::DirWatch> = None;
    let mut watch_retry = Instant::now();
    let mut last_tick = Instant::now() - TICK_MIN;
    loop {
        let Some(core) = weak.upgrade() else { return };
        let log_dir = {
            let p = core.pulse();
            match p.live.as_ref() {
                Some(l) if l.generation == generation => l.log_dir.clone(),
                _ => return,
            }
        };
        if watch.is_none() && Instant::now() >= watch_retry {
            watch = tail::DirWatch::new(&log_dir);
            watch_retry = Instant::now() + Duration::from_secs(10);
        }
        let since = last_tick.elapsed();
        if since < TICK_MIN {
            std::thread::sleep(TICK_MIN - since);
        }
        last_tick = Instant::now();
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| core.pulse_tick(generation)))
            .unwrap_or_else(|_| {
                core.log("pulse: a tick panicked");
                false
            });
        if done {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| core.pulse_finish(generation)));
            if r.is_err() {
                core.log("pulse: finishing the session panicked");
                let mut p = core.pulse();
                if p.live.as_ref().is_some_and(|l| l.generation == generation) {
                    p.live = None;
                }
            }
            return;
        }
        drop(core);
        match watch.as_mut() {
            Some(w) => {
                w.wait(TICK_MAX);
            }
            None => std::thread::sleep(TICK_MAX),
        }
    }
}

/// One snapshot parser at a time, at background priority.
fn pulse_parse_saves(weak: Weak<Core>, generation: u64) {
    tail::background_priority(true);
    loop {
        let Some(core) = weak.upgrade() else { return };
        let next = {
            let mut p = core.pulse();
            let Some(l) = p.live.as_mut().filter(|l| l.generation == generation) else {
                return;
            };
            match l.queue.pop_front() {
                Some(f) => f,
                None => {
                    l.parsing = false;
                    return;
                }
            }
        };
        let facts = core.saves_facts(&next);
        let sources = core.saves_sources_now();
        let mut p = core.pulse();
        let Some(l) = p.live.as_mut().filter(|l| l.generation == generation) else {
            return;
        };
        if let Some(f) = facts {
            let src = sources.or_else(|| l.setup.sources.clone());
            let snap = view::snap_of(&next, f, src.as_deref(), true, l);
            l.snapshots.retain(|s| s.file != snap.file);
            l.snapshots.push(snap);
            l.snapshots.sort_by_key(|s| s.saved_ms);
            l.changed = true;
        }
    }
}

impl Core {
    /// One tick of the tail. Returns `true` when the session is over (the caller finishes it).
    fn pulse_tick(self: &Arc<Self>, generation: u64) -> bool {
        // 0. A DXMod game: the pid of its own `SkyrimSE.exe` (DXMod may have started the SKSE
        // loader, which exits at once) goes to `live.json`, so a restarted DXMod can resume.
        let look = {
            let mut p = self.pulse();
            let Some(l) = p.live.as_mut().filter(|l| l.generation == generation) else {
                return false;
            };
            let due = l.launched_by == PulseLaunchedBy::Dxmod
                && l.process.is_none()
                && l.end.is_none()
                && l.last_pid_check.is_none_or(|t| t.elapsed() >= Duration::from_secs(3));
            if due {
                l.last_pid_check = Some(Instant::now());
            }
            due.then_some((l.pid, l.started_ms, l.instance.clone()))
        };
        if let Some((pid, started, inst)) = look {
            let games = game_pids(&inst);
            let alive = pid
                .filter(|p| games.contains(p))
                .and_then(GameProcess::open)
                .filter(|p| p.exited().is_none());
            if alive.is_none() {
                let game = games
                    .into_iter()
                    .filter_map(GameProcess::open)
                    .filter(|p| p.created_ms >= started - OPEN_SLACK_MS)
                    .max_by_key(|p| p.created_ms);
                if let Some(g) = game {
                    let mut p = self.pulse();
                    if let Some(l) = p.live.as_mut().filter(|l| l.generation == generation) {
                        l.pid = Some(g.pid);
                        l.pid_created_ms = Some(g.created_ms);
                        l.last_live = None; // written at this tick
                    }
                }
            }
        }
        // 1. What to read (under the lock), then the disk without it.
        let (log_dir, identity, offset, saves_dir, started_ms, anchor, ending, log_done) = {
            let mut p = self.pulse();
            let Some(l) = p.live.as_mut().filter(|l| l.generation == generation) else {
                return false;
            };
            // A game outside DXMod ended.
            if l.end.is_none()
                && let Some(pr) = &l.process
                && let Some(code) = pr.exited()
            {
                let ended = now_ms();
                let crash = crate::crashes::crash_log_since(&l.crash_dir, l.started_ms, Some(ended + 5_000));
                l.end = Some(End {
                    ended_ms: ended,
                    outcome: if crash.is_some() || code.is_some_and(|c| c >= 0xC000_0000) {
                        PulseOutcome::Crash
                    } else if code == Some(0) && ended - l.started_ms >= OK_MIN_MS {
                        PulseOutcome::Ok
                    } else {
                        PulseOutcome::Unknown
                    },
                    crash_log: crash,
                });
            }
            (
                l.log_dir.clone(),
                l.identity.clone(),
                l.offset,
                l.saves_dir.clone(),
                l.started_ms,
                l.anchor(),
                l.end.is_some(),
                l.log_done,
            )
        };
        let saves = saves_dir
            .as_deref()
            .map(|d| scan_saves(d, started_ms))
            .unwrap_or_default();
        let mut found_identity = None;
        let mut bytes = Vec::new();
        let mut busy = false;
        let mut rotated_done = false;
        match &identity {
            None => {
                if let Ok(Some(id)) = tail::identity_of(&log_dir.join(tail::LOG_NAMES[0]))
                    && let Some((st, _)) = plog::parse_stamp(&id.first_line)
                {
                    let t = plog::Clock::new(Some(anchor)).resolve(&st);
                    if ms_of_naive(t) >= started_ms - OPEN_SLACK_MS {
                        found_identity = Some(id);
                    }
                }
            }
            Some(id) if !log_done => {
                let mut budget = if ending { 64 } else { 1 };
                let mut off = offset;
                loop {
                    match tail::locate(&log_dir, id) {
                        Ok(Some(path)) => {
                            let rotated = !path.ends_with(tail::LOG_NAMES[0]);
                            match tail::read_from(&path, off, tail::MAX_TICK_BYTES) {
                                Ok((b, len)) => {
                                    off += b.len() as u64;
                                    let empty = b.is_empty();
                                    bytes.extend(b);
                                    if empty && rotated {
                                        rotated_done = true;
                                    }
                                    if empty || off >= len {
                                        if rotated {
                                            rotated_done = true;
                                        }
                                        break;
                                    }
                                }
                                Err(e) if tail::is_busy(&e) => {
                                    busy = true;
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                        Ok(None) => {
                            // Gone (more than 4 rotations, or deleted): what was read is all.
                            rotated_done = true;
                            break;
                        }
                        Err(_) => {
                            busy = true;
                            break;
                        }
                    }
                    budget -= 1;
                    if budget == 0 {
                        break;
                    }
                }
            }
            Some(_) => {}
        }
        // A game outside DXMod whose log a session already holds (DXMod restarted while it ran,
        // and that session was finished from the log): not followed twice.
        let known_log = match &found_identity {
            Some(id) => {
                let other = {
                    let p = self.pulse();
                    p.live
                        .as_ref()
                        .filter(|l| l.generation == generation && l.launched_by == PulseLaunchedBy::Other)
                        .map(|l| l.instance.clone())
                };
                other.is_some_and(|inst| {
                    self.pulse_sessions(&inst)
                        .iter()
                        .any(|s| s.log_key.as_deref() == Some(id.first_line.as_str()))
                })
            }
            None => false,
        };

        // 2. Feed (under the lock).
        let (emit, write_live, finished) = {
            let mut p = self.pulse();
            let Some(l) = p.live.as_mut().filter(|l| l.generation == generation) else {
                return false;
            };
            if known_log {
                l.discard = true;
                return true;
            }
            let found_now = found_identity.clone();
            if let Some(id) = found_identity {
                self.log(&format!("pulse: log of session {} found: {}", l.session_id(), id.first_line));
                l.identity = Some(id);
                l.offset = 0;
                l.changed = true;
            }
            for (path, ms) in &saves.written {
                if !l.save_times.iter().any(|(p, _)| p == path) {
                    l.save_times.push((path.clone(), *ms));
                }
                l.agg.note_save(naive_of_ms(*ms));
            }
            for path in &saves.stable {
                if !l.queue.contains(path) && !l.snapshots.iter().any(|s| s.in_session && &s.file == path) {
                    l.queue.push_back(path.clone());
                }
            }
            for t in &saves.zero_tmp {
                let first = l.tmp_seen.entry(t.0.clone()).or_insert((t.1, Instant::now()));
                let name = t.0.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if first.1.elapsed() >= Duration::from_secs(5) && !l.failed_tmp.iter().any(|(n, _)| *n == name) {
                    l.failed_tmp.push((name, t.1));
                    l.changed = true;
                }
            }
            // A temp file that grew or went away was a save in progress, not a failed one.
            l.tmp_seen
                .retain(|p, _| saves.zero_tmp.iter().any(|t| &t.0 == p));
            if busy {
                let since = *l.busy_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= BUSY_GRACE && l.live_read {
                    l.live_read = false;
                    l.changed = true;
                }
            } else if l.identity.is_some() {
                l.busy_since = None;
                if !l.live_read {
                    l.live_read = true;
                    l.changed = true;
                }
            }
            if !bytes.is_empty() {
                l.offset += bytes.len() as u64;
                l.agg.feed(&bytes);
                l.last_bytes = Instant::now();
                l.settled = false;
                l.changed = true;
            } else if !l.settled && l.last_bytes.elapsed() >= SETTLE_AFTER {
                l.agg.settle();
                l.settled = true;
                l.changed = true;
            }
            if rotated_done {
                l.log_done = true;
            }
            // Snapshots: one parser at a time.
            if !l.queue.is_empty() && !l.parsing {
                l.parsing = true;
                let weak = Arc::downgrade(self);
                let _ = std::thread::Builder::new()
                    .name("dxmod-pulse-saves".into())
                    .spawn(move || pulse_parse_saves(weak, generation));
            }
            let phase = view::phase(l);
            let phase_changed = l.last_phase != Some(phase);
            if phase_changed {
                l.last_phase = Some(phase);
                l.changed = true;
            }
            let write_live = phase_changed || l.last_live.is_none_or(|t| t.elapsed() >= LIVE_EVERY);
            if write_live {
                l.last_live = Some(Instant::now());
            }
            // The end: the log read to its end (or never found) and the snapshots parsed.
            let overdue = l
                .end
                .as_ref()
                .is_some_and(|e| now_ms() - e.ended_ms > END_WAIT_MS);
            let finished = ending
                && found_now.is_none()
                && ((bytes.is_empty() && !busy && l.queue.is_empty() && !l.parsing && saves.pending == 0)
                    || overdue);
            let due = p.last_emit.is_none_or(|t| t.elapsed() >= EMIT_EVERY);
            let l = p.live.as_mut().unwrap_or_else(|| unreachable!());
            let emit = if l.changed && due && !finished {
                l.changed = false;
                Some(view::state(l, now_ms()))
            } else {
                None
            };
            if emit.is_some() {
                p.last_emit = Some(Instant::now());
            }
            let lf = if write_live {
                let l = p.live.as_ref().unwrap_or_else(|| unreachable!());
                Some((l.dir.clone(), l.live_file()))
            } else {
                None
            };
            (emit, lf, finished)
        };
        if let Some((dir, lf)) = write_live
            && let Err(e) = store::write_live(&dir, &lf)
        {
            self.log(&format!("pulse: live.json not written: {e}"));
        }
        if let Some(state) = emit {
            self.pulse_emit(&state);
        }
        finished
    }

    /// The end of a session: the summary, the detail, the archived log, the timeline badge,
    /// retention; `live.json` goes last.
    fn pulse_finish(self: &Arc<Self>, generation: u64) {
        // Nothing is written for a game outside DXMod whose log a session already holds, nor for
        // one that left no log and no save (nothing to show).
        let discarded = {
            let mut p = self.pulse();
            match p.live.as_ref() {
                Some(l)
                    if l.generation == generation
                        && (l.discard
                            || (l.launched_by == PulseLaunchedBy::Other
                                && l.identity.is_none()
                                && !l.snapshots.iter().any(|s| s.in_session))) =>
                {
                    let (known, pid, dir, line) = (
                        l.discard,
                        l.pid,
                        l.dir.clone(),
                        l.identity.as_ref().map(|i| i.first_line.clone()).unwrap_or_default(),
                    );
                    p.live = None;
                    Some((known, pid, dir, line))
                }
                _ => None,
            }
        };
        if let Some((known, pid, dir, line)) = discarded {
            store::remove_live(&dir);
            if known {
                if let Some(pid) = pid {
                    lock(&self.pulse.skip_pids).insert(pid);
                }
                self.log(&format!("pulse: the log «{line}» is already a session; this game is not followed twice"));
            } else {
                self.log("pulse: a game outside DXMod left no Papyrus log and no save; nothing recorded");
            }
            return;
        }
        let (stored, detail, folder, dir, identity, log_dir, inst, event) = {
            let mut p = self.pulse();
            let Some(l) = p.live.as_mut().filter(|l| l.generation == generation) else {
                return;
            };
            l.agg.finish();
            if l.end.is_none() {
                l.end = Some(End {
                    ended_ms: now_ms(),
                    outcome: PulseOutcome::Unknown,
                    crash_log: None,
                });
            }
            let (stored, detail) = view::finish(l);
            (
                stored,
                detail,
                l.folder(),
                l.dir.clone(),
                l.identity.clone(),
                l.log_dir.clone(),
                l.instance.clone(),
                l.timeline_event_id.clone(),
            )
        };
        let mut stored = stored;
        let mut detail = detail;
        {
            // Archive → detail → the `sessions.jsonl` line → retention, as one step for every
            // other writer of the store (an import, a repair, a late crash log of the timeline).
            let _store = lock(&self.pulse.store);
            // The outcome is the timeline game event's as it is now (a crash log may have come
            // after the game's end); under the store lock, so a later change finds this line.
            if let Some(ev) = &event
                && let Some(g) = self.timeline_game_sessions().into_iter().find(|g| &g.id == ev)
                && sync_outcome(&mut stored.summary, &g)
            {
                detail.detail.summary.outcome = stored.summary.outcome;
                detail.detail.summary.crash_id = stored.summary.crash_id.clone();
            }
            if let Some(id) = &identity {
                match tail::locate(&log_dir, id) {
                    Ok(Some(path)) => match store::archive_log(&dir, &folder, &path) {
                        Ok(meta) => {
                            stored.summary.log_archived = true;
                            detail.detail.summary.log_archived = true;
                            stored.log_key = Some(meta.first_line);
                        }
                        Err(e) => self.log(&format!("pulse: log not archived: {e}")),
                    },
                    Ok(None) => self.log("pulse: the session's log is gone; not archived"),
                    Err(e) => self.log(&format!("pulse: log busy at the end; not archived: {e}")),
                }
            }
            if let Err(e) = store::write_detail(&dir, &folder, &detail) {
                self.log(&format!("pulse: detail.json not written: {e}"));
            }
            stored.bytes = store::folder_bytes(&store::session_dir(&dir, &folder));
            match store::append_session(&dir, &stored) {
                Ok(()) => {}
                Err(e) => self.log(&format!("pulse: sessions.jsonl not written: {e}")),
            }
            self.pulse_retention_locked(&inst);
        }
        if let Some(ev) = &event {
            self.timeline_set_game_pulse(&inst, ev, Some(badge_of(&stored)));
        }
        store::remove_live(&dir);
        self.log(&format!(
            "pulse: session {} finished: {} entries, {} dumps, level {:?}",
            stored.summary.id, stored.summary.lines, stored.summary.dumps, stored.summary.level
        ));
        let final_state = {
            let mut p = self.pulse();
            let state = match p.live.as_mut().filter(|l| l.generation == generation) {
                Some(l) => {
                    let mut s = view::state(l, now_ms());
                    s.phase = PulsePhase::Ended;
                    s.session_id = Some(stored.summary.id.clone());
                    s.message = view::ended_message(&stored);
                    Some(s)
                }
                None => None,
            };
            if p.live.as_ref().is_some_and(|l| l.generation == generation) {
                p.live = None;
            }
            p.ended = state.clone();
            state
        };
        if let Some(s) = final_state {
            self.pulse_emit(&s);
        }
    }

    /// Retention of the instance's sessions (crashes and pinned timeline events kept). The caller
    /// holds the store lock, so no session folder is half-written now.
    fn pulse_retention_locked(&self, inst: &Instance) {
        let dir = pulse_dir(inst);
        let list = store::read_sessions(&dir);
        let spans = self.timeline_game_sessions();
        let pinned: HashSet<String> = self
            .timeline_all_events()
            .into_iter()
            .filter(|e| e.pinned)
            .map(|e| e.id)
            .collect();
        let busy = self.pulse().live.as_ref().map(|l| l.folder());
        let r = store::retain(
            &dir,
            &list,
            |s| {
                self.pulse_overlay(s, &spans).outcome == PulseOutcome::Crash
                    || s.summary
                        .timeline_event_id
                        .as_ref()
                        .is_some_and(|e| pinned.contains(e))
            },
            busy.as_deref(),
        );
        match r {
            Ok(d) if !d.is_empty() => self.log(&format!("pulse: retention dropped {} sessions", d.len())),
            Ok(_) => {}
            Err(e) => self.log(&format!("pulse: retention failed: {e}")),
        }
    }

    /// `live.json` left by a power cut or a closed DXMod: the tail resumes while the game still
    /// runs (same pid and creation time); otherwise the session is finished from its log.
    fn pulse_recover(self: &Arc<Self>, inst: &Arc<Instance>) {
        let dir = pulse_dir(inst);
        let Some(lf) = store::read_live(&dir) else { return };
        if self.pulse().live.is_some() {
            return;
        }
        let process = lf.pid.and_then(|pid| {
            #[cfg(test)]
            if lock(&self.pulse.test_hooks).alive_pid == Some(pid) {
                return Some(None);
            }
            let p = GameProcess::open(pid)?;
            (p.exited().is_none() && lf.pid_created_ms.is_none_or(|c| (c - p.created_ms).abs() < 2_000))
                .then_some(Some(p))
        });
        let alive = process.is_some();
        let mut live = self.pulse_new_live(
            lf.id.clone(),
            inst.clone(),
            lf.profile.clone(),
            lf.hunt_step,
            lf.launched_by,
            lf.started_ms,
            process.flatten(),
            Path::new(&lf.log_dir).parent().and_then(Path::parent).unwrap_or(Path::new("")),
            lf.saves_dir.as_ref().map(PathBuf::from),
            (lf.full.clone(), lf.light.clone()),
        );
        live.timeline_event_id = lf.timeline_event_id.clone();
        live.pid = lf.pid;
        live.pid_created_ms = lf.pid_created_ms;
        live.log_dir = PathBuf::from(&lf.log_dir);
        for s in &lf.snapshots {
            let p = PathBuf::from(s);
            if p.is_file() {
                live.queue.push_back(p);
            }
        }
        if !alive {
            // The game is gone with DXMod: finish from the log as it is.
            let ended = lf
                .identity
                .as_ref()
                .and_then(|id| tail::locate(&live.log_dir, id).ok().flatten())
                .and_then(|p| std::fs::metadata(p).ok()?.modified().ok())
                .map_or(lf.updated_ms, ms_of);
            live.end = Some(End {
                ended_ms: ended.max(lf.updated_ms),
                outcome: PulseOutcome::Unknown,
                crash_log: crate::crashes::crash_log_since(&live.crash_dir, lf.started_ms, Some(ended + 120_000)),
            });
            if let Some(End { crash_log: Some(_), outcome, .. }) = live.end.as_mut() {
                *outcome = PulseOutcome::Crash;
            }
        }
        self.log(&format!(
            "pulse: live.json of {} found: {}",
            live.session_id(),
            if alive { "the game still runs, the tail resumes" } else { "finishing it from the log" }
        ));
        // The aggregate is rebuilt from the log's start (deterministic), then the tail goes on.
        self.pulse_start(live, lf.identity.clone());
    }

    /// Papyrus logs of the game folder that no session holds yet (logs of games DXMod did not
    /// follow): each becomes a summary — bound to the timeline game event that ran then, else
    /// `launchedBy: "other"` — with its archived copy. Never the log of a running game.
    fn pulse_import(self: &Arc<Self>, inst: &Arc<Instance>) {
        let Ok((my_games, saves_dir, order)) = self.with_session(|s| {
            Ok((
                s.user_dirs(self.user_dirs.as_ref())?.my_games,
                crate::crashes::saves_dir(s, self.user_dirs.as_ref()),
                load_order(&s.plugins),
            ))
        }) else {
            return;
        };
        let log_dir = my_games.join("Logs").join("Script");
        let game_runs = crate::launch::GAME_PROCESSES
            .iter()
            .any(|n| !self.procs.pids_by_name(n).is_empty());
        let spans = self.timeline_game_sessions();
        let mut imported = 0;
        // The whole import is one step for the other writers (a session being finished).
        let _store = lock(&self.pulse.store);
        // Oldest first, so «прошлая игра» is right for each.
        for name in tail::LOG_NAMES.iter().rev() {
            let path = log_dir.join(name);
            let Ok(Some(id)) = tail::identity_of(&path) else { continue };
            if *name == tail::LOG_NAMES[0] && (game_runs || self.events.game().is_busy()) {
                continue;
            }
            {
                let p = self.pulse();
                if p.live.as_ref().and_then(|l| l.identity.as_ref()).is_some_and(|i| tail::same_log(i, &id)) {
                    continue;
                }
            }
            let known = self.pulse_sessions(inst);
            if known.iter().any(|s| s.log_key.as_deref() == Some(id.first_line.as_str())) {
                continue;
            }
            let Some((st, _)) = plog::parse_stamp(&id.first_line) else { continue };
            let opened_ms = ms_of_naive(plog::Clock::new(None).resolve(&st));
            let mtime = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok()).map_or(opened_ms, ms_of);
            let span = bind_span(&spans, opened_ms);
            // A span with a pulse session already (its log was archived another way): skip.
            if let Some(g) = span
                && known.iter().any(|s| s.summary.timeline_event_id.as_deref() == Some(g.id.as_str()))
            {
                continue;
            }
            let (id_opt, profile, by, started) = match span {
                Some(g) => (Some(g.id.clone()), Some(g.profile.clone()), PulseLaunchedBy::Dxmod, g.started_ms),
                None => (None, None, PulseLaunchedBy::Other, opened_ms),
            };
            let mut live = self.pulse_new_live(
                id_opt,
                inst.clone(),
                profile,
                span.and_then(|g| g.hunt_step),
                by,
                started,
                None,
                &my_games,
                saves_dir.clone(),
                order.clone(),
            );
            let crash = span
                .and_then(|g| g.crash_log.clone().map(PathBuf::from))
                .or_else(|| crate::crashes::crash_log_since(&live.crash_dir, opened_ms, Some(mtime + 120_000)));
            live.identity = Some(id.clone());
            live.end = Some(End {
                ended_ms: span.and_then(|g| g.ended_ms).unwrap_or(mtime),
                outcome: if crash.is_some() { PulseOutcome::Crash } else { PulseOutcome::Unknown },
                crash_log: crash,
            });
            // Saves written while it ran (cached facts only).
            if let Some(dir) = &saves_dir {
                for f in crate::saves::ess_files(dir) {
                    let Some(t) = std::fs::metadata(&f).ok().and_then(|m| m.modified().ok()).map(ms_of) else {
                        continue;
                    };
                    if t >= opened_ms && t <= mtime + 5_000 {
                        live.save_times.push((f.clone(), t));
                        live.agg.note_save(naive_of_ms(t));
                    }
                }
            }
            if let Err(e) = self.pulse_import_one(live, &path) {
                self.log(&format!("pulse: import of {} failed: {e}", path.display()));
            } else {
                imported += 1;
            }
        }
        if imported > 0 {
            self.log(&format!("pulse: imported {imported} earlier Papyrus logs"));
        }
    }

    /// Parses a whole log (streaming, 4 MB at a time) into a finished session.
    fn pulse_import_one(self: &Arc<Self>, mut live: Live, path: &Path) -> std::io::Result<()> {
        let mut off = 0u64;
        loop {
            let (b, len) = tail::read_from(path, off, tail::MAX_TICK_BYTES)?;
            if b.is_empty() {
                break;
            }
            off += b.len() as u64;
            live.agg.feed(&b);
            if off >= len {
                break;
            }
        }
        live.offset = off;
        live.agg.finish();
        let sources = self.saves_sources_now();
        for (f, _) in live.save_times.clone() {
            if let Some(st) = crate::saves::stamp_of(&f)
                && let Some(facts) = self.saves_cached_facts(&f, st)
            {
                let snap = view::snap_of(&f, facts, sources.as_deref(), true, &live);
                live.snapshots.push(snap);
            }
        }
        live.snapshots.sort_by_key(|s| s.saved_ms);
        live.setup.sources = sources;
        live.setup.done = true;
        let (mut stored, mut detail) = view::finish(&mut live);
        let dir = live.dir.clone();
        let folder = live.folder();
        let meta = store::archive_log(&dir, &folder, path)?;
        stored.summary.log_archived = true;
        detail.detail.summary.log_archived = true;
        stored.log_key = Some(meta.first_line);
        store::write_detail(&dir, &folder, &detail)?;
        stored.bytes = store::folder_bytes(&store::session_dir(&dir, &folder));
        store::append_session(&dir, &stored)?;
        if let Some(ev) = &live.timeline_event_id {
            self.timeline_set_game_pulse(&live.instance, ev, Some(badge_of(&stored)));
        }
        self.pulse_retention_locked(&live.instance);
        Ok(())
    }

    /// Repairs what an earlier DXMod got wrong, at every open (idempotent, crash-safe; under the
    /// store lock):
    /// 1. a session whose log opened outside its timeline game's window (`[start − 5 s, end +
    ///    5 s]`; the import of 16.11 bound the 17:36 log to the failed 17:29 launch) is bound
    ///    again — to the game that ran then, or to none (`launchedBy: "other"`). `detail.json`
    ///    first, then `sessions.jsonl` as a whole (both durable): after a power cut in between
    ///    the next open finds the same violation and writes the same result;
    /// 2. the timeline badges are made to match `sessions.jsonl`: a badge whose session is not
    ///    bound to that event is removed, a bound session's badge is set — appended only where
    ///    it differs;
    /// 3. a bound session's outcome (and crash) is made its timeline game's;
    /// 4. once: «Новые ошибки» of a session an earlier DXMod provably measured against a
    ///    main-menu-only session is made again against its previous play session.
    pub(crate) fn pulse_repair(&self, inst: &Arc<Instance>) {
        let _store = lock(&self.pulse.store);
        let dir = pulse_dir(inst);
        let mut list = store::read_sessions(&dir);
        let spans = self.timeline_game_sessions();
        let mut changed = false;
        // Games outside DXMod that left nothing (no log, no save): an earlier monitor followed
        // any `SkyrimSE.exe`, also other programs' fakes. Their folders go with retention below.
        let before = list.len();
        list.retain(|s| {
            !(s.summary.launched_by == PulseLaunchedBy::Other
                && s.log_key.is_none()
                && s.summary.lines == 0
                && s.summary.max_suspended.is_none())
        });
        if list.len() != before {
            self.log(&format!(
                "pulse: repair: {} empty sessions of games outside DXMod removed",
                before - list.len()
            ));
            changed = true;
        }
        for i in 0..list.len() {
            let s = &list[i];
            let (Some(ev), Some(key)) = (s.summary.timeline_event_id.clone(), s.log_key.clone()) else {
                continue;
            };
            let Some((st, _)) = plog::parse_stamp(&key) else { continue };
            let opened = ms_of_naive(plog::Clock::new(None).resolve(&st));
            let Some(g) = spans.iter().find(|g| g.id == ev) else { continue };
            let inside = opened >= g.started_ms - OPEN_SLACK_MS
                && g.ended_ms.is_none_or(|e| opened <= e + END_SLACK_MS);
            if inside {
                // The binding is right; the end must be this game's too (a session moved by the
                // first repair kept the failed launch's end: 17:34:23 after a 17:35:02 start).
                if let Some(e) = g.ended_ms
                    && end_wrong(list[i].started_ms, list[i].ended_ms, e)
                {
                    let s = &mut list[i];
                    self.log(&format!(
                        "pulse: repair: the end of session {} was {:?}; now its game's end {}",
                        s.summary.id,
                        s.summary.ended_at,
                        iso(e)
                    ));
                    s.ended_ms = Some(e);
                    s.summary.ended_at = Some(iso(e));
                    if !self.pulse_repair_detail(&dir, s) {
                        return;
                    }
                    changed = true;
                }
                continue;
            }
            let taken: HashSet<String> = list
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .filter_map(|(_, o)| o.summary.timeline_event_id.clone())
                .collect();
            let right = bind_span(&spans, opened).filter(|g| !taken.contains(&g.id));
            let old_id = list[i].summary.id.clone();
            let s = &mut list[i];
            s.rebound_from = Some(ev.clone());
            match right {
                Some(g) => {
                    s.summary.id = g.id.clone();
                    s.summary.timeline_event_id = Some(g.id.clone());
                    s.summary.profile = Some(g.profile.clone());
                    s.summary.launched_by = PulseLaunchedBy::Dxmod;
                    s.summary.started_at = iso(g.started_ms);
                    s.started_ms = g.started_ms;
                    s.hunt_step = g.hunt_step;
                    // The game's end (none while running: the old end is the wrong game's).
                    let end = g.ended_ms.unwrap_or_else(|| s.ended_ms.unwrap_or(opened).max(opened));
                    s.ended_ms = Some(end);
                    s.summary.ended_at = Some(iso(end));
                }
                None => {
                    s.summary.id = format!("log:{}", iso(opened));
                    s.summary.timeline_event_id = None;
                    s.summary.profile = None;
                    s.summary.launched_by = PulseLaunchedBy::Other;
                    s.summary.started_at = iso(opened);
                    s.started_ms = opened;
                    s.hunt_step = None;
                    // The log's last entry, else at least the log's open.
                    let end = store::archived_last_stamp(&dir, &s.folder)
                        .and_then(|line| plog::parse_stamp(&line).map(|(st, _)| st))
                        .map(|st| ms_of_naive(plog::Clock::new(Some(naive_of_ms(opened))).resolve(&st)))
                        .filter(|e| *e >= opened)
                        .unwrap_or_else(|| s.ended_ms.unwrap_or(opened).max(opened));
                    s.ended_ms = Some(end);
                    s.summary.ended_at = Some(iso(end));
                }
            }
            self.log(&format!(
                "pulse: repair: the session of the log «{key}» was bound to {old_id} (outside its window); now {}, {} → {:?}",
                s.summary.id, s.summary.started_at, s.summary.ended_at
            ));
            if !self.pulse_repair_detail(&dir, s) {
                return;
            }
            changed = true;
        }
        // 3. A bound session's outcome is its timeline game's (16.11 23:48: «итог неясен» in
        //    «Пульс», «Игра: 7 мин, без вылета» in «Машина времени»). `detail.json` first, then
        //    `sessions.jsonl`, as above.
        for s in list.iter_mut() {
            let Some(g) = s
                .summary
                .timeline_event_id
                .as_deref()
                .and_then(|ev| spans.iter().find(|g| g.id == ev))
            else {
                continue;
            };
            let was = s.summary.outcome;
            if sync_outcome(&mut s.summary, g) {
                self.log(&format!(
                    "pulse: repair: the outcome of session {} was {was:?}; now its game's {:?}",
                    s.summary.id, s.summary.outcome
                ));
                if !self.pulse_repair_detail(&dir, s) {
                    return;
                }
                changed = true;
            }
        }
        // 4. One-shot (marker `repairs.json`, written after `sessions.jsonl`, so a power cut only
        //    runs it again): «Новые ошибки» of sessions an earlier DXMod measured against a
        //    main-menu-only session (16.11 23:48: 273 kinds against 18:45; 11 against the play
        //    session 17:35) is made again from the stored error kinds — only with proof
        //    ([`new_errors_fix`]); everything else stays as it is. `detail.json` first (with the
        //    baseline it was measured against), then the line: after a power cut in between,
        //    the detail is already right and only the line follows.
        let mut repairs = store::read_repairs(&dir);
        let step4 = repairs.new_errors_baseline < NEW_ERRORS_REPAIR;
        let mut retry = false;
        if step4 {
            let pinned: HashSet<String> = self
                .timeline_all_events()
                .into_iter()
                .filter(|e| e.pinned)
                .map(|e| e.id)
                .collect();
            let oldest_regular = list
                .iter()
                .filter(|s| {
                    self.pulse_overlay(s, &spans).outcome != PulseOutcome::Crash
                        && !s.summary.timeline_event_id.as_ref().is_some_and(|e| pinned.contains(e))
                })
                .map(|s| s.started_ms)
                .min();
            let snapshot = list.clone();
            for s in list.iter_mut() {
                let Some(mut d) = store::read_detail(&dir, &s.folder) else {
                    if store::session_dir(&dir, &s.folder).join(store::DETAIL).exists() {
                        retry = true;
                    }
                    continue;
                };
                match new_errors_fix(&dir, &snapshot, s, &d, oldest_regular) {
                    NewErrorsFix::Keep => {}
                    NewErrorsFix::Retry => retry = true,
                    NewErrorsFix::Against(id, kinds) => {
                        let was = d.detail.summary.new_error_kinds;
                        let at = s.summary.ended_at.clone().unwrap_or_else(|| s.summary.started_at.clone());
                        view::renew_new_errors(&mut d, Some(&kinds), &at);
                        d.baseline = Some(id.clone());
                        self.log(&format!(
                            "pulse: repair: «Новые ошибки» of session {} were {was} (against a main-menu-only \
                             session); now {} against the play session {id}",
                            s.summary.id, d.detail.summary.new_error_kinds
                        ));
                        if let Err(e) = store::write_detail(&dir, &s.folder, &d) {
                            self.log(&format!("pulse: repair: detail.json not written: {e}"));
                            return;
                        }
                    }
                }
                if s.summary.new_error_kinds != d.detail.summary.new_error_kinds {
                    s.summary.new_error_kinds = d.detail.summary.new_error_kinds;
                    changed = true;
                }
            }
        }
        if changed {
            if let Err(e) = store::rewrite_sessions(&dir, &list) {
                self.log(&format!("pulse: repair: sessions.jsonl not written: {e}"));
                return;
            }
            *lock(&self.pulse.sessions) = None;
            // Folders no line names any more (the removed empty sessions) go now.
            self.pulse_retention_locked(inst);
        }
        if step4 && !retry {
            repairs.new_errors_baseline = NEW_ERRORS_REPAIR;
            if let Err(e) = store::write_repairs(&dir, &repairs) {
                self.log(&format!("pulse: repair: repairs.json not written: {e}"));
            }
        }
        // The timeline badges follow `sessions.jsonl`.
        let bound: HashMap<String, &Stored> = list
            .iter()
            .filter_map(|s| Some((s.summary.timeline_event_id.clone()?, s)))
            .collect();
        // A badge left on the event a session was wrongly bound to goes (only those: the badge of
        // a session that retention dropped stays where it was).
        let moved: HashSet<&str> = list.iter().filter_map(|s| s.rebound_from.as_deref()).collect();
        for (ev, badge) in self.timeline_game_badges(inst) {
            if moved.contains(ev.as_str())
                && !bound.get(&ev).is_some_and(|s| s.summary.id == badge.session_id)
                && self.timeline_set_game_pulse(inst, &ev, None)
            {
                self.log(&format!("pulse: repair: badge of {} removed from {ev}", badge.session_id));
            }
        }
        for (ev, s) in &bound {
            if self.timeline_set_game_pulse(inst, ev, Some(badge_of(s))) {
                self.log(&format!("pulse: repair: badge of {} set on {ev}", s.summary.id));
            }
        }
    }
}

/// The pulse outcome of a timeline game outcome (`running`: none yet).
pub(crate) fn pulse_outcome_of(g: crate::api::GameOutcome) -> Option<PulseOutcome> {
    use crate::api::GameOutcome;
    match g {
        GameOutcome::Ok => Some(PulseOutcome::Ok),
        GameOutcome::Crash => Some(PulseOutcome::Crash),
        GameOutcome::Unknown => Some(PulseOutcome::Unknown),
        GameOutcome::Running => None,
    }
}

/// Makes a session's outcome its timeline game's (a crash with the game's crash log). Returns
/// whether anything changed (a game still `running` changes nothing).
pub(crate) fn sync_outcome(s: &mut PulseSessionSummary, g: &crate::timeline::GameSpan) -> bool {
    let Some(want) = pulse_outcome_of(g.outcome) else {
        return false;
    };
    let crash_id = if want == PulseOutcome::Crash {
        g.crash_log
            .as_deref()
            .and_then(|c| Path::new(c).file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .or_else(|| s.crash_id.clone())
    } else {
        None
    };
    if s.outcome == want && s.crash_id == crash_id {
        return false;
    }
    s.outcome = want;
    s.crash_id = crash_id;
    true
}

/// The version of repair step 4 («Новые ошибки» against the previous play session).
const NEW_ERRORS_REPAIR: u32 = 1;

/// After the end of a game event, a log opened at most this much later still belongs to it.
const END_SLACK_MS: i64 = 5_000;

/// A followed session ends at the launch's cleanup, a few seconds after the game itself; more
/// than this apart from its game's end, the stored end belongs to another game.
const END_TOLERANCE_MS: i64 = 120_000;

/// Whether a bound session's stored end is wrong for its game ending at `event_end`: before its
/// own start, or another game's end.
fn end_wrong(started_ms: i64, ended_ms: Option<i64>, event_end: i64) -> bool {
    match ended_ms {
        None => true,
        Some(e) => e < started_ms || (e - event_end).abs() > END_TOLERANCE_MS,
    }
}

impl Core {
    /// The timeline game `event_id` changed its outcome after its session was written (a crash
    /// log that came after the end): the stored session follows (`detail.json`, then
    /// `sessions.jsonl`), and so does the message of the ended view. A session still running
    /// takes the timeline's outcome when it is finished.
    pub(crate) fn pulse_outcome_changed(&self, inst: &Arc<Instance>, event_id: &str) {
        if !self.pulse_enabled(inst) {
            return;
        }
        let changed = {
            let _store = lock(&self.pulse.store);
            let dir = pulse_dir(inst);
            let mut list = store::read_sessions(&dir);
            let Some(i) = list
                .iter()
                .position(|s| s.summary.timeline_event_id.as_deref() == Some(event_id))
            else {
                return;
            };
            let Some(g) = self.timeline_game_sessions().into_iter().find(|g| g.id == event_id) else {
                return;
            };
            if !sync_outcome(&mut list[i].summary, &g) || !self.pulse_repair_detail(&dir, &list[i]) {
                return;
            }
            if let Err(e) = store::rewrite_sessions(&dir, &list) {
                self.log(&format!("pulse: sessions.jsonl not written after the game's new outcome: {e}"));
                return;
            }
            *lock(&self.pulse.sessions) = None;
            self.log(&format!(
                "pulse: session {} now {:?}, as its game in the timeline",
                list[i].summary.id, list[i].summary.outcome
            ));
            list.swap_remove(i)
        };
        let state = {
            let mut p = self.pulse();
            match p.ended.as_mut() {
                Some(e) if e.session_id.as_deref() == Some(changed.summary.id.as_str()) => {
                    e.message = view::ended_message(&changed);
                    Some(e.clone())
                }
                _ => None,
            }
        };
        if let Some(s) = state {
            self.pulse_emit(&s);
        }
    }

    /// The repair's `detail.json`: its summary becomes the line's (the archive flag kept).
    /// `false` = not written (the repair stops; the next open does it again).
    fn pulse_repair_detail(&self, dir: &Path, s: &Stored) -> bool {
        let Some(mut d) = store::read_detail(dir, &s.folder) else {
            return true;
        };
        let archived = d.detail.summary.log_archived;
        d.detail.summary = s.summary.clone();
        d.detail.summary.log_archived = archived;
        match store::write_detail(dir, &s.folder, &d) {
            Ok(()) => true,
            Err(e) => {
                self.log(&format!("pulse: repair: detail.json not written: {e}"));
                false
            }
        }
    }
}

/// The timeline game a Papyrus log opened at `opened_ms` belongs to (design §2.3): one that
/// started at most 5 s before the log opened and had not ended more than 5 s before it — a game
/// still running (no end yet) only while it is `running`; of several, the one that started last.
/// A game that already ended (the failed Steam launch before the real one) never qualifies.
pub(crate) fn bind_span(
    spans: &[crate::timeline::GameSpan],
    opened_ms: i64,
) -> Option<&crate::timeline::GameSpan> {
    spans
        .iter()
        .filter(|g| {
            opened_ms >= g.started_ms - OPEN_SLACK_MS
                && match g.ended_ms {
                    Some(e) => opened_ms <= e + END_SLACK_MS,
                    None => g.outcome == crate::api::GameOutcome::Running,
                }
        })
        .max_by_key(|g| g.started_ms)
}

/// The running `SkyrimSE.exe` of this instance's game folder (MO2 starts that same file; a
/// process of the same name elsewhere — another install, a test's fake game — is not this game).
fn game_pids(inst: &Instance) -> Vec<u32> {
    let exe = inst.game.path.join("SkyrimSE.exe");
    let exe = doryx_core::text::fold_case(&exe.to_string_lossy()).into_owned();
    doryx_core::platform::find_processes("SkyrimSE.exe")
        .unwrap_or_default()
        .into_iter()
        .filter(|p| {
            p.image
                .as_ref()
                .is_some_and(|i| doryx_core::text::fold_case(&i.to_string_lossy()) == exe)
        })
        .map(|p| p.pid)
        .collect()
}

/// What the saves folder shows this tick.
#[derive(Default)]
struct SavesScan {
    /// `.ess` written since the session start: (file, Unix ms).
    written: Vec<(PathBuf, i64)>,
    /// Saves that stayed the same for [`SAVE_STABLE`] (to parse).
    stable: Vec<PathBuf>,
    /// Saves still changing.
    pending: usize,
    /// `.tmp` files of 0 bytes: (file, Unix ms).
    zero_tmp: Vec<(PathBuf, i64)>,
}

thread_local! {
    /// Per worker thread: what each save looked like at the previous tick.
    static SEEN: std::cell::RefCell<HashMap<PathBuf, SaveWatch>> = std::cell::RefCell::new(HashMap::new());
}

fn scan_saves(dir: &Path, since_ms: i64) -> SavesScan {
    let mut out = SavesScan::default();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    let now = Instant::now();
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_lowercase();
            let Ok(m) = e.metadata() else { continue };
            let t = m.modified().map(ms_of).unwrap_or(0);
            if t < since_ms - 2_000 {
                continue;
            }
            if name.ends_with(".tmp") {
                if m.len() == 0 {
                    out.zero_tmp.push((p, t));
                }
                continue;
            }
            if !name.ends_with(".ess") {
                continue;
            }
            let skse = std::fs::metadata(p.with_extension("skse")).ok();
            let stamp = (
                m.len(),
                t,
                skse.as_ref().map_or(0, |s| s.len()),
                skse.and_then(|s| s.modified().ok()).map_or(0, ms_of),
            );
            out.written.push((p.clone(), t));
            match seen.get_mut(&p) {
                Some(w) if w.stamp == stamp => {
                    if !w.done && now.duration_since(w.since) >= SAVE_STABLE {
                        w.done = true;
                        out.stable.push(p);
                    } else if !w.done {
                        out.pending += 1;
                    }
                }
                _ => {
                    seen.insert(
                        p,
                        SaveWatch {
                            stamp,
                            since: now,
                            done: false,
                        },
                    );
                    out.pending += 1;
                }
            }
        }
    });
    out
}

impl Live {
    /// The scripts' sources for attribution.
    pub(crate) fn sources(&self) -> Option<&ScriptSources> {
        self.setup.sources.as_deref()
    }

    /// Records when a signal was first seen (its key) and returns that ISO time.
    pub(crate) fn first_seen(&mut self, key: &str, at: String) -> String {
        self.first_seen.entry(key.to_string()).or_insert(at).clone()
    }
}

#[cfg(test)]
impl Core {
    /// Tests: follows process `pid` (alive, e.g. the test itself) as a game started outside DXMod.
    pub(crate) fn pulse_test_start_other(self: &Arc<Self>, pid: u32, started_ms: i64) {
        let (inst, my_games, saves_dir, order) = self
            .with_session(|s| {
                Ok((
                    s.instance.clone(),
                    s.user_dirs(self.user_dirs.as_ref())?.my_games,
                    crate::crashes::saves_dir(s, self.user_dirs.as_ref()),
                    load_order(&s.plugins),
                ))
            })
            .unwrap();
        let mut process = GameProcess::open(pid);
        if let Some(p) = process.as_mut() {
            p.created_ms = started_ms;
        }
        let live = self.pulse_new_live(
            None,
            inst,
            None,
            None,
            PulseLaunchedBy::Other,
            started_ms,
            process,
            &my_games,
            saves_dir,
            order,
        );
        self.pulse_start(live, None);
    }

    /// Tests: the followed game ended now.
    pub(crate) fn pulse_test_end(&self) {
        if let Some(l) = self.pulse().live.as_mut() {
            l.end = Some(End {
                ended_ms: now_ms(),
                outcome: PulseOutcome::Unknown,
                crash_log: None,
            });
        }
    }

    /// Tests: entries read by the running session (`None` = none runs).
    pub(crate) fn pulse_test_entries(&self) -> Option<u64> {
        self.pulse().live.as_ref().map(|l| l.agg.entries)
    }

    /// Tests (read only): the detail a whole log would give with the open build's attribution;
    /// nothing is written anywhere.
    pub(crate) fn pulse_test_view_of_log(&self, log: &Path) -> PulseSessionDetail {
        self.pulse_test_view_with(log, None, Vec::new())
    }

    /// [`Core::pulse_test_view_of_log`] with the previous session's dumps and the build's
    /// overload crashes (Unix ms).
    pub(crate) fn pulse_test_view_with(
        &self,
        log: &Path,
        prev_dumps: Option<u64>,
        overload_crashes: Vec<i64>,
    ) -> PulseSessionDetail {
        let prev = prev_dumps.map(|dumps| Prev {
            dumps,
            kinds: HashSet::new(),
            kinds_from: None,
        });
        self.pulse_test_finish(log, prev, overload_crashes).detail
    }

    /// Tests (read only): the stored detail (with its error kinds) a whole log gives with the
    /// baselines `prev`.
    pub(crate) fn pulse_test_finish(
        &self,
        log: &Path,
        prev: Option<Prev>,
        overload_crashes: Vec<i64>,
    ) -> store::StoredDetail {
        let (inst, order) = self
            .with_session(|s| Ok((s.instance.clone(), load_order(&s.plugins))))
            .unwrap();
        let mut live = self.pulse_new_live(
            Some("test".into()),
            inst,
            None,
            None,
            PulseLaunchedBy::Other,
            now_ms(),
            None,
            Path::new(""),
            None,
            order,
        );
        let data = std::fs::read(log).unwrap();
        for chunk in data.chunks(tail::MAX_TICK_BYTES as usize) {
            live.agg.feed(chunk);
        }
        live.agg.finish();
        live.identity = Some(LogIdentity {
            first_line: live.agg.first_line.clone().unwrap_or_default(),
            volume: 0,
            index: 0,
        });
        live.setup.sources = Some(self.saves_sources(Duration::from_secs(120)));
        live.setup.prev = prev;
        live.setup.overload_crashes = overload_crashes;
        live.end = Some(End {
            ended_ms: now_ms(),
            outcome: PulseOutcome::Unknown,
            crash_log: None,
        });
        view::finish(&mut live).1
    }

    /// Tests: waits until no session runs.
    pub(crate) fn pulse_test_wait_idle(&self, timeout: Duration) -> bool {
        let t = Instant::now();
        while self.pulse().live.is_some() {
            if t.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        true
    }
}

/// Signals newest first.
pub(crate) fn sort_signals(v: &mut [PulseSignal]) {
    v.sort_by(|a, b| b.at.cmp(&a.at).then(b.level.cmp(&a.level)));
}
