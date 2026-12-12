//! `listCrashes`, `listStarterPack` and the event snapshots used by `onTasks` /
//! `onGameState` (and, when the UI wants it, `onSortStatus`) to deliver the current value
//! on subscribe.

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::api::{CrashSummary, GameState, SortStatus, StarterModRow, TaskInfo};
use crate::error::AppResult;
use crate::state::Core;

#[tauri::command]
pub async fn list_crashes(core: State<'_, Arc<Core>>) -> AppResult<Vec<CrashSummary>> {
    blocking(&core, |c| c.list_crashes()).await
}

#[tauri::command]
pub async fn list_starter_pack(core: State<'_, Arc<Core>>) -> AppResult<Vec<StarterModRow>> {
    blocking(&core, |c| c.list_starter_pack()).await
}

#[tauri::command]
pub fn current_tasks(core: State<'_, Arc<Core>>) -> Vec<TaskInfo> {
    core.events.tasks()
}

#[tauri::command]
pub fn current_game_state(core: State<'_, Arc<Core>>) -> GameState {
    core.events.game()
}

/// Snapshot for `onSortStatus` (the `sort-status` event may fire before the UI listens).
#[tauri::command]
pub fn current_sort_status(core: State<'_, Arc<Core>>) -> SortStatus {
    core.sort_status()
}

/// «Охотник на виновника вылета»: every crash log, newest first (parsed logs are cached).
#[tauri::command]
pub async fn list_crash_reports(
    core: State<'_, Arc<Core>>,
) -> AppResult<Vec<crate::api::CrashReport>> {
    blocking(&core, |c| c.list_crash_reports()).await
}

/// The active profile's saves (local or My Games), newest first.
#[tauri::command]
pub async fn list_saves(core: State<'_, Arc<Core>>) -> AppResult<Vec<crate::api::SaveSummary>> {
    blocking(&core, |c| c.list_saves()).await
}

/// Crash groups (same signature), newest first, with the timeline correlation.
#[tauri::command]
pub async fn get_crash_groups(core: State<'_, Arc<Core>>) -> AppResult<Vec<crate::api::CrashGroup>> {
    blocking(&core, |c| c.get_crash_groups()).await
}

/// «Разбор вылета»: the offline base's answer for one crash log (`CrashReport.id`).
#[tauri::command]
pub async fn explain_crash(
    core: State<'_, Arc<Core>>,
    crash_id: String,
) -> AppResult<crate::crash_explain::CrashBaseResult> {
    blocking(&core, move |c| c.explain_crash(&crash_id)).await
}

/// «Разбор вылета» settings (global).
#[tauri::command]
pub async fn get_crash_explain_settings(
    core: State<'_, Arc<Core>>,
) -> AppResult<crate::crash_explain::CrashExplainSettings> {
    blocking(&core, |c| Ok(c.get_crash_explain_settings())).await
}

#[tauri::command]
pub async fn set_crash_explain_settings(
    core: State<'_, Arc<Core>>,
    s: crate::crash_explain::CrashExplainSettings,
) -> AppResult<crate::crash_explain::CrashExplainSettings> {
    blocking(&core, move |c| c.set_crash_explain_settings(s)).await
}
