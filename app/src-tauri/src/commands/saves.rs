//! «Доктор сейвов» / «Сейвы»: `listSaveInfos`, `diagnoseSave`, `planSaveClean`, `cleanSave`,
//! `restoreSaveBackup`, `trashSave`, `planLevelUp`, `applyLevelUp` (see [`crate::saves`]; event
//! `saves`).

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::api::{LevelUpPlan, SaveCleanPlan, SaveCleanResult, SaveDiagnosis, SaveFix, SaveInfo};
use crate::error::AppResult;
use crate::state::Core;

/// The active profile's saves with header, thumbnail and health (health fills in through the
/// `saves` event from a background scan).
#[tauri::command]
pub async fn list_save_infos(core: State<'_, Arc<Core>>) -> AppResult<Vec<SaveInfo>> {
    blocking(&core, |c| c.list_save_infos()).await
}

/// The full diagnosis of one save.
#[tauri::command]
pub async fn diagnose_save(core: State<'_, Arc<Core>>, file: String) -> AppResult<SaveDiagnosis> {
    blocking(&core, move |c| c.diagnose_save(&file)).await
}

/// What a clean would do (nothing is written).
#[tauri::command]
pub async fn plan_save_clean(
    core: State<'_, Arc<Core>>,
    file: String,
    fixes: Vec<SaveFix>,
    thread_scripts: Vec<String>,
) -> AppResult<SaveCleanPlan> {
    blocking(&core, move |c| c.plan_save_clean(&file, &fixes, &thread_scripts)).await
}

/// Cleans the save (the original goes to `dxmod\saves-backup` first).
#[tauri::command]
pub async fn clean_save(
    core: State<'_, Arc<Core>>,
    file: String,
    fixes: Vec<SaveFix>,
    thread_scripts: Vec<String>,
) -> AppResult<SaveCleanResult> {
    blocking(&core, move |c| c.clean_save(&file, &fixes, &thread_scripts)).await
}

/// Puts the pre-cleaning original back (the cleaned file is kept in `dxmod\saves-backup`).
#[tauri::command]
pub async fn restore_save_backup(core: State<'_, Arc<Core>>, file: String) -> AppResult<()> {
    blocking(&core, move |c| c.restore_save_backup(&file)).await
}

/// Moves `.ess` + `.skse` to `dxmod\replaced\saves` (never deletes).
#[tauri::command]
pub async fn trash_save(core: State<'_, Arc<Core>>, file: String) -> AppResult<()> {
    blocking(&core, move |c| c.trash_save(&file)).await
}

/// «Поднять уровень»: what a level-up would do (nothing is written).
#[tauri::command]
pub async fn plan_level_up(
    core: State<'_, Arc<Core>>,
    file: String,
    target_level: u32,
) -> AppResult<LevelUpPlan> {
    blocking(&core, move |c| c.plan_level_up(&file, target_level)).await
}

/// «Поднять уровень»: writes a NEW save with the added XP (and a copy of the `.skse`) next to
/// the original, which is never changed; returns the new save.
#[tauri::command]
pub async fn apply_level_up(
    core: State<'_, Arc<Core>>,
    file: String,
    target_level: u32,
) -> AppResult<SaveInfo> {
    blocking(&core, move |c| c.apply_level_up(&file, target_level)).await
}
