//! «Карта мира конфликтов»: `listWorlds`, `getWorldMap`, `getWorldCell` (see [`crate::worldmap`]).
//! The JS side sends camelCase arguments (`refresh`, `key`, `x`, `y`). A scan shows as the task
//! «world-map» in `tasks`.

use std::sync::Arc;

use doryx_insight::worldmap::model::{WorldCellDetail, WorldList, WorldMap};
use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::state::Core;

/// The worlds of the current list: scans on first use, then from memory until the list or a
/// plugin changes; `refresh` reads every plugin again.
#[tauri::command]
pub async fn list_worlds(core: State<'_, Arc<Core>>, refresh: bool) -> AppResult<WorldList> {
    blocking(&core, move |c| c.list_worlds(refresh)).await
}

/// The cells of one world; rejects an unknown key.
#[tauri::command]
pub async fn get_world_map(core: State<'_, Arc<Core>>, key: String) -> AppResult<WorldMap> {
    blocking(&core, move |c| c.get_world_map(&key)).await
}

/// The panel of one cell; rejects an unknown key or a cell without mod data.
#[tauri::command]
pub async fn get_world_cell(
    core: State<'_, Arc<Core>>,
    key: String,
    x: i32,
    y: i32,
) -> AppResult<WorldCellDetail> {
    blocking(&core, move |c| c.get_world_cell(&key, x, y)).await
}
