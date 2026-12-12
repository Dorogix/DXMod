//! `#[tauri::command]` wrappers: one per `DxApi` method (snake_case names; Tauri maps
//! camelCase JS arguments to snake_case parameters). Every command runs its work on a
//! blocking thread so the UI thread never waits for disk or process I/O.

pub mod archives;
pub mod dedup;
pub mod folders;
pub mod hunt;
pub mod ini;
pub mod insight;
pub mod install;
pub mod instance;
pub mod keymap;
pub mod launch;
pub mod loot_advice;
pub mod misc;
pub mod mods;
pub mod nexus;
pub mod os_integration;
pub mod overwrite;
pub mod pair_patches;
pub mod plugins;
pub mod profiles;
pub mod pulse;
pub mod recipes;
pub mod regen;
pub mod ru_radar;
pub mod saves;
pub mod sort;
pub mod starter;
pub mod timeline;
pub mod tryon;
pub mod tools;
pub mod vdata;
pub mod worldmap;

use std::sync::Arc;

use tauri::State;

use crate::error::{AppError, AppResult};
use crate::state::Core;

/// Runs `f` on Tauri's blocking pool.
pub(crate) async fn blocking<T, F>(core: &State<'_, Arc<Core>>, f: F) -> AppResult<T>
where
    T: Send + 'static,
    F: FnOnce(Arc<Core>) -> AppResult<T> + Send + 'static,
{
    let core = core.inner().clone();
    tauri::async_runtime::spawn_blocking(move || f(core))
        .await
        .map_err(|e| AppError::new(format!("Внутренняя ошибка DXMod: {e}")))?
}
