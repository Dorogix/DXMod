//! «BSA/BA2»: `listArchives`, `listArchive`, `searchArchives`, `previewArchiveEntry`,
//! `checkArchive`, `planExtract`, `extractArchive`, `cancelArchiveTask`, `pickExtractFolder`,
//! `revealArchive` (event `archives`, tasks `archive-check` / `archive-extract`; see
//! [`crate::archives`]).

use std::sync::Arc;

use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use super::blocking;
use crate::archives::model::*;
use crate::error::AppResult;
use crate::state::Core;
use crate::vdata::model::TexturePreviewOptions;

#[tauri::command]
pub async fn list_archives(core: State<'_, Arc<Core>>) -> AppResult<ArchiveList> {
    blocking(&core, |c| c.list_archives()).await
}

/// One page of one folder (`""` = the archive root); `limit` ≤ 500.
#[tauri::command]
pub async fn list_archive(
    core: State<'_, Arc<Core>>,
    archive_id: String,
    folder: String,
    opts: Option<ArchivePageOptions>,
) -> AppResult<ArchivePage> {
    blocking(&core, move |c| c.list_archive(&archive_id, &folder, &opts.unwrap_or_default())).await
}

/// Substring or `*` / `?`; `limit` ≤ 1000.
#[tauri::command]
pub async fn search_archives(
    core: State<'_, Arc<Core>>,
    query: String,
    opts: Option<ArchiveSearchOptions>,
) -> AppResult<ArchiveSearchResult> {
    blocking(&core, move |c| c.search_archives(&query, &opts.unwrap_or_default())).await
}

#[tauri::command]
pub async fn preview_archive_entry(
    core: State<'_, Arc<Core>>,
    r#ref: String,
    size: f64,
    opts: Option<TexturePreviewOptions>,
) -> AppResult<ArchivePreview> {
    let size = if size.is_finite() { size.round().clamp(1.0, 65_536.0) as u32 } else { 1024 };
    blocking(&core, move |c| c.preview_archive_entry(&r#ref, size, &opts.unwrap_or_default())).await
}

/// One archive id or `"all"`: the background task «archive-check»; resolves when done.
#[tauri::command]
pub async fn check_archive(core: State<'_, Arc<Core>>, archive_id: String) -> AppResult<Vec<ArchiveCheck>> {
    blocking(&core, move |c| c.check_archive(&archive_id)).await
}

/// Read-only: counts, sizes, the folder that will be created, refusals.
#[tauri::command]
pub async fn plan_extract(
    core: State<'_, Arc<Core>>,
    archive_id: String,
    selection: ExtractSelection,
    target: ExtractTarget,
) -> AppResult<ExtractPlan> {
    blocking(&core, move |c| c.plan_extract(&archive_id, &selection, &target)).await
}

/// The click is the consent: the task «archive-extract».
#[tauri::command]
pub async fn extract_archive(
    core: State<'_, Arc<Core>>,
    archive_id: String,
    selection: ExtractSelection,
    target: ExtractTarget,
) -> AppResult<ExtractResult> {
    blocking(&core, move |c| c.extract_archive(&archive_id, &selection, &target)).await
}

#[tauri::command]
pub async fn cancel_archive_task(core: State<'_, Arc<Core>>) -> AppResult<()> {
    blocking(&core, |c| {
        c.cancel_archive_task();
        Ok(())
    })
    .await
}

/// Native folder dialog for «В папку вне сборки».
#[tauri::command]
pub async fn pick_extract_folder(app: AppHandle, core: State<'_, Arc<Core>>) -> AppResult<Option<String>> {
    blocking(&core, move |_| {
        Ok(app
            .dialog()
            .file()
            .set_title("Куда распаковать архив (папка вне сборки)")
            .blocking_pick_folder()
            .and_then(|f| f.into_path().ok())
            .map(|p| p.display().to_string()))
    })
    .await
}

#[tauri::command]
pub async fn reveal_archive(core: State<'_, Arc<Core>>, archive_id: String) -> AppResult<()> {
    blocking(&core, move |c| c.reveal_archive(&archive_id)).await
}
