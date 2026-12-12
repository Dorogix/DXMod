//! «Рецепты», stage C «Проверка перед публикацией» against the loopback Nexus look-alike
//! (`doryx_nexus::mock`): the key goes to a TEST credential target (removed afterwards), never the
//! real one. A build with a mod for every state (the file id, the archive's sqid, its upload time,
//! name + version, the version alone, several files, no file, a file gone, a page gone, a hidden
//! page, 18+), the kept answers (fresh, stale, dropped, damaged, another schema, `refresh`), the
//! user's picks, the refusals, a press that ends early and the next one that goes on, and what an
//! export takes of it. Plus one ignored run on the live build that only counts requests.

use std::collections::HashMap;
use std::io::Read as _;
use std::sync::atomic::{AtomicU32, Ordering};

use doryx_nexus::credentials;
use doryx_nexus::mock::{MockConfig, MockFile, MockPage, MockServer, file_date, sqid};
use doryx_nexus::recipe_check as rc;
use serde_json::json;

use super::*;
use crate::api::{
    RecipeCheck, RecipeCheckRow, RecipeCheckState as State, RecipeCheckStop, RecipeExportOptions,
    RecipeFoundHow as How, RecipeModDecision as Dec, RecipeScope,
};
use crate::recipes::check::{CACHE_VERSION, CheckCache, DAMAGED, NOTE_PAGE_GONE, RUNNING, TASK_CHECK};
use crate::recipes::match_file::{NOTE_ARCHIVED, NOTE_GUESS, NOTE_OLD};
use crate::ru_radar::search::{NO_KEY, RATE};

const KEY: &str = "mock-api-key-0001";
const MIB: usize = 1024 * 1024;

/// A per-test credential target; deleted on drop (asserted gone).
struct TestTarget(String);

impl TestTarget {
    fn new(tag: &str) -> TestTarget {
        static N: AtomicU32 = AtomicU32::new(0);
        let t = format!(
            "{}-apptest-recipe-{tag}-{}-{}",
            credentials::KEY_TARGET,
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        );
        assert_ne!(t, credentials::KEY_TARGET);
        TestTarget(t)
    }
}

impl Drop for TestTarget {
    fn drop(&mut self) {
        let _ = credentials::delete(&self.0);
        if !std::thread::panicking() {
            assert!(credentials::load(&self.0).unwrap().is_none());
        }
    }
}

/// A file's archive name as the site gives it.
fn site_name(name: &str, page: i64, file_id: i64) -> String {
    format!("{name}-{page}-1-0-{}.7z", file_date(file_id))
}

/// Where Nexus stores a newer upload: its `uri` instead of an archive name.
fn storage(file_id: i64) -> String {
    format!("c4/5f/44/{file_id:08x}-f4c2-40ec-ae90-636e67bdb130")
}

/// Files Nexus gives by a storage path.
const STORED: [i64; 2] = [5002, 5061];

struct File<'a>(i64, i64, &'a str, &'a str, i64, usize);

/// Invented pages; 1005 is not among them, 1009 is hidden.
fn mock(cfg: MockConfig) -> MockServer {
    let s = MockServer::start(MockConfig {
        null_sizes: vec![5071],
        page_status: [(1009, "hidden".to_string())].into(),
        ..cfg
    });
    let en = |id: i64, name: &str| s.add_page(MockPage::english(id, name, "1.0"));
    en(1000, "Moon Menus [SE]");
    en(1001, "Lantern Cinematics");
    en(1002, "Harbor Overhaul");
    s.add_page(MockPage {
        adult: true,
        ..MockPage::english(1003, "Frost Nights", "2.3")
    });
    en(1004, "Old Well");
    en(1006, "Guess Work");
    en(1007, "Name Plates");
    en(1009, "Hidden Page");
    for File(page, id, name, version, category, size) in [
        File(1000, 5001, "Moon Menus", "2.0", 1, 10 * MIB),
        File(1000, 5002, "Moon Textures", "1.0", 4, 20 * MIB),
        File(1001, 5011, "Lantern", "1.0", 7, 5 * MIB),
        File(1001, 5012, "Lantern", "1.1", 1, 6 * MIB),
        File(1002, 5021, "Harbor", "1.6.4", 1, MIB),
        File(1002, 5022, "Harbor - Lite", "1.6.4", 3, MIB),
        File(1003, 5031, "Frost AIO", "2.1", 4, MIB),
        File(1003, 5032, "Frost AIO", "2.3", 1, MIB),
        File(1004, 5041, "Old Well", "3.0", 1, MIB),
        File(1006, 5061, "Guess Work", "3.1", 1, 3 * MIB),
        File(1007, 5071, "Name Plates NG", "4.1.1", 2, MIB),
        File(1007, 5072, "Name Plates NG", "4.0", 4, MIB),
    ] {
        s.add_file(MockFile {
            mod_id: page,
            file_id: id,
            name: name.into(),
            file_name: if STORED.contains(&id) { storage(id) } else { site_name(name, page, id) },
            version: version.into(),
            category_id: category,
            data: vec![0u8; size],
        });
    }
    s
}

/// «Моды» screen, top first: Moon Menus (file id), Moon Textures (the same page, the app's archive
/// name), Lantern (archived, by its upload time), Harbor (two files of its version), Frost (18+, no
/// file of its version), Well (its file id is gone), Gone Mod (page 1005), Guess (MO2's four-part
/// version), Plates (name + version), Hidden Mod (page 1009), Hand Made (no page), Disabled Mod (off,
/// page 1001 again).
fn build(name: &str) -> Fake {
    let f = fake_instance(name);
    for e in fs::read_dir(&f.mods).unwrap().flatten() {
        fs::remove_dir_all(e.path()).unwrap();
    }
    let meta = |m: &str, text: String| write(&f.mods.join(m).join("meta.ini"), format!("[General]\r\n{text}"));
    let by_id = |page: i64, file: i64| {
        format!("modid={page}\r\nversion=1.0\r\n\r\n[installedFiles]\r\n1\\modid={page}\r\n1\\fileid={file}\r\nsize=1\r\n")
    };
    meta("Moon Menus", by_id(1000, 5001));
    meta(
        "Moon Textures",
        format!("modid=1000\r\nversion=9.9\r\ninstallationFile=Moon Textures 1000 1.0 2026-08-21T17-31Z {}.rar\r\n", sqid(5002)),
    );
    meta(
        "Lantern",
        format!("modid=1001\r\nversion=d2026.10.31.0\r\ninstallationFile=D:/Archives/Renamed-1001-1-0-{}.zip\r\n", file_date(5011)),
    );
    meta("Harbor", "modid=1002\r\nversion=1.6.4\r\n".into());
    meta("Frost", "modid=1003\r\nversion=2.0\r\n".into());
    meta("Well", by_id(1004, 4040));
    meta("Gone Mod", "modid=1005\r\nversion=1.0\r\ninstallationFile=Gone-1005-1-0-1700000000.7z\r\n".into());
    meta("Guess", "modid=1006\r\nversion=3.1.0.0\r\n".into());
    meta("Plates", "modid=1007\r\nversion=9\r\ninstallationFile=Name Plates NG 1007 4.1.1.7z\r\n".into());
    meta("Hidden Mod", "modid=1009\r\nversion=1.0\r\n".into());
    write(&f.mods.join(r"Hand Made\Hand.esp"), tes4(false, false, &["Skyrim.esm"]));
    meta("Disabled Mod", "modid=1001\r\nversion=1.1\r\n".into());
    let names = [
        "Moon Menus", "Moon Textures", "Lantern", "Harbor", "Frost", "Well", "Gone Mod", "Guess", "Plates", "Hidden Mod",
        "Hand Made", "Disabled Mod",
    ];
    // `modlist.txt` is the screen upside down.
    let list: String = names
        .iter()
        .rev()
        .map(|n| format!("{}{n}\r\n", if *n == "Disabled Mod" { '-' } else { '+' }))
        .collect();
    write(
        &f.profile.join("modlist.txt"),
        format!("# This file was automatically generated by Mod Organizer.\r\n{list}"),
    );
    write(&f.profile.join("plugins.txt"), "*Hand.esp\r\n");
    write(&f.profile.join("loadorder.txt"), "Skyrim.esm\r\nHand.esp\r\n");
    f
}

fn opts() -> RecipeExportOptions {
    RecipeExportOptions {
        profile: "Default".into(),
        scope: RecipeScope::Full,
        base_day: None,
        include: Vec::new(),
        exclude: Vec::new(),
        decisions: HashMap::new(),
        manual_links: HashMap::new(),
        files: HashMap::new(),
        only_enabled: true,
        profile_ini: false,
        overwrite: false,
        name: "Рецепт".into(),
        base_name: String::new(),
        author: "Автор".into(),
        version: "1.0".into(),
    }
}

fn keyed(f: &Fake, server: &MockServer, tag: &str) -> (Arc<Core>, EventLog, TestTarget) {
    let target = TestTarget::new(tag);
    let (core, log) = open(f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    core.set_nexus_api_key(KEY).unwrap();
    (core, log, target)
}

fn row<'a>(c: &'a RecipeCheck, name: &str) -> &'a RecipeCheckRow {
    c.rows.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no row {name}"))
}

/// (state, how, file id, suggested).
fn short(r: &RecipeCheckRow) -> (State, Option<How>, Option<i64>, Option<i64>) {
    (r.state, r.how, r.file.as_ref().map(|f| f.file_id), r.suggested)
}

fn option_ids(r: &RecipeCheckRow) -> Vec<i64> {
    r.options.iter().map(|o| o.file_id).collect()
}

fn cache_file(f: &Fake) -> PathBuf {
    f.base.join(r"dxmod-data\nexus\recipe-check.json")
}

fn read_cache(f: &Fake) -> CheckCache {
    serde_json::from_slice(&fs::read(cache_file(f)).unwrap()).unwrap()
}

/// GraphQL requests the server saw.
fn asked(s: &MockServer) -> usize {
    s.graphql_queries().len()
}

/// Every answer in the file `secs` older.
fn age_cache(core: &Core, f: &Fake, secs: i64) {
    let mut c = read_cache(f);
    for e in c.pages.values_mut() {
        e.checked_secs -= secs;
    }
    fs::write(cache_file(f), serde_json::to_vec(&c).unwrap()).unwrap();
    core.forget_recipe_check();
}

#[test]
fn a_press_finds_every_state_and_sums_it_up() {
    let f = build("check-rows");
    let server = mock(MockConfig::default());
    let (core, log, target) = keyed(&f, &server, "rows");
    let before = tree(&f.inst);
    let o = opts();
    // Before any press: every linked mod unchecked, nothing asked.
    let c = core.get_recipe_check(&o).unwrap();
    assert_eq!(asked(&server), 0);
    assert_eq!(c.rows.len(), 10);
    assert!(c.rows.iter().all(|r| r.state == State::Unchecked && r.page_name.is_none() && r.options.is_empty()));
    assert_eq!((c.pages, c.pages_checked, c.requests_needed, c.requests_used), (9, 0, 2, 0));
    assert_eq!((c.adult, c.download_files, c.manual_mods, c.checked_at.clone()), (None, 0, 1, None));
    assert!(c.warnings.is_empty() && c.stopped.is_none());

    let c = core.check_recipe(&o, false).unwrap();
    assert_eq!(tree(&f.inst), before, "nothing written to the build");
    assert_eq!(asked(&server), 2, "the pages, the files of seven");
    assert_eq!((c.pages, c.pages_checked, c.requests_needed, c.requests_used, c.stopped), (9, 9, 0, 2, None));
    let order: Vec<&str> = c.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        order,
        ["Moon Menus", "Moon Textures", "Lantern", "Harbor", "Frost", "Well", "Gone Mod", "Guess", "Plates", "Hidden Mod"],
        "the linked mods in priority order; a disabled one is left out, one without a page is no link"
    );
    assert_eq!(short(row(&c, "Moon Menus")), (State::Ok, Some(How::FileId), Some(5001), None));
    assert_eq!(short(row(&c, "Moon Textures")), (State::Old, Some(How::ArchiveName), Some(5002), None));
    assert_eq!(short(row(&c, "Lantern")), (State::Archived, Some(How::ArchiveName), Some(5011), Some(5012)));
    assert_eq!(short(row(&c, "Harbor")), (State::Choose, None, None, None));
    assert_eq!(short(row(&c, "Frost")), (State::NotFound, None, None, Some(5032)));
    assert_eq!(short(row(&c, "Well")), (State::Removed, None, None, Some(5041)));
    assert_eq!(short(row(&c, "Gone Mod")), (State::PageGone, None, None, None));
    assert_eq!(short(row(&c, "Guess")), (State::Ok, Some(How::Version), Some(5061), None));
    assert_eq!(short(row(&c, "Plates")), (State::Ok, Some(How::NameVersion), Some(5071), None));
    assert_eq!(short(row(&c, "Hidden Mod")), (State::PageGone, None, None, None));
    // The found file as the UI gets it; the notes.
    let moon = row(&c, "Moon Menus");
    let file = moon.file.clone().unwrap();
    assert_eq!(
        (file.name.as_str(), file.file_name, file.version.as_deref(), file.category.as_str(), file.bytes, file.uploaded_at),
        ("Moon Menus", site_name("Moon Menus", 1000, 5001), Some("2.0"), "main", Some(10 * MIB as u64), doryx_nexus::text::iso_secs(file_date(5001)))
    );
    assert_eq!((moon.mod_id, moon.page_name.as_deref(), moon.adult), (1000, Some("Moon Menus [SE]"), false));
    assert_eq!(row(&c, "Moon Textures").notes, [NOTE_OLD]);
    assert_eq!(row(&c, "Lantern").notes, [NOTE_ARCHIVED]);
    assert_eq!(row(&c, "Harbor").notes, ["Подходят 2 файла версии 1.6.4: выберите, какой стоит у вас."]);
    assert_eq!(row(&c, "Frost").notes, ["На странице нет файла версии 2.0: есть 2.3, 2.1."]);
    assert_eq!(row(&c, "Well").notes, ["Файла с номером 4040, который стоит у вас, среди файлов страницы больше нет."]);
    assert_eq!(row(&c, "Gone Mod").notes, [NOTE_PAGE_GONE]);
    assert_eq!(row(&c, "Guess").notes, [NOTE_GUESS]);
    let hidden = row(&c, "Hidden Mod");
    assert_eq!(hidden.page_name.as_deref(), Some("Hidden Page"));
    assert_eq!(hidden.notes, ["Страница не опубликована (скрыта автором): игрок её не откроет."]);
    // A storage path is no archive name: the option has none (the found file neither).
    assert_eq!((moon.options[1].file_id, moon.options[1].file_name.as_str()), (5002, ""));
    assert_eq!(row(&c, "Moon Textures").file.as_ref().map(|f| f.file_name.as_str()), Some(""));
    // Options: what fits first, then the current ones, the newest first; archived only when it fits.
    assert_eq!(option_ids(moon), [5001, 5002]);
    assert_eq!(option_ids(row(&c, "Lantern")), [5011, 5012]);
    assert_eq!(option_ids(row(&c, "Harbor")), [5022, 5021]);
    assert_eq!(option_ids(row(&c, "Frost")), [5032, 5031], "nothing fits: the newest first");
    assert!(row(&c, "Gone Mod").options.is_empty());
    // The sums: the found files that can be downloaded, each once (a size Nexus did not give).
    let counts: Vec<(State, usize)> = c.counts.iter().map(|x| (x.state, x.mods)).collect();
    assert_eq!(
        counts,
        [(State::Ok, 3), (State::Old, 1), (State::Archived, 1), (State::Removed, 1), (State::Choose, 1), (State::NotFound, 1), (State::PageGone, 2)]
    );
    assert_eq!((c.download_files, c.download_bytes, c.free_seconds), (4, 33 * MIB as u64, 11));
    assert_eq!((c.adult_mods, c.adult, c.manual_mods), (1, Some(true), 1));
    assert!(row(&c, "Frost").adult && c.checked_at.is_some());
    assert_eq!(
        c.warnings,
        [
            "В архиве: 1 — на странице мода этих файлов больше нет, игрок на бесплатном аккаунте их, скорее всего, не скачает.",
            "Не найти на Nexus: 4 — выберите другой файл или уберите мод из рецепта.",
            "Нужно выбрать файл: 1.",
            "Файл найден только по версии: 1 — это догадка, проверьте, что файлы те.",
            "Есть моды 18+: 1. Страницу рецепта на Nexus нужно пометить «для взрослых».",
            "Размер 1 файла на Nexus не указан: загрузка больше, чем посчитано.",
        ]
    );
    // The contract's names.
    let v = serde_json::to_value(&c).unwrap();
    let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    for k in [
        "rows", "counts", "pages", "pagesChecked", "requestsNeeded", "requestsUsed", "adultMods", "adult", "downloadBytes",
        "downloadFiles", "freeSeconds", "manualMods", "stopped", "checkedAt", "warnings",
    ] {
        assert!(keys.contains(&k), "{k}");
    }
    assert_eq!(keys.len(), 15);
    assert_eq!(v["counts"][0], json!({"state": "ok", "mods": 3}));
    assert_eq!(v["counts"][6]["state"], "page-gone");
    let r = &v["rows"][2];
    assert_eq!(
        (&r["mod"], &r["modId"], &r["section"], &r["pageName"], &r["adult"], &r["state"], &r["how"], &r["suggested"]),
        (&json!("Lantern"), &json!(1001), &Value::Null, &json!("Lantern Cinematics"), &json!(false), &json!("archived"), &json!("archive-name"), &json!(5012))
    );
    assert_eq!(r.as_object().unwrap().len(), 11);
    assert_eq!(
        r["file"],
        json!({"fileId": 5011, "name": "Lantern", "fileName": site_name("Lantern", 1001, 5011), "version": "1.0", "category": "archived", "bytes": 5 * MIB, "uploadedAt": doryx_nexus::text::iso_secs(file_date(5011))})
    );
    assert_eq!(v["rows"][4]["state"], "not-found");
    assert_eq!(v["rows"][8]["how"], "name-version");
    // The task, the log line, no key and no mod names in what is kept.
    let tasks: Vec<Value> = lock(&log)
        .iter()
        .filter(|(n, _)| n == EV_TASKS)
        .flat_map(|(_, v)| v.as_array().cloned().unwrap_or_default())
        .filter(|t| t["id"] == TASK_CHECK)
        .collect();
    assert!(tasks.iter().any(|t| t["title"] == "Проверка на Nexus" && t["detail"] == "Страниц: 9 из 9"), "{tasks:?}");
    assert!(tasks.iter().any(|t| t["outcome"] == "done" && t["detail"] == "Проверено страниц: 9 из 9"), "{tasks:?}");
    let kept = fs::read_to_string(cache_file(&f)).unwrap();
    assert!(!kept.contains(KEY) && !kept.contains("Gone Mod"));
    let app_log = fs::read_to_string(f.base.join(r"dxmod-data\logs\dxmod.log")).unwrap();
    assert!(app_log.contains("recipe-check: 9 pages to ask, 2 requests, 9 answered, 0 failed, stop=none"), "{app_log}");
    assert!(!app_log.contains(KEY));
    // Only the disabled mod's page more: nothing to ask, it is kept.
    let mut all = opts();
    all.only_enabled = false;
    let c = core.check_recipe(&all, false).unwrap();
    assert_eq!((c.rows.len(), c.pages, c.requests_used), (11, 9, 0));
    assert_eq!(short(row(&c, "Disabled Mod")), (State::Ok, Some(How::Version), Some(5012), None));
    assert_eq!((c.download_files, asked(&server)), (5, 2));
    drop(core);
    drop(target);
    cleanup(&f);
}

#[test]
fn the_18_mark_needs_every_page() {
    let f = build("check-adult");
    let server = mock(MockConfig::default());
    let (core, _log, target) = keyed(&f, &server, "adult");
    let only = |names: &[&str]| {
        let mut o = opts();
        for n in ["Moon Menus", "Moon Textures", "Lantern", "Harbor", "Frost", "Well", "Gone Mod", "Guess", "Plates", "Hidden Mod"] {
            if !names.contains(&n) {
                o.decisions.insert(n.to_string(), Dec::LeaveOut);
            }
        }
        o
    };
    assert_eq!(core.get_recipe_check(&only(&["Moon Menus"])).unwrap().adult, None, "not asked yet");
    let c = core.check_recipe(&only(&["Moon Menus", "Harbor"]), false).unwrap();
    assert_eq!((c.pages, c.adult, c.adult_mods), (2, Some(false), 0));
    // A page of an unchecked mod, a page Nexus does not show: not known.
    assert_eq!(core.get_recipe_check(&only(&["Moon Menus", "Guess"])).unwrap().adult, None);
    assert_eq!(core.check_recipe(&only(&["Moon Menus", "Gone Mod"]), false).unwrap().adult, None);
    // One 18+ page is enough, whatever else is unchecked.
    core.check_recipe(&only(&["Frost"]), false).unwrap();
    let c = core.get_recipe_check(&only(&["Frost", "Guess", "Gone Mod"])).unwrap();
    assert_eq!((c.adult, c.adult_mods, c.pages, c.pages_checked), (Some(true), 1, 3, 2));
    // No links at all.
    let c = core.check_recipe(&only(&[]), false).unwrap();
    assert_eq!((c.rows.len(), c.pages, c.adult, c.requests_needed), (0, 0, None, 0));
    drop(core);
    drop(target);
    cleanup(&f);
}

#[test]
fn kept_answers_stay_a_week_and_survive_damage() {
    let f = build("check-cache");
    let server = mock(MockConfig::default());
    let (core, _log, target) = keyed(&f, &server, "cache");
    let o = opts();
    let first = core.check_recipe(&o, false).unwrap();
    assert_eq!(asked(&server), 2);
    // Again, after a restart too: nothing asked.
    let again = core.check_recipe(&o, false).unwrap();
    assert_eq!((again.requests_used, &again.rows), (0, &first.rows));
    core.forget_recipe_check();
    assert_eq!(core.get_recipe_check(&o).unwrap().rows, first.rows);
    assert_eq!(asked(&server), 2);
    let c = read_cache(&f);
    assert_eq!((c.version, c.pages.len()), (CACHE_VERSION, 9));
    assert!(c.pages[&1005].answer.page.is_none() && c.pages[&1000].answer.files.len() == 2);
    // `refresh`: every page again.
    let r = core.check_recipe(&o, true).unwrap();
    assert_eq!((r.requests_used, asked(&server), &r.rows), (2, 4, &first.rows));
    // A week later: unchecked again, the old answers are still there until they are asked anew.
    age_cache(&core, &f, 7 * 24 * 3600 + 5);
    let c = core.get_recipe_check(&o).unwrap();
    assert!(c.rows.iter().all(|r| r.state == State::Unchecked));
    assert_eq!((c.pages_checked, c.requests_needed, c.checked_at.clone(), c.adult), (0, 2, None, None));
    assert_eq!(read_cache(&f).pages.len(), 9);
    // Only the pages that went stale are asked; those of the future (a clock set back) too.
    let mut c = read_cache(&f);
    let now = doryx_nexus::now_secs();
    for (id, e) in &mut c.pages {
        e.checked_secs = match id {
            1000 => now - 3600,
            1001 => now + 3600,
            1002 => now - 31 * 24 * 3600,
            _ => now - 5,
        };
    }
    c.pages.insert(77, c.pages[&1002].clone());
    fs::write(cache_file(&f), serde_json::to_vec(&c).unwrap()).unwrap();
    core.forget_recipe_check();
    let c = core.get_recipe_check(&o).unwrap();
    assert_eq!((c.pages_checked, c.requests_needed), (7, 2));
    assert_eq!(c.checked_at, doryx_nexus::text::iso_secs(now - 3600), "the oldest answer in use");
    let c = core.check_recipe(&o, false).unwrap();
    assert_eq!((c.requests_used, c.pages_checked, &c.rows), (2, 9, &first.rows));
    let q = server.graphql_queries();
    assert!(q[5].contains("f1001") && q[5].contains("f1002") && !q[5].contains("f1000"), "{}", q[5]);
    assert!(!read_cache(&f).pages.contains_key(&77), "a month old: dropped");
    // A damaged file is ignored, not overwritten: the next write keeps it aside.
    let aside = cache_file(&f).with_file_name(DAMAGED);
    for (bad, what) in [("{\"version\":1,\"pages\":{\"10", "cut off"), ("{\"version\":99,\"pages\":{}}", "another schema")] {
        fs::write(cache_file(&f), bad).unwrap();
        core.forget_recipe_check();
        assert_eq!(core.get_recipe_check(&o).unwrap().pages_checked, 0, "{what}");
        assert_eq!(fs::read_to_string(cache_file(&f)).unwrap(), bad, "reading writes nothing");
        let c = core.check_recipe(&o, false).unwrap();
        assert_eq!(c.pages_checked, 9);
        assert_eq!(fs::read_to_string(&aside).unwrap(), bad, "{what}");
        assert_eq!(read_cache(&f).pages.len(), 9);
    }
    drop(core);
    drop(target);
    cleanup(&f);
}

#[test]
fn the_users_picks() {
    let f = build("check-picks");
    let server = mock(MockConfig::default());
    let (core, _log, target) = keyed(&f, &server, "picks");
    let mut o = opts();
    // A pick before any answer: still unchecked, marked as the user's.
    o.files.insert("lantern".into(), 5012);
    let c = core.get_recipe_check(&o).unwrap();
    assert_eq!(short(row(&c, "Lantern")), (State::Unchecked, Some(How::User), None, None));
    core.check_recipe(&o, false).unwrap();
    o.files.insert("Harbor".into(), 5022);
    o.files.insert("Frost".into(), 777);
    o.files.insert("Guess".into(), -1);
    o.files.insert("Nowhere".into(), 1);
    let c = core.get_recipe_check(&o).unwrap();
    assert_eq!(short(row(&c, "Lantern")), (State::Ok, Some(How::User), Some(5012), None), "names in any case");
    assert_eq!(option_ids(row(&c, "Lantern")), [5012, 5011], "the old one stays an option");
    assert_eq!(short(row(&c, "Harbor")), (State::Ok, Some(How::User), Some(5022), None));
    assert_eq!(short(row(&c, "Frost")), (State::NotFound, None, None, Some(5032)));
    assert_eq!(
        row(&c, "Frost").notes,
        ["Выбранного файла (номер 777) нет среди файлов страницы: выбор не учтён.", "На странице нет файла версии 2.0: есть 2.3, 2.1."]
    );
    assert_eq!(row(&c, "Guess").how, Some(How::Version), "no file has a number below 1");
    assert_eq!(asked(&server), 2, "picking asks nothing");
    // A week later: what the old answer says of the pick stays known.
    age_cache(&core, &f, 8 * 24 * 3600);
    let c = core.get_recipe_check(&o).unwrap();
    let l = row(&c, "Lantern");
    assert_eq!(short(l), (State::Unchecked, Some(How::User), Some(5012), None));
    assert_eq!((c.download_files, l.options.len()), (0, 0));
    drop(core);
    drop(target);
    cleanup(&f);
}

#[test]
fn refusals_and_one_press_at_a_time() {
    let f = build("check-gates");
    let server = mock(MockConfig::default());
    let target = TestTarget::new("gates");
    let (core, log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    let o = opts();
    // No key: refused, nothing asked, no task; an unknown profile: refused.
    assert_eq!(core.check_recipe(&o, false).unwrap_err().to_string(), NO_KEY);
    assert!(server.requests().is_empty());
    assert!(!lock(&log).iter().any(|(n, v)| n == EV_TASKS && v.to_string().contains(TASK_CHECK)));
    let mut bad = opts();
    bad.profile = "Nope".into();
    assert_eq!(core.check_recipe(&bad, false).unwrap_err().to_string(), "Профиль «Nope» не найден.");
    assert_eq!(core.get_recipe_check(&bad).unwrap_err().to_string(), "Профиль «Nope» не найден.");
    assert!(!core.recipe_check_running(), "a refused press is over");
    // Nothing linked: nothing to ask, no key needed.
    let mut none = opts();
    for r in &core.get_recipe_check(&o).unwrap().rows {
        none.decisions.insert(r.name.clone(), Dec::LeaveOut);
    }
    assert!(core.check_recipe(&none, true).unwrap().rows.is_empty());
    assert!(server.requests().is_empty() && !cache_file(&f).exists());
    drop(core);

    // One press at a time; the kept answers still come meanwhile; a stop keeps what was answered.
    let slow = mock(MockConfig {
        graphql_delay: Duration::from_millis(400),
        ..MockConfig::default()
    });
    let (core, log, t2) = keyed(&f, &slow, "slow");
    let c2 = core.clone();
    let running = std::thread::spawn(move || c2.check_recipe(&opts(), false).unwrap());
    let start = Instant::now();
    while asked(&slow) < 1 {
        assert!(start.elapsed() < Duration::from_secs(10), "the press never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(core.recipe_check_running());
    assert_eq!(core.check_recipe(&o, true).unwrap_err().to_string(), RUNNING);
    assert_eq!(core.get_recipe_check(&o).unwrap().rows.len(), 10);
    core.stop_recipe_check();
    let c = running.join().unwrap();
    assert_eq!((c.stopped, c.requests_used, asked(&slow)), (Some(RecipeCheckStop::Cancelled), 1, 1));
    // The gone and the hidden page need no files: answered by the first request.
    assert_eq!((c.pages_checked, row(&c, "Gone Mod").state, row(&c, "Moon Menus").state), (2, State::PageGone, State::Unchecked));
    // The window says «stopped» itself: no warning repeats it.
    assert!(!c.warnings.iter().any(|w| w.contains("остановлена") || w.contains("Проверено страниц")), "{:?}", c.warnings);
    assert_eq!(read_cache(&f).pages.keys().copied().collect::<Vec<_>>(), [1005, 1009]);
    assert!(lock(&log).iter().any(|(n, v)| n == EV_TASKS
        && v.as_array().is_some_and(|a| a.iter().any(|t| t["id"] == TASK_CHECK && t["outcome"] == "cancelled"))));
    assert!(!core.recipe_check_running());
    // Why it ended is said until the rest is asked.
    let c = core.get_recipe_check(&o).unwrap();
    assert_eq!((c.stopped, c.requests_used, c.requests_needed), (Some(RecipeCheckStop::Cancelled), 1, 2));
    // A stop before its work begins: nothing asked. An old stop does not end a new press.
    let ticket = core.recipe_check_ticket();
    core.stop_recipe_check();
    let c = core.check_recipe_since(&o, false, ticket).unwrap();
    assert_eq!((c.stopped, c.requests_used, asked(&slow)), (Some(RecipeCheckStop::Cancelled), 0, 1));
    let c = core.check_recipe(&o, false).unwrap();
    assert_eq!((c.stopped, c.requests_used, c.pages_checked), (None, 2, 9));
    assert_eq!(core.get_recipe_check(&o).unwrap().stopped, None);
    drop(core);
    drop((target, t2));
    cleanup(&f);
}

#[test]
fn a_press_that_ends_early_keeps_what_it_has() {
    let f = build("check-early");
    let o = opts();
    // The budget: two requests answer the pages and the files; with one nothing is worth asking.
    let server = mock(MockConfig::default());
    let (core, log, target) = keyed(&f, &server, "early");
    core.set_recipe_check_budget(1);
    let c = core.check_recipe(&o, false).unwrap();
    assert_eq!((c.stopped, c.requests_used, c.pages_checked), (Some(RecipeCheckStop::Budget), 0, 0));
    // The window has its own «press again» line: no warning repeats it.
    assert!(!c.warnings.iter().any(|w| w.contains("Проверено страниц") || w.contains("нажмите")), "{:?}", c.warnings);
    assert!(!cache_file(&f).exists(), "nothing answered, nothing written");
    core.set_recipe_check_budget(0);
    // A 429 after the pages: those that need no files stay, the rest waits.
    server.set(|c| {
        c.graphql_429_after = Some(1);
        c.retry_after = Some(600);
    });
    let c = core.check_recipe(&o, false).unwrap();
    assert_eq!((c.stopped, c.requests_used, c.pages_checked), (Some(RecipeCheckStop::RateLimit), 2, 2));
    assert!(c.warnings.iter().any(|w| w == &format!("Проверено страниц: 2 из 9. {RATE} (через 10 мин.).")), "{:?}", c.warnings);
    assert_eq!(read_cache(&f).pages.len(), 2);
    // The pause: nothing leaves.
    let c = core.check_recipe(&o, false).unwrap();
    assert_eq!((c.stopped, c.requests_used, asked(&server)), (Some(RecipeCheckStop::RateLimit), 0, 2));
    assert!(c.warnings.iter().any(|w| w.contains(RATE) && w.contains("мин.")), "{:?}", c.warnings);
    // A 429 that names no wait: no minutes to say, the window's own line is enough.
    let bare = mock(MockConfig {
        graphql_429_after: Some(1),
        ..MockConfig::default()
    });
    core.nexus.use_test_server(&bare.api_base, &target.0);
    let c = core.check_recipe(&o, true).unwrap();
    assert_eq!((c.stopped, c.requests_used), (Some(RecipeCheckStop::RateLimit), 2));
    assert!(!c.warnings.iter().any(|w| w.contains(RATE)), "{:?}", c.warnings);
    // A refused key and no connection, on `refresh` too: the kept answers stay.
    let strict = mock(MockConfig {
        api_key: "another-mock-key-0002".into(),
        ..MockConfig::default()
    });
    core.nexus.use_test_server(&strict.api_base, &target.0);
    let c = core.check_recipe(&o, true).unwrap();
    assert_eq!((c.stopped, c.requests_used, c.pages_checked), (Some(RecipeCheckStop::Auth), 1, 2));
    assert!(c.warnings.iter().any(|w| w.starts_with("Проверка прервана: Nexus Mods не принял ключ API (401)")), "{:?}", c.warnings);
    // The error and the count are two sentences, one dot between them.
    assert!(c.warnings.iter().any(|w| w.starts_with("Проверка прервана:") && w.contains(". Проверено страниц:") && !w.contains("..")), "{:?}", c.warnings);
    assert!(lock(&log).iter().any(|(n, v)| n == EV_TASKS
        && v.as_array().is_some_and(|a| a.iter().any(|t| t["id"] == TASK_CHECK && t["outcome"] == "failed"))));
    let dead = {
        let s = mock(MockConfig::default());
        s.api_base.clone()
    };
    core.nexus.use_test_server(&dead, &target.0);
    let c = core.check_recipe(&o, false).unwrap();
    assert_eq!((c.stopped, c.requests_used, c.pages_checked), (Some(RecipeCheckStop::Network), 1, 2));
    // One page's error loses only that page; it is asked again next time.
    let half = mock(MockConfig {
        fail_aliases: vec!["f1001".into()],
        ..MockConfig::default()
    });
    core.nexus.use_test_server(&half.api_base, &target.0);
    let c = core.check_recipe(&o, false).unwrap();
    assert_eq!((c.stopped, c.pages_checked, c.requests_needed), (None, 8, 2));
    assert_eq!(row(&c, "Lantern").state, State::Unchecked);
    assert_eq!(row(&c, "Lantern").notes, ["Nexus не ответил по этой странице: Internal server error"]);
    assert!(c.warnings.iter().any(|w| w == "Nexus не ответил: 1 страница — проверьте ещё раз."), "{:?}", c.warnings);
    half.set(|c| c.fail_aliases.clear());
    let c = core.check_recipe(&o, false).unwrap();
    assert_eq!((c.pages_checked, c.requests_used, row(&c, "Lantern").state), (9, 2, State::Archived));
    assert!(row(&c, "Lantern").notes.len() == 1);
    // `refresh` over more pages than the budget goes round, the oldest answers first; it says why
    // it ended although every page is kept.
    let mut old = read_cache(&f);
    for (id, e) in &mut old.pages {
        e.checked_secs -= if *id == 1007 { 600 } else { 60 };
    }
    fs::write(cache_file(&f), serde_json::to_vec(&old).unwrap()).unwrap();
    core.forget_recipe_check();
    let before = half.graphql_queries().len();
    half.set(|c| c.max_complexity = 350);
    core.set_recipe_check_budget(4);
    let c = core.check_recipe(&o, true).unwrap();
    assert_eq!((c.stopped, c.pages_checked), (Some(RecipeCheckStop::Budget), 9));
    let q = half.graphql_queries();
    assert!(q[before].contains(&doryx_nexus::translations::gql::uid(1007).to_string()), "{}", q[before]);
    assert_eq!(core.get_recipe_check(&o).unwrap().stopped, None, "every page is kept");
    drop(core);
    drop(target);
    cleanup(&f);
}

fn unzip(path: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut out = BTreeMap::new();
    for i in 0..z.len() {
        let mut e = z.by_index(i).unwrap();
        let mut data = Vec::new();
        e.read_to_end(&mut data).unwrap();
        out.insert(e.name().unwrap().to_string(), data);
    }
    out
}

/// The sources of a written recipe by mod, the whole `recipe.json` and the README.
fn recipe(path: &Path) -> (HashMap<String, Value>, Value, String) {
    let z = unzip(path);
    let v: Value = serde_json::from_slice(&z["recipe.json"]).unwrap();
    let sources = v["mods"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["name"].as_str().unwrap().to_string(), m["source"].clone()))
        .collect();
    (sources, v, String::from_utf8(z["README.txt"].clone()).unwrap())
}

#[test]
fn an_export_takes_what_is_kept() {
    let f = build("check-export");
    let server = mock(MockConfig::default());
    let (core, _log, target) = keyed(&f, &server, "export");
    let out = f.out.join("r.dxrecipe");
    let mut o = opts();
    // The author's own archive is in the downloads folder: its size is known without Nexus.
    write(&f.inst.join(r"downloads\Name Plates NG 1007 4.1.1.7z"), vec![0u8; 321]);
    write(&f.inst.join(r"downloads\Gone-1005-1-0-1700000000.7z"), vec![0u8; 123]);
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));

    // Nothing checked: as in stage B, and said so.
    let res = core.export_recipe(&o, &out.display().to_string()).unwrap();
    let (s, v, readme) = recipe(&out);
    assert_eq!(asked(&server), 0, "an export asks nothing");
    assert_eq!(
        s["Moon Menus"],
        json!({"type": "nexus", "modId": 1000, "fileId": 5001, "fileName": null, "version": "1.0", "size": null, "md5": null, "policy": "exact"})
    );
    assert!(v["adult"].is_null());
    assert!(readme.contains("Проверка на Nexus: моды с Nexus перед экспортом не проверялись.\r\n"), "{readme}");
    assert!(res.warnings.iter().any(|w| w == "Не проверено на Nexus: 10 из 10 — файлы могли удалить или убрать в архив, отметка 18+ неизвестна."), "{:?}", res.warnings);
    assert!(res.nexus_page.contains("[*][url=https://www.nexusmods.com/skyrimspecialedition/mods/1000]Moon Menus[/url] 1.0\n"));
    assert!(res.nexus_page.ends_with("\n\nНе проверено на Nexus: 10 из 10. Эти файлы могли удалить или убрать в архив."), "{}", res.nexus_page);
    // A pick nothing is known about: its number alone.
    o.files.insert("Harbor".into(), 5022);
    let res = core.export_recipe(&o, &out.display().to_string()).unwrap();
    let (s, _, _) = recipe(&out);
    assert_eq!(
        s["Harbor"],
        json!({"type": "nexus", "modId": 1002, "fileId": 5022, "fileName": null, "version": null, "size": null, "md5": null, "policy": "exact", "found": "user"})
    );
    assert!(res.nexus_page.contains("mods/1002]Harbor[/url]\n"), "{}", res.nexus_page);
    // … unless it is the file the build knows.
    o.files.insert("Well".into(), 4040);
    core.export_recipe(&o, &out.display().to_string()).unwrap();
    let (s, _, _) = recipe(&out);
    assert_eq!((&s["Well"]["fileId"], &s["Well"]["version"], &s["Well"]["found"]), (&json!(4040), &json!("1.0"), &json!("user")));
    o.files.remove("Well");

    // Checked.
    core.check_recipe(&o, false).unwrap();
    let before = tree(&f.inst);
    let res = core.export_recipe(&o, &out.display().to_string()).unwrap();
    assert_eq!((asked(&server), tree(&f.inst) == before), (2, true), "nothing asked, the build unchanged");
    let (s, v, readme) = recipe(&out);
    assert_eq!((&v["schema"], &v["adult"]), (&json!(1), &json!(true)));
    let nexus = |page: i64, file: Value, name: Value, version: Value, size: Value, more: Value| {
        let mut x = json!({"type": "nexus", "modId": page, "fileId": file, "fileName": name, "version": version, "size": size, "md5": null, "policy": "exact"});
        for (k, val) in more.as_object().unwrap() {
            x[k] = val.clone();
        }
        x
    };
    assert_eq!(
        s["Moon Menus"],
        nexus(1000, json!(5001), json!(site_name("Moon Menus", 1000, 5001)), json!("2.0"), json!(10 * MIB), json!({"found": "file-id", "state": "ok", "pageName": "Moon Menus [SE]"}))
    );
    assert_eq!(
        s["Lantern"],
        nexus(1001, json!(5011), json!(site_name("Lantern", 1001, 5011)), json!("1.0"), json!(5 * MIB), json!({"found": "archive-name", "state": "archived", "pageName": "Lantern Cinematics"}))
    );
    assert_eq!(
        s["Harbor"],
        nexus(1002, json!(5022), json!(site_name("Harbor - Lite", 1002, 5022)), json!("1.6.4"), json!(MIB), json!({"found": "user", "state": "ok", "pageName": "Harbor Overhaul"}))
    );
    // Found, but Nexus gives no size: the author's archive has one.
    assert_eq!((&s["Plates"]["found"], &s["Plates"]["size"]), (&json!("name-version"), &json!(321)));
    // Nexus names the file by a storage path: the build's own archive name when it is that file,
    // none when the file is only a guess by its version.
    let textures = format!("Moon Textures 1000 1.0 2026-08-21T17-31Z {}.rar", sqid(5002));
    assert_eq!((&s["Moon Textures"]["found"], &s["Moon Textures"]["fileName"]), (&json!("archive-name"), &json!(textures)));
    assert_eq!((&s["Guess"]["found"], &s["Guess"]["fileName"]), (&json!("version"), &Value::Null));
    assert!(read_cache(&f).pages[&1000].answer.files.iter().any(|x| x.uri == storage(5002)), "kept as Nexus gave it");
    // Not found: what the build knows stays, with the state.
    assert_eq!(
        s["Well"],
        nexus(1004, json!(4040), Value::Null, json!("1.0"), Value::Null, json!({"state": "removed", "pageName": "Old Well"}))
    );
    assert_eq!(
        s["Gone Mod"],
        nexus(1005, Value::Null, json!("Gone-1005-1-0-1700000000.7z"), json!("1.0"), json!(123), json!({"state": "page-gone"}))
    );
    assert_eq!((&s["Frost"]["state"], &s["Frost"]["fileId"], s["Frost"].get("found")), (&json!("not-found"), &Value::Null, None));
    assert_eq!(s["Hand Made"]["type"], "manual");
    // The Nexus page: the pages' names (brackets are tags there), two mods of one page by their
    // files, the found versions, 18+; everything was checked.
    for line in [
        "[*][url=https://www.nexusmods.com/skyrimspecialedition/mods/1000]Moon Menus (SE) — Moon Menus[/url] 2.0",
        "[*][url=https://www.nexusmods.com/skyrimspecialedition/mods/1000]Moon Menus (SE) — Moon Textures[/url] 1.0",
        "[*][url=https://www.nexusmods.com/skyrimspecialedition/mods/1002]Harbor Overhaul[/url] 1.6.4",
        "[*][url=https://www.nexusmods.com/skyrimspecialedition/mods/1003]Frost Nights[/url] 2.0",
        "[*][url=https://www.nexusmods.com/skyrimspecialedition/mods/1005]Gone Mod[/url] 1.0",
        "[b]18+:[/b] в рецепте есть моды для взрослых (1).",
    ] {
        assert!(res.nexus_page.lines().any(|l| l == line), "{line}\n{}", res.nexus_page);
    }
    assert!(!res.nexus_page.contains("Не проверено"));
    assert!(readme.contains("Проверка на Nexus: проверено 10 из 10, самый старый ответ — "), "{readme}");
    assert!(
        readme.contains("Моды: на месте — 4, среди старых версий — 1, в архиве — 1, файл удалён — 1, файл не найден — 1, страница не видна — 2. Есть моды 18+.\r\n"),
        "{readme}"
    );
    for w in ["В архиве: 1 — ", "Не найти на Nexus: 4 — ", "Файл найден только по версии: 1 — ", "Есть моды 18+: 1."] {
        assert!(res.warnings.iter().any(|x| x.starts_with(w)), "{w}: {:?}", res.warnings);
    }
    assert!(!res.warnings.iter().any(|w| w.starts_with("Не проверено") || w.starts_with("Нужно выбрать")));

    // Partly checked: the rest is as the build has it.
    let mut c = read_cache(&f);
    c.pages.retain(|id, _| [1000, 1006].contains(id));
    fs::write(cache_file(&f), serde_json::to_vec(&c).unwrap()).unwrap();
    core.forget_recipe_check();
    let res = core.export_recipe(&o, &out.display().to_string()).unwrap();
    let (s, v, readme) = recipe(&out);
    assert!(v["adult"].is_null());
    assert_eq!((&s["Guess"]["found"], &s["Guess"]["fileId"], s["Lantern"].get("state")), (&json!("version"), &json!(5061), None));
    assert!(res.nexus_page.ends_with("Не проверено на Nexus: 7 из 10. Эти файлы могли удалить или убрать в архив."), "{}", res.nexus_page);
    assert!(readme.contains("проверено 3 из 10") && readme.contains("не проверено — 7. Есть ли моды 18+, неизвестно."), "{readme}");
    // Everything checked, no 18+ page seen, but one is not shown: not known.
    for n in ["Moon Menus", "Moon Textures", "Lantern", "Harbor", "Frost", "Well", "Guess", "Plates", "Hidden Mod"] {
        o.decisions.insert(n.into(), Dec::LeaveOut);
    }
    core.check_recipe(&o, false).unwrap();
    let res = core.export_recipe(&o, &out.display().to_string()).unwrap();
    let (_, v, readme) = recipe(&out);
    assert!(v["adult"].is_null() && readme.contains("проверено 1 из 1"), "{readme}");
    assert!(res.warnings.iter().any(|w| w == "Отметка 18+ неизвестна: часть страниц Nexus не показывает."), "{:?}", res.warnings);
    // A whole recipe without one: known.
    o.decisions.insert("Gone Mod".into(), Dec::LeaveOut);
    o.decisions.remove("Harbor");
    core.check_recipe(&o, false).unwrap();
    core.export_recipe(&o, &out.display().to_string()).unwrap();
    let (s, v, readme) = recipe(&out);
    assert_eq!((&v["adult"], &s["Harbor"]["found"]), (&json!(false), &json!("user")));
    assert!(readme.contains("Моды: на месте — 1. Модов 18+ нет.\r\n"), "{readme}");
    drop(core);
    drop(target);
    cleanup(&f);
}

/// The tags of a BBCode text that are not DXMod's own (`[url=…]` with an address it wrote).
fn foreign_tags(page: &str) -> Vec<String> {
    const OWN: [&str; 9] = ["[size=5]", "[/size]", "[b]", "[/b]", "[list]", "[/list]", "[*]", "[/url]", "[i]"];
    let mut out = Vec::new();
    for (at, _) in page.match_indices('[') {
        let rest = &page[at..];
        let tag = &rest[..rest.find(']').map_or(rest.len(), |e| e + 1)];
        let url = tag.strip_prefix("[url=").and_then(|t| t.strip_suffix(']'));
        let fine = OWN.contains(&tag)
            || url.is_some_and(|u| u.starts_with("http") && !u.contains(['[', ' ']) && !u.chars().any(char::is_control));
        if !fine {
            out.push(tag.to_string());
        }
    }
    out
}

/// Nothing a user, a mod folder or a page writes turns into a tag on the Nexus page.
#[test]
fn the_nexus_page_text_has_no_tags_but_its_own() {
    let f = build("check-bb");
    let (folder, generator) = ("[b]Bold[b] Mod [RMB SPID]", "[X] DynDOLOD Output");
    write(&f.mods.join(folder).join("meta.ini"), "[General]\r\nmodid=1100\r\nversion=1.0 [beta]\r\n");
    write(&f.mods.join(generator).join("DynDOLOD.esp"), tes4(false, false, &["Skyrim.esm"]));
    let list = modlist(&f).replacen("+Hand Made\r\n", &format!("+{generator}\r\n+{folder}\r\n+Hand Made\r\n"), 1);
    fs::write(f.profile.join("modlist.txt"), list).unwrap();
    let (core, _log) = open(&f);
    let mut o = opts();
    o.name = "Сборка [18+] [/url] [*]".into();
    o.version = "1.0]".into();
    o.author = "[b]Я[/b]".into();
    o.manual_links.insert("Hand Made".into(), "https://example.com/a]b?c=[1]".into());
    // Kept answers: a page and a file whose names carry tags too.
    let mut cache = CheckCache::default();
    cache.put(
        1000,
        doryx_nexus::recipe_check::PageAnswer {
            page: Some(doryx_nexus::recipe_check::PageInfo { name: "Moon [url=x]Menus[/url]".into(), status: None, adult: false }),
            files: vec![doryx_nexus::recipe_check::PageFile {
                file_id: 5001,
                name: "Main [*] file".into(),
                version: Some("2.0 [b]".into()),
                kind: doryx_nexus::recipe_check::FileKind::Main,
                date: Some(file_date(5001)),
                uri: String::new(),
                sqid: None,
                bytes: None,
            }],
        },
        doryx_nexus::now_secs(),
    );
    write(&cache_file(&f), serde_json::to_vec(&cache).unwrap());
    let out = f.out.join("r.dxrecipe");
    let page = core.export_recipe(&o, &out.display().to_string()).unwrap().nexus_page;
    assert_eq!(foreign_tags(&page), Vec::<String>::new(), "{page}");
    let lines: Vec<&str> = page.lines().collect();
    assert_eq!(lines[0], "[size=5][b]Сборка (18+) (/url) (*)[/b][/size]");
    assert_eq!(lines[1], "Версия 1.0) · автор (b)Я(/b)");
    for line in [
        "[*][url=https://www.nexusmods.com/skyrimspecialedition/mods/1100](b)Bold(b) Mod (RMB SPID)[/url] 1.0 (beta)",
        "[*][url=https://www.nexusmods.com/skyrimspecialedition/mods/1000]Moon (url=x)Menus(/url) — Main (*) file[/url] 2.0 (b)",
        "[*][url=https://example.com/a%5Db?c=%5B1%5D]Hand Made[/url]",
        "[b]Пересобрать после установки (1):[/b] (X) DynDOLOD Output.",
    ] {
        assert!(lines.contains(&line), "{line}\n{page}");
    }
    // An address with a space or a control character keeps the tag whole too.
    use crate::recipes::export::{bb_text, bb_url};
    assert_eq!(bb_url(" https://example.com/a b\tc]d "), "https://example.com/a%20b%09c%5Dd");
    assert_eq!(bb_url("https://пример.рф/путь"), "https://пример.рф/путь");
    assert_eq!(bb_text("a\nb[c]"), "a b(c)");
    drop(core);
    cleanup(&f);
}

#[test]
fn statuses_of_a_page_in_russian() {
    use crate::recipes::check::unpublished_note;
    for (status, what) in [
        ("hidden", "скрыта автором"),
        ("Removed", "удалена"),
        ("wastebinned", "удалена в корзину"),
        ("under_moderation", "на проверке у модераторов"),
        ("not_published", "ещё не опубликована"),
        ("publish_with_game", "ждёт выхода игры на Nexus"),
        (" archived_by_staff ", "состояние на Nexus: «archived_by_staff»"),
    ] {
        assert_eq!(unpublished_note(status), format!("Страница не опубликована ({what}): игрок её не откроет."));
    }
}

/// Kept answers made by hand: no server, no key.
#[test]
fn long_pages_and_picks_without_a_version() {
    use doryx_nexus::recipe_check::{FileKind, PageAnswer, PageFile, PageInfo};
    let f = build("check-long");
    let (core, _log) = open(&f);
    let file = |id: i64, name: &str, kind: FileKind| PageFile {
        file_id: id,
        name: name.into(),
        version: None,
        kind,
        date: Some(file_date(id)),
        uri: String::new(),
        sqid: None,
        bytes: None,
    };
    // Lantern's archive (its upload time is file 5011's) is archived, Nexus names it by a storage
    // path; the newer file of its title is older than forty current ones.
    let mut files = vec![
        PageFile { uri: storage(5011), ..file(5011, "Lantern", FileKind::Archived) },
        file(6000, "Lantern", FileKind::Main),
        file(4000, "Lantern", FileKind::Optional),
    ];
    files.extend((0..40).map(|i| file(7000 + i, "Extra", FileKind::Optional)));
    files.push(file(5000, "Gone Extra", FileKind::Archived));
    let mut cache = CheckCache::default();
    let page = |files| PageAnswer {
        page: Some(PageInfo { name: "Lantern".into(), status: None, adult: false }),
        files,
    };
    cache.put(1001, page(files), doryx_nexus::now_secs());
    write(&cache_file(&f), serde_json::to_vec(&cache).unwrap());
    let mut o = opts();
    let c = core.get_recipe_check(&o).unwrap();
    let l = row(&c, "Lantern");
    assert_eq!(short(l), (State::Archived, Some(How::ArchiveName), Some(5011), Some(6000)), "an older one of the title is none");
    assert_eq!(l.file.as_ref().map(|x| x.file_name.as_str()), Some(""), "a storage path is no archive name");
    let ids = option_ids(l);
    assert_eq!((ids.len(), ids[0], ids[1], ids[29]), (30, 5011, 7039, 6000), "the suggestion is among them");
    assert!(!ids.contains(&5000), "an archived file that does not fit is no option");
    // Found by its archive's name, the file has none from Nexus: the build's own goes along; the
    // kept answer stays as Nexus gave it.
    let out = f.out.join("r.dxrecipe");
    core.export_recipe(&o, &out.display().to_string()).unwrap();
    let (s, _, _) = recipe(&out);
    let own = format!("Renamed-1001-1-0-{}.zip", file_date(5011));
    assert_eq!((&s["Lantern"]["fileId"], &s["Lantern"]["fileName"], &s["Lantern"]["state"]), (&json!(5011), &json!(own), &json!("archived")));
    assert_eq!(read_cache(&f).pages[&1001].answer.files[0].uri, storage(5011));
    // A picked file without a name, version and size: the build's are another file's.
    o.files.insert("Lantern".into(), 7020);
    let res = core.export_recipe(&o, &out.display().to_string()).unwrap();
    let (s, _, _) = recipe(&out);
    assert_eq!(
        s["Lantern"],
        json!({"type": "nexus", "modId": 1001, "fileId": 7020, "fileName": null, "version": null, "size": null, "md5": null, "policy": "exact", "found": "user", "state": "ok", "pageName": "Lantern"})
    );
    assert!(res.nexus_page.contains("mods/1001]Lantern[/url]\n"), "{}", res.nexus_page);
    drop(core);
    cleanup(&f);
}

/// The owner's build: how many pages and requests a check of the addon and of the whole profile
/// needs. Planned from a scan alone (no core, so not even DXMod's history is written), nothing is
/// asked and no key is read.
/// `tools/dev.cmd cargo test -p doryx-app --lib -- --ignored --nocapture real_build_recipe_check_estimate`
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_recipe_check_estimate() {
    use crate::recipes::{check, copies, plan, scan};
    const INSTANCE: &str = "D:/TrueAE/TRUEAE_V54_EXT";
    const PROFILE: &str = "V5.4 NO-LORE";
    let input = scan::ScanInput {
        instance: Arc::new(doryx_core::Instance::open(INSTANCE).unwrap()),
        profile: PROFILE.into(),
        runtime: None,
        regen: HashMap::new(),
    };
    let (key, stamps) = scan::key(&input);
    let walk = scan::Walk { progress: &|_, _| {}, cancelled: &|| false };
    let scanned = scan::scan(&input, key, &stamps, &mut scan::FactsCache::new(), &walk).unwrap();
    let mut o = opts();
    o.profile = PROFILE.into();
    for (scope, only_enabled) in [(RecipeScope::Addon, false), (RecipeScope::Addon, true), (RecipeScope::Full, false), (RecipeScope::Full, true)] {
        o.scope = scope;
        o.only_enabled = only_enabled;
        let run = copies::Run { cancelled: &|| false, progress: &|_, _, _| {} };
        let plan = plan::plan(&scanned, &o, &run).unwrap();
        let t = Instant::now();
        let c = check::check(&plan, &o, &CheckCache::default(), None, false, doryx_nexus::now_secs());
        let ms = t.elapsed().as_millis();
        let linked: Vec<_> = plan.rows.iter().filter(|r| r.decision == Dec::Link).filter_map(|r| r.nexus.as_ref()).collect();
        let ids = linked.iter().filter(|n| n.file_id.is_some()).count();
        let named = linked.iter().filter(|n| n.file_id.is_none() && n.file_name.is_some()).count();
        let versions = linked
            .iter()
            .filter(|n| n.file_id.is_none() && n.file_name.is_none())
            .filter(|n| n.version.as_deref().is_some_and(|v| !doryx_nexus::text::is_date_version(v)))
            .count();
        println!(
            "{scope:?}{}: {} links on {} pages → {} requests ({} presses of {}): file id {ids}, archive name {named}, version only {versions}, nothing {}; {ms} ms",
            if only_enabled { " (enabled only)" } else { "" },
            c.rows.len(),
            c.pages,
            c.requests_needed,
            c.requests_needed.div_ceil(rc::RUN_REQUESTS),
            rc::RUN_REQUESTS,
            linked.len() - ids - named - versions,
        );
        assert!(c.rows.iter().all(|r| r.state == State::Unchecked));
    }
}
