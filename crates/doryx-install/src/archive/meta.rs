//! MO2 metadata: the downloads `<archive>.meta` (read, and `installed=true` after an install)
//! and the mod's `meta.ini` written on install.
//!
//! `meta.ini` follows MO2 2.5 (`InstallationManager::doInstall`, then
//! `OrganizerCore::installArchive` → `ModInfoRegular::addInstalledFile` → `saveMeta`):
//! 1. doInstall: `gameName` (only when known or missing), `modid` (known or missing),
//!    `version` (missing, or known and not a merge, or a merge with a version >= the old one),
//!    `newestVersion`, `category` (only when missing), `nexusFileStatus`, `installationFile`
//!    (the file name for archives in the downloads folder, else the full path with `/`),
//!    `repository`, `author`, `uploader`, `uploaderUrl`; without a merge `installedFiles` is
//!    cleared.
//! 2. For an archive of the downloads folder that has a `.meta`, MO2 then adds the (mod id,
//!    file id) pair to `installedFiles` and saves every field of the mod (`category` becomes
//!    `"<primary>,<others>"`, `-1,` when none). Fields the file already has keep their value.
//!
//! The `.meta` update is MO2's `DownloadManager::markInstalled`: `installed=true`,
//! `uninstalled=false`, everything else untouched.

use std::path::Path;

use super::ini::{IniDoc, escape_value, unescape_simple};

/// What MO2 reads from a downloads `.meta`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadMeta {
    pub game_name: Option<String>,
    pub mod_id: Option<i64>,
    pub file_id: Option<i64>,
    /// File title (`name`, HTML stripped).
    pub name: Option<String>,
    /// Mod page title (`modName`).
    pub mod_name: Option<String>,
    pub version: Option<String>,
    pub newest_version: Option<String>,
    /// Nexus category id.
    pub category: Option<i64>,
    /// `fileCategory` (MO2 default 1).
    pub file_category: Option<i64>,
    /// `repository` (empty in the file -> `Some("")`).
    pub repository: Option<String>,
    pub author: Option<String>,
    pub uploader: Option<String>,
    pub uploader_url: Option<String>,
    pub installed: bool,
    pub uninstalled: bool,
    pub removed: bool,
    /// Nexus file description (`description`, as stored: BBCode / HTML), when not empty.
    /// «Помощник установки» shows it like a README (2 of 13 `.meta` on the owner's build carry
    /// advice there).
    pub description: Option<String>,
}

/// Plain text of the HTML MO2 may store in `name` (`QTextDocument::toPlainText`, simplified).
fn html_to_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .trim()
        .to_string()
}

impl DownloadMeta {
    /// Parses `.meta` bytes.
    pub fn parse(data: &[u8]) -> DownloadMeta {
        let d = IniDoc::parse(data);
        let text = |k: &str| d.get("General", k);
        let nonempty = |k: &str| text(k).filter(|s| !s.trim().is_empty());
        let int = |k: &str| text(k).and_then(|s| s.trim().parse::<i64>().ok());
        let flag = |k: &str| text(k).is_some_and(|s| s.trim().eq_ignore_ascii_case("true"));
        DownloadMeta {
            game_name: nonempty("gameName"),
            mod_id: int("modID").filter(|&v| v > 0),
            file_id: int("fileID").filter(|&v| v > 0),
            name: nonempty("name").map(|s| html_to_text(&s)).filter(|s| !s.is_empty()),
            mod_name: nonempty("modName"),
            version: nonempty("version"),
            newest_version: nonempty("newestVersion"),
            category: int("category"),
            file_category: int("fileCategory"),
            repository: text("repository"),
            author: nonempty("author"),
            uploader: nonempty("uploader"),
            uploader_url: nonempty("uploaderUrl"),
            installed: flag("installed"),
            uninstalled: flag("uninstalled"),
            removed: flag("removed"),
            description: nonempty("description"),
        }
    }

    /// Reads `<archive>.meta` next to `archive`, if any.
    pub fn read_for(archive: &Path) -> Option<DownloadMeta> {
        let mut p = archive.as_os_str().to_owned();
        p.push(".meta");
        std::fs::read(p).ok().map(|d| DownloadMeta::parse(&d))
    }
}

/// `<archive>.meta`.
pub fn meta_path(archive: &Path) -> std::path::PathBuf {
    let mut p = archive.as_os_str().to_owned();
    p.push(".meta");
    p.into()
}

/// MO2 `markInstalled`: sets `installed=true` and `uninstalled=false` in `<archive>.meta`
/// (created with only those keys when missing). Atomic replace; other lines are kept.
pub fn mark_download_installed(archive: &Path) -> Result<(), String> {
    let path = meta_path(archive);
    let mut doc = match std::fs::read(&path) {
        Ok(d) => IniDoc::parse(&d),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => IniDoc::default(),
        Err(e) => return Err(format!("Не удалось прочитать {}: {e}", path.display())),
    };
    doc.set_raw("General", "installed", "true");
    doc.set_raw("General", "uninstalled", "false");
    super::install::atomic_write(&path, &doc.to_bytes())
}

/// Values for the mod's `meta.ini`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModMeta {
    /// `gameName` from the `.meta` ("" when unknown, as MO2).
    pub game_name: String,
    /// Nexus mod id (`.meta`, else guessed from the file name), 0 = unknown.
    pub mod_id: i64,
    /// `.meta` version, else `d<yyyy.M.d>` of the archive's modification date.
    pub version: String,
    pub newest_version: String,
    /// MO2 category id (0 = none; DXMod has no Nexus category mapping, as MO2 without one).
    pub category: i64,
    /// `nexusFileStatus` (`.meta` `fileCategory`, default 1).
    pub file_status: i64,
    /// `installationFile`.
    pub installation_file: String,
    /// `repository` (`.meta` value; empty without a `.meta`: a local file is not from Nexus).
    pub repository: String,
    pub author: String,
    pub uploader: String,
    pub uploader_url: String,
    /// (mod id, file id) MO2 records for a download it knows (archive in the downloads folder
    /// with a `.meta`); `None` = MO2 does not save the full field set.
    pub installed_file: Option<(i64, i64)>,
}

impl ModMeta {
    /// MO2's values for `archive`: `.meta` (when present), file-name guesses and the
    /// archive's date (`date_version` = `d<yyyy.M.d>`, computed by the caller).
    pub fn for_archive(
        archive: &Path,
        download: Option<&DownloadMeta>,
        in_downloads_dir: bool,
        guessed_mod_id: Option<i64>,
        date_version: &str,
    ) -> ModMeta {
        let installation_file = if in_downloads_dir {
            archive
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            std::path::absolute(archive)
                .unwrap_or_else(|_| archive.to_path_buf())
                .to_string_lossy()
                .replace('\\', "/")
        };
        let d = download;
        let mod_id = d
            .and_then(|m| m.mod_id)
            .or(guessed_mod_id)
            .unwrap_or(0);
        let s = |f: fn(&DownloadMeta) -> &Option<String>| d.and_then(|m| f(m).clone()).unwrap_or_default();
        ModMeta {
            game_name: s(|m| &m.game_name),
            mod_id,
            version: d
                .and_then(|m| m.version.clone())
                .unwrap_or_else(|| date_version.to_string()),
            newest_version: s(|m| &m.newest_version),
            category: 0,
            file_status: d.and_then(|m| m.file_category).unwrap_or(1),
            installation_file,
            // Only a `.meta` says where a download came from (owner's decision 19.11.2026: a
            // local file got `repository=Nexus` with `modid=0` before).
            repository: d.and_then(|m| m.repository.clone()).unwrap_or_default(),
            author: s(|m| &m.author),
            uploader: s(|m| &m.uploader),
            uploader_url: s(|m| &m.uploader_url),
            installed_file: match d {
                Some(m) if in_downloads_dir => Some((m.mod_id.unwrap_or(0), m.file_id.unwrap_or(0))),
                _ => None,
            },
        }
    }
}

/// Numeric comparison of versions (`d2024.1.13`, `1.2.3b`): `Some(a >= b)`, `None` when
/// they cannot be compared (MO2 then writes the new one).
fn version_ge(a: &str, b: &str) -> Option<bool> {
    let parse = |s: &str| -> Option<Vec<u64>> {
        let s = s.trim().trim_start_matches(['v', 'V', 'd']);
        s.split(['.', '-', '_'])
            .map(|p| {
                let digits: String = p.chars().take_while(char::is_ascii_digit).collect();
                digits.parse::<u64>().ok()
            })
            .collect()
    };
    let (mut x, mut y) = (parse(a)?, parse(b)?);
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    Some(x >= y)
}

/// MO2 category value as `saveMeta` writes it: `"<primary>,<others ascending>"`, `-1,`
/// when no valid id.
fn category_list(raw: Option<&str>) -> String {
    let ids: Vec<i64> = raw
        .map(unescape_simple)
        .unwrap_or_default()
        .split(',')
        .filter_map(|p| p.trim().parse::<i64>().ok())
        .filter(|&v| v > 0)
        .collect();
    let primary = ids.first().copied().unwrap_or(-1);
    let mut rest: Vec<i64> = ids.iter().copied().filter(|&v| v != primary).collect();
    rest.sort_unstable();
    rest.dedup();
    let rest: Vec<String> = rest.iter().map(i64::to_string).collect();
    format!("{primary},{}", rest.join(","))
}

/// `color` when no colour is set (invalid `QColor` as a `@Variant`).
pub const NO_COLOR: &str = r"@Variant(\0\0\0\x43\0\xff\xff\0\0\0\0\0\0\0\0)";

/// Builds the mod's `meta.ini`: `existing` = the current file (merge) or the file of the
/// replaced mod (MO2 keeps it on replace); `merge` = MO2's merge mode.
pub fn build_meta_ini(existing: Option<&[u8]>, m: &ModMeta, merge: bool) -> Vec<u8> {
    let mut d = match existing {
        Some(b) => IniDoc::parse(b),
        None => IniDoc::default(),
    };
    const G: &str = "General";
    // 1. doInstall.
    if !m.game_name.is_empty() || !d.contains(G, "gameName") {
        d.set(G, "gameName", &m.game_name);
    }
    if m.mod_id != 0 || !d.contains(G, "modid") {
        d.set_raw(G, "modid", &m.mod_id.to_string());
    }
    let old_version = d.get(G, "version");
    let write_version = match &old_version {
        None => true,
        Some(old) => {
            !m.version.is_empty() && (!merge || version_ge(&m.version, old).unwrap_or(true))
        }
    };
    if write_version {
        d.set(G, "version", &m.version);
    }
    if !m.newest_version.is_empty() || !d.contains(G, "newestVersion") {
        d.set(G, "newestVersion", &m.newest_version);
    }
    if !d.contains(G, "category") {
        d.set_raw(G, "category", &m.category.to_string());
    }
    d.set_raw(G, "nexusFileStatus", &m.file_status.to_string());
    d.set(G, "installationFile", &m.installation_file);
    d.set(G, "repository", &m.repository);
    d.set(G, "author", &m.author);
    d.set(G, "uploader", &m.uploader);
    d.set(G, "uploaderUrl", &m.uploader_url);
    let mut files: Vec<(i64, i64)> = Vec::new();
    if merge {
        files = installed_files(&d);
    }
    d.remove_group("installedFiles");

    // 2. addInstalledFile + saveMeta (downloads MO2 knows).
    let Some(pair) = m.installed_file else {
        return d.to_bytes();
    };
    files.retain(|&p| p != pair);
    files.push(pair);
    let keep_or = |d: &mut IniDoc, key: &str, default_raw: &str| {
        if !d.contains(G, key) {
            d.set_raw(G, key, default_raw);
        }
    };
    let category = category_list(d.get_raw(G, "category").as_deref());
    d.set(G, "category", &category);
    keep_or(&mut d, "newestVersion", "");
    keep_or(&mut d, "ignoredVersion", "");
    keep_or(&mut d, "comments", "");
    keep_or(&mut d, "notes", "");
    keep_or(&mut d, "nexusDescription", "");
    keep_or(&mut d, "url", "");
    keep_or(&mut d, "hasCustomURL", "false");
    keep_or(&mut d, "lastNexusQuery", "");
    keep_or(&mut d, "lastNexusUpdate", "");
    keep_or(&mut d, "nexusLastModified", "");
    keep_or(&mut d, "nexusCategory", "0");
    keep_or(&mut d, "converted", "false");
    keep_or(&mut d, "validated", "false");
    keep_or(&mut d, "color", NO_COLOR);
    for (i, (mod_id, file_id)) in files.iter().enumerate() {
        d.set_raw("installedFiles", &format!("{}\\modid", i + 1), &mod_id.to_string());
        d.set_raw("installedFiles", &format!("{}\\fileid", i + 1), &file_id.to_string());
    }
    d.set_raw("installedFiles", "size", &files.len().to_string());
    d.to_bytes()
}

/// `[General]` keys of a mod's `meta.ini` that hold the user's state, not install facts (MO2
/// `ModInfoRegular::readMeta` / `saveMeta`): notes and comments, colour, categories, Nexus
/// endorsement / tracking / description / cache, the custom URL, the ignored update, the
/// "works with this game version" marks.
pub const USER_KEYS: &[&str] = &[
    "notes",
    "comments",
    "color",
    "category",
    "endorsed",
    "tracked",
    "nexusDescription",
    "url",
    "hasCustomURL",
    "ignoredVersion",
    "newestVersion",
    "converted",
    "validated",
    "lastNexusQuery",
    "lastNexusUpdate",
    "nexusLastModified",
    "nexusCategory",
];

/// Groups of a mod's `meta.ini` that are the user's: settings of MO2 plugins for this mod
/// (`[Plugins]`) and the enabled INI tweaks (`[INI%20Tweaks]`, QSettings' spelling of
/// `INI Tweaks`).
const USER_GROUPS: &[&str] = &["Plugins", "INI%20Tweaks", "INI Tweaks"];

/// The `meta.ini` a Replace / Merge starts from when the archive ships its own `meta.ini`
/// (`shipped`) and the old mod has one (`old`): the shipped file with the user's state of the
/// old one ([`USER_KEYS`], [`USER_GROUPS`]) put back; for a merge also the old `version` (a
/// merge never lowers it) and `[installedFiles]`. MO2 itself would let the shipped file win;
/// DXMod never drops the user's notes, colour or categories. The install fields are written
/// afterwards by [`build_meta_ini`].
pub fn keep_user_state(shipped: &[u8], old: &[u8], merge: bool) -> Vec<u8> {
    const G: &str = "General";
    let old = IniDoc::parse(old);
    let mut d = IniDoc::parse(shipped);
    let merged_keys: &[&str] = if merge { &["version"] } else { &[] };
    for key in USER_KEYS.iter().chain(merged_keys) {
        if let Some(v) = old.get_raw(G, key) {
            d.set_raw(G, key, &v);
        }
    }
    let groups = USER_GROUPS.iter().copied().chain(merge.then_some("installedFiles"));
    for group in groups {
        let keys = old.section_keys(group);
        if keys.is_empty() {
            continue;
        }
        d.remove_group(group);
        for (k, v) in keys {
            d.set_raw(group, &k, &v);
        }
    }
    d.to_bytes()
}

/// `[installedFiles]` pairs in array order.
fn installed_files(d: &IniDoc) -> Vec<(i64, i64)> {
    let keys = d.section_keys("installedFiles");
    let n = keys
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("size"))
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0);
    let value = |i: usize, name: &str| -> i64 {
        let key = format!("{i}\\{name}");
        keys.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&key))
            .and_then(|(_, v)| unescape_simple(v).trim().parse().ok())
            .unwrap_or(0)
    };
    (1..=n).map(|i| (value(i, "modid"), value(i, "fileid"))).collect()
}

/// `escape_value` re-exported for callers writing single keys.
pub fn escape(value: &str) -> String {
    escape_value(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wine() -> ModMeta {
        ModMeta {
            game_name: "SkyrimSE".into(),
            mod_id: 158632,
            version: "1.3".into(),
            newest_version: String::new(),
            category: 0,
            file_status: 0,
            installation_file: "Wine Duchess 4k-158632-1-3-1776607878.7z".into(),
            repository: "Nexus".into(),
            author: String::new(),
            uploader: String::new(),
            uploader_url: String::new(),
            installed_file: Some((158632, 743573)),
        }
    }

    #[test]
    fn download_meta_is_read() {
        let raw = b"\xEF\xBB\xBF[General]\r\ngameName=SkyrimSE\r\nmodID=158632\r\nfileID=743573\r\nurl=\r\nname=<b>Wine</b> Duchess &amp; 4k\r\nmodName=Wine Duchess (3BA SMP)\r\nversion=1.3\r\nfileCategory=0\r\ncategory=0\r\nrepository=Nexus\r\ninstalled=false\r\n";
        let m = DownloadMeta::parse(raw);
        assert_eq!(m.mod_id, Some(158632));
        assert_eq!(m.file_id, Some(743573));
        assert_eq!(m.name.as_deref(), Some("Wine Duchess & 4k"));
        assert_eq!(m.mod_name.as_deref(), Some("Wine Duchess (3BA SMP)"));
        assert_eq!(m.file_category, Some(0));
        assert!(!m.installed);
        assert_eq!(m.description, None);
        let m = DownloadMeta::parse(b"[General]\r\ndescription=Be sure to run Nemesis/Pandora after installing!\r\n");
        assert_eq!(m.description.as_deref(), Some("Be sure to run Nemesis/Pandora after installing!"));
    }

    #[test]
    fn local_file_is_not_from_nexus() {
        let m = ModMeta::for_archive(Path::new("D:/Downloads/OSubmissivePet-WIP-v0.2.7.zip"), None, false, None, "d2026.11.19");
        assert_eq!(m.repository, "");
        assert_eq!(m.mod_id, 0);
        let meta = DownloadMeta { repository: Some("Nexus".into()), mod_id: Some(5), ..Default::default() };
        let m = ModMeta::for_archive(Path::new("D:/Downloads/x.7z"), Some(&meta), true, None, "d2026.11.19");
        assert_eq!(m.repository, "Nexus");
    }

    #[test]
    fn new_install_with_download_meta() {
        let out = String::from_utf8(build_meta_ini(None, &wine(), false)).unwrap();
        assert_eq!(
            out,
            "[General]\r\ngameName=SkyrimSE\r\nmodid=158632\r\nversion=1.3\r\nnewestVersion=\r\n\
             category=\"-1,\"\r\nnexusFileStatus=0\r\n\
             installationFile=Wine Duchess 4k-158632-1-3-1776607878.7z\r\nrepository=Nexus\r\n\
             author=\r\nuploader=\r\nuploaderUrl=\r\nignoredVersion=\r\ncomments=\r\nnotes=\r\n\
             nexusDescription=\r\nurl=\r\nhasCustomURL=false\r\nlastNexusQuery=\r\n\
             lastNexusUpdate=\r\nnexusLastModified=\r\nnexusCategory=0\r\nconverted=false\r\n\
             validated=false\r\ncolor=@Variant(\\0\\0\\0\\x43\\0\\xff\\xff\\0\\0\\0\\0\\0\\0\\0\\0)\r\n\
             \r\n[installedFiles]\r\n1\\modid=158632\r\n1\\fileid=743573\r\nsize=1\r\n"
        );
        let parsed = IniDoc::parse(out.as_bytes());
        assert_eq!(parsed.get("General", "installationFile").as_deref(), Some("Wine Duchess 4k-158632-1-3-1776607878.7z"));
    }

    #[test]
    fn archive_outside_downloads_writes_only_do_install_fields() {
        let mut m = wine();
        m.installed_file = None;
        m.game_name = String::new();
        m.installation_file = "D:/Mods/x.zip".into();
        m.version = "d2026.11.14".into();
        m.file_status = 1;
        let out = String::from_utf8(build_meta_ini(None, &m, false)).unwrap();
        assert_eq!(
            out,
            "[General]\r\ngameName=\r\nmodid=158632\r\nversion=d2026.11.14\r\nnewestVersion=\r\n\
             category=0\r\nnexusFileStatus=1\r\ninstallationFile=D:/Mods/x.zip\r\nrepository=Nexus\r\n\
             author=\r\nuploader=\r\nuploaderUrl=\r\n"
        );
    }

    #[test]
    fn replace_and_merge_keep_user_fields() {
        let old = b"[General]\r\ngameName=SkyrimSE\r\nmodid=158632\r\nversion=1.5\r\ncategory=\"13,3\"\r\nnotes=\"my, notes\"\r\n\r\n[installedFiles]\r\n1\\modid=158632\r\n1\\fileid=1\r\nsize=1\r\n";
        // Replace: installedFiles restart, version overwritten, notes and categories kept.
        let r = IniDoc::parse(&build_meta_ini(Some(old), &wine(), false));
        assert_eq!(r.get("General", "version").as_deref(), Some("1.3"));
        assert_eq!(r.get("General", "notes").as_deref(), Some("my, notes"));
        assert_eq!(r.get("General", "category").as_deref(), Some("13,3"));
        assert_eq!(r.get("installedFiles", "size").as_deref(), Some("1"));
        assert_eq!(r.get("installedFiles", "1\\fileid").as_deref(), Some("743573"));
        // Merge: the older version does not win, both file ids are kept.
        let g = IniDoc::parse(&build_meta_ini(Some(old), &wine(), true));
        assert_eq!(g.get("General", "version").as_deref(), Some("1.5"));
        assert_eq!(g.get("installedFiles", "size").as_deref(), Some("2"));
        assert_eq!(g.get("installedFiles", "1\\fileid").as_deref(), Some("1"));
        assert_eq!(g.get("installedFiles", "2\\fileid").as_deref(), Some("743573"));
    }

    #[test]
    fn shipped_meta_ini_keeps_the_users_state() {
        // The archive ships a packer's meta.ini; the old mod has the user's notes, colour,
        // categories, endorsement, plugin settings, INI tweaks and Nexus cache.
        let shipped = b"[General]\r\ngameName=SkyrimSE\r\nmodid=1\r\nversion=0.9\r\nnotes=packer notes\r\n\
            category=\"7,\"\r\ncolor=@Variant(\\0\\0\\0\\x43\\x1\\xff\\xff\\0\\0\\0\\0\\0\\0\\0\\0)\r\n\
            installationFile=packer.7z\r\nauthor=Packer\r\n\r\n[installedFiles]\r\n1\\modid=1\r\n1\\fileid=9\r\nsize=1\r\n";
        let old = "[General]\r\ngameName=SkyrimSE\r\nmodid=158632\r\nversion=1.5\r\nnotes=\"моя, заметка\"\r\n\
            comments=важно\r\ncategory=\"13,3\"\r\ncolor=@Variant(\\0\\0\\0\\x43\\x1\\xff\\xff\\xff\\xff\\0\\0\\0\\0\\0\\0)\r\n\
            endorsed=1\r\ntracked=1\r\nnexusDescription=desc\r\nurl=https://example.org\r\nhasCustomURL=true\r\n\
            ignoredVersion=2.0\r\nconverted=true\r\nvalidated=true\r\nlastNexusQuery=2026-11-01T10:00:00Z\r\n\
            nexusCategory=51\r\n\r\n[installedFiles]\r\n1\\modid=158632\r\n1\\fileid=1\r\nsize=1\r\n\r\n\
            [Plugins]\r\nFNIS%20Checker\\enabled=false\r\n\r\n[INI%20Tweaks]\r\n1\\name=tweak.ini\r\nsize=1\r\n";
        for merge in [false, true] {
            let base = keep_user_state(shipped, old.as_bytes(), merge);
            let out = build_meta_ini(Some(&base), &wine(), merge);
            let r = IniDoc::parse(&out);
            let g = |k: &str| r.get("General", k);
            // The user's state survives.
            assert_eq!(g("notes").as_deref(), Some("моя, заметка"));
            assert_eq!(g("comments").as_deref(), Some("важно"));
            assert_eq!(g("category").as_deref(), Some("13,3"));
            assert_eq!(r.get_raw("General", "color").as_deref(), Some(r"@Variant(\0\0\0\x43\x1\xff\xff\xff\xff\0\0\0\0\0\0)"));
            assert_eq!(g("endorsed").as_deref(), Some("1"));
            assert_eq!(g("tracked").as_deref(), Some("1"));
            assert_eq!(g("nexusDescription").as_deref(), Some("desc"));
            assert_eq!(g("url").as_deref(), Some("https://example.org"));
            assert_eq!(g("hasCustomURL").as_deref(), Some("true"));
            assert_eq!(g("ignoredVersion").as_deref(), Some("2.0"));
            assert_eq!(g("converted").as_deref(), Some("true"));
            assert_eq!(g("nexusCategory").as_deref(), Some("51"));
            assert_eq!(r.get("Plugins", "FNIS%20Checker\\enabled").as_deref(), Some("false"));
            assert_eq!(r.get("INI%20Tweaks", "1\\name").as_deref(), Some("tweak.ini"));
            // The download's install fields still update.
            assert_eq!(g("modid").as_deref(), Some("158632"));
            assert_eq!(g("installationFile").as_deref(), Some("Wine Duchess 4k-158632-1-3-1776607878.7z"));
            assert_eq!(g("author").as_deref(), Some(""));
            assert_eq!(g("nexusFileStatus").as_deref(), Some("0"));
            if merge {
                // Merge: the older download version does not win, the old file ids are kept.
                assert_eq!(g("version").as_deref(), Some("1.5"));
                assert_eq!(r.get("installedFiles", "size").as_deref(), Some("2"));
                assert_eq!(r.get("installedFiles", "1\\fileid").as_deref(), Some("1"));
            } else {
                assert_eq!(g("version").as_deref(), Some("1.3"));
                assert_eq!(r.get("installedFiles", "size").as_deref(), Some("1"));
                assert_eq!(r.get("installedFiles", "1\\fileid").as_deref(), Some("743573"));
            }
        }
        // Without old user state the shipped file is the base as before.
        let plain = keep_user_state(shipped, b"[General]\r\nmodid=5\r\n", false);
        assert_eq!(IniDoc::parse(&plain).get("General", "notes").as_deref(), Some("packer notes"));
    }

    #[test]
    fn versions() {
        assert_eq!(version_ge("1.3", "1.5"), Some(false));
        assert_eq!(version_ge("2.0", "1.10"), Some(true));
        assert_eq!(version_ge("d2026.11.14", "d2024.1.13"), Some(true));
        assert_eq!(version_ge("1.0.0", "1"), Some(true));
        assert_eq!(category_list(Some("0")), "-1,");
        assert_eq!(category_list(Some("\"39,13,3\"")), "39,3,13");
    }
}
