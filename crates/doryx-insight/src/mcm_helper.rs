//! MCM Helper key settings (design note §1.1, §4.1): the keymap controls a mod describes in
//! `MCM\Config\<mod>\config.json`, the hotkey actions of `MCM\Config\<mod>\keybinds.json` and
//! the user's hotkeys in the global `MCM\Settings\keybinds.json`.
//!
//! A keymap control with `valueOptions.sourceType = "ModSettingInt"` keeps its value in
//! `MCM\Settings\<mod>.ini` (`[Section] key`, the id is `key:Section`), its default in
//! `MCM\Config\<mod>\settings.ini`; `PropertyValueInt` / `GlobalValue` live in the save; a
//! control without `valueOptions` is a hotkey action whose key is in the global
//! `keybinds.json` (MCM Helper wiki: «Hotkeys», «Control Types», «Setting Types, Storage, and
//! Persistence»).
//!
//! The JSON is read leniently (a BOM, `//` and `/* */` comments, trailing commas) and never
//! panics; files above [`MAX_BYTES`] are not read.

use serde_json::Value;

/// The biggest config read.
pub const MAX_BYTES: usize = 4 << 20;
/// Controls taken from one file at most.
const MAX_CONTROLS: usize = 10_000;

/// One keymap control of a `config.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keymap {
    /// As written (`iHotkey:General`).
    pub id: String,
    /// `General` (`None` when the id has no `:`).
    pub section: Option<String>,
    /// `iHotkey`.
    pub key: String,
    /// The menu text (may be a `$translation` key).
    pub text: Option<String>,
    /// `ModSettingInt`, `PropertyValueInt`, `GlobalValue`…; `None` = a hotkey action.
    pub source_type: Option<String>,
    pub ignore_conflicts: bool,
    /// `valueOptions.defaultValue`.
    pub default_value: Option<i64>,
    /// The page's display name.
    pub page: Option<String>,
    /// `valueOptions.propertyName` / `sourceForm` (save-held sources).
    pub property: Option<String>,
    pub form: Option<String>,
}

impl Keymap {
    /// Kept in `MCM\Settings\<mod>.ini`.
    pub fn in_settings_ini(&self) -> bool {
        self.source_type.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("ModSettingInt"))
    }

    /// A hotkey action of `keybinds.json`.
    pub fn is_hotkey(&self) -> bool {
        self.source_type.is_none()
    }
}

/// One entry of a `keybinds.json` (a mod's definitions, or the global user file).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keybind {
    pub id: String,
    pub mod_name: Option<String>,
    /// The user's key (global file); `None` in a definition.
    pub keycode: Option<i64>,
    pub desc: Option<String>,
}

/// Strips a BOM, `//` and `/* */` comments (outside strings) and trailing commas.
fn clean(text: &str) -> String {
    let t = text.trim_start_matches('\u{feff}');
    let mut out = String::with_capacity(t.len());
    let mut chars = t.chars().peekable();
    let mut in_str = false;
    let mut esc = false;
    while let Some(c) = chars.next() {
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = '\0';
                for n in chars.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    // Trailing commas: `,` followed (after spaces) by `}` or `]`, outside strings.
    let bytes: Vec<char> = out.chars().collect();
    let mut res = String::with_capacity(out.len());
    let mut in_str = false;
    let mut esc = false;
    for (i, &c) in bytes.iter().enumerate() {
        if in_str {
            res.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        if c == '"' {
            in_str = true;
        }
        if c == ',' {
            let next = bytes.iter().skip(i + 1).find(|x| !x.is_whitespace());
            if matches!(next, Some('}') | Some(']')) {
                continue;
            }
        }
        res.push(c);
    }
    res
}

/// Parses JSON leniently (see the module docs); `None` when it does not read or is too big.
pub fn lenient_json(data: &[u8]) -> Option<Value> {
    if data.len() > MAX_BYTES {
        return None;
    }
    let text = String::from_utf8_lossy(data);
    let text = text.trim_start_matches('\u{feff}');
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        return Some(v);
    }
    serde_json::from_str::<Value>(&clean(text)).ok()
}

fn s(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(x) => Some(x.trim().to_string()).filter(|x| !x.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn int(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite() && f.fract() == 0.0).map(|f| f as i64)),
        Value::String(x) => crate::keys::parse_int(x),
        _ => None,
    }
}

fn get_ci<'a>(o: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a Value> {
    o.get(key).or_else(|| o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v))
}

/// `modName` of a config.
pub fn config_mod_name(v: &Value) -> Option<String> {
    v.as_object().and_then(|o| s(get_ci(o, "modName")))
}

/// Every keymap control of a parsed `config.json`, in file order.
pub fn keymaps(v: &Value) -> Vec<Keymap> {
    let mut out = Vec::new();
    walk(v, None, &mut out, 0);
    out
}

fn walk(v: &Value, page: Option<&str>, out: &mut Vec<Keymap>, depth: u32) {
    if depth > 64 || out.len() >= MAX_CONTROLS {
        return;
    }
    match v {
        Value::Array(a) => {
            for x in a {
                walk(x, page, out, depth + 1);
            }
        }
        Value::Object(o) => {
            let this_page = s(get_ci(o, "pageDisplayName"));
            let page = this_page.as_deref().or(page);
            let is_keymap = get_ci(o, "type").and_then(Value::as_str).is_some_and(|t| t.eq_ignore_ascii_case("keymap"));
            if is_keymap && let Some(id) = s(get_ci(o, "id")) {
                let (key, section) = match id.split_once(':') {
                    Some((k, sec)) => (k.trim().to_string(), Some(sec.trim().to_string()).filter(|x| !x.is_empty())),
                    None => (id.clone(), None),
                };
                let vo = get_ci(o, "valueOptions").and_then(Value::as_object);
                out.push(Keymap {
                    text: s(get_ci(o, "text")),
                    source_type: vo.and_then(|x| s(get_ci(x, "sourceType"))),
                    ignore_conflicts: get_ci(o, "ignoreConflicts").and_then(Value::as_bool).unwrap_or(false),
                    default_value: vo.and_then(|x| int(get_ci(x, "defaultValue"))),
                    page: page.map(str::to_string),
                    property: vo.and_then(|x| s(get_ci(x, "propertyName"))),
                    form: vo.and_then(|x| s(get_ci(x, "sourceForm"))),
                    id,
                    key,
                    section,
                });
                return;
            }
            for (_, x) in o.iter() {
                walk(x, page, out, depth + 1);
            }
        }
        _ => {}
    }
}

/// The biggest translation file read.
pub const MAX_TRANSLATION_BYTES: usize = 4 << 20;
/// Lines of a translation file taken at most.
const MAX_TRANSLATION_LINES: usize = 100_000;
/// The longest text taken from a translation (characters).
const MAX_TRANSLATION_TEXT: usize = 300;

/// A menu translation file (`Interface\Translations\<mod>_<LANGUAGE>.txt`, the way MCM texts
/// such as `$Val_DwTimedBlocking_Key_text` are resolved in game): UTF-16 LE with a BOM, lines
/// `$KEY<TAB>Text`. UTF-16 BE and UTF-8 (with or without a BOM) are read too. Returns folded
/// key → text (the first line of a key wins); empty when the file is too big or holds no such
/// line. Never panics.
pub fn translations(data: &[u8]) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    if data.len() > MAX_TRANSLATION_BYTES {
        return out;
    }
    let utf16 = |bytes: &[u8], be: bool| -> String {
        let units = bytes.as_chunks::<2>().0.iter().map(|c| if be { u16::from_be_bytes(*c) } else { u16::from_le_bytes(*c) });
        char::decode_utf16(units).map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
    };
    let text = match data {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, false),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, true),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        // No BOM: UTF-16 LE when the second byte of the first character is zero (`$` = 24 00).
        [b'$', 0, ..] => utf16(data, false),
        _ => String::from_utf8_lossy(data).into_owned(),
    };
    for line in text.split('\n').take(MAX_TRANSLATION_LINES) {
        let line = line.trim_end_matches(['\r', '\0']).trim_start_matches('\u{feff}');
        let Some((key, value)) = line.split_once('\t') else { continue };
        let key = key.trim();
        let value = value.trim_matches(|c: char| c == '\t' || c.is_whitespace());
        if !key.starts_with('$') || key.len() < 2 || value.is_empty() {
            continue;
        }
        let value: String = value.chars().take(MAX_TRANSLATION_TEXT).collect();
        out.entry(key.to_lowercase()).or_insert(value);
    }
    out
}

/// The text a menu shows for an MCM `text`: a plain text as it is, a `$TOKEN` through the
/// mod's translations (the whole text must be one token), else `None`.
pub fn menu_text(text: Option<&str>, translations: &std::collections::HashMap<String, String>) -> Option<String> {
    let t = text?.trim();
    if t.is_empty() {
        return None;
    }
    if t.starts_with('$') {
        return translations.get(&t.to_lowercase()).cloned();
    }
    Some(t.to_string())
}

/// The entries of a `keybinds.json` (a mod's definitions or the global user file) and its
/// `modName` (definitions only).
pub fn keybinds(v: &Value) -> (Option<String>, Vec<Keybind>) {
    let Some(o) = v.as_object() else { return (None, Vec::new()) };
    let file_mod = s(get_ci(o, "modName"));
    let list = get_ci(o, "keybinds").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for e in list.iter().take(MAX_CONTROLS) {
        let Some(eo) = e.as_object() else { continue };
        let Some(id) = s(get_ci(eo, "id")) else { continue };
        out.push(Keybind {
            id,
            mod_name: s(get_ci(eo, "modName")).or_else(|| file_mod.clone()),
            keycode: int(get_ci(eo, "keycode")),
            desc: s(get_ci(eo, "desc")),
        });
    }
    (file_mod, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "\u{feff}{\n  // a comment\n  \"modName\": \"TestMod\",\n  \"pages\": [\n    { \"pageDisplayName\": \"$Main\",\n      \"content\": [\n        { \"type\": \"header\", \"text\": \"Keys\" },\n        { \"id\": \"iHotkey:General\", \"text\": \"Open menu\", \"type\": \"keymap\",\n          \"valueOptions\": { \"sourceType\": \"ModSettingInt\", \"defaultValue\": 35 }, \"ignoreConflicts\": true },\n        /* block */\n        { \"id\": \"iProp\", \"type\": \"KeyMap\", \"valueOptions\": { \"sourceType\": \"PropertyValueInt\", \"propertyName\": \"Key\", \"sourceForm\": \"x.esp|D62\" } },\n        { \"id\": \"ToggleHelmet\", \"type\": \"keymap\", \"text\": \"Helmet\" },\n      ]\n    },\n  ],\n}\n";

    #[test]
    fn keymaps_of_a_lenient_config() {
        let v = lenient_json(CONFIG.as_bytes()).unwrap();
        assert_eq!(config_mod_name(&v).as_deref(), Some("TestMod"));
        let k = keymaps(&v);
        assert_eq!(k.len(), 3);
        assert_eq!((k[0].key.as_str(), k[0].section.as_deref()), ("iHotkey", Some("General")));
        assert!(k[0].in_settings_ini() && k[0].ignore_conflicts);
        assert_eq!((k[0].default_value, k[0].page.as_deref(), k[0].text.as_deref()), (Some(35), Some("$Main"), Some("Open menu")));
        assert_eq!((k[1].section.as_deref(), k[1].source_type.as_deref()), (None, Some("PropertyValueInt")));
        assert_eq!((k[1].property.as_deref(), k[1].form.as_deref()), (Some("Key"), Some("x.esp|D62")));
        assert!(k[2].is_hotkey() && !k[2].ignore_conflicts);
        // A string with `//` and `,]` inside is kept.
        let v = lenient_json(br#"{"a": "x // y,]", "b": [1,2,],}"#).unwrap();
        assert_eq!(v["a"], "x // y,]");
        assert_eq!(v["b"].as_array().unwrap().len(), 2);
        assert!(lenient_json(b"{").is_none());
        assert!(lenient_json(&vec![b' '; MAX_BYTES + 1]).is_none());
    }

    fn utf16(text: &str, be: bool, bom: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if bom {
            out.extend_from_slice(if be { &[0xFE, 0xFF] } else { &[0xFF, 0xFE] });
        }
        for u in text.encode_utf16() {
            out.extend_from_slice(&if be { u.to_be_bytes() } else { u.to_le_bytes() });
        }
        out
    }

    /// A translation file as the game reads it (UTF-16 LE with a BOM, `$KEY<TAB>Text`), the
    /// other encodings, and texts resolved through it (review finding 10).
    #[test]
    fn translations_and_menu_texts() {
        let text = "$ValhallaCombat\tValhalla Combat\r\n$Val_Key_text\tКлавиша блока\r\n$VAL_KEY_TEXT\tдубль\r\n\
                    no token\tx\r\n$Empty\t\r\n$NoTab\r\n$Tabs\t\t Два таба \r\n";
        let t = translations(&utf16(text, false, true));
        assert_eq!(t.len(), 3, "{t:?}");
        assert_eq!(menu_text(Some("$val_key_text"), &t).as_deref(), Some("Клавиша блока"), "case-insensitive, the first wins");
        assert_eq!(menu_text(Some("$Tabs"), &t).as_deref(), Some("Два таба"));
        assert_eq!(menu_text(Some("$Missing"), &t), None);
        assert_eq!(menu_text(Some("$Val_Key_text extra"), &t), None, "only a whole token");
        assert_eq!(menu_text(Some("Open menu"), &t).as_deref(), Some("Open menu"));
        assert_eq!((menu_text(Some("  "), &t), menu_text(None, &t)), (None, None));
        for data in [
            utf16(text, true, true),
            utf16(text, false, false),
            [&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat(),
            text.as_bytes().to_vec(),
        ] {
            assert_eq!(translations(&data).get("$val_key_text").map(String::as_str), Some("Клавиша блока"));
        }
        // Broken input never panics: an odd byte count, lone surrogates, garbage, too big.
        let mut odd = utf16(text, false, true);
        odd.push(0x24);
        assert_eq!(translations(&odd).len(), 3);
        assert!(translations(&[0xFF, 0xFE, 0x00, 0xD8, 0x24, 0x00]).is_empty());
        assert!(translations(&[0xFF, 0xFE]).is_empty() && translations(&[]).is_empty());
        assert!(translations(&vec![b'$'; MAX_TRANSLATION_BYTES + 1]).is_empty());
        let long = format!("$Long\t{}\n", "я".repeat(1000));
        assert_eq!(translations(long.as_bytes()).get("$long").map(|s| s.chars().count()), Some(MAX_TRANSLATION_TEXT));
    }

    #[test]
    fn keybinds_both_kinds() {
        let user = lenient_json(br#"{"version": 15, "keybinds": [{"keycode": 35, "modName": "HelmetToggle", "id": "ToggleHelmet"}, {"id": 5}, "x"]}"#).unwrap();
        let (m, k) = keybinds(&user);
        assert_eq!(m, None);
        assert_eq!(k.len(), 2);
        assert_eq!((k[0].keycode, k[0].mod_name.as_deref(), k[0].id.as_str()), (Some(35), Some("HelmetToggle"), "ToggleHelmet"));
        assert_eq!((k[1].id.as_str(), k[1].keycode), ("5", None));
        let defs = lenient_json(br#"{"modName": "HelmetToggle", "keybinds": [{"id": "ToggleHelmet", "desc": "Toggle", "action": {"type": "CallFunction"}}]}"#).unwrap();
        let (m, k) = keybinds(&defs);
        assert_eq!(m.as_deref(), Some("HelmetToggle"));
        assert_eq!((k[0].mod_name.as_deref(), k[0].desc.as_deref(), k[0].keycode), (Some("HelmetToggle"), Some("Toggle"), None));
        assert_eq!(keybinds(&Value::Null), (None, Vec::new()));
    }
}
