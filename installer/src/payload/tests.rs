//! The payload trailer: intact, cut, changed; the PE layout; the packer's refusals.

use std::io::{Read, Seek, SeekFrom};

use super::*;
use crate::testkit::{FAKE_PE_SECURITY_DIR, TestDir, dist_files, fake_pe, fake_setup, write_tree};

/// `Ok(true)`: a payload; `Ok(false)`: none; `Err`: damaged.
fn kind(path: &Path) -> Result<bool, PayloadError> {
    read_payload(path).map(|p| p.is_some())
}

#[test]
fn an_intact_payload_reads_back_with_its_version_and_files() {
    let t = TestDir::new("payload-ok");
    let (exe, p) = fake_setup(&t.path, "DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
    assert_eq!(p.version, "0.1.0");
    assert_eq!(p.pe_end, fake_pe().len() as u64);
    assert_eq!(p.offset, p.pe_end);
    let rels: Vec<&str> = p.entries.iter().map(|e| e.rel.as_str()).collect();
    assert_eq!(
        rels,
        ["doryx-launch.exe", "DXMod.exe", "LICENSE", "usvfs\\usvfs_x64.dll", "Документы\\Прочти меня.txt"]
    );
    let unpacked: u64 = dist_files("0.1.0").iter().map(|(_, b)| b.len() as u64).sum();
    assert_eq!(p.unpacked_bytes(), unpacked + p.pe_end);
    assert_eq!(p.file_count(), 6, "five files and the uninstaller");
    let len = std::fs::metadata(&exe).unwrap().len();
    assert_eq!(p.offset + p.len + TRAILER_LEN, len);
    // The files themselves come out intact.
    let mut zip = p.open_archive().unwrap();
    for (rel, bytes) in dist_files("0.1.0") {
        let entry = p.entries.iter().find(|e| e.rel == rel.replace('/', "\\")).unwrap();
        let mut got = Vec::new();
        zip.by_index(entry.index).unwrap().read_to_end(&mut got).unwrap();
        assert_eq!(got, bytes, "{rel}");
    }
    // The uninstaller is the exe without the overlay: no payload in it.
    let mut un = Vec::new();
    copy_without_payload(&exe, p.pe_end, &mut un).unwrap();
    assert_eq!(un, fake_pe());
    let un_path = t.join("Удалить DXMod.exe");
    std::fs::write(&un_path, &un).unwrap();
    assert_eq!(kind(&un_path), Ok(false));
}

#[test]
fn an_exe_without_overlay_has_no_payload() {
    let t = TestDir::new("payload-none");
    let plain = t.join("plain.exe");
    std::fs::write(&plain, fake_pe()).unwrap();
    assert_eq!(kind(&plain), Ok(false));
    // A real linked exe (this test binary) ends exactly at its last section.
    let me = std::env::current_exe().unwrap();
    let mut f = File::open(&me).unwrap();
    let layout = file_layout(&mut f).unwrap().expect("a PE image");
    assert_eq!(layout.pe_end, f.metadata().unwrap().len());
    assert_eq!(layout.end, layout.pe_end);
    assert_eq!(kind(&me), Ok(false));
}

#[test]
fn a_cut_download_is_reported_as_truncated() {
    let t = TestDir::new("payload-cut");
    let (exe, p) = fake_setup(&t.path, "DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
    let full = std::fs::read(&exe).unwrap();
    for cut in [1usize, 10, 63, 64, 65, 4096, (p.len / 2) as usize, p.len as usize + 63] {
        let part = t.join(format!("cut-{cut}.exe"));
        std::fs::write(&part, &full[..full.len() - cut]).unwrap();
        assert_eq!(kind(&part), Err(PayloadError::Truncated), "cut {cut} bytes");
    }
    // Cut to just the exe: no overlay left at all — it reads as «no payload» (the uninstaller).
    let bare = t.join("bare.exe");
    std::fs::write(&bare, &full[..p.pe_end as usize]).unwrap();
    assert_eq!(kind(&bare), Ok(false));
    // Something appended after the trailer moves it away from the end.
    let longer = t.join("longer.exe");
    let mut bytes = full.clone();
    bytes.extend_from_slice(b"junk");
    std::fs::write(&longer, bytes).unwrap();
    assert_eq!(kind(&longer), Err(PayloadError::Truncated));
    assert!(PayloadError::Truncated.message().contains("обрезан"));
}

#[test]
fn a_changed_byte_fails_the_hash() {
    let t = TestDir::new("payload-hash");
    let (exe, p) = fake_setup(&t.path, "DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
    let full = std::fs::read(&exe).unwrap();
    for at in [p.offset, p.offset + p.len / 2, p.offset + p.len - 1] {
        let mut bytes = full.clone();
        bytes[at as usize] ^= 0x55;
        let bad = t.join(format!("bad-{at}.exe"));
        std::fs::write(&bad, bytes).unwrap();
        assert_eq!(kind(&bad), Err(PayloadError::HashMismatch), "byte {at}");
    }
    // A changed hash in the trailer is the same mismatch.
    let mut bytes = full.clone();
    let n = bytes.len();
    bytes[n - 20] ^= 1;
    let bad = t.join("bad-trailer.exe");
    std::fs::write(&bad, bytes).unwrap();
    assert_eq!(kind(&bad), Err(PayloadError::HashMismatch));
    let msg = PayloadError::HashMismatch.message();
    assert!(msg.contains("контрольная сумма") && msg.contains("Скачайте"), "{msg}");
}

/// `bytes` with a fake signature appended (after `pad` zero bytes), the security directory set.
fn sign(mut bytes: Vec<u8>, pad: usize) -> Vec<u8> {
    bytes.extend(std::iter::repeat_n(0u8, pad));
    let cert_at = bytes.len() as u32;
    bytes.extend_from_slice(&[0xAB; 24]);
    bytes[FAKE_PE_SECURITY_DIR..FAKE_PE_SECURITY_DIR + 4].copy_from_slice(&cert_at.to_le_bytes());
    bytes[FAKE_PE_SECURITY_DIR + 4..FAKE_PE_SECURITY_DIR + 8].copy_from_slice(&24u32.to_le_bytes());
    bytes
}

#[test]
fn a_signature_after_the_payload_is_stepped_over() {
    let t = TestDir::new("payload-signed");
    let (exe, _) = fake_setup(&t.path, "DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
    let full = std::fs::read(&exe).unwrap();
    for pad in [0, 4, 7] {
        let signed = t.join(format!("signed-{pad}.exe"));
        std::fs::write(&signed, sign(full.clone(), pad)).unwrap();
        let p = read_payload(&signed).unwrap().expect("payload before the signature");
        assert_eq!(p.version, "0.1.0", "padding {pad}");
    }
    // A signed uninstaller (no payload, maybe padding before the signature) has no payload.
    for pad in [0, 3] {
        let un = t.join(format!("un-signed-{pad}.exe"));
        std::fs::write(&un, sign(fake_pe(), pad)).unwrap();
        assert_eq!(kind(&un), Ok(false), "padding {pad}");
    }
    let signed = t.join("signed-0.exe");
    // Packing a signed exe is refused (sign after packing).
    let err = pack(&signed, &t.join("DXMod-Setup.exe.dist"), "0.1.0", &t.join("again.exe")).unwrap_err();
    assert!(err.contains("signed"), "{err}");
}

#[test]
fn packing_again_replaces_the_old_payload() {
    let t = TestDir::new("payload-repack");
    let (exe, _) = fake_setup(&t.path, "v1.exe", "0.1.0", &dist_files("0.1.0"));
    let dist2 = t.join("dist2");
    write_tree(&dist2, &dist_files("0.2.0"));
    let out = t.join("v2.exe");
    let s = pack(&exe, &dist2, "0.2.0", &out).unwrap();
    assert_eq!(s.files, 5);
    assert_eq!(s.exe_bytes, fake_pe().len() as u64);
    assert_eq!(std::fs::metadata(&out).unwrap().len(), s.out_bytes);
    let p = read_payload(&out).unwrap().unwrap();
    assert_eq!((p.version.as_str(), p.pe_end), ("0.2.0", fake_pe().len() as u64));
}

#[test]
fn the_packer_refuses_what_belongs_to_the_installer() {
    let t = TestDir::new("payload-refuse");
    let base = t.join("base.exe");
    std::fs::write(&base, fake_pe()).unwrap();
    let ok_files = dist_files("0.1.0");
    for (name, extra, needle) in [
        ("no-main", None, "has no DXMod.exe"),
        ("data", Some("dxmod-data/settings.json"), "belongs to the installer"),
        ("list", Some("uninstall.json"), "belongs to the installer"),
        ("uninstaller", Some("Удалить DXMod.exe"), "belongs to the installer"),
    ] {
        let dist = t.join(name);
        let mut files: Vec<(&str, Vec<u8>)> =
            ok_files.iter().filter(|(r, _)| name != "no-main" || *r != "DXMod.exe").cloned().collect();
        if let Some(e) = extra {
            files.push((e, b"x".to_vec()));
        }
        write_tree(&dist, &files);
        let err = pack(&base, &dist, "0.1.0", &t.join(format!("{name}.exe"))).unwrap_err();
        assert!(err.contains(needle), "{name}: {err}");
    }
    let dist = t.join("fine");
    write_tree(&dist, &ok_files);
    assert!(pack(&base, &dist, "", &t.join("nover.exe")).unwrap_err().contains("bad version"));
    let not_pe = t.join("not-pe.exe");
    std::fs::write(&not_pe, b"hello").unwrap();
    assert!(pack(&not_pe, &dist, "0.1.0", &t.join("x.exe")).unwrap_err().contains("not a PE"));
}

#[test]
fn the_slice_reads_and_seeks_inside_its_window() {
    let data: Vec<u8> = (0u8..100).collect();
    let mut s = Slice::new(std::io::Cursor::new(data), 10, 20);
    let mut buf = [0u8; 8];
    assert_eq!(s.read(&mut buf).unwrap(), 8);
    assert_eq!(buf, [10, 11, 12, 13, 14, 15, 16, 17]);
    assert_eq!(s.seek(SeekFrom::End(-2)).unwrap(), 18);
    let mut rest = Vec::new();
    s.read_to_end(&mut rest).unwrap();
    assert_eq!(rest, [28, 29]);
    assert_eq!(s.seek(SeekFrom::Current(-5)).unwrap(), 15);
    assert!(s.seek(SeekFrom::Current(-50)).is_err());
}

#[test]
fn the_layout_ignores_what_is_not_a_pe() {
    assert_eq!(parse_layout(b"not an exe", 10), None);
    let mut pe = fake_pe();
    assert_eq!(parse_layout(&pe, pe.len() as u64), Some(Layout { pe_end: 0x400, end: 0x400 }));
    pe[0x80] = b'X';
    assert_eq!(parse_layout(&pe, 0x400), None);
}
