//! Safe relative paths for archive entries and plan destinations.
//!
//! - `..` and absolute paths (`/x`, `\x`, `C:x`, `//server`) are rejected: an archive or a
//!   FOMOD destination must never write outside its folder (zip-slip).
//! - Names Windows cannot store are repaired the way 7-Zip does: `< > : " | ? *` and control
//!   characters become `_` (a `:` would otherwise open an NTFS alternate data stream), trailing
//!   dots and spaces are dropped, device names (`CON`, `NUL`, `COM1`...) get a `_` prefix.
//! - `.` components and empty components (`a//b`) are dropped.

/// Why a path was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    /// Leading `/` or `\`, a drive (`C:`), or a UNC prefix.
    Absolute(String),
    /// A `..` component.
    Traversal(String),
}

impl PathError {
    /// Russian message for the UI.
    pub fn message(&self) -> String {
        match self {
            PathError::Absolute(p) => format!(
                "Архив содержит абсолютный путь «{p}»: такой файл записался бы вне папки мода. \
                 Установка отменена ради безопасности."
            ),
            PathError::Traversal(p) => format!(
                "Архив содержит путь с «..» («{p}»): такой файл записался бы вне папки мода. \
                 Установка отменена ради безопасности."
            ),
        }
    }
}

/// A cleaned path: `/`-separated, never empty, no `.`/`..`; `renamed` when a component had
/// to be changed for Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafePath {
    pub path: String,
    pub renamed: bool,
}

const DEVICE_NAMES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

fn is_device_name(component: &str) -> bool {
    // Windows ignores the extension: `nul.txt` is the NUL device too.
    let stem = component.split('.').next().unwrap_or(component).trim_end();
    let upper = stem.to_ascii_uppercase();
    if DEVICE_NAMES.contains(&upper.as_str()) {
        return true;
    }
    let b = upper.as_bytes();
    b.len() == 4
        && (upper.starts_with("COM") || upper.starts_with("LPT"))
        && b[3].is_ascii_digit()
}

/// Repairs one path component; returns it and whether it changed.
fn fix_component(c: &str) -> (String, bool) {
    let mut out: String = c
        .chars()
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            ch if (ch as u32) < 0x20 => '_',
            ch => ch,
        })
        .collect();
    let trimmed_len = out.trim_end_matches([' ', '.']).len();
    out.truncate(trimmed_len);
    if out.is_empty() {
        out.push('_');
    }
    if is_device_name(&out) {
        out.insert(0, '_');
    }
    let changed = out != c;
    (out, changed)
}

/// Cleans an archive entry name or a plan destination. `Ok(None)` for a name without any
/// component (`./`, `/` alone is absolute and refused).
pub fn sanitize(raw: &str) -> Result<Option<SafePath>, PathError> {
    let unified = raw.replace('\\', "/");
    let bytes = unified.as_bytes();
    if unified.starts_with('/')
        || (bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic())
    {
        return Err(PathError::Absolute(raw.to_string()));
    }
    let mut parts: Vec<String> = Vec::new();
    let mut renamed = false;
    for c in unified.split('/') {
        match c {
            "" | "." => continue,
            ".." => return Err(PathError::Traversal(raw.to_string())),
            c => {
                // "..." or ". ." are not traversal on Windows but become empty: repaired.
                let (fixed, changed) = fix_component(c);
                renamed |= changed;
                parts.push(fixed);
            }
        }
    }
    if parts.is_empty() {
        return Ok(None);
    }
    Ok(Some(SafePath {
        path: parts.join("/"),
        renamed,
    }))
}

/// Checks a mod folder name the user typed (MO2 `fixDirectoryName` plus our rules).
/// Returns the trimmed name or a Russian error.
pub fn validate_mod_name(name: &str) -> Result<String, String> {
    let collapsed: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = collapsed.trim_end_matches('.').trim().to_string();
    if name.is_empty() {
        return Err("Укажите имя мода.".into());
    }
    if let Some(bad) = name
        .chars()
        .find(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (*c as u32) < 0x20)
    {
        return Err(format!(
            "Имя мода не может содержать символ «{bad}» (Windows не разрешает его в именах папок)."
        ));
    }
    if is_device_name(&name) {
        return Err(format!("«{name}» — зарезервированное имя Windows, выберите другое."));
    }
    let lower = name.to_lowercase();
    if lower == "overwrite" {
        return Err("Имя «overwrite» занято служебной папкой MO2.".into());
    }
    if lower.ends_with("_separator") {
        return Err("Имя, оканчивающееся на «_separator», MO2 считает разделителем.".into());
    }
    if name.chars().count() > 200 {
        return Err("Имя мода слишком длинное (больше 200 символов).".into());
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(raw: &str) -> String {
        sanitize(raw).unwrap().unwrap().path
    }

    #[test]
    fn traversal_and_absolute_are_refused() {
        assert!(matches!(sanitize("../evil.dll"), Err(PathError::Traversal(_))));
        assert!(matches!(sanitize("a/../../evil.dll"), Err(PathError::Traversal(_))));
        assert!(matches!(sanitize("a\\..\\b"), Err(PathError::Traversal(_))));
        assert!(matches!(sanitize("/etc/passwd"), Err(PathError::Absolute(_))));
        assert!(matches!(sanitize("\\Windows\\x"), Err(PathError::Absolute(_))));
        assert!(matches!(sanitize("C:/Windows/x"), Err(PathError::Absolute(_))));
        assert!(matches!(sanitize("c:x"), Err(PathError::Absolute(_))));
        assert!(matches!(sanitize("//server/share/x"), Err(PathError::Absolute(_))));
        assert!(sanitize("./").unwrap().is_none());
        assert_eq!(ok("./meshes//a.nif"), "meshes/a.nif");
        assert!(PathError::Traversal("../x".into()).message().contains(".."));
    }

    #[test]
    fn windows_invalid_names_are_repaired() {
        assert_eq!(ok("ab:c/d?.txt"), "ab_c/d_.txt");
        assert_eq!(ok("dir. /file. "), "dir/file");
        assert_eq!(ok("x/CON"), "x/_CON");
        assert_eq!(ok("x/nul.txt"), "x/_nul.txt");
        assert_eq!(ok("x/COM1.dds"), "x/_COM1.dds");
        assert_eq!(ok("x/COMMON.dds"), "x/COMMON.dds");
        assert_eq!(ok("x/..."), "x/_");
        assert_eq!(ok("x/\u{1}y"), "x/_y");
        assert!(sanitize("ab:c").unwrap().unwrap().renamed);
        assert!(!sanitize("Textures/Тест.dds").unwrap().unwrap().renamed);
    }

    #[test]
    fn mod_names() {
        assert_eq!(validate_mod_name("  My   Mod. ").unwrap(), "My Mod");
        assert!(validate_mod_name("a/b").is_err());
        assert!(validate_mod_name("Overwrite").is_err());
        assert!(validate_mod_name("Gameplay_separator").is_err());
        assert!(validate_mod_name("CON").is_err());
        assert!(validate_mod_name("   ").is_err());
        assert!(validate_mod_name("Мод: v2").unwrap_err().contains(":"));
    }
}
