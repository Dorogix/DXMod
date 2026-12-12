//! The «Программы и компоненты» entry of DXMod under HKCU (or a test root, see [`crate::env`]).

use std::io;

use winreg::RegKey;
use winreg::RegValue;
use winreg::enums::HKEY_CURRENT_USER;

use crate::env::SetupEnv;

/// The values DXMod writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallEntry {
    pub version: String,
    pub dir: String,
    pub estimated_size_kb: u32,
}

impl UninstallEntry {
    /// `DisplayIcon`: the program itself.
    pub fn display_icon(&self) -> String {
        format!(r"{}\{}", self.dir, crate::payload::MAIN_EXE)
    }

    /// `UninstallString`: the uninstaller in the program folder, quoted.
    pub fn uninstall_string(&self) -> String {
        format!(r#""{}\{}""#, self.dir, crate::payload::UNINSTALLER)
    }
}

/// The values of a key as they were (for putting them back).
pub type Snapshot = Option<Vec<(String, RegValue<'static>)>>;

fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}

/// (install folder, version) of the entry, when there is one with a folder.
pub fn read_installed(env: &SetupEnv) -> Option<(String, String)> {
    let key = hkcu().open_subkey(&env.uninstall_key).ok()?;
    let dir: String = key.get_value("InstallLocation").ok()?;
    let dir = dir.trim().trim_matches('"').trim_end_matches('\\').to_string();
    if dir.is_empty() {
        return None;
    }
    let version: String = key.get_value("DisplayVersion").unwrap_or_default();
    Some((dir, version))
}

/// All values of the entry, or `None` when there is no entry.
pub fn snapshot(env: &SetupEnv) -> io::Result<Snapshot> {
    match hkcu().open_subkey(&env.uninstall_key) {
        Ok(key) => Ok(Some(key.enum_values().collect::<io::Result<Vec<_>>>()?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Puts the entry back as [`snapshot`] saw it (removes it when there was none).
pub fn restore(env: &SetupEnv, snap: &Snapshot) -> io::Result<()> {
    env.guard_write();
    match snap {
        None => delete(env),
        Some(values) => {
            let (key, _) = hkcu().create_subkey(&env.uninstall_key)?;
            let now: Vec<String> = key.enum_values().filter_map(|v| v.ok().map(|(n, _)| n)).collect();
            for name in now {
                if !values.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                    key.delete_value(&name)?;
                }
            }
            for (name, value) in values {
                key.set_raw_value(name, value)?;
            }
            Ok(())
        }
    }
}

/// Writes the entry (creates or updates it).
pub fn write(env: &SetupEnv, e: &UninstallEntry) -> io::Result<()> {
    env.guard_write();
    let (key, _) = hkcu().create_subkey(&env.uninstall_key)?;
    key.set_value("DisplayName", &"DXMod")?;
    key.set_value("DisplayVersion", &e.version)?;
    key.set_value("Publisher", &"DoryX")?;
    key.set_value("InstallLocation", &e.dir)?;
    key.set_value("DisplayIcon", &e.display_icon())?;
    key.set_value("EstimatedSize", &e.estimated_size_kb)?;
    key.set_value("UninstallString", &e.uninstall_string())?;
    key.set_value("NoModify", &1u32)?;
    key.set_value("NoRepair", &1u32)?;
    Ok(())
}

/// Removes the entry (no entry is fine).
pub fn delete(env: &SetupEnv) -> io::Result<()> {
    env.guard_write();
    match hkcu().delete_subkey_all(&env.uninstall_key) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Removes a whole test root `HKCU\Software\DXModTest\<id>` (tests and sandboxes only).
pub fn delete_test_root(env: &SetupEnv) -> io::Result<()> {
    let Some(root) = env.test_root_key() else {
        return Err(io::Error::other("not a test root"));
    };
    match hkcu().delete_subkey_all(&root) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// A value of the entry as text (tests and checks).
pub fn get_string(env: &SetupEnv, name: &str) -> Option<String> {
    hkcu().open_subkey(&env.uninstall_key).ok()?.get_value(name).ok()
}

/// A DWORD value of the entry (tests and checks).
pub fn get_u32(env: &SetupEnv, name: &str) -> Option<u32> {
    hkcu().open_subkey(&env.uninstall_key).ok()?.get_value(name).ok()
}
