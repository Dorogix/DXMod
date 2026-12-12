//! `mods\<name>\meta.ini` (`ModInfoRegular::readMeta`, `modinforegular.cpp`).
//!
//! Keys are read case-insensitively; real instances contain `gamename=`,
//! `modid = 123` and files without a `[General]` header, all handled here.

use serde::Serialize;

use crate::qsettings::{IniValue, QSettings, lookup};

/// Endorsement state stored in `endorsed`: MO2 2.5's `EndorsedState` as an integer
/// (`uibase\imodinterface.h`: 0 `ENDORSED_FALSE`, 1 `ENDORSED_TRUE`, 2 `ENDORSED_UNKNOWN` — never
/// written —, 3 `ENDORSED_NEVER`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Endorsement {
    /// `0` / `false`.
    No,
    /// `1` / `true`.
    Yes,
    /// `3`: the user chose «Won't endorse» (MO2 `ENDORSED_NEVER`).
    Never,
    /// `2` (MO2 `ENDORSED_UNKNOWN`) or any other number.
    Unknown,
}

impl Endorsement {
    /// The `meta.ini` value MO2 writes (`None` for [`Endorsement::Unknown`]: MO2 leaves the key out).
    pub fn code(self) -> Option<u8> {
        match self {
            Endorsement::No => Some(0),
            Endorsement::Yes => Some(1),
            Endorsement::Never => Some(3),
            Endorsement::Unknown => None,
        }
    }
}

/// One `[installedFiles]` entry: a Nexus (mod id, file id) pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledFile {
    /// Nexus mod id.
    pub mod_id: i64,
    /// Nexus file id.
    pub file_id: i64,
}

/// A per-mod plugin setting from the `[Plugins]` group (`<plugin>\<key>=value`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaPluginSetting {
    /// MO2 plugin name (e.g. "BAIN Installer").
    pub plugin: String,
    /// Setting key.
    pub key: String,
    /// Value as text.
    pub value: String,
}

/// Parsed `meta.ini`. Missing keys stay `None` / empty / default.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaIni {
    /// Nexus mod id (`modid`); `None` when absent, not a number or `<= 0`.
    pub mod_id: Option<i64>,
    /// Installed version (`version`).
    pub version: Option<String>,
    /// Newest version known from Nexus (`newestVersion`).
    pub newest_version: Option<String>,
    /// Version the user chose to ignore (`ignoredVersion`).
    pub ignored_version: Option<String>,
    /// Archive the mod was installed from (`installationFile`).
    pub installation_file: Option<String>,
    /// Source repository (`repository`, MO2 assumes "Nexus" when absent).
    pub repository: Option<String>,
    /// Nexus game short name (`gameName`, e.g. `SkyrimSE`).
    pub game_name: Option<String>,
    /// Category ids from `category` (`"24,"`), positive ids only, file order.
    pub categories: Vec<i32>,
    /// The first entry of `category` if it is a valid id (MO2's primary category).
    pub primary_category: Option<i32>,
    /// Nexus category id (`nexusCategory`).
    pub nexus_category: Option<i64>,
    /// Custom or Nexus URL (`url`).
    pub url: Option<String>,
    /// `hasCustomURL`, or MO2's inference when absent (no valid mod id + a URL).
    pub has_custom_url: bool,
    /// `author`.
    pub author: Option<String>,
    /// `uploader`.
    pub uploader: Option<String>,
    /// `uploaderUrl`.
    pub uploader_url: Option<String>,
    /// Short user comment (`comments`).
    pub comments: Option<String>,
    /// User notes, HTML (`notes`).
    pub notes: Option<String>,
    /// Nexus description, HTML (`nexusDescription`).
    pub nexus_description: Option<String>,
    /// Nexus file status (`nexusFileStatus`, MO2 default 1).
    pub nexus_file_status: Option<i64>,
    /// ISO 8601 timestamp (`lastNexusQuery`).
    pub last_nexus_query: Option<String>,
    /// ISO 8601 timestamp (`lastNexusUpdate`).
    pub last_nexus_update: Option<String>,
    /// ISO 8601 timestamp (`nexusLastModified`).
    pub nexus_last_modified: Option<String>,
    /// `converted`.
    pub converted: bool,
    /// `validated`.
    pub validated: bool,
    /// `tracked` (`None` when the key is absent: never synced with Nexus).
    pub tracked: Option<bool>,
    /// `endorsed`, if present.
    pub endorsed: Option<Endorsement>,
    /// `[installedFiles]` array.
    pub installed_files: Vec<InstalledFile>,
    /// `[Plugins]` group.
    pub plugin_settings: Vec<MetaPluginSetting>,
    /// `color` (MO2's separator colour, a `QColor` `@Variant`) as `#rrggbb`; `None` when absent,
    /// invalid (MO2's «Reset Color») or not an RGB colour.
    pub color: Option<String>,
}

/// The `QColor` of a `@Variant(...)` value as MO2 writes it (`QDataStream` version `Qt_4_0`: the
/// `QMetaType` id 67 as a big-endian `u32`, then the colour: spec `i8`, alpha, red, green, blue,
/// pad as big-endian `u16`): `(r, g, b, a)` of an RGB colour (spec 1), 8 bits each (the high
/// byte, as `QColor::red()` returns it). `None` for an invalid colour (spec 0), another spec or
/// another type.
pub fn qcolor_rgba(variant: &[u8]) -> Option<(u8, u8, u8, u8)> {
    let (ty, rest) = variant.split_first_chunk::<4>()?;
    // 67 = QMetaType::QColor in Qt 5 ids (what a Qt_4_0 stream writes); 0x1003 = Qt 6's id.
    if !matches!(u32::from_be_bytes(*ty), 67 | 0x1003) || rest.len() < 11 || rest[0] != 1 {
        return None;
    }
    let ch = |i: usize| rest[1 + 2 * i];
    Some((ch(1), ch(2), ch(3), ch(0)))
}

impl MetaIni {
    /// Parses `meta.ini` bytes. Never fails.
    pub fn parse(data: &[u8]) -> MetaIni {
        Self::from_settings(&QSettings::parse(data))
    }

    /// Builds from an already parsed document.
    pub fn from_settings(q: &QSettings) -> MetaIni {
        let text = |k: &str| {
            q.get(k)
                .map(IniValue::to_string_lossy)
                .filter(|s| !s.is_empty())
        };
        let int = |k: &str| q.get(k).and_then(IniValue::to_int);

        let mod_id = int("modid").filter(|&id| id > 0);
        let url = text("url");
        let has_custom_url = match q.get("hasCustomURL") {
            Some(v) => v.to_bool(),
            None => mod_id.is_none() && url.is_some(),
        };

        let (categories, primary_category) = parse_categories(q.get("category"));

        let endorsed = q.get("endorsed").map(|v| match v.to_int() {
            Some(0) => Endorsement::No,
            Some(1) => Endorsement::Yes,
            Some(3) => Endorsement::Never,
            Some(_) => Endorsement::Unknown,
            None if v.to_bool() => Endorsement::Yes,
            None => Endorsement::No,
        });

        let installed_files = q
            .read_array("installedFiles")
            .into_iter()
            .map(|item| InstalledFile {
                mod_id: lookup(&item, "modid")
                    .and_then(IniValue::to_int)
                    .unwrap_or(0),
                file_id: lookup(&item, "fileid")
                    .and_then(IniValue::to_int)
                    .unwrap_or(0),
            })
            .collect();

        let mut plugin_settings = Vec::new();
        for plugin in q.child_groups("Plugins") {
            for (key, value) in q.child_keys(&format!("Plugins/{plugin}")) {
                plugin_settings.push(MetaPluginSetting {
                    plugin: plugin.to_string(),
                    key: key.to_string(),
                    value: value.to_string_lossy(),
                });
            }
        }

        MetaIni {
            mod_id,
            version: text("version"),
            newest_version: text("newestVersion"),
            ignored_version: text("ignoredVersion"),
            installation_file: text("installationFile"),
            repository: text("repository"),
            game_name: text("gameName"),
            categories,
            primary_category,
            nexus_category: int("nexusCategory"),
            url,
            has_custom_url,
            author: text("author"),
            uploader: text("uploader"),
            uploader_url: text("uploaderUrl"),
            comments: text("comments"),
            notes: text("notes"),
            nexus_description: text("nexusDescription"),
            nexus_file_status: int("nexusFileStatus"),
            last_nexus_query: text("lastNexusQuery"),
            last_nexus_update: text("lastNexusUpdate"),
            nexus_last_modified: text("nexusLastModified"),
            converted: q.bool_or("converted", false),
            validated: q.bool_or("validated", false),
            tracked: q.get("tracked").map(IniValue::to_bool),
            endorsed,
            installed_files,
            plugin_settings,
            color: match q.get("color") {
                Some(IniValue::Variant(b)) => qcolor_rgba(b),
                _ => None,
            }
            .map(|(r, g, b, _)| format!("#{r:02x}{g:02x}{b:02x}")),
        }
    }
}

/// `category="24,39"`: ids <= 0 and non-numbers are ignored; the first entry is the
/// primary category only if it is valid (MO2 also checks the id against
/// `categories.dat`, which DORYX does not load here).
fn parse_categories(v: Option<&IniValue>) -> (Vec<i32>, Option<i32>) {
    let Some(v) = v else {
        return (Vec::new(), None);
    };
    let raw = match v {
        IniValue::List(items) => items.join(","),
        other => other.to_string_lossy(),
    };
    let mut ids = Vec::new();
    let mut primary = None;
    for (i, part) in raw.split(',').filter(|p| !p.is_empty()).enumerate() {
        let Ok(id) = part.trim().parse::<i32>() else {
            continue;
        };
        if id <= 0 {
            continue;
        }
        if i == 0 {
            primary = Some(id);
        }
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    (ids, primary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_meta_ini() {
        let m = MetaIni::parse(
            br#"[General]
gameName=SkyrimSE
modid=12604
version=2.2.6.0
newestVersion=2.2.6
category="39,28"
installationFile=SkyUI_5_2_SE-12604-5-2SE.7z
repository=Nexus
url=
hasCustomURL=false
endorsed=3
comments=hello, world
notes="<p>html, with commas</p>"
nexusLastModified=2024-01-01T10:00:00Z
converted=false
validated=true

[installedFiles]
1\modid=12604
1\fileid=35407
size=1

[Plugins]
BAIN%20Installer\option0=Main
"#,
        );
        assert_eq!(m.mod_id, Some(12604));
        assert_eq!(m.version.as_deref(), Some("2.2.6.0"));
        assert_eq!(m.categories, [39, 28]);
        assert_eq!(m.primary_category, Some(39));
        assert_eq!(m.endorsed, Some(Endorsement::Never));
        assert_eq!(m.comments.as_deref(), Some("hello, world"));
        assert_eq!(m.notes.as_deref(), Some("<p>html, with commas</p>"));
        assert!(m.validated && !m.converted && !m.has_custom_url);
        assert_eq!(
            m.installed_files,
            [InstalledFile {
                mod_id: 12604,
                file_id: 35407
            }]
        );
        assert_eq!(m.plugin_settings[0].plugin, "BAIN Installer");
        assert_eq!(m.plugin_settings[0].value, "Main");
    }

    #[test]
    fn lowercase_spaced_and_headerless_variants() {
        let m =
            MetaIni::parse(b"gamename=skyrimse\r\nmodid = 42 \r\ncategory = 0\r\nENDORSED=0\r\n");
        assert_eq!(m.game_name.as_deref(), Some("skyrimse"));
        assert_eq!(m.mod_id, Some(42));
        assert!(m.categories.is_empty() && m.primary_category.is_none());
        assert_eq!(m.endorsed, Some(Endorsement::No));
        assert_eq!(m.tracked, None, "no key: never synced");
    }

    #[test]
    fn endorsement_and_tracking_as_mo2_writes_them() {
        // MO2 2.5's `EndorsedState` integers: 2 (unknown) is never written, 3 is «Won't endorse».
        let e = |v: &str| MetaIni::parse(format!("[General]\r\nendorsed={v}\r\n").as_bytes()).endorsed;
        assert_eq!(e("0"), Some(Endorsement::No));
        assert_eq!(e("1"), Some(Endorsement::Yes));
        assert_eq!(e("2"), Some(Endorsement::Unknown));
        assert_eq!(e("3"), Some(Endorsement::Never));
        assert_eq!(e("7"), Some(Endorsement::Unknown));
        assert_eq!(e("true"), Some(Endorsement::Yes));
        assert_eq!(MetaIni::parse(b"[General]\r\nmodid=1\r\n").endorsed, None);
        assert_eq!(
            [Endorsement::No, Endorsement::Yes, Endorsement::Never, Endorsement::Unknown].map(Endorsement::code),
            [Some(0), Some(1), Some(3), None]
        );
        let t = |v: &str| MetaIni::parse(format!("[General]\r\ntracked={v}\r\n").as_bytes()).tracked;
        assert_eq!((t("0"), t("1"), t("true"), t("false")), (Some(false), Some(true), Some(true), Some(false)));
    }

    #[test]
    fn separator_colours_as_mo2_writes_them() {
        // Values of the owner's build (MO2 2.5): alpha 200 orange, white, alpha 150 with raw
        // letters and `@@` bytes inside, and MO2's invalid colour («Reset Color» / never set).
        let colour = |line: &str| MetaIni::parse(format!("[General]\r\n{line}\r\n").as_bytes()).color;
        assert_eq!(
            colour(r"color=@Variant(\0\0\0\x43\x1\xc8\xc8\xe9\xe9\x83\x83\x5\x5\0\0)").as_deref(),
            Some("#e98305")
        );
        assert_eq!(
            colour(r"color=@Variant(\0\0\0\x43\x1\xff\xff\xff\xff\xff\xff\xff\xff\0\0)").as_deref(),
            Some("#ffffff")
        );
        assert_eq!(
            colour(r"color=@Variant(\0\0\0\x43\x1\xc8\xc8\xc0\xc0@@\0\0\0\0)").as_deref(),
            Some("#c04000")
        );
        assert_eq!(
            colour(r"color=@Variant(\0\0\0\x43\x1\x96\x96zzff\xbd\xbd\0\0)").as_deref(),
            Some("#7a66bd")
        );
        assert_eq!(colour(r"color=@Variant(\0\0\0\x43\0\xff\xff\0\0\0\0\0\0\0\0)"), None);
        assert_eq!(colour("color=red"), None);
        assert_eq!(colour("comments=x"), None);
        assert_eq!(qcolor_rgba(&[0, 0, 0, 0x43, 1, 0xc8, 0xc8, 1, 1, 2, 2, 3, 3, 0, 0]), Some((1, 2, 3, 0xc8)));
    }

    #[test]
    fn invalid_values_do_not_fail() {
        let m = MetaIni::parse(b"[General]\nmodid=abc\ncategory=\"-1,\"\nurl=https://x\n");
        assert_eq!(m.mod_id, None);
        assert!(m.categories.is_empty());
        assert!(m.has_custom_url, "no valid id + url => custom url");
        let empty = MetaIni::parse(b"");
        assert_eq!(empty, MetaIni::default());
    }
}
