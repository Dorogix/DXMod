//! The output mod of a tool = MO2's «Create files in mod instead of overwrite»: profile
//! `settings.ini` `[custom_overwrites] <executable title>=<mod name>`, read and written the way
//! MO2 does (`EditExecutablesDialog::commitChanges` → `Profile::storeSetting` /
//! `removeSetting` → Qt `QSettings`). The key is the executable title escaped like Qt 6
//! `QSettingsPrivate::iniEscapedKey` (`%XX`, `%UXXXX`, `/` → `\`), the value like
//! `iniEscapedString`; lines DXMod does not touch stay byte for byte.
//!
//! A new output mod is created like MO2's `OrganizerCore::createMod`: the folder plus its
//! `meta.ini` (`modid=0`, empty `version` / `newestVersion`, `category=0`, empty
//! `installationFile`, an empty `installedFiles` array), keys in Qt's order.

use doryx_install::archive::ini::{IniDoc, escape_value};

/// The `[custom_overwrites]` section.
pub const SECTION: &str = "custom_overwrites";

/// Qt 6 `QSettingsPrivate::iniEscapedKey`.
pub fn escape_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 8);
    for c in key.encode_utf16() {
        match c {
            0x2F => out.push('\\'),
            c if (c < 0x80)
                && ((c as u8).is_ascii_alphanumeric() || matches!(c as u8, b'_' | b'-' | b'.')) =>
            {
                out.push(c as u8 as char)
            }
            c if c <= 0xFF => out.push_str(&format!("%{c:02X}")),
            c => out.push_str(&format!("%U{c:04X}")),
        }
    }
    out
}

/// Profile `settings.ini` bytes with `title` → `mod_name` (`None`: the entry removed).
/// Returns `None` when nothing changes.
pub fn set_custom_overwrite(settings: &[u8], title: &str, mod_name: Option<&str>) -> Option<Vec<u8>> {
    let mut doc = IniDoc::parse(settings);
    let key = escape_key(title);
    let changed = match mod_name {
        Some(m) => {
            let raw = escape_value(m);
            if doc.get_raw(SECTION, &key).as_deref() == Some(raw.as_str()) {
                false
            } else {
                doc.set_raw(SECTION, &key, &raw);
                true
            }
        }
        None => doc.remove_key(SECTION, &key),
    };
    changed.then(|| doc.to_bytes())
}

/// Profile `settings.ini` bytes with every `[custom_overwrites]` value that names mod `from`
/// (ignoring case, as MO2 finds the mod) set to `to` (`renameMod`: a tool's output mod follows
/// its folder). Only the value of such a line changes (escaped like Qt); every other byte — the
/// BOM, other sections and keys, comments, line ends — stays. `None` when nothing changes.
pub fn rename_custom_overwrites(settings: &[u8], from: &str, to: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(settings.len() + 16);
    let mut section: Option<String> = None;
    let mut changed = false;
    for raw in settings.split_inclusive(|&c| c == b'\n') {
        let body = raw.strip_suffix(b"\n").unwrap_or(raw);
        let body = body.strip_suffix(b"\r").unwrap_or(body);
        let eol = &raw[body.len()..];
        let text = String::from_utf8_lossy(body);
        let t = text.trim().trim_start_matches('\u{feff}');
        if t.starts_with('[') && t.ends_with(']') {
            section = Some(t[1..t.len() - 1].trim().to_string());
            out.extend_from_slice(raw);
            continue;
        }
        let in_section = section.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(SECTION));
        let eq = body.iter().position(|&c| c == b'=');
        let hit = match (in_section, eq) {
            (true, Some(i)) if !t.starts_with(';') && !t.starts_with('#') => {
                let mut probe = b"v=".to_vec();
                probe.extend_from_slice(&body[i + 1..]);
                doryx_core::qsettings::QSettings::parse(&probe)
                    .string("v")
                    .is_some_and(|v| doryx_core::text::eq_fold(&v, from))
                    .then_some(i)
            }
            _ => None,
        };
        match hit {
            Some(i) => {
                out.extend_from_slice(&body[..=i]);
                out.extend_from_slice(escape_value(to).as_bytes());
                out.extend_from_slice(eol);
                changed = true;
            }
            None => out.extend_from_slice(raw),
        }
    }
    changed.then_some(out)
}

/// `meta.ini` of a mod created empty (MO2 `createMod`, written by `QSettings`: new keys sorted
/// by name, sections by name, CRLF).
pub fn empty_mod_meta_ini() -> &'static str {
    "[General]\r\ncategory=0\r\ninstallationFile=\r\nmodid=0\r\nnewestVersion=\r\nversion=\r\n\r\n\
     [installedFiles]\r\nsize=0\r\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use doryx_core::profile::{CustomOverwrite, ProfileSettings};

    /// What Qt writes for a fresh profile (`[General]` from MO2) after `storeSetting(
    /// "custom_overwrites", "SSEEdit", "xEdit Output")`: the new section after the existing
    /// one, one blank line between them, CRLF.
    const MO2_PROFILE: &str =
        "[General]\r\nLocalSaves=true\r\nLocalSettings=true\r\nAutomaticArchiveInvalidation=false\r\n";

    #[test]
    fn qt_key_escaping() {
        assert_eq!(escape_key("SSEEdit"), "SSEEdit");
        assert_eq!(escape_key("BodySlide x64"), "BodySlide%20x64");
        assert_eq!(escape_key("Pandora Behaviour Engine+"), "Pandora%20Behaviour%20Engine%2B");
        assert_eq!(escape_key("a/b"), "a\\b");
        assert_eq!(escape_key("TexGen (SSE) v1.0"), "TexGen%20%28SSE%29%20v1.0");
        assert_eq!(escape_key("Сборка"), "%U0421%U0431%U043E%U0440%U043A%U0430");
        assert_eq!(escape_key("é"), "%E9");
    }

    #[test]
    fn written_like_mo2_and_read_back_by_the_qt_port() {
        let out = set_custom_overwrite(MO2_PROFILE.as_bytes(), "SSEEdit", Some("xEdit Output")).unwrap();
        assert_eq!(
            String::from_utf8(out.clone()).unwrap(),
            format!("{MO2_PROFILE}\r\n[custom_overwrites]\r\nSSEEdit=xEdit Output\r\n")
        );
        // Second tool: appended to the section; titles with spaces and +, values with commas.
        let out = set_custom_overwrite(&out, "Pandora Behaviour Engine+", Some("Pandora_Output, OSTIM")).unwrap();
        let text = String::from_utf8(out.clone()).unwrap();
        assert!(
            text.ends_with(
                "[custom_overwrites]\r\nSSEEdit=xEdit Output\r\nPandora%20Behaviour%20Engine%2B=\"Pandora_Output, OSTIM\"\r\n"
            ),
            "{text}"
        );
        // doryx-core's port of Qt's reader sees exactly the titles and mods MO2 would.
        let s = ProfileSettings::parse(&out);
        assert_eq!(
            s.custom_overwrites,
            [
                CustomOverwrite { executable: "SSEEdit".into(), mod_name: "xEdit Output".into() },
                CustomOverwrite {
                    executable: "Pandora Behaviour Engine+".into(),
                    mod_name: "Pandora_Output, OSTIM".into()
                },
            ]
        );
        assert_eq!(s.local_saves, Some(true), "other keys untouched");
        // Same value: no write; another value replaces the line in place.
        assert!(set_custom_overwrite(&out, "SSEEdit", Some("xEdit Output")).is_none());
        let out2 = set_custom_overwrite(&out, "sseedit", Some("Other")).unwrap();
        assert!(String::from_utf8(out2.clone()).unwrap().contains("[custom_overwrites]\r\nsseedit=Other\r\n"));
        // Removing both entries leaves the file as MO2 had it.
        let out3 = set_custom_overwrite(&out2, "SSEEdit", None).unwrap();
        let out4 = set_custom_overwrite(&out3, "Pandora Behaviour Engine+", None).unwrap();
        assert_eq!(String::from_utf8(out4).unwrap(), MO2_PROFILE);
        assert!(set_custom_overwrite(MO2_PROFILE.as_bytes(), "Nope", None).is_none());
    }

    #[test]
    fn non_ascii_titles_and_mods_round_trip() {
        let out = set_custom_overwrite(b"", "Синтез", Some("Вывод @Synthesis")).unwrap();
        assert_eq!(
            String::from_utf8(out.clone()).unwrap(),
            "[custom_overwrites]\r\n%U0421%U0438%U043D%U0442%U0435%U0437=Вывод @Synthesis\r\n"
        );
        let s = ProfileSettings::parse(&out);
        assert_eq!(s.custom_overwrites[0].executable, "Синтез");
        assert_eq!(s.custom_overwrites[0].mod_name, "Вывод @Synthesis");
        let at = set_custom_overwrite(b"", "x", Some("@odd")).unwrap();
        assert_eq!(ProfileSettings::parse(&at).custom_overwrites[0].mod_name, "@odd");
    }

    #[test]
    fn a_renamed_output_mod_follows_and_every_other_byte_stays() {
        let src = "\u{feff}[General]\r\nLocalSaves=true\r\n\r\n[custom_overwrites]\r\nSSEEdit=Patch Mod\r\n\
                   BodySlide%20x64=\"patch mod\"\r\nPandora=Other, Mod\r\n\r\n[forced_libraries]\r\nPatch Mod=1\r\n";
        let out = rename_custom_overwrites(src.as_bytes(), "Patch Mod", "Патч, мод").unwrap();
        assert_eq!(
            String::from_utf8(out.clone()).unwrap(),
            src.replace("SSEEdit=Patch Mod", "SSEEdit=\"Патч, мод\"")
                .replace("BodySlide%20x64=\"patch mod\"", "BodySlide%20x64=\"Патч, мод\"")
        );
        let s = ProfileSettings::parse(&out);
        assert_eq!(s.custom_overwrites[0].mod_name, "Патч, мод");
        assert_eq!(s.custom_overwrites[1].mod_name, "Патч, мод");
        assert_eq!(s.custom_overwrites[2].mod_name, "Other, Mod");
        // LF files and keys of other sections stay; nothing to change: `None`.
        let lf = "[custom_overwrites]\nTool=A\n";
        assert_eq!(rename_custom_overwrites(lf.as_bytes(), "a", "B").unwrap(), b"[custom_overwrites]\nTool=B\n");
        assert!(rename_custom_overwrites(src.as_bytes(), "Nope", "X").is_none());
        assert!(rename_custom_overwrites(b"[General]\r\nTool=A\r\n", "A", "B").is_none());
    }

    #[test]
    fn empty_mod_meta_reads_as_an_unknown_mod() {
        let m = doryx_core::metaini::MetaIni::parse(empty_mod_meta_ini().as_bytes());
        assert_eq!(m.mod_id, None, "modid=0 = not from Nexus");
        assert!(m.version.as_deref().unwrap_or("").is_empty());
    }
}
