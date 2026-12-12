//! Read access to a mod archive or an extracted folder.
//!
//! Paths are relative to the archive root, use `/` and keep their case. Lookups must be
//! case-insensitive (Windows semantics), because FOMOD files and archives disagree on case.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Error of a file a stopped read did not reach ([`ModSource::read_many_until`]).
pub const READ_STOPPED: &str = "чтение остановлено";

/// One file of a mod source (directories are implied by the paths).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceEntry {
    /// `/`-separated path relative to the archive root, original case.
    pub path: String,
    /// Unpacked size in bytes.
    pub size: u64,
}

/// A mod archive or an extracted folder.
pub trait ModSource {
    /// All files (not directories), in archive order.
    fn files(&self) -> &[SourceEntry];
    /// Contents of one file, looked up case-insensitively (used for `fomod/ModuleConfig.xml`,
    /// `fomod/info.xml`, option images). May be slow for big solid archives; keep it to small
    /// files.
    fn read(&self, path: &str) -> Result<Vec<u8>, String>;
    /// Several small files at once (FOMOD config, info.xml, option images). The default reads
    /// them one by one; archive backends override it to decode a solid 7z block only once.
    fn read_many(&self, paths: &[&str]) -> Vec<Result<Vec<u8>, String>> {
        paths.iter().map(|p| self.read(p)).collect()
    }
    /// [`ModSource::read_many`] that stops once `cancel` is set: the files not read by then fail
    /// with [`READ_STOPPED`] (archive backends stop inside a solid block at the next entry).
    fn read_many_until(&self, paths: &[&str], cancel: &AtomicBool) -> Vec<Result<Vec<u8>, String>> {
        paths
            .iter()
            .map(|p| if cancel.load(Ordering::Relaxed) { Err(READ_STOPPED.to_string()) } else { self.read(p) })
            .collect()
    }
    /// The first `n` bytes of one file (a plugin header). The default reads the whole file;
    /// zips and folders read only the start.
    fn read_head(&self, path: &str, n: usize) -> Result<Vec<u8>, String> {
        let mut data = self.read(path)?;
        data.truncate(n);
        Ok(data)
    }
}

/// Normalises a path for comparisons: `\` -> `/`, no leading/trailing slashes, lowercase.
pub fn norm(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_lowercase()
}

/// A folder on disk as a [`ModSource`] (tests, and archives already extracted to staging).
pub struct DirSource {
    root: PathBuf,
    files: Vec<SourceEntry>,
}

impl DirSource {
    /// Lists every file under `root` (recursively).
    pub fn open(root: &Path) -> Result<Self, String> {
        let mut files = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let rd = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            for entry in rd {
                let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
                let path = entry.path();
                let meta = entry.metadata().map_err(|e| format!("{}: {e}", path.display()))?;
                if meta.is_dir() {
                    stack.push(path);
                } else {
                    let rel = path.strip_prefix(root).unwrap_or(&path);
                    let rel = rel.to_string_lossy().replace('\\', "/");
                    files.push(SourceEntry { path: rel, size: meta.len() });
                }
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Self { root: root.to_path_buf(), files })
    }

    /// The folder this source reads.
    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl ModSource for DirSource {
    fn files(&self) -> &[SourceEntry] {
        &self.files
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let want = norm(path);
        let entry = self
            .files
            .iter()
            .find(|e| norm(&e.path) == want)
            .ok_or_else(|| format!("нет файла в архиве: {path}"))?;
        std::fs::read(self.root.join(&entry.path)).map_err(|e| format!("{path}: {e}"))
    }

    fn read_head(&self, path: &str, n: usize) -> Result<Vec<u8>, String> {
        use std::io::Read as _;
        let want = norm(path);
        let entry = self
            .files
            .iter()
            .find(|e| norm(&e.path) == want)
            .ok_or_else(|| format!("нет файла в архиве: {path}"))?;
        let f = std::fs::File::open(self.root.join(&entry.path)).map_err(|e| format!("{path}: {e}"))?;
        let mut buf = Vec::with_capacity(n.min(1 << 20));
        f.take(n as u64).read_to_end(&mut buf).map_err(|e| format!("{path}: {e}"))?;
        Ok(buf)
    }
}
