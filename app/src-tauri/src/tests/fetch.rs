//! «Докачать недостающее» (`planFetchMissing`) and the stage-B `nexus` hint on synthetic
//! instances against the loopback Nexus look-alike (`doryx_nexus::mock`): no account / free /
//! Premium, the starter pack's exact file for 1.6.1170, one main file or a choice, LoversLab →
//! manual with its page, disabled → enable, optional items unticked, the guards' texts, offline,
//! the Nexus page's requirements (API v2) as plan items and hints, and the caches (one request
//! per mod). The key goes to a TEST credential target only; no real network.

use super::*;

use std::io::Write as _;
use std::sync::atomic::{AtomicU32, Ordering};

use doryx_insight::pex::{PLAIN, write_with_calls};
use doryx_nexus::credentials;
use doryx_nexus::mock::{MockConfig, MockFile, MockMod, MockServer};

use crate::helper::fetch::{FetchAction, FetchPlan, FetchPlanItem, FetchSource};
use crate::helper::{EV_INSTALL_HINTS, HelperMode, InstallHelperSettings, InstallHints, Severity};

const KEY: &str = "mock-api-key-0001";

/// A per-test credential target; deleted on drop.
struct TestTarget(String);

impl TestTarget {
    fn new(tag: &str) -> TestTarget {
        static N: AtomicU32 = AtomicU32::new(0);
        let t = format!("{}-apptest-{tag}-{}-{}", credentials::KEY_TARGET, std::process::id(), N.fetch_add(1, Ordering::SeqCst));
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

fn zip_of(path: &Path, files: &[(&str, &[u8])]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in files {
        w.start_file(*name, opts).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap();
}

const README: &[u8] = b"Needy Mod\n\nREQUIREMENTS\n- PapyrusUtil SE\n- iWant Widgets\n- OSL Aroused\n\nOPTIONAL\n- Custom Skills Framework\n";

/// A mod that needs PapyrusUtil (a script calls `StorageUtil`), a disabled master (`Off.esp` of
/// «Off Mod»), a master nobody has (`Gone.esm`), and by its README iWant Widgets, OSL Aroused and
/// (optional) Custom Skills.
fn needy(f: &Fake) -> PathBuf {
    let a = f.inst.join("downloads").join("Needy Mod-v1.0.zip");
    let script = write_with_calls("NeedyQuest", "Quest", &[("OnInit", PLAIN, &["StorageUtil.SetIntValue"])], 5);
    zip_of(
        &a,
        &[
            ("Needy.esp", &tes4(false, false, &["Skyrim.esm", "Off.esp", "Gone.esm"])),
            ("Scripts/NeedyQuest.pex", &script),
            ("README.txt", README),
        ],
    );
    a
}

fn mock_file(mod_id: i64, file_id: i64, name: &str, category_id: i64, size: usize) -> MockFile {
    MockFile {
        mod_id,
        file_id,
        name: name.into(),
        file_name: format!("{name}-{mod_id}-1-0.7z"),
        version: "1.0".into(),
        category_id,
        data: vec![5u8; size],
    }
}

fn mock_mod(id: i64, name: &str) -> MockMod {
    MockMod { mod_id: id, name: name.into(), version: "1.0".into(), category_id: 1, author: "Author".into(), summary: String::new() }
}

/// PapyrusUtil (the pack's 1.6.1170 file and an old one), iWant Widgets (two main files),
/// Custom Skills (one main file), and the archive's own page (mod 500).
fn mock() -> MockServer {
    let s = MockServer::start(MockConfig::default());
    s.add_mod(mock_mod(13048, "PapyrusUtil SE - Modders Scripting Utility Functions"));
    s.add_file(mock_file(13048, 462773, "PapyrusUtil AE SE - Scripting Utility Functions 4.6", 1, 2048));
    s.add_file(mock_file(13048, 122686, "PapyrusUtil SE - Scripting Utility Functions 3.9", 4, 1024));
    s.add_mod(mock_mod(36457, "iWant Widgets"));
    s.add_file(mock_file(36457, 1001, "iWant Widgets", 1, 3000));
    s.add_file(mock_file(36457, 1002, "iWant Widgets Lite", 1, 2500));
    s.add_mod(mock_mod(41780, "Custom Skills Framework"));
    s.add_file(mock_file(41780, 2001, "Custom Skills Framework", 1, 4000));
    s.add_file(mock_file(41780, 2000, "Custom Skills Framework old", 4, 4000));
    s.add_mod(mock_mod(500, "Paged Mod"));
    s.set_requirements(
        500,
        &[(13048, "PapyrusUtil SE", "Required."), (41780, "Custom Skills Framework", "Optional, for the skill tree."), (0, "OSL Aroused", ""), (30379, "Skyrim Script Extender (SKSE64)", "")],
    );
    s
}

fn item<'a>(p: &'a FetchPlan, id: &str) -> &'a FetchPlanItem {
    p.items.iter().find(|i| i.requirement_id == id).unwrap_or_else(|| panic!("{id} not in {:#?}", p.items))
}

fn set_runtime(core: &Core) {
    core.with_session_mut(|s| {
        s.game_version = Some("1.6.1170.0".into());
        Ok(())
    })
    .unwrap();
}

fn plan(core: &Core, a: &Path) -> FetchPlan {
    core.plan_fetch_missing(&a.display().to_string(), None).unwrap()
}

#[test]
fn without_an_account_and_the_guards() {
    let f = fake_instance("fetch-none");
    let a = needy(&f);
    let (core, _log) = open(&f);
    set_runtime(&core);
    let p = plan(&core, &a);
    assert_eq!((p.account, p.blocked.as_deref(), p.session.as_deref()), ("none", None, None));
    // Disabled master of «Off Mod»: enable it.
    let off = item(&p, "master:Off.esp");
    assert_eq!((off.action, off.enable_mod_id, off.source, off.selected), (FetchAction::Enable, Some(id_of(&core, "Off Mod")), None, true));
    // PapyrusUtil: the starter pack's exact file for 1.6.1170 (no request, no account needed to plan).
    let pu = item(&p, "papyrusutil");
    assert_eq!((pu.action, pu.source, pu.mod_id), (FetchAction::DownloadInstall, Some(FetchSource::StarterPack), Some(13048)));
    assert_eq!(pu.file.as_ref().map(|f| (f.file_id, f.name.as_str())), Some((462773, "PapyrusUtil AE SE - Scripting Utility Functions 4.6")));
    assert!(pu.reason.contains("1.6.1170") && pu.reason.contains("стартового набора") && !pu.reason.contains("changelog"), "{}", pu.reason);
    assert_eq!(pu.url.as_deref(), Some("https://www.nexusmods.com/skyrimspecialedition/mods/13048?tab=files"));
    assert!(!p.items.iter().any(|i| i.requirement_id.starts_with("readme:papyrusutil")), "the README line is the same need");
    // A master nobody provides: manual, no page.
    let gone = item(&p, "master:Gone.esm");
    assert_eq!((gone.action, gone.url.as_deref()), (FetchAction::Manual, None));
    assert!(gone.reason.contains("Gone.esm"), "{}", gone.reason);
    // iWant Widgets is on Nexus, but no account: manual with the Nexus page.
    let iw = item(&p, "readme:iwant widgets");
    assert_eq!((iw.action, iw.mod_id), (FetchAction::Manual, Some(36457)));
    assert!(iw.reason.contains("Nexus не подключён"), "{}", iw.reason);
    // OSL Aroused only in the README, not on Nexus (a pending entry of the table, so not matched
    // for sure): no plan item — the README hint asks to check it (review fixes 2).
    assert!(!p.items.iter().any(|i| i.requirement_id == "readme:osl aroused"), "{:#?}", p.items);
    // An optional mod that cannot be downloaded without an account is not listed.
    assert!(!p.items.iter().any(|i| i.optional), "{:#?}", p.items);
    // Order: enable, download, manual; required ones are ticked.
    let actions: Vec<FetchAction> = p.items.iter().map(|i| i.action).collect();
    assert_eq!(actions[..2], [FetchAction::Enable, FetchAction::DownloadInstall]);
    assert!(actions[2..].iter().all(|a| *a == FetchAction::Manual));
    assert!(p.items.iter().all(|i| i.selected));
    assert_eq!(p.total_bytes, 0, "the pack's file size is not known without Nexus");
    // The contract's JSON.
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["account"], "none");
    assert_eq!(v["items"][1]["action"], "download-install");
    assert_eq!(v["items"][1]["source"], "starter-pack");
    assert_eq!(v["items"][1]["file"]["fileId"], 462773);
    assert_eq!(v["items"][0]["enableModId"], id_of(&core, "Off Mod"));
    for k in ["requirementId", "name", "action", "source", "optional", "selected", "modId", "modName", "file", "files", "enableModId", "reason", "url"] {
        assert!(v["items"][0].get(k).is_some(), "{k}");
    }
    for k in ["archive", "session", "items", "account", "totalBytes", "blocked"] {
        assert!(v.get(k).is_some(), "{k}");
    }
    // The install guards' own texts.
    assert!(core.events.try_begin_launch("тест"));
    assert!(plan(&core, &a).blocked.is_some_and(|b| b.contains("запущена игра или инструмент")));
    core.events.set_game(GameState::Idle);
    core.timeline.restoring.store(true, Ordering::SeqCst);
    assert!(plan(&core, &a).blocked.is_some_and(|b| b.starts_with("Идёт откат сборки")));
    core.timeline.restoring.store(false, Ordering::SeqCst);
    let hold = "Примерка «Тест»: «Оставить» не доведено после сбоя. Откройте сборку заново.";
    *lock(&core.tryon.hold) = Some(hold.into());
    assert_eq!(plan(&core, &a).blocked.as_deref(), Some(hold));
    *lock(&core.tryon.hold) = None;
    lock(&core.dedup.st).busy = Some("applying");
    assert!(plan(&core, &a).blocked.is_some_and(|b| b.contains("складом")));
    lock(&core.dedup.st).busy = None;
    assert_eq!(plan(&core, &a).blocked, None);
    // Read-only: nothing was written into the instance.
    assert!(!f.mods.join("PapyrusUtil SE").exists() && dxmod_only_timeline(&f.inst));
    drop(core);
    cleanup(&f);
}

#[test]
fn free_and_premium_accounts_one_request_per_mod_and_offline() {
    let f = fake_instance("fetch-free");
    let a = needy(&f);
    let server = mock();
    let target = TestTarget::new("fetch-free");
    let (core, _log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    set_runtime(&core);
    assert!(!core.set_nexus_api_key(KEY).unwrap().is_premium);
    let p = plan(&core, &a);
    assert_eq!((p.account, p.blocked.as_deref()), ("free", None));
    // The pack's file with its size from the files list.
    let pu = item(&p, "papyrusutil");
    assert_eq!((pu.action, pu.source), (FetchAction::DownloadInstall, Some(FetchSource::StarterPack)));
    let file = pu.file.clone().unwrap();
    assert_eq!((file.file_id, file.size_bytes, file.category.as_str()), (462773, Some(2048), "main"));
    // Two main files that name no game version: the owner chooses.
    let iw = item(&p, "readme:iwant widgets");
    assert_eq!((iw.action, iw.source, iw.mod_id), (FetchAction::ChooseFile, Some(FetchSource::Frameworks), Some(36457)));
    assert_eq!(iw.files.iter().map(|f| f.file_id).collect::<Vec<_>>(), [1001, 1002]);
    assert!(iw.file.is_none() && iw.reason.contains("выберите"), "{}", iw.reason);
    // Optional: listed (it can be downloaded), unticked, its one main file.
    let cs = item(&p, "readme:custom skills framework");
    assert_eq!((cs.action, cs.optional, cs.selected), (FetchAction::DownloadInstall, true, false));
    assert_eq!(cs.file.as_ref().map(|f| f.file_id), Some(2001));
    assert_eq!(p.items.last().unwrap().requirement_id, cs.requirement_id, "optional ones last");
    // OSL Aroused only in the README: still no item.
    assert!(!p.items.iter().any(|i| i.requirement_id == "readme:osl aroused"));
    // Only ticked downloads with a known size count.
    assert_eq!(p.total_bytes, 2048);
    let files_requests = |id: i64| server.count(&format!("/mods/{id}/files.json"));
    assert_eq!((files_requests(13048), files_requests(36457), files_requests(41780)), (1, 1, 1));
    // A second plan: the cache answers.
    let p2 = plan(&core, &a);
    assert_eq!(p2, p);
    assert_eq!((files_requests(13048), files_requests(36457), files_requests(41780)), (1, 1, 1));
    // Premium.
    server.set(|c| c.premium = true);
    assert!(core.set_nexus_api_key(KEY).unwrap().is_premium);
    assert_eq!(plan(&core, &a).account, "premium");
    // Nexus gone: a download item needs it, so the plan is blocked with the usual text.
    lock(&core.helper.nexus.files).clear();
    drop(server);
    let p = plan(&core, &a);
    assert_eq!(p.blocked.as_deref(), Some(doryx_nexus::NexusError::Offline.to_string().as_str()), "{:?}", p.blocked);
    assert_eq!(item(&p, "papyrusutil").file.as_ref().map(|f| f.file_id), Some(462773), "the pack's file is still known");
    drop(core);
    drop(target);
    cleanup(&f);
}

/// A loopback «Nexus» that answers every request with 503.
fn server_503() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let _ = std::io::Read::read(&mut c, &mut buf);
            let _ = c.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    base
}

/// Review fixes 2: Nexus out of reach while the key is checked (no connection, a 5xx) is «нет
/// связи», not «не подключён»: the last known account stays (Premium), the items say there is no
/// connection, a download item blocks with the usual text; «Nexus не подключён» only without a
/// key; with no account ever known the account is `none`.
#[test]
fn offline_or_a_server_error_is_no_connection_not_no_account() {
    let f = fake_instance("fetch-offline");
    let a = needy(&f);
    let server = mock();
    server.set(|c| c.premium = true);
    let target = TestTarget::new("fetch-offline");
    let (core, _log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    set_runtime(&core);
    assert!(core.set_nexus_api_key(KEY).unwrap().is_premium);
    let offline_text = doryx_nexus::NexusError::Offline.to_string();
    // A 5xx while checking the key, then no connection at all (a port nobody listens on).
    let dead = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}/v1", l.local_addr().unwrap())
    };
    for base in [server_503(), dead] {
        core.nexus.retarget_for_test(&base);
        lock(&core.helper.nexus.files).clear();
        let p = plan(&core, &a);
        assert_eq!(p.account, "premium", "{base}: the last known account");
        assert_eq!(p.blocked.as_deref(), Some(offline_text.as_str()), "{base}");
        let iw = item(&p, "readme:iwant widgets");
        assert_eq!((iw.action, iw.mod_id), (FetchAction::Manual, Some(36457)));
        assert!(iw.reason.starts_with(&offline_text) && !iw.reason.contains("не подключён"), "{}", iw.reason);
        let acc = core.get_nexus_account().unwrap();
        assert!(acc.is_premium && acc.error.is_some(), "{acc:?}");
    }
    // No account ever known (a fresh key check against a failing server): `none`, still «нет связи».
    core.nexus.use_test_server(&server_503(), &target.0);
    let p = plan(&core, &a);
    assert_eq!((p.account, p.blocked.as_deref()), ("none", Some(offline_text.as_str())));
    assert!(item(&p, "readme:iwant widgets").reason.starts_with(&offline_text));
    drop(core);
    drop(server);
    drop(target);
    cleanup(&f);
}

/// README lines of a real WIP archive (Estrus Chaurus Reforged 0.1.1, BaboDialogue OStim
/// Edition): on a build that has SKSE64, Address Library, RaceMenu, SkyUI and XPMSE nothing is
/// planned, and lines DXMod cannot place (a mod named in its own words) are neither «нет» in
/// the README hint nor «найдите сами» in the plan.
#[test]
fn installed_or_unplaced_readme_items_are_never_planned() {
    let f = fake_instance("fetch-readme-estrus");
    let m = &f.mods;
    write(&m.join(r"BASE - Address Library\SKSE\Plugins\versionlib-1-6-1170-0.bin"), "db");
    write(&m.join(r"BASE - RaceMenu\RaceMenu.esp"), tes4(false, false, &["Skyrim.esm"]));
    write(&m.join(r"BASE - RaceMenu\SKSE\Plugins\skee64.dll"), "dll");
    write(&m.join(r"BASE - SkyUI\SkyUI_SE.esp"), tes4(false, false, &["Skyrim.esm"]));
    write(&m.join(r"BASE - XP32 Maximum Skeleton Special Extended\XPMSE.esp"), tes4(false, false, &["Skyrim.esm"]));
    let list = fs::read_to_string(f.profile.join("modlist.txt")).unwrap();
    let added = "+BASE - XP32 Maximum Skeleton Special Extended\r\n+BASE - SkyUI\r\n+BASE - RaceMenu\r\n+BASE - Address Library\r\n";
    write(&f.profile.join("modlist.txt"), list.replacen("+Tools Mod\r\n", &format!("+Tools Mod\r\n{added}"), 1));
    let plugins = fs::read_to_string(f.profile.join("plugins.txt")).unwrap();
    write(&f.profile.join("plugins.txt"), format!("{plugins}*RaceMenu.esp\r\n*SkyUI_SE.esp\r\n*XPMSE.esp\r\n"));
    let readme = "Estrus Chaurus Reforged  (W.I.P.)\n=================================\n\n\
REQUIREMENTS\n------------\n\
- Skyrim Special Edition / Anniversary Edition\n\
- SKSE64 and Address Library\n\
- Estrus - OStim Edition 0.2.2 or newer (the tentacle, machine and creature\n  scenes and the birth pose)\n\
- RaceMenu (for the body changes)\n\
- An XPMSE-style skeleton (belly, breast and butt bones)\n\
- SkyUI (for the MCM)\n\
- BakaFactory animations converted for OStim\n\n\
INSTALL\n-------\n1. Install this archive with your mod manager.\n";
    let a = f.inst.join("downloads").join("Estrus_Chaurus_Reforged-v0.1.1.zip");
    zip_of(&a, &[("EstrusChaurusReforged.esp", &tes4(false, false, &["Skyrim.esm"])), ("README.txt", readme.as_bytes())]);
    let (core, _log) = open(&f);
    set_runtime(&core);
    let p = plan(&core, &a);
    assert!(!p.items.iter().any(|i| i.requirement_id.starts_with("readme:")), "{:#?}", p.items);
    // The README hint: found ones and «не нашёл по именам», never «нет SkyUI».
    let mut h = core.get_install_hints(&a.display().to_string(), None).unwrap();
    if h.pending {
        assert!(core.wait_install_hints(Duration::from_secs(30)));
        h = core.get_install_hints(&a.display().to_string(), None).unwrap();
    }
    let r = h.hints.iter().find(|x| x.id == "readme|requirements").expect("the README hint");
    assert!(!r.title.contains("нет ") && r.title.contains("проверьте"), "{} / {}", r.title, r.text);
    let (have, unsure) = r.text.split_once("Не нашёл по именам:").unwrap_or_else(|| panic!("{}", r.text));
    for name in ["SKSE64", "Address Library", "RaceMenu", "SkyUI", "An XPMSE-style skeleton"] {
        assert!(have.contains(name) && !unsure.contains(name), "{name}: {}", r.text);
    }
    for name in ["Estrus", "BakaFactory animations converted for OStim"] {
        assert!(unsure.contains(name), "{name}: {}", r.text);
    }
    drop(core);
    cleanup(&f);
}

fn events(log: &EventLog, name: &str) -> Vec<Value> {
    lock(log).iter().filter(|(n, _)| n == name).map(|(_, v)| v.clone()).collect()
}

fn nexus_hint<'a>(h: &'a InstallHints, id: &str) -> Option<&'a crate::helper::InstallHint> {
    h.hints.iter().find(|x| x.id == id)
}

#[test]
fn the_nexus_page_requirements_as_hints_and_items() {
    let f = fake_instance("fetch-nexus-page");
    let dl = f.inst.join("downloads");
    let a = dl.join("Paged Mod-500-1-0-1763000000.zip");
    zip_of(&a, &[("Paged.esp", &tes4(false, false, &["Skyrim.esm"]))]);
    write(&PathBuf::from(format!("{}.meta", a.display())), "[General]\r\ngameName=SkyrimSE\r\nmodID=500\r\nfileID=9\r\nversion=1.0\r\n");
    let server = mock();
    let target = TestTarget::new("fetch-page");
    let (core, log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    set_runtime(&core);
    core.set_nexus_api_key(KEY).unwrap();
    // Not cached yet: the page is asked in the background, the hints come by the event.
    let h = core.get_install_hints(&a.display().to_string(), None).unwrap();
    assert!(h.pending);
    assert!(nexus_hint(&h, "nexus|13048").is_none());
    assert!(core.wait_install_hints(Duration::from_secs(30)));
    let ev = events(&log, EV_INSTALL_HINTS);
    let last = ev.last().unwrap();
    let hs = last["hints"].as_array().unwrap();
    let pu = hs.iter().find(|x| x["id"] == "nexus|13048").expect("PapyrusUtil from the Nexus page");
    assert_eq!((pu["kind"].as_str(), pu["step"].as_str(), pu["severity"].as_str()), (Some("nexus"), Some("needs"), Some("warning")));
    assert_eq!(pu["text"], "На странице Nexus указано: нужен «PapyrusUtil SE» — в сборке нет.");
    assert_eq!(pu["action"]["url"], "https://www.nexusmods.com/skyrimspecialedition/mods/13048");
    let cs = hs.iter().find(|x| x["id"] == "nexus|41780").unwrap();
    assert_eq!(cs["severity"], "info", "the author calls it optional");
    let osl = hs.iter().find(|x| x["id"] == "nexus|osl aroused").unwrap();
    assert!(osl["action"]["url"].as_str().is_some_and(|u| u.contains("loverslab.com")));
    assert!(!hs.iter().any(|x| x["id"] == "nexus|30379"), "SKSE64 is in the build (modid 30379)");
    assert_eq!(server.count("/v2/graphql"), 1);
    // Cached: inline, no second request.
    let h = core.get_install_hints(&a.display().to_string(), None).unwrap();
    let pu = nexus_hint(&h, "nexus|13048").unwrap();
    assert_eq!((pu.severity, pu.always_shown), (Severity::Warning, false));
    assert_eq!(server.count("/v2/graphql"), 1);
    assert!(core.wait_install_hints(Duration::from_secs(30)));
    // The plan from the same answer: PapyrusUtil from the pack, Custom Skills optional, OSL manual.
    let p = plan(&core, &a);
    assert_eq!(server.count("/v2/graphql"), 1);
    let pu = item(&p, "nexus:13048");
    assert_eq!((pu.action, pu.source, pu.file.as_ref().map(|f| f.file_id)), (FetchAction::DownloadInstall, Some(FetchSource::StarterPack), Some(462773)));
    let cs = item(&p, "nexus:41780");
    assert_eq!((cs.action, cs.optional, cs.selected), (FetchAction::DownloadInstall, true, false));
    let osl = item(&p, "nexus:osl aroused");
    assert_eq!(osl.action, FetchAction::Manual);
    assert!(osl.url.as_deref().is_some_and(|u| u.contains("loverslab.com")));
    assert!(!p.items.iter().any(|i| i.requirement_id == "nexus:30379"));
    // A Nexus requirement the framework table does not know: its page's own files.
    server.add_mod(mock_mod(501, "Odd Mod"));
    server.set_requirements(501, &[(777, "Rare Framework", "")]);
    server.add_mod(mock_mod(777, "Rare Framework"));
    server.add_file(mock_file(777, 7001, "Rare Framework AE", 1, 500));
    server.add_file(mock_file(777, 7002, "Rare Framework SE 1.5.97", 1, 500));
    let b = dl.join("Odd Mod-501-1-0-1763000001.zip");
    zip_of(&b, &[("Odd.esp", &tes4(false, false, &["Skyrim.esm"]))]);
    write(&PathBuf::from(format!("{}.meta", b.display())), "[General]\r\ngameName=SkyrimSE\r\nmodID=501\r\nfileID=9\r\n");
    let p = plan(&core, &b);
    let rare = item(&p, "nexus:777");
    assert_eq!((rare.action, rare.source, rare.file.as_ref().map(|f| f.file_id)), (FetchAction::DownloadInstall, Some(FetchSource::NexusRequirements), Some(7001)));
    assert!(rare.reason.contains("1.6.1170"), "{}", rare.reason);
    assert_eq!(server.count("/v2/graphql"), 2);
    // «nexusLookups» off: the page is not asked.
    core.set_install_helper_settings(InstallHelperSettings { mode: HelperMode::Beginner, nexus_lookups: false }).unwrap();
    let c = dl.join("Quiet Mod-502-1-0-1763000002.zip");
    zip_of(&c, &[("Quiet.esp", &tes4(false, false, &["Skyrim.esm"]))]);
    write(&PathBuf::from(format!("{}.meta", c.display())), "[General]\r\ngameName=SkyrimSE\r\nmodID=500\r\nfileID=9\r\n");
    lock(&core.helper.nexus.reqs).clear();
    let h = core.get_install_hints(&c.display().to_string(), None).unwrap();
    assert!(!h.hints.iter().any(|x| x.kind == "nexus"));
    let _ = plan(&core, &c);
    assert!(core.wait_install_hints(Duration::from_secs(30)));
    assert_eq!(server.count("/v2/graphql"), 2, "no request with nexusLookups off");
    drop(core);
    drop(target);
    cleanup(&f);
}
