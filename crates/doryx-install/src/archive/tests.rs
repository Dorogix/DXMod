//! Archive tests on generated archives (hand-made zips for raw names and flags, 7z from the
//! `sevenz-rust2` encoder, tiny RAR fixtures from the `unrar` crate's test data), plus an
//! ignored run over every archive of the live TrueAE downloads folder (read-only).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::*;
use crate::plan::{InstallPlan, PlannedFile};

/// Scratch folder next to the test binary (inside the target folder, on D:), emptied first.
pub(crate) fn test_dir(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let base = exe.parent().unwrap().parent().unwrap().join("dxmod-install-tests");
    let p = base.join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    std::path::absolute(&p).unwrap()
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A stored zip with raw names and flags: (name bytes, general purpose flags, data).
fn raw_zip(path: &Path, entries: &[(&[u8], u16, &[u8])]) {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, flags, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let u16le = |v: u16| v.to_le_bytes();
        let u32le = |v: u32| v.to_le_bytes();
        out.extend_from_slice(&u32le(0x0403_4b50));
        out.extend_from_slice(&u16le(20));
        out.extend_from_slice(&u16le(*flags));
        out.extend_from_slice(&u16le(0)); // stored
        out.extend_from_slice(&u16le(0));
        out.extend_from_slice(&u16le(0x21));
        out.extend_from_slice(&u32le(crc));
        out.extend_from_slice(&u32le(data.len() as u32));
        out.extend_from_slice(&u32le(data.len() as u32));
        out.extend_from_slice(&u16le(name.len() as u16));
        out.extend_from_slice(&u16le(0));
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        central.extend_from_slice(&u32le(0x0201_4b50));
        central.extend_from_slice(&u16le(20));
        central.extend_from_slice(&u16le(20));
        central.extend_from_slice(&u16le(*flags));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0x21));
        central.extend_from_slice(&u32le(crc));
        central.extend_from_slice(&u32le(data.len() as u32));
        central.extend_from_slice(&u32le(data.len() as u32));
        central.extend_from_slice(&u16le(name.len() as u16));
        central.extend_from_slice(&[0; 8]); // extra, comment, disk, internal attributes
        central.extend_from_slice(&u32le(0));
        central.extend_from_slice(&u32le(offset));
        central.extend_from_slice(name);
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    fs::write(path, out).unwrap();
}

/// A deflated zip through the zip crate (UTF-8 names).
fn zip_of(path: &Path, files: &[(&str, &[u8])]) {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in files {
        w.start_file(*name, opts).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap();
}

/// A 7z (solid: one LZMA2 block for everything; else one block per file).
fn sevenz_of(path: &Path, files: &[(&str, &[u8])], solid: bool) {
    let mut w = sevenz_rust2::ArchiveWriter::create(path).unwrap();
    if solid {
        let entries = files.iter().map(|(n, _)| sevenz_rust2::ArchiveEntry::new_file(n)).collect();
        let readers = files.iter().map(|(_, d)| sevenz_rust2::SourceReader::new(*d)).collect();
        w.push_archive_entries(entries, readers).unwrap();
    } else {
        for (n, d) in files {
            w.push_archive_entry(sevenz_rust2::ArchiveEntry::new_file(n), Some(*d)).unwrap();
        }
    }
    w.finish().unwrap();
}

fn no_progress() -> impl Fn(u64, u64) + Sync {
    |_, _| {}
}

fn extract_all(src: &ArchiveSource, dest: &Path) -> Result<ExtractStats, String> {
    src.extract_all(dest, &no_progress(), &AtomicBool::new(false))
}

fn paths(src: &ArchiveSource) -> Vec<String> {
    let mut v: Vec<String> = src.files().iter().map(|f| f.path.clone()).collect();
    v.sort();
    v
}

#[test]
fn zip_slip_and_absolute_paths_are_refused() {
    let d = test_dir("zip-slip");
    for name in [&b"../evil.dll"[..], b"ok/../../evil.dll", b"/abs.txt", b"C:\\Windows\\x.dll", b"a\\..\\..\\x"] {
        let z = d.join("bad.zip");
        raw_zip(&z, &[(b"meshes/a.nif", 0, b"x"), (name, 0, b"evil")]);
        let err = ArchiveSource::open(&z).err().unwrap_or_else(|| panic!("{:?} accepted", String::from_utf8_lossy(name)));
        assert!(err.contains("вне папки мода"), "{err}");
    }
    // Repaired, not refused: Windows-invalid characters and device names.
    let z = d.join("names.zip");
    raw_zip(&z, &[(b"x/a:b?.txt", 0, b"1"), (b"x/NUL.txt", 0, b"2"), (b"x/dot. ", 0, b"3")]);
    let src = ArchiveSource::open(&z).unwrap();
    assert_eq!(paths(&src), ["x/_NUL.txt", "x/a_b_.txt", "x/dot"]);
    assert_eq!(src.renamed().len(), 3);
    let out = d.join("out");
    extract_all(&src, &out).unwrap();
    assert_eq!(fs::read(out.join(r"x\a_b_.txt")).unwrap(), b"1");
    assert_eq!(fs::read(out.join(r"x\_NUL.txt")).unwrap(), b"2");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn cp866_and_cp1251_zip_names() {
    let d = test_dir("cp866");
    let cp866 = |s: &str| encoding_rs::IBM866.encode(s).0.into_owned();
    let names = ["Мой мод/Текстуры/броня.dds", "Мой мод/Плагин.esp"];
    let raw: Vec<Vec<u8>> = names.iter().map(|n| cp866(n)).collect();
    let z = d.join("ru.zip");
    raw_zip(&z, &[(&raw[0], 0, b"dds"), (&raw[1], 0, b"esp"), ("Мой мод/utf8 файл.txt".as_bytes(), 0x0800, b"u")]);
    let src = ArchiveSource::open(&z).unwrap();
    assert_eq!(paths(&src), ["Мой мод/utf8 файл.txt", "Мой мод/Плагин.esp", "Мой мод/Текстуры/броня.dds"]);
    assert_eq!(src.read("мой мод/плагин.ESP").unwrap(), b"esp");
    let out = d.join("out");
    let st = extract_all(&src, &out).unwrap();
    assert_eq!(st.files, 3);
    assert_eq!(fs::read(out.join(r"Мой мод\Текстуры\броня.dds")).unwrap(), b"dds");
    // CP1251 archive.
    let cp1251 = |s: &str| encoding_rs::WINDOWS_1251.encode(s).0.into_owned();
    let z = d.join("ru1251.zip");
    let r1 = cp1251("Броня/щит.nif");
    raw_zip(&z, &[(&r1, 0, b"n")]);
    assert_eq!(paths(&ArchiveSource::open(&z).unwrap()), ["Броня/щит.nif"]);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn encrypted_corrupt_and_unknown() {
    let d = test_dir("bad");
    let z = d.join("enc.zip");
    raw_zip(&z, &[(b"a.txt", 0x0001, b"xx")]);
    let e = ArchiveSource::open(&z).err().unwrap();
    assert!(e.contains("паролем"), "{e}");
    // Truncated zip: no central directory.
    let good = d.join("good.zip");
    zip_of(&good, &[("meshes/a.nif", &[7u8; 5000])]);
    let bytes = fs::read(&good).unwrap();
    let cut = d.join("cut.zip");
    fs::write(&cut, &bytes[..bytes.len() / 2]).unwrap();
    let e = ArchiveSource::open(&cut).err().unwrap();
    assert!(e.contains("повреждён"), "{e}");
    // Damaged data (CRC mismatch) is found at extraction.
    let crc = d.join("crc.zip");
    raw_zip(&crc, &[(b"a.txt", 0, b"hello")]);
    let mut b = fs::read(&crc).unwrap();
    let at = b.windows(5).position(|w| w == b"hello").unwrap();
    b[at] = b'j';
    fs::write(&crc, &b).unwrap();
    let src = ArchiveSource::open(&crc).unwrap();
    let e = extract_all(&src, &d.join("o")).err().unwrap();
    assert!(e.contains("повреждён"), "{e}");
    let txt = d.join("notes.rar");
    fs::write(&txt, "not an archive").unwrap();
    assert!(ArchiveSource::open(&txt).err().unwrap().contains("не архив"));
    // 7z header damage.
    let s7 = d.join("a.7z");
    sevenz_of(&s7, &[("a.txt", b"abc")], false);
    let mut b = fs::read(&s7).unwrap();
    let n = b.len();
    b[n - 10] ^= 0xFF;
    fs::write(&s7, &b).unwrap();
    assert!(ArchiveSource::open(&s7).err().unwrap().contains("повреждён"));
    let _ = fs::remove_dir_all(&d);
}

/// `read_many` of a zip opens the archive once per call (not once per entry) and keeps the order,
/// missing names and duplicates of the request.
#[test]
fn zip_read_many_one_open() {
    let d = test_dir("zip-many");
    let z = d.join("many.zip");
    let names: Vec<String> = (0..400).map(|i| format!("Scripts/s{i:03}.pex")).collect();
    let bodies: Vec<Vec<u8>> = (0..400u32).map(|i| i.to_le_bytes().repeat(8)).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(String::as_str).zip(bodies.iter().map(Vec::as_slice)).collect();
    zip_of(&z, &files);
    let src = ArchiveSource::open(&z).unwrap();
    let mut want: Vec<&str> = names.iter().map(String::as_str).collect();
    want.push("nope.pex");
    want.push("SCRIPTS/S007.PEX");
    let t = std::time::Instant::now();
    let got = src.read_many(&want);
    let took = t.elapsed();
    assert_eq!(got.len(), 402);
    for (i, b) in bodies.iter().enumerate() {
        assert_eq!(got[i].as_deref().unwrap(), b.as_slice(), "{i}");
    }
    assert!(got[400].is_err());
    assert_eq!(got[401].as_deref().unwrap(), bodies[7].as_slice());
    // 400 entries: one central-directory parse, not 400 (was ~1 s on this size per call).
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
    let _ = fs::remove_dir_all(&d);
}

/// «Помощник установки»: a stopped read returns at once without falling back to single reads
/// (zip, solid and non-solid 7z, a folder); a header read decompresses only its bytes.
#[test]
fn stopped_reads_and_header_reads() {
    use crate::source::{DirSource, READ_STOPPED};
    let d = test_dir("read-until");
    let mut plugin = b"TES4".to_vec();
    plugin.extend_from_slice(&[9, 0, 0, 0, 0x00, 0x02, 0, 0]);
    plugin.extend(std::iter::repeat_n(7u8, 200_000));
    let files: Vec<(&str, &[u8])> = vec![("README.txt", b"read me"), ("Light.esp", &plugin)];
    let z = d.join("a.zip");
    zip_of(&z, &files);
    let s7 = d.join("s.7z");
    sevenz_of(&s7, &files, true);
    let n7 = d.join("n.7z");
    sevenz_of(&n7, &files, false);
    let stop = AtomicBool::new(true);
    let go = AtomicBool::new(false);
    for a in [&z, &s7, &n7] {
        let src = ArchiveSource::open(a).unwrap();
        let got = src.read_many_until(&["README.txt", "Light.esp"], &stop);
        assert!(got.iter().all(|r| r.as_ref().err().map(String::as_str) == Some(READ_STOPPED)), "{}: {got:?}", a.display());
        let got = src.read_many_until(&["README.txt", "Light.esp"], &go);
        assert_eq!(got[0].as_deref().unwrap(), b"read me");
        assert_eq!(got[1].as_deref().unwrap().len(), plugin.len());
        let head = ArchiveSource::open(a).unwrap().read_head("light.esp", 24).unwrap();
        assert_eq!(head, plugin[..24]);
    }
    let dir = d.join("dir");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Light.esp"), &plugin).unwrap();
    let ds = DirSource::open(&dir).unwrap();
    assert_eq!(ds.read_head("LIGHT.ESP", 12).unwrap(), plugin[..12]);
    assert_eq!(ds.read_many_until(&["Light.esp"], &stop)[0].as_ref().unwrap_err(), READ_STOPPED);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn sevenz_solid_and_not_solid() {
    let d = test_dir("sevenz");
    let big: Vec<u8> = (0..300_000u32).flat_map(|i| i.to_le_bytes()).collect();
    let files: Vec<(&str, &[u8])> = vec![
        ("Pack/fomod/ModuleConfig.xml", b"<config/>"),
        ("Pack/fomod/images/a.png", b"png"),
        ("Pack/Core/meshes/a.nif", &big),
        ("Pack/Core/Плагин.esp", b"TES4"),
        ("Pack/empty.txt", b""),
    ];
    for solid in [true, false] {
        let a = d.join(if solid { "s.7z" } else { "n.7z" });
        sevenz_of(&a, &files, solid);
        let src = ArchiveSource::open(&a).unwrap();
        assert_eq!(src.format(), Format::SevenZip);
        assert_eq!(src.random_access(), !solid);
        assert_eq!(src.files().len(), 5);
        assert_eq!(src.read("pack/FOMOD/moduleconfig.xml").unwrap(), b"<config/>");
        assert_eq!(src.read("Pack/fomod/images/a.png").unwrap(), b"png");
        let many = src.read_many(&["Pack/Core/Плагин.esp", "nope.txt", "pack/fomod/moduleconfig.xml"]);
        assert_eq!(many[0].as_deref().unwrap(), b"TES4");
        assert!(many[1].is_err());
        assert_eq!(many[2].as_deref().unwrap(), b"<config/>");
        let out = d.join(if solid { "os" } else { "on" });
        let st = extract_all(&src, &out).unwrap();
        assert_eq!(st.files, 5);
        assert_eq!(st.bytes, src.total_size());
        assert_eq!(fs::read(out.join(r"Pack\Core\meshes\a.nif")).unwrap(), big);
        assert_eq!(fs::read(out.join(r"Pack\Core\Плагин.esp")).unwrap(), b"TES4");
        assert_eq!(fs::metadata(out.join(r"Pack\empty.txt")).unwrap().len(), 0);
        let a = analyze(&src, &a, None, &[], AnalyzeOptions::default());
        assert_eq!(a.layout, Layout::Fomod);
        assert_eq!(a.fomod_root.as_deref(), Some("Pack"));
    }
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn rar_fixtures() {
    // Tiny archives from the `unrar` crate's test data (MIT/Apache-2.0).
    let d = test_dir("rar");
    let put = |name: &str, bytes: &[u8]| {
        let p = d.join(name);
        fs::write(&p, bytes).unwrap();
        p
    };
    let v = put("version.rar", include_bytes!("testdata/version.rar"));
    let src = ArchiveSource::open(&v).unwrap();
    assert_eq!(src.format(), Format::Rar);
    assert_eq!(paths(&src), ["VERSION"]);
    let data = src.read("version").unwrap();
    assert!(!data.is_empty());
    let out = d.join("o");
    extract_all(&src, &out).unwrap();
    assert_eq!(fs::read(out.join("VERSION")).unwrap(), data);
    let s = put("solid.rar", include_bytes!("testdata/solid.rar"));
    let src = ArchiveSource::open(&s).unwrap();
    assert!(!src.files().is_empty());
    let out = d.join("s");
    let st = extract_all(&src, &out).unwrap();
    assert_eq!(st.files, src.files().len());
    let u = put("unicode.rar", include_bytes!("testdata/unicode.rar"));
    let src = ArchiveSource::open(&u).unwrap();
    extract_all(&src, &d.join("u")).unwrap();
    let c = put("crypted.rar", include_bytes!("testdata/crypted.rar"));
    let e = ArchiveSource::open(&c).err().unwrap();
    assert!(e.contains("паролем"), "{e}");
    let _ = fs::remove_dir_all(&d);
}

/// RAR goes through `doryx-unrar.exe` (built by build.rs): folders, selected files, reads, CRCs,
/// names, long destination paths, cancel and damage. `multi.rar`: a solid RAR5 made with
/// WinRAR 7.13 (`rar a -s -ma5 -r -m3`), files first, then the folders `Data\meshes`, `Data`.
#[test]
fn rar_through_the_helper() {
    let d = test_dir("rar-helper");
    let put = |name: &str, bytes: &[u8]| {
        let p = d.join(name);
        fs::write(&p, bytes).unwrap();
        p
    };
    let nif: Vec<u8> = (0..3000u32).map(|i| ((i * 7 + 3) % 251) as u8).collect();
    let s = put("multi.rar", include_bytes!("testdata/multi.rar"));
    let src = ArchiveSource::open(&s).unwrap();
    let all = paths(&src);
    assert_eq!(all, ["Data/empty.txt", "Data/meshes/a.nif", "Data/Плагин.esp", "readme.txt"]);
    let data: Vec<Vec<u8>> = vec![Vec::new(), nif.clone(), b"TES4 plugin".to_vec(), b"hello\r\n".to_vec()];
    for (p, bytes) in all.iter().zip(&data) {
        assert_eq!(src.crc32(&p.to_uppercase()), Some(crc32(bytes)), "{p}");
    }
    let refs: Vec<&str> = all.iter().map(String::as_str).collect();
    let got: Vec<Vec<u8>> = src.read_many(&refs).into_iter().map(Result::unwrap).collect();
    assert_eq!(got, data);
    // Only one file (the solid archive still decodes the ones before it).
    let only: HashSet<String> = [crate::source::norm("Data/meshes/a.nif")].into();
    let out = d.join("only");
    let st = src.extract(&out, Some(&only), &no_progress(), &AtomicBool::new(false)).unwrap();
    assert_eq!((st.files, st.bytes), (1, 3000));
    assert_eq!(fs::read(out.join(r"Data\meshes\a.nif")).unwrap(), nif);
    assert_eq!(walk_files(&out).len(), 1, "nothing else written");
    // Every file, below a destination longer than MAX_PATH.
    let deep = d.join(["a rather long folder name for the rar helper"; 6].join("\\"));
    assert!(deep.as_os_str().len() > 260);
    let st = extract_all(&src, &deep).unwrap();
    assert_eq!(st.files, all.len());
    for (p, bytes) in all.iter().zip(&data) {
        assert_eq!(&fs::read(deep.join(p.replace('/', "\\"))).unwrap(), bytes, "{p}");
    }
    // Names outside ASCII come through.
    let u = put("unicode.rar", include_bytes!("testdata/unicode.rar"));
    let src_u = ArchiveSource::open(&u).unwrap();
    let out = d.join("u");
    extract_all(&src_u, &out).unwrap();
    for p in paths(&src_u) {
        assert!(out.join(p.replace('/', "\\")).is_file(), "{p}");
    }
    // Cancel: the extraction stops, a stopped read reads nothing.
    let e = src.extract_all(&d.join("c"), &no_progress(), &AtomicBool::new(true)).err().unwrap();
    assert_eq!(e, CANCELLED);
    let fresh = ArchiveSource::open(&s).unwrap();
    let stopped = fresh.read_many_until(&refs, &AtomicBool::new(true));
    assert!(stopped.iter().all(|r| r.as_ref().err().map(String::as_str) == Some(crate::source::READ_STOPPED)));
    // A RAR signature with garbage after it.
    let bad = put("bad.rar", b"Rar!\x1A\x07\x00garbage garbage garbage");
    let e = ArchiveSource::open(&bad).err().unwrap();
    assert!(e.contains("повреждён"), "{e}");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn cancel_and_long_paths() {
    let d = test_dir("cancel");
    let z = d.join("a.zip");
    let deep = format!("{}/{}.dds", ["very long folder name for testing"; 9].join("/"), "x".repeat(40));
    assert!(deep.len() > 300);
    zip_of(&z, &[(&deep, b"deep"), ("b.txt", b"b")]);
    let src = ArchiveSource::open(&z).unwrap();
    let out = d.join("out");
    extract_all(&src, &out).unwrap();
    assert_eq!(fs::read(out.join(deep.replace('/', "\\"))).unwrap(), b"deep");
    let cancel = AtomicBool::new(true);
    let e = src.extract_all(&d.join("c"), &no_progress(), &cancel).err().unwrap();
    assert_eq!(e, CANCELLED);
    // Only selected files.
    let only: HashSet<String> = ["b.txt".to_string()].into();
    let st = src.extract(&d.join("only"), Some(&only), &no_progress(), &AtomicBool::new(false)).unwrap();
    assert_eq!(st.files, 1);
    assert!(d.join(r"only\b.txt").is_file());
    let _ = fs::remove_dir_all(&d);
}

/// A fake instance: `<d>\mods`, `<d>\dxmod\staging`, `<d>\dxmod\replaced`.
struct Inst {
    d: PathBuf,
    mods: PathBuf,
    replaced: PathBuf,
}

fn inst(name: &str) -> Inst {
    let d = test_dir(name);
    let mods = d.join("mods");
    fs::create_dir_all(&mods).unwrap();
    Inst { replaced: d.join(r"dxmod\replaced"), mods, d }
}

fn meta() -> ModMeta {
    ModMeta {
        game_name: "SkyrimSE".into(),
        mod_id: 123,
        version: "1.0".into(),
        newest_version: String::new(),
        category: 0,
        file_status: 1,
        installation_file: "Test Mod-123-1-0-1700000000.zip".into(),
        repository: "Nexus".into(),
        author: String::new(),
        uploader: String::new(),
        uploader_url: String::new(),
        installed_file: Some((123, 456)),
    }
}

/// Extracts the planned files of `archive` and installs them.
fn run_install(i: &Inst, archive: &Path, name: &str, mode: InstallMode, m: &ModMeta) -> Result<InstallOutcome, String> {
    let src = ArchiveSource::open(archive)?;
    let a = analyze(&src, archive, None, &[], AnalyzeOptions::default());
    let plan = simple_plan(&src, &a);
    let work = i.d.join(r"dxmod\staging\1");
    let only: HashSet<String> = plan.files.iter().map(|f| crate::source::norm(&f.source)).collect();
    src.extract(&work.join("src"), Some(&only), &no_progress(), &AtomicBool::new(false))?;
    let r = install(InstallRequest {
        plan: &plan,
        staging_src: &work.join("src"),
        work: &work,
        replaced_dir: &i.replaced,
        mods_dir: &i.mods,
        name,
        mode,
        meta: m,
        stamp: "2026-11-14_13-00-00",
        cancel: &AtomicBool::new(false),
        progress: &|_, _| {},
    });
    assert!(!work.exists(), "staging must be removed");
    r
}

#[test]
fn install_new_replace_merge() {
    let i = inst("modes");
    let v1 = i.d.join("v1.zip");
    zip_of(&v1, &[
        ("Wrapper/meshes/a.nif", b"a1"),
        ("Wrapper/textures/keep.dds", b"keep"),
        ("Wrapper/Test.esp", b"TES4"),
        ("Wrapper/skse64_loader.exe", b"MZ"),
        ("Wrapper/readme.txt", b"r"),
    ]);
    let o = run_install(&i, &v1, "Test Mod", InstallMode::New, &meta()).unwrap();
    let dir = i.mods.join("Test Mod");
    assert_eq!(o.mod_dir, dir);
    assert_eq!(o.files, 5);
    assert_eq!(o.plugins, ["Test.esp"]);
    assert!(!o.existed);
    assert_eq!(fs::read(dir.join(r"meshes\a.nif")).unwrap(), b"a1");
    assert_eq!(fs::read(dir.join(r"Root\skse64_loader.exe")).unwrap(), b"MZ");
    let ini = ini::IniDoc::parse(&fs::read(dir.join("meta.ini")).unwrap());
    assert_eq!(ini.get("General", "modid").as_deref(), Some("123"));
    assert_eq!(ini.get("General", "installationFile").as_deref(), Some("Test Mod-123-1-0-1700000000.zip"));
    assert_eq!(ini.get("installedFiles", "1\\fileid").as_deref(), Some("456"));
    // The user edits the mod: a note in meta.ini and an extra file.
    let mut user_meta = fs::read_to_string(dir.join("meta.ini")).unwrap();
    user_meta = user_meta.replace("notes=\r\n", "notes=моя заметка\r\n");
    fs::write(dir.join("meta.ini"), &user_meta).unwrap();
    fs::write(dir.join("user.txt"), b"mine").unwrap();

    // New again: refused (case-insensitive), nothing changed.
    let e = run_install(&i, &v1, "test mod", InstallMode::New, &meta()).unwrap_err();
    assert!(e.contains("уже установлен"), "{e}");
    assert!(dir.join("user.txt").is_file());

    // Merge: new files over the old folder, overwritten ones backed up.
    let v2 = i.d.join("v2.zip");
    zip_of(&v2, &[("meshes/a.nif", b"a2"), ("meshes/new.nif", b"n")]);
    let mut m2 = meta();
    m2.version = "2.0".into();
    m2.installed_file = Some((123, 789));
    let o = run_install(&i, &v2, "TEST MOD", InstallMode::Merge, &m2).unwrap();
    assert!(o.existed);
    assert_eq!(o.name, "Test Mod");
    assert_eq!(o.overwritten, 2); // a.nif + meta.ini
    assert_eq!(fs::read(dir.join(r"meshes\a.nif")).unwrap(), b"a2");
    assert!(dir.join(r"meshes\new.nif").is_file());
    assert!(dir.join("user.txt").is_file());
    assert!(dir.join(r"textures\keep.dds").is_file());
    let backup = o.replaced.unwrap();
    assert!(backup.starts_with(&i.replaced));
    assert_eq!(fs::read(backup.join(r"meshes\a.nif")).unwrap(), b"a1");
    let ini = ini::IniDoc::parse(&fs::read(dir.join("meta.ini")).unwrap());
    assert_eq!(ini.get("General", "notes").as_deref(), Some("моя заметка"));
    assert_eq!(ini.get("General", "version").as_deref(), Some("2.0"));
    assert_eq!(ini.get("installedFiles", "size").as_deref(), Some("2"));

    // Replace: the whole old folder is kept in `replaced`, the new one has only the archive.
    let o = run_install(&i, &v2, "Test Mod", InstallMode::Replace, &meta()).unwrap();
    let old = o.replaced.unwrap();
    assert!(old.join("user.txt").is_file(), "the old folder must be kept");
    assert!(!dir.join("user.txt").exists());
    assert!(!dir.join(r"textures\keep.dds").exists());
    let ini = ini::IniDoc::parse(&fs::read(dir.join("meta.ini")).unwrap());
    assert_eq!(ini.get("General", "notes").as_deref(), Some("моя заметка"), "MO2 keeps meta.ini on replace");
    assert_eq!(ini.get("installedFiles", "size").as_deref(), Some("1"));
    let _ = fs::remove_dir_all(&i.d);
}

#[test]
fn install_refuses_bad_destinations_and_cleans_up() {
    let i = inst("bad-dest");
    let work = i.d.join(r"dxmod\staging\2");
    fs::create_dir_all(work.join("src")).unwrap();
    fs::write(work.join(r"src\a.txt"), b"a").unwrap();
    let plan = InstallPlan { files: vec![PlannedFile { source: "a.txt".into(), dest: "../../evil.txt".into(), priority: 0 }] };
    let cancel = AtomicBool::new(false);
    let e = install(InstallRequest {
        plan: &plan,
        staging_src: &work.join("src"),
        work: &work,
        replaced_dir: &i.replaced,
        mods_dir: &i.mods,
        name: "X",
        mode: InstallMode::New,
        meta: &meta(),
        stamp: "s",
        cancel: &cancel,
        progress: &|_, _| {},
    })
    .unwrap_err();
    assert!(e.contains("вне папки мода"), "{e}");
    assert!(!work.exists());
    assert!(fs::read_dir(&i.mods).unwrap().next().is_none(), "nothing in mods");
    assert!(!i.d.join("evil.txt").exists());
    // Invalid names and cancellation.
    fs::create_dir_all(work.join("src")).unwrap();
    let ok_plan = InstallPlan { files: vec![PlannedFile { source: "a.txt".into(), dest: "a.txt".into(), priority: 0 }] };
    fs::write(work.join(r"src\a.txt"), b"a").unwrap();
    let e = install(InstallRequest {
        plan: &ok_plan,
        staging_src: &work.join("src"),
        work: &work,
        replaced_dir: &i.replaced,
        mods_dir: &i.mods,
        name: "bad|name",
        mode: InstallMode::New,
        meta: &meta(),
        stamp: "s",
        cancel: &cancel,
        progress: &|_, _| {},
    })
    .unwrap_err();
    assert!(e.contains('|'), "{e}");
    fs::create_dir_all(work.join("src")).unwrap();
    fs::write(work.join(r"src\a.txt"), b"a").unwrap();
    let e = install(InstallRequest {
        plan: &ok_plan,
        staging_src: &work.join("src"),
        work: &work,
        replaced_dir: &i.replaced,
        mods_dir: &i.mods,
        name: "Fine",
        mode: InstallMode::New,
        meta: &meta(),
        stamp: "s",
        cancel: &AtomicBool::new(true),
        progress: &|_, _| {},
    })
    .unwrap_err();
    assert_eq!(e, CANCELLED);
    assert!(!i.mods.join("Fine").exists());
    assert!(!work.exists());
    let _ = fs::remove_dir_all(&i.d);
}

/// Cancel set while files are being written (from the progress callback, as the app's cancel
/// button does): the extraction stops with the cancel message, partway.
#[test]
fn cancel_in_the_middle_of_an_extraction() {
    let d = test_dir("cancel-mid");
    let z = d.join("big.zip");
    let big: Vec<u8> = (0..3u32 << 20).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    let files: Vec<(String, Vec<u8>)> = (0..6).map(|n| (format!("textures/big{n}.dds"), big.clone())).collect();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    zip_of(&z, &refs);
    let src = ArchiveSource::open(&z).unwrap();
    let cancel = AtomicBool::new(false);
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let progress = |done: u64, total: u64| {
        calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if done > 0 && done < total {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    };
    let e = src.extract_all(&d.join("out"), &progress, &cancel).unwrap_err();
    assert_eq!(e, CANCELLED);
    let written: u64 = walk_files(&d.join("out")).iter().map(|p| fs::metadata(p).unwrap().len()).sum();
    assert!(written < src.total_size(), "stopped partway: {written} of {}", src.total_size());
    assert!(calls.load(std::sync::atomic::Ordering::Relaxed) >= 2);
    let _ = fs::remove_dir_all(&d);
}

fn walk_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                stack.push(e.path());
            } else {
                out.push(e.path());
            }
        }
    }
    out
}

/// Relative path -> contents of every file below `dir`.
fn snapshot(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    walk_files(dir)
        .into_iter()
        .map(|p| (p.strip_prefix(dir).unwrap().display().to_string(), fs::read(&p).unwrap()))
        .collect()
}

/// Resets the simulated volumes when a test ends (also on panic).
struct Volumes;

impl Volumes {
    fn split(roots: &[PathBuf]) -> Volumes {
        install::test_volumes::set(roots.to_vec());
        Volumes
    }
}

impl Drop for Volumes {
    fn drop(&mut self) {
        install::test_volumes::set(Vec::new());
    }
}

#[cfg(windows)]
fn is_hidden(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    fs::metadata(p).unwrap().file_attributes() & 0x2 != 0
}

/// `<instance>\dxmod` (staging and `replaced`) on another volume than the mods folder: the
/// old folder of a replace is renamed into the hidden `<mods>\.dxmod-replaced` (never copied
/// and deleted); when even that rename fails, nothing changes and the message says so.
#[test]
fn replace_across_volumes_only_renames_the_old_folder() {
    let i = inst("cross-volume");
    let v1 = i.d.join("v1.zip");
    zip_of(&v1, &[("meshes/a.nif", b"a1"), ("textures/t.dds", b"t1"), ("Old.esp", b"TES4")]);
    run_install(&i, &v1, "Cross", InstallMode::New, &meta()).unwrap();
    let dir = i.mods.join("Cross");
    fs::write(dir.join("user.txt"), b"mine").unwrap();
    let old = snapshot(&dir);
    let _volumes = Volumes::split(&[i.d.join("dxmod")]);

    // Replace: the new folder is copied in through a hidden temp folder, the old one renamed.
    let v2 = i.d.join("v2.zip");
    zip_of(&v2, &[("meshes/a.nif", b"a2")]);
    let o = run_install(&i, &v2, "Cross", InstallMode::Replace, &meta()).unwrap();
    let backup = o.replaced.unwrap();
    let fallback = i.mods.join(install::REPLACED_FALLBACK);
    assert!(backup.starts_with(&fallback), "{}", backup.display());
    #[cfg(windows)]
    assert!(is_hidden(&fallback), "MO2 and DXMod skip hidden folders");
    assert_eq!(snapshot(&backup), old, "the old folder is complete");
    assert_eq!(fs::read(dir.join(r"meshes\a.nif")).unwrap(), b"a2");
    assert!(!dir.join("user.txt").exists());
    assert!(fs::read_dir(&i.replaced).map_or(true, |mut d| d.next().is_none()), "nothing copied to dxmod");
    assert!(!fs::read_dir(&i.mods).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".dxmod-installing")));

    // The hidden folder is on yet another volume too: refused, the current folder untouched.
    let current = snapshot(&dir);
    let _volumes = Volumes::split(&[i.d.join("dxmod"), fallback.clone()]);
    let v3 = i.d.join("v3.zip");
    zip_of(&v3, &[("meshes/a.nif", b"a3")]);
    let e = run_install(&i, &v3, "Cross", InstallMode::Replace, &meta()).unwrap_err();
    assert!(e.contains("Ничего не изменено") && e.contains("старая версия на месте"), "{e}");
    assert_eq!(snapshot(&dir), current, "not even partly removed");
    let _ = fs::remove_dir_all(&i.d);
}

/// Replace with an archive that ships its own meta.ini: the user's fields of the old mod stay.
#[test]
fn replace_keeps_user_meta_when_the_archive_ships_meta_ini() {
    let i = inst("shipped-meta");
    let v1 = i.d.join("v1.zip");
    zip_of(&v1, &[("meshes/a.nif", b"a1")]);
    run_install(&i, &v1, "Shipped", InstallMode::New, &meta()).unwrap();
    let dir = i.mods.join("Shipped");
    let mut user = fs::read_to_string(dir.join("meta.ini")).unwrap();
    user = user.replace("notes=\r\n", "notes=моя заметка\r\n").replace("category=\"-1,\"", "category=\"13,\"");
    user.push_str("\r\n[Plugins]\r\nSome%20Plugin\\enabled=false\r\n");
    user = user.replace("[General]\r\n", "[General]\r\nendorsed=1\r\n");
    fs::write(dir.join("meta.ini"), &user).unwrap();
    let v2 = i.d.join("v2.zip");
    zip_of(&v2, &[
        ("meshes/a.nif", b"a2"),
        ("meta.ini", b"[General]\r\nmodid=1\r\nversion=0.1\r\nnotes=packer\r\ncategory=\"7,\"\r\ninstallationFile=packer.7z\r\n"),
    ]);
    let mut m2 = meta();
    m2.version = "2.0".into();
    m2.installed_file = Some((123, 999));
    run_install(&i, &v2, "Shipped", InstallMode::Replace, &m2).unwrap();
    let ini = ini::IniDoc::parse(&fs::read(dir.join("meta.ini")).unwrap());
    assert_eq!(ini.get("General", "notes").as_deref(), Some("моя заметка"));
    assert_eq!(ini.get("General", "category").as_deref(), Some("13,"));
    assert_eq!(ini.get("General", "endorsed").as_deref(), Some("1"));
    assert_eq!(ini.get("Plugins", "Some%20Plugin\\enabled").as_deref(), Some("false"));
    // Install fields come from the download.
    assert_eq!(ini.get("General", "modid").as_deref(), Some("123"));
    assert_eq!(ini.get("General", "version").as_deref(), Some("2.0"));
    assert_eq!(ini.get("General", "installationFile").as_deref(), Some("Test Mod-123-1-0-1700000000.zip"));
    assert_eq!(ini.get("installedFiles", "1\\fileid").as_deref(), Some("999"));
    assert_eq!(ini.get("installedFiles", "size").as_deref(), Some("1"));
    let _ = fs::remove_dir_all(&i.d);
}

#[test]
fn download_meta_is_marked_installed() {
    let d = test_dir("meta");
    let a = d.join("Mod-1-1-0.7z");
    fs::write(&a, b"x").unwrap();
    // Missing .meta: created with the two keys.
    mark_download_installed(&a).unwrap();
    assert_eq!(fs::read_to_string(meta::meta_path(&a)).unwrap(), "[General]\r\ninstalled=true\r\nuninstalled=false\r\n");
    let original = "\u{feff}[General]\r\ngameName=SkyrimSE\r\nmodID=1\r\ninstalled=false\r\nuninstalled=true\r\npaused=false\r\nremoved=false\r\n";
    fs::write(meta::meta_path(&a), original).unwrap();
    mark_download_installed(&a).unwrap();
    assert_eq!(
        fs::read_to_string(meta::meta_path(&a)).unwrap(),
        original.replace("installed=false", "installed=true").replace("uninstalled=true", "uninstalled=false")
    );
    let m = DownloadMeta::read_for(&a).unwrap();
    assert!(m.installed && !m.uninstalled);
    let _ = fs::remove_dir_all(&d);
}

/// MO2 parity part 3 stage 2: which archives of the live downloads folder read as BAIN (list and
/// analyse only: nothing is extracted or written). Prints each with its packages.
/// `tools\dev.cmd cargo test -p doryx-install -- --ignored --nocapture real_downloads_bain`
#[test]
#[ignore = "reads the live TrueAE downloads; run explicitly"]
fn real_downloads_bain() {
    let downloads = Path::new(r"D:\TrueAE\TRUEAE_V54_EXT\downloads");
    let mut archives: Vec<PathBuf> = fs::read_dir(downloads).unwrap().flatten().map(|e| e.path()).collect();
    archives.sort();
    let (mut seen, mut bain) = (0usize, 0usize);
    for a in archives {
        let Ok(src) = ArchiveSource::open(&a) else { continue };
        seen += 1;
        let an = analyze(&src, &a, None, &[], AnalyzeOptions::default());
        if let Some(b) = &an.bain {
            bain += 1;
            let packs: Vec<String> = b.packages.iter().map(|p| format!("{}{}", if p.checked { "+" } else { "-" }, p.name)).collect();
            println!(
                "BAIN {}: {} | ignored {:?} | unsure {:?}",
                a.file_name().unwrap().to_string_lossy(),
                packs.join(", "),
                b.ignored,
                b.unsure
            );
        }
    }
    println!("{bain} BAIN of {seen} archives");
}

/// Every archive of the live downloads folder (read-only): list, analyse, extract fully into
/// `target-install\real\<n>\`, compare with the listing, delete. Prints a report.
/// `tools\dev.cmd cargo test -p doryx-install --no-default-features --features archive
///  --target-dir target-install -- --ignored --nocapture real_downloads`
#[test]
#[ignore = "reads D:\\TrueAE downloads (several GB); run explicitly"]
fn real_downloads() {
    use std::collections::BTreeMap;
    use std::time::Instant;
    let downloads = Path::new(r"D:\TrueAE\TRUEAE_V54_EXT\downloads");
    let root = Path::new(r"D:\DORYX-ModManager\target-install\real");
    let _ = fs::remove_dir_all(root);
    fs::create_dir_all(root).unwrap();
    let mut archives: Vec<PathBuf> = fs::read_dir(downloads)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let e = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            matches!(e.as_str(), "7z" | "zip" | "rar")
        })
        .collect();
    archives.sort();
    let mut layouts: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_format: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut failures: Vec<String> = Vec::new();
    let (mut total_bytes, start) = (0u64, Instant::now());
    for (n, a) in archives.iter().enumerate() {
        let ext = a.extension().unwrap().to_string_lossy().to_lowercase();
        let name = a.file_name().unwrap().to_string_lossy().into_owned();
        let t = Instant::now();
        let fmt_entry = by_format.entry(ext.clone()).or_default();
        fmt_entry.0 += 1;
        let src = match ArchiveSource::open(a) {
            Ok(s) => s,
            Err(e) => {
                failures.push(format!("[{ext}] {name}: open: {e}"));
                continue;
            }
        };
        let open_ms = t.elapsed().as_millis();
        let dl = DownloadMeta::read_for(a);
        let ta = Instant::now();
        let an = analyze(&src, a, dl.as_ref(), &[], AnalyzeOptions { cheap_reads: src.random_access() });
        let analyze_ms = ta.elapsed().as_millis();
        *layouts.entry(format!("{:?}", an.layout).to_lowercase()).or_default() += 1;
        let dest = root.join(n.to_string());
        let t2 = Instant::now();
        match extract_all(&src, &dest) {
            Ok(st) => {
                // Compare with the listing.
                let mut bad = Vec::new();
                for f in src.files() {
                    let p = dest.join(f.path.replace('/', "\\"));
                    match fs::metadata(&p) {
                        Ok(m) if m.len() == f.size => {}
                        Ok(m) => bad.push(format!("{} size {} != {}", f.path, m.len(), f.size)),
                        Err(e) => bad.push(format!("{} missing ({e})", f.path)),
                    }
                }
                let on_disk = walk_count(&dest);
                if !bad.is_empty() || on_disk != src.files().len() || st.bytes != src.total_size() {
                    failures.push(format!(
                        "[{ext}] {name}: {} mismatches, {on_disk} files on disk vs {} listed, {} vs {} bytes: {:?}",
                        bad.len(), src.files().len(), st.bytes, src.total_size(), bad.iter().take(3).collect::<Vec<_>>()
                    ));
                } else {
                    fmt_entry.1 += 1;
                }
                total_bytes += st.bytes;
                let secs = t2.elapsed().as_secs_f64();
                println!(
                    "{n:>3} {ext:>3} {:>7.1} MB {:>6} files open {open_ms:>4} ms analyze {analyze_ms:>4} ms extract {secs:>6.2} s ({:>6.1} MB/s) {:<8} {:<40.40} -> «{}»{}",
                    st.bytes as f64 / 1e6,
                    st.files,
                    st.bytes as f64 / 1e6 / secs.max(0.001),
                    format!("{:?}", an.layout).to_lowercase(),
                    name,
                    an.suggested_name,
                    if an.warnings.is_empty() { String::new() } else { format!("  ⚠ {}", an.warnings.join(" | ")) }
                );
            }
            Err(e) => failures.push(format!("[{ext}] {name}: extract: {e}")),
        }
        let _ = fs::remove_dir_all(&dest);
    }
    println!("\n{} archives, {:.1} GB, {:.0} s", archives.len(), total_bytes as f64 / 1e9, start.elapsed().as_secs_f64());
    for (f, (n, ok)) in &by_format {
        println!("  {f}: {ok}/{n} ok");
    }
    println!("layouts: {layouts:?}");
    for f in &failures {
        println!("FAIL {f}");
    }
    let _ = fs::remove_dir_all(root);
    assert!(failures.is_empty(), "{} failures", failures.len());
}

fn walk_count(dir: &Path) -> usize {
    let mut n = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(e.path());
            } else {
                n += 1;
            }
        }
    }
    n
}

/// FOMOD wizard open times on the live FOMOD archives (read-only): directly from the archive
/// (solid 7z / RAR read through the FOMOD-and-images cache) versus extracting everything first.
/// `tools\dev.cmd cargo test -p doryx-install --target-dir target-install -- --ignored --nocapture real_fomod_open`
#[cfg(feature = "fomod")]
#[test]
#[ignore = "reads the live TrueAE downloads; run explicitly"]
fn real_fomod_open_times() {
    use crate::fomod::{FileState, FomodEnv, Wizard};
    use std::time::Instant;
    struct Env;
    impl FomodEnv for Env {
        fn file_state(&self, _: &str) -> FileState {
            FileState::Missing
        }
        fn game_version(&self) -> Option<String> {
            Some("1.6.1170.0".into())
        }
    }
    let downloads = Path::new(r"D:\TrueAE\TRUEAE_V54_EXT\downloads");
    let root = Path::new(r"D:\DORYX-ModManager\target-install\real-fomod");
    let mut archives: Vec<PathBuf> = fs::read_dir(downloads).unwrap().flatten().map(|e| e.path()).collect();
    archives.sort();
    for a in archives {
        let Ok(src) = ArchiveSource::open(&a) else { continue };
        if layout::fomod_root(src.files()).is_none() {
            continue;
        }
        let t = Instant::now();
        let w = Wizard::open(&src, &Env);
        let direct = t.elapsed().as_secs_f64();
        let t = Instant::now();
        let dest = root.join("x");
        extract_all(&src, &dest).unwrap();
        let dir = crate::source::DirSource::open(&dest).unwrap();
        let w2 = Wizard::open(&dir, &Env);
        let full = t.elapsed().as_secs_f64();
        let _ = fs::remove_dir_all(root);
        println!(
            "{:<70.70} {:>4} {:>8.1} MB  direct {direct:>6.2} s  extract+open {full:>6.2} s  {}",
            a.file_name().unwrap().to_string_lossy(),
            format!("{:?}", src.format()),
            src.total_size() as f64 / 1e6,
            match (&w, &w2) {
                (Ok(_), Ok(_)) => "ok".to_string(),
                (Err(e), _) | (_, Err(e)) => format!("ERR {e}"),
            }
        );
        let _ = src.random_access();
    }
}

/// «Безопасное обновление»: every format's listing gives the CRC-32 of a file's unpacked data
/// (zip central directory, 7z header, RAR header), looked up case-insensitively, without decoding.
#[test]
fn listings_give_the_crc32_of_each_file() {
    let d = test_dir("crc32");
    let big: Vec<u8> = (0..70_000u32).flat_map(|i| i.to_le_bytes()).collect();
    let files: Vec<(&str, &[u8])> = vec![("Data/Плагин.esp", b"TES4 plugin"), ("Data/meshes/a.nif", &big), ("Data/empty.txt", b"")];
    let z = d.join("a.zip");
    zip_of(&z, &files);
    let mut archives = vec![z];
    for solid in [true, false] {
        let a = d.join(if solid { "s.7z" } else { "n.7z" });
        sevenz_of(&a, &files, solid);
        archives.push(a);
    }
    for a in &archives {
        let src = ArchiveSource::open(a).unwrap();
        for (name, data) in &files {
            assert_eq!(src.crc32(name), Some(crc32(data)), "{} {name}", a.display());
        }
        assert_eq!(src.crc32("data/ПЛАГИН.ESP"), Some(crc32(b"TES4 plugin")), "case-insensitive");
        assert_eq!(src.crc32("Data/none.txt"), None);
    }
    let v = d.join("version.rar");
    fs::write(&v, include_bytes!("testdata/version.rar")).unwrap();
    let src = ArchiveSource::open(&v).unwrap();
    let data = src.read("VERSION").unwrap();
    assert_eq!(src.crc32("version"), Some(crc32(&data)));
    let _ = fs::remove_dir_all(&d);
}
