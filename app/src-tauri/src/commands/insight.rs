//! `getModRequirements`, `getAutoSections`, `setAutoSections`.

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::insight::{AutoSectionsSettings, Requirement};
use crate::state::Core;

#[tauri::command]
pub async fn get_mod_requirements(
    core: State<'_, Arc<Core>>,
    id: u32,
) -> AppResult<Vec<Requirement>> {
    blocking(&core, move |c| c.get_mod_requirements(id)).await
}

#[tauri::command]
pub async fn get_auto_sections(core: State<'_, Arc<Core>>) -> AppResult<AutoSectionsSettings> {
    blocking(&core, |c| c.get_auto_sections()).await
}

#[tauri::command]
pub async fn set_auto_sections(
    core: State<'_, Arc<Core>>,
    settings: AutoSectionsSettings,
) -> AppResult<()> {
    blocking(&core, move |c| c.set_auto_sections(settings)).await
}
