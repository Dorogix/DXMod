//! usvfs parameters (`usvfsParameters`, research-mo2.md 1.3).

use std::ffi::{CString, c_void};
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::ffi::UsvfsApi;

/// `LogLevel : uint8_t` from `usvfs/logging.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum LogLevel {
    Debug = 0,
    Info = 1,
    Warning = 2,
    Error = 3,
}

/// `CrashDumpsType : uint8_t` from `usvfsparameters.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum CrashDumpType {
    None = 0,
    Mini = 1,
    Data = 2,
    Full = 3,
}

/// The instance name MO2 uses. `usvfsCreateVFS` wipes a VFS of the same name, so DXMod never uses it.
pub const MO2_INSTANCE_NAME: &str = "mod_organizer_instance";

/// Settings applied when the VFS is created.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VfsParams {
    /// Shared-memory instance name, ASCII, 1..=60 bytes. Must differ from MO2's.
    pub instance_name: String,
    /// usvfs log level (MO2 `[Settings] log_level`, default Info).
    pub log_level: LogLevel,
    /// Crash dumps written by hooked processes (MO2 `crash_dumps_type`).
    pub crash_dump_type: CrashDumpType,
    /// Folder for crash dumps. Passed as UTF-8, must be shorter than 260 bytes.
    pub crash_dump_path: Option<PathBuf>,
    /// `Sleep` inside `InitHooks` of every hooked process (MO2 `spawn_delay`).
    pub process_delay: Duration,
}

impl VfsParams {
    /// Parameters with Info logging and no crash dumps.
    pub fn new(instance_name: impl Into<String>) -> Self {
        Self {
            instance_name: instance_name.into(),
            log_level: LogLevel::Info,
            crash_dump_type: CrashDumpType::None,
            crash_dump_path: None,
            process_delay: Duration::ZERO,
        }
    }

    /// Parameters with the per-process unique name `dxmod_<pid>`.
    pub fn unique() -> Self {
        Self::new(format!("dxmod_{}", std::process::id()))
    }

    /// Checks the constraints usvfs does not report itself.
    pub fn validate(&self) -> Result<()> {
        let name = &self.instance_name;
        let bad = |reason| {
            Err(Error::InvalidInstanceName {
                name: name.clone(),
                reason,
            })
        };
        if name.is_empty() {
            return bad("empty");
        }
        if name.len() > 60 {
            return bad("longer than 60 bytes (usvfs truncates shared-memory names)");
        }
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
        {
            return bad("only ASCII letters, digits, '_', '-' and '.' are allowed");
        }
        if name.eq_ignore_ascii_case(MO2_INSTANCE_NAME) {
            return bad("this is MO2's instance name; creating it would wipe MO2's VFS");
        }
        if let Some(p) = &self.crash_dump_path {
            let s = p.to_string_lossy();
            if s.contains('\0') {
                return Err(Error::InteriorNul(s.into_owned()));
            }
            if s.len() >= 260 {
                return Err(Error::CrashDumpPathTooLong { len: s.len() });
            }
        }
        Ok(())
    }
}

/// Owned `usvfsParameters*`, freed on drop.
pub(crate) struct RawParams {
    api: &'static UsvfsApi,
    ptr: *mut c_void,
}

impl RawParams {
    pub(crate) fn build(api: &'static UsvfsApi, p: &VfsParams) -> Result<Self> {
        p.validate()?;
        let name = CString::new(p.instance_name.as_str())
            .map_err(|_| Error::InteriorNul(p.instance_name.clone()))?;
        let dump = match &p.crash_dump_path {
            // The hooked process decodes this as UTF-8 (usvfs.cpp:390-391).
            Some(path) => CString::new(path.to_string_lossy().as_bytes())
                .map_err(|_| Error::InteriorNul(path.display().to_string()))?,
            None => CString::default(),
        };
        let delay = i32::try_from(p.process_delay.as_millis()).unwrap_or(i32::MAX);
        // SAFETY: plain C calls on a freshly created parameters object; strings are NUL-terminated.
        unsafe {
            let ptr = (api.create_parameters)();
            if ptr.is_null() {
                return Err(Error::CreateFailed(p.instance_name.clone()));
            }
            (api.set_instance_name)(ptr, name.as_ptr());
            // Debug mode makes every hooked process wait for a debugger. Always off.
            (api.set_debug_mode)(ptr, 0);
            (api.set_log_level)(ptr, p.log_level as u8);
            (api.set_crash_dump_type)(ptr, p.crash_dump_type as u8);
            (api.set_crash_dump_path)(ptr, dump.as_ptr());
            (api.set_process_delay)(ptr, delay);
            Ok(Self { api, ptr })
        }
    }

    pub(crate) fn as_ptr(&self) -> *const c_void {
        self.ptr
    }
}

impl Drop for RawParams {
    fn drop(&mut self) {
        // SAFETY: created by usvfsCreateParameters and freed exactly once.
        unsafe { (self.api.free_parameters)(self.ptr) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation() {
        assert!(VfsParams::unique().validate().is_ok());
        assert!(VfsParams::new("mod_organizer_instance").validate().is_err());
        assert!(VfsParams::new("MOD_ORGANIZER_INSTANCE").validate().is_err());
        assert!(VfsParams::new("").validate().is_err());
        assert!(VfsParams::new("a".repeat(61)).validate().is_err());
        assert!(VfsParams::new("имя").validate().is_err());
        let mut p = VfsParams::new("dxmod_1");
        p.crash_dump_path = Some(PathBuf::from(format!("D:\\{}", "я".repeat(130))));
        assert!(matches!(
            p.validate(),
            Err(Error::CrashDumpPathTooLong { .. })
        ));
    }
}
