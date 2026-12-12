//! «Умные патчи», stage A «Советы LOOT»: `getLootAdvice`, `hideLootAdvice`, `applyLootAdvice`
//! (see [`crate::loot_advice`]). The JS side sends camelCase arguments (`refresh`, `id`,
//! `hidden`). An evaluation shows as the task «loot-advice» in `tasks`.

use std::sync::Arc;

use doryx_sort::plugins::LootAdvice;
use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::state::Core;

/// The last evaluation of the current list; `refresh` (or a changed plugin list / masterlist)
/// evaluates again (~1 s).
#[tauri::command]
pub async fn get_loot_advice(core: State<'_, Arc<Core>>, refresh: bool) -> AppResult<LootAdvice> {
    blocking(&core, move |c| c.get_loot_advice(refresh)).await
}

/// «Скрыть» / «Показать» (kept per profile until the item's text or condition changes).
#[tauri::command]
pub async fn hide_loot_advice(core: State<'_, Arc<Core>>, id: String, hidden: bool) -> AppResult<LootAdvice> {
    blocking(&core, move |c| c.hide_loot_advice(&id, hidden)).await
}

/// The click is the consent: `enable-plugin` / `disable-plugin` only; refused while MO2, the
/// game or a tool runs; a backup of the lists and a «Машина времени» event; evaluates again.
#[tauri::command]
pub async fn apply_loot_advice(core: State<'_, Arc<Core>>, id: String) -> AppResult<LootAdvice> {
    blocking(&core, move |c| c.apply_loot_advice(&id)).await
}
