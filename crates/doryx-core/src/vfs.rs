//! Origins of the virtual Data folder, in MO2/usvfs precedence order, and a quick
//! scan of the Data root (enough for plugin discovery without the full index).

use std::path::PathBuf;

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde::Serialize;

use crate::instance::Instance;
use crate::profile::LoadedProfile;
use crate::text::fold_case;
use crate::walk::{WalkOptions, scan_root_files};

/// Where an origin comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OriginKind {
    /// The game's own `Data` folder (lowest priority).
    GameData,
    /// An enabled mod folder.
    Mod,
    /// The instance `overwrite` folder (highest priority).
    Overwrite,
}

/// One layer of the virtual Data folder.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    /// Display name: the mod name, `Data` or `Overwrite`.
    pub name: String,
    /// Kind of layer.
    pub kind: OriginKind,
    /// Folder mapped onto Data.
    pub path: PathBuf,
    /// The mod's profile priority (for `Mod` origins).
    pub mod_priority: Option<u32>,
}

/// Index of an origin in a list built by [`profile_origins`]; a higher id wins.
pub type OriginId = u32;

/// The VFS layers for a profile, lowest priority first: game Data, every enabled
/// mod folder in ascending priority (enabled separators included, as MO2 maps them
/// too), then overwrite.
pub fn profile_origins(instance: &Instance, profile: &LoadedProfile) -> Vec<Origin> {
    let mut out = Vec::with_capacity(profile.mods.len() + 2);
    out.push(Origin {
        name: "Data".into(),
        kind: OriginKind::GameData,
        path: instance.game.data_dir.clone(),
        mod_priority: None,
    });
    for m in profile.enabled_mod_folders() {
        if let Some(path) = &m.path {
            out.push(Origin {
                name: m.name.clone(),
                kind: OriginKind::Mod,
                path: path.clone(),
                mod_priority: Some(m.priority),
            });
        }
    }
    out.push(Origin {
        name: "Overwrite".into(),
        kind: OriginKind::Overwrite,
        path: instance.paths.overwrite.clone(),
        mod_priority: None,
    });
    out
}

/// Walk options from the instance's skip settings.
pub fn walk_options(instance: &Instance) -> WalkOptions {
    WalkOptions::from_settings(
        &instance.settings.skip_file_suffixes,
        &instance.settings.skip_directories,
    )
}

/// A file at the root of the virtual Data folder and the origin that provides it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootFile {
    /// File name as found in the winning origin.
    pub name: String,
    /// Winning origin.
    pub origin: OriginId,
    /// Physical path of the winning copy.
    pub path: PathBuf,
}

/// Lists the Data root as the game sees it (winner per case-insensitive name),
/// reading only the top level of each origin, in parallel.
pub fn scan_data_root(origins: &[Origin], opts: &WalkOptions) -> Vec<RootFile> {
    let per_origin: Vec<Vec<String>> = origins
        .par_iter()
        .map(|o| scan_root_files(&o.path, opts))
        .collect();
    let mut winners: FxHashMap<String, RootFile> = FxHashMap::default();
    for (id, names) in per_origin.into_iter().enumerate() {
        for name in names {
            let path = origins[id].path.join(&name);
            winners.insert(
                fold_case(&name).into_owned(),
                RootFile {
                    name,
                    origin: id as OriginId,
                    path,
                },
            );
        }
    }
    let mut out: Vec<RootFile> = winners.into_values().collect();
    out.sort_by(|a, b| crate::text::cmp_fold(&a.name, &b.name));
    out
}
