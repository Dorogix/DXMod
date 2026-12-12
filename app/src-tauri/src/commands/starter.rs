//! `planStarterPack`, `runStarterPack`, `cancelStarterPack`, `getStarterProgress` (see
//! `crate::starter`). A run reports through the `starter-progress` event and `tasks`.

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::starter::{StarterPlan, StarterProgress};
use crate::state::Core;

/// Reads Nexus file info (cached a day) when an account is connected.
#[tauri::command]
pub async fn plan_starter_pack(core: State<'_, Arc<Core>>) -> AppResult<StarterPlan> {
    blocking(&core, |c| c.plan_starter_pack()).await
}

/// Starts the run in the background (chosen items plus their missing dependencies).
#[tauri::command]
pub async fn run_starter_pack(core: State<'_, Arc<Core>>, ids: Vec<String>) -> AppResult<()> {
    blocking(&core, move |c| c.run_starter_pack(&ids)).await
}

/// Stops the run after its current step.
#[tauri::command]
pub fn cancel_starter_pack(core: State<'_, Arc<Core>>) -> AppResult<()> {
    core.cancel_starter_pack();
    Ok(())
}

#[tauri::command]
pub fn get_starter_progress(core: State<'_, Arc<Core>>) -> StarterProgress {
    core.get_starter_progress()
}
