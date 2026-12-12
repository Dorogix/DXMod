//! Profiles: `profiles\<name>\` with `modlist.txt`, `plugins.txt`, `loadorder.txt`,
//! `lockedorder.txt`, `archives.txt` and `settings.ini`.

use std::path::PathBuf;
use std::time::Instant;

use serde::Serialize;

use crate::game::DLC_PLUGINS;
use crate::instance::Instance;
use crate::mods::{self, ModEntry, ModKind, ModListReport};
use crate::pluginlists::{self, LockedEntry, LockedOrderFile, PluginsTxtLine};
use crate::qsettings::{IniValue, QSettings, lookup};
use crate::{Result, fsutil, modlist, platform};

/// `[custom_overwrites] <executable title>=<mod name>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomOverwrite {
    /// Executable title.
    pub executable: String,
    /// Mod that receives new files instead of `overwrite`.
    pub mod_name: String,
}

/// One library force-loaded into a process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForcedLibrary {
    /// Process (exe file name) to load into.
    pub process: String,
    /// Library path.
    pub library: String,
    /// Active.
    pub enabled: bool,
}

/// `[forced_libraries] <executable title>\...`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForcedLibraries {
    /// Executable title.
    pub executable: String,
    /// `<title>\enabled` (MO2 default true).
    pub enabled: bool,
    /// `<title>\N\{process,library,enabled}`.
    pub libraries: Vec<ForcedLibrary>,
}

/// Profile `settings.ini`. Flags are `None` when absent (MO2 then derives and stores
/// them on first load).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSettings {
    /// `LocalSaves`: saves live in `profile\saves`.
    pub local_saves: Option<bool>,
    /// `LocalSettings`: the profile has its own game INIs.
    pub local_settings: Option<bool>,
    /// `AutomaticArchiveInvalidation`.
    pub automatic_archive_invalidation: Option<bool>,
    /// Per-executable overwrite redirections.
    pub custom_overwrites: Vec<CustomOverwrite>,
    /// Per-executable forced libraries.
    pub forced_libraries: Vec<ForcedLibraries>,
}

impl ProfileSettings {
    /// Parses profile `settings.ini` bytes.
    pub fn parse(data: &[u8]) -> ProfileSettings {
        let q = QSettings::parse(data);
        let flag = |k: &str| q.get(k).map(IniValue::to_bool);
        let custom_overwrites = q
            .child_keys("custom_overwrites")
            .into_iter()
            .map(|(k, v)| CustomOverwrite {
                executable: k.to_string(),
                mod_name: v.to_string_lossy(),
            })
            .filter(|c| !c.mod_name.is_empty())
            .collect();
        let forced_libraries = q
            .child_groups("forced_libraries")
            .into_iter()
            .map(|title| {
                let group = format!("forced_libraries/{title}");
                ForcedLibraries {
                    executable: title.to_string(),
                    enabled: q.bool_or(&format!("{group}/enabled"), true),
                    libraries: q
                        .read_array(&group)
                        .into_iter()
                        .map(|item| {
                            let text = |k: &str| {
                                lookup(&item, k)
                                    .map(IniValue::to_string_lossy)
                                    .unwrap_or_default()
                            };
                            ForcedLibrary {
                                process: text("process"),
                                library: text("library"),
                                enabled: lookup(&item, "enabled").is_some_and(IniValue::to_bool),
                            }
                        })
                        .collect(),
                }
            })
            .collect();
        ProfileSettings {
            local_saves: flag("LocalSaves"),
            local_settings: flag("LocalSettings"),
            automatic_archive_invalidation: flag("AutomaticArchiveInvalidation"),
            custom_overwrites,
            forced_libraries,
        }
    }
}

/// Milliseconds spent in each loading step.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileTimings {
    /// Listing mod folders and the game's Data folder.
    pub scan_ms: f64,
    /// Reading every `meta.ini` (parallel).
    pub meta_ms: f64,
    /// Reading the profile list files.
    pub lists_ms: f64,
    /// Whole `load_profile` call.
    pub total_ms: f64,
}

/// A profile with its mods resolved against the mods folder.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedProfile {
    /// Profile (folder) name.
    pub name: String,
    /// Profile folder.
    pub dir: PathBuf,
    /// `settings.ini`.
    pub settings: ProfileSettings,
    /// All mods, ascending priority (index 0 = lowest = last line of `modlist.txt`).
    pub mods: Vec<ModEntry>,
    /// Whether `modlist.txt` exists.
    pub modlist_present: bool,
    /// Resolution report (unknown / inserted / duplicate names).
    pub modlist_report: ModListReport,
    /// `plugins.txt` lines, decoded with the system ANSI code page.
    pub plugins_txt: Option<Vec<PluginsTxtLine>>,
    /// `loadorder.txt` names.
    pub loadorder: Option<Vec<String>>,
    /// `lockedorder.txt`.
    pub locked_order: Option<LockedOrderFile>,
    /// `archives.txt` names.
    pub archives: Option<Vec<String>>,
    /// ANSI code page used for `plugins.txt`.
    pub code_page: u32,
    /// Load timings.
    pub timings: ProfileTimings,
}

impl LoadedProfile {
    /// Enabled mods (including enabled separators, excluding foreign mods) in
    /// ascending priority: the order in which MO2 maps them into the VFS.
    pub fn enabled_mod_folders(&self) -> impl Iterator<Item = &ModEntry> {
        self.mods
            .iter()
            .filter(|m| m.enabled && m.path.is_some() && m.kind != ModKind::Backup)
    }

    /// Looks a mod up by name (case-insensitive).
    pub fn find_mod(&self, name: &str) -> Option<&ModEntry> {
        self.mods
            .iter()
            .find(|m| crate::text::eq_fold(&m.name, name))
    }

    /// Counts: (total, enabled, separators, enabled separators).
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        let total = self
            .mods
            .iter()
            .filter(|m| m.kind != ModKind::Backup)
            .count();
        let enabled = self.mods.iter().filter(|m| m.enabled).count();
        let seps = self.mods.iter().filter(|m| m.is_separator).count();
        let seps_on = self
            .mods
            .iter()
            .filter(|m| m.is_separator && m.enabled)
            .count();
        (total, enabled, seps, seps_on)
    }
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

impl Instance {
    /// Loads a profile (`None` = the selected one): profile files, every mod folder
    /// with its `meta.ini` (in parallel) and MO2's priority resolution.
    pub fn load_profile(&self, name: Option<&str>) -> Result<LoadedProfile> {
        let start = Instant::now();
        let name = self.resolve_profile_name(name)?;
        let dir = self.profile_dir(&name);
        let code_page = platform::ansi_code_page();

        let (scan, lists) = rayon::join(
            || -> Result<_> {
                let t = Instant::now();
                let folders = mods::scan_mod_folders(&self.paths.mods)?;
                let foreign = if self.settings.display_foreign {
                    mods::scan_foreign_mods(
                        &self.game.data_dir,
                        &DLC_PLUGINS,
                        &self.game.cc_plugins,
                    )
                } else {
                    Vec::new()
                };
                let scan_ms = ms(t);
                let t = Instant::now();
                let metas = mods::load_meta(&folders);
                Ok((folders, foreign, metas, scan_ms, ms(t)))
            },
            || -> Result<_> {
                let t = Instant::now();
                let read = |f: &str| fsutil::read_optional(&dir.join(f));
                let modlist = read("modlist.txt")?;
                let settings = read("settings.ini")?;
                let plugins = read("plugins.txt")?;
                let loadorder = read("loadorder.txt")?;
                let locked = read("lockedorder.txt")?;
                let archives = read("archives.txt")?;
                Ok((
                    modlist,
                    settings,
                    plugins,
                    loadorder,
                    locked,
                    archives,
                    ms(t),
                ))
            },
        );
        let (folders, foreign, metas, scan_ms, meta_ms) = scan?;
        let (
            modlist_raw,
            settings_raw,
            plugins_raw,
            loadorder_raw,
            locked_raw,
            archives_raw,
            lists_ms,
        ) = lists?;

        let lines = modlist_raw
            .as_deref()
            .map(modlist::parse_modlist)
            .unwrap_or_default();
        let (mods, modlist_report) = mods::resolve_mod_list(&lines, folders, metas, foreign);

        Ok(LoadedProfile {
            settings: settings_raw
                .as_deref()
                .map(ProfileSettings::parse)
                .unwrap_or_default(),
            mods,
            modlist_present: modlist_raw.is_some(),
            modlist_report,
            plugins_txt: plugins_raw.map(|d| pluginlists::parse_plugins_txt(&d, code_page)),
            loadorder: loadorder_raw.map(|d| pluginlists::parse_loadorder_txt(&d)),
            locked_order: locked_raw.map(|d| pluginlists::parse_lockedorder_txt(&d)),
            archives: archives_raw.map(|d| pluginlists::parse_archives_txt(&d)),
            code_page,
            timings: ProfileTimings {
                scan_ms,
                meta_ms,
                lists_ms,
                total_ms: ms(start),
            },
            name,
            dir,
        })
    }

    /// Writes `modlist.txt` for `mods` (MO2 format, atomic). Refuses while Mod
    /// Organizer runs for this instance.
    pub fn write_modlist(&self, profile: &str, mods: &[ModEntry]) -> Result<()> {
        let bytes = modlist::serialize_modlist(mods::modlist_lines(mods))?;
        self.write_profile_file(profile, "modlist.txt", &bytes)
    }

    /// Writes `loadorder.txt` (UTF-8, every plugin in load order).
    pub fn write_loadorder(&self, profile: &str, names: &[&str]) -> Result<()> {
        let bytes = pluginlists::serialize_loadorder_txt(names.iter().copied())?;
        self.write_profile_file(profile, "loadorder.txt", &bytes)
    }

    /// Writes `plugins.txt` in the system ANSI code page. `lines` must exclude
    /// primary plugins and be in load order. Returns the names that could not be
    /// encoded (left out of the file).
    pub fn write_plugins_txt(&self, profile: &str, lines: &[(&str, bool)]) -> Result<Vec<String>> {
        let enc =
            pluginlists::serialize_plugins_txt(lines.iter().copied(), platform::ansi_code_page())?;
        self.write_profile_file(profile, "plugins.txt", &enc.bytes)?;
        Ok(enc.unencodable)
    }

    /// Writes `lockedorder.txt`.
    pub fn write_lockedorder(&self, profile: &str, entries: &[LockedEntry]) -> Result<()> {
        let bytes = pluginlists::serialize_lockedorder_txt(entries)?;
        self.write_profile_file(profile, "lockedorder.txt", &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_settings_ini() {
        let s = ProfileSettings::parse(
            br#"[General]
LocalSaves=true
LocalSettings=true
AutomaticArchiveInvalidation=false

[custom_overwrites]
SSEEdit=xEdit Output

[forced_libraries]
SKSE\enabled=false
SKSE\size=1
SKSE\1\process=SkyrimSE.exe
SKSE\1\library=skse64_1_6_1170.dll
SKSE\1\enabled=true
"#,
        );
        assert_eq!(s.local_saves, Some(true));
        assert_eq!(s.automatic_archive_invalidation, Some(false));
        assert_eq!(
            s.custom_overwrites,
            [CustomOverwrite {
                executable: "SSEEdit".into(),
                mod_name: "xEdit Output".into()
            }]
        );
        assert_eq!(s.forced_libraries.len(), 1);
        assert!(!s.forced_libraries[0].enabled);
        assert_eq!(
            s.forced_libraries[0].libraries[0].library,
            "skse64_1_6_1170.dll"
        );
        assert!(s.forced_libraries[0].libraries[0].enabled);
        assert_eq!(ProfileSettings::parse(b"").local_saves, None);
    }
}
