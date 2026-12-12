//! «Открыть папку» menu (`listFolders`, `openFolder`), like MO2's folder button.
//!
//! Every path is resolved here from the session and DXMod's own paths; `openFolder` takes
//! only a [`FolderKind`] and resolves it again, so the UI can never make DXMod open an
//! arbitrary path. Nothing here creates folders.

use std::path::{Path, PathBuf};

use crate::api::{FolderKind, FolderLink};
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};

/// Menu order: game, instance, MO2, DXMod.
pub const ALL: [FolderKind; 19] = [
    FolderKind::Game,
    FolderKind::MyGames,
    FolderKind::Ini,
    FolderKind::Saves,
    FolderKind::SkseLogs,
    FolderKind::CrashLogs,
    FolderKind::Instance,
    FolderKind::Mods,
    FolderKind::Profile,
    FolderKind::Overwrite,
    FolderKind::Downloads,
    FolderKind::Mo2,
    FolderKind::Mo2Plugins,
    FolderKind::Mo2Styles,
    FolderKind::Mo2Logs,
    FolderKind::Dxmod,
    FolderKind::DxmodData,
    FolderKind::DxmodLogs,
    FolderKind::DxmodBackups,
];

impl FolderKind {
    /// Russian menu text.
    pub fn title(self) -> &'static str {
        match self {
            FolderKind::Game => "Папка с игрой",
            FolderKind::MyGames => "Папка My Games",
            FolderKind::Ini => "Папка с INI",
            FolderKind::Saves => "Сохранения",
            FolderKind::SkseLogs => "Логи SKSE",
            FolderKind::CrashLogs => "Отчёты о вылетах",
            FolderKind::Instance => "Папка сборки",
            FolderKind::Mods => "Папка модов",
            FolderKind::Profile => "Папка профиля",
            FolderKind::Overwrite => "Overwrite",
            FolderKind::Downloads => "Загрузки",
            FolderKind::Mo2 => "Папка MO2",
            FolderKind::Mo2Plugins => "Плагины MO2",
            FolderKind::Mo2Styles => "Стили MO2",
            FolderKind::Mo2Logs => "Логи MO2",
            FolderKind::Dxmod => "Папка DXMod",
            FolderKind::DxmodData => "Данные DXMod",
            FolderKind::DxmodLogs => "Логи DXMod",
            FolderKind::DxmodBackups => "Резервные копии DXMod",
        }
    }

    /// Menu section: `"game" | "instance" | "mo2" | "dxmod"`.
    pub fn group(self) -> &'static str {
        use FolderKind as K;
        match self {
            K::Game | K::MyGames | K::Ini | K::Saves | K::SkseLogs | K::CrashLogs => "game",
            K::Instance | K::Mods | K::Profile | K::Overwrite | K::Downloads => "instance",
            K::Mo2 | K::Mo2Plugins | K::Mo2Styles | K::Mo2Logs => "mo2",
            K::Dxmod | K::DxmodData | K::DxmodLogs | K::DxmodBackups => "dxmod",
        }
    }
}

/// A folder path, or the Russian reason it is unknown.
type Resolved = Result<PathBuf, String>;

/// What the folder list needs from the session, copied under the lock.
struct SessionDirs {
    game: PathBuf,
    my_games: Resolved,
    profile: PathBuf,
    local_settings: bool,
    local_saves: bool,
    instance: PathBuf,
    base: PathBuf,
    mods: PathBuf,
    overwrite: PathBuf,
    downloads: PathBuf,
    backups: PathBuf,
}

impl Core {
    /// `listFolders`.
    pub fn list_folders(&self) -> AppResult<Vec<FolderLink>> {
        self.wait_ready();
        Ok(self
            .folder_paths()
            .into_iter()
            .map(|(kind, path)| {
                let exists = path.as_ref().is_ok_and(|p| p.is_dir());
                FolderLink {
                    kind,
                    title: kind.title().to_string(),
                    path: path.map(|p| p.display().to_string()).unwrap_or_default(),
                    group: kind.group(),
                    exists,
                }
            })
            .collect())
    }

    /// `openFolder`: opens the folder of `kind` in Explorer.
    pub fn open_folder(&self, kind: FolderKind) -> AppResult<()> {
        let path = self.resolve_folder(kind)?;
        self.log(&format!("open folder {kind:?}: {}", path.display()));
        open_in_explorer(&path)
    }

    /// `openModFolder`: opens the folder of one mod in Explorer (the «Открыть файлы» link).
    pub fn open_mod_folder(&self, id: u32) -> AppResult<()> {
        let path = self.resolve_mod_folder(id)?;
        self.log(&format!("open mod folder {id}: {}", path.display()));
        open_in_explorer(&path)
    }

    /// The existing folder of mod `id`, resolved from the session; separators and game files
    /// (foreign mods) have no folder of their own.
    pub fn resolve_mod_folder(&self, id: u32) -> AppResult<PathBuf> {
        self.wait_ready();
        let stale = || AppError::new("Мод не найден (список устарел, обновите его)");
        let path = self.with_session(|s| {
            let name = s.ids.name(id).ok_or_else(stale)?;
            let m = s.profile.mods.iter().find(|m| m.name == name).ok_or_else(stale)?;
            if m.is_separator {
                return Err(AppError::new("У раздела нет своей папки"));
            }
            m.path.clone().ok_or_else(|| {
                AppError::new(format!("У «{}» нет своей папки: это файл игры", m.display_name))
            })
        })?;
        if path.is_dir() {
            Ok(path)
        } else {
            Err(AppError::new(format!("Папка не найдена: {}", path.display())))
        }
    }

    /// The existing folder of `kind` (what `openFolder` opens), resolved again from the
    /// session; a missing folder is an error.
    pub fn resolve_folder(&self, kind: FolderKind) -> AppResult<PathBuf> {
        self.wait_ready();
        let resolved = self
            .folder_paths()
            .into_iter()
            .find_map(|(k, p)| (k == kind).then_some(p))
            .unwrap_or_else(|| Err(kind.title().to_string()));
        match resolved {
            Ok(p) if p.is_dir() => Ok(p),
            Ok(p) => Err(AppError::new(format!("Папка не найдена: {}", p.display()))),
            Err(reason) => Err(AppError::new(format!("Папка не найдена: {reason}"))),
        }
    }

    /// Every menu entry with its path, in menu order.
    fn folder_paths(&self) -> Vec<(FolderKind, Resolved)> {
        let dirs = {
            let guard = lock(&self.session);
            guard.as_ref().map(|s| SessionDirs {
                game: s.instance.game.path.clone(),
                my_games: s
                    .user_dirs(self.user_dirs.as_ref())
                    .map(|u| u.my_games)
                    .map_err(|e| e.to_string()),
                profile: s.profile.dir.clone(),
                local_settings: s.profile.settings.local_settings == Some(true),
                local_saves: s.profile.settings.local_saves == Some(true),
                instance: s.instance.dir.clone(),
                base: s.instance.paths.base.clone(),
                mods: s.instance.paths.mods.clone(),
                overwrite: s.instance.paths.overwrite.clone(),
                downloads: s.instance.paths.downloads.clone(),
                backups: crate::backup::backups_dir(&s.instance),
            })
        };
        let no_instance = || Err("сборка MO2 не открыта".to_string());
        let mo2: Resolved = match &dirs {
            None => no_instance(),
            Some(d) => mo2_dir(d).ok_or_else(|| {
                format!(
                    "ModOrganizer.exe нет ни в папке сборки {}, ни рядом с ней",
                    d.instance.display()
                )
            }),
        };
        let data = self.paths.data_dir.clone();
        ALL.iter()
            .map(|&kind| {
                use FolderKind as K;
                let path: Resolved = match (kind, &dirs) {
                    (K::Dxmod, _) => exe_dir(),
                    (K::DxmodData, _) => Ok(data.clone()),
                    (K::DxmodLogs, _) => Ok(data.join("logs")),
                    (K::Mo2, _) => mo2.clone(),
                    (K::Mo2Plugins, _) => mo2.clone().map(|m| m.join("plugins")),
                    (K::Mo2Styles, _) => mo2.clone().map(|m| m.join("stylesheets")),
                    (_, None) => no_instance(),
                    (K::Game, Some(d)) => Ok(d.game.clone()),
                    (K::MyGames, Some(d)) => d.my_games.clone(),
                    (K::Ini, Some(d)) if d.local_settings => Ok(d.profile.clone()),
                    (K::Ini, Some(d)) => d.my_games.clone(),
                    (K::Saves, Some(d)) if d.local_saves => Ok(d.profile.join("saves")),
                    (K::Saves, Some(d)) => d.my_games.clone().map(|m| m.join("Saves")),
                    (K::SkseLogs, Some(d)) => d.my_games.clone().map(|m| m.join("SKSE")),
                    (K::CrashLogs, Some(d)) => d
                        .my_games
                        .clone()
                        .map(|m| crate::crashes::crash_logs_dir(&m)),
                    (K::Instance, Some(d)) => Ok(d.instance.clone()),
                    (K::Mods, Some(d)) => Ok(d.mods.clone()),
                    (K::Profile, Some(d)) => Ok(d.profile.clone()),
                    (K::Overwrite, Some(d)) => Ok(d.overwrite.clone()),
                    (K::Downloads, Some(d)) => Ok(d.downloads.clone()),
                    (K::Mo2Logs, Some(d)) => Ok(d.instance.join("logs")),
                    (K::DxmodBackups, Some(d)) => Ok(d.backups.clone()),
                };
                (kind, path)
            })
            .collect()
    }
}

/// Folder of `ModOrganizer.exe`: the instance folder for a portable instance, else the
/// base directory or the folder above the instance.
fn mo2_dir(d: &SessionDirs) -> Option<PathBuf> {
    let mut candidates = vec![d.instance.clone(), d.base.clone()];
    candidates.extend(d.instance.parent().map(Path::to_path_buf));
    candidates
        .into_iter()
        .find(|dir| dir.join("ModOrganizer.exe").is_file())
}

/// Folder of the running DXMod exe.
fn exe_dir() -> Resolved {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .ok_or_else(|| "не удалось определить папку DXMod".to_string())
}

/// Opens a folder in Explorer (ShellExecute through the opener plugin). Kept separate so
/// tests resolve folders without opening windows.
pub fn open_in_explorer(path: &Path) -> AppResult<()> {
    tauri_plugin_opener::open_path(path, None::<&str>)
        .map_err(|e| AppError::new(format!("Не удалось открыть папку {}: {e}", path.display())))
}
