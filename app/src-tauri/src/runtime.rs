//! Where DXMod finds its runtime files and keeps its data, plus small Win32 helpers.
//!
//! Layout next to `doryx-app.exe` (dev: `target\debug`, release: the install folder):
//! `doryx-launch.exe`, `usvfs\usvfs_x64.dll` (+ x86 DLL and both proxies), `dxmod-data\`.
//! `build.rs` copies the helpers there; `app/src-tauri/README.md` lists what packaging
//! still has to add.

use std::path::{Path, PathBuf};

/// Paths the core needs at runtime.
#[derive(Debug, Clone)]
pub struct RuntimePaths {
    /// DXMod's portable data folder (`dxmod-data`).
    pub data_dir: PathBuf,
    /// Folder with `usvfs_x64.dll`, `usvfs_x86.dll` and the two proxies.
    pub usvfs_dir: PathBuf,
    /// `doryx-launch.exe`.
    pub helper_exe: PathBuf,
}

impl RuntimePaths {
    /// Resolves the paths from the running exe. `DXMOD_DATA_DIR` overrides the data
    /// folder. Next to the exe is preferred; its parent is tried too (test binaries live
    /// in `target\debug\deps`), then the build-time locations (dev fallback).
    pub fn discover() -> RuntimePaths {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        let near: Vec<PathBuf> = std::iter::once(exe_dir.clone())
            .chain(exe_dir.parent().map(Path::to_path_buf))
            .collect();
        let data_dir = std::env::var_os("DXMOD_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| exe_dir.join("dxmod-data"));
        let usvfs_dir = near
            .iter()
            .flat_map(|d| [d.join("usvfs"), d.clone()])
            .chain(option_env!("DXMOD_USVFS_SOURCE").map(PathBuf::from))
            .find(|d| d.join("usvfs_x64.dll").is_file())
            .unwrap_or_else(|| exe_dir.join("usvfs"));
        let helper_exe = near
            .iter()
            .map(|d| d.join(doryx_vfs::HELPER_EXE))
            .chain(
                option_env!("DXMOD_HELPERS_DIR").map(|d| Path::new(d).join(doryx_vfs::HELPER_EXE)),
            )
            .find(|p| p.is_file())
            .unwrap_or_else(|| exe_dir.join(doryx_vfs::HELPER_EXE));
        RuntimePaths {
            data_dir,
            usvfs_dir,
            helper_exe,
        }
    }
}

/// File version of an executable (`VS_FIXEDFILEINFO`), e.g. `1.6.1170.0`.
#[cfg(windows)]
pub fn file_version(path: &Path) -> Option<String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let root: [u16; 2] = [u16::from(b'\\'), 0];
    // SAFETY: NUL-terminated wide strings; the buffer size comes from the size query and
    // is passed back; VerQueryValueW returns a pointer into that buffer, checked for
    // null and length before it is read.
    unsafe {
        let mut handle = 0u32;
        let size = GetFileVersionInfoSizeW(wide.as_ptr(), &mut handle);
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if GetFileVersionInfoW(wide.as_ptr(), 0, size, buf.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if VerQueryValueW(buf.as_ptr().cast(), root.as_ptr(), &mut ptr, &mut len) == 0
            || ptr.is_null()
            || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let info = std::ptr::read_unaligned(ptr as *const VS_FIXEDFILEINFO);
        if info.dwSignature != 0xFEEF_04BD {
            return None;
        }
        let (ms, ls) = (info.dwFileVersionMS, info.dwFileVersionLS);
        Some(format!(
            "{}.{}.{}.{}",
            ms >> 16,
            ms & 0xffff,
            ls >> 16,
            ls & 0xffff
        ))
    }
}

#[cfg(not(windows))]
pub fn file_version(_path: &Path) -> Option<String> {
    None
}

/// `ProductVersion` / `FileVersion` strings of an executable's version resource (first
/// translation, then US English), e.g. `4.4.0-beta+Branch.main.Sha…` for a .NET build.
#[cfg(windows)]
pub fn version_strings(path: &Path) -> (Option<String>, Option<String>) {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let w = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    // SAFETY: as in `file_version`: NUL-terminated wide strings, a buffer of the queried size,
    // and pointers returned by VerQueryValueW into that buffer checked for null and length.
    unsafe {
        let mut handle = 0u32;
        let size = GetFileVersionInfoSizeW(wide.as_ptr(), &mut handle);
        if size == 0 {
            return (None, None);
        }
        let mut buf = vec![0u8; size as usize];
        if GetFileVersionInfoW(wide.as_ptr(), 0, size, buf.as_mut_ptr().cast()) == 0 {
            return (None, None);
        }
        let mut langs: Vec<String> = Vec::new();
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let tr = w(r"\VarFileInfo\Translation");
        if VerQueryValueW(buf.as_ptr().cast(), tr.as_ptr(), &mut ptr, &mut len) != 0
            && !ptr.is_null()
            && len >= 4
        {
            let pair = std::ptr::read_unaligned(ptr as *const [u16; 2]);
            langs.push(format!("{:04x}{:04x}", pair[0], pair[1]));
        }
        langs.extend(["040904b0".to_string(), "040904e4".to_string(), "000004b0".to_string()]);
        let query = |name: &str| -> Option<String> {
            for l in &langs {
                let key = w(&format!(r"\StringFileInfo\{l}\{name}"));
                let mut p: *mut c_void = std::ptr::null_mut();
                let mut n = 0u32;
                if VerQueryValueW(buf.as_ptr().cast(), key.as_ptr(), &mut p, &mut n) != 0
                    && !p.is_null()
                    && n > 0
                {
                    let s = std::slice::from_raw_parts(p as *const u16, n as usize);
                    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
                    let text = String::from_utf16_lossy(&s[..end]).trim().to_string();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
            None
        };
        (query("ProductVersion"), query("FileVersion"))
    }
}

#[cfg(not(windows))]
pub fn version_strings(_path: &Path) -> (Option<String>, Option<String>) {
    (None, None)
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn reads_a_system_file_version() {
        let windir = std::env::var_os("WINDIR").unwrap();
        let v = super::file_version(&std::path::Path::new(&windir).join(r"System32\kernel32.dll"));
        let v = v.expect("kernel32 has a version");
        assert_eq!(v.split('.').count(), 4, "{v}");
        assert!(super::file_version(std::path::Path::new(r"C:\no\such.exe")).is_none());
    }
}
