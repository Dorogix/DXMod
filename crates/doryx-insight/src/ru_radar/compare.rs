//! «Русификатор-радар», stage C (design note §3.5, decisions §8): the structural comparison of a
//! translation plugin with the build's copy of the same plugin.
//!
//! One streaming pass per plugin ([`shape`]) keeps the TES4 facts (flags, masters, the HEDR
//! record count) and, for every record (records inside groups included, every type), its FormID,
//! type and a hash of what is not text:
//! - the record flags without the compression bit (deleted, persistent, initially disabled…
//!   count; the compression bit, the form version and the version-control fields of the header
//!   are noise);
//! - every subrecord of the inflated body, in order, except the text subrecords
//!   ([`is_text_sub`]): the radar's visible text (`FULL`, `DESC`, `INFO NAM1/RNAM`,
//!   `QUST CNAM/NNAM`, `MESG ITXT`, `MGEF DNAM`, `BOOK CNAM`, `ACTI/FLOR RNAM`, `NPC_ SHRT`) plus
//!   the other lstrings a translator changes (`PERK EPF2`, `REGN RDMP`, `WOOP TNAM`, `BPTD BPTN`,
//!   `AVIF ANAM`, `FACT MNAM/FNAM`, string `GMST DATA`). A text subrecord holds an lstring id in a
//!   localized plugin and the text itself in a delocalized one; both are left out, so a localized
//!   original and a delocalized translation compare equal.
//!
//! The TES4 header is not a record of the set: its localized / light flags, author and description
//! never count as non-text differences; masters and the HEDR count are compared on their own.
//! FormIDs are compared through the master names (case-insensitive), so a different master list
//! still gives a meaningful record-set answer.
//!
//! Untrusted input: sizes are checked against the file, compressed records are inflated with a
//! cap, nothing panics; a damaged file gives `complete = false`.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hasher};
use std::io::{BufReader, Read, Seek, SeekFrom};

use super::text::{self, decode, text_sub};
use super::walk::subrecords;

/// TES4 flag: master (ESM).
pub const FLAG_MASTER: u32 = 0x1;
/// TES4 flag: localized (text in `strings\…`).
pub const FLAG_LOCALIZED: u32 = 0x80;
/// TES4 flag: light (ESL).
pub const FLAG_LIGHT: u32 = 0x200;
const FLAG_COMPRESSED: u32 = 0x0004_0000;
/// The biggest record body read (stored bytes); a bigger one is hashed by its size only.
const MAX_RECORD: u64 = 64 << 20;
/// The biggest inflated record body.
const MAX_INFLATED: usize = 64 << 20;
/// Record types listed in [`Comparison::diff_types`].
pub const DIFF_TYPES: usize = 8;

/// The master slot of a record the plugin adds itself.
pub const OWN: u16 = u16::MAX;

/// One record: (master slot or [`OWN`], object id, type) and its non-text hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RecordSig {
    pub master: u16,
    pub id: u32,
    pub ty: [u8; 4],
    pub hash: u64,
}

/// What [`shape`] read of one plugin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginShape {
    /// A TES4 header was read.
    pub ok: bool,
    /// The whole file was walked without a format error.
    pub complete: bool,
    /// TES4 record flags.
    pub flags: u32,
    pub masters: Vec<String>,
    /// HEDR «number of records» (`None` without a HEDR).
    pub hedr_records: Option<u32>,
    /// Every record, file order.
    pub records: Vec<RecordSig>,
}

impl PluginShape {
    /// The TES4 light flag (an `.esl` file is light by its extension as well).
    pub fn light_flag(&self) -> bool {
        self.flags & FLAG_LIGHT != 0
    }

    pub fn localized(&self) -> bool {
        self.flags & FLAG_LOCALIZED != 0
    }

    pub fn master_flag(&self) -> bool {
        self.flags & FLAG_MASTER != 0
    }
}

/// A text subrecord of a record of type `ty` (left out of the non-text hash). `edid`: the record's
/// editor id, for `GMST` (only string settings, `s…`, hold text in `DATA`).
pub fn is_text_sub(ty: &[u8; 4], sub: &[u8; 4], edid: Option<&[u8]>) -> bool {
    if text_sub(ty, sub).is_some() {
        return true;
    }
    match (ty, sub) {
        (b"PERK", b"EPF2")
        | (b"REGN", b"RDMP")
        | (b"WOOP", b"TNAM")
        | (b"BPTD", b"BPTN")
        | (b"AVIF", b"ANAM") => true,
        (b"FACT", b"MNAM") | (b"FACT", b"FNAM") => true,
        (b"GMST", b"DATA") => edid.is_some_and(|e| e.first() == Some(&b's')),
        _ => false,
    }
}

fn le32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at.checked_add(4)?)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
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

/// The non-text hash of one record body (already inflated).
pub fn record_hash(ty: &[u8; 4], flags: u32, body: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    h.write_u32(flags & !FLAG_COMPRESSED);
    let edid = if ty == b"GMST" {
        subrecords(body).find(|(s, _)| s == b"EDID").map(|(_, d)| d)
    } else {
        None
    };
    for (sub, d) in subrecords(body) {
        if is_text_sub(ty, &sub, edid) {
            continue;
        }
        h.write(&sub);
        h.write_u32(d.len() as u32);
        h.write(d);
    }
    h.finish()
}

/// Reads a plugin from a reader (a file, or bytes in a `Cursor`).
pub fn shape<R: Read + Seek>(reader: R) -> PluginShape {
    let mut out = PluginShape::default();
    let mut r = BufReader::with_capacity(256 << 10, reader);
    let len = match r
        .seek(SeekFrom::End(0))
        .and_then(|l| r.seek(SeekFrom::Start(0)).map(|_| l))
    {
        Ok(l) => l,
        Err(_) => return out,
    };
    let mut head = [0u8; 24];
    if read_full(&mut r, &mut head).unwrap_or(0) < 24 || &head[0..4] != b"TES4" {
        return out;
    }
    let hsize = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
    if 24 + hsize > len || hsize > MAX_RECORD {
        return out;
    }
    let mut hbody = vec![0u8; hsize as usize];
    if read_full(&mut r, &mut hbody).unwrap_or(0) < hbody.len() {
        return out;
    }
    out.ok = true;
    out.flags = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);
    for (ty, d) in subrecords(&hbody) {
        match &ty {
            b"MAST" => out.masters.push(decode(d).into_owned()),
            b"HEDR" => out.hedr_records = le32(d, 4),
            _ => {}
        }
    }
    let masters = out.masters.len();
    let mut pos = 24 + hsize;
    let mut buf: Vec<u8> = Vec::new();
    let mut complete = true;
    while pos < len {
        if read_full(&mut r, &mut head).unwrap_or(0) < 24 {
            complete = false;
            break;
        }
        pos += 24;
        let mut ty = [0u8; 4];
        ty.copy_from_slice(&head[0..4]);
        let size = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        if &ty == b"GRUP" {
            // Groups are transparent: their records follow.
            if size < 24 || pos - 24 + size > len {
                complete = false;
                break;
            }
            continue;
        }
        if pos + size > len {
            complete = false;
            break;
        }
        let flags = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);
        let form = u32::from_le_bytes([head[12], head[13], head[14], head[15]]);
        let mi = (form >> 24) as usize;
        let master = if mi < masters { mi as u16 } else { OWN };
        let hash = if size > MAX_RECORD {
            if r.seek_relative(size as i64).is_err() {
                complete = false;
                break;
            }
            let mut h = DefaultHasher::new();
            h.write_u64(size);
            h.finish()
        } else {
            buf.resize(size as usize, 0);
            if read_full(&mut r, &mut buf).unwrap_or(0) < buf.len() {
                complete = false;
                break;
            }
            if flags & FLAG_COMPRESSED != 0 {
                match inflate(&buf) {
                    Some(body) => record_hash(&ty, flags, &body),
                    None => {
                        complete = false;
                        record_hash(&ty, flags, &buf)
                    }
                }
            } else {
                record_hash(&ty, flags, &buf)
            }
        };
        pos += size;
        out.records.push(RecordSig {
            master,
            id: form & 0x00FF_FFFF,
            ty,
            hash,
        });
    }
    out.complete = complete;
    out
}

/// Reads a plugin file.
pub fn shape_file(path: &std::path::Path) -> std::io::Result<PluginShape> {
    Ok(shape(std::fs::File::open(path)?))
}

/// Reads plugin bytes.
pub fn shape_bytes(data: &[u8]) -> PluginShape {
    shape(std::io::Cursor::new(data))
}

/// The masters of a plugin file (its TES4 header only); `None` when it is not a plugin.
pub fn header_masters(path: &std::path::Path) -> Option<Vec<String>> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 24];
    f.read_exact(&mut head).ok()?;
    if &head[0..4] != b"TES4" {
        return None;
    }
    let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
    if size > MAX_RECORD {
        return None;
    }
    let mut body = Vec::with_capacity(size as usize);
    f.take(size).read_to_end(&mut body).ok()?;
    Some(
        subrecords(&body)
            .filter(|(t, _)| t == b"MAST")
            .map(|(_, d)| decode(d).into_owned())
            .collect(),
    )
}

/// What [`compare`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comparison {
    /// Same master names in the same order (case-insensitive).
    pub masters_same: bool,
    /// Same HEDR record count: reported only, the record set decides ([`Comparison::verdict`]).
    pub record_count_same: bool,
    /// Same records (FormID through the master names + type), each as often.
    pub record_set_same: bool,
    /// Records only in the original / only in the translation.
    pub only_original: u32,
    pub only_translation: u32,
    /// Records of both whose non-text hash differs.
    pub non_text_diff: u32,
    /// Their types, most first (≤ [`DIFF_TYPES`]).
    pub diff_types: Vec<String>,
}

impl Comparison {
    /// The strictest verdict of the comparison.
    pub fn verdict(&self) -> super::RuCheckVerdict {
        use super::RuCheckVerdict as V;
        if !self.masters_same {
            V::OtherMasters
        } else if !self.record_set_same {
            V::OtherVersion
        } else if self.non_text_diff > 0 {
            V::TextPlus
        } else {
            V::SameVersion
        }
    }
}

/// Compares a translation with the build's copy.
pub fn compare(original: &PluginShape, translation: &PluginShape) -> Comparison {
    let masters_same = original.masters.len() == translation.masters.len()
        && original
            .masters
            .iter()
            .zip(&translation.masters)
            .all(|(a, b)| a.eq_ignore_ascii_case(b));
    // The translation's master slots in the original's numbering (unknown masters get slots past
    // the original's list).
    let by_name: HashMap<String, u16> = original
        .masters
        .iter()
        .enumerate()
        .map(|(i, m)| (m.to_ascii_lowercase(), i as u16))
        .collect();
    let mut next = original.masters.len() as u16;
    let slots: Vec<u16> = translation
        .masters
        .iter()
        .map(|m| match by_name.get(&m.to_ascii_lowercase()) {
            Some(s) => *s,
            None => {
                let s = next.min(OWN - 1);
                next = next.saturating_add(1);
                s
            }
        })
        .collect();
    let mut a: Vec<RecordSig> = original.records.clone();
    let mut b: Vec<RecordSig> = translation
        .records
        .iter()
        .map(|r| RecordSig {
            master: if r.master == OWN {
                OWN
            } else {
                slots.get(r.master as usize).copied().unwrap_or(OWN - 1)
            },
            ..*r
        })
        .collect();
    a.sort_unstable();
    b.sort_unstable();
    let key = |r: &RecordSig| (r.master, r.id, r.ty);
    let (mut i, mut j) = (0usize, 0usize);
    let (mut only_a, mut only_b, mut diff) = (0u32, 0u32, 0u32);
    let mut types: HashMap<[u8; 4], u32> = HashMap::new();
    // Equal keys pair up in hash order; a pair with different hashes is a non-text difference.
    while i < a.len() || j < b.len() {
        match (a.get(i), b.get(j)) {
            (Some(x), Some(y)) if key(x) == key(y) => {
                let k = key(x);
                let (si, sj) = (i, j);
                while i < a.len() && key(&a[i]) == k {
                    i += 1;
                }
                while j < b.len() && key(&b[j]) == k {
                    j += 1;
                }
                let (xa, xb) = (&a[si..i], &b[sj..j]);
                let common = xa.len().min(xb.len());
                only_a += (xa.len() - common) as u32;
                only_b += (xb.len() - common) as u32;
                // Hashes of the same key present on both sides count as equal.
                let mut hb: Vec<u64> = xb.iter().map(|r| r.hash).collect();
                let mut unmatched = 0u32;
                for r in xa {
                    match hb.iter().position(|h| *h == r.hash) {
                        Some(p) => {
                            hb.swap_remove(p);
                        }
                        None => unmatched += 1,
                    }
                }
                let d = unmatched.min(common as u32);
                if d > 0 {
                    diff += d;
                    *types.entry(k.2).or_default() += d;
                }
            }
            (Some(x), Some(y)) if key(x) < key(y) => {
                only_a += 1;
                i += 1;
            }
            (Some(_), Some(_)) => {
                only_b += 1;
                j += 1;
            }
            (Some(_), None) => {
                only_a += 1;
                i += 1;
            }
            (None, Some(_)) => {
                only_b += 1;
                j += 1;
            }
            (None, None) => break,
        }
    }
    let mut t: Vec<([u8; 4], u32)> = types.into_iter().collect();
    t.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    Comparison {
        masters_same,
        record_count_same: original.hedr_records == translation.hedr_records,
        record_set_same: only_a == 0 && only_b == 0,
        only_original: only_a,
        only_translation: only_b,
        non_text_diff: diff,
        diff_types: t
            .into_iter()
            .take(DIFF_TYPES)
            .map(|(ty, _)| text::type_str(&ty))
            .collect(),
    }
}
