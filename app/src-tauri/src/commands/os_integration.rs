//! `getNxmHandler`, `setNxmHandler` (see `crate::os_integration`).

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::os_integration::{NxmHandlerState, UserCommand};
use crate::state::Core;

/// Reads the nxm handler (HKCU, HKLM, UserChoice); never writes.
#[tauri::command]
pub async fn get_nxm_handler(core: State<'_, Arc<Core>>) -> AppResult<NxmHandlerState> {
    blocking(&core, |c| c.get_nxm_handler()).await
}

/// Explicit user action only: `true` registers DXMod for nxm:// (previous handler saved),
/// `false` restores the previous handler. This handler is the only maker of the
/// [`UserCommand`] the real registry needs.
#[tauri::command]
pub async fn set_nxm_handler(
    core: State<'_, Arc<Core>>,
    enabled: bool,
) -> AppResult<NxmHandlerState> {
    let permit = UserCommand::from_ui();
    blocking(&core, move |c| c.set_nxm_handler(enabled, permit)).await
}
