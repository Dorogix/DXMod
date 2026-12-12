//! `listDownloads`, `pickArchive`, `analyzeArchive`, `fomodStart`, `fomodNext`, `fomodBack`,
//! `fomodCancel`, `installMod`, `cancelInstall`, «Помощник установки» (`getInstallHints`,
//! `getModCard`, `get/setInstallHelperSettings`), «Безопасное обновление» (`planModUpdate`),
//! MO2 parity part 3 (`getBainChoice`).
//! Progress of long steps arrives through the `tasks` event.

use std::collections::HashMap;
use std::sync::Arc;

use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use super::blocking;
use crate::error::AppResult;
use crate::install::{DownloadRow, FomodNext, FomodStep, InstallAnalysis, InstallRequest, InstallResult};
use crate::state::Core;

#[tauri::command]
pub async fn list_downloads(core: State<'_, Arc<Core>>) -> AppResult<Vec<DownloadRow>> {
    blocking(&core, |c| c.list_downloads()).await
}

/// Native "open file" dialog for `*.7z;*.zip;*.rar`, starting in the downloads folder.
#[tauri::command]
pub async fn pick_archive(app: AppHandle, core: State<'_, Arc<Core>>) -> AppResult<Option<String>> {
    blocking(&core, move |c| {
        let mut dialog = app
            .dialog()
            .file()
            .set_title("Выберите архив мода")
            .add_filter("Архивы модов (7z, zip, rar)", &["7z", "zip", "rar"]);
        if let Some(dir) = c.downloads_dir().filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        Ok(dialog
            .blocking_pick_file()
            .and_then(|f| f.into_path().ok())
            .map(|p| p.display().to_string()))
    })
    .await
}

#[tauri::command]
pub async fn analyze_archive(core: State<'_, Arc<Core>>, path: String) -> AppResult<InstallAnalysis> {
    blocking(&core, move |c| c.analyze_archive(&path)).await
}

/// `fomodStart(path, previousOf?)`: `previous_of` = the mod folder this archive replaces («как в
/// прошлый раз»: steps carry `previous`); the key may be left out.
#[tauri::command]
pub async fn fomod_start(core: State<'_, Arc<Core>>, path: String, previous_of: Option<String>) -> AppResult<FomodNext> {
    blocking(&core, move |c| c.fomod_start_with(&path, previous_of.as_deref())).await
}

#[tauri::command]
pub async fn fomod_next(
    core: State<'_, Arc<Core>>,
    session: String,
    selections: HashMap<String, Vec<String>>,
) -> AppResult<FomodNext> {
    blocking(&core, move |c| c.fomod_next(&session, &selections)).await
}

#[tauri::command]
pub async fn fomod_back(core: State<'_, Arc<Core>>, session: String) -> AppResult<FomodStep> {
    blocking(&core, move |c| c.fomod_back(&session)).await
}

#[tauri::command]
pub async fn fomod_cancel(core: State<'_, Arc<Core>>, session: String) -> AppResult<()> {
    blocking(&core, move |c| c.fomod_cancel(&session)).await
}

#[tauri::command]
pub async fn install_mod(core: State<'_, Arc<Core>>, req: InstallRequest) -> AppResult<InstallResult> {
    blocking(&core, move |c| c.install_mod(req)).await
}

/// `cancelInstall`: stops the running install at the next file (before the mod folder is put
/// in place) or a `fomodStart` extraction; the pending call rejects with «Установка отменена.».
#[tauri::command]
pub fn cancel_install(core: State<'_, Arc<Core>>) {
    core.cancel_install();
}

/// `planModUpdate`: «Безопасное обновление» part 1 «Что изменится» — what replacing the installed
/// mod `mod_id` with `archive` changes (read-only; a long run shows as the task «update-plan»).
/// `fomod_session`: the installer's finished FOMOD session of this archive, `null` for plain ones.
/// `bain_packages` (MO2 parity part 3 stage 2): the chosen packages of a BAIN archive (`null` or
/// left out: the default choice).
#[tauri::command]
pub async fn plan_mod_update(
    core: State<'_, Arc<Core>>,
    archive: String,
    mod_id: u32,
    fomod_session: Option<String>,
    bain_packages: Option<Vec<String>>,
) -> AppResult<crate::update_plan::ModUpdatePlan> {
    blocking(&core, move |c| {
        c.plan_mod_update_bain(&archive, mod_id, fomod_session.as_deref(), bain_packages.as_deref())
    })
    .await
}

/// `getBainChoice`: MO2 parity part 3 — the packages of the last BAIN install of the mod folder
/// `name` (`null` = none recorded). Read-only.
#[tauri::command]
pub async fn get_bain_choice(core: State<'_, Arc<Core>>, name: String) -> AppResult<Option<Vec<String>>> {
    blocking(&core, move |c| c.get_bain_choice(&name)).await
}

/// `getUpdateBatch`: «Безопасное обновление» part 3 — the open update batch of the active profile
/// (`null` = none / closed). Read-only.
#[tauri::command]
pub async fn get_update_batch(core: State<'_, Arc<Core>>) -> AppResult<Option<crate::update_batch::UpdateBatch>> {
    blocking(&core, |c| c.get_update_batch()).await
}

/// `getInstallHints`: the hints of an archive (and of a FOMOD session's choices so far); slow
/// ones follow by the `install-hints` event.
#[tauri::command]
pub async fn get_install_hints(
    core: State<'_, Arc<Core>>,
    archive: String,
    fomod_session: Option<String>,
) -> AppResult<crate::helper::InstallHints> {
    blocking(&core, move |c| c.get_install_hints(&archive, fomod_session.as_deref())).await
}

/// `planFetchMissing`: «Докачать недостающее» — what the archive (with the FOMOD session's
/// choices) needs that the build lacks and where to get it. Read-only; the UI runs the chain.
#[tauri::command]
pub async fn plan_fetch_missing(
    core: State<'_, Arc<Core>>,
    archive: String,
    fomod_session: Option<String>,
) -> AppResult<crate::helper::fetch::FetchPlan> {
    blocking(&core, move |c| c.plan_fetch_missing(&archive, fomod_session.as_deref())).await
}

/// `getModCard`: the after-install memo of a mod (`null` when there is none).
#[tauri::command]
pub async fn get_mod_card(core: State<'_, Arc<Core>>, mod_id: u32) -> AppResult<Option<crate::helper::ModCard>> {
    blocking(&core, move |c| c.get_mod_card(mod_id)).await
}

#[tauri::command]
pub async fn get_install_helper_settings(core: State<'_, Arc<Core>>) -> AppResult<crate::helper::InstallHelperSettings> {
    blocking(&core, |c| Ok(c.get_install_helper_settings())).await
}

#[tauri::command]
pub async fn set_install_helper_settings(
    core: State<'_, Arc<Core>>,
    s: crate::helper::InstallHelperSettings,
) -> AppResult<crate::helper::InstallHelperSettings> {
    blocking(&core, move |c| c.set_install_helper_settings(s)).await
}
