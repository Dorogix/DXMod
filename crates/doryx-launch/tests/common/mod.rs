//! Shared helpers of the end-to-end tests.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Folder with the vendored usvfs 0.5.6.1 binaries.
pub fn usvfs_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\vendor\usvfs\0.5.6.1")
}

pub fn probe_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_doryx-probe"))
}

pub fn helper_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_doryx-launch"))
}

/// Scratch folder for a test, under the target dir (on D:), emptied first.
pub fn scratch(name: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

/// Panics when MO2 is running: tests must not run next to the live instance's MO2.
pub fn assert_mo2_not_running() {
    let pids = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(
        pids.is_empty(),
        "ModOrganizer.exe is running (pid {pids:?}); close it before running VFS tests"
    );
}

pub fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// Recursive listing: rel path → (is_dir, size, mtime, contents). Folder times are ignored
/// because adding and removing entries changes them.
pub fn tree(root: &Path) -> BTreeMap<String, (bool, u64, u64, Vec<u8>)> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().display().to_string();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                out.insert(rel, (true, 0, 0, Vec::new()));
                stack.push(p);
            } else {
                out.insert(
                    rel,
                    (false, m.len(), m.last_write_time(), fs::read(&p).unwrap()),
                );
            }
        }
    }
    out
}

/// Probe report lines split on tabs.
pub fn report(path: &Path) -> Vec<Vec<String>> {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("probe report {} missing: {e}", path.display()));
    text.lines()
        .map(|l| l.split('\t').map(str::to_string).collect())
        .collect()
}

/// Value column of the first `kind` line whose second column equals `key` (case-insensitive).
pub fn value(rep: &[Vec<String>], kind: &str, key: &str) -> Option<String> {
    rep.iter()
        .find(|l| {
            l.first().map(String::as_str) == Some(kind)
                && l.get(1).is_some_and(|k| {
                    k.eq_ignore_ascii_case(key) || k.to_lowercase() == key.to_lowercase()
                })
        })
        .map(|l| l[2..].join("\t"))
}

/// Unescapes the probe's `READ` values.
pub fn unesc(s: &str) -> String {
    s.replace("\\n", "\n")
        .replace("\\r", "\r")
        .replace("\\t", "\t")
        .replace("\\\\", "\\")
}

/// Quotes a path for a raw argument string.
pub fn q(p: &Path) -> String {
    format!("\"{}\"", p.display())
}
