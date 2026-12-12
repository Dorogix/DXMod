//! `meta.ini` edits of the list actions, in MO2's own format (QSettings INI, keys in
//! `[General]`): every other key, section and array (`installedFiles`, `[Plugins]`) stays as it
//! is, in its order, with the file's BOM and line ends; a changed value is escaped like Qt 6's
//! `iniEscapedString` (UTF-8 as is — the owner's build stores Cyrillic that way —, `\n` for a
//! line break, quotes around a value with `,` `;` `=` or edge spaces, `\"` and `\\`, a leading `@`
//! doubled), so MO2 2.5 reads back exactly what was written. A file that is not UTF-8 is not
//! touched (it would come back damaged). The write is crash-safe (temp file, write-through
//! rename).
//!
//! A separator's colour is MO2's `QColor` `@Variant` (see [`qcolor_value`]).

use std::path::Path;

use doryx_core::qsettings::QSettings;
use doryx_install::archive::ini::IniDoc;

/// The section of every key here.
pub const G: &str = "General";

/// The refusal of a `meta.ini` that is not UTF-8.
pub const NOT_UTF8: &str = "meta.ini этого мода не в кодировке UTF-8 — DXMod его не меняет, чтобы не \
     испортить. Исправьте файл в MO2 или вручную.";

/// `meta.ini` of a mod folder: its bytes (`None` when missing). Refuses a file that is not UTF-8.
pub fn read(dir: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(dir.join("meta.ini")) {
        Ok(b) => {
            let body = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b);
            if std::str::from_utf8(body).is_err() {
                return Err(NOT_UTF8.into());
            }
            Ok(Some(b))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("meta.ini не прочитан: {e}")),
    }
}

/// Writes `meta.ini` of a mod folder crash-safely.
pub fn write(dir: &Path, data: &[u8]) -> Result<(), String> {
    crate::timeline::store::write_durable(&dir.join("meta.ini"), data)
        .map_err(|e| format!("meta.ini не записан ({}): {e}", dir.display()))
}

/// An edit of one `meta.ini`: values read as MO2 reads them, lines changed in place.
pub struct Editor {
    doc: IniDoc,
    q: QSettings,
    old: Option<Vec<u8>>,
}

impl Editor {
    /// The editor of `old` (`None`: a new file).
    pub fn new(old: Option<Vec<u8>>) -> Editor {
        let (doc, q) = match &old {
            Some(b) => (IniDoc::parse(b), QSettings::parse(b)),
            None => (IniDoc::default(), QSettings::default()),
        };
        Editor { doc, q, old }
    }

    /// The value of `key` as MO2 reads it (`None` when absent).
    pub fn text(&self, key: &str) -> Option<String> {
        self.q.string(key)
    }

    /// The raw `@Variant` bytes of `key`, if it is one.
    pub fn variant(&self, key: &str) -> Option<Vec<u8>> {
        match self.q.get(key) {
            Some(doryx_core::qsettings::IniValue::Variant(b)) => Some(b.clone()),
            _ => None,
        }
    }

    /// The file as MO2 read it before this edit (the editor's changes not included).
    pub fn before(&self) -> doryx_core::MetaIni {
        doryx_core::MetaIni::from_settings(&self.q)
    }

    /// Whether `key` is in the file.
    pub fn has(&self, key: &str) -> bool {
        self.q.contains(key)
    }

    /// Sets a string value (Qt's escaping).
    pub fn set(&mut self, key: &str, value: &str) {
        self.doc.set(G, key, value);
    }

    /// Sets a value written as is (numbers, booleans, a `@Variant`).
    pub fn set_raw(&mut self, key: &str, raw: &str) {
        self.doc.set_raw(G, key, raw);
    }

    /// Sets `key` to `value` only when MO2 would read another value now (absent counts as "").
    /// Returns whether it changed.
    pub fn set_if_changed(&mut self, key: &str, value: &str) -> bool {
        if self.text(key).unwrap_or_default() == value && (self.has(key) || value.is_empty()) {
            return false;
        }
        self.set(key, value);
        true
    }

    /// Removes `key`.
    pub fn remove(&mut self, key: &str) {
        self.doc.remove_key(G, key);
    }

    /// The new bytes, `None` when they are the old ones.
    pub fn finish(self) -> Option<Vec<u8>> {
        let new = self.doc.to_bytes_keep_eol();
        (self.old.as_deref() != Some(new.as_slice())).then_some(new)
    }
}

/// `#rrggbb` (any case) → (r, g, b).
pub fn parse_hex(s: &str) -> Option<(u8, u8, u8)> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some((v(0)?, v(2)?, v(4)?))
}

/// MO2's `color` value of an RGB colour: `QVariant(QColor)` streamed as `QDataStream::Qt_4_0`
/// (type 67, spec 1 = RGB, then alpha, red, green, blue, pad as 16-bit — a channel `v` is
/// `v * 0x101`, as `QColor::fromRgb` keeps it) and escaped like Qt 6 `iniEscapedString` for a
/// `@Variant(` string: bytes below 0x20 and from 0x7F up as `\xHH` (lowercase, no leading zero),
/// NUL as `\0`, a hex digit right after such an escape also escaped, `"` and `\` with a backslash,
/// and the whole value in quotes when a byte is `,` `;` or `=`. The owner's build has exactly
/// `@Variant(\0\0\0\x43\x1\xc8\xc8\xe9\xe9\x83\x83\x5\x5\0\0)` for rgba(233, 131, 5, 200).
pub fn qcolor_value(r: u8, g: u8, b: u8, a: u8) -> String {
    let mut bytes: Vec<u8> = vec![0, 0, 0, 0x43, 1];
    for v in [a, r, g, b] {
        bytes.extend_from_slice(&[v, v]);
    }
    bytes.extend_from_slice(&[0, 0]);
    escape_variant(&bytes)
}

/// `@Variant(<bytes>)` escaped as Qt 6 writes it (see [`qcolor_value`]).
pub fn escape_variant(bytes: &[u8]) -> String {
    let mut out = String::from("@Variant(");
    let mut quotes = false;
    let mut escape_hex_next = false;
    let chars = bytes.iter().map(|&b| b as char).chain(std::iter::once(')'));
    for ch in chars {
        let c = ch as u32;
        if matches!(ch, ';' | ',' | '=') {
            quotes = true;
        }
        if escape_hex_next && ch.is_ascii_hexdigit() {
            out.push_str(&format!("\\x{c:x}"));
            continue;
        }
        escape_hex_next = false;
        match ch {
            '\0' => {
                out.push_str("\\0");
                escape_hex_next = true;
            }
            '\u{7}' => out.push_str("\\a"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{b}' => out.push_str("\\v"),
            '"' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ if c <= 0x1f || c >= 0x7f => {
                out.push_str(&format!("\\x{c:x}"));
                escape_hex_next = true;
            }
            _ => out.push(ch),
        }
    }
    if quotes {
        format!("\"{out}\"")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doryx_core::MetaIni;

    #[test]
    fn colours_are_written_byte_for_byte_as_mo2_writes_them() {
        // The owner's build (read-only): MO2 2.5's own values.
        assert_eq!(qcolor_value(233, 131, 5, 200), r"@Variant(\0\0\0\x43\x1\xc8\xc8\xe9\xe9\x83\x83\x5\x5\0\0)");
        assert_eq!(qcolor_value(255, 255, 255, 255), r"@Variant(\0\0\0\x43\x1\xff\xff\xff\xff\xff\xff\xff\xff\0\0)");
        assert_eq!(qcolor_value(192, 64, 0, 200), r"@Variant(\0\0\0\x43\x1\xc8\xc8\xc0\xc0@@\0\0\0\0)");
        assert_eq!(qcolor_value(122, 102, 189, 150), r"@Variant(\0\0\0\x43\x1\x96\x96zzff\xbd\xbd\0\0)");
        // A hex digit after an escape is escaped too; `,` `;` `=` put the value in quotes; `"`, `\`.
        assert_eq!(qcolor_value(0x31, 0x2c, 0x22, 0xff), "\"@Variant(\\0\\0\\0\\x43\\x1\\xff\\xff\\x31\\x31,,\\\"\\\"\\0\\0)\"");
        assert_eq!(qcolor_value(0x5c, 0x3d, 0x3b, 0x0a), "\"@Variant(\\0\\0\\0\\x43\\x1\\n\\n\\\\\\\\==;;\\0\\0)\"");
        // And they read back as the same colour.
        for (r, g, b, a) in [(233, 131, 5, 200), (0x31, 0x2c, 0x22, 0xff), (0x5c, 0x3d, 0x3b, 0x0a), (0, 0, 0, 0), (1, 2, 3, 4)] {
            let line = format!("[General]\r\ncolor={}\r\n", qcolor_value(r, g, b, a));
            let m = MetaIni::parse(line.as_bytes());
            assert_eq!(m.color, Some(format!("#{r:02x}{g:02x}{b:02x}")), "{line}");
            let q = QSettings::parse(line.as_bytes());
            let Some(doryx_core::qsettings::IniValue::Variant(v)) = q.get("color") else { panic!("{line}") };
            assert_eq!(doryx_core::metaini::qcolor_rgba(v), Some((r, g, b, a)));
        }
        assert_eq!(parse_hex("#E98305"), Some((0xe9, 0x83, 0x05)));
        assert_eq!(parse_hex("e98305"), None);
        assert_eq!(parse_hex("#e9830"), None);
        assert_eq!(parse_hex("#e9830g"), None);
    }

    #[test]
    fn values_round_trip_through_qts_reader() {
        let old = "\u{feff}[General]\r\ngameName=SkyrimSE\r\nmodid=12604\r\ncomments=old\r\n\r\n[installedFiles]\r\n1\\modid=12604\r\n1\\fileid=35407\r\nsize=1\r\n";
        let mut e = Editor::new(Some(old.as_bytes().to_vec()));
        for (key, value) in [
            ("comments", "Не обновлять, \"патч\" ломается; = важно"),
            ("notes", "Строка 1\nСтрока 2, с запятой\n\n  отступ и \\ слэш\t таб"),
            ("author", " @автор "),
            ("version", "1.2.3"),
        ] {
            e.set(key, value);
        }
        let new = e.finish().unwrap();
        let text = String::from_utf8(new.clone()).unwrap();
        assert!(text.starts_with("\u{feff}[General]\r\ngameName=SkyrimSE\r\nmodid=12604\r\ncomments="), "{text}");
        assert!(text.contains("\r\n\r\n[installedFiles]\r\n1\\modid=12604\r\n1\\fileid=35407\r\nsize=1\r\n"), "{text}");
        assert!(text.contains("Строка 1\\nСтрока 2"), "Cyrillic as UTF-8, line breaks escaped: {text}");
        let m = MetaIni::parse(&new);
        assert_eq!(m.comments.as_deref(), Some("Не обновлять, \"патч\" ломается; = важно"));
        assert_eq!(m.notes.as_deref(), Some("Строка 1\nСтрока 2, с запятой\n\n  отступ и \\ слэш\t таб"));
        assert_eq!(m.author.as_deref(), Some(" @автор "));
        assert_eq!(m.version.as_deref(), Some("1.2.3"));
        assert_eq!(m.installed_files.len(), 1);
        // Nothing to change: no new bytes.
        let mut same = Editor::new(Some(new.clone()));
        assert!(!same.set_if_changed("version", "1.2.3"));
        assert!(same.finish().is_none());
        // LF files stay LF.
        let mut lf = Editor::new(Some(b"[General]\nmodid=0\n".to_vec()));
        lf.set("comments", "x");
        assert_eq!(lf.finish().unwrap(), b"[General]\nmodid=0\ncomments=x\n");
    }
}
