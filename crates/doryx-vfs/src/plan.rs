//! Ordered VFS mapping list and the MO2-compatible builder (research-mo2.md 1.7-1.8).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::wide::{normalize_path, path_eq};

/// One usvfs link. Later entries win over earlier ones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mapping {
    /// Real file or folder.
    pub source: PathBuf,
    /// Where it appears in the virtual tree.
    pub destination: PathBuf,
    /// Directory mapping (`usvfsVirtualLinkDirectoryStatic`, recursive) or file (`usvfsVirtualLinkFile`).
    pub is_dir: bool,
    /// New files created under `destination` go to `source` (directories only, like MO2).
    pub create_target: bool,
}

impl Mapping {
    /// Directory mapping with normalized paths.
    pub fn dir(source: &Path, destination: &Path, create_target: bool) -> Result<Self> {
        Ok(Self {
            source: normalize_path(source)?,
            destination: normalize_path(destination)?,
            is_dir: true,
            create_target,
        })
    }

    /// File mapping with normalized paths.
    pub fn file(source: &Path, destination: &Path) -> Result<Self> {
        Ok(Self {
            source: normalize_path(source)?,
            destination: normalize_path(destination)?,
            is_dir: false,
            create_target: false,
        })
    }
}

/// Ordered list of mappings, applied front to back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappingPlan {
    pub entries: Vec<Mapping>,
}

/// Profile saves mapped into `My Games\<game>\__MO_Saves` (profile `LocalSaves=true`).
#[derive(Clone, Debug)]
pub struct LocalSaves {
    /// `<profile>\saves`.
    pub profile_saves_dir: PathBuf,
    /// `<Documents>\My Games\Skyrim Special Edition\__MO_Saves`.
    pub mo_saves_dir: PathBuf,
}

/// The game plugin's file mapper: plugin lists into `%LOCALAPPDATA%\<game>`.
#[derive(Clone, Debug)]
pub struct PluginLists {
    /// `<profile>\plugins.txt`.
    pub plugins_txt: PathBuf,
    /// `<profile>\loadorder.txt`.
    pub loadorder_txt: PathBuf,
    /// `%LOCALAPPDATA%\Skyrim Special Edition`.
    pub local_app_data_dir: PathBuf,
}

/// INI Bakery's file mapper: profile INIs into `My Games\<game>` (profile `LocalSettings=true`).
#[derive(Clone, Debug)]
pub struct ProfileInis {
    /// Profile INI files in mapping order. The destination uses each file's name; MO2 uses the
    /// lower-case names from `iniFiles()` (`skyrim.ini, skyrimprefs.ini, skyrimcustom.ini`).
    pub files: Vec<PathBuf>,
    /// `<Documents>\My Games\Skyrim Special Edition`.
    pub my_games_dir: PathBuf,
}

/// Plain inputs for [`MappingPlan::mo2_compatible`].
#[derive(Clone, Debug, Default)]
pub struct Mo2PlanInput {
    /// `<gamePath>\data`.
    pub game_data_dir: PathBuf,
    /// Enabled mod folders in ascending priority: the last `+` line of `modlist.txt` first.
    /// Enabled separators are included by MO2 too; `overwrite` must not be listed.
    pub mods: Vec<PathBuf>,
    /// The instance `overwrite` folder.
    pub overwrite_dir: PathBuf,
    pub local_saves: Option<LocalSaves>,
    pub plugin_lists: Option<PluginLists>,
    pub profile_inis: Option<ProfileInis>,
    /// `[custom_overwrites]` mod of the executable; must be one of `mods`.
    pub custom_overwrite: Option<PathBuf>,
    /// Further file mappers appended last (e.g. Root Builder usvfs-mode files).
    pub extra: Vec<Mapping>,
}

impl MappingPlan {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, m: Mapping) {
        self.entries.push(m);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Builds the list in MO2's `OrganizerCore::fileMapping` order (`organizercore.cpp:2070-2156`):
    /// 1. every enabled mod → data (create-target only for the custom overwrite mod),
    /// 2. profile saves → `__MO_Saves` (create-target),
    /// 3. overwrite → data (create-target unless a custom overwrite is set),
    /// 4. `plugins.txt`, `loadorder.txt` → `%LOCALAPPDATA%\<game>` (files),
    /// 5. profile INIs → `My Games\<game>` (files),
    /// 6. `extra`.
    pub fn mo2_compatible(input: &Mo2PlanInput) -> Result<Self> {
        let data = &input.game_data_dir;
        let mut plan = Self::new();
        let mut custom_found = false;
        for m in &input.mods {
            let is_custom = input
                .custom_overwrite
                .as_deref()
                .is_some_and(|c| path_eq(c, m));
            custom_found |= is_custom;
            plan.push(Mapping::dir(m, data, is_custom)?);
        }
        if let Some(c) = &input.custom_overwrite
            && !custom_found
        {
            return Err(Error::CustomOverwriteNotEnabled(c.clone()));
        }
        if let Some(s) = &input.local_saves {
            plan.push(Mapping::dir(&s.profile_saves_dir, &s.mo_saves_dir, true)?);
        }
        plan.push(Mapping::dir(
            &input.overwrite_dir,
            data,
            input.custom_overwrite.is_none(),
        )?);
        if let Some(pl) = &input.plugin_lists {
            plan.push(Mapping::file(
                &pl.plugins_txt,
                &pl.local_app_data_dir.join(file_name(&pl.plugins_txt)),
            )?);
            plan.push(Mapping::file(
                &pl.loadorder_txt,
                &pl.local_app_data_dir.join(file_name(&pl.loadorder_txt)),
            )?);
        }
        if let Some(inis) = &input.profile_inis {
            for f in &inis.files {
                plan.push(Mapping::file(f, &inis.my_games_dir.join(file_name(f)))?);
            }
        }
        for e in &input.extra {
            let mut e = e.clone();
            e.source = normalize_path(&e.source)?;
            e.destination = normalize_path(&e.destination)?;
            plan.push(e);
        }
        Ok(plan)
    }
}

fn file_name(p: &Path) -> &std::ffi::OsStr {
    p.file_name().unwrap_or(p.as_os_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> Mo2PlanInput {
        let i = Path::new(r"D:\I");
        Mo2PlanInput {
            game_data_dir: i.join(r"Stock Game\data"),
            mods: vec![i.join(r"mods\Low"), i.join(r"mods\High")],
            overwrite_dir: i.join("overwrite"),
            local_saves: Some(LocalSaves {
                profile_saves_dir: i.join(r"profiles\P\saves"),
                mo_saves_dir: PathBuf::from(r"C:\Docs\My Games\Skyrim Special Edition\__MO_Saves"),
            }),
            plugin_lists: Some(PluginLists {
                plugins_txt: i.join(r"profiles\P\plugins.txt"),
                loadorder_txt: i.join(r"profiles\P\loadorder.txt"),
                local_app_data_dir: PathBuf::from(r"C:\LAD\Skyrim Special Edition"),
            }),
            profile_inis: Some(ProfileInis {
                files: ["skyrim.ini", "skyrimprefs.ini", "skyrimcustom.ini"]
                    .iter()
                    .map(|f| i.join(r"profiles\P").join(f))
                    .collect(),
                my_games_dir: PathBuf::from(r"C:\Docs\My Games\Skyrim Special Edition"),
            }),
            custom_overwrite: None,
            extra: Vec::new(),
        }
    }

    #[test]
    fn mo2_order() {
        let plan = MappingPlan::mo2_compatible(&input()).unwrap();
        let rows: Vec<(String, String, bool, bool)> = plan
            .entries
            .iter()
            .map(|m| {
                (
                    m.source.display().to_string(),
                    m.destination.display().to_string(),
                    m.is_dir,
                    m.create_target,
                )
            })
            .collect();
        let d = r"D:\I\Stock Game\data".to_string();
        let mg = r"C:\Docs\My Games\Skyrim Special Edition";
        assert_eq!(
            rows,
            vec![
                (r"D:\I\mods\Low".into(), d.clone(), true, false),
                (r"D:\I\mods\High".into(), d.clone(), true, false),
                (
                    r"D:\I\profiles\P\saves".into(),
                    format!(r"{mg}\__MO_Saves"),
                    true,
                    true
                ),
                (r"D:\I\overwrite".into(), d.clone(), true, true),
                (
                    r"D:\I\profiles\P\plugins.txt".into(),
                    r"C:\LAD\Skyrim Special Edition\plugins.txt".into(),
                    false,
                    false
                ),
                (
                    r"D:\I\profiles\P\loadorder.txt".into(),
                    r"C:\LAD\Skyrim Special Edition\loadorder.txt".into(),
                    false,
                    false
                ),
                (
                    r"D:\I\profiles\P\skyrim.ini".into(),
                    format!(r"{mg}\skyrim.ini"),
                    false,
                    false
                ),
                (
                    r"D:\I\profiles\P\skyrimprefs.ini".into(),
                    format!(r"{mg}\skyrimprefs.ini"),
                    false,
                    false
                ),
                (
                    r"D:\I\profiles\P\skyrimcustom.ini".into(),
                    format!(r"{mg}\skyrimcustom.ini"),
                    false,
                    false
                ),
            ]
        );
    }

    #[test]
    fn custom_overwrite() {
        let mut inp = input();
        inp.custom_overwrite = Some(PathBuf::from("d:/i/mods/low/"));
        let plan = MappingPlan::mo2_compatible(&inp).unwrap();
        assert!(plan.entries[0].create_target);
        assert!(!plan.entries[1].create_target);
        assert!(
            !plan.entries[3].create_target,
            "overwrite loses create-target"
        );
        inp.custom_overwrite = Some(PathBuf::from(r"D:\I\mods\Disabled"));
        assert!(matches!(
            MappingPlan::mo2_compatible(&inp),
            Err(Error::CustomOverwriteNotEnabled(_))
        ));
    }

    #[test]
    fn minimal_plan() {
        let mut inp = input();
        inp.local_saves = None;
        inp.plugin_lists = None;
        inp.profile_inis = None;
        let plan = MappingPlan::mo2_compatible(&inp).unwrap();
        assert_eq!(plan.len(), 3);
        assert!(plan.entries[2].create_target);
    }
}
