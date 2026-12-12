//! `listFolders`, `openFolder`.

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::api::{FolderKind, FolderLink};
use crate::error::AppResult;
use crate::state::Core;

#[tauri::command]
pub async fn list_folders(core: State<'_, Arc<Core>>) -> AppResult<Vec<FolderLink>> {
    blocking(&core, |c| c.list_folders()).await
}

/// Opens only folders of the menu: the path is resolved again from `kind`.
#[tauri::command]
pub async fn open_folder(core: State<'_, Arc<Core>>, kind: FolderKind) -> AppResult<()> {
    blocking(&core, move |c| c.open_folder(kind)).await
}

/// `openModFolder`: the folder of one mod, resolved from the session by id.
#[tauri::command]
pub async fn open_mod_folder(core: State<'_, Arc<Core>>, id: u32) -> AppResult<()> {
    blocking(&core, move |c| c.open_mod_folder(id)).await
}
