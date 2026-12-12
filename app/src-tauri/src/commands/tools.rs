//! Built-in tools: `listTools`, `installTool`, `runTool`, `setToolOutputMod`, `setToolPath`,
//! `installDotnetSdk`, `getDotnetSdkPlan`, `prepareSynthesis` (event `tools`, see [`crate::tools`]).

use std::sync::Arc;

use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::state::Core;
use crate::tools::{ToolInfo, ToolRunResult};

#[tauri::command]
pub async fn list_tools(core: State<'_, Arc<Core>>) -> AppResult<Vec<ToolInfo>> {
    blocking(&core, |c| c.list_tools()).await
}

/// Resolves once the download and install started in the background.
#[tauri::command]
pub async fn install_tool(core: State<'_, Arc<Core>>, id: String) -> AppResult<()> {
    blocking(&core, move |c| c.install_tool(&id)).await
}

/// Resolves when the tool has exited (the game cannot start meanwhile). `unattended` (optional,
/// default false): with the tool's own auto-run switches (Pandora), an unfinished run rejects.
#[tauri::command]
pub async fn run_tool(core: State<'_, Arc<Core>>, id: String, unattended: Option<bool>) -> AppResult<ToolRunResult> {
    let opts = crate::tools::run::RunOptions { unattended: unattended.unwrap_or(false), cli: None };
    blocking(&core, move |c| c.run_tool_with(&id, opts)).await
}

#[tauri::command]
pub async fn set_tool_output_mod(
    core: State<'_, Arc<Core>>,
    id: String,
    r#mod: Option<String>,
) -> AppResult<ToolInfo> {
    blocking(&core, move |c| c.set_tool_output_mod(&id, r#mod.as_deref())).await
}

#[tauri::command]
pub async fn set_tool_path(
    core: State<'_, Arc<Core>>,
    id: String,
    exe_path: String,
) -> AppResult<ToolInfo> {
    blocking(&core, move |c| c.set_tool_path(&id, &exe_path)).await
}

/// Resolves once the download started in the background.
#[tauri::command]
pub async fn install_dotnet_sdk(core: State<'_, Arc<Core>>) -> AppResult<()> {
    blocking(&core, |c| c.install_dotnet_sdk()).await
}

#[tauri::command]
pub async fn get_dotnet_sdk_plan(
    core: State<'_, Arc<Core>>,
) -> AppResult<crate::tools::dotnet::DotnetSdkPlan> {
    blocking(&core, |c| c.get_dotnet_sdk_plan()).await
}

/// Resolves when the Synthesis window opened outside the VFS is closed.
#[tauri::command]
pub async fn prepare_synthesis(core: State<'_, Arc<Core>>) -> AppResult<ToolRunResult> {
    blocking(&core, |c| c.prepare_synthesis()).await
}
