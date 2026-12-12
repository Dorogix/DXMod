//! Nexus wiring against the loopback mock (`doryx_nexus::mock`): the key goes to a TEST
//! credential target (removed afterwards), the API base is the mock. An nxm link is checked,
//! downloaded into the instance's downloads folder with an MO2 `.meta`, listed by
//! `listDownloads` and installed; events, the summary task, the Premium refusal and the
//! update check. No real network, no real key, never the real `DXMod/NexusApiKey`.

use super::*;

use std::io::Write as _;
use std::sync::atomic::{AtomicU32, Ordering};

use doryx_nexus::credentials;
use doryx_nexus::mock::{MockConfig, MockFile, MockMod, MockServer};
use doryx_nexus::{DownloadState, error::LINK_EXPIRED, error::PREMIUM_ONLY};

use crate::events::{EV_DOWNLOAD_JOBS, EV_DOWNLOADS_CHANGED};
use crate::install::{InstallModeArg, InstallRequest};
use crate::nexus::{TASK_DOWNLOADS, TASK_UPDATES_DONE};

const KEY: &str = "mock-api-key-0001";

/// A per-test credential target; deleted on drop (asserted gone).
struct TestTarget(String);

impl TestTarget {
    fn new(tag: &str) -> TestTarget {
        static N: AtomicU32 = AtomicU32::new(0);
        let t = format!(
            "{}-apptest-{tag}-{}-{}",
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

fn mod_zip() -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        w.start_file("MockRoads.esp", opts).unwrap();
        w.write_all(&tes4(false, false, &["Skyrim.esm"])).unwrap();
        w.start_file("textures/mock/road.dds", opts).unwrap();
        w.write_all(&vec![7u8; 40_000]).unwrap();
        w.finish().unwrap();
    }
    buf.into_inner()
}

fn mock() -> MockServer {
    let s = MockServer::start(MockConfig::default());
    s.add_mod(MockMod {
        mod_id: 266,
        name: "Mock Roads".into(),
        version: "1.1".into(),
        category_id: 51,
        author: "Mock Author".into(),
        summary: "Roads".into(),
    });
    s.add_file(MockFile {
        mod_id: 266,
        file_id: 1000,
        name: "Mock Roads Main".into(),
        file_name: "Mock Roads-266-1-1.zip".into(),
        version: "1.1".into(),
        category_id: 1,
        data: mod_zip(),
    });
    s.add_mod(MockMod {
        mod_id: 30379,
        name: "SKSE64".into(),
        version: "2.2.8".into(),
        category_id: 39,
        author: "ianpatt".into(),
        summary: "Script extender".into(),
    });
    s
}

/// A resolver / listener for a second, read-only look at the saved queue.
struct NoResolver;
impl doryx_nexus::Resolver for NoResolver {
    fn resolve(&self, _: &doryx_nexus::ResolveRequest) -> doryx_nexus::Result<doryx_nexus::Resolved> {
        Err(doryx_nexus::NexusError::Offline)
    }
}
struct NoListener;
impl doryx_nexus::Listener for NoListener {
    fn jobs(&self, _: &[doryx_nexus::DownloadJob]) {}
    fn downloads_changed(&self) {}
}

fn link(file: i64, user: i64, expires: i64) -> String {
    format!(
        "nxm://skyrimspecialedition/mods/266/files/{file}?key=mock-nxm-key&expires={expires}&user_id={user}"
    )
}

fn events_named(log: &EventLog, name: &str) -> Vec<Value> {
    lock(log)
        .iter()
        .filter(|(n, _)| n == name)
        .map(|(_, v)| v.clone())
        .collect()
}

#[test]
fn key_check_nxm_download_meta_and_install() {
    let f = fake_instance("nexus-flow");
    fs::create_dir_all(f.inst.join("downloads")).unwrap();
    let server = mock();
    let target = TestTarget::new("flow");
    let (core, log) = new_core(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    let future = doryx_nexus::now_secs() + 3600;

    // No key yet.
    let a = core.get_nexus_account().unwrap();
    assert!(!a.connected && a.name.is_none() && a.error.is_none());
    // A refused key is not stored and never echoed.
    let e = core.set_nexus_api_key("wrong-key-0002").unwrap_err();
    assert!(e.0.contains("401") && !e.0.contains("wrong-key-0002"), "{e}");
    assert!(credentials::load(&target.0).unwrap().is_none());
    // The mock's key is accepted and stored in the test target only.
    let a = core.set_nexus_api_key(&format!("  {KEY}  ")).unwrap();
    assert!(a.connected && !a.is_premium);
    assert_eq!(a.name.as_deref(), Some("MockUser"));
    assert!(a.daily_remaining.is_some() && a.hourly_remaining.is_some());
    assert_eq!(
        credentials::load(&target.0).unwrap().as_ref().map(doryx_nexus::ApiKey::expose),
        Some(KEY)
    );
    assert!(core.get_nexus_account().unwrap().connected);

    // Links are checked before anything is queued.
    let e = core.start_nxm_download(&link(1000, 4242, future)).unwrap_err();
    assert!(e.0.contains("не открыта"), "no instance: {e}");
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    let e = core
        .start_nxm_download("nxm://fallout4/mods/1/files/2?key=k&expires=9999999999")
        .unwrap_err();
    assert!(e.0.starts_with("Ссылка для другой игры: fallout4"), "{e}");
    let e = core.start_nxm_download(&link(1000, 4242, 100)).unwrap_err();
    assert_eq!(e.0, LINK_EXPIRED);
    let e = core.start_nxm_download(&link(1000, 7, future)).unwrap_err();
    assert!(e.0.contains("другим аккаунтом"), "{e}");
    // A free account cannot download directly.
    assert_eq!(core.download_nexus_file(266, 1000).unwrap_err().0, PREMIUM_ONLY);
    assert!(core.list_download_jobs().is_empty());

    // The real flow.
    let job = core.start_nxm_download(&link(1000, 4242, future)).unwrap();
    let manager = core.nexus_downloads();
    assert!(manager.wait_idle(Duration::from_secs(30)));
    let done = core
        .list_download_jobs()
        .into_iter()
        .find(|j| j.id == job.id)
        .unwrap();
    assert_eq!(done.state, DownloadState::Done, "{done:?}");
    let archive = f.inst.join("downloads").join("Mock Roads-266-1-1.zip");
    assert_eq!(done.path.as_deref(), Some(archive.to_str().unwrap()));
    assert_eq!(fs::read(&archive).unwrap(), mod_zip());
    // The same file again (another «Mod Manager Download» click): refused with a clear text,
    // no second job, no `1_` copy (MO2 asks «Download again?» here).
    let e = core.start_nxm_download(&link(1000, 4242, future)).unwrap_err();
    assert_eq!(
        e.0,
        "Этот файл уже скачан: «Mock Roads-266-1-1.zip». Удалите его из загрузок, чтобы скачать заново."
    );
    assert_eq!(core.list_download_jobs().len(), 1);
    assert!(!f.inst.join("downloads").join("1_Mock Roads-266-1-1.zip").exists());
    // Events: the queue, the downloads folder, the summary task (gone at the end).
    assert!(!events_named(&log, EV_DOWNLOAD_JOBS).is_empty());
    assert_eq!(events_named(&log, EV_DOWNLOADS_CHANGED).len(), 1);
    let tasks = events_named(&log, EV_TASKS);
    assert!(tasks.iter().any(|t| t.as_array().unwrap().iter().any(|x| x["id"] == TASK_DOWNLOADS)));
    assert!(!core.events.tasks().iter().any(|t| t.id == TASK_DOWNLOADS));
    // Its last snapshot says how the files ended (here: downloaded).
    let snaps: Vec<Value> = tasks
        .iter()
        .flat_map(|t| t.as_array().cloned().unwrap_or_default())
        .filter(|x| x["id"] == TASK_DOWNLOADS)
        .collect();
    assert_eq!(snaps.last().unwrap()["outcome"], "done", "{snaps:?}");
    assert!(snaps[..snaps.len() - 1].iter().all(|x| x["outcome"].is_null()));
    // …and a detail that fits it: the size, never the last «x из y · speed».
    let detail = snaps.last().unwrap()["detail"].as_str().unwrap().to_string();
    assert_eq!(detail, format!("{} Б", fs::metadata(&archive).unwrap().len()), "the file size");
    // Not installed yet.
    assert!(!core.list_download_jobs().iter().any(|j| j.installed));
    // listDownloads sees it with the .meta data.
    let row = core
        .list_downloads()
        .unwrap()
        .into_iter()
        .find(|r| r.file == "Mock Roads-266-1-1.zip")
        .expect("listed");
    assert_eq!((row.nexus_mod_id, row.nexus_file_id), (Some(266), Some(1000)));
    assert_eq!(row.version.as_deref(), Some("1.1"));
    assert_eq!(row.mod_name.as_deref(), Some("Mock Roads"));
    assert!(!row.installed);
    // «Установить» works on it.
    let r = core
        .install_mod(InstallRequest {
            archive: archive.display().to_string(),
            name: "Mock Roads".into(),
            mode: InstallModeArg::New,
            fomod_session: None,
            enable: true,
            section: Some(String::new()),
            version: None,
            card: None,
            bain_packages: None,
        })
        .unwrap();
    assert_eq!(r.plugins, ["MockRoads.esp"]);
    // The download queue shows the archive as installed (.meta installed=true) at once.
    let job_now = core.list_download_jobs().into_iter().find(|j| j.id == job.id).unwrap();
    assert!(job_now.installed, "{job_now:?}");
    let last_jobs = events_named(&log, EV_DOWNLOAD_JOBS).last().cloned().unwrap();
    assert_eq!(last_jobs[0]["installed"], true, "{last_jobs}");
    // A queue loaded again (next start) reads it from the .meta.
    let reloaded = doryx_nexus::DownloadManager::new(
        doryx_nexus::ManagerConfig::new(core.nexus_dir(), "DXMod/test (Windows)".into()),
        std::sync::Arc::new(NoResolver),
        std::sync::Arc::new(NoListener),
    );
    assert!(reloaded.list().iter().any(|j| j.id == job.id && j.installed));
    let meta_ini = fs::read_to_string(f.mods.join(r"Mock Roads\meta.ini")).unwrap();
    assert!(meta_ini.contains("modid=266"), "{meta_ini}");
    assert!(meta_ini.contains("installationFile=Mock Roads-266-1-1.zip"), "{meta_ini}");
    // The mod browser marks it installed.
    let info = core.get_nexus_mod("https://www.nexusmods.com/skyrimspecialedition/mods/266?tab=files").unwrap();
    assert_eq!(info.installed_as, ["Mock Roads"]);
    assert_eq!(info.files.len(), 1);
    // downloads.json and the log never hold the key, the nxm key or the download URL.
    let saved = fs::read_to_string(core.nexus_dir().join("downloads.json")).unwrap();
    let logged = fs::read_to_string(f.base.join(r"dxmod-data\logs\dxmod.log")).unwrap();
    for secret in [KEY, "mock-nxm-key", "signed-cdn-token"] {
        assert!(!saved.contains(secret) && !logged.contains(secret), "{secret} leaked");
    }

    core.forget_nexus_api_key().unwrap();
    assert!(credentials::load(&target.0).unwrap().is_none());
    assert!(!core.get_nexus_account().unwrap().connected);
    assert!(core.start_nxm_download(&link(1000, 4242, future)).unwrap_err().0.contains("не подключён"));
}

#[test]
fn update_check_reports_newer_versions_of_the_build() {
    let f = fake_instance("nexus-updates");
    let server = mock();
    let target = TestTarget::new("updates");
    let (core, log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    assert!(core.check_mod_updates().unwrap_err().0.contains("не подключён"));
    core.set_nexus_api_key(KEY).unwrap();
    let ups = core.check_mod_updates().unwrap();
    assert_eq!(ups.len(), 1, "{ups:?}");
    assert_eq!(ups[0].mod_name, "SKSE64");
    assert_eq!((ups[0].installed.as_deref(), ups[0].latest.as_deref()), (Some("2.2.6"), Some("2.2.8")));
    assert_eq!(ups[0].url, "https://www.nexusmods.com/skyrimspecialedition/mods/30379");
    let notice = core
        .events
        .tasks()
        .into_iter()
        .find(|t| t.id == TASK_UPDATES_DONE)
        .expect("notice");
    assert_eq!(notice.title, "Обновления проверены");
    assert!(notice.detail.unwrap().contains("Проверены все 1 мод с Nexus"));
    // Cached: a second check asks only nothing new of Nexus.
    let before = server.requests().len();
    assert_eq!(core.check_mod_updates().unwrap(), ups);
    assert_eq!(server.requests().len(), before);
    assert_eq!(ups[0].warning, None, "the game version is unknown here");
    drop(log);
}

/// The real test: SKSE on 1.6.1170 got `newestVersion=2.3.1` (a 1.7.104-only build) and USSEP
/// showed 4.3.9c (1.7.99+). Starter-pack mods are looked up like any mod and decided by the
/// pack rules: older than the pack's file → that file; a newer Nexus version of a
/// runtime-specific item whose files are for another game → no update; a newer version of an
/// item with one file for every game (SPID) → a normal update. Another mod whose newest file
/// is only for 1.7 is reported with a warning; an install of a runtime-specific pack mod writes
/// the pack's version as `newestVersion`.
#[test]
fn updates_follow_the_game_version() {
    let f = fake_instance("nexus-updates-rt");
    let m = &f.mods;
    // SKSE 2.2.8 = the pack's file for 1.6.1170.
    write(
        &m.join(r"SKSE64\meta.ini"),
        "[General]\r\nmodid=30379\r\nversion=2.2.8\r\nnewestVersion=2.3.1\r\n",
    );
    for (folder, id, version) in [
        ("Unofficial Skyrim Special Edition Patch", 266, "4.3.6c"),
        ("Spell Perk Item Distributor", 36869, "7.3.3"),
        ("Combat Mod", 99001, "1.0"),
        ("Neutral Mod", 99002, "1.0"),
    ] {
        write(
            &m.join(folder).join("meta.ini"),
            format!("[General]\r\ngameName=SkyrimSE\r\nmodid={id}\r\nversion={version}\r\n"),
        );
    }
    let list = fs::read_to_string(f.profile.join("modlist.txt")).unwrap().replace(
        "+Tools Mod\r\n",
        "+Unofficial Skyrim Special Edition Patch\r\n+Spell Perk Item Distributor\r\n+Combat Mod\r\n\
         +Neutral Mod\r\n+Tools Mod\r\n",
    );
    write(&f.profile.join("modlist.txt"), list);
    fs::create_dir_all(f.inst.join("downloads")).unwrap();
    let server = mock();
    let file = |mod_id: i64, file_id: i64, name: &str, version: &str, cat: i64| MockFile {
        mod_id,
        file_id,
        name: name.into(),
        file_name: format!("{name}-{mod_id}-{file_id}.zip"),
        version: version.into(),
        category_id: cat,
        data: mod_zip(),
    };
    let add_mod = |mod_id: i64, name: &str, version: &str| {
        server.add_mod(MockMod {
            mod_id,
            name: name.into(),
            version: version.into(),
            category_id: 3,
            author: "Mock".into(),
            summary: String::new(),
        })
    };
    // SKSE: the pack's 1.6.1170 file is 2.2.8; Nexus' newest 2.3.1 is a 1.7.104 build.
    add_mod(30379, "SKSE64", "2.3.1");
    server.add_file(file(30379, 792256, "Skyrim Script Extender (SKSE64) Steam", "2.2.8", 4));
    server.add_file(file(30379, 795992, "Skyrim Script Extender (SKSE64) Steam 1.7.104", "2.3.1", 1));
    // USSEP: the pack's 1.6.1170 file 4.3.8a (archived); Nexus' newest 4.3.9c needs 1.7.99+.
    add_mod(266, "Unofficial Skyrim Special Edition Patch", "4.3.9c");
    server.add_file(file(266, 733846, "Unofficial Skyrim Special Edition Patch", "4.3.8a", 7));
    server.add_file(file(266, 800977, "Unofficial Skyrim Special Edition Patch for 1.7.99+", "4.3.9c", 1));
    // SPID: one file for every game; the pack's is 7.3.3, Nexus has a compatible 7.3.4.
    add_mod(36869, "Spell Perk Item Distributor", "7.3.4");
    server.add_file(file(36869, 795621, "Spell Perk Item Distributor", "7.3.3", 4));
    server.add_file(file(36869, 799999, "Spell Perk Item Distributor", "7.3.4", 1));
    add_mod(99001, "Combat Mod", "2.0");
    add_mod(99002, "Neutral Mod", "2.0");
    server.add_file(file(99001, 5001, "Combat Mod 2.0 for Skyrim 1.7.99+", "2.0", 1));
    server.add_file(file(99002, 5002, "Neutral Mod 2.0", "2.0", 1));
    let target = TestTarget::new("updates-rt");
    let (core, log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    core.set_nexus_api_key(KEY).unwrap();
    core.with_session_mut(|s| {
        s.game_version = Some("1.6.1170.0".into());
        Ok(())
    })
    .unwrap();

    let ups = core.check_mod_updates().unwrap();
    type Row<'a> = (&'a str, Option<&'a str>, Option<&'a str>, Option<&'a str>);
    let got: Vec<Row<'_>> = ups
        .iter()
        .map(|u| (u.mod_name.as_str(), u.installed.as_deref(), u.latest.as_deref(), u.warning.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            // Not in the pack, newest file only for 1.7: still listed, with the warning.
            (
                "Combat Mod",
                Some("1.0"),
                Some("2.0"),
                Some("2.0, похоже, только для Skyrim 1.7.99+ — у вас 1.6.1170")
            ),
            ("Neutral Mod", Some("1.0"), Some("2.0"), None),
            // SPID 7.3.3 -> 7.3.4: a compatible newer version of a pack mod.
            ("Spell Perk Item Distributor", Some("7.3.3"), Some("7.3.4"), None),
            // USSEP 4.3.6c is older than the pack's 4.3.8a: the pack's file, never 4.3.9c.
            ("Unofficial Skyrim Special Edition Patch", Some("4.3.6c"), Some("4.3.8a"), None),
        ]
    );
    // SKSE 2.2.8 = the pack's file; Nexus' 2.3.1 is for 1.7.104: no update at all.
    assert!(!ups.iter().any(|u| u.mod_id == 30379));
    // Pack mods are looked up like any mod.
    for id in [30379, 266, 36869] {
        assert!(
            server.requests().iter().any(|r| r.path.ends_with(&format!("/mods/{id}.json"))),
            "mod {id} looked up"
        );
    }
    assert!(core.nexus_dir().join(crate::starter::FILES_CACHE).is_file());
    // The mods list agrees: no badge for SKSE (its meta.ini says 2.3.1), the pack's file for
    // USSEP, Nexus' newest for SPID (its meta.ini has none).
    let badge = |name: &str| {
        core.list_mods()
            .unwrap()
            .into_iter()
            .find(|r| r.name == name)
            .unwrap()
            .newest_version
    };
    assert_eq!(badge("SKSE64"), None);
    assert_eq!(badge("Unofficial Skyrim Special Edition Patch").as_deref(), Some("4.3.8a"));

    // Installing a runtime-specific pack mod writes the pack's version as newestVersion, not
    // the .meta's 2.3.1; SPID (one file for every game) and another mod keep the .meta value.
    let dl = f.inst.join("downloads");
    for (archive, meta) in [
        (
            "SKSE64 Steam-30379-2-2-8.zip",
            "[General]\r\ngameName=SkyrimSE\r\nmodID=30379\r\nfileID=792256\r\nversion=2.2.8\r\nnewestVersion=2.3.1\r\n",
        ),
        (
            "Spell Perk Item Distributor-36869-7-3-3.zip",
            "[General]\r\ngameName=SkyrimSE\r\nmodID=36869\r\nfileID=795621\r\nversion=7.3.3\r\nnewestVersion=7.3.4\r\n",
        ),
        (
            "Combat Mod-99001-1-5.zip",
            "[General]\r\ngameName=SkyrimSE\r\nmodID=99001\r\nfileID=4999\r\nversion=1.5\r\nnewestVersion=2.0\r\n",
        ),
    ] {
        fs::write(dl.join(archive), mod_zip()).unwrap();
        fs::write(dl.join(format!("{archive}.meta")), meta).unwrap();
    }
    for (archive, name) in [
        ("SKSE64 Steam-30379-2-2-8.zip", "SKSE new"),
        ("Spell Perk Item Distributor-36869-7-3-3.zip", "SPID new"),
        ("Combat Mod-99001-1-5.zip", "Combat new"),
    ] {
        core.install_mod(InstallRequest {
            archive: dl.join(archive).display().to_string(),
            name: name.into(),
            mode: InstallModeArg::New,
            fomod_session: None,
            enable: false,
            section: Some(String::new()),
            version: None,
            card: None,
            bain_packages: None,
        })
        .unwrap();
    }
    let read = |folder: &str| fs::read_to_string(f.mods.join(folder).join("meta.ini")).unwrap();
    let skse = read("SKSE new");
    assert!(skse.contains("\r\nnewestVersion=2.2.8\r\n") && skse.contains("\r\nversion=2.2.8\r\n"), "{skse}");
    assert!(read("SPID new").contains("\r\nnewestVersion=7.3.4\r\n"), "{}", read("SPID new"));
    assert!(read("Combat new").contains("\r\nnewestVersion=2.0\r\n"), "{}", read("Combat new"));
    assert_eq!(badge("SPID new").as_deref(), Some("7.3.4"));
    let logged = fs::read_to_string(f.base.join(r"dxmod-data\logs\dxmod.log")).unwrap();
    assert!(logged.contains("install: newestVersion \"2.2.8\" instead of \"2.3.1\""), "{logged}");
    drop(log);
}

/// A failed update check ends with a `failed` notice, never «Готово»; a good one with `done`.
#[test]
fn update_check_outcomes() {
    let f = fake_instance("nexus-updates-outcome");
    let server = mock();
    let target = TestTarget::new("updates-outcome");
    let (core, log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    core.set_nexus_api_key(KEY).unwrap();
    let notice = |core: &Core| {
        core.events
            .tasks()
            .into_iter()
            .find(|t| t.id == TASK_UPDATES_DONE)
            .expect("notice")
    };
    // Nexus refuses the key during the check: a failed notice with the reason.
    server.set(|c| c.api_key = "another-key-0002".into());
    let e = core.check_mod_updates().unwrap_err();
    let n = notice(&core);
    assert_eq!(
        (n.title.as_str(), n.outcome, n.progress),
        ("Обновления не проверены", Some(crate::api::TaskOutcome::Failed), None)
    );
    assert_eq!(n.detail.as_deref(), Some(e.0.as_str()));
    assert!(!core.events.tasks().iter().any(|t| t.id == crate::nexus::TASK_UPDATES));
    // In the event the UI got, the running task never had an outcome.
    let events = events_named(&log, EV_TASKS);
    assert!(events.iter().all(|v| v
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["id"] == crate::nexus::TASK_UPDATES)
        .all(|t| t["outcome"].is_null())));
    assert!(events.iter().any(|v| v
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["id"] == TASK_UPDATES_DONE && t["outcome"] == "failed")));
    // The key works again: a done notice.
    server.set(|c| c.api_key = KEY.into());
    core.check_mod_updates().unwrap();
    let n = notice(&core);
    assert_eq!((n.outcome, n.progress), (Some(crate::api::TaskOutcome::Done), Some(1.0)));
    drop(log);
}

const PAGE: &str = "https://www.nexusmods.com/skyrimspecialedition/mods/";

/// The fake build plus three `meta.ini` patterns of the owner's build: «Riverwood Overhaul» has
/// the Nexus app's date as `modid` (10) and MO2's look-up of page 10 (`newestVersion` 9.9, just
/// now), its archive name and URL say 151441; «Hand Installed» has no `modid`, its archive
/// (installed by hand, no URL) says 152026; «Russian Copy» has no `modid`, its archive says 147762
/// but its URL another page (none).
fn date_named_build(name: &str) -> Fake {
    let f = fake_instance(name);
    let m = &f.mods;
    write(
        &m.join(r"Riverwood Overhaul\meta.ini"),
        format!(
            "[General]\r\ngameName=SkyrimSE\r\nmodid=10\r\nversion=1.6.4\r\nnewestVersion=9.9\r\n\
             lastNexusQuery={}\r\n\
             installationFile=Riverwood Overhaul 151441 1.6.4 2026-10-16T11-15Z 0a1b2c.7z\r\n\
             url={PAGE}151441\r\n",
            doryx_nexus::text::iso_now()
        ),
    );
    write(
        &m.join(r"Hand Installed\meta.ini"),
        "[General]\r\nmodid=0\r\nversion=2.0\r\ninstallationFile=Hand Installed-152026-2-0-1700000000.7z\r\n",
    );
    write(
        &m.join(r"Russian Copy\meta.ini"),
        format!(
            "[General]\r\nmodid=0\r\nversion=1.0\r\n\
             installationFile=Russian Copy-147762-1-0-1700000000.7z\r\nurl={PAGE}30191\r\n"
        ),
    );
    let list = modlist(&f).replacen(
        "+Tools Mod\r\n",
        "+Riverwood Overhaul\r\n+Hand Installed\r\n+Russian Copy\r\n+Tools Mod\r\n",
        1,
    );
    write(&f.profile.join("modlist.txt"), list);
    f
}

/// `ModRow.nexusId` (and the URL made from it) and the downloads list read the mod's Nexus page,
/// not the raw `modid`; MO2's `newestVersion` of another page is no update badge. A mod whose
/// `modid` agrees keeps everything.
#[test]
fn mod_rows_and_downloads_name_the_nexus_page() {
    let f = date_named_build("nexus-page-rows");
    let dl = f.inst.join("downloads");
    fs::create_dir_all(&dl).unwrap();
    // A download of page 151441 in the installed version: that mod is installed.
    fs::write(dl.join("Riverwood Overhaul-151441-1-6-4-1700000000.7z"), b"7z").unwrap();
    let (core, log) = open(&f);
    let rows = core.list_mods().unwrap();
    let row = |n: &str| rows.iter().find(|r| r.name == n).unwrap_or_else(|| panic!("no row {n}"));
    let ivy = row("Riverwood Overhaul");
    assert_eq!(
        (ivy.nexus_id, ivy.url.clone(), ivy.newest_version.as_deref()),
        (Some(151441), Some(format!("{PAGE}151441")), None)
    );
    let hand = row("Hand Installed");
    assert_eq!((hand.nexus_id, hand.url.clone()), (Some(152026), Some(format!("{PAGE}152026"))));
    let ru = row("Russian Copy");
    assert_eq!((ru.nexus_id, ru.url.clone()), (None, Some(format!("{PAGE}30191"))));
    let skse = row("SKSE64");
    assert_eq!((skse.nexus_id, skse.newest_version.as_deref()), (Some(30379), Some("2.2.8")));
    let downloads = core.list_downloads().unwrap();
    let d = downloads.iter().find(|d| d.file.starts_with("Riverwood Overhaul-")).unwrap();
    assert_eq!((d.installed, d.installed_as.as_deref()), (true, Some("Riverwood Overhaul")));
    drop(core);
    drop(log);
    cleanup(&f);
}

/// The update check asks the mod's Nexus page: 151441 (1.7 there) for «Riverwood Overhaul», never
/// page 10, and MO2's look-up of page 10 (9.9) seeds nothing; «Hand Installed» is asked by its
/// archive's page, «Russian Copy» not at all. `getNexusMod` names the installed mod of a page.
#[test]
fn the_update_check_asks_the_nexus_page() {
    let f = date_named_build("nexus-page-updates");
    let server = mock();
    for (mod_id, name, version) in [
        (151441, "Riverwood Overhaul", "1.7"),
        (10, "Another Mod", "9.9"),
        (152026, "Hand Installed", "2.0"),
        (147762, "Russian Copy page", "5.0"),
    ] {
        server.add_mod(MockMod {
            mod_id,
            name: name.into(),
            version: version.into(),
            category_id: 3,
            author: "Mock".into(),
            summary: String::new(),
        });
    }
    let target = TestTarget::new("updates-page");
    let (core, log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    core.set_nexus_api_key(KEY).unwrap();
    let ups = core.check_mod_updates().unwrap();
    let mut got: Vec<(&str, i64, Option<&str>, Option<&str>)> = ups
        .iter()
        .map(|u| (u.mod_name.as_str(), u.mod_id, u.installed.as_deref(), u.latest.as_deref()))
        .collect();
    got.sort();
    assert_eq!(
        got,
        [
            ("Riverwood Overhaul", 151441, Some("1.6.4"), Some("1.7")),
            ("SKSE64", 30379, Some("2.2.6"), Some("2.2.8")),
        ]
    );
    let asked = |id: i64| server.requests().iter().any(|r| r.path.ends_with(&format!("/mods/{id}.json")));
    assert!(asked(151441) && asked(152026), "{:?}", server.requests());
    assert!(!asked(10) && !asked(147762), "{:?}", server.requests());
    assert_eq!(core.get_nexus_mod("151441").unwrap().installed_as, ["Riverwood Overhaul"]);
    assert!(core.get_nexus_mod("10").unwrap().installed_as.is_empty());
    drop(core);
    drop(log);
    drop(target);
    cleanup(&f);
}

/// Read-only on the owner's build, without a `Core` (opening one may record DXMod's history in
/// the instance): `ModRow.nexusId` (the page helper) against the raw `modid` for every mod of the
/// selected profile, three known mods, and how many more mods the update check would ask about
/// ([`crate::nexus::update_candidates`] with `doryx_nexus::updates`' Skyrim SE rule; no request
/// is made, no key is read). The profile folder, `overwrite\` and the instance's top-level files
/// are stamped before and after.
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_nexus_pages() {
    const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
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
    let inst = doryx_core::Instance::open(INSTANCE).unwrap();
    let name = inst.resolve_profile_name(None).unwrap();
    let watched = || {
        let mut v = stamps(&inst.dir, false);
        v.extend(stamps(&inst.profile_dir(&name), true));
        v.extend(stamps(&inst.paths.overwrite, true));
        v
    };
    let before = watched();
    let profile = inst.load_profile(Some(&name)).unwrap();
    let mods: Vec<&doryx_core::ModEntry> = profile.mods.iter().filter(|m| !m.is_separator).collect();
    // ModRow.nexusId is `meta.and_then(meta_page_id)` (mods.rs).
    let row_id = |m: &doryx_core::ModEntry| m.meta.as_ref().and_then(crate::nexus::meta_page_id);
    let (mut same, mut changed, mut gained, mut lost, mut examples) = (0, 0, 0, 0, Vec::new());
    for m in &mods {
        let raw = m.meta.as_ref().and_then(|x| x.mod_id);
        match (raw, row_id(m)) {
            (Some(a), Some(b)) if a == b => same += 1,
            (Some(a), Some(b)) => {
                changed += 1;
                examples.push(format!("{}: {a} → {b}", m.name));
            }
            (None, Some(_)) => gained += 1,
            (Some(_), None) => lost += 1,
            (None, None) => {}
        }
    }
    println!("profile «{name}»: {} mods", mods.len());
    println!("ModRow.nexusId: {same} kept, {changed} changed {examples:?}, {gained} gained an id, {lost} lost one");
    for needle in ["Riverwood Overhaul", "Vanaheimr - Landscapes - AIO", "Snazzy Misc Locations AIO"] {
        for m in mods.iter().filter(|m| m.name.contains(needle)) {
            println!(
                "  «{}»: modid {:?} → ModRow.nexusId {:?}",
                m.name,
                m.meta.as_ref().and_then(|x| x.mod_id),
                row_id(m)
            );
        }
    }
    // The update check: before, regular mods with `modid`; now `update_candidates`; both with
    // `doryx_nexus::updates`' Skyrim SE rule.
    let regular: Vec<doryx_core::ModEntry> = profile
        .mods
        .iter()
        .filter(|m| m.kind == doryx_core::ModKind::Regular && !m.is_separator)
        .cloned()
        .collect();
    let old: Vec<(&str, i64)> = regular
        .iter()
        .filter_map(|m| {
            let meta = m.meta.as_ref()?;
            let id = meta.mod_id.filter(|&i| i > 0)?;
            crate::nexus::is_skyrim_se(meta.game_name.as_deref()).then_some((m.name.as_str(), id))
        })
        .collect();
    let new: Vec<doryx_nexus::updates::InstalledMod> = crate::nexus::update_candidates(&regular)
        .into_iter()
        .filter(|m| m.mod_id > 0 && crate::nexus::is_skyrim_se(m.game_name.as_deref()))
        .collect();
    let other_page = new.iter().filter(|m| old.iter().any(|(n, id)| *n == m.folder && *id != m.mod_id)).count();
    let unseeded = regular
        .iter()
        .filter_map(|m| m.meta.as_ref())
        .filter(|meta| crate::nexus::mo2_asked_another_page(meta) && meta.newest_version.is_some())
        .count();
    let ids = |v: &mut Vec<i64>| {
        v.sort_unstable();
        v.dedup();
        v.len()
    };
    println!(
        "update check: {} mods before, {} now (+{}); {} asked by another page; distinct pages {} → {}; \
         MO2 newestVersion of another page not used: {unseeded}",
        old.len(),
        new.len(),
        new.len().saturating_sub(old.len()),
        other_page,
        ids(&mut old.iter().map(|x| x.1).collect()),
        ids(&mut new.iter().map(|x| x.mod_id).collect()),
    );
    assert_eq!(lost, 0, "a modid > 0 always keeps a page");
    assert_eq!(before, watched(), "the build is only read");
}
