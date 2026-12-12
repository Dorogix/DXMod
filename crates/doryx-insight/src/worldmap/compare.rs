//! The subrecord compare of undecided versions (§1.3, §2.2 #4): a version is re-read by its
//! offset, every subrecord is made comparable across plugins and hashed, then the version's own
//! changes (against the state its masters had) are looked up in the winner.
//!
//! Made comparable (noise of §1.3):
//! - FormIDs at the known places become load-order keys: plugins list their masters in different
//!   orders, so the same form is written differently (`XCLR`, `XLCN`, `XCWT`, … in `CELL`;
//!   `BTXT` / `ATXT` in `LAND`; the world / parent cell in `NVNM`; `NAME`, `XESP`, `XOWN`, `XLKR`,
//!   `XLRT`, `XAPR`, the lock's key in `XLOC`, the room marker's `LNAM` / `INAM`, … in
//!   references). Unknown FormID fields (script properties in `VMAD`, …) are compared raw;
//! - `XCLR` region lists are sets (sorted);
//! - padding: the unused byte of `ATXT` / `BTXT`, the 2 unused bytes of each `VTXT` entry (and,
//!   in [`super::walk::mask_noise`], the junk bits of `XCLC` and the padding after `VHGT`);
//! - floats: reference positions to 0.01 unit, rotations to 0.0001 rad, scale and layer opacity
//!   to 0.0001;
//! - derived data is never an edit of its own: `LAND` `VNML`, `CELL` `TVDT` / `MHDT`.
//!
//! The navmesh is split into its geometry (`NVGE`: vertices + triangles) and the rest (`NVNM`:
//! links, doors, cover, grid). Repeated subrecords are matched by their order. The header flags
//! (deleted, initially disabled, persistent…) count as the pseudo subrecord `FLAG`.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use super::walk::{
    F_COMPRESSED, Kind, MAX_RECORD, f32_at, hash64, inflate, le32, mask_noise, subrecords,
};

/// Subrecord hashes of one version: (type, occurrence, hash), sorted.
pub(crate) type Subs = Vec<([u8; 4], u16, u64)>;

/// Reads the record at `offset` of `f` (header + body, inflated): (type, header flags, body).
pub(crate) fn read_record(f: &mut File, offset: u64) -> Option<([u8; 4], u32, u32, Vec<u8>)> {
    let mut head = [0u8; 24];
    f.seek(SeekFrom::Start(offset)).ok()?;
    f.read_exact(&mut head).ok()?;
    let size = u64::from(le32(&head, 4)?);
    let flags = le32(&head, 8)?;
    let form = le32(&head, 12)?;
    if size > MAX_RECORD || &head[0..4] == b"GRUP" {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    f.read_exact(&mut buf).ok()?;
    let ty = [head[0], head[1], head[2], head[3]];
    let body = if flags & F_COMPRESSED != 0 {
        inflate(&buf)?
    } else {
        buf
    };
    Some((ty, flags, form, body))
}

/// The subrecord hashes of the version at `offset`; `remap` turns a file-local FormID into a
/// load-order key.
pub(crate) fn read_subs(f: &mut File, offset: u64, remap: &dyn Fn(u32) -> u64) -> Option<Subs> {
    let (rty, flags, _, mut body) = read_record(f, offset)?;
    Some(subs_of(&rty, flags, &mut body, remap))
}

/// The subrecord hashes of a record body (masked in place).
pub(crate) fn subs_of(
    rty: &[u8; 4],
    flags: u32,
    body: &mut [u8],
    remap: &dyn Fn(u32) -> u64,
) -> Subs {
    mask_noise(rty, body);
    let mut out: Subs = Vec::new();
    let mut seen: Vec<([u8; 4], u16)> = Vec::new();
    for (ty, d) in subrecords(body) {
        for (pty, pd) in norm_sub(rty, &ty, d, remap) {
            let n = match seen.iter_mut().find(|s| s.0 == pty) {
                Some(s) => {
                    s.1 += 1;
                    s.1
                }
                None => {
                    seen.push((pty, 0));
                    0
                }
            };
            out.push((pty, n, hash64(&pd, 7)));
        }
    }
    out.push((*b"FLAG", 0, u64::from(flags & !F_COMPRESSED)));
    out.sort_unstable();
    out
}

/// A subrecord made comparable across plugins (see the module notes).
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
            if d.len() < 20 || tri_at.saturating_add(4) > d.len() {
                return one(d.to_vec());
            }
            let nt = le32(d, tri_at).unwrap_or(0) as usize;
            let geo_end = tri_at
                .saturating_add(4)
                .saturating_add(nt.saturating_mul(16))
                .min(d.len());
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
            v.extend_from_slice(&d[24..]);
            one(v)
        }
        (_, b"XSCL") if d.len() >= 4 => one(((f32_at(d, 0).unwrap_or(1.0) * 10000.0).round()
            as i64)
            .to_le_bytes()
            .to_vec()),
        (
            _,
            b"NAME" | b"XESP" | b"XOWN" | b"XEZN" | b"XLRL" | b"XEMI" | b"XNDP" | b"XTEL" | b"XMBR"
            | b"XLIB" | b"XLRM" | b"XATR" | b"XSPC" | b"XLCN" | b"XLTW" | b"XHOR" | b"LNAM"
            | b"INAM",
        ) => one(forms_at(&[0])),
        // Lock: level, 3 unused bytes, the key, flags.
        (_, b"XLOC") if d.len() >= 8 => one(forms_at(&[4])),
        (_, b"XLKR" | b"XPOD") => one(forms_at(&[0, 4])),
        (_, b"XLRT") => one(forms_stride(4, false)),
        (_, b"XAPR" | b"XPWR") => one(forms_stride(8, false)),
        _ => one(d.to_vec()),
    }
}

/// Subrecords recomputed by the CK or LOD tools: never an edit of their own.
fn derived(kind: Kind, ty: &[u8; 4]) -> bool {
    matches!(
        (kind, ty),
        (Kind::Land, b"VNML") | (Kind::Cell, b"TVDT" | b"MHDT")
    )
}

/// What a compare decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decision {
    /// No own change against its masters' state.
    NoEdit,
    /// Every own change has its value in the winner.
    Merged,
    /// These own changes (subrecord types, sorted, unique) are not in the winner.
    Lost(Vec<[u8; 4]>),
}

fn get(s: &Subs, k: ([u8; 4], u16)) -> Option<u64> {
    s.binary_search_by(|x| (x.0, x.1).cmp(&k))
        .ok()
        .map(|i| s[i].2)
}

/// Decides a non-winning version: `loser`'s changes against `mstate` (the latest version among
/// its masters; `None` = no such version: everything is its own), looked up in `winner`.
pub(crate) fn decide(kind: Kind, loser: &Subs, mstate: Option<&Subs>, winner: &Subs) -> Decision {
    let empty = Subs::new();
    let mstate = mstate.unwrap_or(&empty);
    let mut keys: Vec<([u8; 4], u16)> = loser
        .iter()
        .chain(mstate.iter())
        .map(|x| (x.0, x.1))
        .collect();
    keys.sort_unstable();
    keys.dedup();
    let mut changed = false;
    let mut lost: Vec<[u8; 4]> = Vec::new();
    for k in keys {
        if derived(kind, &k.0) {
            continue;
        }
        let l = get(loser, k);
        if l == get(mstate, k) {
            continue;
        }
        changed = true;
        if get(winner, k) != l {
            lost.push(k.0);
        }
    }
    lost.sort_unstable();
    lost.dedup();
    if !changed {
        Decision::NoEdit
    } else if lost.is_empty() {
        Decision::Merged
    } else {
        Decision::Lost(lost)
    }
}
