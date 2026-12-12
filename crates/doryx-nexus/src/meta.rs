//! The MO2 downloads `.meta` (`<archive>.meta`), written when a download is complete.
//!
//! Same keys in the same order as MO2's `DownloadManager::createMetaFile` (QSettings keeps the
//! insertion order), in `[General]`, CRLF line endings, no BOM, values escaped like Qt 6
//! `QSettingsPrivate::iniEscapedString`:
//! `gameName`, `modID`, `fileID`, `url` (the download URLs joined with `;`), `name` (file
//! title), `description`, `modName`, `version` (the file version, or the mod version when the
//! file has none), `newestVersion` (the mod version), `fileTime`, `fileCategory` (Nexus file
//! category id), `category` (the mod's Nexus category id), `repository=Nexus`, `userData`
//! (an empty `QVariantMap`), `author`, `uploader`, `uploaderUrl`, `installed`, `uninstalled`,
//! `paused`, `removed`.
//!
//! `fileTime` is written empty: MO2 stores a `QDateTime` there as a binary `@DateTime(...)`
//! value whose exact bytes could not be checked against a real MO2 file; an empty value reads
//! back as "unknown" in MO2 (Wabbajack-made `.meta` files do the same).

use std::path::{Path, PathBuf};

use crate::GAME_SHORT_NAME;
use crate::types::FileMeta;

/// `userData` of a download without user data: `QVariant(QVariantMap())` as QSettings writes it
/// (`QDataStream` Qt_4_0: type 8, count 0).
pub const EMPTY_USER_DATA: &str = r"@Variant(\0\0\0\b\0\0\0\0)";

/// `<archive>.meta`.
pub fn meta_path(archive: &Path) -> PathBuf {
    let mut p = archive.as_os_str().to_owned();
    p.push(".meta");
    p.into()
}

/// Qt 6 `iniEscapedString` of a `QString` value (`variantToString` doubles a leading `@`).
/// Same rules as `doryx_install::archive::ini::escape_value` (that module needs the
/// `archive` feature, so it is not a dependency here).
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

/// The `.meta` text of a finished Nexus download (`urls`: the download URLs it came from).
pub fn meta_text(meta: &FileMeta, urls: &[String]) -> String {
    let version = if meta.version.trim().is_empty() {
        meta.mod_version.trim()
    } else {
        meta.version.trim()
    };
    let int = |v: i64| v.to_string();
    let fields: [(&str, String); 21] = [
        ("gameName", GAME_SHORT_NAME.to_string()),
        ("modID", int(meta.mod_id)),
        ("fileID", int(meta.file_id)),
        ("url", escape_value(&urls.join(";"))),
        ("name", escape_value(&meta.name)),
        ("description", escape_value(&meta.description)),
        ("modName", escape_value(&meta.mod_name)),
        ("version", escape_value(version)),
        ("newestVersion", escape_value(meta.mod_version.trim())),
        ("fileTime", String::new()),
        ("fileCategory", int(meta.file_category)),
        ("category", int(meta.category_id)),
        ("repository", "Nexus".to_string()),
        ("userData", EMPTY_USER_DATA.to_string()),
        ("author", escape_value(&meta.author)),
        ("uploader", escape_value(&meta.uploader)),
        ("uploaderUrl", escape_value(&meta.uploader_url)),
        ("installed", "false".to_string()),
        ("uninstalled", "false".to_string()),
        ("paused", "false".to_string()),
        ("removed", "false".to_string()),
    ];
    let mut out = String::from("[General]\r\n");
    for (k, v) in fields {
        out.push_str(k);
        out.push('=');
        out.push_str(&v);
        out.push_str("\r\n");
    }
    out
}

/// Writes `<archive>.meta` (replaced atomically).
pub fn write_meta(archive: &Path, meta: &FileMeta, urls: &[String]) -> std::io::Result<()> {
    crate::fsx::atomic_write(&meta_path(archive), meta_text(meta, urls).as_bytes())
}

/// Whether `<archive>.meta` says `installed=true` in `[General]` (MO2's and DXMod's mark of
/// an archive that was installed).
pub fn meta_installed(archive: &Path) -> bool {
    let Ok(data) = std::fs::read(meta_path(archive)) else {
        return false;
    };
    let text = String::from_utf8_lossy(&data);
    let mut general = false;
    for line in text.trim_start_matches('﻿').lines() {
        let line = line.trim();
        if line.starts_with('[') {
            general = line.eq_ignore_ascii_case("[General]");
        } else if general
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "installed"
        {
            return v.trim().trim_matches('"').eq_ignore_ascii_case("true");
        }
    }
    false
}

/// Largest `.meta` read when looking for a download (real ones are a few KB).
const MAX_META: u64 = 1024 * 1024;

/// `modID`, `fileID` and `gameName` of a `.meta` (`[General]`, QSettings text; values may
/// be quoted). `None` when the file names no Nexus file.
fn meta_ids(text: &str) -> Option<(i64, i64, Option<String>)> {
    let mut general = false;
    let (mut mod_id, mut file_id, mut game) = (None, None, None);
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.starts_with('[') {
            general = line.eq_ignore_ascii_case("[General]");
            continue;
        }
        if !general {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim().trim_matches('"').trim();
        match k.trim() {
            "modID" => mod_id = v.parse::<i64>().ok(),
            "fileID" => file_id = v.parse::<i64>().ok(),
            "gameName" => game = Some(v.to_string()).filter(|g| !g.is_empty()),
            _ => {}
        }
    }
    Some((mod_id.filter(|&m| m > 0)?, file_id.filter(|&f| f > 0)?, game))
}

/// The archive in `dir` that is Nexus file `file_id` of mod `mod_id` by its `.meta` (MO2's or
/// DXMod's), when the archive itself is still there; its file name. Metas of other games and
/// of unfinished downloads do not count.
pub fn find_download(dir: &Path, mod_id: i64, file_id: i64) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // `.meta` is ASCII, so the archive name is the original name minus 5 bytes.
        if name.len() <= 5 || !name.is_char_boundary(name.len() - 5) {
            continue;
        }
        let (archive, ext) = name.split_at(name.len() - 5);
        if !ext.eq_ignore_ascii_case(".meta")
            || archive.to_lowercase().ends_with(crate::manager::UNFINISHED)
        {
            continue;
        }
        if e.metadata().map_or(true, |m| !m.is_file() || m.len() > MAX_META) {
            continue;
        }
        let Ok(data) = std::fs::read(e.path()) else {
            continue;
        };
        let Some((m, f, game)) = meta_ids(&String::from_utf8_lossy(&data)) else {
            continue;
        };
        let skyrim_se = game.as_deref().is_none_or(|g| {
            [GAME_SHORT_NAME, crate::GAME_DOMAIN, "Skyrim Special Edition"]
                .iter()
                .any(|s| g.eq_ignore_ascii_case(s))
        });
        if m == mod_id && f == file_id && skyrim_se && dir.join(archive).is_file() {
            return Some(archive.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> FileMeta {
        FileMeta {
            mod_id: 266,
            file_id: 12345,
            name: "Main File".into(),
            file_name: "Northern Roads-266-2-2-6.7z".into(),
            version: String::new(),
            mod_name: "Northern Roads".into(),
            mod_version: "2.2.6".into(),
            category_id: 51,
            file_category: 1,
            uploaded: 1_700_000_000,
            description: "Line 1\nNeeds \"SKSE\"; a=b".into(),
            author: "Author".into(),
            uploader: "Up".into(),
            uploader_url: "https://www.nexusmods.com/users/1".into(),
            size_bytes: Some(10),
        }
    }

    #[test]
    fn mo2_key_order_and_escaping() {
        let t = meta_text(
            &sample(),
            &["https://cdn1.example/f.7z?a=1".into(), "https://cdn2.example/f.7z".into()],
        );
        let keys: Vec<&str> = t
            .split("\r\n")
            .skip(1)
            .filter(|l| !l.is_empty())
            .map(|l| l.split('=').next().unwrap())
            .collect();
        assert_eq!(
            keys,
            [
                "gameName", "modID", "fileID", "url", "name", "description", "modName", "version",
                "newestVersion", "fileTime", "fileCategory", "category", "repository", "userData",
                "author", "uploader", "uploaderUrl", "installed", "uninstalled", "paused", "removed"
            ]
        );
        assert!(t.starts_with("[General]\r\ngameName=SkyrimSE\r\nmodID=266\r\nfileID=12345\r\n"));
        assert!(t.contains("\r\nurl=\"https://cdn1.example/f.7z?a=1;https://cdn2.example/f.7z\"\r\n"));
        // The file has no version: the mod version is used (MO2 does the same).
        assert!(t.contains("\r\nversion=2.2.6\r\nnewestVersion=2.2.6\r\nfileTime=\r\n"));
        assert!(t.contains("\r\nfileCategory=1\r\ncategory=51\r\nrepository=Nexus\r\n"));
        assert!(t.contains(r"userData=@Variant(\0\0\0\b\0\0\0\0)"));
        assert!(t.contains(r#"description="Line 1\nNeeds \"SKSE\"; a=b""#));
        assert!(t.ends_with("installed=false\r\nuninstalled=false\r\npaused=false\r\nremoved=false\r\n"));
        assert!(!t.contains('\u{feff}'));
    }

    #[test]
    fn a_download_is_found_by_its_meta() {
        let dir = std::env::temp_dir().join(format!("dxmod-nexus-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(find_download(&dir, 266, 12345), None);
        // A renamed archive with its MO2 .meta (BOM, quoted value, other keys around).
        std::fs::write(dir.join("Roads (renamed).7z"), b"x").unwrap();
        std::fs::write(
            dir.join("Roads (renamed).7z.META"),
            "\u{feff}[General]\r\ngameName=SkyrimSE\r\nmodID=266\r\nfileID=\"12345\"\r\ninstalled=true\r\n",
        )
        .unwrap();
        assert_eq!(find_download(&dir, 266, 12345).as_deref(), Some("Roads (renamed).7z"));
        assert_eq!(find_download(&dir, 266, 12346), None, "another file of the mod");
        assert_eq!(find_download(&dir, 267, 12345), None, "another mod");
        // Our own writer is found too.
        std::fs::remove_file(dir.join("Roads (renamed).7z")).unwrap();
        std::fs::write(dir.join("Дороги.7z"), b"x").unwrap();
        write_meta(&dir.join("Дороги.7z"), &sample(), &[]).unwrap();
        assert_eq!(find_download(&dir, 266, 12345).as_deref(), Some("Дороги.7z"));
        // A .meta without its archive, an unfinished one, another game, another section.
        std::fs::remove_file(dir.join("Дороги.7z")).unwrap();
        std::fs::write(dir.join("Part.7z.unfinished"), b"x").unwrap();
        std::fs::write(dir.join("Part.7z.unfinished.meta"), "[General]\r\nmodID=266\r\nfileID=12345\r\n").unwrap();
        std::fs::write(dir.join("Fo4.7z"), b"x").unwrap();
        std::fs::write(dir.join("Fo4.7z.meta"), "[General]\r\ngameName=Fallout4\r\nmodID=266\r\nfileID=12345\r\n").unwrap();
        std::fs::write(dir.join("Other.7z"), b"x").unwrap();
        std::fs::write(dir.join("Other.7z.meta"), "[Other]\r\nmodID=266\r\nfileID=12345\r\n").unwrap();
        assert_eq!(find_download(&dir, 266, 12345), None);
        assert_eq!(find_download(&dir.join("missing"), 266, 12345), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn escape_rules() {
        assert_eq!(escape_value("plain"), "plain");
        assert_eq!(escape_value("@x"), "@@x");
        assert_eq!(escape_value(" a "), "\" a \"");
        // After `\0` (and `\xN`) hex digits are escaped too, so they cannot extend the escape.
        assert_eq!(escape_value("a\0b1"), r"a\0\x62\x31");
        assert_eq!(escape_value("a\0z"), r"a\0z");
        assert_eq!(escape_value("\0\u{1}a"), r"\0\x1\x61");
        assert_eq!(escape_value("Тест"), "Тест");
    }
}
