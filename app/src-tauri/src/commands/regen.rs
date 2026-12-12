//! «Автоперегенерация»: `getRegenStatus`, `planRebuild`, `rebuildOutput`, `cancelRebuild`,
//! `undoRebuild`, `setRegenOutputMod`, `getRegenSettings`, `setRegenSettings` (event `regen`,
//! see [`crate::regen`]).

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::regen::model::{RegenOpts, RegenPlan, RegenReport, RegenResult, RegenSettings, RegenStatus, RegenTool};
use crate::state::Core;

/// Fast: the last scan (`scanning` = true while a newer one runs).
#[tauri::command]
pub async fn get_regen_status(core: State<'_, Arc<Core>>) -> AppResult<RegenReport> {
    blocking(&core, |c| c.get_regen_status()).await
}

/// For the dialog: mode, new patches, preset, estimate, space.
#[tauri::command]
pub async fn plan_rebuild(core: State<'_, Arc<Core>>, tool: RegenTool) -> AppResult<RegenPlan> {
    blocking(&core, move |c| c.plan_rebuild(tool)).await
}

/// The owner's click is the consent. Rejects with a Russian reason when blocked; waits in the
/// queue while another tool runs; never while the game or MO2 runs. Resolves when the rebuild
/// (or the tool's window) has finished.
#[tauri::command]
pub async fn rebuild_output(
    core: State<'_, Arc<Core>>,
    tool: RegenTool,
    unattended: bool,
    opts: Option<RegenOpts>,
) -> AppResult<RegenResult> {
    blocking(&core, move |c| c.rebuild_output(tool, unattended, opts.unwrap_or_default())).await
}

/// Removes the queued rebuild; a running unattended one is closed and rolled back.
#[tauri::command]
pub async fn cancel_rebuild(core: State<'_, Arc<Core>>) -> AppResult<()> {
    blocking(&core, |c| c.cancel_rebuild()).await
}

/// Brings the previous output back while it is untouched.
#[tauri::command]
pub async fn undo_rebuild(core: State<'_, Arc<Core>>, tool: RegenTool) -> AppResult<RegenResult> {
    blocking(&core, move |c| c.undo_rebuild(tool)).await
}

#[tauri::command]
pub async fn set_regen_output_mod(
    core: State<'_, Arc<Core>>,
    tool: RegenTool,
    r#mod: String,
    is_output: bool,
) -> AppResult<RegenStatus> {
    blocking(&core, move |c| c.set_regen_output_mod(tool, &r#mod, is_output)).await
}

#[tauri::command]
pub async fn get_regen_settings(core: State<'_, Arc<Core>>) -> AppResult<RegenSettings> {
    blocking(&core, |c| c.get_regen_settings()).await
}

#[tauri::command]
pub async fn set_regen_settings(core: State<'_, Arc<Core>>, s: RegenSettings) -> AppResult<RegenSettings> {
    blocking(&core, move |c| c.set_regen_settings(s)).await
}
