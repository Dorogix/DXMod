//! Folder names: normalizing what the user typed, comparing paths the way Windows does
//! (case-insensitive), safe relative names of installed files, sizes in Russian.

use std::path::{Component, Path, PathBuf};

/// Longest accepted install folder. DXMod's own files are short, but `dxmod-data` holds the
/// window cache of WebView2 with deep names; past ~260 characters older tools fail.
pub const MAX_DIR_LEN: usize = 180;

/// Windows-style case folding for comparisons (NTFS names are case-insensitive).
pub fn fold(s: &str) -> String {
    s.to_lowercase()
}

/// `a` and `b` name the same path (case-insensitive, trailing `\` ignored).
pub fn same_path(a: &Path, b: &Path) -> bool {
    let a = a.to_string_lossy();
    let b = b.to_string_lossy();
    fold(a.trim_end_matches('\\')) == fold(b.trim_end_matches('\\'))
}

/// `path` is `base` or lies inside it (case-insensitive, whole components only).
pub fn is_same_or_inside(path: &Path, base: &Path) -> bool {
    let p = fold(path.to_string_lossy().trim_end_matches('\\'));
    let b = fold(base.to_string_lossy().trim_end_matches('\\'));
    if b.is_empty() {
        return false;
    }
    p == b || p.starts_with(&format!("{b}\\"))
}

/// The folder typed or picked by the user as `X:\a\b`: quotes and spaces around it dropped,
/// `/` → `\`, `.` and `..` resolved, trailing dots and spaces of names dropped (Windows does the
/// same), the drive letter upper-case, no trailing `\`. The error is the Russian reason.
pub fn normalize_dir(input: &str) -> Result<String, String> {
    let s = input.trim().trim_matches('"').trim();
    if s.is_empty() {
        return Err("Укажите папку для установки.".into());
    }
    let mut s = s.replace('/', "\\");
    // An extended-length prefix from a picker or a pasted path: `\\?\D:\x` is `D:\x`.
    if let Some(rest) = s.strip_prefix("\\\\?\\")
        && rest.as_bytes().get(1) == Some(&b':')
    {
        s = rest.to_string();
    }
    if s.starts_with("\\\\") {
        return Err("Сетевые папки не подходят — выберите папку на диске этого компьютера.".into());
    }
    let b = s.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
        return Err("Укажите полный путь с буквой диска, например «D:\\Program Files\\DXMod».".into());
    }
    let drive = (b[0] as char).to_ascii_uppercase();
    let mut parts: Vec<String> = Vec::new();
    for comp in s[3..].split('\\') {
        match comp {
            "" | "." => continue,
            ".." => {
                parts.pop();
                continue;
            }
            _ => {}
        }
        let name = comp.trim_end_matches([' ', '.']);
        if name.is_empty() {
            continue;
        }
        if name
            .chars()
            .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || (c as u32) < 32)
        {
            return Err("В пути есть недопустимые символы: < > : \" | ? *".into());
        }
        if is_reserved_name(name) {
            return Err(format!("«{name}» — имя, занятое Windows. Выберите другое."));
        }
        parts.push(name.to_string());
    }
    if parts.is_empty() {
        return Err(format!(
            "Выберите папку, а не весь диск {drive}: — например «{drive}:\\Program Files\\DXMod»."
        ));
    }
    let out = format!("{drive}:\\{}", parts.join("\\"));
    if out.chars().count() > MAX_DIR_LEN {
        return Err("Слишком длинный путь — выберите папку покороче.".into());
    }
    Ok(out)
}

/// Device names Windows reserves in every folder (`CON`, `NUL`, `COM1`, `LPT1.txt`...).
fn is_reserved_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base.as_bytes()[3].is_ascii_digit()
            && base.as_bytes()[3] != b'0')
}

/// A relative file name of the install (`usvfs\usvfs_x64.dll`), or `None` when it could leave
/// the folder: absolute, with a drive, `..`, empty parts, characters Windows refuses.
pub fn safe_rel(rel: &str) -> Option<String> {
    let rel = rel.replace('/', "\\");
    if rel.is_empty() || rel.starts_with('\\') || rel.contains(':') {
        return None;
    }
    let mut parts = Vec::new();
    for part in rel.split('\\') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with(['.', ' '])
            || part
                .chars()
                .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*') || (c as u32) < 32)
            || is_reserved_name(part)
        {
            return None;
        }
        parts.push(part);
    }
    Some(parts.join("\\"))
}

/// `rel` names something inside `dxmod-data` (never installed, never removed with the files).
pub fn is_data_rel(rel: &str) -> bool {
    let f = fold(rel);
    f == "dxmod-data" || f.starts_with("dxmod-data\\")
}

/// The relative name of a zip entry (`usvfs/x.dll` → `usvfs\x.dll`), when it is safe.
pub fn rel_of_enclosed(p: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for c in p.components() {
        match c {
            Component::Normal(n) => parts.push(n.to_str()?.to_string()),
            Component::CurDir => {}
            _ => return None,
        }
    }
    safe_rel(&parts.join("\\"))
}

/// The nearest folder of `path` that exists (itself included).
pub fn nearest_existing(path: &Path) -> Option<PathBuf> {
    path.ancestors().find(|p| p.is_dir()).map(Path::to_path_buf)
}

/// A size for people: «640 КБ», «7,5 МБ», «60 МБ», «1,2 ГБ».
pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    let (value, unit) = if b >= GB {
        (b / GB, "ГБ")
    } else if b >= MB {
        (b / MB, "МБ")
    } else {
        return format!("{} КБ", (b / KB).ceil().max(1.0) as u64);
    };
    if value < 10.0 {
        format!("{:.1} {unit}", value).replace('.', ",")
    } else {
        format!("{} {unit}", value.round() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_cleans_what_people_type() {
        assert_eq!(normalize_dir(r"  d:\Program Files\DXMod\ ").unwrap(), r"D:\Program Files\DXMod");
        assert_eq!(normalize_dir("\"D:/Games//DXMod/\"").unwrap(), r"D:\Games\DXMod");
        assert_eq!(normalize_dir(r"D:\Games\.\x\..\DXMod").unwrap(), r"D:\Games\DXMod");
        assert_eq!(normalize_dir(r"D:\Games\DXMod. .").unwrap(), r"D:\Games\DXMod");
        assert_eq!(normalize_dir(r"\\?\E:\Моды\DXMod").unwrap(), r"E:\Моды\DXMod");
        assert_eq!(normalize_dir(r"D:\..\..\DXMod").unwrap(), r"D:\DXMod");
    }

    #[test]
    fn normalize_refuses_what_cannot_be_a_folder() {
        for (input, needle) in [
            ("", "Укажите папку"),
            ("   ", "Укажите папку"),
            (r"\\server\share\DXMod", "Сетевые папки"),
            (r"DXMod", "полный путь"),
            (r"D:", "полный путь"),
            (r"D:DXMod", "полный путь"),
            (r"D:\", "не весь диск D:"),
            (r"d:\x\..", "не весь диск D:"),
            (r"D:\a|b", "недопустимые символы"),
            (r"D:\what?", "недопустимые символы"),
            (r"D:\con\DXMod", "занятое Windows"),
            (r"D:\x\LPT1.txt", "занятое Windows"),
        ] {
            let err = normalize_dir(input).expect_err(input);
            assert!(err.contains(needle), "{input:?}: {err}");
        }
        let long = format!(r"D:\{}", "a".repeat(MAX_DIR_LEN));
        assert!(normalize_dir(&long).unwrap_err().contains("длинный"));
        // COM0 and CONFIG are ordinary names.
        assert!(normalize_dir(r"D:\COM0\CONFIG").is_ok());
    }

    #[test]
    fn inside_compares_whole_names_without_case() {
        let base = Path::new(r"D:\Program Files\DXMod");
        assert!(is_same_or_inside(Path::new(r"d:\program files\dxmod"), base));
        assert!(is_same_or_inside(Path::new(r"D:\Program Files\DXMod\usvfs\x.dll"), base));
        assert!(!is_same_or_inside(Path::new(r"D:\Program Files\DXMod2"), base));
        assert!(is_same_or_inside(Path::new(r"D:\Моды\ДАННЫЕ"), Path::new(r"d:\моды")));
        assert!(same_path(Path::new(r"D:\X\"), Path::new(r"d:\x")));
    }

    #[test]
    fn relative_names_stay_inside() {
        assert_eq!(safe_rel("usvfs/usvfs_x64.dll").as_deref(), Some(r"usvfs\usvfs_x64.dll"));
        assert_eq!(safe_rel("Удалить DXMod.exe").as_deref(), Some("Удалить DXMod.exe"));
        for bad in ["", r"\x", r"C:\x", r"..\x", r"a\..\b", r"a\\b", "a/./b", "CON", "x?"] {
            assert_eq!(safe_rel(bad), None, "{bad:?}");
        }
        assert!(is_data_rel(r"DXMod-Data\settings.json"));
        assert!(is_data_rel("dxmod-data"));
        assert!(!is_data_rel("dxmod-data2"));
    }

    #[test]
    fn sizes_read_like_the_demo() {
        assert_eq!(human_size(0), "1 КБ");
        assert_eq!(human_size(640 * 1024), "640 КБ");
        assert_eq!(human_size(7 * 1024 * 1024 + 512 * 1024), "7,5 МБ");
        assert_eq!(human_size(60 * 1024 * 1024), "60 МБ");
        assert_eq!(human_size(1288490188), "1,2 ГБ");
        assert_eq!(human_size(327 * 1024 * 1024 * 1024), "327 ГБ");
    }
}
