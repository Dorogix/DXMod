//! `listMods`, `setModsEnabled`, `moveMods`, `setModLocked`, `removeMods`, `getModConflicts`, and
//! the list actions of MO2 parity part 1 (`renameMod` … `saveModList`, see [`crate::listedit`]) and
//! part 3's `setModColor` ([`crate::listedit::marks`]).

use std::sync::Arc;

use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use super::blocking;
use crate::api::{ModConflicts, ModEditResult, ModInfoEdit, ModListExportFormat, ModRow, RemoveModsResult};
use crate::error::AppResult;
use crate::state::Core;

/// «Удалить мод» (see [`crate::uninstall`]): the folders to `dxmod\replaced`, the mods' lines and
/// their plugins out of the profile lists (a backup and a «Машина времени» event first); refused
/// for separators and while MO2, the game or a tool runs. The JS side sends `{ ids }`.
#[tauri::command]
pub async fn remove_mods(core: State<'_, Arc<Core>>, ids: Vec<u32>) -> AppResult<RemoveModsResult> {
    blocking(&core, move |c| c.remove_mods(&ids)).await
}

#[tauri::command]
pub async fn list_mods(core: State<'_, Arc<Core>>) -> AppResult<Vec<ModRow>> {
    blocking(&core, |c| c.list_mods()).await
}

#[tauri::command]
pub async fn set_mods_enabled(
    core: State<'_, Arc<Core>>,
    ids: Vec<u32>,
    enabled: bool,
) -> AppResult<()> {
    blocking(&core, move |c| c.set_mods_enabled(&ids, enabled)).await
}

#[tauri::command]
pub async fn move_mods(
    core: State<'_, Arc<Core>>,
    ids: Vec<u32>,
    target_priority: i64,
) -> AppResult<()> {
    let target = target_priority.clamp(0, i64::from(u32::MAX)) as u32;
    blocking(&core, move |c| c.move_mods(&ids, target)).await
}

#[tauri::command]
pub async fn set_mod_locked(
    core: State<'_, Arc<Core>>,
    ids: Vec<u32>,
    locked: bool,
) -> AppResult<()> {
    blocking(&core, move |c| c.set_mod_locked(&ids, locked)).await
}

#[tauri::command]
pub async fn get_mod_conflicts(core: State<'_, Arc<Core>>, id: u32) -> AppResult<ModConflicts> {
    blocking(&core, move |c| c.get_mod_conflicts(id)).await
}

// ------------------------------------------------- MO2 parity, part 1 (see `crate::listedit`)

/// `renameMod { id, name }`.
#[tauri::command]
pub async fn rename_mod(core: State<'_, Arc<Core>>, id: u32, name: String) -> AppResult<ModEditResult> {
    blocking(&core, move |c| c.rename_mod(id, &name)).await
}

/// `createSeparator { name, at, color }`.
#[tauri::command]
pub async fn create_separator(
    core: State<'_, Arc<Core>>,
    name: String,
    at: Option<i64>,
    color: Option<String>,
) -> AppResult<ModEditResult> {
    blocking(&core, move |c| c.create_separator(&name, at, color.as_deref())).await
}

/// `renameSeparator { id, name }`.
#[tauri::command]
pub async fn rename_separator(core: State<'_, Arc<Core>>, id: u32, name: String) -> AppResult<ModEditResult> {
    blocking(&core, move |c| c.rename_separator(id, &name)).await
}

/// `setSeparatorColor { id, color }` (`null` = MO2's «Reset Color»).
#[tauri::command]
pub async fn set_separator_color(core: State<'_, Arc<Core>>, id: u32, color: Option<String>) -> AppResult<()> {
    blocking(&core, move |c| c.set_separator_color(id, color.as_deref())).await
}

/// `setModColor { ids, color }` (MO2 parity part 3; `null` = MO2's «Reset Color»).
#[tauri::command]
pub async fn set_mod_color(core: State<'_, Arc<Core>>, ids: Vec<u32>, color: Option<String>) -> AppResult<()> {
    blocking(&core, move |c| c.set_mod_color(&ids, color.as_deref())).await
}

/// `removeSeparator { id }`.
#[tauri::command]
pub async fn remove_separator(core: State<'_, Arc<Core>>, id: u32) -> AppResult<RemoveModsResult> {
    blocking(&core, move |c| c.remove_separator(id)).await
}

/// `createEmptyMod { name, at }`.
#[tauri::command]
pub async fn create_empty_mod(core: State<'_, Arc<Core>>, name: String, at: Option<i64>) -> AppResult<ModEditResult> {
    blocking(&core, move |c| c.create_empty_mod(&name, at)).await
}

/// `setModNotes { id, comments, notes }`.
#[tauri::command]
pub async fn set_mod_notes(core: State<'_, Arc<Core>>, id: u32, comments: String, notes: String) -> AppResult<()> {
    blocking(&core, move |c| c.set_mod_notes(id, &comments, &notes)).await
}

/// `getModInfo { id }`: `meta.ini`'s own values for «Сведения» (read-only).
#[tauri::command]
pub async fn get_mod_info(core: State<'_, Arc<Core>>, id: u32) -> AppResult<ModInfoEdit> {
    blocking(&core, move |c| c.get_mod_info(id)).await
}

/// `setModInfo { id, info }`.
#[tauri::command]
pub async fn set_mod_info(core: State<'_, Arc<Core>>, id: u32, info: ModInfoEdit) -> AppResult<()> {
    blocking(&core, move |c| c.set_mod_info(id, &info)).await
}

/// `setUpdateIgnored { ids, ignored }`.
#[tauri::command]
pub async fn set_update_ignored(core: State<'_, Arc<Core>>, ids: Vec<u32>, ignored: bool) -> AppResult<()> {
    blocking(&core, move |c| c.set_update_ignored(&ids, ignored)).await
}

/// `backupMod { id }`.
#[tauri::command]
pub async fn backup_mod(core: State<'_, Arc<Core>>, id: u32) -> AppResult<ModEditResult> {
    blocking(&core, move |c| c.backup_mod(id)).await
}

/// `restoreModBackup { backupId }`.
#[tauri::command]
pub async fn restore_mod_backup(core: State<'_, Arc<Core>>, backup_id: u32) -> AppResult<ModEditResult> {
    blocking(&core, move |c| c.restore_mod_backup(backup_id)).await
}

/// `getModListText { format, enabledOnly }`: read-only.
#[tauri::command]
pub async fn get_mod_list_text(
    core: State<'_, Arc<Core>>,
    format: ModListExportFormat,
    enabled_only: bool,
) -> AppResult<String> {
    blocking(&core, move |c| c.get_mod_list_text(format, enabled_only)).await
}

/// `saveModList { format, enabledOnly }`: the native «Сохранить как» (suggested «<сборка> —
/// <профиль>.txt / .csv»), then the export written there (temp file, then rename). Returns the
/// path, `null` when cancelled.
#[tauri::command]
pub async fn save_mod_list(
    app: AppHandle,
    core: State<'_, Arc<Core>>,
    format: ModListExportFormat,
    enabled_only: bool,
) -> AppResult<Option<String>> {
    blocking(&core, move |c| {
        let suggested = c.mod_list_file_name(format)?;
        let (filter, ext) = match format {
            ModListExportFormat::Text => ("Текст (*.txt)", "txt"),
            ModListExportFormat::Csv => ("Таблица CSV (*.csv)", "csv"),
        };
        let picked = app
            .dialog()
            .file()
            .set_title("Сохранить список модов")
            .add_filter(filter, &[ext])
            .set_file_name(suggested)
            .blocking_save_file()
            .and_then(|f| f.into_path().ok());
        let Some(path) = picked else {
            return Ok(None);
        };
        c.write_mod_list(format, enabled_only, &path)?;
        Ok(Some(path.display().to_string()))
    })
    .await
}
