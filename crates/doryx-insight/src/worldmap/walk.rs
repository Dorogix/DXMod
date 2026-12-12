//! The streaming walk of one plugin's `WRLD` groups (`docs\notes\conflict-map-design.md` §2.2 #1).
//!
//! One record at a time through a buffered reader: every top group but `WRLD` is passed by a
//! seek, so plugins of any size are read (`Skyrim.esm` is 238 MiB; its `WRLD` group 168 MiB).
//! Per record it keeps a compact [`Row`]: the file-local FormID, the kind, deleted / disabled,
//! the world, the exterior grid, a hash of the noise-masked inflated body and the file offset
//! (for the compare and the cell panel, which re-read single records). `LAND` keeps its four edges
//! ([`Edges`]) for the seams. Untrusted input: sizes are checked against the enclosing group,
//! records are read and inflated with caps, nesting is bounded; a damaged plugin gives what was
//! read with `complete = false`, never a panic.
//!
//! How a record gets its grid (§1.2): an exterior `CELL` from `XCLC`; `LAND`, `NAVM` and
//! temporary references from their parent cell (the `CELL` written just before its children
//! group); references of the world's persistent cell (a `CELL` right under the World Children
//! group) from their `DATA` position. Rows without a grid are not kept: they cannot be drawn.

use std::collections::HashMap;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

/// The biggest record body read (stored bytes).
pub const MAX_RECORD: u64 = 64 << 20;
/// The biggest inflated record body.
pub const MAX_INFLATED: usize = 64 << 20;
/// Rows kept per plugin (`Skyrim.esm` has ≈ 0.9 M world records).
pub const MAX_ROWS: usize = 8 << 20;
/// Bytes inflated per plugin before the walk stops (`Skyrim.esm` inflates ≈ 0.4 GiB).
pub const MAX_INFLATED_TOTAL: u64 = 4 << 30;
/// Group nesting depth accepted.
const MAX_DEPTH: usize = 32;
/// Game units per cell side.
pub const CELL_UNITS: f32 = 4096.0;
/// Bytes of `VHGT` used: offset (f32) + 33×33 deltas.
pub const VHGT_LEN: usize = 4 + 33 * 33;

pub(crate) const F_DELETED: u32 = 0x20;
pub(crate) const F_DISABLED: u32 = 0x800;
pub(crate) const F_COMPRESSED: u32 = 0x0004_0000;
const F_LOCALIZED: u32 = 0x80;

/// [`Row::flags`]: the record is deleted (header flag 0x20).
pub const ROW_DELETED: u8 = 1;
/// [`Row::flags`]: the record is initially disabled (header flag 0x800).
pub const ROW_DISABLED: u8 = 2;

/// What a world record is. Persistent cells are not kept (they have no grid).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Kind {
    /// An exterior `CELL`.
    Cell = 0,
    Land = 1,
    Navm = 2,
    /// A reference of the world's persistent cell.
    PersistentRef = 3,
    /// A reference of an exterior cell.
    TemporaryRef = 4,
}

impl Kind {
    pub fn from_u8(v: u8) -> Option<Kind> {
        Some(match v {
            0 => Kind::Cell,
            1 => Kind::Land,
            2 => Kind::Navm,
            3 => Kind::PersistentRef,
            4 => Kind::TemporaryRef,
            _ => return None,
        })
    }

    /// The map layer the record belongs to.
    pub fn layer(self) -> Layer {
        match self {
            Kind::Cell => Layer::Cell,
            Kind::Land => Layer::Land,
            Kind::Navm => Layer::Navmesh,
            Kind::PersistentRef | Kind::TemporaryRef => Layer::Objects,
        }
    }

    pub fn is_ref(self) -> bool {
        matches!(self, Kind::PersistentRef | Kind::TemporaryRef)
    }
}

/// The map layers, in the contract's order (`WorldLayer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Layer {
    Land = 0,
    Navmesh = 1,
    Objects = 2,
    Cell = 3,
}

impl Layer {
    pub const ALL: [Layer; 4] = [Layer::Land, Layer::Navmesh, Layer::Objects, Layer::Cell];
}

/// One world record of one plugin (≈ 28 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    /// File-local FormID (the top byte indexes the plugin's masters).
    pub form: u32,
    /// Index into [`PluginWalk::world_forms`].
    pub world: u16,
    pub kind: Kind,
    /// [`ROW_DELETED`] | [`ROW_DISABLED`].
    pub flags: u8,
    /// Exterior grid.
    pub x: i16,
    pub y: i16,
    /// Hash of the inflated body (noise masked) and the header flags.
    pub hash: u64,
    /// Offset of the record header in the file.
    pub offset: u64,
}

/// The four edges of a `LAND`'s heights: `offset + sums[i]` VHGT units (× 8 = game units).
/// Order: east (column 32, rows 0..33), west (column 0), north (row 32, columns 0..33), south
/// (row 0).
#[derive(Debug, Clone, PartialEq)]
pub struct Edges {
    pub offset: f32,
    pub sums: [i16; 132],
}

/// Edge sides of [`Edges`].
pub const EAST: usize = 0;
pub const WEST: usize = 1;
pub const NORTH: usize = 2;
pub const SOUTH: usize = 3;

impl Edges {
    /// Height `i` (0..33) of edge `side`, VHGT units.
    pub fn at(&self, side: usize, i: usize) -> f32 {
        self.offset + f32::from(self.sums[side * 33 + i])
    }

    /// The largest difference in game units between `side` of `self` and `other_side` of `other`.
    pub fn max_diff(&self, side: usize, other: &Edges, other_side: usize) -> f32 {
        (0..33)
            .map(|i| (self.at(side, i) - other.at(other_side, i)).abs() * 8.0)
            .fold(0.0, f32::max)
    }

    /// From a `VHGT` subrecord (`None` when it is short).
    pub fn from_vhgt(vhgt: &[u8]) -> Option<Edges> {
        let sums = height_sums(vhgt)?;
        let offset = f32::from_le_bytes([vhgt[0], vhgt[1], vhgt[2], vhgt[3]]);
        let mut out = [0i16; 132];
        for i in 0..33 {
            out[EAST * 33 + i] = sums[i * 33 + 32] as i16;
            out[WEST * 33 + i] = sums[i * 33] as i16;
            out[NORTH * 33 + i] = sums[32 * 33 + i] as i16;
            out[SOUTH * 33 + i] = sums[i] as i16;
        }
        Some(Edges { offset, sums: out })
    }
}

/// The 33×33 integer height sums of a `VHGT` (row-major, row 0 = south), without the offset.
pub fn height_sums(vhgt: &[u8]) -> Option<Vec<i32>> {
    if vhgt.len() < VHGT_LEN {
        return None;
    }
    let d = &vhgt[4..VHGT_LEN];
    let mut out = vec![0i32; 33 * 33];
    let mut row = 0i32;
    for r in 0..33 {
        row += i32::from(d[r * 33] as i8);
        let mut h = row;
        out[r * 33] = h;
        for c in 1..33 {
            h += i32::from(d[r * 33 + c] as i8);
            out[r * 33 + c] = h;
        }
    }
    Some(out)
}

/// The full heights of a `VHGT` in VHGT units (× 8 = game units).
pub fn heights(vhgt: &[u8]) -> Option<Vec<f32>> {
    let offset = f32::from_le_bytes(vhgt.get(0..4)?.try_into().ok()?);
    Some(
        height_sums(vhgt)?
            .into_iter()
            .map(|s| offset + s as f32)
            .collect(),
    )
}

/// A world's name (`FULL`): text, or a strings-table id in a localized plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FullName {
    Text(String),
    Id(u32),
}

/// One `WRLD` record of the plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct WorldRec {
    /// File-local FormID.
    pub form: u32,
    pub edid: String,
    pub full: Option<FullName>,
    /// `WNAM`: the parent world (file-local).
    pub parent: Option<u32>,
    /// `DNAM`: default land height and water height (game units).
    pub default_land: Option<f32>,
    pub default_water: Option<f32>,
}

/// What the walk of one plugin found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginWalk {
    /// A TES4 header was read.
    pub ok: bool,
    /// The whole file was walked without a format error or a cap.
    pub complete: bool,
    /// Header flag 0x80: names are strings-table ids.
    pub localized: bool,
    pub masters: Vec<String>,
    /// File-local FormIDs of the worlds the rows belong to (World Children group labels).
    pub world_forms: Vec<u32>,
    pub worlds: Vec<WorldRec>,
    pub rows: Vec<Row>,
    /// Edges of `LAND` rows: (row index, edges), by row index.
    pub edges: Vec<(u32, Edges)>,
    /// Why the walk stopped early (English, for the log).
    pub error: Option<String>,
}

impl PluginWalk {
    /// The edges of row `row` (a `LAND`).
    pub fn edges_of(&self, row: u32) -> Option<&Edges> {
        self.edges
            .binary_search_by_key(&row, |e| e.0)
            .ok()
            .map(|i| &self.edges[i].1)
    }

    /// The plugin has exterior world data (rows) or defines / overrides a world.
    pub fn has_world_data(&self) -> bool {
        !self.rows.is_empty() || !self.worlds.is_empty()
    }
}

pub(crate) fn le32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at.checked_add(4)?)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

pub(crate) fn f32_at(d: &[u8], at: usize) -> Option<f32> {
    le32(d, at).map(f32::from_bits)
}

fn read_full<R: Read>(r: &mut R, buf: &mut [u8]) -> usize {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    n
}

/// Subrecords of a record body: (type, data). `XXXX` sizes are honoured.
pub(crate) fn subrecords(body: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut pos = 0usize;
    let mut big: Option<usize> = None;
    std::iter::from_fn(move || {
        loop {
            if pos + 6 > body.len() {
                return None;
            }
            let ty = [body[pos], body[pos + 1], body[pos + 2], body[pos + 3]];
            let small = u16::from_le_bytes([body[pos + 4], body[pos + 5]]) as usize;
            let size = big.take().unwrap_or(small);
            let start = pos + 6;
            let end = start.saturating_add(size).min(body.len());
            pos = start.saturating_add(size);
            if &ty == b"XXXX" {
                big = le32(body, start).map(|v| v as usize);
                continue;
            }
            return Some((ty, &body[start..end]));
        }
    })
}

/// Inflates a compressed record body (u32 size + zlib), at most [`MAX_INFLATED`] bytes.
pub(crate) fn inflate(body: &[u8]) -> Option<Vec<u8>> {
    let size = le32(body, 0)? as usize;
    if size > MAX_INFLATED {
        return None;
    }
    let mut out = Vec::with_capacity(size);
    flate2::read::ZlibDecoder::new(body.get(4..)?)
        .take(size as u64)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}

/// A fast 64-bit hash (each step is a bijection of the state; splitmix finaliser).
pub(crate) fn hash64(d: &[u8], seed: u64) -> u64 {
    const K: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut h = seed ^ (d.len() as u64).wrapping_mul(K);
    let (words, rem) = d.as_chunks::<8>();
    for c in words {
        h = (h.rotate_left(23) ^ u64::from_le_bytes(*c)).wrapping_mul(K);
    }
    if !rem.is_empty() {
        let mut b = [0u8; 8];
        b[..rem.len()].copy_from_slice(rem);
        h = (h.rotate_left(23) ^ u64::from_le_bytes(b)).wrapping_mul(K);
    }
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^ (h >> 29)
}

/// Zeroes bytes the game never reads (§1.3), in place: the unused high bits of `XCLC` flags (only
/// «hide land quad 1–4», 0x0F, mean something; the rest is leftover memory that differs between
/// the CK and other tools) and the 3 padding bytes after `VHGT`'s heights.
pub(crate) fn mask_noise(ty: &[u8; 4], body: &mut [u8]) {
    if ty != b"CELL" && ty != b"LAND" {
        return;
    }
    let mut pos = 0usize;
    let mut big: Option<usize> = None;
    while pos + 6 <= body.len() {
        let st = [body[pos], body[pos + 1], body[pos + 2], body[pos + 3]];
        let small = u16::from_le_bytes([body[pos + 4], body[pos + 5]]) as usize;
        let size = big.take().unwrap_or(small);
        let start = pos + 6;
        let end = start.saturating_add(size).min(body.len());
        if &st == b"XXXX" {
            big = le32(body, start).map(|v| v as usize);
        } else if &st == b"XCLC" && end - start >= 12 {
            body[start + 8] &= 0x0F;
            body[start + 9..start + 12].fill(0);
        } else if &st == b"VHGT" && end - start >= VHGT_LEN + 3 {
            body[start + VHGT_LEN..start + VHGT_LEN + 3].fill(0);
        }
        pos = start.saturating_add(size);
    }
}

/// A zero-terminated string subrecord.
pub(crate) fn zstring(d: &[u8]) -> String {
    let n = d.iter().position(|&b| b == 0).unwrap_or(d.len());
    crate::ru_radar::text::decode(&d[..n]).into_owned()
}

/// The grid of a position (game units).
pub fn grid_of(x: f32, y: f32) -> Option<(i16, i16)> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let gx = (x / CELL_UNITS).floor();
    let gy = (y / CELL_UNITS).floor();
    let ok = |v: f32| v >= f32::from(i16::MIN) && v <= f32::from(i16::MAX);
    (ok(gx) && ok(gy)).then_some((gx as i16, gy as i16))
}

fn grid_i32(x: i32, y: i32) -> Option<(i16, i16)> {
    Some((i16::try_from(x).ok()?, i16::try_from(y).ok()?))
}

struct Group {
    end: u64,
    gtype: u32,
    label: u32,
}

struct Walker<'a, R> {
    r: &'a mut BufReader<R>,
    out: PluginWalk,
    /// File-local CELL FormID → (grid, persistent cell).
    cells: HashMap<u32, (Option<(i16, i16)>, bool)>,
    worlds: HashMap<u32, u16>,
    buf: Vec<u8>,
    inflated_total: u64,
}

impl<R: Read + Seek> Walker<'_, R> {
    fn world_index(&mut self, form: u32) -> Option<u16> {
        if let Some(&i) = self.worlds.get(&form) {
            return Some(i);
        }
        let i = u16::try_from(self.out.world_forms.len()).ok()?;
        self.out.world_forms.push(form);
        self.worlds.insert(form, i);
        Some(i)
    }

    fn fail(&mut self, why: String) -> bool {
        self.out.error.get_or_insert(why);
        false
    }

    /// Walks one `WRLD` top group whose content spans `start..end`; on success the reader stands
    /// at `end`.
    fn walk_world(&mut self, start: u64, end: u64) -> bool {
        let mut pos = start;
        let mut stack: Vec<Group> = Vec::new();
        let mut head = [0u8; 24];
        while pos < end {
            while stack.last().is_some_and(|g| pos >= g.end) {
                stack.pop();
            }
            if pos + 24 > end || read_full(self.r, &mut head) < 24 {
                return self.fail(format!("cut record header at {pos}"));
            }
            let size = u64::from(le32(&head, 4).unwrap_or(0));
            let limit = stack.last().map_or(end, |g| g.end);
            if &head[0..4] == b"GRUP" {
                if size < 24 || pos + size > limit {
                    return self.fail(format!("bad group size at {pos}"));
                }
                if stack.len() >= MAX_DEPTH {
                    return self.fail(format!("groups nested too deep at {pos}"));
                }
                stack.push(Group {
                    end: pos + size,
                    gtype: le32(&head, 12).unwrap_or(0),
                    label: le32(&head, 8).unwrap_or(0),
                });
                pos += 24;
                continue;
            }
            if pos + 24 + size > limit {
                return self.fail(format!("record past its group at {pos}"));
            }
            let ty = [head[0], head[1], head[2], head[3]];
            let flags = le32(&head, 8).unwrap_or(0);
            let form = le32(&head, 12).unwrap_or(0);
            let parent_type = stack.last().map(|g| g.gtype);
            let child = stack
                .iter()
                .rev()
                .find(|g| g.gtype == 8 || g.gtype == 9)
                .map(|g| g.gtype);
            let cell_label = stack.iter().rev().find(|g| g.gtype == 6).map(|g| g.label);
            let world_label = stack.iter().rev().find(|g| g.gtype == 1).map(|g| g.label);
            enum What {
                World,
                Cell { persistent: bool },
                Row(Kind),
                Skip,
            }
            let what = match &ty {
                b"WRLD" => What::World,
                b"CELL" => What::Cell {
                    persistent: parent_type == Some(1),
                },
                b"LAND" => What::Row(Kind::Land),
                b"NAVM" => What::Row(Kind::Navm),
                _ => match child {
                    Some(8) => What::Row(Kind::PersistentRef),
                    Some(9) => What::Row(Kind::TemporaryRef),
                    _ => What::Skip,
                },
            };
            let parent = cell_label.and_then(|c| self.cells.get(&c).copied());
            if matches!(what, What::Skip) || size > MAX_RECORD {
                if self.r.seek_relative(size as i64).is_err() {
                    return self.fail(format!("seek failed at {pos}"));
                }
                if size > MAX_RECORD {
                    self.out
                        .error
                        .get_or_insert(format!("record over {MAX_RECORD} bytes at {pos}"));
                }
                pos += 24 + size;
                continue;
            }
            self.buf.resize(size as usize, 0);
            let n = read_full(self.r, &mut self.buf);
            if n < self.buf.len() {
                return self.fail(format!("cut record at {pos}"));
            }
            if flags & F_COMPRESSED != 0 {
                match inflate(&self.buf) {
                    Some(b) => {
                        self.inflated_total += b.len() as u64;
                        if self.inflated_total > MAX_INFLATED_TOTAL {
                            return self.fail("inflate budget of the plugin used up".into());
                        }
                        // The inflated body replaces the stored one (masked in place below).
                        self.buf = b;
                    }
                    None => {
                        self.out
                            .error
                            .get_or_insert(format!("record at {pos} does not inflate"));
                        pos += 24 + size;
                        continue;
                    }
                }
            }
            let body: &mut [u8] = &mut self.buf;
            mask_noise(&ty, body);
            let hash = hash64(body, u64::from(flags & !F_COMPRESSED));
            let body: &[u8] = body;
            match what {
                What::World => {
                    let mut w = WorldRec {
                        form,
                        edid: String::new(),
                        full: None,
                        parent: None,
                        default_land: None,
                        default_water: None,
                    };
                    for (st, d) in subrecords(body) {
                        match &st {
                            b"EDID" => w.edid = zstring(d),
                            b"FULL" if self.out.localized => w.full = le32(d, 0).map(FullName::Id),
                            b"FULL" => {
                                w.full = Some(FullName::Text(zstring(d)))
                                    .filter(|f| !matches!(f, FullName::Text(t) if t.is_empty()))
                            }
                            b"WNAM" => w.parent = le32(d, 0),
                            b"DNAM" => {
                                w.default_land = f32_at(d, 0);
                                w.default_water = f32_at(d, 4);
                            }
                            _ => {}
                        }
                    }
                    self.out.worlds.push(w);
                }
                What::Cell { persistent } => {
                    let mut grid = None;
                    if !persistent {
                        for (st, d) in subrecords(body) {
                            if &st == b"XCLC" && d.len() >= 8 {
                                grid = grid_i32(
                                    le32(d, 0).unwrap_or(0) as i32,
                                    le32(d, 4).unwrap_or(0) as i32,
                                );
                            }
                        }
                    }
                    self.cells.insert(form, (grid, persistent));
                    if let (Some((x, y)), Some(wl)) = (grid, world_label)
                        && !self.push(
                            Row {
                                form,
                                world: 0,
                                kind: Kind::Cell,
                                flags: row_flags(flags),
                                x,
                                y,
                                hash,
                                offset: pos,
                            },
                            wl,
                            None,
                        )
                    {
                        return false;
                    }
                }
                What::Row(kind) => {
                    let in_pers = parent.is_some_and(|p| p.1);
                    let mut grid = if in_pers {
                        None
                    } else {
                        parent.and_then(|p| p.0)
                    };
                    let mut edges = None;
                    if kind.is_ref()
                        && grid.is_none()
                        && let Some((_, d)) =
                            subrecords(body).find(|(st, d)| st == b"DATA" && d.len() >= 12)
                    {
                        grid = grid_of(
                            f32_at(d, 0).unwrap_or(f32::NAN),
                            f32_at(d, 4).unwrap_or(f32::NAN),
                        );
                    }
                    if kind == Kind::Land {
                        edges = subrecords(body)
                            .find(|(st, _)| st == b"VHGT")
                            .and_then(|(_, d)| Edges::from_vhgt(d));
                    }
                    if let (Some((x, y)), Some(wl)) = (grid, world_label)
                        && !self.push(
                            Row {
                                form,
                                world: 0,
                                kind,
                                flags: row_flags(flags),
                                x,
                                y,
                                hash,
                                offset: pos,
                            },
                            wl,
                            edges,
                        )
                    {
                        return false;
                    }
                }
                What::Skip => {}
            }
            pos += 24 + size;
        }
        true
    }

    fn push(&mut self, mut row: Row, world_label: u32, edges: Option<Edges>) -> bool {
        if self.out.rows.len() >= MAX_ROWS {
            return self.fail(format!("over {MAX_ROWS} world records"));
        }
        let Some(w) = self.world_index(world_label) else {
            return self.fail("too many worlds".into());
        };
        row.world = w;
        if let Some(e) = edges {
            self.out.edges.push((self.out.rows.len() as u32, e));
        }
        self.out.rows.push(row);
        true
    }
}

fn row_flags(flags: u32) -> u8 {
    (if flags & F_DELETED != 0 {
        ROW_DELETED
    } else {
        0
    }) | (if flags & F_DISABLED != 0 {
        ROW_DISABLED
    } else {
        0
    })
}

/// Walks a plugin file: the header, then only its `WRLD` top groups.
pub fn walk_file(path: &Path) -> PluginWalk {
    match std::fs::File::open(path) {
        Ok(f) => {
            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
            walk_reader(f, len)
        }
        Err(e) => PluginWalk {
            error: Some(format!("open failed: {e}")),
            ..PluginWalk::default()
        },
    }
}

/// Walks a plugin of `len` bytes from `r`.
pub fn walk_reader<R: Read + Seek>(r: R, len: u64) -> PluginWalk {
    let mut r = BufReader::with_capacity(1 << 20, r);
    let mut w = Walker {
        r: &mut r,
        out: PluginWalk::default(),
        cells: HashMap::new(),
        worlds: HashMap::new(),
        buf: Vec::new(),
        inflated_total: 0,
    };
    let mut head = [0u8; 24];
    if read_full(w.r, &mut head) < 24 || &head[0..4] != b"TES4" {
        w.out.error = Some("not a plugin (no TES4 header)".into());
        return w.out;
    }
    let hsize = u64::from(le32(&head, 4).unwrap_or(0));
    if 24 + hsize > len || hsize > MAX_RECORD {
        w.out.error = Some("bad TES4 header size".into());
        return w.out;
    }
    let flags = le32(&head, 8).unwrap_or(0);
    let mut hbody = vec![0u8; hsize as usize];
    if read_full(w.r, &mut hbody) < hbody.len() {
        w.out.error = Some("cut TES4 header".into());
        return w.out;
    }
    w.out.ok = true;
    w.out.complete = true;
    w.out.localized = flags & F_LOCALIZED != 0;
    for (ty, d) in subrecords(&hbody) {
        if &ty == b"MAST" {
            w.out.masters.push(zstring(d));
        }
    }
    let mut pos = 24 + hsize;
    while pos < len {
        if pos + 24 > len || read_full(w.r, &mut head) < 24 || &head[0..4] != b"GRUP" {
            w.fail(format!("bad top group at {pos}"));
            break;
        }
        let gsize = u64::from(le32(&head, 4).unwrap_or(0));
        let gtype = le32(&head, 12).unwrap_or(u32::MAX);
        if gsize < 24 || pos + gsize > len {
            w.fail(format!("bad top group size at {pos}"));
            break;
        }
        if &head[8..12] == b"WRLD" && gtype == 0 {
            if !w.walk_world(pos + 24, pos + gsize) {
                break;
            }
        } else if w.r.seek_relative((gsize - 24) as i64).is_err() {
            w.fail(format!("seek failed at {pos}"));
            break;
        }
        pos += gsize;
    }
    if w.out.error.is_some() {
        w.out.complete = false;
    }
    w.out
}
