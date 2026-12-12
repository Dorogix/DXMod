//! `index.bin`: one record per eligible file of the last scan — its path, stamps, identity and
//! hashes — so the next scan hashes only what changed and the plan works without a scan.
//! Binary and versioned; a record whose stamps or file id differ is hashed again; a damaged or
//! older file is ignored (rebuilt by the next scan).

use std::io;
use std::path::Path;

use crate::fsops::FileId;
use crate::hash::Digest;

const MAGIC: &[u8; 8] = b"DXDEDUP\x01";
/// Bump when the record layout or the hash rules change.
pub const VERSION: u32 = 1;

/// One eligible file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rec {
    /// `<mod folder>\<relative path>`, on-disk spelling, `\` separators.
    pub path: String,
    pub size: u64,
    /// FILETIME of the last write, creation; attributes; names of the file (read by handle).
    pub mtime: u64,
    pub ctime: u64,
    pub attrs: u32,
    pub nlink: u32,
    pub id: FileId,
    pub partial: Option<u128>,
    pub full: Option<Digest>,
}

impl Rec {
    /// The mod folder name and the path inside it.
    pub fn split(&self) -> (&str, &str) {
        self.path.split_once('\\').unwrap_or((&self.path, ""))
    }
}

fn put_u32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn put_u64(v: &mut Vec<u8>, x: u64) {
    v.extend_from_slice(&x.to_le_bytes());
}

/// Serializes the records.
pub fn encode(recs: &[Rec]) -> Vec<u8> {
    let mut v = Vec::with_capacity(16 + recs.len() * 120);
    v.extend_from_slice(MAGIC);
    put_u32(&mut v, VERSION);
    put_u32(&mut v, recs.len() as u32);
    for r in recs {
        let p = r.path.as_bytes();
        put_u32(&mut v, p.len() as u32);
        v.extend_from_slice(p);
        put_u64(&mut v, r.size);
        put_u64(&mut v, r.mtime);
        put_u64(&mut v, r.ctime);
        put_u32(&mut v, r.attrs);
        put_u32(&mut v, r.nlink);
        put_u64(&mut v, r.id.vol);
        put_u64(&mut v, r.id.hi);
        put_u64(&mut v, r.id.lo);
        let flags = u8::from(r.partial.is_some()) | (u8::from(r.full.is_some()) << 1);
        v.push(flags);
        if let Some(x) = r.partial {
            v.extend_from_slice(&x.to_le_bytes());
        }
        if let Some(f) = &r.full {
            v.extend_from_slice(f);
        }
    }
    let sum = twox_hash::XxHash3_128::oneshot(&v);
    v.extend_from_slice(&sum.to_le_bytes());
    v
}

struct Reader<'a> {
    d: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.d.get(self.at..end)?;
        self.at = end;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

/// Reads records; `None` for a missing, damaged or older file.
pub fn decode(d: &[u8]) -> Option<Vec<Rec>> {
    if d.len() < 32 || &d[..8] != MAGIC {
        return None;
    }
    let (body, sum) = d.split_at(d.len() - 16);
    if twox_hash::XxHash3_128::oneshot(body).to_le_bytes() != sum {
        return None;
    }
    let mut r = Reader { d: body, at: 8 };
    if r.u32()? != VERSION {
        return None;
    }
    let n = r.u32()? as usize;
    let mut out = Vec::with_capacity(n.min(1 << 22));
    for _ in 0..n {
        let len = r.u32()? as usize;
        let path = String::from_utf8(r.take(len)?.to_vec()).ok()?;
        let size = r.u64()?;
        let mtime = r.u64()?;
        let ctime = r.u64()?;
        let attrs = r.u32()?;
        let nlink = r.u32()?;
        let id = FileId { vol: r.u64()?, hi: r.u64()?, lo: r.u64()? };
        let flags = r.take(1)?[0];
        let partial = if flags & 1 != 0 { Some(u128::from_le_bytes(r.take(16)?.try_into().ok()?)) } else { None };
        let full = if flags & 2 != 0 { Some(r.take(32)?.try_into().ok()?) } else { None };
        out.push(Rec { path, size, mtime, ctime, attrs, nlink, id, partial, full });
    }
    (r.at == body.len()).then_some(out)
}

pub fn load(path: &Path) -> Option<Vec<Rec>> {
    decode(&std::fs::read(path).ok()?)
}

pub fn save(path: &Path, recs: &[Rec]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::store::write_atomic(path, &encode(recs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_damage() {
        let recs = vec![
            Rec {
                path: "Мод A\\textures\\a.dds".into(),
                size: 70_000,
                mtime: 1,
                ctime: 2,
                attrs: 0x20,
                nlink: 1,
                id: FileId { vol: 9, hi: 0, lo: 77 },
                partial: Some(u128::MAX - 5),
                full: Some([3u8; 32]),
            },
            Rec {
                path: "B\\x.nif".into(),
                size: 1 << 20,
                mtime: 5,
                ctime: 6,
                attrs: 0,
                nlink: 2,
                id: FileId { vol: 9, hi: 1, lo: 78 },
                partial: None,
                full: None,
            },
        ];
        let d = encode(&recs);
        assert_eq!(decode(&d).unwrap(), recs);
        let mut bad = d.clone();
        bad[20] ^= 1;
        assert!(decode(&bad).is_none());
        assert!(decode(&d[..d.len() - 1]).is_none());
        assert_eq!(recs[0].split(), ("Мод A", "textures\\a.dds"));
    }
}
