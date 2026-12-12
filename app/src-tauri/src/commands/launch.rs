//! `listExecutables`, preflight (`preflight`, `preflightReport`, `fixPreflight`,
//! `fixAllSafePreflight`, `ignorePreflight`, `getPreflightMode`, `setPreflightMode`), `launch`.

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::api::{
    Executable, PreflightFixResult, PreflightIssue, PreflightMode, PreflightReport, ProgramEntry,
};
use crate::error::AppResult;
use crate::state::Core;

#[tauri::command]
pub async fn list_executables(core: State<'_, Arc<Core>>) -> AppResult<Vec<Executable>> {
    blocking(&core, |c| c.list_executables()).await
}

/// MO2 parity part 2: every program entry, hidden ones too («Свои программы»).
#[tauri::command]
pub async fn list_program_entries(core: State<'_, Arc<Core>>) -> AppResult<Vec<ProgramEntry>> {
    blocking(&core, |c| c.list_program_entries()).await
}

/// v0, kept for compatibility: the issues of `preflight_report`.
#[tauri::command]
pub async fn preflight(core: State<'_, Arc<Core>>) -> AppResult<Vec<PreflightIssue>> {
    blocking(&core, |c| c.preflight()).await
}

#[tauri::command]
pub async fn preflight_report(core: State<'_, Arc<Core>>) -> AppResult<PreflightReport> {
    blocking(&core, |c| c.preflight_report()).await
}

#[tauri::command]
pub async fn fix_preflight(
    core: State<'_, Arc<Core>>,
    issue_id: String,
) -> AppResult<PreflightFixResult> {
    blocking(&core, move |c| c.fix_preflight(&issue_id)).await
}

#[tauri::command]
pub async fn fix_all_safe_preflight(core: State<'_, Arc<Core>>) -> AppResult<PreflightFixResult> {
    blocking(&core, |c| c.fix_all_safe_preflight()).await
}

#[tauri::command]
pub async fn ignore_preflight(
    core: State<'_, Arc<Core>>,
    issue_id: String,
    ignore: bool,
) -> AppResult<PreflightReport> {
    blocking(&core, move |c| c.ignore_preflight(&issue_id, ignore)).await
}

#[tauri::command]
pub async fn get_preflight_mode(core: State<'_, Arc<Core>>) -> AppResult<PreflightMode> {
    blocking(&core, |c| c.get_preflight_mode()).await
}

#[tauri::command]
pub async fn set_preflight_mode(core: State<'_, Arc<Core>>, mode: PreflightMode) -> AppResult<()> {
    blocking(&core, move |c| c.set_preflight_mode(mode)).await
}

/// Resolves once the program is running (or rejects when preparation fails; in preflight mode
/// `block` with errors it rejects with `PREFLIGHT_BLOCKED`); progress arrives through the
/// `game-state` and `tasks` events.
#[tauri::command]
pub async fn launch(core: State<'_, Arc<Core>>, title: String) -> AppResult<()> {
    blocking(&core, move |c| c.launch(&title)).await
}
