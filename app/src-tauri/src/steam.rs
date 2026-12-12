//! Steam before the game (MO2's `checkSteam`, `spawn.cpp:611-693`).
//!
//! The Steam version of Skyrim SE (`steam_api64.dll` next to `SkyrimSE.exe`; GOG has none)
//! needs a running Steam. Started while Steam is closed, the game starts Steam itself and exits
//! (code 53), and Steam then runs inside DXMod's job (16.11.2026: DXMod waited ~5 minutes on it).
//! So before a game launch DXMod checks for `steam.exe` and, when it is missing, starts Steam
//! the way MO2 offers to: a plain process outside the job and the VFS (`SteamExe` from
//! `HKCU\Software\Valve\Steam`, `-silent`), then waits until Steam is up. This happens before
//! anything of the launch is written, so a refusal leaves nothing to undo.
//!
//! **Ready** is either rule:
//! - the registry: `ActiveProcess\pid` is a live `steam.exe` and `ActiveProcess\ActiveUser` is
//!   not 0 (logged in);
//! - or, because that key can be stale (on 16.11.2026 it said pid 0 / ActiveUser 0 while Steam
//!   ran and the game played fine through it): a `steam.exe` has been alive for [`SETTLE`] and a
//!   `steamwebhelper.exe` (Steam's window) runs.
//!
//! When neither holds within [`READY_TIMEOUT`] but `steam.exe` is alive, the launch goes on
//! anyway (a game that still fails is never waited on with Steam, and the timeline says why).
//! DXMod refuses only when Steam is not found, cannot be started, or its `steam.exe` never
//! appeared or closed again.
//!
//! Everything that touches the machine goes through [`SteamEnv`]; tests never start Steam.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::AppError;

/// How long DXMod waits for a Steam it started to be ready.
pub(crate) const READY_TIMEOUT: Duration = Duration::from_secs(90);
/// How often it looks.
pub(crate) const POLL: Duration = Duration::from_millis(500);
/// Without the registry: how long `steam.exe` must have been alive (with its web helper
/// running) to count as ready.
pub(crate) const SETTLE: Duration = Duration::from_secs(15);

/// The step shown while Steam opens.
pub(crate) const STEP_OPENING: &str = "Открываю Steam — без него игра не запустится…";
/// The step shown when Steam is still opening after [`READY_TIMEOUT`] and the launch goes on.
pub(crate) const STEP_STILL_OPENING: &str = "Steam ещё открывается — запускаю игру";

/// What `HKCU\Software\Valve\Steam` says (missing values are `None` / 0).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SteamRegistry {
    /// `SteamExe` (`e:/program files (x86)/steam/steam.exe`).
    pub steam_exe: Option<String>,
    /// `SteamPath`.
    pub steam_path: Option<String>,
    /// `ActiveProcess\pid`: the running client (0 when Steam is closed).
    pub pid: u32,
    /// `ActiveProcess\ActiveUser`: the logged-in account (0 = nobody).
    pub active_user: u32,
}

/// Steam as DXMod saw it right before a game launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SteamAtLaunch {
    /// `steam.exe` was already running.
    Running,
    /// Steam was closed; DXMod opened it (ready, or still opening after the wait).
    Opened,
}

/// The machine, as far as the Steam check needs it.
pub(crate) trait SteamEnv {
    /// Pids of running `steam.exe` processes.
    fn steam_pids(&self) -> Vec<u32>;
    /// A `steamwebhelper.exe` (Steam's window) runs.
    fn webhelper_running(&self) -> bool;
    fn registry(&self) -> SteamRegistry;
    /// Starts Steam detached, outside DXMod's jobs and the VFS. Returns its pid.
    fn start(&self, exe: &Path) -> io::Result<u32>;
    fn sleep(&self, d: Duration);
}

/// Whether the game is a Steam copy: `steam_api64.dll` / `steam_api.dll` in the game folder
/// (MO2 checks the same two files) or in a `Root` folder deployed into it.
pub(crate) fn needs_steam(game_dir: &Path, root_dirs: &[PathBuf]) -> bool {
    std::iter::once(game_dir)
        .chain(root_dirs.iter().map(PathBuf::as_path))
        .any(|d| {
            ["steam_api64.dll", "steam_api.dll"]
                .iter()
                .any(|f| d.join(f).is_file())
        })
}

/// `steam.exe` from the registry: `SteamExe`, else `SteamPath\steam.exe`; only an existing
/// file.
pub(crate) fn steam_exe(reg: &SteamRegistry) -> Option<PathBuf> {
    let clean = |s: &str| PathBuf::from(s.trim().replace('/', "\\"));
    reg.steam_exe
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(clean)
        .filter(|p| p.is_file())
        .or_else(|| {
            reg.steam_path
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| clean(s).join("steam.exe"))
                .filter(|p| p.is_file())
        })
}

/// Steam is up: the registry names a live `steam.exe` and an account is logged in.
pub(crate) fn is_ready(reg: &SteamRegistry, steam_pids: &[u32]) -> bool {
    reg.pid != 0 && steam_pids.contains(&reg.pid) && reg.active_user != 0
}

/// Makes sure Steam runs before a game launch: nothing to do when `steam.exe` runs; else opens
/// it and waits up to `timeout` for it to be ready (see the module: the registry, or `steam.exe`
/// alive for `settle` with its web helper). Still not ready but alive at the timeout: the launch
/// goes on. `step` shows what happens, `log` writes `dxmod.log`. An error is the Russian text
/// for the user (Steam not found, not started, or its `steam.exe` gone); nothing was started
/// then except, possibly, Steam itself.
pub(crate) fn ensure_steam(
    env: &dyn SteamEnv,
    step: &dyn Fn(&str),
    log: &dyn Fn(&str),
    timeout: Duration,
    settle: Duration,
    poll: Duration,
) -> Result<SteamAtLaunch, AppError> {
    let running = env.steam_pids();
    if !running.is_empty() {
        let reg = env.registry();
        log(&format!(
            "steam: running (steam.exe {running:?}; registry pid {}, ActiveUser {})",
            reg.pid,
            if reg.active_user != 0 { "set" } else { "0" }
        ));
        return Ok(SteamAtLaunch::Running);
    }
    let reg = env.registry();
    let Some(exe) = steam_exe(&reg) else {
        log(&format!(
            "steam: not running and not found (SteamExe {:?}, SteamPath {:?})",
            reg.steam_exe, reg.steam_path
        ));
        return Err(AppError::new(
            "Steam не запущен, и DXMod не нашёл его: в реестре нет пути к Steam \
             (HKCU\\Software\\Valve\\Steam). Откройте Steam сами и запустите игру снова.",
        ));
    };
    step(STEP_OPENING);
    log(&format!(
        "steam: not running; starting {} -silent",
        exe.display()
    ));
    let pid = env.start(&exe).map_err(|e| {
        log(&format!("steam: start failed: {e}"));
        AppError::new(format!(
            "Не удалось открыть Steam ({}): {e}. Откройте Steam сами и запустите игру снова.",
            exe.display()
        ))
    })?;
    let mut waited = Duration::ZERO;
    // Since when (in the wait) a `steam.exe` has been alive without a break; whether one ever was.
    let mut alive_since: Option<Duration> = None;
    let mut ever_alive = false;
    loop {
        let reg = env.registry();
        let pids = env.steam_pids();
        if is_ready(&reg, &pids) {
            log(&format!(
                "steam: ready after {:.1} s by the registry (started pid {pid}, client pid {}, \
                 account logged in)",
                waited.as_secs_f64(),
                reg.pid
            ));
            return Ok(SteamAtLaunch::Opened);
        }
        if pids.is_empty() {
            alive_since = None;
        } else {
            ever_alive = true;
            let since = *alive_since.get_or_insert(waited);
            if waited - since >= settle && env.webhelper_running() {
                log(&format!(
                    "steam: ready after {:.1} s by the fallback (steam.exe {pids:?} alive {} s and \
                     steamwebhelper.exe running); registry not updated (pid {}, ActiveUser {})",
                    waited.as_secs_f64(),
                    (waited - since).as_secs(),
                    reg.pid,
                    if reg.active_user != 0 { "set" } else { "0" }
                ));
                return Ok(SteamAtLaunch::Opened);
            }
        }
        if waited >= timeout {
            let secs = timeout.as_secs();
            if !pids.is_empty() {
                // Up but not confirmed: go on. A game that still fails is not waited on with
                // Steam, and its timeline title says why.
                step(STEP_STILL_OPENING);
                log(&format!(
                    "steam: not confirmed ready after {secs} s, steam.exe {pids:?} alive \
                     (registry pid {}, ActiveUser {}, steamwebhelper.exe {}); launching anyway",
                    reg.pid,
                    if reg.active_user != 0 { "set" } else { "0" },
                    if env.webhelper_running() {
                        "running"
                    } else {
                        "not running"
                    }
                ));
                return Ok(SteamAtLaunch::Opened);
            }
            log(&format!(
                "steam: no steam.exe after {secs} s ({}); launch stopped",
                if ever_alive {
                    "it closed again"
                } else {
                    "it never appeared"
                }
            ));
            return Err(AppError::new(if ever_alive {
                "Steam закрылся, так и не открывшись. Откройте Steam сами и запустите игру снова."
                    .to_string()
            } else {
                format!(
                    "Steam не открылся за {secs} с. Откройте Steam сами и запустите игру снова."
                )
            }));
        }
        env.sleep(poll);
        waited += poll;
    }
}

/// The real machine: Toolhelp snapshot, `HKCU\Software\Valve\Steam`, `CreateProcess`.
/// (Never used by tests, see [`with_env`].)
#[cfg_attr(test, allow(dead_code))]
pub(crate) struct RealSteam;

impl SteamEnv for RealSteam {
    fn steam_pids(&self) -> Vec<u32> {
        doryx_vfs::pids_by_name("steam.exe")
    }

    fn webhelper_running(&self) -> bool {
        !doryx_vfs::pids_by_name("steamwebhelper.exe").is_empty()
    }

    fn registry(&self) -> SteamRegistry {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let mut reg = SteamRegistry::default();
        if let Ok(k) = hkcu.open_subkey_with_flags(r"Software\Valve\Steam", KEY_READ) {
            reg.steam_exe = k.get_value::<String, _>("SteamExe").ok();
            reg.steam_path = k.get_value::<String, _>("SteamPath").ok();
        }
        if let Ok(k) = hkcu.open_subkey_with_flags(r"Software\Valve\Steam\ActiveProcess", KEY_READ)
        {
            reg.pid = k.get_value::<u32, _>("pid").unwrap_or(0);
            reg.active_user = k.get_value::<u32, _>("ActiveUser").unwrap_or(0);
        }
        reg
    }

    fn start(&self, exe: &Path) -> io::Result<u32> {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        const ERROR_ACCESS_DENIED: i32 = 5;
        let spawn = |flags: u32| {
            let mut cmd = Command::new(exe);
            cmd.arg("-silent")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(flags);
            if let Some(dir) = exe.parent() {
                cmd.current_dir(dir);
            }
            cmd.spawn()
        };
        let base = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
        // Out of any job DXMod itself runs in (some shells kill their job on close); a job
        // that forbids breaking away refuses with «access denied», then Steam starts inside it.
        let child = match spawn(base | CREATE_BREAKAWAY_FROM_JOB) {
            Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) => spawn(base)?,
            r => r?,
        };
        // Dropping the child only closes DXMod's handle; Steam runs on.
        Ok(child.id())
    }

    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// Runs `f` with the machine's Steam: the real one, or in tests the one set by
/// [`test_hooks::set_env`] (by default a Steam that already runs, so no test ever starts the
/// real Steam).
pub(crate) fn with_env<R>(f: impl FnOnce(&dyn SteamEnv) -> R) -> R {
    #[cfg(test)]
    {
        test_hooks::with(f)
    }
    #[cfg(not(test))]
    {
        f(&RealSteam)
    }
}

/// Test doubles for [`with_env`] (this thread only).
#[cfg(test)]
pub(crate) mod test_hooks {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::{SteamEnv, SteamRegistry};

    /// A Steam that already runs (the default in tests).
    struct AlreadyRunning;

    impl SteamEnv for AlreadyRunning {
        fn steam_pids(&self) -> Vec<u32> {
            vec![1]
        }
        fn webhelper_running(&self) -> bool {
            true
        }
        fn registry(&self) -> SteamRegistry {
            SteamRegistry::default()
        }
        fn start(&self, _exe: &std::path::Path) -> std::io::Result<u32> {
            panic!("tests never start Steam");
        }
        fn sleep(&self, _d: std::time::Duration) {}
    }

    thread_local! {
        static ENV: RefCell<Option<Rc<dyn SteamEnv>>> = const { RefCell::new(None) };
    }

    /// Uses `env` for Steam checks on this thread (`None` = the default, Steam already runs).
    pub fn set_env(env: Option<Rc<dyn SteamEnv>>) {
        ENV.with(|e| *e.borrow_mut() = env);
    }

    pub(super) fn with<R>(f: impl FnOnce(&dyn SteamEnv) -> R) -> R {
        let env = ENV.with(|e| e.borrow().clone());
        match env {
            Some(e) => f(&*e),
            None => f(&AlreadyRunning),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// Steam closed until `start`. Time is the number of polls slept since then: the registry
    /// becomes ready at poll `registry_at` (never when `None`), `steam.exe` is alive from the
    /// start until poll `dies_at` (never shows up when `!appears`), the web helper runs when
    /// `webhelper` is set.
    struct Fake {
        reg: SteamRegistry,
        started: RefCell<Vec<PathBuf>>,
        polls: Cell<u32>,
        registry_at: Option<u32>,
        logged_in: bool,
        appears: bool,
        dies_at: Option<u32>,
        webhelper: bool,
        running_before: bool,
        start_error: bool,
        slept: Cell<Duration>,
    }

    impl Fake {
        fn closed(exe: Option<&Path>) -> Fake {
            Fake {
                reg: SteamRegistry {
                    steam_exe: exe.map(|p| p.display().to_string().replace('\\', "/")),
                    steam_path: None,
                    // Stale values of an earlier session must not count.
                    pid: 4242,
                    active_user: 0,
                },
                started: RefCell::default(),
                polls: Cell::new(0),
                registry_at: Some(2),
                logged_in: true,
                appears: true,
                dies_at: None,
                webhelper: true,
                running_before: false,
                start_error: false,
                slept: Cell::new(Duration::ZERO),
            }
        }

        fn is_started(&self) -> bool {
            !self.started.borrow().is_empty()
        }
    }

    impl SteamEnv for Fake {
        fn steam_pids(&self) -> Vec<u32> {
            let alive = self.running_before
                || (self.is_started()
                    && self.appears
                    && self.dies_at.is_none_or(|k| self.polls.get() < k));
            if alive { vec![777] } else { Vec::new() }
        }
        fn webhelper_running(&self) -> bool {
            self.webhelper && !self.steam_pids().is_empty()
        }
        fn registry(&self) -> SteamRegistry {
            let mut r = self.reg.clone();
            if self.is_started() && self.registry_at.is_some_and(|k| self.polls.get() >= k) {
                r.pid = 777;
                r.active_user = u32::from(self.logged_in) * 99;
            }
            r
        }
        fn start(&self, exe: &Path) -> io::Result<u32> {
            if self.start_error {
                return Err(io::Error::other("отказано"));
            }
            self.started.borrow_mut().push(exe.to_path_buf());
            Ok(777)
        }
        fn sleep(&self, d: Duration) {
            self.slept.set(self.slept.get() + d);
            self.polls.set(self.polls.get() + 1);
        }
    }

    fn run(env: &Fake) -> (Result<SteamAtLaunch, AppError>, Vec<String>, Vec<String>) {
        let steps = RefCell::new(Vec::new());
        let logs = RefCell::new(Vec::new());
        let r = ensure_steam(
            env,
            &|s| steps.borrow_mut().push(s.to_string()),
            &|m| logs.borrow_mut().push(m.to_string()),
            READY_TIMEOUT,
            SETTLE,
            POLL,
        );
        (r, steps.into_inner(), logs.into_inner())
    }

    fn fake_steam_exe(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dxmod-steam-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("steam.exe");
        std::fs::write(&exe, "fake").unwrap();
        exe
    }

    #[test]
    fn running_steam_is_left_alone() {
        let mut env = Fake::closed(None);
        env.running_before = true;
        let (r, steps, logs) = run(&env);
        assert_eq!(r.unwrap(), SteamAtLaunch::Running);
        assert!(steps.is_empty() && env.started.borrow().is_empty());
        assert!(logs[0].starts_with("steam: running"), "{logs:?}");
    }

    #[test]
    fn closed_steam_is_opened_and_awaited() {
        let exe = fake_steam_exe("open");
        let env = Fake::closed(Some(&exe));
        let (r, steps, logs) = run(&env);
        assert_eq!(r.unwrap(), SteamAtLaunch::Opened);
        assert_eq!(steps, [STEP_OPENING]);
        assert_eq!(steps[0], "Открываю Steam — без него игра не запустится…");
        assert_eq!(
            *env.started.borrow(),
            std::slice::from_ref(&exe),
            "forward slashes made Windows paths"
        );
        assert_eq!(env.slept.get(), POLL * 2, "ready on the third look");
        assert!(
            logs.iter()
                .any(|l| l.contains("ready after 1.0 s by the registry")),
            "{logs:?}"
        );
        let _ = std::fs::remove_dir_all(exe.parent().unwrap());
    }

    /// 16.11.2026: Steam ran and the game played through it, yet the registry said pid 0 and
    /// ActiveUser 0. A stale registry must never stop the launch.
    #[test]
    fn a_stale_registry_falls_back_to_the_running_client() {
        let exe = fake_steam_exe("stale");
        let mut env = Fake::closed(Some(&exe));
        env.registry_at = None;
        let (r, steps, logs) = run(&env);
        assert_eq!(r.unwrap(), SteamAtLaunch::Opened);
        assert_eq!(steps, [STEP_OPENING]);
        assert_eq!(
            env.slept.get(),
            SETTLE,
            "steam.exe alive 15 s with its web helper"
        );
        let last = logs.last().unwrap();
        assert!(
            last.contains("ready after 15.0 s by the fallback")
                && last.contains("steamwebhelper.exe running")
                && last.contains("registry not updated (pid 4242, ActiveUser 0)"),
            "{logs:?}"
        );

        // Logged in per the registry? Not needed: pid set but ActiveUser 0 is stale as well.
        let mut env = Fake::closed(Some(&exe));
        env.logged_in = false;
        assert_eq!(run(&env).0.unwrap(), SteamAtLaunch::Opened);
        assert_eq!(env.slept.get(), SETTLE);

        // The fallback needs 15 s in a row: a steam.exe gone after 5 s never counts.
        let mut env = Fake::closed(Some(&exe));
        env.registry_at = None;
        env.dies_at = Some(10);
        let (r, _, _) = run(&env);
        assert_eq!(
            r.unwrap_err().0,
            "Steam закрылся, так и не открывшись. Откройте Steam сами и запустите игру снова."
        );
        let _ = std::fs::remove_dir_all(exe.parent().unwrap());
    }

    #[test]
    fn steam_still_opening_at_the_timeout_does_not_stop_the_launch() {
        let exe = fake_steam_exe("slow");
        // Alive, but no web helper and no registry: after 90 s the launch goes on.
        let mut env = Fake::closed(Some(&exe));
        env.registry_at = None;
        env.webhelper = false;
        let (r, steps, logs) = run(&env);
        assert_eq!(r.unwrap(), SteamAtLaunch::Opened);
        assert_eq!(steps, [STEP_OPENING, STEP_STILL_OPENING]);
        assert_eq!(steps[1], "Steam ещё открывается — запускаю игру");
        assert_eq!(
            env.slept.get(),
            READY_TIMEOUT,
            "waited the whole 90 s, in 0.5 s steps"
        );
        assert!(
            logs.last()
                .unwrap()
                .contains("not confirmed ready after 90 s")
                && logs.last().unwrap().ends_with("launching anyway"),
            "{logs:?}"
        );
    }

    #[test]
    fn steam_that_never_comes_up_stops_the_launch() {
        let exe = fake_steam_exe("never");
        // steam.exe never appears.
        let mut env = Fake::closed(Some(&exe));
        env.registry_at = None;
        env.appears = false;
        let (r, steps, logs) = run(&env);
        assert_eq!(
            r.unwrap_err().0,
            "Steam не открылся за 90 с. Откройте Steam сами и запустите игру снова."
        );
        assert_eq!(steps, [STEP_OPENING]);
        assert_eq!(env.slept.get(), READY_TIMEOUT);
        assert!(
            logs.last().unwrap().contains("it never appeared"),
            "{logs:?}"
        );

        // steam.exe appears and closes again (and the registry is stale).
        let mut env = Fake::closed(Some(&exe));
        env.registry_at = None;
        env.webhelper = false;
        env.dies_at = Some(4);
        let (r, _, logs) = run(&env);
        assert_eq!(
            r.unwrap_err().0,
            "Steam закрылся, так и не открывшись. Откройте Steam сами и запустите игру снова."
        );
        assert!(logs.last().unwrap().contains("it closed again"), "{logs:?}");

        // Steam cannot be started.
        let mut env = Fake::closed(Some(&exe));
        env.start_error = true;
        let e = run(&env).0.unwrap_err();
        assert!(e.0.starts_with("Не удалось открыть Steam ("), "{e}");
        assert!(
            e.0.ends_with("Откройте Steam сами и запустите игру снова."),
            "{e}"
        );
        let _ = std::fs::remove_dir_all(exe.parent().unwrap());
    }

    #[test]
    fn steam_path_is_the_fallback_and_missing_steam_is_refused() {
        let exe = fake_steam_exe("path");
        let mut reg = SteamRegistry {
            steam_exe: Some("C:/nowhere/steam.exe".into()),
            steam_path: Some(exe.parent().unwrap().display().to_string()),
            ..SteamRegistry::default()
        };
        assert_eq!(steam_exe(&reg), Some(exe.clone()));
        reg.steam_path = None;
        assert_eq!(steam_exe(&reg), None);

        let env = Fake::closed(None);
        let (r, steps, _) = run(&env);
        let e = r.unwrap_err();
        assert!(
            e.0.starts_with("Steam не запущен, и DXMod не нашёл его"),
            "{e}"
        );
        assert!(
            e.0.ends_with("Откройте Steam сами и запустите игру снова."),
            "{e}"
        );
        assert!(
            steps.is_empty() && env.started.borrow().is_empty(),
            "nothing started"
        );
        let _ = std::fs::remove_dir_all(exe.parent().unwrap());
    }

    #[test]
    fn readiness_needs_a_live_client_and_an_account() {
        let reg = |pid, user| SteamRegistry {
            pid,
            active_user: user,
            ..SteamRegistry::default()
        };
        assert!(is_ready(&reg(5, 1), &[5]));
        assert!(!is_ready(&reg(5, 0), &[5]), "not logged in");
        assert!(
            !is_ready(&reg(5, 1), &[6]),
            "a stale pid of an earlier Steam"
        );
        assert!(!is_ready(&reg(0, 1), &[]), "Steam closed");
    }

    #[test]
    fn steam_copy_of_the_game_is_told_by_steam_api() {
        let dir = std::env::temp_dir().join(format!("dxmod-steam-api-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (game, root) = (dir.join("game"), dir.join(r"mod\Root"));
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        let roots = vec![root.clone()];
        assert!(!needs_steam(&game, &roots), "GOG: no steam_api64.dll");
        std::fs::write(root.join("steam_api64.dll"), "x").unwrap();
        assert!(needs_steam(&game, &roots), "deployed from a Root folder");
        assert!(!needs_steam(&game, &[]));
        std::fs::write(game.join("steam_api64.dll"), "x").unwrap();
        assert!(needs_steam(&game, &[]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
