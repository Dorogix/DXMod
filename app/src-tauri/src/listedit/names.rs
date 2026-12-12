//! Names of mods and sections (contract «MO2 parity, part 1»): one check for every action that
//! names a folder of the mods directory.
//!
//! The name is trimmed and its inner whitespace runs (tabs and line breaks too) become one space;
//! then it must be 1–120 characters, without `< > : " / \ | ? *` or control characters, not end
//! with a dot, not be a Windows device name (`CON`, `NUL`, `COM1`… also with an extension), not
//! end with `_separator` (any case: MO2 would take the folder for a separator), and its folder
//! must not end with `backup<digits>` (MO2's own rule on the folder name, `modinfo.cpp`,
//! case-sensitive: the folder would be a copy that can't be switched on — a mod named «Mybackup»
//! is refused, a section «Mybackup» is fine: its folder ends with `_separator`). A section's
//! folder is `<name>_separator`; no other entry of the mods directory may have the folder's name
//! ignoring case (the renamed row itself excepted: a change of case is a rename).

use std::path::Path;

use doryx_core::text::fold_case;

/// What the name is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mod,
    Separator,
}

/// Longest name, in characters.
pub const MAX_CHARS: usize = 120;

/// The characters Windows does not allow in a folder name.
pub const FORBIDDEN: &str = "В имени нельзя использовать символы < > : \" / \\ | ? * и служебные символы";

/// The cleaned name, or the Russian refusal.
pub fn clean(raw: &str, kind: Kind) -> Result<String, String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(match kind {
            Kind::Mod => "Введите имя мода".into(),
            Kind::Separator => "Введите название раздела".into(),
        });
    }
    if name.chars().count() > MAX_CHARS {
        return Err(format!("Имя длиннее {MAX_CHARS} символов"));
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
    {
        return Err(FORBIDDEN.into());
    }
    if name.ends_with('.') {
        return Err("Имя не может заканчиваться точкой".into());
    }
    if is_device(&name) {
        return Err("Это имя занято Windows — выберите другое".into());
    }
    if fold_case(&name).ends_with("_separator") {
        return Err("Имя не может заканчиваться на «_separator»: MO2 примет папку за раздел".into());
    }
    // MO2 looks at the folder (`ModInfo::createFrom`): a section's «…_separator» is never a copy.
    if is_backup_like(&folder_of(&name, kind)) {
        return Err("Имя не может заканчиваться на «backup» с цифрами или без: MO2 примет папку за копию мода".into());
    }
    Ok(name)
}

/// The folder of a cleaned name.
pub fn folder_of(name: &str, kind: Kind) -> String {
    match kind {
        Kind::Mod => name.to_string(),
        Kind::Separator => format!("{name}_separator"),
    }
}

/// The refusal of a name that is taken.
pub fn taken_text(name: &str, kind: Kind) -> String {
    match kind {
        Kind::Mod => format!("Мод «{name}» уже есть: в папке mods есть папка с таким именем"),
        Kind::Separator => format!("Раздел «{name}» уже есть"),
    }
}

/// Whether `folder` is taken: an entry of `mods_dir` (folder or file, hidden ones too) or a row of
/// the list (`listed`), ignoring case — except `own`, the folder being renamed.
pub fn taken<'a>(mods_dir: &Path, listed: impl IntoIterator<Item = &'a str>, folder: &str, own: Option<&str>) -> bool {
    let want = fold_case(folder).into_owned();
    let own = own.map(|o| fold_case(o).into_owned());
    let hit = |n: &str| {
        let f = fold_case(n);
        f == want.as_str() && own.as_deref() != Some(f.as_ref())
    };
    if listed.into_iter().any(hit) {
        return true;
    }
    std::fs::read_dir(mods_dir)
        .map(|rd| rd.flatten().any(|e| hit(&e.file_name().to_string_lossy())))
        .unwrap_or(false)
}

/// MO2's backup rule (`.*backup[0-9]*`, case-sensitive).
fn is_backup_like(name: &str) -> bool {
    doryx_core::mods::is_backup_name(name)
}

/// A Windows device name (`CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM0`–`COM9`,
/// `LPT0`–`LPT9`, `COM¹`…), also with an extension.
pub(crate) fn is_device(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("").trim_end();
    let up = base.to_ascii_uppercase();
    if matches!(up.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    if !(up.starts_with("COM") || up.starts_with("LPT")) {
        return false;
    }
    let mut rest = base[3..].chars();
    matches!((rest.next(), rest.next()), (Some(c), None) if c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_and_checked() {
        assert_eq!(clean("  Мой \t мод\r\n 2 ", Kind::Mod).unwrap(), "Мой мод 2");
        assert_eq!(clean(" ", Kind::Mod).unwrap_err(), "Введите имя мода");
        assert_eq!(clean("", Kind::Separator).unwrap_err(), "Введите название раздела");
        assert!(clean(&"я".repeat(120), Kind::Mod).is_ok());
        assert_eq!(clean(&"я".repeat(121), Kind::Mod).unwrap_err(), "Имя длиннее 120 символов");
        for bad in ["a<b", "a>b", "a:b", "a\"b", "a/b", "a\\b", "a|b", "a?b", "a*b", "a\u{1}b"] {
            assert_eq!(clean(bad, Kind::Mod).unwrap_err(), FORBIDDEN, "{bad}");
        }
        assert!(clean("Мод.", Kind::Mod).unwrap_err().contains("точкой"));
        for dev in ["CON", "nul", "Com1", "LPT9", "aux.txt", "COM¹", "conin$"] {
            assert!(clean(dev, Kind::Mod).unwrap_err().contains("Windows"), "{dev}");
        }
        for ok in ["CONSOLE", "COM10", "Nullify", "AUX Patch"] {
            assert!(clean(ok, Kind::Mod).is_ok(), "{ok}");
        }
        assert!(clean("Графика_separator", Kind::Mod).unwrap_err().contains("_separator"));
        assert!(clean("Графика_SEPARATOR", Kind::Separator).unwrap_err().contains("_separator"));
        assert!(clean("SkyUI_backup2", Kind::Mod).unwrap_err().contains("backup"));
        assert!(clean("Mybackup", Kind::Mod).unwrap_err().contains("backup"));
        // MO2's rule is case-sensitive: «Backup» is an ordinary name.
        assert_eq!(clean("Old Backup", Kind::Mod).unwrap(), "Old Backup");
        // MO2 checks the folder: a section's ends with «_separator», so «…backup» is fine there.
        for ok in ["Mybackup", "Моды backup", "SkyUI_backup2"] {
            assert_eq!(clean(ok, Kind::Separator).unwrap(), ok, "{ok}");
            assert!(!doryx_core::mods::is_backup_name(&folder_of(ok, Kind::Separator)));
            assert_eq!(doryx_core::ModKind::from_folder_name(&folder_of(ok, Kind::Separator)), doryx_core::ModKind::Separator);
        }
        assert_eq!(folder_of("Графика", Kind::Separator), "Графика_separator");
    }

    #[test]
    fn taken_ignores_case_and_the_own_folder() {
        let d = std::env::temp_dir().join(format!("dxmod-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("SkyUI")).unwrap();
        std::fs::write(d.join("readme.txt"), "x").unwrap();
        assert!(taken(&d, [], "skyui", None));
        assert!(taken(&d, [], "README.TXT", None));
        assert!(!taken(&d, [], "skyui", Some("SkyUI")), "a change of case of the own folder");
        assert!(taken(&d, ["DLC: Dawnguard"], "dlc: dawnguard", None));
        assert!(!taken(&d, [], "Другой", None));
        let _ = std::fs::remove_dir_all(&d);
    }
}
