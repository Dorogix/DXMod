//! MO2 parity, part 2 commands: profiles ([`crate::profiles`]), categories by hand
//! ([`crate::listedit::categories`]), own programs ([`crate::programs`]).

use std::sync::Arc;

use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use super::blocking;
use crate::api::{CategoryInfo, Executable, ExecutableEdit, ProfileCreate, ProfileInfo, ProfileOptions};
use crate::error::AppResult;
use crate::state::Core;

/// `listProfiles` (read-only).
#[tauri::command]
pub async fn list_profiles(core: State<'_, Arc<Core>>) -> AppResult<Vec<ProfileInfo>> {
    blocking(&core, |c| c.list_profiles()).await
}

/// `createProfile { opts }`.
#[tauri::command]
pub async fn create_profile(core: State<'_, Arc<Core>>, opts: ProfileCreate) -> AppResult<ProfileInfo> {
    blocking(&core, move |c| c.create_profile(&opts)).await
}

/// `renameProfile { name, newName }`.
#[tauri::command]
pub async fn rename_profile(core: State<'_, Arc<Core>>, name: String, new_name: String) -> AppResult<ProfileInfo> {
    blocking(&core, move |c| c.rename_profile(&name, &new_name)).await
}

/// `removeProfile { name }`: the path the folder went to.
#[tauri::command]
pub async fn remove_profile(core: State<'_, Arc<Core>>, name: String) -> AppResult<String> {
    blocking(&core, move |c| c.remove_profile(&name)).await
}

/// `setProfileOptions { name, opts }`.
#[tauri::command]
pub async fn set_profile_options(core: State<'_, Arc<Core>>, name: String, opts: ProfileOptions) -> AppResult<ProfileInfo> {
    blocking(&core, move |c| c.set_profile_options(&name, opts)).await
}

/// `listCategories` (read-only).
#[tauri::command]
pub async fn list_categories(core: State<'_, Arc<Core>>) -> AppResult<Vec<CategoryInfo>> {
    blocking(&core, |c| {
        c.wait_ready();
        c.with_session(|s| Ok(crate::categories::list(&s.instance.dir)))
    })
    .await
}

/// `setModCategories { ids, categoryIds }`.
#[tauri::command]
pub async fn set_mod_categories(core: State<'_, Arc<Core>>, ids: Vec<u32>, category_ids: Vec<i64>) -> AppResult<()> {
    blocking(&core, move |c| c.set_mod_categories(&ids, &category_ids)).await
}

/// `addExecutable { e }`.
#[tauri::command]
pub async fn add_executable(core: State<'_, Arc<Core>>, e: ExecutableEdit) -> AppResult<Vec<Executable>> {
    blocking(&core, move |c| c.add_executable(&e)).await
}

/// `updateExecutable { title, e }`.
#[tauri::command]
pub async fn update_executable(core: State<'_, Arc<Core>>, title: String, e: ExecutableEdit) -> AppResult<Vec<Executable>> {
    blocking(&core, move |c| c.update_executable(&title, &e)).await
}

/// `removeExecutable { title }`.
#[tauri::command]
pub async fn remove_executable(core: State<'_, Arc<Core>>, title: String) -> AppResult<Vec<Executable>> {
    blocking(&core, move |c| c.remove_executable(&title)).await
}

/// `getExecutable { title }`.
#[tauri::command]
pub async fn get_executable(core: State<'_, Arc<Core>>, title: String) -> AppResult<ExecutableEdit> {
    blocking(&core, move |c| c.get_executable(&title)).await
}

/// `pickProgram`: native «Открыть файл» (*.exe, *.bat, *.cmd, *.jar), starting in the instance's
/// `tools` folder; `null` = cancelled.
#[tauri::command]
pub async fn pick_program(app: AppHandle, core: State<'_, Arc<Core>>) -> AppResult<Option<String>> {
    blocking(&core, move |c| {
        let mut dialog = app
            .dialog()
            .file()
            .set_title("Выберите программу")
            .add_filter("Программы (exe, bat, cmd, jar)", &crate::programs::EXTENSIONS);
        if let Some(dir) = c.program_pick_dir() {
            dialog = dialog.set_directory(dir);
        }
        Ok(dialog
            .blocking_pick_file()
            .and_then(|f| f.into_path().ok())
            .map(|p| p.display().to_string()))
    })
    .await
}
