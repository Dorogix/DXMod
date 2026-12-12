//! `getNexusAccount`, `setNexusApiKey`, `forgetNexusApiKey`, `openNexusApiKeyPage`,
//! `listDownloadJobs`, `startNxmDownload`, `getNexusMod`, `downloadNexusFile`, `openNexusPage`,
//! `pauseDownload`, `resumeDownload`, `cancelDownload`, `retryDownload`, `removeDownloadJob`,
//! `checkModUpdates` (see `crate::nexus`), MO2 parity part 3's `setNexusMark` / `syncNexusMarks`
//! (see `crate::listedit::marks`). Progress arrives through `download-jobs`.

use std::sync::Arc;

use doryx_nexus::{DownloadJob, ModUpdate, NexusAccount, NexusModInfo};
use tauri::State;

use super::blocking;
use crate::api::{NexusMarkAction, NexusMarkResult};
use crate::error::{AppError, AppResult};
use crate::state::Core;

/// Opens one of DXMod's fixed Nexus URLs in the default browser.
fn open_url(url: &str) -> AppResult<()> {
    tauri_plugin_opener::open_url(url, None::<&str>)
        .map_err(|e| AppError::new(format!("Не удалось открыть браузер: {e}")))
}

/// `setNexusMark { ids, action }`: endorse / abstain / «не буду» / track / untrack the selected
/// mods (only on a click; see `crate::listedit::marks`).
#[tauri::command]
pub async fn set_nexus_mark(core: State<'_, Arc<Core>>, ids: Vec<u32>, action: NexusMarkAction) -> AppResult<NexusMarkResult> {
    blocking(&core, move |c| c.set_nexus_mark(&ids, action)).await
}

/// `syncNexusMarks {}`: «Сверить с Nexus» (the account's endorsement and tracking lists → meta.ini).
#[tauri::command]
pub async fn sync_nexus_marks(core: State<'_, Arc<Core>>) -> AppResult<NexusMarkResult> {
    blocking(&core, |c| c.sync_nexus_marks()).await
}

#[tauri::command]
pub async fn get_nexus_account(core: State<'_, Arc<Core>>) -> AppResult<NexusAccount> {
    blocking(&core, |c| c.get_nexus_account()).await
}

/// Validates the key with Nexus, then stores it in the Windows Credential Manager.
#[tauri::command]
pub async fn set_nexus_api_key(core: State<'_, Arc<Core>>, key: String) -> AppResult<NexusAccount> {
    blocking(&core, move |c| c.set_nexus_api_key(&key)).await
}

#[tauri::command]
pub async fn forget_nexus_api_key(core: State<'_, Arc<Core>>) -> AppResult<()> {
    blocking(&core, |c| c.forget_nexus_api_key()).await
}

#[tauri::command]
pub async fn open_nexus_api_key_page() -> AppResult<()> {
    open_url(doryx_nexus::API_KEY_PAGE)
}

#[tauri::command]
pub async fn list_download_jobs(core: State<'_, Arc<Core>>) -> AppResult<Vec<DownloadJob>> {
    blocking(&core, |c| Ok(c.list_download_jobs())).await
}

#[tauri::command]
pub async fn start_nxm_download(core: State<'_, Arc<Core>>, url: String) -> AppResult<DownloadJob> {
    blocking(&core, move |c| c.start_nxm_download(&url)).await
}

#[tauri::command]
pub async fn get_nexus_mod(
    core: State<'_, Arc<Core>>,
    mod_id_or_url: String,
) -> AppResult<NexusModInfo> {
    blocking(&core, move |c| c.get_nexus_mod(&mod_id_or_url)).await
}

/// Premium only; a free account gets the Premium text.
#[tauri::command]
pub async fn download_nexus_file(
    core: State<'_, Arc<Core>>,
    mod_id: i64,
    file_id: i64,
) -> AppResult<DownloadJob> {
    blocking(&core, move |c| c.download_nexus_file(mod_id, file_id)).await
}

/// Opens `https://www.nexusmods.com/skyrimspecialedition/mods/<id>` (files tab optional).
#[tauri::command]
pub async fn open_nexus_page(mod_id: i64, files_tab: bool) -> AppResult<()> {
    if mod_id <= 0 {
        return Err(AppError::new("Неверный номер мода Nexus."));
    }
    open_url(&doryx_nexus::mod_page_url(mod_id, files_tab))
}

#[tauri::command]
pub async fn pause_download(core: State<'_, Arc<Core>>, id: String) -> AppResult<()> {
    blocking(&core, move |c| c.pause_download(&id)).await
}

#[tauri::command]
pub async fn resume_download(core: State<'_, Arc<Core>>, id: String) -> AppResult<()> {
    blocking(&core, move |c| c.resume_download(&id)).await
}

/// Removes the partial file.
#[tauri::command]
pub async fn cancel_download(core: State<'_, Arc<Core>>, id: String) -> AppResult<()> {
    blocking(&core, move |c| c.cancel_download(&id)).await
}

#[tauri::command]
pub async fn retry_download(core: State<'_, Arc<Core>>, id: String) -> AppResult<()> {
    blocking(&core, move |c| c.retry_download(&id)).await
}

/// `deleteFile`: also deletes a finished archive and its `.meta`.
#[tauri::command]
pub async fn remove_download_job(
    core: State<'_, Arc<Core>>,
    id: String,
    delete_file: bool,
) -> AppResult<()> {
    blocking(&core, move |c| c.remove_download_job(&id, delete_file)).await
}

#[tauri::command]
pub async fn check_mod_updates(core: State<'_, Arc<Core>>) -> AppResult<Vec<ModUpdate>> {
    blocking(&core, |c| c.check_mod_updates()).await
}
