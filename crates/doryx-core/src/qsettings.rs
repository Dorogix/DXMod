//! Reader for Qt `QSettings` INI files (`ModOrganizer.ini`, `meta.ini`, profile
//! `settings.ini`).
//!
//! This is a port of the relevant parts of Qt 6 `qsettings.cpp`
//! (`readIniLine`, `iniUnescapedKey`, `iniUnescapedStringList`, `stringToVariant`):
//!
//! * `[General]` is the root group; other sections become a `Section/` key prefix.
//! * Keys: `\` is the group separator (stored as `/`), `%XX` / `%UXXXX` are decoded.
//! * Values: `"..."` quoting, backslash escapes (`\\`, `\"`, `\n`, `\xHHHH`, octal),
//!   unquoted commas make a string list, `;` outside quotes starts a comment.
//! * Special values: `@ByteArray(...)`, `@Variant(...)`, `@Invalid()`, `@@` escape.
//! * Lookups are case-insensitive, as QSettings INI files are on Windows. When a key
//!   occurs twice, the later one wins.

use rustc_hash::FxHashMap;
use serde::Serialize;

use crate::text::fold_case;

/// A parsed QSettings value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum IniValue {
    /// A plain string.
    String(String),
    /// An unquoted value containing commas (`QStringList`).
    List(Vec<String>),
    /// `@ByteArray(...)`: raw bytes (MO2 stores UTF-8 paths this way).
    ByteArray(Vec<u8>),
    /// `@Variant(...)`, `@DateTime(...)`, `@Rect(...)` and friends: the escaped
    /// `QDataStream` bytes, kept opaque.
    Variant(Vec<u8>),
    /// `@Invalid()`.
    Invalid,
}

impl IniValue {
    /// String form, like `QVariant::toString()`: byte arrays are decoded as UTF-8
    /// (lossy), lists are joined with `, ` (the form Qt writes them in), opaque variants and `@Invalid()` give `""`.
    pub fn to_string_lossy(&self) -> String {
        match self {
            IniValue::String(s) => s.clone(),
            IniValue::List(items) => items.join(", "),
            IniValue::ByteArray(b) => String::from_utf8_lossy(b).into_owned(),
            IniValue::Variant(_) | IniValue::Invalid => String::new(),
        }
    }

    /// Boolean form, like `QVariant::toBool()` on a string: `""`, `"0"` and `"false"`
    /// (any case) are false, everything else is true.
    pub fn to_bool(&self) -> bool {
        match self {
            IniValue::Invalid | IniValue::Variant(_) => false,
            IniValue::List(items) if items.len() != 1 => false,
            other => {
                let s = other.to_string_lossy();
                let t = s.trim();
                !(t.is_empty() || t == "0" || t.eq_ignore_ascii_case("false"))
            }
        }
    }

    /// Integer form, like `QString::toInt()` (surrounding whitespace allowed, decimal
    /// only). `None` when the value is not a number.
    pub fn to_int(&self) -> Option<i64> {
        match self {
            IniValue::Invalid | IniValue::Variant(_) => None,
            other => other.to_string_lossy().trim().parse::<i64>().ok(),
        }
    }

    /// List form, like `QVariant::toStringList()`: a single string becomes a one
    /// element list, an empty string an empty list.
    pub fn to_list(&self) -> Vec<String> {
        match self {
            IniValue::List(items) => items.clone(),
            IniValue::Invalid | IniValue::Variant(_) => Vec::new(),
            other => {
                let s = other.to_string_lossy();
                if s.is_empty() { Vec::new() } else { vec![s] }
            }
        }
    }
}

#[derive(Debug, Clone)]
struct Entry {
    key: String,
    folded: String,
    value: IniValue,
}

/// A parsed QSettings INI document. Serializes as a `key -> value` map (file order).
#[derive(Debug, Clone, Default)]
pub struct QSettings {
    entries: Vec<Entry>,
    /// Case-folded key -> index into `entries`.
    index: FxHashMap<String, usize>,
}

impl QSettings {
    /// Parses INI bytes. Never fails: malformed lines are skipped, as Qt does.
    pub fn parse(data: &[u8]) -> QSettings {
        let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
        let mut settings = QSettings::default();
        let mut prefix = String::new();
        let mut pos = 0usize;

        while let Some(line) = read_ini_line(data, &mut pos) {
            let text = &data[line.start..line.start + line.len];
            if text.first() == Some(&b'[') {
                let inner = match text.iter().position(|&c| c == b']') {
                    Some(end) => &text[1..end],
                    None => &text[1..],
                };
                let inner = trim_ascii(inner);
                prefix.clear();
                if inner.eq_ignore_ascii_case(b"general") {
                    // root group
                } else if inner.eq_ignore_ascii_case(b"%general") {
                    prefix.push_str("General/");
                } else {
                    unescape_key(inner, &mut prefix);
                    prefix.push('/');
                }
                continue;
            }
            let Some(eq) = line.equals else { continue };
            let key = trim_ascii(&data[line.start..eq]);
            if key.is_empty() {
                continue;
            }
            let mut full_key = prefix.clone();
            unescape_key(key, &mut full_key);
            let value = parse_value(&data[eq + 1..line.start + line.len]);
            settings.insert(full_key, value);
        }
        settings
    }

    fn insert(&mut self, key: String, value: IniValue) {
        let folded = fold_case(&key).into_owned();
        match self.index.get(&folded) {
            Some(&i) => self.entries[i] = Entry { key, folded, value },
            None => {
                self.index.insert(folded.clone(), self.entries.len());
                self.entries.push(Entry { key, folded, value });
            }
        }
    }

    /// Looks up a full Qt key path such as `"Settings/log_level"` or `"gameName"`
    /// (root / `[General]` keys have no prefix). Case-insensitive; `\` and `/` are
    /// both accepted as separators.
    pub fn get(&self, key: &str) -> Option<&IniValue> {
        let key = key.replace('\\', "/");
        self.index
            .get(fold_case(&key).as_ref())
            .map(|&i| &self.entries[i].value)
    }

    /// Looks up `key` in `section` with MO2's `settingName()` rule: an empty section or
    /// `General` means the root group.
    pub fn get_in(&self, section: &str, key: &str) -> Option<&IniValue> {
        if section.is_empty() || section.eq_ignore_ascii_case("General") {
            self.get(key)
        } else {
            self.get(&format!("{section}/{key}"))
        }
    }

    /// String value of `key`, if present.
    pub fn string(&self, key: &str) -> Option<String> {
        self.get(key).map(IniValue::to_string_lossy)
    }

    /// Boolean value of `key`, or `default` when absent.
    pub fn bool_or(&self, key: &str, default: bool) -> bool {
        self.get(key).map_or(default, IniValue::to_bool)
    }

    /// Integer value of `key`, or `default` when absent or not a number.
    pub fn int_or(&self, key: &str, default: i64) -> i64 {
        self.get(key).and_then(IniValue::to_int).unwrap_or(default)
    }

    /// Whether `key` exists.
    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// All `(key, value)` pairs in file order (later duplicates replace earlier ones
    /// in place).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &IniValue)> {
        self.entries.iter().map(|e| (e.key.as_str(), &e.value))
    }

    /// Direct child keys of `group` (no nested groups), as `(child key, value)` with
    /// the original case of the child key.
    pub fn child_keys(&self, group: &str) -> Vec<(&str, &IniValue)> {
        let (prefix, depth) = group_prefix(group);
        self.entries
            .iter()
            .filter_map(|e| {
                let rest = strip_group(e, &prefix, depth)?;
                (!rest.is_empty() && !rest.contains('/')).then_some((rest, &e.value))
            })
            .collect()
    }

    /// Direct child groups of `group` (unique, first-seen order, original case).
    pub fn child_groups(&self, group: &str) -> Vec<&str> {
        let (prefix, depth) = group_prefix(group);
        let mut seen = rustc_hash::FxHashSet::default();
        let mut out = Vec::new();
        for e in &self.entries {
            let Some(rest) = strip_group(e, &prefix, depth) else {
                continue;
            };
            if let Some((child, _)) = rest.split_once('/')
                && seen.insert(fold_case(child).into_owned())
            {
                out.push(child);
            }
        }
        out
    }

    /// Reads a QSettings array (`group/size` + `group/1/key` ... `group/N/key`), like
    /// `beginReadArray`. Each item holds its direct child keys.
    pub fn read_array(&self, group: &str) -> Vec<Vec<(&str, &IniValue)>> {
        let base = group.trim_end_matches('/');
        let size = self
            .get(&format!("{base}/size"))
            .and_then(IniValue::to_int)
            .unwrap_or(0)
            .clamp(0, 100_000);
        (1..=size)
            .map(|i| self.child_keys(&format!("{base}/{i}")))
            .collect()
    }
}

impl Serialize for QSettings {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = s.serialize_map(Some(self.entries.len()))?;
        for e in &self.entries {
            map.serialize_entry(&e.key, &e.value)?;
        }
        map.end()
    }
}

/// Looks up `name` among `(key, value)` pairs case-insensitively.
pub fn lookup<'a>(items: &[(&str, &'a IniValue)], name: &str) -> Option<&'a IniValue> {
    items
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name) || fold_case(k) == fold_case(name))
        .map(|(_, v)| *v)
}

/// Folded `group/` prefix and its number of components.
fn group_prefix(group: &str) -> (String, usize) {
    let g = group.replace('\\', "/");
    let g = g.trim_matches('/');
    if g.is_empty() {
        (String::new(), 0)
    } else {
        (format!("{}/", fold_case(g)), g.split('/').count())
    }
}

/// The original-case remainder of `e.key` below the group, if the key is in it.
/// Folding never adds or removes `/`, so components can be skipped on the original.
fn strip_group<'a>(e: &'a Entry, folded_prefix: &str, depth: usize) -> Option<&'a str> {
    if !e.folded.starts_with(folded_prefix) {
        return None;
    }
    let mut rest = e.key.as_str();
    for _ in 0..depth {
        rest = rest.split_once('/')?.1;
    }
    Some(rest)
}

fn trim_ascii(s: &[u8]) -> &[u8] {
    let start = s
        .iter()
        .position(|c| !c.is_ascii_whitespace())
        .unwrap_or(s.len());
    let end = s
        .iter()
        .rposition(|c| !c.is_ascii_whitespace())
        .map_or(start, |e| e + 1);
    &s[start..end.max(start)]
}

struct IniLine {
    start: usize,
    len: usize,
    equals: Option<usize>,
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C)
}

fn is_special(c: u8) -> bool {
    matches!(c, b'\n' | b'\r' | b'"' | b';' | b'=' | b'\\')
}

/// Port of `QConfFileSettingsPrivate::readIniLine`.
fn read_ini_line(data: &[u8], pos: &mut usize) -> Option<IniLine> {
    let len = data.len();
    let mut in_quotes = false;
    let mut equals = None;
    let mut line_start = *pos;
    while line_start < len && is_space(data[line_start]) {
        line_start += 1;
    }
    let mut i = line_start;
    while i < len {
        while i < len && !is_special(data[i]) {
            i += 1;
        }
        if i >= len {
            break;
        }
        let ch = data[i];
        i += 1;
        match ch {
            b'=' => {
                if !in_quotes && equals.is_none() {
                    equals = Some(i - 1);
                }
            }
            b'\n' | b'\r' => {
                if i == line_start + 1 {
                    line_start += 1;
                } else if !in_quotes {
                    i -= 1;
                    break;
                }
            }
            b'\\' => {
                if i < len {
                    let c = data[i];
                    i += 1;
                    if i < len {
                        let c2 = data[i];
                        if (c == b'\n' && c2 == b'\r') || (c == b'\r' && c2 == b'\n') {
                            i += 1;
                        }
                    }
                }
            }
            b'"' => in_quotes = !in_quotes,
            _ => {
                // ';'
                if i == line_start + 1 {
                    while i < len && data[i] != b'\n' && data[i] != b'\r' {
                        i += 1;
                    }
                    while i < len && is_space(data[i]) {
                        i += 1;
                    }
                    line_start = i;
                } else if !in_quotes {
                    i -= 1;
                    break;
                }
            }
        }
    }
    *pos = i;
    let line_len = i.saturating_sub(line_start);
    (line_len > 0).then_some(IniLine {
        start: line_start,
        len: line_len,
        equals,
    })
}

/// Port of `QSettingsPrivate::iniUnescapedKey`: `\` -> `/`, `%XX` and `%UXXXX`.
fn unescape_key(key: &[u8], out: &mut String) {
    let decoded = String::from_utf8_lossy(key);
    let units: Vec<u16> = decoded.encode_utf16().collect();
    let mut buf: Vec<u16> = Vec::with_capacity(units.len());
    let mut i = 0;
    while i < units.len() {
        let ch = units[i];
        if ch == u16::from(b'\\') {
            buf.push(u16::from(b'/'));
            i += 1;
            continue;
        }
        if ch != u16::from(b'%') || i == units.len() - 1 {
            buf.push(ch);
            i += 1;
            continue;
        }
        let mut first = i + 1;
        let mut digits = 2;
        if units[i + 1] == u16::from(b'U') {
            first += 1;
            digits = 4;
        }
        if first + digits > units.len() {
            buf.push(ch);
            i += 1;
            continue;
        }
        let hex = String::from_utf16_lossy(&units[first..first + digits]);
        match u16::from_str_radix(&hex, 16) {
            Ok(v) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
                buf.push(v);
                i = first + digits;
            }
            _ => {
                buf.push(ch);
                i += 1;
            }
        }
    }
    out.push_str(&String::from_utf16_lossy(&buf));
}

/// One unit of an unescaped value: raw text or an escape-produced code unit.
#[derive(Clone, Copy, PartialEq)]
enum Piece {
    Raw(char),
    Esc(u32),
}

/// Port of `QSettingsPrivate::iniUnescapedStringList`. Returns `(is_list, items)`.
fn unescape_value(src: &[u8]) -> (bool, Vec<Vec<Piece>>) {
    const SIMPLE: [(u8, u32); 11] = [
        (b'a', 0x07),
        (b'b', 0x08),
        (b'f', 0x0C),
        (b'n', 0x0A),
        (b'r', 0x0D),
        (b't', 0x09),
        (b'v', 0x0B),
        (b'"', b'"' as u32),
        (b'?', b'?' as u32),
        (b'\'', b'\'' as u32),
        (b'\\', b'\\' as u32),
    ];
    let len = src.len();
    let mut items: Vec<Vec<Piece>> = Vec::new();
    let mut cur: Vec<Piece> = Vec::new();
    let mut is_list = false;
    let mut in_quoted = false;
    let mut cur_quoted = false;
    let mut chop_limit = 0usize;
    let mut i = 0usize;

    let skip_spaces = |i: &mut usize| {
        while *i < len && (src[*i] == b' ' || src[*i] == b'\t') {
            *i += 1;
        }
    };
    let chop = |cur: &mut Vec<Piece>, limit: usize| {
        while cur.len() > limit && matches!(cur.last(), Some(Piece::Raw(' ' | '\t'))) {
            cur.pop();
        }
    };

    skip_spaces(&mut i);
    let mut ended_early = false;
    while i < len {
        match src[i] {
            b'\\' => {
                i += 1;
                if i >= len {
                    ended_early = true;
                    break;
                }
                let ch = src[i];
                i += 1;
                if let Some(&(_, v)) = SIMPLE.iter().find(|(c, _)| *c == ch) {
                    cur.push(Piece::Esc(v));
                } else if ch == b'x' {
                    if i < len && src[i].is_ascii_hexdigit() {
                        let mut v: u16 = 0;
                        while i < len && src[i].is_ascii_hexdigit() {
                            let d = (src[i] as char).to_digit(16).unwrap_or(0) as u16;
                            v = v.wrapping_shl(4).wrapping_add(d);
                            i += 1;
                        }
                        cur.push(Piece::Esc(u32::from(v)));
                    }
                } else if (b'0'..=b'7').contains(&ch) {
                    let mut v: u16 = u16::from(ch - b'0');
                    while i < len && (b'0'..=b'7').contains(&src[i]) {
                        v = v.wrapping_shl(3).wrapping_add(u16::from(src[i] - b'0'));
                        i += 1;
                    }
                    cur.push(Piece::Esc(u32::from(v)));
                } else if (ch == b'\n' || ch == b'\r') && i < len {
                    let ch2 = src[i];
                    if (ch2 == b'\n' || ch2 == b'\r') && ch2 != ch {
                        i += 1;
                    }
                }
                // any other escaped character is skipped
                chop_limit = cur.len();
            }
            b'"' => {
                i += 1;
                cur_quoted = true;
                in_quoted = !in_quoted;
                if !in_quoted {
                    skip_spaces(&mut i);
                    chop_limit = cur.len();
                }
            }
            b',' if !in_quoted => {
                if !cur_quoted {
                    chop(&mut cur, chop_limit);
                }
                is_list = true;
                items.push(std::mem::take(&mut cur));
                cur_quoted = false;
                i += 1;
                skip_spaces(&mut i);
                chop_limit = 0;
            }
            _ => {
                let mut j = i + 1;
                while j < len && !matches!(src[j], b'\\' | b'"' | b',') {
                    j += 1;
                }
                // `,` inside quotes reaches this arm with j == i + 1 handled above.
                for c in String::from_utf8_lossy(&src[i..j]).chars() {
                    cur.push(Piece::Raw(c));
                }
                i = j;
            }
        }
    }
    if !ended_early && !cur_quoted {
        chop(&mut cur, chop_limit);
    }
    items.push(cur);
    (is_list, items)
}

fn pieces_to_string(pieces: &[Piece]) -> String {
    let mut units: Vec<u16> = Vec::with_capacity(pieces.len());
    for p in pieces {
        match *p {
            Piece::Raw(c) => {
                let mut buf = [0u16; 2];
                units.extend_from_slice(c.encode_utf16(&mut buf));
            }
            Piece::Esc(v) => units.push(v as u16),
        }
    }
    String::from_utf16_lossy(&units)
}

/// `@ByteArray` content: escapes give bytes (`QString::toLatin1`); raw non-ASCII
/// characters, which only appear in hand-edited files, are kept as UTF-8 instead of
/// Qt's `?` replacement.
fn pieces_to_bytes(pieces: &[Piece]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pieces.len());
    for p in pieces {
        match *p {
            Piece::Raw(c) if c.is_ascii() => out.push(c as u8),
            Piece::Raw(c) => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
            Piece::Esc(v) => out.push(if v <= 0xFF { v as u8 } else { b'?' }),
        }
    }
    out
}

/// Port of `QSettingsPrivate::stringToVariant` on top of the unescaper.
fn parse_value(raw: &[u8]) -> IniValue {
    let (is_list, mut items) = unescape_value(raw);
    if is_list {
        return IniValue::List(items.iter().map(|p| pieces_to_string(p)).collect());
    }
    let pieces = items.pop().unwrap_or_default();
    let starts = |tag: &str| {
        pieces.len() >= tag.len()
            && tag
                .chars()
                .zip(pieces.iter())
                .all(|(t, p)| *p == Piece::Raw(t))
    };
    let ends_paren = pieces.last() == Some(&Piece::Raw(')'));
    if pieces.first() == Some(&Piece::Raw('@')) {
        if ends_paren {
            let inner = |n: usize| &pieces[n..pieces.len() - 1];
            if starts("@ByteArray(") {
                return IniValue::ByteArray(pieces_to_bytes(inner(11)));
            }
            if starts("@String(") {
                return IniValue::String(pieces_to_string(inner(8)));
            }
            for tag in ["@Variant(", "@DateTime(", "@Rect(", "@Size(", "@Point("] {
                if starts(tag) {
                    return IniValue::Variant(pieces_to_bytes(inner(tag.len())));
                }
            }
            if pieces.len() == 10 && starts("@Invalid()") {
                return IniValue::Invalid;
            }
        }
        if starts("@@") {
            return IniValue::String(pieces_to_string(&pieces[1..]));
        }
    }
    IniValue::String(pieces_to_string(&pieces))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> IniValue {
        IniValue::String(v.to_string())
    }

    #[test]
    fn general_is_root_and_sections_prefix() {
        let q = QSettings::parse(
            b"[General]\r\ngameName=Skyrim Special Edition\r\n[Settings]\r\nlog_level=1\r\n",
        );
        assert_eq!(q.get("gameName"), Some(&s("Skyrim Special Edition")));
        assert_eq!(q.get("Settings/log_level"), Some(&s("1")));
        assert_eq!(
            q.get_in("General", "GAMENAME"),
            Some(&s("Skyrim Special Edition"))
        );
        assert_eq!(
            q.get_in("settings", "LOG_LEVEL").and_then(IniValue::to_int),
            Some(1)
        );
    }

    #[test]
    fn byte_array_with_doubled_backslashes_and_hex_utf8() {
        let q = QSettings::parse(
            b"[General]\ngamePath=@ByteArray(D:\\\\TrueAE\\\\TRUEAE_V54_EXT\\\\Stock Game)\n\
              docs=@ByteArray(C:\\\\Users\\\\x\\\\\\xd0\\x94\\xd0\\xbe\\xd0\\xba)\n",
        );
        assert_eq!(
            q.get("gamePath").map(IniValue::to_string_lossy).as_deref(),
            Some(r"D:\TrueAE\TRUEAE_V54_EXT\Stock Game")
        );
        assert_eq!(
            q.get("docs").map(IniValue::to_string_lossy).as_deref(),
            Some("C:\\Users\\x\\Док")
        );
    }

    #[test]
    fn hex_escape_eats_following_hex_digits_like_qt() {
        // Qt writes "\xd0\x94" for bytes; an escape followed by a literal hex digit
        // would be ambiguous, which is why Qt escapes that digit too.
        let q = QSettings::parse(b"a=@ByteArray(\\x41\\x42)\nb=\\x41B\n");
        assert_eq!(q.get("a"), Some(&IniValue::ByteArray(b"AB".to_vec())));
        // \x41B is a single escape U+041B (Cyrillic El).
        assert_eq!(q.get("b"), Some(&s("\u{041B}")));
    }

    #[test]
    fn percent_encoded_keys_and_groups() {
        let q =
            QSettings::parse(b"[PluginPersistance]\nPython%20Proxy\\tryInit=false\nKey%U0414=1\n");
        assert_eq!(
            q.get("PluginPersistance/Python Proxy/tryInit"),
            Some(&s("false"))
        );
        assert!(!q.bool_or("pluginpersistance/python proxy/tryinit", true));
        assert_eq!(q.get("PluginPersistance/KeyД"), Some(&s("1")));
        assert_eq!(q.child_groups("PluginPersistance"), vec!["Python Proxy"]);
    }

    #[test]
    fn quoted_values_lists_and_escaped_quotes() {
        let q = QSettings::parse(
            b"[Settings]\nexecutable_blacklist=\"Chrome.exe;Firefox.exe\"\n\
              filters=0, 0, 1\nargs=\\\"-sse\\\"\nquoted=\"a, b\" \ncomment=value ; trailing\n\
              spaced = padded value  \nempty=\n",
        );
        assert_eq!(
            q.get("Settings/executable_blacklist"),
            Some(&s("Chrome.exe;Firefox.exe"))
        );
        assert_eq!(
            q.get("Settings/filters"),
            Some(&IniValue::List(vec!["0".into(), "0".into(), "1".into()]))
        );
        assert_eq!(q.get("Settings/args"), Some(&s("\"-sse\"")));
        assert_eq!(q.get("Settings/quoted"), Some(&s("a, b")));
        assert_eq!(q.get("Settings/comment"), Some(&s("value")));
        assert_eq!(q.get("Settings/spaced"), Some(&s("padded value")));
        assert_eq!(q.get("Settings/empty"), Some(&s("")));
    }

    #[test]
    fn special_values() {
        let q = QSettings::parse(
            b"inv=@Invalid()\ncolor=@Variant(\\0\\0\\0\\x43\\x1@@)\nat=@@literal\nstr=@String(x)\n",
        );
        assert_eq!(q.get("inv"), Some(&IniValue::Invalid));
        assert!(matches!(q.get("color"), Some(IniValue::Variant(_))));
        assert_eq!(q.get("at"), Some(&s("@literal")));
        assert_eq!(q.get("str"), Some(&s("x")));
    }

    #[test]
    fn arrays_and_case_insensitive_duplicates() {
        let q = QSettings::parse(
            b"[customExecutables]\nsize=2\n1\\title=A\n1\\binary=./a.exe\n2\\title=B\n\
              [General]\nmodid=1\nMODID=2\n",
        );
        let arr = q.read_array("customExecutables");
        assert_eq!(arr.len(), 2);
        assert_eq!(lookup(&arr[0], "TITLE"), Some(&s("A")));
        assert_eq!(lookup(&arr[1], "binary"), None);
        assert_eq!(q.int_or("modid", 0), 2, "later duplicate wins");
    }

    #[test]
    fn utf8_values_bom_and_multiline_quotes() {
        let q =
            QSettings::parse("\u{FEFF}[General]\nnotes=\"line1\nline2\"\nname=Мод\n".as_bytes());
        assert_eq!(q.get("notes"), Some(&s("line1\nline2")));
        assert_eq!(q.get("name"), Some(&s("Мод")));
    }

    #[test]
    fn value_conversions() {
        assert!(s("true").to_bool());
        assert!(s("1").to_bool());
        assert!(!s("False").to_bool());
        assert!(!s("0").to_bool());
        assert!(!s("").to_bool());
        assert_eq!(s(" 42 ").to_int(), Some(42));
        assert_eq!(s("x").to_int(), None);
        assert_eq!(s(".mohidden").to_list(), vec![".mohidden".to_string()]);
    }
}
