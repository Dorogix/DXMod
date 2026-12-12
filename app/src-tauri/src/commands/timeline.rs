//! «Машина времени»: `listTimeline`, `diffSnapshots`, `planRestore`, `restoreSnapshot`,
//! `pinSnapshot`, `markSnapshot` (event `timeline`, see [`crate::timeline`]).

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::api::{RestorePlan, SnapshotDiff, TimelineEvent, TimelineQuery};
use crate::error::AppResult;
use crate::state::Core;

/// Newest first; `opts.before` = an event id for paging.
#[tauri::command]
pub async fn list_timeline(
    core: State<'_, Arc<Core>>,
    opts: TimelineQuery,
) -> AppResult<Vec<TimelineEvent>> {
    blocking(&core, move |c| c.list_timeline(&opts)).await
}

/// `to` may be `"current"`.
#[tauri::command]
pub async fn diff_snapshots(
    core: State<'_, Arc<Core>>,
    from: String,
    to: String,
) -> AppResult<SnapshotDiff> {
    blocking(&core, move |c| c.diff_snapshots(&from, &to)).await
}

#[tauri::command]
pub async fn plan_restore(
    core: State<'_, Arc<Core>>,
    snapshot_id: String,
) -> AppResult<RestorePlan> {
    blocking(&core, move |c| c.plan_restore(&snapshot_id)).await
}

/// Applies the plan; resolves with the recorded `restore` event.
#[tauri::command]
pub async fn restore_snapshot(
    core: State<'_, Arc<Core>>,
    snapshot_id: String,
) -> AppResult<TimelineEvent> {
    blocking(&core, move |c| c.restore_snapshot(&snapshot_id)).await
}

#[tauri::command]
pub async fn pin_snapshot(
    core: State<'_, Arc<Core>>,
    event_id: String,
    pinned: bool,
    label: Option<String>,
) -> AppResult<TimelineEvent> {
    blocking(&core, move |c| {
        c.pin_snapshot(&event_id, pinned, label.as_deref())
    })
    .await
}

/// A manual snapshot of the current state; a non-empty label pins it.
#[tauri::command]
pub async fn mark_snapshot(core: State<'_, Arc<Core>>, label: String) -> AppResult<TimelineEvent> {
    blocking(&core, move |c| c.mark_snapshot(&label)).await
}
