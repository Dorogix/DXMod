//! «Карта мира конфликтов» on synthetic plugins (`plugin_scan::fixture`): one invented build with
//! masters in different orders, wrapper cells, a lost edit, a patch, a merge, a generator, a seam,
//! a deleted navmesh, two `LAND`, a persistent and a moved reference, compressed records and a
//! damaged plugin; the cache.

use std::path::{Path, PathBuf};

use super::cache::{CacheKey, WalkStore, decode, encode};
use super::model::{Picture, Side, WorldCellClass as C};
use super::walk::{Kind, walk_file};
use super::*;
use crate::plugin_scan::fixture::{Rec, group, header, record};

const DELETED: u32 = 0x20;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dxmod-worldmap-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A record with header flags.
fn rec(
    ty: &'static [u8; 4],
    form: u32,
    flags: u32,
    compressed: bool,
    subs: Vec<(&'static [u8; 4], Vec<u8>)>,
) -> Vec<u8> {
    let mut r = record(&Rec {
        ty,
        form,
        compressed,
        subs,
    });
    let f = u32::from_le_bytes([r[8], r[9], r[10], r[11]]) | flags;
    r[8..12].copy_from_slice(&f.to_le_bytes());
    r
}

fn xclc(x: i32, y: i32, junk: u32) -> Vec<u8> {
    [x.to_le_bytes(), y.to_le_bytes(), junk.to_le_bytes()].concat()
}

fn cell(
    form: u32,
    x: i32,
    y: i32,
    extra: Vec<(&'static [u8; 4], Vec<u8>)>,
    compressed: bool,
) -> Vec<u8> {
    let mut subs = vec![(b"DATA", vec![2u8, 0]), (b"XCLC", xclc(x, y, 0))];
    subs.extend(extra);
    rec(b"CELL", form, 0, compressed, subs)
}

fn refr(form: u32, base: u32, pos: [f32; 3], scale: Option<f32>, compressed: bool) -> Vec<u8> {
    let mut data = Vec::new();
    for v in pos.iter().chain([0.0f32; 3].iter()) {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut subs = vec![(b"NAME", base.to_le_bytes().to_vec()), (b"DATA", data)];
    if let Some(s) = scale {
        subs.push((b"XSCL", s.to_le_bytes().to_vec()));
    }
    rec(b"REFR", form, 0, compressed, subs)
}

/// A flat `LAND` at `h` VHGT units.
fn land(form: u32, h: f32) -> Vec<u8> {
    let mut v = h.to_le_bytes().to_vec();
    v.extend(std::iter::repeat_n(0u8, 33 * 33 + 3));
    rec(
        b"LAND",
        form,
        0,
        false,
        vec![(b"DATA", vec![1, 0, 0, 0]), (b"VHGT", v)],
    )
}

fn navm(form: u32, cell: u32, flags: u32) -> Vec<u8> {
    let mut d = Vec::new();
    for v in [12u32, 0, 0, cell, 0, 0] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    rec(b"NAVM", form, flags, false, vec![(b"NVNM", d)])
}

/// One exterior cell: its record and its temporary children.
struct CellSpec {
    form: u32,
    record: Vec<u8>,
    temp: Vec<Vec<u8>>,
}

fn label(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

/// A `WRLD` top group with one world.
fn wrld(
    world: u32,
    world_rec: Option<Vec<u8>>,
    pers: Option<(u32, Vec<u8>, Vec<Vec<u8>>)>,
    cells: Vec<CellSpec>,
) -> Vec<u8> {
    group(b"WRLD", 0, &world_part(world, world_rec, pers, cells))
}

/// One world inside the `WRLD` top group: the world record, the persistent cell and its
/// references, the cells.
fn world_part(
    world: u32,
    world_rec: Option<Vec<u8>>,
    pers: Option<(u32, Vec<u8>, Vec<Vec<u8>>)>,
    cells: Vec<CellSpec>,
) -> Vec<u8> {
    let mut children = Vec::new();
    if let Some((form, record, refs)) = pers {
        children.extend(record);
        let p = group(&label(form), 8, &refs.concat());
        children.extend(group(&label(form), 6, &p));
    }
    let mut sub = Vec::new();
    for c in cells {
        sub.extend(c.record);
        if !c.temp.is_empty() {
            let t = group(&label(c.form), 9, &c.temp.concat());
            sub.extend(group(&label(c.form), 6, &t));
        }
    }
    let sb = group(&[0; 4], 5, &sub);
    children.extend(group(&[0; 4], 4, &sb));
    let mut top = world_rec.unwrap_or_default();
    top.extend(group(&label(world), 1, &children));
    top
}

fn plugin(masters: &[&str], groups: &[Vec<u8>]) -> Vec<u8> {
    let mut d = header(0, 1.71, masters);
    for g in groups {
        d.extend_from_slice(g);
    }
    d
}

fn world_rec(form: u32, edid: &str, full: &str) -> Vec<u8> {
    let z = |s: &str| {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    };
    let mut dnam = (-2048f32).to_le_bytes().to_vec();
    dnam.extend_from_slice(&0f32.to_le_bytes());
    rec(
        b"WRLD",
        form,
        0,
        false,
        vec![(b"EDID", z(edid)), (b"FULL", z(full)), (b"DNAM", dnam)],
    )
}

const SKY: &str = "Skyrim.esm";

/// The invented build: (name, bytes, base). Forms: world 0x3C; persistent cell 0xFF with ref
/// 0x300; cells 0x100 (0,0), 0x101 (1,0), 0x102 (0,1); LAND 0x500..0x502; NAVM 0x400; refs
/// 0x200..0x203; STAT 0x700 «TestRock».
fn build_files() -> Vec<(&'static str, Vec<u8>, bool)> {
    let sky_cell0 = |top: u32, compressed: bool| {
        cell(
            (top << 24) | 0x100,
            0,
            0,
            vec![(b"XLCN", ((top << 24) | 0x900).to_le_bytes().to_vec())],
            compressed,
        )
    };
    let sky_cell1 = |top: u32| {
        cell(
            (top << 24) | 0x101,
            1,
            0,
            vec![(b"XCWT", ((top << 24) | 0x910).to_le_bytes().to_vec())],
            false,
        )
    };
    let pers_cell = |top: u32| {
        rec(
            b"CELL",
            (top << 24) | 0xFF,
            0,
            false,
            vec![(b"DATA", vec![2u8, 0])],
        )
    };
    let stat = group(
        b"STAT",
        0,
        &rec(
            b"STAT",
            0x700,
            0,
            false,
            vec![(b"EDID", b"TestRock\0".to_vec())],
        ),
    );
    let skyrim = plugin(
        &[],
        &[
            stat,
            wrld(
                0x3C,
                Some(world_rec(0x3C, "Tamriel", "Skyrim")),
                Some((
                    0xFF,
                    pers_cell(0),
                    vec![refr(
                        0x300,
                        0x700,
                        [2.0 * 4096.0 + 10.0, -4096.0 + 5.0, 0.0],
                        None,
                        false,
                    )],
                )),
                vec![
                    CellSpec {
                        form: 0x100,
                        record: sky_cell0(0, false),
                        temp: vec![
                            land(0x500, 0.0),
                            navm(0x400, 0x100, 0),
                            refr(0x200, 0x700, [100.0, 100.0, 0.0], None, false),
                            refr(0x201, 0x700, [110.0, 100.0, 0.0], None, false),
                            refr(0x202, 0x700, [120.0, 100.0, 0.0], None, false),
                            refr(0x203, 0x700, [200.0, 200.0, 0.0], None, false),
                        ],
                    },
                    CellSpec {
                        form: 0x101,
                        record: sky_cell1(0),
                        temp: vec![land(0x501, 0.0)],
                    },
                    CellSpec {
                        form: 0x102,
                        record: cell(0x102, 0, 1, vec![], false),
                        temp: vec![land(0x502, 0.0)],
                    },
                ],
            ),
        ],
    );
    let update = plugin(&[SKY], &[]);
    // ModA: masters Skyrim, Update. Moves 0x200 (lost to ModB), scales 0x201 (kept by Patch) and
    // 0x202 (merged by ModB), changes the water type of 0x101 (lost to Occlusion), moves the
    // persistent 0x300 a little.
    let mod_a = plugin(
        &[SKY, "Update.esm"],
        &[wrld(
            0x3C,
            None,
            Some((
                0xFF,
                pers_cell(0),
                vec![refr(
                    0x300,
                    0x700,
                    [2.0 * 4096.0 + 30.0, -4096.0 + 5.0, 0.0],
                    None,
                    false,
                )],
            )),
            vec![
                CellSpec {
                    form: 0x100,
                    record: sky_cell0(0, false),
                    temp: vec![
                        refr(0x200, 0x700, [150.0, 100.0, 0.0], None, false),
                        refr(0x201, 0x700, [110.0, 100.0, 0.0], Some(2.0), false),
                        refr(0x202, 0x700, [120.0, 100.0, 0.0], Some(3.0), false),
                    ],
                },
                CellSpec {
                    form: 0x101,
                    record: cell(
                        0x101,
                        1,
                        0,
                        vec![(b"XCWT", 0x911u32.to_le_bytes().to_vec())],
                        false,
                    ),
                    temp: vec![],
                },
            ],
        )],
    );
    // ModB: masters Update, Skyrim — every Skyrim form is written 01xxxxxx. Scales 0x200, moves
    // 0x201, moves 0x202 and keeps ModA's scale (compressed).
    let b = |id: u32| 0x0100_0000 | id;
    let mod_b = plugin(
        &["Update.esm", SKY],
        &[wrld(
            b(0x3C),
            None,
            None,
            vec![CellSpec {
                form: b(0x100),
                record: sky_cell0(1, false),
                temp: vec![
                    refr(b(0x200), b(0x700), [100.0, 100.0, 0.0], Some(1.5), false),
                    refr(b(0x201), b(0x700), [300.0, 300.0, 0.0], None, false),
                    refr(b(0x202), b(0x700), [125.0, 100.0, 0.0], Some(3.0), true),
                ],
            }],
        )],
    );
    // Patch: masters Skyrim, ModA, ModB — keeps both edits of 0x201.
    let patch = plugin(
        &[SKY, "ModA.esp", "ModB.esp"],
        &[wrld(
            0x3C,
            None,
            None,
            vec![CellSpec {
                form: 0x100,
                record: sky_cell0(0, false),
                temp: vec![refr(0x201, 0x700, [300.0, 300.0, 0.0], Some(2.0), false)],
            }],
        )],
    );
    // ModL: raises the land of (0,0) by 10 VHGT units (80 game units): a seam with (1,0). Its own
    // world «ModWorld» has a seam in mod-only land.
    let l = |id: u32| 0x0100_0000 | id;
    let tamriel = world_part(
        0x3C,
        None,
        None,
        vec![CellSpec {
            form: 0x100,
            record: sky_cell0(0, false),
            temp: vec![land(0x500, 10.0)],
        }],
    );
    let mod_world = world_part(
        l(0xA00),
        Some(world_rec(l(0xA00), "ModWorld", "Мир мода")),
        None,
        vec![
            CellSpec {
                form: l(0xA01),
                record: cell(l(0xA01), 0, 0, vec![], false),
                temp: vec![land(l(0xA10), 0.0)],
            },
            CellSpec {
                form: l(0xA02),
                record: cell(l(0xA02), 1, 0, vec![], false),
                temp: vec![land(l(0xA11), 50.0)],
            },
        ],
    );
    let mod_l = plugin(&[SKY], &[group(b"WRLD", 0, &[tamriel, mod_world].concat())]);
    // ModN (light): deletes the navmesh, moves 0x203 into (1,0), adds a second LAND to (0,1); its
    // wrapper of (0,0) is compressed.
    let mod_n = plugin(
        &[SKY],
        &[wrld(
            0x3C,
            None,
            None,
            vec![
                CellSpec {
                    form: 0x100,
                    record: sky_cell0(0, true),
                    temp: vec![navm(0x400, 0x100, DELETED)],
                },
                CellSpec {
                    form: 0x101,
                    record: sky_cell1(0),
                    temp: vec![refr(
                        0x203,
                        0x700,
                        [4096.0 + 100.0, 100.0, 0.0],
                        None,
                        false,
                    )],
                },
                CellSpec {
                    form: 0x102,
                    record: cell(0x102, 0, 1, vec![], false),
                    temp: vec![land(0x0100_0800, 0.0)],
                },
            ],
        )],
    );
    // Damaged: a wrapper and a new reference, then a record whose size runs past its group.
    let mut bad = refr(0x0100_0901, 0x700, [0.0; 3], None, false);
    bad[4..8].copy_from_slice(&0xFFFFu32.to_le_bytes());
    let damaged = plugin(
        &[SKY],
        &[wrld(
            0x3C,
            None,
            None,
            vec![CellSpec {
                form: 0x100,
                record: sky_cell0(0, false),
                temp: vec![
                    refr(0x0100_0900, 0x700, [50.0, 50.0, 0.0], None, false),
                    bad,
                ],
            }],
        )],
    );
    // Occlusion.esp: a stale copy of (1,0) with LOD data; does not master ModA.
    let occlusion = plugin(
        &[SKY],
        &[wrld(
            0x3C,
            None,
            None,
            vec![CellSpec {
                form: 0x101,
                record: cell(
                    0x101,
                    1,
                    0,
                    vec![
                        (b"XCWT", 0x910u32.to_le_bytes().to_vec()),
                        (b"TVDT", vec![7; 16]),
                    ],
                    false,
                ),
                temp: vec![],
            }],
        )],
    );
    vec![
        (SKY, skyrim, true),
        ("Update.esm", update, true),
        ("ModA.esp", mod_a, false),
        ("ModB.esp", mod_b, false),
        ("Patch.esp", patch, false),
        ("ModL.esp", mod_l, false),
        ("ModN.esl", mod_n, false),
        ("Damaged.esp", damaged, false),
        ("Occlusion.esp", occlusion, false),
    ]
}

fn inputs(dir: &Path, files: &[(&str, Vec<u8>, bool)]) -> Vec<PluginInput> {
    let mut light = 0;
    let mut full = 0;
    files
        .iter()
        .map(|(name, data, base)| {
            let path = dir.join(name);
            std::fs::write(&path, data).unwrap();
            let index = if name.ends_with(".esl") {
                light += 1;
                format!("FE:{:03X}", light - 1)
            } else {
                full += 1;
                format!("{:02X}", full - 1)
            };
            PluginInput {
                name: name.to_string(),
                path,
                is_base: *base,
                generator: doryx_sort::generated::is_generator_output(name),
                index,
                mod_name: (!base).then(|| format!("{} mod", name.split('.').next().unwrap())),
            }
        })
        .collect()
}

fn scan_of(name: &str) -> (Scan, PathBuf) {
    let dir = tmp(name);
    let plugins = inputs(&dir, &build_files());
    let mut store = WalkStore::new(None);
    let paths: Vec<PathBuf> = plugins.iter().map(|p| p.path.clone()).collect();
    let (walks, _) = store.load(&paths, false, &|_, _| {});
    (Scan::build(plugins, walks, 1), dir)
}

fn grid(_: &str) -> Picture {
    Picture::Grid
}

#[test]
fn formids_map_through_each_plugins_master_order() {
    let (scan, dir) = scan_of("formids");
    // ModB writes Skyrim's reference 0x200 as 01000200 (its masters are Update, Skyrim).
    let key = 0x200u64;
    let versions: Vec<&str> = scan
        .entries
        .iter()
        .filter(|e| e.key == key)
        .map(|e| scan.plugins[usize::from(e.plugin)].name.as_str())
        .collect();
    assert_eq!(versions, ["Skyrim.esm", "ModA.esp", "ModB.esp"]);
    // ModN's own LAND resolves to ModN itself (a light plugin needs nothing special).
    assert!(scan.entries.iter().any(|e| e.key == (6u64 << 32) | 0x800));
    assert_eq!(load_order_form_id("FE:000", 0x800), "FE000800");
    assert_eq!(load_order_form_id("1A", 0x01F2C3), "1A01F2C3");
    assert_eq!(scan.stats.unresolved, 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn classes_markers_and_pairs_of_the_invented_build() {
    let (scan, dir) = scan_of("classes");
    let list = scan.summaries(&grid);
    assert_eq!(
        list.iter()
            .map(|w| w.editor_id.as_str())
            .collect::<Vec<_>>(),
        ["Tamriel", "ModWorld"],
        "Tamriel first"
    );
    let t = &list[0];
    assert_eq!(
        (t.key.as_str(), t.name.as_deref(), t.owner.as_str()),
        ("Skyrim.esm|0000003C", Some("Skyrim"), "Skyrim.esm")
    );
    assert_eq!((t.lost_cells, t.generator_cells), (1, 1));
    assert_eq!(list[1].key, "ModL.esp|00000A00");
    assert_eq!(list[1].name.as_deref(), Some("Мир мода"));
    let map = scan
        .world_map("Skyrim.esm|0000003C", Picture::Grid, None, &Links::NONE)
        .unwrap();
    let at = |x: i32, y: i32| {
        map.cells
            .iter()
            .find(|c| (c.x, c.y) == (x, y))
            .unwrap_or_else(|| panic!("cell ({x}, {y})"))
    };
    // (0,0): ModA's move of 0x200 is lost to ModB; 0x201 kept by the patch; 0x202 merged by ModB.
    let c = at(0, 0);
    assert_eq!(c.cls.objects, Some(C::Lost));
    assert_eq!((c.lost.objects, c.kept.objects), (1, 2));
    // Wrapper cells (identical, or identical after the FormID mapping of ModB) are no conflict.
    assert_eq!(c.cls.cell, Some(C::Overlap));
    assert_eq!((c.lost.cell, c.kept.cell), (0, 0));
    assert_eq!(c.cls.land, Some(C::Single));
    assert_eq!(
        c.seams,
        [Side::E],
        "ModL raised the land by 80 units against (1,0)"
    );
    assert_eq!((c.cls.navmesh, c.deleted_navmesh), (Some(C::Single), 1));
    assert!(!c.two_land);
    // (1,0): ModA's water type is lost only to Occlusion.esp; ModN moved 0x203 in.
    let c = at(1, 0);
    assert_eq!(c.cls.cell, Some(C::Generator));
    assert_eq!(c.lost.cell, 1);
    assert_eq!(c.cls.objects, Some(C::Single));
    assert_eq!(c.cls.land, None);
    assert!(c.seams.is_empty());
    // (0,1): a second LAND; its north seam with (0,0) is against mod-only land (not shown).
    let c = at(0, 1);
    assert!(c.two_land);
    assert_eq!(c.cls.land, Some(C::Single));
    // The persistent reference lies where its position is.
    assert_eq!(at(2, -1).cls.objects, Some(C::Single));
    assert_eq!(
        map.bounds,
        model::Bounds {
            min_x: 0,
            max_x: 2,
            min_y: -1,
            max_y: 1
        }
    );
    // Pairs: ModA → ModB (objects) and ModA → Occlusion (cell, a generator).
    let pairs: Vec<(String, String, u32, u32, bool)> = map
        .pairs
        .iter()
        .map(|p| {
            (
                p.loser.clone(),
                p.winner.clone(),
                p.lost.objects,
                p.lost.cell,
                p.generator,
            )
        })
        .collect();
    assert!(
        pairs.contains(&("ModA.esp".into(), "ModB.esp".into(), 1, 0, false)),
        "{pairs:?}"
    );
    assert!(
        pairs.contains(&("ModA.esp".into(), "Occlusion.esp".into(), 0, 1, true)),
        "{pairs:?}"
    );
    assert_eq!(pairs.len(), 2);
    // Mod-only land: no seam in ModWorld.
    let mw = scan
        .world_map("ModL.esp|00000A00", Picture::Grid, None, &Links::NONE)
        .unwrap();
    assert!(mw.cells.iter().all(|c| c.seams.is_empty()));
    assert!(
        scan.world_map("Skyrim.esm|00000999", Picture::Grid, None, &Links::NONE)
            .is_none()
    );
    // The damaged plugin is listed; what was read before the damage counts.
    assert_eq!(scan.unreadable, ["Damaged.esp"]);
    let counts = scan.class_counts();
    assert_eq!(counts[0].2[0], 1, "one lost cell: {counts:?}");
    assert_eq!(
        counts[0].3,
        [0, 1],
        "one new seam between two winners: {counts:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn fates_of_versions() {
    let (scan, dir) = scan_of("fates");
    let fate = |key: u64, plugin: &str| {
        let i = scan
            .entries
            .iter()
            .position(|e| e.key == key && scan.plugins[usize::from(e.plugin)].name == plugin)
            .unwrap();
        scan.fates[i]
    };
    assert_eq!(fate(0x200, "ModA.esp"), Fate::Lost);
    assert_eq!(fate(0x201, "ModA.esp"), Fate::Known);
    assert_eq!(fate(0x201, "ModB.esp"), Fate::Known);
    assert_eq!(fate(0x202, "ModA.esp"), Fate::Merged);
    assert_eq!(
        fate(0x100, "ModA.esp"),
        Fate::NoEdit,
        "an identical wrapper"
    );
    assert_eq!(
        fate(0x100, "ModB.esp"),
        Fate::NoEdit,
        "the same cell with FormIDs of another master order"
    );
    assert_eq!(fate(0x100, "ModL.esp"), Fate::NoEdit);
    assert_eq!(fate(0x101, "ModA.esp"), Fate::Lost);
    assert_eq!(fate(0x101, "ModN.esl"), Fate::NoEdit);
    let lost = scan
        .entries
        .iter()
        .position(|e| e.key == 0x200 && e.plugin == 2)
        .unwrap();
    assert_eq!(&*scan.lost_subs[&(lost as u32)], &[*b"DATA"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn cell_detail_panel() {
    let (scan, dir) = scan_of("detail");
    let nexus = |p: &PluginInput| (p.name == "ModA.esp").then_some(1234);
    let tool = |_: &PluginInput| Some("dyndolod".to_owned());
    let original = |p: &PluginInput| (p.mod_name.clone(), (p.name == "ModA.esp").then_some(266));
    let links = Links {
        nexus: &nexus,
        pair_nexus: &original,
        regen_tool: &tool,
    };
    let d = scan
        .cell_detail("Skyrim.esm|0000003C", 0, 0, &links)
        .unwrap();
    assert_eq!(d.title, "Skyrim (0, 0)");
    let names: Vec<&str> = d.plugins.iter().map(|p| p.plugin.as_str()).collect();
    assert_eq!(
        names,
        [
            "Skyrim.esm",
            "ModA.esp",
            "ModB.esp",
            "Patch.esp",
            "ModL.esp",
            "ModN.esl",
            "Damaged.esp"
        ],
        "load order"
    );
    let a = &d.plugins[1];
    assert_eq!(
        (
            a.mod_name.as_deref(),
            a.nexus_mod_id,
            a.index.as_str(),
            a.is_base
        ),
        (Some("ModA mod"), Some(1234), "02", false)
    );
    assert_eq!(
        a.counts.objects,
        model::LayerCounts {
            added: 0,
            changed: 3,
            wins: 0
        }
    );
    assert_eq!(a.lost_edits, 1);
    let sky = &d.plugins[0];
    assert!(sky.is_base && sky.mod_name.is_none());
    assert_eq!(
        sky.counts.land,
        model::LayerCounts {
            added: 1,
            changed: 0,
            wins: 0
        }
    );
    let n = &d.plugins[5];
    assert_eq!(
        (n.index.as_str(), n.moved_refs),
        ("FE:000", 1),
        "0x203 moved out of (0,0)"
    );
    assert_eq!(
        n.counts.navmesh,
        model::LayerCounts {
            added: 0,
            changed: 1,
            wins: 1
        }
    );
    // «Что потеряно».
    assert_eq!(d.pairs.len(), 1);
    assert_eq!(
        (
            d.pairs[0].loser.as_str(),
            d.pairs[0].winner.as_str(),
            d.pairs[0].lost
        ),
        ("ModA.esp", "ModB.esp", 1)
    );
    assert_eq!(d.pairs[0].what, ["позиция"]);
    // Stage C links: the winning mods and the originals' Nexus pages (266, not the plugin's own
    // mod 1234); no tool for a winner that is no generator output, whatever the app answers.
    let p = &d.pairs[0];
    assert_eq!(
        (
            p.loser_mod.as_deref(),
            p.loser_nexus_mod_id,
            p.winner_mod.as_deref(),
            p.winner_nexus_mod_id,
            p.regen_tool.as_deref()
        ),
        (Some("ModA mod"), Some(266), Some("ModB mod"), None, None)
    );
    // A generator winner gets the tool whose output provides it, in the panel and on the map.
    let e = scan
        .cell_detail("Skyrim.esm|0000003C", 1, 0, &links)
        .unwrap();
    let g = e.pairs.iter().find(|p| p.generator).unwrap();
    assert_eq!(
        (
            g.winner.as_str(),
            g.winner_mod.as_deref(),
            g.regen_tool.as_deref()
        ),
        ("Occlusion.esp", Some("Occlusion mod"), Some("dyndolod"))
    );
    let map = scan
        .world_map("Skyrim.esm|0000003C", Picture::Grid, None, &links)
        .unwrap();
    let mp = map.pairs.iter().find(|p| p.generator).unwrap();
    assert_eq!(
        (
            mp.loser_mod.as_deref(),
            mp.loser_nexus_mod_id,
            mp.regen_tool.as_deref()
        ),
        (Some("ModA mod"), Some(266), Some("dyndolod"))
    );
    let plain = map.pairs.iter().find(|p| !p.generator).unwrap();
    assert_eq!(plain.regen_tool, None);
    let none = scan
        .world_map("Skyrim.esm|0000003C", Picture::Grid, None, &Links::NONE)
        .unwrap();
    assert!(none.pairs.iter().all(|p| p.regen_tool.is_none()
        && p.loser_nexus_mod_id.is_none()
        && p.loser_mod.is_some()));
    // Records: the lost one first, with its names.
    let r = &d.records[0];
    assert_eq!(
        (
            r.form_id.as_str(),
            r.owner.as_str(),
            r.kind.as_str(),
            r.winner.as_str()
        ),
        ("00000200", "Skyrim.esm", "REFR", "ModB.esp")
    );
    assert_eq!(r.base_name.as_deref(), Some("TestRock"));
    assert_eq!(r.losers.len(), 1);
    assert_eq!(
        (
            r.losers[0].plugin.as_str(),
            r.losers[0].lost.clone(),
            r.losers[0].generator
        ),
        ("ModA.esp", vec!["позиция".to_owned()], false)
    );
    assert_eq!(d.records_total as usize, d.records.len());
    assert!(
        d.records.iter().any(|r| r.kind == "LAND")
            && d.records.iter().any(|r| r.kind == "NAVM")
            && d.records.iter().any(|r| r.kind == "CELL")
    );
    // The seam on the east edge, from both sides.
    assert_eq!(d.seams.len(), 1);
    assert_eq!(
        (
            d.seams[0].side,
            d.seams[0].units,
            d.seams[0].winner.as_str(),
            d.seams[0].neighbour_winner.as_str()
        ),
        (Side::E, 80.0, "ModL.esp", "Skyrim.esm")
    );
    let e = scan
        .cell_detail("Skyrim.esm|0000003C", 1, 0, &Links::NONE)
        .unwrap();
    assert_eq!(
        (
            e.seams[0].side,
            e.seams[0].winner.as_str(),
            e.seams[0].neighbour_winner.as_str()
        ),
        (Side::W, "Skyrim.esm", "ModL.esp")
    );
    // The generator loss and the moved reference in (1,0).
    assert_eq!(e.pairs[0].what, ["тип воды"]);
    assert!(e.pairs[0].generator);
    assert!(
        e.records
            .iter()
            .any(|r| r.form_id == "00000203" && r.losers.is_empty())
    );
    assert_eq!(
        e.plugins
            .iter()
            .find(|p| p.plugin == "ModN.esl")
            .unwrap()
            .moved_refs,
        1,
        "moved into (1,0)"
    );
    // Errors.
    assert_eq!(
        scan.cell_detail("Skyrim.esm|0000003C", 40, 40, &Links::NONE)
            .unwrap_err(),
        "В этой ячейке нет данных модов."
    );
    assert!(
        scan.cell_detail("Nope.esp|00000001", 0, 0, &Links::NONE)
            .unwrap_err()
            .contains("Такого мира")
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn walk_of_compressed_and_damaged_plugins() {
    let dir = tmp("walk");
    let files = build_files();
    let plugins = inputs(&dir, &files);
    // ModN's compressed wrapper hashes like Skyrim's plain one.
    let sky = walk_file(&plugins[0].path);
    let n = walk_file(&plugins[6].path);
    let cell_hash = |w: &PluginWalk| {
        w.rows
            .iter()
            .find(|r| r.kind == Kind::Cell && r.form & 0xFFFFFF == 0x100)
            .unwrap()
            .hash
    };
    assert_eq!(cell_hash(&sky), cell_hash(&n));
    assert!(sky.complete && sky.ok && !sky.localized);
    assert_eq!(sky.worlds[0].edid, "Tamriel");
    assert_eq!(
        sky.rows
            .iter()
            .filter(|r| r.kind == Kind::PersistentRef)
            .count(),
        1
    );
    assert_eq!(sky.edges.len(), 3);
    // Damaged: the header and the records before the damage.
    let d = walk_file(&plugins[7].path);
    assert!(d.ok && !d.complete && d.error.is_some());
    assert_eq!(d.rows.len(), 2, "{:?}", d.rows);
    // Not a plugin at all / missing: no panic.
    std::fs::write(dir.join("junk.esp"), b"TES3 not a plugin").unwrap();
    assert!(!walk_file(&dir.join("junk.esp")).ok);
    assert!(!walk_file(&dir.join("missing.esp")).ok);
    // Every prefix of a plugin walks without a panic and finds no more than the whole file.
    let bytes = &files[2].1;
    let whole = walk_file(&plugins[2].path);
    for cut in (0..bytes.len()).step_by(7) {
        let w = super::walk::walk_reader(std::io::Cursor::new(&bytes[..cut]), cut as u64);
        assert!(w.rows.len() <= whole.rows.len());
        assert!(
            !w.complete || w.rows.is_empty(),
            "a cut inside the world group is never complete"
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn cache_hits_and_invalidation() {
    let dir = tmp("cache");
    let plugins = inputs(&dir, &build_files());
    let paths: Vec<PathBuf> = plugins.iter().map(|p| p.path.clone()).collect();
    let cache = dir.join("cache");
    let mut store = WalkStore::new(Some(cache.clone()));
    let (w1, s) = store.load(&paths, false, &|_, _| {});
    assert_eq!((s.walked, s.disk, s.memory), (9, 0, 0));
    // Update.esm has no world data: no cache file; the damaged one has one.
    let with_file = std::fs::read_dir(&cache).unwrap().count();
    assert_eq!(with_file, 8);
    let (_, s) = store.load(&paths, false, &|_, _| {});
    assert_eq!(
        (s.walked, s.disk, s.memory),
        (0, 0, 9),
        "the same store: memory"
    );
    let mut fresh = WalkStore::new(Some(cache.clone()));
    let (w2, s) = fresh.load(&paths, false, &|_, _| {});
    assert_eq!(
        (s.walked, s.disk, s.memory),
        (1, 8, 0),
        "a new session: the disk cache"
    );
    for (a, b) in w1.iter().zip(&w2) {
        assert_eq!(a.as_deref(), b.as_deref(), "the cache gives the same walk");
    }
    // A changed plugin is walked again, alone.
    let mut data = std::fs::read(&paths[2]).unwrap();
    data.extend_from_slice(&group(b"GMST", 0, &[]));
    std::fs::write(&paths[2], &data).unwrap();
    let (_, s) = fresh.load(&paths, false, &|_, _| {});
    assert_eq!((s.walked, s.memory), (1, 8));
    let (_, s) = fresh.load(&paths, true, &|_, _| {});
    assert_eq!(s.walked, 9, "refresh re-reads every plugin");
    // Encode / decode; another key, another version or damage is a miss.
    let key = CacheKey::of(&paths[0]).unwrap();
    let walk = walk_file(&paths[0]);
    let bytes = encode(&key, &walk);
    assert_eq!(decode(&bytes, &key).as_ref(), Some(&walk));
    assert!(
        decode(
            &bytes,
            &CacheKey {
                size: key.size + 1,
                ..key.clone()
            }
        )
        .is_none()
    );
    assert!(decode(&bytes[..bytes.len() - 1], &key).is_none());
    let mut other = bytes.clone();
    other[4] ^= 0xFF;
    assert!(decode(&other, &key).is_none());
    let _ = std::fs::remove_dir_all(dir);
}

// ------------------------------------------------------------------------------ pictures

use super::picture::{FitCache, LooseFiles, find_paper, fit_mesh, relief_px};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9_f64.max(b.abs() * 1e-6)
}

#[test]
fn paper_fit_of_a_flat_map_mesh() {
    let mesh = crate::nif::parse(&picture::fixture::flat_map_mesh(
        r"textures\terrain\tamriel\skyrim.dds",
    ))
    .unwrap();
    let fits = fit_mesh(&mesh);
    assert_eq!(fits.len(), 1, "only the flat quad: {fits:?}");
    let f = &fits[0];
    assert_eq!(f.texture, r"textures\terrain\tamriel\skyrim.dds");
    // u = (x + 262 000) / 524 000, v = (262 000 − y) / 524 000 (design note §1.8).
    assert!(close(f.au, 1.0 / 524_000.0) && close(f.bu, 0.5), "{f:?}");
    assert!(close(f.av, -1.0 / 524_000.0) && close(f.bv, 0.5), "{f:?}");
    assert!(f.residual < 1e-9);
}

#[test]
fn paper_map_among_loose_files() {
    use crate::dds::{Format, write_test_dds};
    let dir = tmp("paper");
    let root = |n: &str| dir.join(n);
    let mesh = picture::fixture::flat_map_mesh(r"terrain\tamriel\skyrim.dds");
    let put = |p: PathBuf, d: &[u8]| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, d).unwrap();
    };
    // An LOD generator's output: many level-32 files of the world (other chunks than 0.0 are
    // never read from such an origin) …
    let hill = picture::fixture::flat_map_mesh(r"textures\terrain\tamriel\tamriel.32.0.0.dds");
    for (x, y) in [
        (-64, -64),
        (-64, -32),
        (-32, -64),
        (-32, -32),
        (0, -32),
        (0, 0),
    ] {
        put(
            root("LOD").join(format!(r"meshes\terrain\tamriel\tamriel.32.{x}.{y}.btr")),
            &hill,
        );
    }
    // … a flat-map framework over it that replaces every chunk, the flat map in 0.0 …
    for (x, y) in [
        (-64, -64),
        (-64, -32),
        (-32, -64),
        (-32, -32),
        (0, -32),
        (0, 0),
    ] {
        put(
            root("FWMF").join(format!(r"meshes\terrain\tamriel\tamriel.32.{x}.{y}.btr")),
            &mesh,
        );
    }
    // … and the paper map texture over its own.
    put(
        root("FWMF").join(r"textures\terrain\tamriel\skyrim.dds"),
        &write_test_dds(Format::Bc1, 512, 512, 1, false, None, |_, _, _| 0x1F),
    );
    put(
        root("Paper").join(r"textures\terrain\tamriel\skyrim.dds"),
        &write_test_dds(Format::Bc1, 1024, 1024, 1, false, None, |_, _, _| 0x1F),
    );
    put(
        root("Small").join(r"meshes\terrain\solstheim\solstheim.32.0.0.btr"),
        &picture::fixture::flat_map_mesh(r"textures\terrain\solstheim\small.dds"),
    );
    put(
        root("Small").join(r"textures\terrain\solstheim\small.dds"),
        &write_test_dds(Format::Bc1, 512, 512, 1, false, None, |_, _, _| 0x1F),
    );
    let files = LooseFiles::new(vec![
        ("Data".into(), root("Data")),
        ("LOD".into(), root("LOD")),
        ("FWMF".into(), root("FWMF")),
        ("Paper".into(), root("Paper")),
        ("Small".into(), root("Small")),
    ]);
    let cache = FitCache::default();
    let p = find_paper(&files, "Tamriel", &[(0, 0), (5, -12), (26, 25)], &cache)
        .expect("the paper map");
    assert_eq!(
        (p.origin.as_str(), p.width, p.height),
        ("Paper", 1024, 1024)
    );
    assert!(
        p.btr.starts_with(root("FWMF")) && p.btr.ends_with(r"tamriel\tamriel.32.0.0.btr"),
        "{:?}",
        p.btr
    );
    let t = p.transform(1024, 1024);
    assert!(
        close(t.ax, 4096.0 / 524_000.0 * 1024.0) && close(t.bx, 512.0),
        "{t:?}"
    );
    assert!(
        close(t.ay, -4096.0 / 524_000.0 * 1024.0) && close(t.by, 512.0),
        "{t:?}"
    );
    // Cell (0, 0) spans px 512…520 and its north edge is above the centre.
    assert!(close(
        t.ax * 1.0 + t.bx,
        512.0 + 4096.0 / 524_000.0 * 1024.0
    ));
    // Cells outside the picture: no paper map; a small texture: none; no files: none.
    assert!(find_paper(&files, "Tamriel", &[(200, 200), (201, 200)], &cache).is_none());
    assert!(find_paper(&files, "Solstheim", &[], &cache).is_none());
    assert!(find_paper(&files, "Blackreach", &[], &cache).is_none());
    // Meshes are parsed once: FWMF's 0.0 and Small's 0.0.
    assert_eq!(cache.len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relief_size_and_drawing() {
    assert_eq!(relief_px(119, 94), Some(32), "Tamriel: 3 808 × 3 008");
    assert_eq!(relief_px(192, 192), Some(16));
    assert_eq!(relief_px(600, 10), Some(4));
    assert_eq!(relief_px(4096, 1), Some(1));
    assert_eq!(relief_px(4097, 1), None);
    let (scan, dir) = scan_of("relief");
    let job = scan.relief_job("Skyrim.esm|0000003C").unwrap();
    assert_eq!(
        (job.min_x, job.max_x, job.min_y, job.max_y, job.px),
        (0, 1, 0, 1, 32)
    );
    assert_eq!((job.width(), job.height(), job.lands.len()), (64, 64, 3));
    let t = job.transform();
    assert_eq!((t.ax, t.bx, t.ay, t.by), (32.0, 0.0, -32.0, 64.0));
    let img = picture::render_relief(&job).unwrap();
    assert_eq!(
        (img.width, img.height, img.data.len()),
        (64, 64, 64 * 64 * 3)
    );
    // (1, 1) has no landscape: its own dark colour; (0, 0) is land.
    let px = |x: usize, y: usize| &img.data[(y * 64 + x) * 3..(y * 64 + x) * 3 + 3];
    assert_ne!(px(48, 16), px(16, 48));
    let png = picture::encode_png(&img);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&png[16..24], &[0, 0, 0, 64, 0, 0, 0, 64]);
    // The stamp follows the winners: the same scan gives the same stamp; a world without land none.
    assert_eq!(
        scan.relief_job("Skyrim.esm|0000003C").unwrap().stamp,
        job.stamp
    );
    assert!(scan.relief_job("Nope.esp|00000001").is_none());
    let _ = std::fs::remove_dir_all(dir);
}

// ------------------------------------------------------------------------------ one set, one unit

fn scan_files(name: &str, files: &[(&str, Vec<u8>, bool)]) -> (Scan, PathBuf) {
    let dir = tmp(name);
    let plugins = inputs(&dir, files);
    let paths: Vec<PathBuf> = plugins.iter().map(|p| p.path.clone()).collect();
    let (walks, _) = WalkStore::new(None).load(&paths, false, &|_, _| {});
    (Scan::build(plugins, walks, 7), dir)
}

/// A localized Skyrim.esm (world name = strings id 0x1234); Update.esm (base) moves 0x201 a little
/// and loses it; ModX scales 0x201 and loses it to ModY, which also gives Tamriel a plain-text
/// name; ModM only moves 0x200 from (0,0) into (1,0).
fn panel_files() -> Vec<(&'static str, Vec<u8>, bool)> {
    let wrec = rec(
        b"WRLD",
        0x3C,
        0,
        false,
        vec![
            (b"EDID", b"Tamriel\0".to_vec()),
            (b"FULL", 0x1234u32.to_le_bytes().to_vec()),
        ],
    );
    let mut sky = header(0x80, 1.71, &[]);
    sky.extend(wrld(
        0x3C,
        Some(wrec),
        None,
        vec![
            CellSpec {
                form: 0x100,
                record: cell(0x100, 0, 0, vec![], false),
                temp: vec![
                    refr(0x200, 0x700, [100.0, 100.0, 0.0], None, false),
                    refr(0x201, 0x700, [110.0, 100.0, 0.0], None, false),
                ],
            },
            CellSpec {
                form: 0x101,
                record: cell(0x101, 1, 0, vec![], false),
                temp: vec![],
            },
        ],
    ));
    let wrap = |temp: Vec<Vec<u8>>| {
        vec![CellSpec {
            form: 0x100,
            record: cell(0x100, 0, 0, vec![], false),
            temp,
        }]
    };
    let update = plugin(
        &[SKY],
        &[wrld(
            0x3C,
            None,
            None,
            wrap(vec![refr(0x201, 0x700, [115.0, 100.0, 0.0], None, false)]),
        )],
    );
    let mod_m = plugin(
        &[SKY],
        &[wrld(
            0x3C,
            None,
            None,
            vec![CellSpec {
                form: 0x101,
                record: cell(0x101, 1, 0, vec![], false),
                temp: vec![refr(
                    0x200,
                    0x700,
                    [4096.0 + 100.0, 100.0, 0.0],
                    None,
                    false,
                )],
            }],
        )],
    );
    let mod_x = plugin(
        &[SKY],
        &[wrld(
            0x3C,
            None,
            None,
            wrap(vec![refr(
                0x201,
                0x700,
                [110.0, 100.0, 0.0],
                Some(2.0),
                false,
            )]),
        )],
    );
    let english = rec(
        b"WRLD",
        0x3C,
        0,
        false,
        vec![
            (b"EDID", b"Tamriel\0".to_vec()),
            (b"FULL", b"Skyrim\0".to_vec()),
        ],
    );
    let mod_y = plugin(
        &[SKY],
        &[wrld(
            0x3C,
            Some(english),
            None,
            wrap(vec![refr(
                0x201,
                0x700,
                [110.0, 100.0, 0.0],
                Some(1.5),
                false,
            )]),
        )],
    );
    vec![
        (SKY, sky, true),
        ("Update.esm", update, true),
        ("ModM.esp", mod_m, false),
        ("ModX.esp", mod_x, false),
        ("ModY.esp", mod_y, false),
    ]
}

#[test]
fn panel_uses_the_maps_plugins_and_units() {
    let (scan, dir) = scan_files("panel-units", &panel_files());
    let map = scan
        .world_map("Skyrim.esm|0000003C", Picture::Grid, None, &Links::NONE)
        .unwrap();
    let at = |x: i32, y: i32| map.cells.iter().find(|c| (c.x, c.y) == (x, y)).unwrap();
    // ModM moved 0x200 out of (0,0): it counts there too.
    assert_eq!(at(0, 0).plugins, 3, "ModM (moved out), ModX, ModY");
    assert_eq!(at(1, 0).plugins, 1);
    let d = scan
        .cell_detail("Skyrim.esm|0000003C", 0, 0, &Links::NONE)
        .unwrap();
    let mods: Vec<&str> = d
        .plugins
        .iter()
        .filter(|p| !p.is_base)
        .map(|p| p.plugin.as_str())
        .collect();
    assert_eq!(mods, ["ModM.esp", "ModX.esp", "ModY.esp"]);
    assert_eq!(
        d.plugins
            .iter()
            .find(|p| p.plugin == "ModM.esp")
            .unwrap()
            .moved_refs,
        1
    );
    // Update.esm loses its edit too, but base-game losers are left out, as on the map.
    let update = d.plugins.iter().find(|p| p.plugin == "Update.esm").unwrap();
    assert!(update.is_base);
    assert_eq!(update.lost_edits, 0);
    assert_eq!(d.pairs.len(), 1);
    assert_eq!(
        (
            d.pairs[0].loser.as_str(),
            d.pairs[0].winner.as_str(),
            d.pairs[0].lost
        ),
        ("ModX.esp", "ModY.esp", 1)
    );
    assert_eq!(d.pairs[0].what, ["масштаб"]);
    let r = d.records.iter().find(|r| r.form_id == "00000201").unwrap();
    assert_eq!(
        r.losers
            .iter()
            .map(|l| l.plugin.as_str())
            .collect::<Vec<_>>(),
        ["ModX.esp"]
    );
    assert_eq!((d.lost_records, d.generation), (1, 7));
    // Every cell of both builds: the panel's mod plugins and lost records are the map's.
    let (big, big_dir) = scan_of("panel-units-big");
    for (s, key) in [
        (&scan, "Skyrim.esm|0000003C"),
        (&big, "Skyrim.esm|0000003C"),
        (&big, "ModL.esp|00000A00"),
    ] {
        let m = s.world_map(key, Picture::Grid, None, &Links::NONE).unwrap();
        for c in &m.cells {
            let d = s.cell_detail(key, c.x, c.y, &Links::NONE).unwrap();
            let mods = d.plugins.iter().filter(|p| !p.is_base).count() as u32;
            assert_eq!(mods, c.plugins, "plugins of ({}, {})", c.x, c.y);
            let lost = c.lost.land + c.lost.navmesh + c.lost.objects + c.lost.cell;
            assert_eq!(d.lost_records, lost, "lost records of ({}, {})", c.x, c.y);
            assert_eq!(d.generation, m.generation);
            // Every record with a lost edit shows up in «Что потеряно» (review: a red cell said
            // «Потерянных правок нет» when the loser's version stayed in the old cell).
            let pair_sum: u64 = d.pairs.iter().map(|p| u64::from(p.lost)).sum();
            assert!(
                pair_sum >= u64::from(d.lost_records),
                "pairs of ({}, {})",
                c.x,
                c.y
            );
        }
    }
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(big_dir);
}

#[test]
fn pairs_include_a_loser_left_behind_by_a_move() {
    // ModA edits 0x200 where it stood, (0, 0); ModM (later) moves it to (1, 0): ModA's edit is lost
    // and the record now belongs to (1, 0), whose panel must name the pair.
    let mut files = panel_files();
    let mod_a = plugin(
        &[SKY],
        &[wrld(
            0x3C,
            None,
            None,
            vec![CellSpec {
                form: 0x100,
                record: cell(0x100, 0, 0, vec![], false),
                temp: vec![refr(0x200, 0x700, [100.0, 100.0, 0.0], Some(3.0), false)],
            }],
        )],
    );
    files.insert(2, ("ModA.esp", mod_a, false));
    let (scan, dir) = scan_files("panel-moved-loser", &files);
    let map = scan
        .world_map("Skyrim.esm|0000003C", Picture::Grid, None, &Links::NONE)
        .unwrap();
    let q = map.cells.iter().find(|c| (c.x, c.y) == (1, 0)).unwrap();
    let d = scan
        .cell_detail("Skyrim.esm|0000003C", 1, 0, &Links::NONE)
        .unwrap();
    let lost = q.lost.land + q.lost.navmesh + q.lost.objects + q.lost.cell;
    assert_eq!(d.lost_records, lost);
    assert!(d.lost_records >= 1);
    assert!(
        d.pairs
            .iter()
            .any(|p| p.loser == "ModA.esp" && p.winner == "ModM.esp"),
        "{:?}",
        d.pairs
            .iter()
            .map(|p| (&p.loser, &p.winner))
            .collect::<Vec<_>>()
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_plain_text_world_name_over_a_localized_one() {
    let (scan, dir) = scan_files("names", &panel_files());
    // ModY's English copy wins; Skyrim.esm's strings id is looked up instead.
    assert_eq!(
        scan.names_needed(),
        [("Skyrim.esm|0000003C".to_owned(), 0, 0x1234)]
    );
    assert_eq!(
        scan.summaries(&grid)[0].name.as_deref(),
        Some("Skyrim"),
        "the plain text until a strings name is found"
    );
    scan.set_name("Skyrim.esm|0000003C", Some("Скайрим".into()));
    assert_eq!(scan.summaries(&grid)[0].name.as_deref(), Some("Скайрим"));
    assert_eq!(
        scan.cell_detail("Skyrim.esm|0000003C", 0, 0, &Links::NONE)
            .unwrap()
            .title,
        "Скайрим (0, 0)"
    );
    scan.set_name("Skyrim.esm|0000003C", None);
    assert_eq!(scan.summaries(&grid)[0].name.as_deref(), Some("Skyrim"));
    // A localized winner is looked up itself.
    let files: Vec<_> = panel_files()
        .into_iter()
        .filter(|f| f.0 != "ModY.esp")
        .collect();
    let (s2, dir2) = scan_files("names-2", &files);
    assert_eq!(
        s2.names_needed(),
        [("Skyrim.esm|0000003C".to_owned(), 0, 0x1234)]
    );
    assert_eq!(s2.summaries(&grid)[0].name, None);
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(dir2);
}
