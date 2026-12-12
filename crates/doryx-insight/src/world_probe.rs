//! «Карта мира конфликтов» — read-only research probe on the real build, for
//! `docs\notes\conflict-map-design.md`. Not used by DXMod: one `#[ignore]`d test.
//!
//! What it measures:
//! - the active profile's plugins in load order (DXMod's own `PluginList`: the winning copy of
//!   every plugin, mods by priority, `Stock Game\Data`, `overwrite`);
//! - a cheap top-group pass (which plugins have a `WRLD` group at all);
//! - an «index» walk of every `WRLD` group (record headers, FormIDs, exterior grid; bodies only
//!   of `CELL`, `WRLD` and persistent-cell references) and a «full» walk (every body inflated and
//!   hashed, `VHGT` of `LAND` kept);
//! - the merge by FormID, a subrecord compare of contested records (lost edits), landscape seams;
//! - a relief picture of Tamriel and the paper-map transform (pictures stay outside the repo).
//!
//! Read-only: the profile folder, `overwrite\` and the instance's top-level files are stamped
//! (path, size, write time) before and after and must not change.
//!
//! Run:
//! ```text
//! set DXMOD_PROBE_OUT=D:\DORYX-ModManager\target-work\conflict-map\probe\out
//! cargo test -p doryx-insight --release world_probe -- --ignored --nocapture
//! ```

// A one-off measurement, written for reading rather than reuse.
#![allow(
    clippy::collapsible_if,
    clippy::needless_range_loop,
    clippy::type_complexity,
    clippy::unnecessary_sort_by,
    clippy::chunks_exact_to_as_chunks
)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use doryx_core::{Instance, PluginEntry, PluginList};
use rayon::prelude::*;

use crate::dds;
use crate::nif;

const REAL: &str = r"D:\TrueAE\TRUEAE_V54_EXT";

const F_DELETED: u32 = 0x20;
const F_DISABLED: u32 = 0x800;
const F_COMPRESSED: u32 = 0x0004_0000;
const MAX_RECORD: u64 = 64 << 20;
const MAX_INFLATED: usize = 64 << 20;
const CELL_UNITS: f32 = 4096.0;
/// Bytes of `VHGT` kept: offset (f32) + 33×33 deltas.
const VHGT_LEN: usize = 4 + 33 * 33;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
enum Kind {
    World,
    PersCell,
    Cell,
    Land,
    Navm,
    PRef,
    TRef,
    Other,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::World => "WRLD",
            Kind::PersCell => "persistent CELL",
            Kind::Cell => "CELL",
            Kind::Land => "LAND",
            Kind::Navm => "NAVM",
            Kind::PRef => "ref persistent",
            Kind::TRef => "ref temporary",
            Kind::Other => "other",
        }
    }
}

#[derive(Clone, Debug)]
struct Rec {
    form: u32,
    kind: Kind,
    flags: u32,
    /// File-local FormID of the world (0 = none).
    world: u32,
    /// Exterior grid: XCLC for a CELL, the parent cell's for children, the DATA position for
    /// references of the persistent cell.
    grid: Option<(i32, i32)>,
    /// DATA position of references (when read).
    pos: Option<[f32; 3]>,
    /// Hash of the inflated body and the header flags (full walk), 0 otherwise.
    hash: u64,
    offset: u64,
    /// CELL: XCLW water height.
    water: Option<f32>,
    /// CELL: the enclosing sub-block label (Y, X).
    sub_block: Option<(i16, i16)>,
    /// LAND: VHGT (full walk).
    vhgt: Option<Box<[u8]>>,
}

#[derive(Clone, Debug, Default)]
struct WorldInfo {
    form: u32,
    edid: String,
    parent: Option<u32>,
    mnam: Option<Vec<u8>>,
    nam0: Option<[f32; 2]>,
    nam9: Option<[f32; 2]>,
    onam: Option<[f32; 4]>,
    dnam: Option<[f32; 2]>,
}

#[derive(Default)]
struct Walk {
    ok: bool,
    complete: bool,
    masters: Vec<String>,
    has_wrld: bool,
    has_navi: bool,
    recs: Vec<Rec>,
    worlds: Vec<WorldInfo>,
    file_len: u64,
    wrld_bytes: u64,
    read_bytes: u64,
    inflated_bytes: u64,
    orphans: u32,
    bad_inflate: u32,
    big_skipped: u32,
    other_recs: u32,
}

fn le32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at.checked_add(4)?)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn f32_at(d: &[u8], at: usize) -> Option<f32> {
    le32(d, at).map(f32::from_bits)
}

fn read_full<R: Read>(r: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Subrecords of a record body: (type, data). `XXXX` sizes are honoured.
fn subrecords(body: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut pos = 0usize;
    let mut big: Option<usize> = None;
    std::iter::from_fn(move || {
        loop {
            if pos + 6 > body.len() {
                return None;
            }
            let mut ty = [0u8; 4];
            ty.copy_from_slice(&body[pos..pos + 4]);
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

fn inflate(body: &[u8]) -> Option<Vec<u8>> {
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
fn hash64(d: &[u8], seed: u64) -> u64 {
    const K: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut h = seed ^ (d.len() as u64).wrapping_mul(K);
    let mut it = d.chunks_exact(8);
    for c in &mut it {
        let w = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        h = (h.rotate_left(23) ^ w).wrapping_mul(K);
    }
    let rem = it.remainder();
    if !rem.is_empty() {
        let mut b = [0u8; 8];
        b[..rem.len()].copy_from_slice(rem);
        h = (h.rotate_left(23) ^ u64::from_le_bytes(b)).wrapping_mul(K);
    }
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^ (h >> 29)
}

fn grid_of(x: f32, y: f32) -> (i32, i32) {
    (
        (x / CELL_UNITS).floor() as i32,
        (y / CELL_UNITS).floor() as i32,
    )
}

struct Group {
    end: u64,
    gtype: u32,
    label: u32,
}

/// Fills a record's facts from its (inflated) body.
fn parse_body(rec: &mut Rec, body: &[u8], in_pers_cell: bool, worlds: &mut Vec<WorldInfo>) {
    match rec.kind {
        Kind::World => {
            let mut w = WorldInfo {
                form: rec.form,
                ..WorldInfo::default()
            };
            for (ty, d) in subrecords(body) {
                match &ty {
                    b"EDID" => {
                        w.edid = String::from_utf8_lossy(d.split(|&b| b == 0).next().unwrap_or(d))
                            .into_owned()
                    }
                    b"WNAM" => w.parent = le32(d, 0),
                    b"MNAM" => w.mnam = Some(d.to_vec()),
                    b"NAM0" => {
                        w.nam0 = Some([f32_at(d, 0).unwrap_or(0.0), f32_at(d, 4).unwrap_or(0.0)])
                    }
                    b"NAM9" => {
                        w.nam9 = Some([f32_at(d, 0).unwrap_or(0.0), f32_at(d, 4).unwrap_or(0.0)])
                    }
                    b"ONAM" => {
                        w.onam = Some([
                            f32_at(d, 0).unwrap_or(0.0),
                            f32_at(d, 4).unwrap_or(0.0),
                            f32_at(d, 8).unwrap_or(0.0),
                            f32_at(d, 12).unwrap_or(0.0),
                        ])
                    }
                    b"DNAM" => {
                        w.dnam = Some([f32_at(d, 0).unwrap_or(0.0), f32_at(d, 4).unwrap_or(0.0)])
                    }
                    _ => {}
                }
            }
            worlds.push(w);
        }
        Kind::Cell | Kind::PersCell => {
            for (ty, d) in subrecords(body) {
                match &ty {
                    b"XCLC" if d.len() >= 8 => {
                        rec.grid = Some((le32(d, 0).unwrap() as i32, le32(d, 4).unwrap() as i32));
                    }
                    b"XCLW" if d.len() >= 4 => rec.water = f32_at(d, 0),
                    _ => {}
                }
            }
            if rec.kind == Kind::PersCell {
                rec.grid = None;
            }
        }
        Kind::PRef | Kind::TRef => {
            for (ty, d) in subrecords(body) {
                if &ty == b"DATA" && d.len() >= 12 {
                    let p = [
                        f32_at(d, 0).unwrap(),
                        f32_at(d, 4).unwrap(),
                        f32_at(d, 8).unwrap(),
                    ];
                    rec.pos = Some(p);
                    if (in_pers_cell || rec.grid.is_none()) && p[0].is_finite() && p[1].is_finite()
                    {
                        rec.grid = Some(grid_of(p[0], p[1]));
                    }
                    break;
                }
            }
        }
        Kind::Land => {
            for (ty, d) in subrecords(body) {
                if &ty == b"VHGT" && d.len() >= VHGT_LEN {
                    rec.vhgt = Some(d[..VHGT_LEN].to_vec().into_boxed_slice());
                }
            }
        }
        _ => {}
    }
}

/// Walks one `WRLD` top group; on success the reader stands at `end`.
fn walk_world<R: Read + Seek>(
    r: &mut BufReader<R>,
    start: u64,
    end: u64,
    full: bool,
    out: &mut Walk,
) -> bool {
    let mut pos = start;
    let mut stack: Vec<Group> = Vec::new();
    // File-local CELL FormID → (grid, persistent cell).
    let mut cells: HashMap<u32, (Option<(i32, i32)>, bool)> = HashMap::new();
    let mut head = [0u8; 24];
    let mut buf: Vec<u8> = Vec::new();
    while pos < end {
        while stack.last().is_some_and(|g| pos >= g.end) {
            stack.pop();
        }
        if pos + 24 > end || read_full(r, &mut head).unwrap_or(0) < 24 {
            return false;
        }
        let size = u64::from(le32(&head, 4).unwrap());
        if &head[0..4] == b"GRUP" {
            if size < 24 || pos + size > end {
                return false;
            }
            stack.push(Group {
                end: pos + size,
                gtype: le32(&head, 12).unwrap(),
                label: le32(&head, 8).unwrap(),
            });
            if stack.len() > 32 {
                return false;
            }
            pos += 24;
            continue;
        }
        let ty = [head[0], head[1], head[2], head[3]];
        let flags = le32(&head, 8).unwrap();
        let form = le32(&head, 12).unwrap();
        if pos + 24 + size > end {
            return false;
        }
        let world = stack
            .iter()
            .rev()
            .find(|g| g.gtype == 1)
            .map_or(0, |g| g.label);
        let parent_type = stack.last().map(|g| g.gtype);
        let child = stack
            .iter()
            .rev()
            .find(|g| g.gtype == 8 || g.gtype == 9)
            .map(|g| g.gtype);
        let cell_label = stack.iter().rev().find(|g| g.gtype == 6).map(|g| g.label);
        let sub_block = stack.iter().rev().find(|g| g.gtype == 5).map(|g| {
            let l = g.label.to_le_bytes();
            (
                i16::from_le_bytes([l[0], l[1]]),
                i16::from_le_bytes([l[2], l[3]]),
            )
        });
        let kind = match &ty {
            b"WRLD" => Kind::World,
            b"CELL" => {
                if parent_type == Some(1) {
                    Kind::PersCell
                } else {
                    Kind::Cell
                }
            }
            b"LAND" => Kind::Land,
            b"NAVM" => Kind::Navm,
            _ => match child {
                Some(8) => Kind::PRef,
                Some(9) => Kind::TRef,
                _ => Kind::Other,
            },
        };
        let parent = cell_label.and_then(|c| cells.get(&c).copied());
        if cell_label.is_some()
            && parent.is_none()
            && matches!(kind, Kind::Land | Kind::Navm | Kind::PRef | Kind::TRef)
        {
            out.orphans += 1;
        }
        let in_pers_cell = parent.is_some_and(|p| p.1);
        let need = full
            || matches!(kind, Kind::World | Kind::Cell | Kind::PersCell)
            || (matches!(kind, Kind::PRef | Kind::TRef) && in_pers_cell);
        let mut rec = Rec {
            form,
            kind,
            flags,
            world,
            grid: if in_pers_cell {
                None
            } else {
                parent.and_then(|p| p.0)
            },
            pos: None,
            hash: 0,
            offset: pos,
            water: None,
            sub_block: if kind == Kind::Cell { sub_block } else { None },
            vhgt: None,
        };
        if need && size <= MAX_RECORD {
            buf.resize(size as usize, 0);
            if read_full(r, &mut buf).unwrap_or(0) < buf.len() {
                return false;
            }
            out.read_bytes += size;
            let inflated;
            let body: &[u8] = if flags & F_COMPRESSED != 0 {
                match inflate(&buf) {
                    Some(b) => {
                        out.inflated_bytes += b.len() as u64;
                        inflated = b;
                        &inflated
                    }
                    None => {
                        out.bad_inflate += 1;
                        &[]
                    }
                }
            } else {
                &buf
            };
            if full {
                rec.hash = if matches!(kind, Kind::Cell | Kind::PersCell | Kind::Land) {
                    let mut owned = body.to_vec();
                    mask_noise(&ty, &mut owned);
                    hash64(&owned, u64::from(flags & !F_COMPRESSED))
                } else {
                    hash64(body, u64::from(flags & !F_COMPRESSED))
                };
            }
            parse_body(&mut rec, body, in_pers_cell, &mut out.worlds);
        } else {
            if need {
                out.big_skipped += 1;
            }
            if r.seek_relative(size as i64).is_err() {
                return false;
            }
        }
        if matches!(kind, Kind::Cell | Kind::PersCell) {
            cells.insert(form, (rec.grid, kind == Kind::PersCell));
        }
        if kind == Kind::Other {
            out.other_recs += 1;
        } else {
            out.recs.push(rec);
        }
        pos += 24 + size;
    }
    true
}

/// Walks a plugin: the header, then only its `WRLD` top groups (every other group is seeked over).
fn walk_plugin(path: &Path, full: bool) -> Walk {
    let mut out = Walk::default();
    let Ok(f) = File::open(path) else { return out };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    out.file_len = len;
    let mut r = BufReader::with_capacity(1 << 20, f);
    let mut head = [0u8; 24];
    if read_full(&mut r, &mut head).unwrap_or(0) < 24 || &head[0..4] != b"TES4" {
        return out;
    }
    let hsize = u64::from(le32(&head, 4).unwrap());
    if 24 + hsize > len || hsize > MAX_RECORD {
        return out;
    }
    let mut hbody = vec![0u8; hsize as usize];
    if read_full(&mut r, &mut hbody).unwrap_or(0) < hbody.len() {
        return out;
    }
    out.ok = true;
    for (ty, d) in subrecords(&hbody) {
        if &ty == b"MAST" {
            let n = d.split(|&b| b == 0).next().unwrap_or(d);
            out.masters.push(String::from_utf8_lossy(n).into_owned());
        }
    }
    let mut pos = 24 + hsize;
    let mut complete = true;
    while pos < len {
        if pos + 24 > len
            || read_full(&mut r, &mut head).unwrap_or(0) < 24
            || &head[0..4] != b"GRUP"
        {
            complete = false;
            break;
        }
        let gsize = u64::from(le32(&head, 4).unwrap());
        let gtype = le32(&head, 12).unwrap();
        if gsize < 24 || pos + gsize > len {
            complete = false;
            break;
        }
        let label = [head[8], head[9], head[10], head[11]];
        if &label == b"NAVI" && gtype == 0 {
            out.has_navi = true;
        }
        if &label == b"WRLD" && gtype == 0 {
            out.has_wrld = true;
            out.wrld_bytes += gsize;
            if !walk_world(&mut r, pos + 24, pos + gsize, full, &mut out) {
                complete = false;
                break;
            }
        } else if r.seek_relative((gsize - 24) as i64).is_err() {
            complete = false;
            break;
        }
        pos += gsize;
    }
    out.complete = complete;
    out
}

/// The cheapest pass: top-level group headers only. (has WRLD, WRLD bytes, has NAVI)
fn top_groups(path: &Path) -> (bool, u64, bool) {
    let Ok(mut f) = File::open(path) else {
        return (false, 0, false);
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut head = [0u8; 24];
    if read_full(&mut f, &mut head).unwrap_or(0) < 24 || &head[0..4] != b"TES4" {
        return (false, 0, false);
    }
    let mut pos = 24 + u64::from(le32(&head, 4).unwrap());
    let (mut wrld, mut bytes, mut navi) = (false, 0u64, false);
    while pos + 24 <= len {
        if f.seek(SeekFrom::Start(pos)).is_err()
            || read_full(&mut f, &mut head).unwrap_or(0) < 24
            || &head[0..4] != b"GRUP"
        {
            break;
        }
        let gsize = u64::from(le32(&head, 4).unwrap());
        if gsize < 24 {
            break;
        }
        if &head[8..12] == b"WRLD" {
            wrld = true;
            bytes += gsize;
        }
        if &head[8..12] == b"NAVI" {
            navi = true;
        }
        pos += gsize;
    }
    (wrld, bytes, navi)
}

/// Subrecord hashes of one record: (type, occurrence) → hash; the header flags as `FLAG`.
type Subs = Vec<([u8; 4], u16, u64)>;

fn read_subs(f: &mut File, offset: u64, remap: &dyn Fn(u32) -> u64) -> Option<Subs> {
    let mut head = [0u8; 24];
    f.seek(SeekFrom::Start(offset)).ok()?;
    f.read_exact(&mut head).ok()?;
    let size = le32(&head, 4)? as usize;
    let flags = le32(&head, 8)?;
    if size as u64 > MAX_RECORD {
        return None;
    }
    let mut buf = vec![0u8; size];
    f.read_exact(&mut buf).ok()?;
    let rty = [head[0], head[1], head[2], head[3]];
    let mut body = if flags & F_COMPRESSED != 0 {
        inflate(&buf)?
    } else {
        buf
    };
    mask_noise(&rty, &mut body);
    let mut out: Subs = Vec::new();
    let mut seen: HashMap<[u8; 4], u16> = HashMap::new();
    for (ty, d) in subrecords(&body) {
        for (pty, pd) in norm_sub(&rty, &ty, d, remap) {
            let n = seen.entry(pty).or_default();
            out.push((pty, *n, hash64(&pd, 7)));
            *n += 1;
        }
    }
    out.push((*b"FLAG", 0, u64::from(flags & !F_COMPRESSED)));
    out.sort_unstable();
    Some(out)
}

/// A subrecord made comparable across plugins: FormIDs at known places become load-order keys
/// (plugins list their masters in different orders, so the same FormID can be written
/// differently), region lists are sorted, positions are rounded (0.01 unit, 0.0001 rad), and the
/// navmesh is split into its geometry (`NVGE`: vertices + triangles) and the rest (`NVNM`).
fn norm_sub(
    rty: &[u8; 4],
    sty: &[u8; 4],
    d: &[u8],
    remap: &dyn Fn(u32) -> u64,
) -> Vec<([u8; 4], Vec<u8>)> {
    let forms_at = |offs: &[usize]| -> Vec<u8> {
        let mut v = d.to_vec();
        let mut extra = Vec::new();
        for &o in offs {
            if let Some(f) = le32(d, o) {
                v[o..o + 4].fill(0);
                extra.extend_from_slice(&remap(f).to_le_bytes());
            }
        }
        v.extend_from_slice(&extra);
        v
    };
    let forms_stride = |stride: usize, sorted: bool| -> Vec<u8> {
        let mut items: Vec<Vec<u8>> = d
            .chunks(stride)
            .map(|c| {
                let mut v = c.to_vec();
                if let Some(f) = le32(c, 0) {
                    v[0..4].fill(0);
                    v.extend_from_slice(&remap(f).to_le_bytes());
                }
                v
            })
            .collect();
        if sorted {
            items.sort();
        }
        items.concat()
    };
    let one = |v: Vec<u8>| vec![(*sty, v)];
    match (rty, sty) {
        (b"CELL", b"XCLR") => one(forms_stride(4, true)),
        (
            b"CELL",
            b"XLCN" | b"XCWT" | b"XEZN" | b"XOWN" | b"XCCM" | b"XCAS" | b"XCIM" | b"XCMO" | b"LTMP"
            | b"XILL",
        ) => one(forms_at(&[0])),
        (b"LAND", b"BTXT" | b"ATXT") => {
            // texture, quadrant, an unused byte, layer
            let mut v = forms_at(&[0]);
            if v.len() > 5 {
                v[5] = 0;
            }
            one(v)
        }
        (b"LAND", b"VTXT") => {
            // (position u16, unused u16, opacity f32) per entry
            let mut v = Vec::with_capacity(d.len());
            for c in d.chunks(8) {
                if c.len() == 8 {
                    v.extend_from_slice(&c[0..2]);
                    v.extend_from_slice(
                        &((f32_at(c, 4).unwrap_or(0.0) * 10000.0).round() as i32).to_le_bytes(),
                    );
                } else {
                    v.extend_from_slice(c);
                }
            }
            one(v)
        }
        (b"NAVM", b"NVNM") => {
            // version, crc, world (or 0), grid / parent cell, vertices, triangles, then the rest.
            let nv = le32(d, 16).unwrap_or(0) as usize;
            let tri_at = 20usize.saturating_add(nv.saturating_mul(12));
            let nt = le32(d, tri_at).unwrap_or(0) as usize;
            let geo_end = tri_at
                .saturating_add(4)
                .saturating_add(nt.saturating_mul(16))
                .min(d.len());
            if d.len() < 20 || tri_at + 4 > d.len() {
                return one(d.to_vec());
            }
            let world = le32(d, 8).unwrap_or(0);
            let mut rest = remap(world).to_le_bytes().to_vec();
            if world == 0 {
                rest.extend_from_slice(&remap(le32(d, 12).unwrap_or(0)).to_le_bytes());
            } else {
                rest.extend_from_slice(&d[12..16]);
            }
            rest.extend_from_slice(&d[geo_end..]);
            vec![(*b"NVGE", d[16..geo_end].to_vec()), (*b"NVNM", rest)]
        }
        (b"CELL" | b"LAND" | b"NAVM" | b"WRLD", _) => one(d.to_vec()),
        // Placed references.
        (_, b"DATA") if d.len() >= 24 => {
            let mut v = Vec::with_capacity(48);
            for i in 0..6 {
                let x = f32_at(d, i * 4).unwrap_or(0.0);
                let q = if i < 3 {
                    (x * 100.0).round()
                } else {
                    (x * 10000.0).round()
                };
                v.extend_from_slice(&(q as i64).to_le_bytes());
            }
            one(v)
        }
        (_, b"XSCL") if d.len() >= 4 => one(((f32_at(d, 0).unwrap_or(1.0) * 10000.0).round()
            as i64)
            .to_le_bytes()
            .to_vec()),
        (
            _,
            b"NAME" | b"XESP" | b"XOWN" | b"XEZN" | b"XLRL" | b"XEMI" | b"XNDP" | b"XTEL" | b"XMBR"
            | b"XLIB" | b"XLRM" | b"XATR" | b"XSPC" | b"XLCN" | b"XLTW",
        ) => one(forms_at(&[0])),
        (_, b"XLKR" | b"XPOD") => one(forms_at(&[0, 4])),
        (_, b"XLRT") => one(forms_stride(4, false)),
        (_, b"XAPR" | b"XPWR") => one(forms_stride(8, false)),
        _ => one(d.to_vec()),
    }
}

/// Zeroes bytes the game never reads, so they do not count as edits: the unused high bits of
/// `XCLC` flags (only «hide land quad 1–4», 0x0F, mean something; the rest is leftover memory
/// that differs between the CK and other tools) and the 3 padding bytes after `VHGT`'s heights.
fn mask_noise(ty: &[u8; 4], body: &mut [u8]) {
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

fn sub_map(s: &Subs) -> HashMap<([u8; 4], u16), u64> {
    s.iter().map(|(t, n, h)| ((*t, *n), *h)).collect()
}

fn heights(vhgt: &[u8]) -> Vec<f32> {
    let mut out = vec![0f32; 33 * 33];
    let mut row = f32_at(vhgt, 0).unwrap_or(0.0);
    for r in 0..33 {
        row += vhgt[4 + r * 33] as i8 as f32;
        let mut h = row;
        out[r * 33] = h;
        for c in 1..33 {
            h += vhgt[4 + r * 33 + c] as i8 as f32;
            out[r * 33 + c] = h;
        }
    }
    out
}

fn fold(s: &str) -> String {
    s.to_lowercase()
}

fn stamp(dir: &Path) -> Vec<(String, u64, u128)> {
    let mut v = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else {
                let t = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                v.push((e.path().display().to_string(), m.len(), t));
            }
        }
    }
    v.sort();
    v
}

fn stamp_top(dir: &Path) -> Vec<(String, u64, u128)> {
    let mut v: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file().then(|| {
                let t = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                (e.path().display().to_string(), m.len(), t)
            })
        })
        .collect();
    v.sort();
    v
}

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 10_000.0).round() / 10.0
}

#[repr(C)]
#[derive(Default)]
struct Pmc {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> isize;
    fn K32GetProcessMemoryInfo(process: isize, counters: *mut Pmc, cb: u32) -> i32;
}

/// (working set, peak working set, private bytes) in MiB.
fn mem() -> (f64, f64, f64) {
    let mut p = Pmc {
        cb: std::mem::size_of::<Pmc>() as u32,
        ..Pmc::default()
    };
    // SAFETY: a plain query of this process's counters into a correctly sized struct.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut p, p.cb) };
    if ok == 0 {
        return (0.0, 0.0, 0.0);
    }
    let mib = |v: usize| (v as f64 / 1048576.0 * 10.0).round() / 10.0;
    (
        mib(p.working_set_size),
        mib(p.peak_working_set_size),
        mib(p.pagefile_usage),
    )
}

/// A minimal RGB PNG writer.
fn write_png(path: &Path, w: u32, h: u32, rgb: &[u8]) {
    fn crc(data: &[u8]) -> u32 {
        let mut table = [0u32; 256];
        for (n, t) in table.iter_mut().enumerate() {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *t = c;
        }
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c = table[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
        }
        c ^ 0xFFFF_FFFF
    }
    fn chunk(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut c = ty.to_vec();
        c.extend_from_slice(data);
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc(&c).to_be_bytes());
    }
    let mut raw = Vec::with_capacity((w as usize * 3 + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(0);
        raw.extend_from_slice(&rgb[y * w as usize * 3..(y + 1) * w as usize * 3]);
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    z.write_all(&raw).unwrap();
    let packed = z.finish().unwrap();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &packed);
    chunk(&mut out, b"IEND", &[]);
    fs::write(path, out).unwrap();
}

/// Per-cell aggregate (non-base plugins only).
#[derive(Default, Clone)]
struct CellAgg {
    by_kind: [Vec<u16>; 5],
    /// Contested records (≥ 2 own edits from plugins) in this cell, by kind.
    contested: [u32; 5],
    /// Records with a lost edit of a non-base plugin, by kind (winner not a generator).
    lost: [u32; 5],
    /// The same, lost to a generator output (Occlusion.esp, DynDOLOD, Synthesis…).
    lost_gen: [u32; 5],
    /// Distinct LAND / NAVM FormIDs in the cell.
    land_keys: Vec<u64>,
    navm_keys: Vec<u64>,
}

fn kind_slot(k: Kind) -> Option<usize> {
    match k {
        Kind::Cell => Some(0),
        Kind::Land => Some(1),
        Kind::Navm => Some(2),
        Kind::PRef => Some(3),
        Kind::TRef => Some(4),
        _ => None,
    }
}

/// How a non-winning version relates to the winner.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
enum Fate {
    /// No own edit: identical to what its masters had (ITM / ITPO).
    NoEdit,
    /// Same data as the winner.
    Carried,
    /// The winner has this plugin as a master (a patch decided).
    Known,
    /// Differs, but every subrecord this plugin changed has its value in the winner.
    Merged,
    /// Some of its changes are not in the winner.
    Lost,
    /// Not read (record too big / damaged).
    Unread,
}

/// 0 lost (mod winner), 1 lost only to a generator, 2 kept by a patch / merged, 3 ≥ 2 mods
/// without a shared record, 4 one mod.
fn cell_class(a: &CellAgg, plugins: usize) -> usize {
    if a.lost.iter().any(|&x| x > 0) {
        0
    } else if a.lost_gen.iter().any(|&x| x > 0) {
        1
    } else if a.contested.iter().any(|&x| x > 0) {
        2
    } else if plugins >= 2 {
        3
    } else {
        4
    }
}

fn class_colour(class: usize) -> Option<[f32; 3]> {
    match class {
        0 => Some([230.0, 30.0, 30.0]),
        1 => Some([150.0, 60.0, 200.0]),
        2 => Some([240.0, 170.0, 0.0]),
        _ => None,
    }
}

fn plugins_in(a: &CellAgg) -> usize {
    let mut s: Vec<u16> = a.by_kind.iter().flatten().copied().collect();
    s.sort_unstable();
    s.dedup();
    s.len()
}

fn generator(name: &str) -> bool {
    let n = fold(name);
    n == "synthesis.esp"
        || n == "occlusion.esp"
        || n.starts_with("dyndolod")
        || (n.starts_with("pg_") && n.ends_with(".esp"))
        || n.starts_with("bashed patch")
        || n.starts_with("smash")
}

#[test]
#[ignore = "reads D:\\TrueAE\\TRUEAE_V54_EXT (read-only); needs DXMOD_PROBE_OUT"]
fn world_probe() {
    let out_dir = PathBuf::from(std::env::var_os("DXMOD_PROBE_OUT").expect("DXMOD_PROBE_OUT"));
    assert!(
        !fold(&out_dir.to_string_lossy()).starts_with(&fold(REAL)),
        "output inside the build"
    );
    fs::create_dir_all(&out_dir).unwrap();
    let mut rep = String::new();
    macro_rules! say {
        ($($t:tt)*) => {{
            let s = format!($($t)*);
            println!("{s}");
            rep.push_str(&s);
            rep.push('\n');
        }};
    }

    let t_all = Instant::now();
    let t = Instant::now();
    let inst = Instance::open(REAL).unwrap();
    let prof = inst.load_profile(None).unwrap();
    let watched = [prof.dir.clone(), inst.paths.overwrite.clone()];
    let before: Vec<_> = watched.iter().map(|d| stamp(d)).collect();
    let top_before = stamp_top(&inst.dir);
    let list = PluginList::load(&inst, &prof, None);
    let t_list = ms(t);
    let mut lo: Vec<&PluginEntry> = list.plugins.iter().filter(|p| p.active).collect();
    lo.sort_by_key(|p| p.load_order.unwrap_or(u32::MAX));
    let n = lo.len();
    let name_idx: HashMap<String, u16> = lo
        .iter()
        .enumerate()
        .map(|(i, p)| (fold(&p.name), i as u16))
        .collect();
    let base: Vec<bool> = lo.iter().map(|p| p.primary).collect();
    say!(
        "profile «{}», {} plugins in the list, {} active; list {t_list} ms",
        prof.name,
        list.plugins.len(),
        n
    );
    {
        let ext = |e: &str| lo.iter().filter(|p| fold(&p.name).ends_with(e)).count();
        let espfe = lo
            .iter()
            .filter(|p| fold(&p.name).ends_with(".esp") && p.light_flag)
            .count();
        let esm_flag_esp = lo
            .iter()
            .filter(|p| fold(&p.name).ends_with(".esp") && p.master_flag)
            .count();
        let light = lo.iter().filter(|p| p.is_light).count();
        say!(
            "active: .esm {} / .esp {} / .esl {}; light-flagged .esp {espfe}; master-flagged .esp {esm_flag_esp}; light slot total {light}; full slot {}",
            ext(".esm"),
            ext(".esp"),
            ext(".esl"),
            n - light
        );
        let prim: Vec<&str> = lo
            .iter()
            .filter(|p| p.primary)
            .map(|p| p.name.as_str())
            .collect();
        say!(
            "base (primary) plugins: {} — {}",
            prim.len(),
            prim.join(", ")
        );
        let total: u64 = lo
            .iter()
            .map(|p| fs::metadata(&p.path).map(|m| m.len()).unwrap_or(0))
            .sum();
        say!("active plugin bytes: {:.1} MiB", total as f64 / 1048576.0);
        let mut big: Vec<(u64, &str)> = lo
            .iter()
            .map(|p| {
                (
                    fs::metadata(&p.path).map(|m| m.len()).unwrap_or(0),
                    p.name.as_str(),
                )
            })
            .collect();
        big.sort_unstable_by(|a, b| b.cmp(a));
        say!(
            "biggest: {}",
            big.iter()
                .take(8)
                .map(|(s, n)| format!("{n} {:.1} MiB", *s as f64 / 1048576.0))
                .collect::<Vec<_>>()
                .join("; ")
        );
    }

    // ------------------------------------------------------------------ A. top groups
    let t = Instant::now();
    let tops: Vec<(bool, u64, bool)> = lo.par_iter().map(|p| top_groups(&p.path)).collect();
    let t_top = ms(t);
    let with_wrld: Vec<usize> = (0..n).filter(|&i| tops[i].0).collect();
    let wrld_bytes: u64 = tops.iter().map(|t| t.1).sum();
    let navi = tops.iter().filter(|t| t.2).count();
    say!(
        "A. top groups of {n} plugins: {t_top} ms; WRLD group in {} plugins ({} non-base), {:.1} MiB of WRLD groups; NAVI group in {navi}",
        with_wrld.len(),
        with_wrld.iter().filter(|&&i| !base[i]).count(),
        wrld_bytes as f64 / 1048576.0
    );
    say!("   memory after A: {:?} MiB (ws, peak ws, private)", mem());

    // ------------------------------------------------------------------ B. index walk
    let t = Instant::now();
    let idx_walks: Vec<(usize, Walk, f64)> = with_wrld
        .par_iter()
        .map(|&i| {
            let s = Instant::now();
            let w = walk_plugin(&lo[i].path, false);
            (i, w, ms(s))
        })
        .collect();
    let t_index = ms(t);
    let idx_recs: usize = idx_walks.iter().map(|w| w.1.recs.len()).sum();
    let idx_read: u64 = idx_walks.iter().map(|w| w.1.read_bytes).sum();
    let slowest = idx_walks
        .iter()
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .map(|w| (lo[w.0].name.clone(), w.2));
    say!(
        "B. index walk: {t_index} ms, {idx_recs} world records, {:.1} MiB bodies read; slowest {slowest:?}",
        idx_read as f64 / 1048576.0
    );
    say!("   memory after B: {:?} MiB", mem());
    drop(idx_walks);

    // ------------------------------------------------------------------ C. full walk
    let t = Instant::now();
    let walks_v: Vec<(usize, Walk, f64)> = with_wrld
        .par_iter()
        .map(|&i| {
            let s = Instant::now();
            let w = walk_plugin(&lo[i].path, true);
            (i, w, ms(s))
        })
        .collect();
    let t_full = ms(t);
    let full_read: u64 = walks_v.iter().map(|w| w.1.read_bytes).sum();
    let full_infl: u64 = walks_v.iter().map(|w| w.1.inflated_bytes).sum();
    let mut slow: Vec<(f64, &str)> = walks_v
        .iter()
        .map(|w| (w.2, lo[w.0].name.as_str()))
        .collect();
    slow.sort_by(|a, b| b.0.total_cmp(&a.0));
    say!(
        "C. full walk: {t_full} ms; {:.1} MiB stored bodies read, {:.1} MiB inflated; slowest: {}",
        full_read as f64 / 1048576.0,
        full_infl as f64 / 1048576.0,
        slow.iter()
            .take(5)
            .map(|(t, n)| format!("{n} {t} ms"))
            .collect::<Vec<_>>()
            .join("; ")
    );
    let incomplete: Vec<&str> = walks_v
        .iter()
        .filter(|w| !w.1.complete)
        .map(|w| lo[w.0].name.as_str())
        .collect();
    let orphans: u32 = walks_v.iter().map(|w| w.1.orphans).sum();
    let bad: u32 = walks_v.iter().map(|w| w.1.bad_inflate).sum();
    let bigsk: u32 = walks_v.iter().map(|w| w.1.big_skipped).sum();
    let other: u32 = walks_v.iter().map(|w| w.1.other_recs).sum();
    say!(
        "   incomplete walks {} {:?}; orphan children {orphans}; inflate failures {bad}; skipped > 64 MiB {bigsk}; other records in WRLD groups {other}",
        incomplete.len(),
        incomplete.iter().take(10).collect::<Vec<_>>()
    );
    say!("   memory after C: {:?} MiB", mem());
    let mut walks: Vec<Option<Walk>> = (0..n).map(|_| None).collect();
    for (i, w, _) in walks_v {
        walks[i] = Some(w);
    }

    // ------------------------------------------------------------------ D. merge
    let t = Instant::now();
    // Master indices per plugin (load-order index), the FormID resolver.
    let masters_idx: Vec<Vec<Option<u16>>> = lo
        .iter()
        .map(|p| {
            p.masters
                .iter()
                .map(|m| name_idx.get(&fold(m)).copied())
                .collect()
        })
        .collect();
    let master_sets: Vec<HashSet<u16>> = masters_idx
        .iter()
        .map(|v| v.iter().flatten().copied().collect())
        .collect();
    let resolve = |p: usize, form: u32| -> Option<u64> {
        let top = (form >> 24) as usize;
        let owner = if top < masters_idx[p].len() {
            masters_idx[p][top]?
        } else {
            p as u16
        };
        Some((u64::from(owner) << 32) | u64::from(form & 0x00FF_FFFF))
    };
    let mut unresolved = 0u64;
    let mut entries: Vec<(u64, u16, u32)> = Vec::new();
    let mut world_name: HashMap<u64, String> = HashMap::new();
    let mut world_info: HashMap<u64, WorldInfo> = HashMap::new();
    for (p, w) in walks.iter().enumerate() {
        let Some(w) = w else { continue };
        for wi in &w.worlds {
            if let Some(k) = resolve(p, wi.form) {
                world_name.entry(k).or_insert_with(|| wi.edid.clone());
                // The winning WRLD record's data.
                world_info.insert(k, wi.clone());
            }
        }
        for (ri, r) in w.recs.iter().enumerate() {
            match resolve(p, r.form) {
                Some(k) => entries.push((k, p as u16, ri as u32)),
                None => unresolved += 1,
            }
        }
    }
    entries.sort_unstable();
    let t_merge = ms(t);
    say!(
        "D. merge: {} versions, unresolved FormIDs {unresolved}; {t_merge} ms; memory {:?} MiB",
        entries.len(),
        mem()
    );
    let rec = |p: u16, ri: u32| -> &Rec { &walks[p as usize].as_ref().unwrap().recs[ri as usize] };
    let wkey = |p: u16, r: &Rec| -> u64 {
        if r.world == 0 {
            0
        } else {
            resolve(p as usize, r.world).unwrap_or(0)
        }
    };
    let wname = |k: u64| -> String {
        world_name
            .get(&k)
            .cloned()
            .unwrap_or_else(|| format!("{k:x}"))
    };

    // Groups of versions per key.
    let mut groups: Vec<(usize, usize)> = Vec::new();
    {
        let mut s = 0;
        while s < entries.len() {
            let mut e = s + 1;
            while e < entries.len() && entries[e].0 == entries[s].0 {
                e += 1;
            }
            groups.push((s, e));
            s = e;
        }
    }

    // ------------------------------------------------------------------ Q1. worlds and plugins
    let mut world_plugins: HashMap<u64, (HashSet<u16>, HashSet<u16>, HashSet<(i32, i32)>)> =
        HashMap::new();
    for &(_, p, ri) in &entries {
        let r = rec(p, ri);
        if r.kind == Kind::World {
            continue;
        }
        let wk = wkey(p, r);
        let e = world_plugins.entry(wk).or_default();
        e.0.insert(p);
        if !base[p as usize] {
            e.1.insert(p);
        }
        if let Some(g) = r.grid {
            e.2.insert(g);
        }
    }
    let touching: HashSet<u16> = world_plugins
        .values()
        .flat_map(|v| v.0.iter().copied())
        .collect();
    let wrld_only = with_wrld
        .iter()
        .filter(|&&i| !touching.contains(&(i as u16)))
        .count();
    say!(
        "Q1. plugins with world children (cells / land / navmesh / refs): {} ({} non-base); WRLD group without children (world record only): {wrld_only}; worlds {}",
        touching.len(),
        touching.iter().filter(|&&p| !base[p as usize]).count(),
        world_plugins.len()
    );
    let mut wl: Vec<(&u64, &(HashSet<u16>, HashSet<u16>, HashSet<(i32, i32)>))> =
        world_plugins.iter().collect();
    wl.sort_by(|a, b| b.1.0.len().cmp(&a.1.0.len()));
    for (k, (all, nb, cells)) in wl.iter().take(30) {
        say!(
            "   {:<28} plugins {:>4} (non-base {:>4}), grid cells {:>6}",
            wname(**k),
            all.len(),
            nb.len(),
            cells.len()
        );
    }
    // Worlds sharing an EDID (a new WRLD record named like an existing one).
    let mut by_edid: HashMap<String, Vec<u64>> = HashMap::new();
    for (k, n) in &world_name {
        by_edid.entry(fold(n)).or_default().push(*k);
    }
    for (n, ks) in &by_edid {
        if ks.len() > 1 {
            let d: Vec<String> = ks
                .iter()
                .map(|k| {
                    let cells = world_plugins.get(k).map_or(0, |w| w.2.len());
                    format!("{} ({cells} cells)", lo[(*k >> 32) as usize].name)
                })
                .collect();
            say!(
                "   EDID «{n}» used by {} worlds: {}",
                ks.len(),
                d.join(", ")
            );
        }
    }
    // The world of a name: the one with the most grid cells.
    let world_key = |name: &str| -> Option<u64> {
        by_edid
            .get(&fold(name))?
            .iter()
            .copied()
            .max_by_key(|k| world_plugins.get(k).map_or(0, |w| w.2.len()))
    };

    // ------------------------------------------------------------------ Q2/Q3. per record
    let mut agg: HashMap<(u64, i32, i32), CellAgg> = HashMap::new();
    // Per kind: keys, keys with ≥1 override, keys with ≥2 overrides, keys with ≥2 non-base versions
    let mut kstat: BTreeMap<Kind, [u64; 8]> = BTreeMap::new();
    // (loser p, winner p, kind) → lost count
    let mut pairs: HashMap<(u16, u16, Kind), u32> = HashMap::new();
    let mut fates: BTreeMap<(Kind, bool, Fate), u64> = BTreeMap::new();
    // Subrecord compare work: (group idx, loser entry idx, master-state entry idx (None = no base), winner entry idx)
    let mut todo: Vec<(usize, usize, Option<usize>, usize)> = Vec::new();
    let mut deleted_navm: Vec<(u16, u64)> = Vec::new();
    let mut deleted_refs: HashMap<u16, u32> = HashMap::new();
    let mut udr: HashMap<u16, u32> = HashMap::new();
    let mut moved_cells = 0u32;
    let mut moved_cells_plugins: HashMap<u16, u32> = HashMap::new();
    let mut sub_block_bad = 0u32;
    let mut moved_refs: HashMap<u16, u32> = HashMap::new();
    let mut moved_refs_cell: HashMap<u16, u32> = HashMap::new();
    let mut injected = 0u64;
    let mut land_height_lost: Vec<(usize, u16, u16)> = Vec::new();
    let mut land_height_disagree = 0u32;
    let mut no_grid: BTreeMap<Kind, u64> = BTreeMap::new();
    // Per key (group index): 2 = a mod's edit kept by a patch / merged, 3 = a mod's edit lost.
    let mut sev: HashMap<usize, u8> = HashMap::new();
    let mut cell_groups: HashMap<(u64, i32, i32), Vec<usize>> = HashMap::new();

    for (gi, &(s, e)) in groups.iter().enumerate() {
        let key = entries[s].0;
        let owner = (key >> 32) as u16;
        let vers: Vec<(usize, u16, &Rec)> = (s..e)
            .map(|i| (i, entries[i].1, rec(entries[i].1, entries[i].2)))
            .collect();
        let kind = vers.last().unwrap().2.kind;
        if kind == Kind::World || kind == Kind::Other {
            continue;
        }
        if vers[0].1 != owner {
            injected += 1;
        }
        let overs: Vec<&(usize, u16, &Rec)> = vers.iter().filter(|v| v.1 != owner).collect();
        let nb: Vec<&(usize, u16, &Rec)> = vers.iter().filter(|v| !base[v.1 as usize]).collect();
        let st = kstat.entry(kind).or_default();
        st[0] += 1;
        if !overs.is_empty() {
            st[1] += 1;
        }
        if overs.len() >= 2 {
            st[2] += 1;
        }
        if nb.len() >= 2 {
            st[3] += 1;
        }
        // Per-cell plugin sets and keys.
        for v in &vers {
            if v.2.grid.is_none() {
                *no_grid.entry(kind).or_default() += 1;
            }
        }
        let wk = wkey(vers[0].1, vers[0].2);
        if let Some(g) = vers.last().unwrap().2.grid {
            cell_groups
                .entry((
                    wkey(vers.last().unwrap().1, vers.last().unwrap().2),
                    g.0,
                    g.1,
                ))
                .or_default()
                .push(gi);
        }
        for v in &vers {
            let Some(g) = v.2.grid else { continue };
            let Some(slot) = kind_slot(v.2.kind) else {
                continue;
            };
            let a = agg.entry((wkey(v.1, v.2), g.0, g.1)).or_default();
            if !base[v.1 as usize] {
                a.by_kind[slot].push(v.1);
            }
            if kind == Kind::Land && !a.land_keys.contains(&key) {
                a.land_keys.push(key);
            }
            if kind == Kind::Navm && !a.navm_keys.contains(&key) {
                a.navm_keys.push(key);
            }
        }
        // Deleted / disabled.
        for v in &vers {
            if base[v.1 as usize] {
                continue;
            }
            if v.2.flags & F_DELETED != 0 {
                match kind {
                    Kind::Navm => deleted_navm.push((v.1, key)),
                    Kind::PRef | Kind::TRef => *deleted_refs.entry(v.1).or_default() += 1,
                    _ => {}
                }
            }
            if matches!(kind, Kind::PRef | Kind::TRef)
                && v.2.flags & F_DISABLED != 0
                && v.2.pos.is_some_and(|p| (p[2] + 30000.0).abs() < 1.0)
            {
                *udr.entry(v.1).or_default() += 1;
            }
        }
        // The owner's version, if present.
        let owner_v = vers.iter().find(|v| v.1 == owner);
        // Moved cells / references against the owner.
        if let Some(o) = owner_v {
            for v in &overs {
                if base[v.1 as usize] {
                    continue;
                }
                if kind == Kind::Cell
                    && v.2.grid.is_some()
                    && o.2.grid.is_some()
                    && v.2.grid != o.2.grid
                {
                    moved_cells += 1;
                    *moved_cells_plugins.entry(v.1).or_default() += 1;
                }
                if matches!(kind, Kind::PRef | Kind::TRef) {
                    if let (Some(a), Some(b)) = (v.2.pos, o.2.pos) {
                        let d =
                            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2))
                                .sqrt();
                        if d > 1.0 {
                            *moved_refs.entry(v.1).or_default() += 1;
                        }
                    }
                    if v.2.grid.is_some() && o.2.grid.is_some() && v.2.grid != o.2.grid {
                        *moved_refs_cell.entry(v.1).or_default() += 1;
                    }
                }
            }
        }
        if kind == Kind::Cell {
            for v in &vers {
                if let (Some(g), Some(sb)) = (v.2.grid, v.2.sub_block) {
                    if (g.0.div_euclid(8), g.1.div_euclid(8)) != (i32::from(sb.1), i32::from(sb.0))
                    {
                        sub_block_bad += 1;
                    }
                }
            }
        }
        // Lost edits: every non-winning override against the winner.
        if overs.len() < 2 {
            continue;
        }
        let win = vers.last().unwrap();
        let mut own_edits = 0u32;
        let mut cell_lost = false;
        for v in &overs[..overs.len() - 1] {
            // The state this plugin was made against: the latest version among its masters.
            let mstate = vers
                .iter()
                .rev()
                .find(|m| m.0 < v.0 && master_sets[v.1 as usize].contains(&m.1));
            let fate = if mstate.is_some_and(|m| m.2.hash == v.2.hash) {
                Fate::NoEdit
            } else if v.2.hash == win.2.hash {
                Fate::Carried
            } else if master_sets[win.1 as usize].contains(&v.1) {
                Fate::Known
            } else {
                todo.push((gi, v.0, mstate.map(|m| m.0), win.0));
                Fate::Unread
            };
            if fate != Fate::NoEdit {
                own_edits += 1;
            }
            if fate != Fate::Unread {
                *fates.entry((kind, base[v.1 as usize], fate)).or_default() += 1;
                if !base[v.1 as usize] && matches!(fate, Fate::Known | Fate::Merged) {
                    let e = sev.entry(gi).or_default();
                    *e = (*e).max(2);
                }
            }
            // LAND heights.
            if kind == Kind::Land
                && fate != Fate::NoEdit
                && fate != Fate::Carried
                && fate != Fate::Known
            {
                if let (Some(a), Some(b)) = (&v.2.vhgt, &win.2.vhgt) {
                    let own_height = mstate
                        .and_then(|m| m.2.vhgt.as_ref())
                        .is_none_or(|m| heights(m) != heights(a));
                    if own_height && heights(a) != heights(b) {
                        land_height_lost.push((gi, v.1, win.1));
                        cell_lost = true;
                    }
                }
            }
        }
        // Two non-base versions with different heights.
        if kind == Kind::Land {
            let hs: Vec<Vec<f32>> = nb
                .iter()
                .filter_map(|v| v.2.vhgt.as_ref().map(|h| heights(h)))
                .collect();
            if hs.len() >= 2 && hs.iter().any(|h| *h != hs[0]) {
                land_height_disagree += 1;
            }
        }
        let _ = (own_edits, cell_lost, wk);
    }
    let t_an = ms(t);
    say!(
        "   first analysis: {t_an} ms since merge start; subrecord compares needed: {}",
        todo.len()
    );

    // ------------------------------------------------------------------ E. subrecord compare
    let t = Instant::now();
    let mut need: Vec<(u16, u32, usize)> = Vec::new();
    for &(_, l, m, w) in &todo {
        for i in [Some(l), m, Some(w)].into_iter().flatten() {
            need.push((entries[i].1, entries[i].2, i));
        }
    }
    need.sort_unstable();
    need.dedup();
    let mut by_plugin: HashMap<u16, Vec<(u32, usize)>> = HashMap::new();
    for &(p, ri, i) in &need {
        by_plugin.entry(p).or_default().push((ri, i));
    }
    let subs: HashMap<usize, Subs> = by_plugin
        .par_iter()
        .flat_map_iter(|(&p, items)| {
            let mut f = File::open(&lo[p as usize].path).unwrap();
            let mut items = items.clone();
            items.sort_by_key(|(ri, _)| rec(p, *ri).offset);
            let ms_p = &masters_idx[p as usize];
            let remap = move |f: u32| -> u64 {
                if f == 0 {
                    return 0;
                }
                let top = (f >> 24) as usize;
                let owner = if top < ms_p.len() {
                    ms_p[top].map_or(0xFFFF, |o| u64::from(o) + 1)
                } else {
                    u64::from(p) + 1
                };
                (owner << 24) | u64::from(f & 0x00FF_FFFF)
            };
            items
                .into_iter()
                .filter_map(|(ri, i)| read_subs(&mut f, rec(p, ri).offset, &remap).map(|s| (i, s)))
                .collect::<Vec<_>>()
        })
        .collect();
    let t_sub = ms(t);
    say!(
        "E. subrecord compare: {} distinct versions re-read in {t_sub} ms; memory {:?} MiB",
        subs.len(),
        mem()
    );
    let mut lost_subs: BTreeMap<(Kind, String), u64> = BTreeMap::new();
    let mut lost_keys: HashSet<usize> = HashSet::new();
    let mut lost_keys_base: HashSet<usize> = HashSet::new();
    let mut lost_versions: Vec<(usize, u16, u16)> = Vec::new();
    for &(gi, l, m, w) in &todo {
        let (s, _) = groups[gi];
        let kind = rec(entries[s].1, entries[s].2).kind;
        let lp = entries[l].1;
        let (Some(ls), Some(ws)) = (subs.get(&l), subs.get(&w)) else {
            *fates
                .entry((kind, base[lp as usize], Fate::Unread))
                .or_default() += 1;
            continue;
        };
        let lm = sub_map(ls);
        let wm = sub_map(ws);
        let mm = m
            .and_then(|m| subs.get(&m))
            .map(sub_map)
            .unwrap_or_default();
        let mut keys: HashSet<([u8; 4], u16)> = lm.keys().copied().collect();
        keys.extend(mm.keys().copied());
        // Derived data (recomputed by the CK / LOD tools) is not an edit of its own.
        let derived = |t: &[u8; 4]| {
            matches!(
                (kind, t),
                (Kind::Land, b"VNML") | (Kind::Cell | Kind::PersCell, b"TVDT" | b"MHDT")
            )
        };
        let changed: Vec<([u8; 4], u16)> = keys
            .into_iter()
            .filter(|k| !derived(&k.0) && lm.get(k) != mm.get(k))
            .collect();
        let lost: Vec<&([u8; 4], u16)> =
            changed.iter().filter(|k| wm.get(k) != lm.get(k)).collect();
        let fate = if changed.is_empty() {
            Fate::NoEdit
        } else if lost.is_empty() {
            Fate::Merged
        } else {
            Fate::Lost
        };
        *fates.entry((kind, base[lp as usize], fate)).or_default() += 1;
        if !base[lp as usize] && fate != Fate::NoEdit {
            let e = sev.entry(gi).or_default();
            *e = (*e).max(if fate == Fate::Lost { 3 } else { 2 });
        }
        if fate == Fate::Lost {
            let mut tys: Vec<String> = lost
                .iter()
                .map(|k| String::from_utf8_lossy(&k.0).into_owned())
                .collect();
            tys.sort();
            tys.dedup();
            for t in tys {
                *lost_subs.entry((kind, t)).or_default() += 1;
            }
            if base[lp as usize] {
                lost_keys_base.insert(gi);
            } else {
                lost_keys.insert(gi);
                *pairs.entry((lp, entries[w].1, kind)).or_default() += 1;
                lost_versions.push((gi, lp, entries[w].1));
            }
        }
    }
    say!("   fates of non-winning overrides (kind, loser is base, fate) → count:");
    for ((k, b, f), c) in &fates {
        say!("     {:<16} base={:<5} {:<8?} {c}", k.name(), b, f);
    }
    say!("   lost subrecords (kind, subrecord) → records:");
    let mut ls: Vec<(&(Kind, String), &u64)> = lost_subs.iter().collect();
    ls.sort_by(|a, b| b.1.cmp(a.1));
    for ((k, t), c) in ls.iter().take(40) {
        say!("     {:<16} {t} {c}", k.name());
    }

    // Per-kind table.
    say!(
        "Q2/Q3 per kind: keys | ≥1 override | ≥2 overrides | ≥2 non-base versions | with a lost edit of a mod | lost only of base"
    );
    let mut lost_by_kind: BTreeMap<Kind, (u64, u64)> = BTreeMap::new();
    for &gi in &lost_keys {
        let (s, _) = groups[gi];
        lost_by_kind
            .entry(rec(entries[s].1, entries[s].2).kind)
            .or_default()
            .0 += 1;
    }
    for &gi in lost_keys_base.difference(&lost_keys) {
        let (s, _) = groups[gi];
        lost_by_kind
            .entry(rec(entries[s].1, entries[s].2).kind)
            .or_default()
            .1 += 1;
    }
    for (k, st) in &kstat {
        let l = lost_by_kind.get(k).copied().unwrap_or_default();
        say!(
            "   {:<16} {:>8} | {:>7} | {:>7} | {:>7} | {:>7} | {:>6}",
            k.name(),
            st[0],
            st[1],
            st[2],
            st[3],
            l.0,
            l.1
        );
    }
    say!("   versions without a grid, by kind: {no_grid:?}");
    say!("   records whose owner has no version (injected or owner lacks it): {injected}");

    // Mark per cell: lost (3) or kept by a patch / merged (2), by the winner's cell.
    let mut lost_gen_keys = 0u32;
    for (&gi, &v) in &sev {
        let (_, e) = groups[gi];
        let wp = entries[e - 1].1;
        let w = rec(wp, entries[e - 1].2);
        let Some(slot) = kind_slot(w.kind) else {
            continue;
        };
        let Some(g) = w.grid else { continue };
        let a = agg.entry((wkey(wp, w), g.0, g.1)).or_default();
        if v >= 3 {
            if generator(&lo[wp as usize].name) {
                a.lost_gen[slot] += 1;
                lost_gen_keys += 1;
            } else {
                a.lost[slot] += 1;
            }
        } else {
            a.contested[slot] += 1;
        }
    }
    say!(
        "   keys with a mod's edit lost to a generator winner (Occlusion / DynDOLOD / Synthesis …): {lost_gen_keys}"
    );
    for a in agg.values_mut() {
        for v in &mut a.by_kind {
            v.sort_unstable();
            v.dedup();
        }
    }
    say!(
        "Q2. cells (world, grid) touched by non-base plugins, per kind: cells with ≥1 / ≥2 / ≥5 / ≥10 plugins, max"
    );
    let names = ["CELL", "LAND", "NAVM", "ref persistent", "ref temporary"];
    for slot in 0..5 {
        let c = |m: usize| agg.values().filter(|a| a.by_kind[slot].len() >= m).count();
        let max = agg
            .iter()
            .max_by_key(|(_, a)| a.by_kind[slot].len())
            .map(|(k, a)| (wname(k.0), k.1, k.2, a.by_kind[slot].len()));
        say!(
            "   {:<15} {:>6} / {:>6} / {:>5} / {:>5}  max {:?}",
            names[slot],
            c(1),
            c(2),
            c(5),
            c(10),
            max
        );
    }
    let any_c = |m: usize| {
        agg.values()
            .filter(|a| {
                let mut s: Vec<u16> = a.by_kind.iter().flatten().copied().collect();
                s.sort_unstable();
                s.dedup();
                s.len() >= m
            })
            .count()
    };
    say!(
        "   any kind: cells ≥1 {} / ≥2 {} / ≥5 {} / ≥10 {}",
        any_c(1),
        any_c(2),
        any_c(5),
        any_c(10)
    );
    // Cells by class, per world.
    say!(
        "Q3. cells by class per world: lost (mod winner) / lost only to a generator / kept by a patch or merged / ≥2 mods, no shared record / 1 mod"
    );
    let mut by_world: BTreeMap<String, [u32; 5]> = BTreeMap::new();
    let mut lost_cells_kind = [0u32; 5];
    let mut lost_gen_cells_kind = [0u32; 5];
    let mut kept_cells_kind = [0u32; 5];
    for ((wk, _, _), a) in &agg {
        let mut s: Vec<u16> = a.by_kind.iter().flatten().copied().collect();
        s.sort_unstable();
        s.dedup();
        if s.is_empty() {
            continue;
        }
        for i in 0..5 {
            if a.lost[i] > 0 {
                lost_cells_kind[i] += 1;
            }
            if a.lost_gen[i] > 0 {
                lost_gen_cells_kind[i] += 1;
            }
            if a.contested[i] > 0 {
                kept_cells_kind[i] += 1;
            }
        }
        let e = by_world.entry(wname(*wk)).or_default();
        let class = cell_class(a, s.len());
        e[class] += 1;
    }
    let mut total = [0u32; 5];
    for c in by_world.values() {
        for i in 0..5 {
            total[i] += c[i];
        }
    }
    say!(
        "   {:<28} {:>6} {:>6} {:>6} {:>6} {:>6}",
        "ALL WORLDS",
        total[0],
        total[1],
        total[2],
        total[3],
        total[4]
    );
    let mut bw: Vec<(&String, &[u32; 5])> = by_world.iter().collect();
    bw.sort_by(|a, b| (b.1.iter().sum::<u32>()).cmp(&a.1.iter().sum::<u32>()));
    for (w, c) in bw.iter().take(24) {
        say!(
            "   {:<28} {:>6} {:>6} {:>6} {:>6} {:>6}",
            w,
            c[0],
            c[1],
            c[2],
            c[3],
            c[4]
        );
    }
    say!(
        "   cells per kind (CELL, LAND, NAVM, pref, tref): lost {lost_cells_kind:?}; lost to a generator {lost_gen_cells_kind:?}; kept / merged {kept_cells_kind:?}"
    );
    let label = |p: u16| format!("{} [{}]", lo[p as usize].name, lo[p as usize].origin_name);
    // Q6: what a click on a cell would show — the hottest cells by lost records.
    let mut hot: Vec<(&(u64, i32, i32), u32)> = agg
        .iter()
        .map(|(k, a)| (k, a.lost.iter().sum::<u32>()))
        .filter(|x| x.1 > 0)
        .collect();
    hot.sort_by(|a, b| b.1.cmp(&a.1));
    say!(
        "Q6. cells with the most lost records: {}",
        hot.iter()
            .take(10)
            .map(|(k, n)| format!("{} ({}, {}) {n}", wname(k.0), k.1, k.2))
            .collect::<Vec<_>>()
            .join("; ")
    );
    let lost_by_gi: HashMap<usize, Vec<(u16, u16)>> =
        lost_versions
            .iter()
            .fold(HashMap::new(), |mut m, (gi, l, w)| {
                m.entry(*gi).or_insert_with(Vec::new).push((*l, *w));
                m
            });
    for (k, _) in hot.iter().take(2) {
        let gis = cell_groups.get(k).cloned().unwrap_or_default();
        // plugin → [new, override, won] per kind slot, lost edits
        let mut per: BTreeMap<u16, ([[u32; 3]; 5], u32)> = BTreeMap::new();
        for gi in &gis {
            let (s0, e0) = groups[*gi];
            let key = entries[s0].0;
            let owner = (key >> 32) as u16;
            for i in s0..e0 {
                let (p, r) = (entries[i].1, rec(entries[i].1, entries[i].2));
                let Some(slot) = kind_slot(r.kind) else {
                    continue;
                };
                let e = per.entry(p).or_default();
                e.0[slot][if p == owner { 0 } else { 1 }] += 1;
                if i == e0 - 1 {
                    e.0[slot][2] += 1;
                }
            }
            if let Some(v) = lost_by_gi.get(gi) {
                for (l, _) in v {
                    per.entry(*l).or_default().1 += 1;
                }
            }
        }
        say!(
            "   cell {} ({}, {}): {} records, {} plugins. Per plugin in load order: [CELL, LAND, NAVM, pref, tref] as new/override/won, lost edits",
            wname(k.0),
            k.1,
            k.2,
            gis.len(),
            per.len()
        );
        for (p, (c, l)) in &per {
            let parts: Vec<String> = c
                .iter()
                .map(|x| format!("{}/{}/{}", x[0], x[1], x[2]))
                .collect();
            say!(
                "     {:>4} {:<60} {}  lost {l}",
                p,
                label(*p),
                parts.join(" ")
            );
        }
    }
    let dup_land = agg.values().filter(|a| a.land_keys.len() >= 2).count();
    let navm_multi = agg
        .values()
        .filter(|a| {
            let mut o: Vec<u64> = a
                .navm_keys
                .iter()
                .map(|k| k >> 32)
                .filter(|o| !base[*o as usize])
                .collect();
            o.sort_unstable();
            o.dedup();
            o.len() >= 2
        })
        .count();
    say!(
        "   cells with ≥ 2 distinct LAND records: {dup_land}; cells with NAVM records owned by ≥ 2 different non-base plugins: {navm_multi}"
    );

    // Top pairs.
    let mut pv: Vec<(&(u16, u16, Kind), &u32)> = pairs.iter().collect();
    pv.sort_by(|a, b| b.1.cmp(a.1));
    say!("Q3. top (loser → winner) pairs with lost edits of mods:");
    for ((l, w, k), c) in pv.iter().take(40) {
        say!(
            "   {:>6} {:<15} {} → {}{}",
            c,
            k.name(),
            label(*l),
            label(*w),
            if generator(&lo[*w as usize].name) {
                "  (generator)"
            } else {
                ""
            }
        );
    }
    for k in [Kind::Cell, Kind::Land, Kind::Navm, Kind::PRef, Kind::TRef] {
        let mut v: Vec<_> = pairs.iter().filter(|((_, _, kk), _)| *kk == k).collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        say!("   top pairs for {}:", k.name());
        for ((l, w, _), c) in v.iter().take(6) {
            say!("     {:>5} {} → {}", c, label(*l), label(*w));
        }
    }
    let mut by_winner: HashMap<u16, u32> = HashMap::new();
    let mut by_loser: HashMap<u16, u32> = HashMap::new();
    for ((l, w, _), c) in &pairs {
        *by_winner.entry(*w).or_default() += c;
        *by_loser.entry(*l).or_default() += c;
    }
    let mut v: Vec<_> = by_winner.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    say!(
        "   top winners over lost edits: {}",
        v.iter()
            .take(12)
            .map(|(p, c)| format!("{} {c}", label(*p)))
            .collect::<Vec<_>>()
            .join("; ")
    );
    let gen_total: u32 = v
        .iter()
        .filter(|(p, _)| generator(&lo[*p as usize].name))
        .map(|(_, c)| c)
        .sum();
    say!(
        "   of all lost edits, generator winners: {gen_total} of {}",
        v.iter().map(|x| x.1).sum::<u32>()
    );
    let mut v: Vec<_> = by_loser.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    say!(
        "   top losers: {}",
        v.iter()
            .take(12)
            .map(|(p, c)| format!("{} {c}", label(*p)))
            .collect::<Vec<_>>()
            .join("; ")
    );

    // LAND heights.
    say!(
        "LAND: non-winning height edits (own VHGT change) not in the winner: {} versions in {} records; records where ≥ 2 non-base versions have different heights: {land_height_disagree}",
        land_height_lost.len(),
        land_height_lost
            .iter()
            .map(|x| x.0)
            .collect::<HashSet<_>>()
            .len()
    );
    let mut hp: HashMap<(u16, u16), u32> = HashMap::new();
    for (_, l, w) in &land_height_lost {
        *hp.entry((*l, *w)).or_default() += 1;
    }
    let mut hv: Vec<_> = hp.into_iter().collect();
    hv.sort_by(|a, b| b.1.cmp(&a.1));
    for ((l, w), c) in hv.iter().take(15) {
        say!("   {:>5} {} → {}", c, label(*l), label(*w));
    }

    // Seams: winners vs the base state, per world.
    let t = Instant::now();
    let mut seam_report: Vec<String> = Vec::new();
    let mut seam_pairs: HashMap<(u16, u16), u32> = HashMap::new();
    let tam = world_key("Tamriel");
    // Edges (east, west, north, south) of the winning LAND per world, of the base state, and the
    // full heights of Tamriel for the relief.
    type Edges = [Vec<f32>; 4];
    let edges_of = |h: &[f32]| -> Edges {
        [
            (0..33).map(|r| h[r * 33 + 32]).collect(),
            (0..33).map(|r| h[r * 33]).collect(),
            (0..33).map(|c| h[32 * 33 + c]).collect(),
            (0..33).map(|c| h[c]).collect(),
        ]
    };
    let mut win_land: HashMap<u64, HashMap<(i32, i32), (u16, Edges)>> = HashMap::new();
    let mut base_land: HashMap<u64, HashMap<(i32, i32), Edges>> = HashMap::new();
    let mut tam_heights: HashMap<(i32, i32), Vec<f32>> = HashMap::new();
    for &(s, e) in &groups {
        let w = rec(entries[e - 1].1, entries[e - 1].2);
        if w.kind != Kind::Land {
            continue;
        }
        let Some(g) = w.grid else { continue };
        let wk = wkey(entries[e - 1].1, w);
        if let Some(h) = &w.vhgt {
            let hs = heights(h);
            win_land
                .entry(wk)
                .or_default()
                .insert(g, (entries[e - 1].1, edges_of(&hs)));
            if Some(wk) == tam {
                tam_heights.insert(g, hs);
            }
        }
        if let Some(b) = (s..e).rev().find(|&i| base[entries[i].1 as usize]) {
            if let Some(h) = &rec(entries[b].1, entries[b].2).vhgt {
                base_land
                    .entry(wk)
                    .or_default()
                    .insert(g, edges_of(&heights(h)));
            }
        }
    }
    let maxdiff = |a: &[f32], b: &[f32]| {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs() * 8.0)
            .fold(0f32, f32::max)
    };
    let ths = [0.5f32, 16.0, 64.0, 256.0];
    // new seams on base land: (both cells have base LAND, base had no seam > 16, now > 16)
    let mut new_total = [0u32; 2]; // [winners from one plugin, from two plugins]
    let mut modonly_total = [0u32; 4];
    for (wk, cells) in &win_land {
        let mut c = [0u32; 4];
        let mut base_c = [0u32; 4];
        let mut new_seams = [0u32; 2];
        let mut modonly = [0u32; 4];
        let bl = base_land.get(wk);
        for (&(x, y), (p, h)) in cells {
            for (dx, dy, s1, s2) in [(1, 0, 0usize, 1usize), (0, 1, 2usize, 3usize)] {
                let Some((q, h2)) = cells.get(&(x + dx, y + dy)) else {
                    continue;
                };
                let d = maxdiff(&h[s1], &h2[s2]);
                for (i, th) in ths.iter().enumerate() {
                    if d > *th {
                        c[i] += 1;
                    }
                }
                let bd = bl.and_then(|bl| {
                    Some(maxdiff(
                        &bl.get(&(x, y))?[s1],
                        &bl.get(&(x + dx, y + dy))?[s2],
                    ))
                });
                match bd {
                    Some(bd) => {
                        for (i, th) in ths.iter().enumerate() {
                            if bd > *th {
                                base_c[i] += 1;
                            }
                        }
                        if d > 16.0 && bd <= 16.0 {
                            new_seams[usize::from(p != q)] += 1;
                            let (a, b) = if p <= q { (*p, *q) } else { (*q, *p) };
                            *seam_pairs.entry((a, b)).or_default() += 1;
                        }
                    }
                    None => {
                        for (i, th) in ths.iter().enumerate() {
                            if d > *th {
                                modonly[i] += 1;
                            }
                        }
                    }
                }
            }
        }
        new_total[0] += new_seams[0];
        new_total[1] += new_seams[1];
        for i in 0..4 {
            modonly_total[i] += modonly[i];
        }
        if c[0] > 0 {
            seam_report.push(format!(
                "   {:<28} LAND cells {:>6}; seams >0.5/16/64/256: {:?}; base state {:?}; new on base land >16 (one plugin, two plugins) {:?}; on mod-only land {:?}",
                wname(*wk),
                cells.len(),
                c,
                base_c,
                new_seams,
                modonly
            ));
        }
    }
    seam_report.sort();
    say!(
        "Seams (edge heights of neighbouring winning LAND, game units), {} ms:",
        ms(t)
    );
    for l in &seam_report {
        say!("{l}");
    }
    say!(
        "   total new seams on base land > 16 units: same winner {} / different winners {}; seams on mod-only land >0.5/16/64/256 {:?}",
        new_total[0],
        new_total[1],
        modonly_total
    );
    let mut sp: Vec<_> = seam_pairs.iter().collect();
    sp.sort_by(|a, b| b.1.cmp(a.1));
    say!("   new seams on base land by plugin pair (unordered):");
    for ((a, b), c) in sp.iter().take(20) {
        say!("   {:>5} {} | {}", c, label(*a), label(*b));
    }

    // Deleted / moved.
    let mut dn: HashMap<u16, u32> = HashMap::new();
    for (p, _) in &deleted_navm {
        *dn.entry(*p).or_default() += 1;
    }
    let top = |m: &HashMap<u16, u32>, k: usize| -> String {
        let mut v: Vec<_> = m.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        v.iter()
            .take(k)
            .map(|(p, c)| format!("{} {c}", label(**p)))
            .collect::<Vec<_>>()
            .join("; ")
    };
    say!(
        "Deleted NAVM in non-base plugins: {} in {} plugins: {}",
        deleted_navm.len(),
        dn.len(),
        top(&dn, 10)
    );
    say!(
        "Deleted refs in non-base plugins: {} in {} plugins: {}",
        deleted_refs.values().sum::<u32>(),
        deleted_refs.len(),
        top(&deleted_refs, 8)
    );
    say!(
        "UDR-style refs (disabled, z = -30000): {} in {} plugins: {}",
        udr.values().sum::<u32>(),
        udr.len(),
        top(&udr, 8)
    );
    say!(
        "Cells whose XCLC grid differs from the owner's: {moved_cells}: {}",
        top(&moved_cells_plugins, 8)
    );
    say!("CELL versions whose XCLC is outside their sub-block group: {sub_block_bad}");
    say!(
        "Refs moved > 1 unit vs the owner: {} in {} plugins: {}",
        moved_refs.values().sum::<u32>(),
        moved_refs.len(),
        top(&moved_refs, 10)
    );
    say!(
        "Refs moved to another grid cell vs the owner: {} in {} plugins: {}",
        moved_refs_cell.values().sum::<u32>(),
        moved_refs_cell.len(),
        top(&moved_refs_cell, 10)
    );
    say!("Plugins with a NAVI (navmesh info map) group: {navi}");

    // Worlds' map data.
    for name in [
        "Tamriel",
        "DLC2SolstheimWorld",
        "Blackreach",
        "DLC01FalmerValley",
        "DLC01SoulCairn",
        "Sovngarde",
        "Falskaar",
        "BSHeartland",
        "WyrmstoothWorld",
    ] {
        if let Some(k) = world_key(name) {
            let k = &k;
            let wi = &world_info[k];
            let mn = wi.mnam.as_ref().map(|m| {
                let i = |a| le32(m, a).unwrap_or(0) as i32;
                let s = |a: usize| {
                    m.get(a..a + 2)
                        .map_or(0, |b| i16::from_le_bytes([b[0], b[1]]))
                };
                format!(
                    "usable {}×{}, NW cell ({}, {}), SE cell ({}, {}), cam {:?} {:?} {:?}",
                    i(0),
                    i(4),
                    s(8),
                    s(10),
                    s(12),
                    s(14),
                    f32_at(m, 16),
                    f32_at(m, 20),
                    f32_at(m, 24)
                )
            });
            let cells = win_land.get(k).map(|c| {
                let xs = c.keys().map(|g| g.0);
                let ys = c.keys().map(|g| g.1);
                (
                    xs.clone().min(),
                    xs.max(),
                    ys.clone().min(),
                    ys.max(),
                    c.len(),
                )
            });
            say!(
                "World {name}: MNAM {mn:?}; NAM0 {:?} NAM9 {:?} ONAM {:?} DNAM {:?}; LAND grid x/y range and count {cells:?}",
                wi.nam0,
                wi.nam9,
                wi.onam,
                wi.dnam
            );
        }
    }
    let t_analysis_total = ms(t_all);
    say!(
        "analysis done at {t_analysis_total} ms since start; memory {:?} MiB",
        mem()
    );

    // ------------------------------------------------------------------ pictures
    let origins = doryx_core::vfs::profile_origins(&inst, &prof);
    let find = |rel: &str| -> Option<(PathBuf, String)> {
        origins.iter().rev().find_map(|o| {
            let p = o.path.join(rel);
            p.is_file().then(|| (p, o.name.clone()))
        })
    };
    // Paper map transform from the flat map mesh.
    for (world, btr, tex) in [
        (
            "Tamriel",
            r"meshes\terrain\tamriel\tamriel.32.0.0.btr",
            r"textures\terrain\tamriel\skyrim.dds",
        ),
        (
            "DLC2SolstheimWorld",
            r"meshes\terrain\dlc2solstheimworld\dlc2solstheimworld.32.0.0.btr",
            r"textures\terrain\dlc2solstheimworld\solstheim.dds",
        ),
    ] {
        let Some((bp, bo)) = find(btr) else {
            say!("{world}: no {btr}");
            continue;
        };
        let bytes = fs::read(&bp).unwrap();
        let mesh = match nif::parse(&bytes) {
            Ok(m) => m,
            Err(e) => {
                say!("{world}: btr parse error {e}");
                continue;
            }
        };
        let tex_name = Path::new(tex)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_lowercase();
        let mut pts: Vec<([f32; 3], [f32; 2])> = Vec::new();
        for part in &mesh.parts {
            let texs: Vec<String> = part
                .textures
                .iter()
                .map(|t| format!("{}:{}", t.slot, t.path))
                .collect();
            let (lo3, hi3) =
                part.positions
                    .iter()
                    .fold(([f32::MAX; 3], [f32::MIN; 3]), |(mut a, mut b), p| {
                        for i in 0..3 {
                            a[i] = a[i].min(p[i]);
                            b[i] = b[i].max(p[i]);
                        }
                        (a, b)
                    });
            let uvb = part.uvs.as_ref().map(|uv| {
                uv.iter()
                    .fold(([f32::MAX; 2], [f32::MIN; 2]), |(mut a, mut b), t| {
                        for i in 0..2 {
                            a[i] = a[i].min(t[i]);
                            b[i] = b[i].max(t[i]);
                        }
                        (a, b)
                    })
            });
            say!(
                "   part «{}» {} verts, xyz {lo3:?}..{hi3:?}, uv {uvb:?}, textures {texs:?}",
                part.name,
                part.positions.len()
            );
            let uses = part.textures.iter().any(|t| {
                t.slot == 0
                    && t.path
                        .to_lowercase()
                        .replace('/', "\\")
                        .ends_with(&format!("\\{tex_name}"))
            });
            if let (true, Some(uv)) = (uses, &part.uvs) {
                pts.extend(part.positions.iter().copied().zip(uv.iter().copied()));
            }
        }
        if pts.is_empty() {
            say!("{world}: no part textured with {tex}");
            continue;
        }
        let fit = |xs: Vec<(f64, f64)>| -> (f64, f64, f64) {
            let n = xs.len() as f64;
            let (sx, sy) = xs.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
            let (mx, my) = (sx / n, sy / n);
            let (mut sxx, mut sxy) = (0.0, 0.0);
            for p in &xs {
                sxx += (p.0 - mx) * (p.0 - mx);
                sxy += (p.0 - mx) * (p.1 - my);
            }
            let a = sxy / sxx;
            let b = my - a * mx;
            let res = xs
                .iter()
                .map(|p| (p.1 - (a * p.0 + b)).abs())
                .fold(0.0, f64::max);
            (a, b, res)
        };
        let (au, bu, ru) = fit(pts
            .iter()
            .map(|(p, t)| (f64::from(p[0]), f64::from(t[0])))
            .collect());
        let (av, bv, rv) = fit(pts
            .iter()
            .map(|(p, t)| (f64::from(p[1]), f64::from(t[1])))
            .collect());
        let bounds = mesh.bounds();
        say!(
            "{world}: {} [{bo}] {} parts, {} vertices, bounds {bounds:?}; u = {au:e}·x + {bu:.6} (max residual {ru:.2e}); v = {av:e}·y + {bv:.6} (max residual {rv:.2e})",
            btr,
            mesh.parts.len(),
            pts.len()
        );
        let Some((tp, to)) = find(tex) else { continue };
        let f = File::open(&tp).unwrap();
        let len = f.metadata().unwrap().len();
        let mut src = dds::FileSource { file: f, len };
        let t = Instant::now();
        let h = dds::read_header(&mut src).unwrap();
        let dec = dds::decode_preview(
            &mut src,
            &h,
            dds::DecodeOptions {
                size: 2048,
                view: dds::View::Rgb,
                face: None,
                exact: false,
            },
        )
        .unwrap();
        say!(
            "   texture {tex} [{to}] {}×{} {}; preview {}×{} (mip {}) decoded in {} ms",
            h.width,
            h.height,
            h.format.name(),
            dec.image.width,
            dec.image.height,
            dec.mip,
            ms(t)
        );
        let (iw, ih) = (dec.image.width as usize, dec.image.height as usize);
        let mut rgb: Vec<u8> = dec
            .image
            .data
            .chunks_exact(4)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        let Some(wk) = world_key(world) else { continue };
        let wk = &wk;
        let to_px = |x: f32, y: f32| -> (f64, f64) {
            let u = au * f64::from(x) + bu;
            let v = av * f64::from(y) + bv;
            (u * iw as f64, v * ih as f64)
        };
        let mut drawn = 0;
        for ((w, gx, gy), a) in &agg {
            if w != wk {
                continue;
            }
            let Some(col) = class_colour(cell_class(a, plugins_in(a))) else {
                continue;
            };
            let (x0, y0) = to_px(*gx as f32 * CELL_UNITS, (*gy + 1) as f32 * CELL_UNITS);
            let (x1, y1) = to_px((*gx + 1) as f32 * CELL_UNITS, *gy as f32 * CELL_UNITS);
            let (xa, xb) = (
                x0.min(x1).floor().max(0.0) as usize,
                x0.max(x1).ceil().min(iw as f64) as usize,
            );
            let (ya, yb) = (
                y0.min(y1).floor().max(0.0) as usize,
                y0.max(y1).ceil().min(ih as f64) as usize,
            );
            for yy in ya..yb {
                for xx in xa..xb {
                    let i = (yy * iw + xx) * 3;
                    for c in 0..3 {
                        rgb[i + c] = (f32::from(rgb[i + c]) * 0.55 + col[c] * 0.45) as u8;
                    }
                }
            }
            drawn += 1;
        }
        let path = out_dir.join(format!("{}-paper-conflicts.png", fold(world)));
        write_png(&path, iw as u32, ih as u32, &rgb);
        say!("   overlay: {drawn} cells drawn → {}", path.display());
    }

    // Relief of Tamriel from the winning LAND.
    if let Some(wk) = tam {
        let wk = &wk;
        let t = Instant::now();
        let cells = &tam_heights;
        let (x0, x1) = (
            cells.keys().map(|g| g.0).min().unwrap(),
            cells.keys().map(|g| g.0).max().unwrap(),
        );
        let (y0, y1) = (
            cells.keys().map(|g| g.1).min().unwrap(),
            cells.keys().map(|g| g.1).max().unwrap(),
        );
        let wi = &world_info[wk];
        let def_land = wi.dnam.map_or(-2048.0, |d| d[0]);
        let def_water = wi.dnam.map_or(0.0, |d| d[1]);
        // Water per cell: the winning CELL's XCLW.
        let mut water: HashMap<(i32, i32), f32> = HashMap::new();
        for &(_, e) in &groups {
            let w = rec(entries[e - 1].1, entries[e - 1].2);
            if w.kind == Kind::Cell && wkey(entries[e - 1].1, w) == *wk {
                if let (Some(g), Some(h)) = (w.grid, w.water) {
                    if h.is_finite() && h.abs() < 1e7 {
                        water.insert(g, h);
                    }
                }
            }
        }
        for px in [32usize, 8] {
            let cw = (x1 - x0 + 1) as usize;
            let ch = (y1 - y0 + 1) as usize;
            let (w, h) = (cw * px, ch * px);
            let step = 32 / px;
            let mut hm = vec![def_land; w * h];
            for (&(gx, gy), hs) in cells {
                for r in 0..px {
                    for c in 0..px {
                        let v = hs[(r * step) * 33 + c * step] * 8.0;
                        let ix = (gx - x0) as usize * px + c;
                        let iy = (y1 - gy) as usize * px + (px - 1 - r);
                        hm[iy * w + ix] = v;
                    }
                }
            }
            let spacing = 4096.0 / px as f32;
            let mut rgb = vec![0u8; w * h * 3];
            for y in 0..h {
                for x in 0..w {
                    let at = |xx: usize, yy: usize| hm[yy.min(h - 1) * w + xx.min(w - 1)];
                    let dzdx = (at(x + 1, y) - at(x.saturating_sub(1), y)) / (2.0 * spacing);
                    let dzdy = (at(x, y.saturating_sub(1)) - at(x, y + 1)) / (2.0 * spacing);
                    let nrm = (dzdx * dzdx + dzdy * dzdy + 1.0).sqrt();
                    let (lx, ly, lz) = (-0.5f32, 0.5f32, 0.707f32);
                    let shade = ((-dzdx * lx - dzdy * ly + lz) / nrm).clamp(0.0, 1.0);
                    let gx = x0 + (x / px) as i32;
                    let gy = y1 - (y / px) as i32;
                    let wl = water.get(&(gx, gy)).copied().unwrap_or(def_water);
                    let z = hm[y * w + x];
                    let base_col: [f32; 3] = if z < wl {
                        [70.0, 110.0, 150.0]
                    } else {
                        let t = ((z - wl) / 30000.0).clamp(0.0, 1.0);
                        [120.0 + 110.0 * t, 135.0 + 90.0 * t, 95.0 + 140.0 * t]
                    };
                    let k = 0.45 + 0.75 * shade;
                    let mut col = [base_col[0] * k, base_col[1] * k, base_col[2] * k];
                    if px == 8 {
                        if let Some(a) = agg.get(&(*wk, gx, gy)) {
                            let tint = class_colour(cell_class(a, plugins_in(a)));
                            if let Some(tc) = tint {
                                for c in 0..3 {
                                    col[c] = col[c] * 0.55 + tc[c] * 0.45;
                                }
                            }
                        }
                    }
                    let i = (y * w + x) * 3;
                    for c in 0..3 {
                        rgb[i + c] = col[c].clamp(0.0, 255.0) as u8;
                    }
                }
            }
            let path = out_dir.join(if px == 32 {
                "tamriel-relief-32px.png".to_string()
            } else {
                "tamriel-relief-8px-conflicts.png".to_string()
            });
            let tr = ms(t);
            write_png(&path, w as u32, h as u32, &rgb);
            say!(
                "Relief Tamriel {px} px/cell: {w}×{h}, cells x {x0}..{x1}, y {y0}..{y1}; render {tr} ms, png total {} ms → {}",
                ms(t),
                path.display()
            );
        }
    }

    say!("total {} ms; final memory {:?} MiB", ms(t_all), mem());

    // ------------------------------------------------------------------ read-only check
    let after: Vec<_> = watched.iter().map(|d| stamp(d)).collect();
    let top_after = stamp_top(&inst.dir);
    assert_eq!(before, after, "profile / overwrite changed");
    assert_eq!(top_before, top_after, "instance top-level files changed");
    say!(
        "read-only check: profile ({} files), overwrite ({} files), {} top-level files unchanged",
        before[0].len(),
        before[1].len(),
        top_before.len()
    );
    fs::write(out_dir.join("report.txt"), &rep).unwrap();
}
