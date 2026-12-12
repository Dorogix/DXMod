//! BSDIFF40 binary patches: the format of bsdiff 4.x (Colin Percival) that Vortex collections
//! carry as `patches\<mod>\<file>.diff` (made by HDiffPatch `-BSD`, earlier by bsdiff-node; both
//! write plain bsdiff 4.x).
//!
//! A patch:
//! ```text
//! 0    8  "BSDIFF40"
//! 8    8  X — length of the bzip2 control stream   (offtin)
//! 16   8  Y — length of the bzip2 diff stream      (offtin)
//! 24   8  size of the new file                     (offtin)
//! 32   X  bzip2(control): triples (add, copy, seek), 3 × 8 bytes offtin each
//! 32+X Y  bzip2(diff): `add` bytes, each added (mod 256) to the old byte at the same position
//! …       bzip2(extra): `copy` bytes taken as they are
//! ```
//! `offtin`: 8 bytes little-endian, the top bit of the last byte is the sign (sign and magnitude,
//! not two's complement).
//!
//! As `bspatch.c`: a diff byte is added only where the old position is inside the old file
//! (`0 ≤ oldpos < oldsize`), elsewhere it is taken as it is; `seek` moves the old position by any
//! amount, negative too. Every step is checked: the header against the patch's length, the new
//! size against [`MAX_NEW`], each length against what is left of the new file, every stream for
//! its end, the old position for an overflow, a control stream that stops advancing. The old file
//! is read where needed (never whole), the new one is written as it comes.

use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// The magic of a patch.
pub const MAGIC: &[u8; 8] = b"BSDIFF40";
/// The header's length.
pub const HEADER: usize = 32;
/// Largest new file a patch may make (2 GiB).
pub const MAX_NEW: u64 = 2 << 30;
/// Largest patch file read (Vortex refuses a patch bigger than a fifth of its file).
pub const MAX_PATCH: u64 = 1 << 30;
/// Bytes handled at a time.
const CHUNK: usize = 1 << 16;
/// Control triples in a row that move nothing (add = copy = 0) before the patch counts as broken.
const MAX_IDLE: u32 = 4096;

/// Why a patch was not applied.
#[derive(Debug)]
pub enum PatchError {
    /// No `BSDIFF40` header.
    NotBsdiff,
    /// The new file would be bigger than [`MAX_NEW`] (its size).
    TooBig(u64),
    /// The patch file is bigger than [`MAX_PATCH`] (its size).
    PatchTooBig(u64),
    /// The patch is damaged (what, Russian).
    Corrupt(&'static str),
    /// Reading the old file or writing the new one failed.
    Io(io::Error),
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatchError::NotBsdiff => write!(f, "это не патч BSDIFF40"),
            PatchError::TooBig(n) => write!(f, "новый файл слишком большой ({n} байт, предел — 2 ГиБ)"),
            PatchError::PatchTooBig(n) => write!(f, "файл патча слишком большой ({n} байт)"),
            PatchError::Corrupt(what) => write!(f, "патч повреждён: {what}"),
            PatchError::Io(e) => write!(f, "ошибка чтения или записи: {e}"),
        }
    }
}

impl std::error::Error for PatchError {}

impl From<io::Error> for PatchError {
    fn from(e: io::Error) -> PatchError {
        PatchError::Io(e)
    }
}

/// A number of the format: 8 bytes little-endian, sign in the top bit of the last byte.
pub fn offtin(b: [u8; 8]) -> i64 {
    let mut m = b;
    let negative = m[7] & 0x80 != 0;
    m[7] &= 0x7f;
    let y = u64::from_le_bytes(m) as i64;
    if negative { -y } else { y }
}

/// The bytes of `x` as [`offtin`] reads them (`i64::MIN` has no magnitude: it is written as
/// `-i64::MAX`).
pub fn offtout(x: i64) -> [u8; 8] {
    let mut b = x.unsigned_abs().min(i64::MAX as u64).to_le_bytes();
    if x < 0 {
        b[7] |= 0x80;
    }
    b
}

/// A patch's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// Length of the bzip2 control stream.
    pub ctrl_len: u64,
    /// Length of the bzip2 diff stream.
    pub diff_len: u64,
    /// Size of the new file.
    pub new_size: u64,
}

/// Reads and checks the header of `patch`: the magic, no negative number, both streams inside the
/// patch, the new size at most [`MAX_NEW`].
pub fn header(patch: &[u8]) -> Result<Header, PatchError> {
    if patch.len() < MAGIC.len() || &patch[..MAGIC.len()] != MAGIC {
        return Err(PatchError::NotBsdiff);
    }
    if patch.len() < HEADER {
        return Err(PatchError::Corrupt("заголовок обрезан"));
    }
    let num = |at: usize| offtin(patch[at..at + 8].try_into().expect("8 bytes"));
    let (x, y, n) = (num(8), num(16), num(24));
    if x < 0 || y < 0 || n < 0 {
        return Err(PatchError::Corrupt("в заголовке отрицательная длина"));
    }
    let (x, y, n) = (x as u64, y as u64, n as u64);
    let body = (patch.len() - HEADER) as u64;
    if x > body || y > body - x {
        return Err(PatchError::Corrupt("потоки длиннее самого патча"));
    }
    if n > MAX_NEW {
        return Err(PatchError::TooBig(n));
    }
    Ok(Header {
        ctrl_len: x,
        diff_len: y,
        new_size: n,
    })
}

/// Fills `buf` from a stream of the patch; its end or a broken bzip2 block is `what`.
fn fill(r: &mut impl Read, buf: &mut [u8], what: &'static str) -> Result<(), PatchError> {
    let mut at = 0;
    while at < buf.len() {
        match r.read(&mut buf[at..]) {
            Ok(0) => return Err(PatchError::Corrupt(what)),
            Ok(n) => at += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(PatchError::Corrupt("поток bzip2 повреждён")),
        }
    }
    Ok(())
}

/// Applies `patch` to the old file (`old`, `old_size` bytes) and writes the new file to `out`;
/// returns its size. On an error `out` holds a part of it (the caller throws it away).
pub fn apply<R: Read + Seek, W: Write>(old: &mut R, old_size: u64, patch: &[u8], out: &mut W) -> Result<u64, PatchError> {
    let h = header(patch)?;
    let ctrl_end = HEADER + h.ctrl_len as usize;
    let diff_end = ctrl_end + h.diff_len as usize;
    let mut ctrl = bzip2::bufread::BzDecoder::new(&patch[HEADER..ctrl_end]);
    let mut diff = bzip2::bufread::BzDecoder::new(&patch[ctrl_end..diff_end]);
    let mut extra = bzip2::bufread::BzDecoder::new(&patch[diff_end..]);
    let new_size = h.new_size;
    let mut newpos: u64 = 0;
    let mut oldpos: i64 = 0;
    // Where the old file's reader is (None: not known).
    let mut old_at: Option<u64> = None;
    let mut buf = vec![0u8; CHUNK];
    let mut obuf = vec![0u8; CHUNK];
    let mut idle = 0u32;
    while newpos < new_size {
        let mut t = [0u8; 24];
        fill(&mut ctrl, &mut t, "управляющий поток оборвался")?;
        let num = |at: usize| offtin(t[at..at + 8].try_into().expect("8 bytes"));
        let (add, copy, seek) = (num(0), num(8), num(16));
        if add < 0 || copy < 0 {
            return Err(PatchError::Corrupt("отрицательная длина в управляющем потоке"));
        }
        let (add, copy) = (add as u64, copy as u64);
        if add > new_size - newpos {
            return Err(PatchError::Corrupt("различия выходят за конец нового файла"));
        }
        let mut left = add;
        while left > 0 {
            let n = left.min(CHUNK as u64) as usize;
            fill(&mut diff, &mut buf[..n], "поток различий оборвался")?;
            // The part of [oldpos, oldpos + n) inside the old file.
            let a = i128::from(oldpos);
            let lo = a.max(0);
            let hi = (a + n as i128).min(i128::from(old_size));
            if lo < hi {
                let (lo, hi) = (lo as u64, hi as u64);
                if old_at != Some(lo) {
                    old.seek(SeekFrom::Start(lo))?;
                }
                let len = (hi - lo) as usize;
                old.read_exact(&mut obuf[..len]).map_err(|e| {
                    if e.kind() == io::ErrorKind::UnexpectedEof {
                        PatchError::Io(io::Error::new(io::ErrorKind::UnexpectedEof, "исходный файл короче, чем ожидалось"))
                    } else {
                        PatchError::Io(e)
                    }
                })?;
                old_at = Some(hi);
                let off = (i128::from(lo) - a) as usize;
                for (d, o) in buf[off..off + len].iter_mut().zip(&obuf[..len]) {
                    *d = d.wrapping_add(*o);
                }
            }
            out.write_all(&buf[..n])?;
            oldpos = oldpos
                .checked_add(n as i64)
                .ok_or(PatchError::Corrupt("смещение в исходном файле вне пределов"))?;
            newpos += n as u64;
            left -= n as u64;
        }
        if copy > new_size - newpos {
            return Err(PatchError::Corrupt("добавленные байты выходят за конец нового файла"));
        }
        let mut left = copy;
        while left > 0 {
            let n = left.min(CHUNK as u64) as usize;
            fill(&mut extra, &mut buf[..n], "поток добавленных байтов оборвался")?;
            out.write_all(&buf[..n])?;
            newpos += n as u64;
            left -= n as u64;
        }
        oldpos = oldpos
            .checked_add(seek)
            .ok_or(PatchError::Corrupt("смещение в исходном файле вне пределов"))?;
        if add == 0 && copy == 0 {
            idle += 1;
            if idle > MAX_IDLE {
                return Err(PatchError::Corrupt("управляющий поток не продвигается"));
            }
        } else {
            idle = 0;
        }
    }
    Ok(newpos)
}

/// [`apply`] in memory (tests, small files).
pub fn apply_bytes(old: &[u8], patch: &[u8]) -> Result<Vec<u8>, PatchError> {
    let mut out = Vec::new();
    apply(&mut io::Cursor::new(old), old.len() as u64, patch, &mut out)?;
    Ok(out)
}

/// Applies the patch file `diff` to `src` and writes the new file to `dest` (created; flushed to
/// the disk). `src` is never changed. On an error `dest` is removed. Returns the new size.
pub fn patch_file(src: &Path, diff: &Path, dest: &Path) -> Result<u64, PatchError> {
    let len = std::fs::metadata(diff)?.len();
    if len > MAX_PATCH {
        return Err(PatchError::PatchTooBig(len));
    }
    let mut patch = Vec::with_capacity(len as usize);
    File::open(diff)?.take(MAX_PATCH + 1).read_to_end(&mut patch)?;
    header(&patch)?;
    let f = File::open(src)?;
    let old_size = f.metadata()?.len();
    let mut old = BufReader::with_capacity(CHUNK, f);
    let r = (|| -> Result<u64, PatchError> {
        let mut w = BufWriter::with_capacity(1 << 20, File::create(dest)?);
        let n = apply(&mut old, old_size, &patch, &mut w)?;
        let file = w.into_inner().map_err(|e| PatchError::Io(e.into_error()))?;
        file.sync_all()?;
        Ok(n)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    r
}

/// The CRC-32 (IEEE, as zip and 7z list it) of `data`.
pub fn crc32(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

/// The CRC-32 (IEEE, as zip and 7z list it) of a file, read in chunks.
pub fn file_crc32(path: &Path) -> io::Result<u32> {
    let mut f = File::open(path)?;
    let mut h = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        match f.read(&mut buf) {
            Ok(0) => return Ok(h.finalize()),
            Ok(n) => h.update(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// A CRC-32 as a collection writes it: 8 hex digits, any case, an optional `0x`; `None`: not one.
pub fn parse_crc(s: &str) -> Option<u32> {
    let s = s.trim();
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    if s.is_empty() || s.len() > 8 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(s, 16).ok()
}

/// Test helpers: a BSDIFF40 writer from given control triples and streams.
#[cfg(any(test, feature = "test-bsdiff"))]
pub mod encode {
    use std::io::Write as _;

    use super::{MAGIC, offtout};

    /// `data` as one bzip2 stream.
    pub fn bz(data: &[u8]) -> Vec<u8> {
        let mut w = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::best());
        w.write_all(data).expect("bzip2 into memory");
        w.finish().expect("bzip2 into memory")
    }

    /// A patch of raw (already compressed) streams.
    pub fn raw(ctrl: &[u8], diff: &[u8], extra: &[u8], new_size: i64) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(MAGIC);
        p.extend_from_slice(&offtout(ctrl.len() as i64));
        p.extend_from_slice(&offtout(diff.len() as i64));
        p.extend_from_slice(&offtout(new_size));
        p.extend_from_slice(ctrl);
        p.extend_from_slice(diff);
        p.extend_from_slice(extra);
        p
    }

    /// A patch of control triples (add, copy, seek), the diff bytes and the extra bytes.
    pub fn patch(triples: &[(i64, i64, i64)], diff: &[u8], extra: &[u8], new_size: i64) -> Vec<u8> {
        let mut ctrl = Vec::new();
        for &(a, c, s) in triples {
            ctrl.extend_from_slice(&offtout(a));
            ctrl.extend_from_slice(&offtout(c));
            ctrl.extend_from_slice(&offtout(s));
        }
        raw(&bz(&ctrl), &bz(diff), &bz(extra), new_size)
    }

    /// The simplest patch of `old` into `new`: the common length as differences (`new - old`
    /// byte by byte), the rest of `new` as extra bytes.
    pub fn simple(old: &[u8], new: &[u8]) -> Vec<u8> {
        let common = old.len().min(new.len());
        let diff: Vec<u8> = (0..common).map(|i| new[i].wrapping_sub(old[i])).collect();
        let extra = &new[common..];
        patch(&[(common as i64, extra.len() as i64, 0)], &diff, extra, new.len() as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::encode::{bz, patch, raw, simple};
    use super::*;

    fn bad(r: Result<Vec<u8>, PatchError>) -> String {
        match r {
            Ok(v) => panic!("applied: {} bytes", v.len()),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn numbers_are_sign_and_magnitude() {
        assert_eq!(offtin([1, 0, 0, 0, 0, 0, 0, 0]), 1);
        assert_eq!(offtin([1, 0, 0, 0, 0, 0, 0, 0x80]), -1);
        assert_eq!(offtin([0, 0, 0, 0, 0, 0, 0, 0x80]), 0, "minus zero");
        assert_eq!(offtin([0x00, 0x28, 0, 0, 0, 0, 0, 0]), 10240);
        // −5119 of the Vortex test patch «10kb-1byte-native.diff».
        assert_eq!(offtin([0xff, 0x13, 0, 0, 0, 0, 0, 0x80]), -5119);
        assert_eq!(offtin([0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f]), i64::MAX);
        for x in [0, 1, -1, 255, -256, 1 << 40, -(1 << 40), i64::MAX, -i64::MAX] {
            assert_eq!(offtin(offtout(x)), x, "{x}");
        }
        assert_eq!(offtout(-1)[7], 0x80, "not two's complement");
    }

    #[test]
    fn simple_patches_make_the_new_file() {
        let old: Vec<u8> = (0..10_000u32).map(|i| (i * 7 % 251) as u8).collect();
        // Every byte +1 (as Vortex's «increment-byte» fixtures).
        let inc: Vec<u8> = old.iter().map(|b| b.wrapping_add(1)).collect();
        assert_eq!(apply_bytes(&old, &simple(&old, &inc)).unwrap(), inc);
        // Longer (extra bytes), shorter, the same, empty.
        let mut longer = old.clone();
        longer.extend_from_slice(b"tail of the new file");
        assert_eq!(apply_bytes(&old, &simple(&old, &longer)).unwrap(), longer);
        assert_eq!(apply_bytes(&old, &simple(&old, &old[..100])).unwrap(), &old[..100]);
        assert_eq!(apply_bytes(&old, &simple(&old, &old)).unwrap(), old);
        assert_eq!(apply_bytes(&old, &simple(&old, b"")).unwrap(), b"");
        assert_eq!(apply_bytes(b"", &simple(b"", b"brand new")).unwrap(), b"brand new");
        // Bigger than one chunk.
        let big_old: Vec<u8> = (0..200_000u32).map(|i| (i % 253) as u8).collect();
        let big_new: Vec<u8> = big_old.iter().rev().copied().collect();
        assert_eq!(apply_bytes(&big_old, &simple(&big_old, &big_new)).unwrap(), big_new);
    }

    #[test]
    fn triples_seek_back_and_out_of_the_old_file() {
        let old = b"0123456789".to_vec();
        // «012» from position 0, then «XY»; the seek (after the extra bytes) goes back 6 to −3.
        let triples = [(3, 2, -6), (2, 0, 7), (4, 0, 0)];
        let diff = [0, 0, 0, 1, 1, 0, b'a', b'b', 0];
        let new = apply_bytes(&old, &patch(&triples, &diff, b"XY", 11)).unwrap();
        assert_eq!(&new[..3], b"012");
        assert_eq!(&new[3..5], b"XY");
        // Positions −3 and −2 are outside the old file: the diff bytes as they are.
        assert_eq!(&new[5..7], &[1, 1]);
        // −1 + 7 = 6: four bytes from «6», the diff added to each.
        assert_eq!(&new[7..11], &[b'6', b'7'.wrapping_add(b'a'), b'8'.wrapping_add(b'b'), b'9']);
        // The Vortex fixture's shape: one triple (10240, 0, −5119), the extra stream empty.
        let old: Vec<u8> = vec![7u8; 10240];
        let mut d = vec![0u8; 10240];
        d[5000] = 1;
        let mut want = old.clone();
        want[5000] = 8;
        assert_eq!(apply_bytes(&old, &patch(&[(10240, 0, -5119)], &d, b"", 10240)).unwrap(), want);
    }

    #[test]
    fn damaged_patches_are_refused_with_a_reason() {
        let old = b"old file".to_vec();
        let good = simple(&old, b"new file!");
        assert_eq!(apply_bytes(&old, &good).unwrap(), b"new file!");
        // Not a patch at all, a cut header.
        assert_eq!(bad(apply_bytes(&old, b"PK\x03\x04 zip")), "это не патч BSDIFF40");
        assert_eq!(bad(apply_bytes(&old, b"BSD")), "это не патч BSDIFF40");
        assert!(bad(apply_bytes(&old, &good[..20])).contains("заголовок обрезан"));
        // The streams longer than the patch.
        let h = header(&good).unwrap();
        let cut = &good[..HEADER + (h.ctrl_len + h.diff_len) as usize - 1];
        assert!(bad(apply_bytes(&old, cut)).contains("потоки длиннее"));
        // A negative length in the header.
        let mut neg = good.clone();
        neg[15] |= 0x80;
        assert!(bad(apply_bytes(&old, &neg)).contains("отрицательная длина"));
        // A new file over 2 GiB.
        let huge = patch(&[], b"", b"", (MAX_NEW + 1) as i64);
        assert!(matches!(apply_bytes(&old, &huge), Err(PatchError::TooBig(n)) if n == MAX_NEW + 1));
        // The control stream ends early (the new file is longer than the triples make).
        assert!(bad(apply_bytes(&old, &patch(&[(3, 0, 0)], b"abc", b"", 10))).contains("управляющий поток оборвался"));
        // The diff / extra streams end early.
        assert!(bad(apply_bytes(&old, &patch(&[(5, 0, 0)], b"ab", b"", 5))).contains("поток различий оборвался"));
        assert!(bad(apply_bytes(&old, &patch(&[(0, 5, 0)], b"", b"ab", 5))).contains("поток добавленных байтов оборвался"));
        // Lengths past the end of the new file, negative lengths.
        assert!(bad(apply_bytes(&old, &patch(&[(6, 0, 0)], b"abcdef", b"", 5))).contains("различия выходят"));
        assert!(bad(apply_bytes(&old, &patch(&[(2, 6, 0)], b"ab", b"abcdef", 5))).contains("добавленные байты выходят"));
        assert!(bad(apply_bytes(&old, &patch(&[(-1, 0, 0)], b"", b"", 5))).contains("отрицательная длина в управляющем"));
        // A seek that overflows.
        assert!(bad(apply_bytes(&old, &patch(&[(1, 0, i64::MAX), (1, 0, 0)], b"ab", b"", 2))).contains("вне пределов"));
        // Broken bzip2 data in a stream.
        let mut junk = bz(b"some control bytes that are not valid at all, 24+");
        let mid = junk.len() / 2;
        junk[mid] ^= 0xff;
        junk[mid + 1] ^= 0x55;
        let broken = raw(&junk, &bz(b""), &bz(b""), 5);
        let e = bad(apply_bytes(&old, &broken));
        assert!(e.starts_with("патч повреждён"), "{e}");
        let not_bz = raw(b"not bzip2 at all", &bz(b""), &bz(b""), 5);
        assert!(bad(apply_bytes(&old, &not_bz)).contains("bzip2"));
        // A control stream that never moves.
        let idle = vec![(0, 0, 0); MAX_IDLE as usize + 2];
        assert!(bad(apply_bytes(&old, &patch(&idle, b"", b"", 1))).contains("не продвигается"));
    }

    #[test]
    fn files_are_patched_beside_and_the_crc_is_the_zip_one() {
        let dir = std::env::temp_dir().join(format!("dxmod-bspatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("a.esp");
        std::fs::write(&src, b"123456789").unwrap();
        assert_eq!(file_crc32(&src).unwrap(), 0xCBF4_3926);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(parse_crc("CBF43926"), Some(0xCBF4_3926));
        assert_eq!(parse_crc("cbf43926"), Some(0xCBF4_3926));
        assert_eq!(parse_crc("0x0000ABCD"), Some(0xABCD));
        assert_eq!(parse_crc(" abcd "), Some(0xABCD));
        for no in ["", "xyz", "123456789", "-1", "0x"] {
            assert_eq!(parse_crc(no), None, "{no:?}");
        }
        let diff = dir.join("a.esp.diff");
        std::fs::write(&diff, simple(b"123456789", b"987654321+")).unwrap();
        let out = dir.join("a.esp.new");
        assert_eq!(patch_file(&src, &diff, &out).unwrap(), 10);
        assert_eq!(std::fs::read(&out).unwrap(), b"987654321+");
        assert_eq!(std::fs::read(&src).unwrap(), b"123456789", "the source is never changed");
        // A broken patch leaves no new file.
        std::fs::write(&diff, patch(&[(3, 0, 0)], b"abc", b"", 10)).unwrap();
        std::fs::remove_file(&out).unwrap();
        assert!(patch_file(&src, &diff, &out).is_err());
        assert!(!out.exists());
        // No source / no patch.
        assert!(matches!(patch_file(&dir.join("none"), &diff, &out), Err(PatchError::Io(_))));
        assert!(matches!(patch_file(&src, &dir.join("none.diff"), &out), Err(PatchError::Io(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
