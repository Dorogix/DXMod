//! End-to-end tests on a synthetic fake MO2 instance under the target dir.
//! Nothing here touches the real instance.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use doryx_vfs::{
    Error, LaunchSpec, LocalSaves, MappingPlan, Mo2PlanInput, PluginLists, ProfileInis, RootConfig,
    RootDeployer, TRUEAE_EXCLUSIONS, Vfs, VfsConfig, VfsParams, Virtualize, WaitEnd, launch,
    parse_exclusions,
};

/// One VFS per process: tests that create one take this lock.
static VFS_LOCK: Mutex<()> = Mutex::new(());

struct Fake {
    inst: PathBuf,
    game: PathBuf,
    data: PathBuf,
    mods: PathBuf,
    overwrite: PathBuf,
    profile: PathBuf,
    lad_game: PathBuf,
    my_games: PathBuf,
    state: PathBuf,
    out: PathBuf,
}

fn fake_instance(name: &str) -> Fake {
    let base = scratch(name);
    let inst = base.join("fake instance Тест");
    let game = inst.join("Stock Game");
    let f = Fake {
        data: game.join("Data"),
        mods: inst.join("mods"),
        overwrite: inst.join("overwrite"),
        profile: inst.join(r"profiles\P"),
        lad_game: base.join(r"lad\Skyrim Special Edition"),
        my_games: base.join(r"docs\My Games\Skyrim Special Edition"),
        state: base.join("dxmod-state"),
        out: base.join("out"),
        game,
        inst,
    };
    write(&f.game.join("SkyrimSE.exe"), "vanilla exe");
    write(&f.game.join("root_a.dll"), "vanilla root_a");
    write(&f.data.join("Skyrim.esm"), "vanilla esm");
    write(&f.data.join(r"textures\b.txt"), "vanilla b");
    let low = f.mods.join("Mod Low");
    write(&low.join(r"textures\a.txt"), "low a");
    write(&low.join(r"textures\b.txt"), "low b");
    write(&low.join("only_low.txt"), "only low");
    write(&low.join(r"Root\root_a.dll"), "low root a");
    write(&low.join(r"Root\sub\low.ini"), "low ini");
    let high = f.mods.join("Mod High");
    write(&high.join(r"textures\a.txt"), "high a");
    write(&high.join(r"textures\b.txt"), "high b");
    write(&high.join(r"Root\root_a.dll"), "high root a");
    write(&high.join(r"Root\.hidden.txt"), "python glob skips me");
    fs::create_dir_all(high.join("Tools")).unwrap();
    fs::copy(probe_exe(), high.join(r"Tools\probe_in_mod.exe")).unwrap();
    fs::copy(probe_exe(), high.join(r"Root\probe_root.exe")).unwrap();
    write(&f.mods.join(r"Disabled Mod\textures\a.txt"), "disabled a");
    write(&f.overwrite.join(r"textures\b.txt"), "overwrite b");
    write(&f.overwrite.join(r"Root\ow.txt"), "overwrite root");
    write(&f.profile.join("plugins.txt"), "*Test.esp\r\n");
    write(
        &f.profile.join("loadorder.txt"),
        "Skyrim.esm\r\nTest.esp\r\n",
    );
    write(
        &f.profile.join("skyrim.ini"),
        "[General]\r\nsLanguage=RUSSIAN\r\n",
    );
    write(&f.profile.join(r"saves\save1.ess"), "save");
    fs::create_dir_all(&f.my_games).unwrap();
    fs::create_dir_all(&f.out).unwrap();
    f
}

fn root_config(f: &Fake) -> RootConfig {
    RootConfig {
        game_dir: f.game.clone(),
        mod_roots: vec![f.mods.join(r"Mod Low\Root"), f.mods.join(r"Mod High\Root")],
        overwrite_root: f.overwrite.join("Root"),
        exclusions: parse_exclusions(TRUEAE_EXCLUSIONS),
        state_dir: f.state.clone(),
        mo2_dir: Some(f.inst.clone()),
        hash: true,
        sync_root: None,
    }
}

fn plan(f: &Fake) -> MappingPlan {
    MappingPlan::mo2_compatible(&Mo2PlanInput {
        game_data_dir: f.game.join("data"),
        mods: vec![f.mods.join("Mod Low"), f.mods.join("Mod High")],
        overwrite_dir: f.overwrite.clone(),
        local_saves: Some(LocalSaves {
            profile_saves_dir: f.profile.join("saves"),
            mo_saves_dir: f.my_games.join("__MO_Saves"),
        }),
        plugin_lists: Some(PluginLists {
            plugins_txt: f.profile.join("plugins.txt"),
            loadorder_txt: f.profile.join("loadorder.txt"),
            local_app_data_dir: f.lad_game.clone(),
        }),
        profile_inis: Some(ProfileInis {
            files: vec![f.profile.join("skyrim.ini")],
            my_games_dir: f.my_games.clone(),
        }),
        custom_overwrite: None,
        extra: Vec::new(),
    })
    .unwrap()
}

#[test]
fn synthetic_instance_end_to_end() {
    let _g = VFS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_mo2_not_running();
    let f = fake_instance("e2e");
    let before = tree(&f.game);
    let data = f.game.join("data");

    // ---- Root deploy (before launch, like Root Builder autobuild) ----
    let root = RootDeployer::new(root_config(&f));
    let rp = root.plan().unwrap();
    let rels: Vec<String> = rp
        .files
        .iter()
        .map(|r| r.rel.display().to_string().to_lowercase())
        .collect();
    assert_eq!(
        rels,
        ["ow.txt", "probe_root.exe", "root_a.dll", r"sub\low.ini"],
        "hidden files skipped, higher priority wins"
    );
    let dep = root.deploy().unwrap();
    assert_eq!(
        (dep.linked, dep.copied, dep.backed_up),
        (4, 0, 1),
        "{:?}",
        dep.warnings
    );
    assert_eq!(
        fs::read_to_string(f.game.join("root_a.dll")).unwrap(),
        "high root a"
    );
    assert!(root.is_deployed());
    assert!(matches!(root.deploy(), Err(Error::StaleRootDeployment(_))));

    // ---- VFS ----
    let mut cfg = VfsConfig::new(usvfs_dir());
    cfg.params = VfsParams::new(format!("dxmod_e2e_{}", std::process::id()));
    cfg.log_file = Some(f.out.join("usvfs.log"));
    let vfs = Vfs::create(cfg).unwrap();
    assert!(matches!(
        Vfs::create(VfsConfig::new(usvfs_dir())),
        Err(Error::AlreadyActive)
    ));
    println!("usvfs version: {:?}", vfs.version());

    let p = plan(&f);
    let seen = Arc::new(AtomicUsize::new(0));
    let seen2 = seen.clone();
    let task = vfs.apply_plan_async(p.clone(), move |done, _| {
        seen2.fetch_max(done, Ordering::Relaxed);
    });
    let stats = task.join().unwrap();
    assert!(stats.failures.is_empty(), "{:?}", stats.failures);
    assert_eq!((stats.dirs, stats.files), (4, 3));
    assert_eq!(seen.load(Ordering::Relaxed), p.len());
    assert_eq!(
        stats.created_dirs,
        vec![f.lad_game.clone()],
        "missing %LOCALAPPDATA% game folder is created"
    );

    // ---- probe started directly ----
    let rep_path = f.out.join("direct.txt");
    let mut spec = LaunchSpec::new(probe_exe());
    spec.cwd = Some(f.out.clone());
    spec.arguments = [
        format!("--out {}", q(&rep_path)),
        format!("--list {}", q(&data.join("textures"))),
        format!("--read {}", q(&data.join(r"textures\a.txt"))),
        format!("--read {}", q(&data.join(r"textures\b.txt"))),
        format!("--read {}", q(&data.join("only_low.txt"))),
        format!("--stat {}", q(&data.join("Skyrim.esm"))),
        format!("--read {}", q(&f.lad_game.join("plugins.txt"))),
        format!("--list {}", q(&f.my_games.join("__MO_Saves"))),
        format!("--read {}", q(&f.my_games.join("skyrim.ini"))),
        format!("--create {} hello", q(&data.join("created_by_probe.txt"))),
        "--env SteamAPPId".into(),
        "--exit 7".into(),
    ]
    .join(" ");
    let h = launch(&vfs, &spec).unwrap();
    let out = h
        .wait_timeout(Duration::from_secs(60))
        .expect("probe finished");
    assert_eq!(out.end, WaitEnd::Completed);
    assert_eq!(out.exit_code, Some(7));
    assert!(
        out.spawned
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case("doryx-probe.exe")),
        "{:?}",
        out.spawned
    );
    let rep = report(&rep_path);
    let rd = |p: &Path| value(&rep, "READ", &p.display().to_string()).map(|v| unesc(&v));
    assert_eq!(
        rd(&data.join(r"textures\a.txt")).as_deref(),
        Some("high a"),
        "higher-priority mod wins"
    );
    assert_eq!(
        rd(&data.join(r"textures\b.txt")).as_deref(),
        Some("overwrite b"),
        "overwrite wins"
    );
    assert_eq!(rd(&data.join("only_low.txt")).as_deref(), Some("only low"));
    assert!(
        value(&rep, "FILE", &data.join("Skyrim.esm").display().to_string())
            .unwrap()
            .starts_with("OK")
    );
    assert_eq!(
        rd(&f.lad_game.join("plugins.txt")).as_deref(),
        Some("*Test.esp\r\n")
    );
    assert!(
        rep.iter().any(|l| l[0] == "ENTRY" && l[2] == "save1.ess"),
        "saves mapped"
    );
    assert!(
        rd(&f.my_games.join("skyrim.ini"))
            .unwrap()
            .contains("sLanguage=RUSSIAN")
    );
    assert_eq!(value(&rep, "ENV", "SteamAPPId").as_deref(), Some("489830"));
    assert_eq!(
        value(
            &rep,
            "CREATE",
            &data.join("created_by_probe.txt").display().to_string()
        )
        .as_deref(),
        Some("OK")
    );
    assert_eq!(
        fs::read_to_string(f.overwrite.join("created_by_probe.txt")).unwrap(),
        "hello",
        "create-target → overwrite"
    );
    assert!(
        !f.data.join("created_by_probe.txt").exists(),
        "nothing written into the real Data folder"
    );
    assert!(
        !f.lad_game.join("plugins.txt").exists(),
        "file links stay virtual"
    );

    // ---- probe inside mods\ via doryx-launch (virtual path only) ----
    let rep2 = f.out.join("helper.txt");
    let mut spec2 = LaunchSpec::new(f.mods.join(r"Mod High\Tools\probe_in_mod.exe"));
    spec2.arguments = format!(
        "--out {} --cwd --read {} --exit 3",
        q(&rep2),
        q(&data.join(r"textures\a.txt"))
    );
    spec2.virtualize = Some(Virtualize {
        mods_dir: f.mods.clone(),
        game_data_dir: data.clone(),
        helper: helper_exe(),
    });
    let prep = doryx_vfs::prepare(&spec2).unwrap();
    assert!(prep.via_helper);
    assert_eq!(prep.target_binary, data.join(r"Tools\probe_in_mod.exe"));
    let out2 = launch(&vfs, &spec2).unwrap().wait();
    assert_eq!(
        out2.exit_code,
        Some(3),
        "exit code propagated through the helper; spawned {:?}",
        out2.spawned
    );
    let names: Vec<String> = out2.spawned.iter().map(|p| p.name.to_lowercase()).collect();
    assert!(
        names.contains(&"doryx-launch.exe".into()) && names.contains(&"probe_in_mod.exe".into()),
        "{names:?}"
    );
    let r2 = report(&rep2);
    assert_eq!(
        value(
            &r2,
            "READ",
            &data.join(r"textures\a.txt").display().to_string()
        )
        .as_deref(),
        Some("high a")
    );
    let cwd_line = r2
        .iter()
        .find(|l| l[0] == "CWD")
        .map(|l| l[1].clone())
        .unwrap_or_default();
    println!("helper child cwd: {cwd_line}");
    assert!(
        cwd_line.to_lowercase().ends_with(r"\data\tools"),
        "child runs in the virtual cwd: {cwd_line}"
    );

    // ---- probe deployed by Root (exists in the game folder only after deploy) ----
    let rep3 = f.out.join("root.txt");
    let mut spec3 = LaunchSpec::new(f.game.join("probe_root.exe"));
    spec3.arguments = format!(
        "--out {} --read {}",
        q(&rep3),
        q(&data.join(r"textures\b.txt"))
    );
    let out3 = launch(&vfs, &spec3).unwrap().wait();
    assert_eq!(out3.exit_code, Some(0));
    assert_eq!(
        value(
            &report(&rep3),
            "READ",
            &data.join(r"textures\b.txt").display().to_string()
        )
        .as_deref(),
        Some("overwrite b")
    );

    // ---- non-blocking handle; remapping is refused while a hooked process lives ----
    let mut spec4 = LaunchSpec::new(probe_exe());
    spec4.cwd = Some(f.out.clone());
    spec4.arguments = "--sleep 1500".into();
    let h4 = launch(&vfs, &spec4).unwrap();
    assert!(matches!(
        h4.status(),
        doryx_vfs::LaunchStatus::Running { .. }
    ));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(vfs.hooked_processes(), vec![h4.pid()]);
    let busy = vfs.apply_plan(&p, &mut |_| {}, &AtomicBool::new(false));
    assert!(
        matches!(busy, Err(Error::HookedProcessesAlive(_))),
        "{busy:?}"
    );
    assert!(h4.wait_timeout(Duration::from_millis(50)).is_none());
    let out4 = h4.wait();
    assert_eq!((out4.end, out4.exit_code), (WaitEnd::Completed, Some(0)));

    assert!(vfs.hooked_processes().is_empty());
    let dump = vfs.dump();
    assert_eq!(dump.len(), vfs.dump_size());
    assert!(dump.to_lowercase().contains("only_low.txt"));
    // Cancelling clears the mappings; remapping works again afterwards.
    assert!(matches!(
        vfs.apply_plan(&p, &mut |_| {}, &AtomicBool::new(true)),
        Err(Error::Cancelled)
    ));
    assert!(!vfs.dump().to_lowercase().contains("only_low.txt"));
    let again = vfs
        .apply_plan(&p, &mut |_| {}, &AtomicBool::new(false))
        .unwrap();
    assert!(again.failures.is_empty() && again.created_dirs.is_empty());
    drop(vfs);
    // usvfs logs some strings in the ANSI code page, so read lossily.
    let log = String::from_utf8_lossy(&fs::read(f.out.join("usvfs.log")).unwrap()).into_owned();
    assert!(
        log.contains("initialized in process"),
        "usvfs log drained:\n{log}"
    );

    // ---- the "game" changed the root while running ----
    write(&f.game.join("NewGameFile.log"), "created by game");
    write(&f.game.join(r"newdir\x.txt"), "new dir file");
    fs::remove_file(f.game.join(r"sub\low.ini")).unwrap();
    write(&f.game.join(r"sub\low.ini"), "game changed ini");

    let clr = root.clear().unwrap();
    assert_eq!((clr.removed, clr.restored), (4, 1), "{clr:?}");
    let ow: Vec<String> = clr
        .synced_to_overwrite
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    assert!(
        ow.iter().any(|p| p.ends_with("NewGameFile.log"))
            && ow.iter().any(|p| p.ends_with(r"newdir\x.txt")),
        "{ow:?}"
    );
    assert_eq!(
        fs::read_to_string(f.overwrite.join(r"Root\NewGameFile.log")).unwrap(),
        "created by game"
    );
    assert_eq!(
        fs::read_to_string(f.mods.join(r"Mod Low\Root\sub\low.ini")).unwrap(),
        "game changed ini",
        "copied back to the mod"
    );
    assert!(!root.is_deployed());
    assert_eq!(
        tree(&f.game),
        before,
        "fake game folder is exactly as before"
    );
    let _ = fs::remove_dir_all(f.inst.parent().unwrap());
}

#[test]
fn root_crash_recovery_and_refusals() {
    let f = fake_instance("root");
    let before = tree(&f.game);
    let cfg = root_config(&f);

    // Crash after a full deploy: a new deployer instance finds the state and clears it.
    RootDeployer::new(cfg.clone()).deploy().unwrap();
    assert_ne!(tree(&f.game), before);
    let rec = RootDeployer::new(cfg.clone())
        .recover()
        .unwrap()
        .expect("stale state found");
    assert!(!rec.rolled_back_partial_deploy);
    assert_eq!(tree(&f.game), before);
    assert!(RootDeployer::new(cfg.clone()).recover().unwrap().is_none());

    // Crash in the middle of deploying (state still says Deploying): rolled back, no sync.
    let d = RootDeployer::new(cfg.clone());
    d.deploy().unwrap();
    let sp = d.state_path();
    let s = fs::read_to_string(&sp)
        .unwrap()
        .replace("\"Deployed\"", "\"Deploying\"");
    fs::write(&sp, s).unwrap();
    let rec = d.recover().unwrap().unwrap();
    assert!(rec.rolled_back_partial_deploy && rec.synced_to_overwrite.is_empty());
    assert_eq!(tree(&f.game), before);

    // MO2 Root Builder build active for the same game folder → refuse.
    let key = doryx_vfs::path_safe(&f.game.to_string_lossy());
    write(
        &f.inst.join(format!(
            r"plugins\data\RootBuilder\{key}\1_6_1170_0\BuildData.json"
        )),
        "{}",
    );
    assert!(matches!(d.deploy(), Err(Error::Mo2RootBuildActive(_))));
    assert_eq!(tree(&f.game), before);
    let _ = fs::remove_dir_all(f.inst.parent().unwrap());
}

#[test]
fn root_cross_volume_falls_back_to_copy() {
    let f = fake_instance("xvol");
    // A Root folder and the state dir on the system temp volume (C:), the game on the target volume.
    let other = std::env::temp_dir().join(format!("dxmod-xvol-{}", std::process::id()));
    let _ = fs::remove_dir_all(&other);
    write(&other.join(r"Mod Far\Root\far.dll"), "far root");
    let same_volume = other.components().next() == f.game.components().next();
    let mut cfg = root_config(&f);
    cfg.mod_roots.push(other.join(r"Mod Far\Root"));
    cfg.state_dir = other.join("state");
    let before = tree(&f.game);
    let d = RootDeployer::new(cfg);
    let rep = d.deploy().unwrap();
    if !same_volume {
        assert_eq!((rep.linked, rep.copied), (4, 1), "{rep:?}");
        assert!(
            rep.warnings.iter().any(|w| w.contains("copied instead")),
            "{:?}",
            rep.warnings
        );
    }
    // The game rewrites the copied file: on clear it goes back to its source (copy-mode sync).
    write(&f.game.join("far.dll"), "far root, patched by the game");
    let clr = d.clear().unwrap();
    assert_eq!(
        fs::read_to_string(other.join(r"Mod Far\Root\far.dll")).unwrap(),
        "far root, patched by the game"
    );
    assert!(
        clr.synced_to_source.iter().any(|p| p.ends_with("far.dll")),
        "{clr:?}"
    );
    assert_eq!(tree(&f.game), before);
    assert!(!other.join("state").join("root-x.json").exists());
    let _ = fs::remove_dir_all(&other);
    let _ = fs::remove_dir_all(f.inst.parent().unwrap());
}
