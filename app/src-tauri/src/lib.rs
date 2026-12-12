//! DXMod (DORYX Mod Manager) Tauri shell: wires the Rust core (`doryx-core`,
//! `doryx-vfs`, `doryx-sort`) to the UI contract in `app/src/api/contract.ts`.
//!
//! Module map: [`state`] (the core: instance, profile, conflicts, background worker),
//! [`mods`], [`uninstall`] («Удалить мод»: folders to `dxmod\replaced`, the lines out of the
//! profile lists, undo through «Машина времени»), [`plugins`], [`sort`] (smart sort: preview,
//! apply, undo, rules, modes), [`launch`], [`preflight`], [`crashes`], [`starter`] (starter pack: runtime, plan, run),
//! [`folders`] (one block of `impl Core` each), [`icons`] (program icons for
//! `listExecutables`, cached in `dxmod-data\cache\icons`), [`events`] (`tasks` /
//! `game-state` / `mods-changed` / `close-deferred` / `sort-status` / `starter-progress`), [`settings`] (portable `dxmod-data\settings.json`), [`recovery`]
//! (`<instance>\dxmod\root-state`, crash recovery), [`backup`] (profile backups in
//! `<instance>\dxmod\backups`), [`nexus`] (Nexus Mods account, download queue, mod browser,
//! update check; `doryx-nexus`), [`os_integration`] (nxm:// handler in HKCU, nxm links from
//! the command line and the single-instance plugin), [`tools`] (built-in tools: registry
//! `data\tools.json`, detection, runs through the VFS with an output mod, installs, the
//! portable .NET SDK; event `tools`), [`timeline`] («Машина времени»: snapshots of the build
//! after every change, game sessions, restores; event `timeline`), [`crashes`] (crash logs v0 and
//! the crash hunter's reports, groups and saves), [`crash_explain`] («Разбор вылета»: the offline
//! «База известных вылетов», cached per log hash), [`hunt`] («Охотник на виновника вылета»:
//! autobisection in a test profile; event `hunt`), [`saves`] («Доктор сейвов» and the «Сейвы»
//! tab: save health, ReSaver-exact cleaning with backups; event `saves`), [`pulse`] («Пульс
//! Papyrus»: the live tail of the Papyrus log, save snapshots, sessions, logging on/off; event
//! `pulse`), [`steam`] (Steam is
//! opened before the Steam version of the game, like MO2 offers), [`vdata`] («Конфликты
//! наглядно» / «Виртуальный Data»: the final Data folder with every file's copies, texture and
//! mesh previews through the `dxpreview` protocol; event `vdata`), [`dedup`] («Склад без
//! дублей»: identical files stored once through hard links, `crates\doryx-dedup`; event
//! `dedup`), [`tryon`] («Примерочная»: a mod tried on in a separate profile with a copy of
//! Overwrite, then kept or discarded; event `tryon`), [`archives`] (the «BSA/BA2» tab: every
//! archive of the profile with its state, browse, search, previews, the integrity check,
//! extraction into a new disabled mod or a folder outside the build; event `archives`),
//! [`ini`] (the «INI» tab: the profile's game INIs with the effective value of every key and
//! who decides it, plugin and mod INIs, key-level edits that keep every other byte, undo through
//! «Машина времени»), [`keymap`] («Карта клавиш»: every key binding DXMod can see — the game's
//! controls, MCM Helper, SKSE plugins by the checked schema — conflicts by chord and context,
//! rebinding of INI-held keys through the INI tab's writer; event `keymap`), [`helper`]
//! («Помощник установки»: hints before an install, FOMOD option badges, mod cards in
//! `<instance>\dxmod\mod-cards`; event `install-hints`), [`ru_radar`] («Русификатор-радар»,
//! stage A: mods with English text in a Russian game, MCM menus with `$keys`, English names over
//! Russian ones; Russian copies of English MCM files; stage B: Russian translations of the rows on
//! Nexus, task «ru-search»; stage C: «Поставить перевод» — the structural plan, the install as
//! its own mod right after the original, «Убрать перевод»; stage D: «Русские названия» — the
//! Russian names later plugins bring back in English, written as Dynamic String Distributor files
//! of one DXMod-made mod; event `ru-radar`), [`loot_advice`] («Умные патчи», stage A «Советы
//! LOOT»: the masterlist's messages, requirements, incompatibilities and dirty data evaluated by
//! libloot for the active profile, missing patches resolved against the build, «Включить» /
//! «Выключить лишний плагин»; task «loot-advice», the preflight's Info issue `loot-advice`),
//! [`pair_patches`] («Умные патчи», stage B: pair patches on Nexus for one mod on a click, cached
//! 7 days in `dxmod-data\nexus\pair-patches.json`, judged against the current profile),
//! [`worldmap`] («Карта мира конфликтов»: who edits which exterior cell, lost edits, seams, the
//! cell panel, the paper map / relief; per-plugin walk caches in `dxmod-data\cache\worldmap`, task
//! «world-map»), [`recipes`] («Рецепты», stage A «Сравнение»: two states of the build — a
//! profile now or a snapshot of any profile — side by side, read-only; stage B «Экспорт рецепта»:
//! the plan of a profile's recipe, the `.dxrecipe` file, tasks «recipe-plan» / «recipe-export»;
//! every FOMOD install's choices in `<instance>\dxmod\fomod-choices.json`; stage C «Проверка перед
//! публикацией»: the linked files on Nexus on a press, kept 7 days in
//! `dxmod-data\nexus\recipe-check.json`, task «recipe-check»), [`new_instance`] («Новая сборка»: a
//! build from scratch in MO2 2.5's portable layout — the games found on this PC, the folder, the
//! check, the all-or-nothing creation, then it is opened), [`commands`] (Tauri wrappers).

pub mod api;
pub mod archives;
pub mod backup;
pub mod categories;
pub mod commands;
pub mod crash_explain;
pub mod crashes;
pub mod dedup;
pub mod error;
pub mod events;
pub mod folders;
pub mod icons;
pub mod hunt;
pub mod ini;
pub mod helper;
pub mod insight;
pub mod install;
pub mod keymap;
pub mod launch;
pub mod listedit;
pub mod loot_advice;
pub mod mo2ini;
pub mod mods;
pub mod new_instance;
pub mod nexus;
pub mod os_integration;
pub mod pair_patches;
pub mod plugins;
pub mod preflight;
pub mod procs;
pub mod profiles;
pub mod programs;
pub mod pulse;
pub mod recipes;
pub mod recovery;
pub mod regen;
pub mod ru;
pub mod ru_radar;
pub mod runtime;
pub mod saves;
pub mod settings;
pub mod sort;
pub mod starter;
pub mod state;
pub mod steam;
pub mod timeline;
pub mod tryon;
pub mod tools;
pub mod uninstall;
pub mod update_batch;
pub mod update_plan;
pub mod vdata;
pub mod webview_migrate;
pub mod worldmap;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use tauri::{Emitter, Manager, WindowEvent};

use crate::events::{EV_CLOSE_DEFERRED, EventSink};
use crate::runtime::RuntimePaths;
use crate::state::{Core, CoreOptions};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut context = tauri::generate_context!();
    // Copies with their own DXMOD_DATA_DIR get their own single-instance scope.
    os_integration::scope_single_instance(&mut context);
    tauri::Builder::default()
        // First plugin: a second DXMod start (e.g. an nxm:// link from the browser) hands its
        // arguments to this window and exits before anything else is set up.
        .plugin(os_integration::single_instance_plugin())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        // «Конфликты наглядно»: texture PNGs and mesh buffers by opaque token
        // (`http://dxpreview.localhost/…` on Windows), CORS for WebGL.
        .register_asynchronous_uri_scheme_protocol(vdata::preview::SCHEME, commands::vdata::protocol)
        .setup(|app| {
            let paths = RuntimePaths::discover();
            // Where Tauri would create the config's windows (before this setup code).
            main_window(app, &paths.data_dir)?;
            let handle = app.handle().clone();
            let sink: EventSink = Arc::new(move |name: &str, payload: serde_json::Value| {
                let _ = handle.emit(name, payload);
            });
            let core = Core::new(CoreOptions { paths, user_dirs: None }, sink);
            let exit = app.handle().clone();
            core.set_exit_handler(Arc::new(move || exit.exit(0)));
            // The starter pack opens Nexus file pages for free accounts.
            core.set_url_opener(Arc::new(|url: &str| {
                tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| e.to_string())
            }));
            app.manage(core.clone());
            core.startup();
            // nxm:// links of this start wait until the core is ready.
            os_integration::setup(app.handle(), &core);
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing during a launch would leave Root files in the game folder: minimise
            // instead, and quit once the launch has been cleaned up.
            if let WindowEvent::CloseRequested { api, .. } = event
                && let Some(core) = window.try_state::<Arc<Core>>()
                && core.request_close()
            {
                api.prevent_close();
                let _ = window.minimize();
                let _ = window.app_handle().emit(EV_CLOSE_DEFERRED, ());
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::instance::get_instance,
            commands::instance::open_instance,
            commands::instance::set_active_profile,
            commands::instance::set_build_name,
            // MO2 parity part 3 stage 4: «Новая сборка».
            commands::instance::find_game_installs,
            commands::instance::pick_folder,
            commands::instance::suggest_instance_folder,
            commands::instance::check_new_instance,
            commands::instance::create_instance,
            commands::mods::list_mods,
            commands::mods::set_mods_enabled,
            commands::mods::move_mods,
            commands::mods::set_mod_locked,
            commands::mods::remove_mods,
            commands::mods::get_mod_conflicts,
            commands::mods::rename_mod,
            commands::mods::create_separator,
            commands::mods::rename_separator,
            commands::mods::set_separator_color,
            commands::mods::set_mod_color,
            commands::nexus::set_nexus_mark,
            commands::nexus::sync_nexus_marks,
            commands::mods::remove_separator,
            commands::mods::create_empty_mod,
            commands::mods::set_mod_notes,
            commands::mods::get_mod_info,
            commands::mods::set_mod_info,
            commands::mods::set_update_ignored,
            commands::mods::backup_mod,
            commands::mods::restore_mod_backup,
            commands::mods::get_mod_list_text,
            commands::mods::save_mod_list,
            commands::profiles::list_profiles,
            commands::profiles::create_profile,
            commands::profiles::rename_profile,
            commands::profiles::remove_profile,
            commands::profiles::set_profile_options,
            commands::profiles::list_categories,
            commands::profiles::set_mod_categories,
            commands::profiles::add_executable,
            commands::profiles::update_executable,
            commands::profiles::remove_executable,
            commands::profiles::get_executable,
            commands::profiles::pick_program,
            commands::plugins::list_plugins,
            commands::plugins::get_plugin_limits,
            commands::plugins::set_plugins_enabled,
            commands::plugins::move_plugins,
            commands::plugins::set_plugin_locked,
            commands::sort::get_sort_mode,
            commands::sort::set_sort_mode,
            commands::sort::preview_sort,
            commands::sort::apply_sort,
            commands::sort::can_undo_sort,
            commands::sort::undo_sort,
            commands::sort::list_sort_rules,
            commands::sort::add_sort_rule,
            commands::sort::remove_sort_rule,
            commands::sort::get_masterlist_info,
            commands::sort::update_masterlist,
            commands::folders::list_folders,
            commands::folders::open_folder,
            commands::folders::open_mod_folder,
            commands::overwrite::get_overwrite,
            commands::overwrite::create_mod_from_overwrite,
            commands::overwrite::move_overwrite_to_mods,
            commands::overwrite::clear_overwrite,
            commands::overwrite::open_overwrite_folder,
            commands::overwrite::set_files_hidden,
            commands::overwrite::list_hidden_files,
            // MO2 parity part 3 stage 2: «необязательные» plugins.
            commands::overwrite::list_mod_plugins,
            commands::overwrite::set_plugin_optional,
            commands::launch::list_executables,
            commands::launch::list_program_entries,
            commands::launch::preflight,
            commands::launch::preflight_report,
            commands::launch::fix_preflight,
            commands::launch::fix_all_safe_preflight,
            commands::launch::ignore_preflight,
            commands::launch::get_preflight_mode,
            commands::launch::set_preflight_mode,
            commands::launch::launch,
            commands::misc::list_crashes,
            commands::misc::list_crash_reports,
            commands::misc::list_saves,
            commands::misc::get_crash_groups,
            commands::misc::explain_crash,
            commands::misc::get_crash_explain_settings,
            commands::misc::set_crash_explain_settings,
            commands::saves::list_save_infos,
            commands::saves::diagnose_save,
            commands::saves::plan_save_clean,
            commands::saves::clean_save,
            commands::saves::restore_save_backup,
            commands::saves::trash_save,
            commands::saves::plan_level_up,
            commands::saves::apply_level_up,
            commands::hunt::get_hunt,
            commands::hunt::start_hunt,
            commands::hunt::hunt_launch,
            commands::hunt::hunt_answer,
            commands::hunt::stop_hunt,
            commands::misc::list_starter_pack,
            commands::misc::current_tasks,
            commands::misc::current_game_state,
            commands::misc::current_sort_status,
            commands::install::list_downloads,
            commands::install::pick_archive,
            commands::install::analyze_archive,
            commands::install::fomod_start,
            commands::install::fomod_next,
            commands::install::fomod_back,
            commands::install::fomod_cancel,
            commands::install::install_mod,
            commands::install::cancel_install,
            commands::install::plan_mod_update,
            commands::install::get_update_batch,
            commands::install::get_bain_choice,
            commands::install::get_install_hints,
            commands::install::get_mod_card,
            commands::install::plan_fetch_missing,
            commands::install::get_install_helper_settings,
            commands::install::set_install_helper_settings,
            commands::insight::get_mod_requirements,
            commands::insight::get_auto_sections,
            commands::insight::set_auto_sections,
            commands::os_integration::get_nxm_handler,
            commands::os_integration::set_nxm_handler,
            commands::nexus::get_nexus_account,
            commands::nexus::set_nexus_api_key,
            commands::nexus::forget_nexus_api_key,
            commands::nexus::open_nexus_api_key_page,
            commands::nexus::list_download_jobs,
            commands::nexus::start_nxm_download,
            commands::nexus::get_nexus_mod,
            commands::nexus::download_nexus_file,
            commands::nexus::open_nexus_page,
            commands::nexus::pause_download,
            commands::nexus::resume_download,
            commands::nexus::cancel_download,
            commands::nexus::retry_download,
            commands::nexus::remove_download_job,
            commands::nexus::check_mod_updates,
            commands::starter::plan_starter_pack,
            commands::starter::run_starter_pack,
            commands::starter::cancel_starter_pack,
            commands::starter::get_starter_progress,
            commands::tools::list_tools,
            commands::tools::install_tool,
            commands::tools::run_tool,
            commands::tools::set_tool_output_mod,
            commands::tools::set_tool_path,
            commands::tools::install_dotnet_sdk,
            commands::tools::get_dotnet_sdk_plan,
            commands::tools::prepare_synthesis,
            commands::timeline::list_timeline,
            commands::timeline::diff_snapshots,
            commands::timeline::plan_restore,
            commands::timeline::restore_snapshot,
            commands::timeline::pin_snapshot,
            commands::timeline::mark_snapshot,
            commands::pulse::get_pulse,
            commands::pulse::list_pulse_sessions,
            commands::pulse::get_pulse_session,
            commands::pulse::open_pulse_log,
            commands::pulse::get_papyrus_logging,
            commands::pulse::plan_papyrus_logging,
            commands::pulse::set_papyrus_logging,
            commands::regen::get_regen_status,
            commands::regen::plan_rebuild,
            commands::regen::rebuild_output,
            commands::regen::cancel_rebuild,
            commands::regen::undo_rebuild,
            commands::regen::set_regen_output_mod,
            commands::regen::get_regen_settings,
            commands::regen::set_regen_settings,
            commands::vdata::get_vdata_status,
            commands::vdata::list_vdata,
            commands::vdata::search_vdata,
            commands::vdata::get_file_origins,
            commands::vdata::compare_origins,
            commands::vdata::get_texture_preview,
            commands::vdata::get_conflict_preview,
            commands::vdata::get_mesh_preview,
            commands::vdata::reveal_vdata_file,
            commands::dedup::get_dedup_status,
            commands::dedup::scan_duplicates,
            commands::dedup::cancel_dedup_scan,
            commands::dedup::get_dedup_plan,
            commands::dedup::get_dedup_group,
            commands::dedup::apply_dedup,
            commands::dedup::split_links,
            commands::dedup::check_links,
            commands::dedup::get_dedup_changes,
            commands::dedup::resolve_dedup_change,
            commands::dedup::set_dedup_settings,
            commands::tryon::plan_try_on,
            commands::tryon::start_try_on,
            commands::tryon::build_try_on_pandora,
            commands::tryon::try_on_launch,
            commands::tryon::get_try_on,
            commands::tryon::plan_keep_try_on,
            commands::tryon::keep_try_on,
            commands::tryon::discard_try_on,
            commands::tryon::list_try_on_history,
            commands::archives::list_archives,
            commands::archives::list_archive,
            commands::archives::search_archives,
            commands::archives::preview_archive_entry,
            commands::archives::check_archive,
            commands::archives::plan_extract,
            commands::archives::extract_archive,
            commands::archives::cancel_archive_task,
            commands::archives::pick_extract_folder,
            commands::archives::reveal_archive,
            commands::ini::list_ini_files,
            commands::ini::get_ini_file,
            commands::ini::search_ini,
            commands::ini::plan_ini_edits,
            commands::ini::save_ini_edits,
            commands::ini::undo_ini_edit,
            commands::ini::compare_ini_preset,
            commands::ini::open_ini_externally,
            commands::keymap::get_key_map,
            commands::keymap::plan_rebind,
            commands::keymap::rebind_key,
            commands::keymap::suggest_free_keys,
            commands::keymap::set_key_conflict_ignored,
            commands::keymap::confirm_possible_key,
            commands::ru_radar::get_ru_radar,
            commands::ru_radar::scan_ru_radar,
            commands::ru_radar::set_ru_radar_hidden,
            commands::ru_radar::plan_russian_menus,
            commands::ru_radar::make_russian_menus,
            commands::ru_radar::remove_russian_menus,
            commands::ru_radar::find_translations,
            commands::ru_radar::stop_translation_search,
            commands::ru_radar::plan_translation_install,
            commands::ru_radar::install_translation,
            commands::ru_radar::remove_translation,
            commands::ru_radar::plan_russian_names,
            commands::ru_radar::build_russian_names,
            commands::ru_radar::remove_russian_names,
            commands::loot_advice::get_loot_advice,
            commands::loot_advice::hide_loot_advice,
            commands::loot_advice::apply_loot_advice,
            commands::pair_patches::find_pair_patches,
            commands::worldmap::list_worlds,
            commands::worldmap::get_world_map,
            commands::worldmap::get_world_cell,
            commands::recipes::list_compare_sources,
            commands::recipes::compare_builds,
            commands::recipes::plan_recipe_export,
            commands::recipes::pick_recipe_save_path,
            commands::recipes::export_recipe,
            commands::recipes::cancel_recipe_export,
            commands::recipes::get_recipe_check,
            commands::recipes::check_recipe,
            commands::recipes::stop_recipe_check,
            commands::recipes::pick_recipe_file,
            commands::recipes::plan_recipe_install,
            commands::recipes::open_recipe_link,
            commands::recipes::install_recipe,
            commands::recipes::get_recipe_install,
            commands::recipes::resume_recipe_install,
            commands::recipes::stop_recipe_install,
            commands::recipes::open_recipe_fetch_page,
            commands::recipes::skip_recipe_fetch_file,
            commands::recipes::undo_recipe_install,
            commands::recipes::verify_recipe_install,
            commands::recipes::get_collection_info,
            commands::recipes::import_collection,
            commands::recipes::cancel_collection_import,
        ])
        .run(context)
        .expect("error while running tauri application");
}

/// Builds the main window of `tauri.conf.json` (`create: false` there) with its WebView2 data
/// (cache, local storage) in `<data dir>\webview` — next to the exe in `dxmod-data`, never in
/// `%LOCALAPPDATA%`. The config only takes data folders relative to `%LOCALAPPDATA%`, and with
/// none Tauri uses `%LOCALAPPDATA%\<identifier>` (`WEBVIEW2_USER_DATA_FOLDER` still wins).
fn main_window(app: &tauri::App, data_dir: &std::path::Path) -> tauri::Result<()> {
    let Some(config) = app.config().app.windows.iter().find(|w| w.label == "main").cloned() else {
        return Ok(());
    };
    let dir = data_dir.join("webview");
    let dir = std::path::absolute(&dir).unwrap_or(dir);
    // Window settings (theme, zoom, recipe drafts) of the old cache folder, once, before WebView2
    // opens the new one.
    webview_migrate::run_at_startup(&app.config().identifier, data_dir, &dir);
    tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?
        .data_directory(dir)
        .build()?;
    Ok(())
}
