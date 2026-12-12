//! An MO2 instance: `ModOrganizer.ini`, its folders, settings, executables and game.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::executables::{Executable, read_executables};
use crate::game::GameInfo;
use crate::paths::{absolute, resolve_relative};
use crate::qsettings::{IniValue, QSettings};
use crate::text::{eq_fold, fold_case};
use crate::{Error, Result, fsutil, platform};

/// Name of MO2's instance configuration file.
pub const INI_NAME: &str = "ModOrganizer.ini";

/// The instance folders after `%BASE_DIR%` substitution (`PathSettings`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstancePaths {
    /// `[Settings] base_directory`, default: the folder of `ModOrganizer.ini`.
    pub base: PathBuf,
    /// `mod_directory`, default `%BASE_DIR%/mods`.
    pub mods: PathBuf,
    /// `download_directory`, default `%BASE_DIR%/downloads`.
    pub downloads: PathBuf,
    /// `overwrite_directory`, default `%BASE_DIR%/overwrite`.
    pub overwrite: PathBuf,
    /// `profiles_directory`, default `%BASE_DIR%/profiles`.
    pub profiles: PathBuf,
    /// `cache_directory`, default `%BASE_DIR%/webcache`.
    pub cache: PathBuf,
}

/// The `[Settings]` keys DORYX uses (defaults as in MO2's `settings.cpp`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceSettings {
    /// Executables never hooked by the VFS (`executable_blacklist`, `;`-separated).
    pub executable_blacklist: Vec<String>,
    /// File suffixes the VFS skips (`skip_file_suffixes`, default `.mohidden`).
    pub skip_file_suffixes: Vec<String>,
    /// Directory names the VFS skips (`skip_directories`, default `.git`).
    pub skip_directories: Vec<String>,
    /// New profiles get local INIs (`profile_local_inis`, default true).
    pub profile_local_inis: bool,
    /// New profiles get local saves (`profile_local_saves`, default false).
    pub profile_local_saves: bool,
    /// New profiles get archive invalidation (`profile_archive_invalidation`).
    pub profile_archive_invalidation: bool,
    /// MO2 log level, 0 = debug .. 3 = error (default 1).
    pub log_level: i64,
    /// usvfs crash dump type, 0 = none, 1 = mini, 2 = data, 3 = full (default 1).
    pub crash_dumps_type: i64,
    /// Maximum number of kept crash dumps (default 5).
    pub crash_dumps_max: i64,
    /// Delay injected into every hooked process, in seconds (`spawn_delay`).
    pub spawn_delay: i64,
    /// Lock the UI while a program runs (default true).
    pub lock_gui: bool,
    /// Primary plugins are always enabled and first (default true).
    pub force_enable_core_files: bool,
    /// Include BSA contents in conflicts and read `archives.txt` (default false).
    pub archive_parsing_experimental: bool,
    /// Show unmanaged plugins from the game's Data folder as mods (default true).
    pub display_foreign: bool,
    /// Steam app id override (`app_id`).
    pub app_id: Option<String>,
    /// UI language code (`language`).
    pub language: Option<String>,
}

impl InstanceSettings {
    fn read(ini: &QSettings) -> InstanceSettings {
        let get = |k: &str| ini.get_in("Settings", k);
        let bool_or = |k: &str, d: bool| get(k).map_or(d, IniValue::to_bool);
        let int_or = |k: &str, d: i64| get(k).and_then(IniValue::to_int).unwrap_or(d);
        let opt_str = |k: &str| {
            get(k)
                .map(IniValue::to_string_lossy)
                .filter(|s| !s.trim().is_empty())
        };
        let list_or = |k: &str, d: &[&str]| match get(k) {
            Some(v) => v
                .to_list()
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            None => d.iter().map(|s| s.to_string()).collect(),
        };
        let blacklist = get("executable_blacklist")
            .map(IniValue::to_string_lossy)
            .unwrap_or_else(|| {
                "Chrome.exe;Firefox.exe;TSVNCache.exe;TGitCache.exe;Steam.exe;GameOverlayUI.exe;\
                 Discord.exe;GalaxyClient.exe;Spotify.exe;Brave.exe"
                    .to_string()
            });
        InstanceSettings {
            executable_blacklist: blacklist
                .split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
            skip_file_suffixes: list_or("skip_file_suffixes", &[".mohidden"]),
            skip_directories: list_or("skip_directories", &[".git"]),
            profile_local_inis: bool_or("profile_local_inis", true),
            profile_local_saves: bool_or("profile_local_saves", false),
            profile_archive_invalidation: bool_or("profile_archive_invalidation", false),
            log_level: int_or("log_level", 1),
            crash_dumps_type: int_or("crash_dumps_type", 1),
            crash_dumps_max: int_or("crash_dumps_max", 5),
            spawn_delay: int_or("spawn_delay", 0),
            lock_gui: bool_or("lock_gui", true),
            force_enable_core_files: bool_or("force_enable_core_files", true),
            archive_parsing_experimental: bool_or("archive_parsing_experimental", false),
            display_foreign: bool_or("display_foreign", true),
            app_id: opt_str("app_id"),
            language: opt_str("language"),
        }
    }
}

/// An opened MO2 instance. Opening only reads files; nothing is written.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    /// Full path of `ModOrganizer.ini`.
    pub ini_path: PathBuf,
    /// Instance data folder (the folder of `ModOrganizer.ini`).
    pub dir: PathBuf,
    /// `ModOrganizer.exe` sits next to the ini (portable instance).
    pub portable: bool,
    /// `portable.txt` exists (MO2 then refuses to switch instances).
    pub portable_txt: bool,
    /// The instance lives under `%LOCALAPPDATA%\ModOrganizer` (global instance).
    pub global: bool,
    /// `[General] version`: the MO2 version that last wrote the ini.
    pub mo2_version: Option<String>,
    /// `[General] selected_profile`.
    pub selected_profile: Option<String>,
    /// The managed game.
    pub game: GameInfo,
    /// Resolved instance folders.
    pub paths: InstancePaths,
    /// Relevant `[Settings]` values.
    pub settings: InstanceSettings,
    /// `[customExecutables]`.
    pub executables: Vec<Executable>,
    #[serde(skip)]
    ini: QSettings,
}

impl Instance {
    /// Opens an instance from its folder or from the path of its `ModOrganizer.ini`.
    pub fn open(path: impl AsRef<Path>) -> Result<Instance> {
        let path = absolute(path.as_ref());
        let ini_path = if path.is_dir() {
            path.join(INI_NAME)
        } else {
            path
        };
        if !ini_path.is_file() {
            return Err(Error::IniNotFound(ini_path));
        }
        let ini = QSettings::parse(&fsutil::read(&ini_path)?);
        let dir = ini_path.parent().map(Path::to_path_buf).unwrap_or_default();

        let paths = resolve_paths(&ini, &dir);
        let game_path = ini
            .get("gamePath")
            .map(IniValue::to_string_lossy)
            .filter(|s| !s.trim().is_empty())
            .map(|s| resolve_relative(&dir, &s))
            .ok_or(Error::NoGamePath)?;
        let game = GameInfo::detect(
            ini.string("gameName").filter(|s| !s.is_empty()),
            game_path,
            ini.string("game_edition").filter(|s| !s.is_empty()),
        );
        let settings = InstanceSettings::read(&ini);
        let executables = read_executables(&ini, &dir, &paths.mods);
        let global = platform::local_app_data_dir().is_some_and(|lad| {
            let root = fold_case(&lad.join("ModOrganizer").to_string_lossy()).into_owned();
            fold_case(&dir.to_string_lossy()).starts_with(&root)
        });

        Ok(Instance {
            portable: dir.join("ModOrganizer.exe").is_file(),
            portable_txt: dir.join("portable.txt").is_file(),
            global,
            mo2_version: ini.string("version").filter(|s| !s.is_empty()),
            selected_profile: ini.string("selected_profile").filter(|s| !s.is_empty()),
            ini_path,
            dir,
            game,
            paths,
            settings,
            executables,
            ini,
        })
    }

    /// The parsed `ModOrganizer.ini`, for keys not exposed as fields
    /// (e.g. `[Plugins] RootBuilder\...`).
    pub fn ini(&self) -> &QSettings {
        &self.ini
    }

    /// Names of all profile folders, sorted case-insensitively.
    pub fn profile_names(&self) -> Result<Vec<String>> {
        let rd = std::fs::read_dir(&self.paths.profiles)
            .map_err(|e| Error::io(&self.paths.profiles, e))?;
        let mut names: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort_by(|a, b| crate::text::cmp_fold(a, b));
        Ok(names)
    }

    /// Folder of the named profile (not checked for existence).
    pub fn profile_dir(&self, name: &str) -> PathBuf {
        self.paths.profiles.join(name)
    }

    /// Resolves the profile to load: `name`, else the selected profile if its folder
    /// exists, else the first profile on disk.
    pub fn resolve_profile_name(&self, name: Option<&str>) -> Result<String> {
        if let Some(n) = name {
            return if self.profile_dir(n).is_dir() {
                Ok(n.to_string())
            } else {
                Err(Error::ProfileNotFound(n.to_string()))
            };
        }
        if let Some(sel) = &self.selected_profile
            && self.profile_dir(sel).is_dir()
        {
            return Ok(sel.clone());
        }
        self.profile_names()?
            .into_iter()
            .next()
            .ok_or(Error::NoProfile)
    }

    /// Process id of a running `ModOrganizer.exe` that belongs to this instance, if
    /// any. A portable instance matches an MO2 started from the instance folder. A
    /// global instance cannot be told apart from other global instances, so any
    /// running MO2 counts. An MO2 whose image path cannot be read (e.g. elevated)
    /// also counts, to stay on the safe side.
    pub fn mo2_process(&self) -> Result<Option<u32>> {
        let dir = fold_case(&self.dir.to_string_lossy()).into_owned();
        for p in platform::find_processes("ModOrganizer.exe")? {
            let matches = match &p.image {
                // Unknown image: counts (safe side), except in tests of other crates.
                None => cfg!(not(feature = "test-hooks")),
                Some(img) => {
                    self.global
                        || img
                            .parent()
                            .is_some_and(|parent| fold_case(&parent.to_string_lossy()) == dir)
                }
            };
            if matches {
                return Ok(Some(p.pid));
            }
        }
        Ok(None)
    }

    /// Whether a Mod Organizer process for this instance is running.
    pub fn mo2_running(&self) -> Result<bool> {
        Ok(self.mo2_process()?.is_some())
    }

    /// Fails with [`Error::Mo2Running`] when Mod Organizer runs for this instance.
    pub fn ensure_mo2_not_running(&self) -> Result<()> {
        match self.mo2_process()? {
            Some(pid) => Err(Error::Mo2Running { pid }),
            None => Ok(()),
        }
    }

    /// Atomically replaces `file_name` inside the profile folder with `data`, after
    /// checking that Mod Organizer is not running for this instance.
    pub fn write_profile_file(&self, profile: &str, file_name: &str, data: &[u8]) -> Result<()> {
        let dir = self.profile_dir(profile);
        if !dir.is_dir() {
            return Err(Error::ProfileNotFound(profile.to_string()));
        }
        self.ensure_mo2_not_running()?;
        fsutil::atomic_write(&dir.join(file_name), data)
    }

    /// Whether `name` (a mod folder name) is the overwrite pseudo-mod.
    pub fn is_overwrite_name(name: &str) -> bool {
        eq_fold(name, "overwrite")
    }
}

fn resolve_paths(ini: &QSettings, dir: &Path) -> InstancePaths {
    let base = ini
        .get_in("Settings", "base_directory")
        .map(IniValue::to_string_lossy)
        .filter(|s| !s.trim().is_empty())
        .map(|s| resolve_relative(dir, &s))
        .unwrap_or_else(|| dir.to_path_buf());
    let base_str = base.to_string_lossy().into_owned();
    let configurable = |key: &str, default: &str| -> PathBuf {
        let raw = ini
            .get_in("Settings", key)
            .map(IniValue::to_string_lossy)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("%BASE_DIR%/{default}"));
        resolve_relative(dir, &raw.replace("%BASE_DIR%", &base_str))
    };
    InstancePaths {
        mods: configurable("mod_directory", "mods"),
        downloads: configurable("download_directory", "downloads"),
        overwrite: configurable("overwrite_directory", "overwrite"),
        profiles: configurable("profiles_directory", "profiles"),
        cache: configurable("cache_directory", "webcache"),
        base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::testutil::TempDir;

    pub(crate) const SAMPLE_INI: &str = r#"[General]
gameName=Skyrim Special Edition
selected_profile=@ByteArray(Default)
gamePath=@ByteArray(GAMEPATH)
version=2.5.2
game_edition=Steam

[customExecutables]
size=1
1\arguments=
1\binary=./Stock Game/skse64_loader.exe
1\title=SKSE
1\workingDirectory=

[Settings]
mod_directory=%BASE_DIR%/my mods
executable_blacklist="Chrome.exe;Steam.exe"
skip_file_suffixes=.mohidden, .bak
profile_local_saves=true
"#;

    #[test]
    fn opens_synthetic_instance() {
        let t = TempDir::new("instance");
        let game = t.mkdir("Stock Game");
        let game_escaped = game.to_string_lossy().replace('\\', "\\\\");
        t.write(INI_NAME, SAMPLE_INI.replace("GAMEPATH", &game_escaped));
        t.write("portable.txt", "");
        t.write("Stock Game/SkyrimSE.exe", "");
        t.mkdir("profiles/Default");
        t.mkdir("profiles/Other");

        let inst = Instance::open(t.path()).unwrap();
        assert_eq!(inst.dir, t.path());
        assert!(inst.portable_txt && !inst.portable && !inst.global);
        assert_eq!(inst.selected_profile.as_deref(), Some("Default"));
        assert_eq!(inst.game.path, game);
        assert!(inst.game.exe_exists);
        assert_eq!(inst.paths.mods, t.path().join("my mods"));
        assert_eq!(inst.paths.overwrite, t.path().join("overwrite"));
        assert_eq!(
            inst.settings.executable_blacklist,
            ["Chrome.exe", "Steam.exe"]
        );
        assert_eq!(inst.settings.skip_file_suffixes, [".mohidden", ".bak"]);
        assert_eq!(inst.settings.skip_directories, [".git"]);
        assert!(inst.settings.profile_local_saves && inst.settings.force_enable_core_files);
        assert_eq!(
            inst.executables[0].binary,
            t.path().join("Stock Game").join("skse64_loader.exe")
        );
        assert!(!inst.executables[0].binary_exists);
        assert_eq!(inst.profile_names().unwrap(), ["Default", "Other"]);
        assert_eq!(inst.resolve_profile_name(None).unwrap(), "Default");
        assert!(matches!(
            inst.resolve_profile_name(Some("Nope")),
            Err(Error::ProfileNotFound(_))
        ));
        assert!(!inst.mo2_running().unwrap());

        // ini path works too, and the instance is serializable for the UI.
        let again = Instance::open(t.path().join(INI_NAME)).unwrap();
        let json = serde_json::to_string(&again).unwrap();
        assert!(json.contains("\"selectedProfile\":\"Default\""));
    }

    #[test]
    fn missing_ini_is_an_error() {
        let t = TempDir::new("noini");
        assert!(matches!(
            Instance::open(t.path()),
            Err(Error::IniNotFound(_))
        ));
    }
}
