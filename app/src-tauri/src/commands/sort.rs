//! Smart sort: `getSortMode`, `setSortMode`, `previewSort`, `applySort`, `canUndoSort`,
//! `undoSort`, `listSortRules`, `addSortRule`, `removeSortRule`, `getMasterlistInfo`,
//! `updateMasterlist`. Status changes arrive through the `sort-status` event.

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::api::{
    MasterlistInfo, NewSortRule, PluginSortStyle, SortApplyResult, SortMode, SortPreview, SortRule,
    SortScope, SortSelection,
};
use crate::error::AppResult;
use crate::state::Core;

#[tauri::command]
pub async fn get_sort_mode(core: State<'_, Arc<Core>>) -> AppResult<SortMode> {
    blocking(&core, |c| c.get_sort_mode()).await
}

#[tauri::command]
pub async fn set_sort_mode(core: State<'_, Arc<Core>>, mode: SortMode) -> AppResult<()> {
    blocking(&core, move |c| c.set_sort_mode(mode)).await
}

#[tauri::command]
pub async fn preview_sort(
    core: State<'_, Arc<Core>>,
    scope: SortScope,
    plugin_style: PluginSortStyle,
) -> AppResult<SortPreview> {
    blocking(&core, move |c| c.preview_sort(scope, plugin_style)).await
}

#[tauri::command]
pub async fn apply_sort(
    core: State<'_, Arc<Core>>,
    moves: SortSelection,
) -> AppResult<SortApplyResult> {
    blocking(&core, move |c| c.apply_sort(moves)).await
}

#[tauri::command]
pub async fn can_undo_sort(core: State<'_, Arc<Core>>) -> AppResult<bool> {
    blocking(&core, |c| c.can_undo_sort()).await
}

#[tauri::command]
pub async fn undo_sort(core: State<'_, Arc<Core>>) -> AppResult<()> {
    blocking(&core, |c| c.undo_sort()).await
}

#[tauri::command]
pub async fn list_sort_rules(core: State<'_, Arc<Core>>) -> AppResult<Vec<SortRule>> {
    blocking(&core, |c| c.list_sort_rules()).await
}

#[tauri::command]
pub async fn add_sort_rule(core: State<'_, Arc<Core>>, rule: NewSortRule) -> AppResult<SortRule> {
    blocking(&core, move |c| c.add_sort_rule(rule)).await
}

#[tauri::command]
pub async fn remove_sort_rule(core: State<'_, Arc<Core>>, id: String) -> AppResult<()> {
    blocking(&core, move |c| c.remove_sort_rule(&id)).await
}

#[tauri::command]
pub async fn get_masterlist_info(core: State<'_, Arc<Core>>) -> AppResult<MasterlistInfo> {
    blocking(&core, |c| c.get_masterlist_info()).await
}

#[tauri::command]
pub async fn update_masterlist(core: State<'_, Arc<Core>>) -> AppResult<MasterlistInfo> {
    blocking(&core, |c| c.update_masterlist()).await
}
