//! Raw usvfs C API, loaded dynamically from `usvfs_x64.dll` (x64 only).
//!
//! ABI notes (research-mo2.md 1.2): everything is `extern "C"`; the main API is `WINAPI`, which
//! on x64 is the same calling convention. `bool` (1 byte) is used by `usvfsInitLogging` and
//! `usvfsGetLogMessages`, `BOOL` (i32) everywhere else. Enums are `u8`. The parameters object is
//! opaque. The DLL is never unloaded: it owns spdlog/boost globals and a statically linked CRT.

use std::ffi::{c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
};
use windows_sys::Win32::System::Threading::{PROCESS_INFORMATION, STARTUPINFOW};
use windows_sys::core::{BOOL, PCWSTR, PWSTR};

use crate::error::{Error, Result};
use crate::wide::{path_eq, wide_path};

/// File names that must sit next to the loaded DLL (injection looks for them there).
pub const USVFS_FILES: [&str; 4] = [
    "usvfs_x64.dll",
    "usvfs_x86.dll",
    "usvfs_proxy_x64.exe",
    "usvfs_proxy_x86.exe",
];

/// `LINKFLAG_*` from `usvfs.h:40-60`.
pub mod linkflag {
    /// Fail when the destination already exists.
    pub const FAIL_IF_EXISTS: u32 = 0x1;
    /// Documented but not implemented by usvfs.
    pub const MONITOR_CHANGES: u32 = 0x2;
    /// New files created under the destination are redirected to the source.
    pub const CREATE_TARGET: u32 = 0x4;
    /// Link directories recursively.
    pub const RECURSIVE: u32 = 0x8;
    /// Fail when a file or directory is skipped by the skip lists.
    pub const FAIL_IF_SKIPPED: u32 = 0x10;
}

type FnVoid = unsafe extern "system" fn();
type FnWStr = unsafe extern "system" fn(PCWSTR);
type FnLink = unsafe extern "system" fn(PCWSTR, PCWSTR, u32) -> BOOL;
type FnCreateProcessHooked = unsafe extern "system" fn(
    PCWSTR,
    PWSTR,
    *const SECURITY_ATTRIBUTES,
    *const SECURITY_ATTRIBUTES,
    BOOL,
    u32,
    *const c_void,
    PCWSTR,
    *mut STARTUPINFOW,
    *mut PROCESS_INFORMATION,
) -> BOOL;

/// Function table of the loaded usvfs DLL.
pub(crate) struct UsvfsApi {
    pub dll_path: PathBuf,
    pub create_parameters: unsafe extern "C" fn() -> *mut c_void,
    pub free_parameters: unsafe extern "C" fn(*mut c_void),
    pub set_instance_name: unsafe extern "C" fn(*mut c_void, *const c_char),
    pub set_debug_mode: unsafe extern "C" fn(*mut c_void, BOOL),
    pub set_log_level: unsafe extern "C" fn(*mut c_void, u8),
    pub set_crash_dump_type: unsafe extern "C" fn(*mut c_void, u8),
    pub set_crash_dump_path: unsafe extern "C" fn(*mut c_void, *const c_char),
    pub set_process_delay: unsafe extern "C" fn(*mut c_void, c_int),
    pub init_logging: unsafe extern "system" fn(bool),
    pub get_log_messages: unsafe extern "system" fn(*mut c_char, usize, bool) -> bool,
    pub create_vfs: unsafe extern "system" fn(*const c_void) -> BOOL,
    pub disconnect_vfs: FnVoid,
    pub clear_virtual_mappings: FnVoid,
    pub virtual_link_file: FnLink,
    pub virtual_link_directory_static: FnLink,
    pub create_process_hooked: FnCreateProcessHooked,
    pub get_vfs_process_list: unsafe extern "system" fn(*mut usize, *mut u32) -> BOOL,
    pub create_vfs_dump: unsafe extern "system" fn(*mut c_char, *mut usize) -> BOOL,
    pub blacklist_executable: FnWStr,
    pub clear_executable_blacklist: FnVoid,
    pub add_skip_file_suffix: FnWStr,
    pub clear_skip_file_suffixes: FnVoid,
    pub add_skip_directory: FnWStr,
    pub clear_skip_directories: FnVoid,
    pub force_load_library: unsafe extern "system" fn(PCWSTR, PCWSTR),
    pub clear_library_force_loads: FnVoid,
    pub version_string: Option<unsafe extern "system" fn() -> *const c_char>,
}

static API: OnceLock<UsvfsApi> = OnceLock::new();
static LOAD_LOCK: Mutex<()> = Mutex::new(());

/// Loads `<dll_dir>\usvfs_x64.dll` once per process and resolves every export.
pub(crate) fn load(dll_dir: &Path) -> Result<&'static UsvfsApi> {
    let dll_path = dll_dir.join(USVFS_FILES[0]);
    let _guard = LOAD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(api) = API.get() {
        if !path_eq(&api.dll_path, &dll_path) {
            return Err(Error::DifferentDllLoaded {
                loaded: api.dll_path.clone(),
                requested: dll_path,
            });
        }
        return Ok(api);
    }
    for name in USVFS_FILES {
        let p = dll_dir.join(name);
        if !p.is_file() {
            return Err(Error::MissingHelper(p));
        }
    }
    let w = wide_path(&dll_path)?;
    // SAFETY: valid NUL-terminated path; the module is intentionally never freed.
    let module = unsafe {
        LoadLibraryExW(
            w.as_ptr(),
            std::ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        )
    };
    if module.is_null() {
        return Err(Error::LoadLibrary {
            path: dll_path,
            source: std::io::Error::last_os_error(),
        });
    }
    // SAFETY: the signatures match usvfs.h / usvfsparameters.h (see module docs).
    let api = unsafe { resolve(module, dll_path)? };
    let _ = API.set(api);
    Ok(API.get().expect("just set"))
}

unsafe fn sym(module: HMODULE, name: &'static str) -> Result<unsafe extern "system" fn() -> isize> {
    debug_assert!(name.ends_with('\0'));
    // SAFETY: `name` is NUL-terminated ASCII.
    unsafe { GetProcAddress(module, name.as_ptr()) }
        .ok_or(Error::MissingExport(name.trim_end_matches('\0')))
}

/// Reinterprets an exported function pointer as the typed pointer `T`.
///
/// # Safety
/// `T` must be a function pointer type matching the export's real signature.
unsafe fn cast<T: Copy>(f: unsafe extern "system" fn() -> isize) -> T {
    assert_eq!(size_of::<T>(), size_of::<usize>());
    // SAFETY: same size (checked); signature guaranteed by the caller.
    unsafe { std::mem::transmute_copy(&f) }
}

macro_rules! load_fn {
    ($m:expr, $name:literal) => {{
        let f = unsafe { sym($m, concat!($name, "\0"))? };
        // SAFETY: the field type is the signature from usvfs.h / usvfsparameters.h.
        unsafe { cast(f) }
    }};
}

unsafe fn resolve(m: HMODULE, dll_path: PathBuf) -> Result<UsvfsApi> {
    let version_string = match unsafe { sym(m, "usvfsVersionString\0") } {
        // SAFETY: `const char* WINAPI usvfsVersionString()`.
        Ok(f) => Some(unsafe { cast::<unsafe extern "system" fn() -> *const c_char>(f) }),
        Err(_) => None,
    };
    Ok(UsvfsApi {
        dll_path,
        create_parameters: load_fn!(m, "usvfsCreateParameters"),
        free_parameters: load_fn!(m, "usvfsFreeParameters"),
        set_instance_name: load_fn!(m, "usvfsSetInstanceName"),
        set_debug_mode: load_fn!(m, "usvfsSetDebugMode"),
        set_log_level: load_fn!(m, "usvfsSetLogLevel"),
        set_crash_dump_type: load_fn!(m, "usvfsSetCrashDumpType"),
        set_crash_dump_path: load_fn!(m, "usvfsSetCrashDumpPath"),
        set_process_delay: load_fn!(m, "usvfsSetProcessDelay"),
        init_logging: load_fn!(m, "usvfsInitLogging"),
        get_log_messages: load_fn!(m, "usvfsGetLogMessages"),
        create_vfs: load_fn!(m, "usvfsCreateVFS"),
        disconnect_vfs: load_fn!(m, "usvfsDisconnectVFS"),
        clear_virtual_mappings: load_fn!(m, "usvfsClearVirtualMappings"),
        virtual_link_file: load_fn!(m, "usvfsVirtualLinkFile"),
        virtual_link_directory_static: load_fn!(m, "usvfsVirtualLinkDirectoryStatic"),
        create_process_hooked: load_fn!(m, "usvfsCreateProcessHooked"),
        get_vfs_process_list: load_fn!(m, "usvfsGetVFSProcessList"),
        create_vfs_dump: load_fn!(m, "usvfsCreateVFSDump"),
        blacklist_executable: load_fn!(m, "usvfsBlacklistExecutable"),
        clear_executable_blacklist: load_fn!(m, "usvfsClearExecutableBlacklist"),
        add_skip_file_suffix: load_fn!(m, "usvfsAddSkipFileSuffix"),
        clear_skip_file_suffixes: load_fn!(m, "usvfsClearSkipFileSuffixes"),
        add_skip_directory: load_fn!(m, "usvfsAddSkipDirectory"),
        clear_skip_directories: load_fn!(m, "usvfsClearSkipDirectories"),
        force_load_library: load_fn!(m, "usvfsForceLoadLibrary"),
        clear_library_force_loads: load_fn!(m, "usvfsClearLibraryForceLoads"),
        version_string,
    })
}
