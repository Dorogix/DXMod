//! Win32 file operations of the store: identity and stamps by handle (never from a directory
//! listing, which is stale for the other names of a linked file), holding a file against
//! writers, hard links, atomic renames that may replace a read-only name, times, attributes,
//! security descriptors, volumes and free space.
//!
//! [`copy_replace`] is also what DXMod uses for its own copies into mod folders: a temporary
//! file next to the target renamed over it, so a write never goes «through» a hard link into
//! the other names of the old file.

use std::ffi::{OsStr, OsString, c_void};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, FILETIME, GENERIC_READ, HANDLE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::{
    DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetFileSecurityW,
    OWNER_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateHardLinkW, DELETE, FILE_ATTRIBUTE_ARCHIVE,
    FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_ENCRYPTED, FILE_ATTRIBUTE_INTEGRITY_STREAM,
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_FLAG_SEQUENTIAL_SCAN, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, FindClose,
    FindFirstFileW, FileIdInfo, FileRenameInfoEx, GetDiskFreeSpaceExW,
    GetFileInformationByHandle, GetFileInformationByHandleEx, GetVolumeInformationW,
    GetVolumePathNameW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    SetFileAttributesW, SetFileInformationByHandle, SetFileTime, WIN32_FIND_DATAW,
};

/// Every sharing flag: a reader that never blocks anyone.
pub const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
/// Readers and renames may come in, writers may not (a file held during a byte compare).
pub const SHARE_NO_WRITE: u32 = FILE_SHARE_READ | FILE_SHARE_DELETE;

/// `FILE_RENAME_FLAG_*` (ntifs.h; not in windows-sys).
const RENAME_REPLACE_IF_EXISTS: u32 = 0x1;
const RENAME_POSIX_SEMANTICS: u32 = 0x2;
const RENAME_IGNORE_READONLY_ATTRIBUTE: u32 = 0x40;
/// `ERROR_TOO_MANY_LINKS`.
pub const ERROR_TOO_MANY_LINKS: i32 = 1142;
/// `ERROR_NOT_SAME_DEVICE`.
pub const ERROR_NOT_SAME_DEVICE: i32 = 17;
/// `ERROR_SHARING_VIOLATION` / `ERROR_LOCK_VIOLATION`.
pub const ERROR_SHARING_VIOLATION: i32 = 32;
pub const ERROR_LOCK_VIOLATION: i32 = 33;

/// Attributes that keep a file out of the store: the data is not a plain stream that two names
/// can share safely (compressed, encrypted, sparse, a reparse point, cloud placeholders).
pub const ATTR_NEVER: u32 = FILE_ATTRIBUTE_COMPRESSED
    | FILE_ATTRIBUTE_ENCRYPTED
    | FILE_ATTRIBUTE_SPARSE_FILE
    | FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
    | FILE_ATTRIBUTE_INTEGRITY_STREAM;
/// Attribute bits ignored when the copies of a group are compared: the archive bit is a backup
/// marker (it becomes shared; split puts every original back).
pub const ATTR_IGNORED: u32 = FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_NORMAL;
pub const ATTR_READONLY: u32 = FILE_ATTRIBUTE_READONLY;

/// The identity of a file: two names with the same id are one file (hard links).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub struct FileId {
    /// Volume serial number (`FILE_ID_INFO`).
    pub vol: u64,
    /// 128-bit file id, high and low half.
    pub hi: u64,
    pub lo: u64,
}

impl FileId {
    pub fn hex(&self) -> String {
        format!("{:016x}:{:016x}{:016x}", self.vol, self.hi, self.lo)
    }
}

/// Stamps of a file read by handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FileStat {
    pub size: u64,
    /// Last write, creation and last access time (FILETIME, 100 ns since 1601).
    pub mtime: u64,
    pub ctime: u64,
    pub atime: u64,
    pub attrs: u32,
    pub nlink: u32,
    pub id: FileId,
}

fn ft(t: &FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

fn to_ft(t: u64) -> FILETIME {
    FILETIME {
        dwLowDateTime: t as u32,
        dwHighDateTime: (t >> 32) as u32,
    }
}

fn last_err() -> io::Error {
    io::Error::last_os_error()
}

/// `\\?\` form of an absolute path for the raw Win32 calls (std adds it by itself).
pub fn verbatim(p: &Path) -> io::Result<Vec<u16>> {
    let abs = std::path::absolute(p)?;
    let s: Vec<u16> = abs.as_os_str().encode_wide().collect();
    let pre: Vec<u16> = "\\\\?\\".encode_utf16().collect();
    let mut out: Vec<u16> = if s.starts_with(&pre) {
        s
    } else if s.starts_with(&[u16::from(b'\\'), u16::from(b'\\')]) {
        // \\server\share → \\?\UNC\server\share
        let mut v: Vec<u16> = "\\\\?\\UNC\\".encode_utf16().collect();
        v.extend_from_slice(&s[2..]);
        v
    } else {
        let mut v = pre;
        v.extend_from_slice(&s);
        v
    };
    if out.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "path with a NUL"));
    }
    out.push(0);
    Ok(out)
}

/// Stamps of a file by name, through a handle (no data access, no sharing conflicts; a
/// reparse point is not followed).
pub fn stat(p: &Path) -> io::Result<FileStat> {
    let f = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(p)?;
    stat_handle(&f)
}

/// Stamps of an open file.
pub fn stat_handle(f: &File) -> io::Result<FileStat> {
    let h = f.as_raw_handle() as HANDLE;
    // SAFETY: zeroed POD out-structs; `h` is a valid handle owned by `f`.
    unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(h, &mut info) == 0 {
            return Err(last_err());
        }
        let mut idi: FILE_ID_INFO = std::mem::zeroed();
        let id = if GetFileInformationByHandleEx(
            h,
            FileIdInfo,
            (&mut idi as *mut FILE_ID_INFO).cast::<c_void>(),
            size_of::<FILE_ID_INFO>() as u32,
        ) != 0
        {
            let b = idi.FileId.Identifier;
            FileId {
                vol: idi.VolumeSerialNumber,
                hi: u64::from_le_bytes(b[8..16].try_into().unwrap_or_default()),
                lo: u64::from_le_bytes(b[0..8].try_into().unwrap_or_default()),
            }
        } else {
            FileId {
                vol: u64::from(info.dwVolumeSerialNumber),
                hi: 0,
                lo: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
            }
        };
        Ok(FileStat {
            size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
            mtime: ft(&info.ftLastWriteTime),
            ctime: ft(&info.ftCreationTime),
            atime: ft(&info.ftLastAccessTime),
            attrs: info.dwFileAttributes,
            nlink: info.nNumberOfLinks,
            id,
        })
    }
}

/// Opens a file for reading while denying writers (readers, renames and deletes may come in):
/// what is compared cannot change while the handle is open.
pub fn open_hold(p: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(GENERIC_READ)
        .share_mode(SHARE_NO_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN)
        .open(p)
}

/// Opens a file for reading without blocking anyone (scans); on a background thread with the
/// low I/O priority hint.
pub fn open_read(p: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .access_mode(GENERIC_READ)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN)
        .open(p)?;
    if LOW_IO.with(|c| c.get()) {
        hint_low_io(&f);
    }
    Ok(f)
}

/// A sharing violation: another program has the file open in a way that excludes us.
pub fn is_in_use(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(ERROR_SHARING_VIOLATION) | Some(ERROR_LOCK_VIOLATION))
}

pub fn is_not_found(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound || matches!(e.raw_os_error(), Some(2) | Some(3))
}

/// `CreateHardLinkW(new, existing)`.
pub fn create_hard_link(new: &Path, existing: &Path) -> io::Result<()> {
    let n = verbatim(new)?;
    let e = verbatim(existing)?;
    // SAFETY: NUL-terminated wide strings.
    if unsafe { CreateHardLinkW(n.as_ptr(), e.as_ptr(), std::ptr::null()) } == 0 {
        return Err(last_err());
    }
    Ok(())
}

/// Renames `from` over `to` atomically (`to` may exist; it may be open by others with
/// share-delete, and with `ignore_readonly` it may be read-only). POSIX semantics: the old file
/// of `to` loses that name at once; its other names and open handles are not affected. Falls
/// back to `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)` on systems without
/// `FileRenameInfoEx` (then a read-only `to` fails).
pub fn rename_replace(from: &Path, to: &Path, ignore_readonly: bool) -> io::Result<()> {
    let target = verbatim(to)?;
    let f = OpenOptions::new()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(from)?;
    let name_bytes = (target.len() - 1) * 2;
    let head = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let total = head + name_bytes + 2;
    // u64 storage keeps the struct aligned.
    let mut buf = vec![0u64; total.div_ceil(8)];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    let mut flags = RENAME_REPLACE_IF_EXISTS | RENAME_POSIX_SEMANTICS;
    if ignore_readonly {
        flags |= RENAME_IGNORE_READONLY_ATTRIBUTE;
    }
    // SAFETY: `buf` holds `total` bytes, aligned for FILE_RENAME_INFO; the name (with its NUL)
    // is copied right behind the fixed part.
    let ok = unsafe {
        (*info).Anonymous.Flags = flags;
        (*info).RootDirectory = std::ptr::null_mut();
        (*info).FileNameLength = name_bytes as u32;
        let dst = buf.as_mut_ptr().cast::<u8>().add(head).cast::<u16>();
        std::ptr::copy_nonoverlapping(target.as_ptr(), dst, target.len());
        SetFileInformationByHandle(
            f.as_raw_handle() as HANDLE,
            FileRenameInfoEx,
            buf.as_ptr().cast::<c_void>(),
            total as u32,
        )
    };
    if ok != 0 {
        return Ok(());
    }
    let e = last_err();
    let unsupported = matches!(
        e.raw_os_error(),
        Some(c) if c == ERROR_INVALID_PARAMETER as i32 || c == ERROR_NOT_SUPPORTED as i32
    );
    if !unsupported {
        return Err(e);
    }
    drop(f);
    let src = verbatim(from)?;
    // SAFETY: NUL-terminated wide strings.
    if unsafe {
        MoveFileExW(
            src.as_ptr(),
            target.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(last_err());
    }
    Ok(())
}

/// Sets the attributes of a file (shared by all its names).
pub fn set_attributes(p: &Path, attrs: u32) -> io::Result<()> {
    let w = verbatim(p)?;
    let a = if attrs == 0 { FILE_ATTRIBUTE_NORMAL } else { attrs };
    // SAFETY: NUL-terminated wide string.
    if unsafe { SetFileAttributesW(w.as_ptr(), a) } == 0 {
        return Err(last_err());
    }
    Ok(())
}

/// Sets creation, last access and last write time (`None` keeps one); works on read-only files.
pub fn set_times(p: &Path, ctime: Option<u64>, atime: Option<u64>, mtime: Option<u64>) -> io::Result<()> {
    let f = OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES | FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(p)?;
    set_times_handle(&f, ctime, atime, mtime)
}

pub fn set_times_handle(f: &File, ctime: Option<u64>, atime: Option<u64>, mtime: Option<u64>) -> io::Result<()> {
    let (c, a, m) = (ctime.map(to_ft), atime.map(to_ft), mtime.map(to_ft));
    let ptr = |t: &Option<FILETIME>| t.as_ref().map_or(std::ptr::null(), |x| x as *const FILETIME);
    // SAFETY: valid handle; pointers to live FILETIMEs or null.
    if unsafe { SetFileTime(f.as_raw_handle() as HANDLE, ptr(&c), ptr(&a), ptr(&m)) } == 0 {
        return Err(last_err());
    }
    Ok(())
}

/// Owner, group and DACL of a file (self-relative bytes): two names of one file share them, so
/// copies are linked only when these are equal.
pub fn security_descriptor(p: &Path) -> io::Result<Vec<u8>> {
    let w = verbatim(p)?;
    let what = OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut need = 0u32;
    // SAFETY: size query with a null buffer.
    unsafe { GetFileSecurityW(w.as_ptr(), what, std::ptr::null_mut(), 0, &mut need) };
    if need == 0 {
        return Err(last_err());
    }
    let mut buf = vec![0u8; need as usize];
    // SAFETY: buffer of `need` bytes.
    if unsafe { GetFileSecurityW(w.as_ptr(), what, buf.as_mut_ptr().cast(), need, &mut need) } == 0 {
        return Err(last_err());
    }
    buf.truncate(need as usize);
    Ok(buf)
}

/// Mount point of the volume that holds `p` (`D:\`).
pub fn volume_root(p: &Path) -> Option<String> {
    let w = verbatim(p).ok()?;
    let mut buf = vec![0u16; 1024];
    // SAFETY: buffer length in characters.
    if unsafe { GetVolumePathNameW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } == 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = OsString::from_wide(&buf[..end]).to_string_lossy().into_owned();
    Some(s.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(s))
}

/// File system name of the volume of `p` (`NTFS`, `ReFS`, `exFAT`…).
pub fn file_system(p: &Path) -> io::Result<String> {
    let root = volume_root(p).ok_or_else(last_err)?;
    let w: Vec<u16> = OsStr::new(&root).encode_wide().chain(Some(0)).collect();
    let mut name = vec![0u16; 64];
    // SAFETY: buffers with their lengths; nulls for the rest.
    let ok = unsafe {
        GetVolumeInformationW(
            w.as_ptr(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if ok == 0 {
        return Err(last_err());
    }
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    Ok(String::from_utf16_lossy(&name[..end]))
}

/// Bytes free for the caller on the volume of `p`.
pub fn free_space(p: &Path) -> io::Result<u64> {
    let w = verbatim(p)?;
    let mut free = 0u64;
    // SAFETY: out pointer to a u64; the others null.
    if unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
        return Err(last_err());
    }
    Ok(free)
}

/// What the directory entry of `p` says (size, last write time): fresh only for the name a
/// change was made through (NTFS updates the other names' entries lazily).
pub fn dir_entry(p: &Path) -> io::Result<(u64, u64, OsString)> {
    let w = verbatim(p)?;
    // SAFETY: zeroed POD out-struct; the find handle is closed below.
    unsafe {
        let mut d: WIN32_FIND_DATAW = std::mem::zeroed();
        let h = FindFirstFileW(w.as_ptr(), &mut d);
        if h == INVALID_HANDLE_VALUE {
            return Err(last_err());
        }
        FindClose(h);
        let end = d.cFileName.iter().position(|&c| c == 0).unwrap_or(d.cFileName.len());
        Ok((
            (u64::from(d.nFileSizeHigh) << 32) | u64::from(d.nFileSizeLow),
            ft(&d.ftLastWriteTime),
            OsString::from_wide(&d.cFileName[..end]),
        ))
    }
}

thread_local! {
    /// Reads of this thread carry the low I/O priority hint (see [`low_priority_thread`]).
    static LOW_IO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The calling thread works in the background: CPU priority below normal, and every file it
/// opens through [`open_read`] gets the «low» I/O priority hint. (`THREAD_MODE_BACKGROUND_BEGIN`
/// was measured too: its «very low» I/O priority halved the scan's speed on TrueAE.)
pub fn low_priority_thread() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    // SAFETY: pseudo handle of the current thread.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    LOW_IO.with(|c| c.set(true));
}

fn hint_low_io(f: &File) {
    use windows_sys::Win32::Storage::FileSystem::{FILE_IO_PRIORITY_HINT_INFO, FileIoPriorityHintInfo, IoPriorityHintLow};
    let info = FILE_IO_PRIORITY_HINT_INFO { PriorityHint: IoPriorityHintLow };
    // SAFETY: valid handle and struct; a failure only leaves the normal priority.
    unsafe {
        SetFileInformationByHandle(
            f.as_raw_handle() as HANDLE,
            FileIoPriorityHintInfo,
            (&info as *const FILE_IO_PRIORITY_HINT_INFO).cast::<c_void>(),
            size_of::<FILE_IO_PRIORITY_HINT_INFO>() as u32,
        );
    }
}

/// Flushes a file's data and metadata to disk.
pub fn flush(f: &File) -> io::Result<()> {
    f.sync_all()
}

/// Streams two open files and says whether their bytes are equal (early exit; `len` bytes).
pub fn same_bytes(a: &mut File, b: &mut File, len: u64, cancelled: &dyn Fn() -> bool) -> io::Result<Option<bool>> {
    const CHUNK: usize = 1 << 20;
    let mut ba = vec![0u8; CHUNK];
    let mut bb = vec![0u8; CHUNK];
    let mut left = len;
    while left > 0 {
        if cancelled() {
            return Ok(None);
        }
        let n = left.min(CHUNK as u64) as usize;
        a.read_exact(&mut ba[..n])?;
        b.read_exact(&mut bb[..n])?;
        if ba[..n] != bb[..n] {
            return Ok(Some(false));
        }
        left -= n as u64;
    }
    // Both must end here (a size that changed under us would show).
    let mut one = [0u8; 1];
    Ok(Some(a.read(&mut one)? == 0 && b.read(&mut one)? == 0))
}

/// A temporary name next to `p`: `<name>.<tag>`.
pub fn sibling(p: &Path, tag: &str) -> PathBuf {
    let mut name = p.file_name().map(OsStr::to_os_string).unwrap_or_default();
    name.push(".");
    name.push(tag);
    p.with_file_name(name)
}

/// Deletes a temporary file of ours, read-only or not (never a name of somebody's file: callers
/// pass only names they create).
pub fn remove_temp(p: &Path) -> io::Result<()> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if is_not_found(&e) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let st = stat(p)?;
            if st.attrs & ATTR_READONLY == 0 {
                return Err(e);
            }
            // A read-only temp: delete through a disposition that ignores the flag, so the
            // attribute of other names (a hard link left by a crash) is never touched.
            delete_ignore_readonly(p)
        }
        Err(e) => Err(e),
    }
}

/// Deletes one name, ignoring a read-only attribute without changing it (POSIX delete).
pub fn delete_ignore_readonly(p: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
        FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO_EX, FileDispositionInfoEx,
    };
    let f = OpenOptions::new()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(p)?;
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    // SAFETY: valid handle and struct.
    if unsafe {
        SetFileInformationByHandle(
            f.as_raw_handle() as HANDLE,
            FileDispositionInfoEx,
            (&info as *const FILE_DISPOSITION_INFO_EX).cast::<c_void>(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    } == 0
    {
        return Err(last_err());
    }
    Ok(())
}

/// Copies `from` over `to` without ever writing into the existing file of `to`: the bytes go
/// to a temporary file in `to`'s folder (flushed), which is then renamed over `to` (a read-only
/// `to` is replaced too, its other hard-link names keep their old file and attributes).
/// Attributes and the last write time come from `from`, as `fs::copy` does.
pub fn copy_replace(from: &Path, to: &Path) -> io::Result<()> {
    static N: AtomicU32 = AtomicU32::new(0);
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = sibling(to, &format!("dxmod-copy{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    remove_temp(&tmp)?;
    let r = (|| -> io::Result<()> {
        fs::copy(from, &tmp)?;
        let st = stat(&tmp)?;
        if st.attrs & ATTR_READONLY != 0 {
            set_attributes(&tmp, st.attrs & !ATTR_READONLY)?;
            OpenOptions::new().write(true).open(&tmp)?.sync_all()?;
            set_attributes(&tmp, st.attrs)?;
        } else {
            OpenOptions::new().write(true).open(&tmp)?.sync_all()?;
        }
        rename_replace(&tmp, to, true)
    })();
    if r.is_err() {
        let _ = remove_temp(&tmp);
    }
    r
}

/// Writes `data` to `to` the same way (temporary file, flush, rename over; read-only replaced).
pub fn write_replace(to: &Path, data: &[u8]) -> io::Result<()> {
    static N: AtomicU32 = AtomicU32::new(0);
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = sibling(to, &format!("dxmod-write{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    remove_temp(&tmp)?;
    let r = (|| -> io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        rename_replace(&tmp, to, true)
    })();
    if r.is_err() {
        let _ = remove_temp(&tmp);
    }
    r
}
