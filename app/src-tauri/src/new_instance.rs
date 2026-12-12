//! MO2 parity, part 3, stage 4: «Новая сборка» — a build from scratch without MO2
//! (`docs\notes\mo2-parity-part3-stage4.md`), in MO2 2.5's portable layout on the chosen drive:
//! `<folder>\ModOrganizer.ini`, `downloads`, `mods`, `profiles\<profile>`, `overwrite` and an
//! empty `portable.txt`. Nothing goes to `%LOCALAPPDATA%` (no MO2 «global» instance): only the
//! folder the owner chose is written.
//!
//! - **Games** ([`find_installs`], `findGameInstalls`): MO2's search of the game plugin
//!   (`gameskyrimse.cpp` `identifyGamePath`) — HKLM `Bethesda Softworks\Skyrim Special Edition`
//!   `Installed Path` and GOG `1162721350` / `1711230643` `path`, each with and without
//!   `WOW6432Node`; Epic's manifests (`AppName` of SE / AE → `InstallLocation`) — then every Steam
//!   library of `libraryfolders.vdf` (`steamapps\common\Skyrim Special Edition`) and last the open
//!   build's game. Only folders with `SkyrimSE.exe`, each once (ignoring case); the store by files
//!   as MO2's `checkVariants` (`Galaxy64.dll` → GOG, `EOSSDK-Win64-Shipping.dll` → Epic, else
//!   Steam). Read-only. Everything that touches the machine goes through [`GameSources`].
//! - **Folder** ([`suggest`], `suggestInstanceFolder`): `<drive>\DXMod Сборки\<name>` — the name
//!   without `< > : " / \ | ? *`, control characters and a final dot or space; the drive of the
//!   open build's game, else of the first game found; when that is the system drive, the first
//!   other fixed drive (the system drive only when there is none). A folder taken by something
//!   gets « (2)», « (3)»… Nothing is created.
//! - **Check** ([`inspect`], `checkNewInstance`): refusals (an empty or long name, no
//!   `SkyrimSE.exe`, not a full path, bad characters or names in it, no such drive, a folder that
//!   is a file or not empty — told apart when it only holds what an interrupted creation leaves —,
//!   the folder inside the game folder or the game inside it, a bad profile
//!   name — by `createProfile`'s rules) and warnings (Program Files, under 10 ГБ free, another drive
//!   than the game, the system drive — advising another one when this PC has another fixed drive —, a game folder inside
//!   another MO2 build — its «Stock Game», which both builds would then change).
//! - **Create** ([`Core::create_instance`]): checked again; refused like `openInstance` while the
//!   game or a tool started from DXMod runs, a restore runs or an extraction waits. All or nothing:
//!   the folders and files are made in the order of MO2's `CreateInstanceDialog::finish` (folders
//!   first) and `ModOrganizer.ini` comes last (a rename that never replaces), so a power cut never
//!   leaves a half instance; on an error everything this call made goes again and nothing else —
//!   the build folder and the parent folders it made only when they are empty then (an empty folder
//!   of the owner stays; what someone else put there meanwhile stays, with its folders). Then the
//!   build is opened like `openInstance` and gets its DXMod name (`setBuildName`).
//!
//! `ModOrganizer.ini` ([`ini_bytes`]) is what MO2 2.5 writes (Qt 6 `QSettings`: CRLF, sections and
//! keys in the order they are set, no BOM): `[General]` `gameName`, `gamePath=@ByteArray(<native
//! path>)`, `game_edition` (`Steam` / `GOG` / `Epic Games`) as `CreateInstanceDialog::finish`, then
//! `selected_profile=@ByteArray(<profile>)` as MO2's `Instance::updateIni` adds it on the first
//! start; `[Settings]` `profile_local_inis`, `profile_local_saves`, `profile_archive_invalidation`;
//! `[customExecutables]` with the game plugin's programs in its order and with its values
//! (`ExecutablesList::store`: SKSE, Skyrim Special Edition, … Launcher, Creation Kit with Steam app
//! id 1946180; binary and folder with `/`, `ownicon=true`) — so DXMod's «Играть» works before MO2
//! ever opened the build, and MO2 keeps them (`addFromPlugin` skips existing titles). Unlike MO2,
//! «SKSE» (`<game>/skse64_loader.exe`) is always there and first, its file there or not: the
//! starter pack installs SKSE as a mod with `Root`, where DXMod's launch finds the loader, so
//! «Играть» (the first SKSE / SkyrimSE entry) is SKSE as soon as it is installed and `missing`
//! until then; the other programs only when their file is in the game folder. No
//! `version` / `first_start`: MO2 then asks its usual first-start questions, as for an instance it
//! made itself. The profile is `createProfile`'s empty profile ([`crate::profiles::build`]): a
//! `modlist.txt` with MO2's header only, `settings.ini` with the three flags, own INIs (copies of My
//! Games', else `Skyrim_Default.ini`, else empty) and `saves` when asked; then `plugins.txt` /
//! `loadorder.txt` / `lockedorder.txt` with the game's plugins and Creation Club (`Skyrim.ccc`) by
//! DXMod's own list writer (`Instance::write_plugin_list`).

use std::fs;
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use doryx_core::text::fold_case;
use doryx_core::{GameInfo, GameVariant, Instance, PluginList};
use doryx_install::archive::ini::escape_value;

use crate::api::{GameInstall, InstanceSummary, NewInstanceCheck, NewInstanceOptions};
use crate::error::{AppError, AppResult};
use crate::mo2ini::{ExeEntry, Mo2Ini, bytearray_value, entry_set};
use crate::settings::BuildName;
use crate::state::{Core, lock};

/// The game's executable: a game folder has it.
pub const GAME_EXE: &str = "SkyrimSE.exe";
/// MO2's game name (`GameSkyrimSE::gameName`).
pub const GAME_NAME: &str = "Skyrim Special Edition";
/// The folder new builds are suggested in, on the chosen drive.
pub const SUGGEST_DIR: &str = "DXMod Сборки";
/// The folder name of a name with nothing usable in it.
pub const DEFAULT_NAME: &str = "Новая сборка";
/// Under this much free space the check warns.
pub const MIN_FREE: u64 = 10 << 30;
/// Task of `createInstance` in `tasks`.
pub const TASK_CREATE: &str = "instance-create";
/// The instance's MO2 file.
pub const MO2_INI: &str = "ModOrganizer.ini";
/// MO2's lock file of a portable instance (empty).
pub const PORTABLE_TXT: &str = "portable.txt";
/// The instance's folders, in `CreateInstanceDialog::finish`'s order.
pub const INSTANCE_DIRS: [&str; 4] = ["downloads", "mods", "profiles", "overwrite"];
/// The ini the plugin lists are written from before `ModOrganizer.ini` exists (removed again).
const TMP_INI: &str = "ModOrganizer.dxmod-new.ini";

/// The script extender's program title: always the build's first program (see the module docs).
pub const SKSE_TITLE: &str = "SKSE";

/// MO2's own programs of the game folder (`GameSkyrimSE::executables()` without LOOT, which is not
/// in the game folder): title, file, Steam app id.
pub const PROGRAMS: [(&str, &str, &str); 4] = [
    (SKSE_TITLE, "skse64_loader.exe", ""),
    ("Skyrim Special Edition", GAME_EXE, ""),
    ("Skyrim Special Edition Launcher", "SkyrimSELauncher.exe", ""),
    ("Creation Kit", "CreationKit.exe", "1946180"),
];

const BETHESDA_KEYS: [&str; 2] = [
    r"SOFTWARE\WOW6432Node\Bethesda Softworks\Skyrim Special Edition",
    r"SOFTWARE\Bethesda Softworks\Skyrim Special Edition",
];
const GOG_KEYS: [&str; 4] = [
    r"SOFTWARE\WOW6432Node\GOG.com\Games\1162721350",
    r"SOFTWARE\WOW6432Node\GOG.com\Games\1711230643",
    r"SOFTWARE\GOG.com\Games\1162721350",
    r"SOFTWARE\GOG.com\Games\1711230643",
];
/// Epic's `AppName` of Skyrim SE and of its AE update.
pub const EPIC_APPS: [&str; 2] = ["ac82db5035584c7f8a2c548d98c86b2c", "5d600e4f59974aeba0259c7734134e27"];
/// The game inside a Steam library.
pub const STEAM_COMMON: &str = r"steamapps\common\Skyrim Special Edition";

pub const NO_NAME: &str = "Введите название сборки";
pub const NO_GAME: &str = "В этой папке нет SkyrimSE.exe — выберите папку игры";
pub const NOT_FULL: &str = "Укажите полный путь к папке сборки, например D:\\DXMod Сборки\\Моя сборка";
pub const BAD_CHARS: &str = "В пути к папке сборки есть недопустимые символы: < > : \" | ? *";
pub const BAD_END: &str = "Имена папок в пути не могут заканчиваться точкой или пробелом";
pub const NOT_EMPTY: &str = "Папка не пуста — выберите пустую или новую папку, DXMod ничего не перезаписывает";
pub const HALF_MADE: &str = "В папке осталась недоделанная новая сборка (создание прервалось, например при отключении света) — \
                             удалите эту папку или выберите другую";
pub const IS_FILE: &str = "По этому пути лежит файл, а не папка — выберите другую папку";
pub const IN_GAME: &str = "Папка сборки внутри папки игры — так нельзя, выберите другую";
pub const GAME_INSIDE: &str = "Папка игры внутри папки сборки — так нельзя, выберите другую";
pub const PROGRAM_FILES: &str = "Папка в Program Files: Windows может мешать записи. Лучше выбрать папку вне Program Files";
pub const OTHER_DRIVE: &str = "Сборка на другом диске, чем игра, — это работает, но запуск может быть чуть медленнее";

/// The refusal of a name longer than [`BuildName::TITLE_MAX`].
pub fn long_name_text() -> String {
    format!("Название длиннее {} символов", BuildName::TITLE_MAX)
}

fn device_text(name: &str) -> String {
    format!("В пути есть имя «{name}», занятое Windows — выберите другое")
}

fn no_drive_text(drive: &str) -> String {
    format!("Диска {drive} нет на этом компьютере")
}

fn unreadable_text(e: &io::Error) -> String {
    format!("Папка недоступна: {e}")
}

/// The warning of little free space.
pub fn low_space_text(free: u64) -> String {
    format!("На диске свободно {} — для сборки с модами лучше хотя бы 10 ГБ", crate::nexus::size_text(free))
}

/// The warning of a game folder inside another MO2 build (its «Stock Game»).
pub fn game_in_build_text(build: &Path) -> String {
    format!(
        "Эта игра — копия внутри сборки MO2 ({}): обе сборки будут работать с одной папкой игры. Лучше выбрать игру \
         из Steam, GOG или Epic",
        build.display()
    )
}

/// The MO2 build a game folder is inside (a parent folder with `ModOrganizer.ini`).
fn build_around(game: &Path) -> Option<PathBuf> {
    game.ancestors().skip(1).find(|a| a.join(MO2_INI).is_file()).map(Path::to_path_buf)
}

/// The warning of a build on the system drive; the advice to take another drive only when this PC
/// has another fixed drive.
pub fn system_drive_text(drive: &Path, other_drive: bool) -> String {
    format!(
        "Сборка на системном диске {} — моды займут много места{}",
        drive.display().to_string().trim_end_matches('\\'),
        if other_drive { ", лучше выбрать другой диск" } else { "" }
    )
}

// ------------------------------------------------------------------------------ the machine

/// The machine, as far as «Новая сборка» needs it (read-only). Tests use their own.
pub(crate) trait GameSources {
    /// A string value of `HKEY_LOCAL_MACHINE\<key>` (`None`: no key, no value, or blank).
    fn hklm_string(&self, key: &str, value: &str) -> Option<String>;
    /// Steam's own folders (`HKCU\Software\Valve\Steam` `SteamPath`, HKLM `InstallPath`).
    fn steam_roots(&self) -> Vec<PathBuf>;
    /// Where Epic's `*.item` manifests may be (HKLM `AppDataPath` + `Manifests`, then
    /// `%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests`).
    fn epic_manifest_dirs(&self) -> Vec<PathBuf>;
    /// Roots of the fixed drives (`C:\`, `D:\`…), in letter order.
    fn fixed_drives(&self) -> Vec<PathBuf>;
    /// The system drive's root (`C:\`).
    fn system_drive(&self) -> PathBuf;
    /// Folders that count as Program Files.
    fn program_files(&self) -> Vec<PathBuf>;
    /// Free bytes on the volume of `path` (the nearest existing folder).
    fn free_bytes(&self, path: &Path) -> Option<u64>;
}

/// The real machine (never used by tests, see [`with_sources`]).
#[cfg_attr(test, allow(dead_code))]
pub(crate) struct RealSources;

impl GameSources for RealSources {
    fn hklm_string(&self, key: &str, value: &str) -> Option<String> {
        use winreg::RegKey;
        use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(key, KEY_READ)
            .ok()?
            .get_value::<String, _>(value)
            .ok()
            .filter(|s| !s.trim().is_empty())
    }

    fn steam_roots(&self) -> Vec<PathBuf> {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
        let mut out = Vec::new();
        if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Software\Valve\Steam", KEY_READ)
            && let Ok(p) = k.get_value::<String, _>("SteamPath")
        {
            out.extend(clean_path(&p));
        }
        for key in [r"SOFTWARE\WOW6432Node\Valve\Steam", r"SOFTWARE\Valve\Steam"] {
            out.extend(self.hklm_string(key, "InstallPath").and_then(|p| clean_path(&p)));
        }
        out
    }

    fn epic_manifest_dirs(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for key in [r"SOFTWARE\WOW6432Node\Epic Games\EpicGamesLauncher", r"SOFTWARE\Epic Games\EpicGamesLauncher"] {
            out.extend(self.hklm_string(key, "AppDataPath").and_then(|p| clean_path(&p)).map(|p| p.join("Manifests")));
        }
        if let Some(pd) = std::env::var_os("ProgramData") {
            out.push(PathBuf::from(pd).join(r"Epic\EpicGamesLauncher\Data\Manifests"));
        }
        out
    }

    fn fixed_drives(&self) -> Vec<PathBuf> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
        const DRIVE_FIXED: u32 = 3;
        // SAFETY: no arguments.
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| mask & (1u32 << *i) != 0)
            .map(|i| PathBuf::from(format!("{}:\\", (b'A' + i) as char)))
            .filter(|root| {
                let wide: Vec<u16> = root.as_os_str().encode_wide().chain(Some(0)).collect();
                // SAFETY: a NUL-terminated root path.
                unsafe { GetDriveTypeW(wide.as_ptr()) == DRIVE_FIXED }
            })
            .collect()
    }

    fn system_drive(&self) -> PathBuf {
        let d = std::env::var("SystemDrive").ok().filter(|d| d.len() == 2 && d.ends_with(':'));
        PathBuf::from(format!("{}\\", d.as_deref().unwrap_or("C:").to_ascii_uppercase()))
    }

    fn program_files(&self) -> Vec<PathBuf> {
        ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
            .iter()
            .filter_map(|v| std::env::var(v).ok())
            .filter_map(|p| clean_path(&p))
            .fold(Vec::new(), |mut out: Vec<PathBuf>, p| {
                if !out.iter().any(|o| same_place(o, &p)) {
                    out.push(p);
                }
                out
            })
    }

    fn free_bytes(&self, path: &Path) -> Option<u64> {
        crate::preflight::checks::free_space(path)
    }
}

/// Runs `f` with the machine: the real one, or in tests the one set by [`test_hooks::set_sources`]
/// (by default an empty machine: no games, no drives).
pub(crate) fn with_sources<R>(f: impl FnOnce(&dyn GameSources) -> R) -> R {
    #[cfg(test)]
    {
        test_hooks::with(f)
    }
    #[cfg(not(test))]
    {
        f(&RealSources)
    }
}

/// A failure injected by tests at `step` of the creation (`profile`, `lists`, `ini`).
fn step(name: &'static str) -> AppResult<()> {
    #[cfg(test)]
    if test_hooks::fails_at(name) {
        return Err(AppError::new(format!("сбой для проверки на шаге «{name}»")));
    }
    let _ = name;
    Ok(())
}

/// Test doubles (this thread only).
#[cfg(test)]
pub(crate) mod test_hooks {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    use super::GameSources;

    /// No registry, Steam, Epic or drives; `C:\` is the system drive.
    struct Nothing;

    impl GameSources for Nothing {
        fn hklm_string(&self, _key: &str, _value: &str) -> Option<String> {
            None
        }
        fn steam_roots(&self) -> Vec<PathBuf> {
            Vec::new()
        }
        fn epic_manifest_dirs(&self) -> Vec<PathBuf> {
            Vec::new()
        }
        fn fixed_drives(&self) -> Vec<PathBuf> {
            Vec::new()
        }
        fn system_drive(&self) -> PathBuf {
            PathBuf::from("C:\\")
        }
        fn program_files(&self) -> Vec<PathBuf> {
            Vec::new()
        }
        fn free_bytes(&self, _path: &Path) -> Option<u64> {
            None
        }
    }

    thread_local! {
        static SOURCES: RefCell<Option<Rc<dyn GameSources>>> = const { RefCell::new(None) };
        static FAIL_AT: RefCell<Option<&'static str>> = const { RefCell::new(None) };
    }

    /// Uses `src` on this thread (`None` = the empty machine).
    pub fn set_sources(src: Option<Rc<dyn GameSources>>) {
        SOURCES.with(|s| *s.borrow_mut() = src);
    }

    /// Makes the next creation on this thread fail at `step` (`None` = never).
    pub fn fail_at(step: Option<&'static str>) {
        FAIL_AT.with(|f| *f.borrow_mut() = step);
    }

    pub(super) fn fails_at(step: &str) -> bool {
        FAIL_AT.with(|f| f.borrow().is_some_and(|s| s == step))
    }

    pub(super) fn with<R>(f: impl FnOnce(&dyn GameSources) -> R) -> R {
        let src = SOURCES.with(|s| s.borrow().clone());
        match src {
            Some(s) => f(&*s),
            None => f(&Nothing),
        }
    }
}

// ------------------------------------------------------------------------------ paths

/// A path as stored by a launcher or typed: trimmed, quotes and a final separator dropped, `/` as
/// `\`, `.` / `..` resolved. `None` unless it is a full path (`X:\…`).
pub(crate) fn clean_path(raw: &str) -> Option<PathBuf> {
    let s = raw.trim().trim_matches('"').trim().replace('/', "\\");
    let p = Path::new(&s);
    if s.is_empty() || !p.is_absolute() {
        return None;
    }
    Some(doryx_core::paths::normalize(p))
}

/// `child` is `parent` or inside it (ignoring case).
pub(crate) fn is_within(child: &Path, parent: &Path) -> bool {
    let c = fold_case(&child.to_string_lossy()).into_owned();
    let p = fold_case(&parent.to_string_lossy()).trim_end_matches('\\').to_string();
    c.trim_end_matches('\\') == p || c.starts_with(&format!("{p}\\"))
}

/// The same folder (ignoring case and a final separator).
fn same_place(a: &Path, b: &Path) -> bool {
    is_within(a, b) && is_within(b, a)
}

/// `X:\` of a path.
fn volume_root(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Prefix(_) | Component::RootDir => out.push(c.as_os_str()),
            _ => break,
        }
    }
    out
}

/// The drive of `path`: the (deepest) fixed drive root it is on, else its own `X:\`.
fn drive_of(path: &Path, fixed: &[PathBuf]) -> PathBuf {
    fixed
        .iter()
        .filter(|r| is_within(path, r))
        .max_by_key(|r| r.as_os_str().len())
        .cloned()
        .unwrap_or_else(|| volume_root(path))
}

/// The build folder typed in the form: a full path `X:\…` (separators either way, `.` / `..`
/// resolved, the drive letter upper case) whose folder names Windows accepts; else the Russian
/// refusal.
pub(crate) fn folder_path(raw: &str) -> Result<PathBuf, String> {
    let s = raw.trim().replace('/', "\\");
    let b = s.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
        return Err(NOT_FULL.into());
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in s[3..].split('\\').filter(|x| !x.is_empty()) {
        match seg {
            "." => {}
            ".." => {
                parts.pop();
            }
            _ => {
                if seg.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')) {
                    return Err(BAD_CHARS.into());
                }
                if seg.ends_with('.') || seg.ends_with(' ') {
                    return Err(BAD_END.into());
                }
                if crate::listedit::names::is_device(seg) {
                    return Err(device_text(seg));
                }
                parts.push(seg);
            }
        }
    }
    let mut p = PathBuf::from(format!("{}:\\", (b[0] as char).to_ascii_uppercase()));
    p.extend(parts);
    Ok(p)
}

/// The folder name of a build name (see the module docs).
pub(crate) fn folder_name(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .collect();
    let one = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = one.trim_end_matches(['.', ' ']);
    if clean.is_empty() || crate::listedit::names::is_device(clean) {
        DEFAULT_NAME.to_string()
    } else {
        clean.to_string()
    }
}

/// Something is there: a file, a folder with anything in it, or a path that cannot be read.
fn occupied(p: &Path) -> bool {
    match fs::metadata(p) {
        Err(e) => e.kind() != io::ErrorKind::NotFound,
        Ok(m) if m.is_dir() => fs::read_dir(p).map_or(true, |mut rd| rd.next().is_some()),
        Ok(_) => true,
    }
}

/// `suggestInstanceFolder`: see the module docs. `game`: the game whose drive is preferred.
pub(crate) fn suggest(src: &dyn GameSources, name: &str, game: Option<&Path>) -> PathBuf {
    let clean = folder_name(name);
    let fixed = src.fixed_drives();
    let system = src.system_drive();
    let other = || fixed.iter().find(|d| !same_place(d, &system)).cloned();
    let root = match game.map(|g| drive_of(g, &fixed)) {
        Some(d) if !same_place(&d, &system) => d,
        _ => other().unwrap_or_else(|| system.clone()),
    };
    let base = root.join(SUGGEST_DIR);
    let mut folder = base.join(&clean);
    let mut n = 2u32;
    while occupied(&folder) && n < 1000 {
        folder = base.join(format!("{clean} ({n})"));
        n += 1;
    }
    folder
}

// ------------------------------------------------------------------------------ games

/// `GameStore` of a variant.
pub(crate) fn store_of(v: GameVariant) -> &'static str {
    match v {
        GameVariant::Steam => "steam",
        GameVariant::Gog => "gog",
        GameVariant::Epic => "epic",
    }
}

/// MO2's `game_edition` of a variant (`GameSkyrimSE::gameVariants`).
pub(crate) fn edition_of(v: GameVariant) -> &'static str {
    match v {
        GameVariant::Steam => "Steam",
        GameVariant::Gog => "GOG",
        GameVariant::Epic => "Epic Games",
    }
}

/// `GameInstall` of a folder with the game, `None` without `SkyrimSE.exe`.
fn install_at(path: &Path, source: &str) -> Option<GameInstall> {
    if !path.join(GAME_EXE).is_file() {
        return None;
    }
    let variant = GameVariant::detect(path);
    let source = match source {
        // The key Steam's (and Bethesda's) installer writes.
        "bethesda" if variant == GameVariant::Steam => "реестр Steam",
        "bethesda" => "реестр Bethesda",
        s => s,
    };
    Some(GameInstall {
        path: path.display().to_string(),
        store: store_of(variant),
        version: crate::runtime::file_version(&path.join(GAME_EXE)),
        source: source.to_string(),
        skse: path.join("skse64_loader.exe").is_file(),
    })
}

/// A `libraryfolders.vdf` value: a quoted string or a block.
enum Vdf {
    Str(String),
    Obj(Vec<(String, Vdf)>),
}

enum Tok {
    Str(String),
    Open,
    Close,
}

fn vdf_tokens(text: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' => out.push(Tok::Open),
            '}' => out.push(Tok::Close),
            '"' => {
                let mut s = String::new();
                while let Some(c) = it.next() {
                    match c {
                        '"' => break,
                        '\\' => match it.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(x) => s.push(x),
                            None => {}
                        },
                        x => s.push(x),
                    }
                }
                out.push(Tok::Str(s));
            }
            '/' if it.peek() == Some(&'/') => {
                for c in it.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            c if c.is_whitespace() => {}
            c => {
                let mut s = String::from(c);
                while let Some(&n) = it.peek() {
                    if n.is_whitespace() || n == '{' || n == '}' || n == '"' {
                        break;
                    }
                    s.push(n);
                    it.next();
                }
                out.push(Tok::Str(s));
            }
        }
    }
    out
}

fn vdf_block(toks: &[Tok], i: &mut usize) -> Vec<(String, Vdf)> {
    let mut out = Vec::new();
    while *i < toks.len() {
        match &toks[*i] {
            Tok::Close => {
                *i += 1;
                return out;
            }
            Tok::Open => *i += 1,
            Tok::Str(k) => {
                *i += 1;
                match toks.get(*i) {
                    Some(Tok::Str(v)) => {
                        out.push((k.clone(), Vdf::Str(v.clone())));
                        *i += 1;
                    }
                    Some(Tok::Open) => {
                        *i += 1;
                        let inner = vdf_block(toks, i);
                        out.push((k.clone(), Vdf::Obj(inner)));
                    }
                    _ => return out,
                }
            }
        }
    }
    out
}

/// The library folders of a `libraryfolders.vdf`: `"libraryfolders" { "0" { "path" "…" } }`
/// (and the old `"LibraryFolders" { "1" "…" }`).
pub(crate) fn library_paths(text: &str) -> Vec<PathBuf> {
    let toks = vdf_tokens(text);
    let mut i = 0;
    let root = vdf_block(&toks, &mut i);
    let mut out = Vec::new();
    for (k, v) in &root {
        let Vdf::Obj(libs) = v else { continue };
        if !k.eq_ignore_ascii_case("libraryfolders") {
            continue;
        }
        for (lk, lv) in libs {
            match lv {
                Vdf::Obj(fields) => {
                    for (fk, fv) in fields {
                        if let (true, Vdf::Str(p)) = (fk.eq_ignore_ascii_case("path"), fv) {
                            out.extend(clean_path(p));
                        }
                    }
                }
                Vdf::Str(p) if !lk.is_empty() && lk.chars().all(|c| c.is_ascii_digit()) => out.extend(clean_path(p)),
                Vdf::Str(_) => {}
            }
        }
    }
    out
}

/// Steam's folder and every library it lists (`steamapps\libraryfolders.vdf`, and MO2's
/// `config\libraryfolders.vdf`).
fn steam_libraries(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![root.to_path_buf()];
    for f in [r"steamapps\libraryfolders.vdf", r"config\libraryfolders.vdf"] {
        if let Ok(data) = fs::read(root.join(f)) {
            out.extend(library_paths(&String::from_utf8_lossy(&data)));
        }
    }
    out
}

/// `InstallLocation` of Epic's manifests of Skyrim SE / AE in `dir` (`*.item`, JSON).
pub(crate) fn epic_locations(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("item")) && p.is_file())
        .collect();
    // MO2 reads them sorted by name, ignoring case.
    files.sort_by_key(|p| fold_case(&p.file_name().unwrap_or_default().to_string_lossy()).into_owned());
    let mut out = Vec::new();
    for f in files {
        let Ok(data) = fs::read(&f) else { continue };
        let body = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&data);
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(body) else { continue };
        let app = v.get("AppName").and_then(|a| a.as_str()).unwrap_or_default();
        if EPIC_APPS.contains(&app)
            && let Some(p) = v.get("InstallLocation").and_then(|l| l.as_str()).and_then(clean_path)
        {
            out.push(p);
        }
    }
    out
}

/// `findGameInstalls`: see the module docs. `open_game`: the open build's game folder.
pub(crate) fn find_installs(src: &dyn GameSources, open_game: Option<&Path>) -> Vec<GameInstall> {
    let mut found: Vec<(PathBuf, &str)> = Vec::new();
    for key in BETHESDA_KEYS {
        found.extend(src.hklm_string(key, "Installed Path").and_then(|p| clean_path(&p)).map(|p| (p, "bethesda")));
    }
    for key in GOG_KEYS {
        found.extend(src.hklm_string(key, "path").and_then(|p| clean_path(&p)).map(|p| (p, "GOG")));
    }
    for dir in src.epic_manifest_dirs() {
        found.extend(epic_locations(&dir).into_iter().map(|p| (p, "Epic Games")));
    }
    for root in src.steam_roots() {
        found.extend(steam_libraries(&root).into_iter().map(|lib| (lib.join(STEAM_COMMON), "библиотека Steam")));
    }
    if let Some(g) = open_game {
        found.push((doryx_core::paths::normalize(g), "открытая сборка"));
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (path, source) in found {
        let key = fold_case(path.to_string_lossy().trim_end_matches('\\')).into_owned();
        if seen.contains(&key) {
            continue;
        }
        if let Some(g) = install_at(&path, source) {
            seen.insert(key);
            out.push(g);
        }
    }
    out
}

/// The programs of MO2's list the build gets: «SKSE» always (first), the others of [`PROGRAMS`]
/// when their file is in `game`.
pub(crate) fn programs(game: &Path) -> Vec<(&'static str, &'static str, &'static str)> {
    PROGRAMS
        .iter()
        .copied()
        .filter(|(title, file, _)| *title == SKSE_TITLE || game.join(file).is_file())
        .collect()
}

/// `[customExecutables]` entries of [`programs`] as MO2's `ExecutablesList::store` writes a game
/// plugin's program (MO2 2.5.2: no `minimizeToSystemTray` yet).
pub(crate) fn exe_entries(game: &Path) -> Vec<ExeEntry> {
    let dir = game.display().to_string().replace('\\', "/");
    let base = dir.trim_end_matches('/');
    let wd = if base.ends_with(':') { format!("{base}/") } else { base.to_string() };
    programs(game)
        .into_iter()
        .map(|(title, file, app)| {
            let mut e = ExeEntry::new();
            entry_set(&mut e, "arguments", String::new());
            entry_set(&mut e, "binary", escape_value(&format!("{base}/{file}")));
            entry_set(&mut e, "hide", "false".into());
            entry_set(&mut e, "ownicon", "true".into());
            entry_set(&mut e, "steamAppID", escape_value(app));
            entry_set(&mut e, "title", escape_value(title));
            entry_set(&mut e, "toolbar", "false".into());
            entry_set(&mut e, "workingDirectory", escape_value(&wd));
            e
        })
        .collect()
}

/// The new build's `ModOrganizer.ini` (see the module docs).
pub(crate) fn ini_bytes(
    game: &Path,
    variant: GameVariant,
    profile: &str,
    opts: &NewInstanceOptions,
    exes: &[ExeEntry],
) -> Vec<u8> {
    let head = format!(
        "[General]\r\ngameName={GAME_NAME}\r\ngamePath={}\r\ngame_edition={}\r\nselected_profile={}\r\n\r\n\
         [Settings]\r\nprofile_local_inis={}\r\nprofile_local_saves={}\r\nprofile_archive_invalidation={}\r\n",
        bytearray_value(game.display().to_string().as_bytes()),
        edition_of(variant),
        bytearray_value(profile.as_bytes()),
        opts.local_settings,
        opts.local_saves,
        opts.archive_invalidation,
    );
    // Only ASCII and valid UTF-8 above: parsing cannot fail.
    let mut ini = Mo2Ini::parse(head.as_bytes()).unwrap_or_else(|_| unreachable!("the new ini is UTF-8"));
    ini.set_executables(exes);
    ini.to_bytes()
}

// ------------------------------------------------------------------------------ the check

/// What `checkNewInstance` found and what `createInstance` builds from it.
pub(crate) struct Inspection {
    pub check: NewInstanceCheck,
    /// The build's DXMod name (one line).
    pub name: String,
    /// `Some` when the path is a valid full path.
    pub folder: Option<PathBuf>,
    /// `Some` when it has `SkyrimSE.exe`.
    pub game: Option<PathBuf>,
    pub variant: GameVariant,
    /// The cleaned profile name (`Some` when valid).
    pub profile: Option<String>,
}

fn one_line(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A build folder that only holds what an interrupted `createInstance` leaves (a power cut before
/// `ModOrganizer.ini`): its folders, `portable.txt`, the temporary ini.
fn half_made(folder: &Path) -> bool {
    let Ok(rd) = fs::read_dir(folder) else { return false };
    let names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect();
    let tmp = TMP_INI.to_lowercase();
    let ours = |n: &String| INSTANCE_DIRS.contains(&n.as_str()) || n == PORTABLE_TXT || *n == tmp;
    names.iter().all(ours) && names.iter().any(|n| n == PORTABLE_TXT || *n == tmp)
}

/// `checkNewInstance`: see the module docs. Read-only.
pub(crate) fn inspect(src: &dyn GameSources, opts: &NewInstanceOptions) -> Inspection {
    let mut problems: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let name = one_line(&opts.name);
    if name.is_empty() {
        problems.push(NO_NAME.into());
    } else if name.chars().count() > BuildName::TITLE_MAX {
        problems.push(long_name_text());
    }
    let game = clean_path(&opts.game_path).filter(|g| g.join(GAME_EXE).is_file());
    if game.is_none() {
        problems.push(NO_GAME.into());
    }
    let variant = game.as_deref().map_or(GameVariant::Steam, GameVariant::detect);
    let mut folder = None;
    let mut shown = opts.folder.trim().to_string();
    match folder_path(&opts.folder) {
        Err(p) => problems.push(p),
        Ok(f) => {
            shown = f.display().to_string();
            let root = volume_root(&f);
            if !root.is_dir() {
                problems.push(no_drive_text(root.display().to_string().trim_end_matches('\\')));
            } else {
                match fs::metadata(&f) {
                    Ok(m) if m.is_dir() => match fs::read_dir(&f) {
                        Ok(mut rd) => {
                            if rd.next().is_some() {
                                problems.push(if half_made(&f) { HALF_MADE } else { NOT_EMPTY }.into());
                            }
                        }
                        Err(e) => problems.push(unreadable_text(&e)),
                    },
                    Ok(_) => problems.push(IS_FILE.into()),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => problems.push(unreadable_text(&e)),
                }
                if let Some(g) = &game {
                    if is_within(&f, g) {
                        problems.push(IN_GAME.into());
                    } else if is_within(g, &f) {
                        problems.push(GAME_INSIDE.into());
                    }
                }
                folder = Some(f);
            }
        }
    }
    let profile = match crate::profiles::names::clean(&opts.profile, None, &[]) {
        Ok(p) => Some(p),
        Err(e) => {
            problems.push(e);
            None
        }
    };
    let mut free_bytes = None;
    if let Some(f) = &folder {
        let fixed = src.fixed_drives();
        let system = src.system_drive();
        let first = f.components().nth(2).map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase());
        if src.program_files().iter().any(|pf| is_within(f, pf))
            || first.as_deref().is_some_and(|c| c == "program files" || c == "program files (x86)")
        {
            warnings.push(PROGRAM_FILES.into());
        }
        free_bytes = src.free_bytes(f);
        if let Some(free) = free_bytes.filter(|&b| b < MIN_FREE) {
            warnings.push(low_space_text(free));
        }
        let drive = drive_of(f, &fixed);
        if let Some(g) = &game
            && !same_place(&drive, &drive_of(g, &fixed))
        {
            warnings.push(OTHER_DRIVE.into());
        }
        if same_place(&drive, &system) {
            warnings.push(system_drive_text(&system, fixed.iter().any(|d| !same_place(d, &system))));
        }
    }
    if let Some(b) = game.as_deref().and_then(build_around) {
        warnings.push(game_in_build_text(&b));
    }
    let check = NewInstanceCheck {
        folder: shown,
        problems,
        warnings,
        free_bytes,
        store: game.as_deref().map_or("unknown", |_| store_of(variant)),
        version: game.as_deref().and_then(|g| crate::runtime::file_version(&g.join(GAME_EXE))),
        executables: game.as_deref().map(programs).unwrap_or_default().iter().map(|(t, _, _)| (*t).to_string()).collect(),
    };
    Inspection { check, name, folder, game, variant, profile }
}

// ------------------------------------------------------------------------------ creating

/// What one `createInstance` made, to take it away again on an error.
struct Made {
    folder: PathBuf,
    /// The folder was there (empty) before.
    existed: bool,
    /// Folders made here from the first missing parent down to the build folder.
    dirs: Vec<PathBuf>,
    /// Files and folders made inside the build folder, in order (everything inside a folder of
    /// these is this call's too). Never `ModOrganizer.ini`: it only appears by the last rename,
    /// which never replaces what took the name meanwhile.
    entries: Vec<PathBuf>,
}

impl Made {
    /// Makes the build folder (and its missing parents) unless it is there and empty.
    fn begin(folder: &Path) -> io::Result<Made> {
        let mut made = Made { folder: folder.to_path_buf(), existed: folder.is_dir(), dirs: Vec::new(), entries: Vec::new() };
        if made.existed {
            if fs::read_dir(folder)?.next().is_some() {
                return Err(io::Error::other("папка уже не пуста"));
            }
            return Ok(made);
        }
        let mut missing = Vec::new();
        let mut p = folder.to_path_buf();
        while fs::symlink_metadata(&p).is_err() {
            missing.push(p.clone());
            match p.parent() {
                Some(q) if q != p => p = q.to_path_buf(),
                _ => break,
            }
        }
        for d in missing.iter().rev() {
            if let Err(e) = fs::create_dir(d) {
                made.rollback();
                return Err(e);
            }
            made.dirs.push(d.clone());
        }
        Ok(made)
    }

    /// A folder inside the build folder.
    fn dir(&mut self, rel: &str) -> io::Result<PathBuf> {
        let p = self.folder.join(rel);
        fs::create_dir(&p)?;
        self.entries.push(p.clone());
        Ok(p)
    }

    /// A new file inside the build folder (never over an existing one).
    fn file(&mut self, rel: &str, data: &[u8]) -> io::Result<PathBuf> {
        let p = self.folder.join(rel);
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&p)?;
        self.entries.push(p.clone());
        f.write_all(data)?;
        f.sync_all()?;
        Ok(p)
    }

    /// Takes away what this call made and nothing else: its entries, then the folders it made
    /// (the build folder and its parents, deepest first) only while they are empty — what someone
    /// else put there meanwhile stays, and so do the folders holding it. `false` when something of
    /// this call's could not be removed.
    fn rollback(&self) -> bool {
        let gone = |r: io::Result<()>| r.is_ok() || r.is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
        let mut ok = true;
        for e in self.entries.iter().rev() {
            ok &= gone(if e.is_dir() { fs::remove_dir_all(e) } else { fs::remove_file(e) });
        }
        for d in self.dirs.iter().rev() {
            if fs::remove_dir(d).is_err() && fs::read_dir(d).is_ok_and(|mut rd| rd.next().is_none()) {
                // Empty, ours, and still there.
                ok = false;
            }
        }
        ok
    }
}

/// Fills the new build folder (see the module docs).
fn fill(made: &mut Made, opts: &NewInstanceOptions, game: &Path, profile: &str, ini: &[u8], my_games: Option<PathBuf>) -> AppResult<()> {
    let io = |what: String| move |e: io::Error| AppError::new(format!("{what}: {e}"));
    for d in INSTANCE_DIRS {
        made.dir(d).map_err(io(format!("Папка «{d}» не создана")))?;
    }
    made.file(PORTABLE_TXT, b"").map_err(io(format!("{PORTABLE_TXT} не записан")))?;
    step("profile")?;
    let dir = made.folder.join("profiles").join(profile);
    fs::create_dir(&dir).map_err(io(format!("Папка профиля «{profile}» не создана")))?;
    let modlist =
        doryx_core::modlist::serialize_modlist(std::iter::empty::<(&str, doryx_core::modlist::ModListPrefix)>())?;
    let plugins =
        doryx_core::pluginlists::serialize_plugins_txt(std::iter::empty::<(&str, bool)>(), doryx_core::platform::ansi_code_page())?;
    let plan = crate::profiles::Plan {
        from: None,
        copy_saves: false,
        lists: Some((modlist, plugins.bytes)),
        local_saves: opts.local_saves,
        local_settings: opts.local_settings,
        archive_invalidation: opts.archive_invalidation,
        ini_from: my_games.into_iter().collect(),
        game_dir: game.to_path_buf(),
    };
    crate::profiles::build(&dir, &plan)?;
    step("lists")?;
    // The game's plugins and Creation Club, written by DXMod's own list writer: the instance is
    // read from a temporary ini (written whole and flushed), which then becomes `ModOrganizer.ini`
    // by a write-through rename that never replaces ([`rename_new`]) — the last step, and no temp
    // file of an unknown name: the temporary ini is recorded, so a failed rename takes it away with
    // the rest, while a `ModOrganizer.ini` someone else put there meanwhile stays.
    let tmp = made.file(TMP_INI, ini).map_err(io("Временный ModOrganizer.ini не записан".into()))?;
    let inst = Instance::open(&tmp)?;
    let loaded = inst.load_profile(Some(profile))?;
    let list = PluginList::load(&inst, &loaded, None);
    inst.write_plugin_list(profile, &list)?;
    step("ini")?;
    let target = made.folder.join(MO2_INI);
    if target.exists() {
        return Err(AppError::new(format!("{MO2_INI} уже появился в папке сборки — ничего не перезаписано")));
    }
    #[cfg(test)]
    {
        // Something else takes the name at the last moment: the real rename fails.
        if test_hooks::fails_at("rename") {
            let _ = fs::create_dir(&target);
        }
        if test_hooks::fails_at("rename-file") {
            let _ = fs::write(&target, "чужой");
        }
    }
    rename_new(&tmp, &target).map_err(io(format!("{MO2_INI} не записан")))?;
    Ok(())
}

/// Renames `from` to `to` write-through (on disk when it returns) and never over an existing `to`:
/// what took the name meanwhile stays and the rename fails (`MoveFileExW` without
/// `MOVEFILE_REPLACE_EXISTING` and without a fallback; unlike «Машина времени»'s
/// `durable_rename`, which replaces).
#[cfg(windows)]
pub(crate) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    // Full normalised paths: the verbatim form also takes long ones.
    let wide = |p: &Path| {
        let full = doryx_core::paths::absolute(p);
        let s = full.as_os_str().to_string_lossy();
        let v = if s.starts_with(r"\\") { s.into_owned() } else { format!(r"\\?\{s}") };
        std::ffi::OsStr::new(&v).encode_wide().chain(Some(0)).collect::<Vec<u16>>()
    };
    let (a, b) = (wide(from), wide(to));
    // SAFETY: both are NUL-terminated UTF-16 buffers that outlive the call.
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), MOVEFILE_WRITE_THROUGH) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
pub(crate) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)?;
    fs::remove_file(from)
}

/// One `createInstance` at a time.
static CREATING: Mutex<()> = Mutex::new(());

impl Core {
    /// The open build's game folder.
    fn ni_open_game(&self) -> Option<PathBuf> {
        self.with_session(|s| Ok(s.instance.game.path.clone())).ok()
    }

    /// `findGameInstalls`: see the module docs. Read-only.
    pub fn find_game_installs(&self) -> AppResult<Vec<GameInstall>> {
        self.wait_ready();
        let open = self.ni_open_game();
        Ok(with_sources(|src| find_installs(src, open.as_deref())))
    }

    /// `suggestInstanceFolder`: see the module docs. Nothing is created.
    pub fn suggest_instance_folder(&self, name: &str) -> AppResult<String> {
        self.wait_ready();
        let open = self.ni_open_game();
        let folder = with_sources(|src| {
            let game = open.clone().or_else(|| find_installs(src, None).into_iter().next().map(|g| PathBuf::from(g.path)));
            suggest(src, name, game.as_deref())
        });
        Ok(folder.display().to_string())
    }

    /// `checkNewInstance`: see the module docs. Read-only.
    pub fn check_new_instance(&self, opts: &NewInstanceOptions) -> AppResult<NewInstanceCheck> {
        self.wait_ready();
        Ok(with_sources(|src| inspect(src, opts)).check)
    }

    /// `createInstance`: see the module docs. Returns the opened build's summary.
    pub fn create_instance(self: &Arc<Self>, opts: &NewInstanceOptions) -> AppResult<InstanceSummary> {
        self.wait_ready();
        // As `openInstance`: never while a launch runs, a restore runs or an extraction waits.
        self.ensure_no_launch()?;
        self.ensure_not_restoring()?;
        self.archives_writes_allowed()?;
        let one = lock(&CREATING);
        let ins = with_sources(|src| inspect(src, opts));
        if let Some(p) = ins.check.problems.first() {
            return Err(AppError::new(p.clone()));
        }
        let (Some(folder), Some(game), Some(profile)) = (ins.folder.clone(), ins.game.clone(), ins.profile.clone()) else {
            return Err(AppError::new("Внутренняя ошибка проверки новой сборки"));
        };
        // Own INIs as MO2's `initializeProfile`: My Games of the game's variant.
        let my_games = match &self.user_dirs {
            Some(u) => Some(u.my_games.clone()),
            None => GameInfo::detect(None, game.clone(), None).my_games_dir,
        };
        let ini = ini_bytes(&game, ins.variant, &profile, opts, &exe_entries(&game));
        let task = self.events.task(TASK_CREATE, &format!("Новая сборка «{}»", ins.name));
        let r = Made::begin(&folder)
            .map_err(|e| AppError::new(format!("Папка сборки не создана: {e}")))
            .and_then(|mut made| match fill(&mut made, opts, &game, &profile, &ini, my_games) {
                Ok(()) => Ok(()),
                Err(e) => Err(if made.rollback() {
                    AppError::new(format!("Сборка не создана: {e}. Всё, что успело появиться, убрано."))
                } else {
                    AppError::new(format!(
                        "Сборка не создана: {e}. Убрать созданное до конца не удалось — удалите папку {} вручную.",
                        folder.display()
                    ))
                }),
            });
        drop(task);
        drop(one);
        if let Err(e) = r {
            self.log(&format!("new instance: {} not created: {e}", folder.display()));
            return Err(e);
        }
        self.log(&format!(
            "new instance: created {} (game {}, {}, profile «{profile}»)",
            folder.display(),
            game.display(),
            edition_of(ins.variant)
        ));
        let path = folder.display().to_string();
        self.open_instance(&path).map_err(|e| {
            AppError::new(format!("Сборка создана в {path}, но не открылась: {e}. Откройте её через «Открыть сборку»."))
        })?;
        match self.set_build_name(Some(&ins.name), None) {
            Ok(s) => Ok(s),
            Err(e) => {
                self.log(&format!("new instance: build name not saved: {e}"));
                self.get_instance()?.ok_or_else(|| AppError::new("Сборка создана, но не открылась"))
            }
        }
    }
}

/// Where «Выбор папки» starts: the nearest existing folder of `start`.
pub fn pick_start(start: &str) -> Option<PathBuf> {
    let mut p = clean_path(start)?;
    loop {
        if p.is_dir() {
            return Some(p);
        }
        p = p.parent()?.to_path_buf();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_paths_are_full_and_clean() {
        assert_eq!(folder_path(r" d:/DXMod Сборки//Моя\.\x\..\сборка ").unwrap(), PathBuf::from(r"D:\DXMod Сборки\Моя\сборка"));
        assert_eq!(folder_path(r"E:\").unwrap(), PathBuf::from(r"E:\"));
        for bad in ["", "Моя сборка", r"D:", r"D:Моя", r"\\server\share\x", r"\\?\D:\x", r"\x"] {
            assert_eq!(folder_path(bad).unwrap_err(), NOT_FULL, "{bad:?}");
        }
        for bad in [r"D:\a<b", r"D:\a>b", r"D:\a:b", r#"D:\a"b"#, r"D:\a|b", r"D:\a?b", r"D:\a*b", "D:\\a\u{1}b"] {
            assert_eq!(folder_path(bad).unwrap_err(), BAD_CHARS, "{bad:?}");
        }
        assert_eq!(folder_path(r"D:\Сборка.\x").unwrap_err(), BAD_END);
        assert_eq!(folder_path(r"D:\Сборка \x").unwrap_err(), BAD_END);
        assert_eq!(folder_path(r"D:\x\nul").unwrap_err(), device_text("nul"));
        assert_eq!(folder_path(r"D:\COM1.txt\x").unwrap_err(), device_text("COM1.txt"));
    }

    #[test]
    fn folder_names_drop_what_windows_refuses() {
        assert_eq!(folder_name("  Моя:  сборка?* \t"), "Моя сборка");
        assert_eq!(folder_name("Сборка v1. . "), "Сборка v1");
        assert_eq!(folder_name("a/b\\c|d\"e<f>g"), "abcdefg");
        assert_eq!(folder_name(" ?*: "), DEFAULT_NAME);
        assert_eq!(folder_name("CON"), DEFAULT_NAME);
        assert_eq!(folder_name("Con сборка"), "Con сборка");
    }

    #[test]
    fn paths_inside_and_drives() {
        assert!(is_within(Path::new(r"D:\Games\Skyrim\x"), Path::new(r"d:\games\skyrim\")));
        assert!(is_within(Path::new(r"D:\Games\Skyrim"), Path::new(r"D:\Games\Skyrim")));
        assert!(!is_within(Path::new(r"D:\Games\Skyrim SE"), Path::new(r"D:\Games\Skyrim")));
        assert!(is_within(Path::new(r"D:\x"), Path::new(r"D:\")));
        assert_eq!(volume_root(Path::new(r"D:\a\b")), PathBuf::from(r"D:\"));
        let fixed = [PathBuf::from(r"C:\"), PathBuf::from(r"D:\")];
        assert_eq!(drive_of(Path::new(r"d:\Games"), &fixed), PathBuf::from(r"D:\"));
        assert_eq!(drive_of(Path::new(r"Q:\x"), &fixed), PathBuf::from(r"Q:\"));
        assert_eq!(clean_path(" \"D:/Steam/steamapps/\" ").unwrap(), PathBuf::from(r"D:\Steam\steamapps"));
        assert!(clean_path("steamapps").is_none());
        assert_eq!(pick_start(""), None);
    }

    #[test]
    fn steam_library_files_both_formats() {
        let new = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"label"		""
		"apps"
		{
			"228980"		"0"
		}
	}
	"1"
	{
		"path"		"D:\\SteamLibrary"
		"apps"
		{
			"489830"		"14389202542"
		}
	}
}
"#;
        assert_eq!(library_paths(new), [PathBuf::from(r"C:\Program Files (x86)\Steam"), PathBuf::from(r"D:\SteamLibrary")]);
        let old = "\"LibraryFolders\"\n{\n\t\"TimeNextStatsReport\"\t\t\"1700000000\"\n\t\"ContentStatsID\"\t\t\"-1\"\n\t\"1\"\t\t\"E:\\\\Игры\\\\Steam\"\n}\n";
        assert_eq!(library_paths(old), [PathBuf::from(r"E:\Игры\Steam")]);
        assert!(library_paths("garbage { \"x").is_empty());
        assert!(library_paths("").is_empty());
    }

    #[test]
    fn the_ini_is_mo2s_own() {
        let opts = NewInstanceOptions {
            name: "Моя".into(),
            folder: String::new(),
            game_path: String::new(),
            profile: "Основной".into(),
            local_saves: true,
            local_settings: false,
            archive_invalidation: true,
        };
        let out = ini_bytes(Path::new(r"E:\GOG Games\Skyrim, AE"), GameVariant::Gog, "Основной", &opts, &[]);
        let want = "[General]\r\ngameName=Skyrim Special Edition\r\ngamePath=\"@ByteArray(E:\\\\GOG Games\\\\Skyrim, AE)\"\r\n\
                    game_edition=GOG\r\nselected_profile=@ByteArray(\\xd0\\x9e\\xd1\\x81\\xd0\\xbd\\xd0\\xbe\\xd0\\xb2\\xd0\\xbd\\xd0\\xbe\\xd0\\xb9)\r\n\
                    \r\n[Settings]\r\nprofile_local_inis=false\r\nprofile_local_saves=true\r\nprofile_archive_invalidation=true\r\n\
                    \r\n[customExecutables]\r\nsize=0\r\n";
        assert_eq!(String::from_utf8(out.clone()).unwrap(), want);
        // Read back as MO2 and DXMod read it.
        let q = doryx_core::qsettings::QSettings::parse(&out);
        assert_eq!(q.string("gamePath").as_deref(), Some(r"E:\GOG Games\Skyrim, AE"));
        assert_eq!(q.string("selected_profile").as_deref(), Some("Основной"));
        assert_eq!(q.string("game_edition").as_deref(), Some("GOG"));
        assert_eq!((edition_of(GameVariant::Steam), edition_of(GameVariant::Epic)), ("Steam", "Epic Games"));
    }
}
