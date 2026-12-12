//! MCM menus (§1.3, `ru-radar-nexus.md` §6): SKSE loads `Interface\Translations\<plugin base
//! name>_<sLanguage>.txt` (UTF-16 LE with a BOM, loose or in a BSA) for every enabled plugin, with
//! no fallback to English: a menu without a `_RUSSIAN.txt` shows its raw `$keys`, a `_RUSSIAN.txt`
//! that is a copy of the English file shows English. MCM Helper `config.json` files can carry
//! literal text instead of `$keys`; only a translated config helps those.

use std::collections::HashMap;

use serde_json::Value;

use super::text::{self, RuTextClass, StrClass, classify};

/// Languages of translation file names (`<base>_<language>.txt`).
pub const LANGS: [&str; 15] = [
    "english", "russian", "french", "german", "italian", "spanish", "polish", "japanese", "chinese", "czech", "ptbr",
    "portuguese", "korean", "turkish", "ukrainian",
];

/// `truehud_english.txt` → (`truehud`, `english`), folded; `None` for other names.
pub fn menu_file(name: &str) -> Option<(String, String)> {
    let l = name.to_lowercase();
    let stem = l.strip_suffix(".txt")?;
    let (base, lang) = stem.rsplit_once('_')?;
    if base.is_empty() || !LANGS.contains(&lang) {
        return None;
    }
    Some((base.to_string(), lang.to_string()))
}

/// The base name as written in a file name (`TrueHUD_ENGLISH.txt` → `TrueHUD`).
pub fn base_as_written(file_name: &str) -> &str {
    let stem = file_name.get(..file_name.len().saturating_sub(4)).unwrap_or(file_name);
    stem.rsplit_once('_').map_or(stem, |(b, _)| b)
}

/// A translation file: folded key → text (see [`crate::mcm_helper::translations`]).
pub type MenuMap = HashMap<String, String>;

/// The state of a menu (contract `RuMenuState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuMenuState {
    /// The `_RUSSIAN` file has Russian text.
    Ru,
    Mixed,
    /// The `_RUSSIAN` file holds English text.
    EnglishCopy,
    /// No `_RUSSIAN` file: the game shows `$keys`.
    Missing,
    /// Only another language that is not English.
    OtherOnly,
}

impl RuMenuState {
    /// Not Russian for the player.
    pub fn english(self) -> bool {
        matches!(self, RuMenuState::EnglishCopy | RuMenuState::Missing | RuMenuState::OtherOnly)
    }
}

/// What a menu's files say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuVerdict {
    pub state: RuMenuState,
    /// Keys of the English file (of the Russian one when there is no English file).
    pub keys_total: u32,
    /// English keys absent from the Russian file.
    pub keys_missing: u32,
    /// Entries the player sees without Russian text: `$keys` and English values.
    pub untranslated: u32,
}

/// Judges a menu from its parsed Russian and English files (`other`: another language exists).
pub fn menu_verdict(ru: Option<&MenuMap>, en: Option<&MenuMap>, other: bool) -> MenuVerdict {
    let en_keys = en.map_or(0, |m| m.len() as u32);
    let Some(ru) = ru else {
        let state = if en.is_some() || !other { RuMenuState::Missing } else { RuMenuState::OtherOnly };
        return MenuVerdict { state, keys_total: en_keys, keys_missing: en_keys, untranslated: en_keys };
    };
    let (mut cyr, mut lat) = (0u32, 0u32);
    for v in ru.values() {
        match classify(v) {
            Some(StrClass::Cyr) => cyr += 1,
            Some(StrClass::Lat) => lat += 1,
            None => {}
        }
    }
    let keys_missing = en.map_or(0, |e| e.keys().filter(|k| !ru.contains_key(*k)).count() as u32);
    let state = match text::text_class(cyr, lat) {
        RuTextClass::Ru | RuTextClass::NoText => RuMenuState::Ru,
        RuTextClass::Mixed => RuMenuState::Mixed,
        RuTextClass::MostlyEn | RuTextClass::En => RuMenuState::EnglishCopy,
    };
    MenuVerdict {
        state,
        keys_total: if en.is_some() { en_keys } else { ru.len() as u32 },
        keys_missing,
        untranslated: keys_missing + if state == RuMenuState::Ru { 0 } else { lat },
    }
}

/// The whole text of a translation file (BOM-aware like [`crate::mcm_helper::translations`]).
pub fn decode_text(data: &[u8]) -> String {
    let utf16 = |bytes: &[u8], be: bool| -> String {
        let units = bytes.as_chunks::<2>().0.iter().map(|c| if be { u16::from_be_bytes(*c) } else { u16::from_le_bytes(*c) });
        char::decode_utf16(units).map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
    };
    match data {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, false),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, true),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [_, 0, ..] => utf16(data, false),
        _ => match std::str::from_utf8(data) {
            Ok(s) => s.to_string(),
            Err(_) => text::cp1251(data),
        },
    }
}

/// `text` as SKSE wants a translation file: UTF-16 LE with a BOM.
pub fn utf16le_bom(text: &str) -> Vec<u8> {
    let t = text.trim_start_matches('\u{feff}');
    let mut out = Vec::with_capacity(2 + t.len() * 2);
    out.extend_from_slice(&[0xFF, 0xFE]);
    for u in t.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

/// The Russian copy of an English translation file: its text, re-encoded (§8 «Копия + поиск»).
pub fn russian_copy(english: &[u8]) -> Vec<u8> {
    utf16le_bom(&decode_text(english))
}

/// The text of an MCM Helper `config.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigText {
    /// `$keys` (resolved through the menu's translation file).
    pub keys: u32,
    /// Literal strings by class.
    pub lat: u32,
    pub cyr: u32,
    /// ≤ 3 English literals.
    pub examples: Vec<String>,
}

impl ConfigText {
    /// The class of the literal text.
    pub fn class(&self) -> RuTextClass {
        text::text_class(self.cyr, self.lat)
    }
}

/// The texts of a parsed `config.json`: `text`, `help` and `displayName` strings and `options`
/// lists anywhere in the tree, except the top-level `displayName` (the menu's title in the list,
/// the mod's name).
pub fn config_text(v: &Value) -> ConfigText {
    let mut out = ConfigText::default();
    fn push(out: &mut ConfigText, s: &str) {
        let s = s.trim();
        if s.is_empty() {
            return;
        }
        if s.starts_with('$') {
            out.keys += 1;
            return;
        }
        match classify(s) {
            Some(StrClass::Lat) => {
                out.lat += 1;
                if out.examples.len() < 3 {
                    out.examples.push(text::clip(s, 100));
                }
            }
            Some(StrClass::Cyr) => out.cyr += 1,
            None => {}
        }
    }
    fn walk(v: &Value, out: &mut ConfigText, depth: u32, top: bool) {
        if depth > 64 {
            return;
        }
        match v {
            Value::Object(o) => {
                for (k, x) in o {
                    let key = k.to_ascii_lowercase();
                    match (key.as_str(), x) {
                        ("displayname", Value::String(_)) if top => {}
                        ("text" | "help" | "displayname", Value::String(s)) => push(out, s),
                        ("options", Value::Array(a)) => {
                            for s in a.iter().filter_map(Value::as_str) {
                                push(out, s);
                            }
                        }
                        _ => walk(x, out, depth + 1, false),
                    }
                }
            }
            Value::Array(a) => {
                for x in a {
                    walk(x, out, depth + 1, false);
                }
            }
            _ => {}
        }
    }
    walk(v, &mut out, 0, true);
    out
}
