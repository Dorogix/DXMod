//! Errors sent to the UI: one Russian message per failure.

use std::fmt;

/// An error with a user-facing (Russian) message. Serialises as a plain string, which
/// `app/src/api/tauri.ts` turns into an `Error`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppError(pub String);

/// Result of every core operation.
pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn new(msg: impl Into<String>) -> AppError {
        AppError(msg.into())
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AppError {}

impl serde::Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl From<doryx_core::Error> for AppError {
    fn from(e: doryx_core::Error) -> AppError {
        use doryx_core::Error as E;
        AppError(match e {
            E::Mo2Running { pid } => format!(
                "Mod Organizer 2 запущен для этой сборки (процесс {pid}). Закройте MO2: пока он \
                 работает, DXMod не меняет файлы профиля, иначе MO2 перезапишет изменения."
            ),
            E::Io { path, source } => {
                format!("Ошибка доступа к файлу {}: {source}", path.display())
            }
            E::IniNotFound(p) => format!(
                "В папке {} нет ModOrganizer.ini. Укажите папку сборки Mod Organizer 2.",
                p.parent().unwrap_or(&p).display()
            ),
            E::ProfileNotFound(p) => format!("Профиль «{p}» не найден"),
            E::NoProfile => "В сборке нет ни одного профиля".into(),
            E::NoGamePath => "В ModOrganizer.ini не указан путь к игре (gamePath)".into(),
            E::InvalidName { name, reason } => {
                format!("Имя «{name}» нельзя записать в список ({reason})")
            }
            E::Win32 { api, code } => format!("Системная ошибка {api}: код {code}"),
        })
    }
}

impl From<doryx_vfs::Error> for AppError {
    fn from(e: doryx_vfs::Error) -> AppError {
        use doryx_vfs::Error as E;
        AppError(match e {
            E::Mo2Running(pids) => format!(
                "Mod Organizer 2 запущен (процесс {}). Закройте MO2 перед запуском через DXMod.",
                pid_list(&pids)
            ),
            E::HookedProcessesAlive(pids) => format!(
                "Ещё работают программы, запущенные через виртуальную папку (процесс {}). \
                 Дождитесь их завершения.",
                pid_list(&pids)
            ),
            E::Mo2RootBuildActive(p) => format!(
                "В MO2 осталась активная сборка Root Builder ({}). Очистите её в MO2 \
                 (Root Builder → Clear) и повторите.",
                p.display()
            ),
            E::StaleRootDeployment(p) => format!(
                "Прошлое развёртывание Root не было убрано ({}). Откройте предполётную проверку \
                 и нажмите «Исправить».",
                p.display()
            ),
            E::RootTargetIsDirectory(p) => format!(
                "Файл из папки Root совпадает с папкой игры {}; развёртывание отменено.",
                p.display()
            ),
            E::RootIo { path, error } => {
                format!("Ошибка развёртывания Root в {}: {error}", path.display())
            }
            E::BadState { path, error } => {
                format!("Файл состояния Root {} повреждён: {error}", path.display())
            }
            E::BinaryNotFound(p) => format!("Не найден исполняемый файл: {}", p.display()),
            E::CwdNotFound(p) => format!("Не найдена рабочая папка: {}", p.display()),
            E::ElevationRequired(p) => format!(
                "{} требует прав администратора. Запустите DXMod от имени администратора.",
                p.display()
            ),
            E::Spawn { binary, error } => {
                format!("Не удалось запустить {}: {error}", binary.display())
            }
            E::LoadLibrary { path, source } => {
                format!("Не удалось загрузить usvfs ({}): {source}", path.display())
            }
            E::MissingHelper(p) => format!("Не найден файл usvfs: {}", p.display()),
            E::MissingExport(name) => {
                format!("Повреждённый usvfs_x64.dll: нет функции {name}")
            }
            E::AlreadyActive => "Виртуальная папка уже создана в этом процессе".into(),
            E::CreateFailed(name) => format!("usvfs не смог создать виртуальную папку {name}"),
            E::Cancelled => "Построение виртуальной папки отменено".into(),
            E::CustomOverwriteNotEnabled(p) => format!(
                "Мод для новых файлов этой программы ({}) отключён в профиле",
                p.display()
            ),
            other => format!("Ошибка виртуальной папки: {other}"),
        })
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> AppError {
        AppError(format!("Ошибка ввода-вывода: {e}"))
    }
}

fn pid_list(pids: &[u32]) -> String {
    pids.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}
