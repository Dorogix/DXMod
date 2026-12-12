//! Thin wrappers over the Win32 APIs the core needs: the ANSI code page (for
//! `plugins.txt`), known folders (Documents / Local AppData, which may be redirected
//! to OneDrive with non-ASCII names) and process enumeration (to detect a running
//! Mod Organizer). Everything stays UTF-16 / `OsString` until it becomes a `PathBuf`.
//!
//! Non-Windows builds get simple fallbacks so the crate still compiles and tests run.

use std::path::PathBuf;

/// A running process found by [`find_processes`].
#[derive(Debug, Clone, serde::Serialize)]
pub struct ProcessInfo {
    /// Process id.
    pub pid: u32,
    /// Full image path, if the process could be opened.
    pub image: Option<PathBuf>,
}

#[cfg(windows)]
mod imp {
    use super::ProcessInfo;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;

    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Globalization::{
        GetACP, MultiByteToWideChar, WC_NO_BEST_FIT_CHARS, WideCharToMultiByte,
    };
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Documents, FOLDERID_LocalAppData, KF_FLAG_DEFAULT, KF_FLAG_DEFAULT_PATH,
        SHGetKnownFolderPath,
    };
    use windows_sys::core::GUID;

    pub fn ansi_code_page() -> u32 {
        // SAFETY: GetACP has no preconditions.
        unsafe { GetACP() }
    }

    pub fn decode(code_page: u32, bytes: &[u8]) -> String {
        if bytes.is_empty() {
            return String::new();
        }
        if code_page == 65001 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let Ok(len) = i32::try_from(bytes.len()) else {
            return String::from_utf8_lossy(bytes).into_owned();
        };
        // SAFETY: the input pointer/length describe `bytes`; the output buffer is sized
        // by the first call and its length is passed to the second.
        unsafe {
            let n = MultiByteToWideChar(code_page, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0);
            if n <= 0 {
                return String::from_utf8_lossy(bytes).into_owned();
            }
            let mut buf = vec![0u16; n as usize];
            let n = MultiByteToWideChar(code_page, 0, bytes.as_ptr(), len, buf.as_mut_ptr(), n);
            buf.truncate(n.max(0) as usize);
            String::from_utf16_lossy(&buf)
        }
    }

    pub fn encode(code_page: u32, text: &str) -> Option<Vec<u8>> {
        if text.is_empty() {
            return Some(Vec::new());
        }
        if code_page == 65001 {
            return Some(text.as_bytes().to_vec());
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let len = i32::try_from(wide.len()).ok()?;
        // SAFETY: as in `decode`; `used_default` is a valid out pointer (allowed for
        // every code page except UTF-7/UTF-8, handled above).
        unsafe {
            let mut used_default = 0;
            let n = WideCharToMultiByte(
                code_page,
                WC_NO_BEST_FIT_CHARS,
                wide.as_ptr(),
                len,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                &mut used_default,
            );
            if n <= 0 || used_default != 0 {
                return None;
            }
            let mut buf = vec![0u8; n as usize];
            let n = WideCharToMultiByte(
                code_page,
                WC_NO_BEST_FIT_CHARS,
                wide.as_ptr(),
                len,
                buf.as_mut_ptr(),
                n,
                std::ptr::null(),
                &mut used_default,
            );
            if n <= 0 || used_default != 0 {
                return None;
            }
            buf.truncate(n as usize);
            Some(buf)
        }
    }

    fn wide_cstr_to_path(ptr: *const u16) -> PathBuf {
        // SAFETY: `ptr` is a NUL-terminated wide string returned by the OS.
        unsafe {
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(ptr, len)))
        }
    }

    fn known_folder(id: &GUID, flags: i32) -> Option<PathBuf> {
        let mut out: *mut u16 = std::ptr::null_mut();
        // SAFETY: valid GUID pointer, null token (current user), out pointer; the
        // returned buffer must be freed with CoTaskMemFree even on failure.
        unsafe {
            let hr = SHGetKnownFolderPath(id, flags as u32, std::ptr::null_mut(), &mut out);
            let result = (hr >= 0 && !out.is_null()).then(|| wide_cstr_to_path(out));
            if !out.is_null() {
                CoTaskMemFree(out as *const core::ffi::c_void);
            }
            result
        }
    }

    pub fn documents_dir() -> Option<PathBuf> {
        known_folder(&FOLDERID_Documents, KF_FLAG_DEFAULT)
    }

    pub fn default_documents_dir() -> Option<PathBuf> {
        known_folder(&FOLDERID_Documents, KF_FLAG_DEFAULT_PATH)
    }

    pub fn local_app_data_dir() -> Option<PathBuf> {
        known_folder(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT)
    }

    pub fn find_processes(exe_name: &str) -> Result<Vec<ProcessInfo>, u32> {
        let wanted = crate::text::fold_case(exe_name).into_owned();
        let mut out = Vec::new();
        // SAFETY: standard ToolHelp snapshot iteration; dwSize is initialised and the
        // snapshot handle is closed on every path.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return Err(windows_sys::Win32::Foundation::GetLastError());
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut entry);
            while ok != 0 {
                let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(260);
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if crate::text::fold_case(&name) == wanted {
                    out.push(ProcessInfo {
                        pid: entry.th32ProcessID,
                        image: process_image(entry.th32ProcessID),
                    });
                }
                ok = Process32NextW(snap, &mut entry);
            }
            CloseHandle(snap);
        }
        Ok(out)
    }

    pub fn process_image(pid: u32) -> Option<PathBuf> {
        // SAFETY: the handle is checked and closed; the buffer length is passed in/out.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut buf = vec![0u16; 32768];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size);
            CloseHandle(h);
            (ok != 0).then(|| PathBuf::from(OsString::from_wide(&buf[..size as usize])))
        }
    }

    pub fn process_memory() -> Option<(u64, u64, u64)> {
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: the counters struct is zeroed, its size is passed, and the pseudo
        // handle of the current process needs no closing.
        unsafe {
            let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
            c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let ok = K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
                c.cb,
            );
            (ok != 0).then_some({
                (
                    c.WorkingSetSize as u64,
                    c.PeakWorkingSetSize as u64,
                    c.PrivateUsage as u64,
                )
            })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::ProcessInfo;
    use std::path::PathBuf;

    pub fn ansi_code_page() -> u32 {
        65001
    }
    pub fn decode(_cp: u32, bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }
    pub fn encode(_cp: u32, text: &str) -> Option<Vec<u8>> {
        Some(text.as_bytes().to_vec())
    }
    pub fn documents_dir() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents"))
    }
    pub fn default_documents_dir() -> Option<PathBuf> {
        documents_dir()
    }
    pub fn local_app_data_dir() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))
    }
    pub fn find_processes(_exe_name: &str) -> Result<Vec<ProcessInfo>, u32> {
        Ok(Vec::new())
    }
    pub fn process_image(_pid: u32) -> Option<PathBuf> {
        None
    }
    pub fn process_memory() -> Option<(u64, u64, u64)> {
        None
    }
}

/// The system ANSI code page (`GetACP`), e.g. 1251 on a Russian Windows.
pub fn ansi_code_page() -> u32 {
    imp::ansi_code_page()
}

/// Decodes bytes from `code_page` (`MultiByteToWideChar`, like Qt's `fromLocal8Bit`).
pub fn decode_code_page(code_page: u32, bytes: &[u8]) -> String {
    imp::decode(code_page, bytes)
}

/// Encodes text to `code_page`. Returns `None` when a character has no exact mapping
/// (best-fit substitution is disabled, so `é` is not silently written as `e`).
pub fn encode_code_page(code_page: u32, text: &str) -> Option<Vec<u8>> {
    imp::encode(code_page, text)
}

/// `SHGetKnownFolderPath(FOLDERID_Documents)`: the configured (possibly redirected)
/// Documents folder.
pub fn documents_dir() -> Option<PathBuf> {
    imp::documents_dir()
}

/// The default (non-redirected) Documents path (`KF_FLAG_DEFAULT_PATH`).
pub fn default_documents_dir() -> Option<PathBuf> {
    imp::default_documents_dir()
}

/// `SHGetKnownFolderPath(FOLDERID_LocalAppData)`.
pub fn local_app_data_dir() -> Option<PathBuf> {
    imp::local_app_data_dir()
}

/// All running processes whose executable file name equals `exe_name`
/// (case-insensitive), with their image paths when accessible.
pub fn find_processes(exe_name: &str) -> crate::Result<Vec<ProcessInfo>> {
    imp::find_processes(exe_name).map_err(|code| crate::Error::Win32 {
        api: "CreateToolhelp32Snapshot",
        code,
    })
}

/// Full image path of the running process `pid`; `None` when it is gone or cannot be opened.
pub fn process_image(pid: u32) -> Option<PathBuf> {
    imp::process_image(pid)
}

/// Memory of the current process in bytes: (working set, peak working set, private
/// bytes). `None` if unavailable.
pub fn process_memory() -> Option<(u64, u64, u64)> {
    imp::process_memory()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn cp1251_round_trip_cyrillic() {
        let name = "Броня Даэдра.esp";
        let bytes = encode_code_page(1251, name).expect("encodable in 1251");
        assert_eq!(bytes.len(), name.chars().count(), "single-byte code page");
        assert_eq!(bytes[0], 0xC1, "Б is 0xC1 in CP1251");
        assert_eq!(decode_code_page(1251, &bytes), name);
    }

    #[test]
    fn unmappable_characters_are_rejected() {
        assert!(encode_code_page(1251, "日本.esp").is_none());
        assert!(encode_code_page(1252, "Броня.esp").is_none());
        // No best-fit: "é" does not exist in 1251 and must not become "e".
        assert!(encode_code_page(1251, "é.esp").is_none());
    }

    #[test]
    fn known_folders_resolve() {
        assert!(documents_dir().is_some());
        assert!(local_app_data_dir().is_some());
    }
}
