//! Stage C on synthetic plugins: same version (header noise, compression, a localized original
//! with a delocalized translation, TES4 author text), non-text differences with their types,
//! another record set, other masters, the ESL cases, a new plugin, copies that hide the
//! translation (plain and ESLifier), a winner that is replaced, strings tables, MCM files, other
//! files, FOMOD, names and the installed view.

use super::compare::{self, PluginShape, compare, is_text_sub, shape_bytes};
use super::install::*;
use super::strings::{LocalTables, parse_table, write_table};
use super::text::TableKind;
use super::walk::{WalkOptions, walk_bytes};
use crate::plugin_scan::fixture::{Rec, group, record, z};

fn sub(out: &mut Vec<u8>, ty: &[u8; 4], d: &[u8]) {
    out.extend_from_slice(ty);
    out.extend_from_slice(&(d.len() as u16).to_le_bytes());
    out.extend_from_slice(d);
}

/// A TES4 header with a HEDR record count and an author.
fn tes4(flags: u32, masters: &[&str], count: u32, author: &str) -> Vec<u8> {
    let mut body = Vec::new();
    let mut h = 1.71f32.to_le_bytes().to_vec();
    h.extend_from_slice(&count.to_le_bytes());
    h.extend_from_slice(&0x800u32.to_le_bytes());
    sub(&mut body, b"HEDR", &h);
    sub(&mut body, b"CNAM", &z(author.as_bytes()));
    for m in masters {
        sub(&mut body, b"MAST", &z(m.as_bytes()));
        sub(&mut body, b"DATA", &[0u8; 8]);
    }
    let mut out = b"TES4".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    out.extend_from_slice(&44u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn plugin(flags: u32, masters: &[&str], count: u32, author: &str, groups: &[Vec<u8>]) -> Vec<u8> {
    let mut d = tes4(flags, masters, count, author);
    for g in groups {
        d.extend_from_slice(g);
    }
    d
}

fn rec(
    ty: &'static [u8; 4],
    form: u32,
    compressed: bool,
    subs: Vec<(&'static [u8; 4], Vec<u8>)>,
) -> Vec<u8> {
    record(&Rec {
        ty,
        form,
        compressed,
        subs,
    })
}

/// A weapon: EDID, FULL, DESC, DATA (value, weight, damage).
fn weap(form: u32, name: &str, desc: &str, value: u32, compressed: bool) -> Vec<u8> {
    let mut data = value.to_le_bytes().to_vec();
    data.extend_from_slice(&9.0f32.to_le_bytes());
    data.extend_from_slice(&7u16.to_le_bytes());
    rec(
        b"WEAP",
        form,
        compressed,
        vec![
            (b"EDID", z(b"ModSword")),
            (b"FULL", z(name.as_bytes())),
            (b"DESC", z(desc.as_bytes())),
            (b"DATA", data),
        ],
    )
}

/// A dialogue line inside a nested group (DIAL > INFO).
fn info(form: u32, line: &str) -> Vec<u8> {
    group(
        b"DIAL",
        0,
        &group(
            b"\0\0\0\0",
            7,
            &rec(
                b"INFO",
                form,
                false,
                vec![(b"TRDT", vec![1, 0, 0, 0]), (b"NAM1", z(line.as_bytes()))],
            ),
        ),
    )
}

/// The English original: a weapon (compressed), a dialogue line, an override of Skyrim.esm.
fn original() -> Vec<u8> {
    plugin(
        0,
        &["Skyrim.esm"],
        3,
        "Author",
        &[
            group(
                b"WEAP",
                0,
                &[
                    weap(0x0100_0800, "Iron Sword", "A plain sword", 25, true),
                    weap(0x0000_1234, "Steel Sword", "", 40, false),
                ]
                .concat(),
            ),
            info(0x0100_0801, "Hello, traveller"),
        ],
    )
}

/// The translation: the same records with Russian text, uncompressed, another author.
fn translation_with(value: u32, extra: bool) -> Vec<u8> {
    let mut weaps = vec![
        weap(0x0100_0800, "Железный меч", "Простой меч", value, false),
        weap(0x0000_1234, "Стальной меч", "", 40, false),
    ];
    if extra {
        weaps.push(weap(0x0100_0900, "Новый меч", "", 1, false));
    }
    plugin(
        0,
        &["Skyrim.esm"],
        3,
        "Переводчик",
        &[
            group(b"WEAP", 0, &weaps.concat()),
            info(0x0100_0801, "Привет, путник"),
        ],
    )
}

fn input(t: &[u8], target: Option<(&str, &[u8])>) -> PluginCheckIn {
    let tr = shape_bytes(t);
    let text = walk_bytes(t, WalkOptions::default()).visible();
    PluginCheckIn {
        plugin: "Mod.esp".into(),
        translation: tr,
        text,
        tables_missing: false,
        target: target.map(|(m, d)| CopyIn {
            mod_name: m.into(),
            shape: shape_bytes(d),
        }),
        winner: None,
        hidden_by: None,
        identical: false,
    }
}

fn plan_of(plugins: Vec<PluginCheckIn>) -> PlanOut {
    plan(PlanIn {
        archive: r"C:\dl\Mod RU.7z".into(),
        for_mod_id: 7,
        original: "Mod".into(),
        original_enabled: true,
        name: "Mod - RU".into(),
        files: 1,
        plugins,
        slots_full: 120,
        ..PlanIn::default()
    })
}

#[test]
fn a_translation_of_the_same_version_differs_only_in_text_and_noise() {
    let o = original();
    let mut t = translation_with(25, false);
    // Header noise on the first record after TES4 and the groups: VC info and form version.
    let tes4_len = 24 + u32::from_le_bytes([t[4], t[5], t[6], t[7]]) as usize;
    let first = tes4_len + 24; // the WEAP group header
    t[first + 16..first + 20].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
    t[first + 20..first + 22].copy_from_slice(&43u16.to_le_bytes());
    let (so, st) = (shape_bytes(&o), shape_bytes(&t));
    assert!(so.ok && so.complete && st.ok && st.complete);
    assert_eq!(so.records.len(), 3, "records inside nested groups count");
    assert_eq!(
        (so.hedr_records, so.masters.clone()),
        (Some(3), vec!["Skyrim.esm".to_string()])
    );
    let c = compare(&so, &st);
    assert!(
        c.masters_same && c.record_count_same && c.record_set_same,
        "{c:?}"
    );
    assert_eq!(
        (c.non_text_diff, c.verdict()),
        (0, RuCheckVerdict::SameVersion)
    );
    let out = plan_of(vec![input(&t, Some(("Mod", &o)))]);
    let p = &out.plan;
    assert_eq!(p.blocked, None);
    assert!(p.needs_consent.is_empty(), "{:?}", p.needs_consent);
    let c = &p.plugins[0];
    assert_eq!(
        (
            c.verdict,
            c.target.as_deref(),
            c.esl_fix,
            c.hidden_by.as_deref()
        ),
        (RuCheckVerdict::SameVersion, Some("Mod"), false, None)
    );
    assert_eq!((c.cyrillic, c.latin), (4, 0));
    assert_eq!(
        p.placement,
        "Сразу после «Mod» (выше по приоритету), правило сортировки удержит его там"
    );
    // camelCase on the wire.
    let v = serde_json::to_value(p).unwrap();
    for k in [
        "archive",
        "forModId",
        "original",
        "name",
        "existing",
        "placement",
        "fomod",
        "plugins",
        "strings",
        "menus",
        "otherFiles",
        "blocked",
        "warnings",
        "needsConsent",
        "regenAfter",
    ] {
        assert!(v.get(k).is_some(), "{k} missing in {v}");
    }
    assert_eq!(v["plugins"][0]["verdict"], "same-version");
    for k in [
        "alsoComparedWith",
        "mastersSame",
        "recordCountSame",
        "recordSetSame",
        "nonTextDiff",
        "diffTypes",
        "eslFix",
        "hiddenBy",
        "hiddenByTool",
    ] {
        assert!(v["plugins"][0].get(k).is_some(), "{k}");
    }
}

#[test]
fn a_changed_non_text_subrecord_is_text_plus_with_its_types() {
    let o = original();
    let t = translation_with(999, false);
    let c = compare(&shape_bytes(&o), &shape_bytes(&t));
    assert_eq!(
        (c.record_set_same, c.non_text_diff, c.diff_types.clone()),
        (true, 1, vec!["WEAP".to_string()])
    );
    let out = plan_of(vec![input(&t, Some(("Mod", &o)))]);
    assert_eq!(out.plan.plugins[0].verdict, RuCheckVerdict::TextPlus);
    assert_eq!(out.plan.blocked, None);
    assert_eq!(
        out.plan.needs_consent,
        ["Есть отличия кроме текста: 1\u{a0}запись (WEAP)"]
    );
    // A deleted flag is a non-text difference too.
    let mut deleted = translation_with(25, false);
    let at =
        24 + u32::from_le_bytes([deleted[4], deleted[5], deleted[6], deleted[7]]) as usize + 24 + 8;
    deleted[at] |= 0x20;
    assert_eq!(
        compare(&shape_bytes(&o), &shape_bytes(&deleted)).non_text_diff,
        1
    );
}

#[test]
fn another_record_set_or_other_masters_are_blocked() {
    let o = original();
    let added = translation_with(25, true);
    let c = compare(&shape_bytes(&o), &shape_bytes(&added));
    assert_eq!(
        (c.record_set_same, c.only_original, c.only_translation),
        (false, 0, 1)
    );
    let out = plan_of(vec![input(&added, Some(("Mod", &o)))]);
    assert_eq!(out.plan.plugins[0].verdict, RuCheckVerdict::OtherVersion);
    assert_eq!(
        out.plan.blocked.as_deref(),
        Some(
            "Перевод от другой версии мода: другой набор записей — сохранения и патчи ссылаются на FormID"
        )
    );
    // A removed record: the original has one more.
    let c = compare(&shape_bytes(&added), &shape_bytes(&o));
    assert_eq!(
        (c.record_set_same, c.only_original, c.only_translation),
        (false, 1, 0)
    );
    // Masters in another order.
    let other = plugin(0, &["Update.esm", "Skyrim.esm"], 3, "", &[]);
    let base = plugin(0, &["Skyrim.esm", "Update.esm"], 3, "", &[]);
    let out = plan_of(vec![input(&other, Some(("Mod", &base)))]);
    let p = &out.plan.plugins[0];
    assert_eq!(
        (p.verdict, p.masters_same),
        (RuCheckVerdict::OtherMasters, false)
    );
    assert_eq!(
        out.plan.blocked.as_deref(),
        Some("Другие мастера — перевод сделан не для этой сборки")
    );
    // The record set is compared through master names: renumbered masters keep the same FormIDs.
    let a = plugin(
        0,
        &["Skyrim.esm", "Update.esm"],
        1,
        "",
        &[group(b"WEAP", 0, &weap(0x0100_0800, "A", "", 1, false))],
    );
    let b = plugin(
        0,
        &["Update.esm", "Skyrim.esm"],
        1,
        "",
        &[group(b"WEAP", 0, &weap(0x0000_0800, "Б", "", 1, false))],
    );
    let c = compare(&shape_bytes(&a), &shape_bytes(&b));
    assert!(!c.masters_same && c.record_set_same, "{c:?}");
}

#[test]
fn compression_header_count_author_and_localization_are_no_differences() {
    // A localized original (FULL / DESC / NAM1 hold lstring ids) and a delocalized translation.
    let id = |n: u32| n.to_le_bytes().to_vec();
    let mut data = 25u32.to_le_bytes().to_vec();
    data.extend_from_slice(&9.0f32.to_le_bytes());
    data.extend_from_slice(&7u16.to_le_bytes());
    let loc = plugin(
        0x80,
        &["Skyrim.esm"],
        5,
        "",
        &[group(
            b"WEAP",
            0,
            &rec(
                b"WEAP",
                0x0100_0800,
                true,
                vec![
                    (b"EDID", z(b"ModSword")),
                    (b"FULL", id(1)),
                    (b"DESC", id(2)),
                    (b"DATA", data.clone()),
                ],
            ),
        )],
    );
    let deloc = plugin(
        0,
        &["Skyrim.esm"],
        1,
        "Другой автор",
        &[group(
            b"WEAP",
            0,
            &rec(
                b"WEAP",
                0x0100_0800,
                false,
                vec![
                    (b"EDID", z(b"ModSword")),
                    (b"FULL", z("Меч".as_bytes())),
                    (b"DESC", z("Описание".as_bytes())),
                    (b"DATA", data),
                ],
            ),
        )],
    );
    let (a, b) = (shape_bytes(&loc), shape_bytes(&deloc));
    assert!(a.localized() && !b.localized());
    let c = compare(&a, &b);
    assert_eq!(
        (c.verdict(), c.record_count_same),
        (RuCheckVerdict::SameVersion, false),
        "the record set supersedes the HEDR count: a different count alone decides nothing"
    );
    let out = plan_of(vec![input(&deloc, Some(("Mod", &loc)))]);
    assert_eq!(
        (
            out.plan.plugins[0].verdict,
            out.plan.plugins[0].record_count_same
        ),
        (RuCheckVerdict::SameVersion, false)
    );
    assert_eq!(out.plan.blocked, None);
    // String settings are text, other settings are not.
    assert!(is_text_sub(b"GMST", b"DATA", Some(b"sSomeText\0")));
    assert!(!is_text_sub(b"GMST", b"DATA", Some(b"fSomeValue\0")));
    assert!(
        is_text_sub(b"PERK", b"EPF2", None)
            && is_text_sub(b"NPC_", b"SHRT", None)
            && !is_text_sub(b"NPC_", b"DATA", None)
    );
    let g = |edid: &[u8], v: &[u8]| {
        plugin(
            0,
            &[],
            1,
            "",
            &[group(
                b"GMST",
                0,
                &rec(
                    b"GMST",
                    0x800,
                    false,
                    vec![(b"EDID", z(edid)), (b"DATA", v.to_vec())],
                ),
            )],
        )
    };
    assert_eq!(
        compare(
            &shape_bytes(&g(b"sHello", b"Hi\0")),
            &shape_bytes(&g(b"sHello", "Привет\0".as_bytes()))
        )
        .non_text_diff,
        0
    );
    assert_eq!(
        compare(
            &shape_bytes(&g(b"fSpeed", &1.0f32.to_le_bytes())),
            &shape_bytes(&g(b"fSpeed", &2.0f32.to_le_bytes()))
        )
        .non_text_diff,
        1
    );
}

#[test]
fn the_esl_flag_follows_a_light_original() {
    // A light original, a full translation with the same records: the flag goes on the copy.
    let mut o = original();
    o[8..12].copy_from_slice(&0x200u32.to_le_bytes());
    let t = translation_with(25, false);
    let out = plan_of(vec![input(&t, Some(("Mod", &o)))]);
    assert!(out.plan.plugins[0].esl_fix);
    assert_eq!(out.esl_fix, ["Mod.esp"]);
    assert_eq!(out.plan.warnings, [ESL_FIX_WARNING]);
    assert_eq!(out.plan.blocked, None);
    // Another record set with every full slot taken: blocked, the slot said too.
    let added = translation_with(25, true);
    let mut i = input(&added, Some(("Mod", &o)));
    i.plugin = "Mod.esp".into();
    let out = plan(PlanIn {
        original: "Mod".into(),
        name: "Mod - RU".into(),
        files: 1,
        plugins: vec![i],
        slots_full: 254,
        original_enabled: true,
        ..PlanIn::default()
    });
    assert!(!out.plan.plugins[0].esl_fix);
    assert_eq!(
        out.plan.blocked.as_deref(),
        Some(
            "Перевод от другой версии мода: другой набор записей — сохранения и патчи ссылаются на FormID; Нет свободного слота: 254 из 254"
        )
    );
    // A light translation over a full original with the same records: allowed, with a warning.
    let mut light = translation_with(25, false);
    light[8..12].copy_from_slice(&0x200u32.to_le_bytes());
    let out = plan_of(vec![input(&light, Some(("Mod", &original())))]);
    assert_eq!(
        (out.plan.blocked.as_deref(), out.plan.plugins[0].esl_fix),
        (None, false)
    );
    assert!(
        out.plan
            .warnings
            .iter()
            .any(|w| w.starts_with("Перевод — лёгкий плагин (ESL), а оригинал — нет")),
        "{:?}",
        out.plan.warnings
    );
    // An .esl file is light by its extension: no flag to set.
    let mut e = input(&t, Some(("Mod", &o)));
    e.plugin = "Mod.esl".into();
    assert!(!plan_of(vec![e]).plan.plugins[0].esl_fix);
}

#[test]
fn a_plugin_the_build_does_not_have_is_new_and_needs_a_slot() {
    let t = translation_with(25, false);
    let out = plan_of(vec![input(&t, None)]);
    let p = &out.plan.plugins[0];
    assert_eq!(
        (p.verdict, p.target.as_deref()),
        (RuCheckVerdict::NewPlugin, None)
    );
    assert_eq!(out.plan.blocked, None);
    assert_eq!(
        out.plan.needs_consent,
        ["Новый плагин «Mod.esp»: в сборке его нет — он будет добавлен и включён"]
    );
    let full = plan(PlanIn {
        original: "Mod".into(),
        files: 1,
        plugins: vec![input(&t, None)],
        slots_full: 254,
        original_enabled: true,
        ..PlanIn::default()
    });
    assert_eq!(
        full.plan.blocked.as_deref(),
        Some("Нет свободного слота: 254 из 254 — новый плагин «Mod.esp» не лёгкий (ESL)")
    );
    let mut light = t.clone();
    light[8..12].copy_from_slice(&0x200u32.to_le_bytes());
    let ok = plan(PlanIn {
        original: "Mod".into(),
        files: 1,
        plugins: vec![input(&light, None)],
        slots_full: 254,
        original_enabled: true,
        ..PlanIn::default()
    });
    assert_eq!(ok.plan.blocked, None);
}

#[test]
fn copies_above_the_original_hide_the_translation() {
    let o = original();
    let t = translation_with(25, false);
    // A plain duplicate of another version (a patch hub's copy) above the original.
    let mut i = input(&t, Some(("Mod", &o)));
    i.winner = Some(CopyIn {
        mod_name: "Patch Hub".into(),
        shape: shape_bytes(&translation_with(25, true)),
    });
    i.hidden_by = Some(HiderIn {
        mod_name: "Patch Hub".into(),
        eslifier: false,
        can_go_above: true,
        priority: 40,
    });
    let out = plan_of(vec![i]);
    let p = &out.plan.plugins[0];
    assert_eq!(
        (
            p.verdict,
            p.hidden_by.as_deref(),
            p.hidden_by_tool.as_deref(),
            p.also_compared_with.as_deref()
        ),
        (
            RuCheckVerdict::SameVersion,
            Some("Patch Hub"),
            None,
            Some("Patch Hub")
        )
    );
    assert_eq!(
        out.plan.blocked, None,
        "the hidden copy decides nothing by default"
    );
    assert!(
        out.plan
            .warnings
            .contains(&"Перевод будет скрыт копией в «Patch Hub»".to_string()),
        "no «выше копии» advice when it is refused: {:?}",
        out.plan.warnings
    );
    // Another version of the plugin there: «выше копии» is refused, the reason in warnings.
    assert_eq!(p.above_copy, Some(RuAboveCopy::Refused));
    assert_eq!(out.above_copy, None);
    assert!(
        out.above_refused
            .as_deref()
            .is_some_and(|r| r.contains("поставить перевод выше неё нельзя")),
        "{:?}",
        out.above_refused
    );
    assert!(
        out.plan
            .warnings
            .contains(out.above_refused.as_ref().unwrap())
    );
    assert!(!out.plan.placement.contains("выше копии"));
    // A plain duplicate of the same version: offered.
    let mut i = input(&t, Some(("Mod", &o)));
    i.winner = Some(CopyIn {
        mod_name: "Patch Hub".into(),
        shape: shape_bytes(&o),
    });
    i.hidden_by = Some(HiderIn {
        mod_name: "Patch Hub".into(),
        eslifier: false,
        can_go_above: true,
        priority: 40,
    });
    let out = plan_of(vec![i]);
    assert_eq!(out.plan.plugins[0].above_copy, Some(RuAboveCopy::Offer));
    assert_eq!(
        out.plan.warnings,
        ["Перевод будет скрыт копией в «Patch Hub»: поставьте перевод выше копии"]
    );
    assert_eq!(
        (out.above_copy.as_deref(), out.above_refused.as_deref()),
        (Some("Patch Hub"), None)
    );
    assert!(out.plan.needs_consent.is_empty() && out.above_consent.is_empty());
    assert!(
        out.plan
            .placement
            .ends_with("; с «Поставить перевод выше копии» — сразу после «Patch Hub»")
    );
    let v = serde_json::to_value(&out.plan.plugins[0]).unwrap();
    assert_eq!(v["aboveCopy"], "offer");
    // ESLifier output: rebuild it, never «выше копии».
    let mut i = input(&t, Some(("Mod", &o)));
    i.winner = Some(CopyIn {
        mod_name: "ESLifier_Output".into(),
        shape: shape_bytes(&o),
    });
    i.hidden_by = Some(HiderIn {
        mod_name: "ESLifier_Output".into(),
        eslifier: true,
        can_go_above: false,
        priority: 99,
    });
    let out = plan_of(vec![i]);
    assert_eq!(
        out.plan.plugins[0].hidden_by_tool.as_deref(),
        Some("eslifier")
    );
    assert_eq!(
        out.plan.warnings,
        ["Перевод будет скрыт копией в «ESLifier_Output»: после установки пересоберите ESLifier"]
    );
    assert_eq!((out.above_copy, out.above_refused), (None, None));
    assert_eq!(out.plan.plugins[0].above_copy, None);
    assert_eq!(
        serde_json::to_value(&out.plan.plugins[0]).unwrap()["aboveCopy"],
        serde_json::Value::Null
    );
}

#[test]
fn above_a_copy_that_differs_outside_text_needs_consent() {
    // The hub's copy changes a weapon value: going above it drops that change.
    let o = original();
    let t = translation_with(25, false);
    let mut i = input(&t, Some(("Mod", &o)));
    i.winner = Some(CopyIn {
        mod_name: "Patch Hub".into(),
        shape: shape_bytes(&translation_with(77, false)),
    });
    i.hidden_by = Some(HiderIn {
        mod_name: "Patch Hub".into(),
        eslifier: false,
        can_go_above: true,
        priority: 40,
    });
    let out = plan_of(vec![i]);
    let line = "Копия «Mod.esp» в «Patch Hub» отличается от перевода не только текстом (1\u{a0}запись): если поставить перевод выше, её отличия кроме текста пропадут";
    assert_eq!(out.plan.plugins[0].above_copy, Some(RuAboveCopy::Offer));
    assert_eq!(out.plan.needs_consent, [line]);
    assert_eq!(out.above_consent, [line]);
    assert_eq!(out.plan.blocked, None);
}

#[test]
fn a_refused_copy_refuses_every_copy_above_it() {
    // Two plugins: A hidden by a hub of another version (priority 40), B by a plain copy higher
    // up (priority 60): going above B goes above the hub too.
    let o = original();
    let t = translation_with(25, false);
    let mut a = input(&t, Some(("Mod", &o)));
    a.plugin = "A.esp".into();
    a.winner = Some(CopyIn {
        mod_name: "Hub".into(),
        shape: shape_bytes(&translation_with(25, true)),
    });
    a.hidden_by = Some(HiderIn {
        mod_name: "Hub".into(),
        eslifier: false,
        can_go_above: true,
        priority: 40,
    });
    let mut b = input(&t, Some(("Mod", &o)));
    b.plugin = "B.esp".into();
    b.winner = Some(CopyIn {
        mod_name: "Top".into(),
        shape: shape_bytes(&o),
    });
    b.hidden_by = Some(HiderIn {
        mod_name: "Top".into(),
        eslifier: false,
        can_go_above: true,
        priority: 60,
    });
    let mut c = input(&t, Some(("Mod", &o)));
    c.plugin = "C.esp".into();
    c.winner = Some(CopyIn {
        mod_name: "Low".into(),
        shape: shape_bytes(&o),
    });
    c.hidden_by = Some(HiderIn {
        mod_name: "Low".into(),
        eslifier: false,
        can_go_above: true,
        priority: 20,
    });
    let out = plan_of(vec![a, b, c]);
    let above: Vec<Option<RuAboveCopy>> = out.plan.plugins.iter().map(|p| p.above_copy).collect();
    assert_eq!(
        above,
        [
            Some(RuAboveCopy::Refused),
            Some(RuAboveCopy::Refused),
            Some(RuAboveCopy::Offer)
        ]
    );
    assert_eq!(
        out.above_copy.as_deref(),
        Some("Low"),
        "the highest copy still offered"
    );
    assert!(
        out.plan.warnings.iter().any(|w| w == "Поставить перевод выше копии в «Top» нельзя: он встанет и выше копии «A.esp» в «Hub» другой версии"),
        "{:?}",
        out.plan.warnings
    );
}

#[test]
fn a_light_copy_above_gives_its_flag_and_hidden_tables_are_said() {
    // The copy above the original is light (flagged by its mod), the translation is full.
    let o = original();
    let t = translation_with(25, false);
    let mut light = o.clone();
    light[8..12].copy_from_slice(&0x200u32.to_le_bytes());
    let mut i = input(&t, Some(("Mod", &o)));
    i.winner = Some(CopyIn {
        mod_name: "Patch Hub".into(),
        shape: shape_bytes(&light),
    });
    i.hidden_by = Some(HiderIn {
        mod_name: "Patch Hub".into(),
        eslifier: false,
        can_go_above: true,
        priority: 40,
    });
    let mut input_all = PlanIn {
        original: "Mod".into(),
        name: "Mod - RU".into(),
        files: 2,
        original_enabled: true,
        plugins: vec![i],
        slots_full: 254,
        ..PlanIn::default()
    };
    input_all
        .strings_hidden
        .push(("strings\\mod_russian.strings".into(), "Patch Hub".into()));
    let out = plan(input_all);
    assert_eq!(
        (out.plan.blocked.as_deref(), out.plan.plugins[0].esl_fix),
        (None, false)
    );
    assert_eq!(out.esl_fix_above, ["Mod.esp"]);
    assert!(
        out.plan
            .warnings
            .iter()
            .any(|w| w.starts_with("Флаг ESL как у копии в «Patch Hub»")),
        "{:?}",
        out.plan.warnings
    );
    assert!(out.plan.warnings.contains(
        &"Файл строк strings\\mod_russian.strings будет скрыт копией в «Patch Hub»".to_string()
    ));
}

#[test]
fn a_winner_the_translation_replaces_decides_too() {
    // The original does not ship the plugin: the owner is another mod, a third mod's copy wins
    // (below the original), and the translation will stand in for that one.
    let o = original();
    let t = translation_with(25, false);
    let mut i = input(&t, Some(("Owner Mod", &o)));
    i.winner = Some(CopyIn {
        mod_name: "Fix Mod".into(),
        shape: shape_bytes(&plugin(
            0,
            &["Skyrim.esm"],
            3,
            "",
            &[
                group(
                    b"WEAP",
                    0,
                    &[
                        weap(0x0100_0800, "Iron Sword", "A plain sword", 30, false),
                        weap(0x0000_1234, "Steel Sword", "", 40, false),
                    ]
                    .concat(),
                ),
                info(0x0100_0801, "Hello, traveller"),
            ],
        )),
    });
    let out = plan_of(vec![i]);
    let p = &out.plan.plugins[0];
    assert_eq!(
        (
            p.verdict,
            p.target.as_deref(),
            p.also_compared_with.as_deref(),
            p.non_text_diff
        ),
        (
            RuCheckVerdict::TextPlus,
            Some("Owner Mod"),
            Some("Fix Mod"),
            1
        )
    );
}

#[test]
fn strings_tables_are_checked_against_the_plugin() {
    let id = |n: u32| n.to_le_bytes().to_vec();
    let loc = plugin(
        0x80,
        &["Skyrim.esm"],
        1,
        "",
        &[
            group(
                b"MISC",
                0,
                &rec(
                    b"MISC",
                    0x0100_0800,
                    false,
                    vec![(b"FULL", id(1)), (b"DESC", id(2))],
                ),
            ),
            group(
                b"BOOK",
                0,
                &rec(b"BOOK", 0x0100_0801, false, vec![(b"FULL", id(3))]),
            ),
        ],
    );
    // UTF-8 Russian, id 3 missing.
    let mut tables = LocalTables::default();
    tables.tables[0] = Some(parse_table(
        &write_table(TableKind::Strings, &[(1, "Ключ")]),
        TableKind::Strings,
    ));
    tables.tables[1] = Some(parse_table(
        &write_table(TableKind::DlStrings, &[(2, "Старый ключ")]),
        TableKind::DlStrings,
    ));
    let walk = walk_bytes(
        &loc,
        WalkOptions {
            tables: Some(&tables),
            names: false,
        },
    );
    let s = strings_check("Loc.esp", 2, true, Some(&walk), &tables);
    assert_eq!(
        (
            s.ids_used,
            s.ids_missing,
            s.russian,
            s.plugin_localized,
            s.files
        ),
        (3, 1, true, true, 2)
    );
    // CP1251 bytes read as Russian too.
    let mut cp = LocalTables::default();
    cp.tables[0] = Some(parse_table(
        &write_table_raw(&[(1, b"\xca\xeb\xfe\xf7")]),
        TableKind::Strings,
    ));
    assert!(strings_check("Loc.esp", 1, true, Some(&walk), &cp).russian);
    let mut en = LocalTables::default();
    en.tables[0] = Some(parse_table(
        &write_table(TableKind::Strings, &[(1, "Key")]),
        TableKind::Strings,
    ));
    assert!(!strings_check("Loc.esp", 1, true, Some(&walk), &en).russian);
    let out = plan(PlanIn {
        original: "Loc Mod".into(),
        files: 3,
        original_enabled: true,
        strings: vec![
            StringsIn {
                check: s.clone(),
                stem: "Loc".into(),
                plugin_found: true,
            },
            StringsIn {
                check: strings_check("Plain.esp", 3, false, Some(&walk), &tables),
                stem: "Plain".into(),
                plugin_found: true,
            },
            StringsIn {
                check: strings_check("Ghost", 3, false, None, &tables),
                stem: "Ghost".into(),
                plugin_found: false,
            },
        ],
        ..PlanIn::default()
    });
    assert_eq!(
        out.plan.warnings,
        [
            "В файлах строк strings\\Loc_russian.* нет 1\u{a0}строки из 3",
            "Файлы строк strings\\Plain_russian.* ничего не дадут: плагин «Plain.esp» не локализован",
            "Файлы строк strings\\Ghost_russian.* ничего не дадут: такого плагина нет в сборке",
        ]
    );
    assert_eq!(out.plan.blocked, None);
}

/// A `.strings` table of raw bytes (CP1251 text).
fn write_table_raw(items: &[(u32, &[u8])]) -> Vec<u8> {
    let mut data = Vec::new();
    let mut dir = Vec::new();
    for (id, text) in items {
        dir.extend_from_slice(&id.to_le_bytes());
        dir.extend_from_slice(&(data.len() as u32).to_le_bytes());
        data.extend_from_slice(text);
        data.push(0);
    }
    let mut out = (items.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&dir);
    out.extend_from_slice(&data);
    out
}

#[test]
fn mcm_files_need_utf16_le_a_plugin_and_every_key() {
    let english = crate::mcm_helper::translations(&super::mcm::utf16le_bom(
        "$A\tFirst\r\n$B\tSecond\r\n$C\tThird\r\n",
    ));
    let ru = super::mcm::utf16le_bom("$A\tПервый\r\n$B\tВторой\r\n");
    let m = menu_check(
        r"Interface\Translations\Mod_RUSSIAN.txt",
        "mod",
        &ru,
        Some(&english),
        true,
    );
    assert_eq!(
        (
            m.keys_total,
            m.keys_missing,
            m.encoding_ok,
            m.plugin_match,
            m.russian
        ),
        (3, 1, true, true, true)
    );
    let utf8 = "$A\tПервый\r\n$B\tВторой\r\n$C\tТретий\r\n".as_bytes();
    let u = menu_check(
        r"Interface\Translations\Mod_RUSSIAN.txt",
        "mod",
        utf8,
        Some(&english),
        false,
    );
    assert_eq!(
        (u.keys_missing, u.encoding_ok, u.plugin_match, u.russian),
        (0, false, false, true)
    );
    let en_copy = menu_check(
        r"Interface\Translations\Mod_RUSSIAN.txt",
        "mod",
        &super::mcm::utf16le_bom("$A\tFirst\r\n"),
        None,
        true,
    );
    assert_eq!((en_copy.keys_total, en_copy.russian), (0, false));
    let out = plan(PlanIn {
        original: "Mod".into(),
        files: 2,
        original_enabled: true,
        menus: vec![m, u],
        menu_others: vec!["Mod_ENGLISH.txt".into()],
        ..PlanIn::default()
    });
    assert_eq!(
        out.plan.warnings,
        [
            "Нет перевода для 1\u{a0}ключа меню MCM «mod»",
            "Файл меню «Mod_RUSSIAN.txt» не в UTF-16 LE с BOM — SKSE его пропустит",
            "SKSE не загрузит этот файл, если меню не грузит его само: «Mod_RUSSIAN.txt» — нет плагина с таким именем",
            "Файлы меню на других языках тоже будут поставлены (Mod_ENGLISH.txt) — в русской игре они не используются",
        ]
    );
}

#[test]
fn other_files_fomod_and_names() {
    let out = plan(PlanIn {
        original: "Mod".into(),
        files: 7,
        original_enabled: false,
        existing: Some("Mod - RU".into()),
        existing_ours: true,
        other_files: (0..7).map(|i| format!(r"Scripts\s{i}.pex")).collect(),
        scripts_or_settings: true,
        regen_after: vec!["synthesis".into()],
        ..PlanIn::default()
    });
    let p = &out.plan;
    assert_eq!(
        p.needs_consent,
        [
            "Мод «Mod - RU» уже есть — старый уйдёт в dxmod\\replaced",
            "В архиве не только перевод: 7\u{a0}файлов (скрипты и настройки не проверяются)"
        ],
        "a translation of this original is replaced with consent"
    );
    assert_eq!((p.other_files.count, p.other_files.examples.len()), (7, 5));
    assert_eq!(
        p.warnings,
        ["Оригинал «Mod» выключен — перевод заработает, когда вы его включите"]
    );
    assert_eq!(p.blocked, None);
    // Another mod of that name: blocked; the original's own name: blocked.
    let foreign = plan(PlanIn {
        original: "Mod".into(),
        files: 1,
        original_enabled: true,
        existing: Some("Other Mod".into()),
        ..PlanIn::default()
    });
    assert_eq!(
        foreign.plan.blocked.as_deref(),
        Some("Мод «Other Mod» уже есть и это не перевод «Mod» — выберите другое имя")
    );
    let own = plan(PlanIn {
        original: "Mod".into(),
        files: 1,
        original_enabled: true,
        existing: Some("Mod".into()),
        name_is_original: true,
        ..PlanIn::default()
    });
    assert_eq!(
        own.plan.blocked.as_deref(),
        Some("Перевод ставится отдельным модом — назовите его иначе, чем оригинал")
    );
    assert_eq!(p.regen_after, ["synthesis"]);
    let f = plan(PlanIn {
        original: "Mod".into(),
        fomod: true,
        files: 3,
        other_files: vec!["x".into()],
        ..PlanIn::default()
    });
    // C+: a FOMOD archive without a finished session is no refusal: the wizard runs first.
    assert_eq!(
        (
            f.plan.fomod,
            f.plan.fomod_session.as_deref(),
            f.plan.blocked.as_deref()
        ),
        (true, None, None)
    );
    assert!(
        f.plan.needs_consent.is_empty() && f.plan.plugins.is_empty() && f.plan.warnings.is_empty()
    );
    let _ = FOMOD_BLOCKED;
    let none = plan(PlanIn {
        original: "Mod".into(),
        original_enabled: true,
        ..PlanIn::default()
    });
    assert_eq!(
        none.plan.blocked.as_deref(),
        Some("В архиве нет файлов для установки")
    );
    // Names.
    assert_eq!(
        translation_name("Apothecary", "Apothecary - RU"),
        "Apothecary - RU"
    );
    assert_eq!(
        translation_name("Apothecary", "Apothecary Russian"),
        "Apothecary Russian"
    );
    assert_eq!(
        translation_name("Apothecary", "Russian translation"),
        "Apothecary - RU"
    );
    assert_eq!(
        translation_name("Apothecary", "Apothecary"),
        "Apothecary - RU"
    );
    assert_eq!(
        translation_name("Apothecary", "Apothecary 2.1 patch"),
        "Apothecary - RU"
    );
    assert_eq!(
        translation_name("Apothecary", "Аптекарь (перевод)"),
        "Аптекарь (перевод)"
    );
    assert_eq!(translation_name("Apothecary", "Перевод"), "Apothecary - RU");
    assert!(says_russian("Mod_RU_NX") && says_russian("Мод") && !says_russian("Rusty Sword"));
}

#[test]
fn the_installed_view_says_stale_and_missing() {
    let v = installed_view(
        "Mod - RU",
        "Mod",
        Some(5),
        None,
        Some("1.0".into()),
        Some("2.0".into()),
        "t",
        true,
        Some((true, Some("2.0".into()))),
    );
    assert!(!v.stale && !v.original_missing && v.enabled);
    let v = installed_view(
        "Mod - RU",
        "Mod",
        None,
        None,
        None,
        Some("2.0".into()),
        "t",
        false,
        Some((true, Some("2.1".into()))),
    );
    assert!(v.stale && !v.original_missing && !v.enabled);
    let v = installed_view(
        "Mod - RU",
        "Mod",
        None,
        None,
        None,
        None,
        "t",
        true,
        Some((false, None)),
    );
    assert!(!v.stale && v.original_missing);
    let v = installed_view("Mod - RU", "Mod", None, None, None, None, "t", true, None);
    assert!(v.original_missing);
    let j = serde_json::to_value(&v).unwrap();
    for k in [
        "modName",
        "forMod",
        "nexusModId",
        "fileId",
        "version",
        "originalVersion",
        "installedAt",
        "enabled",
        "stale",
        "originalMissing",
    ] {
        assert!(j.get(k).is_some(), "{k}");
    }
    let req: RuInstallRequest = serde_json::from_value(serde_json::json!({
        "archive": "a.7z", "forModId": 3, "name": "Mod - RU", "acceptWarnings": true, "placeAboveCopies": false,
        "source": {"nexusModId": 12, "fileId": null, "version": "1.0"}
    }))
    .unwrap();
    assert_eq!(
        (req.for_mod_id, req.source.as_ref().map(|s| s.nexus_mod_id)),
        (3, Some(12))
    );
}

#[test]
fn damaged_plugins_are_blocked_not_trusted() {
    let o = original();
    let t = translation_with(25, false);
    let cut = &t[..t.len() - 10];
    let s: PluginShape = shape_bytes(cut);
    assert!(s.ok && !s.complete);
    let mut i = input(&t, Some(("Mod", &o)));
    i.translation = s;
    let out = plan_of(vec![i]);
    assert!(
        out.plan
            .blocked
            .as_deref()
            .is_some_and(|b| b.contains("в архиве повреждён или не читается")),
        "{:?}",
        out.plan.blocked
    );
    assert!(!shape_bytes(b"NOPE").ok);
    assert_eq!(compare::shape_bytes(&[]).records.len(), 0);
}

#[test]
fn files_the_game_loads_already_are_said_or_block() {
    let o = original();
    let t = translation_with(25, false);
    // Every file the same bytes: «уже стоит», blocked.
    let mut i = input(&t, Some(("Mod", &o)));
    i.identical = true;
    let all = plan(PlanIn {
        original: "Mod".into(),
        name: "Mod - RU".into(),
        files: 1,
        original_enabled: true,
        plugins: vec![i.clone()],
        already_in_build: true,
        ..PlanIn::default()
    });
    assert_eq!(
        (all.plan.already_in_build, all.plan.blocked.as_deref()),
        (true, Some(ALREADY_IN_BUILD))
    );
    assert!(all.plan.plugins[0].identical);
    assert!(
        !all.plan.warnings.iter().any(|w| w.contains("совпадает")),
        "the block says it"
    );
    // One of two: a warning per kind, not blocked.
    let mut menu = menu_check(
        r"Interface\Translations\Mod_RUSSIAN.txt",
        "mod",
        &super::mcm::utf16le_bom("$A\tА б\r\n"),
        None,
        true,
    );
    menu.identical = true;
    let mut tables = strings_check("Mod.esp", 3, true, None, &LocalTables::default());
    tables.identical = true;
    let some = plan(PlanIn {
        original: "Mod".into(),
        name: "Mod - RU".into(),
        files: 4,
        original_enabled: true,
        plugins: vec![i],
        menus: vec![menu],
        strings: vec![StringsIn {
            check: tables,
            stem: "Mod".into(),
            plugin_found: true,
        }],
        other_identical: Some((1, 2)),
        ..PlanIn::default()
    });
    assert_eq!(some.plan.blocked, None);
    for w in [
        "Плагин Mod.esp совпадает с вашей копией — ничего не изменит",
        "Файлы строк strings\\Mod_russian.* совпадают с вашими — ничего не изменят",
        "Файл меню Mod_RUSSIAN.txt совпадает с вашим — ничего не изменит",
        "Другие файлы: 1 из 2 совпадают с вашими — ничего не изменят",
    ] {
        assert!(
            some.plan.warnings.contains(&w.to_string()),
            "{w}: {:?}",
            some.plan.warnings
        );
    }
    let v = serde_json::to_value(&some.plan).unwrap();
    assert_eq!(
        (v["alreadyInBuild"].clone(), v["fomodSession"].clone()),
        (serde_json::json!(false), serde_json::Value::Null)
    );
    assert_eq!(
        (
            v["plugins"][0]["identical"].clone(),
            v["menus"][0]["identical"].clone(),
            v["strings"][0]["identical"].clone()
        ),
        (
            serde_json::json!(true),
            serde_json::json!(true),
            serde_json::json!(true)
        )
    );
}

#[test]
fn a_fomod_plan_with_its_session_is_checked_as_usual() {
    let o = original();
    let t = translation_with(25, true);
    let p = plan(PlanIn {
        original: "Mod".into(),
        name: "Mod - RU".into(),
        files: 1,
        original_enabled: true,
        fomod: true,
        fomod_session: Some("f-1".into()),
        plugins: vec![input(&t, Some(("Mod", &o)))],
        ..PlanIn::default()
    });
    assert_eq!(
        (p.plan.fomod, p.plan.fomod_session.as_deref()),
        (true, Some("f-1"))
    );
    assert_eq!(p.plan.plugins[0].verdict, RuCheckVerdict::OtherVersion);
    assert!(p.plan.blocked.is_some());
    let none = plan(PlanIn {
        original: "Mod".into(),
        fomod: true,
        fomod_session: Some("f-2".into()),
        original_enabled: true,
        ..PlanIn::default()
    });
    assert_eq!(
        none.plan.blocked.as_deref(),
        Some("Выбранные варианты не устанавливают ни одного файла")
    );
}
