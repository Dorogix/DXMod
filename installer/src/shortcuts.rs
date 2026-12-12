//! «DXMod» shortcuts on the desktop and in «Пуск», made by PowerShell through `WScript.Shell`
//! (no window, no extra libraries). Paths travel in environment variables, the script itself as
//! `-EncodedCommand`, so no quoting of user paths is ever needed.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

use crate::paths;

/// File name of both shortcuts.
pub const SHORTCUT_NAME: &str = "DXMod.lnk";

/// Description shown in the shortcut's tooltip.
const DESCRIPTION: &str = "DXMod — менеджер модов Skyrim";

const SCRIPT: &str = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
try {
  $shell = New-Object -ComObject WScript.Shell
  foreach ($p in ($env:DXSETUP_LINKS -split "`n")) {
    if ($p) {
      $l = $shell.CreateShortcut($p)
      $l.TargetPath = $env:DXSETUP_TARGET
      $l.WorkingDirectory = $env:DXSETUP_WORKDIR
      $l.IconLocation = $env:DXSETUP_TARGET + ',0'
      $l.Description = $env:DXSETUP_DESC
      $l.Save()
    }
  }
} catch {
  [Console]::Out.Write($_.Exception.Message)
  exit 1
}
"#;

/// Standard base64 (PowerShell's `-EncodedCommand` wants UTF-16LE in base64).
fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `powershell.exe` of this Windows (not whatever is first on PATH).
fn powershell() -> PathBuf {
    let windows = crate::system::system_dirs().0.into_iter().next().unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let ps = windows.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    if ps.is_file() { ps } else { PathBuf::from("powershell.exe") }
}

/// Creates (or overwrites) the shortcuts `links` to `target`, started in `workdir`.
pub fn create(links: &[PathBuf], target: &Path, workdir: &Path) -> Result<(), String> {
    if links.is_empty() {
        return Ok(());
    }
    for l in links {
        if let Some(parent) = l.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("папка «{}»: {e}", parent.display()))?;
        }
    }
    let list = links.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n");
    let utf16: Vec<u8> = SCRIPT.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let out = Command::new(powershell())
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden"])
        .arg("-EncodedCommand")
        .arg(base64(&utf16))
        .env("DXSETUP_LINKS", list)
        .env("DXSETUP_TARGET", target)
        .env("DXSETUP_WORKDIR", workdir)
        .env("DXSETUP_DESC", DESCRIPTION)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(crate::system::CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("PowerShell не запустился ({e})"))?;
    let missing: Vec<&PathBuf> = links.iter().filter(|l| !l.is_file()).collect();
    if out.status.success() && missing.is_empty() {
        return Ok(());
    }
    let mut why = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if why.is_empty() {
        why = String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("").trim().to_string();
    }
    if why.is_empty() {
        why = format!("PowerShell завершился с кодом {:?}", out.status.code());
    }
    Err(why)
}

/// SHA-256 of a file in hex.
pub fn sha256_hex(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect())
}

/// The `.lnk` at `path` is one of ours: byte-identical to what the setup wrote (`sha256`), or it
/// names the program folder `dir` (the working folder is stored as UTF-16 inside the link).
pub fn is_ours(path: &Path, dir: &Path, sha256: Option<&str>) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    if let Some(h) = sha256
        && Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>() == h
    {
        return true;
    }
    let needle = paths::fold(dir.to_string_lossy().trim_end_matches('\\'));
    if needle.is_empty() {
        return false;
    }
    (0..2).any(|shift| {
        let units: Vec<u16> = bytes[shift..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        let text = paths::fold(&String::from_utf16_lossy(&units));
        // The folder as a whole name: `D:\P\DXMod` must not match `D:\P\DXMod2`.
        text.match_indices(&needle)
            .any(|(at, _)| matches!(text[at + needle.len()..].chars().next(), None | Some('\\') | Some('\0')))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_reference() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe, 0x00, 0x01]), "//4AAQ==");
    }
}
