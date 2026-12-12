//! «Умные патчи», stage B (`findPairPatches`) against the loopback Nexus look-alike
//! (`doryx_nexus::mock`): the key goes to a TEST credential target (removed afterwards), never the
//! real one. The build's ids (meta.ini `modid`, the archive name, another game skipped), the cache
//! file (fresh, stale, refresh, two months, errors never cached, a build it no longer covers), the
//! build facts recomputed on a cache hit, the refusals and «Поиск уже идёт».

use std::sync::atomic::{AtomicU32, Ordering};

use doryx_nexus::credentials;
use doryx_nexus::mock::{MockConfig, MockPage, MockServer};
use doryx_nexus::pair_patches::{PairPatchSearch, PairPatchState};
use doryx_nexus::translations::gql::uid;

use super::*;
use crate::pair_patches::{CACHE_VERSION, NO_PAGE, PairCache};
use crate::ru_radar::search::{NO_KEY, RUNNING};

const KEY: &str = "mock-api-key-0001";

/// A per-test credential target; deleted on drop (asserted gone).
struct TestTarget(String);

impl TestTarget {
    fn new(tag: &str) -> TestTarget {
        static N: AtomicU32 = AtomicU32::new(0);
        let t = format!(
            "{}-apptest-pair-{tag}-{}-{}",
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

/// Invented pages: «Prisma Menus» 1000 (Base Mod) and its requirers.
fn mock(cfg: MockConfig) -> MockServer {
    let s = MockServer::start(cfg);
    let en = |id: i64, name: &str| s.add_page(MockPage::english(id, name, "1.0"));
    en(1000, "Prisma Menus");
    en(1001, "Lantern Cinematics");
    en(1002, "Sky Widgets");
    en(1004, "Fallout Thing");
    en(30379, "SKSE64");
    en(2001, "Prisma Menus - Lantern Patch");
    s.set_requirements(2001, &[(1000, "Prisma Menus", ""), (1001, "Lantern Cinematics", "")]);
    en(2002, "Prisma Widgets for Sky Widgets");
    s.set_requirements(
        2002,
        &[(1000, "Prisma Menus", ""), (1002, "Sky Widgets", ""), (30379, "SKSE64", "")],
    );
    en(2003, "Prisma Menus Addon");
    s.set_requirements(2003, &[(1000, "Prisma Menus", "")]);
    en(2004, "Prisma Menus Port");
    s.set_requirements(2004, &[(1000, "Prisma Menus", ""), (1004, "Fallout Thing", "")]);
    s
}

/// The fake build: Base Mod = 1000, Patch Mod = 1001 (meta wins over its archive name), Off Mod
/// = 1002 by its archive name only (disabled), Broken Mod's 1004 belongs to another game, SKSE64
/// carries the loader in `Root`.
fn build(name: &str) -> Fake {
    let f = fake_instance(name);
    let m = &f.mods;
    write(&m.join(r"Base Mod\meta.ini"), "[General]\r\nmodid=1000\r\nversion=1.0\r\n");
    write(
        &m.join(r"Patch Mod\meta.ini"),
        "[General]\r\nmodid=1001\r\ninstallationFile=E:/Nowhere/Other Mod-1099-1-0-1700000000.7z\r\n",
    );
    write(
        &m.join(r"Off Mod\meta.ini"),
        "[General]\r\nmodid=0\r\ninstallationFile=E:/Nowhere/Sky Widgets-1002-1-0-1700000000.7z\r\n",
    );
    write(&m.join(r"Broken Mod\meta.ini"), "[General]\r\nmodid=1004\r\ngameName=Fallout4\r\n");
    f
}

fn keyed(f: &Fake, server: &MockServer, tag: &str) -> (Arc<Core>, TestTarget) {
    let target = TestTarget::new(tag);
    let (core, _log) = open(f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    core.set_nexus_api_key(KEY).unwrap();
    (core, target)
}

fn ids(r: &PairPatchSearch) -> Vec<i64> {
    r.candidates.iter().map(|c| c.nexus_mod_id).collect()
}

fn cache_file(f: &Fake) -> PathBuf {
    f.base.join(r"dxmod-data\nexus\pair-patches.json")
}

fn reopen(core: &Arc<Core>, f: &Fake) {
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
}

#[test]
fn a_click_its_cache_and_the_build_judged_on_every_call() {
    let f = build("pair-flow");
    let server = mock(MockConfig::default());
    let (core, target) = keyed(&f, &server, "flow");
    let inst_before = tree(&f.inst);
    let r = core.find_pair_patches(1000, false).unwrap();
    assert_eq!(tree(&f.inst), inst_before, "nothing written to the build");
    assert_eq!((r.state, r.title.as_deref()), (PairPatchState::Found, Some("Prisma Menus")));
    assert_eq!((r.requests, r.from_cache, r.requirers_total, r.requirers_read), (3, false, 4, 4));
    assert_eq!(server.graphql_queries().len(), 3, "the mod, the forward check, the counts");
    assert_eq!(ids(&r), [2001, 2002]);
    assert!(r.installed.is_empty());
    let w = &r.candidates[1];
    assert_eq!(
        (w.partners[0].nexus_mod_id, w.partners[0].name.as_str(), w.partners[0].enabled),
        (1002, "Off Mod", false),
        "the id from the archive name"
    );
    assert!(w.missing.is_empty(), "SKSE's loader is in a mod's Root");
    assert_eq!(
        w.why,
        [
            "требует ваш мод «Off Mod» (выключен)",
            "в названии нет слов «patch» / «патч» — может быть дополнением"
        ]
    );
    assert_eq!(r.candidates[0].why, ["требует ваш мод «Patch Mod»", "в названии: patch"]);
    let first_checked = r.checked_at.clone();
    // The cache file: the raw answer only, no build facts, no key.
    let text = fs::read_to_string(cache_file(&f)).unwrap();
    let cache: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(cache["version"], CACHE_VERSION);
    assert_eq!(cache["mods"].as_object().unwrap().keys().collect::<Vec<_>>(), ["1000"]);
    assert_eq!(cache["mods"]["1000"]["checkedAt"], first_checked.as_str());
    assert_eq!(cache["mods"]["1000"]["raw"]["title"], "Prisma Menus");
    assert!(!text.contains("partners") && !text.contains("Off Mod"), "no build facts cached");
    assert!(!text.contains(KEY));
    let log = fs::read_to_string(f.base.join(r"dxmod-data\logs\dxmod.log")).unwrap();
    assert!(log.contains("pair-patches: mod 1000, Found, 3 requests, 2 candidates, 0 installed"), "{log}");

    // Again: from the cache, nothing asked.
    let again = core.find_pair_patches(1000, false).unwrap();
    assert_eq!((again.requests, again.from_cache), (0, true));
    assert_eq!(again.checked_at, first_checked);
    assert_eq!(ids(&again), [2001, 2002]);
    assert_eq!(server.graphql_queries().len(), 3);

    // The build changes: the Lantern patch installed, Off Mod enabled. Still the cache, judged
    // against the current profile.
    write(&f.mods.join(r"Lantern Patch\meta.ini"), "[General]\r\nmodid=2001\r\n");
    let ml = modlist(&f).replacen("+Tools Mod\r\n", "+Lantern Patch\r\n+Tools Mod\r\n", 1);
    fs::write(f.profile.join("modlist.txt"), ml).unwrap();
    reopen(&core, &f);
    core.set_mods_enabled(&[id_of(&core, "Off Mod")], true).unwrap();
    let hit = core.find_pair_patches(1000, false).unwrap();
    assert_eq!((hit.requests, hit.from_cache, hit.checked_at.as_str()), (0, true, first_checked.as_str()));
    assert_eq!(ids(&hit), [2002]);
    assert_eq!(
        (hit.installed[0].nexus_mod_id, hit.installed[0].name.as_str(), hit.installed[0].enabled),
        (2001, "Lantern Patch", true)
    );
    assert_eq!(hit.candidates[0].why[0], "требует ваш мод «Off Mod»");
    assert_eq!(server.graphql_queries().len(), 3);

    // Refresh: asked again; the installed patch is not checked.
    let fresh = core.find_pair_patches(1000, true).unwrap();
    assert_eq!((fresh.requests, fresh.from_cache), (3, false));
    let q = server.graphql_queries();
    assert_eq!(q.len(), 6);
    assert!(!q[4].contains(&uid(2001).to_string()), "{}", q[4]);
    // Counted: the build mods the checked requirers require (1001 only the installed patch does).
    assert!(q[5].contains(&uid(1002).to_string()) && !q[5].contains(&uid(1001).to_string()), "{}", q[5]);
    assert_ne!(fresh.checked_at, "");

    // The patch removed again (MO2 lists every folder, so the folder goes): the cached answer
    // never checked it, so Nexus is asked.
    fs::remove_dir_all(f.mods.join("Lantern Patch")).unwrap();
    reopen(&core, &f);
    let back = core.find_pair_patches(1000, false).unwrap();
    assert_eq!((back.requests, back.from_cache), (3, false));
    assert_eq!(ids(&back), [2001, 2002]);
    assert!(back.installed.is_empty());

    // Stale after 7 days; entries older than two months are dropped on write.
    let mut c: PairCache = serde_json::from_slice(&fs::read(cache_file(&f)).unwrap()).unwrap();
    let mut old = c.mods[&1000].clone();
    for e in c.mods.values_mut() {
        e.checked_secs -= 8 * 24 * 3600;
    }
    old.checked_secs -= 61 * 24 * 3600;
    old.raw.nexus_mod_id = 77;
    c.mods.insert(77, old);
    fs::write(cache_file(&f), serde_json::to_vec(&c).unwrap()).unwrap();
    core.forget_pair_cache();
    let stale = core.find_pair_patches(1000, false).unwrap();
    assert_eq!((stale.requests, stale.from_cache), (3, false));
    let c: PairCache = serde_json::from_slice(&fs::read(cache_file(&f)).unwrap()).unwrap();
    assert_eq!(c.mods.keys().copied().collect::<Vec<_>>(), [1000]);

    // A build mod installed since that a checked requirer needs: its requirer count is missing
    // (it may be a common dependency), so Nexus is asked again.
    write(&f.mods.join(r"Port Base\meta.ini"), "[General]\r\nmodid=1004\r\n");
    reopen(&core, &f);
    let port = core.find_pair_patches(1000, false).unwrap();
    assert_eq!((port.requests, port.from_cache), (3, false));
    assert_eq!(ids(&port), [2001, 2002, 2004]);
    let c: PairCache = serde_json::from_slice(&fs::read(cache_file(&f)).unwrap()).unwrap();
    assert_eq!(c.mods[&1000].raw.requirement_counts[&1004].requirers, 1);
    let kept = c.mods[&1000].clone();

    // Errors are never cached: a failing refresh keeps the old entry, an unknown id adds none.
    let failing = mock(MockConfig {
        fail_aliases: vec!["c0".into()],
        ..MockConfig::default()
    });
    core.nexus.use_test_server(&failing.api_base, &target.0);
    let e = core.find_pair_patches(1000, true).unwrap();
    assert_eq!((e.state, e.requests, e.title.clone()), (PairPatchState::Error, 2, None));
    assert_eq!(
        e.note.as_deref(),
        Some("Nexus не ответил по моду 1000: страницы зависимых модов: Internal server error")
    );
    let unknown = core.find_pair_patches(999_999, false).unwrap();
    assert_eq!(unknown.state, PairPatchState::Error);
    assert!(unknown.note.as_deref().is_some_and(|n| n.starts_with("Nexus не знает мод 999999")));
    core.forget_pair_cache();
    let c: PairCache = serde_json::from_slice(&fs::read(cache_file(&f)).unwrap()).unwrap();
    assert_eq!(c.mods.keys().copied().collect::<Vec<_>>(), [1000]);
    assert_eq!(c.mods[&1000], kept);
    // The good entry still answers from the cache.
    let hit = core.find_pair_patches(1000, false).unwrap();
    assert_eq!((hit.requests, hit.from_cache), (0, true));
    let asked = failing.graphql_queries().len();
    let again = core.find_pair_patches(999_999, false).unwrap();
    assert_eq!(again.state, PairPatchState::Error);
    assert_eq!(failing.graphql_queries().len(), asked + 1, "an error is asked again");
    drop(core);
    drop(target);
    cleanup(&f);
}

#[test]
fn refusals_no_key_no_build_a_rate_limit_and_one_click_at_a_time() {
    let f = build("pair-gates");
    let server = mock(MockConfig::default());
    let target = TestTarget::new("gates");
    let (core, _log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    // An id ≤ 0 is the only refusal.
    for id in [0, -5] {
        assert_eq!(core.find_pair_patches(id, false).unwrap_err().to_string(), NO_PAGE);
    }
    // No key: an error answer, no request.
    let r = core.find_pair_patches(1000, false).unwrap();
    assert_eq!((r.state, r.note.as_deref(), r.requests), (PairPatchState::Error, Some(NO_KEY), 0));
    assert!(server.requests().is_empty(), "nothing asked without a key");
    // No build open.
    let (bare, _log) = new_core(&f);
    let r = bare.find_pair_patches(1000, false).unwrap();
    assert_eq!(r.state, PairPatchState::Error);
    assert!(r.note.as_deref().is_some_and(|n| n.contains("не открыта")), "{r:?}");
    drop(bare);
    // An id only another game's mod carries (Broken Mod: modid 1004, gameName Fallout4): never
    // asked, before the key and the cache.
    let r = core.find_pair_patches(1004, true).unwrap();
    assert_eq!((r.state, r.requests), (PairPatchState::Error, 0));
    assert_eq!(
        r.note.as_deref(),
        Some("Этот мод с Nexus другой игры («Fallout4») — патчи ищутся только для Skyrim SE")
    );
    // A Skyrim SE mod with the same id lifts it (here: on to the key check).
    write(&f.mods.join(r"Port Base\meta.ini"), "[General]\r\nmodid=1004\r\n");
    reopen(&core, &f);
    assert_eq!(core.find_pair_patches(1004, true).unwrap().note.as_deref(), Some(NO_KEY));
    fs::remove_dir_all(f.mods.join("Port Base")).unwrap();
    assert!(server.requests().is_empty());
    drop(core);

    // A 429: the limit note with the wait, nothing cached.
    let limited = mock(MockConfig {
        graphql_429_after: Some(1),
        retry_after: Some(600),
        ..MockConfig::default()
    });
    let (core, t2) = keyed(&f, &limited, "limit");
    let r = core.find_pair_patches(1000, true).unwrap();
    assert_eq!(
        (r.state, r.note.as_deref(), r.requests),
        (PairPatchState::Error, Some("Nexus: лимит запросов — продолжите позже (через 10 мин.)"), 2)
    );
    assert!(!cache_file(&f).exists());
    drop(core);

    // One click at a time: a second one while the first asks Nexus gets «Поиск уже идёт»; a
    // fresh cached answer is still served.
    let slow = mock(MockConfig {
        graphql_delay: Duration::from_millis(500),
        ..MockConfig::default()
    });
    let (core, t3) = keyed(&f, &slow, "slow");
    let first = core.find_pair_patches(1000, false).unwrap();
    assert_eq!(first.state, PairPatchState::Found);
    let c2 = core.clone();
    let running = std::thread::spawn(move || c2.find_pair_patches(2003, true).unwrap());
    let start = Instant::now();
    while !core.pair_running() {
        assert!(start.elapsed() < Duration::from_secs(10), "the click never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    let asked = slow.graphql_queries().len();
    let busy = core.find_pair_patches(1000, true).unwrap();
    assert_eq!((busy.state, busy.note.as_deref(), busy.requests), (PairPatchState::Error, Some(RUNNING), 0));
    let cached = core.find_pair_patches(1000, false).unwrap();
    assert_eq!((cached.state, cached.from_cache), (PairPatchState::Found, true));
    let done = running.join().unwrap();
    assert_eq!((done.state, done.requests), (PairPatchState::None, 1), "nothing requires 2003");
    assert!(slow.graphql_queries().len() <= asked + 1, "the busy click asked nothing");
    assert!(!core.pair_running());
    drop(core);
    drop((target, t2, t3));
    cleanup(&f);
}
