//! A Steam game started while Steam is closed opens Steam itself, inside the launch's job, and
//! exits (16.11.2026: `SkyrimSE.exe` exited with code 53 and DXMod waited ~5 minutes on Steam).
//! The launch must end with the game, without waiting on Steam and without killing it.
//!
//! The «game» and «Steam» are copies of `doryx-probe.exe`; the real Steam is never started.

mod common;

use std::fs;
use std::time::{Duration, Instant};

use common::*;
use doryx_vfs::{LaunchSpec, Vfs, VfsConfig, VfsParams, WaitEnd, is_steam_process, launch};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    WaitForSingleObject,
};

/// An open process handle (closed on drop).
struct Proc(HANDLE);

impl Proc {
    fn open(pid: u32) -> Option<Proc> {
        // SAFETY: plain OpenProcess; the handle is closed on drop.
        let h = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        (!h.is_null()).then_some(Proc(h))
    }

    /// Exit code (259 = still running), waiting up to `wait_ms` for the process to end.
    fn code_after(&self, wait_ms: u32) -> Option<u32> {
        let mut code = 0u32;
        // SAFETY: valid handle.
        let ok = unsafe {
            let _ = WaitForSingleObject(self.0, wait_ms) == WAIT_OBJECT_0;
            GetExitCodeProcess(self.0, &mut code)
        };
        (ok != 0).then_some(code)
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        // SAFETY: our handle.
        unsafe { CloseHandle(self.0) };
    }
}

#[test]
fn launch_ends_without_waiting_on_steam_and_leaves_it_running() {
    assert_mo2_not_running();
    let base = scratch("steam-tree");
    // No spaces: the nested spawn arguments are split on spaces.
    let game = base.join("Game").join("SkyrimSE.exe");
    let steam = base.join("FakeSteam").join("steam.exe");
    let helper = base.join("FakeSteam").join("updaterhelper.exe"); // not a Steam name
    for exe in [&game, &steam, &helper] {
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::copy(probe_exe(), exe).unwrap();
    }
    assert!(!is_steam_process("updaterhelper.exe"));

    let mut cfg = VfsConfig::new(usvfs_dir());
    cfg.params = VfsParams::new(format!("dxmod_steam_{}", std::process::id()));
    cfg.log_file = Some(base.join("usvfs.log"));
    let vfs = Vfs::create(cfg).unwrap();

    // The game starts «Steam» and exits 53 after 1.5 s (time for «Steam» to start its helper);
    // both run on for 8 s.
    let steam_args = format!(
        "--spawn-sep ; {} --sleep;8000;--exit;0 --sleep 8000 --exit 0",
        helper.display()
    );
    let mut spec = LaunchSpec::new(&game);
    spec.cwd = Some(base.clone());
    spec.arguments = format!(
        "--spawn {} \"{steam_args}\" --sleep 1500 --exit 53",
        steam.display()
    );
    let started = Instant::now();
    let h = launch(&vfs, &spec).unwrap();
    let out = h
        .wait_timeout(Duration::from_secs(60))
        .expect("the launch ends");
    let took = started.elapsed();
    println!("launch ended after {took:?}: {out:?}");

    assert_eq!(out.end, WaitEnd::Completed);
    assert_eq!(out.exit_code, Some(53), "the game's own code");
    let game_exit = out
        .exits
        .iter()
        .find(|e| e.process.name.eq_ignore_ascii_case("SkyrimSE.exe"))
        .expect("the game is in the exits");
    assert_eq!(game_exit.code, Some(53));
    let life = game_exit.lifetime.expect("the game's run time is read");
    assert!(
        life >= Duration::from_millis(1400) && life < Duration::from_secs(6),
        "the game's own lifetime: {life:?}"
    );
    let names: Vec<String> = out
        .left_running
        .iter()
        .map(|p| p.name.to_lowercase())
        .collect();
    assert!(
        names.contains(&"steam.exe".to_string())
            && names.contains(&"updaterhelper.exe".to_string()),
        "Steam and its child were left running, not waited on: {:?}",
        out.left_running
    );
    assert!(!out.job_kept_open, "DXMod's jobs never kill on close");

    // Both still run right after the launch ended (the launch did not wait for them, and
    // nothing killed them)...
    let procs: Vec<(u32, Proc)> = out
        .left_running
        .iter()
        .map(|p| {
            (
                p.pid,
                Proc::open(p.pid).expect("still running, so it opens"),
            )
        })
        .collect();
    for (pid, p) in &procs {
        assert_eq!(p.code_after(0), Some(259), "pid {pid} still running");
    }
    assert!(
        took < Duration::from_secs(7),
        "ended long before «Steam» did: {took:?}"
    );
    // ...after the handle is dropped (the job closed) too, and they end by themselves with
    // their own code 0 (a killed job would give 1).
    drop(h);
    for (pid, p) in &procs {
        assert_eq!(
            p.code_after(0),
            Some(259),
            "pid {pid} survives the closed job"
        );
    }
    for (pid, p) in &procs {
        assert_eq!(p.code_after(20_000), Some(0), "pid {pid} ended by itself");
    }
    drop(vfs);
    let _ = fs::remove_dir_all(&base);
}
