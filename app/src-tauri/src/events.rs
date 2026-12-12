//! Push events to the UI: `tasks` (TaskInfo[]), `game-state` (GameState), `mods-changed`
//! and `close-deferred` (no payload), `sort-status` (SortStatus), `download-jobs`
//! (DownloadJob[]) and `downloads-changed` (no payload) from the Nexus download queue,
//! `starter-progress` (StarterProgress) from a starter pack run, `preflight` (PreflightReport,
//! [`crate::preflight::EV_PREFLIGHT`]) after a background scan, a fix, an ignore or a mode change. The core keeps the current task list and game state
//! so a UI that subscribes late can ask for a snapshot.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::api::{GameState, SortStatus, TaskInfo, TaskOutcome};

/// Event names (must match `app/src/api/tauri.ts`).
pub const EV_TASKS: &str = "tasks";
pub const EV_GAME_STATE: &str = "game-state";
pub const EV_MODS_CHANGED: &str = "mods-changed";
/// Sent by the window when a close waits for the running game (see `Core::request_close`).
pub const EV_CLOSE_DEFERRED: &str = "close-deferred";
/// Smart sort mode, hints and auto-placements (`SortStatus`).
pub const EV_SORT_STATUS: &str = "sort-status";
/// The whole Nexus download queue (`DownloadJob[]`, throttled to ~4/s by the manager).
pub const EV_DOWNLOAD_JOBS: &str = "download-jobs";
/// A finished download appeared in (or was deleted from) a downloads folder.
pub const EV_DOWNLOADS_CHANGED: &str = "downloads-changed";
/// The whole starter pack progress (`StarterProgress`) on every change of a run.
pub const EV_STARTER_PROGRESS: &str = "starter-progress";

/// Where events go: the Tauri app handle in the app, a recorder in tests.
pub type EventSink = Arc<dyn Fn(&str, Value) + Send + Sync>;

/// Progress updates of one task are sent at most this often (final values always).
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Event emitter plus the state behind `tasks` and `game-state`.
pub struct Events {
    sink: EventSink,
    tasks: Mutex<Vec<TaskInfo>>,
    last_emit: Mutex<HashMap<String, Instant>>,
    game: Mutex<GameState>,
}

impl Events {
    pub fn new(sink: EventSink) -> Events {
        Events {
            sink,
            tasks: Mutex::new(Vec::new()),
            last_emit: Mutex::new(HashMap::new()),
            game: Mutex::new(GameState::Idle),
        }
    }

    /// Hands an event to the sink. A failing sink (e.g. the webview is already gone) must
    /// never break the caller, which may be cleaning up after the game.
    fn send(&self, name: &str, payload: Value) {
        let sink = &self.sink;
        let _ = std::panic::catch_unwind(AssertUnwindSafe(|| sink(name, payload)));
    }

    /// Sends an event that has no state in the core (e.g. `download-jobs`).
    pub fn emit(&self, name: &str, payload: Value) {
        self.send(name, payload);
    }

    fn emit_tasks(&self, tasks: &[TaskInfo]) {
        self.send(
            EV_TASKS,
            serde_json::to_value(tasks).unwrap_or(Value::Array(Vec::new())),
        );
    }

    /// Adds (or replaces) a task and announces the list.
    pub fn task_start(&self, id: &str, title: &str, detail: Option<String>) {
        let mut tasks = lock(&self.tasks);
        let info = TaskInfo {
            id: id.to_string(),
            title: title.to_string(),
            progress: None,
            detail,
            outcome: None,
        };
        match tasks.iter_mut().find(|t| t.id == id) {
            Some(t) => *t = info,
            None => tasks.push(info),
        }
        lock(&self.last_emit).insert(id.to_string(), Instant::now());
        self.emit_tasks(&tasks);
    }

    /// Sets a task's detail (progress unknown) and announces it at once, past the throttle: a
    /// message the user must act on (e.g. «press Mod Manager Download») must not be dropped.
    pub fn task_detail_now(&self, id: &str, detail: String) {
        let mut tasks = lock(&self.tasks);
        let Some(t) = tasks.iter_mut().find(|t| t.id == id) else {
            return;
        };
        t.progress = None;
        t.detail = Some(detail);
        lock(&self.last_emit).insert(id.to_string(), Instant::now());
        self.emit_tasks(&tasks);
    }

    /// Updates a task's progress (0..1) and detail; throttled.
    pub fn task_progress(&self, id: &str, progress: Option<f64>, detail: Option<String>) {
        let mut tasks = lock(&self.tasks);
        let Some(t) = tasks.iter_mut().find(|t| t.id == id) else {
            return;
        };
        t.progress = progress.map(|p| p.clamp(0.0, 1.0));
        if detail.is_some() {
            t.detail = detail;
        }
        let finalish = progress.is_some_and(|p| p >= 1.0);
        let mut last = lock(&self.last_emit);
        let due = last
            .get(id)
            .is_none_or(|t| t.elapsed() >= PROGRESS_INTERVAL);
        if due || finalish {
            last.insert(id.to_string(), Instant::now());
            drop(last);
            self.emit_tasks(&tasks);
        }
    }

    /// Adds (or replaces) a finished task: a notice such as a recovery done at startup, with
    /// its `outcome` (`progress` 1 when done, else none). The caller removes it with
    /// [`Events::task_finish`].
    pub fn task_done(&self, id: &str, title: &str, detail: Option<String>, outcome: TaskOutcome) {
        let mut tasks = lock(&self.tasks);
        let info = TaskInfo {
            id: id.to_string(),
            title: title.to_string(),
            progress: (outcome == TaskOutcome::Done).then_some(1.0),
            detail,
            outcome: Some(outcome),
        };
        match tasks.iter_mut().find(|t| t.id == id) {
            Some(t) => *t = info,
            None => tasks.push(info),
        }
        self.emit_tasks(&tasks);
    }

    /// Ends a running task with `outcome`: one final snapshot (the outcome; `progress` 1 only
    /// when done; `detail` replaces the running one, which would be stale — «0 Б из 2,6 МБ»
    /// next to «done»), then the task is removed. The UI keeps such a notice for its own while.
    pub fn task_end(&self, id: &str, outcome: TaskOutcome, detail: Option<String>) {
        let mut tasks = lock(&self.tasks);
        let Some(t) = tasks.iter_mut().find(|t| t.id == id) else {
            return;
        };
        t.outcome = Some(outcome);
        t.detail = detail;
        if outcome == TaskOutcome::Done {
            t.progress = Some(1.0);
        }
        self.emit_tasks(&tasks);
        tasks.retain(|t| t.id != id);
        lock(&self.last_emit).remove(id);
        self.emit_tasks(&tasks);
    }

    /// Removes a task and announces the list (no outcome: the task just disappears).
    pub fn task_finish(&self, id: &str) {
        let mut tasks = lock(&self.tasks);
        let before = tasks.len();
        tasks.retain(|t| t.id != id);
        lock(&self.last_emit).remove(id);
        if tasks.len() != before {
            self.emit_tasks(&tasks);
        }
    }

    /// Starts a task that disappears when the guard is dropped (no outcome unless one is set
    /// with [`TaskGuard::set_outcome`]).
    pub fn task(&self, id: &str, title: &str) -> TaskGuard<'_> {
        self.task_start(id, title, None);
        TaskGuard {
            events: self,
            id: id.to_string(),
            outcome: Mutex::new(None),
            cancel: None,
            final_detail: Mutex::new(None),
        }
    }

    /// Starts a task whose final snapshot says `on_drop` unless another outcome is set: an
    /// operation the user asked for, started as `Failed` so that an early return (`?`) or a
    /// panic never looks done; its success path sets `Done`.
    pub fn task_with_outcome(&self, id: &str, title: &str, on_drop: TaskOutcome) -> TaskGuard<'_> {
        let guard = self.task(id, title);
        guard.set_outcome(Some(on_drop));
        guard
    }

    /// Current tasks.
    pub fn tasks(&self) -> Vec<TaskInfo> {
        lock(&self.tasks).clone()
    }

    /// Sets and announces the game state.
    pub fn set_game(&self, state: GameState) {
        let mut g = lock(&self.game);
        *g = state.clone();
        self.send(
            EV_GAME_STATE,
            serde_json::to_value(&state).unwrap_or(Value::Null),
        );
    }

    /// Current game state.
    pub fn game(&self) -> GameState {
        lock(&self.game).clone()
    }

    /// Atomically switches to `preparing` unless a launch is already active.
    pub fn try_begin_launch(&self, step: &str) -> bool {
        let mut g = lock(&self.game);
        if g.is_busy() {
            return false;
        }
        let state = GameState::Preparing {
            step: step.to_string(),
        };
        *g = state.clone();
        self.send(
            EV_GAME_STATE,
            serde_json::to_value(&state).unwrap_or(Value::Null),
        );
        true
    }

    /// Announces that the mod list (order, flags, counts or sizes) changed.
    pub fn mods_changed(&self) {
        self.send(EV_MODS_CHANGED, Value::Null);
    }

    /// Announces the smart sort status.
    pub fn sort_status(&self, status: &SortStatus) {
        self.send(
            EV_SORT_STATUS,
            serde_json::to_value(status).unwrap_or(Value::Null),
        );
    }
}

/// Finishes its task on drop (also on early returns and errors).
pub struct TaskGuard<'a> {
    events: &'a Events,
    id: String,
    /// The outcome of the final snapshot on drop (`None`: the task just disappears).
    outcome: Mutex<Option<TaskOutcome>>,
    /// The operation's cancel flag: a `Failed` end while it is set is `Cancelled`.
    cancel: Option<&'a AtomicBool>,
    /// The detail of the final snapshot (`None`: none — the running detail would be stale).
    final_detail: Mutex<Option<String>>,
}

impl<'a> TaskGuard<'a> {
    pub fn progress(&self, progress: Option<f64>, detail: Option<String>) {
        self.events.task_progress(&self.id, progress, detail);
    }

    /// A detail the user must see now (not throttled), see [`Events::task_detail_now`].
    pub fn notice(&self, detail: String) {
        self.events.task_detail_now(&self.id, detail);
    }

    /// What the task's final snapshot says when the guard is dropped.
    pub fn set_outcome(&self, outcome: Option<TaskOutcome>) {
        *lock(&self.outcome) = outcome;
    }

    /// The detail of the final snapshot (by default none: «Создание папки мода» or «12 МБ из 40
    /// МБ» would be stale next to the outcome).
    pub fn set_final_detail(&self, detail: Option<String>) {
        *lock(&self.final_detail) = detail;
    }

    /// The operation's cancel flag: a `Failed` end while it is set says `Cancelled`.
    pub fn cancelled_by(mut self, flag: &'a AtomicBool) -> TaskGuard<'a> {
        self.cancel = Some(flag);
        self
    }
}

impl Drop for TaskGuard<'_> {
    fn drop(&mut self) {
        let outcome = match *lock(&self.outcome) {
            Some(TaskOutcome::Failed)
                if self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) =>
            {
                Some(TaskOutcome::Cancelled)
            }
            o => o,
        };
        match outcome {
            Some(o) => {
                let detail = lock(&self.final_detail).take();
                self.events.task_end(&self.id, o, detail)
            }
            None => self.events.task_finish(&self.id),
        }
    }
}

/// Events recorded by [`recorder`].
#[cfg(test)]
pub type EventLog = Arc<Mutex<Vec<(String, Value)>>>;

/// Test helper: a sink that records every event.
#[cfg(test)]
pub fn recorder() -> (EventSink, EventLog) {
    let log: EventLog = Arc::new(Mutex::new(Vec::new()));
    let log2 = log.clone();
    let sink: EventSink = Arc::new(move |name: &str, v: Value| {
        lock(&log2).push((name.to_string(), v));
    });
    (sink, log)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_and_game_state_are_announced() {
        let (sink, log) = recorder();
        let ev = Events::new(sink);
        {
            let t = ev.task("vfs", "Построение VFS");
            t.progress(Some(0.5), Some("1/2".into()));
            assert_eq!(ev.tasks().len(), 1);
        }
        assert!(ev.tasks().is_empty());
        assert!(ev.try_begin_launch("шаг"));
        assert!(!ev.try_begin_launch("ещё"));
        ev.set_game(GameState::Idle);
        ev.mods_changed();
        let log = lock(&log);
        let names: Vec<&str> = log.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names.first(), Some(&EV_TASKS));
        assert_eq!(names.last(), Some(&EV_MODS_CHANGED));
        let last_tasks = log.iter().rev().find(|(n, _)| n == EV_TASKS).unwrap();
        assert_eq!(last_tasks.1, serde_json::json!([]));
        assert!(
            log.iter()
                .any(|(n, v)| n == EV_GAME_STATE && v["state"] == "preparing")
        );
    }

    #[test]
    fn finished_tasks_carry_their_outcome() {
        let (sink, log) = recorder();
        let ev = Events::new(sink);
        // The last snapshot of task `id` the UI got, and whether it is gone now.
        let last = |id: &str| {
            let log = lock(&log);
            let snaps: Vec<Value> = log
                .iter()
                .filter(|(n, _)| n == EV_TASKS)
                .flat_map(|(_, v)| v.as_array().cloned().unwrap_or_default())
                .filter(|t| t["id"] == id)
                .collect();
            let snap = snaps.last().unwrap().clone();
            (snap["outcome"].clone(), snap["progress"].clone())
        };
        let json = |s: &str| serde_json::json!(s);
        // A plain task: no outcome, ever.
        drop(ev.task("open", "Открытие сборки"));
        assert_eq!(last("open"), (Value::Null, Value::Null));
        // Started as failed: an early return says so; the success path says done.
        let last_detail = |id: &str| {
            let log = lock(&log);
            let snaps: Vec<Value> = log
                .iter()
                .filter(|(n, _)| n == EV_TASKS)
                .flat_map(|(_, v)| v.as_array().cloned().unwrap_or_default())
                .filter(|t| t["id"] == id)
                .collect();
            snaps.last().unwrap()["detail"].clone()
        };
        {
            let t = ev.task_with_outcome("install", "Установка", TaskOutcome::Failed);
            t.progress(Some(0.4), Some("Создание папки мода".into()));
        }
        assert_eq!(last("install"), (json("failed"), serde_json::json!(0.4)));
        assert_eq!(last_detail("install"), Value::Null, "the running detail would be stale");
        {
            let t = ev.task_with_outcome("install", "Установка", TaskOutcome::Failed);
            t.progress(Some(0.9), Some("12 МБ из 40 МБ".into()));
            t.set_outcome(Some(TaskOutcome::Done));
            t.set_final_detail(Some("Установлено".into()));
        }
        assert_eq!(last("install"), (json("done"), serde_json::json!(1.0)));
        assert_eq!(last_detail("install"), json("Установлено"));
        // A failure while its cancel flag is set is a cancel.
        let cancel = AtomicBool::new(true);
        drop(ev.task_with_outcome("install", "Установка", TaskOutcome::Failed).cancelled_by(&cancel));
        assert_eq!(last("install").0, json("cancelled"));
        assert!(ev.tasks().is_empty(), "final snapshots are not kept");
        // A notice keeps its outcome; only a done one is at 100 %.
        ev.task_done("n", "Не удалось", None, TaskOutcome::Failed);
        assert_eq!(ev.tasks()[0].outcome, Some(TaskOutcome::Failed));
        assert_eq!(ev.tasks()[0].progress, None);
        assert_eq!(serde_json::to_value(ev.tasks()).unwrap()[0]["outcome"], "failed");
    }

    #[test]
    fn a_failing_sink_does_not_break_the_caller() {
        let sink: EventSink = Arc::new(|_: &str, _: Value| panic!("webview is gone"));
        let ev = Events::new(sink);
        ev.set_game(GameState::Idle);
        {
            let _t = ev.task("finish", "Завершение запуска");
        }
        ev.task_done("root-recovered", "Восстановлено", None, TaskOutcome::Done);
        let tasks = ev.tasks();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].progress, Some(1.0));
        ev.task_finish("root-recovered");
        assert!(ev.tasks().is_empty());
        assert_eq!(ev.game(), GameState::Idle);
    }
}
