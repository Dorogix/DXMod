//! The `nxm://` handler on removal. DXMod can register itself for `nxm://` links (the «Mod
//! Manager Download» button on Nexus Mods) in `HKCU\Software\Classes\nxm`; before that it saves
//! the whole previous key (e.g. Vortex's) to `dxmod-data\nxm-handler.json`
//! (`app\src-tauri\src\os_integration.rs`, `HandlerRecord`). Removing DXMod must not leave links
//! pointing at a deleted exe:
//!
//! * the key runs a program from the folder being removed — the saved previous key comes back
//!   exactly ([`NxmOutcome::Restored`]), or, with nothing saved, the key goes
//!   ([`NxmOutcome::Removed`]);
//! * the key runs anything else (another program took the links over, or DXMod never had them)
//!   — it is left alone (`None`).
//!
//! The record is read before `dxmod-data` is removed ([`read_saved`]). `UserChoice` and
//! `HKLM\Software\Classes\nxm` are never touched (DXMod never writes them).

use std::borrow::Cow;
use std::io;
use std::path::Path;

use serde::Deserialize;
use winreg::enums::*;
use winreg::{RegKey, RegValue};

use crate::env::SetupEnv;
use crate::model::NxmOutcome;
use crate::paths::fold;
use crate::payload::DATA_DIR;

/// The record of the replaced handler inside `dxmod-data` (`os_integration::RECORD_FILE`).
pub const RECORD_FILE: &str = "nxm-handler.json";

const NXM: &str = "nxm";
const COMMAND: &str = r"shell\open\command";

/// One raw registry value of a saved key: `type` is the `REG_*` code, `data` the bytes in base64.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ValueEntry {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: u32,
    pub data: String,
}

/// One key of a saved snapshot: path relative to `nxm` (`""` = `nxm` itself).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KeyEntry {
    pub path: String,
    #[serde(default)]
    pub values: Vec<ValueEntry>,
}

/// The whole saved `nxm` key, parents before children.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KeySnapshot {
    pub keys: Vec<KeyEntry>,
}

/// The fields of `nxm-handler.json` the removal needs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandlerRecord {
    /// The previous `HKCU\Software\Classes\nxm`; `null` = there was none.
    #[serde(default)]
    pub previous_key: Option<KeySnapshot>,
}

/// What `dxmod-data` says about the handler DXMod replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// No record (DXMod never took the links, or the data folder is gone).
    Nothing,
    Record(HandlerRecord),
    /// The record is there but unreadable: nothing to restore.
    Damaged,
}

/// Reads `<dir>\dxmod-data\nxm-handler.json` (before the data folder goes).
pub fn read_saved(dir: &Path) -> Saved {
    let path = dir.join(DATA_DIR).join(RECORD_FILE);
    match std::fs::read(&path) {
        Err(_) => Saved::Nothing,
        Ok(bytes) => serde_json::from_slice(&bytes).map(Saved::Record).unwrap_or(Saved::Damaged),
    }
}

fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}

fn nxm_key(env: &SetupEnv) -> String {
    format!(r"{}\{NXM}", env.classes_key)
}

/// `<classes>\nxm\shell\open\command` `(Default)`, when it is a string.
pub fn command(env: &SetupEnv) -> Option<String> {
    hkcu().open_subkey(format!(r"{}\{COMMAND}", nxm_key(env))).ok()?.get_value::<String, _>("").ok()
}

/// The command runs a program from inside `dir`: `"<dir>\…" "%1"` or `<dir>\… %1` (case and
/// `/` ignored, a `\\?\` prefix too).
pub fn runs_from(command: &str, dir: &Path) -> bool {
    let cmd = fold(command.trim().trim_start_matches('"')).replace('/', "\\");
    let cmd = cmd.strip_prefix(r"\\?\").unwrap_or(&cmd);
    let base = fold(dir.to_string_lossy().trim_end_matches('\\')).replace('/', "\\");
    let base = base.strip_prefix(r"\\?\").unwrap_or(&base);
    !base.is_empty() && cmd.starts_with(&format!("{base}\\"))
}

/// The `(Default)` command of a saved snapshot.
fn snapshot_command(snap: &KeySnapshot) -> Option<String> {
    let key = snap.keys.iter().find(|k| k.path.eq_ignore_ascii_case(COMMAND))?;
    let v = key.values.iter().find(|v| v.name.is_empty())?;
    if v.kind != 1 && v.kind != 2 {
        return None;
    }
    let bytes = b64_decode(&v.data)?;
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    Some(String::from_utf16_lossy(&units[..end]))
}

/// On removal of DXMod from `dir`: puts the replaced handler back or removes DXMod's key, when
/// the links run a program from `dir`. `Err` is the Russian reason (the key may be gone then).
pub fn release(dir: &Path, env: &SetupEnv, saved: &Saved) -> Result<Option<NxmOutcome>, String> {
    let Some(current) = command(env) else {
        return Ok(None);
    };
    if !runs_from(&current, dir) {
        return Ok(None);
    }
    env.guard_write();
    // A saved key that itself runs this folder (an old copy of DXMod here) is nothing to go back to.
    let previous = match saved {
        Saved::Record(r) => r
            .previous_key
            .as_ref()
            .filter(|k| !snapshot_command(k).is_some_and(|c| runs_from(&c, dir))),
        Saved::Nothing | Saved::Damaged => None,
    };
    delete_tree(env).map_err(|e| format!("не удалось убрать DXMod из обработчика ссылок nxm ({e})"))?;
    let outcome = match previous {
        Some(snap) => {
            write_tree(env, snap).map_err(|e| format!("не удалось вернуть прежний обработчик ссылок nxm ({e})"))?;
            NxmOutcome::Restored
        }
        None => NxmOutcome::Removed,
    };
    if !env.is_test_root() {
        notify_association_changed();
    }
    Ok(Some(outcome))
}

fn delete_tree(env: &SetupEnv) -> io::Result<()> {
    match hkcu().delete_subkey_all(nxm_key(env)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn reg_type(code: u32) -> Option<RegType> {
    Some(match code {
        0 => REG_NONE,
        1 => REG_SZ,
        2 => REG_EXPAND_SZ,
        3 => REG_BINARY,
        4 => REG_DWORD,
        5 => REG_DWORD_BIG_ENDIAN,
        6 => REG_LINK,
        7 => REG_MULTI_SZ,
        8 => REG_RESOURCE_LIST,
        9 => REG_FULL_RESOURCE_DESCRIPTOR,
        10 => REG_RESOURCE_REQUIREMENTS_LIST,
        11 => REG_QWORD,
        _ => return None,
    })
}

/// Creates `<classes>\nxm` from the snapshot (keys parents first, values raw). A path with `..`
/// or a leading `\` never leaves the `nxm` key.
fn write_tree(env: &SetupEnv, snap: &KeySnapshot) -> io::Result<()> {
    let base = nxm_key(env);
    for entry in &snap.keys {
        if entry.path.split('\\').any(|part| part == "..") || entry.path.starts_with('\\') {
            return Err(io::Error::other(format!("недопустимый путь раздела «{}»", entry.path)));
        }
        let path = if entry.path.is_empty() { base.clone() } else { format!(r"{base}\{}", entry.path) };
        let (key, _) = hkcu().create_subkey(&path)?;
        for v in &entry.values {
            let vtype = reg_type(v.kind).ok_or_else(|| io::Error::other(format!("неизвестный тип значения {}", v.kind)))?;
            let bytes = b64_decode(&v.data).ok_or_else(|| io::Error::other("значение повреждено"))?;
            key.set_raw_value(&v.name, &RegValue { bytes: Cow::Owned(bytes), vtype })?;
        }
    }
    Ok(())
}

/// Standard base64 (with or without `=` padding); `None` on anything else.
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    }
    let s = s.trim_end_matches('=').as_bytes();
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for chunk in s.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c)? << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..chunk.len() - 1]);
    }
    Some(out)
}

/// Tells Explorer that associations changed (as the app does after writing the handler).
fn notify_association_changed() {
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
    // SAFETY: SHCNE_ASSOCCHANGED takes no items; both item pointers may be null.
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_and_commands() {
        assert_eq!(b64_decode("TWFu").unwrap(), b"Man");
        assert_eq!(b64_decode("TWE=").unwrap(), b"Ma");
        assert_eq!(b64_decode("TQ==").unwrap(), b"M");
        assert_eq!(b64_decode("").unwrap(), b"");
        assert!(b64_decode("T").is_none());
        assert!(b64_decode("T!==").is_none());

        let dir = Path::new(r"D:\Program Files\DXMod");
        assert!(runs_from(r#""D:\Program Files\DXMod\DXMod.exe" "%1""#, dir));
        assert!(runs_from(r#""d:\program files\dxmod\DXMod.exe" "%1""#, Path::new(r"D:\Program Files\DXMod\")));
        assert!(runs_from(r#"D:/Program Files/DXMod/DXMod.exe %1"#, dir));
        assert!(runs_from(r#""\\?\D:\Program Files\DXMod\DXMod.exe" "%1""#, dir));
        assert!(!runs_from(r#""D:\Program Files\DXMod2\DXMod.exe" "%1""#, dir));
        assert!(!runs_from(r#""C:\Vortex\Vortex.exe" -d "%1""#, dir));
        assert!(!runs_from("", Path::new("")));
    }
}
