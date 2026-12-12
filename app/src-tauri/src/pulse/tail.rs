//! File and process primitives of the live tail («Пульс Papyrus», design §2.5 / §2.9).
//!
//! - The log is opened with full sharing (`FILE_SHARE_READ | WRITE | DELETE`), only the new
//!   bytes are read, and the handle is closed before the call returns: DXMod never holds a
//!   handle that could block the game's rename of `Papyrus.0.log` at its next start, and it
//!   never writes into `Logs\Script`.
//! - A log is identified by its first line (`[…] Papyrus log opened (PC)`, with the time) and
//!   its file id (volume serial + file index): creation times are useless (NTFS tunnelling keeps
//!   the old one on the new `Papyrus.0.log`). After a rotation the same identity is found again
//!   as `Papyrus.1.log`.
//! - `ReadDirectoryChangesW` on `Logs\Script` (overlapped, so the wait has a timeout and can be
//!   cancelled) wakes the tail; the 1 s poll is the fallback.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Names of the game's logs, newest first.
pub const LOG_NAMES: [&str; 4] = [
    "Papyrus.0.log",
    "Papyrus.1.log",
    "Papyrus.2.log",
    "Papyrus.3.log",
];

/// At most this much is read per tick (§2.5).
pub const MAX_TICK_BYTES: u64 = 4 * 1024 * 1024;

/// Who a log file is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogIdentity {
    pub first_line: String,
    #[serde(default)]
    pub volume: u32,
    #[serde(default)]
    pub index: u64,
}

/// Opens a file for reading with every share flag (the game may be writing it, OneDrive may be
/// uploading it).
pub fn open_shared(p: &Path) -> io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2 | 0x4)
            .open(p)
    }
    #[cfg(not(windows))]
    {
        File::open(p)
    }
}

/// A file busy in another process (`ERROR_SHARING_VIOLATION` / `ERROR_LOCK_VIOLATION`).
pub fn is_busy(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(32) | Some(33))
}

/// Volume serial and file index of an open file.
pub fn file_id(f: &File) -> Option<(u32, u64)> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        // SAFETY: the handle is valid while `f` lives; the struct is plain data filled in.
        unsafe {
            let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
            if GetFileInformationByHandle(f.as_raw_handle() as _, &mut info) == 0 {
                return None;
            }
            Some((
                info.dwVolumeSerialNumber,
                (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
            ))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = f;
        None
    }
}

/// The first line of an open file (at most 1 KB, without the line end); `None` = no complete
/// first line yet.
pub fn read_first_line(f: &mut File) -> io::Result<Option<String>> {
    f.seek(SeekFrom::Start(0))?;
    let mut buf = vec![0u8; 1024];
    let mut n = 0;
    while n < buf.len() {
        let k = f.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
        if buf[..n].contains(&b'\n') {
            break;
        }
    }
    let Some(end) = buf[..n].iter().position(|&b| b == b'\n') else {
        return Ok(None);
    };
    let line = &buf[..end];
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    Ok(Some(String::from_utf8_lossy(line).into_owned()))
}

/// The identity of a log file (opened and closed here).
pub fn identity_of(p: &Path) -> io::Result<Option<LogIdentity>> {
    let mut f = open_shared(p)?;
    let Some(first_line) = read_first_line(&mut f)? else {
        return Ok(None);
    };
    let (volume, index) = file_id(&f).unwrap_or((0, 0));
    Ok(Some(LogIdentity {
        first_line,
        volume,
        index,
    }))
}

/// Whether `found` is the same log as `want` (the first line always; the file id when both
/// are known).
pub fn same_log(found: &LogIdentity, want: &LogIdentity) -> bool {
    found.first_line == want.first_line
        && (want.index == 0 || found.index == 0 || (found.volume, found.index) == (want.volume, want.index))
}

/// The file that holds the log `id` now: `Papyrus.0.log`, or after a rotation the renamed one.
pub fn locate(dir: &Path, id: &LogIdentity) -> io::Result<Option<PathBuf>> {
    let mut busy = None;
    for name in LOG_NAMES {
        let p = dir.join(name);
        match identity_of(&p) {
            Ok(Some(found)) if same_log(&found, id) => return Ok(Some(p)),
            Ok(_) => {}
            Err(e) if is_busy(&e) => busy = Some(e),
            Err(_) => {}
        }
    }
    match busy {
        Some(e) => Err(e),
        None => Ok(None),
    }
}

/// Reads at most `max` bytes from `offset`; returns them and the file's length. The handle is
/// closed before returning.
pub fn read_from(p: &Path, offset: u64, max: u64) -> io::Result<(Vec<u8>, u64)> {
    let mut f = open_shared(p)?;
    let len = f.metadata()?.len();
    if len <= offset {
        return Ok((Vec::new(), len));
    }
    f.seek(SeekFrom::Start(offset))?;
    let want = (len - offset).min(max) as usize;
    let mut buf = vec![0u8; want];
    let mut n = 0;
    while n < want {
        let k = f.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    buf.truncate(n);
    Ok((buf, len))
}

// ------------------------------------------------------------------------- directory watch

/// `ReadDirectoryChangesW` on one folder (file names, sizes, write times), overlapped so the
/// wait has a timeout. The request stays pending between waits; dropping cancels it.
#[cfg(windows)]
pub struct DirWatch {
    dir: windows_sys::Win32::Foundation::HANDLE,
    event: windows_sys::Win32::Foundation::HANDLE,
    ov: Box<windows_sys::Win32::System::IO::OVERLAPPED>,
    buf: Box<[u32; 2048]>,
    pending: bool,
}

// SAFETY: the handles and the boxed buffers are owned by the watch and used by one thread at a
// time (the worker that created it); moving it between threads is fine.
#[cfg(windows)]
unsafe impl Send for DirWatch {}

#[cfg(windows)]
impl DirWatch {
    /// Watches `dir`; `None` when it cannot be opened (missing folder): the poll still runs.
    pub fn new(dir: &Path) -> Option<DirWatch> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        use windows_sys::Win32::System::Threading::CreateEventW;
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: a NUL-terminated path; every handle is checked and owned by the result.
        unsafe {
            let h = CreateFileW(
                wide.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            );
            if h == INVALID_HANDLE_VALUE || h.is_null() {
                return None;
            }
            let ev = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            if ev.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(h);
                return None;
            }
            let mut ov: Box<windows_sys::Win32::System::IO::OVERLAPPED> = Box::new(std::mem::zeroed());
            ov.hEvent = ev;
            Some(DirWatch {
                dir: h,
                event: ev,
                ov,
                buf: Box::new([0u32; 2048]),
                pending: false,
            })
        }
    }

    fn arm(&mut self) -> bool {
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
            ReadDirectoryChangesW,
        };
        use windows_sys::Win32::System::Threading::ResetEvent;
        if self.pending {
            return true;
        }
        // SAFETY: the buffer and the OVERLAPPED are boxed and live until the request completes
        // or is cancelled (see `Drop`).
        unsafe {
            ResetEvent(self.event);
            let ok = ReadDirectoryChangesW(
                self.dir,
                self.buf.as_mut_ptr().cast(),
                (self.buf.len() * 4) as u32,
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE,
                std::ptr::null_mut(),
                &mut *self.ov,
                None,
            );
            self.pending = ok != 0;
        }
        self.pending
    }

    /// Waits up to `timeout` for a change; `true` when something changed.
    pub fn wait(&mut self, timeout: Duration) -> bool {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::IO::GetOverlappedResult;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        if !self.arm() {
            std::thread::sleep(timeout);
            return false;
        }
        let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: the event belongs to the pending request; GetOverlappedResult only reads it.
        unsafe {
            if WaitForSingleObject(self.event, ms) == WAIT_OBJECT_0 {
                let mut n = 0u32;
                GetOverlappedResult(self.dir, &*self.ov, &mut n, 0);
                self.pending = false;
                return true;
            }
        }
        false
    }
}

#[cfg(windows)]
impl Drop for DirWatch {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult};
        // SAFETY: cancel the pending request and wait for it to finish before the buffers it
        // writes to are freed; then close the handles this watch owns.
        unsafe {
            if self.pending {
                CancelIoEx(self.dir, &*self.ov);
                let mut n = 0u32;
                GetOverlappedResult(self.dir, &*self.ov, &mut n, 1);
            }
            CloseHandle(self.event);
            CloseHandle(self.dir);
        }
    }
}

#[cfg(not(windows))]
pub struct DirWatch;

#[cfg(not(windows))]
impl DirWatch {
    pub fn new(_: &Path) -> Option<DirWatch> {
        None
    }
    pub fn wait(&mut self, timeout: Duration) -> bool {
        std::thread::sleep(timeout);
        false
    }
}

// ---------------------------------------------------------------------------- processes

/// A game process started outside DXMod: its handle (to wait on it and read its exit code) and
/// its creation time.
#[cfg(windows)]
pub struct GameProcess {
    pub pid: u32,
    /// Unix ms of the process creation.
    pub created_ms: i64,
    handle: windows_sys::Win32::Foundation::HANDLE,
}

// SAFETY: a process handle may be used from any thread.
#[cfg(windows)]
unsafe impl Send for GameProcess {}

#[cfg(windows)]
impl GameProcess {
    /// Opens `pid` for waiting (`SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION`).
    pub fn open(pid: u32) -> Option<GameProcess> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        };
        // SAFETY: the handle is checked; the FILETIMEs are plain data.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut c: FILETIME = std::mem::zeroed();
            let mut e: FILETIME = std::mem::zeroed();
            let mut k: FILETIME = std::mem::zeroed();
            let mut u: FILETIME = std::mem::zeroed();
            let created_ms = if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) != 0 {
                let t = (u64::from(c.dwHighDateTime) << 32) | u64::from(c.dwLowDateTime);
                (t / 10_000) as i64 - 11_644_473_600_000
            } else {
                0
            };
            Some(GameProcess {
                pid,
                created_ms,
                handle: h,
            })
        }
    }

    /// `None` while it runs; `Some(exit code)` once it ended (`None` inside when unreadable).
    pub fn exited(&self) -> Option<Option<u32>> {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
        // SAFETY: the handle is owned and open.
        unsafe {
            if WaitForSingleObject(self.handle, 0) != WAIT_OBJECT_0 {
                return None;
            }
            let mut code = 0u32;
            Some((GetExitCodeProcess(self.handle, &mut code) != 0).then_some(code))
        }
    }
}

#[cfg(windows)]
impl Drop for GameProcess {
    fn drop(&mut self) {
        // SAFETY: the handle is owned.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(not(windows))]
pub struct GameProcess {
    pub pid: u32,
    pub created_ms: i64,
}

#[cfg(not(windows))]
impl GameProcess {
    pub fn open(_: u32) -> Option<GameProcess> {
        None
    }
    pub fn exited(&self) -> Option<Option<u32>> {
        Some(None)
    }
}

/// Lowers the calling thread's CPU and I/O priority (background mode) while it parses saves
/// next to the running game.
pub fn background_priority(on: bool) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
            THREAD_MODE_BACKGROUND_END,
        };
        // SAFETY: the pseudo handle of the current thread.
        unsafe {
            SetThreadPriority(
                GetCurrentThread(),
                if on {
                    THREAD_MODE_BACKGROUND_BEGIN
                } else {
                    THREAD_MODE_BACKGROUND_END
                },
            );
        }
    }
    #[cfg(not(windows))]
    let _ = on;
}

/// Seconds of CPU the calling thread used (user + kernel).
pub fn thread_cpu_ms() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
        // SAFETY: plain data filled in for the current thread.
        unsafe {
            let mut c: FILETIME = std::mem::zeroed();
            let mut e: FILETIME = std::mem::zeroed();
            let mut k: FILETIME = std::mem::zeroed();
            let mut u: FILETIME = std::mem::zeroed();
            if GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) == 0 {
                return None;
            }
            let ft = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
            Some((ft(k) + ft(u)) / 10_000)
        }
    }
    #[cfg(not(windows))]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_survives_a_rename_and_reads_stay_shared() {
        let d = std::env::temp_dir().join(format!("dxmod-pulse-tail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p0 = d.join("Papyrus.0.log");
        // The writer keeps its handle open (as the game does) while DXMod reads.
        let mut w = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&p0)
            .unwrap();
        use std::io::Write;
        w.write_all(b"[11/16/2026 - 05:36:33PM] Papyrus log opened (PC)\n[11/16/2026 - 05:36:34PM] partial")
            .unwrap();
        w.flush().unwrap();
        let id = identity_of(&p0).unwrap().unwrap();
        assert_eq!(id.first_line, "[11/16/2026 - 05:36:33PM] Papyrus log opened (PC)");
        let (bytes, len) = read_from(&p0, 0, MAX_TICK_BYTES).unwrap();
        assert_eq!(bytes.len() as u64, len);
        let (rest, _) = read_from(&p0, 10, 5).unwrap();
        assert_eq!(rest.len(), 5);
        drop(w);
        // The game's rotation: 0 → 1, a new 0 with the same name. Our reads hold no handle.
        std::fs::rename(&p0, d.join("Papyrus.1.log")).unwrap();
        std::fs::write(&p0, "[11/16/2026 - 06:46:50PM] Papyrus log opened (PC)\n").unwrap();
        assert_eq!(locate(&d, &id).unwrap(), Some(d.join("Papyrus.1.log")));
        let new = identity_of(&p0).unwrap().unwrap();
        assert!(!same_log(&new, &id));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_watch_wakes_on_a_change() {
        let d = std::env::temp_dir().join(format!("dxmod-pulse-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut w = DirWatch::new(&d).expect("watch");
        assert!(!w.wait(Duration::from_millis(50)));
        let d2 = d.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            std::fs::write(d2.join("Papyrus.0.log"), "x\n").unwrap();
        });
        assert!(w.wait(Duration::from_secs(5)));
        t.join().unwrap();
        drop(w);
        let _ = std::fs::remove_dir_all(&d);
    }
}
