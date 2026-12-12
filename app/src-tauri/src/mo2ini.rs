//! Line-level edits of `ModOrganizer.ini` (MO2 parity, part 2): `[General] selected_profile`
//! (a profile renamed) and the `[customExecutables]` array (own programs). Written as Qt 6's
//! `QSettings` writes them, every other line kept byte for byte — the file's line ends (the
//! owner's file has LF), its BOM, other sections, keys MO2 has and DXMod does not know.
//!
//! - `selected_profile` is MO2's `QByteArray` of the UTF-8 name (`setSelectedProfileName`):
//!   `@ByteArray(<bytes>)`, bytes from 0x7F up as `\xHH` (lowercase), a hex digit right after
//!   such an escape escaped too, `"` / `\` with a backslash, quotes around a value with `,` `;`
//!   `=` (Qt 6 `iniEscapedString` without the codec for `@ByteArray(`).
//! - `[customExecutables]` is a Qt array: `size=N`, then `1\key=value` … `N\key=value`, every
//!   entry's keys in Qt's order (ordinal, `arguments`, `binary`, `hide`, `ownicon`,
//!   `steamAppID`, `title`, `toolbar`, `workingDirectory`). The array is rewritten whole and
//!   numbered from 1 (as `Settings::setExecutables` does); the values of keys DXMod does not
//!   change stay as they were written.
//!
//! A file that is not UTF-8 is not changed (refused in Russian).

use doryx_core::qsettings::QSettings;

/// The array of MO2's programs.
pub const EXECUTABLES: &str = "customExecutables";

/// The refusal of a `ModOrganizer.ini` that is not UTF-8.
pub const NOT_UTF8: &str = "ModOrganizer.ini не в кодировке UTF-8 — DXMod его не меняет, чтобы не испортить.";

/// A parsed file: its lines (without line ends), BOM, line end and whether the last line ended.
#[derive(Debug, Clone)]
pub struct Mo2Ini {
    bom: bool,
    lines: Vec<String>,
    eol: &'static str,
    final_eol: bool,
}

/// One entry of the executables array: (key without the `N\`, raw value as written).
pub type ExeEntry = Vec<(String, String)>;

fn header(line: &str) -> Option<&str> {
    let t = line.trim();
    (t.starts_with('[') && t.ends_with(']') && t.len() >= 2).then(|| t[1..t.len() - 1].trim())
}

fn key_raw(line: &str) -> Option<(&str, &str)> {
    let t = line.trim_start();
    if t.starts_with(';') || t.starts_with('#') || header(t).is_some() {
        return None;
    }
    t.split_once('=').map(|(k, v)| (k.trim(), v.trim()))
}

/// The value MO2 reads from a raw INI value.
pub fn read_raw(raw: &str) -> String {
    QSettings::parse(format!("v={raw}").as_bytes()).string("v").unwrap_or_default()
}

/// `@ByteArray(...)` of `bytes`, escaped as Qt 6 writes it (see the module docs).
pub fn bytearray_value(bytes: &[u8]) -> String {
    let mut out = String::from("@ByteArray(");
    let mut quotes = false;
    let mut escape_hex_next = false;
    for &b in bytes.iter().chain(std::iter::once(&b')')) {
        let ch = b as char;
        if matches!(ch, ';' | ',' | '=') {
            quotes = true;
        }
        if escape_hex_next && ch.is_ascii_hexdigit() {
            out.push_str(&format!("\\x{b:x}"));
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
            _ if b <= 0x1f || b >= 0x7f => {
                out.push_str(&format!("\\x{b:x}"));
                escape_hex_next = true;
            }
            _ => out.push(ch),
        }
    }
    if quotes { format!("\"{out}\"") } else { out }
}

impl Mo2Ini {
    /// Parses the bytes; `Err` (Russian) when they are not UTF-8.
    pub fn parse(data: &[u8]) -> Result<Mo2Ini, String> {
        let (bom, body) = match data.strip_prefix(b"\xEF\xBB\xBF") {
            Some(rest) => (true, rest),
            None => (false, data),
        };
        let text = std::str::from_utf8(body).map_err(|_| NOT_UTF8.to_string())?;
        let eol = if text.contains("\r\n") || !text.contains('\n') { "\r\n" } else { "\n" };
        let final_eol = text.is_empty() || text.ends_with('\n');
        let mut lines: Vec<String> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect();
        if final_eol {
            lines.pop();
        }
        Ok(Mo2Ini { bom, lines, eol, final_eol })
    }

    /// The bytes, with the file's BOM and line ends.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if self.bom {
            out.extend_from_slice(b"\xEF\xBB\xBF");
        }
        let n = self.lines.len();
        for (i, l) in self.lines.iter().enumerate() {
            out.extend_from_slice(l.as_bytes());
            if i + 1 < n || self.final_eol {
                out.extend_from_slice(self.eol.as_bytes());
            }
        }
        out
    }

    /// (header line, first body line, end) of `section`; `[General]` also covers keys before
    /// any header (header `None`).
    fn section(&self, name: &str) -> Option<(Option<usize>, usize, usize)> {
        let general = name.eq_ignore_ascii_case("General");
        let mut found: Option<(Option<usize>, usize)> = None;
        for (i, l) in self.lines.iter().enumerate() {
            if let Some(h) = header(l) {
                if let Some((hd, b)) = found {
                    return Some((hd, b, i));
                }
                if h.eq_ignore_ascii_case(name) {
                    found = Some((Some(i), i + 1));
                }
            } else if general && i == 0 {
                found = Some((None, 0));
            }
        }
        found.map(|(h, b)| (h, b, self.lines.len()))
    }

    /// The raw value of `key` in `[General]` (the last one, as Qt reads it).
    pub fn general_raw(&self, key: &str) -> Option<String> {
        let (_, b, e) = self.section("General")?;
        self.lines[b..e]
            .iter()
            .rev()
            .find_map(|l| key_raw(l).filter(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.to_string()))
    }

    /// Sets `key=raw` in `[General]`: the existing line(s) replaced in place (the last one kept),
    /// else added after the section's last key (a `[General]` made at the top when missing).
    pub fn set_general_raw(&mut self, key: &str, raw: &str) {
        let line = format!("{key}={raw}");
        match self.section("General") {
            Some((_, b, e)) => {
                let hits: Vec<usize> =
                    (b..e).filter(|&i| key_raw(&self.lines[i]).is_some_and(|(k, _)| k.eq_ignore_ascii_case(key))).collect();
                if let Some((&last, rest)) = hits.split_last() {
                    self.lines[last] = line;
                    for &i in rest.iter().rev() {
                        self.lines.remove(i);
                    }
                } else {
                    let mut at = e;
                    while at > b && self.lines[at - 1].trim().is_empty() {
                        at -= 1;
                    }
                    self.lines.insert(at, line);
                }
            }
            None => {
                let mut head = vec!["[General]".to_string(), line];
                if !self.lines.is_empty() {
                    head.push(String::new());
                }
                self.lines.splice(0..0, head);
            }
        }
    }

    /// The executables array: the entries (1..=size, in order) and the section's other lines.
    pub fn executables(&self) -> Vec<ExeEntry> {
        let Some((_, b, e)) = self.section(EXECUTABLES) else {
            return Vec::new();
        };
        let mut size: Option<usize> = None;
        let mut by_index: std::collections::BTreeMap<usize, ExeEntry> = std::collections::BTreeMap::new();
        for l in &self.lines[b..e] {
            let Some((k, v)) = key_raw(l) else { continue };
            if k.eq_ignore_ascii_case("size") {
                size = read_raw(v).trim().parse().ok();
                continue;
            }
            let Some((n, sub)) = k.split_once('\\') else { continue };
            let Ok(n) = n.trim().parse::<usize>() else { continue };
            if n == 0 || sub.is_empty() {
                continue;
            }
            let entry = by_index.entry(n).or_default();
            match entry.iter_mut().find(|(s, _)| s.eq_ignore_ascii_case(sub)) {
                Some(slot) => slot.1 = v.to_string(),
                None => entry.push((sub.to_string(), v.to_string())),
            }
        }
        let size = size.unwrap_or_else(|| by_index.keys().next_back().copied().unwrap_or(0));
        by_index.into_iter().filter(|(n, _)| *n <= size).map(|(_, e)| e).collect()
    }

    /// Replaces the executables array with `entries` (numbered from 1, keys in Qt's order).
    /// Blank lines that ended the section stay; a missing section is added at the end.
    pub fn set_executables(&mut self, entries: &[ExeEntry]) {
        let mut body = vec![format!("size={}", entries.len())];
        for (i, e) in entries.iter().enumerate() {
            let mut keys: Vec<&(String, String)> = e.iter().collect();
            keys.sort_by(|a, b| a.0.cmp(&b.0));
            for (k, v) in keys {
                body.push(format!("{}\\{k}={v}", i + 1));
            }
        }
        match self.section(EXECUTABLES) {
            Some((_, b, e)) => {
                let mut end = e;
                while end > b && self.lines[end - 1].trim().is_empty() {
                    end -= 1;
                }
                self.lines.splice(b..end, body);
            }
            None => {
                if self.lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    self.lines.push(String::new());
                }
                self.lines.push(format!("[{EXECUTABLES}]"));
                self.lines.extend(body);
                self.final_eol = true;
            }
        }
    }
}

/// The value of `key` in an entry (as MO2 reads it), `None` when absent.
pub fn entry_value(e: &ExeEntry, key: &str) -> Option<String> {
    e.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| read_raw(v))
}

/// Sets `key` of an entry to an already escaped value (the key added when missing).
pub fn entry_set(e: &mut ExeEntry, key: &str, raw: String) {
    match e.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
        Some(slot) => slot.1 = raw,
        None => e.push((key.to_string(), raw)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The owner's file (read-only) has this shape: LF, `[General]` first, the array in Qt's
    /// key order.
    const SAMPLE: &str = "[General]\ngameName=Skyrim Special Edition\nselected_profile=@ByteArray(V5.5 NO-LORE)\n\
                          gamePath=@ByteArray(Stock Game)\nversion=2.5.2\n\n[customExecutables]\nsize=2\n\
                          1\\arguments=\n1\\binary=./Stock Game/skse64_loader.exe\n1\\hide=false\n1\\ownicon=true\n\
                          1\\steamAppID=\n1\\title=Skyrim TrueAE\n1\\toolbar=false\n1\\workingDirectory=\n\
                          2\\arguments=\n2\\binary=./tools/Mopy/Wrye Bash.exe\n2\\hide=false\n2\\ownicon=false\n\
                          2\\steamAppID=\n2\\title=Wrye Bash\n2\\toolbar=true\n2\\workingDirectory=.\\\\tools\\\\Mopy\n\
                          \n[recentDirectories]\nsize=0\n";

    #[test]
    fn bytearrays_are_qts() {
        assert_eq!(bytearray_value(b"V5.5 NO-LORE"), "@ByteArray(V5.5 NO-LORE)");
        assert_eq!(bytearray_value("Тест1".as_bytes()), r"@ByteArray(\xd0\xa2\xd0\xb5\xd1\x81\xd1\x82\x31)");
        assert_eq!(bytearray_value(b"a,b"), "\"@ByteArray(a,b)\"");
        assert_eq!(bytearray_value(b"a\"b\\c"), r#"@ByteArray(a\"b\\c)"#);
        for name in ["Тест1", "V5.4 LORE", "Профиль, копия", "a\"b\\c", "ё"] {
            let line = format!("[General]\nselected_profile={}\n", bytearray_value(name.as_bytes()));
            assert_eq!(QSettings::parse(line.as_bytes()).string("selected_profile").as_deref(), Some(name), "{line}");
        }
    }

    #[test]
    fn general_keys_change_in_place() {
        let mut ini = Mo2Ini::parse(SAMPLE.as_bytes()).unwrap();
        assert_eq!(read_raw(&ini.general_raw("selected_profile").unwrap()), "V5.5 NO-LORE");
        ini.set_general_raw("selected_profile", &bytearray_value("Новый".as_bytes()));
        let out = String::from_utf8(ini.to_bytes()).unwrap();
        assert_eq!(
            out,
            SAMPLE.replace("@ByteArray(V5.5 NO-LORE)", r"@ByteArray(\xd0\x9d\xd0\xbe\xd0\xb2\xd1\x8b\xd0\xb9)")
        );
        // CRLF, BOM, no final line end; a missing key goes after the section's last key.
        let mut c = Mo2Ini::parse(b"\xEF\xBB\xBF[General]\r\ngameName=X\r\n\r\n[Settings]\r\na=1").unwrap();
        c.set_general_raw("selected_profile", "@ByteArray(P)");
        assert_eq!(c.to_bytes(), b"\xEF\xBB\xBF[General]\r\ngameName=X\r\nselected_profile=@ByteArray(P)\r\n\r\n[Settings]\r\na=1");
        let mut d = Mo2Ini::parse(b"[Settings]\na=1\n").unwrap();
        d.set_general_raw("k", "v");
        assert_eq!(d.to_bytes(), b"[General]\nk=v\n\n[Settings]\na=1\n");
        assert!(Mo2Ini::parse(b"[General]\nx=\xff\n").is_err());
    }

    #[test]
    fn the_array_round_trips_byte_for_byte() {
        let mut ini = Mo2Ini::parse(SAMPLE.as_bytes()).unwrap();
        let exes = ini.executables();
        assert_eq!(exes.len(), 2);
        assert_eq!(entry_value(&exes[1], "title").as_deref(), Some("Wrye Bash"));
        assert_eq!(entry_value(&exes[1], "workingDirectory").as_deref(), Some(r".\tools\Mopy"));
        ini.set_executables(&exes);
        assert_eq!(String::from_utf8(ini.to_bytes()).unwrap(), SAMPLE);
        // Renumbered, unknown keys kept, sorted like Qt; size 0 when empty.
        let mut one = exes[1].clone();
        one.push(("zzUnknown".into(), "@Variant(\\0)".into()));
        one.push(("minimizeToSystemTray".into(), "false".into()));
        ini.set_executables(&[one]);
        let out = String::from_utf8(ini.to_bytes()).unwrap();
        assert!(
            out.contains(
                "[customExecutables]\nsize=1\n1\\arguments=\n1\\binary=./tools/Mopy/Wrye Bash.exe\n1\\hide=false\n\
                 1\\minimizeToSystemTray=false\n1\\ownicon=false\n1\\steamAppID=\n1\\title=Wrye Bash\n1\\toolbar=true\n\
                 1\\workingDirectory=.\\\\tools\\\\Mopy\n1\\zzUnknown=@Variant(\\0)\n\n[recentDirectories]\n"
            ),
            "{out}"
        );
        ini.set_executables(&[]);
        assert!(ini.executables().is_empty());
        assert!(String::from_utf8(ini.to_bytes()).unwrap().contains("[customExecutables]\nsize=0\n\n[recentDirectories]"));
        // A file without the section gets it at the end.
        let mut bare = Mo2Ini::parse(b"[General]\r\ngameName=X\r\n").unwrap();
        bare.set_executables(&[vec![("title".into(), "A".into())]]);
        assert_eq!(bare.to_bytes(), b"[General]\r\ngameName=X\r\n\r\n[customExecutables]\r\nsize=1\r\n1\\title=A\r\n");
        // Entries past `size` are not MO2's (it reads 1..=size).
        let stale = Mo2Ini::parse(b"[customExecutables]\nsize=1\n1\\title=A\n2\\title=B\n").unwrap();
        assert_eq!(stale.executables().len(), 1);
    }
}
