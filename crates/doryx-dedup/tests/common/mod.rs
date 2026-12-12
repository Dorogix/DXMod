//! Lab helpers: fake `mods\` folders on the build volume (hard links need NTFS).
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use doryx_dedup::fsops;
use doryx_dedup::ops::{ApplyGroup, Want};
use doryx_dedup::policy::{self, Kind};
use doryx_dedup::scan::{self, ScanControl, ScanInput, ScanResult};
use doryx_dedup::store::Store;

/// A fresh lab folder: `DXMOD_DEDUP_LAB` (the agent's `target-work\dedup\lab`) or the target
/// dir's tmp folder. Panics unless it is NTFS.
pub fn lab(name: &str) -> PathBuf {
    let base = std::env::var_os("DXMOD_DEDUP_LAB")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("dedup-lab"));
    let p = base.join(format!("{name}-{}", std::process::id()));
    clean(&p);
    fs::create_dir_all(&p).unwrap();
    assert_eq!(fsops::file_system(&p).unwrap(), "NTFS", "the lab must be on NTFS: {}", p.display());
    p
}

/// Removes a lab folder, read-only files included.
pub fn clean(p: &Path) {
    if !p.exists() {
        return;
    }
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&d) {
            for e in rd.flatten() {
                let path = e.path();
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    stack.push(path);
                } else if let Ok(s) = fsops::stat(&path)
                    && s.attrs & fsops::ATTR_READONLY != 0
                {
                    let _ = fsops::set_attributes(&path, s.attrs & !fsops::ATTR_READONLY);
                }
            }
        }
    }
    let _ = fs::remove_dir_all(p);
}

/// Deterministic bytes.
pub fn bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

pub fn put(p: &Path, data: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, data).unwrap();
}

/// FILETIME of a day in 2025 (+ `n` seconds).
pub fn ft(n: u64) -> u64 {
    133_800_000_000_000_000 + n * 10_000_000
}

pub fn input(mods: &Path, generators: &[&str]) -> ScanInput {
    ScanInput {
        mods_dir: mods.to_path_buf(),
        overwrite: Some(mods.parent().unwrap().join("overwrite")),
        generators: generators.iter().map(|g| g.to_lowercase()).collect::<HashSet<String>>(),
        kinds: Kind::defaults(),
        min: policy::MIN_FLOOR,
        threads: 4,
        background: false,
    }
}

pub fn run_scan(mods: &Path, st: &Store, generators: &[&str]) -> ScanResult {
    let cancel = AtomicBool::new(false);
    let ctl = ScanControl { cancel: &cancel, pause: &|| None, progress: &|_| {} };
    scan::scan(&input(mods, generators), st, &ctl).expect("scan")
}

/// Every group of a scan as an apply job: the first name (by path) keeps its data.
pub fn plan_all(res: &ScanResult) -> Vec<ApplyGroup> {
    res.groups
        .iter()
        .map(|g| {
            let w = |i: u32| {
                let r = &res.recs[i as usize];
                Want { path: r.path.clone(), size: r.size, mtime: r.mtime, id: r.id }
            };
            ApplyGroup {
                group: g.id(),
                hash: g.full,
                size: g.size,
                keeper: w(g.recs[0]),
                members: g.recs[1..].iter().map(|&i| w(i)).collect(),
            }
        })
        .collect()
}

/// Every file under `root` (rel → bytes).
pub fn contents(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                stack.push(p);
            } else {
                out.insert(p.strip_prefix(root).unwrap().display().to_string(), fs::read(&p).unwrap());
            }
        }
    }
    out
}

/// Temporary names left in `root`.
pub fn temps(root: &Path) -> Vec<String> {
    contents(root)
        .into_keys()
        .filter(|k| k.contains(".dxmod-link") || k.contains(".dxmod-split") || k.contains(".dxmod-copy"))
        .collect()
}

pub fn id(p: &Path) -> fsops::FileId {
    fsops::stat(p).unwrap().id
}

pub fn ids(paths: &[PathBuf]) -> BTreeSet<fsops::FileId> {
    paths.iter().map(|p| id(p)).collect()
}
