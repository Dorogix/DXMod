//! The game's own setting names, read from the owner's `SkyrimSE.exe` at run time (design note
//! §1.10, §4.1): the engine registers every INI setting as a `name:Section` string
//! (`fDefaultWorldFOV:Display`, `uExterior Cell Buffer:General`, `fPointSize: NavMesh`). A
//! pattern scan finds them; nothing derived from the exe is shipped. It is a heuristic: it only
//! feeds info-level notes (a likely typo, a key in another section).
//!
//! Also the type of a setting from its prefix (`b` 0/1, `i` integer, `u` unsigned, `f` float,
//! `s` string) and a small edit distance for «похоже на».

use std::collections::HashSet;

/// The value type of a game setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueType {
    Bool,
    Int,
    Uint,
    Float,
    String,
}

impl ValueType {
    /// The contract's name (`IniHint.type`).
    pub fn as_str(self) -> &'static str {
        match self {
            ValueType::Bool => "bool",
            ValueType::Int => "int",
            ValueType::Uint => "uint",
            ValueType::Float => "float",
            ValueType::String => "string",
        }
    }

    pub fn from_name(s: &str) -> Option<ValueType> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "bool" | "boolean" => ValueType::Bool,
            "int" | "integer" => ValueType::Int,
            "uint" | "unsigned" => ValueType::Uint,
            "float" => ValueType::Float,
            "string" | "str" => ValueType::String,
            _ => return None,
        })
    }

    /// The type a setting name's prefix says (`bFoo` → bool), when it is one of the five.
    pub fn of_key(key: &str) -> Option<ValueType> {
        let mut c = key.chars();
        let first = c.next()?;
        let second = c.next()?;
        if !(second.is_ascii_uppercase() || second.is_ascii_digit()) {
            return None;
        }
        Some(match first {
            'b' => ValueType::Bool,
            'i' => ValueType::Int,
            'u' => ValueType::Uint,
            'f' => ValueType::Float,
            's' => ValueType::String,
            _ => return None,
        })
    }

    /// Whether `v` is a value of this type as the game reads it (`b`: 0/1/true/false; numbers
    /// with spaces around; floats like `1.`, `.5`, `1e3`).
    pub fn accepts(self, v: &str) -> bool {
        let t = v.trim();
        match self {
            ValueType::Bool => {
                matches!(t.to_ascii_lowercase().as_str(), "0" | "1" | "true" | "false")
            }
            ValueType::Int => t.parse::<i64>().is_ok(),
            ValueType::Uint => {
                t.parse::<u64>().is_ok()
                    || t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).is_some_and(|h| u64::from_str_radix(h, 16).is_ok())
            }
            ValueType::Float => t.parse::<f64>().is_ok_and(f64::is_finite),
            ValueType::String => true,
        }
    }
}

fn name_start(b: u8) -> bool {
    matches!(b, b'b' | b'f' | b'i' | b's' | b'u' | b'h' | b'r')
}

fn word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Every `name:Section` setting string of an executable, as (section, name), sorted and
/// without duplicates (case-insensitively). Never fails; linear in the size.
pub fn game_setting_names(exe: &[u8]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let n = exe.len();
    let mut i = 0usize;
    while i + 3 < n {
        let at = |j: usize| exe.get(j).copied().unwrap_or(0);
        let starts = name_start(at(i))
            && (at(i + 1).is_ascii_uppercase() || at(i + 1).is_ascii_digit())
            && (i == 0 || !word(at(i - 1)));
        if !starts {
            i += 1;
            continue;
        }
        // name: letters, digits, `_`, spaces (up to 80); then `:`, optional spaces, the section.
        let mut j = i;
        while j < n && j - i < 80 && (word(at(j)) || at(j) == b' ') {
            j += 1;
        }
        if at(j) != b':' {
            i += 1;
            continue;
        }
        let name_end = j;
        j += 1;
        while at(j) == b' ' && j < n {
            j += 1;
        }
        let sec_start = j;
        if !at(j).is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        while j < n && j - sec_start < 40 && (word(at(j)) || at(j) == b'.' || at(j) == b' ') {
            j += 1;
        }
        if at(j) != 0 || j >= n {
            i += 1;
            continue;
        }
        let name = String::from_utf8_lossy(exe.get(i..name_end).unwrap_or_default()).trim().to_string();
        let section = String::from_utf8_lossy(exe.get(sec_start..j).unwrap_or_default()).trim().to_string();
        if name.len() >= 2 && section.len() >= 2 {
            let key = (section.to_ascii_lowercase(), name.to_ascii_lowercase());
            if seen.insert(key) {
                out.push((section, name));
            }
        }
        i = j + 1;
    }
    out.sort_by(|a, b| {
        (a.0.to_ascii_lowercase(), a.1.to_ascii_lowercase()).cmp(&(b.0.to_ascii_lowercase(), b.1.to_ascii_lowercase()))
    });
    out
}

/// Levenshtein distance of two names, case-insensitively (stops counting past `max`).
pub fn distance(a: &str, b: &str, max: usize) -> usize {
    let a: Vec<char> = a.chars().flat_map(char::to_lowercase).collect();
    let b: Vec<char> = b.chars().flat_map(char::to_lowercase).collect();
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        let mut row_min = cur[0];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
            row_min = row_min.min(cur[j + 1]);
        }
        if row_min > max {
            return max + 1;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// The closest of `known` to `key` when it is close enough to be a typo (distance 1 for names
/// of 4–7 characters, 2 from 8 on; shorter names never match).
pub fn close_match<'a>(key: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let len = key.chars().count();
    let max = match len {
        0..=3 => return None,
        4..=7 => 1,
        _ => 2,
    };
    let mut best: Option<(usize, &str)> = None;
    for k in known {
        if k.eq_ignore_ascii_case(key) {
            continue;
        }
        let d = distance(key, k, max);
        if d <= max && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, k));
        }
    }
    best.map(|(_, k)| k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_a_synthetic_exe() {
        let mut blob = b"\x00\x01garbage\x00fDefaultWorldFOV:Display\x00\x00bEnableLogging:Papyrus\x00".to_vec();
        blob.extend_from_slice(b"uExterior Cell Buffer:General\x00fPointSize: NavMesh\x00sTestFile1:General\x00");
        blob.extend_from_slice(b"iSize W:Bethesda.net\x00xBad:Display\x00bNoSection:\x00");
        blob.extend_from_slice(b"prefix_bInside:Display\x00 hUpper:Display\x00rColor:Interface\x00");
        blob.extend_from_slice(b"FDEFAULTWORLDFOV:display\x00fDefaultWorldFOV:DISPLAY\x00bNotEnded:Display");
        let names = game_setting_names(&blob);
        let has = |s: &str, k: &str| names.iter().any(|(a, b)| a == s && b == k);
        assert!(has("Display", "fDefaultWorldFOV"));
        assert!(has("Papyrus", "bEnableLogging"));
        assert!(has("General", "uExterior Cell Buffer"));
        assert!(has("NavMesh", "fPointSize"));
        assert!(has("Bethesda.net", "iSize W"));
        assert!(has("Interface", "rColor"));
        assert!(has("Display", "hUpper"), "after a space: a new word");
        assert!(!names.iter().any(|(_, k)| k == "xBad" || k == "bNoSection" || k == "bNotEnded" || k == "bInside"));
        // Case-insensitive duplicates are listed once.
        assert_eq!(names.iter().filter(|(_, k)| k.eq_ignore_ascii_case("fDefaultWorldFOV")).count(), 1);
        assert!(game_setting_names(b"").is_empty());
        assert!(game_setting_names(b"fA:").is_empty());
    }

    #[test]
    fn types_and_typos() {
        assert_eq!(ValueType::of_key("bEnableLogging"), Some(ValueType::Bool));
        assert_eq!(ValueType::of_key("fGamma"), Some(ValueType::Float));
        assert_eq!(ValueType::of_key("sLanguage"), Some(ValueType::String));
        assert_eq!(ValueType::of_key("SGeneralWarning"), None);
        assert_eq!(ValueType::of_key("bad"), None);
        assert!(ValueType::Bool.accepts(" 1 ") && ValueType::Bool.accepts("TRUE") && !ValueType::Bool.accepts("2"));
        assert!(ValueType::Int.accepts("-5") && !ValueType::Int.accepts("1.5"));
        assert!(ValueType::Uint.accepts("0x1F") && !ValueType::Uint.accepts("-1"));
        assert!(ValueType::Float.accepts("1e3") && ValueType::Float.accepts(".5") && !ValueType::Float.accepts("abc"));
        assert_eq!(distance("fGrassFadeRange", "fGrasFadeRange", 2), 1);
        assert_eq!(distance("abc", "abcdef", 2), 3);
        let known = ["fGrassFadeRange", "fGrassStartFadeDistance", "bEnableLogging"];
        assert_eq!(close_match("fGrasFadeRange", known), Some("fGrassFadeRange"));
        assert_eq!(close_match("FGRASSFADERANGE", known), None, "the same name is no typo");
        assert_eq!(close_match("fTotallyDifferent", known), None);
        assert_eq!(close_match("bEn", known), None);
    }
}
