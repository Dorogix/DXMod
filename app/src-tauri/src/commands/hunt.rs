//! «Охотник на виновника вылета»: `getHunt`, `startHunt`, `huntLaunch`, `huntAnswer`,
//! `stopHunt` (event `hunt`, see [`crate::hunt`]).

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::api::{HuntOptions, HuntOutcome, HuntState};
use crate::error::AppResult;
use crate::state::Core;

#[tauri::command]
pub async fn get_hunt(core: State<'_, Arc<Core>>) -> AppResult<HuntState> {
    blocking(&core, |c| c.get_hunt()).await
}

/// Creates the test profile and the first step; refuses while MO2 or the game runs.
#[tauri::command]
pub async fn start_hunt(core: State<'_, Arc<Core>>, opts: HuntOptions) -> AppResult<HuntState> {
    blocking(&core, move |c| c.start_hunt(&opts)).await
}

/// Launches the game in the test profile for the current step.
#[tauri::command]
pub async fn hunt_launch(core: State<'_, Arc<Core>>) -> AppResult<()> {
    blocking(&core, |c| c.hunt_launch()).await
}

/// The user's answer for the current step.
#[tauri::command]
pub async fn hunt_answer(core: State<'_, Arc<Core>>, outcome: HuntOutcome) -> AppResult<HuntState> {
    blocking(&core, move |c| c.hunt_answer(outcome)).await
}

/// Ends the hunt; the test profile goes to `dxmod\replaced` unless kept.
#[tauri::command]
pub async fn stop_hunt(core: State<'_, Arc<Core>>, keep_profile: bool) -> AppResult<HuntState> {
    blocking(&core, move |c| c.stop_hunt(keep_profile)).await
}
