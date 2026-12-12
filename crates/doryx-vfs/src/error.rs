//! Error type shared by every module of the crate.

use std::path::PathBuf;

use thiserror::Error;

/// Result alias used across `doryx-vfs`.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Everything that can go wrong while loading usvfs, mapping, launching or deploying Root files.
#[derive(Debug, Error)]
pub enum Error {
    // ---- usvfs loading and parameters ----
    #[error("cannot load {path}: {source}")]
    LoadLibrary {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("usvfs export `{0}` not found (wrong or damaged usvfs_x64.dll)")]
    MissingExport(&'static str),
    #[error(
        "usvfs is already loaded from {loaded}; cannot switch to {requested} in the same process"
    )]
    DifferentDllLoaded { loaded: PathBuf, requested: PathBuf },
    #[error("usvfs helper file is missing: {0}")]
    MissingHelper(PathBuf),
    #[error("invalid usvfs instance name {name:?}: {reason}")]
    InvalidInstanceName { name: String, reason: &'static str },
    #[error(
        "crash dump path is {len} bytes in UTF-8; usvfs needs fewer than 260 or it silently disables dumps"
    )]
    CrashDumpPathTooLong { len: usize },
    #[error("text contains a NUL character: {0:?}")]
    InteriorNul(String),

    // ---- VFS lifetime ----
    #[error("a VFS is already active in this process (usvfs supports one per process)")]
    AlreadyActive,
    #[error("Mod Organizer 2 is running (pid {0:?}); close it before starting a DXMod VFS")]
    Mo2Running(Vec<u32>),
    #[error("usvfsCreateVFS failed for instance {0:?}")]
    CreateFailed(String),
    #[error(
        "hooked processes are still running (pid {0:?}); the VFS cannot be changed until they exit"
    )]
    HookedProcessesAlive(Vec<u32>),
    #[error("{op} failed for {source_path} -> {destination}: {error}")]
    Link {
        op: &'static str,
        source_path: PathBuf,
        destination: PathBuf,
        error: std::io::Error,
    },
    #[error("VFS mapping was cancelled")]
    Cancelled,
    #[error("the mapping worker thread panicked")]
    WorkerPanicked,

    // ---- mapping plan ----
    #[error("path must be absolute: {0}")]
    RelativePath(PathBuf),
    #[error("custom overwrite mod {0} is not among the enabled mods")]
    CustomOverwriteNotEnabled(PathBuf),

    // ---- launch ----
    #[error("executable not found: {0}")]
    BinaryNotFound(PathBuf),
    #[error("working directory not found: {0}")]
    CwdNotFound(PathBuf),
    #[error("{0} requires elevation (run DXMod as administrator to start it)")]
    ElevationRequired(PathBuf),
    #[error("starting {binary} failed: {error}")]
    Spawn {
        binary: PathBuf,
        error: std::io::Error,
    },
    #[error("job object operation failed: {0}")]
    Job(std::io::Error),

    // ---- Root deploy ----
    #[error(
        "Mod Organizer 2 Root Builder has an active build for this game ({0}); clear it in MO2 first"
    )]
    Mo2RootBuildActive(PathBuf),
    #[error("a previous DXMod Root deployment was not cleared ({0}); run recover() first")]
    StaleRootDeployment(PathBuf),
    #[error("Root target {0} is a directory in the game folder; refusing to replace it")]
    RootTargetIsDirectory(PathBuf),
    #[error("Root deploy state file {path} is invalid: {error}")]
    BadState { path: PathBuf, error: String },
    #[error("Root deploy failed at {path}: {error}")]
    RootIo {
        path: PathBuf,
        error: std::io::Error,
    },

    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl Error {
    pub(crate) fn root_io(path: impl Into<PathBuf>, error: std::io::Error) -> Self {
        Error::RootIo {
            path: path.into(),
            error,
        }
    }
}
