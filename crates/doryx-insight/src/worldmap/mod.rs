//! «Карта мира конфликтов» (`docs\notes\conflict-map-design.md`): who edits which exterior cell of
//! every world, and where a mod's edit is really lost.
//!
//! * [`walk`]: the streaming walk of one plugin's `WRLD` groups (compact rows, `LAND` edges).
//! * [`cache`]: the per-plugin cache files and the in-memory [`WalkStore`].
//! * [`merge`]: [`Scan::build`] — FormIDs mapped to load-order keys through each plugin's own
//!   master list, versions grouped per record, the fate of every non-winning version by hashes,
//!   then by the subrecord [`compare`] for the undecided ones.
//! * [`cells`]: classes per cell and layer, counts, markers, seams, loss pairs; the world list and
//!   one world's map. [`detail`]: the panel of one cell (re-reads single records).
//! * [`picture`]: the paper map (the `.btr` flat-map transform) and the relief drawn from the
//!   winning `LAND`.
//! * [`names`]: Russian names of lost subrecords; [`model`]: the contract shapes.
//!
//! Read-only: plugins, meshes and textures of the build are only read. The app writes the caches
//! (`<dxmod-data>\cache\worldmap`).

pub mod cache;
pub mod cells;
pub mod compare;
pub mod detail;
pub mod merge;
pub mod model;
pub mod names;
pub mod picture;
pub mod walk;

#[cfg(test)]
mod census;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub use cache::{CacheKey, LoadStats, WalkStore};
pub use walk::{FullName, Kind, Layer, PluginWalk};

/// One active plugin, in load order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginInput {
    pub name: String,
    /// The winning copy.
    pub path: PathBuf,
    /// One of the game's primary plugins (masters + Creation Club).
    pub is_base: bool,
    /// A generator's output (Occlusion, DynDOLOD, Synthesis, ParallaxGen, Bashed / Smashed).
    pub generator: bool,
    /// Load-order index as xEdit shows it: `1A` / `FE:012`.
    pub index: String,
    /// The mod folder that provides the file (`None` = the game's Data).
    pub mod_name: Option<String>,
}

/// The (mod, Nexus id) a pair names for a plugin.
pub type PairPage = (Option<String>, Option<i64>);

/// What the app knows about the mods behind plugins (stage C links of the loss pairs and the
/// cell panel): Nexus mod ids and, for a generator output, the «Автоперегенерация» tool whose
/// output provides it.
#[derive(Clone, Copy)]
pub struct Links<'a> {
    /// The Nexus id of the mod that provides the plugin (the panel's plugin list).
    pub nexus: &'a dyn Fn(&PluginInput) -> Option<i64>,
    /// The (mod, Nexus id) a pair names for the plugin: the lowest-priority mod with an id that
    /// provides the plugin file (the original's page: pair patches require the original, not a
    /// translation that overrides it), its name and id together, so the pair search is labelled
    /// with the mod it searches (review: «… - Russian» was shown over page 266).
    pub pair_nexus: &'a dyn Fn(&PluginInput) -> PairPage,
    pub regen_tool: &'a dyn Fn(&PluginInput) -> Option<String>,
}

fn no_nexus(_: &PluginInput) -> Option<i64> {
    None
}

fn no_tool(_: &PluginInput) -> Option<String> {
    None
}

fn providing_mod(p: &PluginInput) -> PairPage {
    (p.mod_name.clone(), None)
}

impl Links<'static> {
    /// No Nexus ids, no tools.
    pub const NONE: Links<'static> = Links {
        nexus: &no_nexus,
        pair_nexus: &providing_mod,
        regen_tool: &no_tool,
    };
}

impl Links<'_> {
    /// (mod, Nexus id) a pair names for plugin `p`: the original provider's mod and page.
    pub(crate) fn mod_of(&self, p: &PluginInput) -> PairPage {
        (self.pair_nexus)(p)
    }

    /// The rebuilding tool of a generator winner (`None` for any other plugin).
    pub(crate) fn tool_of(&self, p: &PluginInput) -> Option<String> {
        if p.generator {
            (self.regen_tool)(p)
        } else {
            None
        }
    }
}

/// How a non-winning version relates to the winner (§1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Fate {
    /// Not judged: the owner's version, the winner, or a record with fewer than two overrides.
    None,
    /// No own edit: identical to what its masters had (ITM / ITPO).
    NoEdit,
    /// Same data as the winner.
    Carried,
    /// The winner has this plugin as a direct master (a patch decided).
    Known,
    /// Differs, but every subrecord it changed has its value in the winner.
    Merged,
    /// Some of its changes are not in the winner.
    Lost,
    /// Could not be re-read (the file changed or is damaged).
    Unread,
}

/// One version of a record: the load-order key, the plugin, the row in its walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Entry {
    /// `(owner load-order index) << 32 | object id (24 bits)`.
    pub key: u64,
    pub plugin: u16,
    pub row: u32,
}

/// A landscape seam on a cell's east or north edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Seam {
    /// The largest height difference along the edge, game units.
    pub units: f32,
    /// Winner of this cell's `LAND`.
    pub winner: u16,
    /// Winner of the neighbour's `LAND`.
    pub neighbour: u16,
}

/// What one cell of one world holds.
#[derive(Debug, Clone, Default)]
pub(crate) struct CellAgg {
    /// Record groups with a version in this cell.
    pub groups: Vec<u32>,
    /// Non-base plugins with data of each layer here (sorted, unique).
    pub layer_plugins: [Vec<u16>; 4],
    /// Records whose mod edit is lost to a normal winner / only to a generator; kept by a patch.
    pub lost: [u32; 4],
    pub lost_gen: [u32; 4],
    pub kept: [u32; 4],
    pub deleted_navm: u32,
    /// Distinct `LAND` records.
    pub lands: u32,
    /// East, north.
    pub seams: [Option<Seam>; 2],
}

impl CellAgg {
    /// Non-base plugins with any data here.
    pub fn plugins(&self) -> Vec<u16> {
        let mut v: Vec<u16> = self.layer_plugins.iter().flatten().copied().collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Touched by a non-base plugin (or a lost / kept edit lands here).
    pub fn touched(&self) -> bool {
        self.layer_plugins.iter().any(|v| !v.is_empty())
            || self
                .lost
                .iter()
                .chain(&self.lost_gen)
                .chain(&self.kept)
                .any(|&n| n > 0)
    }

    /// The class of one layer.
    pub fn class(&self, layer: usize) -> Option<model::WorldCellClass> {
        use model::WorldCellClass as C;
        if self.lost[layer] > 0 {
            Some(C::Lost)
        } else if self.lost_gen[layer] > 0 {
            Some(C::Generator)
        } else if self.kept[layer] > 0 {
            Some(C::Kept)
        } else {
            match self.layer_plugins[layer].len() {
                0 => None,
                1 => Some(C::Single),
                _ => Some(C::Overlap),
            }
        }
    }

    /// The worst class over all layers (two plugins in different layers make an overlap).
    pub fn worst(&self) -> Option<model::WorldCellClass> {
        use model::WorldCellClass as C;
        let best = (0..4).filter_map(|l| self.class(l)).min();
        match best {
            Some(C::Single) if self.plugins().len() >= 2 => Some(C::Overlap),
            other => other,
        }
    }
}

/// Lost edits of one (loser, winner) pair in one world.
#[derive(Debug, Clone, Default)]
pub(crate) struct PairAgg {
    pub loser: u16,
    pub winner: u16,
    pub lost: [u32; 4],
    pub cells: u32,
}

/// One world of the merged build.
#[derive(Debug, Default)]
pub(crate) struct World {
    pub key: u64,
    pub key_text: String,
    pub edid: String,
    /// The latest `WRLD` version with a `FULL`: its plugin and `FULL`.
    pub full: Option<(u16, FullName)>,
    /// When that `FULL` is plain text: the latest version with a strings id (plugin, id), whose
    /// game-language name is shown instead (a mod's English copy over Skyrim's Russian name).
    pub full_fallback: Option<(u16, u32)>,
    /// The plain-text `FULL` (a strings name, when found, is kept by [`Scan::set_name`]).
    pub name: Option<String>,
    pub default_land: Option<f32>,
    pub default_water: Option<f32>,
    pub owner: u16,
    /// Touched cells (and cells with a new seam on their edge).
    pub cells: HashMap<(i16, i16), CellAgg>,
    /// min x, max x, min y, max y over every version (base included).
    pub bounds: Option<[i16; 4]>,
    /// Non-base plugins with data in the world.
    pub plugins: u32,
    pub touched_cells: u32,
    pub lost_cells: u32,
    pub generator_cells: u32,
    /// Top pairs by lost records.
    pub pairs: Vec<PairAgg>,
    /// The winning `LAND` / `CELL` entry per grid (relief).
    pub land: Vec<((i16, i16), u32)>,
    pub water: Vec<((i16, i16), u32)>,
}

/// Timings and counts of one scan (logged; printed by the census).
#[derive(Debug, Clone, Default)]
pub struct ScanStats {
    pub plugins: usize,
    pub with_world: usize,
    pub versions: usize,
    pub records: usize,
    pub unresolved: u64,
    pub compares: usize,
    pub reread: usize,
    pub merge_ms: f64,
    pub fates_ms: f64,
    pub compare_ms: f64,
    pub cells_ms: f64,
}

/// The merged world data of one load order.
pub struct Scan {
    /// The scan this result belongs to.
    pub generation: u64,
    pub plugins: Vec<PluginInput>,
    pub(crate) walks: Vec<Option<Arc<PluginWalk>>>,
    /// Per plugin: the load-order index of each master ([`NO_PLUGIN`] when not active).
    pub(crate) masters: Vec<Vec<u16>>,
    /// Per plugin: its active masters, sorted.
    pub(crate) master_sets: Vec<Vec<u16>>,
    pub(crate) entries: Vec<Entry>,
    /// Start of each record group in `entries`, plus `entries.len()`.
    pub(crate) starts: Vec<u32>,
    pub(crate) fates: Vec<Fate>,
    /// Lost subrecord types per lost entry.
    pub(crate) lost_subs: HashMap<u32, Box<[[u8; 4]]>>,
    /// In list order.
    pub(crate) worlds: Vec<World>,
    /// Base object names already looked up (cell panel).
    pub(crate) base_names: Mutex<HashMap<u64, Option<String>>>,
    /// World names found in the game language's strings tables, by world key.
    pub(crate) names: Mutex<HashMap<String, String>>,
    /// Plugins read only partly (damaged / over the caps) or not at all.
    pub unreadable: Vec<String>,
    pub stats: ScanStats,
}

/// A master that is not in the active list.
pub const NO_PLUGIN: u16 = u16::MAX;

impl Scan {
    pub(crate) fn walk(&self, p: u16) -> Option<&PluginWalk> {
        self.walks.get(usize::from(p))?.as_deref()
    }

    pub(crate) fn row(&self, e: &Entry) -> &walk::Row {
        &self.walk(e.plugin).expect("entries come from walks").rows[e.row as usize]
    }

    /// Entries of record group `g`.
    pub(crate) fn group(&self, g: usize) -> std::ops::Range<usize> {
        self.starts[g] as usize..self.starts[g + 1] as usize
    }

    pub(crate) fn groups(&self) -> usize {
        self.starts.len().saturating_sub(1)
    }

    pub(crate) fn is_master_of(&self, master: u16, plugin: u16) -> bool {
        self.master_sets
            .get(usize::from(plugin))
            .is_some_and(|m| m.binary_search(&master).is_ok())
    }

    /// The load-order key of a file-local FormID of plugin `p`.
    pub(crate) fn resolve(&self, p: u16, form: u32) -> Option<u64> {
        resolve_with(&self.masters[usize::from(p)], p, form)
    }

    /// The world index of key text `key`.
    pub(crate) fn world_by_key(&self, key: &str) -> Option<&World> {
        self.worlds.iter().find(|w| w.key_text == key)
    }

    /// Active plugins with exterior world data.
    pub fn plugins_with_world(&self) -> u32 {
        self.walks
            .iter()
            .flatten()
            .filter(|w| !w.rows.is_empty())
            .count() as u32
    }

    /// Worlds in list order: (key, editor id).
    pub fn world_keys(&self) -> Vec<(String, String)> {
        self.worlds
            .iter()
            .map(|w| (w.key_text.clone(), w.edid.clone()))
            .collect()
    }

    /// Localized world names to look up: (world key, plugin, strings id) — the latest `FULL`
    /// when it is an id, else an earlier version's id under a plain-text one.
    pub fn names_needed(&self) -> Vec<(String, u16, u32)> {
        self.worlds
            .iter()
            .filter_map(|w| match (&w.full, w.full_fallback) {
                (Some((p, FullName::Id(id))), _) if *id != 0 => Some((w.key_text.clone(), *p, *id)),
                (Some((_, FullName::Text(_))), Some((p, id))) => Some((w.key_text.clone(), p, id)),
                _ => None,
            })
            .collect()
    }

    /// Sets (or clears) the name of a world found in a strings table; without one the plain-text
    /// `FULL`, if any, is shown.
    pub fn set_name(&self, key: &str, name: Option<String>) {
        let mut names = self.names.lock().unwrap_or_else(|e| e.into_inner());
        match name.filter(|n| !n.trim().is_empty()) {
            Some(n) => {
                names.insert(key.to_owned(), n);
            }
            None => {
                names.remove(key);
            }
        }
    }

    /// The in-game name of a world: from the strings tables, else its plain-text `FULL`.
    pub(crate) fn world_name(&self, w: &World) -> Option<String> {
        let names = self.names.lock().unwrap_or_else(|e| e.into_inner());
        names
            .get(&w.key_text)
            .cloned()
            .or_else(|| w.name.clone().filter(|n| !n.trim().is_empty()))
    }

    /// The display name: the in-game name, else the editor id.
    pub(crate) fn world_title(&self, w: &World) -> String {
        self.world_name(w).unwrap_or_else(|| w.edid.clone())
    }
}

/// The load-order key of a file-local FormID, given the plugin's master indices.
pub(crate) fn resolve_with(masters: &[u16], p: u16, form: u32) -> Option<u64> {
    let top = (form >> 24) as usize;
    let owner = if top < masters.len() { masters[top] } else { p };
    (owner != NO_PLUGIN).then(|| (u64::from(owner) << 32) | u64::from(form & 0x00FF_FFFF))
}

/// FormID as xEdit shows it for the load order: `1A01F2C3` / `FE01200A`.
pub fn load_order_form_id(index: &str, id: u32) -> String {
    match index.strip_prefix("FE:") {
        Some(light) => format!("FE{light}{:03X}", id & 0xFFF),
        None => format!("{index}{:06X}", id & 0x00FF_FFFF),
    }
}
