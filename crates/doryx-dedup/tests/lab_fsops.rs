//! Lab checks of the Win32 behaviour the store relies on (temporary files on the build volume).
use std::fs;
use std::path::PathBuf;

use doryx_dedup::fsops::*;

fn lab(name: &str) -> PathBuf {
    let base = std::env::var_os("DXMOD_DEDUP_LAB").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("dedup-lab"));
    let p = base.join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    assert_eq!(file_system(&p).unwrap(), "NTFS", "the lab must be on NTFS: {}", p.display());
    p
}

#[test]
fn link_while_held_and_rename_over_held_member() {
    let d = lab("fsops1");
    let a = d.join("modA").join("a.dds");
    let b = d.join("modB").join("b.dds");
    fs::create_dir_all(a.parent().unwrap()).unwrap();
    fs::create_dir_all(b.parent().unwrap()).unwrap();
    fs::write(&a, vec![7u8; 100_000]).unwrap();
    fs::write(&b, vec![7u8; 100_000]).unwrap();
    let ka = open_hold(&a).unwrap();
    let mb = open_hold(&b).unwrap();
    let tmp = sibling(&b, "dxmod-link");
    create_hard_link(&tmp, &a).unwrap();
    assert_eq!(stat(&tmp).unwrap().id, stat_handle(&ka).unwrap().id);
    rename_replace(&tmp, &b, false).unwrap();
    assert!(!tmp.exists());
    assert_eq!(stat(&b).unwrap().id, stat(&a).unwrap().id);
    assert_eq!(stat(&a).unwrap().nlink, 2);
    // The held member handle still reads the old data.
    let old = stat_handle(&mb).unwrap();
    assert_eq!(old.nlink, 0, "{old:?}");
    drop(mb);
    drop(ka);
    // Writers are denied while held.
    let _h = open_hold(&a).unwrap();
    let w = fs::OpenOptions::new().write(true).open(&b);
    assert!(w.is_err());
    drop(_h);
    // Read-only shared file: rename over a read-only name only with the ignore flag.
    set_attributes(&a, ATTR_READONLY).unwrap();
    assert!(stat(&b).unwrap().attrs & ATTR_READONLY != 0);
    let split = sibling(&b, "dxmod-split");
    fs::write(&split, vec![7u8; 100_000]).unwrap();
    let e = rename_replace(&split, &b, false);
    println!("rename over RO without the flag: {e:?}");
    assert!(e.is_err());
    rename_replace(&split, &b, true).unwrap();
    assert_ne!(stat(&b).unwrap().id, stat(&a).unwrap().id);
    assert_eq!(stat(&a).unwrap().nlink, 1);
    assert!(stat(&a).unwrap().attrs & ATTR_READONLY != 0, "the other name keeps its attribute");
    assert!(stat(&b).unwrap().attrs & ATTR_READONLY == 0);
    // Times: set on a read-only file.
    set_times(&a, Some(116_444_736_000_000_000), None, Some(116_444_736_000_000_000 + 10_000_000)).unwrap();
    let s = stat(&a).unwrap();
    assert_eq!(s.mtime, 116_444_736_000_000_000 + 10_000_000);
    // Deleting a read-only temp name keeps the other name's attribute.
    let t2 = sibling(&a, "dxmod-link");
    create_hard_link(&t2, &a).unwrap();
    remove_temp(&t2).unwrap();
    assert!(!t2.exists());
    assert!(stat(&a).unwrap().attrs & ATTR_READONLY != 0);
    assert_eq!(stat(&a).unwrap().nlink, 1);
    // copy_replace over a linked read-only name does not write through.
    let c = d.join("modC").join("c.dds");
    fs::create_dir_all(c.parent().unwrap()).unwrap();
    create_hard_link(&c, &a).unwrap();
    let src = d.join("src.bin");
    fs::write(&src, b"new content").unwrap();
    copy_replace(&src, &c).unwrap();
    assert_eq!(fs::read(&c).unwrap(), b"new content");
    assert_eq!(fs::read(&a).unwrap(), vec![7u8; 100_000]);
    assert!(stat(&a).unwrap().attrs & ATTR_READONLY != 0);
    write_replace(&c, b"third").unwrap();
    assert_eq!(fs::read(&c).unwrap(), b"third");
    assert!(security_descriptor(&a).unwrap() == security_descriptor(&c).unwrap());
    assert!(free_space(&d).unwrap() > 0);
    let (sz, _, name) = dir_entry(&d.join("MODA").join("A.DDS")).unwrap();
    assert_eq!((sz, name.to_string_lossy().as_ref()), (100_000, "a.dds"));
    set_attributes(&a, 0).unwrap();
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn too_many_links_error_code() {
    let d = lab("fsops2");
    let a = d.join("a.bin");
    fs::write(&a, b"x").unwrap();
    let mut made = 0;
    let mut err = None;
    for i in 0..1100 {
        match create_hard_link(&d.join(format!("l{i}.bin")), &a) {
            Ok(()) => made += 1,
            Err(e) => {
                err = Some(e);
                break;
            }
        }
    }
    let e = err.expect("the NTFS limit");
    println!("links made {made}, then {e:?}");
    // CreateHardLinkW: «more than 1023 links» fails: the original name plus 1023 links.
    assert_eq!(made, 1023, "1024 names per file");
    assert_eq!(e.raw_os_error(), Some(ERROR_TOO_MANY_LINKS));
    fs::remove_dir_all(&d).unwrap();
}
