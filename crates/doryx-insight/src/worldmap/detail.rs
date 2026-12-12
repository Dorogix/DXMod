//! The panel of one cell (§2.4): the plugins in load order with what each does per layer, «Что
//! потеряно» by (loser, winner) pair with Russian subrecord names, the records (lost first, at most
//! [`MAX_RECORDS`]) and the seams on the cell's four edges.
//!
//! The same sets and units as the map: the plugins are those with data here or moving a
//! reference into / out of here (their mod plugins are the cell's `plugins`), a record with a
//! mod's lost edit counts once (`lostRecords` = the cell's `lost` over layers), base-game /
//! Creation Club losers are left out of the pairs, `lostEdits` and the losers.
//!
//! The winning version of each listed record is re-read by its offset (editor id, the placed
//! object's FormID, the record type); the placed objects' editor ids come from a pass over the
//! owner plugin's object groups (headers only, bodies of the wanted records), kept per scan.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use super::compare::read_record;
use super::model::{
    LayerCounts, LayerMap, Side, WorldCellDetail, WorldCellPair, WorldCellPlugin, WorldCellRecord,
    WorldRecordLoser, WorldSeam,
};
use super::names::subrecord_names;
use super::walk::{F_COMPRESSED, Kind, ROW_DELETED, inflate, le32, subrecords, zstring};
use super::{Fate, Links, Scan, load_order_form_id};

/// Records listed per cell.
pub const MAX_RECORDS: usize = 200;
/// Base object names kept per scan.
const MAX_BASE_NAMES: usize = 50_000;
/// Top groups that can hold the base objects of placed references.
const OBJECT_GROUPS: &[&[u8; 4]] = &[
    b"ACTI", b"ADDN", b"ALCH", b"AMMO", b"APPA", b"ARMO", b"ARTO", b"BOOK", b"BNDS", b"CONT",
    b"DOOR", b"EXPL", b"FLOR", b"FURN", b"GRAS", b"HAZD", b"IDLM", b"INGR", b"KEYM", b"LIGH",
    b"LVLC", b"LVLI", b"LVLN", b"MISC", b"MSTT", b"NPC_", b"PROJ", b"SCRL", b"SLGM", b"SOUN",
    b"SPEL", b"STAT", b"TACT", b"TREE", b"TXST", b"WEAP", b"MOVS",
];

struct Listed {
    group: usize,
    lost: usize,
    kept: bool,
    kind: Kind,
    key: u64,
}

impl Scan {
    fn name(&self, p: u16) -> String {
        self.plugins[usize::from(p)].name.clone()
    }

    /// The panel of cell (`x`, `y`) of world `key`; `links` gives the plugins' Nexus mod ids and
    /// the tools of generator winners.
    /// Errors (Russian) for an unknown world or a cell without mod data.
    pub fn cell_detail(
        &self,
        key: &str,
        x: i32,
        y: i32,
        links: &Links,
    ) -> Result<WorldCellDetail, String> {
        let w = self
            .world_by_key(key)
            .ok_or_else(|| "Такого мира в сборке нет — обновите карту.".to_owned())?;
        let (Ok(cx), Ok(cy)) = (i16::try_from(x), i16::try_from(y)) else {
            return Err("В этой ячейке нет данных модов.".to_owned());
        };
        let cell = w
            .cells
            .get(&(cx, cy))
            .ok_or_else(|| "В этой ячейке нет данных модов.".to_owned())?;
        // Plugins and what they do here.
        #[derive(Default)]
        struct Per {
            counts: [LayerCounts; 4],
            lost: u32,
            moved: u32,
            deleted: u32,
        }
        let mut per: HashMap<u16, Per> = HashMap::new();
        // (loser, winner) → (lost records, lost subrecord types, kind).
        type Pair = (u32, Vec<[u8; 4]>, Kind);
        let mut pairs: HashMap<(u16, u16), Pair> = HashMap::new();
        let mut listed: Vec<Listed> = Vec::with_capacity(cell.groups.len());
        for &g in &cell.groups {
            let g = g as usize;
            let r = self.group(g);
            let win = r.end - 1;
            let we = self.entries[win];
            let owner = (we.key >> 32) as u16;
            let kind = self.row(&we).kind;
            let layer = kind.layer() as usize;
            let owner_grid = r
                .clone()
                .find(|&i| self.entries[i].plugin == owner)
                .map(|i| {
                    let row = self.row(&self.entries[i]);
                    (row.x, row.y)
                });
            // Mod losers of the record (anywhere: it belongs to this cell), as the map counts them;
            // base-game / Creation Club losers are left out, as on the map.
            let mut lost = 0usize;
            let mut kept = false;
            for i in r.clone() {
                let e = self.entries[i];
                let row = self.row(&e);
                let base = self.plugins[usize::from(e.plugin)].is_base;
                let mod_lost = self.fates[i] == Fate::Lost && !base;
                lost += usize::from(mod_lost);
                kept |= matches!(self.fates[i], Fate::Known | Fate::Merged) && !base;
                // «Что потеряно» counts the same losers as `lostRecords` (review: a loser whose version
                // stays in the old cell of a reference the winner moved here was missing from the pairs).
                if mod_lost {
                    let pair = pairs
                        .entry((e.plugin, we.plugin))
                        .or_insert((0, Vec::new(), kind));
                    pair.0 += 1;
                    for ty in self
                        .lost_subs
                        .get(&(i as u32))
                        .into_iter()
                        .flat_map(|t| t.iter())
                    {
                        if !pair.1.contains(ty) {
                            pair.1.push(*ty);
                        }
                    }
                }
                // The plugins of the cell: data here, or a reference moved into / out of here.
                let here = (row.x, row.y) == (cx, cy);
                let moved = kind.is_ref()
                    && e.plugin != owner
                    && owner_grid
                        .is_some_and(|og| og != (row.x, row.y) && (here || og == (cx, cy)));
                if !here && !moved {
                    continue;
                }
                let p = per.entry(e.plugin).or_default();
                if here {
                    let c = &mut p.counts[layer];
                    if e.plugin == owner {
                        c.added += 1;
                    } else {
                        c.changed += 1;
                    }
                    c.wins += u32::from(i == win);
                    p.deleted += u32::from(kind.is_ref() && row.flags & ROW_DELETED != 0);
                }
                p.moved += u32::from(moved);
                p.lost += u32::from(mod_lost);
            }
            listed.push(Listed {
                group: g,
                lost,
                kept,
                kind,
                key: we.key,
            });
        }
        let mut plugins: Vec<(u16, Per)> = per.into_iter().collect();
        plugins.sort_by_key(|p| p.0);
        let plugins: Vec<WorldCellPlugin> = plugins
            .into_iter()
            .map(|(p, x)| {
                let pi = &self.plugins[usize::from(p)];
                WorldCellPlugin {
                    plugin: pi.name.clone(),
                    mod_name: pi.mod_name.clone(),
                    nexus_mod_id: (links.nexus)(pi),
                    index: pi.index.clone(),
                    is_base: pi.is_base,
                    generator: pi.generator,
                    counts: LayerMap::from_array(x.counts),
                    lost_edits: x.lost,
                    moved_refs: x.moved,
                    deleted_refs: x.deleted,
                }
            })
            .collect();
        let mut pairs: Vec<WorldCellPair> = pairs
            .into_iter()
            .map(|((l, wn), (n, types, kind))| {
                let (lp, wp) = (
                    &self.plugins[usize::from(l)],
                    &self.plugins[usize::from(wn)],
                );
                let ((loser_mod, loser_nexus_mod_id), (winner_mod, winner_nexus_mod_id)) =
                    (links.mod_of(lp), links.mod_of(wp));
                WorldCellPair {
                    loser: self.name(l),
                    winner: self.name(wn),
                    lost: n,
                    what: subrecord_names(kind, &types),
                    generator: wp.generator,
                    loser_mod,
                    loser_nexus_mod_id,
                    winner_mod,
                    winner_nexus_mod_id,
                    regen_tool: links.tool_of(wp),
                }
            })
            .collect();
        pairs.sort_by(|a, b| {
            b.lost
                .cmp(&a.lost)
                .then_with(|| a.loser.cmp(&b.loser))
                .then_with(|| a.winner.cmp(&b.winner))
        });
        // Records: lost first, then kept, then by kind and key.
        listed.sort_by(|a, b| {
            b.lost
                .cmp(&a.lost)
                .then(b.kept.cmp(&a.kept))
                .then(a.kind.cmp(&b.kind))
                .then(a.key.cmp(&b.key))
        });
        let total = listed.len();
        let lost_records = listed.iter().filter(|l| l.lost > 0).count();
        listed.truncate(MAX_RECORDS);
        let records = self.records(&listed);
        // Seams on the four edges.
        let mut seams: Vec<WorldSeam> = Vec::new();
        let name = |p: u16| self.name(p);
        for (slot, side) in [(0usize, Side::E), (1, Side::N)] {
            if let Some(s) = cell.seams[slot] {
                seams.push(WorldSeam {
                    side,
                    units: f64::from(s.units.round()),
                    neighbour_winner: name(s.neighbour),
                    winner: name(s.winner),
                });
            }
        }
        for (dx, dy, slot, side) in [(-1i16, 0i16, 0usize, Side::W), (0, -1, 1, Side::S)] {
            let (Some(nx), Some(ny)) = (cx.checked_add(dx), cy.checked_add(dy)) else {
                continue;
            };
            if let Some(s) = w.cells.get(&(nx, ny)).and_then(|c| c.seams[slot]) {
                seams.push(WorldSeam {
                    side,
                    units: f64::from(s.units.round()),
                    neighbour_winner: name(s.winner),
                    winner: name(s.neighbour),
                });
            }
        }
        Ok(WorldCellDetail {
            world: w.key_text.clone(),
            x,
            y,
            title: format!("{} ({x}, {y})", self.world_title(w)),
            plugins,
            pairs,
            lost_records: lost_records as u32,
            records,
            records_total: total as u32,
            generation: self.generation,
            seams,
        })
    }

    /// The listed records: the winners re-read (editor id, type, placed object).
    fn records(&self, listed: &[Listed]) -> Vec<WorldCellRecord> {
        struct Read {
            ty: [u8; 4],
            edid: Option<String>,
            base: Option<u64>,
        }
        // Re-read the winners, per plugin in file order.
        let mut by_plugin: HashMap<u16, Vec<(u64, usize)>> = HashMap::new();
        for (n, l) in listed.iter().enumerate() {
            let we = self.entries[self.group(l.group).end - 1];
            by_plugin
                .entry(we.plugin)
                .or_default()
                .push((self.row(&we).offset, n));
        }
        let mut read: Vec<Option<Read>> = (0..listed.len()).map(|_| None).collect();
        for (p, mut items) in by_plugin {
            items.sort_unstable();
            let Ok(mut f) = File::open(&self.plugins[usize::from(p)].path) else {
                continue;
            };
            for (offset, n) in items {
                let Some((ty, _, _, body)) = read_record(&mut f, offset) else {
                    continue;
                };
                let mut r = Read {
                    ty,
                    edid: None,
                    base: None,
                };
                for (st, d) in subrecords(&body) {
                    match &st {
                        b"EDID" => r.edid = Some(zstring(d)).filter(|s| !s.is_empty()),
                        b"NAME" if listed[n].kind.is_ref() => {
                            r.base = le32(d, 0).and_then(|f| self.resolve(p, f))
                        }
                        _ => {}
                    }
                }
                read[n] = Some(r);
            }
        }
        let bases: Vec<u64> = read.iter().flatten().filter_map(|r| r.base).collect();
        let base_names = self.base_object_names(&bases);
        listed
            .iter()
            .zip(read)
            .map(|(l, r)| {
                let range = self.group(l.group);
                let win = range.end - 1;
                let we = self.entries[win];
                let owner = (we.key >> 32) as u16;
                let generator = self.plugins[usize::from(we.plugin)].generator;
                let losers = range
                    .filter(|&i| {
                        self.fates[i] == Fate::Lost
                            && !self.plugins[usize::from(self.entries[i].plugin)].is_base
                    })
                    .map(|i| WorldRecordLoser {
                        plugin: self.name(self.entries[i].plugin),
                        lost: self
                            .lost_subs
                            .get(&(i as u32))
                            .map(|t| subrecord_names(l.kind, t))
                            .unwrap_or_default(),
                        generator,
                    })
                    .collect();
                let kind = r.as_ref().map_or_else(
                    || match l.kind {
                        Kind::Cell => "CELL".to_owned(),
                        Kind::Land => "LAND".to_owned(),
                        Kind::Navm => "NAVM".to_owned(),
                        _ => "REFR".to_owned(),
                    },
                    |r| String::from_utf8_lossy(&r.ty).into_owned(),
                );
                WorldCellRecord {
                    form_id: load_order_form_id(
                        &self.plugins[usize::from(owner)].index,
                        (we.key & 0x00FF_FFFF) as u32,
                    ),
                    owner: self.name(owner),
                    kind,
                    editor_id: r.as_ref().and_then(|r| r.edid.clone()),
                    base_name: r
                        .as_ref()
                        .and_then(|r| r.base)
                        .and_then(|b| base_names.get(&b).cloned().flatten()),
                    winner: self.name(we.plugin),
                    losers,
                }
            })
            .collect()
    }

    /// Names (`FULL` text, else editor id) of base objects by load-order key, looked up in their
    /// owner plugins and kept per scan.
    fn base_object_names(&self, keys: &[u64]) -> HashMap<u64, Option<String>> {
        let mut out: HashMap<u64, Option<String>> = HashMap::new();
        let mut want: HashMap<u16, HashSet<u32>> = HashMap::new();
        {
            let cache = self.base_names.lock().unwrap_or_else(|e| e.into_inner());
            for &k in keys {
                match cache.get(&k) {
                    Some(v) => {
                        out.insert(k, v.clone());
                    }
                    None => {
                        want.entry((k >> 32) as u16)
                            .or_default()
                            .insert((k & 0x00FF_FFFF) as u32);
                    }
                }
            }
        }
        for (owner, ids) in want {
            let own = self
                .walk(owner)
                .filter(|w| w.ok)
                .map(|w| (w.masters.len(), w.localized));
            let found = object_names(&self.plugins[usize::from(owner)].path, own, &ids);
            for id in ids {
                out.insert(
                    (u64::from(owner) << 32) | u64::from(id),
                    found.get(&id).cloned(),
                );
            }
        }
        let mut cache = self.base_names.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() + out.len() > MAX_BASE_NAMES {
            cache.clear();
        }
        cache.extend(out.iter().map(|(k, v)| (*k, v.clone())));
        out
    }
}

/// Editor ids / names of the records a plugin defines itself (object ids `ids`), from its object
/// groups. `own` = (number of masters, localized) when known (else read from the header).
fn object_names(
    path: &Path,
    own: Option<(usize, bool)>,
    ids: &HashSet<u32>,
) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    let Ok(f) = File::open(path) else { return out };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut r = BufReader::with_capacity(256 << 10, f);
    let mut head = [0u8; 24];
    if r.read_exact(&mut head).is_err() || &head[0..4] != b"TES4" {
        return out;
    }
    let hsize = u64::from(le32(&head, 4).unwrap_or(0));
    let hflags = le32(&head, 8).unwrap_or(0);
    if hsize > super::walk::MAX_RECORD || 24 + hsize > len {
        return out;
    }
    let mut hbody = vec![0u8; hsize as usize];
    if r.read_exact(&mut hbody).is_err() {
        return out;
    }
    let (nmasters, localized) = own.unwrap_or_else(|| {
        (
            subrecords(&hbody).filter(|(t, _)| t == b"MAST").count(),
            hflags & 0x80 != 0,
        )
    });
    let top = (nmasters.min(0xFF) as u32) << 24;
    let mut pos = 24 + hsize;
    while pos + 24 <= len && out.len() < ids.len() {
        if r.read_exact(&mut head).is_err() || &head[0..4] != b"GRUP" {
            break;
        }
        let gsize = u64::from(le32(&head, 4).unwrap_or(0));
        if gsize < 24 || pos + gsize > len {
            break;
        }
        let wanted_group =
            le32(&head, 12) == Some(0) && OBJECT_GROUPS.iter().any(|g| head[8..12] == g[..]);
        if !wanted_group {
            if r.seek_relative((gsize - 24) as i64).is_err() {
                break;
            }
            pos += gsize;
            continue;
        }
        let end = pos + gsize;
        let mut at = pos + 24;
        while at + 24 <= end {
            if r.read_exact(&mut head).is_err() {
                return out;
            }
            let size = u64::from(le32(&head, 4).unwrap_or(0));
            if &head[0..4] == b"GRUP" {
                at += 24;
                continue;
            }
            let form = le32(&head, 12).unwrap_or(0);
            let flags = le32(&head, 8).unwrap_or(0);
            if at + 24 + size > end {
                return out;
            }
            if form & 0xFF00_0000 == top
                && ids.contains(&(form & 0x00FF_FFFF))
                && size <= super::walk::MAX_RECORD
            {
                let mut buf = vec![0u8; size as usize];
                if r.read_exact(&mut buf).is_err() {
                    return out;
                }
                let body = if flags & F_COMPRESSED != 0 {
                    inflate(&buf).unwrap_or_default()
                } else {
                    buf
                };
                let mut edid = None;
                let mut full = None;
                for (st, d) in subrecords(&body) {
                    match &st {
                        b"EDID" => edid = Some(zstring(d)).filter(|s| !s.is_empty()),
                        b"FULL" if !localized => {
                            full = Some(zstring(d)).filter(|s| !s.trim().is_empty())
                        }
                        _ => {}
                    }
                }
                if let Some(n) = full.or(edid) {
                    out.insert(form & 0x00FF_FFFF, n);
                }
            } else if r.seek_relative(size as i64).is_err() {
                return out;
            }
            at += 24 + size;
        }
        if at != end {
            break;
        }
        pos = end;
    }
    out
}
