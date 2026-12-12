//! Read-only check against the user's live TrueAE instance. Ignored by default:
//! `cargo test -p doryx-launch --test real_instance -- --ignored --nocapture`
//!
//! Builds MO2's full mapping for profile "V5.4 NO-LORE", applies it under a unique instance
//! name and starts only `doryx-probe.exe` (never the game) with its working directory and report
//! outside the instance. The probe only lists and opens files. Nothing under the instance is
//! written: the test refuses to apply when a destination parent would have to be created, and
//! verifies afterwards that `overwrite`, the profile and the `Stock Game` root are unchanged.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use common::*;
use doryx_vfs::{
    LaunchSpec, LocalSaves, LogLevel, MappingPlan, Mo2PlanInput, PluginLists, ProfileInis,
    RootConfig, RootDeployer, TRUEAE_EXCLUSIONS, Vfs, VfsConfig, VfsParams, WaitEnd, launch,
    parse_exclusions, paths,
};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
const PROFILE: &str = "V5.4 NO-LORE";

/// (working set, peak working set, private commit) in MiB.
fn memory() -> (u64, u64, u64) {
    // SAFETY: zeroed POD struct with cb set; pseudo handle of the current process.
    let mut c: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    c.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    let mb = |b: usize| b as u64 / (1024 * 1024);
    (
        mb(c.WorkingSetSize),
        mb(c.PeakWorkingSetSize),
        mb(c.PagefileUsage),
    )
}

/// Shallow listing (name, size, mtime) used to prove nothing was written.
fn shallow(dir: &Path) -> Vec<(String, u64, u64)> {
    use std::os::windows::fs::MetadataExt;
    let mut v: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| {
            let m = e.metadata().unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                m.len(),
                if m.is_dir() { 0 } else { m.last_write_time() },
            )
        })
        .collect();
    v.sort();
    v
}

/// Enabled mods from `modlist.txt` in ascending priority (`+` lines, bottom line first).
fn enabled_mods(inst: &Path) -> Vec<PathBuf> {
    let text = fs::read_to_string(inst.join("profiles").join(PROFILE).join("modlist.txt")).unwrap();
    let mut mods: Vec<PathBuf> = text
        .lines()
        .map(|l| l.trim_start_matches('\u{feff}'))
        .filter(|l| l.starts_with('+'))
        .map(|l| l[1..].trim())
        .filter(|name| !name.eq_ignore_ascii_case("overwrite"))
        .map(|name| inst.join("mods").join(name))
        .filter(|p| p.is_dir())
        .collect();
    mods.reverse();
    mods
}

#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_instance_read_only_probe() {
    assert_mo2_not_running();
    for exe in ["SkyrimSE.exe", "skse64_loader.exe"] {
        assert!(doryx_vfs::pids_by_name(exe).is_empty(), "{exe} is running");
    }
    let inst = Path::new(INSTANCE);
    let profile = inst.join("profiles").join(PROFILE);
    let game = inst.join("Stock Game");
    let data = game.join("data");
    let my_games = paths::my_games_dir("Skyrim Special Edition").unwrap();
    let lad = paths::local_app_data_dir()
        .unwrap()
        .join("Skyrim Special Edition");
    let out = scratch("real");

    let mods = enabled_mods(inst);
    println!("enabled mods mapped: {}", mods.len());

    // Root deploy set, computed read-only (plan() never writes; nothing is deployed here).
    let roots: Vec<PathBuf> = mods
        .iter()
        .map(|m| m.join("Root"))
        .filter(|r| r.is_dir())
        .collect();
    let root = RootDeployer::new(RootConfig {
        game_dir: game.clone(),
        mod_roots: roots.clone(),
        overwrite_root: inst.join(r"overwrite\Root"),
        exclusions: parse_exclusions(TRUEAE_EXCLUSIONS),
        state_dir: out.join("root-state"),
        mo2_dir: Some(inst.to_path_buf()),
        hash: true,
        sync_root: None,
    });
    let rplan = root.plan().unwrap();
    println!(
        "Root: {} mod Root folders, {} files to link, {} game files would be backed up, MO2 build active: {:?}",
        roots.len(),
        rplan.files.len(),
        rplan.replaces.len(),
        root.mo2_build_active()
    );
    assert!(
        rplan
            .files
            .iter()
            .any(|f| f.rel.as_os_str().eq_ignore_ascii_case("skse64_loader.exe"))
    );
    assert!(!out.join("root-state").exists());
    let plan = MappingPlan::mo2_compatible(&Mo2PlanInput {
        game_data_dir: data.clone(),
        mods,
        overwrite_dir: inst.join("overwrite"),
        local_saves: Some(LocalSaves {
            profile_saves_dir: profile.join("saves"),
            mo_saves_dir: my_games.join("__MO_Saves"),
        }),
        plugin_lists: Some(PluginLists {
            plugins_txt: profile.join("plugins.txt"),
            loadorder_txt: profile.join("loadorder.txt"),
            local_app_data_dir: lad.clone(),
        }),
        profile_inis: Some(ProfileInis {
            files: ["skyrim.ini", "skyrimprefs.ini", "skyrimcustom.ini"]
                .iter()
                .map(|f| profile.join(f))
                .collect(),
            my_games_dir: my_games.clone(),
        }),
        custom_overwrite: None,
        extra: Vec::new(),
    })
    .unwrap();
    // Safety: applying must not create any folder.
    for m in &plan.entries {
        let parent = m.destination.parent().unwrap();
        assert!(
            parent.is_dir(),
            "destination parent missing, refusing to apply: {}",
            parent.display()
        );
    }

    let before = (
        shallow(&inst.join("overwrite")),
        shallow(&profile),
        shallow(&game),
    );

    let mut cfg = VfsConfig::new(usvfs_dir());
    cfg.params = VfsParams::new(format!("dxmod_real_{}", std::process::id()));
    cfg.params.log_level = LogLevel::Info;
    cfg.log_file = Some(out.join("usvfs.log"));
    let vfs = Vfs::create(cfg).unwrap();
    let mem0 = memory();

    let t = Instant::now();
    let stats = vfs
        .apply_plan(&plan, &mut |_| {}, &AtomicBool::new(false))
        .unwrap();
    let map_time = t.elapsed();
    let mem1 = memory();
    assert!(stats.created_dirs.is_empty());
    println!(
        "mapping: {} dirs + {} files in {:.2?} ({} failures)",
        stats.dirs,
        stats.files,
        map_time,
        stats.failures.len()
    );
    for f in stats.failures.iter().take(10) {
        println!(
            "  failure #{}: {} -> {}: {}",
            f.index,
            f.mapping.source.display(),
            f.mapping.destination.display(),
            f.error
        );
    }

    let t = Instant::now();
    let dump_size = vfs.dump_size();
    println!(
        "VFS dump size: {dump_size} bytes ({:.1} MiB) in {:.2?}",
        dump_size as f64 / 1048576.0,
        t.elapsed()
    );
    println!(
        "process memory MiB (working set, peak, private): before map {mem0:?}, after map {mem1:?}"
    );

    let rep_path = out.join("real.txt");
    let mut spec = LaunchSpec::new(probe_exe());
    spec.cwd = Some(out.clone());
    spec.arguments = [
        format!("--out {}", q(&rep_path)),
        "--limit 15".into(),
        format!("--list {}", q(&data.join(r"SKSE\Plugins"))),
        format!("--stat {}", q(&data.join("Skyrim.esm"))),
        format!("--stat {}", q(&data.join("Dawnguard.esm"))),
        format!("--stat {}", q(&data.join("Update.esm"))),
        format!("--stat {}", q(&lad.join("plugins.txt"))),
        format!("--stat {}", q(&my_games.join("skyrimcustom.ini"))),
        format!("--list {}", q(&my_games.join("__MO_Saves"))),
        "--env SteamAPPId".into(),
    ]
    .join(" ");
    let t = Instant::now();
    let outcome = launch(&vfs, &spec)
        .unwrap()
        .wait_timeout(Duration::from_secs(120))
        .expect("probe finished");
    println!(
        "probe ran in {:.2?}: {:?} exit {:?}",
        t.elapsed(),
        outcome.end,
        outcome.exit_code
    );
    assert_eq!(outcome.end, WaitEnd::Completed);
    assert_eq!(outcome.exit_code, Some(0));
    let rep = report(&rep_path);
    for l in rep.iter().filter(|l| l[0] != "ENTRY") {
        println!("  {}", l.join(" | "));
    }
    let plugins_count: usize = value(
        &rep,
        "LIST",
        &data.join(r"SKSE\Plugins").display().to_string(),
    )
    .unwrap()
    .parse()
    .unwrap();
    assert!(
        plugins_count > 100,
        "SKSE\\Plugins populated: {plugins_count}"
    );
    for f in ["Skyrim.esm", "Dawnguard.esm", "Update.esm"] {
        let v = value(&rep, "FILE", &data.join(f).display().to_string()).unwrap();
        assert!(v.starts_with("OK"), "{f}: {v}");
    }
    assert!(
        !game.join(r"Data\Dawnguard.esm").exists(),
        "Dawnguard.esm only exists in mods\\DLC Dawnguard"
    );
    assert!(
        value(&rep, "FILE", &lad.join("plugins.txt").display().to_string())
            .unwrap()
            .starts_with("OK")
    );
    assert_eq!(value(&rep, "ENV", "SteamAPPId").as_deref(), Some("489830"));

    assert!(vfs.hooked_processes().is_empty());
    drop(vfs);
    let after = (
        shallow(&inst.join("overwrite")),
        shallow(&profile),
        shallow(&game),
    );
    assert!(before == after, "the instance was modified");
    println!("instance unchanged (overwrite, profile, Stock Game root)");
    let _ = fs::remove_dir_all(&out);
}
