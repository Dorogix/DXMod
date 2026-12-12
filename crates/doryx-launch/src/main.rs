//! `doryx-launch "<cwd>" "<binary>" args…`
//!
//! Started hooked by DXMod (through `usvfsCreateProcessHooked`). Because this process is hooked,
//! its `CreateProcessW` sees the virtual tree, so it can start executables that exist only inside
//! the VFS (for example a tool in `mods\` mapped to `<game>\data\…`). Equivalent of MO2's
//! `ModOrganizer.exe launch` (`commandline.cpp:632-669`): everything after the working directory
//! is passed on untouched as the child's command line; the child's exit code is returned.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use windows_sys::Win32::Foundation::{CloseHandle, WAIT_FAILED};
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows_sys::Win32::System::Environment::GetCommandLineW;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, INFINITE, PROCESS_INFORMATION, STARTUPINFOW,
    WaitForSingleObject,
};

fn main() {
    std::process::exit(run());
}

fn is_space(c: u16) -> bool {
    c == u16::from(b' ') || c == u16::from(b'\t')
}

/// Splits the raw command line into `(cwd, rest)`.
///
/// The executable name and the working directory are single tokens (quoted or not). Paths cannot
/// contain `"`, so a quoted token simply ends at the next quote; unlike MO2's parser a trailing
/// backslash (`"D:\"`) is therefore safe. The rest is returned verbatim.
fn split_command_line(cmd: &[u16]) -> Option<(Vec<u16>, Vec<u16>)> {
    let quote = u16::from(b'"');
    let mut i = 0usize;
    let token = |i: &mut usize| -> Vec<u16> {
        if cmd.get(*i) == Some(&quote) {
            *i += 1;
            let start = *i;
            while *i < cmd.len() && cmd[*i] != quote {
                *i += 1;
            }
            let t = cmd[start..*i].to_vec();
            *i = (*i + 1).min(cmd.len());
            t
        } else {
            let start = *i;
            while *i < cmd.len() && !is_space(cmd[*i]) {
                *i += 1;
            }
            cmd[start..*i].to_vec()
        }
    };
    let skip = |i: &mut usize| {
        while *i < cmd.len() && is_space(cmd[*i]) {
            *i += 1;
        }
    };
    let _exe = token(&mut i);
    skip(&mut i);
    let cwd = token(&mut i);
    skip(&mut i);
    let rest = cmd[i..].to_vec();
    if cwd.is_empty() || rest.is_empty() {
        None
    } else {
        Some((cwd, rest))
    }
}

fn debug_message(text: &str) {
    let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: NUL-terminated buffer.
    unsafe { OutputDebugStringW(w.as_ptr()) };
}

fn run() -> i32 {
    // SAFETY: GetCommandLineW returns a process-lifetime NUL-terminated string.
    let raw = unsafe {
        let p = GetCommandLineW();
        let mut n = 0usize;
        while *p.add(n) != 0 {
            n += 1;
        }
        std::slice::from_raw_parts(p, n).to_vec()
    };
    let Some((mut cwd, mut rest)) = split_command_line(&raw) else {
        // MO2 returns 1 when the working directory or the program is missing.
        debug_message("doryx-launch: usage: doryx-launch \"<cwd>\" \"<binary>\" [args]");
        return 1;
    };
    cwd.push(0);
    rest.push(0);
    // SAFETY: zeroed POD structs with cb set.
    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = size_of::<STARTUPINFOW>() as u32;
    // SAFETY: as above.
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: writable NUL-terminated command line, NUL-terminated cwd.
    let ok = unsafe {
        CreateProcessW(
            std::ptr::null(),
            rest.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            0,
            std::ptr::null(),
            cwd.as_ptr(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        let err = std::io::Error::last_os_error();
        debug_message(&format!(
            "doryx-launch: CreateProcess failed: {}, {err}",
            String::from_utf16_lossy(&rest[..rest.len() - 1])
        ));
        return -1;
    }
    let mut code: u32 = u32::MAX;
    // SAFETY: valid handles from CreateProcessW, closed once.
    unsafe {
        if WaitForSingleObject(pi.hProcess, INFINITE) != WAIT_FAILED {
            GetExitCodeProcess(pi.hProcess, &mut code);
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    code as i32
}

#[cfg(test)]
mod tests {
    use super::split_command_line;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn split(s: &str) -> Option<(String, String)> {
        split_command_line(&w(s))
            .map(|(a, b)| (String::from_utf16_lossy(&a), String::from_utf16_lossy(&b)))
    }

    #[test]
    fn splits_like_mo2_launch() {
        assert_eq!(
            split(
                r#""D:\App\doryx-launch.exe" "D:\I\Stock Game\data\Tools" "D:\I\Stock Game\data\Tools\x.exe" -a "b c""#
            ),
            Some((
                r"D:\I\Stock Game\data\Tools".into(),
                r#""D:\I\Stock Game\data\Tools\x.exe" -a "b c""#.into()
            ))
        );
        assert_eq!(
            split(r#"doryx-launch.exe "D:\" "D:\x.exe""#),
            Some((r"D:\".into(), r#""D:\x.exe""#.into()))
        );
        assert_eq!(
            split(r#"doryx-launch.exe C:\Тест  x.exe"#),
            Some((r"C:\Тест".into(), "x.exe".into()))
        );
        assert_eq!(split(r#""doryx-launch.exe" "C:\cwd""#), None);
        assert_eq!(split("doryx-launch.exe"), None);
    }
}
