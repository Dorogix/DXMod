//! «Склад без дублей»: `getDedupStatus`, `scanDuplicates`, `cancelDedupScan`, `getDedupPlan`,
//! `getDedupGroup`, `applyDedup`, `splitLinks`, `checkLinks`, `getDedupChanges`,
//! `resolveDedupChange`, `setDedupSettings` (event `dedup`, see [`crate::dedup`]).

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::dedup::model::{
    CheckOpts, DedupChange, DedupGroup, DedupPlan, DedupPlanOptions, DedupResult, DedupScan, DedupStatus, DedupTarget,
    ResolveAction, SettingsIn,
};
use crate::error::AppResult;
use crate::state::Core;

#[tauri::command]
pub async fn get_dedup_status(core: State<'_, Arc<Core>>) -> AppResult<DedupStatus> {
    blocking(&core, |c| c.get_dedup_status()).await
}

/// Starts (or joins) the read-only background scan; progress through `tasks` and `dedup`.
#[tauri::command]
pub async fn scan_duplicates(core: State<'_, Arc<Core>>) -> AppResult<DedupScan> {
    blocking(&core, |c| c.scan_duplicates()).await
}

#[tauri::command]
pub async fn cancel_dedup_scan(core: State<'_, Arc<Core>>) -> AppResult<()> {
    blocking(&core, |c| c.cancel_dedup_scan()).await
}

/// From the last scan; never touches files.
#[tauri::command]
pub async fn get_dedup_plan(core: State<'_, Arc<Core>>, opts: Option<DedupPlanOptions>) -> AppResult<DedupPlan> {
    blocking(&core, move |c| c.get_dedup_plan(opts.unwrap_or_default())).await
}

#[tauri::command]
pub async fn get_dedup_group(core: State<'_, Arc<Core>>, id: String) -> AppResult<DedupGroup> {
    blocking(&core, move |c| c.get_dedup_group(&id)).await
}

/// The owner's click is the consent. Refused while the game, MO2 or a program runs.
#[tauri::command]
pub async fn apply_dedup(core: State<'_, Arc<Core>>, target: DedupTarget, opts: Option<DedupPlanOptions>) -> AppResult<DedupResult> {
    blocking(&core, move |c| c.apply_dedup(target, opts.unwrap_or_default())).await
}

#[tauri::command]
pub async fn split_links(core: State<'_, Arc<Core>>, target: DedupTarget) -> AppResult<DedupResult> {
    blocking(&core, move |c| c.split_links(target)).await
}

#[tauri::command]
pub async fn check_links(core: State<'_, Arc<Core>>, opts: Option<CheckOpts>) -> AppResult<DedupStatus> {
    blocking(&core, move |c| c.check_links(opts.unwrap_or_default())).await
}

#[tauri::command]
pub async fn get_dedup_changes(core: State<'_, Arc<Core>>) -> AppResult<Vec<DedupChange>> {
    blocking(&core, |c| c.get_dedup_changes()).await
}

#[tauri::command]
pub async fn resolve_dedup_change(core: State<'_, Arc<Core>>, group_id: String, action: ResolveAction) -> AppResult<DedupResult> {
    blocking(&core, move |c| c.resolve_dedup_change(&group_id, action)).await
}

#[tauri::command]
pub async fn set_dedup_settings(core: State<'_, Arc<Core>>, s: SettingsIn) -> AppResult<DedupStatus> {
    blocking(&core, move |c| c.set_dedup_settings(s)).await
}
