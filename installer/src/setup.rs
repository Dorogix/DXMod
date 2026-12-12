//! What this run of the setup is: install, update or uninstall; which folder it proposes; what it
//! carries.
//!
//! * **uninstall** — the exe carries no payload, is named «Удалить DXMod.exe», or got
//!   `--uninstall`. The installed DXMod is the one next to the uninstaller (its `uninstall.json`),
//!   else the one in the registry.
//! * **update** — the registry has `Uninstall\DXMod` whose folder still holds DXMod
//!   (`uninstall.json` or `DXMod.exe`); the folder is that one, `dxmod-data` stays.
//! * **install** — otherwise (a stale entry whose folder is gone is overwritten by the install).

use std::path::{Path, PathBuf};

use crate::env::SetupEnv;
use crate::manifest;
use crate::model::{Installed, SetupInfo, SetupMode};
use crate::payload::{MAIN_EXE, Payload};
use crate::registry;
use crate::system::{self, DriveKind};
use crate::uninstall::is_uninstaller_name;

/// The argument that asks for removal.
pub const UNINSTALL_ARG: &str = "--uninstall";

/// The proposed folder: `D:\Program Files\DXMod` when D: is a fixed disk, else
/// `%LOCALAPPDATA%\Programs\DXMod`.
pub fn default_dir_for(d_is_fixed: bool, local_app_data: Option<PathBuf>) -> String {
    if d_is_fixed {
        return r"D:\Program Files\DXMod".into();
    }
    let base = local_app_data
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"));
    base.join("Programs").join("DXMod").to_string_lossy().into_owned()
}

/// [`default_dir_for`] on this computer. A D: that is the system drive counts as no D: (its
/// Program Files needs administrator rights).
pub fn default_dir() -> String {
    default_dir_for(
        system::drive_kind('D') == DriveKind::Fixed && system::system_drive() != 'D',
        doryx_core::platform::local_app_data_dir(),
    )
}

/// The mode, from what the exe is and what is installed.
pub fn decide_mode(removal_asked: bool, installed: Option<&Installed>) -> SetupMode {
    if removal_asked {
        SetupMode::Uninstall
    } else if installed.is_some() {
        SetupMode::Update
    } else {
        SetupMode::Install
    }
}

/// The window title: «Удаление DXMod» when removing, «Установка DXMod» otherwise (install,
/// update). The same mode as [`info`]: removal is asked exactly when it reports `Uninstall`.
pub fn window_title(removal_asked: bool) -> &'static str {
    if removal_asked { "Удаление DXMod" } else { "Установка DXMod" }
}

/// Removal is asked: no payload, the uninstaller's name, or `--uninstall`.
pub fn removal_asked(own_exe: &Path, args: &[String], has_payload: bool) -> bool {
    !has_payload || is_uninstaller_name(own_exe) || args.iter().any(|a| a.eq_ignore_ascii_case(UNINSTALL_ARG))
}

/// A folder that holds a DXMod install: (folder, version).
fn installed_in(dir: &Path, registry_version: Option<&str>) -> Option<Installed> {
    if let Ok(m) = manifest::read(dir) {
        return Some(Installed { dir: dir.to_string_lossy().into_owned(), version: m.version });
    }
    dir.join(MAIN_EXE).is_file().then(|| Installed {
        dir: dir.to_string_lossy().into_owned(),
        version: registry_version.unwrap_or_default().to_string(),
    })
}

/// The installed DXMod: for removal, the uninstaller's own folder first; then the registry.
pub fn find_installed(env: &SetupEnv, removal: bool) -> Option<Installed> {
    if removal
        && let Some(own_dir) = env.own_exe.parent()
        && let Some(found) = manifest::read(own_dir)
            .ok()
            .map(|m| Installed { dir: own_dir.to_string_lossy().into_owned(), version: m.version })
    {
        return Some(found);
    }
    let (dir, version) = registry::read_installed(env)?;
    installed_in(Path::new(&dir), Some(&version))
}

/// `setup_info`.
pub fn info(env: &SetupEnv, args: &[String], payload: Option<&Payload>) -> SetupInfo {
    let sandbox = env.sandbox.as_ref().map(|d| d.to_string_lossy().into_owned());
    let removal = removal_asked(&env.own_exe, args, payload.is_some());
    let installed = find_installed(env, removal);
    let mode = decide_mode(removal, installed.as_ref());
    match (mode, payload) {
        (SetupMode::Uninstall, _) | (_, None) => {
            let (files, bytes) = installed
                .as_ref()
                .and_then(|i| {
                    let dir = Path::new(&i.dir);
                    let m = manifest::read(dir).ok()?;
                    let files = m.safe_files();
                    let bytes = files.iter().filter_map(|f| std::fs::metadata(dir.join(f)).ok()).map(|m| m.len()).sum();
                    Some((files.len() as u64, bytes))
                })
                .unwrap_or((0, 0));
            SetupInfo {
                mode: SetupMode::Uninstall,
                version: installed.as_ref().map(|i| i.version.clone()).unwrap_or_default(),
                default_dir: installed.as_ref().map(|i| i.dir.clone()).unwrap_or_else(default_dir),
                installed,
                payload_bytes: bytes,
                files,
                sandbox,
            }
        }
        (mode, Some(p)) => SetupInfo {
            mode,
            version: p.version.clone(),
            default_dir: match (&installed, mode) {
                (Some(i), SetupMode::Update) => i.dir.clone(),
                _ => default_dir(),
            },
            installed,
            payload_bytes: p.unpacked_bytes(),
            files: p.file_count(),
            sandbox,
        },
    }
}
