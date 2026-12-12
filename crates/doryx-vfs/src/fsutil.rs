//! File-system helpers for Root deploy: identity, volumes, moves, hashing, walking.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::ERROR_NOT_SAME_DEVICE;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES,
    GetFileInformationByHandle, GetVolumePathNameW,
};

use crate::exclusions::{Exclusions, hidden_name};
use crate::wide::{from_wide_buf, wide_path};

/// `(volume serial, file index)`; equal for two hard links of one file.
pub(crate) fn file_id(p: &Path) -> io::Result<(u32, u64)> {
    use std::os::windows::io::AsRawHandle;
    let f = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(7)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(p)?;
    // SAFETY: zeroed POD out-struct.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: valid handle owned by `f`.
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        info.dwVolumeSerialNumber,
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

/// Python `Path.samefile`.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    matches!((file_id(a), file_id(b)), (Ok(x), Ok(y)) if x == y)
}

/// Mount point of the volume holding `p` (`GetVolumePathNameW`), lower-cased.
pub(crate) fn volume_of(p: &Path) -> Option<String> {
    let w = wide_path(p).ok()?;
    let mut buf = vec![0u16; 1024];
    // SAFETY: buffer length passed in characters.
    if unsafe { GetVolumePathNameW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } == 0 {
        return None;
    }
    Some(from_wide_buf(&buf).to_string_lossy().to_lowercase())
}

pub(crate) fn is_cross_device(e: &io::Error) -> bool {
    e.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE as i32)
        || e.kind() == io::ErrorKind::CrossesDevices
}

/// Creates the missing parents of `p` and returns those created (outermost first).
pub(crate) fn create_parents(p: &Path) -> io::Result<Vec<PathBuf>> {
    let mut missing = Vec::new();
    let mut cur = p.parent();
    while let Some(d) = cur {
        if d.as_os_str().is_empty() || d.exists() {
            break;
        }
        missing.push(d.to_path_buf());
        cur = d.parent();
    }
    missing.reverse();
    for d in &missing {
        fs::create_dir(d).or_else(|e| if d.is_dir() { Ok(()) } else { Err(e) })?;
    }
    Ok(missing)
}

/// Moves a file, falling back to copy + delete across volumes. Keeps timestamps.
pub(crate) fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    create_parents(to)?;
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if is_cross_device(&e) => {
            fs::copy(from, to)?;
            remove_file_force(from)
        }
        Err(e) => Err(e),
    }
}

/// Copies `from` over `to`, creating parents, without ever writing into the existing file of
/// `to`: the bytes go to a temporary file next to `to` (flushed), which is then renamed over it.
/// So a write never goes «through» a hard link into the file's other names (a Root file that
/// another tool or «Склад без дублей» linked elsewhere keeps its content there). A read-only
/// `to` is replaced as well; its other names keep their attribute. Same as
/// `doryx_dedup::fsops::copy_replace`.
pub(crate) fn copy_over(from: &Path, to: &Path) -> io::Result<()> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    create_parents(to)?;
    let mut name = to.file_name().map(OsString::from).unwrap_or_default();
    name.push(format!(".dxmod-copy{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let tmp = to.with_file_name(name);
    let _ = remove_file_force(&tmp);
    let r = (|| -> io::Result<()> {
        fs::copy(from, &tmp)?;
        let m = fs::metadata(&tmp)?;
        let ro = m.permissions().readonly();
        if ro {
            let mut p = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            fs::set_permissions(&tmp, p)?;
        }
        fs::OpenOptions::new().write(true).open(&tmp)?.sync_all()?;
        if ro {
            let mut p = fs::metadata(&tmp)?.permissions();
            p.set_readonly(true);
            fs::set_permissions(&tmp, p)?;
        }
        rename_over(&tmp, to)
    })();
    if r.is_err() {
        let _ = remove_file_force(&tmp);
    }
    r
}

/// `\\?\` form of an absolute path (long paths work in the raw Win32 calls).
fn verbatim(p: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let abs = std::path::absolute(p)?;
    let s: Vec<u16> = abs.as_os_str().encode_wide().collect();
    let bs = u16::from(b'\\');
    let mut out: Vec<u16> = if s.starts_with(&[bs, bs, u16::from(b'?'), bs]) {
        s
    } else if s.starts_with(&[bs, bs]) {
        let mut v: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
        v.extend_from_slice(&s[2..]);
        v
    } else {
        let mut v: Vec<u16> = r"\\?\".encode_utf16().collect();
        v.extend_from_slice(&s);
        v
    };
    if out.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "path with a NUL"));
    }
    out.push(0);
    Ok(out)
}

/// Renames `from` over `to` (POSIX semantics, a read-only `to` replaced without touching the
/// attribute of its other names); `MoveFileExW` where `FileRenameInfoEx` is missing.
pub(crate) fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_RENAME_INFO, FileRenameInfoEx, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        MoveFileExW, SetFileInformationByHandle,
    };
    // FILE_RENAME_FLAG_REPLACE_IF_EXISTS | POSIX_SEMANTICS | IGNORE_READONLY_ATTRIBUTE.
    const FLAGS: u32 = 0x1 | 0x2 | 0x40;
    let target = verbatim(to)?;
    let f = fs::OpenOptions::new()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES)
        .share_mode(7)
        .open(from)?;
    let name_bytes = (target.len() - 1) * 2;
    let head = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let total = head + name_bytes + 2;
    let mut buf = vec![0u64; total.div_ceil(8)];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: `buf` holds `total` bytes aligned for FILE_RENAME_INFO; the name and its NUL are
    // copied right behind the fixed part.
    let ok = unsafe {
        (*info).Anonymous.Flags = FLAGS;
        (*info).RootDirectory = std::ptr::null_mut();
        (*info).FileNameLength = name_bytes as u32;
        let dst = buf.as_mut_ptr().cast::<u8>().add(head).cast::<u16>();
        std::ptr::copy_nonoverlapping(target.as_ptr(), dst, target.len());
        SetFileInformationByHandle(f.as_raw_handle(), FileRenameInfoEx, buf.as_ptr().cast(), total as u32)
    };
    if ok != 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    // ERROR_INVALID_PARAMETER / ERROR_NOT_SUPPORTED: an older Windows.
    if !matches!(e.raw_os_error(), Some(87) | Some(50)) {
        return Err(e);
    }
    drop(f);
    let src = verbatim(from)?;
    // SAFETY: NUL-terminated wide strings.
    if unsafe { MoveFileExW(src.as_ptr(), target.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Deletes a file, clearing the read-only attribute if needed. For a hard link the attribute
/// is shared with the other links, so it is put back on `restore_readonly_on` afterwards.
pub(crate) fn remove_file_force(p: &Path) -> io::Result<()> {
    remove_link(p, None)
}

pub(crate) fn remove_link(p: &Path, restore_readonly_on: Option<&Path>) -> io::Result<()> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let m = fs::metadata(p)?;
            if !m.permissions().readonly() {
                return Err(e);
            }
            let mut perm = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            fs::set_permissions(p, perm.clone())?;
            fs::remove_file(p)?;
            if let Some(other) = restore_readonly_on
                && other.exists()
            {
                perm.set_readonly(true);
                fs::set_permissions(other, perm)?;
            }
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// FNV-1a 64 of the file contents (change detection only).
pub(crate) fn hash_file(p: &Path) -> io::Result<u64> {
    let mut f = File::open(p)?;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(h);
        }
        for &b in &buf[..n] {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// Size and last-write time (FILETIME, 100 ns) of a file.
pub(crate) fn size_mtime(p: &Path) -> io::Result<(u64, u64)> {
    let m = fs::metadata(p)?;
    Ok((m.len(), m.last_write_time()))
}

/// DXMod's own temporary name next to a file (`<name>.dxmod-copy<pid>-<n>`,
/// `<name>.dxmod-write<pid>-<n>`) that a power cut left between the copy and its rename: never
/// deployed or synced, and removed when an instance is opened.
pub fn is_dxmod_temp(name: &std::ffi::OsStr) -> bool {
    let n = name.to_string_lossy();
    [".dxmod-copy", ".dxmod-write"].iter().any(|tag| {
        n.rfind(tag).is_some_and(|i| {
            let rest = &n[i + tag.len()..];
            rest.split_once('-').is_some_and(|(a, b)| {
                !a.is_empty() && !b.is_empty() && a.bytes().all(|c| c.is_ascii_digit()) && b.bytes().all(|c| c.is_ascii_digit())
            })
        })
    })
}

/// A file or folder found by [`walk`], relative to the walk root.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub rel: PathBuf,
    pub is_dir: bool,
}

/// Recursively lists files and folders below `root` like Root Builder's `files()` (Python
/// `glob('**/*')`): names starting with `.` are skipped, excluded folders are not entered,
/// excluded files are dropped. Folder symlinks/junctions are listed but not followed.
pub(crate) fn walk(root: &Path, ex: &Exclusions) -> io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    if !root.is_dir() {
        return Ok(out);
    }
    let mut stack = vec![PathBuf::new()];
    while let Some(rel_dir) = stack.pop() {
        let mut items: Vec<(OsString, fs::FileType)> = Vec::new();
        for e in fs::read_dir(root.join(&rel_dir))? {
            let e = e?;
            items.push((e.file_name(), e.file_type()?));
        }
        items.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, ft) in items {
            if hidden_name(&name) || (!ft.is_dir() && is_dxmod_temp(&name)) {
                continue;
            }
            let rel = rel_dir.join(&name);
            if ft.is_dir() {
                if ex.dir_excluded(&rel) {
                    continue;
                }
                out.push(Entry {
                    rel: rel.clone(),
                    is_dir: true,
                });
                stack.push(rel);
            } else if ft.is_file() || ft.is_symlink() {
                if ft.is_symlink() && root.join(&rel).is_dir() {
                    continue;
                }
                if !ex.file_excluded(&rel) {
                    out.push(Entry { rel, is_dir: false });
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder for hard links: `DXMOD_DEDUP_LAB` (NTFS on the build volume) or the temp folder.
    fn lab(name: &str) -> PathBuf {
        let base = std::env::var_os("DXMOD_DEDUP_LAB").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let p = base.join(format!("vfs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn dxmod_temp_names() {
        use std::ffi::OsStr;
        assert!(is_dxmod_temp(OsStr::new("enbseries.ini.dxmod-copy1234-0")));
        assert!(is_dxmod_temp(OsStr::new("a.dds.dxmod-write77-12")));
        assert!(!is_dxmod_temp(OsStr::new("a.dds.dxmod-copy")));
        assert!(!is_dxmod_temp(OsStr::new("a.dxmod-copy12-x")));
        assert!(!is_dxmod_temp(OsStr::new("enbseries.ini")));
    }

    #[test]
    fn copy_over_replaces_the_name_and_never_writes_through_a_hard_link() {
        let d = lab("copy-over");
        let source = d.join(r"mods\ENB\Root\enbseries.ini");
        let backup = d.join(r"backups\enbseries.ini");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::create_dir_all(backup.parent().unwrap()).unwrap();
        fs::write(&source, "original").unwrap();
        fs::hard_link(&source, &backup).unwrap();
        let changed = d.join(r"Stock Game\enbseries.ini");
        fs::create_dir_all(changed.parent().unwrap()).unwrap();
        fs::write(&changed, "changed by the game").unwrap();
        copy_over(&changed, &source).unwrap();
        assert_eq!(fs::read_to_string(&source).unwrap(), "changed by the game");
        assert_eq!(fs::read_to_string(&backup).unwrap(), "original", "the other name keeps its file");
        assert!(!same_file(&source, &backup));
        // A read-only target is replaced; its other name keeps the flag.
        let ro = d.join(r"mods\ENB\Root\ro.ini");
        let other = d.join(r"backups\ro.ini");
        fs::write(&ro, "old").unwrap();
        fs::hard_link(&ro, &other).unwrap();
        let mut p = fs::metadata(&ro).unwrap().permissions();
        p.set_readonly(true);
        fs::set_permissions(&ro, p).unwrap();
        copy_over(&changed, &ro).unwrap();
        assert_eq!(fs::read_to_string(&ro).unwrap(), "changed by the game");
        assert!(fs::metadata(&other).unwrap().permissions().readonly());
        assert_eq!(fs::read_to_string(&other).unwrap(), "old");
        let leftovers: Vec<_> = fs::read_dir(source.parent().unwrap()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("dxmod-copy")).collect();
        assert!(leftovers.is_empty());
        let mut p = fs::metadata(&other).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        fs::set_permissions(&other, p).unwrap();
        let _ = fs::remove_dir_all(&d);
    }
}
