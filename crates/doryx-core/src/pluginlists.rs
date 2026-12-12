//! The profile's plugin list files, byte-compatible with MO2 / `game_bethesda`:
//!
//! * `plugins.txt`: system ANSI code page, CRLF, MO2 header, `*name` = active, bare
//!   `name` = inactive, primary plugins omitted (`creationgameplugins.cpp`).
//! * `loadorder.txt`: UTF-8, CRLF, MO2 header, every plugin in load order including
//!   primary and inactive ones (`gamebryogameplugins.cpp`).
//! * `lockedorder.txt`: UTF-8, CRLF, MO2 header, `name|index` sorted by name
//!   case-insensitively (`pluginlist.cpp`).
//! * `archives.txt`: one archive name per line, UTF-8.

use serde::Serialize;

use crate::modlist::MO2_HEADER;
use crate::platform;
use crate::text::{cmp_fold, eq_fold, for_each_line, validate_list_name};

/// One line of `plugins.txt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginsTxtLine {
    /// Plugin file name.
    pub name: String,
    /// `*` prefix.
    pub active: bool,
}

/// Parses `plugins.txt` decoded from `code_page` (use [`platform::ansi_code_page`]
/// for MO2 parity). Mirrors `CreationGamePlugins::readPluginList`: lines starting
/// with `#` are skipped, the rest is trimmed, a leading `*` marks it active.
pub fn parse_plugins_txt(data: &[u8], code_page: u32) -> Vec<PluginsTxtLine> {
    let mut out = Vec::new();
    for raw in data.split(|&c| c == b'\n') {
        if raw.is_empty() || raw[0] == b'#' {
            continue;
        }
        let text = platform::decode_code_page(code_page, raw);
        let text = text.trim();
        let (name, active) = match text.strip_prefix('*') {
            Some(rest) => (rest, true),
            None => (text, false),
        };
        if !name.is_empty() {
            out.push(PluginsTxtLine {
                name: name.to_string(),
                active,
            });
        }
    }
    out
}

/// Result of encoding `plugins.txt`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EncodedPluginsTxt {
    /// File bytes.
    pub bytes: Vec<u8>,
    /// Names that have no exact representation in the code page. They are left out
    /// of the file (MO2 writes an empty line instead); the game could not load them
    /// anyway.
    pub unencodable: Vec<String>,
}

/// Writes `plugins.txt` in `code_page`. `lines` must already exclude primary
/// plugins and be in load order.
pub fn serialize_plugins_txt<'a>(
    lines: impl IntoIterator<Item = (&'a str, bool)>,
    code_page: u32,
) -> crate::Result<EncodedPluginsTxt> {
    let mut bytes = Vec::with_capacity(128 * 1024);
    bytes.extend_from_slice(MO2_HEADER.as_bytes());
    bytes.extend_from_slice(b"\r\n");
    let mut unencodable = Vec::new();
    for (name, active) in lines {
        validate_list_name(name)?;
        match platform::encode_code_page(code_page, name) {
            Some(encoded) => {
                if active {
                    bytes.push(b'*');
                }
                bytes.extend_from_slice(&encoded);
                bytes.extend_from_slice(b"\r\n");
            }
            None => unencodable.push(name.to_string()),
        }
    }
    Ok(EncodedPluginsTxt { bytes, unencodable })
}

/// Parses `loadorder.txt` (`MOBase::forEachLineInFile`: trimmed, `#` and empty lines
/// skipped, UTF-8). Duplicates are kept; consumers de-duplicate case-insensitively.
pub fn parse_loadorder_txt(data: &[u8]) -> Vec<String> {
    for_each_line(data).collect()
}

/// Writes `loadorder.txt` (UTF-8): every plugin in load order.
pub fn serialize_loadorder_txt<'a>(
    names: impl IntoIterator<Item = &'a str>,
) -> crate::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(128 * 1024);
    out.extend_from_slice(MO2_HEADER.as_bytes());
    out.extend_from_slice(b"\r\n");
    for name in names {
        validate_list_name(name)?;
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    Ok(out)
}

/// One `lockedorder.txt` entry: the plugin is pinned to load-order index `index`
/// (its position among *enabled* plugins, counted from 0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockedEntry {
    /// Plugin file name.
    pub name: String,
    /// Locked load-order index.
    pub index: u32,
}

/// Parsed `lockedorder.txt`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockedOrderFile {
    /// Valid entries, file order, case-insensitive duplicates merged (later index
    /// wins, first spelling kept, like MO2's map).
    pub entries: Vec<LockedEntry>,
    /// Lines MO2 rejects (not exactly one `|`, negative index) or that are not a
    /// number (MO2 would silently read those as index 0).
    pub invalid_lines: Vec<String>,
}

/// Parses `lockedorder.txt` like `PluginList::readLockedOrderFrom` (text mode, so
/// `\r\n` counts as `\n`; the name is not trimmed, the index is).
pub fn parse_lockedorder_txt(data: &[u8]) -> LockedOrderFile {
    let mut file = LockedOrderFile::default();
    for raw in data.split(|&c| c == b'\n') {
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        if line.is_empty() || line[0] == b'#' {
            continue;
        }
        let fields: Vec<&[u8]> = line.split(|&c| c == b'|').collect();
        let text = || String::from_utf8_lossy(line).trim().to_string();
        if fields.len() != 2 {
            file.invalid_lines.push(text());
            continue;
        }
        let name = String::from_utf8_lossy(fields[0]).into_owned();
        let Ok(index) = String::from_utf8_lossy(fields[1]).trim().parse::<i64>() else {
            file.invalid_lines.push(text());
            continue;
        };
        let Ok(index) = u32::try_from(index) else {
            file.invalid_lines.push(text());
            continue;
        };
        match file.entries.iter_mut().find(|e| eq_fold(&e.name, &name)) {
            Some(existing) => existing.index = index,
            None => file.entries.push(LockedEntry { name, index }),
        }
    }
    file
}

/// Writes `lockedorder.txt` (UTF-8), sorted case-insensitively by name like MO2's
/// `std::map<QString, int, FileNameComparator>`.
pub fn serialize_lockedorder_txt(entries: &[LockedEntry]) -> crate::Result<Vec<u8>> {
    let mut sorted: Vec<&LockedEntry> = Vec::with_capacity(entries.len());
    for e in entries {
        validate_list_name(&e.name)?;
        match sorted.iter().position(|s| eq_fold(&s.name, &e.name)) {
            Some(i) => sorted[i] = e,
            None => sorted.push(e),
        }
    }
    sorted.sort_by(|a, b| cmp_fold(&a.name, &b.name));
    let mut out = Vec::new();
    out.extend_from_slice(MO2_HEADER.as_bytes());
    out.extend_from_slice(b"\r\n");
    for e in sorted {
        out.extend_from_slice(format!("{}|{}\r\n", e.name, e.index).as_bytes());
    }
    Ok(out)
}

/// Parses `archives.txt` (one archive file name per line).
pub fn parse_archives_txt(data: &[u8]) -> Vec<String> {
    for_each_line(data).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_txt_ansi_round_trip_with_cyrillic() {
        // Built with code page 1251 explicitly so the test does not depend on the
        // machine's ANSI code page.
        let lines = [
            ("unofficial skyrim special edition patch.esp", true),
            ("Броня Даэдра.esp", true),
            ("Disabled.esp", false),
        ];
        let enc = serialize_plugins_txt(lines, 1251).unwrap();
        assert!(enc.unencodable.is_empty());
        let mut expected = b"# This file was automatically generated by Mod Organizer.\r\n\
            *unofficial skyrim special edition patch.esp\r\n*"
            .to_vec();
        expected.extend_from_slice(&[
            0xC1, 0xF0, 0xEE, 0xED, 0xFF, b' ', 0xC4, 0xE0, 0xFD, 0xE4, 0xF0, 0xE0,
        ]);
        expected.extend_from_slice(b".esp\r\nDisabled.esp\r\n");
        assert_eq!(enc.bytes, expected);

        let parsed = parse_plugins_txt(&enc.bytes, 1251);
        let back: Vec<(&str, bool)> = parsed.iter().map(|l| (l.name.as_str(), l.active)).collect();
        assert_eq!(back, lines);
        let again = serialize_plugins_txt(back, 1251).unwrap();
        assert_eq!(again.bytes, enc.bytes, "byte-for-byte round trip");
    }

    #[test]
    fn plugins_txt_system_code_page_round_trip() {
        let cp = platform::ansi_code_page();
        let name = "Броня.esp";
        if let Ok(enc) = serialize_plugins_txt([(name, true)], cp) {
            if enc.unencodable.is_empty() {
                let parsed = parse_plugins_txt(&enc.bytes, cp);
                assert_eq!(
                    parsed,
                    [PluginsTxtLine {
                        name: name.into(),
                        active: true
                    }]
                );
            } else {
                assert_eq!(enc.unencodable, [name], "not representable in ACP {cp}");
            }
        }
    }

    #[test]
    fn plugins_txt_reports_unencodable() {
        let enc = serialize_plugins_txt([("日本.esp", true), ("ok.esp", false)], 1251).unwrap();
        assert_eq!(enc.unencodable, ["日本.esp"]);
        assert!(enc.bytes.ends_with(b"ok.esp\r\n"));
    }

    #[test]
    fn loadorder_round_trip() {
        let original = "# This file was automatically generated by Mod Organizer.\r\nSkyrim.esm\r\nUpdate.esm\r\nМод.esp\r\n";
        let names = parse_loadorder_txt(original.as_bytes());
        assert_eq!(names, ["Skyrim.esm", "Update.esm", "Мод.esp"]);
        let bytes = serialize_loadorder_txt(names.iter().map(String::as_str)).unwrap();
        assert_eq!(bytes, original.as_bytes());
    }

    #[test]
    fn lockedorder_parse_and_write() {
        let original = "# This file was automatically generated by Mod Organizer.\r\n\
                        [Christine] Dragon Berserkr.esp|851\r\n\
                        [ELLE] Devil Parade.esp|889\r\n\
                        [NINI] Red Nose.esp|795\r\n";
        let f = parse_lockedorder_txt(original.as_bytes());
        assert!(f.invalid_lines.is_empty());
        assert_eq!(f.entries.len(), 3);
        assert_eq!(
            f.entries[2],
            LockedEntry {
                name: "[NINI] Red Nose.esp".into(),
                index: 795
            }
        );
        assert_eq!(
            serialize_lockedorder_txt(&f.entries).unwrap(),
            original.as_bytes()
        );

        let messy = b"a.esp|1\nbad line\nb.esp|x\nc.esp|-3\nA.ESP|7\n#c|1\nd.esp| 12 \r\n";
        let f = parse_lockedorder_txt(messy);
        assert_eq!(
            f.entries,
            [
                LockedEntry {
                    name: "a.esp".into(),
                    index: 7
                },
                LockedEntry {
                    name: "d.esp".into(),
                    index: 12
                }
            ]
        );
        assert_eq!(f.invalid_lines, ["bad line", "b.esp|x", "c.esp|-3"]);
        // Sorted case-insensitively on write.
        let out = serialize_lockedorder_txt(&[
            LockedEntry {
                name: "b.esp".into(),
                index: 2,
            },
            LockedEntry {
                name: "A.esp".into(),
                index: 1,
            },
        ])
        .unwrap();
        assert!(out.ends_with(b"A.esp|1\r\nb.esp|2\r\n"));
    }

    #[test]
    fn archives() {
        assert_eq!(
            parse_archives_txt(b"Skyrim - Misc.bsa\r\nSkyrim - Shaders.bsa\r\n"),
            ["Skyrim - Misc.bsa", "Skyrim - Shaders.bsa"]
        );
    }
}
