//! Read-only runs on the owner's build (`cargo test -p doryx-dedup --test real_build -- --ignored
//! --nocapture`). Nothing in the build is written: the store goes to the lab folder; files are
//! only listed, stamped by handle and read. Skipped when the game or MO2 runs.

mod common;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use doryx_dedup::fsops::FileId;
use doryx_dedup::policy::{self, Kind};
use doryx_dedup::scan::{self, ScanControl, ScanInput};
use doryx_dedup::store::Store;

const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
/// The generator outputs of the research (`docs\notes\dedup-store-design.md` §1.3); the app's
/// own detection (doryx-sort rules) is checked by the app's real-build test.
const GENERATORS: [&str; 16] = [
    "Bodyslide Output - 6 Clothing Sets",
    "Bodyslide Output - Anatomica Male Body",
    "Bodyslide Output ORIGINAL",
    "Bodyslide Output OSTIM",
    "Collision Constable Output",
    "ESLifier_Output",
    "PGpatcher_Output",
    "Pandora_Output",
    "Pandora_Output OSTIM",
    "Portal Strict Lights xEdit Patcher",
    "Seasonal DynDOLOD_Output",
    "Seasonal Grass Cache",
    "Seasonal SSE_LodGen",
    "Seasonal TexGen_Output",
    "Synthesis_Output",
    "АУТПУТЫ_separator",
];

fn busy() -> Option<String> {
    let out = std::process::Command::new("tasklist").arg("/FO").arg("CSV").arg("/NH").output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).to_lowercase();
    ["skyrimse.exe", "modorganizer.exe", "skse64_loader.exe"]
        .into_iter()
        .find(|p| s.contains(&format!("\"{p}\"")))
        .map(str::to_owned)
}

const GIB: f64 = (1u64 << 30) as f64;

/// The plan numbers of §1.4 from a scan: groups of ≥ 2 eligible physical files ≥ `min`.
fn plan_numbers(res: &scan::ScanResult, min: u64) -> (usize, usize, u64) {
    let (mut groups, mut files, mut bytes) = (0, 0, 0u64);
    for g in &res.groups {
        if g.size < min {
            continue;
        }
        let ids: HashSet<FileId> = g.recs.iter().map(|&i| res.recs[i as usize].id).collect();
        if ids.len() < 2 {
            continue;
        }
        groups += 1;
        files += ids.len();
        bytes += (ids.len() as u64 - 1) * g.size;
    }
    (groups, files, bytes)
}

#[test]
#[ignore = "reads the owner's build (read-only, ~1 min)"]
fn real_build_scan_numbers_read_only() {
    if let Some(p) = busy() {
        println!("SKIPPED: {p} is running");
        return;
    }
    let inst = PathBuf::from(INSTANCE);
    let mods = inst.join("mods");
    assert!(mods.is_dir());
    let lab = common::lab("real-store");
    let st = Store::new(lab.join("store"));
    let input = ScanInput {
        mods_dir: mods.clone(),
        overwrite: Some(inst.join("overwrite")),
        generators: GENERATORS.iter().map(|g| g.to_lowercase()).collect(),
        kinds: Kind::defaults(),
        // The owner's setting (64 KiB) unless `DXMOD_DEDUP_MIN` asks for another scan floor.
        min: std::env::var("DXMOD_DEDUP_MIN").ok().and_then(|v| v.parse().ok()).unwrap_or(policy::DEFAULT_MIN),
        threads: std::env::var("DXMOD_DEDUP_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(8, |n| n.get())),
        background: std::env::var_os("DXMOD_DEDUP_FOREGROUND").is_none(),
    };
    let cancel = AtomicBool::new(false);
    let ctl = ScanControl { cancel: &cancel, pause: &|| None, progress: &|_| {} };
    let t = Instant::now();
    let cold = scan::scan(&input, &st, &ctl).unwrap();
    let cold_s = t.elapsed().as_secs_f64();
    let s = &cold.summary;
    println!(
        "FIRST scan: {cold_s:.1} s ({:?}); mods {}, files walked {}, eligible {}, hashed {}, read {:.1} GiB, errors {}",
        s.phases_ms, s.mods, s.files_walked, s.files_seen, s.files_hashed, s.bytes_read as f64 / GIB, s.errors.len()
    );
    for e in s.errors.iter().take(5) {
        println!("  error: {e}");
    }
    for l in &s.left_out {
        println!("  left out {:?}: {} files, {:.2} GiB", l.reason, l.files, l.bytes as f64 / GIB);
    }
    let (g, f, b) = plan_numbers(&cold, policy::DEFAULT_MIN);
    println!("PLAN (≥64 KiB, default kinds): {:.2} GiB in {g} groups, {f} files", b as f64 / GIB);
    if input.min <= policy::MIN_FLOOR {
        let (g4, f4, b4) = plan_numbers(&cold, policy::MIN_FLOOR);
        println!("PLAN (≥4 KiB): {:.2} GiB in {g4} groups, {f4} files", b4 as f64 / GIB);
    }
    println!("threads {}, background {}", input.threads, input.background);
    let biggest = cold.groups.iter().map(|g| g.recs.len()).max().unwrap_or(0);
    println!("largest group: {biggest} names");
    let mut by_kind: HashMap<&'static str, u64> = HashMap::new();
    for gr in cold.groups.iter().filter(|g| g.size >= policy::DEFAULT_MIN) {
        let k = policy::kind_of_path(&doryx_core::text::fold_case(cold.recs[gr.recs[0] as usize].path.split_once('\\').unwrap().1)).unwrap();
        let ids: HashSet<FileId> = gr.recs.iter().map(|&i| cold.recs[i as usize].id).collect();
        *by_kind.entry(k.id()).or_default() += (ids.len() as u64 - 1) * gr.size;
    }
    println!("by kind: {:?}", by_kind.iter().map(|(k, v)| (*k, format!("{:.2}", *v as f64 / GIB))).collect::<Vec<_>>());

    let t = Instant::now();
    let warm = scan::scan(&input, &st, &ctl).unwrap();
    let warm_s = t.elapsed().as_secs_f64();
    println!("WARM scan: {warm_s:.1} s ({:?}); hashed {}", warm.summary.phases_ms, warm.summary.files_hashed);
    assert_eq!(warm.summary.files_hashed, 0, "nothing changed: everything from the cache");
    assert_eq!(plan_numbers(&warm, policy::DEFAULT_MIN), (g, f, b));
    // §1.4: ≈ 20,21 GiB, 9 593 groups, 24 259 files (the build may have changed a little since).
    let gib = b as f64 / GIB;
    assert!((19.0..21.5).contains(&gib), "{gib:.2} GiB");
    assert!((9_000..10_200).contains(&g), "{g} groups");
    assert!((22_500..26_000).contains(&f), "{f} files");
    assert!(warm_s < 10.0, "warm scan {warm_s:.1} s");
    common::clean(&lab);
}

#[allow(dead_code)]
fn unused(_: &Path) {}
