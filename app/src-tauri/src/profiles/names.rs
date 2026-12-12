//! Profile names (contract «MO2 parity, part 2»): as MO2's `fixDirectoryName` would accept them,
//! and never one of DXMod's service profiles. The name is trimmed and its inner whitespace runs
//! become one space; then it must be 1–80 characters, without `< > : " / \ | ? *` or control
//! characters, not end with a dot, not be a Windows device name (`CON`, `NUL`, `COM1`… also with
//! an extension), not be «DXMod — Охотник» / «DXMod — Примерочная», and no other profile folder
//! may have it ignoring case (the profile being renamed excepted: a change of case is a rename).

use doryx_core::text::eq_fold;

/// Longest name, in characters.
pub const MAX_CHARS: usize = 80;

pub const EMPTY: &str = "Введите имя профиля";
pub const LONG: &str = "Имя профиля длиннее 80 символов";
pub const FORBIDDEN: &str = "В имени нельзя использовать символы < > : \" / \\ | ? *";
pub const TRAILING: &str = "Имя не может заканчиваться точкой или пробелом";
pub const DEVICE: &str = "Это имя занято Windows — выберите другое";
pub const SERVICE: &str = "Это имя служебного профиля DXMod";

/// The refusal of a name another profile has.
pub fn taken_text(name: &str) -> String {
    format!("Профиль «{name}» уже есть")
}

/// The cleaned name, or the Russian refusal. `profiles`: the profile folders now; `own`: the
/// profile being renamed.
pub fn clean(raw: &str, own: Option<&str>, profiles: &[String]) -> Result<String, String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(EMPTY.into());
    }
    if name.chars().count() > MAX_CHARS {
        return Err(LONG.into());
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
    {
        return Err(FORBIDDEN.into());
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err(TRAILING.into());
    }
    if crate::listedit::names::is_device(&name) {
        return Err(DEVICE.into());
    }
    if crate::state::is_test_profile(&name) {
        return Err(SERVICE.into());
    }
    if profiles
        .iter()
        .any(|p| eq_fold(p, &name) && !own.is_some_and(|o| eq_fold(o, p)))
    {
        return Err(taken_text(&name));
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked_like_the_contract_says() {
        let have = vec!["V5.4 LORE".to_string(), "Default".to_string()];
        assert_eq!(clean("  Мой \t профиль ", None, &have).unwrap(), "Мой профиль");
        assert_eq!(clean(" ", None, &have).unwrap_err(), EMPTY);
        assert!(clean(&"я".repeat(80), None, &have).is_ok());
        assert_eq!(clean(&"я".repeat(81), None, &have).unwrap_err(), LONG);
        for bad in ["a<b", "a>b", "a:b", "a\"b", "a/b", "a\\b", "a|b", "a?b", "a*b", "a\u{7}b"] {
            assert_eq!(clean(bad, None, &have).unwrap_err(), FORBIDDEN, "{bad}");
        }
        assert_eq!(clean("Профиль.", None, &have).unwrap_err(), TRAILING);
        for dev in ["CON", "nul", "Com1", "LPT9", "aux.txt"] {
            assert_eq!(clean(dev, None, &have).unwrap_err(), DEVICE, "{dev}");
        }
        assert_eq!(clean("dxmod — охотник", None, &have).unwrap_err(), SERVICE);
        assert_eq!(clean("DXMod — Примерочная", None, &have).unwrap_err(), SERVICE);
        assert_eq!(clean("v5.4 lore", None, &have).unwrap_err(), "Профиль «v5.4 lore» уже есть");
        assert_eq!(clean("v5.4 lore", Some("V5.4 LORE"), &have).unwrap(), "v5.4 lore", "a change of case of itself");
        assert_eq!(clean("default", Some("V5.4 LORE"), &have).unwrap_err(), "Профиль «default» уже есть");
    }
}
