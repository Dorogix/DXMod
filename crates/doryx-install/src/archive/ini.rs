//! Minimal editor for Qt `QSettings` INI files (`meta.ini`, downloads `.meta`): keeps every line
//! it does not touch (order, comments, BOM, other sections), replaces or appends keys, removes
//! groups. Values are escaped like Qt 6 `QSettingsPrivate::iniEscapedString`, so MO2 reads them
//! back unchanged. Keys are compared case-insensitively, as QSettings does on Windows.

/// One INI document.
#[derive(Debug, Clone, Default)]
pub struct IniDoc {
    bom: bool,
    lines: Vec<String>,
    /// The parsed file ended its lines with a bare LF (no CRLF anywhere).
    lf: bool,
}

fn section_of(line: &str) -> Option<&str> {
    let t = line.trim();
    (t.starts_with('[') && t.ends_with(']')).then(|| &t[1..t.len() - 1])
}

fn key_of(line: &str) -> Option<&str> {
    let t = line.trim_start();
    if t.starts_with(';') || t.starts_with('#') || section_of(t).is_some() {
        return None;
    }
    t.split_once('=').map(|(k, _)| k.trim())
}

/// Qt 6 `iniEscapedString` for a `QString` value (`variantToString` adds the `@@` escape).
pub fn escape_value(value: &str) -> String {
    let value: std::borrow::Cow<str> = if value.starts_with('@') {
        format!("@{value}").into()
    } else {
        value.into()
    };
    let mut out = String::with_capacity(value.len() + 2);
    let mut needs_quotes = false;
    let mut escape_next_if_hex = false;
    for ch in value.chars() {
        if matches!(ch, ';' | ',' | '=') {
            needs_quotes = true;
        }
        if escape_next_if_hex && ch.is_ascii_hexdigit() {
            out.push_str(&format!("\\x{:x}", ch as u32));
            continue;
        }
        escape_next_if_hex = false;
        match ch {
            '\0' => {
                out.push_str("\\0");
                escape_next_if_hex = true;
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
            ch if (ch as u32) <= 0x1f => {
                out.push_str(&format!("\\x{:x}", ch as u32));
                escape_next_if_hex = true;
            }
            ch => out.push(ch),
        }
    }
    if needs_quotes || out.starts_with(' ') || out.ends_with(' ') {
        format!("\"{out}\"")
    } else {
        out
    }
}

/// Loose reading of a raw value: surrounding quotes and `\\` / `\"` escapes removed.
pub fn unescape_simple(raw: &str) -> String {
    let t = raw.trim();
    let t = t
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(t);
    let mut out = String::with_capacity(t.len());
    let mut chars = t.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl IniDoc {
    /// Parses bytes (UTF-8, optional BOM, CRLF or LF).
    pub fn parse(data: &[u8]) -> IniDoc {
        let (bom, body) = match data.strip_prefix(b"\xEF\xBB\xBF") {
            Some(rest) => (true, rest),
            None => (false, data),
        };
        let text = String::from_utf8_lossy(body);
        let mut lines: Vec<String> = text.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect();
        if lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        let lf = body.contains(&b'\n') && !body.windows(2).any(|w| w == b"\r\n");
        IniDoc { bom, lines, lf }
    }

    /// Serialises with CRLF line ends (what MO2 / Qt write on Windows).
    pub fn to_bytes(&self) -> Vec<u8> {
        self.serialize(b"\r\n")
    }

    /// Serialises with the line ends the parsed file had: LF for a file that had only bare LFs,
    /// else CRLF (MO2's).
    pub fn to_bytes_keep_eol(&self) -> Vec<u8> {
        self.serialize(if self.lf { b"\n" } else { b"\r\n" })
    }

    fn serialize(&self, eol: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        if self.bom {
            out.extend_from_slice(b"\xEF\xBB\xBF");
        }
        for l in &self.lines {
            out.extend_from_slice(l.as_bytes());
            out.extend_from_slice(eol);
        }
        out
    }

    /// Line range `[start, end)` of the keys of `section` (`start` = the header line index,
    /// or `None` when the section does not exist). `General` also covers keys before any header.
    fn section_range(&self, section: &str) -> Option<(Option<usize>, usize, usize)> {
        let mut cur: Option<String> = None;
        let mut found: Option<(Option<usize>, usize)> = None;
        for (i, l) in self.lines.iter().enumerate() {
            if let Some(s) = section_of(l) {
                if let Some((h, b)) = found {
                    return Some((h, b, i));
                }
                cur = Some(s.to_string());
                if s.eq_ignore_ascii_case(section) {
                    found = Some((Some(i), i + 1));
                }
            } else if i == 0 && section.eq_ignore_ascii_case("General") && cur.is_none() {
                found = Some((None, 0));
            }
        }
        found.map(|(h, b)| (h, b, self.lines.len()))
    }

    /// Raw value of `key` in `section` (the later occurrence wins, like QSettings).
    pub fn get_raw(&self, section: &str, key: &str) -> Option<String> {
        let (_, b, e) = self.section_range(section)?;
        self.lines[b..e]
            .iter()
            .rev()
            .find(|l| key_of(l).is_some_and(|k| k.eq_ignore_ascii_case(key)))
            .and_then(|l| l.split_once('=').map(|(_, v)| v.trim().to_string()))
    }

    /// Value of `key` read loosely ([`unescape_simple`]).
    pub fn get(&self, section: &str, key: &str) -> Option<String> {
        self.get_raw(section, key).map(|v| unescape_simple(&v))
    }

    pub fn contains(&self, section: &str, key: &str) -> bool {
        self.get_raw(section, key).is_some()
    }

    /// Sets `key=raw_value` (already escaped): replaces the existing line(s), or appends after
    /// the last key line of the section (created at the end when missing).
    pub fn set_raw(&mut self, section: &str, key: &str, raw_value: &str) {
        let line = format!("{key}={raw_value}");
        match self.section_range(section) {
            Some((_, b, e)) => {
                let hits: Vec<usize> = (b..e)
                    .filter(|&i| key_of(&self.lines[i]).is_some_and(|k| k.eq_ignore_ascii_case(key)))
                    .collect();
                if let Some((&last, rest)) = hits.split_last() {
                    self.lines[last] = line;
                    for &i in rest.iter().rev() {
                        self.lines.remove(i);
                    }
                } else {
                    // After the last non-empty line of the section.
                    let mut at = e;
                    while at > b && self.lines[at - 1].trim().is_empty() {
                        at -= 1;
                    }
                    self.lines.insert(at, line);
                }
            }
            None => {
                if self.lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    self.lines.push(String::new());
                }
                self.lines.push(format!("[{section}]"));
                self.lines.push(line);
            }
        }
    }

    /// Sets a string value (escaped like Qt).
    pub fn set(&mut self, section: &str, key: &str, value: &str) {
        self.set_raw(section, key, &escape_value(value));
    }

    /// Removes every `key` line of `section`. A section left without keys is removed (Qt writes
    /// no empty sections); the blank line before the next section stays. Returns whether a line
    /// was removed.
    pub fn remove_key(&mut self, section: &str, key: &str) -> bool {
        let Some((header, b, e)) = self.section_range(section) else {
            return false;
        };
        let hits: Vec<usize> = (b..e)
            .filter(|&i| key_of(&self.lines[i]).is_some_and(|k| k.eq_ignore_ascii_case(key)))
            .collect();
        if hits.is_empty() {
            return false;
        }
        for &i in hits.iter().rev() {
            self.lines.remove(i);
        }
        let e = e - hits.len();
        if let Some(h) = header
            && self.lines[b..e].iter().all(|l| l.trim().is_empty())
        {
            self.lines.drain(h..e);
            while self.lines.last().is_some_and(|l| l.trim().is_empty()) {
                self.lines.pop();
            }
        }
        true
    }

    /// Removes a whole group: the `[group]` section and `group\...` keys in `[General]`.
    pub fn remove_group(&mut self, group: &str) {
        if let Some((Some(h), _, e)) = self.section_range(group) {
            let mut start = h;
            // Also drop the blank line that separated it from the previous section.
            if start > 0 && self.lines[start - 1].trim().is_empty() {
                start -= 1;
            }
            self.lines.drain(start..e);
        }
        let prefix = format!("{}\\", group.to_lowercase());
        if let Some((_, b, e)) = self.section_range("General") {
            let keep: Vec<String> = self.lines[b..e]
                .iter()
                .filter(|l| !key_of(l).is_some_and(|k| k.to_lowercase().starts_with(&prefix)))
                .cloned()
                .collect();
            self.lines.splice(b..e, keep);
        }
        while self.lines.last().is_some_and(|l| l.trim().is_empty()) {
            self.lines.pop();
        }
    }

    /// `(key suffix, raw value)` of the keys of section `group` (e.g. `1\modid`).
    pub fn section_keys(&self, group: &str) -> Vec<(String, String)> {
        let Some((_, b, e)) = self.section_range(group) else {
            return Vec::new();
        };
        self.lines[b..e]
            .iter()
            .filter_map(|l| {
                let k = key_of(l)?;
                let v = l.split_once('=')?.1.trim();
                Some((k.to_string(), v.to_string()))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qt_escaping() {
        assert_eq!(escape_value("Wine Duchess 4k.7z"), "Wine Duchess 4k.7z");
        assert_eq!(escape_value("13,3,39"), "\"13,3,39\"");
        assert_eq!(escape_value("-1,"), "\"-1,\"");
        assert_eq!(escape_value(r"C:\x"), r"C:\\x");
        assert_eq!(escape_value("a \"q\""), "a \\\"q\\\"");
        assert_eq!(escape_value(" lead"), "\" lead\"");
        assert_eq!(escape_value("@x"), "@@x");
        assert_eq!(escape_value("Броня"), "Броня");
        assert_eq!(escape_value(""), "");
        assert_eq!(unescape_simple("\"13,3\""), "13,3");
        assert_eq!(unescape_simple(r"C:\\x"), r"C:\x");
    }

    #[test]
    fn edit_keeps_other_lines() {
        let src = b"\xEF\xBB\xBF[General]\r\ngameName=SkyrimSE\r\nmodID=1\r\ninstalled=false\r\n\r\n[Other]\r\nx=1\r\n";
        let mut d = IniDoc::parse(src);
        assert_eq!(d.get("General", "modid").as_deref(), Some("1"));
        d.set_raw("General", "installed", "true");
        d.set_raw("General", "uninstalled", "false");
        let out = String::from_utf8(d.to_bytes()).unwrap();
        assert_eq!(
            out,
            "\u{feff}[General]\r\ngameName=SkyrimSE\r\nmodID=1\r\ninstalled=true\r\nuninstalled=false\r\n\r\n[Other]\r\nx=1\r\n"
        );
        let mut e = IniDoc::default();
        e.set("General", "a", "1");
        e.set_raw("installedFiles", "size", "0");
        assert_eq!(String::from_utf8(e.to_bytes()).unwrap(), "[General]\r\na=1\r\n\r\n[installedFiles]\r\nsize=0\r\n");
        e.remove_group("installedFiles");
        assert_eq!(String::from_utf8(e.to_bytes()).unwrap(), "[General]\r\na=1\r\n");
        // Keys before any header belong to [General].
        let f = IniDoc::parse(b"modid=5\nversion=1.0\n");
        assert_eq!(f.get("General", "version").as_deref(), Some("1.0"));
    }

    #[test]
    fn line_ends_as_found() {
        let mut lf = IniDoc::parse(b"[General]\nmodid=1\n\n[installedFiles]\nsize=0\n");
        lf.set("General", "comments", "a, b");
        assert_eq!(
            String::from_utf8(lf.to_bytes_keep_eol()).unwrap(),
            "[General]\nmodid=1\ncomments=\"a, b\"\n\n[installedFiles]\nsize=0\n"
        );
        let mut crlf = IniDoc::parse(b"\xEF\xBB\xBF[General]\r\nmodid=1\r\n");
        crlf.set("General", "notes", "x");
        assert_eq!(crlf.to_bytes_keep_eol(), b"\xEF\xBB\xBF[General]\r\nmodid=1\r\nnotes=x\r\n");
        let mut new = IniDoc::default();
        new.set("General", "a", "1");
        assert_eq!(new.to_bytes_keep_eol(), b"[General]\r\na=1\r\n");
    }

    #[test]
    fn removing_the_last_key_drops_its_section() {
        let src = "[General]\r\na=1\r\n\r\n[custom_overwrites]\r\nA=x\r\nB=y\r\n\r\n[Other]\r\nz=1\r\n";
        let mut d = IniDoc::parse(src.as_bytes());
        assert!(d.remove_key("custom_overwrites", "a"));
        assert!(!d.remove_key("custom_overwrites", "nope"));
        assert_eq!(
            String::from_utf8(d.to_bytes()).unwrap(),
            "[General]\r\na=1\r\n\r\n[custom_overwrites]\r\nB=y\r\n\r\n[Other]\r\nz=1\r\n"
        );
        assert!(d.remove_key("custom_overwrites", "B"));
        assert_eq!(String::from_utf8(d.to_bytes()).unwrap(), "[General]\r\na=1\r\n\r\n[Other]\r\nz=1\r\n");
        let mut last = IniDoc::parse(b"[General]\r\na=1\r\n\r\n[custom_overwrites]\r\nA=x\r\n");
        assert!(last.remove_key("custom_overwrites", "A"));
        assert_eq!(String::from_utf8(last.to_bytes()).unwrap(), "[General]\r\na=1\r\n");
    }
}
