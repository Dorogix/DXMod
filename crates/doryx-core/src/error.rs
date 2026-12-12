//! Error type shared by the whole crate.

use std::path::{Path, PathBuf};

use serde::{Serialize, Serializer};

/// Result alias used throughout `doryx-core`.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Everything that can go wrong while reading or writing an MO2 instance.
///
/// Bad *data* (odd keys, stale paths, unknown mods, unreadable plugin headers) is never
/// an error: it is reported inside the returned structures instead. Errors are reserved
/// for conditions that stop an operation (missing `ModOrganizer.ini`, I/O failures, a
/// running Mod Organizer that would clobber our writes).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// An I/O operation on `path` failed.
    #[error("I/O error on {path}: {source}")]
    Io {
        /// File or directory that was being accessed.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },

    /// No `ModOrganizer.ini` was found at or in the given path.
    #[error("ModOrganizer.ini not found at {0}")]
    IniNotFound(PathBuf),

    /// The requested profile folder does not exist.
    #[error("profile '{0}' not found")]
    ProfileNotFound(String),

    /// No profile was requested, none is selected in the ini and none exists on disk.
    #[error("no profile selected and no profile folder found")]
    NoProfile,

    /// `gamePath` is missing from `ModOrganizer.ini`.
    #[error("gamePath is not set in ModOrganizer.ini")]
    NoGamePath,

    /// A `ModOrganizer.exe` belonging to this instance is running; writing would race
    /// with it (MO2 rewrites the profile lists on start, before every run and on exit).
    #[error("Mod Organizer is running for this instance (pid {pid}); refusing to write")]
    Mo2Running {
        /// Process id of the running Mod Organizer.
        pid: u32,
    },

    /// A name cannot be written to a list file (empty, contains a line break, ...).
    #[error("invalid name {name:?}: {reason}")]
    InvalidName {
        /// The offending name.
        name: String,
        /// Why it is rejected.
        reason: &'static str,
    },

    /// A Win32 API call failed.
    #[error("{api} failed with Win32 error {code}")]
    Win32 {
        /// Name of the API.
        api: &'static str,
        /// `GetLastError()` value (or HRESULT for COM-style calls).
        code: u32,
    },
}

impl Error {
    /// Builds an [`Error::Io`] for `path`.
    pub fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.as_ref().to_path_buf(),
            source,
        }
    }
}

/// Errors are sent to the UI as their display string.
impl Serialize for Error {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}
