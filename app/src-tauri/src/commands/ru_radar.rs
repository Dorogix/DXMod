//! «Русификатор-радар», stage A: `getRuRadar`, `scanRuRadar`, `setRuRadarHidden`,
//! `planRussianMenus`, `makeRussianMenus`, `removeRussianMenus` (see [`crate::ru_radar`]); stage
//! B: `findTranslations`, `stopTranslationSearch` (see [`crate::ru_radar::search`]); stage C:
//! `planTranslationInstall`, `installTranslation`, `removeTranslation` (see
//! [`crate::ru_radar::install`]); stage D: `planRussianNames`, `buildRussianNames`,
//! `removeRussianNames` (see [`crate::ru_radar::names`]). The JS side sends camelCase arguments
//! (`modIds`, `hidden`, `bases`, `refresh`, `archive`, `forModId`, `req`, `modName`, `excluded`).
//! Event: `ru-radar` (`RuRadarReport`).

use std::sync::Arc;

use doryx_insight::ru_radar::{RuInstallPlan, RuInstallRequest, RuMenuCopyPlan, RuNamesPlan, RuRadarReport};
use tauri::State;

use super::blocking;
use crate::error::AppResult;
use crate::install::InstallResult;
use crate::state::Core;

/// Fast: the last scan (`scanning` while it refreshes); the first call starts one.
#[tauri::command]
pub async fn get_ru_radar(core: State<'_, Arc<Core>>) -> AppResult<RuRadarReport> {
    blocking(&core, |c| c.get_ru_radar()).await
}

/// Starts or joins the background scan (task «ru-radar», events `tasks` + `ru-radar`).
#[tauri::command]
pub async fn scan_ru_radar(core: State<'_, Arc<Core>>) -> AppResult<RuRadarReport> {
    blocking(&core, |c| c.scan_ru_radar()).await
}

/// «Не показывать» / «Показать снова» (kept per profile).
#[tauri::command]
pub async fn set_ru_radar_hidden(core: State<'_, Arc<Core>>, mod_ids: Vec<u32>, hidden: bool) -> AppResult<RuRadarReport> {
    blocking(&core, move |c| c.set_ru_radar_hidden(&mod_ids, hidden)).await
}

/// Read-only plan of `make_russian_menus`.
#[tauri::command]
pub async fn plan_russian_menus(core: State<'_, Arc<Core>>, bases: Vec<String>) -> AppResult<RuMenuCopyPlan> {
    blocking(&core, move |c| c.plan_russian_menus(&bases)).await
}

/// The click is the consent: copies into «DXMod - MCM на английском (вместо $ключей)», a backup
/// and a «Машина времени» event; refused while MO2, the game or a tool runs.
#[tauri::command]
pub async fn make_russian_menus(core: State<'_, Arc<Core>>, bases: Vec<String>) -> AppResult<InstallResult> {
    blocking(&core, move |c| c.make_russian_menus(&bases)).await
}

/// Removes these copies; the last one takes the mod out of the list (folder to `dxmod\replaced`).
#[tauri::command]
pub async fn remove_russian_menus(core: State<'_, Arc<Core>>, bases: Vec<String>) -> AppResult<RuRadarReport> {
    blocking(&core, move |c| c.remove_russian_menus(&bases)).await
}

/// Stage B: starts or joins the Nexus search of these rows (task «ru-search», events `tasks` +
/// `ru-radar`); cached 7 days unless `refresh`; ≤ 40 API requests per run.
#[tauri::command]
pub async fn find_translations(core: State<'_, Arc<Core>>, mod_ids: Vec<u32>, refresh: bool) -> AppResult<RuRadarReport> {
    blocking(&core, move |c| c.find_translations(&mod_ids, refresh)).await
}

/// «Остановить»: the running search stops before its next request; what was found stays cached.
#[tauri::command]
pub async fn stop_translation_search(core: State<'_, Arc<Core>>) -> AppResult<()> {
    blocking(&core, |c| c.stop_translation_search()).await
}

/// Stage C: the read-only plan of a translation install (`archive`: an archive or an unpacked
/// folder; `forModId`: the original's `ModRow.id`; `name`: the mod name the owner typed, `null`
/// or absent = the suggestion; `fomodSession`: a finished FOMOD session of this archive).
#[tauri::command]
pub async fn plan_translation_install(
    core: State<'_, Arc<Core>>,
    archive: String,
    for_mod_id: u32,
    name: Option<String>,
    fomod_session: Option<String>,
) -> AppResult<RuInstallPlan> {
    blocking(&core, move |c| c.plan_translation_install(&archive, for_mod_id, name.as_deref(), fomod_session.as_deref())).await
}

/// The click is the consent: the translation as its own mod right after the original, a backup
/// and a «Машина времени» event «Перевод: <мод>»; refused when the plan is blocked or not
/// accepted, or while MO2, the game or a tool runs.
#[tauri::command]
pub async fn install_translation(core: State<'_, Arc<Core>>, req: RuInstallRequest) -> AppResult<InstallResult> {
    blocking(&core, move |c| c.install_translation(req)).await
}

/// Translations DXMod installed only: out of the list, the folder to `dxmod\replaced`, its sort
/// rules gone; returns the report after a rescan.
#[tauri::command]
pub async fn remove_translation(core: State<'_, Arc<Core>>, mod_name: String) -> AppResult<RuRadarReport> {
    blocking(&core, move |c| c.remove_translation(&mod_name)).await
}

/// Stage D: the read-only plan of «Русские названия» (`excluded`: winning plugins left out).
#[tauri::command]
pub async fn plan_russian_names(core: State<'_, Arc<Core>>, excluded: Vec<String>) -> AppResult<RuNamesPlan> {
    blocking(&core, move |c| c.plan_russian_names(&excluded)).await
}

/// The click is the consent: creates or rewrites «DXMod - Русские названия (DSD)», remembers
/// `excluded`, a «Машина времени» event; refused when the plan is blocked or while MO2, the game
/// or a tool runs.
#[tauri::command]
pub async fn build_russian_names(core: State<'_, Arc<Core>>, excluded: Vec<String>) -> AppResult<InstallResult> {
    blocking(&core, move |c| c.build_russian_names(&excluded)).await
}

/// Out of the list, the folder to `dxmod\replaced`; returns the report after a rescan.
#[tauri::command]
pub async fn remove_russian_names(core: State<'_, Arc<Core>>) -> AppResult<RuRadarReport> {
    blocking(&core, |c| c.remove_russian_names()).await
}
