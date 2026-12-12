//! Content hashes: XXH3-128 of the first and last 64 KiB (a cheap first sort), BLAKE3 of the
//! whole file (the group key). Reads never block anyone (share read + write + delete).

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use crate::fsops;

/// Bytes read from each end for the partial hash.
pub const PART: u64 = 64 * 1024;

/// A BLAKE3 digest.
pub type Digest = [u8; 32];

pub fn hex(d: &Digest) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex(s: &str) -> Option<Digest> {
    if s.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// The group id of a content: `<first 16 hex of BLAKE3>-<size>`.
pub fn group_id(full: &Digest, size: u64) -> String {
    format!("{}-{size}", &hex(full)[..16])
}

/// What one partial read found.
#[derive(Debug, Clone, Copy)]
pub struct Partial {
    pub xxh: u128,
    /// The whole file was read (≤ 128 KiB): its BLAKE3 too.
    pub full: Option<Digest>,
    pub bytes: u64,
}

/// The partial hash of a file of `size` bytes. `Ok(None)`: the file is not `size` bytes any
/// more (changed under us).
pub fn partial(p: &Path, size: u64) -> io::Result<Option<Partial>> {
    let mut f = fsops::open_read(p)?;
    if f.metadata()?.len() != size {
        return Ok(None);
    }
    if size <= 2 * PART {
        let mut buf = Vec::with_capacity(size as usize);
        f.read_to_end(&mut buf)?;
        if buf.len() as u64 != size {
            return Ok(None);
        }
        return Ok(Some(Partial {
            xxh: twox_hash::XxHash3_128::oneshot(&buf),
            full: Some(*blake3::hash(&buf).as_bytes()),
            bytes: size,
        }));
    }
    let mut buf = vec![0u8; (2 * PART) as usize];
    f.read_exact(&mut buf[..PART as usize])?;
    f.seek(SeekFrom::Start(size - PART))?;
    f.read_exact(&mut buf[PART as usize..])?;
    Ok(Some(Partial {
        xxh: twox_hash::XxHash3_128::oneshot(&buf),
        full: None,
        bytes: 2 * PART,
    }))
}

/// BLAKE3 of a whole file of `size` bytes (`Ok(None)`: the size differs, or `stop` asked to
/// stop between chunks).
pub fn full(p: &Path, size: u64, stop: &dyn Fn() -> bool) -> io::Result<Option<Digest>> {
    let f = fsops::open_read(p)?;
    full_of(f, size, stop)
}

/// BLAKE3 of an open file read from its current position to the end.
pub fn full_of(mut f: File, size: u64, stop: &dyn Fn() -> bool) -> io::Result<Option<Digest>> {
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        if stop() {
            return Ok(None);
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        total += n as u64;
    }
    if total != size {
        return Ok(None);
    }
    Ok(Some(*h.finalize().as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip_and_group_id() {
        let d = *blake3::hash(b"abc").as_bytes();
        assert_eq!(from_hex(&hex(&d)), Some(d));
        assert_eq!(group_id(&d, 42), format!("{}-42", &hex(&d)[..16]));
        assert_eq!(from_hex("zz"), None);
    }
}
