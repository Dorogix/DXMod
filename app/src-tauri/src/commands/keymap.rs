//! «Карта клавиш»: `getKeyMap`, `planRebind`, `rebindKey`, `suggestFreeKeys`,
//! `setKeyConflictIgnored`, `confirmPossibleKey` (see [`crate::keymap`]). The JS side sends
//! camelCase arguments (`bindingId`, `chord`, `sha256`, `opts`, `conflictId`, `ignored`,
//! `codeSystem`); `chord` = `null` unbinds, `codeSystem` = `null` means «это не клавиша».
//! `rebindKey` rejects with `INI_CHANGED: <Russian>` when the file changed since the map was
//! read. Event: `keymap` (`KeyMap`) after each rebuild.

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::keymap::model::*;
use crate::state::Core;

#[tauri::command]
pub async fn get_key_map(core: State<'_, Arc<Core>>) -> AppResult<KeyMap> {
    blocking(&core, |c| c.get_key_map()).await
}

/// Read-only: the edits, new conflicts, refusals of a rebind (`chord` = `null`: unbind).
#[tauri::command]
pub async fn plan_rebind(core: State<'_, Arc<Core>>, binding_id: String, chord: Option<KeyChord>) -> AppResult<KeyRebindPlan> {
    blocking(&core, move |c| c.plan_rebind(&binding_id, chord.as_ref())).await
}

/// The click is the consent: written through the INI tab's writer, recorded in «Машина времени».
#[tauri::command]
pub async fn rebind_key(
    core: State<'_, Arc<Core>>,
    binding_id: String,
    chord: Option<KeyChord>,
    sha256: String,
) -> AppResult<KeyMap> {
    blocking(&core, move |c| c.rebind_key(&binding_id, chord.as_ref(), &sha256)).await
}

#[tauri::command]
pub async fn suggest_free_keys(
    core: State<'_, Arc<Core>>,
    binding_id: String,
    opts: Option<KeySuggestOptions>,
) -> AppResult<Vec<KeyChord>> {
    blocking(&core, move |c| c.suggest_free_keys(&binding_id, &opts.unwrap_or_default())).await
}

/// «Это задумано — не показывать» (stored per build in `dxmod\keymap.json`).
#[tauri::command]
pub async fn set_key_conflict_ignored(core: State<'_, Arc<Core>>, conflict_id: String, ignored: bool) -> AppResult<()> {
    blocking(&core, move |c| c.set_key_conflict_ignored(&conflict_id, ignored)).await
}

/// A «возможно» candidate: `dik` / `vk` = a key in that system, `null` = not a key.
#[tauri::command]
pub async fn confirm_possible_key(
    core: State<'_, Arc<Core>>,
    binding_id: String,
    code_system: Option<String>,
) -> AppResult<KeyMap> {
    blocking(&core, move |c| c.confirm_possible_key(&binding_id, code_system.as_deref())).await
}
