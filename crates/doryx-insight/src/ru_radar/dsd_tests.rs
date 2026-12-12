//! Stage D «Русские названия» on synthetic plugins and DSD files (invented names only): exact
//! Russian names (long, double spaces, CP1251, a localized writer) through the walk, the cache and
//! the pass; light origins; other mods' DSD files (Russian, Latin, `conditions`, inactive folders,
//! `overwrite`, a broken file, DSD's order); the JSON DXMod writes; the state and the plan.

use super::dsd::{self, DsdFileIn, OwnFile, OwnMod, PlanIn, RuNamesDsd, StateIn};
use super::names::{self, FinalNames, NamedPlugin, RegressionRecord};
use super::strings::{LocalTables, parse_table, write_table};
use super::text::TableKind;
use super::walk::{PluginText, WalkOptions, walk_bytes};
use super::*;
use crate::plugin_scan::fixture::{Rec, group, header, record, z};

fn full_raw(ty: &'static [u8; 4], form: u32, name: &[u8]) -> Vec<u8> {
    record(&Rec { ty, form, compressed: false, subs: vec![(b"FULL", z(name))] })
}

fn full(ty: &'static [u8; 4], form: u32, name: &str) -> Vec<u8> {
    full_raw(ty, form, name.as_bytes())
}

fn plugin(flags: u32, masters: &[&str], groups: &[Vec<u8>]) -> Vec<u8> {
    let mut d = header(flags, 1.71, masters);
    for g in groups {
        d.extend_from_slice(g);
    }
    d
}

fn names() -> WalkOptions<'static> {
    WalkOptions { tables: None, names: true }
}

/// Windows-1251 bytes of a Russian text (А–я, Ё, ё, ASCII).
fn cp1251(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| match c {
            'А'..='я' => (0xC0 + (c as u32 - 'А' as u32)) as u8,
            'Ё' => 0xA8,
            'ё' => 0xB8,
            c if c.is_ascii() => c as u8,
            _ => b'?',
        })
        .collect()
}

/// A plugin of the pass: (name, light, walk, winning mod).
type P = (&'static str, bool, PluginText, &'static str);

fn pass(ps: &[P], dsd: Option<&dsd::DsdOverrides>) -> FinalNames {
    let named: Vec<NamedPlugin<'_>> = ps
        .iter()
        .map(|(n, light, t, m)| NamedPlugin { name: n, light: *light, masters: &t.masters, names: &t.names, winner_mod: m })
        .collect();
    names::final_names(&named, dsd)
}

fn active(ps: &[P]) -> Vec<(String, bool)> {
    ps.iter().map(|(n, l, _, _)| (n.to_string(), *l)).collect()
}

const LONG_RU: &str = "Очень длинное название старинного зачарованного меча из северных земель, которое не помещается в восемьдесят символов";
const DOUBLE_RU: &str = "Драконий  Предел";

/// Base.esm (English) < Translation.esp (Russian: a long name, a double space, a CP1251 name) <
/// Patch.esp (English again for all three, plus a new record of its own).
fn three_plugins() -> Vec<P> {
    let base = plugin(
        0x1,
        &[],
        &[
            group(b"WEAP", 0, &[full(b"WEAP", 0x0000_0800, "Old Sword"), full(b"WEAP", 0x0000_0801, "Iron Axe")].concat()),
            group(b"CELL", 0, &full(b"CELL", 0x0000_0900, "Dragonsreach")),
        ],
    );
    let tr = plugin(
        0,
        &["Base.esm"],
        &[
            group(b"WEAP", 0, &[full(b"WEAP", 0x0000_0800, LONG_RU), full_raw(b"WEAP", 0x0000_0801, &cp1251("Железный топор"))].concat()),
            group(b"CELL", 0, &full(b"CELL", 0x0000_0900, DOUBLE_RU)),
        ],
    );
    let patch = plugin(
        0,
        &["Base.esm"],
        &[
            group(b"WEAP", 0, &[full(b"WEAP", 0x0000_0800, "Old  Sword"), full(b"WEAP", 0x0000_0801, "Iron Axe")].concat()),
            group(b"CELL", 0, &[full(b"CELL", 0x0000_0900, "Dragonsreach"), full(b"CELL", 0x0100_0800, "Patch Cave")].concat()),
        ],
    );
    vec![
        ("Base.esm", false, walk_bytes(&base, names()), "Base Mod"),
        ("Translation.esp", false, walk_bytes(&tr, names()), "Base Mod RU"),
        ("Patch.esp", true, walk_bytes(&patch, names()), "Patch Mod"),
    ]
}

#[test]
fn exact_russian_names_survive_the_walk_the_cache_and_the_pass() {
    assert!(LONG_RU.chars().count() > 80);
    let ps = three_plugins();
    // The walk keeps the exact name (no clip, no folded spaces), CP1251 decoded.
    let tr = &ps[1].2;
    let texts: Vec<&str> = tr.names.iter().filter_map(|n| n.text.as_deref()).collect();
    assert_eq!(texts, [LONG_RU, "Железный топор", DOUBLE_RU]);
    // The cache reads them back exactly.
    let k = cache::CacheKey { path: "x".into(), size: 1, mtime_ms: 2, stamp: 0 };
    assert_eq!(cache::decode(&cache::encode([(&k, tr)])), vec![(k.clone(), tr.clone())]);
    // The pass: three regressions of Patch.esp, the exact Russian names; examples stay clipped.
    let f = pass(&ps, None);
    assert_eq!(f.stats.regressions, 3);
    assert_eq!(f.regressions.len(), 1);
    let g = &f.regressions[0];
    assert_eq!((g.plugin.as_str(), g.records, g.fixed, g.included), ("Patch.esp", 3, 0, true));
    assert!(g.examples.iter().any(|e| e.russian.ends_with('…') && e.russian.chars().count() == 81), "{:?}", g.examples);
    assert!(g.examples.iter().any(|e| e.russian == "Драконий Предел" && e.english == "Dragonsreach"));
    let rec = |id: u32| f.records.iter().find(|r| r.id == id).unwrap();
    assert_eq!(&*rec(0x800).russian, LONG_RU);
    assert_eq!(&*rec(0x800).english, "Old  Sword");
    assert_eq!(&*rec(0x801).russian, "Железный топор");
    assert_eq!(&*rec(0x900).russian, DOUBLE_RU);
    assert!(f.records.iter().all(|r| &*r.winner == "Patch.esp" && &*r.origin == "Base.esm" && r.origin_active && !r.other_dsd));
    // What DXMod writes: one file for Patch.esp, sorted by origin and id, the exact names.
    let w = dsd::wanted(&f.records, &[]);
    assert_eq!(w.files.len(), 1);
    let file = &w.files["patch.esp"];
    assert_eq!(file.folder, "Patch.esp");
    assert_eq!(file.entries.iter().map(|e| e.id).collect::<Vec<_>>(), [0x800, 0x801, 0x900]);
    let json = dsd::write_file(&file.entries);
    assert!(!json.starts_with(b"\xEF\xBB\xBF"));
    let v: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(v[0], serde_json::json!({"form_id": "000800|Base.esm", "type": "WEAP FULL", "string": LONG_RU}));
    assert_eq!(v[2], serde_json::json!({"form_id": "000900|Base.esm", "type": "CELL FULL", "string": DOUBLE_RU}));
    // DSD's own parser reads it back the same.
    let back = dsd::parse_file(&json).unwrap();
    assert_eq!(back.iter().map(|e| (e.origin.as_str(), e.raw_id, e.string.as_str())).collect::<Vec<_>>(), [
        ("Base.esm", 0x800, LONG_RU),
        ("Base.esm", 0x801, "Железный топор"),
        ("Base.esm", 0x900, DOUBLE_RU)
    ]);
}

#[test]
fn a_localized_russian_writer_gives_its_table_string_whole() {
    // Base.esm (English) < Loc.esp (localized: Russian names in its _russian tables, one longer
    // than the 400 characters kept of other tables) < Patch.esp (English).
    let long: String = "Длинное имя ".repeat(40);
    assert!(long.chars().count() > 400);
    let base = plugin(0x1, &[], &[group(b"ARMO", 0, &[full(b"ARMO", 0x800, "Hide Boots"), full(b"ARMO", 0x801, "Hide Helmet")].concat())]);
    let id = |n: u32| n.to_le_bytes().to_vec();
    let loc = plugin(
        0x80,
        &["Base.esm"],
        &[group(
            b"ARMO",
            0,
            &[
                record(&Rec { ty: b"ARMO", form: 0x0000_0800, compressed: false, subs: vec![(b"FULL", id(1))] }),
                record(&Rec { ty: b"ARMO", form: 0x0000_0801, compressed: false, subs: vec![(b"FULL", id(2))] }),
            ]
            .concat(),
        )],
    );
    let mut tables = LocalTables::default();
    tables.tables[TableKind::Strings.index()] = Some(parse_table(&write_table(TableKind::Strings, &[(1, "Сапоги  из шкуры"), (2, &long)]), TableKind::Strings));
    let loc_text = walk_bytes(&loc, WalkOptions { tables: Some(&tables), names: true });
    let patch = plugin(0, &["Base.esm"], &[group(b"ARMO", 0, &[full(b"ARMO", 0x800, "Hide Boots"), full(b"ARMO", 0x801, "Hide Helmet")].concat())]);
    let ps: Vec<P> = vec![
        ("Base.esm", false, walk_bytes(&base, names()), "Base"),
        ("Loc.esp", false, loc_text, "Loc RU"),
        ("Patch.esp", false, walk_bytes(&patch, names()), "Patch"),
    ];
    let f = pass(&ps, None);
    assert_eq!(f.records.len(), 2);
    assert_eq!(&*f.records[0].russian, "Сапоги  из шкуры");
    assert_eq!(&*f.records[1].russian, long.as_str());
    assert_eq!(f.regressions[0].examples[0].russian, "Сапоги из шкуры", "the example is folded");
}

#[test]
fn a_light_origin_is_written_with_its_masked_id() {
    // Light.esp (light, English) < LightRu.esp (Russian) < Patch.esp (English): the record id is
    // read `& 0xFFF` (an id above 0xFFF too), written as 6 hex digits.
    let light = plugin(0x200, &[], &[group(b"MISC", 0, &[full(b"MISC", 0x0000_0ABC, "Gem"), full(b"MISC", 0x0000_1ABD, "Big Gem")].concat())]);
    let ru = plugin(0x200, &["Light.esp"], &[group(b"MISC", 0, &[full(b"MISC", 0x0000_0ABC, "Самоцвет"), full(b"MISC", 0x0000_1ABD, "Большой самоцвет")].concat())]);
    let patch = plugin(0, &["Light.esp"], &[group(b"MISC", 0, &[full(b"MISC", 0x0000_0ABC, "Gem"), full(b"MISC", 0x0000_1ABD, "Big Gem")].concat())]);
    let ps: Vec<P> = vec![
        ("Light.esp", true, walk_bytes(&light, names()), "Light"),
        ("LightRu.esp", true, walk_bytes(&ru, names()), "Light RU"),
        ("Patch.esp", false, walk_bytes(&patch, names()), "Patch"),
    ];
    let f = pass(&ps, None);
    assert_eq!(f.records.iter().map(|r| r.id).collect::<Vec<_>>(), [0xABC, 0xABD]);
    let w = dsd::wanted(&f.records, &[]);
    let v: serde_json::Value = serde_json::from_slice(&dsd::write_file(&w.files["patch.esp"].entries)).unwrap();
    assert_eq!(v[0]["form_id"], "000ABC|Light.esp");
    assert_eq!(v[1]["form_id"], "000ABD|Light.esp");
    // Another DSD file may write the full runtime id of a light record: FE + slot + id.
    let other = vec![file("LightRu.esp", "a.json", r#"[{"form_id": "FE001ABC|Light.esp", "type": "MISC FULL", "string": "Самоцвет"}]"#)];
    let o = dsd::merge(other, &active(&ps));
    assert!(o.get("light.esp", 0xABC, b"MISC").is_some_and(|x| x.russian()));
    let f = pass(&ps, Some(&o));
    assert_eq!(f.records.iter().map(|r| r.id).collect::<Vec<_>>(), [0xABD], "the other DSD file names 0xABC in Russian");
    assert_eq!(f.stats.dsd_russian, 1);
}

fn file(folder: &str, name: &str, json: &str) -> DsdFileIn {
    DsdFileIn { folder: folder.into(), name: name.into(), entries: dsd::parse_file(json.as_bytes()) }
}

#[test]
fn form_ids_types_and_conditions_are_read_as_dsd_reads_them() {
    assert_eq!(dsd::parse_form_id("050176CD|Skyrim.esm"), Some((0x0501_76CD, "Skyrim.esm")));
    assert_eq!(dsd::parse_form_id("0x0176CD | A B.esp"), Some((0x0176CD, "A B.esp")));
    assert_eq!(dsd::parse_form_id("176CD|x.esp"), Some((0x176CD, "x.esp")));
    assert_eq!(dsd::parse_form_id("0x6CD|l.esl"), Some((0x6CD, "l.esl")));
    assert_eq!(dsd::parse_form_id("176CD"), None);
    assert_eq!(dsd::parse_form_id("zz|x.esp"), None);
    assert_eq!(dsd::parse_form_id("123456789|x.esp"), None);
    assert_eq!(dsd::local_id(0x0501_76CD, false), 0x0176CD);
    assert_eq!(dsd::local_id(0xFE00_16CD, true), 0x6CD);
    assert_eq!(dsd::full_type("CELL FULL"), Some(*b"CELL"));
    assert_eq!(dsd::full_type("npc_ full"), Some(*b"NPC_"));
    assert_eq!(dsd::full_type("ACTI RNAM"), None);
    assert_eq!(dsd::full_type("FULL"), None);
    let parsed = dsd::parse_file(
        "\u{FEFF}[{\"form_id\": \"0800|A.esp\", \"type\": \"WEAP FULL\", \"string\": \"Меч\", \"conditions\": [\"IsInLocation\"]},
          {\"form_id\": \"0801|A.esp\", \"type\": \"WEAP FULL\", \"string\": \"Топор\", \"conditions\": []},
          {\"form_id\": \"0802|A.esp\", \"type\": \"WEAP DESC\", \"string\": \"Описание\"},
          {\"editor_id\": \"SomeSword\", \"type\": \"WEAP FULL\", \"string\": \"Без id\"},
          {\"form_id\": \"0803|A.esp\", \"type\": \"WEAP FULL\", \"string\": null},
          {\"form_id\": \"0804|A.esp\", \"type\": \"WEAP FULL\", \"string\": \"Лук\", \"conditions\": null, \"original\": \"Bow\", \"index\": null}, 5]"
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(parsed.iter().map(|e| (e.raw_id, e.conditional)).collect::<Vec<_>>(), [(0x800, true), (0x801, false), (0x804, false)]);
    assert!(dsd::parse_file(b"{\"form_id\": \"0800|A.esp\"}").is_none(), "not an array");
    assert!(dsd::parse_file(b"[{\"form_id\": \"0800|A.esp\",]").is_none(), "not JSON");
}

/// Base.esm < Translation.esp < Patch.esp (light) with one Russian name each brought back to
/// English: CELL 0x900 and WEAP 0x800 / 0x801 of Base.esm.
fn with_other_dsd(files: Vec<DsdFileIn>) -> (FinalNames, dsd::DsdOverrides) {
    let ps = three_plugins();
    let o = dsd::merge(files, &active(&ps));
    (pass(&ps, Some(&o)), o)
}

#[test]
fn other_dsd_files_decide_what_is_still_a_regression() {
    // A Russian name without conditions: not a regression. Latin, or with conditions: a regression
    // DXMod leaves alone. A folder of an inactive plugin: ignored. A broken file: ignored, counted.
    let (f, o) = with_other_dsd(vec![
        file("translation.esp", "names.json", r#"[{"form_id": "0x000900|Base.esm", "type": "CELL FULL", "string": "Драконий Предел"}]"#),
        file("Translation.esp", "latin.json", r#"[{"form_id": "000800|base.esm", "type": "WEAP FULL", "string": "Ancient Sword"}]"#),
        file("Base.esm", "cond.json", r#"[{"form_id": "000801|Base.esm", "type": "WEAP FULL", "string": "Железный топор", "conditions": ["IsPlayer"]}]"#),
        file("Gone.esp", "gone.json", r#"[{"form_id": "000800|Base.esm", "type": "WEAP FULL", "string": "Старый меч"}]"#),
        file("Base.esm", "broken.json", "[{"),
        file("Base.esm", "other.json", r#"[{"form_id": "000800|Base.esm", "type": "WEAP DESC", "string": "Старый меч"}]"#),
    ]);
    assert_eq!(o.stats, dsd::DsdStats { files: 5, broken: 1, inactive: 1, entries: 3, unresolved: 0 });
    assert_eq!(f.stats.regressions, 2);
    assert_eq!((f.stats.dsd_russian, f.stats.dsd_other), (1, 2));
    assert_eq!(f.regressions[0].records, 2);
    assert!(f.records.iter().all(|r| r.other_dsd));
    let w = dsd::wanted(&f.records, &[]);
    assert!(w.files.is_empty());
    assert_eq!(w.skipped.get(dsd::SKIP_OTHER_DSD), Some(&2));
    let plan = dsd::plan(&PlanIn { regressions: &f.regressions, records: &f.records, dsd: installed(), ..PlanIn::default() });
    assert_eq!(plan.skipped, [RuNamesSkip { reason: "Это название уже меняет другой файл DSD".into(), count: 2 }]);
    assert_eq!((plan.entries, plan.files), (0, 0));
    assert_eq!(plan.blocked.as_deref(), Some(dsd::NOTHING_TO_WRITE));
}

#[test]
fn dsd_order_is_load_order_then_file_names_then_overwrite() {
    // Base.esm's folder: «b.json» (Latin) after «a.json» (Russian) → Latin wins for WEAP 0x800.
    // Patch.esp (later in the load order) names 0x801 in Russian over Base.esm's Latin.
    // CELL 0x900: Patch.esp's Russian loses to «overwrite» (Latin), which is applied last.
    let (f, o) = with_other_dsd(vec![
        file("OVERWRITE", "z.json", r#"[{"form_id": "000900|Base.esm", "type": "CELL FULL", "string": "Dragon Hall"}]"#),
        file("Patch.esp", "p.json", r#"[{"form_id": "000801|Base.esm", "type": "WEAP FULL", "string": "Железный топор"}, {"form_id": "000900|Base.esm", "type": "CELL FULL", "string": "Драконий Предел"}]"#),
        file("Base.esm", "b.json", r#"[{"form_id": "000800|Base.esm", "type": "WEAP FULL", "string": "Old Blade"}, {"form_id": "000801|Base.esm", "type": "WEAP FULL", "string": "Axe"}]"#),
        file("Base.esm", "A.json", r#"[{"form_id": "000800|Base.esm", "type": "WEAP FULL", "string": "Старый меч"}]"#),
    ]);
    assert_eq!(o.get("Base.esm", 0x800, b"WEAP").map(|x| x.string.as_str()), Some("Old Blade"));
    assert_eq!(o.get("Base.esm", 0x801, b"WEAP").map(|x| x.string.as_str()), Some("Железный топор"));
    assert_eq!(o.get("Base.esm", 0x900, b"CELL").map(|x| x.string.as_str()), Some("Dragon Hall"));
    let mut ids: Vec<(u32, bool)> = f.records.iter().map(|r| (r.id, r.other_dsd)).collect();
    ids.sort();
    assert_eq!(ids, [(0x800, true), (0x900, true)], "0x801 is Russian through Patch.esp's DSD file");
}

fn installed() -> RuNamesDsd {
    RuNamesDsd { installed: true, mod_name: Some("String Tool".into()), version: Some("1.5.2".into()) }
}

fn rec(winner: &str, origin: &str, id: u32, ru: &str) -> RegressionRecord {
    RegressionRecord {
        winner: winner.into(),
        origin: origin.into(),
        origin_active: true,
        id,
        ty: *b"ARMO",
        russian: ru.into(),
        english: "Armor".into(),
        other_dsd: false,
    }
}

fn reg(plugin: &str, mod_name: &str, records: u32, tool: Option<&str>) -> RuRegression {
    RuRegression {
        plugin: plugin.into(),
        mod_name: mod_name.into(),
        records,
        by_type: vec![RuRegressionType { ty: "ARMO".into(), label: "броня".into(), count: records }],
        examples: Vec::new(),
        tool_output: tool.map(str::to_string),
        fixed: 0,
        included: true,
    }
}

#[test]
fn the_written_json_round_trips_line_breaks_and_quotes() {
    let tricky = "«Клинок \"Север\"»\r\nвторая строка\\конец\t!";
    let entries = vec![dsd::OutEntry { origin: "Мой мод.esp".into(), id: 0x12, ty: *b"BOOK", string: tricky.into() }];
    let json = dsd::write_file(&entries);
    let text = std::str::from_utf8(&json).unwrap();
    assert!(text.contains(r#"\"Север\""#) && text.contains(r"\r\n") && text.contains("Мой мод.esp"), "{text}");
    #[derive(serde::Deserialize)]
    struct E {
        form_id: String,
        #[serde(rename = "type")]
        ty: String,
        string: String,
    }
    let back: Vec<E> = serde_json::from_slice(&json).unwrap();
    assert_eq!((back[0].form_id.as_str(), back[0].ty.as_str(), back[0].string.as_str()), ("000012|Мой мод.esp", "BOOK FULL", tricky));
    assert_eq!(dsd::parse_file(&json).unwrap()[0].string, tricky);
}

#[test]
fn the_plan_ticks_skips_warns_and_blocks() {
    let records = vec![
        rec("Hub Patch.esp", "Base.esm", 0x10, "Кожаная броня"),
        rec("Hub Patch.esp", "Base.esm", 0x11, "Стальная броня"),
        RegressionRecord { origin_active: false, ..rec("Hub Patch.esp", "Gone.esm", 0x12, "Броня") },
        RegressionRecord { russian: "  ".into(), ..rec("Hub Patch.esp", "Base.esm", 0x13, "") },
        rec("synthesis.esp", "Base.esm", 0x20, "Эльфийская броня"),
    ];
    let regs = vec![reg("Hub Patch.esp", "Hub", 4, None), reg("synthesis.esp", "Synthesis Output", 1, Some("synthesis"))];
    let p = |ex: &[String], dsd: RuNamesDsd, refusal: Option<String>| {
        dsd::plan(&PlanIn { regressions: &regs, records: &records, excluded: ex, dsd, exists: false, own_entries: 0, refusal })
    };
    let all = p(&[], installed(), None);
    assert_eq!((all.mod_name.as_str(), all.exists, all.entries, all.files, all.blocked.clone()), (NAMES_MOD, false, 3, 2, None));
    assert_eq!(all.plugins.iter().map(|x| (x.plugin.as_str(), x.included)).collect::<Vec<_>>(), [("Hub Patch.esp", true), ("synthesis.esp", true)]);
    assert_eq!(all.skipped, [RuNamesSkip { reason: "Мастер записи не активен".into(), count: 1 }, RuNamesSkip { reason: "Пустое русское название".into(), count: 1 }]);
    assert_eq!(all.warnings, ["synthesis.esp — вывод Synthesis: если пересобрать Synthesis после переводов, эти названия станут русскими и без DSD"]);
    // Unticked case-insensitively; the warning goes with the plugin.
    let one = p(&["SYNTHESIS.ESP".into()], installed(), None);
    assert_eq!((one.entries, one.files, one.warnings.len()), (2, 1, 0));
    assert!(!one.plugins[1].included);
    // Blocked: no DSD, none ticked, a running MO2, nothing at all.
    assert_eq!(p(&[], RuNamesDsd::default(), None).blocked.as_deref(), Some("Нужен Dynamic String Distributor (Nexus 107676) — установите и включите его"));
    let none = p(&["hub patch.esp".into(), "Synthesis.esp".into()], installed(), None);
    assert_eq!(none.blocked.as_deref(), Some("Не выбрано ни одного плагина — отметьте хотя бы один"));
    assert_eq!(p(&[], installed(), Some("Сначала закройте Mod Organizer 2".into())).blocked.as_deref(), Some("Сначала закройте Mod Organizer 2"));
    let empty = dsd::plan(&PlanIn { dsd: installed(), ..PlanIn::default() });
    assert_eq!(empty.blocked.as_deref(), Some("Нечего возвращать — английских названий поверх русских нет"));
    // The mod is there but nothing is left to write: a clearing rebuild, not a block.
    let both = ["Hub Patch.esp".to_string(), "synthesis.esp".to_string()];
    let clear = dsd::plan(&PlanIn { regressions: &regs, records: &records, excluded: &both, dsd: installed(), exists: true, own_entries: 2, refusal: None });
    assert_eq!((clear.entries, clear.files, clear.blocked.clone()), (0, 0, None));
    assert_eq!(clear.warnings, [dsd::CLEARING]);
    let gone = dsd::plan(&PlanIn { dsd: installed(), exists: true, own_entries: 2, ..PlanIn::default() });
    assert_eq!((gone.blocked.clone(), gone.warnings.len()), (None, 1), "every regression gone: the old entries can be cleared");
    // Already empty: nothing to clear, the usual blocks.
    let empty_mod = dsd::plan(&PlanIn { regressions: &regs, records: &records, excluded: &both, dsd: installed(), exists: true, own_entries: 0, refusal: None });
    assert_eq!((empty_mod.blocked.as_deref(), empty_mod.warnings.len()), (Some(dsd::NONE_TICKED), 0));
    let refused = dsd::plan(&PlanIn { dsd: installed(), exists: true, own_entries: 2, refusal: Some("Сначала закройте Mod Organizer 2".into()), ..PlanIn::default() });
    assert_eq!(refused.blocked.as_deref(), Some("Сначала закройте Mod Organizer 2"));
    let no_dsd = dsd::plan(&PlanIn { exists: true, own_entries: 2, ..PlanIn::default() });
    assert_eq!((no_dsd.blocked.as_deref(), no_dsd.warnings.len()), (Some(dsd::NEED_DSD), 0));
    // The contract shape.
    let v = serde_json::to_value(&all).unwrap();
    for k in ["mod", "exists", "dsd", "plugins", "entries", "files", "skipped", "blocked", "warnings"] {
        assert!(v.get(k).is_some(), "{k} missing in {v}");
    }
    for k in ["plugin", "mod", "records", "byType", "examples", "toolOutput", "included"] {
        assert!(v["plugins"][0].get(k).is_some(), "{k} missing");
    }
    assert_eq!(v["dsd"], serde_json::json!({"installed": true, "mod": "String Tool", "version": "1.5.2"}));
    assert_eq!(dsd::event_title(1), "Русские названия: 1\u{A0}запись");
    assert_eq!(dsd::event_title(1234), "Русские названия: 1\u{A0}234\u{A0}записи");
    assert_eq!(dsd::clean_excluded(&[" A.esp".into(), "a.ESP".into(), "".into(), "B.esp".into()]), ["A.esp", "B.esp"]);
}

fn own_file(folder: &str, entries: &[dsd::OutEntry]) -> OwnFile {
    OwnFile { folder: folder.into(), entries: dsd::parse_file(&dsd::write_file(entries)) }
}

#[test]
fn the_state_counts_fixed_pending_extra_and_stale() {
    let records = vec![rec("Hub Patch.esp", "Base.esm", 0x10, "Кожаная броня"), rec("Hub Patch.esp", "Base.esm", 0x11, "Стальная броня"), rec("Other.esp", "Base.esm", 0x20, "Шлем")];
    let act: Vec<(String, bool)> = vec![("Base.esm".into(), false), ("Hub Patch.esp".into(), false), ("Other.esp".into(), false)];
    let state = |own: &OwnMod, excluded: &[String], regs: &mut Vec<RuRegression>| {
        dsd::names_state(regs, &StateIn { records: &records, active: &act, own, excluded, built_at: Some("2026-11-22T10:00:00+02:00".into()), dsd: installed() })
    };
    let fresh = || vec![reg("Hub Patch.esp", "Hub", 2, None), reg("Other.esp", "Other", 1, None)];
    // Before the first build: everything pending, nothing stale (no mod).
    let mut regs = fresh();
    let s = state(&OwnMod::default(), &[], &mut regs);
    assert_eq!((s.mod_name.clone(), s.entries, s.fixed, s.pending, s.extra, s.stale), (None, 0, 0, 3, 0, false));
    // Built for both plugins: everything fixed.
    let w = dsd::wanted(&records, &[]);
    let built = OwnMod { listed: true, enabled: true, files: w.files.values().map(|f| own_file(&f.folder, &f.entries)).collect() };
    let mut regs = fresh();
    let s = state(&built, &[], &mut regs);
    assert_eq!((s.mod_name.as_deref(), s.enabled, s.entries, s.fixed, s.pending, s.extra, s.stale), (Some(NAMES_MOD), true, 3, 3, 0, 0, false));
    assert_eq!(regs.iter().map(|g| (g.fixed, g.included)).collect::<Vec<_>>(), [(2, true), (1, true)]);
    assert_eq!(s.built_at.as_deref(), Some("2026-11-22T10:00:00+02:00"));
    // A new regression appears: pending → stale.
    let mut more = records.clone();
    more.push(rec("Hub Patch.esp", "Base.esm", 0x12, "Новая броня"));
    let mut regs = fresh();
    let s = dsd::names_state(&mut regs, &StateIn { records: &more, active: &act, own: &built, excluded: &[], built_at: None, dsd: installed() });
    assert_eq!((s.fixed, s.pending, s.extra, s.stale), (3, 1, 0, true));
    // The Russian name changed (another translation): the old entry is extra, the new one pending.
    let mut changed = records.clone();
    changed[0].russian = "Кожаный доспех".into();
    let mut regs = fresh();
    let s = dsd::names_state(&mut regs, &StateIn { records: &changed, active: &act, own: &built, excluded: &[], built_at: None, dsd: installed() });
    assert_eq!((s.fixed, s.pending, s.extra, s.stale), (2, 1, 1, true));
    // Unticked (as written by the owner): its entries are extra, it is not included.
    let mut regs = fresh();
    let s = state(&built, &["other.ESP".into()], &mut regs);
    assert_eq!((s.fixed, s.pending, s.extra, s.excluded.clone()), (2, 0, 1, vec!["other.ESP".to_string()]));
    assert_eq!(regs.iter().map(|g| (g.fixed, g.included)).collect::<Vec<_>>(), [(2, true), (0, false)]);
    // Disabled: its files bring nothing back.
    let off = OwnMod { enabled: false, ..built.clone() };
    let mut regs = fresh();
    let s = state(&off, &[], &mut regs);
    assert_eq!((s.enabled, s.entries, s.fixed, s.pending, s.stale), (false, 3, 0, 3, true));
    // A broken file of its own: rewritten by the next build.
    let mut broken = built.clone();
    broken.files.push(OwnFile { folder: "Third.esp".into(), entries: None });
    let mut regs = fresh();
    let s = state(&broken, &[], &mut regs);
    assert_eq!((s.fixed, s.extra, s.stale), (3, 1, true));
    // The contract shape.
    let v = serde_json::to_value(&s).unwrap();
    for k in ["mod", "enabled", "entries", "builtAt", "fixed", "pending", "extra", "stale", "excluded", "dsd"] {
        assert!(v.get(k).is_some(), "{k} missing in {v}");
    }
    let g = serde_json::to_value(&regs[0]).unwrap();
    assert_eq!((g["fixed"].as_u64(), g["included"].as_bool()), (Some(2), Some(true)));
    // An older report without the stage D fields reads with the defaults.
    let old: RuRegression = serde_json::from_value(serde_json::json!({"plugin": "a.esp", "mod": "A", "records": 1, "byType": [], "examples": [], "toolOutput": null})).unwrap();
    assert_eq!((old.fixed, old.included), (0, true));
}
