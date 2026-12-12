//! Safe owner of the process-wide usvfs controller (research-mo2.md 1.6 and 1.9).

use std::ffi::c_char;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::error::{Error, Result};
use crate::ffi::{self, UsvfsApi, linkflag};
use crate::job;
use crate::params::{RawParams, VfsParams};
use crate::wide::{wide, wide_path};

/// MO2's default `executable_blacklist` (`settings.cpp:288-302`).
pub const MO2_DEFAULT_BLACKLIST: [&str; 10] = [
    "Chrome.exe",
    "Firefox.exe",
    "TSVNCache.exe",
    "TGitCache.exe",
    "Steam.exe",
    "GameOverlayUI.exe",
    "Discord.exe",
    "GalaxyClient.exe",
    "Spotify.exe",
    "Brave.exe",
];

/// Everything needed to create the VFS once per app session.
#[derive(Clone, Debug)]
pub struct VfsConfig {
    /// Folder holding `usvfs_x64.dll`, `usvfs_x86.dll`, `usvfs_proxy_x64.exe`, `usvfs_proxy_x86.exe`.
    pub dll_dir: PathBuf,
    pub params: VfsParams,
    /// Executables that are started unhooked (matched by usvfs on the file name).
    pub executable_blacklist: Vec<String>,
    /// File-name suffixes skipped while linking (MO2 default `.mohidden`).
    pub skip_file_suffixes: Vec<String>,
    /// Directory names skipped while linking (MO2 default `.git`).
    pub skip_directories: Vec<String>,
    /// Where the usvfs log queue is drained to. `None` drains and discards: the queue must
    /// always be emptied, because usvfs blocks hooked processes on error messages when it is full.
    pub log_file: Option<PathBuf>,
    /// Allow creating a VFS while `ModOrganizer.exe` runs. usvfs shares one global log queue,
    /// and creating it removes MO2's, so this defaults to `false`.
    pub allow_while_mo2_runs: bool,
}

impl VfsConfig {
    /// MO2 defaults with a unique instance name.
    pub fn new(dll_dir: impl Into<PathBuf>) -> Self {
        Self {
            dll_dir: dll_dir.into(),
            params: VfsParams::unique(),
            executable_blacklist: MO2_DEFAULT_BLACKLIST
                .iter()
                .map(|s| s.to_string())
                .collect(),
            skip_file_suffixes: vec![".mohidden".into()],
            skip_directories: vec![".git".into()],
            log_file: None,
            allow_while_mo2_runs: false,
        }
    }
}

/// A process to inject a library into (`[forced_libraries]` in MO2 profile settings).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForcedLibrary {
    /// Executable file name the library is loaded into, e.g. `SkyrimSE.exe`.
    pub process: String,
    /// Absolute path of the DLL.
    pub library: PathBuf,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// The connected usvfs controller. One per process; disconnects on drop.
///
/// All usvfs calls go through an internal lock, so the handle can be shared (`Arc<Vfs>`)
/// between the UI thread, the mapping worker and launch threads.
pub struct Vfs {
    api: &'static UsvfsApi,
    lock: Mutex<()>,
    instance_name: String,
    log: Option<LogDrain>,
}

impl std::fmt::Debug for Vfs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vfs")
            .field("instance_name", &self.instance_name)
            .field("dll", &self.api.dll_path)
            .finish()
    }
}

impl Vfs {
    /// Loads usvfs, creates the VFS and applies the skip/blacklist settings (MO2's
    /// `UsvfsConnector` constructor order), then starts the log-drain thread.
    pub fn create(config: VfsConfig) -> Result<Arc<Vfs>> {
        config.params.validate()?;
        if !config.allow_while_mo2_runs {
            let mo2 = job::pids_by_name("ModOrganizer.exe");
            if !mo2.is_empty() {
                return Err(Error::Mo2Running(mo2));
            }
        }
        let api = ffi::load(&config.dll_dir)?;
        if ACTIVE.swap(true, Ordering::SeqCst) {
            return Err(Error::AlreadyActive);
        }
        let result = Self::create_inner(api, &config);
        if result.is_err() {
            ACTIVE.store(false, Ordering::SeqCst);
        }
        result
    }

    fn create_inner(api: &'static UsvfsApi, config: &VfsConfig) -> Result<Arc<Vfs>> {
        let log_file = match &config.log_file {
            Some(p) => {
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                Some(OpenOptions::new().create(true).append(true).open(p)?)
            }
            None => None,
        };
        let raw = RawParams::build(api, &config.params)?;
        // SAFETY: logging must be initialised before the VFS; CreateVFS gets a valid parameters
        // object. Nothing else is called before CreateVFS succeeds (usvfs dereferences its global
        // context without null checks).
        let ok = unsafe {
            (api.init_logging)(false);
            (api.create_vfs)(raw.as_ptr())
        };
        drop(raw);
        if ok == 0 {
            return Err(Error::CreateFailed(config.params.instance_name.clone()));
        }
        let mut vfs = Vfs {
            api,
            lock: Mutex::new(()),
            instance_name: config.params.instance_name.clone(),
            log: None,
        };
        vfs.set_executable_blacklist(&config.executable_blacklist)?;
        vfs.set_skip_file_suffixes(&config.skip_file_suffixes)?;
        vfs.set_skip_directories(&config.skip_directories)?;
        vfs.set_forced_libraries(&[])?;
        vfs.log = Some(LogDrain::spawn(api, log_file));
        Ok(Arc::new(vfs))
    }

    fn guard(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The shared-memory instance name of this VFS.
    pub fn instance_name(&self) -> &str {
        &self.instance_name
    }

    /// Path of the loaded `usvfs_x64.dll`.
    pub fn dll_path(&self) -> &Path {
        &self.api.dll_path
    }

    /// `usvfsVersionString()`, when the DLL exports it.
    pub fn version(&self) -> Option<String> {
        let f = self.api.version_string?;
        // SAFETY: returns a static NUL-terminated string.
        let p = unsafe { f() };
        if p.is_null() {
            return None;
        }
        // SAFETY: static C string owned by the DLL.
        Some(
            unsafe { std::ffi::CStr::from_ptr(p) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    /// Replaces the executable blacklist (empty entries are ignored).
    pub fn set_executable_blacklist(&self, names: &[String]) -> Result<()> {
        let list = to_wide_list(names)?;
        let _g = self.guard();
        // SAFETY: VFS exists; strings are NUL-terminated and copied by usvfs.
        unsafe {
            (self.api.clear_executable_blacklist)();
            for w in &list {
                (self.api.blacklist_executable)(w.as_ptr());
            }
        }
        Ok(())
    }

    /// Replaces the skipped file-name suffixes.
    pub fn set_skip_file_suffixes(&self, suffixes: &[String]) -> Result<()> {
        let list = to_wide_list(suffixes)?;
        let _g = self.guard();
        // SAFETY: as above.
        unsafe {
            (self.api.clear_skip_file_suffixes)();
            for w in &list {
                (self.api.add_skip_file_suffix)(w.as_ptr());
            }
        }
        Ok(())
    }

    /// Replaces the skipped directory names.
    pub fn set_skip_directories(&self, dirs: &[String]) -> Result<()> {
        let list = to_wide_list(dirs)?;
        let _g = self.guard();
        // SAFETY: as above.
        unsafe {
            (self.api.clear_skip_directories)();
            for w in &list {
                (self.api.add_skip_directory)(w.as_ptr());
            }
        }
        Ok(())
    }

    /// Replaces the forced-load libraries (`usvfsClearLibraryForceLoads` + `usvfsForceLoadLibrary`).
    pub fn set_forced_libraries(&self, libs: &[ForcedLibrary]) -> Result<()> {
        let mut list = Vec::with_capacity(libs.len());
        for l in libs {
            list.push((wide(l.process.as_ref())?, wide_path(&l.library)?));
        }
        let _g = self.guard();
        // SAFETY: as above.
        unsafe {
            (self.api.clear_library_force_loads)();
            for (p, l) in &list {
                (self.api.force_load_library)(p.as_ptr(), l.as_ptr());
            }
        }
        Ok(())
    }

    /// Live hooked processes of this VFS, excluding the current process.
    ///
    /// Uses `usvfsGetVFSProcessList` with a caller-owned buffer; `...List2` returns memory
    /// allocated by the DLL's static CRT, which must not be freed from Rust.
    pub fn hooked_processes(&self) -> Vec<u32> {
        let own = std::process::id();
        let _g = self.guard();
        let mut cap = 64usize;
        loop {
            let mut buf = vec![0u32; cap];
            let mut count = cap;
            // SAFETY: `count` is the capacity of `buf` in elements.
            let ok = unsafe { (self.api.get_vfs_process_list)(&mut count, buf.as_mut_ptr()) };
            if ok == 0 {
                return Vec::new();
            }
            if count <= cap {
                buf.truncate(count);
                buf.retain(|&p| p != own);
                return buf;
            }
            cap = count + 16;
        }
    }

    /// Errors with [`Error::HookedProcessesAlive`] while hooked processes are running.
    pub fn ensure_idle(&self) -> Result<()> {
        let pids = self.hooked_processes();
        if pids.is_empty() {
            Ok(())
        } else {
            Err(Error::HookedProcessesAlive(pids))
        }
    }

    /// `usvfsClearVirtualMappings`. Refused while hooked processes are alive.
    pub fn clear_mappings(&self) -> Result<()> {
        self.ensure_idle()?;
        let _g = self.guard();
        // SAFETY: VFS exists.
        unsafe { (self.api.clear_virtual_mappings)() };
        Ok(())
    }

    /// `usvfsVirtualLinkFile(source, destination, flags)`. The destination's parent must exist
    /// physically or virtually.
    pub fn link_file(&self, source: &Path, destination: &Path, flags: u32) -> Result<()> {
        let (s, d) = (wide_path(source)?, wide_path(destination)?);
        let _g = self.guard();
        // SAFETY: valid NUL-terminated paths.
        let ok = unsafe { (self.api.virtual_link_file)(s.as_ptr(), d.as_ptr(), flags) };
        check_link(ok, "usvfsVirtualLinkFile", source, destination)
    }

    /// `usvfsVirtualLinkDirectoryStatic(source, destination, flags)`. Each file is inserted with
    /// overwrite, so a later call wins.
    pub fn link_directory(&self, source: &Path, destination: &Path, flags: u32) -> Result<()> {
        let (s, d) = (wide_path(source)?, wide_path(destination)?);
        let _g = self.guard();
        // SAFETY: valid NUL-terminated paths.
        let ok = unsafe { (self.api.virtual_link_directory_static)(s.as_ptr(), d.as_ptr(), flags) };
        check_link(ok, "usvfsVirtualLinkDirectoryStatic", source, destination)
    }

    /// Flags MO2 uses for a directory mapping.
    pub fn directory_flags(create_target: bool) -> u32 {
        linkflag::RECURSIVE
            | if create_target {
                linkflag::CREATE_TARGET
            } else {
                0
            }
    }

    /// Size in bytes of the text dump of the redirection tree (`usvfsCreateVFSDump(NULL, &size)`).
    pub fn dump_size(&self) -> usize {
        let _g = self.guard();
        let mut size = 0usize;
        // SAFETY: NULL buffer only queries the size.
        unsafe { (self.api.create_vfs_dump)(std::ptr::null_mut(), &mut size) };
        size
    }

    /// Text dump of the redirection tree. Can be hundreds of MB for big setups.
    pub fn dump(&self) -> String {
        let _g = self.guard();
        let mut size = 0usize;
        // SAFETY: NULL buffer only queries the size.
        unsafe { (self.api.create_vfs_dump)(std::ptr::null_mut(), &mut size) };
        loop {
            // strncpy_s with _TRUNCATE needs room for the terminator.
            let mut buf = vec![0u8; size + 1];
            let mut cap = buf.len();
            // SAFETY: `cap` is the buffer size.
            let ok =
                unsafe { (self.api.create_vfs_dump)(buf.as_mut_ptr().cast::<c_char>(), &mut cap) };
            if ok != 0 && cap < buf.len() {
                buf.truncate(cap);
                return String::from_utf8_lossy(&buf).into_owned();
            }
            size = cap.max(size + 1);
        }
    }

    /// `usvfsCreateProcessHooked`; returns the raw `PROCESS_INFORMATION`.
    ///
    /// # Safety
    /// All pointers must be valid for the call, `command_line` must be a writable NUL-terminated
    /// buffer and `environment` (if not null) a valid environment block matching `flags`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn create_process_hooked(
        &self,
        command_line: &mut [u16],
        inherit_handles: bool,
        flags: u32,
        environment: *const std::ffi::c_void,
        cwd: &[u16],
        startup: &mut windows_sys::Win32::System::Threading::STARTUPINFOW,
        info: &mut windows_sys::Win32::System::Threading::PROCESS_INFORMATION,
    ) -> std::io::Result<()> {
        let _g = self.guard();
        // SAFETY: guaranteed by the caller.
        let ok = unsafe {
            (self.api.create_process_hooked)(
                std::ptr::null(),
                command_line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                i32::from(inherit_handles),
                flags,
                environment,
                cwd.as_ptr(),
                startup,
                info,
            )
        };
        if ok == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

impl Drop for Vfs {
    fn drop(&mut self) {
        {
            let _g = self.guard();
            // SAFETY: disconnects our context; running hooked processes keep the shared tree.
            unsafe { (self.api.disconnect_vfs)() };
        }
        if let Some(log) = self.log.take() {
            log.stop();
        }
        ACTIVE.store(false, Ordering::SeqCst);
    }
}

fn to_wide_list(items: &[String]) -> Result<Vec<Vec<u16>>> {
    items
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| wide(s.as_ref()))
        .collect()
}

fn check_link(ok: i32, op: &'static str, source: &Path, destination: &Path) -> Result<()> {
    if ok != 0 {
        return Ok(());
    }
    Err(Error::Link {
        op,
        source_path: source.to_path_buf(),
        destination: destination.to_path_buf(),
        error: std::io::Error::last_os_error(),
    })
}

/// Background thread that empties the global usvfs log queue (MO2 `LogWorker`).
struct LogDrain {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl LogDrain {
    fn spawn(api: &'static UsvfsApi, mut file: Option<File>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let thread = std::thread::Builder::new()
            .name("usvfs-log".into())
            .spawn(move || {
                let mut buf = [0u8; 1024];
                let mut idle: u64 = 0;
                let mut reported_failure = false;
                loop {
                    // SAFETY: buffer and size match; non-blocking call.
                    let got = unsafe {
                        (api.get_log_messages)(buf.as_mut_ptr().cast::<c_char>(), buf.len(), false)
                    };
                    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                    if got {
                        idle = 0;
                        if let Some(f) = file.as_mut() {
                            let _ = f.write_all(&buf[..end]);
                            let _ = f.write_all(b"\r\n");
                        }
                        continue;
                    }
                    // On failure usvfs puts the reason into the buffer (e.g. no log queue).
                    if end > 0 && !reported_failure {
                        reported_failure = true;
                        if let Some(f) = file.as_mut() {
                            let _ = f.write_all(b"[dxmod] ");
                            let _ = f.write_all(&buf[..end]);
                            let _ = f.write_all(b"\r\n");
                        }
                    }
                    if stop2.load(Ordering::SeqCst) {
                        break;
                    }
                    // MO2: sleep min(40, n) * 5 ms while idle.
                    std::thread::sleep(Duration::from_millis(idle.min(40) * 5));
                    idle += 1;
                }
                if let Some(f) = file.as_mut() {
                    let _ = f.flush();
                }
            })
            .expect("spawn usvfs log thread");
        Self {
            stop,
            thread: Some(thread),
        }
    }

    fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
