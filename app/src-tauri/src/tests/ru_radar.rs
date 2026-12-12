//! «Русификатор-радар», stage A on a synthetic build: owners with a translation mod and an
//! ESLifier copy, a localized plugin whose Russian strings and English MCM file live in a BSA, a
//! regression brought by the tool copy, the language gate, «Не показывать», the MCM copies (plan,
//! make, the rescan, refusals, remove, the last one moving the mod to `dxmod\replaced`), the walk
//! cache; plus an ignored read-only run on the owner's build.

use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use doryx_insight::bsa::{TestEntry, write_test_bsa};
use doryx_insight::plugin_scan::fixture::{Rec, group, header, record, z};
use doryx_insight::ru_radar::strings::write_table;
use doryx_insight::ru_radar::text::TableKind;
use doryx_insight::ru_radar::{COPY_MOD, FileSource, HAND_EDITED, MenuKind, RuMenuState, RuRadarReport, RuStatus, RuStrings, RuTextClass, mcm};

use super::*;
use crate::api::{TimelineEventKind, TimelineQuery};
use crate::ru_radar::EV_RU_RADAR;
use crate::ru_radar::collect::{self, Hidden, ScanJob, WalkCache};
use crate::ru_radar::write::ARCHIVE_NOTE;
use crate::state::ModIds;

fn full(ty: &'static [u8; 4], form: u32, name: &str) -> Vec<u8> {
    record(&Rec { ty, form, compressed: false, subs: vec![(b"FULL", z(name.as_bytes()))] })
}

fn plugin(flags: u32, masters: &[&str], groups: &[Vec<u8>]) -> Vec<u8> {
    let mut d = header(flags, 1.71, masters);
    for g in groups {
        d.extend_from_slice(g);
    }
    d
}

/// BaseMod.esm: four English weapons (one record compressed).
fn base_en() -> Vec<u8> {
    let weap = [
        full(b"WEAP", 0x0100_0800, "Iron Sword"),
        full(b"WEAP", 0x0100_0801, "Steel Sword"),
        record(&Rec { ty: b"WEAP", form: 0x0100_0802, compressed: true, subs: vec![(b"FULL", z(b"Old Bow"))] }),
        full(b"WEAP", 0x0100_0803, "Glass Dagger"),
    ]
    .concat();
    plugin(0x1, &["Skyrim.esm"], &[group(b"WEAP", 0, &weap)])
}

/// The same plugin translated (UTF-8).
fn base_ru() -> Vec<u8> {
    let weap = [
        full(b"WEAP", 0x0100_0800, "Железный меч"),
        full(b"WEAP", 0x0100_0801, "Стальной меч"),
        full(b"WEAP", 0x0100_0802, "Старый лук"),
        full(b"WEAP", 0x0100_0803, "Стеклянный кинжал"),
    ]
    .concat();
    plugin(0x1, &["Skyrim.esm"], &[group(b"WEAP", 0, &weap)])
}

/// Patch.esp (light): a Russian cell, and BaseMod's sword named by `sword`.
fn patch(cell: &str, sword: &str) -> Vec<u8> {
    plugin(0x200, &["Skyrim.esm", "BaseMod.esm"], &[group(b"WEAP", 0, &full(b"WEAP", 0x0100_0800, sword)), group(b"CELL", 0, &full(b"CELL", 0x0200_0800, cell))])
}

fn utf16(s: &str) -> Vec<u8> {
    mcm::utf16le_bom(s)
}

const BASE_MENU: &str = "$BM_Title\tBase Mod\r\n$BM_Enable\tEnable the base\r\n";
const LOC_MENU: &str = "$Loc_A\tFirst page\r\n$Loc_B\tSecond page\r\n$Loc_C\tThird page\r\n";

/// The fake build plus: «Base Mod» (English plugin + menu) under «Base Mod - RU» (the translated
/// plugin), «Patch Mod» (a Russian light patch) under «ESLifier_Output» (an English copy that also
/// renames BaseMod's sword back), «Loc Mod» (a localized plugin with its Russian strings and its
/// English menu inside `Loc.bsa`), an MCM Helper config with English literals in «Base Mod».
fn radar_build(name: &str) -> Fake {
    let f = fake_instance(name);
    let m = &f.mods;
    write(&m.join(r"Base Mod\BaseMod.esm"), base_en());
    write(&m.join(r"Base Mod\Interface\Translations\BaseMod_ENGLISH.txt"), utf16(BASE_MENU));
    write(&m.join(r"Base Mod\MCM\Config\BaseMod\config.json"), r#"{"modName": "BaseMod", "displayName": "Base Mod", "pages": [{"content": [{"type": "toggle", "text": "Enable everything", "help": "Turns the mod on"}]}]}"#);
    write(&m.join(r"Base Mod - RU\BaseMod.esm"), base_ru());
    write(&m.join(r"Base Mod - RU\meta.ini"), "[General]\r\nmodid=2\r\nversion=1.0\r\n");
    write(&m.join(r"Base Mod\meta.ini"), "[General]\r\nmodid=1\r\nversion=1.2.3\r\n\r\n[installedFiles]\r\n1\\modid=1\r\n1\\fileid=77\r\nsize=1\r\n");
    write(&m.join(r"Patch Mod\Patch.esp"), patch("Драконий Предел", "Железный меч"));
    write(&m.join(r"ESLifier_Output\Patch.esp"), patch("Dragonsreach", "Iron Sword"));
    let id = |n: u32| n.to_le_bytes().to_vec();
    let loc = plugin(0x80, &["Skyrim.esm"], &[group(b"MISC", 0, &record(&Rec { ty: b"MISC", form: 0x0100_0800, compressed: false, subs: vec![(b"FULL", id(1)), (b"DESC", id(2))] }))]);
    write(&m.join(r"Loc Mod\Loc.esp"), loc);
    let s = write_table(TableKind::Strings, &[(1, "Ключ от сундука")]);
    let dl = write_table(TableKind::DlStrings, &[(2, "Старый ключ из Вайтрана")]);
    let il = write_table(TableKind::IlStrings, &[]);
    let menu = utf16(LOC_MENU);
    let list = [
        TestEntry { folder: "strings", name: "loc_russian.strings", data: &s, compressed: true },
        TestEntry { folder: "strings", name: "loc_russian.dlstrings", data: &dl, compressed: false },
        TestEntry { folder: "strings", name: "loc_russian.ilstrings", data: &il, compressed: false },
        TestEntry { folder: r"interface\translations", name: "loc_english.txt", data: &menu, compressed: true },
    ];
    write(&m.join(r"Loc Mod\Loc.bsa"), write_test_bsa(105, &list, false, true));
    write(
        &f.profile.join("modlist.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n+ESLifier_Output\r\n+Loc Mod\r\n+Tools Mod\r\n+Broken Mod\r\n\
         +Patch Mod\r\n-Off Mod\r\n+Base Mod - RU\r\n+Base Mod\r\n-Gameplay_separator\r\n+SKSE64\r\n",
    );
    write(&f.profile.join("plugins.txt"), "# This file was automatically generated by Mod Organizer.\r\n*BaseMod.esm\r\n*Patch.esp\r\n*Broken.esp\r\n*Loc.esp\r\n");
    write(&f.profile.join("loadorder.txt"), "# This file was automatically generated by Mod Organizer.\r\nSkyrim.esm\r\nBaseMod.esm\r\nPatch.esp\r\nBroken.esp\r\nLoc.esp\r\n");
    f
}

fn scan(core: &Arc<Core>) -> RuRadarReport {
    let _ = core.get_ru_radar().unwrap();
    assert!(core.wait_ru_radar(Duration::from_secs(120)));
    let r = core.get_ru_radar().unwrap();
    assert!(!r.scanning, "{r:?}");
    r
}

fn row<'a>(r: &'a RuRadarReport, name: &str) -> &'a doryx_insight::ru_radar::RuModRow {
    r.mods.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("no row «{name}»: {:?}", r.mods.iter().map(|m| &m.name).collect::<Vec<_>>()))
}

#[test]
fn owners_translations_tool_copies_bsa_strings_and_regressions() {
    let f = radar_build("ru-radar-scan");
    let (core, log) = open(&f);
    let before = tree(&f.mods);
    let r = scan(&core);
    assert_eq!((r.language.as_str(), r.notice.as_deref(), r.profile.as_str()), ("RUSSIAN", None, "Default"));
    assert!(r.scanned_at.is_some() && r.copy_mod.is_none());
    // The translation counts for the original; it is no row of its own, nor is the tool copy.
    let b = row(&r, "Base Mod");
    assert_eq!(b.translated_by, ["Base Mod - RU"]);
    assert_eq!(b.plugins[0].winner_mod, "Base Mod - RU");
    assert_eq!((b.plugins[0].text, b.plugins[0].cyrillic), (RuTextClass::Ru, 4));
    assert_eq!(b.nexus.as_ref().map(|n| (n.mod_id, n.version.clone(), n.file_id)), Some((1, Some("1.2.3".into()), Some(77))));
    assert!(!b.own_patch);
    // Its menu shows $keys and its MCM Helper config has English text: «Частично».
    assert_eq!(b.status, RuStatus::Partial);
    let menu = b.menus.iter().find(|m| m.kind == MenuKind::Txt).unwrap();
    assert_eq!((menu.base.as_str(), menu.state, menu.source, menu.plugin_match, menu.keys_total), ("basemod", RuMenuState::Missing, FileSource::Loose, true, 2));
    let cfg = b.menus.iter().find(|m| m.kind == MenuKind::McmHelper).unwrap();
    assert_eq!((cfg.state, cfg.provider.as_str()), (RuMenuState::EnglishCopy, "Base Mod"));
    assert_eq!(b.weight, 2 + 2);
    assert!(b.reasons.iter().any(|x| x.contains("без русского файла — будут видны $ключи")), "{:?}", b.reasons);
    assert!(!r.mods.iter().any(|m| m.name == "Base Mod - RU" || m.name == "ESLifier_Output"));
    // The Russian patch hidden by the English ESLifier copy.
    let p = row(&r, "Patch Mod");
    assert_eq!((p.status, p.plugins[0].light, p.plugins[0].winner_mod.as_str()), (RuStatus::None, true, "ESLifier_Output"));
    assert_eq!(p.plugins[0].hidden_russian_in.as_deref(), Some("Patch Mod"));
    assert!(p.reasons[0].starts_with("Перевод скрыт копией из «ESLifier_Output»"), "{:?}", p.reasons);
    // The localized plugin: Russian strings from the BSA; its English menu only in the BSA.
    let l = row(&r, "Loc Mod");
    assert_eq!((l.plugins[0].localized, l.plugins[0].text, l.plugins[0].strings, l.plugins[0].strings_in), (true, RuTextClass::Ru, Some(RuStrings::Full), Some(FileSource::Bsa)));
    assert_eq!((l.menus[0].base.as_str(), l.menus[0].state, l.menus[0].source, l.menus[0].keys_total), ("loc", RuMenuState::Missing, FileSource::Bsa, 3));
    assert_eq!(l.status, RuStatus::Partial);
    assert!(l.own_patch, "no meta.ini");
    // A plugin without text; mods without plugins or menus are no rows.
    assert_eq!(row(&r, "Broken Mod").status, RuStatus::Nothing);
    assert!(!r.mods.iter().any(|m| m.name == "Tools Mod" || m.name == "Off Mod" || m.name == "SKSE64"));
    // The regression: the ESLifier copy of Patch.esp names BaseMod's sword in English again.
    assert_eq!(r.regressions.len(), 1, "{:?}", r.regressions);
    let g = &r.regressions[0];
    assert_eq!((g.plugin.as_str(), g.mod_name.as_str(), g.records, g.tool_output.as_deref()), ("Patch.esp", "ESLifier_Output", 1, Some("eslifier")));
    assert_eq!((g.examples[0].english.as_str(), g.examples[0].russian.as_str(), g.examples[0].russian_from.as_str()), ("Iron Sword", "Железный меч", "BaseMod.esm"));
    assert_eq!((r.menus_dollar_keys, r.menus_english), (2, 0));
    assert_eq!(r.slots.max_full, 254);
    assert_eq!(r.slots.full, 4, "Skyrim.esm, BaseMod.esm, Broken.esp, Loc.esp");
    // Events: progress and the finished report, in camelCase.
    let events: Vec<serde_json::Value> = lock(&log).iter().filter(|(n, _)| n == EV_RU_RADAR).map(|(_, v)| v.clone()).collect();
    assert!(events.last().is_some_and(|v| v["scanning"] == false && v["mods"].as_array().is_some_and(|m| !m.is_empty())), "{events:?}");
    assert!(events.iter().any(|v| v["scanning"] == true));
    // The task «ru-radar» ended as done.
    assert!(lock(&log).iter().any(|(n, v)| n == EV_TASKS && v.as_array().is_some_and(|a| a.iter().any(|t| t["id"] == "ru-radar" && t["outcome"] == "done"))));
    // A rescan of the unchanged build walks nothing again.
    let _ = core.scan_ru_radar().unwrap();
    assert!(core.wait_ru_radar(Duration::from_secs(60)));
    let st = core.ru_radar_stats().unwrap();
    assert_eq!((st.cache_misses, st.bytes_walked), (0, 0), "{st:?}");
    assert!(f.base.join(r"dxmod-data\cache\ru-radar\plugins.bin").is_file());
    // Read-only: no mod file changed.
    assert_eq!(tree(&f.mods), before);
    // «Не показывать» per profile.
    let id = id_of(&core, "Patch Mod");
    let none_before = core.get_ru_radar().unwrap().counts.none;
    let h = core.set_ru_radar_hidden(&[id], true).unwrap();
    assert!(row(&h, "Patch Mod").hidden);
    assert_eq!(h.counts.none, none_before - 1);
    assert_eq!(core.ru_radar_hidden_names().unwrap(), ["patch mod"]);
    assert!(fs::read_to_string(f.base.join(r"dxmod-data\ru-radar\hidden.json")).unwrap().contains("Patch Mod"));
    let _ = core.scan_ru_radar().unwrap();
    assert!(core.wait_ru_radar(Duration::from_secs(60)));
    let again = core.get_ru_radar().unwrap();
    assert!(row(&again, "Patch Mod").hidden, "kept across scans");
    assert_eq!(again.counts.none, none_before - 1);
    let shown = core.set_ru_radar_hidden(&[id], false).unwrap();
    assert!(!row(&shown, "Patch Mod").hidden);
    assert!(core.set_ru_radar_hidden(&[9999], true).is_err());
    drop(core);
    cleanup(&f);
}

#[test]
fn a_game_that_is_not_russian_gets_the_notice_only() {
    let f = radar_build("ru-radar-lang");
    write(&f.profile.join("Skyrim.ini"), "[General]\r\nsLanguage=ENGLISH\r\n");
    let (core, _log) = open(&f);
    let r = scan(&core);
    assert_eq!(r.language, "ENGLISH");
    assert_eq!(r.notice.as_deref(), Some("Игра не на русском (sLanguage=ENGLISH)"));
    assert!(r.mods.is_empty() && r.regressions.is_empty());
    // SkyrimCustom.ini wins over Skyrim.ini.
    write(&f.profile.join("SkyrimCustom.ini"), "[General]\r\nsLanguage=russian\r\n");
    assert_eq!(collect::read_language(Some(&f.profile)), "RUSSIAN");
    assert_eq!(collect::read_language(None), "ENGLISH");
    drop(core);
    cleanup(&f);
}

/// Files of every `<copy mod> <time>` folder in `dxmod\replaced`, relative to that folder.
fn aside_files(f: &Fake) -> Vec<String> {
    let mut out = Vec::new();
    for e in fs::read_dir(f.inst.join(r"dxmod\replaced")).into_iter().flatten().flatten() {
        if !e.file_name().to_string_lossy().starts_with(COPY_MOD) {
            continue;
        }
        let root = e.path();
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            for x in fs::read_dir(&d).unwrap().flatten() {
                if x.path().is_dir() {
                    stack.push(x.path());
                } else {
                    out.push(x.path().strip_prefix(&root).unwrap().display().to_string());
                }
            }
        }
    }
    out
}

/// A probe that runs 20 s under the name `exe` (a fake MO2 or a modding tool).
fn sleeper(exe: &Path, cwd: &Path) -> std::process::Child {
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::copy(probe_exe(), exe).unwrap();
    let child = std::process::Command::new(exe).args(["--sleep", "20000"]).current_dir(cwd).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(400));
    child
}

#[test]
fn mcm_copies_plan_make_rescan_refuse_and_remove() {
    // Probes of other tests carry tool names (xEdit, DynDOLOD…): they would refuse the writes.
    let _g = lock(&PROCESS_TESTS);
    let f = radar_build("ru-radar-copies");
    let (core, _log) = open(&f);
    let _ = scan(&core);
    let originals = tree(&f.mods);
    let bases: Vec<String> = ["BaseMod", "loc", "nothing"].iter().map(|s| s.to_string()).collect();
    // The plan: read-only.
    let plan = core.plan_russian_menus(&bases).unwrap();
    assert_eq!((plan.mod_name.as_str(), plan.exists, plan.blocked.as_deref()), (COPY_MOD, false, None));
    let tos: Vec<&str> = plan.items.iter().map(|i| i.to.as_str()).collect();
    assert_eq!(tos, [r"Interface\Translations\BaseMod_RUSSIAN.txt", r"Interface\Translations\loc_RUSSIAN.txt"]);
    assert_eq!(plan.items[0].from_mod, "Base Mod");
    assert_eq!(plan.items[1].from, r"Loc.bsa: interface\translations\loc_english.txt");
    assert_eq!((plan.items[0].keys, plan.items[1].keys), (2, 3));
    assert_eq!(plan.skipped.len(), 1);
    assert_eq!(tree(&f.mods), originals, "the plan writes nothing");
    // Refused while a launch is being prepared.
    assert!(core.events.try_begin_launch("test"));
    assert!(core.plan_russian_menus(&bases).unwrap().blocked.is_some());
    assert!(core.make_russian_menus(&bases).is_err());
    core.end_launch(GameState::Idle);
    // The copies.
    let res = core.make_russian_menus(&bases).unwrap();
    assert_eq!((res.mod_name.as_str(), res.files), (COPY_MOD, 2));
    assert!(res.backup.as_deref().is_some_and(|b| Path::new(b).is_dir()));
    assert!(res.placement.as_deref().is_some_and(|p| p.contains("самый низкий приоритет")));
    let dir = f.mods.join(COPY_MOD);
    let copy = fs::read(dir.join(r"Interface\Translations\BaseMod_RUSSIAN.txt")).unwrap();
    assert_eq!(&copy[..2], &[0xFF, 0xFE]);
    assert_eq!(mcm::decode_text(&copy), BASE_MENU);
    assert_eq!(mcm::decode_text(&fs::read(dir.join(r"Interface\Translations\loc_RUSSIAN.txt")).unwrap()), LOC_MENU);
    assert!(dir.join("meta.ini").is_file());
    // At the lowest priority: the last line of modlist.txt, enabled.
    let ml = modlist(&f);
    assert!(ml.trim_end().ends_with(&format!("+{COPY_MOD}")), "{ml}");
    // The originals are untouched (the copy mod is new).
    let mut now = tree(&f.mods);
    now.retain(|k, _| !k.starts_with(COPY_MOD));
    assert_eq!(now, originals);
    let ev = core.list_timeline(&TimelineQuery { limit: 5, before: None }).unwrap();
    assert!(ev.iter().any(|e| e.kind == TimelineEventKind::Install && e.title.contains("вместо $ключей")), "{:?}", ev.iter().map(|e| &e.title).collect::<Vec<_>>());
    // The rescan sees DXMod's copies: no $keys any more.
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(core.wait_ru_radar(Duration::from_secs(120)));
    let r = core.get_ru_radar().unwrap();
    assert_eq!(r.copy_mod.as_deref(), Some(COPY_MOD));
    assert_eq!((r.menus_dollar_keys, r.menus_english), (0, 2));
    let m = row(&r, "Base Mod").menus.iter().find(|m| m.kind == MenuKind::Txt).cloned().unwrap();
    assert_eq!((m.state, m.dxmod_copy, m.provider.as_str()), (RuMenuState::EnglishCopy, true, COPY_MOD));
    assert!(!r.mods.iter().any(|x| x.name == COPY_MOD), "the copy mod is no row");
    assert!(row(&r, "Base Mod").translated_by == ["Base Mod - RU"]);
    // Nothing left to copy.
    let again = core.plan_russian_menus(&bases).unwrap();
    assert!(again.items.is_empty() && again.exists);
    assert!(core.make_russian_menus(&bases).is_err());
    // Remove one: the mod stays with the other copy; the file goes to dxmod\replaced (kept).
    let r = core.remove_russian_menus(&["basemod".to_string()]).unwrap();
    assert!(!dir.join(r"Interface\Translations\BaseMod_RUSSIAN.txt").exists());
    assert!(dir.join(r"Interface\Translations\loc_RUSSIAN.txt").is_file());
    assert_eq!(aside_files(&f), [r"Interface\Translations\BaseMod_RUSSIAN.txt"]);
    assert_eq!(r.menus_dollar_keys, 1);
    assert_eq!(r.copy_mod.as_deref(), Some(COPY_MOD));
    assert!(core.remove_russian_menus(&["basemod".to_string()]).is_err(), "nothing to remove");
    // Made again while the mod is listed and enabled: its place stays.
    let again = core.make_russian_menus(&["basemod".to_string()]).unwrap();
    assert_eq!(again.files, 1);
    assert!(again.placement.as_deref().is_some_and(|p| p.starts_with("Мод уже был в списке — его место не менялось.") && p.contains(ARCHIVE_NOTE)), "{:?}", again.placement);
    assert!(core.wait_background(Duration::from_secs(60)));
    // The last ones: out of the list, the whole folder (both copies in it) kept in dxmod\replaced.
    let r = core.remove_russian_menus(&["LOC".to_string(), "basemod".to_string()]).unwrap();
    assert!(!dir.exists());
    assert!(!modlist(&f).contains(COPY_MOD));
    let mut files = aside_files(&f);
    files.sort();
    assert_eq!(files, [r"Interface\Translations\BaseMod_RUSSIAN.txt", r"Interface\Translations\BaseMod_RUSSIAN.txt", r"Interface\Translations\loc_RUSSIAN.txt", "meta.ini"]);
    assert_eq!((r.copy_mod, r.menus_dollar_keys), (None, 2));
    assert!(core.list_timeline(&TimelineQuery { limit: 5, before: None }).unwrap().iter().any(|e| e.kind == TimelineEventKind::Uninstall && e.title.contains("убраны копии")));
    drop(core);
    cleanup(&f);
}

#[test]
fn copies_are_refused_while_mo2_or_a_tool_runs() {
    let _g = lock(&PROCESS_TESTS);
    let f = radar_build("ru-radar-refuse");
    let (core, _log) = open(&f);
    let _ = scan(&core);
    let bases = vec!["basemod".to_string()];
    for (exe, said) in [(f.inst.join("ModOrganizer.exe"), "Mod Organizer 2"), (f.base.join(r"tools\SSEEdit64.exe"), "xEdit")] {
        let mut child = sleeper(&exe, &f.base);
        let plan = core.plan_russian_menus(&bases).unwrap();
        assert!(plan.blocked.as_deref().is_some_and(|b| b.contains(said)), "{:?}", plan.blocked);
        assert_eq!(plan.items.len(), 1, "the plan still says what would be done");
        let e = core.make_russian_menus(&bases).unwrap_err();
        assert!(e.0.contains(said), "{e}");
        let e = core.remove_russian_menus(&bases).unwrap_err();
        assert!(e.0.contains(said), "{e}");
        // «Не показывать» writes only DXMod's own list: never refused.
        let id = id_of(&core, "Base Mod");
        assert!(row(&core.set_ru_radar_hidden(&[id], true).unwrap(), "Base Mod").hidden);
        assert!(!row(&core.set_ru_radar_hidden(&[id], false).unwrap(), "Base Mod").hidden);
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_file(&exe);
    }
    assert!(!f.mods.join(COPY_MOD).exists(), "nothing was written");
    assert!(core.make_russian_menus(&bases).is_ok(), "allowed once they are closed");
    drop(core);
    cleanup(&f);
}

/// The scan job of the fake build, read the way the real-build test reads (no core).
fn job_of(f: &Fake) -> ScanJob {
    let inst = doryx_core::Instance::open(&f.inst).unwrap();
    let profile = inst.load_profile(Some("Default")).unwrap();
    let plugins = doryx_core::PluginList::load(&inst, &profile, None);
    let mut ids = ModIds::default();
    for m in &profile.mods {
        ids.assign(&m.name);
    }
    let index = Arc::new(doryx_core::ConflictIndex::for_profile(&inst, &profile));
    ScanJob::of(&profile, &plugins, index, &ids, Some(f.profile.clone()), &Hidden::new())
}

#[test]
fn the_walk_cache_follows_size_mtime_and_strings_tables() {
    let f = radar_build("ru-radar-cache");
    let dirs = crate::vdata::archives::DirCache::default();
    let wc = Mutex::new(WalkCache::new(None));
    let quiet = |_: u32, _: u32| {};
    let run = || collect::run_scan(&job_of(&f), &dirs, &wc, "t".into(), &quiet);
    let (_, st) = run();
    assert_eq!((st.cache_hits, st.cache_misses), (0, st.copies));
    let (_, st) = run();
    assert_eq!((st.cache_hits, st.cache_misses, st.bytes_walked), (st.copies, 0, 0));
    // A plugin's size changes: that copy is walked again, and the new text counts.
    let broken = f.mods.join(r"Broken Mod\Broken.esp");
    write(&broken, plugin(0, &["Missing.esm"], &[group(b"MISC", 0, &full(b"MISC", 0x0100_0800, "Broken Key"))]));
    let (r, st) = run();
    assert_eq!(st.cache_misses, 1);
    assert_eq!(row(&r, "Broken Mod").status, RuStatus::None);
    // Only its time changes (same bytes): walked again.
    let file = fs::OpenOptions::new().write(true).open(&broken).unwrap();
    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
    drop(file);
    let (_, st) = run();
    assert_eq!(st.cache_misses, 1);
    // The strings table of the localized plugin changes (inside its BSA): walked again with it.
    let s = write_table(TableKind::Strings, &[(1, "Chest key")]);
    let dl = write_table(TableKind::DlStrings, &[(2, "An old key from Whiterun")]);
    let il = write_table(TableKind::IlStrings, &[]);
    let list = [
        TestEntry { folder: "strings", name: "loc_russian.strings", data: &s, compressed: false },
        TestEntry { folder: "strings", name: "loc_russian.dlstrings", data: &dl, compressed: false },
        TestEntry { folder: "strings", name: "loc_russian.ilstrings", data: &il, compressed: false },
    ];
    write(&f.mods.join(r"Loc Mod\Loc.bsa"), write_test_bsa(105, &list, false, true));
    let (r, st) = run();
    assert_eq!(st.cache_misses, 1);
    let l = &row(&r, "Loc Mod").plugins[0];
    assert_eq!((l.text, l.strings), (RuTextClass::En, Some(RuStrings::English)));
    let (_, st) = run();
    assert_eq!(st.cache_misses, 0);
    cleanup(&f);
}

#[test]
fn an_existing_copy_mod_is_reused_and_hand_edits_are_kept() {
    let _g = lock(&PROCESS_TESTS);
    let f = radar_build("ru-radar-existing");
    // The copy mod is there but not listed, with a hand-edited file for BaseMod.
    let dir = f.mods.join(COPY_MOD);
    let tr = dir.join(r"Interface\Translations");
    let edited = utf16("$BM_Title\tБазовый мод\r\n$BM_Enable\tВключить основу\r\n");
    write(&tr.join("BaseMod_RUSSIAN.txt"), &edited);
    let (core, _log) = open(&f);
    let _ = scan(&core);
    let bases = vec!["basemod".to_string(), "loc".to_string()];
    let plan = core.plan_russian_menus(&bases).unwrap();
    assert!(plan.exists);
    assert_eq!(plan.items.iter().map(|i| i.base.as_str()).collect::<Vec<_>>(), ["loc"]);
    assert_eq!((plan.skipped[0].base.as_str(), plan.skipped[0].reason.as_str()), ("basemod", HAND_EDITED));
    let res = core.make_russian_menus(&bases).unwrap();
    assert_eq!(res.files, 1);
    assert!(res.placement.as_deref().is_some_and(|p| p.starts_with("В самом начале списка (самый низкий приоритет)") && p.contains(ARCHIVE_NOTE)), "{:?}", res.placement);
    assert_eq!(fs::read(tr.join("BaseMod_RUSSIAN.txt")).unwrap(), edited, "the hand edit is kept");
    assert!(modlist(&f).trim_end().ends_with(&format!("+{COPY_MOD}")));
    assert!(core.wait_background(Duration::from_secs(60)));
    // Disabled: the scanner no longer sees its files, the plan still looks into the folder.
    core.set_mods_enabled(&[id_of(&core, COPY_MOD)], false).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    let line = |ml: &str| ml.lines().position(|l| l.ends_with(COPY_MOD));
    let before = modlist(&f);
    assert!(before.contains(&format!("-{COPY_MOD}")));
    let plan = core.plan_russian_menus(&bases).unwrap();
    assert_eq!(plan.items.iter().map(|i| i.base.as_str()).collect::<Vec<_>>(), ["loc"], "the same copy is fine");
    assert_eq!(plan.skipped[0].reason, HAND_EDITED);
    let res = core.make_russian_menus(&["loc".to_string()]).unwrap();
    assert_eq!(res.files, 1);
    assert!(res.placement.as_deref().is_some_and(|p| p.starts_with("Мод включён на прежнем месте в списке.")), "{:?}", res.placement);
    let after = modlist(&f);
    assert!(after.contains(&format!("+{COPY_MOD}")));
    assert_eq!(line(&after), line(&before), "re-enabled where it was");
    assert!(core.wait_background(Duration::from_secs(60)));
    // «Убрать»: the copy moves to dxmod\replaced, the hand edit stays in the mod.
    let _ = core.remove_russian_menus(&["loc".to_string()]).unwrap();
    assert!(tr.join("BaseMod_RUSSIAN.txt").is_file() && !tr.join("loc_RUSSIAN.txt").exists());
    assert_eq!(aside_files(&f), [r"Interface\Translations\loc_RUSSIAN.txt"]);
    // The last file: the whole folder goes there, the edit inside it.
    let _ = core.remove_russian_menus(&["basemod".to_string()]).unwrap();
    assert!(!dir.exists() && !modlist(&f).contains(COPY_MOD));
    let kept: Vec<std::path::PathBuf> = fs::read_dir(f.inst.join(r"dxmod\replaced"))
        .unwrap()
        .flatten()
        .map(|e| e.path().join(r"Interface\Translations\BaseMod_RUSSIAN.txt"))
        .filter(|p| p.is_file())
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(fs::read(&kept[0]).unwrap(), edited);
    drop(core);
    cleanup(&f);
}

#[test]
fn a_translation_in_an_archive_under_the_copy_is_reported_hidden() {
    let _g = lock(&PROCESS_TESTS);
    let f = radar_build("ru-radar-hidden-bsa");
    let (core, _log) = open(&f);
    let _ = scan(&core);
    core.make_russian_menus(&["basemod".to_string()]).unwrap();
    // Later the user installs a translation whose `_RUSSIAN.txt` is inside a BSA (loaded by
    // BaseMod.esm): DXMod's loose copy still wins.
    let ru = utf16("$BM_Title\tБазовый мод\r\n$BM_Enable\tВключить основу\r\n");
    let list = [TestEntry { folder: r"interface\translations", name: "basemod_russian.txt", data: &ru, compressed: true }];
    write(&f.mods.join(r"Base Mod - RU\BaseMod.bsa"), write_test_bsa(105, &list, false, true));
    core.set_mods_enabled(&[id_of(&core, "Off Mod")], true).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(core.wait_ru_radar(Duration::from_secs(120)));
    let r = core.get_ru_radar().unwrap();
    let b = row(&r, "Base Mod");
    let m = b.menus.iter().find(|m| m.kind == MenuKind::Txt).unwrap();
    assert_eq!((m.state, m.dxmod_copy, m.source), (RuMenuState::EnglishCopy, true, FileSource::Loose), "the game shows the copy");
    assert!(b.reasons.iter().any(|x| x == "Перевод меню «basemod» из «Base Mod - RU» (в архиве) скрыт копией DXMod — уберите копию"), "{:?}", b.reasons);
    assert_eq!(b.translated_by, ["Base Mod - RU"]);
    assert_eq!((b.status, b.weight), (RuStatus::Partial, 2), "only the MCM Helper literals weigh");
    // With the copy gone the translation shows.
    let r = core.remove_russian_menus(&["basemod".to_string()]).unwrap();
    let m = row(&r, "Base Mod").menus.iter().find(|m| m.kind == MenuKind::Txt).cloned().unwrap();
    assert_eq!((m.state, m.dxmod_copy, m.source, m.provider.as_str()), (RuMenuState::Ru, false, FileSource::Bsa, "Base Mod - RU"));
    drop(core);
    cleanup(&f);
}

// ------------------------------------------------------------------ the owner's build

const REAL: &str = r"D:\TrueAE\TRUEAE_V54_EXT";

fn stamp(dir: &Path) -> Vec<(String, u64, u64)> {
    let mut v = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(p);
            } else {
                v.push((p.display().to_string(), m.len(), m.last_write_time()));
            }
        }
    }
    v.sort();
    v
}

#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_ru_radar() {
    let inst = doryx_core::Instance::open(REAL).unwrap();
    let name = inst.resolve_profile_name(None).unwrap();
    let profile = inst.load_profile(Some(&name)).unwrap();
    let profile_before = stamp(&profile.dir);
    let dxmod_before = stamp(&inst.dir.join("dxmod"));
    let plugins = doryx_core::PluginList::load(&inst, &profile, None);
    let mut ids = ModIds::default();
    for m in &profile.mods {
        ids.assign(&m.name);
    }
    let t = Instant::now();
    let index = Arc::new(doryx_core::ConflictIndex::for_profile(&inst, &profile));
    println!("profile «{name}»: index of {} files in {:.0} ms", index.file_count(), t.elapsed().as_secs_f64() * 1000.0);
    let ini_dir = if profile.settings.local_settings == Some(true) { Some(profile.dir.clone()) } else { inst.game.my_games_dir.clone() };
    let job = ScanJob::of(&profile, &plugins, index, &ids, ini_dir, &Hidden::new());
    let base = scratch("real-ru-radar");
    let file = base.join("plugins.bin");
    let dirs = crate::vdata::archives::DirCache::default();
    let wc = Mutex::new(WalkCache::new(Some(file.clone())));
    let quiet = |_: u32, _: u32| {};
    let t = Instant::now();
    let (r, st) = collect::run_scan(&job, &dirs, &wc, "now".into(), &quiet);
    let first = t.elapsed().as_secs_f64() * 1000.0;
    let saved = lock(&wc).save();
    let t = Instant::now();
    let (r2, st2) = collect::run_scan(&job, &dirs, &wc, "now".into(), &quiet);
    let warm = t.elapsed().as_secs_f64() * 1000.0;
    // As after a restart: the walks from the file, the archive directories read again.
    let wc3 = Mutex::new(WalkCache::new(Some(file.clone())));
    let dirs3 = crate::vdata::archives::DirCache::default();
    let t = Instant::now();
    let (r3, st3) = collect::run_scan(&job, &dirs3, &wc3, "now".into(), &quiet);
    let restart = t.elapsed().as_secs_f64() * 1000.0;
    println!("language {} · notice {:?}", r.language, r.notice);
    println!(
        "first scan {first:.0} ms (archives {:.0}, walk {:.0}, menus {:.0}, names {:.0}; {} plugins, {} copies, {} MB walked, {} archives); cache file {:?} bytes",
        st.archives_ms, st.walk_ms, st.menus_ms, st.names_ms, st.plugins, st.copies, st.bytes_walked >> 20, st.archives, saved.map(|s| s.ok())
    );
    println!("cached scan {warm:.0} ms (archives {:.0}, walk {:.0}, menus {:.0}, names {:.0}; hits {}, walked {})", st2.archives_ms, st2.walk_ms, st2.menus_ms, st2.names_ms, st2.cache_hits, st2.cache_misses);
    println!("after a restart {restart:.0} ms (archives {:.0}, walk {:.0}; hits {}, walked {})", st3.archives_ms, st3.walk_ms, st3.cache_hits, st3.cache_misses);
    assert_eq!(serde_json::to_value(&r).unwrap(), serde_json::to_value(&r2).unwrap(), "a cached scan gives the same report");
    assert_eq!(serde_json::to_value(&r).unwrap(), serde_json::to_value(&r3).unwrap());
    println!("incomplete walks: {:?}", st.incomplete);
    println!("plugin classes (localized, class): {:?}", st.classes);
    println!("localized strings: {:?}", st.localized_strings);
    println!(
        "menus: {} (with _RUSSIAN {}), $keys shown {}, _RUSSIAN with English {}; MCM Helper configs {}",
        st.menus, st.menus_with_russian, r.menus_dollar_keys, r.menus_english, st.configs
    );
    let all_menus: Vec<&doryx_insight::ru_radar::RuMenu> = r.mods.iter().flat_map(|m| m.menus.iter()).collect();
    let txt: Vec<_> = all_menus.iter().filter(|m| m.kind == MenuKind::Txt).collect();
    let mut by_state = std::collections::BTreeMap::new();
    for m in &txt {
        *by_state.entry(format!("{:?}", m.state)).or_insert(0) += 1;
    }
    println!(
        "menus in rows: {} txt {by_state:?}, {} without a plugin of their name, {} lacking keys; mcm-helper rows {} ({:?})",
        txt.len(),
        txt.iter().filter(|m| !m.plugin_match).count(),
        txt.iter().filter(|m| m.keys_missing > 0 && m.state != RuMenuState::Missing).count(),
        all_menus.iter().filter(|m| m.kind == MenuKind::McmHelper).count(),
        all_menus.iter().filter(|m| m.kind == MenuKind::McmHelper).map(|m| (m.base.as_str(), m.state)).collect::<Vec<_>>()
    );
    println!("mods: {} rows; counts {:?}", r.mods.len(), r.counts);
    let w = |lo: u32, hi: u32, s: RuStatus| r.mods.iter().filter(|m| m.status == s && m.weight >= lo && m.weight <= hi).count();
    for s in [RuStatus::None, RuStatus::Partial] {
        let menu_only = r.mods.iter().filter(|m| m.status == s && m.plugins.iter().all(|p| p.text == RuTextClass::NoText)).count();
        println!(
            "  {s:?}: weight 1–3 {} / 4–19 {} / 20–99 {} / 100+ {} / 0 {}; menus only {menu_only}; with a Nexus id {}",
            w(1, 3, s),
            w(4, 19, s),
            w(20, 99, s),
            w(100, u32::MAX, s),
            w(0, 0, s),
            r.mods.iter().filter(|m| m.status == s && m.nexus.is_some()).count()
        );
    }
    // The research prototype's rules on the same verdicts: every `.txt` menu judged (also the 12
    // that no plugin of their name loads), MCM Helper configs left out.
    let mut proto = std::collections::BTreeMap::<&str, u32>::new();
    for m in &r.mods {
        let mut items: Vec<u8> = Vec::new();
        for p in &m.plugins {
            match p.text {
                RuTextClass::NoText => {}
                RuTextClass::Ru => items.push(0),
                RuTextClass::Mixed => items.push(2),
                _ => items.push(1),
            }
        }
        let txt: Vec<_> = m.menus.iter().filter(|x| x.kind == MenuKind::Txt).collect();
        for x in &txt {
            items.push(match x.state {
                RuMenuState::Ru => 0,
                RuMenuState::Mixed => 2,
                _ => 1,
            });
        }
        if m.plugins.is_empty() && txt.is_empty() {
            continue;
        }
        let s = if items.is_empty() {
            "nothing"
        } else if items.iter().all(|i| *i == 0) {
            "ru"
        } else if items.iter().all(|i| *i == 1) {
            "none"
        } else {
            "partial"
        };
        *proto.entry(s).or_default() += 1;
    }
    println!("prototype rules on these verdicts: {proto:?} ({} rows)", proto.values().sum::<u32>());
    // Every row, for a comparison with the research files (`RU_RADAR_ROWS=1`).
    if std::env::var_os("RU_RADAR_ROWS").is_some() {
        for m in &r.mods {
            println!("ROW\t{:?}\t{}", m.status, m.name);
        }
    }
    // Rows in full (`RU_RADAR_SHOW=name|name`).
    if let Ok(show) = std::env::var("RU_RADAR_SHOW") {
        for m in r.mods.iter().filter(|m| show.split('|').any(|s| m.name.to_lowercase().contains(&s.to_lowercase()))) {
            println!("{}", serde_json::to_string_pretty(m).unwrap());
        }
    }
    let hidden_copies: Vec<(&str, &str, &str)> = r
        .mods
        .iter()
        .flat_map(|m| m.plugins.iter().filter_map(|p| p.hidden_russian_in.as_deref().map(|h| (p.name.as_str(), p.winner_mod.as_str(), h))))
        .collect();
    println!("hidden Russian copies: {} {:?}", hidden_copies.len(), hidden_copies);
    println!(
        "rows with a translation: {} ({} translation mods)",
        r.mods.iter().filter(|m| !m.translated_by.is_empty()).count(),
        r.mods.iter().flat_map(|m| m.translated_by.iter()).collect::<std::collections::BTreeSet<_>>().len()
    );
    let fstats = st.final_names;
    println!(
        "final names: {} records named somewhere, final Cyrillic {}, Latin {}, none {}; regressions {} in {} plugins",
        fstats.records, fstats.cyrillic, fstats.latin, fstats.no_name, fstats.regressions, r.regressions.len()
    );
    let mut types = std::collections::BTreeMap::<String, u32>::new();
    for g in &r.regressions {
        for t in &g.by_type {
            *types.entry(t.ty.clone()).or_default() += t.count;
        }
    }
    let mut types: Vec<_> = types.into_iter().collect();
    types.sort_by_key(|t| std::cmp::Reverse(t.1));
    println!("  by type: {:?}", &types[..types.len().min(8)]);
    for g in r.regressions.iter().take(8) {
        println!("  {} ({}): {} {:?}", g.plugin, g.mod_name, g.records, g.tool_output);
    }
    println!("  tool outputs: {:?}", r.regressions.iter().filter(|g| g.tool_output.is_some()).map(|g| (g.plugin.as_str(), g.records)).collect::<Vec<_>>());
    println!("slots {:?}", r.slots);
    for m in r.mods.iter().filter(|m| m.status == RuStatus::None).take(6) {
        println!("  нет русского: {} ({}) {:?}", m.name, m.weight, m.reasons.first());
    }
    // Stage D «Русские названия» (read-only: the plan of every regression, nothing written).
    let n = r.names.clone().unwrap_or_default();
    println!(
        "stage D: DSD {:?}; other DSD files {} (broken {}, in folders of inactive plugins {}), FULL entries {} (origin not active {});          English names they make Russian {}, regressions they change otherwise {}",
        n.dsd, st.dsd.files, st.dsd.broken, st.dsd.inactive, st.dsd.entries, st.dsd.unresolved, fstats.dsd_russian, fstats.dsd_other
    );
    let plan = doryx_insight::ru_radar::dsd::plan(&doryx_insight::ru_radar::dsd::PlanIn {
        regressions: &r.regressions,
        records: &st.records,
        excluded: &[],
        dsd: n.dsd.clone(),
        exists: false,
        own_entries: 0,
        refusal: None,
    });
    println!(
        "  plan: entries {}, files {}, skipped {:?}, blocked {:?}, warnings {:?}",
        plan.entries,
        plan.files,
        plan.skipped.iter().map(|s| (s.reason.as_str(), s.count)).collect::<Vec<_>>(),
        plan.blocked,
        plan.warnings
    );
    println!("  names state: pending {}, fixed {}, extra {}, entries {}", n.pending, n.fixed, n.extra, n.entries);
    let longest = st.records.iter().map(|x| x.russian.chars().count()).max().unwrap_or(0);
    println!("  exact Russian names: {} records, the longest {longest} characters", st.records.len());
    let json = serde_json::to_vec(&r).unwrap();
    println!("report JSON {} KB", json.len() / 1024);
    assert_eq!(stamp(&profile.dir), profile_before, "the profile is untouched");
    assert_eq!(stamp(&inst.dir.join("dxmod")), dxmod_before, "dxmod is untouched");
    let _ = fs::remove_dir_all(&base);
}
