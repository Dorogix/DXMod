//! The classification of raw answers against invented builds (no network).

use super::*;

const A: i64 = 1000;

fn req(id: i64, name: &str) -> Requirement {
    Requirement {
        mod_id: id,
        name: name.into(),
        game_id: Some(GAME_ID),
    }
}

fn page(id: i64, name: &str, reqs: Vec<Requirement>) -> RequirerPage {
    let n = reqs.len() as u32;
    RequirerPage {
        mod_id: id,
        name: name.into(),
        version: Some("1.0".into()),
        author: "Someone".into(),
        adult: false,
        updated_at: Some("2026-06-01T00:00:00.000Z".into()),
        downloads: Some(100),
        requirements: reqs,
        requirements_total: n,
        requirements_read: n,
    }
}

fn raw(title: &str, requirers: Vec<i64>, pages: Vec<RequirerPage>) -> PairRaw {
    let n = requirers.len() as u32;
    PairRaw {
        nexus_mod_id: A,
        title: title.into(),
        requirers_total: n,
        requirers_read: n,
        checked: pages.iter().map(|p| p.mod_id).collect(),
        requirers,
        pages,
        requirement_counts: BTreeMap::new(),
        framework: false,
    }
}

fn counted(r: &mut PairRaw, id: i64, requirers: u32, name: &str) {
    r.requirement_counts.insert(
        id,
        RequirementCount {
            requirers,
            name: name.into(),
        },
    );
}

fn build(mods: &[(i64, &str, bool)]) -> Build {
    let mut b = Build::default();
    for (id, name, on) in mods {
        b.mods.entry(*id).or_default().push((name.to_string(), *on));
    }
    b
}

fn run(r: &PairRaw, b: &Build) -> PairPatchSearch {
    classify(r, b, "2026-11-23T10:00:00.000Z", 2, false)
}

fn ids(r: &PairPatchSearch) -> Vec<i64> {
    r.candidates.iter().map(|c| c.nexus_mod_id).collect()
}

#[test]
fn partners_missing_installed_and_the_fields() {
    let r = raw(
        "Prisma Menus",
        vec![2001, 2002, 2003, 1003],
        vec![
            page(
                2001,
                "Prisma Menus - Lantern Patch",
                vec![req(A, "Prisma Menus"), req(1001, "Lantern")],
            ),
            page(
                2002,
                "Prisma Widgets",
                vec![
                    req(A, "Prisma Menus"),
                    req(1002, "Sky Widgets"),
                    req(1001, "Lantern"),
                    req(2090, "Widgets Core"),
                ],
            ),
            page(2003, "Prisma Menus Addon", vec![req(A, "Prisma Menus")]),
        ],
    );
    let b = build(&[
        (1001, "Lantern Cinematics", true),
        (1001, "Lantern Cinematics - old copy", false),
        (1002, "Sky Widgets", false),
        (1002, "Sky Widgets SE", true),
        (1003, "Prisma Patch I Have", false),
    ]);
    let s = run(&r, &b);
    assert_eq!(s.state, PairPatchState::Found);
    assert_eq!(
        (s.nexus_mod_id, s.title.as_deref()),
        (A, Some("Prisma Menus"))
    );
    assert_eq!(
        (
            s.requirers_total,
            s.requirers_read,
            s.requests,
            s.from_cache
        ),
        (4, 4, 2, false)
    );
    assert_eq!(s.checked_at, "2026-11-23T10:00:00.000Z");
    assert_eq!(s.note, None);
    assert_eq!(
        s.installed,
        [PairPatchBuildMod {
            nexus_mod_id: 1003,
            name: "Prisma Patch I Have".into(),
            enabled: false
        }]
    );
    assert_eq!(ids(&s), [2001, 2002]);
    let w = &s.candidates[1];
    assert_eq!(
        w.partners,
        [
            PairPatchBuildMod {
                nexus_mod_id: 1002,
                name: "Sky Widgets".into(),
                enabled: true
            },
            PairPatchBuildMod {
                nexus_mod_id: 1001,
                name: "Lantern Cinematics".into(),
                enabled: true
            }
        ],
        "the first folder's name, enabled when any folder is"
    );
    assert_eq!(
        w.missing,
        [MissingMod {
            nexus_mod_id: 2090,
            name: "Widgets Core".into()
        }]
    );
    assert_eq!(
        w.url,
        "https://www.nexusmods.com/skyrimspecialedition/mods/2002"
    );
    assert_eq!(
        (w.author.as_str(), w.version.as_deref(), w.downloads),
        ("Someone", Some("1.0"), Some(100))
    );
    assert_eq!(w.requirements_unread, 0);
    assert!(!w.looks_like_patch);
    assert_eq!(
        w.why,
        [
            "требует ваш мод «Sky Widgets»",
            "требует ваш мод «Lantern Cinematics»",
            "в названии нет слов «patch» / «патч» — может быть дополнением",
            "нужен ещё мод «Widgets Core» — его нет в сборке"
        ]
    );
    let p = &s.candidates[0];
    assert!(p.looks_like_patch);
    assert_eq!(
        p.why,
        ["требует ваш мод «Lantern Cinematics»", "в названии: patch"]
    );
}

#[test]
fn a_disabled_partner_says_so_and_a_requirer_needing_only_a_is_none() {
    let r = raw(
        "Sakura Combat",
        vec![2001, 2002],
        vec![
            page(
                2001,
                "Sakura Combat - Prisma Compatibility",
                vec![req(A, "Sakura Combat"), req(1001, "Prisma UI")],
            ),
            page(2002, "Sakura Extra Moves", vec![req(A, "Sakura Combat")]),
        ],
    );
    let s = run(&r, &build(&[(1001, "Prisma UI", false)]));
    assert_eq!(
        s.candidates[0].why,
        [
            "требует ваш мод «Prisma UI» (выключен)",
            "в названии: compatibility"
        ]
    );
    assert!(!s.candidates[0].partners[0].enabled);
    // Without the partner in the build: nothing.
    let none = run(&r, &Build::default());
    assert_eq!(none.state, PairPatchState::None);
    assert!(none.candidates.is_empty() && none.installed.is_empty());
    assert_eq!((none.requirers_total, none.requirers_read), (2, 2));
    // No requirers at all.
    let empty = run(&raw("Lonely Mod", vec![], vec![]), &Build::default());
    assert_eq!(
        (empty.state, empty.requirers_total),
        (PairPatchState::None, 0)
    );
}

#[test]
fn skse_counts_as_present_when_the_loader_is_there_and_is_never_a_partner() {
    let r = raw(
        "Prisma Menus",
        vec![2001, 2002],
        vec![
            page(
                2001,
                "Prisma Menus - Lantern Patch",
                vec![
                    req(SKSE_PAGE, "SKSE64"),
                    req(A, "Prisma Menus"),
                    req(1001, "Lantern"),
                ],
            ),
            page(
                2002,
                "Prisma Menus Hotkeys",
                vec![req(A, "Prisma Menus"), req(SKSE_PAGE, "")],
            ),
        ],
    );
    let mut b = build(&[(1001, "Lantern", true)]);
    b.skse = true;
    let s = run(&r, &b);
    assert_eq!(ids(&s), [2001], "SKSE alone makes no pair");
    assert!(s.candidates[0].missing.is_empty());
    // Without the loader: SKSE is missing.
    b.skse = false;
    let s = run(&r, &b);
    assert_eq!(
        s.candidates[0].missing,
        [MissingMod {
            nexus_mod_id: SKSE_PAGE,
            name: "SKSE64".into()
        }]
    );
    assert_eq!(
        s.candidates[0].why.last().unwrap(),
        "нужен ещё мод «SKSE64» — его нет в сборке"
    );
    // SKSE installed as a mod with its page id: present, still no partner.
    let b = build(&[(1001, "Lantern", true), (SKSE_PAGE, "SKSE64", true)]);
    let s = run(&r, &b);
    assert_eq!(ids(&s), [2001]);
    assert_eq!(s.candidates[0].partners.len(), 1);
    assert!(s.candidates[0].missing.is_empty());
    assert!(s.installed.is_empty());
}

#[test]
fn another_game_unread_requirements_and_a_past_the_first_ten() {
    let mut other = req(1002, "Same Id In Fallout");
    other.game_id = Some(1151);
    let mut unknown_game = req(1003, "No Game Given");
    unknown_game.game_id = None;
    // A is not among the 10 read (its page lists 14): still A's requirer.
    let mut p = page(
        2001,
        "Big Collection Patch",
        vec![req(1001, "Lantern"), other, unknown_game, req(2090, "")],
    );
    p.requirements_total = 14;
    p.requirements_read = 10;
    let r = raw("Prisma Menus", vec![2001], vec![p]);
    let b = build(&[
        (1001, "Lantern", true),
        (1002, "Fallout Id Clash", true),
        (1003, "No Game", true),
    ]);
    let s = run(&r, &b);
    let c = &s.candidates[0];
    let partners: Vec<i64> = c.partners.iter().map(|p| p.nexus_mod_id).collect();
    assert_eq!(
        partners,
        [1001, 1003],
        "another game's requirement is ignored, an unknown game counts"
    );
    assert_eq!(
        c.missing,
        [MissingMod {
            nexus_mod_id: 2090,
            name: "мод 2090".into()
        }]
    );
    assert_eq!(c.requirements_unread, 4);
}

#[test]
fn patch_words() {
    let yes = [
        ("Prisma UI - Lifecast Patch", "patch"),
        ("SMP Patches for Armors", "patches"),
        ("Bijin Warmaidens Compatibility", "compatibility"),
        ("Compat Layer", "compat"),
        ("Arrow Fix", "fix"),
        ("Small FIXES", "fixes"),
        ("Conflict Resolution", "conflict"),
        ("Патч совместимости", "патч"),
        ("Набор патчей", "патчей"),
        ("Совместимость с Prisma", "совместимость"),
        ("SkyUI_Patch", "patch"),
        ("AE-Fix", "fix"),
    ];
    for (name, word) in yes {
        assert_eq!(patch_word(name).as_deref(), Some(word), "{name}");
    }
    for name in [
        "Patchwork Armor",
        "Fixer Upper",
        "Dispatcher",
        "Compass Overhaul",
        "Unfixable",
        "Prisma Widgets",
        "Racemenu Bridge",
        "Riverwood Bridges",
    ] {
        assert_eq!(patch_word(name), None, "{name}");
    }
}

#[test]
fn translation_words() {
    for (name, word) in [
        ("Heels Fix - Russian translation", "russian"),
        ("Northern Roads Patch Collection - French", "french"),
        ("BTPS - Japanese Translation (MCM)", "japanese"),
        ("CACO - Polish Translation", "polish"),
        ("Patch - Traduction FR", "traduction"),
        ("Патч - перевод", "перевод"),
        ("Русификатор патча", "русификатор"),
    ] {
        assert_eq!(translation_word(name).as_deref(), Some(word), "{name}");
    }
    for name in [
        "Prisma UI - Lifecast Patch",
        "Translucent Glass",
        "Russet Armor",
        "Germanic Swords",
        "French Maid Outfit - USSEP Patch",
        "French Maid Outfit – USSEP Patch",
        "Japanese Lanterns",
    ] {
        assert_eq!(translation_word(name), None, "{name}");
    }
}

#[test]
fn both_names_in_the_title_look_like_a_patch() {
    let r = raw(
        "Sakura Combat",
        vec![2001, 2002],
        vec![
            page(
                2001,
                "Sakura Combat and Prisma Menus Together",
                vec![req(A, "Sakura Combat"), req(1001, "Prisma Menus")],
            ),
            page(
                2002,
                "Prisma Menus Sounds",
                vec![req(A, "Sakura Combat"), req(1001, "Prisma Menus")],
            ),
        ],
    );
    let s = run(&r, &build(&[(1001, "Prisma Menus NG", true)]));
    let c = s
        .candidates
        .iter()
        .find(|c| c.nexus_mod_id == 2001)
        .unwrap();
    assert!(c.looks_like_patch);
    assert_eq!(
        c.why[1],
        "в названии оба мода: «Sakura Combat» и «Prisma Menus»"
    );
    let d = s
        .candidates
        .iter()
        .find(|c| c.nexus_mod_id == 2002)
        .unwrap();
    assert!(!d.looks_like_patch, "only the partner's name");
    assert_eq!(ids(&s), [2001, 2002]);
}

#[test]
fn adult_mods_are_kept_and_the_order() {
    let mut pages = Vec::new();
    let mut add = |id: i64,
                   name: &str,
                   missing: bool,
                   updated: Option<&str>,
                   downloads: Option<i64>,
                   adult: bool| {
        let mut reqs = vec![req(A, "Prisma Menus"), req(1001, "Lantern")];
        if missing {
            reqs.push(req(2090, "Core"));
        }
        let mut p = page(id, name, reqs);
        p.updated_at = updated.map(str::to_string);
        p.downloads = downloads;
        p.adult = adult;
        pages.push(p);
    };
    add(
        3001,
        "Lantern Addition",
        false,
        Some("2026-10-01T00:00:00Z"),
        Some(10),
        false,
    );
    add(
        3002,
        "Lantern Patch Old",
        false,
        Some("2025-01-01T00:00:00Z"),
        Some(9000),
        false,
    );
    add(
        3003,
        "Lantern Patch New",
        false,
        Some("2026-09-01T00:00:00Z"),
        Some(5),
        true,
    );
    add(
        3004,
        "Lantern Patch Needs Core",
        true,
        Some("2026-11-01T00:00:00Z"),
        Some(1),
        false,
    );
    add(
        3005,
        "Lantern Patch Twin B",
        false,
        Some("2025-01-01T00:00:00Z"),
        Some(9000),
        false,
    );
    add(
        3006,
        "Lantern Patch Undated",
        false,
        None,
        Some(99_999),
        false,
    );
    add(
        3007,
        "Lantern Patch Twin A",
        false,
        Some("2025-01-01T00:00:00Z"),
        None,
        false,
    );
    add(
        3008,
        "Lantern Addition Needs Core",
        true,
        Some("2026-11-20T00:00:00Z"),
        Some(1),
        false,
    );
    let requirers = pages.iter().map(|p| p.mod_id).collect();
    let r = raw("Prisma Menus", requirers, pages);
    let s = run(&r, &build(&[(1001, "Lantern", true)]));
    // Patch-like with nothing missing (newest first, then downloads, then id), patch-like with
    // something missing, then the rest.
    assert_eq!(ids(&s), [3003, 3002, 3005, 3007, 3006, 3004, 3001, 3008]);
    assert!(s.candidates[0].adult, "an adult mod stays, flagged");
}

#[test]
fn the_current_build_decides_on_every_call() {
    let r = raw(
        "Prisma Menus",
        vec![2001, 2002],
        vec![
            page(
                2001,
                "Prisma Menus - Lantern Patch",
                vec![req(A, "Prisma Menus"), req(1001, "Lantern")],
            ),
            page(
                2002,
                "Prisma Menus - Sky Patch",
                vec![req(A, "Prisma Menus"), req(1002, "Sky")],
            ),
        ],
    );
    // At the click: Lantern only.
    let s = run(&r, &build(&[(1001, "Lantern", true)]));
    assert_eq!(ids(&s), [2001]);
    // Later: Sky installed (2002 becomes a candidate) and the Lantern patch too (installed).
    let b = build(&[
        (1001, "Lantern", true),
        (1002, "Sky", true),
        (2001, "Lantern Patch", false),
    ]);
    let s = classify(&r, &b, "2026-11-01T00:00:00.000Z", 0, true);
    assert_eq!(ids(&s), [2002]);
    assert_eq!(s.installed[0].nexus_mod_id, 2001);
    assert_eq!(
        (s.requests, s.from_cache, s.checked_at.as_str()),
        (0, true, "2026-11-01T00:00:00.000Z")
    );
    // `covers`: a requirer in the build at the click but removed since was never checked.
    let mut partial = r.clone();
    partial.checked = vec![2002];
    assert!(partial.covers(&|id| id == 2001));
    assert!(!partial.covers(&|_| false));
    assert!(r.covers(&|_| false));
}

#[test]
fn a_framework_and_a_short_read_carry_a_note_and_the_json_shape() {
    let mut r = raw("Unofficial Skyrim Special Edition Patch", vec![], vec![]);
    r.framework = true;
    r.requirers_total = 4521;
    r.requirers_read = 0;
    let s = run(&r, &Build::default());
    assert_eq!(s.state, PairPatchState::Framework);
    assert!(
        s.note.as_deref().is_some_and(|n| n.starts_with(
            "От этого мода зависит 4\u{A0}521 мод на Nexus — за одно нажатие их не прочитать."
        )),
        "{s:?}"
    );
    assert_eq!(
        classify::framework_note(12_000).split(" на Nexus").next(),
        Some("От этого мода зависят 12\u{A0}000 модов")
    );
    assert_eq!(
        classify::framework_note(4_522).split(" на Nexus").next(),
        Some("От этого мода зависят 4\u{A0}522 мода")
    );
    // Nexus gave fewer requirer nodes than its total.
    let mut r = raw("Prisma Menus", vec![2001], vec![]);
    r.requirers_total = 81;
    r.requirers_read = 80;
    let s = run(&r, &Build::default());
    assert_eq!(
        s.note.as_deref(),
        Some("Nexus показал 80 из 81 зависимого мода")
    );
    // The contract's field names.
    let r = raw(
        "Prisma Menus",
        vec![2001],
        vec![page(
            2001,
            "Prisma Menus - Lantern Patch",
            vec![req(A, "Prisma Menus"), req(1001, "Lantern")],
        )],
    );
    let v = serde_json::to_value(run(&r, &build(&[(1001, "Lantern", true)]))).unwrap();
    let keys = |v: &serde_json::Value| {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    assert_eq!(
        keys(&v),
        [
            "candidates",
            "checkedAt",
            "fromCache",
            "installed",
            "nexusModId",
            "note",
            "requests",
            "requirersRead",
            "requirersTotal",
            "state",
            "title"
        ]
    );
    assert_eq!(v["state"], "found");
    assert_eq!(
        keys(&v["candidates"][0]),
        [
            "adult",
            "author",
            "downloads",
            "looksLikePatch",
            "missing",
            "nexusModId",
            "partners",
            "requirementsUnread",
            "title",
            "updatedAt",
            "url",
            "version",
            "why"
        ]
    );
    assert_eq!(
        keys(&v["candidates"][0]["partners"][0]),
        ["enabled", "name", "nexusModId"]
    );
    let e = serde_json::to_value(PairPatchSearch::error(5, "нет".into(), "t".into(), 1)).unwrap();
    assert_eq!(
        (
            e["state"].as_str(),
            e["title"].is_null(),
            e["requests"].as_u64()
        ),
        (Some("error"), true, Some(1))
    );
}

#[test]
fn a_common_dependency_pairs_only_when_the_name_mentions_it() {
    const AL: i64 = 1005;
    const USSEP: i64 = 266;
    let mut r = raw(
        "Prisma Menus",
        vec![2001, 2002, 2003, 2004, 2005, 2006, 2007],
        vec![
            page(
                2001,
                "Prisma Menus Hotkeys",
                vec![
                    req(A, "Prisma Menus"),
                    req(AL, "Address Library for SKSE Plugins"),
                ],
            ),
            page(
                2002,
                "Prisma Menus - Address Library Patch",
                vec![
                    req(A, "Prisma Menus"),
                    req(AL, "Address Library for SKSE Plugins"),
                ],
            ),
            page(
                2003,
                "Prisma Menus - USSEP Patch",
                vec![
                    req(A, "Prisma Menus"),
                    req(USSEP, "Unofficial Skyrim Special Edition Patch"),
                ],
            ),
            page(
                2004,
                "Prisma Lantern Bridge Patch",
                vec![
                    req(A, "Prisma Menus"),
                    req(AL, "Address Library for SKSE Plugins"),
                    req(1001, "Lantern"),
                ],
            ),
            page(
                2005,
                "Prisma for unofficial skyrim special edition patch users",
                vec![req(A, "Prisma Menus"), req(USSEP, "")],
            ),
            page(
                2006,
                "Prisma Thing",
                vec![req(A, "Prisma Menus"), req(1006, "Three Hundred")],
            ),
            page(
                2007,
                "Prisma Other Thing",
                vec![req(A, "Prisma Menus"), req(1007, "Never Counted")],
            ),
        ],
    );
    counted(&mut r, AL, 40_000, "Address Library for SKSE Plugins");
    counted(
        &mut r,
        USSEP,
        2_529,
        "Unofficial Skyrim Special Edition Patch",
    );
    counted(&mut r, 1001, 12, "Lantern");
    counted(&mut r, 1006, COMMON_REQUIRERS, "Three Hundred");
    let b = build(&[
        (AL, "Address Library", true),
        (USSEP, "USSEP 4.3.6c", false),
        (1001, "Lantern", true),
        (1006, "Three Hundred", true),
        (1007, "Never Counted", true),
    ]);
    let s = run(&r, &b);
    let mut got = ids(&s);
    got.sort_unstable();
    assert_eq!(
        got,
        [2002, 2003, 2004, 2005, 2006, 2007],
        "2001 needs only A and Address Library"
    );
    let c = |id: i64| s.candidates.iter().find(|c| c.nexus_mod_id == id).unwrap();
    assert_eq!(
        c(2002).why,
        [
            "требует ваш мод «Address Library» (упомянут в названии)",
            "в названии: patch"
        ]
    );
    assert_eq!(c(2002).partners[0].nexus_mod_id, AL);
    // USSEP named by its acronym; the folder is disabled.
    assert_eq!(
        c(2003).why[0],
        "требует ваш мод «USSEP 4.3.6c» (упомянут в названии, выключен)"
    );
    assert!(c(2003).looks_like_patch);
    // A regular partner and a common one: only the regular one, nothing missing.
    let bridge = c(2004);
    let partners: Vec<i64> = bridge.partners.iter().map(|p| p.nexus_mod_id).collect();
    assert_eq!(partners, [1001]);
    assert!(
        bridge.missing.is_empty(),
        "the common one is installed, not missing"
    );
    assert_eq!(
        bridge.why,
        ["требует ваш мод «Lantern»", "в названии: patch"]
    );
    // The full name, any case.
    assert_eq!(c(2005).partners[0].nexus_mod_id, USSEP);
    // Exactly 300 requirers is not common; an id without a count counts as before.
    assert_eq!(c(2006).why[0], "требует ваш мод «Three Hundred»");
    assert_eq!(c(2007).why[0], "требует ваш мод «Never Counted»");
    // Without the counts every partner is regular.
    r.requirement_counts.clear();
    assert_eq!(ids(&run(&r, &b)).len(), 7);
}

#[test]
fn what_mentions_a_mod() {
    let al = ["Address Library for SKSE Plugins"];
    assert!(mentions(
        "Prisma - Address Library Patch",
        &al,
        "Address Library"
    ));
    assert!(mentions(
        "PRISMA ADDRESS LIBRARY FOR SKSE PLUGINS FIX",
        &al,
        "x"
    ));
    assert!(!mentions("Prisma Menus Hotkeys", &al, "Address Library"));
    assert!(
        !mentions("Addressing the Library", &al, "Address Library"),
        "whole words"
    );
    assert!(!mentions(
        "SKSE Plugin Loader for Prisma",
        &al,
        "Address Library"
    ));
    let ussep = ["Unofficial Skyrim Special Edition Patch"];
    assert!(mentions("Prisma - USSEP Patch", &ussep, "USSEP"));
    assert!(mentions("prisma ussep fixes", &ussep, ""));
    assert!(
        !mentions("Prisma - USSEPX Patch", &ussep, ""),
        "an acronym is a whole word"
    );
    // A part's acronym («LOTD» of «Legacy of the Dragonborn»), the folder's own name.
    assert!(mentions(
        "LotD Displays for Prisma",
        &["Legacy of the Dragonborn - Special Edition"],
        ""
    ));
    assert!(mentions("Prisma for LotD", &[""], "LotD"));
    // Two-letter initials are too short.
    assert!(!mentions("Sky UI Patch", &["Sky Interface"], ""));
}

#[test]
fn an_answer_covers_a_build_only_with_the_counts_it_needs() {
    let mut r = raw(
        "Prisma Menus",
        vec![2001],
        vec![page(
            2001,
            "Prisma Menus Hotkeys",
            vec![req(A, "Prisma Menus"), req(1005, "Address Library")],
        )],
    );
    // Address Library not in the build at the click: no count needed then.
    assert!(r.covers(&|_| false));
    // Installed since: its count is missing, the answer must be asked again.
    assert!(!r.covers(&|id| id == 1005));
    counted(&mut r, 1005, 40_000, "Address Library");
    assert!(r.covers(&|id| id == 1005));
    // A requirement of another game or SKSE needs no count.
    let mut p = page(
        2002,
        "Other",
        vec![req(A, "Prisma Menus"), req(SKSE_PAGE, "SKSE64")],
    );
    p.requirements.push(Requirement {
        mod_id: 77,
        name: "Fallout Thing".into(),
        game_id: Some(1151),
    });
    let r = raw("Prisma Menus", vec![2002], vec![p]);
    let all_but_the_page = |id: i64| id != 2002;
    assert!(count_ids(A, &r.pages, &all_but_the_page).is_empty());
    assert!(r.covers(&all_but_the_page));
}

#[test]
fn the_short_read_note_agrees_with_the_total() {
    let n = classify::short_read_note;
    assert_eq!(n(80, 81), "Nexus показал 80 из 81 зависимого мода");
    assert_eq!(n(20, 21), "Nexus показал 20 из 21 зависимого мода");
    assert_eq!(n(0, 1), "Nexus показал 0 из 1 зависимого мода");
    assert_eq!(
        n(1000, 1001),
        "Nexus показал 1\u{A0}000 из 1\u{A0}001 зависимого мода"
    );
    assert_eq!(n(10, 11), "Nexus показал 10 из 11 зависимых модов");
    assert_eq!(n(100, 111), "Nexus показал 100 из 111 зависимых модов");
    assert_eq!(n(119, 120), "Nexus показал 119 из 120 зависимых модов");
    assert_eq!(n(1, 2), "Nexus показал 1 из 2 зависимых модов");
}
