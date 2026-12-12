use super::fixture::{Fixture, fixture_save};
use super::*;

fn parse(fx: &Fixture) -> Ess {
    Ess::parse(fixture_save(fx)).expect("fixture parses")
}

fn group<'a>(f: &'a SaveFacts, script: &str, event: &str) -> &'a ThreadGroupFacts {
    f.groups
        .iter()
        .find(|g| g.script == script && g.event.as_deref() == Some(event))
        .unwrap_or_else(|| panic!("group {script}.{event} in {:?}", f.groups))
}

#[test]
fn fixture_parses_every_part() {
    let ess = parse(&Fixture::default());
    let h = &ess.header;
    assert_eq!((h.version, h.save_number, h.level), (12, 35, 2));
    assert_eq!(h.character, "Лунарис");
    assert_eq!(h.location, "Riverwood Trader");
    assert_eq!((h.shot_width, h.shot_height, h.shot_bpp), (4, 2, 4));
    assert_eq!(ess.plugins, ["Skyrim.esm", "Update.esm", "OCollector.esp"]);
    assert_eq!(ess.light_plugins, ["Light.esl"]);
    assert_eq!(ess.layout.table1.len(), 2);
    assert_eq!(ess.layout.table2.len(), 1);
    assert_eq!(ess.layout.table3.len(), 3, "the stored count is one less");
    assert_eq!(ess.layout.change_form_count, 3);
    assert_eq!((ess.layout.form_ids, ess.layout.visited_worldspaces), (3, 1));
    let p = ess.papyrus.as_ref().unwrap();
    assert_eq!(p.scripts.len(), 11);
    assert_eq!(p.instances.len(), 2 + 20 + 3 + 1);
    assert_eq!(p.references.len(), 2);
    assert_eq!(p.arrays.len(), 3);
    assert_eq!(p.threads.len(), 2 + 2 + 1 + 5 + 1);
    assert_eq!((p.stacks1.len(), p.stacks2.len()), (5, 1));
    assert_eq!((p.messages.len(), p.unknown_ids, p.unbinds), (2, 1, 1));
    assert!(!p.duplicates);
    let t = p.threads.iter().find(|t| t.id == 0x1bfa).unwrap();
    assert_eq!(t.frames.len(), 4);
    assert!(t.frames[3].native && t.frames[3].ops == 0);
    assert_eq!(ess.string(t.frames[0].script), "ocollectormain");
    assert_eq!(ess.string(t.frames[0].event), "OnInit");
    assert!(t.has_message && t.running(), "a running thread in a native call");

    let f = SaveFacts::of(&ess);
    assert_eq!(f.instances, 26);
    assert_eq!(f.unattached, 3);
    assert_eq!(f.threads, 11);
    assert_eq!(f.suspended_stacks, 6);
    assert_eq!(f.suspended_threads, 6);
    assert_eq!(f.running, 4, "2 Collector + 1 crow + the removed mod's thread");
    assert_eq!(f.terminated, 1);
    assert_eq!((f.undefined_scripts, f.undefined_instances), (1, 1));
    assert_eq!((f.undefined_threads, f.undefined_suspended), (1, 0));
    assert_eq!(f.running_threads.len(), 4);
    let r = f
        .running_threads
        .iter()
        .find(|r| r.script == "ocollectormain")
        .unwrap();
    assert_eq!(r.scripts, ["armor", "ocollectormain"]);
    assert_eq!(r.waits_on.as_deref(), Some("Armor.HasKeywordString"));
    assert_eq!(f.groups[0].script, "OCollectorMCM");
    assert_eq!(f.groups[0].event.as_deref(), Some("OnConfigManagerReady"));
    assert_eq!((f.groups[0].count, f.groups[0].suspended), (5, 5));
    let crows = group(&f, "DynamicCrowSwitch", "OnWeatherChange");
    assert_eq!((crows.count, crows.running, crows.terminated), (2, 1, 1));
    assert_eq!(group(&f, "ocollectormain", "OnUpdate").suspended, 1);
    assert_eq!(group(&f, "OCollectorMCM", "OnInit").running, 1);
    assert_eq!(f.max_depth, 5);
    let removed = f.scripts.iter().find(|s| s.name == "RemovedModScript").unwrap();
    assert!(removed.undefined && removed.instances == 1 && removed.references == 1);
    assert!(
        !f.scripts.iter().any(|s| s.undefined && s.name != "RemovedModScript"),
        "Form and utility are implicit scripts"
    );
}

#[test]
fn compressed_bodies_read_the_same() {
    let plain = SaveFacts::of(&parse(&Fixture::default()));
    for c in [Compression::Zlib, Compression::Lz4] {
        let fx = Fixture {
            compression: c,
            ..Fixture::default()
        };
        let mut f = SaveFacts::of(&parse(&fx));
        assert_eq!(f.compression, Some(c));
        assert!(f.file_size < plain.file_size, "{c:?} is smaller");
        f.compression = plain.compression;
        f.file_size = plain.file_size;
        assert_eq!(f, plain, "{c:?}");
    }
}

#[test]
fn rewriting_without_changes_gives_the_same_bytes() {
    let data = fixture_save(&Fixture::default());
    let ess = Ess::parse(data.clone()).unwrap();
    let out = clean(&ess, &CleanSpec::default()).unwrap();
    assert!(out.selection.is_empty());
    assert_eq!(out.bytes, data);
}

#[test]
fn zero_threads_nops_every_frame_of_the_chosen_running_threads() {
    let data = fixture_save(&Fixture::default());
    let ess = Ess::parse(data.clone()).unwrap();
    let spec = CleanSpec {
        zero_scripts: vec!["ocollectormcm".into(), "OCollectorMain".into()],
        ..CleanSpec::default()
    };
    let out = clean(&ess, &spec).unwrap();
    assert_eq!(out.selection.zero_threads.len(), 2, "suspended OCollectorMCM ones stay");
    // 8 frames with code, 63 bytes of opcodes each → 5 NOPs.
    assert_eq!(data.len() - out.bytes.len(), 8 * (63 - 5));
    let after = Ess::parse(out.bytes.clone()).expect("the cleaned save parses");
    let p = after.papyrus.as_ref().unwrap();
    for id in [0x5b2, 0x1bfa] {
        let t = p.threads.iter().find(|t| t.id == id).unwrap();
        assert!(t.frames.iter().all(|f| f.native || f.zeroed), "{id:x}");
        assert!(t.stopped() && !t.running(), "{id:x}");
        // ReSaver's «terminated» also wants no pending function message (1bfa has one).
        assert_eq!(t.terminated(), id == 0x5b2);
    }
    let before = SaveFacts::of(&ess);
    let f = SaveFacts::of(&after);
    assert_eq!(f.threads, before.threads);
    assert_eq!(f.terminated, before.terminated + 2);
    assert_eq!(f.running, before.running - 2);
    assert_eq!(f.instances, before.instances);
    assert_eq!(f.suspended_stacks, before.suspended_stacks);
    // The file location table points at the moved form id array.
    let flt = after.layout.flt;
    let off = u32::from_le_bytes(after.body[flt..flt + 4].try_into().unwrap()) as usize;
    assert_eq!(off, after.header.head_len + after.layout.tail);
    // Cleaning the clean save again changes nothing.
    let again = clean(&after, &spec).unwrap();
    assert!(again.selection.zero_threads.is_empty());
    assert_eq!(again.bytes, out.bytes);
}

#[test]
fn remove_unattached_and_undefined() {
    let ess = parse(&Fixture::default());
    let before = SaveFacts::of(&ess);
    let out = clean(
        &ess,
        &CleanSpec {
            remove_unattached: true,
            ..CleanSpec::default()
        },
    )
    .unwrap();
    assert_eq!(out.selection.unattached.len(), 3);
    let f = SaveFacts::of(&Ess::parse(out.bytes).unwrap());
    assert_eq!((f.instances, f.unattached), (before.instances - 3, 0));
    assert_eq!(f.scripts.len(), before.scripts.len());

    let out = clean(
        &ess,
        &CleanSpec {
            remove_undefined: true,
            ..CleanSpec::default()
        },
    )
    .unwrap();
    let s = &out.selection;
    assert_eq!(
        (
            s.undefined_scripts.len(),
            s.undefined_instances.len(),
            s.undefined_references.len(),
            s.undefined_threads.len()
        ),
        (1, 1, 1, 1)
    );
    let after = Ess::parse(out.bytes).unwrap();
    let f = SaveFacts::of(&after);
    assert_eq!(f.scripts.len(), before.scripts.len() - 1);
    assert_eq!(f.instances, before.instances - 1);
    assert_eq!(f.references, before.references - 1);
    assert_eq!((f.undefined_scripts, f.undefined_instances), (0, 0));
    let t = after
        .papyrus
        .as_ref()
        .unwrap()
        .threads
        .iter()
        .find(|t| t.id == 0x777)
        .unwrap();
    assert!(t.terminated(), "the removed mod's thread is zeroed");
}

#[test]
fn compressed_saves_are_cleaned_and_compressed_again() {
    let plain = parse(&Fixture::default());
    let spec = CleanSpec {
        zero_scripts: vec!["OCollectorMCM".into()],
        remove_unattached: true,
        remove_undefined: true,
    };
    let want = SaveFacts::of(&Ess::parse(clean(&plain, &spec).unwrap().bytes).unwrap());
    for c in [Compression::Zlib, Compression::Lz4] {
        let ess = parse(&Fixture {
            compression: c,
            ..Fixture::default()
        });
        let out = clean(&ess, &spec).unwrap();
        let mut f = SaveFacts::of(&Ess::parse(out.bytes).unwrap());
        assert_eq!(f.compression, Some(c));
        f.compression = want.compression;
        f.file_size = want.file_size;
        assert_eq!(f, want, "{c:?}");
    }
}

#[test]
fn damaged_saves_fail_without_panicking() {
    let data = fixture_save(&Fixture::default());
    let head_len = parse_header(&data).unwrap().head_len;
    for cut in (0..data.len()).step_by(7) {
        let r = Ess::parse(data[..cut].to_vec());
        if cut > head_len {
            assert!(r.is_err() || r.as_ref().unwrap().papyrus.is_err(), "cut {cut}");
        }
    }
    // Flipped bytes inside the Papyrus section: an error or a parse, never a panic.
    let ess = Ess::parse(data.clone()).unwrap();
    let start = head_len + ess.papyrus.as_ref().unwrap().start;
    for k in (start..data.len()).step_by(3) {
        let mut d = data.clone();
        d[k] ^= 0xA5;
        let _ = Ess::parse(d).map(|e| SaveFacts::of(&e));
    }
    assert!(Ess::parse(b"TESV_SAVEGAME".to_vec()).is_err());
    assert!(parse_header(b"not a save").is_err());
}

#[test]
fn header_shot_and_thumbnail() {
    let dir = std::env::temp_dir().join(format!("dxmod-ess-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("Save1.ess");
    std::fs::write(&p, fixture_save(&Fixture::default())).unwrap();
    let (h, shot) = read_header_and_shot(&p).unwrap();
    assert_eq!(shot.len(), 32);
    assert_eq!(&shot[4..8], &[30, 100, 225, 255]);
    let (rgb, w, ht) = thumbnail(&h, &shot, 2).unwrap();
    assert_eq!((w, ht), (2, 1));
    // Pixels 0,1 and 4,5 averaged: red (0+30+120+150)/4 = 75.
    assert_eq!(&rgb[..3], &[75, 100, 180]);
    let _ = std::fs::remove_dir_all(&dir);
}
