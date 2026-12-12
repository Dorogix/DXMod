//! The contract shapes (`app\src\api\contract.ts`: `WorldSummary`, `WorldList`, `WorldCell`,
//! `WorldLossPair`, `WorldMap`, `WorldCellPlugin`, `WorldCellRecord`, `WorldCellDetail`), serde
//! camelCase.

use serde::{Deserialize, Serialize};

/// A value per map layer (`Record<WorldLayer, T>`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerMap<T> {
    pub land: T,
    pub navmesh: T,
    pub objects: T,
    pub cell: T,
}

impl<T> LayerMap<T> {
    /// From an array in [`super::walk::Layer`] order.
    pub fn from_array(a: [T; 4]) -> LayerMap<T> {
        let [land, navmesh, objects, cell] = a;
        LayerMap {
            land,
            navmesh,
            objects,
            cell,
        }
    }
}

/// How a cell (one layer) stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorldCellClass {
    /// A mod's edit is lost: the winner neither carries it nor has that mod as a master.
    Lost,
    /// Lost only to a generator's output (stale: rebuild it).
    Generator,
    /// Two mods edit one record and a patch / merge keeps both.
    Kept,
    /// ≥ 2 mods in the cell, no shared record.
    Overlap,
    /// One mod over the base game.
    Single,
}

/// What the map draws under the cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Picture {
    Paper,
    Relief,
    Grid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldSummary {
    /// `"<owner plugin>|<FormID hex>"` (the object id, top byte 00), never the editor id.
    pub key: String,
    pub editor_id: String,
    pub name: Option<String>,
    pub owner: String,
    pub plugins: u32,
    pub cells: u32,
    pub lost_cells: u32,
    pub generator_cells: u32,
    pub picture: Picture,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldList {
    pub worlds: Vec<WorldSummary>,
    pub scanned_at: Option<String>,
    pub ms: u64,
    pub plugins: u32,
    pub plugins_with_world: u32,
    pub unreadable: Vec<String>,
    pub notes: Vec<String>,
}

/// A cell edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    E,
    N,
    W,
    S,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldCell {
    pub x: i32,
    pub y: i32,
    pub cls: LayerMap<Option<WorldCellClass>>,
    pub lost: LayerMap<u32>,
    pub kept: LayerMap<u32>,
    pub plugins: u32,
    /// Only `e` / `n`.
    pub seams: Vec<Side>,
    pub deleted_navmesh: u32,
    pub two_land: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldLossPair {
    pub loser: String,
    pub winner: String,
    pub lost: LayerMap<u32>,
    pub cells: u32,
    pub generator: bool,
    /// Stage C (links): the mods behind the two plugins (`None` = the game's Data), their Nexus
    /// pages (Skyrim SE `meta.ini` ids) and, for a generator winner, the «Автоперегенерация» tool
    /// whose output provides it (`"dyndolod"`, `"xlodgen"`, `"synthesis"`…).
    pub loser_mod: Option<String>,
    pub loser_nexus_mod_id: Option<i64>,
    pub winner_mod: Option<String>,
    pub winner_nexus_mod_id: Option<i64>,
    pub regen_tool: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bounds {
    pub min_x: i32,
    pub max_x: i32,
    pub min_y: i32,
    pub max_y: i32,
}

/// pixel = (ax·X + bx, ay·Y + by) for grid units X, Y.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transform {
    pub ax: f64,
    pub bx: f64,
    pub ay: f64,
    pub by: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldImage {
    pub url: String,
    pub width: u32,
    pub height: u32,
    pub transform: Transform,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldMap {
    pub world: WorldSummary,
    pub cells: Vec<WorldCell>,
    pub bounds: Bounds,
    pub image: Option<WorldImage>,
    pub pairs: Vec<WorldLossPair>,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerCounts {
    pub added: u32,
    pub changed: u32,
    pub wins: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldCellPlugin {
    pub plugin: String,
    #[serde(rename = "mod")]
    pub mod_name: Option<String>,
    pub nexus_mod_id: Option<i64>,
    pub index: String,
    pub is_base: bool,
    pub generator: bool,
    pub counts: LayerMap<LayerCounts>,
    pub lost_edits: u32,
    pub moved_refs: u32,
    pub deleted_refs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldRecordLoser {
    pub plugin: String,
    pub lost: Vec<String>,
    pub generator: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldCellRecord {
    pub form_id: String,
    pub owner: String,
    pub kind: String,
    pub editor_id: Option<String>,
    pub base_name: Option<String>,
    pub winner: String,
    pub losers: Vec<WorldRecordLoser>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldCellPair {
    pub loser: String,
    pub winner: String,
    pub lost: u32,
    pub what: Vec<String>,
    pub generator: bool,
    /// Stage C, as in [`WorldLossPair`].
    pub loser_mod: Option<String>,
    pub loser_nexus_mod_id: Option<i64>,
    pub winner_mod: Option<String>,
    pub winner_nexus_mod_id: Option<i64>,
    pub regen_tool: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldSeam {
    pub side: Side,
    pub units: f64,
    pub neighbour_winner: String,
    pub winner: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldCellDetail {
    pub world: String,
    pub x: i32,
    pub y: i32,
    pub title: String,
    pub plugins: Vec<WorldCellPlugin>,
    /// «Что потеряно»: base-game / Creation Club losers are left out (as on the map).
    pub pairs: Vec<WorldCellPair>,
    /// Records of this cell with a mod's lost edit (= the cell's `lost` summed over layers).
    pub lost_records: u32,
    pub records: Vec<WorldCellRecord>,
    pub records_total: u32,
    /// The scan this panel belongs to (`WorldMap.generation`).
    pub generation: u64,
    pub seams: Vec<WorldSeam>,
}
