//! Вкладка «INI»: `listIniFiles`, `getIniFile`, `searchIni`, `planIniEdits`, `saveIniEdits`,
//! `undoIniEdit`, `compareIniPreset`, `openIniExternally` (see [`crate::ini`]). The JS side
//! sends camelCase arguments (`fileId`, `sha256`, `edits`, `eventId`, `file`, `query`, `opts`,
//! `preset`); `saveIniEdits` rejects with `INI_CHANGED: <Russian>` when the file changed since
//! `getIniFile`.

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::ini::model::*;
use crate::state::Core;

#[tauri::command]
pub async fn list_ini_files(core: State<'_, Arc<Core>>) -> AppResult<IniFileGroups> {
    blocking(&core, |c| c.list_ini_files()).await
}

#[tauri::command]
pub async fn get_ini_file(core: State<'_, Arc<Core>>, file_id: String) -> AppResult<IniDocument> {
    blocking(&core, move |c| c.get_ini_file(&file_id)).await
}

/// Keys and values of the listed INIs (in-use copies); `limit` ≤ 1000.
#[tauri::command]
pub async fn search_ini(
    core: State<'_, Arc<Core>>,
    query: String,
    opts: Option<IniSearchOptions>,
) -> AppResult<Vec<IniSearchHit>> {
    blocking(&core, move |c| c.search_ini(&query, &opts.unwrap_or_default())).await
}

/// Read-only: what a save would change, refusals, `rebased` when the file changed since.
#[tauri::command]
pub async fn plan_ini_edits(
    core: State<'_, Arc<Core>>,
    file_id: String,
    sha256: String,
    edits: Vec<IniEdit>,
) -> AppResult<IniSavePlan> {
    blocking(&core, move |c| c.plan_ini_edits(&file_id, &sha256, &edits)).await
}

/// The click is the consent: the edits are written and recorded in «Машина времени».
#[tauri::command]
pub async fn save_ini_edits(
    core: State<'_, Arc<Core>>,
    file_id: String,
    sha256: String,
    edits: Vec<IniEdit>,
) -> AppResult<IniDocument> {
    blocking(&core, move |c| c.save_ini_edits(&file_id, &sha256, &edits)).await
}

/// A timeline event of kind `ini`; `file` (its path or name) when it changed several files.
#[tauri::command]
pub async fn undo_ini_edit(
    core: State<'_, Arc<Core>>,
    event_id: String,
    file: Option<String>,
) -> AppResult<IniDocument> {
    blocking(&core, move |c| c.undo_ini_edit(&event_id, file.as_deref())).await
}

#[tauri::command]
pub async fn compare_ini_preset(core: State<'_, Arc<Core>>, preset: IniPreset) -> AppResult<IniPresetDiff> {
    blocking(&core, move |c| c.compare_ini_preset(preset)).await
}

/// Explorer with the file selected.
#[tauri::command]
pub async fn open_ini_externally(core: State<'_, Arc<Core>>, file_id: String) -> AppResult<()> {
    blocking(&core, move |c| c.open_ini_externally(&file_id)).await
}
