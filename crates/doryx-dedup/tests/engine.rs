//! The engine on lab folders: scan → apply → shared bytes, protection, checks, split with the
//! original times, skips, chunks of 1000 names, and power cuts at every journal step.

mod common;

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use common::*;
use doryx_dedup::check::{self, CheckOptions};
use doryx_dedup::fsops::{self, ATTR_READONLY};
use doryx_dedup::journal;
use doryx_dedup::links::{ChangesFile, LinksFile, Via};
use doryx_dedup::ops::{self, ApplyOptions, OpControl, OpError, SplitTarget, Step};
use doryx_dedup::policy::Reason;
use doryx_dedup::store::{self, Store};

const SZ: usize = 100_000;

struct Fx {
    root: PathBuf,
    mods: PathBuf,
    st: Store,
}

impl Fx {
    fn p(&self, rel: &str) -> PathBuf {
        self.mods.join(rel)
    }
}

/// Mods with one identical content X in A, B and C (C at another path), a same-size different
/// content in D, a generator output with X and a generator-target copy in E, Root, small files,
/// plugins and overwrite.
fn fixture(name: &str) -> Fx {
    let root = lab(name);
    let mods = root.join("mods");
    let x = bytes(1, SZ);
    put(&mods.join(r"Mod A\textures\a.dds"), &x);
    put(&mods.join(r"Mod B\Textures\A.dds"), &x);
    put(&mods.join(r"Мод C\textures\other\b.dds"), &x);
    put(&mods.join(r"Mod D\textures\a.dds"), &bytes(2, SZ));
    put(&mods.join(r"Pandora_Output\meshes\x.hkx"), &x);
    put(&mods.join(r"Mod E\meshes\x.hkx"), &x);
    put(&mods.join(r"Mod F\textures\small.dds"), &bytes(3, 2000));
    put(&mods.join(r"Mod F\textures\small2.dds"), &bytes(3, 2000));
    put(&mods.join(r"Mod G\Root\x.dds"), &x);
    put(&mods.join(r"Mod G\x.esp"), &x);
    put(&mods.join(r"Mod H\x.esp"), &x);
    put(&root.join(r"overwrite\textures\a.dds"), &x);
    // Distinct original times.
    for (i, rel) in [r"Mod A\textures\a.dds", r"Mod B\Textures\A.dds", r"Мод C\textures\other\b.dds"].iter().enumerate() {
        fsops::set_times(&mods.join(rel), Some(ft(i as u64 * 100)), Some(ft(i as u64 * 100 + 1)), Some(ft(i as u64 * 100 + 2))).unwrap();
    }
    let st = Store::new(root.join(r"dxmod\dedup"));
    Fx { root, mods, st }
}

fn ctl<'a>(cancel: &'a AtomicBool) -> OpControl<'a> {
    OpControl { cancel, progress: &|_, _| {}, crash: None }
}

#[test]
fn scan_apply_protect_check_split() {
    let f = fixture("e2e");
    let res = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
    assert_eq!(res.groups.len(), 1, "{:#?}", res.groups);
    let g = &res.groups[0];
    let names: Vec<&str> = g.recs.iter().map(|&i| res.recs[i as usize].path.as_str()).collect();
    assert_eq!(names, [r"Mod A\textures\a.dds", r"Mod B\Textures\A.dds", r"Мод C\textures\other\b.dds"]);
    let out = |r: Reason| res.summary.left_out.iter().find(|l| l.reason == r).map(|l| l.files).unwrap_or(0);
    assert_eq!(out(Reason::GeneratorOutput), 1);
    assert_eq!(out(Reason::GeneratorTarget), 1);
    assert_eq!(out(Reason::Overwrite), 1);
    assert_eq!(out(Reason::Root), 1);
    assert_eq!(out(Reason::Small), 2);
    assert_eq!(out(Reason::Plugin), 2);
    assert!(res.summary.files_hashed >= 4, "{:?}", res.summary);
    // A warm scan hashes nothing.
    let warm = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
    assert_eq!(warm.summary.files_hashed, 0);
    assert_eq!(warm.groups.len(), 1);

    let before = contents(&f.mods);
    let cancel = AtomicBool::new(false);
    let rep = ops::apply(&f.st, &f.mods, &plan_all(&res), &ApplyOptions::default(), &ctl(&cancel)).unwrap();
    assert_eq!((rep.groups, rep.files, rep.bytes), (1, 2, 2 * SZ as u64), "{:?}", rep.skipped);
    assert_eq!(contents(&f.mods), before, "no byte of any file changed");
    let three = [f.p(r"Mod A\textures\a.dds"), f.p(r"Mod B\Textures\A.dds"), f.p(r"Мод C\textures\other\b.dds")];
    assert_eq!(ids(&three).len(), 1, "one file on disk");
    let s = fsops::stat(&three[1]).unwrap();
    assert_eq!(s.nlink, 3);
    assert!(s.attrs & ATTR_READONLY != 0, "protected");
    assert_eq!(s.mtime, ft(2), "the keeper's times");
    assert!(temps(&f.root).is_empty());
    assert!(!journal::pending(&f.st));
    // The on-disk spelling of the replaced name is kept.
    let (_, _, spelled) = fsops::dir_entry(&f.p(r"mod b\textures\a.dds")).unwrap();
    assert_eq!(spelled.to_string_lossy(), "A.dds");
    let links = LinksFile::load(&f.st);
    assert_eq!(links.sets.len(), 1);
    assert_eq!(links.sets[0].names.len(), 3);
    assert_eq!(links.saved(), 2 * SZ as u64);
    // Protection: in-place writers fail loudly, the other copies stay intact.
    assert!(OpenOptions::new().write(true).truncate(true).open(&three[2]).is_err());
    assert!(fs::copy(f.p(r"Mod D\textures\a.dds"), &three[2]).is_err());
    assert_eq!(fs::read(&three[0]).unwrap(), bytes(1, SZ));
    // A second apply of the same plan does nothing.
    let res2 = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
    assert!(res2.groups.is_empty(), "already one file");
    // Check: clean.
    let stop = AtomicBool::new(false);
    let mut links = LinksFile::load(&f.st);
    let r = check::check(&f.mods, &mut links, &[], CheckOptions { content: true, writes: true }, None, &stop);
    assert!(r.changes.is_empty() && r.dropped.is_empty(), "{r:?}");

    // An in-place write through B (protection off, as a tool that clears the flag would).
    fsops::set_attributes(&three[1], s.attrs & !ATTR_READONLY).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    {
        let mut w = OpenOptions::new().write(true).truncate(true).open(&three[1]).unwrap();
        w.write_all(&bytes(9, SZ + 10)).unwrap();
    }
    let mut links = LinksFile::load(&f.st);
    let r = check::check(&f.mods, &mut links, &[], CheckOptions::default(), Some("CAO"), &stop);
    assert_eq!(r.changes.len(), 1, "{r:?}");
    let c = &r.changes[0];
    assert_eq!((c.size_before, c.size_after), (SZ as u64, SZ as u64 + 10));
    assert_eq!(c.via, Some((r"Mod B\Textures\A.dds".to_string(), Via::DirectoryEntry)), "{c:?}");
    assert_eq!(c.tool.as_deref(), Some("CAO"));
    assert!(links.sets[0].changed);
    // The same change is not reported twice.
    let again = check::check(&f.mods, &mut links.clone(), &r.changes, CheckOptions::default(), None, &stop);
    assert!(again.changes.is_empty());
    links.save(&f.st).unwrap();
    ChangesFile { changes: r.changes.clone() }.save(&f.st).unwrap();

    // Split everything, keeping the new content with the new times (a kept rewrite).
    let set = links.sets[0].clone();
    let t = SplitTarget { set: set.set.clone(), paths: set.names.iter().map(|n| n.path.clone()).collect(), current_times: true };
    let rep = ops::split(&f.st, &f.mods, &[t], &ctl(&cancel)).unwrap();
    assert_eq!(rep.files, 2);
    assert_eq!(ids(&three).len(), 3);
    for p in &three {
        assert_eq!(fs::read(p).unwrap(), bytes(9, SZ + 10));
        let s = fsops::stat(p).unwrap();
        assert_eq!(s.nlink, 1);
        assert!(s.attrs & ATTR_READONLY == 0);
    }
    assert!(LinksFile::load(&f.st).sets.is_empty());
    clean(&f.root);
}

#[test]
fn split_restores_original_times_and_attributes() {
    let f = fixture("split");
    let res = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
    let three = [f.p(r"Mod A\textures\a.dds"), f.p(r"Mod B\Textures\A.dds"), f.p(r"Мод C\textures\other\b.dds")];
    let orig: Vec<fsops::FileStat> = three.iter().map(|p| fsops::stat(p).unwrap()).collect();
    let cancel = AtomicBool::new(false);
    ops::apply(&f.st, &f.mods, &plan_all(&res), &ApplyOptions::default(), &ctl(&cancel)).unwrap();
    // Split one mod only: the other two stay linked.
    let links = LinksFile::load(&f.st);
    let set = &links.sets[0];
    let t = SplitTarget { set: set.set.clone(), paths: vec![r"Мод C\textures\other\b.dds".into()], current_times: false };
    let free = fsops::free_space(&f.mods).unwrap();
    assert!(free > SZ as u64);
    let rep = ops::split(&f.st, &f.mods, &[t], &ctl(&cancel)).unwrap();
    assert_eq!((rep.files, rep.bytes), (1, SZ as u64));
    let c = fsops::stat(&three[2]).unwrap();
    assert_eq!((c.nlink, c.mtime, c.ctime), (1, orig[2].mtime, orig[2].ctime));
    assert!(c.attrs & ATTR_READONLY == 0);
    assert_eq!(fsops::stat(&three[0]).unwrap().nlink, 2);
    assert_eq!(LinksFile::load(&f.st).sets[0].names.len(), 2);
    // Split the rest: everyone gets their original times and attributes back.
    let links = LinksFile::load(&f.st);
    let set = &links.sets[0];
    let t = SplitTarget { set: set.set.clone(), paths: set.names.iter().map(|n| n.path.clone()).collect(), current_times: false };
    ops::split(&f.st, &f.mods, &[t], &ctl(&cancel)).unwrap();
    for (p, o) in three.iter().zip(&orig) {
        let s = fsops::stat(p).unwrap();
        assert_eq!((s.nlink, s.mtime, s.ctime, s.attrs), (1, o.mtime, o.ctime, o.attrs), "{}", p.display());
        assert_eq!(fs::read(p).unwrap(), bytes(1, SZ));
    }
    assert_eq!(ids(&three).len(), 3);
    assert!(LinksFile::load(&f.st).sets.is_empty());
    // Not enough space: refused before anything is touched.
    let res = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
    ops::apply(&f.st, &f.mods, &plan_all(&res), &ApplyOptions::default(), &ctl(&cancel)).unwrap();
    let links = LinksFile::load(&f.st);
    assert_eq!(ops::split_need(&links, &SplitTarget { set: links.sets[0].set.clone(), paths: links.sets[0].names.iter().map(|n| n.path.clone()).collect(), current_times: false }), 2 * SZ as u64);
    clean(&f.root);
}

#[test]
fn a_split_of_the_keepers_mod_then_of_all_gives_everyone_their_own_times() {
    let f = fixture("split-two-steps");
    let three = [f.p(r"Mod A\textures\a.dds"), f.p(r"Mod B\Textures\A.dds"), f.p(r"Мод C\textures\other\b.dds")];
    let orig: Vec<fsops::FileStat> = three.iter().map(|p| fsops::stat(p).unwrap()).collect();
    let res = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
    let cancel = AtomicBool::new(false);
    ops::apply(&f.st, &f.mods, &plan_all(&res), &ApplyOptions::default(), &ctl(&cancel)).unwrap();
    let links = LinksFile::load(&f.st);
    let set = links.sets[0].clone();
    assert_eq!(set.keeper().unwrap().path, r"Mod A\textures\a.dds");
    // 1. the keeper's mod: A gets its own file, B is promoted to keeper of {B, C}
    let t = SplitTarget { set: set.set.clone(), paths: vec![r"Mod A\textures\a.dds".into()], current_times: false };
    ops::split(&f.st, &f.mods, &[t], &ctl(&cancel)).unwrap();
    let links = LinksFile::load(&f.st);
    assert_eq!(links.sets[0].keeper().unwrap().path, r"Mod B\Textures\A.dds");
    // 2. everything: B stays with the shared file and gets its own times back
    let t = SplitTarget { set: set.set.clone(), paths: links.sets[0].names.iter().map(|n| n.path.clone()).collect(), current_times: false };
    ops::split(&f.st, &f.mods, &[t], &ctl(&cancel)).unwrap();
    for (p, o) in three.iter().zip(&orig) {
        let s = fsops::stat(p).unwrap();
        assert_eq!((s.nlink, s.mtime, s.ctime, s.attrs), (1, o.mtime, o.ctime, o.attrs), "{}", p.display());
    }
    assert!(LinksFile::load(&f.st).sets.is_empty());
    clean(&f.root);
}

#[test]
fn skips_changed_in_use_attributes_and_other_volume_rules() {
    let f = fixture("skips");
    let x = bytes(1, SZ);
    put(&f.p(r"Mod I\textures\a.dds"), &x);
    put(&f.p(r"Mod J\textures\a.dds"), &x);
    put(&f.p(r"Mod K\textures\a.dds"), &x);
    let res = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
    assert_eq!(res.groups[0].recs.len(), 6);
    // After the scan: B changes (same size, other bytes), I is held by another program without
    // sharing, J gets the hidden attribute.
    fsops::set_attributes(&f.p(r"Mod B\Textures\A.dds"), 0).unwrap();
    {
        let mut w = OpenOptions::new().write(true).open(f.p(r"Mod B\Textures\A.dds")).unwrap();
        w.write_all(b"other").unwrap();
    }
    let held = OpenOptions::new().read(true).share_mode(0).open(f.p(r"Mod I\textures\a.dds")).unwrap();
    fsops::set_attributes(&f.p(r"Mod J\textures\a.dds"), 0x2).unwrap();
    let cancel = AtomicBool::new(false);
    let rep = ops::apply(&f.st, &f.mods, &plan_all(&res), &ApplyOptions::default(), &ctl(&cancel)).unwrap();
    drop(held);
    let why = |p: &str| rep.skipped.iter().find(|s| s.path == p).map(|s| s.reason);
    assert_eq!(why(r"Mod B\Textures\A.dds"), Some(Reason::Changed), "{:?}", rep.skipped);
    assert_eq!(why(r"Mod I\textures\a.dds"), Some(Reason::InUse));
    assert_eq!(why(r"Mod J\textures\a.dds"), Some(Reason::Attributes));
    assert_eq!(rep.files, 2, "C and K linked");
    assert_eq!(fs::read(f.p(r"Mod B\Textures\A.dds")).unwrap()[..5], *b"other");
    assert_eq!(fsops::stat(&f.p(r"Mod A\textures\a.dds")).unwrap().nlink, 3);
    assert!(rep.skipped.iter().all(|s| !s.detail.is_empty()));
    // A journal left behind refuses a new run until recovered.
    fs::write(f.st.path(store::JOURNAL), b"").unwrap();
    let e = ops::apply(&f.st, &f.mods, &[], &ApplyOptions::default(), &ctl(&cancel)).unwrap_err();
    assert_eq!(e, OpError::JournalPending);
    ops::recover(&f.st, &f.mods).unwrap();
    // The store lock keeps a second runner out.
    let lock = f.st.lock().unwrap();
    assert_eq!(ops::apply(&f.st, &f.mods, &[], &ApplyOptions::default(), &ctl(&cancel)).unwrap_err(), OpError::Busy);
    drop(lock);
    clean(&f.root);
}

#[test]
fn chunks_of_1000_names() {
    let root = lab("chunks");
    let mods = root.join("mods");
    let x = bytes(7, 4096);
    for i in 0..2005 {
        put(&mods.join(format!(r"Tiles\textures\t{i:04}.dds")), &x);
    }
    let st = Store::new(root.join(r"dxmod\dedup"));
    let res = run_scan(&mods, &st, &[]);
    assert_eq!(res.groups.len(), 1);
    assert_eq!(res.groups[0].recs.len(), 2005);
    let cancel = AtomicBool::new(false);
    let rep = ops::apply(&st, &mods, &plan_all(&res), &ApplyOptions::default(), &ctl(&cancel)).unwrap();
    let links = LinksFile::load(&st);
    let mut sizes: Vec<usize> = links.sets.iter().map(|s| s.names.len()).collect();
    sizes.sort();
    assert_eq!(sizes, [5, 1000, 1000], "{:?}", rep.skipped.len());
    assert_eq!(rep.files, 2005 - 3);
    for s in &links.sets {
        let n = fsops::stat(&mods.join(&s.names[0].path)).unwrap().nlink as usize;
        assert_eq!(n, s.names.len(), "{}", s.set);
        assert!(s.names.len() <= ops::CHUNK);
    }
    // Splitting everything back.
    let ts: Vec<SplitTarget> = links
        .sets
        .iter()
        .map(|s| SplitTarget { set: s.set.clone(), paths: s.names.iter().map(|n| n.path.clone()).collect(), current_times: false })
        .collect();
    let rep = ops::split(&st, &mods, &ts, &ctl(&cancel)).unwrap();
    assert_eq!(rep.files, 2005 - 3);
    assert!(contents(&mods).values().all(|v| *v == x));
    clean(&root);
}

/// Every name holds its original content; linked names share the file of their set; the others
/// stand alone; nothing temporary is left; `links.json` matches the disk.
fn assert_consistent(f: &Fx, expect: &std::collections::BTreeMap<String, Vec<u8>>) {
    assert_eq!(&contents(&f.mods), expect, "no file lost or changed");
    assert!(temps(&f.root).is_empty(), "{:?}", temps(&f.root));
    assert!(!journal::pending(&f.st));
    let links = LinksFile::load(&f.st);
    let mut in_sets = std::collections::HashSet::new();
    for s in &links.sets {
        assert!(s.names.len() >= 2);
        for n in &s.names {
            assert_eq!(id(&f.mods.join(&n.path)), s.id, "{} in {}", n.path, s.set);
            in_sets.insert(n.path.clone());
        }
        let st = fsops::stat(&f.mods.join(&s.names[0].path)).unwrap();
        assert_eq!(st.nlink as usize, s.names.len());
        assert!(st.attrs & ATTR_READONLY != 0, "protected after recovery");
    }
    for rel in [r"Mod A\textures\a.dds", r"Mod B\Textures\A.dds", r"Мод C\textures\other\b.dds"] {
        let s = fsops::stat(&f.mods.join(rel)).unwrap();
        if !in_sets.contains(rel) {
            assert_eq!(s.nlink, 1, "{rel} stands alone");
            assert!(s.attrs & ATTR_READONLY == 0, "{rel} keeps its own attributes");
        }
    }
}

#[test]
fn power_cut_at_every_apply_step() {
    let mut k = 0usize;
    loop {
        let f = fixture(&format!("cut-apply-{k}"));
        let res = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
        let expect = contents(&f.mods);
        let seen = AtomicUsize::new(0);
        let at: Mutex<Option<Step>> = Mutex::new(None);
        let crash = |s: Step| {
            let n = seen.fetch_add(1, Ordering::SeqCst);
            if n == k {
                *at.lock().unwrap() = Some(s);
                true
            } else {
                false
            }
        };
        let cancel = AtomicBool::new(false);
        let c = OpControl { cancel: &cancel, progress: &|_, _| {}, crash: Some(&crash) };
        let r = ops::apply(&f.st, &f.mods, &plan_all(&res), &ApplyOptions::default(), &c);
        let step = *at.lock().unwrap();
        match r {
            Err(OpError::Crashed) => {
                assert!(journal::pending(&f.st), "cut at {step:?}: the journal stays");
                let rec = ops::recover(&f.st, &f.mods).unwrap().expect("recovered");
                assert!(ops::recover(&f.st, &f.mods).unwrap().is_none(), "repeatable: nothing left");
                assert_consistent(&f, &expect);
                println!("apply cut {k} at {step:?}: linked {}, temps {}", rec.linked, rec.temps);
                // The run can be done again from a fresh scan.
                let res = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
                ops::apply(&f.st, &f.mods, &plan_all(&res), &ApplyOptions::default(), &ctl(&cancel)).unwrap();
                assert_consistent(&f, &expect);
                assert_eq!(fsops::stat(&f.p(r"Mod A\textures\a.dds")).unwrap().nlink, 3);
                clean(&f.root);
                k += 1;
            }
            Ok(_) => {
                assert_consistent(&f, &expect);
                clean(&f.root);
                assert!(k >= 9, "every step was cut ({k})");
                break;
            }
            Err(e) => panic!("{e}"),
        }
    }
}

#[test]
fn power_cut_at_every_split_step() {
    let mut k = 0usize;
    loop {
        let f = fixture(&format!("cut-split-{k}"));
        let three = [f.p(r"Mod A\textures\a.dds"), f.p(r"Mod B\Textures\A.dds"), f.p(r"Мод C\textures\other\b.dds")];
        let orig: Vec<fsops::FileStat> = three.iter().map(|p| fsops::stat(p).unwrap()).collect();
        let res = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
        let expect = contents(&f.mods);
        let cancel = AtomicBool::new(false);
        ops::apply(&f.st, &f.mods, &plan_all(&res), &ApplyOptions::default(), &ctl(&cancel)).unwrap();
        let links = LinksFile::load(&f.st);
        let set = &links.sets[0];
        let t = SplitTarget { set: set.set.clone(), paths: set.names.iter().map(|n| n.path.clone()).collect(), current_times: false };
        let seen = AtomicUsize::new(0);
        let crash = |_s: Step| seen.fetch_add(1, Ordering::SeqCst) == k;
        let c = OpControl { cancel: &cancel, progress: &|_, _| {}, crash: Some(&crash) };
        match ops::split(&f.st, &f.mods, &[t], &c) {
            Err(OpError::Crashed) => {
                ops::recover(&f.st, &f.mods).unwrap().expect("recovered");
                assert_consistent(&f, &expect);
                // Names already split have their original times.
                let links = LinksFile::load(&f.st);
                for (p, o) in three.iter().zip(&orig) {
                    let s = fsops::stat(p).unwrap();
                    let rel = p.strip_prefix(&f.mods).unwrap().display().to_string();
                    if !links.sets.iter().any(|s| s.names.iter().any(|n| n.path == rel)) {
                        assert_eq!((s.mtime, s.ctime), (o.mtime, o.ctime), "{rel} after cut {k}");
                    }
                }
                // And the split can be finished.
                if let Some(set) = links.sets.first() {
                    let t = SplitTarget { set: set.set.clone(), paths: set.names.iter().map(|n| n.path.clone()).collect(), current_times: false };
                    ops::split(&f.st, &f.mods, &[t], &ctl(&cancel)).unwrap();
                }
                for (p, o) in three.iter().zip(&orig) {
                    let s = fsops::stat(p).unwrap();
                    assert_eq!((s.nlink, s.mtime, s.ctime, s.attrs), (1, o.mtime, o.ctime, o.attrs));
                }
                assert_consistent(&f, &expect);
                clean(&f.root);
                k += 1;
            }
            Ok(_) => {
                assert_consistent(&f, &expect);
                clean(&f.root);
                assert!(k >= 7, "every step was cut ({k})");
                break;
            }
            Err(e) => panic!("{e}"),
        }
    }
}

/// A linked fixture whose shared file was then rewritten in place through Mod B («NEW…», same
/// size), with the change recorded; `old.bin` holds the old content.
fn rewritten(name: &str) -> (Fx, String, PathBuf) {
    let f = fixture(name);
    let res = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
    let cancel = AtomicBool::new(false);
    ops::apply(&f.st, &f.mods, &plan_all(&res), &ApplyOptions::default(), &ctl(&cancel)).unwrap();
    let b = f.p(r"Mod B\Textures\A.dds");
    fsops::set_attributes(&b, 0).unwrap();
    {
        let mut w = OpenOptions::new().write(true).open(&b).unwrap();
        w.write_all(b"NEW").unwrap();
    }
    let stop = AtomicBool::new(false);
    let mut links = LinksFile::load(&f.st);
    let r = check::check(&f.mods, &mut links, &[], CheckOptions { content: true, writes: true }, None, &stop);
    assert_eq!(r.changes.len(), 1, "same size, new bytes: found by content");
    links.save(&f.st).unwrap();
    let source = f.root.join("old.bin");
    fs::write(&source, bytes(1, SZ)).unwrap();
    (f, links.sets[0].set.clone(), source)
}

fn new_content() -> Vec<u8> {
    let mut v = bytes(1, SZ);
    v[..3].copy_from_slice(b"NEW");
    v
}

#[test]
fn an_older_content_comes_back_from_a_source_file() {
    let (f, key, source) = rewritten("restore");
    let cancel = AtomicBool::new(false);
    let three = [f.p(r"Mod A\textures\a.dds"), f.p(r"Mod B\Textures\A.dds"), f.p(r"Мод C\textures\other\b.dds")];
    let kept = f.root.join(r"dxmod\dedup\kept\a.dds");
    // A wrong source is refused and changes nothing.
    let wrong = f.root.join("wrong.bin");
    fs::write(&wrong, bytes(5, SZ)).unwrap();
    let e = ops::restore_content(&f.st, &f.mods, &key, &wrong, Some(r"Mod B\Textures\A.dds"), &kept, true, &ctl(&cancel)).unwrap_err();
    assert!(e.to_string().contains("хэш"), "{e}");
    assert_eq!(fs::read(&three[0]).unwrap(), new_content());
    // The writer keeps the new content, the others get the old one back, linked again; the new
    // content is also kept aside, checked.
    let rep = ops::restore_content(&f.st, &f.mods, &key, &source, Some(r"Mod B\Textures\A.dds"), &kept, true, &ctl(&cancel)).unwrap();
    assert!(rep.skipped.is_empty(), "{:?}", rep.skipped);
    assert_eq!(rep.writer.as_deref(), Some(r"Mod B\Textures\A.dds"));
    assert_eq!(fs::read(&kept).unwrap(), new_content());
    assert_eq!(fs::read(&three[0]).unwrap(), bytes(1, SZ));
    assert_eq!(fs::read(&three[2]).unwrap(), bytes(1, SZ));
    assert_eq!(fs::read(&three[1]).unwrap(), new_content());
    assert_eq!(id(&three[0]), id(&three[2]));
    assert_ne!(id(&three[0]), id(&three[1]));
    assert_eq!(fsops::stat(&three[1]).unwrap().nlink, 1);
    let links = LinksFile::load(&f.st);
    assert_eq!(links.sets.len(), 1);
    assert_eq!(links.sets[0].names.len(), 2);
    assert!(!links.sets[0].changed);
    assert!(temps(&f.root).is_empty());
    clean(&f.root);
}

#[test]
fn restore_leaves_a_replaced_name_and_a_stale_writer_alone() {
    let (f, key, source) = rewritten("restore-stale");
    let cancel = AtomicBool::new(false);
    let three = [f.p(r"Mod A\textures\a.dds"), f.p(r"Mod B\Textures\A.dds"), f.p(r"Мод C\textures\other\b.dds")];
    // Since the check, a mod update replaced C's file (its own file now), and the writer named in
    // the change (B) was replaced too.
    for (p, seed) in [(&three[2], 7u64), (&three[1], 8)] {
        let tmp = p.with_extension("upd");
        fs::write(&tmp, bytes(seed, SZ)).unwrap();
        fsops::rename_replace(&tmp, p, true).unwrap();
    }
    let kept = f.root.join(r"dxmod\dedup\kept\a.dds");
    let rep = ops::restore_content(&f.st, &f.mods, &key, &source, Some(r"Mod B\Textures\A.dds"), &kept, true, &ctl(&cancel)).unwrap();
    // The update's files are untouched; the writer did not count; the new content was kept.
    assert_eq!(fs::read(&three[2]).unwrap(), bytes(7, SZ));
    assert_eq!(fs::read(&three[1]).unwrap(), bytes(8, SZ));
    assert_eq!(rep.writer, None);
    assert_eq!(fs::read(&kept).unwrap(), new_content(), "the only other copy of the new content");
    assert_eq!(fs::read(&three[0]).unwrap(), bytes(1, SZ), "A was still linked: the old content is back");
    let gone: Vec<&str> = rep.skipped.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(gone, [r"Mod B\Textures\A.dds", r"Мод C\textures\other\b.dds"]);
    assert!(rep.skipped.iter().all(|s| s.reason == Reason::Changed && s.detail.contains("Связь уже снята")));
    assert!(temps(&f.root).is_empty());
    assert!(!journal::pending(&f.st));
    clean(&f.root);
}

#[test]
fn power_cut_at_every_restore_step() {
    let mut k = 0usize;
    loop {
        let (f, key, source) = rewritten(&format!("cut-restore-{k}"));
        let three = [f.p(r"Mod A\textures\a.dds"), f.p(r"Mod B\Textures\A.dds"), f.p(r"Мод C\textures\other\b.dds")];
        let kept = f.root.join(r"dxmod\dedup\kept\a.dds");
        let seen = AtomicUsize::new(0);
        let at: Mutex<Option<Step>> = Mutex::new(None);
        let crash = |s: Step| {
            let hit = seen.fetch_add(1, Ordering::SeqCst) == k;
            if hit {
                *at.lock().unwrap() = Some(s);
            }
            hit
        };
        let cancel = AtomicBool::new(false);
        let c = OpControl { cancel: &cancel, progress: &|_, _| {}, crash: Some(&crash) };
        let r = ops::restore_content(&f.st, &f.mods, &key, &source, None, &kept, true, &c);
        let step = *at.lock().unwrap();
        let cut = matches!(r, Err(OpError::Crashed));
        if cut {
            ops::recover(&f.st, &f.mods).unwrap();
        } else {
            r.unwrap();
        }
        // Nothing lost: every name has the old or the new content, the new content exists
        // somewhere (a name or `kept`), no temporary names, the record matches the disk.
        let mut has_new = kept.is_file() && fs::read(&kept).unwrap() == new_content();
        for p in &three {
            let d = fs::read(p).unwrap();
            assert!(d == bytes(1, SZ) || d == new_content(), "cut {k} at {step:?}: {}", p.display());
            has_new |= d == new_content();
        }
        assert!(has_new, "cut {k} at {step:?}: the new content is gone");
        assert!(temps(&f.mods).is_empty(), "cut {k} at {step:?}: {:?}", temps(&f.mods));
        assert!(!journal::pending(&f.st));
        let links = LinksFile::load(&f.st);
        for s in &links.sets {
            for n in &s.names {
                assert_eq!(id(&f.mods.join(&n.path)), s.id, "cut {k} at {step:?}: {}", n.path);
            }
        }
        println!("restore cut {k} at {step:?}: kept {}", kept.is_file());
        clean(&f.root);
        if !cut {
            assert!(k >= 5, "every step was cut ({k})");
            break;
        }
        k += 1;
    }
}

#[test]
fn split_and_recovery_leave_a_foreign_split_name_alone() {
    let f = fixture("foreign");
    let res = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
    let cancel = AtomicBool::new(false);
    ops::apply(&f.st, &f.mods, &plan_all(&res), &ApplyOptions::default(), &ctl(&cancel)).unwrap();
    let c = f.p(r"Мод C\textures\other\b.dds");
    let foreign = fsops::sibling(&c, "dxmod-split");
    fs::write(&foreign, b"somebody's file").unwrap();
    let links = LinksFile::load(&f.st);
    let set = &links.sets[0];
    let t = SplitTarget { set: set.set.clone(), paths: vec![r"Мод C\textures\other\b.dds".into()], current_times: false };
    let rep = ops::split(&f.st, &f.mods, std::slice::from_ref(&t), &ctl(&cancel)).unwrap();
    assert_eq!(rep.files, 0);
    assert_eq!(rep.skipped[0].reason, Reason::Changed);
    assert!(rep.skipped[0].detail.contains("Мешает чужой файл"), "{}", rep.skipped[0].detail);
    assert_eq!(fs::read(&foreign).unwrap(), b"somebody's file");
    // A recovery of a split of that name leaves it too (other size).
    let crash = |s: Step| s == Step::Begin;
    let c2 = OpControl { cancel: &cancel, progress: &|_, _| {}, crash: Some(&crash) };
    assert_eq!(ops::split(&f.st, &f.mods, &[t], &c2).unwrap_err(), OpError::Crashed);
    let rec = ops::recover(&f.st, &f.mods).unwrap().unwrap();
    assert!(rec.notes.iter().any(|n| n.contains("посторонний")), "{:?}", rec.notes);
    assert_eq!(fs::read(&foreign).unwrap(), b"somebody's file");
    fs::remove_file(&foreign).unwrap();
    clean(&f.root);
}

#[test]
fn a_split_of_a_busy_copy_says_busy() {
    let f = fixture("busy-split");
    let res = run_scan(&f.mods, &f.st, &["Pandora_Output"]);
    let cancel = AtomicBool::new(false);
    ops::apply(&f.st, &f.mods, &plan_all(&res), &ApplyOptions::default(), &ctl(&cancel)).unwrap();
    let c = f.p(r"Мод C\textures\other\b.dds");
    let held = OpenOptions::new().read(true).share_mode(0).open(&c).unwrap();
    let links = LinksFile::load(&f.st);
    let t = SplitTarget { set: links.sets[0].set.clone(), paths: vec![r"Мод C\textures\other\b.dds".into()], current_times: false };
    let rep = ops::split(&f.st, &f.mods, &[t], &ctl(&cancel)).unwrap();
    drop(held);
    assert_eq!(rep.skipped[0].reason, Reason::InUse);
    clean(&f.root);
}

#[test]
fn copy_replace_never_writes_through_a_link() {
    let root = lab("copy-replace");
    let a = root.join(r"mods\A\Root\x.ini");
    let b = root.join(r"backup\x.ini");
    put(&a, b"original");
    fs::create_dir_all(b.parent().unwrap()).unwrap();
    fsops::create_hard_link(&b, &a).unwrap();
    let src = root.join("changed.ini");
    fs::write(&src, b"changed by the game").unwrap();
    fsops::copy_replace(&src, &a).unwrap();
    assert_eq!(fs::read(&a).unwrap(), b"changed by the game");
    assert_eq!(fs::read(&b).unwrap(), b"original", "the other name keeps its file");
    // Over a read-only name too, without touching the other name's attribute.
    fsops::create_hard_link(&root.join("c.ini"), &b).unwrap();
    fsops::set_attributes(&b, ATTR_READONLY).unwrap();
    fsops::copy_replace(&src, &b).unwrap();
    assert_eq!(fs::read(&b).unwrap(), b"changed by the game");
    assert!(fsops::stat(&root.join("c.ini")).unwrap().attrs & ATTR_READONLY != 0);
    assert_eq!(fs::read(root.join("c.ini")).unwrap(), b"original");
    clean(&root);
}

#[allow(dead_code)]
fn unused(_: &Path) {}

/// DXMod's own service folders in `mods\` (`.dxmod-*`, e.g. «Примерочная»'s cross-volume staging
/// `.dxmod-tryon`) and hidden folders are never mods: the scan skips them as doryx-core and MO2
/// do, so their copies are never grouped or linked.
#[test]
fn service_and_hidden_folders_of_mods_are_never_scanned() {
    let root = lab("service-folders");
    let mods = root.join("mods");
    let x = bytes(7, SZ);
    put(&mods.join(r"Mod A\textures\a.dds"), &x);
    put(&mods.join(r".dxmod-tryon\2026-11-18_15-02-11\mods\Tried\textures\a.dds"), &x);
    put(&mods.join(r".dxmod-replaced\Old\textures\a.dds"), &x);
    put(&mods.join(r"Hidden\textures\a.dds"), &x);
    let hidden = mods.join("Hidden");
    let attrs = std::os::windows::fs::MetadataExt::file_attributes(&fs::metadata(&hidden).unwrap());
    fsops::set_attributes(&hidden, attrs | 0x2).unwrap();
    let st = Store::new(root.join(r"dxmod\dedup"));
    let res = run_scan(&mods, &st, &[]);
    assert!(res.groups.is_empty(), "nothing to group with: {:#?}", res.groups);
    assert!(
        res.recs.iter().all(|r| !r.path.starts_with(".dxmod-") && !r.path.starts_with("Hidden")),
        "{:?}",
        res.recs.iter().map(|r| r.path.clone()).collect::<Vec<_>>()
    );
    // A second ordinary mod with the same file is grouped with Mod A only.
    put(&mods.join(r"Mod B\textures\a.dds"), &x);
    let res = run_scan(&mods, &st, &[]);
    assert_eq!(res.groups.len(), 1);
    let names: Vec<&str> = res.groups[0].recs.iter().map(|&i| res.recs[i as usize].path.as_str()).collect();
    assert_eq!(names, [r"Mod A\textures\a.dds", r"Mod B\textures\a.dds"]);
    clean(&root);
}
