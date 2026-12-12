//! `listPlugins`, `getPluginLimits`, `setPluginsEnabled`, `movePlugins`, `setPluginLocked`.

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::api::{PluginLimits, PluginRow};
use crate::error::AppResult;
use crate::state::Core;

#[tauri::command]
pub async fn list_plugins(core: State<'_, Arc<Core>>) -> AppResult<Vec<PluginRow>> {
    blocking(&core, |c| c.list_plugins()).await
}

#[tauri::command]
pub async fn get_plugin_limits(core: State<'_, Arc<Core>>) -> AppResult<PluginLimits> {
    blocking(&core, |c| c.get_plugin_limits()).await
}

#[tauri::command]
pub async fn set_plugins_enabled(
    core: State<'_, Arc<Core>>,
    names: Vec<String>,
    enabled: bool,
) -> AppResult<()> {
    blocking(&core, move |c| c.set_plugins_enabled(&names, enabled)).await
}

#[tauri::command]
pub async fn move_plugins(
    core: State<'_, Arc<Core>>,
    names: Vec<String>,
    target_index: i64,
) -> AppResult<()> {
    let target = target_index.max(0) as usize;
    blocking(&core, move |c| c.move_plugins(&names, target)).await
}

#[tauri::command]
pub async fn set_plugin_locked(
    core: State<'_, Arc<Core>>,
    names: Vec<String>,
    locked: bool,
) -> AppResult<()> {
    blocking(&core, move |c| c.set_plugin_locked(&names, locked)).await
}
