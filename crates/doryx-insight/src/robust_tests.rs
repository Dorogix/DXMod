//! Robustness of the file parsers DXMod feeds with untrusted mod files («Конфликты наглядно»):
//! thousands of mutated and truncated copies of the BSA, DDS and NIF fixtures must never panic
//! (the release build aborts on a panic) and must finish quickly.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use crate::bsa::{BsaDirectory, TestEntry, read_entry, write_test_bsa};
use crate::dds::{DdsHeader, DecodeOptions, Format, View, decode_preview, read_header, write_test_dds};
use crate::nif::fixture::*;
use crate::nif::{geometry_buffer, parse};

/// xorshift64*: deterministic, so a failure names its case.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// A mutated copy: flipped bytes, extreme 32-bit fields, cuts.
fn mutate(base: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut d = base.to_vec();
    let ops = 1 + rng.below(4);
    for _ in 0..ops {
        match rng.below(4) {
            0 => {
                for _ in 0..1 + rng.below(8) {
                    let i = rng.below(d.len());
                    if let Some(b) = d.get_mut(i) {
                        *b = rng.next() as u8;
                    }
                }
            }
            1 => {
                let extremes = [0u32, 1, 0x7FFF_FFFF, 0x8000_0000, u32::MAX, 0xFFFF, 0x1_0000, d.len() as u32];
                let v = extremes[rng.below(extremes.len())];
                let at = rng.below(d.len().saturating_sub(4).max(1)) & !3;
                if at + 4 <= d.len() {
                    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
            2 => {
                let cut = rng.below(d.len() + 1);
                d.truncate(cut);
            }
            _ => {
                // Header area: the first 200 bytes hold most counts and offsets.
                let i = rng.below(d.len().min(200));
                if let Some(b) = d.get_mut(i) {
                    *b = rng.next() as u8;
                }
            }
        }
        if d.is_empty() {
            break;
        }
    }
    d
}

fn run_cases(name: &str, bases: &[Vec<u8>], cases: usize, seed: u64, check: impl Fn(&[u8])) {
    let mut rng = Rng(seed);
    let start = Instant::now();
    let mut slowest = Duration::ZERO;
    for case in 0..cases {
        let base = &bases[case % bases.len()];
        let data = mutate(base, &mut rng);
        let t = Instant::now();
        let r = catch_unwind(AssertUnwindSafe(|| check(&data)));
        assert!(r.is_ok(), "{name}: case {case} (seed {seed}) panicked; {} bytes", data.len());
        slowest = slowest.max(t.elapsed());
    }
    assert!(slowest < Duration::from_secs(2), "{name}: slowest case {slowest:?}");
    assert!(start.elapsed() < Duration::from_secs(120), "{name}: {:?}", start.elapsed());
}

#[test]
fn mutated_bsa_archives_never_panic() {
    let payload: Vec<u8> = (0..20_000u32).map(|i| (i * 31 % 251) as u8).collect();
    let entries = [
        TestEntry { folder: r"textures\a", name: "x.dds", data: &payload, compressed: true },
        TestEntry { folder: r"textures\a", name: "y.txt", data: b"plain", compressed: false },
        TestEntry { folder: "meshes", name: "z.nif", data: &payload[..300], compressed: true },
    ];
    let bases = vec![
        write_test_bsa(105, &entries, true, false),
        write_test_bsa(105, &entries, false, true),
        write_test_bsa(104, &entries, true, true),
        write_test_bsa(103, &entries, false, false),
    ];
    let dir = std::env::temp_dir().join(format!("dxmod-robust-bsa-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("fuzz.bsa");
    run_cases("bsa", &bases, 1500, 0xB5A1, |d| {
        let _ = BsaDirectory::parse(d);
        std::fs::write(&path, d).unwrap();
        if let Ok(bsa) = BsaDirectory::read(&path) {
            for e in bsa.entries.iter().take(4) {
                let _ = bsa.path(e);
                let _ = read_entry(&path, &bsa, e, 1 << 20);
            }
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Makes the last entry of a written archive share the first entry's data block.
fn share_last_with_first(bytes: &mut [u8]) {
    let Ok(dir) = BsaDirectory::parse(bytes) else { return };
    let rec = if dir.version >= 105 { 24 } else { 16 };
    let mut pos = 36 + dir.folders.len() * rec;
    let mut records = Vec::new();
    for (fi, f) in dir.folders.iter().enumerate() {
        pos += 2 + f.len();
        for _ in dir.entries.iter().filter(|e| e.folder as usize == fi) {
            records.push(pos);
            pos += 16;
        }
    }
    let (Some(first), Some(&at)) = (dir.entries.first(), records.last()) else { return };
    let raw = u32::from_le_bytes(bytes[at + 8..at + 12].try_into().unwrap());
    bytes[at + 8..at + 12].copy_from_slice(&((raw & 0x4000_0000) | first.size).to_le_bytes());
    bytes[at + 12..at + 16].copy_from_slice(&first.offset.to_le_bytes());
}

/// «BSA/BA2» tab: 1 500 mutated archives (valid hashes, sorted records, shared data, embedded
/// names) through the integrity check, the shared-handle reader, `unpacked_size`,
/// `archive_kind` and an extraction of the entries into a temp folder (emptied for each case);
/// nothing panics, nothing lands outside the folder, every case ends quickly.
#[test]
fn mutated_archives_through_check_and_extraction() {
    use crate::bsa::check::{MAX_PROBLEMS, check};
    use crate::bsa::extract::{ExtractRequest, extract};
    use crate::bsa::{ArchiveFile, archive_kind, unpacked_size};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    let payload: Vec<u8> = (0..30_000u32).map(|i| (i * 31 % 251) as u8).collect();
    let entries = [
        TestEntry { folder: r"textures\a", name: "x.dds", data: &payload, compressed: true },
        TestEntry { folder: r"textures\a", name: "y.txt", data: b"plain", compressed: false },
        TestEntry { folder: "meshes", name: "z.nif", data: &payload[..300], compressed: true },
        TestEntry { folder: "scripts", name: "q.pex", data: &payload[..2000], compressed: false },
    ];
    let mut shared = write_test_bsa(105, &entries, true, true);
    share_last_with_first(&mut shared);
    let bases = vec![
        write_test_bsa(105, &entries, true, false),
        write_test_bsa(105, &entries, false, true),
        write_test_bsa(104, &entries, true, true),
        write_test_bsa(103, &entries, false, false),
        shared,
    ];
    let dir = std::env::temp_dir().join(format!("dxmod-robust-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("fuzz.bsa");
    let out = dir.join("out");
    run_cases("bsa check+extract", &bases, 1500, 0xC4EC, |d| {
        let _ = archive_kind(d);
        std::fs::write(&path, d).unwrap();
        let r = check(&path, &AtomicBool::new(false), &|_, _| {});
        assert!(r.problems.len() <= MAX_PROBLEMS);
        assert!(r.read_ok <= r.entries);
        let (Ok(bsa), Ok(f)) = (BsaDirectory::read(&path), ArchiveFile::open(&path)) else { return };
        let f = Arc::new(f);
        for e in bsa.entries.iter().rev().take(6) {
            let _ = unpacked_size(&f, &bsa, e);
            if let Ok(mut r) = f.entry(&bsa, e) {
                let mut buf = vec![0u8; 4096];
                let mut n = 0usize;
                while let Ok(k) = std::io::Read::read(&mut r, &mut buf) {
                    n += k;
                    if k == 0 || n > 4 << 20 {
                        break;
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let all: Vec<u32> = (0..bsa.entries.len().min(64) as u32).collect();
        let rep = extract(&ExtractRequest {
            archive: &path,
            dir: &bsa,
            entries: &all,
            dest: &out,
            threads: 2,
            cancel: &AtomicBool::new(false),
            progress: &|_, _| {},
        });
        assert!(rep.files + rep.skipped_total <= all.len() as u64);
        for c in &rep.created {
            assert!(c.starts_with(&out), "{} outside the folder", c.display());
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// A corrupt header that claims a directory bigger than MAX_DIRECTORY inside a file at least as
/// big (the real risk: a 4 GB archive, where «not longer than the file» is no bound) is refused
/// by the check and by `BsaDirectory::read` before the directory is allocated; a claim under the
/// cap but past the end of a short file is refused too.
#[test]
fn huge_directory_claims_are_refused() {
    use crate::bsa::MAX_DIRECTORY;
    use crate::bsa::check::{ProblemKind, check};
    use std::sync::atomic::AtomicBool;
    let dir = std::env::temp_dir().join(format!("dxmod-robust-bigdir-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // magic, version 105, directory at 36, folder + file names, folders, files, name lengths 0.
    let head = |folders: u32| -> Vec<u8> {
        let mut h = b"BSA\0".to_vec();
        for v in [105u32, 36, 0x3, folders, 0, 0, 0, 0] {
            h.extend_from_slice(&v.to_le_bytes());
        }
        h
    };
    // 12 Mi folder records of 24 bytes: 288 MiB claimed, the file is 300 MiB (not written: the
    // file system extends it without writing).
    let folders = 12u32 << 20;
    assert!(folders as usize * 24 > MAX_DIRECTORY);
    let big = dir.join("big.bsa");
    std::fs::write(&big, head(folders)).unwrap();
    std::fs::OpenOptions::new().write(true).open(&big).unwrap().set_len(300 << 20).unwrap();
    let r = check(&big, &AtomicBool::new(false), &|_, _| {});
    assert_eq!((r.errors, r.entries), (1, 0), "{r:?}");
    assert_eq!(r.problems[0].kind, ProblemKind::Header);
    assert!(r.problems[0].text.contains("слишком большое"), "{}", r.problems[0].text);
    assert!(BsaDirectory::read(&big).unwrap_err().contains("слишком большое"));
    let _ = std::fs::remove_file(&big);
    // Under the cap, past the end of the file.
    let short = dir.join("short.bsa");
    std::fs::write(&short, head(1 << 20)).unwrap();
    let r = check(&short, &AtomicBool::new(false), &|_, _| {});
    assert_eq!(r.errors, 1, "{r:?}");
    assert!(r.problems[0].text.contains("обрывается"), "{}", r.problems[0].text);
    assert!(BsaDirectory::read(&short).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mutated_dds_files_never_panic() {
    let bases = vec![
        write_test_dds(Format::Bc1, 64, 32, 4, false, None, |_, m, i| (i as u32 * 7 + m) as u8),
        write_test_dds(Format::Bc3, 16, 16, 2, true, None, |l, _, i| (i as u32 + l) as u8),
        write_test_dds(Format::Bc7, 16, 16, 1, false, Some(98), |_, _, i| i as u8),
        write_test_dds(Format::Bc5, 8, 8, 1, false, None, |_, _, i| (i * 3) as u8),
        write_test_dds(Format::Bgra8, 12, 10, 2, false, None, |_, _, i| i as u8),
        write_test_dds(Format::Bgr8, 9, 7, 1, false, None, |_, _, i| i as u8),
        write_test_dds(Format::L8, 8, 8, 1, false, None, |_, _, i| i as u8),
        write_test_dds(Format::Rgba16F, 8, 8, 1, false, Some(10), |_, _, i| i as u8),
    ];
    let views = [View::Rgb, View::Rgba, View::Alpha, View::R, View::Relief];
    run_cases("dds", &bases, 2000, 0xDD5, |d| {
        let _ = DdsHeader::parse(d);
        let mut src = d;
        let Ok(h) = read_header(&mut src) else { return };
        for (i, size) in [16u32, 64, 256].into_iter().enumerate() {
            let opts = DecodeOptions {
                size,
                view: views[(d.len() + i) % views.len()],
                face: if i == 1 { Some(3) } else { None },
                exact: i == 2,
            };
            let mut s = d;
            let _ = decode_preview(&mut s, &h, opts);
        }
        let _ = h.expected_len();
        let _ = h.level_range(h.layers, h.mips);
    });
}

fn skinned_fixture() -> Vec<u8> {
    let mut w = NifWriter::new(100);
    let root = w.block("NiNode", Vec::new());
    let shape = w.block("BSTriShape", Vec::new());
    let skin = w.block("BSDismemberSkinInstance", Vec::new());
    let part = w.block("NiSkinPartition", Vec::new());
    let d = w.node("NiNode", "Root", [1.0, 2.0, 3.0], RZ90, 2.0, &[shape]);
    w.set(root, d);
    let d = bstrishape(&mut w, "Skin", [0.0; 3], skin, -1, -1, desc_sse(), 3, &[], &[]);
    w.set(shape, d);
    let mut si = Vec::new();
    le32(&mut si, u32::MAX);
    le32(&mut si, part as u32);
    le32(&mut si, u32::MAX);
    le32(&mut si, 0);
    w.set(skin, si);
    let vb = verts_sse(&[[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    let mut p = Vec::new();
    le32(&mut p, 1);
    le32(&mut p, vb.len() as u32);
    le32(&mut p, 24);
    p.extend_from_slice(&desc_sse().to_le_bytes());
    p.extend_from_slice(&vb);
    for v in [3u16, 1, 1, 0, 1, 0] {
        p.extend_from_slice(&v.to_le_bytes());
    }
    p.push(1);
    p.extend(tris(&[[0, 1, 2]]));
    p.push(1);
    for _ in 0..3 {
        f(&mut p, 1.0);
    }
    p.push(1);
    p.extend(tris(&[[0, 1, 2]]));
    p.push(1);
    p.extend_from_slice(&[0, 0, 0]);
    p.push(0);
    p.push(1);
    p.extend_from_slice(&desc_sse().to_le_bytes());
    p.extend(tris(&[[0, 1, 2]]));
    w.set(part, p);
    w.finish()
}

/// An INI-shaped mutation: bytes that matter to the model (`[ ] = ; # " \r \n`, spaces, tabs,
/// NUL, UTF-8 and cp1251 bytes, a BOM) set, inserted, removed, plus cuts and repeats.
fn mutate_ini(base: &[u8], rng: &mut Rng) -> Vec<u8> {
    const SPECIAL: &[u8] = b"[]=;#\"\r\n \t\0\xEF\xBB\xBF\xD0\xFF\xE0\x80aK1";
    let mut d = base.to_vec();
    for _ in 0..1 + rng.below(6) {
        let pick = SPECIAL[rng.below(SPECIAL.len())];
        match rng.below(6) {
            0 => {
                let i = rng.below(d.len());
                if let Some(b) = d.get_mut(i) {
                    *b = pick;
                }
            }
            1 => {
                let i = rng.below(d.len() + 1);
                d.insert(i.min(d.len()), pick);
            }
            2 => {
                if !d.is_empty() {
                    let i = rng.below(d.len());
                    d.remove(i);
                }
            }
            3 => d.truncate(rng.below(d.len() + 1)),
            4 => {
                let a = rng.below(d.len() + 1);
                let b = (a + rng.below(40)).min(d.len());
                let chunk = d.get(a..b).unwrap_or_default().to_vec();
                let at = rng.below(d.len() + 1).min(d.len());
                let tail = d.split_off(at);
                d.extend(chunk);
                d.extend(tail);
            }
            _ => {
                let mut v = vec![0xEFu8, 0xBB, 0xBF];
                v.extend_from_slice(&d);
                d = v;
            }
        }
    }
    d
}

/// INI tab: 3 000 mutated INIs through `parse` / `apply` / `serialize`: the round trip is exact,
/// nothing panics, a set changes only the lines of its key (every other line keeps its bytes and
/// line end), and every edit that is accepted reads back as asked.
#[test]
fn mutated_inis_round_trip_and_edit_safely() {
    use crate::ini::{Edit, IniDoc, LineKind};
    let bases: Vec<Vec<u8>> = vec![
        b"\xEF\xBB\xBF[General]\r\nsLanguage=RUSSIAN\r\n\r\n[Display]\r\nfGamma = 1.0 ; inline\r\n; comment\r\nbFull=1\r\n".to_vec(),
        b"[NavMesh]\nfA=1\nfB=2\n\n[NavMesh]\nfA=1\nfB=2\n[Papyrus]\nbEnableLogging=1".to_vec(),
        b"top=1\r\n[A]\r\nx=\"q ; w\" ; c\r\ny=\r\nz\r\n[B]\r\n=bad\r\nk=v\n".to_vec(),
        b"[\xCF\xE0\xEF\xEA\xE0]\r\n\xEA\xEB\xFE\xF7=\xE7\xED\xE0\xF7\xE5\xED\xE8\xE5\r\n".to_vec(),
        "[Раздел]\nключ=значение\nk2 = v2\n".as_bytes().to_vec(),
        Vec::new(),
    ];
    let mut rng = Rng(0x1A1);
    let start = Instant::now();
    let (mut sets, mut adds, mut refused) = (0usize, 0usize, 0usize);
    for case in 0..3000usize {
        let base = &bases[case % bases.len()];
        let data = mutate_ini(base, &mut rng);
        let pick = rng.next();
        let r = catch_unwind(AssertUnwindSafe(|| {
            let doc = IniDoc::parse_with(&data, 1251);
            assert_eq!(doc.serialize(), data, "case {case}: round trip");
            let _ = (doc.entries(), doc.sections(), doc.full_text(), doc.line_ends());
            let keys = doc.keys();
            let mut out = (0usize, 0usize, 0usize);
            // A set of an existing key: only its lines change.
            if let Some(k) = keys.get(pick as usize % keys.len().max(1))
                && let Some(section) = k.section.clone()
            {
                let value = ["7", "x y", "", "0.5", "значение"][(pick >> 8) as usize % 5];
                match doc.apply(&[Edit::Set { section: section.clone(), key: k.key.clone(), value: value.into() }]) {
                    Ok(bytes) => {
                        out.0 += 1;
                        let after = IniDoc::parse_with(&bytes, 1251);
                        assert_eq!(after.lines.len(), doc.lines.len(), "case {case}: a set adds no line");
                        let changed: Vec<usize> = doc
                            .keys()
                            .iter()
                            .filter(|x| {
                                x.section.as_deref().is_some_and(|s| doryx_core::text::eq_fold(s, &section))
                                    && doryx_core::text::eq_fold(&x.key, &k.key)
                            })
                            .map(|x| x.line)
                            .collect();
                        for (i, (a, b)) in doc.lines.iter().zip(&after.lines).enumerate() {
                            if !changed.contains(&i) {
                                assert_eq!((&a.raw, a.eol), (&b.raw, b.eol), "case {case}: line {i} changed");
                            } else {
                                assert_eq!(a.eol, b.eol, "case {case}: line end of {i}");
                                assert!(matches!(b.kind, LineKind::Key { .. }));
                            }
                        }
                        assert!(after.values(&section, &k.key).iter().all(|v| v == value.trim()));
                        assert_eq!(after.serialize(), bytes);
                    }
                    Err(_) => out.2 += 1,
                }
            }
            // An added key and a removal: no panic, and the result reads back.
            match doc.apply(&[Edit::Ensure { section: "Fuzz".into(), key: "bAdded".into(), value: "1".into() }]) {
                Ok(bytes) => {
                    out.1 += 1;
                    let after = IniDoc::parse_with(&bytes, 1251);
                    assert_eq!(after.value("Fuzz", "bAdded").as_deref(), Some("1"), "case {case}");
                    assert_eq!(after.serialize(), bytes);
                    // Every original line is still there, in order (only the last one may have
                    // got a line end).
                    let mut it = after.lines.iter();
                    for (i, l) in doc.lines.iter().enumerate() {
                        let last = i + 1 == doc.lines.len();
                        assert!(
                            it.any(|b| b.raw == l.raw && (b.eol == l.eol || last)),
                            "case {case}: line {i} lost"
                        );
                    }
                }
                Err(_) => out.2 += 1,
            }
            if let Some(k) = keys.first()
                && let Some(section) = &k.section
            {
                let _ = doc.apply(&[Edit::Remove { section: section.clone(), key: k.key.clone() }]);
            }
            out
        }));
        let (s, a, f) = r.unwrap_or_else(|_| panic!("case {case} panicked; {} bytes: {:?}", data.len(), String::from_utf8_lossy(&data)));
        sets += s;
        adds += a;
        refused += f;
    }
    assert!(sets > 300 && adds > 300, "too few accepted edits: sets {sets}, adds {adds}, refused {refused}");
    assert!(start.elapsed() < Duration::from_secs(120), "{:?}", start.elapsed());
}

/// INI tab: the biggest file DXMod reads (32 MiB) made of empty lines, of `k=` lines and of
/// lone `[` lines: no line model is built (it would be ~3 GB of lines), the facts are still
/// right, every edit is refused, the bytes round-trip, and it is quick.
#[test]
fn an_ini_of_millions_of_lines_stays_small() {
    use crate::ini::{Edit, Encoding, IniDoc, LineEnds, MAX_READ, ReadOnly};
    let start = Instant::now();
    for (unit, ends) in [(&b"\n"[..], LineEnds::Lf), (b"k=\r\n", LineEnds::CrLf), (b"[\r\n", LineEnds::CrLf)] {
        let data = unit.repeat(MAX_READ / unit.len());
        let doc = IniDoc::parse_with(&data, 1251);
        assert_eq!(doc.read_only, Some(ReadOnly::TooManyLines));
        assert_eq!(doc.lines.capacity(), 0, "no lines allocated");
        assert_eq!((doc.encoding, doc.line_ends()), (Encoding::Ascii, ends));
        assert!(doc.entries().is_empty() && doc.sections().is_empty() && doc.full_text().is_empty());
        assert!(doc.apply(&[Edit::Ensure { section: "A".into(), key: "k".into(), value: "1".into() }]).is_err());
        assert!(doc.serialize() == data);
    }
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
}

#[test]
fn mutated_nifs_never_panic() {
    let bases = vec![sample_mesh(r"textures\x.dds"), skinned_fixture()];
    run_cases("nif", &bases, 3000, 0x41F, |d| {
        if let Ok(m) = parse(d) {
            let (buf, ranges) = geometry_buffer(&m);
            for r in ranges {
                assert!(r.positions.0 + r.positions.1 <= buf.len());
                assert!(r.indices.0 + r.indices.1 <= buf.len());
            }
            for p in &m.parts {
                assert!(p.positions.iter().flatten().all(|c| c.is_finite()), "non-finite position emitted");
                assert!(p.normals.iter().flatten().flatten().all(|c| c.is_finite()));
                assert!(p.uvs.iter().flatten().flatten().all(|c| c.is_finite()));
                assert!(p.indices.iter().all(|&i| (i as usize) < p.positions.len()));
            }
        }
    });
}

// ------------------------------------------------------------------ «Карта клавиш»

/// A text-shaped mutation for key files: the bytes that matter to `controlmap.txt`, MCM Helper
/// JSON and key values (`, + ! 0 x \t \r \n { } [ ] " : / *`, digits, UTF-8 and stray bytes).
fn mutate_text(base: &[u8], rng: &mut Rng) -> Vec<u8> {
    const SPECIAL: &[u8] = b",+!0x\t\r\n{}[]\":/*-9fF \0\xEF\xBB\xBF\xD0\xFF";
    let mut d = base.to_vec();
    for _ in 0..1 + rng.below(8) {
        let pick = SPECIAL[rng.below(SPECIAL.len())];
        match rng.below(5) {
            0 => {
                let i = rng.below(d.len());
                if let Some(b) = d.get_mut(i) {
                    *b = pick;
                }
            }
            1 => {
                let i = rng.below(d.len() + 1).min(d.len());
                d.insert(i, pick);
            }
            2 => {
                if !d.is_empty() {
                    let i = rng.below(d.len());
                    d.remove(i);
                }
            }
            3 => d.truncate(rng.below(d.len() + 1)),
            _ => {
                let a = rng.below(d.len() + 1);
                let b = (a + rng.below(60)).min(d.len());
                let chunk = d.get(a..b).unwrap_or_default().to_vec();
                let at = rng.below(d.len() + 1).min(d.len());
                let tail = d.split_off(at);
                d.extend(chunk);
                d.extend(tail);
            }
        }
    }
    d
}

fn run_text_cases(name: &str, bases: &[&[u8]], cases: usize, seed: u64, check: impl Fn(&[u8])) {
    let mut rng = Rng(seed);
    let start = Instant::now();
    for case in 0..cases {
        let base = bases[case % bases.len()];
        let data = mutate_text(base, &mut rng);
        let r = catch_unwind(AssertUnwindSafe(|| check(&data)));
        assert!(r.is_ok(), "{name}: case {case} (seed {seed}) panicked: {:?}", String::from_utf8_lossy(&data));
    }
    assert!(start.elapsed() < Duration::from_secs(60), "{name}: {:?}", start.elapsed());
}

const CONTROLMAP: &[u8] = b"// header\r\n\r\n// Main Gameplay\r\nForward\t\t0x11\t\t0xff\t0x0001\t1\t1\t0\t0x801\r\n\
Activate\t0x12\t0xff\t0x1000\t1\t0\t1\t0x804\r\nHotkey1\t0x02,0x4f\t0xff\t0xff\t1\t0\t0\t0x8\r\n\
Multi-Screenshot\t0x1d+0xb7,0x9d+0xb7\t0xff\t0xff\t0\t0\t0\t0x8\r\nRight Attack/Block\t0xff\t0x0\t0x0009\t1\t1\t1\t0x8\r\n\
\r\n// Menu Mode\r\nAccept\t!0,Activate\t0xff\t!0,Activate\t0\t0\t0\t0x8\r\nCancel\t0x0f,!0,Tween Menu,!0,Pause\t0xff\t0x2000\t0\t0\t0\t0x8\r\n";

/// `controlmap.txt`: 3 000 mutated copies parse without a panic; every code is in range.
#[test]
fn mutated_controlmaps_never_panic() {
    run_text_cases("controlmap", &[CONTROLMAP], 3000, 0xC0DE, |d| {
        let text = String::from_utf8_lossy(d);
        for c in crate::keys::controlmap::parse(&text) {
            for e in c.events {
                assert!(e.keyboard.iter().all(|k| (1..=255).contains(&k.code)));
                assert!(e.mouse.iter().all(|m| (256..=265).contains(m)));
                assert!(e.pad.iter().all(|p| (266..=281).contains(p)));
            }
        }
    });
    // A reference chain that loops through several events ends.
    let chain = "// A\nA\t!0,B\t0xff\t0xff\nB\t!0,C\t0xff\t0xff\nC\t!0,A,0x10\t0xff\t0xff\n";
    let c = crate::keys::controlmap::parse(chain);
    assert_eq!(c[0].events[0].keyboard, vec![crate::keys::Chord::key(0x10)]);
}

/// MCM Helper `config.json` / `keybinds.json`: 3 000 mutated copies through the lenient reader.
#[test]
fn mutated_mcm_helper_configs_never_panic() {
    let config: &[u8] = br#"{ "modName": "X", // c
      "pages": [ { "pageDisplayName": "P", "content": [ { "id": "iKey:General", "type": "keymap", "text": "Key",
        "valueOptions": { "sourceType": "ModSettingInt", "defaultValue": 35 }, "ignoreConflicts": true }, ] } ] }"#;
    let binds: &[u8] = br#"{"version": 15, "keybinds": [{"keycode": 35, "modName": "H", "id": "T"}]}"#;
    run_text_cases("mcm-helper", &[config, binds], 3000, 0x3C3, |d| {
        if let Some(v) = crate::mcm_helper::lenient_json(d) {
            let _ = crate::mcm_helper::keymaps(&v);
            let _ = crate::mcm_helper::keybinds(&v);
            let _ = crate::mcm_helper::config_mod_name(&v);
        }
    });
    // Deep nesting is cut, not a stack overflow.
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let _ = crate::mcm_helper::lenient_json(deep.as_bytes());
}

/// Key values in every code system: 3 000 mutated values never panic, and a value that parses
/// prints back (in its own notation) to the same chord.
#[test]
fn mutated_key_values_never_panic() {
    use crate::keys::{CodeSystem, EnumEntry, Parsed, ValueOpts, parse_value, print_value};
    // Not «0»: it is also the name of the key 0 (a printed name must read back as that key).
    let un = ["-1".to_string(), String::new()];
    let table = [EnumEntry { value: "1".into(), code: None, mods: crate::keys::SHIFT, game_event: None }];
    let o = ValueOpts { unbound: &un, table: &table, ..ValueOpts::default() };
    let bases: [&[u8]; 8] = [b"56", b"0x38", b"0X00D2", b"F1", b"17, 16, 123", b"0x2A+0x2F", b"1", b"-1"];
    let systems = [
        CodeSystem::Dik,
        CodeSystem::Vk,
        CodeSystem::Name,
        CodeSystem::MouseIndex,
        CodeSystem::Flag,
        CodeSystem::Enum,
        CodeSystem::List,
        CodeSystem::Combo,
    ];
    run_text_cases("key values", &bases, 3000, 0x7E7, |d| {
        let raw = String::from_utf8_lossy(d);
        for sys in systems {
            if let Parsed::Chord(c) = parse_value(&raw, sys, &o)
                && c.code != 0
                && let Ok(back) = print_value(Some(c), sys, &raw, &o)
            {
                assert_eq!(parse_value(&back, sys, &o), Parsed::Chord(c), "{sys:?}: {raw:?} → {back:?}");
            }
        }
        let _ = crate::keymap::looks_like_key("Hotkeys", &raw, &raw);
        let _ = crate::keymap::script_key_flags(d);
    });
}

/// «Помощник установки»: README documents of every format and encoding, version texts and
/// plugins of archives are untrusted. 3 600 mutated documents through the reader (all formats),
/// 3 000 mutated names / first lines through `versions` and `names`, 3 000 mutated plugins
/// through the record walk: no panic, every case quick.
#[test]
fn mutated_readmes_versions_and_plugins_never_panic() {
    use crate::readme::{DocFormat, DocKind, Found, decode, from_text, read};
    let subpet = "OSubmissivePet  0.2.7\n=====\n\nREQUIREMENTS\n------\n  SKSE64\n  OStim Standalone 7.3+   plus\n  OSL Aroused   (or SexLab Aroused NG)\n\nOptional: OMind, SkyrimNet.\n\nCONFLICTS\nDon't use it together with any version of Submissive Lola.\n\n- \"End it\" in MCM. Use it before uninstalling.\nComing from 0.1: uninstall it.\n";
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend("Требования\n- SkyUI\nПеред удалением выключите мод.\n".encode_utf16().flat_map(u16::to_le_bytes));
    let docx = {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut w = zip::ZipWriter::new(&mut buf);
        w.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(br#"<w:document><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Requirements</w:t></w:r></w:p><w:p><w:pPr><w:numPr/></w:pPr><w:r><w:t>SkyUI &amp; more</w:t></w:r></w:p></w:body></w:document>"#).unwrap();
        w.finish().unwrap();
        buf.into_inner()
    };
    let cases: Vec<(DocFormat, Vec<u8>)> = vec![
        (DocFormat::Txt, subpet.as_bytes().to_vec()),
        (DocFormat::Txt, utf16),
        (DocFormat::Txt, vec![0xD2, 0xF0, 0xE5, 0xE1, 0xEE, 0xE2, 0xE0, 0xED, 0xE8, 0xFF, b'\n', b'-', b' ', b'X']),
        (DocFormat::Md, b"# Mod\n## Requirements\n- **SkyUI**\n**Conflicts**\n- [x](http://a)\n".to_vec()),
        (DocFormat::Html, b"<h2>Req&amp;s</h2><ul><li>SkyUI &#x41;&#65;</li></ul><script>x</script><p>Run Pandora after.</p>".to_vec()),
        (DocFormat::Rtf, br"{\rtf1\ansi\ansicpg1251{\fonttbl{\f0 A;}}\'d2\'e5\par - SkyUI\u1090?\par}".to_vec()),
        (DocFormat::Bbcode, b"[size=4][b]Requirements[/b][/size]<br />[list][*]SkyUI[*][url=http://x]P[/url][/list]".to_vec()),
        (DocFormat::Docx, docx),
        (DocFormat::Pdf, b"%PDF-1.4 junk".to_vec()),
    ];
    let bases: Vec<Vec<u8>> = cases.iter().map(|(_, b)| b.clone()).collect();
    let formats: Vec<DocFormat> = cases.iter().map(|(f, _)| *f).collect();
    let n = std::sync::atomic::AtomicUsize::new(0);
    run_cases("readme", &bases, 3600, 0x2EAD, |d| {
        let i = n.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % formats.len();
        let f = formats[i];
        let _ = decode(d);
        for prose_check in [false, true] {
            if let Some(doc) = read("README", d, Found { kind: DocKind::Readme, format: f, prose_check }) {
                assert!(doc.text.as_ref().is_none_or(|t| t.len() <= crate::readme::MAX_TEXT));
            }
        }
        let text = String::from_utf8_lossy(d);
        let _ = from_text(".meta", DocKind::Readme, DocFormat::Bbcode, &text);
        let _ = from_text("info.xml", DocKind::FomodInfo, DocFormat::Html, &text);
    });
    let names = [
        b"OSubmissivePet-WIP-v0.2.7.zip".to_vec(),
        b"Fresh Loading Screens 3.0-167786-3-0-1766859773.rar".to_vec(),
        "Мод (v1.4b) [2026-11-19] OStim 7.3+ or newer >= 1.2 (or ZaZ 8.0+) / x".as_bytes().to_vec(),
        b"OSubmissivePet  0.2.7\n=====\nVersion 1.4\n".to_vec(),
    ];
    run_cases("versions+names", &names, 3000, 0x7E55, |d| {
        let s = String::from_utf8_lossy(d);
        let _ = crate::versions::from_file_name(&s);
        let _ = crate::versions::from_readme(&s);
        let _ = crate::versions::clean(&s);
        let _ = crate::versions::compare(&s, "0.2.7");
        let _ = crate::versions::is_date_version(&s);
        let _ = crate::names::alternatives(&s);
        let _ = crate::names::min_version(&s);
        let _ = crate::names::item_core(&s);
        let _ = crate::names::words(&s);
        let _ = crate::names::clean_name(&s);
        let _ = crate::names::owner_prefix(&s);
    });
    use crate::plugin_scan::fixture::*;
    let mut p = header(0, 1.7, &["Skyrim.esm"]);
    let quests: Vec<u8> = (0..6u32)
        .flat_map(|i| record(&Rec { ty: b"QUST", form: 0x0100_0900 + i, compressed: i % 2 == 0, subs: vec![(b"FULL", z(b"Quest")), (b"DESC", z(b"\xCF\xF0"))] }))
        .collect();
    p.extend(group(b"QUST", 0, &quests));
    let refs = [record(&Rec { ty: b"REFR", form: 0x0100_0A00, compressed: false, subs: vec![] })].concat();
    p.extend(group(b"WRLD", 0, &group(b"\x3C\0\0\0", 1, &group(b"\0\0\0\0", 6, &refs))));
    run_cases("plugin_scan", &[p], 3000, 0x5CA1, |d| {
        let s = crate::plugin_scan::scan(d);
        let _ = s.light_class(false);
        let _ = s.language();
    });
}
