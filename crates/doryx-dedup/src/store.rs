//! The store's folder `<instance>\dxmod\dedup\`: file names, JSON files written atomically
//! (temporary file, flush, rename), and the lock that keeps two DXMod windows from applying,
//! splitting or recovering at the same time.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// The hash cache (binary, versioned).
pub const INDEX: &str = "index.bin";
/// The last scan's summary.
pub const SCAN: &str = "scan.json";
/// Every link set DXMod made: the source of truth for status, split and checks.
pub const LINKS: &str = "links.json";
/// The running apply / split (append-only; removed after a clean finish).
pub const JOURNAL: &str = "journal.jsonl";
/// In-place changes found and not resolved yet.
pub const CHANGES: &str = "changes.json";
/// Threshold, kinds, protection.
pub const SETTINGS: &str = "settings.json";
/// Held while applying, splitting or recovering.
pub const LOCK: &str = "lock";
/// New contents kept aside when an older content is put back from an archive.
pub const KEPT: &str = "kept";

/// The store folder of an instance.
#[derive(Debug, Clone)]
pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Store {
        Store { dir: dir.into() }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn read_json<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        let data = fs::read(self.path(name)).ok()?;
        serde_json::from_slice(&data).ok()
    }

    /// Whether a JSON file exists but cannot be read (never overwritten silently).
    pub fn unreadable(&self, name: &str) -> bool {
        match fs::read(self.path(name)) {
            Ok(d) => serde_json::from_slice::<serde_json::Value>(&d).is_err(),
            Err(e) => e.kind() != io::ErrorKind::NotFound,
        }
    }

    pub fn write_json<T: Serialize>(&self, name: &str, v: &T) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let data = serde_json::to_vec_pretty(v).map_err(io::Error::other)?;
        write_atomic(&self.path(name), &data)
    }

    /// Takes the store lock (`Err` with a sharing violation: another DXMod holds it).
    pub fn lock(&self) -> io::Result<StoreLock> {
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
        fs::create_dir_all(&self.dir)?;
        let f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(self.path(LOCK))?;
        Ok(StoreLock { _f: f })
    }
}

/// The store lock; released (and its file deleted) when dropped or when the process ends.
pub struct StoreLock {
    _f: File,
}

/// Temporary file in the same folder, flushed, renamed over `path`.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    doryx_core::fsutil::atomic_write(path, data).map_err(|e| io::Error::other(e.to_string()))
}
