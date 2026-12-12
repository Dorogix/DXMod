//! `<program folder>\uninstall.json`: what the setup installed, so that removal touches only
//! that (never `dxmod-data` unless asked, never anything else in the folder).

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::payload::MANIFEST;

/// A shortcut the setup created, with the SHA-256 of the `.lnk` as written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutRecord {
    pub path: String,
    pub sha256: String,
}

/// The list of installed files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub product: String,
    pub version: String,
    /// Relative names with `\`, the uninstaller included.
    pub files: Vec<String>,
    #[serde(default)]
    pub shortcuts: Vec<ShortcutRecord>,
}

impl Manifest {
    /// The listed files that are safe to touch: inside the folder, not `dxmod-data`, not the
    /// list itself.
    pub fn safe_files(&self) -> Vec<String> {
        self.files
            .iter()
            .filter_map(|f| paths::safe_rel(f))
            .filter(|f| !paths::is_data_rel(f) && paths::fold(f) != paths::fold(MANIFEST))
            .collect()
    }

    /// `.exe` names among the files (to see whether something runs from the folder).
    pub fn exe_names(&self) -> Vec<String> {
        exe_names(self.files.iter().map(String::as_str))
    }
}

/// File names ending in `.exe` among `rels`, plus `DXMod.exe`.
pub fn exe_names<'a>(rels: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out = vec![crate::payload::MAIN_EXE.to_string()];
    for r in rels {
        let name = r.rsplit('\\').next().unwrap_or(r);
        if paths::fold(name).ends_with(".exe") && !out.iter().any(|o| paths::fold(o) == paths::fold(name)) {
            out.push(name.to_string());
        }
    }
    out
}

/// The `product` of our list: an `uninstall.json` naming anything else is not DXMod's.
pub const PRODUCT: &str = "DXMod";

/// Reads `<dir>\uninstall.json`. A file of another product (or no product) is `InvalidData`:
/// it is someone else's list, and nothing in it may be removed or updated by DXMod.
pub fn read(dir: &Path) -> io::Result<Manifest> {
    let bytes = std::fs::read(dir.join(MANIFEST))?;
    let m: Manifest = serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if m.product != PRODUCT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("uninstall.json of another product: {:?}", m.product),
        ));
    }
    Ok(m)
}

/// The JSON text of a manifest.
pub fn to_bytes(m: &Manifest) -> Vec<u8> {
    let mut v = serde_json::to_vec_pretty(m).unwrap_or_default();
    v.push(b'\n');
    v
}
