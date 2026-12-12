//! MO2 parity, part 3 stage 2: «необязательные» plugins on a synthetic instance — the list (root
//! plugins with their state, plugins of sub-folders, hidden files left out), a plugin made optional
//! and brought back (the plugin list and its files as MO2 leaves them: gone, then back at the end
//! switched off), one timeline event each, a restore of the snapshot before the move puts the
//! plugin back (also after a rename of the mod), a taken name, bad paths and the refusals.

use serde_json::json;

use super::*;

use crate::api::{TimelineEvent, TimelineEventKind as K, TimelineQuery};
use crate::listedit::optional::{HUNT, OVERWRITE};

fn events(core: &Core) -> Vec<TimelineEvent> {
    core.list_timeline(&TimelineQuery { limit: 1000, before: None }).unwrap()
}

/// The newest event older than `id` that has a snapshot.
fn snapshot_before(core: &Core, id: &str) -> String {
    let evs = events(core);
    let i = evs.iter().position(|e| e.id == id).unwrap();
    evs[i + 1..].iter().find_map(|e| e.snapshot_id.clone()).unwrap()
}

fn list(core: &Core, id: u32) -> Value {
    serde_json::to_value(core.list_mod_plugins(i64::from(id)).unwrap()).unwrap()
}

/// The names of the plugin list with their state, in load order.
fn plugins(core: &Core) -> Vec<(String, bool)> {
    core.list_plugins().unwrap().into_iter().map(|p| (p.name, p.enabled)).collect()
}

fn names(f: &Fake, file: &str) -> Vec<String> {
    fs::read_to_string(f.profile.join(file))
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

#[test]
fn optional_plugins_go_both_ways_with_the_lists_and_the_timeline() {
    let f = fake_instance("opt-plugins");
    let m = f.mods.join("Patch Mod");
    write(&m.join("Extra.esp"), tes4(false, false, &["Skyrim.esm"]));
    write(&m.join(r"optional\Old Patch.esp"), tes4(false, false, &["Skyrim.esm"]));
    write(&m.join(r"docs\Hidden.esp.mohidden"), tes4(false, false, &[]));
    write(&m.join(r"Hidden Folder.mohidden\Inside.esp"), tes4(false, false, &[]));
    let (core, _log) = open(&f);
    let id = id_of(&core, "Patch Mod");

    // The list: root plugins with their state first, then the optional ones; hidden ones left out.
    assert_eq!(
        list(&core, id),
        json!([
            {"name": "Extra.esp", "path": "Extra.esp", "optional": false, "active": false},
            {"name": "Patch.esp", "path": "Patch.esp", "optional": false, "active": true},
            {"name": "Old Patch.esp", "path": r"optional\Old Patch.esp", "optional": true, "active": null},
        ])
    );
    assert_eq!(plugins(&core).iter().find(|p| p.0 == "Patch.esp"), Some(&("Patch.esp".to_string(), true)));
    let before = events(&core).len();

    // Out of the game: moved into `optional`, out of the plugin list and its files.
    let r = core.set_plugin_optional(i64::from(id), "patch.ESP", true).unwrap();
    assert_eq!(r.path, r"optional\Patch.esp");
    assert_eq!(r.message, "«Patch.esp» убран из игры: лежит в «Patch Mod\\optional»");
    assert!(m.join(r"optional\Patch.esp").is_file() && !m.join("Patch.esp").exists());
    assert!(!plugins(&core).iter().any(|p| p.0 == "Patch.esp"), "{:?}", plugins(&core));
    assert!(!names(&f, "plugins.txt").iter().any(|l| l.contains("Patch.esp")), "{:?}", names(&f, "plugins.txt"));
    assert!(!names(&f, "loadorder.txt").iter().any(|l| l == "Patch.esp"), "{:?}", names(&f, "loadorder.txt"));
    assert_eq!(list(&core, id)[2], json!({"name": "Patch.esp", "path": r"optional\Patch.esp", "optional": true, "active": null}));
    let evs = events(&core);
    assert_eq!(evs.len(), before + 1);
    assert_eq!((evs[0].kind, evs[0].title.as_str()), (K::Edit, "Плагин «Patch.esp» убран из игры («Patch Mod»)"));
    assert_eq!(r.timeline_event_id.as_deref(), Some(evs[0].id.as_str()));
    let s0 = snapshot_before(&core, &evs[0].id);
    assert!(core.wait_background(Duration::from_secs(60)));

    // Back into the game: the mod root, at the end of the list, switched off (as MO2 adds it).
    let r = core.set_plugin_optional(i64::from(id), r"optional\Patch.esp", false).unwrap();
    assert_eq!((r.path.as_str(), r.message.as_str()), ("Patch.esp", "«Patch.esp» снова в игре — включите его в «Плагинах»"));
    assert!(m.join("Patch.esp").is_file() && !m.join(r"optional\Patch.esp").exists());
    assert_eq!(plugins(&core).last(), Some(&("Patch.esp".to_string(), false)), "{:?}", plugins(&core));
    assert_eq!(names(&f, "loadorder.txt").last().map(String::as_str), Some("Patch.esp"));
    assert_eq!(events(&core)[0].title, "Плагин «Patch.esp» возвращён в игру («Patch Mod»)");
    assert!(core.wait_background(Duration::from_secs(60)));

    // Out again, then «Откатить сюда» to the snapshot before the first move: the plugin is back in
    // the root, enabled at its place, even after the mod was renamed.
    core.set_plugin_optional(i64::from(id), "Patch.esp", true).unwrap();
    core.rename_mod(id, "Патч").unwrap();
    let m = f.mods.join("Патч");
    assert!(m.join(r"optional\Patch.esp").is_file());
    let plan = core.plan_restore(&s0).unwrap();
    assert_eq!(plan.blocked, None);
    assert!(
        plan.warnings.iter().any(|w| w == "Плагины вернутся на прежнее место в папках модов: «Patch.esp» («Патч»)."),
        "{:?}",
        plan.warnings
    );
    core.restore_snapshot(&s0).unwrap();
    assert!(m.join("Patch.esp").is_file() && !m.join(r"optional\Patch.esp").exists());
    assert_eq!(names(&f, "loadorder.txt"), ["Skyrim.esm", "BaseMod.esm", "Patch.esp", "Broken.esp"]);
    assert!(plugins(&core).iter().any(|p| *p == ("Patch.esp".to_string(), true)), "{:?}", plugins(&core));
    // The optional plugin of the archive was never moved: it stays.
    assert!(m.join(r"optional\Old Patch.esp").is_file());
    assert!(core.wait_background(Duration::from_secs(60)));

    // A taken name is never written over.
    write(&m.join(r"optional\Extra.esp"), "other");
    let e = core.set_plugin_optional(i64::from(id), "Extra.esp", true).unwrap_err();
    assert_eq!(e.0, "В моде «Патч» уже есть «optional\\Extra.esp» — переименуйте один из файлов вручную.");
    assert_eq!(fs::read_to_string(m.join(r"optional\Extra.esp")).unwrap(), "other");
    assert!(m.join("Extra.esp").is_file());

    // Bad paths and wrong directions.
    let refuse = |path: &str, optional: bool| core.set_plugin_optional(i64::from(id), path, optional).unwrap_err().0;
    for bad in [r"..\Base Mod\BaseMod.esm", r"optional\..\..\x.esp", r"C:\x.esp", "", "a.esp:stream", r"optional\ .\x.esp"] {
        assert!(refuse(bad, true).contains("за пределы папки мода"), "{bad}: {}", refuse(bad, true));
    }
    assert!(refuse(r"textures\a.txt", false).contains("не плагин"));
    assert!(refuse("Missing.esp", true).contains("нет — обновите список"));
    assert_eq!(refuse("Patch.esp", false), "Плагин «Patch.esp» уже в корне мода.");
    assert_eq!(refuse(r"optional\Old Patch.esp", true), "Плагин «optional\\Old Patch.esp» уже необязательный — он не в корне мода.");

    // Rows without plugins of their own.
    assert_eq!(core.list_mod_plugins(-1).unwrap_err().0, OVERWRITE);
    assert_eq!(core.set_plugin_optional(-1, "a.esp", true).unwrap_err().0, OVERWRITE);
    let sep = id_of(&core, "Gameplay_separator");
    assert!(core.list_mod_plugins(i64::from(sep)).unwrap_err().0.starts_with("Это раздел"));
    assert!(core.list_mod_plugins(999_999).is_err());
    // A mod that is off: its root plugins are not active.
    let off = id_of(&core, "Off Mod");
    assert_eq!(list(&core, off), json!([{"name": "Off.esp", "path": "Off.esp", "optional": false, "active": false}]));
    let r = core.set_plugin_optional(i64::from(off), "Off.esp", true).unwrap();
    let r = core.set_plugin_optional(i64::from(off), &r.path, false).unwrap();
    assert_eq!(r.message, "«Off.esp» снова в корне мода — включите мод «Off Mod», и плагин появится в «Плагинах»");
    drop(core);
    cleanup(&f);
}

#[test]
fn optional_plugins_wait_for_mo2_and_the_hunt() {
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("opt-plugins-refusals");
    let (core, _log) = open(&f);
    let id = i64::from(id_of(&core, "Patch Mod"));
    let mods_before = tree(&f.mods);
    let lists_before = (names(&f, "plugins.txt"), names(&f, "loadorder.txt"));
    let before = events(&core).len();
    let mo2 = f.inst.join("ModOrganizer.exe");
    fs::copy(probe_exe(), &mo2).unwrap();
    let mut child = std::process::Command::new(&mo2).args(["--sleep", "20000"]).current_dir(&f.base).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let refused = core.set_plugin_optional(id, "Patch.esp", true).map(|r| r.path);
    // Reading works while MO2 runs.
    let listed = core.list_mod_plugins(id).map(|l| l.len());
    let _ = child.kill();
    let _ = child.wait();
    assert!(refused.unwrap_err().0.contains("Mod Organizer 2"));
    assert_eq!(listed.unwrap(), 1);
    // «Охотник» checks mods by their folders.
    *lock(&core.listedit.hunt_after) = Some(0);
    assert_eq!(core.set_plugin_optional(id, "Patch.esp", true).unwrap_err().0, HUNT);
    *lock(&core.listedit.hunt_after) = None;
    assert_eq!(tree(&f.mods), mods_before);
    assert_eq!((names(&f, "plugins.txt"), names(&f, "loadorder.txt")), lists_before);
    assert_eq!(events(&core).len(), before, "a refusal records nothing");
    // Allowed once both are gone.
    assert_eq!(core.set_plugin_optional(id, "Patch.esp", true).unwrap().path, r"optional\Patch.esp");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// A record of «Склад без дублей» naming the plugin follows the move and the restore that puts the
/// plugin back (the hard link keeps its name in its set).
#[test]
fn the_dedup_record_of_a_plugin_follows_the_move_and_the_restore() {
    use doryx_dedup::links::{LinkSet, LinksFile, Name, Orig};
    let f = fake_instance("opt-plugins-dedup");
    let (core, _log) = open(&f);
    let id = i64::from(id_of(&core, "Patch Mod"));
    let inst = core.with_session(|s| Ok(s.instance.clone())).unwrap();
    let store = crate::dedup::store_of(&inst);
    let name = |path: &str| Name { path: path.into(), keeper: false, orig: Orig::default() };
    let set = LinkSet {
        set: "g#0".into(),
        group: "g".into(),
        hash: "h".into(),
        size: 1,
        id: Default::default(),
        mtime: 0,
        protect: false,
        names: vec![name(r"Base Mod\Patch.esp"), name(r"Patch Mod\Patch.esp")],
        linked_ms: 0,
        checked_ms: None,
        changed: false,
    };
    LinksFile { version: 1, sets: vec![set], split: Vec::new() }.save(&store).unwrap();
    let paths = || -> Vec<String> { LinksFile::load(&store).sets[0].names.iter().map(|n| n.path.clone()).collect() };

    let r = core.set_plugin_optional(id, "Patch.esp", true).unwrap();
    assert_eq!(paths(), [r"Base Mod\Patch.esp", r"Patch Mod\optional\Patch.esp"]);
    let s0 = snapshot_before(&core, r.timeline_event_id.as_deref().unwrap());
    assert!(core.wait_background(Duration::from_secs(60)));
    core.restore_snapshot(&s0).unwrap();
    assert!(f.mods.join(r"Patch Mod\Patch.esp").is_file());
    assert_eq!(paths(), [r"Base Mod\Patch.esp", r"Patch Mod\Patch.esp"]);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Review of 03.12: a plugin made «необязательный» after a snapshot, then «Заменить» of its mod.
/// The old folder goes aside into `dxmod\replaced` WITH the plugin in `optional\` — but the move
/// changed that folder's time and top-level size, so it is not the snapshot's folder and a restore
/// to the snapshot never brings it back: the mod is reinstalled from the old archive (the plugin in
/// the root, as at the snapshot), or, without the archive, the newer version stays (said in the
/// plan). The move is done as `setPluginOptional` does it (the rename and its timeline note), so
/// the test also runs while a modding tool is open.
#[test]
fn a_restore_after_a_move_and_a_replace_never_brings_back_the_moved_folder() {
    use std::io::Write as _;
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("opt-plugins-replace");
    let dl = f.inst.join("downloads");
    fs::create_dir_all(&dl).unwrap();
    let zip_of = |path: &Path, files: &[(&str, &[u8])]| {
        let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (name, data) in files {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    };
    let esp = tes4(false, false, &["Skyrim.esm", "BaseMod.esm"]);
    let v1 = dl.join("Patch Mod-1-1-0.zip");
    zip_of(&v1, &[("Patch.esp", &esp), ("textures/a.txt", b"patch v1")]);
    let v2 = dl.join("Patch Mod-1-2-0.zip");
    zip_of(&v2, &[("Patch.esp", &esp), ("textures/a.txt", b"patch v2")]);
    let req = |archive: &Path, version: &str| crate::install::InstallRequest {
        archive: archive.display().to_string(),
        name: "Patch Mod".into(),
        mode: crate::install::InstallModeArg::Replace,
        fomod_session: None,
        enable: true,
        section: None,
        version: Some(version.into()),
        card: Some(false),
        bain_packages: None,
    };
    let (core, _log) = open(&f);
    let m = f.mods.join("Patch Mod");
    // Version 1 from its archive, then the snapshot S.
    core.install_mod(req(&v1, "1.0")).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    let s = core.mark_snapshot("S").unwrap().snapshot_id.unwrap();
    std::thread::sleep(Duration::from_millis(20));
    // «Убрать из игры»: Patch.esp into `optional\`.
    fs::create_dir_all(m.join("optional")).unwrap();
    fs::rename(m.join("Patch.esp"), m.join(r"optional\Patch.esp")).unwrap();
    let inst = core.with_session(|s| Ok(s.instance.clone())).unwrap();
    core.timeline_note_move(&inst, "Patch Mod", "Patch.esp", r"optional\Patch.esp");
    // «Заменить» with version 2: the moved folder goes aside.
    core.install_mod(req(&v2, "2.0")).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    let aside = fs::read_dir(f.inst.join(r"dxmod\replaced"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.join(r"optional\Patch.esp").is_file())
        .expect("the moved folder put aside");
    assert!(!aside.join("Patch.esp").exists());
    let from_of = |plan: &crate::api::RestorePlan| -> Vec<(String, String)> {
        plan.mods_to_bring_back
            .iter()
            .map(|b| (b.name.clone(), serde_json::to_value(b.from).unwrap().as_str().unwrap().to_string()))
            .collect()
    };
    // Without the old archive: nothing comes back from `replaced`, the newer version stays (said).
    let hidden = dl.join("hidden.bin");
    fs::rename(&v1, &hidden).unwrap();
    let plan = core.plan_restore(&s).unwrap();
    assert!(from_of(&plan).iter().all(|(n, _)| n != "Patch Mod"), "{plan:?}");
    assert!(plan.warnings.iter().any(|w| w.contains("Patch Mod")), "{:?}", plan.warnings);
    // With it: reinstalled from the archive, never from the moved folder.
    fs::rename(&hidden, &v1).unwrap();
    let plan = core.plan_restore(&s).unwrap();
    assert_eq!(plan.blocked, None);
    assert!(from_of(&plan).contains(&("Patch Mod".to_string(), "archive".to_string())), "{plan:?}");
    core.restore_snapshot(&s).unwrap();
    assert_eq!(fs::read(m.join(r"textures\a.txt")).unwrap(), b"patch v1");
    assert!(m.join("Patch.esp").is_file() && !m.join(r"optional\Patch.esp").exists(), "the plugin is where it was at S");
    assert!(aside.join(r"optional\Patch.esp").is_file(), "the moved folder stays aside");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Live check of 08.12: a plugin brought back leaves no empty `optional` folder behind — only the
/// folders it came from that are empty now go (never the mod root, never one with files left), and
/// a restore to a snapshot from when it was optional puts it back into `optional\`, folder made anew.
#[test]
fn a_plugin_brought_back_leaves_no_empty_folders() {
    let f = fake_instance("opt-plugins-empty-dirs");
    let m = f.mods.join("Patch Mod");
    write(&m.join(r"optional\sub\Deep.esp"), tes4(false, false, &["Skyrim.esm"]));
    let base = f.mods.join("Base Mod");
    write(&base.join(r"optional\Kept.esp"), tes4(false, false, &["Skyrim.esm"]));
    write(&base.join("Second.esp"), tes4(false, false, &["Skyrim.esm"]));
    let (core, _log) = open(&f);
    let id = i64::from(id_of(&core, "Patch Mod"));
    let base_id = i64::from(id_of(&core, "Base Mod"));

    // Nested: `optional\sub` and `optional` both empty after the move: both go, the mod root stays.
    let r = core.set_plugin_optional(id, r"optional\sub\Deep.esp", false).unwrap();
    assert_eq!(r.path, "Deep.esp");
    assert!(m.join("Deep.esp").is_file());
    assert!(!m.join("optional").exists(), "{:?}", tree(&m));
    assert!(m.join("Patch.esp").is_file() && m.join(r"textures\a.txt").is_file());
    assert!(core.wait_background(Duration::from_secs(60)));

    // Out and back: no `optional` left.
    core.set_plugin_optional(id, "Patch.esp", true).unwrap();
    assert!(m.join(r"optional\Patch.esp").is_file());
    assert!(core.wait_background(Duration::from_secs(60)));
    let s = core.mark_snapshot("S").unwrap().snapshot_id.unwrap();
    std::thread::sleep(Duration::from_millis(20));
    core.set_plugin_optional(id, r"optional\Patch.esp", false).unwrap();
    assert!(m.join("Patch.esp").is_file());
    assert!(!m.join("optional").exists(), "{:?}", tree(&m));
    assert!(core.wait_background(Duration::from_secs(60)));

    // Another plugin still in `optional`: the folder stays with it.
    core.set_plugin_optional(base_id, "Second.esp", true).unwrap();
    core.set_plugin_optional(base_id, r"optional\Second.esp", false).unwrap();
    assert!(base.join("Second.esp").is_file());
    assert!(base.join(r"optional\Kept.esp").is_file());
    assert!(core.wait_background(Duration::from_secs(60)));

    // «Откатить сюда» to S (Patch.esp optional): back into `optional\`, the folder made again.
    core.restore_snapshot(&s).unwrap();
    assert!(m.join(r"optional\Patch.esp").is_file() && !m.join("Patch.esp").exists(), "{:?}", tree(&m));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}
