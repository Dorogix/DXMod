//! UTF-16 conversion and Windows path helpers.
//!
//! usvfs takes UTF-16 paths and the Documents folder here is OneDrive + Cyrillic, so paths stay
//! `OsStr`-based end to end and are only converted at the FFI boundary.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

use crate::error::{Error, Result};

/// NUL-terminated UTF-16 copy of `s`. Fails on interior NUL.
pub(crate) fn wide(s: &OsStr) -> Result<Vec<u16>> {
    let mut v: Vec<u16> = s.encode_wide().collect();
    if v.contains(&0) {
        return Err(Error::InteriorNul(s.to_string_lossy().into_owned()));
    }
    v.push(0);
    Ok(v)
}

/// NUL-terminated UTF-16 copy of a path.
pub(crate) fn wide_path(p: &Path) -> Result<Vec<u16>> {
    wide(p.as_os_str())
}

/// Reads a NUL-terminated UTF-16 string.
///
/// # Safety
/// `ptr` must point to a valid NUL-terminated UTF-16 buffer.
pub(crate) unsafe fn from_wide_ptr(ptr: *const u16) -> OsString {
    if ptr.is_null() {
        return OsString::new();
    }
    let mut len = 0usize;
    // SAFETY: the caller guarantees NUL termination.
    unsafe {
        while *ptr.add(len) != 0 {
            len += 1;
        }
        OsString::from_wide(std::slice::from_raw_parts(ptr, len))
    }
}

/// Reads a UTF-16 buffer up to the first NUL (or the whole slice).
pub(crate) fn from_wide_buf(buf: &[u16]) -> OsString {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..end])
}

/// Absolute path with backslashes and no trailing separator (except for a drive root like `C:\`).
///
/// This is the form usvfs gets: MO2 passes absolute paths, usvfs appends `\` itself.
/// The path is not canonicalized, so no `\\?\` prefix is added and links are not resolved.
pub fn normalize_path(p: &Path) -> Result<PathBuf> {
    if !p.is_absolute() {
        return Err(Error::RelativePath(p.to_path_buf()));
    }
    let units: Vec<u16> = p
        .as_os_str()
        .encode_wide()
        .map(|c| {
            if c == u16::from(b'/') {
                u16::from(b'\\')
            } else {
                c
            }
        })
        .collect();
    let mut s = OsString::from_wide(&units);
    // Strip trailing separators, but keep the one of a root such as `C:\` or `\\server\share\`.
    loop {
        let path = Path::new(&s);
        let is_root = path.parent().is_none();
        let w: Vec<u16> = s.encode_wide().collect();
        if !is_root && w.len() > 1 && w.last() == Some(&u16::from(b'\\')) {
            s = OsString::from_wide(&w[..w.len() - 1]);
        } else {
            break;
        }
    }
    Ok(PathBuf::from(s))
}

/// Lower-cased string form of a path for case-insensitive comparisons (Windows semantics).
pub(crate) fn fold(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_lowercase()
}

/// Case-insensitive path equality after separator normalization.
pub(crate) fn path_eq(a: &Path, b: &Path) -> bool {
    trim_sep(&fold(a)) == trim_sep(&fold(b))
}

fn trim_sep(s: &str) -> &str {
    let t = s.trim_end_matches('\\');
    if t.ends_with(':') { s } else { t }
}

/// If `path` lies inside `dir` (case-insensitive), returns the remainder without a leading
/// separator (`""` when `path == dir`).
pub(crate) fn strip_prefix_ci(path: &Path, dir: &Path) -> Option<PathBuf> {
    let p = fold(path);
    let d = fold(dir);
    let d = d.trim_end_matches('\\');
    if p.len() < d.len() || !p.is_char_boundary(d.len()) || &p[..d.len()] != d {
        return None;
    }
    let rest_folded = &p[d.len()..];
    if !(rest_folded.is_empty() || rest_folded.starts_with('\\')) {
        return None;
    }
    // Map back to the original (non-folded) spelling by component count.
    let dir_components = dir.components().filter(is_named).count();
    let rest: PathBuf = path
        .components()
        .filter(is_named)
        .skip(dir_components)
        .collect();
    Some(rest)
}

fn is_named(c: &Component<'_>) -> bool {
    matches!(c, Component::Normal(_))
}

/// True when `path` is `dir` itself or lies inside it (case-insensitive).
pub(crate) fn is_within(path: &Path, dir: &Path) -> bool {
    strip_prefix_ci(path, dir).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_trailing_and_slashes() {
        let p = normalize_path(Path::new("D:/TrueAE/Stock Game/data/")).unwrap();
        assert_eq!(p, PathBuf::from(r"D:\TrueAE\Stock Game\data"));
        let root = normalize_path(Path::new(r"C:\")).unwrap();
        assert_eq!(root, PathBuf::from(r"C:\"));
        assert!(normalize_path(Path::new(r"relative\x")).is_err());
    }

    #[test]
    fn prefix_case_insensitive() {
        let rest = strip_prefix_ci(
            Path::new(r"D:\Inst\MODS\BodySlide\CalienteTools\x.exe"),
            Path::new(r"d:\inst\mods\"),
        )
        .unwrap();
        assert_eq!(rest, PathBuf::from(r"BodySlide\CalienteTools\x.exe"));
        assert!(
            strip_prefix_ci(Path::new(r"D:\Inst\modsX\a"), Path::new(r"D:\Inst\mods")).is_none()
        );
        assert_eq!(
            strip_prefix_ci(Path::new(r"D:\Inst\mods"), Path::new(r"D:\Inst\mods")).unwrap(),
            PathBuf::new()
        );
        assert!(path_eq(
            Path::new(r"C:\Users\Документы\"),
            Path::new("c:/users/документы")
        ));
    }
}
