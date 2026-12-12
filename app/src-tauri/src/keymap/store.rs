//! `<instance>\dxmod\keymap.json`: the owner's choices of «Карта клавиш» for this build —
//! conflicts marked «Это задумано» and «возможно» candidates confirmed as keys (with their code
//! system) or rejected. Versioned; written with `write_durable`; a file that does not read is
//! treated as empty (and logged by the caller).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The file's format version.
pub const VERSION: u32 = 1;

/// The stored choices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Store {
    pub version: u32,
    /// `KeyConflict.id`s marked «Это задумано».
    pub ignored: BTreeSet<String>,
    /// «Возможно» candidates by binding id: `"dik"` / `"vk"` = a key in that system, `null` =
    /// «это не клавиша».
    pub confirmed: BTreeMap<String, Option<String>>,
}

pub fn path(dxmod: &Path) -> PathBuf {
    dxmod.join("keymap.json")
}

/// (size, write time ms) of the file, for cache checks.
pub fn stamp(dxmod: &Path) -> Option<(u64, i64)> {
    let m = std::fs::metadata(path(dxmod)).ok()?;
    let t = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    Some((m.len(), t))
}

/// Loads the store; `Err` (English) when the file exists but does not read.
pub fn load(dxmod: &Path) -> Result<Store, String> {
    let p = path(dxmod);
    let data = match std::fs::read(&p) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Store { version: VERSION, ..Store::default() }),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    if data.len() > 16 << 20 {
        return Err(format!("{}: too big", p.display()));
    }
    let text = String::from_utf8_lossy(&data);
    serde_json::from_str::<Store>(text.trim_start_matches('\u{feff}')).map_err(|e| format!("{}: {e}", p.display()))
}

/// Writes the store (temp + flush + rename).
pub fn save(dxmod: &Path, s: &Store) -> std::io::Result<()> {
    std::fs::create_dir_all(dxmod)?;
    let mut s = s.clone();
    s.version = VERSION;
    let data = serde_json::to_vec_pretty(&s).map_err(std::io::Error::other)?;
    crate::timeline::store::write_durable(&path(dxmod), &data)
}
