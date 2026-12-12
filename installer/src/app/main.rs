//! `DXMod-Setup.exe`: the Tauri shell over the installer core (`dxmod_setup`). Checks the payload
//! and WebView2 before any window, opens the frameless window from `tauri.conf.json` with its
//! WebView2 cache outside the user's profile folders, wires the commands, and on exit cancels an
//! install in progress (rolled back) and starts the cleanup of the uninstaller and the cache.

// No console window behind the installer in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use tauri::{Manager, RunEvent, WebviewWindowBuilder};

use commands::SetupState;
use dxmod_setup::env::SetupEnv;
use dxmod_setup::{payload, setup, system, uninstall};

/// Shows the «no WebView2» message instead of the window (manual check of that message).
const SIMULATE_NO_WEBVIEW2_ENV: &str = "DXMOD_SETUP_SIMULATE_NO_WEBVIEW2";

/// The setup's window cache: `%TEMP%\DXMod-Setup-<pid>` (removed after exit), or
/// `<sandbox>\webview` in a sandbox run (kept for inspection).
fn webview_dir(env: &SetupEnv) -> (PathBuf, bool) {
    match &env.sandbox {
        Some(dir) => (dir.join("webview"), false),
        None => (std::env::temp_dir().join(format!("DXMod-Setup-{}", std::process::id())), true),
    }
}

fn main() {
    let own_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            system::error_box(&format!("Не удалось определить путь установщика: {e}"));
            return;
        }
    };
    // The payload first: a damaged download is told plainly, before any window.
    let payload = match payload::read_payload(&own_exe) {
        Ok(p) => p,
        Err(e) => {
            system::error_box(&e.message());
            return;
        }
    };
    if std::env::var_os(SIMULATE_NO_WEBVIEW2_ENV).is_some() || system::webview2_version().is_none() {
        system::tell_no_webview2();
        return;
    }
    let env = SetupEnv::for_process(own_exe);
    let (webview, temporary) = webview_dir(&env);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let title = setup::window_title(setup::removal_asked(&env.own_exe, &args, payload.is_some()));
    let state = SetupState::new(env, args, payload, temporary.then(|| webview.clone()));

    let built = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::setup_info,
            commands::setup_check_dir,
            commands::setup_pick_dir,
            commands::setup_install,
            commands::setup_cancel,
            commands::setup_launch,
            commands::setup_open_folder,
            commands::setup_uninstall,
        ])
        .setup(move |app| {
            let config = app
                .config()
                .app
                .windows
                .iter()
                .find(|w| w.label == "main")
                .cloned()
                .ok_or("no main window in tauri.conf.json")?;
            WebviewWindowBuilder::from_config(app.handle(), &config)?
                .data_directory(webview.clone())
                .title(title)
                .build()?;
            Ok(())
        })
        .build(tauri::generate_context!());
    let app = match built {
        Ok(app) => app,
        Err(e) => {
            system::error_box(&format!("Окно установщика не открылось: {e}"));
            return;
        }
    };
    app.run(|handle, event| match event {
        // Closing during an install: stop it, roll back, then leave.
        RunEvent::ExitRequested { api, .. } => {
            let state = handle.state::<SetupState>();
            if state.is_busy() {
                api.prevent_exit();
                state.cancel_all();
                let busy = state.busy_counter();
                let h = handle.clone();
                std::thread::spawn(move || {
                    while busy.load(Ordering::SeqCst) > 0 {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    h.exit(0);
                });
            }
        }
        RunEvent::Exit => {
            if let Some(script) = handle.state::<SetupState>().cleanup_script() {
                let _ = uninstall::spawn_cleanup(&script);
            }
        }
        _ => {}
    });
}
