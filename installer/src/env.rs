//! Where the installer writes outside the program folder: the «Программы и компоненты» entry
//! (`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\DXMod`), the desktop and the «Пуск»
//! programs folder, and on removal the `nxm://` handler (`HKCU\Software\Classes\nxm`, see
//! [`crate::nxm`]). A test or a sandbox run gets private stand-ins: the keys
//! `HKCU\Software\DXModTest\<id>\Uninstall\DXMod` and `HKCU\Software\DXModTest\<id>\Classes` and its
//! own two folders. In a test build the real locations are refused outright.

use std::path::{Path, PathBuf};

/// The real «Программы и компоненты» entry of DXMod under HKCU.
pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\DXMod";

/// The real classes of the current user (the `nxm` key DXMod may have written lives there).
pub const CLASSES_KEY: &str = r"Software\Classes";

/// Prefix of every key a test or sandbox run may write: `HKCU\Software\DXModTest\<id>\...`
/// (the same root the app's tests use).
pub const TEST_ROOT_PREFIX: &str = r"Software\DXModTest\";

/// A sandbox run (live checks): `DXMOD_SETUP_SANDBOX=<folder>` puts the registry entry under
/// `HKCU\Software\DXModTest\setup-<folder name>` and the shortcuts into `<folder>\Desktop` and
/// `<folder>\Programs`; the window cache of the setup goes to `<folder>\webview`.
pub const SANDBOX_ENV: &str = "DXMOD_SETUP_SANDBOX";

/// The setup's view of the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupEnv {
    /// Path of the DXMod entry under HKCU.
    pub uninstall_key: String,
    /// Path of the user classes under HKCU (`<classes>\nxm` is the `nxm://` handler).
    pub classes_key: String,
    /// Desktop folder for the «DXMod» shortcut.
    pub desktop: Option<PathBuf>,
    /// «Пуск» programs folder for the «DXMod» shortcut.
    pub programs: Option<PathBuf>,
    /// This setup exe (the uninstaller is copied from it).
    pub own_exe: PathBuf,
    /// Sandbox folder, when running in one.
    pub sandbox: Option<PathBuf>,
}

/// Letters, digits, `-`, `_`, `.` only (a registry key name of a test root).
pub fn sanitize_id(id: &str) -> String {
    let s: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(64)
        .collect();
    if s.trim_matches('.').is_empty() { "x".into() } else { s }
}

impl SetupEnv {
    /// The real locations, unless `DXMOD_SETUP_SANDBOX` asks for a sandbox.
    pub fn for_process(own_exe: PathBuf) -> SetupEnv {
        if let Some(dir) = std::env::var_os(SANDBOX_ENV).filter(|d| !d.is_empty()) {
            return SetupEnv::sandbox(Path::new(&dir), own_exe);
        }
        SetupEnv::system(own_exe)
    }

    /// The real HKCU entry, desktop and «Пуск». Never in a test build.
    pub fn system(own_exe: PathBuf) -> SetupEnv {
        if cfg!(test) {
            panic!("tests must not touch the real Uninstall key or shortcuts");
        }
        SetupEnv {
            uninstall_key: UNINSTALL_KEY.into(),
            classes_key: CLASSES_KEY.into(),
            desktop: crate::system::desktop_dir(),
            programs: crate::system::programs_dir(),
            own_exe,
            sandbox: None,
        }
    }

    /// Private stand-ins under `dir` and `HKCU\Software\DXModTest\setup-<name of dir>`.
    pub fn sandbox(dir: &Path, own_exe: PathBuf) -> SetupEnv {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        SetupEnv::test_root(&format!("setup-{name}"), dir, own_exe)
    }

    /// Private stand-ins: keys `HKCU\Software\DXModTest\<id>\Uninstall\DXMod` and
    /// `HKCU\Software\DXModTest\<id>\Classes`, shortcuts in `<dir>\Desktop` and `<dir>\Programs`.
    pub fn test_root(id: &str, dir: &Path, own_exe: PathBuf) -> SetupEnv {
        let id = sanitize_id(id);
        SetupEnv {
            uninstall_key: format!(r"{TEST_ROOT_PREFIX}{id}\Uninstall\DXMod"),
            classes_key: format!(r"{TEST_ROOT_PREFIX}{id}\Classes"),
            desktop: Some(dir.join("Desktop")),
            programs: Some(dir.join("Programs")),
            own_exe,
            sandbox: Some(dir.to_path_buf()),
        }
    }

    /// Writes go to a private test root (both keys, the same root).
    pub fn is_test_root(&self) -> bool {
        let private = |k: &str| k.starts_with(TEST_ROOT_PREFIX) && !k[TEST_ROOT_PREFIX.len()..].contains("..");
        let root = |k: &str| k[TEST_ROOT_PREFIX.len()..].split('\\').next().map(str::to_string);
        private(&self.uninstall_key)
            && private(&self.classes_key)
            && root(&self.uninstall_key) == root(&self.classes_key)
    }

    /// The test root key itself (`Software\DXModTest\<id>`), for cleaning up.
    pub fn test_root_key(&self) -> Option<String> {
        if !self.is_test_root() {
            return None;
        }
        let rest = &self.uninstall_key[TEST_ROOT_PREFIX.len()..];
        let id = rest.split('\\').next()?;
        Some(format!("{TEST_ROOT_PREFIX}{id}"))
    }

    /// A test build may only write test roots (the last line of defence for the real key).
    pub fn guard_write(&self) {
        assert!(
            !cfg!(test) || self.is_test_root(),
            "test build tried to write {}",
            self.uninstall_key
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_and_test_roots_stay_private() {
        let env = SetupEnv::sandbox(Path::new(r"D:\x\try\sandbox"), PathBuf::from(r"D:\x\s.exe"));
        assert_eq!(env.uninstall_key, r"Software\DXModTest\setup-sandbox\Uninstall\DXMod");
        assert_eq!(env.classes_key, r"Software\DXModTest\setup-sandbox\Classes");
        assert!(env.is_test_root());
        assert_eq!(env.test_root_key().as_deref(), Some(r"Software\DXModTest\setup-sandbox"));
        assert_eq!(env.desktop.as_deref(), Some(Path::new(r"D:\x\try\sandbox\Desktop")));
        assert_eq!(env.programs.as_deref(), Some(Path::new(r"D:\x\try\sandbox\Programs")));
        let odd = SetupEnv::test_root(r"..\..\Microsoft", Path::new(r"D:\t"), PathBuf::new());
        assert_eq!(odd.uninstall_key, r"Software\DXModTest\....Microsoft\Uninstall\DXMod");
        assert!(!odd.is_test_root(), "a `..` in the id is refused");
        let mixed = SetupEnv { classes_key: CLASSES_KEY.into(), ..env.clone() };
        assert!(!mixed.is_test_root(), "the real classes with a test entry is not a test root");
        assert_eq!(sanitize_id("..."), "x");
    }

    #[test]
    #[should_panic(expected = "tests must not touch")]
    fn the_real_locations_are_refused_in_tests() {
        let _ = SetupEnv::system(PathBuf::new());
    }
}
