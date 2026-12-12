//! `getInstance`, `openInstance`, `setActiveProfile`, `setBuildName`; «Новая сборка» (MO2 parity
//! part 3 stage 4): `findGameInstalls`, `pickFolder`, `suggestInstanceFolder`, `checkNewInstance`,
//! `createInstance`.

use std::sync::Arc;

use tauri::{AppHandle, Runtime, State};
use tauri_plugin_dialog::DialogExt;

use super::blocking;
use crate::api::{GameInstall, InstanceSummary, NewInstanceCheck, NewInstanceOptions};
use crate::error::AppResult;
use crate::state::Core;

#[tauri::command]
pub async fn get_instance(core: State<'_, Arc<Core>>) -> AppResult<Option<InstanceSummary>> {
    blocking(&core, |c| c.get_instance()).await
}

/// Also hands nxm links that waited for an open instance to the download manager.
#[tauri::command]
pub async fn open_instance(
    app: tauri::AppHandle,
    core: State<'_, Arc<Core>>,
    path: String,
) -> AppResult<InstanceSummary> {
    let summary = blocking(&core, move |c| c.open_instance(&path)).await?;
    crate::os_integration::flush_links(&app);
    Ok(summary)
}

#[tauri::command]
pub async fn set_active_profile(core: State<'_, Arc<Core>>, profile: String) -> AppResult<()> {
    blocking(&core, move |c| c.set_active_profile(&profile)).await
}

/// `setBuildName(title, subtitle)`: `null` or a blank title clears the name.
#[tauri::command]
pub async fn set_build_name(
    core: State<'_, Arc<Core>>,
    title: Option<String>,
    subtitle: Option<String>,
) -> AppResult<InstanceSummary> {
    blocking(&core, move |c| {
        c.set_build_name(title.as_deref(), subtitle.as_deref())
    })
    .await
}

/// `findGameInstalls`: read-only.
#[tauri::command]
pub async fn find_game_installs(core: State<'_, Arc<Core>>) -> AppResult<Vec<GameInstall>> {
    blocking(&core, |c| c.find_game_installs()).await
}

/// `pickFolder(title, start)`: native «Выбор папки», starting in the nearest existing folder of
/// `start`; `null` = cancelled.
#[tauri::command]
pub async fn pick_folder<R: Runtime>(
    app: AppHandle<R>,
    core: State<'_, Arc<Core>>,
    title: String,
    start: Option<String>,
) -> AppResult<Option<String>> {
    blocking(&core, move |_| {
        let title = title.trim();
        let mut dialog = app
            .dialog()
            .file()
            .set_title(if title.is_empty() { "Выберите папку" } else { title });
        if let Some(dir) = start.as_deref().and_then(crate::new_instance::pick_start) {
            dialog = dialog.set_directory(dir);
        }
        Ok(dialog
            .blocking_pick_folder()
            .and_then(|f| f.into_path().ok())
            .map(|p| p.display().to_string()))
    })
    .await
}

/// `suggestInstanceFolder(name)`: nothing is created.
#[tauri::command]
pub async fn suggest_instance_folder(core: State<'_, Arc<Core>>, name: String) -> AppResult<String> {
    blocking(&core, move |c| c.suggest_instance_folder(&name)).await
}

/// `checkNewInstance(opts)`: read-only.
#[tauri::command]
pub async fn check_new_instance(
    core: State<'_, Arc<Core>>,
    opts: NewInstanceOptions,
) -> AppResult<NewInstanceCheck> {
    blocking(&core, move |c| c.check_new_instance(&opts)).await
}

/// `createInstance(opts)`: creates the build, opens it; like `openInstance`, nxm links that waited
/// for an open instance go to the download manager. Generic over the runtime (and `pickFolder`),
/// so the IPC tests' mock runtime can register them.
#[tauri::command]
pub async fn create_instance<R: Runtime>(
    app: AppHandle<R>,
    core: State<'_, Arc<Core>>,
    opts: NewInstanceOptions,
) -> AppResult<InstanceSummary> {
    let summary = blocking(&core, move |c| c.create_instance(&opts)).await?;
    crate::os_integration::flush_links(&app);
    Ok(summary)
}
