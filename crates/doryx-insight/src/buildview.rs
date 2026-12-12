//! What the build has: a read-only snapshot of a profile (virtual Data via the conflict
//! index, plugin list, disabled mods, game folder, executables) that requirements are
//! checked against. Building it is cheap; it holds no lock on the session.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use doryx_core::text::fold_case;
use doryx_core::{ConflictIndex, Instance, LoadedProfile, ModKind, OriginKind, PluginList};

/// Where something was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence {
    /// In the active build; the providing mod (`None` = the game itself).
    Enabled(Option<String>),
    /// Only in a disabled mod, or a plugin that is present but unchecked.
    Disabled(Option<String>),
    Missing,
    /// No build to check against.
    Unknown,
}

impl Presence {
    /// Rank for "best of" (any-of groups): enabled > disabled > missing > unknown.
    fn rank(&self) -> u8 {
        match self {
            Presence::Enabled(_) => 3,
            Presence::Disabled(_) => 2,
            Presence::Missing => 1,
            Presence::Unknown => 0,
        }
    }

    /// The better of two.
    pub fn best(self, other: Presence) -> Presence {
        if other.rank() > self.rank() {
            other
        } else {
            self
        }
    }
}

/// A mod folder of the profile.
#[derive(Debug, Clone)]
pub struct ModLoc {
    pub name: String,
    pub path: PathBuf,
}

/// Snapshot of a build. See [`BuildView::from_profile`].
#[derive(Debug, Clone, Default)]
pub struct BuildView {
    /// `false` = no build: every check is [`Presence::Unknown`].
    pub(crate) known: bool,
    pub(crate) game_dir: Option<PathBuf>,
    pub(crate) game_data: Option<PathBuf>,
    pub(crate) overwrite: Option<PathBuf>,
    /// File version of `SkyrimSE.exe` (`1.6.1170.0`).
    pub(crate) game_version: Option<String>,
    /// Virtual Data of the enabled mods; `None` = check the folders directly (slower).
    pub(crate) index: Option<Arc<ConflictIndex>>,
    /// Enabled mod folders, ascending priority.
    pub(crate) enabled: Vec<ModLoc>,
    /// Disabled regular mod folders, ascending priority.
    pub(crate) disabled: Vec<ModLoc>,
    /// Folded plugin name -> (active, providing mod).
    pub(crate) plugins: HashMap<String, (bool, Option<String>)>,
    /// (title, lower-case file name of the binary) of the MO2 executables.
    pub(crate) executables: Vec<(String, String)>,
}

impl BuildView {
    /// No build known: every requirement gets status `unknown`.
    pub fn unknown() -> BuildView {
        BuildView::default()
    }

    /// Snapshot of `profile`. `index` is the profile's conflict index when it is built
    /// (the app builds it in the background); without it files are checked on disk.
    pub fn from_profile(
        instance: &Instance,
        profile: &LoadedProfile,
        plugins: &PluginList,
        index: Option<Arc<ConflictIndex>>,
        game_version: Option<&str>,
    ) -> BuildView {
        let mut enabled = Vec::new();
        let mut disabled = Vec::new();
        for m in &profile.mods {
            let Some(path) = &m.path else { continue };
            if m.kind != ModKind::Regular {
                continue;
            }
            let loc = ModLoc {
                name: m.name.clone(),
                path: path.clone(),
            };
            if m.enabled {
                enabled.push(loc)
            } else {
                disabled.push(loc)
            }
        }
        let plugin_map = plugins
            .plugins
            .iter()
            .map(|p| {
                let provider = (p.origin_name != "Data").then(|| p.origin_name.clone());
                (
                    fold_case(&p.name).into_owned(),
                    (p.active || p.force_loaded, provider),
                )
            })
            .collect();
        let executables = instance
            .executables
            .iter()
            .map(|e| {
                let file = e
                    .binary
                    .file_name()
                    .map(|f| f.to_string_lossy().to_lowercase())
                    .unwrap_or_else(|| e.binary_raw.to_lowercase());
                (e.title.clone(), file)
            })
            .collect();
        BuildView {
            known: true,
            game_dir: Some(instance.game.path.clone()),
            game_data: Some(instance.game.data_dir.clone()),
            overwrite: Some(instance.paths.overwrite.clone()),
            game_version: game_version.map(str::to_owned),
            index,
            enabled,
            disabled,
            plugins: plugin_map,
            executables,
        }
    }

    /// The game's version, if known.
    pub fn game_version(&self) -> Option<&str> {
        self.game_version.as_deref()
    }

    /// Whether the snapshot uses a conflict index.
    pub fn has_index(&self) -> bool {
        self.index.is_some()
    }

    /// A Data-relative file (`/` or `\`, any case).
    pub fn data_file(&self, rel: &str) -> Presence {
        if !self.known {
            return Presence::Unknown;
        }
        let rel_os = rel.replace('/', "\\");
        if let Some(ix) = &self.index {
            if let Some(fp) = ix.who_provides(&rel_os) {
                let o = &ix.origins()[fp.winner as usize];
                return Presence::Enabled(match o.kind {
                    OriginKind::GameData => None,
                    OriginKind::Overwrite => Some("Overwrite".into()),
                    OriginKind::Mod => Some(o.name.clone()),
                });
            }
        } else {
            if self
                .overwrite
                .as_ref()
                .is_some_and(|o| o.join(&rel_os).is_file())
            {
                return Presence::Enabled(Some("Overwrite".into()));
            }
            if let Some(m) = self
                .enabled
                .iter()
                .rev()
                .find(|m| m.path.join(&rel_os).is_file())
            {
                return Presence::Enabled(Some(m.name.clone()));
            }
            if self
                .game_data
                .as_ref()
                .is_some_and(|d| d.join(&rel_os).is_file())
            {
                return Presence::Enabled(None);
            }
        }
        match self
            .disabled
            .iter()
            .rev()
            .find(|m| m.path.join(&rel_os).is_file())
        {
            Some(m) => Presence::Disabled(Some(m.name.clone())),
            None => Presence::Missing,
        }
    }

    /// Where the enabled (winning) copy of a Data-relative file is on disk: the mod's folder,
    /// Overwrite or the game's Data. `None` when no enabled loose copy exists (a file only in an
    /// archive included).
    pub fn data_file_path(&self, rel: &str) -> Option<PathBuf> {
        let rel_os = rel.replace('/', "\\");
        let p = match self.data_file(&rel_os) {
            Presence::Enabled(None) => self.game_data.as_ref()?.join(&rel_os),
            Presence::Enabled(Some(m)) => match self.enabled.iter().rev().find(|x| x.name == m) {
                Some(x) => x.path.join(&rel_os),
                None if m == "Overwrite" => self.overwrite.as_ref()?.join(&rel_os),
                None => return None,
            },
            _ => return None,
        };
        p.is_file().then_some(p)
    }

    /// A file next to `SkyrimSE.exe`: a mod's `Root` folder (Root Builder) or the game folder.
    pub fn root_file(&self, name: &str) -> Presence {
        if !self.known {
            return Presence::Unknown;
        }
        if let Some(m) = self
            .enabled
            .iter()
            .rev()
            .find(|m| m.path.join("Root").join(name).is_file())
        {
            return Presence::Enabled(Some(m.name.clone()));
        }
        if self
            .game_dir
            .as_ref()
            .is_some_and(|g| g.join(name).is_file())
        {
            return Presence::Enabled(None);
        }
        match self
            .disabled
            .iter()
            .rev()
            .find(|m| m.path.join("Root").join(name).is_file())
        {
            Some(m) => Presence::Disabled(Some(m.name.clone())),
            None => Presence::Missing,
        }
    }

    /// A plugin: enabled in the plugin list, present but unchecked, only in a disabled mod.
    pub fn plugin(&self, name: &str) -> Presence {
        if !self.known {
            return Presence::Unknown;
        }
        if let Some((active, provider)) = self.plugins.get(fold_case(name).as_ref()) {
            return if *active {
                Presence::Enabled(provider.clone())
            } else {
                Presence::Disabled(provider.clone())
            };
        }
        match self
            .disabled
            .iter()
            .rev()
            .find(|m| m.path.join(name).is_file())
        {
            Some(m) => Presence::Disabled(Some(m.name.clone())),
            None => Presence::Missing,
        }
    }

    /// The plugin `name` of the enabled mod `mod_name` loses to another mod's copy.
    pub fn overridden_by_other(&self, name: &str, mod_name: &str) -> bool {
        if !self
            .enabled
            .iter()
            .any(|m| doryx_core::text::eq_fold(&m.name, mod_name))
        {
            return false;
        }
        matches!(
            self.plugins.get(fold_case(name).as_ref()),
            Some((_, Some(p))) if !doryx_core::text::eq_fold(p, mod_name)
        )
    }

    /// An MO2 executable whose binary file name contains `needle` (lower case): its title.
    pub fn executable(&self, needle: &str) -> Option<&str> {
        self.executables
            .iter()
            .find(|(_, file)| file.contains(needle))
            .map(|(title, _)| title.as_str())
    }

    /// Address Library for the game's version: `(presence, note)`. With a known game
    /// version the exact database file is checked (`versionlib-1-6-1170-0.bin`, SE:
    /// `version-1-5-97-0.bin`); a database for another version only gives `Unknown` with a
    /// note. Without a version any database counts.
    pub fn address_library(&self) -> (Presence, Option<String>) {
        if !self.known {
            return (Presence::Unknown, None);
        }
        if let Some(file) = self.game_version.as_deref().and_then(address_library_file) {
            let p = self.data_file(&format!("SKSE/Plugins/{file}"));
            if p != Presence::Missing {
                return (p, None);
            }
            return match self.any_address_library() {
                Some(found) => (
                    Presence::Unknown,
                    Some(format!(
                        "для игры {} нужен {file}, а найден только {found}",
                        self.game_version.as_deref().unwrap_or("?")
                    )),
                ),
                None => (Presence::Missing, None),
            };
        }
        match self.any_address_library() {
            Some(_) => (Presence::Enabled(None), None),
            None => (Presence::Missing, None),
        }
    }

    /// Any Address Library database in `SKSE/Plugins` of the active build (file name).
    fn any_address_library(&self) -> Option<String> {
        let mut dirs: Vec<&Path> = Vec::new();
        if let Some(o) = &self.overwrite {
            dirs.push(o);
        }
        dirs.extend(self.enabled.iter().rev().map(|m| m.path.as_path()));
        if let Some(d) = &self.game_data {
            dirs.push(d);
        }
        for d in dirs {
            let Ok(rd) = std::fs::read_dir(d.join("SKSE").join("Plugins")) else {
                continue;
            };
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if (n.starts_with("versionlib-") || n.starts_with("version-"))
                    && n.ends_with(".bin")
                {
                    return Some(e.file_name().to_string_lossy().into_owned());
                }
            }
        }
        None
    }
}

/// Address Library database file for a game version (`1.6.1170.0` ->
/// `versionlib-1-6-1170-0.bin`, `1.5.97.0` -> `version-1-5-97-0.bin`).
pub fn address_library_file(version: &str) -> Option<String> {
    let parts: Vec<u32> = version
        .split('.')
        .map(|p| p.trim().parse::<u32>())
        .collect::<Result<_, _>>()
        .ok()?;
    let (a, b, c, d) = match parts.as_slice() {
        [a, b, c] => (*a, *b, *c, 0),
        [a, b, c, d, ..] => (*a, *b, *c, *d),
        _ => return None,
    };
    let stem = if (a, b) >= (1, 6) {
        "versionlib"
    } else {
        "version"
    };
    Some(format!("{stem}-{a}-{b}-{c}-{d}.bin"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_library_names() {
        assert_eq!(
            address_library_file("1.6.1170.0").unwrap(),
            "versionlib-1-6-1170-0.bin"
        );
        assert_eq!(
            address_library_file("1.5.97.0").unwrap(),
            "version-1-5-97-0.bin"
        );
        assert_eq!(
            address_library_file("1.6.640").unwrap(),
            "versionlib-1-6-640-0.bin"
        );
        assert!(address_library_file("x").is_none());
    }

    #[test]
    fn presence_best() {
        let a = Presence::Missing.best(Presence::Disabled(Some("A".into())));
        assert_eq!(a, Presence::Disabled(Some("A".into())));
        assert_eq!(
            a.clone().best(Presence::Enabled(None)),
            Presence::Enabled(None)
        );
        assert_eq!(
            Presence::Enabled(None).best(Presence::Missing),
            Presence::Enabled(None)
        );
    }
}
