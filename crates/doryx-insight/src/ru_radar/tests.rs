//! «Русификатор-радар»: synthetic plugins (localized and not, compressed records, `XXXX`, UTF-8
//! and CP1251 text, a light flag, a streamed plugin above 32 MiB), strings tables, MCM files
//! (UTF-16 LE / BE, missing keys, English copies), an MCM Helper config, owners with a translation
//! mod and a tool copy, the final-name regressions, the cache form, the copy plan.

use std::collections::HashSet;
use std::sync::Arc;

use super::mcm::{self, RuMenuState};
use super::strings::{LocalTables, parse_table, write_table};
use super::text::{StrClass, TableKind, classify, cp1251, decode, text_class};
use super::walk::{SELF, WalkOptions, walk_bytes};
use super::*;
use crate::plugin_scan::fixture::{Rec, group, header, record, z};

fn rec(ty: &'static [u8; 4], form: u32, subs: Vec<(&'static [u8; 4], Vec<u8>)>) -> Vec<u8> {
    record(&Rec { ty, form, compressed: false, subs })
}

fn full(ty: &'static [u8; 4], form: u32, name: &str) -> Vec<u8> {
    rec(ty, form, vec![(b"FULL", z(name.as_bytes()))])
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

#[test]
fn strings_are_classified_as_the_research_did() {
    assert_eq!(classify("Железный меч"), Some(StrClass::Cyr));
    assert_eq!(classify("Iron Sword"), Some(StrClass::Lat));
    // ≥ 30 % of the letters: a Russian line with a kept English name stays Cyrillic.
    assert_eq!(classify("Меч «Рассвет» (Dawnbreaker)"), Some(StrClass::Cyr));
    assert_eq!(classify("Меч Dawnbreaker"), Some(StrClass::Lat), "3 of 14 letters");
    assert_eq!(classify("Dawnbreaker of the North: ок"), Some(StrClass::Lat));
    // One Cyrillic letter or one Latin letter decides nothing; numbers neither.
    assert_eq!(classify("Я"), None);
    assert_eq!(classify("x 1"), None);
    assert_eq!(classify("12 345"), None);
    // A CP1252 «é» is no Cyrillic letter once decoded as CP1251 needs ≥ 2 of them.
    assert_eq!(classify(&decode(b"Caf\xe9")), Some(StrClass::Lat));
    // CP1251 bytes decode to Cyrillic; valid UTF-8 stays UTF-8.
    assert_eq!(cp1251(b"\xcc\xe5\xf7 \xa8\xb8"), "Меч Ёё");
    assert_eq!(decode("Щит\0мусор".as_bytes()), "Щит");
    assert_eq!(decode(b"\xd9\xe8\xf2\0"), "Щит");
    // The bands of §3.2.
    assert_eq!(text_class(0, 0), RuTextClass::NoText);
    assert_eq!(text_class(9, 1), RuTextClass::Ru);
    assert_eq!(text_class(8, 2), RuTextClass::Mixed);
    assert_eq!(text_class(1, 9), RuTextClass::Mixed);
    assert_eq!(text_class(1, 10), RuTextClass::MostlyEn);
    assert_eq!(text_class(0, 5), RuTextClass::En);
    assert_eq!(text::count(1152, text::STRINGS), "1\u{a0}152\u{a0}строки");
    assert_eq!(text::count(21, text::STRINGS), "21\u{a0}строка");
    assert_eq!(text::count(11, text::STRINGS), "11\u{a0}строк");
    assert_eq!(text::type_label("WEAP"), "оружие");
    assert_eq!(text::type_label("ZZZZ"), "ZZZZ");
}

#[test]
fn a_plugin_walk_counts_visible_text_by_type() {
    // A light plugin with one master: weapons in UTF-8 Russian, a compressed armour in CP1251,
    // English dialogue, a quest log, a hidden faction name, a hair part, a skipped reference.
    let weap = [full(b"WEAP", 0x0100_0800, "Железный меч"), full(b"WEAP", 0x0000_1234, "Iron Sword")].concat();
    let armo = record(&Rec { ty: b"ARMO", form: 0x0100_0801, compressed: true, subs: vec![(b"FULL", z(b"\xc1\xf0\xee\xed\xff"))] });
    let info = rec(b"INFO", 0x0100_0802, vec![(b"NAM1", z(b"Hello there, traveller")), (b"RNAM", z(b"Ask about the war"))]);
    let qust = rec(b"QUST", 0x0100_0803, vec![(b"FULL", z(b"The Lost Ring")), (b"CNAM", z(b"I found the ring.")), (b"NNAM", z(b"Find the ring"))]);
    let fact = full(b"FACT", 0x0100_0804, "Hidden Faction");
    let hdpt = full(b"HDPT", 0x0100_0805, "Long Braid");
    let refr = full(b"REFR", 0x0100_0806, "Should Never Count");
    // `XXXX`: a book text above 64 KiB, and an NPC short name.
    let long = "Long book text. ".repeat(5000);
    let book = rec(b"BOOK", 0x0100_0807, vec![(b"XXXX", (long.len() as u32 + 1).to_le_bytes().to_vec()), (b"DESC", z(long.as_bytes())), (b"FULL", z(b"A Book"))]);
    let npc = rec(b"NPC_", 0x0100_0808, vec![(b"FULL", z("Лидия".as_bytes())), (b"SHRT", z("Лидия".as_bytes()))]);
    let d = plugin(
        0x200,
        &["Skyrim.esm"],
        &[
            group(b"WEAP", 0, &weap),
            group(b"ARMO", 0, &armo),
            group(b"DIAL", 0, &group(b"\0\0\0\0", 7, &info)),
            group(b"QUST", 0, &qust),
            group(b"FACT", 0, &fact),
            group(b"HDPT", 0, &hdpt),
            group(b"CELL", 0, &refr),
            group(b"BOOK", 0, &book),
            group(b"NPC_", 0, &npc),
        ],
    );
    let t = walk_bytes(&d, names());
    assert!(t.ok && t.complete && t.light && !t.localized, "{t:?}");
    assert_eq!(t.masters, ["Skyrim.esm"]);
    assert_eq!(t.records, 10);
    let of = |ty: &[u8; 4]| t.by_type.iter().find(|x| &x.ty == ty).map(|x| (x.cyr, x.lat));
    assert_eq!(of(b"WEAP"), Some((1, 1)));
    assert_eq!(of(b"ARMO"), Some((1, 0)), "CP1251 inside a compressed record");
    assert_eq!(of(b"INFO"), Some((0, 2)));
    assert_eq!(of(b"QUST"), Some((0, 3)));
    assert_eq!(of(b"FACT"), None, "hidden types are never read");
    assert_eq!(of(b"REFR"), None);
    assert_eq!(of(b"HDPT"), Some((0, 1)));
    assert_eq!(of(b"BOOK"), Some((0, 2)), "the XXXX-sized DESC and the FULL");
    assert_eq!(of(b"NPC_"), Some((2, 0)));
    assert_eq!(t.visible(), (4, 8));
    assert_eq!(t.chargen_latin(), 1);
    assert_eq!(t.class(), RuTextClass::Mixed);
    assert_eq!(t.examples.len(), 3);
    assert_eq!(t.examples[0].1, "Iron Sword");
    // Names: the override of Skyrim.esm keeps master 0; INFO and FACT have none.
    let n = |id: u32| t.names.iter().find(|r| r.id == id).cloned();
    assert_eq!(n(0x1234).map(|r| (r.master, r.code)), Some((0, 2)));
    assert_eq!(n(0x800).map(|r| (r.master, r.code, r.text.as_deref().map(str::to_string))), Some((SELF, 1, Some("Железный меч".into()))));
    assert!(n(0x802).is_none() && n(0x804).is_none() && n(0x806).is_none());
    assert_eq!(n(0x805).map(|r| r.code), Some(2), "character creation names are in the final pass");
    // Without names nothing is kept; damage keeps what was read.
    assert!(walk_bytes(&d, WalkOptions::default()).names.is_empty());
    let mut cut = d.clone();
    cut.truncate(d.len() - 5);
    let c = walk_bytes(&cut, WalkOptions::default());
    assert!(c.ok && !c.complete && c.visible().1 >= 7);
    assert!(!walk_bytes(b"TES3", WalkOptions::default()).ok);
    assert!(!walk_bytes(b"", WalkOptions::default()).ok);
}

#[test]
fn a_plugin_above_32_mib_is_streamed() {
    // A navmesh of 33 MiB (skipped by a seek, never read) before a weapon.
    let mut nav = b"NAVM".to_vec();
    let size = 33u32 << 20;
    nav.extend_from_slice(&size.to_le_bytes());
    nav.extend_from_slice(&[0u8; 16]);
    nav.resize(nav.len() + size as usize, 0xAB);
    let d = plugin(0, &[], &[group(b"NAVM", 0, &nav), group(b"WEAP", 0, &full(b"WEAP", 0x800, "Big Sword"))]);
    assert!(d.len() as u64 > crate::plugin_scan::MAX_PLUGIN_BYTES);
    let t = walk_bytes(&d, names());
    assert!(t.complete);
    assert_eq!((t.records, t.visible()), (2, (0, 1)));
    assert_eq!(t.class(), RuTextClass::En);
}

#[test]
fn strings_tables_and_a_localized_walk() {
    let s = write_table(TableKind::Strings, &[(1, "Железный меч"), (2, "Iron Shield"), (5, "Лидия")]);
    let dl = write_table(TableKind::DlStrings, &[(3, "Описание меча"), (4, "A shield.")]);
    let parsed = parse_table(&s, TableKind::Strings);
    assert_eq!(parsed.get(&1).map(|x| &**x), Some("Железный меч"));
    assert_eq!(parse_table(&dl, TableKind::DlStrings).get(&4).map(|x| &**x), Some("A shield."));
    // A damaged table gives what it can, a junk one nothing.
    assert!(parse_table(&s[..s.len() - 3], TableKind::Strings).len() >= 2);
    assert!(parse_table(b"\xff\xff\xff\xff", TableKind::Strings).is_empty());
    let tables = LocalTables { tables: [Some(parsed), Some(parse_table(&dl, TableKind::DlStrings)), None] };
    assert_eq!(tables.found(), 2);
    // FULL 5 lives in .strings; a FULL id that a tool put in .dlstrings is found there too.
    assert_eq!(tables.get(TableKind::Strings, 3), Some("Описание меча"));
    let id = |n: u32| n.to_le_bytes().to_vec();
    let weap = rec(b"WEAP", 0x0100_0800, vec![(b"FULL", id(1)), (b"DESC", id(3))]);
    let armo = rec(b"ARMO", 0x0100_0801, vec![(b"FULL", id(2)), (b"DESC", id(4))]);
    let npc = rec(b"NPC_", 0x0100_0802, vec![(b"FULL", id(5)), (b"SHRT", id(99))]);
    let zero = rec(b"MISC", 0x0100_0803, vec![(b"FULL", id(0))]);
    let d = plugin(0x81, &["Skyrim.esm"], &[group(b"WEAP", 0, &weap), group(b"ARMO", 0, &armo), group(b"NPC_", 0, &npc), group(b"MISC", 0, &zero)]);
    let t = walk_bytes(&d, WalkOptions { tables: Some(&tables), names: true });
    assert!(t.localized && t.master);
    assert_eq!((t.ids_used, t.ids_missing, t.missing_visible), (6, 1, 1));
    assert_eq!(t.visible(), (3, 2));
    assert_eq!(t.names.iter().filter(|r| r.code == 1).count(), 2);
    // Without tables every id is missing.
    let none = walk_bytes(&d, WalkOptions::default());
    assert_eq!((none.visible(), none.missing_visible), ((0, 0), 6));
}

#[test]
fn mcm_files_states_and_the_utf16_copy() {
    assert_eq!(mcm::menu_file("TrueHUD_ENGLISH.txt"), Some(("truehud".into(), "english".into())));
    assert_eq!(mcm::menu_file("Some_Mod_russian.TXT"), Some(("some_mod".into(), "russian".into())));
    assert_eq!(mcm::menu_file("translate_brazilianportuguese.txt"), None);
    assert_eq!(mcm::menu_file("notes.bak"), None);
    assert_eq!(mcm::base_as_written("TrueHUD_ENGLISH.txt"), "TrueHUD");
    let le = |s: &str| mcm::utf16le_bom(s);
    let be = |s: &str| {
        let mut v = vec![0xFE, 0xFF];
        for u in s.encode_utf16() {
            v.extend_from_slice(&u.to_be_bytes());
        }
        v
    };
    let en_text = "$Title\tTrue HUD\r\n$Enable\tEnable the widget\r\n$Size\tWidget size\r\n";
    let en = crate::mcm_helper::translations(&le(en_text));
    assert_eq!(en.len(), 3);
    // A real translation in UTF-16 BE that lacks one key.
    let ru = crate::mcm_helper::translations(&be("$Title\tTrue HUD\r\n$Enable\tВключить виджет\r\n"));
    let v = mcm::menu_verdict(Some(&ru), Some(&en), false);
    assert_eq!((v.state, v.keys_total, v.keys_missing), (RuMenuState::Mixed, 3, 1));
    let ru_full = crate::mcm_helper::translations(&le("$Title\tНастоящий HUD\r\n$Enable\tВключить\r\n$Size\tРазмер виджета\r\n"));
    let v = mcm::menu_verdict(Some(&ru_full), Some(&en), false);
    assert_eq!((v.state, v.keys_missing, v.untranslated), (RuMenuState::Ru, 0, 0));
    // A «Russian» file that is the English one.
    let copy = crate::mcm_helper::translations(&mcm::russian_copy(en_text.as_bytes()));
    let v = mcm::menu_verdict(Some(&copy), Some(&en), false);
    assert_eq!((v.state, v.untranslated), (RuMenuState::EnglishCopy, 3));
    // No Russian file: $keys; only French: other-only.
    let v = mcm::menu_verdict(None, Some(&en), true);
    assert_eq!((v.state, v.keys_total, v.untranslated), (RuMenuState::Missing, 3, 3));
    assert_eq!(mcm::menu_verdict(None, None, true).state, RuMenuState::OtherOnly);
    // The copy: UTF-16 LE with one BOM, the same text, from UTF-8, UTF-16 BE or UTF-16 LE input.
    for input in [en_text.as_bytes().to_vec(), be(en_text), le(en_text), [&[0xEF, 0xBB, 0xBF][..], en_text.as_bytes()].concat()] {
        let out = mcm::russian_copy(&input);
        assert_eq!(&out[..2], &[0xFF, 0xFE]);
        assert_eq!(mcm::decode_text(&out), en_text);
        assert_ne!(&out[2..4], &[0xFF, 0xFE], "one BOM only");
    }
}

#[test]
fn mcm_helper_configs_with_literal_text() {
    let literal: serde_json::Value = serde_json::from_str(
        r#"{"modName": "OMind", "displayName": "OMind Settings", "pages": [{"pageDisplayName": "Main", "content": [
            {"type": "toggle", "text": "Enable mind control", "help": "Turns it on"},
            {"type": "enum", "text": "Mode", "valueOptions": {"options": ["Fast", "Slow mode"]}},
            {"type": "header", "text": "$Header"}]}]}"#,
    )
    .unwrap();
    let t = mcm::config_text(&literal);
    assert_eq!((t.keys, t.lat, t.cyr), (1, 5, 0), "the top-level displayName is the mod's name");
    assert_eq!(t.class(), RuTextClass::En);
    assert_eq!(t.examples.len(), 3);
    assert!(t.examples.iter().any(|e| e == "Enable mind control") && t.examples.iter().any(|e| e == "Turns it on"), "{:?}", t.examples);
    let keys: serde_json::Value = serde_json::from_str(r#"{"displayName": "X", "pages": [{"content": [{"text": "$A"}, {"text": "$B", "help": "$C"}]}]}"#).unwrap();
    let k = mcm::config_text(&keys);
    assert_eq!((k.keys, k.lat, k.cyr), (3, 0, 0));
}

fn origin(label: &str, id: Option<u32>) -> OriginInfo {
    OriginInfo { label: label.into(), mod_id: id, has_meta: id.is_some(), nexus: id.map(|i| RuNexus { mod_id: 1000 + i64::from(i), version: None, file_id: None }), hidden: false }
}

fn copy(origin: u32, d: &[u8]) -> PluginCopy {
    PluginCopy { origin, text: Arc::new(walk_bytes(d, names())) }
}

fn menu_file_in(lang: &str, origins: Vec<u32>, text: Option<&str>) -> MenuFileIn {
    MenuFileIn {
        lang: lang.into(),
        source: FileSource::Loose,
        origins,
        map: text.map(|t| Arc::new(crate::mcm_helper::translations(&mcm::utf16le_bom(t)))),
        below_copy: None,
    }
}

#[test]
fn owners_translations_tool_copies_menus_and_statuses() {
    // Origins: 0 Data, 1 «Mod EN» (English plugin + its menu), 2 «Mod EN - RU» (the translated
    // plugin, its Russian menu), 3 «Patch Hub» (a Russian patch), 4 «ESLifier_Output» (an English
    // copy of the patch), 5 «Tiny» (one English string), 6 «Menu Only» (a menu without Russian),
    // 7 «Hair Pack» (hair names only), 8 «Own Fix» (no meta.ini), 9 the copy mod, 10 «Helper Mod»
    // (an MCM Helper config with English literals), 11 Overwrite.
    let mut origins = vec![
        origin("Файлы игры (Data)", None),
        origin("Mod EN", Some(1)),
        origin("Mod EN - RU", Some(2)),
        origin("Patch Hub", Some(3)),
        origin("ESLifier_Output", Some(4)),
        origin("Tiny", Some(5)),
        origin("Menu Only", Some(6)),
        origin("Hair Pack", Some(7)),
        origin("Own Fix", Some(8)),
        origin(COPY_MOD, Some(9)),
        origin("Helper Mod", Some(10)),
        origin("Overwrite", None),
    ];
    origins[8].has_meta = false;
    origins[8].nexus = None;
    let en_plugin = plugin(0x200, &["Skyrim.esm"], &[group(b"WEAP", 0, &[full(b"WEAP", 0x0100_0800, "Iron Sword"), full(b"WEAP", 0x0100_0801, "Steel Sword"), full(b"WEAP", 0x0100_0802, "Old Bow"), full(b"WEAP", 0x0100_0803, "Glass Dagger")].concat())]);
    let ru_plugin = plugin(0x200, &["Skyrim.esm"], &[group(b"WEAP", 0, &[full(b"WEAP", 0x0100_0800, "Железный меч"), full(b"WEAP", 0x0100_0801, "Стальной меч"), full(b"WEAP", 0x0100_0802, "Старый лук"), full(b"WEAP", 0x0100_0803, "Стеклянный кинжал")].concat())]);
    let patch_ru = plugin(0x200, &["Skyrim.esm"], &[group(b"CELL", 0, &full(b"CELL", 0x0000_1000, "Драконий Предел"))]);
    let patch_en = plugin(0x200, &["Skyrim.esm"], &[group(b"CELL", 0, &full(b"CELL", 0x0000_1000, "Dragonsreach"))]);
    let tiny = plugin(0x200, &["Skyrim.esm"], &[group(b"MISC", 0, &full(b"MISC", 0x0100_0900, "Key Ring"))]);
    let hair = plugin(0x200, &["Skyrim.esm"], &[group(b"HDPT", 0, &full(b"HDPT", 0x0100_0900, "Braid"))]);
    let own = plugin(0x200, &["Skyrim.esm"], &[group(b"MISC", 0, &full(b"MISC", 0x0100_0900, "Ящик"))]);
    let base = plugin(0x1, &[], &[group(b"WEAP", 0, &full(b"WEAP", 0x1234, "Меч"))]);
    let plugins = vec![
        PluginIn { name: "Skyrim.esm".into(), light: false, copies: vec![copy(0, &base)], strings: None },
        PluginIn { name: "ModEN.esp".into(), light: true, copies: vec![copy(1, &en_plugin), copy(2, &ru_plugin)], strings: None },
        PluginIn { name: "Patch.esp".into(), light: true, copies: vec![copy(3, &patch_ru), copy(4, &patch_en)], strings: None },
        PluginIn { name: "Tiny.esp".into(), light: true, copies: vec![copy(5, &tiny)], strings: None },
        PluginIn { name: "Hair.esp".into(), light: true, copies: vec![copy(7, &hair)], strings: None },
        PluginIn { name: "Own.esp".into(), light: true, copies: vec![copy(8, &own)], strings: None },
    ];
    let en_menu = "$A\tFirst option\r\n$B\tSecond option\r\n";
    let menus = vec![
        MenuIn { base: "moden".into(), files: vec![menu_file_in("english", vec![1], Some(en_menu)), menu_file_in("russian", vec![2], Some("$A\tПервый вариант\r\n$B\tВторой вариант\r\n"))] },
        MenuIn { base: "menuonly".into(), files: vec![menu_file_in("english", vec![6], Some(en_menu))] },
        MenuIn { base: "copied".into(), files: vec![menu_file_in("english", vec![6], Some(en_menu)), menu_file_in("russian", vec![9], Some(en_menu))] },
        MenuIn { base: "noplugin".into(), files: vec![menu_file_in("english", vec![6], Some(en_menu))] },
    ];
    let configs = vec![ConfigIn {
        name: "HelperMod".into(),
        source: FileSource::Loose,
        origins: vec![10],
        text: mcm::ConfigText { keys: 0, lat: 7, cyr: 0, examples: vec!["Enable".into()] },
    }];
    let input = RadarInput {
        profile: "Default".into(),
        language: "RUSSIAN".into(),
        origins,
        plugins,
        menus,
        configs,
        active_stems: stems(["Skyrim.esm", "ModEN.esp", "Patch.esp", "Tiny.esp", "Hair.esp", "Own.esp", "MenuOnly.esp", "Copied.esp"]),
        copy_mod: Some(COPY_MOD.into()),
        slots_full: 1,
        regressions: Vec::new(),
        scanned_at: Some("2026-11-21T10:00:00+03:00".into()),
    };
    let r = assemble(&input);
    assert_eq!(r.notice, None);
    let row = |name: &str| r.mods.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("no row {name}: {:?}", r.mods.iter().map(|m| &m.name).collect::<Vec<_>>()));
    // The translation counts for the original; it is no row of its own.
    let m = row("Mod EN");
    assert_eq!((m.status, m.weight, m.minor), (RuStatus::Ru, 0, false));
    assert_eq!(m.translated_by, ["Mod EN - RU"]);
    assert_eq!(m.plugins[0].winner_mod, "Mod EN - RU");
    assert_eq!(m.menus[0].provider, "Mod EN - RU");
    assert!(!r.mods.iter().any(|m| m.name == "Mod EN - RU" || m.name == "ESLifier_Output" || m.name == COPY_MOD));
    // A Russian original hidden by an English tool copy.
    let p = row("Patch Hub");
    assert_eq!(p.status, RuStatus::None);
    assert_eq!(p.plugins[0].hidden_russian_in.as_deref(), Some("Patch Hub"));
    assert!(p.reasons[0].starts_with("Перевод скрыт копией из «ESLifier_Output»"), "{:?}", p.reasons);
    assert!(p.translated_by.is_empty());
    // One English string: «мелочь».
    let t = row("Tiny");
    assert_eq!((t.status, t.weight, t.minor), (RuStatus::None, 1, true));
    assert_eq!(t.reasons, ["Плагин на английском: 1\u{a0}строка (предметы 1)"]);
    // Menus: $keys, a DXMod copy, one SKSE does not load (listed, not judged).
    let mo = row("Menu Only");
    assert_eq!(mo.status, RuStatus::None);
    assert_eq!(mo.menus.len(), 3);
    let st = |b: &str| mo.menus.iter().find(|m| m.base == b).map(|m| (m.state, m.dxmod_copy, m.plugin_match)).unwrap();
    assert_eq!(st("menuonly"), (RuMenuState::Missing, false, true));
    assert_eq!(st("copied"), (RuMenuState::EnglishCopy, true, true));
    assert_eq!(st("noplugin"), (RuMenuState::Missing, false, false));
    assert_eq!(mo.weight, 4, "two judged menus of two entries each");
    assert!(mo.reasons.iter().any(|x| x == "Меню MCM «menuonly» без русского файла — будут видны $ключи"), "{:?}", mo.reasons);
    assert!(mo.reasons.iter().any(|x| x == "Меню MCM «noplugin»: загрузка не проверена (нет плагина с таким именем)"));
    assert_eq!((r.menus_dollar_keys, r.menus_english), (1, 1));
    // Hair names only: nothing to translate, reported apart.
    let h = row("Hair Pack");
    assert_eq!((h.status, h.plugins[0].chargen_latin), (RuStatus::Nothing, 1));
    assert!(h.reasons[0].starts_with("Названия причёсок"));
    // The build's own fix: no meta.ini.
    let o = row("Own Fix");
    assert!(o.own_patch && o.nexus.is_none() && o.status == RuStatus::Ru);
    // MCM Helper with English literals.
    let hm = row("Helper Mod");
    assert_eq!((hm.status, hm.weight, hm.menus[0].kind, hm.menus[0].state), (RuStatus::None, 7, MenuKind::McmHelper, RuMenuState::EnglishCopy));
    // Data / Overwrite are never rows; counts; rows by weight.
    assert!(!r.mods.iter().any(|m| m.name.contains("Data")));
    assert_eq!(r.counts, RuCounts { ru: 2, partial: 0, none: 4, nothing: 1, minor: 2 });
    assert_eq!(r.mods[0].name, "Helper Mod");
    // Hidden rows leave the counts.
    let mut r2 = r.clone();
    r2.apply_hidden(&["tiny".to_string()].into_iter().collect());
    assert!(r2.mods.iter().find(|m| m.name == "Tiny").unwrap().hidden);
    assert_eq!((r2.counts.none, r2.counts.minor), (3, 1));
    // The contract shape.
    let v = serde_json::to_value(&r).unwrap();
    for k in ["profile", "language", "notice", "scannedAt", "scanning", "progress", "counts", "mods", "regressions", "menusDollarKeys", "menusEnglish", "slots", "copyMod"] {
        assert!(v.get(k).is_some(), "{k} missing");
    }
    assert_eq!(v["slots"], serde_json::json!({"full": 1, "maxFull": 254}));
    let tiny = v["mods"].as_array().unwrap().iter().find(|m| m["name"] == "Tiny").unwrap();
    for k in ["modId", "name", "status", "weight", "minor", "plugins", "menus", "translatedBy", "ownPatch", "nexus", "reasons", "hidden"] {
        assert!(tiny.get(k).is_some(), "{k} missing");
    }
    assert_eq!(tiny["status"], "none");
    assert_eq!(tiny["nexus"], serde_json::json!({"modId": 1005, "version": null, "fileId": null}));
    let p0 = &tiny["plugins"][0];
    for k in ["name", "localized", "light", "text", "cyrillic", "latin", "chargenLatin", "byType", "examples", "strings", "stringsIn", "winnerMod", "hiddenRussianIn"] {
        assert!(p0.get(k).is_some(), "{k} missing");
    }
    assert_eq!(p0["byType"][0], serde_json::json!({"type": "MISC", "label": "предметы", "latin": 1, "cyrillic": 0}));
    let menu = &v["mods"].as_array().unwrap().iter().find(|m| m["name"] == "Menu Only").unwrap()["menus"][0];
    for k in ["base", "state", "source", "provider", "keysTotal", "keysMissing", "pluginMatch", "kind", "dxmodCopy"] {
        assert!(menu.get(k).is_some(), "{k} missing");
    }
    assert_eq!(serde_json::to_value(RuMenuState::EnglishCopy).unwrap(), "english-copy");
    assert_eq!(serde_json::to_value(RuTextClass::MostlyEn).unwrap(), "mostly-en");
    assert_eq!(serde_json::to_value(MenuKind::McmHelper).unwrap(), "mcm-helper");
    // Stage B fields: empty until the app fills them.
    assert_eq!((&v["search"], &v["nexusConnected"]), (&serde_json::Value::Null, &serde_json::json!(false)));
    assert_eq!(tiny["search"], serde_json::Value::Null);
}

#[test]
fn stage_b_types_have_the_contract_shape() {
    let c = RuCandidate {
        nexus_mod_id: 2001,
        title: "Base Mod RU".into(),
        author: "Translator".into(),
        version: Some("1".into()),
        updated_at: Some("2026-08-28T10:00:00.000Z".into()),
        adult: false,
        url: "https://www.nexusmods.com/skyrimspecialedition/mods/2001".into(),
        confidence: RuConfidence::Translation,
        why: vec!["название как у оригинала".into()],
        requires_original: true,
        for_version: Some("2.5.0".into()),
        version_match: RuVersionMatch::Same,
        installed_as: Some("Base Mod - RU".into()),
        enabled: true,
        files: Some(vec![RuCandidateFile {
            file_id: 7,
            name: "Main".into(),
            version: None,
            category: RuFileCategory::Misc,
            uploaded_at: None,
            size_bytes: Some(6096),
            description: String::new(),
        }]),
        downloads: Some(10),
    };
    let r = RuSearchResult {
        state: RuSearchState::NotOriginal,
        checked_at: "2026-11-21T10:00:00.000Z".into(),
        original: Some(RuOriginalPage { title: "Base Mod".into(), version: None, adult: true }),
        candidates: vec![c],
        note: None,
    };
    let v = serde_json::to_value(&r).unwrap();
    for k in ["state", "checkedAt", "original", "candidates", "note"] {
        assert!(v.get(k).is_some(), "{k} missing");
    }
    assert_eq!(v["state"], "not-original");
    let c = &v["candidates"][0];
    for k in [
        "nexusModId", "title", "author", "version", "updatedAt", "adult", "url", "confidence", "why", "requiresOriginal", "forVersion",
        "versionMatch", "installedAs", "enabled", "files", "downloads",
    ] {
        assert!(c.get(k).is_some(), "{k} missing");
    }
    assert_eq!((c["confidence"].as_str(), c["versionMatch"].as_str()), (Some("translation"), Some("same")));
    let f = &c["files"][0];
    for k in ["fileId", "name", "version", "category", "uploadedAt", "sizeBytes", "description"] {
        assert!(f.get(k).is_some(), "{k} missing");
    }
    assert_eq!(f["category"], "misc");
    let st = serde_json::to_value(RuSearchStatus { running: true, done: 1, total: 2, requests: 3, notice: None }).unwrap();
    assert_eq!(st, serde_json::json!({"running": true, "done": 1, "total": 2, "requests": 3, "notice": null}));
    assert_eq!(serde_json::from_value::<RuSearchResult>(v).unwrap(), r);
}

#[test]
fn localized_plugins_by_their_russian_tables() {
    let id = |n: u32| n.to_le_bytes().to_vec();
    let d = plugin(0x80, &["Skyrim.esm"], &[group(b"WEAP", 0, &rec(b"WEAP", 0x0100_0800, vec![(b"FULL", id(1))]))]);
    let en = LocalTables { tables: [Some(parse_table(&write_table(TableKind::Strings, &[(1, "Bound Blade")]), TableKind::Strings)), Some(Default::default()), Some(Default::default())] };
    let origins = vec![origin("Kidnapped", Some(1))];
    let mk = |tables: Option<&LocalTables>, found: u8| PluginIn {
        name: "Kidnapped.esp".into(),
        light: false,
        copies: vec![PluginCopy { origin: 0, text: Arc::new(walk_bytes(&d, WalkOptions { tables, names: false })) }],
        strings: Some(StringsFound { found, source: Some(FileSource::Bsa) }),
    };
    let v = plugin_verdict(&mk(Some(&en), 3), &origins);
    assert_eq!((v.text, v.strings, v.strings_in), (RuTextClass::En, Some(RuStrings::English), Some(FileSource::Bsa)));
    let v = plugin_verdict(&mk(None, 0), &origins);
    assert_eq!((v.text, v.latin, v.strings), (RuTextClass::En, 1, Some(RuStrings::Missing)));
    let ru = LocalTables { tables: [Some(parse_table(&write_table(TableKind::Strings, &[(1, "Призрачный клинок")]), TableKind::Strings)), None, None] };
    let v = plugin_verdict(&mk(Some(&ru), 1), &origins);
    assert_eq!((v.text, v.strings), (RuTextClass::Ru, Some(RuStrings::Partial)));
    let input = RadarInput { language: "RUSSIAN".into(), origins: origins.clone(), plugins: vec![mk(Some(&en), 3)], ..RadarInput::default() };
    let r = assemble(&input);
    assert_eq!(r.mods[0].reasons, ["Русские строки есть, но в них английский текст"]);
    // A game that is not Russian.
    let r = assemble(&RadarInput { language: "ENGLISH".into(), ..RadarInput::default() });
    assert_eq!(r.notice.as_deref(), Some("Игра не на русском (sLanguage=ENGLISH)"));
}

#[test]
fn final_names_bring_english_back_over_russian() {
    // Skyrim.esm (English) < Translation.esp (Russian names) < LuxPatch.esp (English again for one
    // cell, a new English cell of its own) < Synthesis.esp (English over one Russian weapon).
    let base = plugin(0x1, &[], &[group(b"CELL", 0, &[full(b"CELL", 0x1000, "Dragonsreach"), full(b"CELL", 0x1001, "Jorrvaskr")].concat()), group(b"WEAP", 0, &full(b"WEAP", 0x2000, "Iron Sword"))]);
    let tr = plugin(0, &["Skyrim.esm"], &[group(b"CELL", 0, &[full(b"CELL", 0x1000, "Драконий Предел"), full(b"CELL", 0x1001, "Йоррваскр")].concat()), group(b"WEAP", 0, &full(b"WEAP", 0x2000, "Железный меч"))]);
    let lux = plugin(0, &["Skyrim.esm", "Translation.esp"], &[group(b"CELL", 0, &[full(b"CELL", 0x1000, "Dragonsreach"), full(b"CELL", 0x0200_0800, "Lux Cave")].concat())]);
    let syn = plugin(0, &["Skyrim.esm"], &[group(b"WEAP", 0, &full(b"WEAP", 0x2000, "Iron Sword"))]);
    let texts = [walk_bytes(&base, names()), walk_bytes(&tr, names()), walk_bytes(&lux, names()), walk_bytes(&syn, names())];
    let ns = ["Skyrim.esm", "Translation.esp", "LuxPatch.esp", "Synthesis.esp"];
    let mods = ["Файлы игры (Data)", "Translation RU", "Lux (patch hub)", "Synthesis_Output"];
    let named: Vec<names::NamedPlugin<'_>> = texts
        .iter()
        .enumerate()
        .map(|(i, t)| names::NamedPlugin { name: ns[i], light: false, masters: &t.masters, names: &t.names, winner_mod: mods[i] })
        .collect();
    let (regs, stats) = names::regressions(&named);
    assert_eq!(stats, names::FinalStats { records: 4, cyrillic: 1, latin: 3, no_name: 0, regressions: 2, ..names::FinalStats::default() });
    assert_eq!(regs.len(), 2);
    assert_eq!((regs[0].plugin.as_str(), regs[0].records, regs[0].tool_output.as_deref()), ("LuxPatch.esp", 1, None));
    assert_eq!(regs[0].examples[0], RuRegressionExample { english: "Dragonsreach".into(), russian: "Драконий Предел".into(), russian_from: "Translation.esp".into() });
    assert_eq!(regs[0].by_type[0], RuRegressionType { ty: "CELL".into(), label: "места".into(), count: 1 });
    assert_eq!((regs[1].plugin.as_str(), regs[1].tool_output.as_deref()), ("Synthesis.esp", Some("synthesis")));
    let v = serde_json::to_value(&regs[1]).unwrap();
    assert_eq!(v["mod"], "Synthesis_Output");
    assert_eq!(v["examples"][0]["russianFrom"], "Translation.esp");
    assert_eq!(names::tool_output("dyndolod.esp", "DynDOLOD Output"), Some("dyndolod"));
    assert_eq!(names::tool_output("x.esp", "ESLifier_Output"), Some("eslifier"));
}

#[test]
fn the_cache_form_round_trips_and_refuses_damage() {
    let d = plugin(0x200, &["Skyrim.esm"], &[group(b"WEAP", 0, &[full(b"WEAP", 0x0100_0800, "Железный меч"), full(b"WEAP", 0x0000_1234, "Iron Sword")].concat())]);
    let t = walk_bytes(&d, names());
    let k1 = cache::CacheKey { path: r"d:\mods\a\x.esp".into(), size: 10, mtime_ms: 20, stamp: 0 };
    let k2 = cache::CacheKey { path: r"d:\mods\b\y.esp".into(), size: 11, mtime_ms: -1, stamp: 7 };
    let empty = PluginText::default();
    let data = cache::encode([(&k1, &t), (&k2, &empty)]);
    let back = cache::decode(&data);
    assert_eq!(back, vec![(k1.clone(), t.clone()), (k2, empty)]);
    // A cut file keeps the entries before the cut; another version or junk reads empty.
    assert_eq!(cache::decode(&data[..data.len() - 3]), vec![(k1, t)]);
    let mut other = data.clone();
    other[4] = 99;
    assert!(cache::decode(&other).is_empty());
    assert!(cache::decode(b"junk").is_empty());
}

#[test]
fn the_copy_plan_takes_only_menus_with_keys_on_screen() {
    let v = |state| Some(MenuVerdict { state, keys_total: 10, keys_missing: 10, untranslated: 10 });
    let src = |base: &str, en: Option<&str>, verdict, plugin_match| CopySource {
        base: base.into(),
        english_name: en.map(str::to_string),
        from: format!("Interface\\Translations\\{}", en.unwrap_or("-")),
        from_mod: "Mod".into(),
        keys: 10,
        verdict,
        plugin_match,
        unreadable: None,
        copy_conflict: false,
    };
    let sources = vec![
        src("truehud", Some("TrueHUD_ENGLISH.txt"), v(RuMenuState::Missing), true),
        src("done", Some("Done_ENGLISH.txt"), v(RuMenuState::Ru), true),
        src("copy", Some("Copy_english.txt"), v(RuMenuState::EnglishCopy), true),
        src("free", Some("Free_ENGLISH.txt"), v(RuMenuState::Missing), false),
        src("french", None, v(RuMenuState::OtherOnly), true),
        CopySource { copy_conflict: true, ..src("edited", Some("Edited_ENGLISH.txt"), v(RuMenuState::Missing), true) },
    ];
    let bases: Vec<String> = ["TrueHUD", "truehud", "done", "copy", "free", "french", "nothing", "edited"].iter().map(|s| s.to_string()).collect();
    let p = copy_plan(&sources, &bases, false);
    assert_eq!(p.mod_name, COPY_MOD);
    assert_eq!(p.items.len(), 1);
    assert_eq!(p.items[0].to, r"Interface\Translations\TrueHUD_RUSSIAN.txt");
    let reasons: Vec<(&str, &str)> = p.skipped.iter().map(|s| (s.base.as_str(), s.reason.as_str())).collect();
    assert_eq!(
        reasons,
        [
            ("done", "русский файл уже есть"),
            ("copy", "русский файл уже есть (копия английского)"),
            ("free", "SKSE не загрузит этот файл: нет плагина с таким именем"),
            ("french", "нет английского файла"),
            ("nothing", "в сборке нет такого меню MCM"),
            ("edited", HAND_EDITED),
        ]
    );
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["mod"], COPY_MOD);
    assert!(v["items"][0].get("fromMod").is_some() && v.get("blocked").is_some() && v.get("exists").is_some());
    let s: HashSet<String> = stems(["A.esp", "B.ESM", "noext"]);
    assert_eq!(s, ["a".to_string(), "b".to_string()].into_iter().collect());
}

#[test]
fn an_english_copy_is_no_translation_and_config_keys_make_a_mixed_menu() {
    let origins = vec![origin("Trade", Some(1)), origin("Trade - Settings Loader", Some(2)), origin("Helper", Some(3))];
    let en = "$A\tBuy\r\n$B\tSell\r\n$C\tPrice\r\n";
    let menus = vec![
        // The loader ships the English text under the Russian name: an English copy, no translation.
        MenuIn { base: "trade".into(), files: vec![menu_file_in("english", vec![0], Some(en)), menu_file_in("russian", vec![1], Some(en))] },
        // A real translation lacking one key.
        MenuIn { base: "helper".into(), files: vec![menu_file_in("english", vec![2], Some(en)), menu_file_in("russian", vec![1], Some("$A\tКупить\r\n$B\tПродать\r\n"))] },
    ];
    let configs = vec![ConfigIn { name: "Helper".into(), source: FileSource::Loose, origins: vec![2], text: mcm::ConfigText { keys: 120, lat: 5, cyr: 0, examples: Vec::new() } }];
    let input = RadarInput {
        language: "RUSSIAN".into(),
        origins,
        menus,
        configs,
        active_stems: stems(["Trade.esp", "Helper.esp"]),
        ..RadarInput::default()
    };
    let r = assemble(&input);
    let t = r.mods.iter().find(|m| m.name == "Trade").unwrap();
    assert!(t.translated_by.is_empty(), "{:?}", t.translated_by);
    assert_eq!((t.status, t.menus[0].state), (RuStatus::None, RuMenuState::EnglishCopy));
    assert_eq!(t.reasons, ["Русский файл MCM — копия английского"]);
    let h = r.mods.iter().find(|m| m.name == "Helper").unwrap();
    assert_eq!(h.translated_by, ["Trade - Settings Loader"]);
    let cfg = h.menus.iter().find(|m| m.kind == MenuKind::McmHelper).unwrap();
    assert_eq!(cfg.state, RuMenuState::Mixed);
    assert_eq!(h.status, RuStatus::Partial);
    assert!(h.reasons.iter().any(|x| x == "В русском файле MCM «helper» нет 1\u{a0}ключа — он будет виден как $ключ"), "{:?}", h.reasons);
    assert!(h.reasons.iter().any(|x| x == "Меню MCM Helper «helper»: английский текст прямо в config.json (5\u{a0}строк)"), "{:?}", h.reasons);
    assert_eq!(h.weight, 1 + 5);
}

#[test]
fn reasons_group_hidden_copies_and_name_partial_plugins() {
    let origins = vec![origin("Deadly", Some(1)), origin("Deadly Patches", Some(2))];
    let ru = plugin(0x200, &["Skyrim.esm"], &[group(b"LCTN", 0, &full(b"LCTN", 0x0100_0800, "Мёртвые земли"))]);
    let en = plugin(0x200, &["Skyrim.esm"], &[group(b"LCTN", 0, &full(b"LCTN", 0x0100_0800, "Deadlands"))]);
    let mixed = plugin(0, &["Skyrim.esm"], &[group(b"SPEL", 0, &[full(b"SPEL", 0x0100_0800, "Огненный шар"), full(b"SPEL", 0x0100_0801, "Storm Call"), full(b"SPEL", 0x0100_0802, "Ледяная стрела")].concat())]);
    let plugins = vec![
        PluginIn { name: "Deadly.esp".into(), light: false, copies: vec![copy(0, &mixed)], strings: None },
        PluginIn { name: "A.esp".into(), light: true, copies: vec![copy(0, &ru), copy(1, &en)], strings: None },
        PluginIn { name: "B.esp".into(), light: true, copies: vec![copy(0, &ru), copy(1, &en)], strings: None },
    ];
    let r = assemble(&RadarInput { language: "RUSSIAN".into(), origins, plugins, ..RadarInput::default() });
    let d = &r.mods[0];
    assert_eq!(d.status, RuStatus::Partial);
    assert_eq!(
        d.reasons,
        [
            "Перевод скрыт копией из «Deadly Patches»: 2\u{a0}плагина (русские копии — в «Deadly»)",
            "Плагин «Deadly.esp» переведён частично: на английском 1\u{a0}строка из 3 (заклинания 1)",
            "Плагин «A.esp» на английском: 1\u{a0}строка (локации 1)",
            "Плагин «B.esp» на английском: 1\u{a0}строка (локации 1)",
        ]
    );
}

#[test]
fn a_translation_in_an_archive_under_the_dxmod_copy_is_reported_hidden() {
    // 0 «Mod» (the English menu), 1 «Mod RU» (a Russian `_RUSSIAN.txt` inside its BSA), 2 the copy
    // mod (loose: it wins over any archive).
    let origins = vec![origin("Mod", Some(1)), origin("Mod RU", Some(2)), origin(COPY_MOD, Some(3))];
    let en = "$A\tFirst\r\n$B\tSecond\r\n";
    let ru = "$A\tПервый\r\n$B\tВторой\r\n";
    let map = |t: &str| Arc::new(crate::mcm_helper::translations(&mcm::utf16le_bom(t)));
    let mut russian = menu_file_in("russian", vec![1, 2], Some(en));
    russian.below_copy = Some(BelowCopy { origin: 1, source: FileSource::Bsa, map: map(ru) });
    let input = RadarInput {
        language: "RUSSIAN".into(),
        origins: origins.clone(),
        menus: vec![MenuIn { base: "mod".into(), files: vec![menu_file_in("english", vec![0], Some(en)), russian.clone()] }],
        active_stems: stems(["Mod.esp"]),
        copy_mod: Some(COPY_MOD.into()),
        ..RadarInput::default()
    };
    let r = assemble(&input);
    let m = &r.mods[0];
    // The game shows the copy: the state stays; the row is no «нет русского», its weight is 0.
    assert_eq!((m.menus[0].state, m.menus[0].dxmod_copy), (RuMenuState::EnglishCopy, true));
    assert_eq!((m.status, m.weight), (RuStatus::Partial, 0));
    assert_eq!(m.translated_by, ["Mod RU"]);
    assert_eq!(m.reasons, ["Перевод меню «mod» из «Mod RU» (в архиве) скрыт копией DXMod — уберите копию"]);
    assert_eq!(r.menus_english, 1);
    // An English file under the copy hides nothing.
    let mut english_below = russian;
    english_below.below_copy = Some(BelowCopy { origin: 1, source: FileSource::Bsa, map: map(en) });
    let r = assemble(&RadarInput {
        menus: vec![MenuIn { base: "mod".into(), files: vec![menu_file_in("english", vec![0], Some(en)), english_below]}],
        ..input
    });
    assert_eq!((r.mods[0].status, r.mods[0].weight), (RuStatus::None, 2));
    assert_eq!(r.mods[0].reasons, ["Меню MCM: английский текст из копии DXMod (вместо $ключей)"]);
}
