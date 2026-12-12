//! «Карта мира конфликтов» on the fake build plus an invented world: a localized `Skyrim.esm`
//! with Tamriel (its Russian name in a loose strings table), «World A» moves a reference that
//! «World B» scales without mastering A (a lost edit). The scan, the memory answer, a changed
//! plugin, `refresh`, the map, the cell panel with the mod's Nexus id, the refusals, the task and
//! that nothing of the build is written; the pictures: a relief of the flat land and a paper map
//! (a synthetic flat-map mesh and DDS), both served through `dxpreview` as `/w/<token>.png`.

use std::fs;

use doryx_insight::plugin_scan::fixture::{Rec, group, header, record};
use doryx_insight::ru_radar::strings::write_table;
use doryx_insight::ru_radar::text::TableKind;
use doryx_insight::worldmap::model::{Picture, WorldCellClass};

use super::*;
use crate::events::EV_TASKS;
use crate::worldmap::{NO_WORLD, NOTE_NO_INSTANCE, TASK_WORLD_MAP};

pub(super) fn refr(form: u32, pos: [f32; 3], scale: Option<f32>) -> Vec<u8> {
    let mut data = Vec::new();
    for v in pos.iter().chain([0.0f32; 3].iter()) {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut subs = vec![(b"NAME", 0x700u32.to_le_bytes().to_vec()), (b"DATA", data)];
    if let Some(s) = scale {
        subs.push((b"XSCL", s.to_le_bytes().to_vec()));
    }
    record(&Rec {
        ty: b"REFR",
        form,
        compressed: false,
        subs,
    })
}

pub(super) fn cell(form: u32, x: i32, y: i32) -> Vec<u8> {
    let xclc = [x.to_le_bytes(), y.to_le_bytes(), 0u32.to_le_bytes()].concat();
    record(&Rec {
        ty: b"CELL",
        form,
        compressed: false,
        subs: vec![(b"DATA", vec![2, 0]), (b"XCLC", xclc)],
    })
}

/// A flat `LAND` at `h` VHGT units.
pub(super) fn land(form: u32, h: f32) -> Vec<u8> {
    let mut v = h.to_le_bytes().to_vec();
    v.extend(std::iter::repeat_n(0u8, 33 * 33 + 3));
    record(&Rec {
        ty: b"LAND",
        form,
        compressed: false,
        subs: vec![(b"VHGT", v)],
    })
}

/// A `WRLD` top group: optionally the world record, then one cell with its temporary children.
pub(super) fn wrld(world_rec: Option<Vec<u8>>, cells: &[(u32, i32, i32, Vec<Vec<u8>>)]) -> Vec<u8> {
    let mut sub = Vec::new();
    for (form, x, y, temp) in cells {
        sub.extend(cell(*form, *x, *y));
        let t = group(&form.to_le_bytes(), 9, &temp.concat());
        sub.extend(group(&form.to_le_bytes(), 6, &t));
    }
    let sb = group(&[0; 4], 5, &sub);
    let children = group(&[0; 4], 4, &sb);
    let mut top = world_rec.unwrap_or_default();
    top.extend(group(&0x3Cu32.to_le_bytes(), 1, &children));
    group(b"WRLD", 0, &top)
}

/// The fake build with the invented world (`land`: Skyrim.esm also has flat landscape).
pub(super) fn world_build(name: &str, land_too: bool) -> Fake {
    let f = fake_instance(name);
    let wrec = record(&Rec {
        ty: b"WRLD",
        form: 0x3C,
        compressed: false,
        subs: vec![
            (b"EDID", b"Tamriel\0".to_vec()),
            (b"FULL", 0x1234u32.to_le_bytes().to_vec()),
        ],
    });
    let mut temp = vec![refr(0x200, [100.0, 100.0, 0.0], None)];
    if land_too {
        temp.push(land(0x500, 0.0));
    }
    let mut sky = header(0x81, 1.71, &[]);
    sky.extend(group(
        b"STAT",
        0,
        &record(&Rec {
            ty: b"STAT",
            form: 0x700,
            compressed: false,
            subs: vec![(b"EDID", b"TestRock\0".to_vec())],
        }),
    ));
    sky.extend(wrld(Some(wrec), &[(0x100, 0, 0, temp)]));
    write(&f.data.join("Skyrim.esm"), sky);
    write(
        &f.data.join(r"Strings\Skyrim_RUSSIAN.strings"),
        write_table(TableKind::Strings, &[(0x1234, "Скайрим")]),
    );
    let mut a = header(0, 1.71, &["Skyrim.esm"]);
    a.extend(wrld(
        None,
        &[(0x100, 0, 0, vec![refr(0x200, [150.0, 100.0, 0.0], None)])],
    ));
    write(&f.mods.join(r"World A\WorldA.esp"), a);
    write(
        &f.mods.join(r"World A\meta.ini"),
        "[General]\r\nmodid=4242\r\n",
    );
    // World B also copies Tamriel's world record with a plain English name.
    let english = record(&Rec {
        ty: b"WRLD",
        form: 0x3C,
        compressed: false,
        subs: vec![
            (b"EDID", b"Tamriel\0".to_vec()),
            (b"FULL", b"Skyrim\0".to_vec()),
        ],
    });
    let mut b = header(0, 1.71, &["Skyrim.esm"]);
    b.extend(wrld(
        Some(english),
        &[(
            0x100,
            0,
            0,
            vec![refr(0x200, [100.0, 100.0, 0.0], Some(1.5))],
        )],
    ));
    write(&f.mods.join(r"World B\WorldB.esp"), b);
    let p = &f.profile;
    let ml = fs::read_to_string(p.join("modlist.txt")).unwrap();
    let (head, rest) = ml.split_once("\r\n").unwrap();
    write(
        &p.join("modlist.txt"),
        format!("{head}\r\n+World B\r\n+World A\r\n{rest}"),
    );
    write(
        &p.join("plugins.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n*BaseMod.esm\r\n*Patch.esp\r\n*Broken.esp\r\n*WorldA.esp\r\n*WorldB.esp\r\n",
    );
    write(
        &p.join("loadorder.txt"),
        "# This file was automatically generated by Mod Organizer.\r\nSkyrim.esm\r\nBaseMod.esm\r\nPatch.esp\r\nBroken.esp\r\nWorldA.esp\r\nWorldB.esp\r\n",
    );
    f
}

pub(super) const TAMRIEL: &str = "Skyrim.esm|0000003C";

#[test]
fn world_map_scan_memory_changes_and_panel() {
    let f = world_build("world-map", false);
    let (core, log) = open(&f);
    let watched = [f.data.clone(), f.mods.clone(), f.profile.clone()];
    let before: Vec<_> = watched.iter().map(|d| tree(d)).collect();

    let list = core.list_worlds(false).unwrap();
    assert_eq!(core.world_scans(), 1);
    assert_eq!((list.plugins, list.plugins_with_world), (6, 3));
    assert!(
        list.unreadable.is_empty() && list.notes.is_empty() && list.scanned_at.is_some(),
        "{list:?}"
    );
    assert_eq!(list.worlds.len(), 1);
    let w = &list.worlds[0];
    assert_eq!(
        (
            w.key.as_str(),
            w.editor_id.as_str(),
            w.name.as_deref(),
            w.owner.as_str()
        ),
        (TAMRIEL, "Tamriel", Some("Скайрим"), "Skyrim.esm")
    );
    assert_eq!(
        (
            w.plugins,
            w.cells,
            w.lost_cells,
            w.generator_cells,
            w.picture
        ),
        (2, 1, 1, 0, Picture::Grid)
    );
    let tasks = lock(&log)
        .iter()
        .filter(|(n, _)| n == EV_TASKS)
        .map(|(_, v)| v.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        tasks.contains(TASK_WORLD_MAP) && tasks.contains("Читаю плагины"),
        "{tasks}"
    );
    assert!(lock(&log).iter().any(|(n, v)| n == EV_TASKS
        && v.as_array().is_some_and(|a| {
            a.iter()
                .any(|t| t["id"] == TASK_WORLD_MAP && t["outcome"] == "done")
        })));
    // From memory while nothing changed.
    assert_eq!(core.list_worlds(false).unwrap(), list);
    assert_eq!(core.world_scans(), 1);

    let map = core.get_world_map(TAMRIEL).unwrap();
    assert_eq!(map.cells.len(), 1);
    let c = &map.cells[0];
    assert_eq!(
        (c.x, c.y, c.cls.objects, c.lost.objects, c.plugins),
        (0, 0, Some(WorldCellClass::Lost), 1, 2)
    );
    assert!(map.image.is_none());
    assert_eq!(map.pairs.len(), 1);
    assert_eq!(
        (map.pairs[0].loser.as_str(), map.pairs[0].winner.as_str()),
        ("WorldA.esp", "WorldB.esp")
    );
    assert_eq!(core.world_scans(), 1, "the map comes from the kept scan");
    // Names have their own key: a new strings table is read again without walking plugins.
    write(
        &f.data.join(r"Strings\Skyrim_RUSSIAN.strings"),
        write_table(TableKind::Strings, &[(0x1234, "Скайрим (новое)")]),
    );
    let renamed = core.list_worlds(false).unwrap();
    assert_eq!(renamed.worlds[0].name.as_deref(), Some("Скайрим (новое)"));
    assert_eq!(core.world_scans(), 1);
    write(
        &f.data.join(r"Strings\Skyrim_RUSSIAN.strings"),
        write_table(TableKind::Strings, &[(0x1234, "Скайрим")]),
    );

    let d = core.get_world_cell(TAMRIEL, 0, 0).unwrap();
    assert_eq!(d.title, "Скайрим (0, 0)");
    let a = d.plugins.iter().find(|p| p.plugin == "WorldA.esp").unwrap();
    assert_eq!(
        (a.mod_name.as_deref(), a.nexus_mod_id, a.lost_edits),
        (Some("World A"), Some(4242), 1)
    );
    let sky = d.plugins.iter().find(|p| p.plugin == "Skyrim.esm").unwrap();
    assert!(sky.is_base && sky.mod_name.is_none());
    assert_eq!(d.pairs.len(), 1);
    assert_eq!(d.pairs[0].what, ["позиция"]);
    assert_eq!(d.records[0].base_name.as_deref(), Some("TestRock"));
    assert_eq!(d.records[0].form_id, "00000200");

    // Refusals.
    assert_eq!(
        core.get_world_map("Nope.esp|00000001")
            .unwrap_err()
            .to_string(),
        NO_WORLD
    );
    assert_eq!(
        core.get_world_cell(TAMRIEL, 9, 9).unwrap_err().to_string(),
        "В этой ячейке нет данных модов."
    );
    assert_eq!(
        core.get_world_cell("Nope.esp|00000001", 0, 0)
            .unwrap_err()
            .to_string(),
        NO_WORLD
    );

    // A changed plugin: walked again alone, everything merged anew.
    let p = f.mods.join(r"World B\WorldB.esp");
    let mut data = fs::read(&p).unwrap();
    data.extend(group(b"GMST", 0, &[]));
    write(&p, data);
    let list = core.list_worlds(false).unwrap();
    assert_eq!(core.world_scans(), 2);
    assert_eq!(
        list.notes,
        ["Плагины изменились — перечитано 1 плагин, остальные из кэша"]
    );
    assert_eq!(list.worlds[0].lost_cells, 1);
    // `refresh` reads every plugin again.
    let list = core.list_worlds(true).unwrap();
    assert_eq!(core.world_scans(), 3);
    assert_eq!(list.worlds[0].lost_cells, 1);
    // The per-plugin cache: the three plugins with world data.
    let cache = f.base.join(r"dxmod-data\cache\worldmap");
    assert_eq!(
        fs::read_dir(&cache)
            .unwrap()
            .filter(|e| e
                .as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|x| x == "bin"))
            .count(),
        3
    );
    // Nothing of the build was written (World B and the strings table are the test's own).
    let mut after: Vec<_> = watched.iter().map(|d| tree(d)).collect();
    let mut before = before;
    for t in before.iter_mut().chain(after.iter_mut()) {
        t.retain(|k, _| {
            let k = k.to_lowercase();
            !k.ends_with("worldb.esp") && !k.ends_with("skyrim_russian.strings")
        });
    }
    assert_eq!(before, after);
    drop(core);
    cleanup(&f);
}

#[test]
fn world_map_without_a_build() {
    let f = fake_instance("world-map-none");
    let (core, _log) = new_core(&f);
    let list = core.list_worlds(false).unwrap();
    assert!(list.worlds.is_empty());
    assert_eq!(list.notes, [NOTE_NO_INSTANCE]);
    assert_eq!(
        core.get_world_map(TAMRIEL).unwrap_err().to_string(),
        NOTE_NO_INSTANCE
    );
    assert_eq!(core.world_scans(), 0);
    drop(core);
    cleanup(&f);
}

/// The token of a served picture URL.
fn token_of(url: &str) -> &str {
    url.strip_prefix("http://dxpreview.localhost/w/")
        .and_then(|t| t.strip_suffix(".png"))
        .unwrap_or_else(|| panic!("{url}"))
}

#[test]
fn world_map_relief_picture() {
    let f = world_build("world-map-relief", true);
    let (core, _log) = open(&f);
    let list = core.list_worlds(false).unwrap();
    assert_eq!(list.worlds[0].picture, Picture::Relief);
    let map = core.get_world_map(TAMRIEL).unwrap();
    assert_eq!(map.world.picture, Picture::Relief);
    let img = map.image.expect("a relief");
    assert_eq!(
        (img.width, img.height, img.source.as_str()),
        (32, 32, crate::worldmap::RELIEF_SOURCE)
    );
    assert_eq!(
        (
            img.transform.ax,
            img.transform.bx,
            img.transform.ay,
            img.transform.by
        ),
        (32.0, 0.0, -32.0, 32.0)
    );
    let r = core.vdata_serve("GET", &format!("/w/{}.png", token_of(&img.url)));
    assert_eq!((r.status, r.mime), (200, "image/png"));
    assert_eq!(&r.body[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(
        core.vdata_serve("HEAD", &format!("/w/{}.png", token_of(&img.url)))
            .status,
        200
    );
    assert_eq!(
        core.vdata_serve("GET", "/w/00ff.png").status,
        410,
        "an unknown token"
    );
    // The PNG is kept by its winners: asked again, the same file.
    let relief_dir = f.base.join(r"dxmod-data\cache\worldmap\relief");
    assert_eq!(fs::read_dir(&relief_dir).unwrap().count(), 1);
    let again = core.get_world_map(TAMRIEL).unwrap().image.unwrap();
    assert_ne!(again.url, img.url, "a new token");
    assert_eq!(fs::read_dir(&relief_dir).unwrap().count(), 1);
    // After a new scan the old token is gone.
    core.list_worlds(true).unwrap();
    assert_eq!(
        core.vdata_serve("GET", &format!("/w/{}.png", token_of(&img.url)))
            .status,
        410
    );
    drop(core);
    cleanup(&f);
}

#[test]
fn world_map_paper_picture() {
    use doryx_insight::dds::{Format, write_test_dds};
    use doryx_insight::worldmap::picture::fixture::flat_map_mesh;
    let f = world_build("world-map-paper", true);
    // FWMF and a paper map, both in an enabled mod.
    let m = f.mods.join("Base Mod");
    write(
        &m.join(r"meshes\terrain\tamriel\tamriel.32.0.0.btr"),
        flat_map_mesh(r"textures\terrain\tamriel\skyrim.dds"),
    );
    write(
        &m.join(r"textures\terrain\tamriel\skyrim.dds"),
        write_test_dds(Format::Bc1, 1024, 1024, 1, false, None, |_, _, _| 0x1F),
    );
    let (core, _log) = open(&f);
    let before = tree(&f.mods);
    let list = core.list_worlds(false).unwrap();
    assert_eq!(list.worlds[0].picture, Picture::Paper);
    let map = core.get_world_map(TAMRIEL).unwrap();
    let img = map.image.expect("the paper map");
    assert_eq!(
        (img.width, img.height, img.source.as_str()),
        (1024, 1024, "Бумажная карта: Base Mod")
    );
    let t = img.transform;
    let ax = 4096.0 / 524_000.0 * 1024.0;
    assert!(
        (t.ax - ax).abs() < 1e-6
            && (t.bx - 512.0).abs() < 1e-6
            && (t.ay + ax).abs() < 1e-6
            && (t.by - 512.0).abs() < 1e-6,
        "{t:?}"
    );
    let r = core.vdata_serve("GET", &format!("/w/{}.png", token_of(&img.url)));
    assert_eq!(r.status, 200);
    assert_eq!(&r.body[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(before, tree(&f.mods), "the build is only read");
    // The paper map has its own key too: a new texture is drawn without walking plugins.
    let scans = core.world_scans();
    write(
        &m.join(r"textures\terrain\tamriel\skyrim.dds"),
        write_test_dds(Format::Bc1, 2048, 2048, 1, false, None, |_, _, _| 0x1F),
    );
    let img = core.get_world_map(TAMRIEL).unwrap().image.unwrap();
    assert_eq!((img.width, img.height), (2048, 2048));
    assert_eq!(core.world_scans(), scans);
    drop(core);
    cleanup(&f);
}

/// Stage C on the world build plus «Hills» (raises Tamriel's LAND) and «DynDOLOD Output»
/// (DynDOLOD.esp and a stale Occlusion.esp that puts the LAND back): the pairs carry the mods, the
/// Skyrim SE Nexus ids and «dyndolod» for the generator winner (null once the owner says the mod is
/// not DynDOLOD's output); the preflight line follows the last scan of the current lists and never
/// scans by itself.
#[test]
fn world_map_pair_links_and_the_preflight_line() {
    let f = world_build("world-map-links", true);
    let mut hills = header(0, 1.71, &["Skyrim.esm"]);
    hills.extend(wrld(None, &[(0x100, 0, 0, vec![land(0x500, 5.0)])]));
    write(&f.mods.join(r"Hills\Hills.esp"), hills);
    let out = f.mods.join("DynDOLOD Output");
    write(&out.join("DynDOLOD.esp"), header(0, 1.71, &["Skyrim.esm"]));
    let mut occ = header(0, 1.71, &["Skyrim.esm"]);
    occ.extend(wrld(None, &[(0x100, 0, 0, vec![land(0x500, 0.0)])]));
    write(&out.join("Occlusion.esp"), occ);
    // World B's page is for another game: no Nexus id from it.
    write(
        &f.mods.join(r"World B\meta.ini"),
        "[General]\r\nmodid=777\r\ngameName=Fallout4\r\n",
    );
    let p = &f.profile;
    let ml = fs::read_to_string(p.join("modlist.txt")).unwrap();
    let (head, rest) = ml.split_once("\r\n").unwrap();
    write(
        &p.join("modlist.txt"),
        format!("{head}\r\n+DynDOLOD Output\r\n+Hills\r\n{rest}"),
    );
    for n in ["plugins.txt", "loadorder.txt"] {
        let t = fs::read_to_string(p.join(n)).unwrap();
        let star = if n == "plugins.txt" { "*" } else { "" };
        write(
            &p.join(n),
            format!("{t}{star}Hills.esp\r\n{star}DynDOLOD.esp\r\n{star}Occlusion.esp\r\n"),
        );
    }
    let (core, _log) = open(&f);
    let world_issue = |core: &Arc<Core>| {
        core.preflight_report()
            .unwrap()
            .issues
            .into_iter()
            .find(|i| i.id == crate::preflight::ids::WORLD_MAP)
    };

    // No scan yet: no line, and asking the preflight starts none.
    assert!(world_issue(&core).is_none());
    assert_eq!(core.world_scans(), 0);

    let map = core.get_world_map(TAMRIEL).unwrap();
    assert_eq!(map.pairs.len(), 2, "{:?}", map.pairs);
    let g = map.pairs.iter().find(|p| p.generator).unwrap();
    assert_eq!(
        (
            g.loser.as_str(),
            g.loser_mod.as_deref(),
            g.loser_nexus_mod_id,
            g.winner.as_str(),
            g.winner_mod.as_deref(),
            g.winner_nexus_mod_id,
            g.regen_tool.as_deref()
        ),
        (
            "Hills.esp",
            Some("Hills"),
            None,
            "Occlusion.esp",
            Some("DynDOLOD Output"),
            None,
            Some("dyndolod")
        )
    );
    let n = map.pairs.iter().find(|p| !p.generator).unwrap();
    assert_eq!(
        (
            n.loser.as_str(),
            n.loser_mod.as_deref(),
            n.loser_nexus_mod_id,
            n.winner_mod.as_deref(),
            n.winner_nexus_mod_id,
            n.regen_tool.as_deref()
        ),
        (
            "WorldA.esp",
            Some("World A"),
            Some(4242),
            Some("World B"),
            None,
            None
        ),
        "a Fallout 4 id is not a Skyrim SE page; a normal winner has no tool"
    );
    let d = core.get_world_cell(TAMRIEL, 0, 0).unwrap();
    let cg = d.pairs.iter().find(|p| p.generator).unwrap();
    assert_eq!(
        (cg.winner_mod.as_deref(), cg.regen_tool.as_deref()),
        (Some("DynDOLOD Output"), Some("dyndolod"))
    );
    let cn = d.pairs.iter().find(|p| !p.generator).unwrap();
    assert_eq!(
        (cn.loser_nexus_mod_id, cn.regen_tool.as_deref()),
        (Some(4242), None)
    );
    // The serialized names of the contract.
    let v = serde_json::to_value(&map.pairs[0]).unwrap();
    let c = serde_json::to_value(&d.pairs[0]).unwrap();
    for k in [
        "loserMod",
        "loserNexusModId",
        "winnerMod",
        "winnerNexusModId",
        "regenTool",
    ] {
        assert!(
            v.get(k).is_some() && c.get(k).is_some(),
            "{k} missing in {v} / {c}"
        );
    }

    // The preflight line of this scan.
    let issue = world_issue(&core).expect("world-map issue");
    assert_eq!((issue.severity, issue.category), ("info", "plugins"));
    assert_eq!(issue.title, "Карта мира: 1 ячейка с потерянными правками");
    assert_eq!(
        issue
            .items
            .iter()
            .map(|i| i.label.as_str())
            .collect::<Vec<_>>(),
        ["Скайрим: 1 ячейка"]
    );
    assert!(issue.detail.contains("Карту мира"), "{}", issue.detail);

    // The owner says «DynDOLOD Output» is not DynDOLOD's output: no tool for it.
    let _ = core.set_regen_output_mod(
        crate::regen::model::RegenTool::Dyndolod,
        "DynDOLOD Output",
        false,
    );
    let map = core.get_world_map(TAMRIEL).unwrap();
    assert_eq!(
        map.pairs.iter().find(|p| p.generator).unwrap().regen_tool,
        None
    );

    // Another list: the line goes, and no scan is started for it.
    let scans = core.world_scans();
    core.set_plugins_enabled(&["WorldB.esp".to_string()], false)
        .unwrap();
    assert!(world_issue(&core).is_none());
    assert_eq!(core.world_scans(), scans);
    drop(core);
    cleanup(&f);
}

/// The Nexus pages of the pairs: «World A - RU» overrides World A's plugin (the pair names World
/// A's page, the panel's plugin list the translation's), and World B's `meta.ini` has the Nexus
/// app's date as `modid` (10) while its archive name and URL say 151441.
#[test]
fn world_map_pairs_name_the_originals_page() {
    let f = world_build("world-map-original", false);
    let ru = f.mods.join("World A - RU");
    fs::create_dir_all(&ru).unwrap();
    fs::copy(f.mods.join(r"World A\WorldA.esp"), ru.join("WorldA.esp")).unwrap();
    write(&ru.join("meta.ini"), "[General]\r\nmodid=9999\r\n");
    write(
        &f.mods.join(r"World B\meta.ini"),
        "[General]\r\nmodid=10\r\ninstallationFile=World B 151441 1.6.4 2026-10-16T11-15Z 0a1b2c.7z\r\n\
         url=https://www.nexusmods.com/skyrimspecialedition/mods/151441\r\n",
    );
    let p = &f.profile;
    let ml = fs::read_to_string(p.join("modlist.txt")).unwrap();
    let (head, rest) = ml.split_once("\r\n").unwrap();
    write(
        &p.join("modlist.txt"),
        format!("{head}\r\n+World A - RU\r\n{rest}"),
    );
    let (core, _log) = open(&f);
    let map = core.get_world_map(TAMRIEL).unwrap();
    let pair = &map.pairs[0];
    assert_eq!(
        (
            pair.loser.as_str(),
            pair.loser_mod.as_deref(),
            pair.loser_nexus_mod_id,
            pair.winner_mod.as_deref(),
            pair.winner_nexus_mod_id
        ),
        (
            "WorldA.esp",
            Some("World A"),
            Some(4242),
            Some("World B"),
            Some(151441)
        ),
        "the pair names the original's mod and page together (the search is labelled with what it searches)"
    );
    let d = core.get_world_cell(TAMRIEL, 0, 0).unwrap();
    assert_eq!(
        (
            d.pairs[0].loser_nexus_mod_id,
            d.pairs[0].winner_nexus_mod_id
        ),
        (Some(4242), Some(151441))
    );
    let a = d.plugins.iter().find(|x| x.plugin == "WorldA.esp").unwrap();
    assert_eq!(
        (a.mod_name.as_deref(), a.nexus_mod_id),
        (Some("World A - RU"), Some(9999)),
        "the plugin list names the providing mod"
    );
    let b = d.plugins.iter().find(|x| x.plugin == "WorldB.esp").unwrap();
    assert_eq!(b.nexus_mod_id, Some(151441));
    drop(core);
    cleanup(&f);
}

/// Read-only on the owner's build: which «Автоперегенерация» tool owns the generator outputs
/// (the rules alone, then after the regen evaluation), the pair links of Tamriel and the
/// preflight line. The profile lists, `overwrite\`, `ModOrganizer.ini` and `<instance>\dxmod`
/// are stamped before and after and must not change.
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_world_map_links() {
    const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
    let inst = Path::new(INSTANCE);
    fn stamps(dir: &Path, deep: bool) -> Vec<(String, u64, u64)> {
        let mut v = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let Ok(m) = e.metadata() else { continue };
                if m.is_dir() {
                    if deep {
                        stack.push(e.path());
                    }
                } else {
                    v.push((e.path().display().to_string(), m.len(), m.last_write_time()));
                }
            }
        }
        v.sort();
        v
    }
    let watched = || {
        let mut v = stamps(inst, false);
        v.extend(stamps(&inst.join("profiles"), true));
        v.extend(stamps(&inst.join("overwrite"), true));
        v.extend(stamps(&inst.join("dxmod"), true));
        v
    };
    let before = watched();
    let base = scratch("real-world-links");
    let (sink, _log) = recorder();
    let core = Core::new(
        CoreOptions {
            paths: RuntimePaths {
                data_dir: base.join("dxmod-data"),
                usvfs_dir: PathBuf::new(),
                helper_exe: PathBuf::new(),
            },
            user_dirs: None,
        },
        sink,
    );
    core.mark_ready();
    let summary = core.open_instance(INSTANCE).unwrap();
    assert!(core.wait_background(Duration::from_secs(900)));
    println!("profile «{}»", summary.active_profile);
    let show = |m: &std::collections::HashMap<String, crate::regen::model::RegenTool>| {
        let mut v: Vec<String> = m.iter().map(|(k, t)| format!("{k} → {}", t.id())).collect();
        v.sort();
        v
    };
    println!(
        "output mods by the rules alone: {:?}",
        show(&core.regen_output_tools())
    );
    let t = Instant::now();
    let r = core.get_regen_status().unwrap();
    println!(
        "regen evaluation (with the preflight scan): {} ms",
        t.elapsed().as_millis()
    );
    for s in &r.items {
        println!(
            "  {:?} {:?}: output {:?}",
            s.tool,
            s.verdict,
            s.output
                .as_ref()
                .map(|o| (&o.mod_name, o.enabled, o.built_by))
        );
    }
    println!(
        "output mods after the evaluation: {:?}",
        show(&core.regen_output_tools())
    );
    let t = Instant::now();
    let list = core.list_worlds(false).unwrap();
    println!(
        "listWorlds: {} ms (core {} ms), {} worlds",
        t.elapsed().as_millis(),
        list.ms,
        list.worlds.len()
    );
    let map = core.get_world_map(TAMRIEL).unwrap();
    for p in &map.pairs {
        println!(
            "  {} [{:?} {:?}] → {} [{:?} {:?}] gen {} tool {:?}: {:?}",
            p.loser,
            p.loser_mod,
            p.loser_nexus_mod_id,
            p.winner,
            p.winner_mod,
            p.winner_nexus_mod_id,
            p.generator,
            p.regen_tool,
            p.lost
        );
    }
    // ModRow.nexusId (meta.ini modid) against the page helper, for every mod of the profile.
    let (differ, gained, examples) = core
        .with_session(|s| {
            let (mut differ, mut gained, mut ex) = (0, 0, Vec::new());
            for m in s.profile.mods.iter().filter(|m| !m.is_separator) {
                let Some(meta) = m.meta.as_ref() else {
                    continue;
                };
                let (old, new) = (
                    meta.mod_id.filter(|&i| i > 0),
                    crate::nexus::meta_page_id(meta),
                );
                match (old, new) {
                    (Some(a), Some(b)) if a != b => {
                        differ += 1;
                        ex.push(format!("{}: {a} → {b}", m.name));
                    }
                    (None, Some(_)) => gained += 1,
                    _ => {}
                }
            }
            Ok((differ, gained, ex))
        })
        .unwrap();
    println!(
        "ModRow.nexusId vs the page helper: {differ} mods get another id {examples:?}, {gained} get one they lacked"
    );
    for (x, y) in [(26, 25), (5, -12)] {
        let d = core.get_world_cell(TAMRIEL, x, y).unwrap();
        for p in d.pairs.iter().take(8) {
            println!(
                "    {} [{:?} {:?}] → {} [{:?} {:?}] {}",
                p.loser,
                p.loser_mod,
                p.loser_nexus_mod_id,
                p.winner,
                p.winner_mod,
                p.winner_nexus_mod_id,
                p.lost
            );
        }
        let gens: Vec<String> = d
            .pairs
            .iter()
            .filter(|p| p.generator)
            .map(|p| format!("{} → {} {:?}", p.loser, p.winner, p.regen_tool))
            .collect();
        println!(
            "  cell ({x}, {y}): {} pairs, generator pairs {gens:?}",
            d.pairs.len()
        );
    }
    let issue = core
        .preflight_report()
        .unwrap()
        .issues
        .into_iter()
        .find(|i| i.id == crate::preflight::ids::WORLD_MAP);
    match &issue {
        Some(i) => println!(
            "preflight: {} — {:?}",
            i.title,
            i.items
                .iter()
                .take(6)
                .map(|x| x.label.clone())
                .collect::<Vec<_>>()
        ),
        None => println!("preflight: no world-map line"),
    }
    assert!(issue.is_some());
    drop(core);
    assert_eq!(before, watched(), "the build is only read");
    let _ = fs::remove_dir_all(&base);
}
