//! «Рецепты», stage A «Сравнение»: `listCompareSources`, `compareBuilds` (read-only, see
//! [`crate::recipes`]). The JS side sends `{ left, right }`, each `{ kind: "profile", profile }`
//! or `{ kind: "snapshot", snapshotId }`.
//!
//! Stage B «Экспорт рецепта»: `planRecipeExport { opts }`, `pickRecipeSavePath { suggestedName }`,
//! `exportRecipe { opts, path }`, `cancelRecipeExport`.
//!
//! Stage C «Проверка перед публикацией»: `getRecipeCheck { opts }`, `checkRecipe { opts, refresh }`,
//! `stopRecipeCheck`.
//!
//! Stage D1 «План установки»: `pickRecipeFile`, `planRecipeInstall { opts }`, `openRecipeLink { url }`.
//!
//! Stage D2 «Установка из скачанного»: `installRecipe { opts }`, `getRecipeInstall { path }`,
//! `resumeRecipeInstall { id }`, `stopRecipeInstall`, `undoRecipeInstall { id }`.
//!
//! Stage E3 «Скачивание» (= D3; `opts.fetch`, `opts.deleteArchives` of `installRecipe`):
//! `openRecipeFetchPage`, `skipRecipeFetchFile`.
//!
//! Stage D4 «Сверка с автором»: `verifyRecipeInstall { path }`.
//!
//! Stage E1 «Коллекции Nexus»: `getCollectionInfo { link }`, `importCollection { opts }`,
//! `cancelCollectionImport`.

use std::sync::Arc;

use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use super::blocking;
use crate::api::{
    BuildCompare, CollectionImport, CollectionImportOptions, CollectionInfo, CompareSide,
    CompareSources, RecipeCheck, RecipeExportOptions, RecipeExportPlan, RecipeExportResult,
    RecipeInstallOptions, RecipeInstallPlan, RecipeInstallRun, RecipeVerify,
};
use crate::error::AppResult;
use crate::recipes::export::{EXTENSION, safe_file_name};
use crate::state::Core;

/// The active profile, the profiles and the snapshots of every profile.
#[tauri::command]
pub async fn list_compare_sources(core: State<'_, Arc<Core>>) -> AppResult<CompareSources> {
    blocking(&core, |c| c.list_compare_sources()).await
}

/// `left` → `right`; rejects an unknown profile or snapshot.
#[tauri::command]
pub async fn compare_builds(
    core: State<'_, Arc<Core>>,
    left: CompareSide,
    right: CompareSide,
) -> AppResult<BuildCompare> {
    blocking(&core, move |c| c.compare_builds(&left, &right)).await
}

/// Read-only; the first call on a big build takes seconds (task «recipe-plan»), then it answers
/// from memory until the profile or the mod folders change.
#[tauri::command]
pub async fn plan_recipe_export(
    core: State<'_, Arc<Core>>,
    opts: RecipeExportOptions,
) -> AppResult<RecipeExportPlan> {
    blocking(&core, move |c| c.plan_recipe_export(&opts)).await
}

/// Native "save file" dialog for `*.dxrecipe`, starting in `<instance>\dxmod\recipes` (created)
/// with `suggestedName` made safe; `null` = cancelled.
#[tauri::command]
pub async fn pick_recipe_save_path(
    app: AppHandle,
    core: State<'_, Arc<Core>>,
    suggested_name: String,
) -> AppResult<Option<String>> {
    blocking(&core, move |c| {
        let mut dialog = app
            .dialog()
            .file()
            .set_title("Сохранить рецепт")
            .add_filter("Рецепт DXMod (*.dxrecipe)", &[EXTENSION])
            .set_file_name(safe_file_name(&suggested_name));
        if let Some(dir) = c.recipe_save_dir() {
            dialog = dialog.set_directory(dir);
        }
        Ok(dialog
            .blocking_save_file()
            .and_then(|f| f.into_path().ok())
            .map(|p| p.display().to_string()))
    })
    .await
}

/// The click is the consent: writes `path` (temp file, then rename); task «recipe-export».
#[tauri::command]
pub async fn export_recipe(
    core: State<'_, Arc<Core>>,
    opts: RecipeExportOptions,
    path: String,
) -> AppResult<RecipeExportResult> {
    // Taken here: a cancel counts from the click, not from when a worker thread gets to it.
    let ticket = core.recipe_export_ticket();
    blocking(&core, move |c| c.export_recipe_since(&opts, &path, ticket)).await
}

/// Stops a running export; no file is left behind.
#[tauri::command]
pub async fn cancel_recipe_export(core: State<'_, Arc<Core>>) -> AppResult<()> {
    core.cancel_recipe_export();
    Ok(())
}

/// The check of the linked mods from the kept answers; no request.
#[tauri::command]
pub async fn get_recipe_check(
    core: State<'_, Arc<Core>>,
    opts: RecipeExportOptions,
) -> AppResult<RecipeCheck> {
    blocking(&core, move |c| c.get_recipe_check(&opts)).await
}

/// The press is the consent: asks Nexus (≤ 40 requests, task «recipe-check») about the pages without
/// a kept answer (`refresh`: about all).
#[tauri::command]
pub async fn check_recipe(
    core: State<'_, Arc<Core>>,
    opts: RecipeExportOptions,
    refresh: bool,
) -> AppResult<RecipeCheck> {
    // Taken here: a stop counts from the press, not from when a worker thread gets to it.
    let ticket = core.recipe_check_ticket();
    blocking(&core, move |c| c.check_recipe_since(&opts, refresh, ticket)).await
}

/// Stops a running check; what was answered stays kept.
#[tauri::command]
pub async fn stop_recipe_check(core: State<'_, Arc<Core>>) -> AppResult<()> {
    core.stop_recipe_check();
    Ok(())
}

/// Native "open file" dialog for `*.dxrecipe` (in `<instance>\dxmod\recipes` when it is there);
/// `null` = cancelled.
#[tauri::command]
pub async fn pick_recipe_file(app: AppHandle, core: State<'_, Arc<Core>>) -> AppResult<Option<String>> {
    blocking(&core, move |c| {
        let mut dialog = app
            .dialog()
            .file()
            .set_title("Открыть рецепт")
            .add_filter("Рецепт DXMod (*.dxrecipe)", &[EXTENSION]);
        if let Some(dir) = c.recipe_open_dir() {
            dialog = dialog.set_directory(dir);
        }
        Ok(dialog
            .blocking_pick_file()
            .and_then(|f| f.into_path().ok())
            .map(|p| p.display().to_string()))
    })
    .await
}

/// Reads the recipe and lays it against this build; offline, writes nothing (task «recipe-open»).
#[tauri::command]
pub async fn plan_recipe_install(
    core: State<'_, Arc<Core>>,
    opts: RecipeInstallOptions,
) -> AppResult<RecipeInstallPlan> {
    blocking(&core, move |c| c.plan_recipe_install(&opts)).await
}

/// A «manual» line's link in the default browser; `http(s)://` only.
#[tauri::command]
pub async fn open_recipe_link(core: State<'_, Arc<Core>>, url: String) -> AppResult<()> {
    blocking(&core, move |c| c.open_recipe_link(&url)).await
}

/// The click is the consent: a new profile of this build from the recipe (task «recipe-install»);
/// with `opts.fetch` the recipe's missing Nexus files are downloaded into it after that (E3).
/// Resolves when the install ends (done, stopped or failed).
#[tauri::command]
pub async fn install_recipe(
    core: State<'_, Arc<Core>>,
    opts: RecipeInstallOptions,
) -> AppResult<RecipeInstallRun> {
    // Taken here: a stop counts from the click, not from when a worker thread gets to it.
    let ticket = core.recipe_install_ticket();
    blocking(&core, move |c| c.install_recipe_since(&opts, ticket)).await
}

/// The running install of this recipe, else its last journal in this build; no writes.
#[tauri::command]
pub async fn get_recipe_install(
    core: State<'_, Arc<Core>>,
    path: String,
) -> AppResult<Option<RecipeInstallRun>> {
    blocking(&core, move |c| c.get_recipe_install(&path)).await
}

/// «Сверка с автором»: the last install of this recipe against the author's prints; reads only
/// (task «recipe-verify»).
#[tauri::command]
pub async fn verify_recipe_install(core: State<'_, Arc<Core>>, path: String) -> AppResult<RecipeVerify> {
    blocking(&core, move |c| c.verify_recipe_install(&path)).await
}

/// «Продолжить» a stopped or cut install.
#[tauri::command]
pub async fn resume_recipe_install(
    core: State<'_, Arc<Core>>,
    id: String,
) -> AppResult<RecipeInstallRun> {
    let ticket = core.recipe_install_ticket();
    blocking(&core, move |c| c.resume_recipe_install_since(&id, ticket)).await
}

/// Stops the running install before its next mod; what is done stays.
#[tauri::command]
pub async fn stop_recipe_install(core: State<'_, Arc<Core>>) -> AppResult<()> {
    core.stop_recipe_install();
    Ok(())
}

/// E3, a free account: the page of the file the install waits for, in the browser again.
#[tauri::command]
pub async fn open_recipe_fetch_page(core: State<'_, Arc<Core>>) -> AppResult<()> {
    blocking(&core, |c| c.open_recipe_fetch_page()).await
}

/// E3, a free account: the waiting file is skipped and the next page opens.
#[tauri::command]
pub async fn skip_recipe_fetch_file(core: State<'_, Arc<Core>>) -> AppResult<()> {
    core.skip_recipe_fetch_file()
}

/// «Отменить установку»: its folders → `dxmod\replaced`, its profile aside; MO2 must be closed.
#[tauri::command]
pub async fn undo_recipe_install(
    core: State<'_, Arc<Core>>,
    id: String,
) -> AppResult<RecipeInstallRun> {
    blocking(&core, move |c| c.undo_recipe_install(&id)).await
}

/// «Коллекции Nexus» E1: a collection's card by a link (one public GraphQL request, no key).
#[tauri::command]
pub async fn get_collection_info(core: State<'_, Arc<Core>>, link: String) -> AppResult<CollectionInfo> {
    blocking(&core, move |c| c.get_collection_info(&link)).await
}

/// The click is the consent: the collection's archive (with the stored key) becomes a recipe in
/// `<instance>\dxmod\collections` (task «collection-import»).
#[tauri::command]
pub async fn import_collection(
    core: State<'_, Arc<Core>>,
    opts: CollectionImportOptions,
) -> AppResult<CollectionImport> {
    // Taken here: a cancel counts from the click, not from when a worker thread gets to it.
    let ticket = core.collection_import_ticket();
    blocking(&core, move |c| c.import_collection_since(&opts, ticket)).await
}

/// Stops a running import; nothing half-made is left.
#[tauri::command]
pub async fn cancel_collection_import(core: State<'_, Arc<Core>>) -> AppResult<()> {
    core.cancel_collection_import();
    Ok(())
}
