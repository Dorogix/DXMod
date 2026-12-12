//! Per world and cell (§1.3 «Cells by class», §2.1, §2.2 #5–6): the record groups of every cell,
//! the class per layer (lost > generator > kept > overlap > single), lost / kept counts, plugins,
//! the markers (seams, deleted navmeshes, two `LAND`), the top loss pairs; then the world list and
//! one world's map in the contract's shapes.
//!
//! A record belongs to every cell one of its versions lies in: a reference a mod moves into
//! another cell is shown in both, and the mover counts among the plugins of both cells (the
//! owner's and its own). A record counts as lost when a non-base plugin's version is
//! lost; it is a «generator» loss when the winner is a generator output. Kept: a non-base version
//! is known to the winner or merged into it (and nothing is lost).
//!
//! Seams (§1.4): the winners' edges of neighbouring `LAND` must meet. A seam is shown when it is
//! over 16 units, both cells have base landscape (not mod-only land, whose seams are the author's
//! own) and the base state had none there.

use std::collections::{HashMap, HashSet};

use super::model::{
    Bounds, LayerMap, Picture, WorldCell, WorldImage, WorldLossPair, WorldMap, WorldSummary,
};
use super::walk::{EAST, Kind, NORTH, ROW_DELETED, SOUTH, WEST};
use super::{CellAgg, Fate, FullName, Links, PairAgg, Scan, Seam, World};

/// Seams over this many game units are shown.
pub const SEAM_UNITS: f32 = 16.0;
/// Loss pairs kept per world.
pub const TOP_PAIRS: usize = 20;

type PairBuild = ([u32; 4], HashSet<(i16, i16)>);

#[derive(Default)]
struct Building {
    cells: HashMap<(i16, i16), CellAgg>,
    bounds: Option<[i16; 4]>,
    plugins: Vec<u16>,
    /// (loser, winner) → (lost records per layer, cells).
    pairs: HashMap<(u16, u16), PairBuild>,
    /// Grid → (winner entry, latest base entry).
    land: HashMap<(i16, i16), (u32, Option<u32>)>,
    water: HashMap<(i16, i16), u32>,
}

fn grow(b: &mut Option<[i16; 4]>, x: i16, y: i16) {
    match b {
        Some(v) => {
            v[0] = v[0].min(x);
            v[1] = v[1].max(x);
            v[2] = v[2].min(y);
            v[3] = v[3].max(y);
        }
        None => *b = Some([x, x, y, y]),
    }
}

impl Scan {
    /// The world key of an entry's row.
    pub(crate) fn world_of(&self, e: &super::Entry) -> Option<u64> {
        let w = self.walk(e.plugin)?;
        let r = &w.rows[e.row as usize];
        let form = *w.world_forms.get(usize::from(r.world))?;
        self.resolve(e.plugin, form)
    }

    fn base(&self, p: u16) -> bool {
        self.plugins[usize::from(p)].is_base
    }

    /// Builds the worlds (called once by [`Scan::build`]).
    pub(crate) fn aggregate(&mut self) {
        let mut b: HashMap<u64, Building> = HashMap::new();
        for g in 0..self.groups() {
            let r = self.group(g);
            let win = r.end - 1;
            let we = self.entries[win];
            let Some(wk) = self.world_of(&we) else {
                continue;
            };
            let kind = self.row(&we).kind;
            let layer = kind.layer() as usize;
            let generator = self.plugins[usize::from(we.plugin)].generator;
            let (mut lost_mod, mut kept, mut deleted_navm) = (false, false, false);
            let mut grids: Vec<(i16, i16)> = Vec::with_capacity(2);
            for i in r.clone() {
                let e = self.entries[i];
                let row = self.row(&e);
                if !grids.contains(&(row.x, row.y)) {
                    grids.push((row.x, row.y));
                }
                if !self.base(e.plugin) {
                    match self.fates[i] {
                        Fate::Lost => lost_mod = true,
                        Fate::Known | Fate::Merged => kept = true,
                        _ => {}
                    }
                    deleted_navm |= kind == Kind::Navm && row.flags & ROW_DELETED != 0;
                }
            }
            let wb = b.entry(wk).or_default();
            for &gr in &grids {
                let c = wb.cells.entry(gr).or_default();
                c.groups.push(g as u32);
                if lost_mod {
                    if generator {
                        c.lost_gen[layer] += 1;
                    } else {
                        c.lost[layer] += 1;
                    }
                } else if kept {
                    c.kept[layer] += 1;
                }
                c.lands += u32::from(kind == Kind::Land);
                c.deleted_navm += u32::from(deleted_navm);
            }
            // A reference moved away from its owner's cell: the mover is in both cells.
            let owner = (we.key >> 32) as u16;
            let owner_grid = r
                .clone()
                .find(|&i| self.entries[i].plugin == owner)
                .map(|i| {
                    let row = self.row(&self.entries[i]);
                    (row.x, row.y)
                });
            for i in r.clone() {
                let e = self.entries[i];
                let row = self.row(&e);
                grow(&mut wb.bounds, row.x, row.y);
                if !self.base(e.plugin) {
                    wb.cells.entry((row.x, row.y)).or_default().layer_plugins[layer].push(e.plugin);
                    wb.plugins.push(e.plugin);
                    if kind.is_ref()
                        && e.plugin != owner
                        && let Some(og) = owner_grid.filter(|&og| og != (row.x, row.y))
                    {
                        wb.cells.entry(og).or_default().layer_plugins[layer].push(e.plugin);
                    }
                }
                if self.fates[i] == Fate::Lost && !self.base(e.plugin) {
                    let p = wb.pairs.entry((e.plugin, we.plugin)).or_default();
                    p.0[layer] += 1;
                    p.1.extend(grids.iter().copied());
                }
            }
            let wrow = self.row(&we);
            match kind {
                Kind::Land => {
                    let base = r
                        .clone()
                        .rev()
                        .find(|&i| self.base(self.entries[i].plugin))
                        .map(|i| i as u32);
                    wb.land.insert((wrow.x, wrow.y), (win as u32, base));
                }
                Kind::Cell => {
                    wb.water.insert((wrow.x, wrow.y), win as u32);
                }
                _ => {}
            }
        }
        // World records: the latest version's data (default heights).
        // The name: the latest `FULL`; when that is plain text over a localized one (a mod's
        // English copy of Skyrim's world), the latest strings id too.
        let mut info: HashMap<u64, super::walk::WorldRec> = HashMap::new();
        let mut edids: HashMap<u64, String> = HashMap::new();
        let mut fulls: HashMap<u64, (u16, FullName)> = HashMap::new();
        let mut ids: HashMap<u64, (u16, u32)> = HashMap::new();
        for (p, w) in self.walks.iter().enumerate() {
            let Some(w) = w else { continue };
            for rec in &w.worlds {
                if let Some(k) = self.resolve(p as u16, rec.form) {
                    if !rec.edid.is_empty() {
                        edids.insert(k, rec.edid.clone());
                    }
                    if let Some(f) = &rec.full {
                        fulls.insert(k, (p as u16, f.clone()));
                        if let FullName::Id(id) = f
                            && *id != 0
                        {
                            ids.insert(k, (p as u16, *id));
                        }
                    }
                    info.insert(k, rec.clone());
                }
            }
        }
        let mut worlds: Vec<World> = Vec::new();
        for (wk, mut wb) in b {
            self.seams(&mut wb);
            let owner = (wk >> 32) as u16;
            let mut world = World {
                key: wk,
                key_text: format!(
                    "{}|{:08X}",
                    self.plugins[usize::from(owner)].name,
                    wk & 0x00FF_FFFF
                ),
                edid: edids.get(&wk).cloned().unwrap_or_default(),
                owner,
                bounds: wb.bounds,
                ..World::default()
            };
            if let Some(rec) = info.remove(&wk) {
                world.default_land = rec.default_land;
                world.default_water = rec.default_water;
            }
            world.full = fulls.remove(&wk);
            if let Some((_, FullName::Text(t))) = &world.full {
                world.name = Some(t.clone());
                world.full_fallback = ids.remove(&wk);
            }
            if world.edid.is_empty() {
                world.edid = world.key_text.clone();
            }
            wb.plugins.sort_unstable();
            wb.plugins.dedup();
            world.plugins = wb.plugins.len() as u32;
            for c in wb.cells.values_mut() {
                for v in &mut c.layer_plugins {
                    v.sort_unstable();
                    v.dedup();
                }
            }
            wb.cells
                .retain(|_, c| c.touched() || c.seams.iter().any(Option::is_some));
            for c in wb.cells.values() {
                if !c.touched() {
                    continue;
                }
                world.touched_cells += 1;
                if c.lost.iter().any(|&n| n > 0) {
                    world.lost_cells += 1;
                } else if c.lost_gen.iter().any(|&n| n > 0) {
                    world.generator_cells += 1;
                }
            }
            world.cells = wb.cells;
            let mut pairs: Vec<PairAgg> = wb
                .pairs
                .into_iter()
                .map(|((loser, winner), (lost, cells))| PairAgg {
                    loser,
                    winner,
                    lost,
                    cells: cells.len() as u32,
                })
                .collect();
            pairs.sort_by(|a, b| {
                b.lost
                    .iter()
                    .sum::<u32>()
                    .cmp(&a.lost.iter().sum::<u32>())
                    .then(a.loser.cmp(&b.loser))
                    .then(a.winner.cmp(&b.winner))
            });
            pairs.truncate(TOP_PAIRS);
            world.pairs = pairs;
            let mut land: Vec<_> = wb.land.into_iter().map(|(g, (w, _))| (g, w)).collect();
            land.sort_unstable();
            world.land = land;
            let mut water: Vec<_> = wb.water.into_iter().collect();
            water.sort_unstable();
            world.water = water;
            if world.touched_cells > 0 {
                worlds.push(world);
            }
        }
        let tamriel = self
            .plugins
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case("Skyrim.esm"))
            .map(|i| ((i as u64) << 32) | 0x3C);
        let first = |w: &World| {
            Some(w.key) == tamriel
                || (w.edid.eq_ignore_ascii_case("Tamriel")
                    && self.plugins[usize::from(w.owner)].is_base)
        };
        worlds.sort_by(|a, b| {
            first(b)
                .cmp(&first(a))
                .then(b.lost_cells.cmp(&a.lost_cells))
                .then(b.touched_cells.cmp(&a.touched_cells))
                .then(a.edid.to_lowercase().cmp(&b.edid.to_lowercase()))
                .then(a.key.cmp(&b.key))
        });
        self.worlds = worlds;
    }

    /// New seams of one world into its cells.
    fn seams(&self, wb: &mut Building) {
        let edges = |e: u32| {
            let en = self.entries[e as usize];
            self.walk(en.plugin)?.edges_of(en.row)
        };
        let mut found: Vec<((i16, i16), usize, Seam)> = Vec::new();
        for (&(x, y), &(w, base)) in &wb.land {
            let Some(here) = edges(w) else { continue };
            for (dx, dy, side, other, slot) in
                [(1i16, 0i16, EAST, WEST, 0usize), (0, 1, NORTH, SOUTH, 1)]
            {
                let (Some(nx), Some(ny)) = (x.checked_add(dx), y.checked_add(dy)) else {
                    continue;
                };
                let Some(&(nw, nbase)) = wb.land.get(&(nx, ny)) else {
                    continue;
                };
                let Some(there) = edges(nw) else { continue };
                let d = here.max_diff(side, there, other);
                if d <= SEAM_UNITS {
                    continue;
                }
                // Mod-only land on either side: the author's own seam.
                let (Some(b1), Some(b2)) = (base.and_then(edges), nbase.and_then(edges)) else {
                    continue;
                };
                if b1.max_diff(side, b2, other) > SEAM_UNITS {
                    continue;
                }
                let seam = Seam {
                    units: d,
                    winner: self.entries[w as usize].plugin,
                    neighbour: self.entries[nw as usize].plugin,
                };
                found.push(((x, y), slot, seam));
            }
        }
        for (g, slot, seam) in found {
            wb.cells.entry(g).or_default().seams[slot] = Some(seam);
        }
    }

    /// The world list (stage A pictures: `picture(key)` decides).
    pub fn summaries(&self, picture: &dyn Fn(&str) -> Picture) -> Vec<WorldSummary> {
        self.worlds
            .iter()
            .map(|w| self.summary(w, picture(&w.key_text)))
            .collect()
    }

    pub(crate) fn summary(&self, w: &World, picture: Picture) -> WorldSummary {
        WorldSummary {
            key: w.key_text.clone(),
            editor_id: w.edid.clone(),
            name: self.world_name(w),
            owner: self.plugins[usize::from(w.owner)].name.clone(),
            plugins: w.plugins,
            cells: w.touched_cells,
            lost_cells: w.lost_cells,
            generator_cells: w.generator_cells,
            picture,
        }
    }

    /// One world's map; `None` for an unknown key.
    pub fn world_map(
        &self,
        key: &str,
        picture: Picture,
        image: Option<WorldImage>,
        links: &Links,
    ) -> Option<WorldMap> {
        let w = self.world_by_key(key)?;
        let mut cells: Vec<WorldCell> = w
            .cells
            .iter()
            .map(|(&(x, y), c)| WorldCell {
                x: i32::from(x),
                y: i32::from(y),
                cls: LayerMap::from_array([c.class(0), c.class(1), c.class(2), c.class(3)]),
                lost: LayerMap::from_array(std::array::from_fn(|l| c.lost[l] + c.lost_gen[l])),
                kept: LayerMap::from_array(c.kept),
                plugins: c.plugins().len() as u32,
                seams: [(0, super::model::Side::E), (1, super::model::Side::N)]
                    .into_iter()
                    .filter(|(i, _)| c.seams[*i].is_some())
                    .map(|(_, s)| s)
                    .collect(),
                deleted_navmesh: c.deleted_navm,
                two_land: c.lands >= 2,
            })
            .collect();
        cells.sort_by_key(|c| (c.y, c.x));
        let name = |p: u16| self.plugins[usize::from(p)].name.clone();
        let b = w.bounds.unwrap_or([0; 4]);
        Some(WorldMap {
            world: self.summary(
                w,
                if image.is_some() {
                    picture
                } else {
                    Picture::Grid
                },
            ),
            cells,
            bounds: Bounds {
                min_x: i32::from(b[0]),
                max_x: i32::from(b[1]),
                min_y: i32::from(b[2]),
                max_y: i32::from(b[3]),
            },
            image,
            pairs: w
                .pairs
                .iter()
                .map(|p| {
                    let (lp, wp) = (
                        &self.plugins[usize::from(p.loser)],
                        &self.plugins[usize::from(p.winner)],
                    );
                    let ((loser_mod, loser_nexus_mod_id), (winner_mod, winner_nexus_mod_id)) =
                        (links.mod_of(lp), links.mod_of(wp));
                    WorldLossPair {
                        loser: name(p.loser),
                        winner: name(p.winner),
                        lost: LayerMap::from_array(p.lost),
                        cells: p.cells,
                        generator: wp.generator,
                        loser_mod,
                        loser_nexus_mod_id,
                        winner_mod,
                        winner_nexus_mod_id,
                        regen_tool: links.tool_of(wp),
                    }
                })
                .collect(),
            generation: self.generation,
        })
    }

    /// The world has winning landscape to draw a relief from.
    pub fn has_land(&self, key: &str) -> bool {
        self.world_by_key(key).is_some_and(|w| !w.land.is_empty())
    }

    /// Per world: (key, editor id, cells by worst class [lost, generator, kept, overlap, single],
    /// new seams [one winner, two winners]) — census.
    pub fn class_counts(&self) -> Vec<(String, String, [u32; 5], [u32; 2])> {
        use super::model::WorldCellClass as C;
        self.worlds
            .iter()
            .map(|w| {
                let mut c = [0u32; 5];
                for cell in w.cells.values().filter(|c| c.touched()) {
                    if let Some(k) = cell.worst() {
                        c[match k {
                            C::Lost => 0,
                            C::Generator => 1,
                            C::Kept => 2,
                            C::Overlap => 3,
                            C::Single => 4,
                        }] += 1;
                    }
                }
                let seams = w
                    .cells
                    .values()
                    .flat_map(|c| c.seams.iter().flatten())
                    .fold([0u32; 2], |mut a, s| {
                        a[usize::from(s.winner != s.neighbour)] += 1;
                        a
                    });
                (w.key_text.clone(), w.edid.clone(), c, seams)
            })
            .collect()
    }
}
