//! Hooked launch with MO2's spawn and wait semantics (`spawn.cpp:419-481`,
//! `processrunner.cpp:13-55, 355-425, 843-924`).

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_ELEVATION_REQUIRED};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION,
    ResumeThread, STARTUPINFOW, TerminateProcess,
};

use crate::error::{Error, Result};
use crate::job::{self, Job, OwnedHandle, ProcessInfo, STEAM_PROCESSES, WaitEnd, WaitObserver};
use crate::vfs::{ForcedLibrary, Vfs};
use crate::wide::{normalize_path, strip_prefix_ci, wide, wide_path};

/// Steam app id MO2's Skyrim SE plugin returns (`gameskyrimse.cpp:240-245`).
pub const DEFAULT_STEAM_APP_ID: &str = "489830";

/// File name of the hooked helper that starts executables living inside the virtual tree.
pub const HELPER_EXE: &str = "doryx-launch.exe";

/// Executables living in the mods folder are started through the hooked helper
/// (MO2's `adjustForVirtualized` + `ModOrganizer.exe launch`).
#[derive(Clone, Debug)]
pub struct Virtualize {
    /// The instance `mods` folder.
    pub mods_dir: PathBuf,
    /// `<gamePath>\data` (the VFS destination of the mods).
    pub game_data_dir: PathBuf,
    /// Path of `doryx-launch.exe`.
    pub helper: PathBuf,
}

/// What to start.
#[derive(Clone, Debug)]
pub struct LaunchSpec {
    /// Absolute path of the executable.
    pub binary: PathBuf,
    /// Raw argument string appended after the quoted binary, exactly like MO2.
    pub arguments: String,
    /// Working directory; `None` = the binary's folder.
    pub cwd: Option<PathBuf>,
    /// Environment variables added to (or replacing in) the inherited environment.
    pub env: Vec<(OsString, OsString)>,
    /// `SteamAPPId` for the child (MO2 `checkSteam`). `None` leaves it untouched.
    pub steam_app_id: Option<String>,
    /// Libraries usvfs force-loads into matching processes (replaces any previous list).
    pub forced_libraries: Vec<ForcedLibrary>,
    /// Folder appended to `PATH` when it is not already there (MO2 appends its own folder).
    pub path_append: Option<PathBuf>,
    /// Route executables or working directories under `mods` through the helper.
    pub virtualize: Option<Virtualize>,
    /// Process names that are not waited on with priority (MO2 hides itself and `conhost.exe`).
    pub hidden_processes: Vec<String>,
    /// Process names that are not waited on at all, nor their children: the launch ends when
    /// only they are left, and they keep running (default: Steam, [`STEAM_PROCESSES`]).
    pub ignored_processes: Vec<String>,
    /// Start hooked (default). `false` uses plain `CreateProcessW`.
    pub hooked: bool,
}

impl LaunchSpec {
    pub fn new(binary: impl Into<PathBuf>) -> Self {
        Self {
            binary: binary.into(),
            arguments: String::new(),
            cwd: None,
            env: Vec::new(),
            steam_app_id: Some(DEFAULT_STEAM_APP_ID.into()),
            forced_libraries: Vec::new(),
            path_append: None,
            virtualize: None,
            hidden_processes: vec![HELPER_EXE.into(), "conhost.exe".into()],
            ignored_processes: STEAM_PROCESSES.iter().map(|s| s.to_string()).collect(),
            hooked: true,
        }
    }
}

/// The concrete process to create, after virtualization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedLaunch {
    /// What `CreateProcess` starts (the helper when virtualized).
    pub binary: PathBuf,
    /// Full command line, starting with the quoted binary.
    pub command_line: OsString,
    pub cwd: PathBuf,
    /// True when going through `doryx-launch.exe`.
    pub via_helper: bool,
    /// The (possibly virtual) target binary and working directory.
    pub target_binary: PathBuf,
    pub target_cwd: PathBuf,
}

/// Resolves the working directory and MO2's virtualization rewrite without starting anything.
pub fn prepare(spec: &LaunchSpec) -> Result<PreparedLaunch> {
    let binary = normalize_path(&spec.binary)?;
    let cwd = match &spec.cwd {
        Some(c) if !c.as_os_str().is_empty() => normalize_path(c)?,
        _ => binary.parent().map(Path::to_path_buf).unwrap_or_default(),
    };
    if let Some(v) = &spec.virtualize {
        let rewrite = |p: &Path| -> Option<PathBuf> {
            let rest = strip_prefix_ci(p, &v.mods_dir)?;
            let mut comps = rest.components();
            comps.next()?; // the mod folder name; MO2 requires something below `mods\`
            Some(v.game_data_dir.join(comps.as_path()))
        };
        let (vcwd, vbin) = (rewrite(&cwd), rewrite(&binary));
        if vcwd.is_some() || vbin.is_some() {
            let target_cwd = normalize_path(&vcwd.unwrap_or(cwd))?;
            let target_binary = normalize_path(&vbin.unwrap_or(binary))?;
            let helper = normalize_path(&v.helper)?;
            let mut cmd = quote(&helper);
            cmd.push(" ");
            cmd.push(quote(&target_cwd));
            cmd.push(" ");
            cmd.push(quote(&target_binary));
            if !spec.arguments.is_empty() {
                cmd.push(" ");
                cmd.push(&spec.arguments);
            }
            let helper_dir = helper.parent().map(Path::to_path_buf).unwrap_or_default();
            return Ok(PreparedLaunch {
                binary: helper,
                command_line: cmd,
                cwd: helper_dir,
                via_helper: true,
                target_binary,
                target_cwd,
            });
        }
    }
    let mut cmd = quote(&binary);
    if !spec.arguments.is_empty() {
        cmd.push(" ");
        cmd.push(&spec.arguments);
    }
    Ok(PreparedLaunch {
        binary: binary.clone(),
        command_line: cmd,
        cwd: cwd.clone(),
        via_helper: false,
        target_binary: binary,
        target_cwd: cwd,
    })
}

fn quote(p: &Path) -> OsString {
    let mut s = OsString::from("\"");
    s.push(p.as_os_str());
    s.push("\"");
    s
}

/// Inherited environment plus `spec` additions, as a sorted `CREATE_UNICODE_ENVIRONMENT` block.
pub(crate) fn environment_block(spec: &LaunchSpec) -> Result<Vec<u16>> {
    fn set(vars: &mut Vec<(OsString, OsString)>, k: &OsStr, v: OsString) {
        let key = k.to_string_lossy().to_uppercase();
        vars.retain(|(ek, _)| ek.to_string_lossy().to_uppercase() != key);
        vars.push((k.to_os_string(), v));
    }
    let mut vars: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    if let Some(id) = &spec.steam_app_id {
        set(&mut vars, OsStr::new("SteamAPPId"), OsString::from(id));
    }
    for (k, v) in &spec.env {
        set(&mut vars, k, v.clone());
    }
    if let Some(dir) = &spec.path_append {
        let current = vars
            .iter()
            .find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case("PATH"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let dir_s = dir.to_string_lossy().trim_end_matches('\\').to_lowercase();
        let present = current
            .to_string_lossy()
            .split(';')
            .any(|e| e.trim_end_matches('\\').to_lowercase() == dir_s);
        if !present {
            let mut v = current;
            if !v.is_empty() {
                v.push(";");
            }
            v.push(dir.as_os_str());
            set(&mut vars, OsStr::new("PATH"), v);
        }
    }
    vars.sort_by_key(|(k, _)| k.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (k, v) in vars {
        let mut entry = k.clone();
        entry.push("=");
        entry.push(&v);
        let w: Vec<u16> = entry.encode_wide().collect();
        if w.contains(&0) {
            return Err(Error::InteriorNul(entry.to_string_lossy().into_owned()));
        }
        block.extend_from_slice(&w);
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

/// How one process of a launch's tree ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessExit {
    pub process: ProcessInfo,
    /// Exit code; `None` when it could not be read or the process still runs.
    pub code: Option<u32>,
    /// From its creation to its exit (the process's own times); `None` while it runs or when
    /// they could not be read.
    pub lifetime: Option<Duration>,
}

/// Final state of a launch.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LaunchOutcome {
    pub end: WaitEnd,
    /// Exit code of the initially started process (MO2 does the same).
    pub exit_code: Option<u32>,
    /// Every process seen in the job tree, in order of first sight.
    pub spawned: Vec<ProcessInfo>,
    /// Every process of the tree with its exit code and run time, in order of first sight: a
    /// loader's game (`skse64_loader.exe` → `SkyrimSE.exe`) has its own code here, `exit_code`
    /// is the loader's. A handle is opened when a process is first seen, so the code can still
    /// be read after it ended.
    #[serde(default)]
    pub exits: Vec<ProcessExit>,
    /// Ignored processes ([`LaunchSpec::ignored_processes`], Steam) still running when the
    /// launch ended: not waited on, not killed.
    #[serde(default)]
    pub left_running: Vec<ProcessInfo>,
    /// The job would have killed [`Self::left_running`] when closed, so its handle is kept open
    /// on a background thread until they exit.
    #[serde(default)]
    pub job_kept_open: bool,
    pub elapsed: Duration,
}

/// Poll result for the UI.
#[derive(Clone, Debug)]
pub enum LaunchStatus {
    Running { waiting_on: Option<ProcessInfo> },
    Finished(LaunchOutcome),
}

#[derive(Default)]
struct SharedState {
    waiting_on: Option<ProcessInfo>,
    spawned: Vec<ProcessInfo>,
    /// A handle of every process seen (its exit code survives the process), with its creation
    /// time: a pid reused by a new process is a new entry.
    handles: Vec<(ProcessInfo, OwnedHandle, Option<u64>)>,
    outcome: Option<LaunchOutcome>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<SharedState>,
    done: Condvar,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, SharedState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl WaitObserver for Shared {
    fn waiting_on(&self, p: &ProcessInfo) {
        self.lock().waiting_on = Some(p.clone());
    }

    fn seen(&self, tree: &[ProcessInfo]) {
        let mut s = self.lock();
        for p in tree {
            if !s.spawned.iter().any(|q| q.pid == p.pid && q.name == p.name) {
                s.spawned.push(p.clone());
            }
            // The newest entry of this pid is this process while it still runs (a running
            // process keeps its pid); else it may be a new process with a reused pid.
            let known = s.handles.iter_mut().rev().find(|(q, _, _)| q.pid == p.pid);
            if let Some((q, h, _)) = known
                && job::exit_code(h.0) == Some(259)
            {
                if q.name.is_empty() {
                    q.name = p.name.clone();
                }
                continue;
            }
            if let Some(h) = job::open_for_wait(p.pid) {
                let created = job::creation_time(h.0);
                let same = s
                    .handles
                    .iter()
                    .any(|(q, _, c)| q.pid == p.pid && created.is_some() && *c == created);
                if !same {
                    s.handles.push((p.clone(), h, created));
                }
            }
        }
    }
}

/// Non-blocking handle of a running launch. Dropping it keeps the processes running and stops
/// following them.
pub struct LaunchHandle {
    pid: u32,
    process: Arc<OwnedHandle>,
    job: Option<Arc<Job>>,
    shared: Arc<Shared>,
    interrupt: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// Keeps the VFS alive while processes run.
    _vfs: Option<Arc<Vfs>>,
}

impl std::fmt::Debug for LaunchHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchHandle")
            .field("pid", &self.pid)
            .finish()
    }
}

impl LaunchHandle {
    /// Pid of the initially started process.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn status(&self) -> LaunchStatus {
        let s = self.shared.lock();
        match &s.outcome {
            Some(o) => LaunchStatus::Finished(o.clone()),
            None => LaunchStatus::Running {
                waiting_on: s.waiting_on.clone(),
            },
        }
    }

    pub fn is_finished(&self) -> bool {
        self.shared.lock().outcome.is_some()
    }

    /// Processes seen so far.
    pub fn spawned(&self) -> Vec<ProcessInfo> {
        self.shared.lock().spawned.clone()
    }

    /// Waits up to `timeout` for the whole tree to finish.
    pub fn wait_timeout(&self, timeout: Duration) -> Option<LaunchOutcome> {
        let s = self.shared.lock();
        let (s, _) = self
            .shared
            .done
            .wait_timeout_while(s, timeout, |s| s.outcome.is_none())
            .unwrap_or_else(|e| e.into_inner());
        s.outcome.clone()
    }

    /// Blocks until every process of the tree exited (or [`Self::stop_waiting`] was called).
    pub fn wait(mut self) -> LaunchOutcome {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.shared
            .lock()
            .outcome
            .clone()
            .expect("wait thread sets the outcome")
    }

    /// Stops following the processes (MO2's "unlock"); they keep running.
    pub fn stop_waiting(&self) {
        self.interrupt.store(true, Ordering::SeqCst);
    }

    /// Kills the whole tree (job), or only the first process if the job could not be used.
    pub fn terminate(&self) -> Result<()> {
        match &self.job {
            Some(j) => j.terminate(1).map_err(Error::Job),
            None => {
                // SAFETY: valid process handle with PROCESS_TERMINATE.
                if unsafe { TerminateProcess(self.process.0, 1) } == 0 {
                    Err(Error::Job(std::io::Error::last_os_error()))
                } else {
                    Ok(())
                }
            }
        }
    }
}

impl Drop for LaunchHandle {
    fn drop(&mut self) {
        if let Some(t) = self.thread.take() {
            self.interrupt.store(true, Ordering::SeqCst);
            let _ = t.join();
        }
    }
}

/// Starts `spec` hooked into `vfs` and follows its process tree on a background thread.
///
/// The process is created suspended, put into a Job object and then resumed, so children
/// started immediately (`skse64_loader.exe` → `SkyrimSE.exe`) are in the job too.
pub fn launch(vfs: &Arc<Vfs>, spec: &LaunchSpec) -> Result<LaunchHandle> {
    let prep = prepare(spec)?;
    if prep.via_helper {
        if !prep.binary.is_file() {
            return Err(Error::BinaryNotFound(prep.binary));
        }
    } else {
        if !prep.binary.is_file() {
            return Err(Error::BinaryNotFound(prep.binary));
        }
        if !prep.cwd.is_dir() {
            return Err(Error::CwdNotFound(prep.cwd));
        }
    }
    if spec.hooked {
        vfs.set_forced_libraries(&spec.forced_libraries)?;
    }
    let env = environment_block(spec)?;
    let mut cmd = wide(&prep.command_line)?;
    let cwd = wide_path(&prep.cwd)?;
    let base = CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED;
    let mut info = spawn(
        vfs,
        spec.hooked,
        &mut cmd,
        base | CREATE_BREAKAWAY_FROM_JOB,
        &env,
        &cwd,
    );
    if let Err(e) = &info
        && e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32)
    {
        // We are inside a job that forbids breakaway (some shells and CI runners).
        let mut cmd2 = wide(&prep.command_line)?;
        info = spawn(vfs, spec.hooked, &mut cmd2, base, &env, &cwd);
    }
    let pi = match info {
        Ok(pi) => pi,
        Err(e) if e.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED as i32) => {
            return Err(Error::ElevationRequired(prep.binary));
        }
        Err(e) => {
            return Err(Error::Spawn {
                binary: prep.binary,
                error: e,
            });
        }
    };
    let process = Arc::new(OwnedHandle(pi.hProcess));
    let job = Job::new()
        .ok()
        .and_then(|j| j.assign(pi.hProcess).ok().map(|_| Arc::new(j)));
    // SAFETY: the thread handle belongs to the suspended child.
    unsafe {
        ResumeThread(pi.hThread);
        CloseHandle(pi.hThread);
    }
    let pid = pi.dwProcessId;
    let shared = Arc::new(Shared::default());
    let interrupt = Arc::new(AtomicBool::new(false));
    let thread = {
        let (shared, interrupt, process, job) = (
            shared.clone(),
            interrupt.clone(),
            process.clone(),
            job.clone(),
        );
        let hidden = spec.hidden_processes.clone();
        let ignored = spec.ignored_processes.clone();
        std::thread::Builder::new()
            .name("launch-wait".into())
            .spawn(move || {
                let start = Instant::now();
                let (end, left_running) = job::wait_for_tree(
                    job.as_deref(),
                    pid,
                    &hidden,
                    &ignored,
                    &interrupt,
                    &*shared,
                );
                let exit_code = if end == WaitEnd::Interrupted {
                    None
                } else {
                    job::exit_code(process.0)
                };
                // Steam left in the job runs on. DXMod's jobs do not kill on close, but if this
                // one would, its handle is held until those processes are gone.
                let job_kept_open = match &job {
                    Some(j) if !left_running.is_empty() && j.kills_on_close() => {
                        keep_job_open(j.clone())
                    }
                    _ => false,
                };
                let mut s = shared.lock();
                let spawned = s.spawned.clone();
                // STILL_ACTIVE (259): the process outlived the wait (a hidden helper, Steam).
                let exits = s
                    .handles
                    .iter()
                    .map(|(p, h, _)| {
                        let code = job::exit_code(h.0).filter(|&c| c != 259);
                        ProcessExit {
                            process: p.clone(),
                            code,
                            lifetime: code.and_then(|_| job::lifetime(h.0)),
                        }
                    })
                    .collect();
                s.handles.clear();
                s.outcome = Some(LaunchOutcome {
                    end,
                    exit_code,
                    spawned,
                    exits,
                    left_running,
                    job_kept_open,
                    elapsed: start.elapsed(),
                });
                drop(s);
                shared.done.notify_all();
            })
            .expect("spawn launch-wait thread")
    };
    debug_assert_eq!(job::process_id(process.0), pid);
    Ok(LaunchHandle {
        pid,
        process,
        job,
        shared,
        interrupt,
        thread: Some(thread),
        _vfs: Some(vfs.clone()),
    })
}

/// Holds `job` on a background thread until it has no processes left (they must not be killed
/// by closing it). Returns whether the thread started.
fn keep_job_open(job: Arc<Job>) -> bool {
    std::thread::Builder::new()
        .name("launch-keep-job".into())
        .spawn(move || {
            while !job.pids().is_empty() {
                std::thread::sleep(Duration::from_secs(1));
            }
        })
        .is_ok()
}

fn spawn(
    vfs: &Vfs,
    hooked: bool,
    cmd: &mut [u16],
    flags: u32,
    env: &[u16],
    cwd: &[u16],
) -> std::io::Result<PROCESS_INFORMATION> {
    // SAFETY: zeroed POD structs; cb set.
    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = size_of::<STARTUPINFOW>() as u32;
    // SAFETY: as above.
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    if hooked {
        // SAFETY: writable NUL-terminated command line, unicode env block matching the flag.
        unsafe {
            vfs.create_process_hooked(
                cmd,
                false,
                flags,
                env.as_ptr().cast(),
                cwd,
                &mut si,
                &mut pi,
            )?
        };
    } else {
        // SAFETY: as above, plain CreateProcessW.
        let ok = unsafe {
            windows_sys::Win32::System::Threading::CreateProcessW(
                std::ptr::null(),
                cmd.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                flags,
                env.as_ptr().cast(),
                cwd.as_ptr(),
                &si,
                &mut pi,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(pi)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn virt() -> Virtualize {
        Virtualize {
            mods_dir: PathBuf::from(r"D:\I\mods"),
            game_data_dir: PathBuf::from(r"D:\I\Stock Game\data"),
            helper: PathBuf::from(r"D:\App\doryx-launch.exe"),
        }
    }

    #[test]
    fn direct_launch_command_line() {
        let mut s = LaunchSpec::new(r"D:\I\Stock Game\skse64_loader.exe");
        s.arguments = "-forcesteamloader".into();
        s.virtualize = Some(virt());
        let p = prepare(&s).unwrap();
        assert!(!p.via_helper);
        assert_eq!(
            p.command_line,
            OsString::from(r#""D:\I\Stock Game\skse64_loader.exe" -forcesteamloader"#)
        );
        assert_eq!(p.cwd, PathBuf::from(r"D:\I\Stock Game"));
    }

    #[test]
    fn mods_binary_goes_through_helper() {
        let mut s = LaunchSpec::new(
            "D:/I/MODS/BodySlide and Outfit Studio/CalienteTools/BodySlide/BodySlide x64.exe",
        );
        s.arguments = "-a b".into();
        s.virtualize = Some(virt());
        let p = prepare(&s).unwrap();
        assert!(p.via_helper);
        assert_eq!(p.binary, PathBuf::from(r"D:\App\doryx-launch.exe"));
        assert_eq!(p.cwd, PathBuf::from(r"D:\App"));
        assert_eq!(
            p.command_line,
            OsString::from(
                r#""D:\App\doryx-launch.exe" "D:\I\Stock Game\data\CalienteTools\BodySlide" "D:\I\Stock Game\data\CalienteTools\BodySlide\BodySlide x64.exe" -a b"#
            )
        );
    }

    #[test]
    fn mods_cwd_only() {
        let mut s = LaunchSpec::new(r"D:\Tools\xEdit\SSEEdit64.exe");
        s.cwd = Some(PathBuf::from(r"D:\I\mods\SomeMod"));
        s.virtualize = Some(virt());
        let p = prepare(&s).unwrap();
        assert!(p.via_helper);
        assert_eq!(p.target_cwd, PathBuf::from(r"D:\I\Stock Game\data"));
        assert_eq!(
            p.target_binary,
            PathBuf::from(r"D:\Tools\xEdit\SSEEdit64.exe")
        );
    }

    #[test]
    fn env_block_sets_steam_and_path() {
        let mut s = LaunchSpec::new(r"C:\x.exe");
        s.env.push(("DXMOD_TEST".into(), "1".into()));
        s.path_append = Some(PathBuf::from(r"D:\Some Dir"));
        let block = environment_block(&s).unwrap();
        let text = String::from_utf16_lossy(&block);
        let vars: Vec<&str> = text.split('\0').filter(|v| !v.is_empty()).collect();
        assert!(vars.contains(&"SteamAPPId=489830"));
        assert!(vars.contains(&"DXMOD_TEST=1"));
        assert!(
            vars.iter()
                .any(|v| v.to_uppercase().starts_with("PATH=") && v.ends_with(r";D:\Some Dir"))
        );
        assert!(block.ends_with(&[0, 0]));
    }
}
