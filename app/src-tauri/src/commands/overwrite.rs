//! MO2 parity, part 2: Overwrite (`getOverwrite`, `createModFromOverwrite`, `moveOverwriteToMods`,
//! `clearOverwrite`, `openOverwriteFolder`; see [`crate::listedit::overwrite`]) and hidden files
//! (`setFilesHidden`, `listHiddenFiles`; see [`crate::listedit::hidden`]); part 3 stage 2:
//! «необязательные» plugins (`listModPlugins`, `setPluginOptional`; see
//! [`crate::listedit::optional`]).

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::listedit::hidden::{HiddenItem, HiddenResult};
use crate::listedit::overwrite::{OverwriteInfo, OverwriteResult};
use crate::state::Core;

/// `getOverwrite`: read-only, works while MO2 runs.
#[tauri::command]
pub async fn get_overwrite(core: State<'_, Arc<Core>>) -> AppResult<OverwriteInfo> {
    blocking(&core, |c| c.get_overwrite()).await
}

/// `createModFromOverwrite { name, paths, at }` (`paths` null = every file, `at` null = the end).
#[tauri::command]
pub async fn create_mod_from_overwrite(
    core: State<'_, Arc<Core>>,
    name: String,
    paths: Option<Vec<String>>,
    at: Option<i64>,
) -> AppResult<OverwriteResult> {
    blocking(&core, move |c| c.create_mod_from_overwrite(&name, paths.as_deref(), at)).await
}

/// `moveOverwriteToMods { paths }`.
#[tauri::command]
pub async fn move_overwrite_to_mods(core: State<'_, Arc<Core>>, paths: Option<Vec<String>>) -> AppResult<OverwriteResult> {
    blocking(&core, move |c| c.move_overwrite_to_mods(paths.as_deref())).await
}

/// `clearOverwrite { paths }`.
#[tauri::command]
pub async fn clear_overwrite(core: State<'_, Arc<Core>>, paths: Option<Vec<String>>) -> AppResult<OverwriteResult> {
    blocking(&core, move |c| c.clear_overwrite(paths.as_deref())).await
}

/// `openOverwriteFolder`: Explorer on the Overwrite folder.
#[tauri::command]
pub async fn open_overwrite_folder(core: State<'_, Arc<Core>>) -> AppResult<()> {
    blocking(&core, |c| c.open_overwrite_folder()).await
}

/// `setFilesHidden { items: [{ modId, path }], hidden }`.
#[tauri::command]
pub async fn set_files_hidden(core: State<'_, Arc<Core>>, items: Vec<HiddenItem>, hidden: bool) -> AppResult<HiddenResult> {
    blocking(&core, move |c| c.set_files_hidden(&items, hidden)).await
}

/// `listHiddenFiles { modId }`: read-only.
#[tauri::command]
pub async fn list_hidden_files(core: State<'_, Arc<Core>>, mod_id: i64) -> AppResult<Vec<String>> {
    blocking(&core, move |c| c.list_hidden_files(mod_id)).await
}

/// MO2 parity part 3 stage 2: `listModPlugins { modId }` — the mod's plugins, «необязательные»
/// (in sub-folders) too. Read-only.
#[tauri::command]
pub async fn list_mod_plugins(
    core: State<'_, Arc<Core>>,
    mod_id: i64,
) -> AppResult<Vec<crate::listedit::optional::ModPluginFile>> {
    blocking(&core, move |c| c.list_mod_plugins(mod_id)).await
}

/// MO2 parity part 3 stage 2: `setPluginOptional { modId, path, optional }` — `<mod>\X.esp` ↔
/// `<mod>\optional\X.esp`.
#[tauri::command]
pub async fn set_plugin_optional(
    core: State<'_, Arc<Core>>,
    mod_id: i64,
    path: String,
    optional: bool,
) -> AppResult<crate::listedit::optional::PluginMoveResult> {
    blocking(&core, move |c| c.set_plugin_optional(mod_id, &path, optional)).await
}
