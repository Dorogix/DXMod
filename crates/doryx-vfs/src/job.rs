//! Job objects, process trees and MO2's "interesting process" wait loop
//! (`processrunner.cpp:115-342`, `envmodule.cpp:476-725`).

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_MORE_DATA, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::IO::{
    CreateIoCompletionPort, GetQueuedCompletionStatus, OVERLAPPED,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_ASSOCIATE_COMPLETION_PORT, JOBOBJECT_BASIC_PROCESS_ID_LIST,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectAssociateCompletionPortInformation,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, WaitForSingleObject,
};

/// `JOB_OBJECT_MSG_NEW_PROCESS` (winnt.h).
const JOB_OBJECT_MSG_NEW_PROCESS: u32 = 6;

/// The Steam client's own programs (file names, compared case-insensitively). The one list of
/// them: a launch never waits on these or on their children (see [`crate::LaunchSpec`]), and
/// DXMod tells from them that a game started Steam by itself.
///
/// A Steam game started while Steam is closed opens Steam itself and exits (code 53 for
/// Skyrim SE); Steam then runs on inside the launch's job. Its helpers come and go
/// (`steamwebhelper`, the driver queries, `hardwareupdater`, …), so a launch waiting on the
/// tree would wait until the user quits Steam.
pub const STEAM_PROCESSES: [&str; 20] = [
    "steam.exe",
    "steamwebhelper.exe",
    "steamservice.exe",
    "steamerrorreporter.exe",
    "steamerrorreporter64.exe",
    "steamsysinfo.exe",
    "steam_monitor.exe",
    "steamxboxutil.exe",
    "steamxboxutil64.exe",
    "streaming_client.exe",
    "gameoverlayui.exe",
    "gameoverlayui64.exe",
    "gldriverquery.exe",
    "gldriverquery64.exe",
    "vulkandriverquery.exe",
    "vulkandriverquery64.exe",
    "hardwareupdater.exe",
    "fossilize-replay.exe",
    "fossilize-replay64.exe",
    "secure_desktop_capture.exe",
];

/// Whether `name` (an executable file name) is one of [`STEAM_PROCESSES`].
pub fn is_steam_process(name: &str) -> bool {
    STEAM_PROCESSES.iter().any(|s| s.eq_ignore_ascii_case(name))
}

/// Owned Win32 handle, closed on drop.
#[derive(Debug)]
pub(crate) struct OwnedHandle(pub HANDLE);

// SAFETY: kernel handles may be used from any thread.
unsafe impl Send for OwnedHandle {}
// SAFETY: as above; all uses are thread-safe kernel calls.
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    pub(crate) fn new(h: HANDLE) -> Option<Self> {
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(Self(h))
        }
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        unsafe { CloseHandle(self.0) };
    }
}

/// A process seen in a snapshot.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    /// Executable file name, e.g. `SkyrimSE.exe`.
    pub name: String,
}

/// Node of a process tree.
#[derive(Clone, Debug, Default)]
pub(crate) struct ProcNode {
    pub info: Option<ProcessInfo>,
    pub children: Vec<ProcNode>,
}

/// All running processes (`CreateToolhelp32Snapshot`).
pub fn running_processes() -> Vec<ProcessInfo> {
    let mut out = Vec::new();
    // SAFETY: snapshot handle is checked and closed by OwnedHandle.
    let Some(snap) = OwnedHandle::new(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })
    else {
        return out;
    };
    // SAFETY: zeroed POD struct with dwSize set.
    let mut e: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: valid snapshot and struct.
    let mut ok = unsafe { Process32FirstW(snap.0, &mut e) };
    while ok != 0 {
        let end = e
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(e.szExeFile.len());
        out.push(ProcessInfo {
            pid: e.th32ProcessID,
            ppid: e.th32ParentProcessID,
            name: OsString::from_wide(&e.szExeFile[..end])
                .to_string_lossy()
                .into_owned(),
        });
        // SAFETY: as above.
        ok = unsafe { Process32NextW(snap.0, &mut e) };
    }
    out
}

/// Pids of running processes whose executable name matches `name` (case-insensitive).
pub fn pids_by_name(name: &str) -> Vec<u32> {
    running_processes()
        .into_iter()
        .filter(|p| p.name.eq_ignore_ascii_case(name))
        .map(|p| p.pid)
        .collect()
}

/// Opens a process with the rights MO2 uses for waiting (`envmodule.cpp:384-393`).
pub(crate) fn open_for_wait(pid: u32) -> Option<OwnedHandle> {
    let rights = PROCESS_QUERY_LIMITED_INFORMATION
        | PROCESS_SYNCHRONIZE
        | PROCESS_SET_QUOTA
        | PROCESS_TERMINATE;
    // SAFETY: plain OpenProcess; failure returns null.
    OwnedHandle::new(unsafe { OpenProcess(rights, 0, pid) })
}

/// Executable file name of a running (or not yet reaped) process.
pub(crate) fn process_name(pid: u32) -> Option<String> {
    // SAFETY: plain OpenProcess; handle closed by OwnedHandle.
    let h = OwnedHandle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    // SAFETY: buffer size passed in characters.
    if unsafe { QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) }
        == 0
    {
        return None;
    }
    let full = OsString::from_wide(&buf[..len as usize]);
    std::path::Path::new(&full)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

/// A Job object used to follow every process spawned from the launched one.
///
/// A completion port receives `JOB_OBJECT_MSG_NEW_PROCESS`, so even processes that live only a
/// few milliseconds are recorded (MO2 only sees what its periodic snapshots catch).
#[derive(Debug)]
pub struct Job {
    pub(crate) handle: OwnedHandle,
    port: Option<OwnedHandle>,
}

impl Job {
    /// Creates an anonymous job (no limits, like MO2: closing DXMod does not kill the game).
    pub fn new() -> std::io::Result<Job> {
        // SAFETY: anonymous job with default security.
        let h = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        let handle = OwnedHandle::new(h).ok_or_else(std::io::Error::last_os_error)?;
        // SAFETY: a new completion port not bound to a file.
        let port = OwnedHandle::new(unsafe {
            CreateIoCompletionPort(INVALID_HANDLE_VALUE, std::ptr::null_mut(), 0, 1)
        });
        let port = port.filter(|p| {
            let info = JOBOBJECT_ASSOCIATE_COMPLETION_PORT {
                CompletionKey: std::ptr::null_mut(),
                CompletionPort: p.0,
            };
            // SAFETY: valid job and port; struct size passed.
            unsafe {
                SetInformationJobObject(
                    handle.0,
                    JobObjectAssociateCompletionPortInformation,
                    (&raw const info).cast(),
                    size_of::<JOBOBJECT_ASSOCIATE_COMPLETION_PORT>() as u32,
                ) != 0
            }
        });
        Ok(Job { handle, port })
    }

    /// Waits up to `timeout_ms` for job notifications and returns processes that joined the job.
    pub(crate) fn new_processes(&self, timeout_ms: u32) -> Vec<ProcessInfo> {
        let mut out = Vec::new();
        let Some(port) = &self.port else {
            std::thread::sleep(Duration::from_millis(u64::from(timeout_ms)));
            return out;
        };
        let mut timeout = timeout_ms;
        loop {
            let (mut msg, mut key, mut ov): (u32, usize, *mut OVERLAPPED) =
                (0, 0, std::ptr::null_mut());
            // SAFETY: valid port and out pointers.
            let ok =
                unsafe { GetQueuedCompletionStatus(port.0, &mut msg, &mut key, &mut ov, timeout) };
            if ok == 0 {
                return out;
            }
            if msg == JOB_OBJECT_MSG_NEW_PROCESS {
                // For job messages lpOverlapped carries the process id.
                let pid = ov as usize as u32;
                out.push(ProcessInfo {
                    pid,
                    ppid: 0,
                    name: process_name(pid).unwrap_or_default(),
                });
            }
            timeout = 0;
        }
    }

    pub(crate) fn assign(&self, process: HANDLE) -> std::io::Result<()> {
        // SAFETY: both handles are valid.
        if unsafe { AssignProcessToJobObject(self.handle.0, process) } == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Pids currently in the job (`processesInJob`, buffer doubled up to 5 times).
    pub fn pids(&self) -> Vec<u32> {
        let mut max_ids: usize = 100;
        for _ in 0..5 {
            let header = size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() - size_of::<usize>();
            let bytes = header + max_ids * size_of::<usize>();
            // usize-aligned buffer.
            let mut buf = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            // SAFETY: buffer is large enough and aligned for the struct.
            let ok = unsafe {
                QueryInformationJobObject(
                    self.handle.0,
                    JobObjectBasicProcessIdList,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * size_of::<usize>()) as u32,
                    std::ptr::null_mut(),
                )
            };
            // SAFETY: GetLastError is always safe.
            if ok == 0 && unsafe { GetLastError() } != ERROR_MORE_DATA {
                return Vec::new();
            }
            let list = buf.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
            // SAFETY: the kernel filled the header; ids follow it in our buffer.
            let (assigned, in_list) = unsafe {
                (
                    (*list).NumberOfAssignedProcesses as usize,
                    (*list).NumberOfProcessIdsInList as usize,
                )
            };
            if in_list >= assigned {
                // SAFETY: `in_list` ids were written after the two u32 header fields.
                let ids = unsafe { std::ptr::addr_of!((*list).ProcessIdList).cast::<usize>() };
                return (0..in_list)
                    .map(|i| unsafe { *ids.add(i) } as u32)
                    .collect();
            }
            max_ids *= 2;
        }
        Vec::new()
    }

    /// Whether closing the job's last handle kills its processes
    /// (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`). DXMod's jobs never set it; this is checked
    /// before letting go of a job whose processes must live on (Steam, see
    /// [`STEAM_PROCESSES`]).
    pub fn kills_on_close(&self) -> bool {
        // SAFETY: zeroed POD struct of the size passed.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: valid job handle, buffer of the struct's size.
        let ok = unsafe {
            QueryInformationJobObject(
                self.handle.0,
                JobObjectExtendedLimitInformation,
                (&raw mut info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        // Unknown: assume it would kill, so the job is kept open (the safe side).
        ok == 0 || info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE != 0
    }

    /// Terminates every process in the job.
    pub fn terminate(&self, exit_code: u32) -> std::io::Result<()> {
        // SAFETY: valid job handle.
        if unsafe { TerminateJobObject(self.handle.0, exit_code) } == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

/// Process tree of the job's members: roots are members whose parent is not a member
/// (`getProcessTreeFromJob`).
pub(crate) fn tree_from_pids(ids: &[u32], all: &[ProcessInfo]) -> ProcNode {
    let mut ps: Vec<ProcessInfo> = all
        .iter()
        .filter(|p| ids.contains(&p.pid))
        .cloned()
        .collect();
    let mut root = ProcNode::default();
    let roots: Vec<ProcessInfo> = ps
        .iter()
        .filter(|p| !ps.iter().any(|q| q.pid == p.ppid))
        .cloned()
        .collect();
    ps.retain(|p| !roots.iter().any(|r| r.pid == p.pid));
    for r in roots {
        let mut node = ProcNode {
            info: Some(r),
            children: Vec::new(),
        };
        attach_children(&mut node, &mut ps);
        root.children.push(node);
    }
    root
}

/// Process tree below a single process (`getProcessTreeFromProcess`), used when the job failed.
pub(crate) fn tree_from_process(pid: u32, all: &[ProcessInfo]) -> ProcNode {
    let mut root = ProcNode::default();
    if let Some(p) = all.iter().find(|p| p.pid == pid) {
        let mut rest: Vec<ProcessInfo> = all.iter().filter(|q| q.pid != pid).cloned().collect();
        let mut node = ProcNode {
            info: Some(p.clone()),
            children: Vec::new(),
        };
        attach_children(&mut node, &mut rest);
        root.children.push(node);
    }
    root
}

fn attach_children(parent: &mut ProcNode, rest: &mut Vec<ProcessInfo>) {
    let Some(pid) = parent.info.as_ref().map(|i| i.pid) else {
        return;
    };
    let mut i = 0;
    while i < rest.len() {
        if rest[i].ppid == pid && rest[i].pid != pid {
            let c = rest.remove(i);
            parent.children.push(ProcNode {
                info: Some(c),
                children: Vec::new(),
            });
        } else {
            i += 1;
        }
    }
    for c in &mut parent.children {
        attach_children(c, rest);
    }
}

/// How strongly a process should be waited on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Interest {
    Weak,
    Strong,
}

/// A process (with everything below it) that is not waited on at all.
fn is_ignored(info: &ProcessInfo, ignored: &[String]) -> bool {
    ignored.iter().any(|i| info.name.eq_ignore_ascii_case(i))
}

/// The processes worth waiting on, in MO2's order: depth-first the non-hidden ones (`Strong`),
/// then depth-first all of them (`Weak`). Ignored processes and their children are left out.
pub(crate) fn candidates(
    root: &ProcNode,
    hidden: &[String],
    ignored: &[String],
) -> Vec<(ProcessInfo, Interest)> {
    fn walk(
        n: &ProcNode,
        hidden: &[String],
        ignored: &[String],
        strong_only: bool,
        out: &mut Vec<(ProcessInfo, Interest)>,
    ) {
        for c in &n.children {
            let Some(info) = c.info.as_ref() else {
                return;
            };
            if is_ignored(info, ignored) {
                continue;
            }
            if strong_only {
                let is_hidden = hidden
                    .iter()
                    .any(|h| info.name.to_lowercase().contains(&h.to_lowercase()));
                if !is_hidden {
                    out.push((info.clone(), Interest::Strong));
                }
            } else {
                out.push((info.clone(), Interest::Weak));
            }
            walk(c, hidden, ignored, strong_only, out);
        }
    }
    let mut out = Vec::new();
    walk(root, hidden, ignored, true, &mut out);
    walk(root, hidden, ignored, false, &mut out);
    out
}

/// The first non-hidden process that can be opened (depth-first), else any openable one.
/// Ignored processes (Steam) and their children are never chosen.
pub(crate) fn find_interesting(
    root: &ProcNode,
    hidden: &[String],
    ignored: &[String],
) -> Option<(ProcessInfo, Interest, OwnedHandle)> {
    candidates(root, hidden, ignored)
        .into_iter()
        .find_map(|(info, interest)| open_for_wait(info.pid).map(|h| (info, interest, h)))
}

/// Ignored processes of the tree and everything below them.
pub(crate) fn ignored_in(root: &ProcNode, ignored: &[String]) -> Vec<ProcessInfo> {
    let mut out = Vec::new();
    for c in &root.children {
        match &c.info {
            Some(info) if is_ignored(info, ignored) => {
                out.push(info.clone());
                flatten(c, &mut out);
            }
            _ => out.extend(ignored_in(c, ignored)),
        }
    }
    out
}

pub(crate) fn flatten(n: &ProcNode, out: &mut Vec<ProcessInfo>) {
    for c in &n.children {
        if let Some(i) = &c.info {
            out.push(i.clone());
        }
        flatten(c, out);
    }
}

/// How waiting ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WaitEnd {
    /// Every process in the tree exited.
    Completed,
    /// [`crate::LaunchHandle::stop_waiting`] was called (MO2 "unlock").
    Interrupted,
    /// A wait call failed.
    Error,
}

/// Callbacks of the wait loop.
pub(crate) trait WaitObserver {
    /// The process currently waited on changed.
    fn waiting_on(&self, p: &ProcessInfo);
    /// A snapshot of the tree was taken.
    fn seen(&self, tree: &[ProcessInfo]);
}

/// MO2's `waitForProcessesThreadImpl`: repeatedly pick the interesting process and wait on it;
/// strong processes are waited on until they exit, weak ones with a 50 ms .. 2 s backoff.
///
/// `ignored` processes (Steam) and their children are never waited on: the wait completes when
/// only they are left, and they are returned (still running, untouched).
pub(crate) fn wait_for_tree(
    job: Option<&Job>,
    root_pid: u32,
    hidden: &[String],
    ignored: &[String],
    interrupt: &AtomicBool,
    observer: &dyn WaitObserver,
) -> (WaitEnd, Vec<ProcessInfo>) {
    const DEFAULT_WAIT: Duration = Duration::from_millis(50);
    let mut wait = DEFAULT_WAIT;
    let mut current = 0u32;
    while !interrupt.load(Ordering::SeqCst) {
        let all = running_processes();
        let tree = match job {
            Some(j) => tree_from_pids(&j.pids(), &all),
            None => tree_from_process(root_pid, &all),
        };
        let mut flat = Vec::new();
        flatten(&tree, &mut flat);
        observer.seen(&flat);
        let Some((info, interest, handle)) = find_interesting(&tree, hidden, ignored) else {
            return (WaitEnd::Completed, ignored_in(&tree, ignored));
        };
        if info.pid != current {
            current = info.pid;
            observer.waiting_on(&info);
        }
        let infinite = interest == Interest::Strong;
        let start = Instant::now();
        let mut completed = false;
        while !interrupt.load(Ordering::SeqCst) {
            // SAFETY: valid process handle.
            match unsafe { WaitForSingleObject(handle.0, 0) } {
                WAIT_OBJECT_0 => {
                    completed = true;
                    break;
                }
                WAIT_TIMEOUT => {}
                _ => return (WaitEnd::Error, Vec::new()),
            }
            // Sleep up to 50 ms (MO2's poll interval), waking early on job notifications.
            match job {
                Some(j) => {
                    let fresh = j.new_processes(50);
                    if !fresh.is_empty() {
                        observer.seen(&with_parents(fresh));
                    }
                }
                None => {
                    // SAFETY: valid process handle.
                    if unsafe { WaitForSingleObject(handle.0, 50) } == WAIT_OBJECT_0 {
                        completed = true;
                        break;
                    }
                }
            }
            if !infinite && start.elapsed() >= wait {
                break;
            }
            if infinite && start.elapsed() >= Duration::from_millis(500) {
                // Re-snapshot now and then. The DFS finds the same strong process again while it
                // lives, so this matches MO2's infinite wait.
                break;
            }
        }
        if completed {
            wait = DEFAULT_WAIT;
        }
        wait = (wait * 2).min(Duration::from_secs(2));
    }
    (WaitEnd::Interrupted, Vec::new())
}

/// Fills in parent pids from a snapshot (processes that already exited keep `ppid = 0`).
fn with_parents(mut ps: Vec<ProcessInfo>) -> Vec<ProcessInfo> {
    let all = running_processes();
    for p in &mut ps {
        if let Some(q) = all.iter().find(|q| q.pid == p.pid) {
            p.ppid = q.ppid;
            if p.name.is_empty() {
                p.name = q.name.clone();
            }
        }
    }
    ps
}

/// Exit code of a finished process.
pub(crate) fn exit_code(process: HANDLE) -> Option<u32> {
    let mut code = 0u32;
    // SAFETY: valid process handle.
    if unsafe { GetExitCodeProcess(process, &mut code) } == 0 {
        None
    } else {
        Some(code)
    }
}

/// Creation and exit time of a process (100 ns ticks; the exit time is 0 while it runs).
fn process_times(process: HANDLE) -> Option<(u64, u64)> {
    use windows_sys::Win32::Foundation::FILETIME;
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: valid process handle and four out-parameters.
    let ok = unsafe {
        windows_sys::Win32::System::Threading::GetProcessTimes(
            process,
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    (ok != 0).then(|| (ticks(created), ticks(exited)))
}

/// Creation time of a process (100 ns ticks): with the pid, it tells a reused pid apart.
pub(crate) fn creation_time(process: HANDLE) -> Option<u64> {
    process_times(process).map(|(c, _)| c)
}

/// How long a finished process ran, from its creation to its exit; `None` while it runs.
pub(crate) fn lifetime(process: HANDLE) -> Option<Duration> {
    let (created, exited) = process_times(process)?;
    (exited >= created && exited != 0).then(|| Duration::from_nanos((exited - created) * 100))
}

/// Pid of a process handle.
pub(crate) fn process_id(process: HANDLE) -> u32 {
    // SAFETY: valid process handle.
    unsafe { GetProcessId(process) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, name: &str) -> ProcessInfo {
        ProcessInfo {
            pid,
            ppid,
            name: name.into(),
        }
    }

    #[test]
    fn job_tree_roots_and_children() {
        let all = vec![
            p(1, 0, "explorer.exe"),
            p(10, 1, "doryx-launch.exe"),
            p(11, 10, "skse64_loader.exe"),
            p(12, 11, "SkyrimSE.exe"),
            p(13, 10, "conhost.exe"),
        ];
        let tree = tree_from_pids(&[10, 11, 12, 13], &all);
        assert_eq!(tree.children.len(), 1);
        let mut flat = Vec::new();
        flatten(&tree, &mut flat);
        let names: Vec<_> = flat.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "doryx-launch.exe",
                "skse64_loader.exe",
                "SkyrimSE.exe",
                "conhost.exe"
            ]
        );
        let t2 = tree_from_process(11, &all);
        let mut f2 = Vec::new();
        flatten(&t2, &mut f2);
        assert_eq!(f2.len(), 2);
    }

    /// The tree of 16.11.2026: Steam was closed, the game started it and exited (code 53).
    #[test]
    fn steam_and_its_children_are_never_waited_on() {
        let all = vec![
            p(10, 1, "skse64_loader.exe"),
            p(12, 11, "steam.exe"), // its parent, SkyrimSE.exe (11), already exited
            p(13, 12, "steamwebhelper.exe"),
            p(14, 12, "steamsysinfo.exe"),
            p(15, 14, "conhost.exe"),
            p(16, 12, "hardwareupdater.exe"),
            p(17, 99, "vulkandriverquery64.exe"), // parent not in the job
            p(20, 10, "SkyrimSE.exe"),
            p(21, 20, "conhost.exe"),
        ];
        let ids: Vec<u32> = all.iter().map(|x| x.pid).collect();
        let tree = tree_from_pids(&ids, &all);
        let hidden = vec!["doryx-launch.exe".to_string(), "conhost.exe".to_string()];
        let ignored: Vec<String> = STEAM_PROCESSES.iter().map(|s| s.to_string()).collect();
        let c = candidates(&tree, &hidden, &ignored);
        let names: Vec<(&str, Interest)> = c.iter().map(|(i, k)| (i.name.as_str(), *k)).collect();
        assert_eq!(
            names,
            [
                ("skse64_loader.exe", Interest::Strong),
                ("SkyrimSE.exe", Interest::Strong),
                ("skse64_loader.exe", Interest::Weak),
                ("SkyrimSE.exe", Interest::Weak),
                ("conhost.exe", Interest::Weak),
            ],
            "the game's own conhost is still waited on (weakly), nothing of Steam is"
        );
        let mut left: Vec<u32> = ignored_in(&tree, &ignored).iter().map(|x| x.pid).collect();
        left.sort();
        assert_eq!(
            left,
            [12, 13, 14, 15, 16, 17],
            "Steam's whole subtree, named or not"
        );

        // Only Steam left: nothing to wait on.
        let rest: Vec<ProcessInfo> = all
            .iter()
            .filter(|x| ![10, 20, 21].contains(&x.pid))
            .cloned()
            .collect();
        let ids: Vec<u32> = rest.iter().map(|x| x.pid).collect();
        assert!(candidates(&tree_from_pids(&ids, &rest), &hidden, &ignored).is_empty());
        // Without the list (any other caller), Steam is waited on like any program.
        assert!(!candidates(&tree_from_pids(&ids, &rest), &hidden, &[]).is_empty());
    }

    #[test]
    fn steam_names() {
        assert!(is_steam_process("Steam.exe"));
        assert!(is_steam_process("steamwebhelper.exe"));
        assert!(is_steam_process("GLDRIVERQUERY64.EXE"));
        assert!(!is_steam_process("SkyrimSE.exe"));
        assert!(!is_steam_process("steam_api64.dll"));
        assert!(!is_steam_process("conhost.exe"));
    }

    #[test]
    fn own_process_is_found() {
        assert!(
            running_processes()
                .iter()
                .any(|p| p.pid == std::process::id())
        );
    }
}
