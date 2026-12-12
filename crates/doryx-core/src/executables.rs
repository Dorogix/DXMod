//! `[customExecutables]` from `ModOrganizer.ini` (`executableslist.cpp`).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::paths::resolve_relative;
use crate::qsettings::{IniValue, QSettings, lookup};

/// One entry of MO2's executables list.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Executable {
    /// Display title (also the key for profile `custom_overwrites` / `forced_libraries`).
    pub title: String,
    /// `binary` exactly as stored (after QSettings unescaping).
    pub binary_raw: String,
    /// `binary` resolved against the instance folder (MO2's working directory).
    pub binary: PathBuf,
    /// Whether `binary` exists. Stale absolute paths from older installs are common.
    pub binary_exists: bool,
    /// The binary lives under the mods folder, so it only exists inside the VFS and
    /// needs a hooked helper to start (MO2's `adjustForVirtualized`).
    pub binary_in_mods: bool,
    /// Command-line arguments (QSettings unescaped, e.g. `"-sse"` with its quotes).
    pub arguments: String,
    /// `workingDirectory` exactly as stored.
    pub working_directory_raw: String,
    /// Resolved working directory; `None` means "the binary's folder".
    pub working_directory: Option<PathBuf>,
    /// Steam app id override for this executable.
    pub steam_app_id: Option<String>,
    /// Shown in the toolbar.
    pub toolbar: bool,
    /// Use the application's own icon.
    pub own_icon: bool,
    /// Hidden from the executables list.
    pub hide: bool,
    /// Minimize MO2 to the tray while running.
    pub minimize_to_system_tray: bool,
}

/// Reads the executables array. Entries without a title or binary are skipped.
pub fn read_executables(ini: &QSettings, instance_dir: &Path, mods_dir: &Path) -> Vec<Executable> {
    let mods_folded = crate::text::fold_case(&mods_dir.to_string_lossy()).into_owned();
    ini.read_array("customExecutables")
        .into_iter()
        .filter_map(|item| {
            let get = |k: &str| {
                lookup(&item, k)
                    .map(IniValue::to_string_lossy)
                    .unwrap_or_default()
            };
            let flag = |k: &str| lookup(&item, k).is_some_and(IniValue::to_bool);
            let title = get("title");
            let binary_raw = get("binary");
            if title.is_empty() && binary_raw.is_empty() {
                return None;
            }
            let binary = resolve_relative(instance_dir, &binary_raw);
            let working_directory_raw = get("workingDirectory");
            let working_directory = (!working_directory_raw.trim().is_empty())
                .then(|| resolve_relative(instance_dir, &working_directory_raw));
            let steam = get("steamAppID");
            let binary_in_mods = crate::text::fold_case(&binary.to_string_lossy())
                .starts_with(&format!("{}{}", mods_folded, std::path::MAIN_SEPARATOR));
            Some(Executable {
                binary_exists: binary.is_file(),
                binary_in_mods,
                title,
                binary_raw,
                binary,
                arguments: get("arguments"),
                working_directory_raw,
                working_directory,
                steam_app_id: (!steam.trim().is_empty()).then(|| steam.trim().to_string()),
                toolbar: flag("toolbar"),
                own_icon: flag("ownicon"),
                hide: flag("hide"),
                minimize_to_system_tray: flag("minimizeToSystemTray"),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mo2_executables() {
        let ini = QSettings::parse(
            br#"[customExecutables]
size=3
1\arguments=
1\binary=./Stock Game/skse64_loader.exe
1\hide=false
1\ownicon=true
1\steamAppID=
1\title=Skyrim TrueAE
1\toolbar=false
1\workingDirectory=
2\binary=./mods/BodySlide/BodySlide.exe
2\title=BodySlide x64
2\workingDirectory=.\\tools\\Mopy
3\arguments=\"-sse\"
3\binary=E:/Games/SkyrimSE.exe
3\title=Old
3\steamAppID=1946180
3\hide=true
"#,
        );
        let dir = Path::new(r"D:\Inst");
        let exes = read_executables(&ini, dir, &dir.join("mods"));
        assert_eq!(exes.len(), 3);
        assert_eq!(
            exes[0].binary,
            PathBuf::from(r"D:\Inst\Stock Game\skse64_loader.exe")
        );
        assert!(exes[0].own_icon && !exes[0].hide);
        assert_eq!(exes[0].working_directory, None);
        assert!(exes[1].binary_in_mods);
        assert_eq!(
            exes[1].working_directory,
            Some(PathBuf::from(r"D:\Inst\tools\Mopy"))
        );
        assert_eq!(exes[2].arguments, "\"-sse\"");
        assert_eq!(exes[2].binary, PathBuf::from(r"E:\Games\SkyrimSE.exe"));
        assert_eq!(exes[2].steam_app_id.as_deref(), Some("1946180"));
        assert!(exes[2].hide && !exes[2].binary_in_mods);
    }
}
