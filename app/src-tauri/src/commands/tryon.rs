//! «Примерочная»: `planTryOn`, `startTryOn`, `buildTryOnPandora`, `tryOnLaunch`, `getTryOn`,
//! `planKeepTryOn`, `keepTryOn`, `discardTryOn`, `listTryOnHistory` (event `tryon`, see
//! [`crate::tryon`]).

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::state::Core;
use crate::tryon::model::{
    TryOnHistoryItem, TryOnKeepOptions, TryOnKeepPlan, TryOnOptions, TryOnPlan, TryOnResult, TryOnSource, TryOnState,
};

/// Read-only: the try-on set, suggestions, slots, checks, saves, space, `blocked`.
#[tauri::command]
pub async fn plan_try_on(core: State<'_, Arc<Core>>, source: TryOnSource) -> AppResult<TryOnPlan> {
    blocking(&core, move |c| c.plan_try_on(&source)).await
}

/// Builds «DXMod — Примерочная» and the Overwrite copy; refuses while the game, MO2 or a tool
/// runs, during a hunt, a restore or another try-on.
#[tauri::command]
pub async fn start_try_on(core: State<'_, Arc<Core>>, opts: TryOnOptions) -> AppResult<TryOnState> {
    blocking(&core, move |c| c.start_try_on(&opts)).await
}

/// ≈ 50 s, into the try-on folder; the real output is not touched.
#[tauri::command]
pub async fn build_try_on_pandora(core: State<'_, Arc<Core>>) -> AppResult<TryOnState> {
    blocking(&core, |c| c.build_try_on_pandora()).await
}

/// The primary game executable with the try-on profile.
#[tauri::command]
pub async fn try_on_launch(core: State<'_, Arc<Core>>) -> AppResult<()> {
    blocking(&core, |c| c.try_on_launch()).await
}

/// Settles a run DXMod did not see end.
#[tauri::command]
pub async fn get_try_on(core: State<'_, Arc<Core>>) -> AppResult<TryOnState> {
    blocking(&core, |c| c.get_try_on()).await
}

#[tauri::command]
pub async fn plan_keep_try_on(core: State<'_, Arc<Core>>) -> AppResult<TryOnKeepPlan> {
    blocking(&core, |c| c.plan_keep_try_on()).await
}

/// The click is the consent; profile backup + timeline event.
#[tauri::command]
pub async fn keep_try_on(core: State<'_, Arc<Core>>, opts: TryOnKeepOptions) -> AppResult<TryOnResult> {
    blocking(&core, move |c| c.keep_try_on(&opts)).await
}

#[tauri::command]
pub async fn discard_try_on(core: State<'_, Arc<Core>>) -> AppResult<TryOnResult> {
    blocking(&core, |c| c.discard_try_on()).await
}

#[tauri::command]
pub async fn list_try_on_history(core: State<'_, Arc<Core>>) -> AppResult<Vec<TryOnHistoryItem>> {
    blocking(&core, |c| c.list_try_on_history()).await
}
