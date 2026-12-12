//! Credential Manager copies of the Nexus key that app tests make (`DXMod/NexusApiKey-apptest-…`,
//! with the test process id in the name): a run cut short (a power cut, a killed `cargo test`)
//! leaves them behind, so the first core of the next run removes those whose process is gone.
//! The real `DXMod/NexusApiKey` is never listed, read or removed.

use std::collections::HashSet;
use std::sync::Once;

use doryx_nexus::credentials;

/// Prefix of every app-test target (`nexus::key_target` in tests and the tests' own targets).
pub(crate) const APPTEST_PREFIX: &str = "DXMod/NexusApiKey-apptest-";

/// Whether `target` is an app-test copy whose test process is gone: it starts with
/// [`APPTEST_PREFIX`], and none of its numbers above 4 (one of them is the pid; 0 and 4 are the
/// system's own processes, never a test) is a running process. A name with no such number is
/// not ours to judge and stays.
pub(crate) fn stale_apptest_target(target: &str, alive: impl Fn(u32) -> bool) -> bool {
    let Some(rest) = target.strip_prefix(APPTEST_PREFIX) else {
        return false;
    };
    let pids: Vec<u32> = rest
        .split('-')
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|s| s.parse().ok())
        .filter(|&n| n > 4)
        .collect();
    !pids.is_empty() && !pids.into_iter().any(alive)
}

/// Removes the stale app-test copies (see [`stale_apptest_target`]); returns their names. The
/// targets are listed before the processes, so a copy made by a process started meanwhile is
/// listed only if that process is already in the process list.
pub(crate) fn sweep_stale_apptest_keys() -> Vec<String> {
    let Ok(targets) = credentials::targets_with_prefix(APPTEST_PREFIX) else {
        return Vec::new();
    };
    let alive: HashSet<u32> = doryx_vfs::running_processes().into_iter().map(|p| p.pid).collect();
    let mut removed = Vec::new();
    for t in targets {
        if stale_apptest_target(&t, |pid| alive.contains(&pid)) && credentials::delete(&t).unwrap_or(false) {
            removed.push(t);
        }
    }
    removed
}

/// [`sweep_stale_apptest_keys`] once per test process (called when the first core is made).
pub(crate) fn sweep_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        sweep_stale_apptest_keys();
    });
}

#[test]
fn names_without_the_apptest_prefix_are_never_swept() {
    let dead = |_: u32| false;
    for name in [
        credentials::KEY_TARGET,
        "DXMod/NexusApiKey-12345",
        "DXMod/NexusApiKey-ipctest-12345",
        "DXMod/NexusApiKey-test-12345-1",
        "DXMod/NexusApiKey-e2e-1",
        "DXMod/NexusApiKey-apptest",
        "DXMod/NexusApiKeyapptest-12345",
        "dxmod/nexusapikey-apptest-12345",
        "DXMod/NexusApiKey-Apptest-12345",
        "x/DXMod/NexusApiKey-apptest-12345",
        " DXMod/NexusApiKey-apptest-12345",
        "",
    ] {
        assert!(!stale_apptest_target(name, dead), "{name}");
    }
}

#[test]
fn apptest_copies_of_gone_processes_are_stale_and_live_ones_stay() {
    let dead = |_: u32| false;
    // The leftovers seen on the owner's PC, and the formats tests make.
    for name in [
        "DXMod/NexusApiKey-apptest-updates-24068-2",
        "DXMod/NexusApiKey-apptest-pair-slow-11536-3",
        "DXMod/NexusApiKey-apptest-pair-limit-11536-2",
        "DXMod/NexusApiKey-apptest-tools-free-18060",
        "DXMod/NexusApiKey-apptest-18060",
        "DXMod/NexusApiKey-apptest-marks-a-18060-0",
    ] {
        assert!(stale_apptest_target(name, dead), "{name}");
        // Its process still runs (another test run right now): it stays.
        assert!(!stale_apptest_target(name, |p| p == 24068 || p == 11536 || p == 18060), "{name}");
    }
    // No pid in the name: not judged.
    assert!(!stale_apptest_target("DXMod/NexusApiKey-apptest-tools", dead));
    assert!(!stale_apptest_target("DXMod/NexusApiKey-apptest-x-0-4", dead));
}

#[test]
fn the_sweep_removes_a_gone_process_copy_and_keeps_its_own() {
    use doryx_nexus::secret::ApiKey;
    let key = ApiKey::parse("fake-test-key-not-real").unwrap();
    // 4294967292: a multiple of 4 above any real pid, so never a running process.
    let gone = format!("{APPTEST_PREFIX}sweep-4294967292");
    let own = format!("{APPTEST_PREFIX}sweep-own-{}", std::process::id());
    credentials::store(&gone, &key).unwrap();
    credentials::store(&own, &key).unwrap();
    let removed = sweep_stale_apptest_keys();
    let own_kept = credentials::load(&own).unwrap().is_some();
    let gone_left = credentials::load(&gone).unwrap().is_some();
    let _ = credentials::delete(&own);
    let _ = credentials::delete(&gone);
    // (A sweep of a parallel run may have removed it first.)
    assert!(!gone_left, "{removed:?}");
    assert!(own_kept, "{removed:?}");
    assert!(removed.iter().all(|t| t.starts_with(APPTEST_PREFIX) && t != &own), "{removed:?}");
}
