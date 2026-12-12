//! «Пульс Papyrus»: `getPulse`, `listPulseSessions`, `getPulseSession`, `openPulseLog`,
//! `getPapyrusLogging`, `planPapyrusLogging`, `setPapyrusLogging` (event `pulse`, see
//! [`crate::pulse`]).

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::api::{
    PapyrusLogging, PapyrusLoggingPlan, PulseSessionDetail, PulseSessionSummary,
    PulseSessionsQuery, PulseState,
};
use crate::error::AppResult;
use crate::state::Core;

/// The running session, the last one that ended, or the pre-launch view.
#[tauri::command]
pub async fn get_pulse(core: State<'_, Arc<Core>>) -> AppResult<PulseState> {
    blocking(&core, |c| c.get_pulse()).await
}

/// Newest first; `opts.before` = a session id for paging.
#[tauri::command]
pub async fn list_pulse_sessions(
    core: State<'_, Arc<Core>>,
    opts: PulseSessionsQuery,
) -> AppResult<Vec<PulseSessionSummary>> {
    blocking(&core, move |c| c.list_pulse_sessions(&opts)).await
}

#[tauri::command]
pub async fn get_pulse_session(core: State<'_, Arc<Core>>, id: String) -> AppResult<PulseSessionDetail> {
    blocking(&core, move |c| c.get_pulse_session(&id)).await
}

/// Unpacks the archived log and opens it as text.
#[tauri::command]
pub async fn open_pulse_log(core: State<'_, Arc<Core>>, id: String) -> AppResult<()> {
    blocking(&core, move |c| c.open_pulse_log(&id)).await
}

/// Read only: who decides the Papyrus log.
#[tauri::command]
pub async fn get_papyrus_logging(core: State<'_, Arc<Core>>) -> AppResult<PapyrusLogging> {
    blocking(&core, |c| c.get_papyrus_logging()).await
}

#[tauri::command]
pub async fn plan_papyrus_logging(
    core: State<'_, Arc<Core>>,
    logging: bool,
    trace: Option<bool>,
) -> AppResult<PapyrusLoggingPlan> {
    blocking(&core, move |c| c.plan_papyrus_logging(logging, trace)).await
}

/// Only on the owner's click; refuses while the game or MO2 runs.
#[tauri::command]
pub async fn set_papyrus_logging(
    core: State<'_, Arc<Core>>,
    logging: bool,
    trace: Option<bool>,
) -> AppResult<PapyrusLogging> {
    blocking(&core, move |c| c.set_papyrus_logging(logging, trace)).await
}
