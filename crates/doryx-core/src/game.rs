//! The managed game (Skyrim Special Edition): variant detection, the folders the game
//! reads from, and the primary plugin list (`modorganizer-game_bethesda`,
//! `games/skyrimse/gameskyrimse.cpp`).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::platform;
use crate::text::{fold_case, for_each_line};

/// Store edition of the game, detected from files next to the executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum GameVariant {
    /// Default when neither GOG nor Epic files are present.
    Steam,
    /// `Galaxy64.dll` present.
    Gog,
    /// `EOSSDK-Win64-Shipping.dll` present.
    Epic,
}

impl GameVariant {
    /// MO2's `checkVariants()`: GOG wins over Epic, Steam is the fallback.
    pub fn detect(game_path: &Path) -> GameVariant {
        if game_path.join("Galaxy64.dll").exists() {
            GameVariant::Gog
        } else if game_path.join("EOSSDK-Win64-Shipping.dll").exists() {
            GameVariant::Epic
        } else {
            GameVariant::Steam
        }
    }

    /// Folder name under `My Games` and `%LOCALAPPDATA%` (`gameDirectoryName()`).
    pub fn directory_name(self) -> &'static str {
        match self {
            GameVariant::Steam => "Skyrim Special Edition",
            GameVariant::Gog => "Skyrim Special Edition GOG",
            GameVariant::Epic => "Skyrim Special Edition EPIC",
        }
    }

    /// Steam app id MO2 exports as `SteamAPPId` (only for the Steam variant).
    pub fn steam_app_id(self) -> Option<&'static str> {
        (self == GameVariant::Steam).then_some("489830")
    }
}

/// The base-game master files that always load first, in order.
pub const BASE_PRIMARY_PLUGINS: [&str; 5] = [
    "skyrim.esm",
    "update.esm",
    "dawnguard.esm",
    "hearthfires.esm",
    "dragonborn.esm",
];

/// The official DLC masters (`DLCPlugins()`).
pub const DLC_PLUGINS: [&str; 3] = ["dawnguard.esm", "hearthfires.esm", "dragonborn.esm"];

/// Everything DORYX needs to know about the managed game.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameInfo {
    /// `[General] gameName` (MO2 game plugin name, e.g. "Skyrim Special Edition").
    pub name: Option<String>,
    /// `[General] gamePath`; may point to a "Stock Game" copy inside the instance.
    pub path: PathBuf,
    /// `<gamePath>\Data`, the VFS target.
    pub data_dir: PathBuf,
    /// Whether `SkyrimSE.exe` exists in `path` (MO2's `looksValid`).
    pub exe_exists: bool,
    /// `[General] game_edition` as stored in the ini (informational; MO2 re-detects).
    pub edition_setting: Option<String>,
    /// Detected variant.
    pub variant: GameVariant,
    /// `Skyrim Special Edition` / `... GOG` / `... EPIC`.
    pub directory_name: String,
    /// Documents folder from `SHGetKnownFolderPath(FOLDERID_Documents)`.
    pub documents_dir: Option<PathBuf>,
    /// `Documents\My Games\<directory_name>` (MO2's `documentsDirectory()`), resolved
    /// like `determineMyGamesPath`: the configured Documents folder if the game folder
    /// exists there, else the default Documents path if it exists there, else the
    /// configured path even though it does not exist yet.
    pub my_games_dir: Option<PathBuf>,
    /// Whether `my_games_dir` exists.
    pub my_games_exists: bool,
    /// `%LOCALAPPDATA%\<directory_name>`: where the game reads `plugins.txt`.
    pub local_app_data_dir: Option<PathBuf>,
    /// Steam app id for the child environment (`[Settings] app_id` overrides it).
    pub steam_app_id: Option<String>,
    /// Unique, case-insensitive lines of `<gamePath>\Skyrim.ccc`, in file order.
    pub cc_plugins: Vec<String>,
    /// Base masters + `cc_plugins` (`primaryPlugins()`), always loaded first.
    pub primary_plugins: Vec<String>,
}

impl GameInfo {
    /// Resolves the game from its install path.
    pub fn detect(
        name: Option<String>,
        path: PathBuf,
        edition_setting: Option<String>,
    ) -> GameInfo {
        let variant = GameVariant::detect(&path);
        let directory_name = variant.directory_name().to_string();
        let documents_dir = platform::documents_dir();
        let (my_games_dir, my_games_exists) =
            resolve_my_games(documents_dir.as_deref(), &directory_name);
        let local_app_data_dir = platform::local_app_data_dir().map(|p| p.join(&directory_name));
        let cc_plugins = read_ccc(&path.join("Skyrim.ccc"));
        let primary_plugins = primary_plugin_list(&cc_plugins);
        GameInfo {
            name,
            data_dir: path.join("Data"),
            exe_exists: path.join("SkyrimSE.exe").is_file(),
            path,
            edition_setting,
            variant,
            directory_name,
            documents_dir,
            my_games_dir,
            my_games_exists,
            local_app_data_dir,
            steam_app_id: variant.steam_app_id().map(str::to_string),
            cc_plugins,
            primary_plugins,
        }
    }

    /// Whether `plugin` is a primary plugin (case-insensitive).
    pub fn is_primary(&self, plugin: &str) -> bool {
        let f = fold_case(plugin);
        self.primary_plugins.iter().any(|p| fold_case(p) == f)
    }
}

fn resolve_my_games(documents: Option<&Path>, dir_name: &str) -> (Option<PathBuf>, bool) {
    let candidate = |d: &Path| d.join("My Games").join(dir_name);
    if let Some(p) = documents.map(candidate).filter(|p| p.is_dir()) {
        return (Some(p), true);
    }
    if let Some(p) = platform::default_documents_dir()
        .as_deref()
        .map(candidate)
        .filter(|p| p.is_dir())
    {
        return (Some(p), true);
    }
    (documents.map(candidate), false)
}

/// Reads `Skyrim.ccc` with MO2's line rules and case-insensitive de-duplication.
pub fn read_ccc(path: &Path) -> Vec<String> {
    let Ok(data) = std::fs::read(path) else {
        return Vec::new();
    };
    let mut seen = rustc_hash::FxHashSet::default();
    for_each_line(&data)
        .filter(|line| seen.insert(fold_case(line).into_owned()))
        .collect()
}

/// `primaryPlugins()`: the five base masters followed by the CC list, de-duplicated.
pub fn primary_plugin_list(cc_plugins: &[String]) -> Vec<String> {
    let mut out: Vec<String> = BASE_PRIMARY_PLUGINS.iter().map(|s| s.to_string()).collect();
    for cc in cc_plugins {
        if !out.iter().any(|p| crate::text::eq_fold(p, cc)) {
            out.push(cc.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::testutil::TempDir;

    #[test]
    fn variant_and_ccc() {
        let t = TempDir::new("game");
        assert_eq!(GameVariant::detect(t.path()), GameVariant::Steam);
        t.write("EOSSDK-Win64-Shipping.dll", "");
        assert_eq!(GameVariant::detect(t.path()), GameVariant::Epic);
        t.write("Galaxy64.dll", "");
        assert_eq!(GameVariant::detect(t.path()), GameVariant::Gog);
        assert_eq!(
            GameVariant::Gog.directory_name(),
            "Skyrim Special Edition GOG"
        );

        t.write(
            "Skyrim.ccc",
            "ccBGSSSE001-Fish.esm\r\nccbgssse001-fish.esm\r\n  _ResourcePack.esl\r\nUpdate.esm",
        );
        let info = GameInfo::detect(None, t.path().to_path_buf(), None);
        assert_eq!(
            info.cc_plugins,
            ["ccBGSSSE001-Fish.esm", "_ResourcePack.esl", "Update.esm"]
        );
        assert_eq!(info.primary_plugins.len(), 7, "Update.esm deduplicated");
        assert!(info.is_primary("SKYRIM.ESM"));
        assert!(info.is_primary("_resourcepack.esl"));
        assert_eq!(info.steam_app_id, None, "GOG has no Steam app id");
    }
}
