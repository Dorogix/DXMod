//! «Умные патчи», stage B: `findPairPatches` (see [`crate::pair_patches`]). The JS side sends
//! camelCase arguments (`nexusModId`, `refresh`).

use std::sync::Arc;

use doryx_nexus::pair_patches::PairPatchSearch;
use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::state::Core;

/// The click is the consent: pair patches on Nexus for one mod (≤ 40 API requests, the cache of
/// 7 days unless `refresh`); refused only for an id ≤ 0, every other problem is state `error`.
#[tauri::command]
pub async fn find_pair_patches(core: State<'_, Arc<Core>>, nexus_mod_id: i64, refresh: bool) -> AppResult<PairPatchSearch> {
    blocking(&core, move |c| c.find_pair_patches(nexus_mod_id, refresh)).await
}
