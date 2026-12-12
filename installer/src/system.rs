//! Windows calls the installer needs: drives and free space, known folders, processes running
//! from a folder, WebView2 presence, a plain message box, detached helper processes.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Programs, FOLDERID_Windows,
    KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONWARNING, MB_SETFOREGROUND, MB_YESNO, MessageBoxW, SW_SHOWNORMAL,
};
use windows_sys::core::GUID;

use crate::paths;

/// `CREATE_NO_WINDOW`: console helpers (PowerShell) without a flashing window.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`: a child that outlives the setup.
pub const DETACHED: u32 = 0x0000_0008 | 0x0000_0200;

/// NUL-terminated UTF-16.
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// What kind of drive a letter is (`GetDriveTypeW`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Missing,
    Removable,
    Fixed,
    Network,
    Optical,
    RamDisk,
    Unknown,
}

/// The kind of drive `X:`.
pub fn drive_kind(letter: char) -> DriveKind {
    let root = wide(format!("{}:\\", letter.to_ascii_uppercase()));
    // SAFETY: a valid NUL-terminated path.
    match unsafe { GetDriveTypeW(root.as_ptr()) } {
        1 => DriveKind::Missing,
        2 => DriveKind::Removable,
        3 => DriveKind::Fixed,
        4 => DriveKind::Network,
        5 => DriveKind::Optical,
        6 => DriveKind::RamDisk,
        _ => DriveKind::Unknown,
    }
}

/// Free bytes available to this user on the volume of the existing folder `dir`.
pub fn free_bytes(dir: &Path) -> Option<u64> {
    let mut avail = 0u64;
    let mut total = 0u64;
    let mut free = 0u64;
    let w = wide(dir);
    // SAFETY: valid path and out pointers.
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) };
    (ok != 0).then_some(avail)
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut out: *mut u16 = std::ptr::null_mut();
    // SAFETY: valid GUID, the current user's token (null), out pointer; the buffer is freed with
    // CoTaskMemFree on every path.
    unsafe {
        let hr = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT as u32, std::ptr::null_mut(), &mut out);
        let result = (hr >= 0 && !out.is_null()).then(|| {
            let mut len = 0usize;
            while *out.add(len) != 0 {
                len += 1;
            }
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(out, len)))
        });
        if !out.is_null() {
            CoTaskMemFree(out as *const core::ffi::c_void);
        }
        result
    }
}

/// The user's desktop folder.
pub fn desktop_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Desktop)
}

/// The user's «Пуск» programs folder (`%APPDATA%\Microsoft\Windows\Start Menu\Programs`).
pub fn programs_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Programs)
}

/// Folders a per-user installer must never use: Windows and the Program Files folders (writing
/// there needs administrator rights). Includes every `Program Files*` folder of the system drive.
pub fn system_dirs() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let windows = known_folder(&FOLDERID_Windows)
        .or_else(|| std::env::var_os("SystemRoot").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let mut admin: Vec<PathBuf> = [&FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86]
        .into_iter()
        .filter_map(known_folder)
        .collect();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(v) = std::env::var_os(var) {
            admin.push(PathBuf::from(v));
        }
    }
    (vec![windows], admin)
}

/// The system drive letter (`C`).
pub fn system_drive() -> char {
    system_dirs().0[0]
        .to_string_lossy()
        .chars()
        .next()
        .filter(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or('C')
}

/// Processes (pid, image) named one of `exe_names` whose image lies inside `dir`, except this one.
pub fn running_from(dir: &Path, exe_names: &[String]) -> Vec<(u32, PathBuf)> {
    let me = std::process::id();
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for name in exe_names {
        let folded = paths::fold(name);
        if seen.contains(&folded) {
            continue;
        }
        seen.push(folded);
        let Ok(found) = doryx_core::platform::find_processes(name) else {
            continue;
        };
        for p in found {
            if p.pid == me {
                continue;
            }
            if let Some(image) = p.image.or_else(|| doryx_core::platform::process_image(p.pid))
                && paths::is_same_or_inside(&image, dir)
            {
                out.push((p.pid, image));
            }
        }
    }
    out
}

/// The WebView2 runtime version (`pv` of the EdgeUpdate client key, per machine or per user), or
/// a fixed-version runtime folder given by `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER`.
pub fn webview2_version() -> Option<String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY};
    const CLIENT: &str = r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    if let Some(dir) = std::env::var_os("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER")
        && Path::new(&dir).join("msedgewebview2.exe").is_file()
    {
        return Some("fixed".into());
    }
    let good = |v: String| (!v.trim().is_empty() && v.trim() != "0.0.0.0").then_some(v);
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(CLIENT, KEY_READ | KEY_WOW64_32KEY)
        .and_then(|k| k.get_value::<String, _>("pv"))
        .ok()
        .and_then(good);
    machine.or_else(|| {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(CLIENT)
            .and_then(|k| k.get_value::<String, _>("pv"))
            .ok()
            .and_then(good)
    })
}

/// The official page of the WebView2 runtime.
pub const WEBVIEW2_PAGE: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";

/// The text of the «no WebView2» message.
pub fn no_webview2_text() -> String {
    format!(
        "Для окна установщика DXMod нужен компонент Microsoft Edge WebView2 Runtime, \
         а на этом компьютере его нет.\n\n\
         Его можно бесплатно скачать на официальной странице Microsoft:\n{WEBVIEW2_PAGE}\n\n\
         Установите «Evergreen Bootstrapper» и запустите DXMod-Setup.exe снова.\n\n\
         Открыть страницу сейчас?"
    )
}

/// Shows the «no WebView2» message; opens the page when the user agrees.
pub fn tell_no_webview2() {
    let text = wide(no_webview2_text());
    let title = wide("Установка DXMod");
    // SAFETY: valid NUL-terminated strings, no owner window.
    let answer = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_SETFOREGROUND,
        )
    };
    if answer == IDYES {
        let verb = wide("open");
        let url = wide(WEBVIEW2_PAGE);
        // SAFETY: valid strings; the result is only an error code.
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                url.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

/// A plain error box (when the window itself cannot start).
pub fn error_box(text: &str) {
    let text = wide(text);
    let title = wide("Установка DXMod");
    // SAFETY: valid NUL-terminated strings, no owner window.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            windows_sys::Win32::UI::WindowsAndMessaging::MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        );
    }
}

/// Starts `exe` in `cwd` detached from the setup (it keeps running after the setup exits).
pub fn spawn_detached(exe: &Path, cwd: &Path) -> std::io::Result<u32> {
    Command::new(exe)
        .current_dir(cwd)
        .creation_flags(DETACHED)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|c| c.id())
}

/// Opens `dir` in Explorer.
pub fn open_in_explorer(dir: &Path) -> std::io::Result<()> {
    Command::new("explorer.exe").arg(dir).spawn().map(|_| ())
}
