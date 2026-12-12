//! Lexical path helpers. MO2 stores paths with `/` or `\`, relative (`./mods/...`) or
//! absolute; these turn them into clean absolute `PathBuf`s without touching the disk
//! (no `canonicalize`, which would add `\\?\` prefixes and resolve junctions).

use std::path::{Component, Path, PathBuf};

/// Removes `.` components and resolves `..` lexically; separators become native.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Resolves `raw` (as stored by MO2) against `base` when it is relative.
pub fn resolve_relative(base: &Path, raw: &str) -> PathBuf {
    let raw = raw.trim();
    let p = Path::new(raw);
    if p.is_absolute() {
        normalize(p)
    } else {
        // `join` also handles drive-relative `\foo` (keeps base's drive).
        normalize(&base.join(p))
    }
}

/// Makes `path` absolute against the current directory (lexically) and normalizes it.
pub fn absolute(path: &Path) -> PathBuf {
    match std::path::absolute(path) {
        Ok(p) => normalize(&p),
        Err(_) => normalize(path),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn resolves_mo2_style_paths() {
        let base = Path::new(r"D:\TrueAE\INST");
        assert_eq!(
            resolve_relative(base, "./Stock Game/skse64_loader.exe"),
            PathBuf::from(r"D:\TrueAE\INST\Stock Game\skse64_loader.exe")
        );
        assert_eq!(
            resolve_relative(base, r".\tools\Mopy"),
            PathBuf::from(r"D:\TrueAE\INST\tools\Mopy")
        );
        assert_eq!(
            resolve_relative(base, "E:/Games/SteamLibrary/SkyrimSE.exe"),
            PathBuf::from(r"E:\Games\SteamLibrary\SkyrimSE.exe")
        );
        assert_eq!(
            resolve_relative(base, "../x"),
            PathBuf::from(r"D:\TrueAE\x")
        );
    }
}
