//! Archive reading, layout detection and install (owner: agent "archive").
//!
//! - [`ArchiveSource`]: a `.zip`, `.7z` or `.rar` as a [`ModSource`] (format from the file's
//!   magic bytes, not its extension). Entry names are made safe at open ([`paths`]: `..` and
//!   absolute paths refuse the archive, Windows-invalid names are repaired) and zip names
//!   without the UTF-8 flag are decoded as CP866 / CP1251 / CP437 ([`names`]). Duplicates
//!   (case-insensitive) keep the last entry, as an extractor would leave them on disk.
//!   Encrypted archives fail with a clear Russian message.
//! - [`ArchiveSource::extract`]: streaming extraction with progress and cancel; zip entries
//!   and 7z blocks run on several threads.
//! - [`layout`]: `InstallAnalysis` (Data root, wrapper folders, Root files, FOMOD detection,
//!   name suggestion, warnings) and the simple install plan.
//! - [`bain`]: BAIN packages (top folders that look like Data; MO2's `installer_bain`), their
//!   default choice and the plan of the chosen ones.
//! - [`install`]: staging, the final mod folder (new / replace / merge, never deleting user
//!   data), `meta.ini` ([`meta`]) and the downloads `.meta` update.

pub mod bain;
pub mod ini;
pub mod install;
pub mod layout;
pub mod meta;
pub mod names;
pub mod paths;
mod rar;
mod sevenz;
mod zipfmt;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

pub use install::{InstallMode, InstallOutcome, InstallRequest, check_target, install};
pub use bain::{BainInfo, BainPackage};
pub use layout::{Analysis, AnalyzeOptions, ExistingMod, Layout, NexusInfo, analyze, bain_choose, bain_plan, simple_plan};
pub use meta::{DownloadMeta, ModMeta, build_meta_ini, mark_download_installed};

use crate::source::{ModSource, SourceEntry, norm};

/// Error text of a cancelled extraction or install.
pub const CANCELLED: &str = "Установка отменена.";

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

pub(crate) fn encrypted(path: &Path) -> String {
    format!(
        "Архив «{}» защищён паролем (зашифрован). DXMod пока не устанавливает такие архивы: \
         распакуйте его вручную с паролем автора и запакуйте заново без пароля.",
        display_name(path)
    )
}

pub(crate) fn corrupt(path: &Path, detail: &str) -> String {
    format!(
        "Архив «{}» повреждён или скачан не полностью ({detail}). Скачайте его заново.",
        display_name(path)
    )
}

pub(crate) fn io_err(path: &Path, e: &io::Error) -> String {
    format!("Не удалось прочитать архив {}: {e}", path.display())
}

/// Archive format (from the magic bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    SevenZip,
    Rar,
}

impl Format {
    /// Detects the format of `path` from its first bytes (the extension only as a fallback).
    pub fn detect(path: &Path) -> Result<Format, String> {
        let mut head = [0u8; 8];
        let n = File::open(path)
            .and_then(|mut f| f.read(&mut head))
            .map_err(|e| io_err(path, &e))?;
        let head = &head[..n];
        if head.starts_with(b"7z\xBC\xAF\x27\x1C") {
            return Ok(Format::SevenZip);
        }
        if head.starts_with(b"Rar!\x1A\x07") {
            return Ok(Format::Rar);
        }
        if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") || head.starts_with(b"PK\x07\x08") {
            return Ok(Format::Zip);
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            _ if n == 0 => Err(format!("Файл «{}» пуст: это не архив.", display_name(path))),
            "zip" => Ok(Format::Zip),
            _ => Err(format!(
                "Файл «{}» — не архив .7z, .zip или .rar (или он повреждён).",
                display_name(path)
            )),
        }
    }
}

/// An entry as a backend lists it (name not yet made safe).
pub(crate) struct RawEntry {
    pub name: String,
    pub size: u64,
    /// Backend index: zip entry index, 7z file index, RAR header ordinal.
    pub index: usize,
    pub symlink: bool,
    /// CRC-32 of the unpacked data, when the listing has it.
    pub crc: Option<u32>,
}

/// A file to extract: backend index and safe relative path.
pub(crate) struct Job {
    pub index: usize,
    pub rel: String,
}

/// Why writing an extracted file failed.
pub(crate) enum WriteErr {
    Cancelled,
    /// Reading the archive stream failed (CRC, truncated data...).
    Read(io::Error),
    /// Writing the output failed (disk full, access denied...).
    Write(String),
}

impl WriteErr {
    pub(crate) fn message(self, archive: &Path) -> String {
        match self {
            WriteErr::Cancelled => CANCELLED.to_string(),
            WriteErr::Read(e) => corrupt(archive, &e.to_string()),
            WriteErr::Write(m) => m,
        }
    }
}

/// Extraction target: output folder, progress, cancel and stop flags.
pub(crate) struct Out<'a> {
    root: PathBuf,
    done: AtomicU64,
    total: u64,
    files: AtomicUsize,
    progress: &'a (dyn Fn(u64, u64) + Sync),
    cancel: &'a AtomicBool,
    stop: AtomicBool,
    dirs: Mutex<HashSet<PathBuf>>,
}

impl Out<'_> {
    pub(crate) fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.cancelled()
    }

    pub(crate) fn add_done(&self, n: u64) {
        let d = self.done.fetch_add(n, Ordering::Relaxed) + n;
        (self.progress)(d.min(self.total), self.total);
    }

    /// Creates the parent folders of `rel` and returns its full path.
    pub(crate) fn prepare(&self, rel: &str) -> Result<PathBuf, WriteErr> {
        let dest = self.root.join(rel.replace('/', "\\"));
        if let Some(parent) = dest.parent() {
            let mut dirs = self.dirs.lock().unwrap_or_else(|p| p.into_inner());
            if !dirs.contains(parent) {
                std::fs::create_dir_all(parent).map_err(|e| {
                    WriteErr::Write(format!("Не удалось создать папку {}: {e}", parent.display()))
                })?;
                dirs.insert(parent.to_path_buf());
            }
        }
        self.files.fetch_add(1, Ordering::Relaxed);
        Ok(dest)
    }

    /// Streams `r` into `rel`, reporting progress per chunk and checking cancel.
    pub(crate) fn write(&self, rel: &str, r: &mut dyn Read, buf: &mut [u8]) -> Result<(), WriteErr> {
        let dest = self.prepare(rel)?;
        let mut f = File::create(&dest)
            .map_err(|e| WriteErr::Write(format!("Не удалось создать файл {}: {e}", dest.display())))?;
        if buf.is_empty() {
            return Ok(());
        }
        loop {
            if self.cancelled() {
                return Err(WriteErr::Cancelled);
            }
            let n = match r.read(buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(WriteErr::Read(e)),
            };
            f.write_all(&buf[..n]).map_err(|e| {
                WriteErr::Write(format!(
                    "Не удалось записать файл {} (мало места на диске?): {e}",
                    dest.display()
                ))
            })?;
            self.add_done(n as u64);
        }
        Ok(())
    }
}

/// What an extraction wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExtractStats {
    pub files: usize,
    pub bytes: u64,
}

/// Files cached by [`ModSource::read`] of a sequential archive (FOMOD XML and images).
const CACHE_FILE_MAX: u64 = 16 << 20;
const CACHE_TOTAL_MAX: u64 = 256 << 20;

/// A `.zip`, `.7z` or `.rar` archive.
pub struct ArchiveSource {
    path: PathBuf,
    format: Format,
    files: Vec<SourceEntry>,
    /// Backend index of each file.
    index: Vec<usize>,
    /// CRC-32 of each file as the listing gives it.
    crcs: Vec<Option<u32>>,
    by_norm: HashMap<String, usize>,
    renamed: Vec<String>,
    symlinks: Vec<String>,
    sevenz: Option<sevenz_rust2::Archive>,
    solid: bool,
    cache: Mutex<HashMap<usize, Vec<u8>>>,
}

impl ArchiveSource {
    /// Opens and lists an archive. Fails on unsafe paths, encryption and damage.
    pub fn open(path: &Path) -> Result<ArchiveSource, String> {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let format = Format::detect(&path)?;
        let (raw, sevenz, solid) = match format {
            Format::Zip => (zipfmt::list(&path)?, None, false),
            Format::SevenZip => {
                let a = sevenz::open(&path)?;
                let raw = sevenz::list(&path, &a)?;
                let streams = a.files.iter().filter(|f| f.has_stream).count();
                let solid = a.blocks.len() < streams;
                (raw, Some(a), solid)
            }
            Format::Rar => (rar::list(&path)?, None, true),
        };
        let mut files: Vec<SourceEntry> = Vec::with_capacity(raw.len());
        let mut index = Vec::with_capacity(raw.len());
        let mut crcs = Vec::with_capacity(raw.len());
        let mut renamed = Vec::new();
        let mut symlinks = Vec::new();
        for r in raw {
            let safe = match paths::sanitize(&r.name) {
                Ok(Some(s)) => s,
                Ok(None) => continue,
                Err(e) => return Err(e.message()),
            };
            if r.symlink {
                symlinks.push(safe.path);
                continue;
            }
            if safe.renamed {
                renamed.push(r.name.clone());
            }
            files.push(SourceEntry { path: safe.path, size: r.size });
            index.push(r.index);
            crcs.push(r.crc);
        }
        // Case-insensitive duplicates: the last one wins (what extraction leaves on disk).
        let mut last: HashMap<String, usize> = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            last.insert(norm(&f.path), i);
        }
        let keep: Vec<bool> = files.iter().enumerate().map(|(i, f)| last[&norm(&f.path)] == i).collect();
        let mut k = keep.iter();
        files.retain(|_| *k.next().unwrap_or(&true));
        let mut k = keep.iter();
        index.retain(|_| *k.next().unwrap_or(&true));
        let mut k = keep.iter();
        crcs.retain(|_| *k.next().unwrap_or(&true));
        let by_norm = files.iter().enumerate().map(|(i, f)| (norm(&f.path), i)).collect();
        Ok(ArchiveSource {
            path,
            format,
            files,
            index,
            crcs,
            by_norm,
            renamed,
            symlinks,
            sevenz,
            solid,
            cache: Mutex::new(HashMap::new()),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn format(&self) -> Format {
        self.format
    }

    /// Files can be read one by one cheaply (zip, non-solid 7z).
    pub fn random_access(&self) -> bool {
        match self.format {
            Format::Zip => true,
            Format::SevenZip => !self.solid,
            Format::Rar => false,
        }
    }

    /// Original names that were changed to be valid on Windows.
    pub fn renamed(&self) -> &[String] {
        &self.renamed
    }

    /// Symbolic links in the archive (never extracted).
    pub fn symlinks(&self) -> &[String] {
        &self.symlinks
    }

    /// The CRC-32 of a file's unpacked data as the archive lists it (zip: always; 7z: when the
    /// header has it; RAR: unless the file is hashed with BLAKE2 only), looked up like
    /// [`ModSource::read`]; `None` when unknown or not in the archive. Nothing is decoded.
    pub fn crc32(&self, path: &str) -> Option<u32> {
        self.by_norm.get(&norm(path)).and_then(|&k| self.crcs[k])
    }

    /// Unpacked size of every file.
    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// Extracts every file into `dest` (created). `progress(done, total)` in bytes.
    pub fn extract_all(
        &self,
        dest: &Path,
        progress: &(dyn Fn(u64, u64) + Sync),
        cancel: &AtomicBool,
    ) -> Result<ExtractStats, String> {
        self.extract(dest, None, progress, cancel)
    }

    /// Extracts the files whose paths (as in [`ModSource::files`], compared with
    /// [`norm`]) are in `only` (`None` = all) into `dest`.
    pub fn extract(
        &self,
        dest: &Path,
        only: Option<&HashSet<String>>,
        progress: &(dyn Fn(u64, u64) + Sync),
        cancel: &AtomicBool,
    ) -> Result<ExtractStats, String> {
        let dest = std::path::absolute(dest).unwrap_or_else(|_| dest.to_path_buf());
        std::fs::create_dir_all(&dest)
            .map_err(|e| format!("Не удалось создать папку {}: {e}", dest.display()))?;
        let mut jobs: Vec<Job> = Vec::new();
        let mut total = 0u64;
        for (i, f) in self.files.iter().enumerate() {
            if only.is_some_and(|o| !o.contains(&norm(&f.path))) {
                continue;
            }
            total += f.size;
            jobs.push(Job { index: self.index[i], rel: f.path.clone() });
        }
        let out = Out {
            root: dest,
            done: AtomicU64::new(0),
            total,
            files: AtomicUsize::new(0),
            progress,
            cancel,
            stop: AtomicBool::new(false),
            dirs: Mutex::new(HashSet::new()),
        };
        progress(0, total);
        match self.format {
            Format::Zip => zipfmt::extract(&self.path, &jobs, &out)?,
            Format::SevenZip => {
                let a = self.sevenz.as_ref().ok_or_else(|| corrupt(&self.path, "нет заголовка 7z"))?;
                sevenz::extract(&self.path, a, &jobs, &out)?
            }
            Format::Rar => rar::extract(&self.path, &jobs, &out)?,
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.to_string());
        }
        Ok(ExtractStats {
            files: out.files.load(Ordering::Relaxed),
            bytes: out.done.load(Ordering::Relaxed),
        })
    }

    /// Files worth caching next to a requested one: FOMOD files and pictures.
    fn cache_candidates(&self, first: usize) -> HashSet<usize> {
        let mut want = HashSet::from([first]);
        let mut budget = CACHE_TOTAL_MAX;
        for (i, f) in self.files.iter().enumerate() {
            if i == first || f.size > CACHE_FILE_MAX || f.size > budget {
                continue;
            }
            let n = norm(&f.path);
            let image = matches!(
                n.rsplit_once('.').map(|(_, e)| e),
                Some("png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp")
            );
            if n.split('/').any(|c| c == "fomod") || image {
                want.insert(i);
                budget -= f.size;
            }
        }
        want
    }

    fn cache_put(&self, want: HashSet<usize>, got: &mut HashMap<usize, Vec<u8>>) {
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        for i in want {
            if let Some(d) = got.remove(&self.index[i]) {
                cache.insert(i, d);
            }
        }
    }
}

impl ArchiveSource {
    /// Reads all `paths` with one decoding pass per 7z block (one pass over a RAR) and one open
    /// of a zip. 7z / RAR results are cached for later [`ModSource::read`] calls. Once `cancel`
    /// is set, decoding stops at the next entry and the files not read fail with
    /// [`crate::source::READ_STOPPED`].
    fn read_many_with(&self, paths: &[&str], cancel: Option<&AtomicBool>) -> Vec<Result<Vec<u8>, String>> {
        let stopped = || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
        let ks: Vec<Option<usize>> = paths.iter().map(|p| self.by_norm.get(&norm(p)).copied()).collect();
        if self.format == Format::Zip {
            // One open for the whole call (cached files of `read` are reused).
            let cached: HashMap<usize, Vec<u8>> = {
                let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
                ks.iter().flatten().filter_map(|k| cache.get(k).map(|d| (*k, d.clone()))).collect()
            };
            let todo: Vec<usize> = ks.iter().flatten().copied().filter(|k| !cached.contains_key(k)).collect();
            let mut got: HashMap<usize, Result<Vec<u8>, String>> = HashMap::new();
            if !todo.is_empty() {
                let backend: Vec<usize> = todo.iter().map(|&k| self.index[k]).collect();
                match zipfmt::read_many(&self.path, &backend, cancel) {
                    Ok(results) => got.extend(todo.iter().copied().zip(results)),
                    Err(e) => return paths.iter().map(|_| Err(e.clone())).collect(),
                }
            }
            return paths
                .iter()
                .zip(ks)
                .map(|(p, k)| match k {
                    None => Err(format!("нет файла в архиве: {p}")),
                    Some(k) => match cached.get(&k) {
                        Some(d) => Ok(d.clone()),
                        None => got.get(&k).cloned().unwrap_or_else(|| Err(format!("нет файла в архиве: {p}"))),
                    },
                })
                .collect();
        }
        {
            let todo: HashSet<usize> = {
                let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
                ks.iter().flatten().copied().filter(|k| !cache.contains_key(k)).collect()
            };
            if !todo.is_empty() {
                let backend: HashSet<usize> = todo.iter().map(|&i| self.index[i]).collect();
                let got = match (self.format, self.sevenz.as_ref()) {
                    (Format::SevenZip, Some(a)) => sevenz::read_many(&self.path, a, &backend, cancel),
                    (Format::Rar, _) => rar::read_many(&self.path, &backend, cancel),
                    _ => Err(corrupt(&self.path, "нет заголовка 7z")),
                };
                match got {
                    Ok(mut got) => self.cache_put(todo, &mut got),
                    Err(e) => {
                        return paths.iter().map(|_| Err(e.clone())).collect();
                    }
                }
            }
        }
        paths
            .iter()
            .zip(ks)
            .map(|(p, k)| match k {
                None => Err(format!("нет файла в архиве: {p}")),
                Some(k) => {
                    let cached = self.cache.lock().unwrap_or_else(|e| e.into_inner()).get(&k).cloned();
                    match cached {
                        Some(d) => Ok(d),
                        // A stopped read never falls back to a full read of its own.
                        None if stopped() => Err(crate::source::READ_STOPPED.to_string()),
                        None => self.read(p),
                    }
                }
            })
            .collect()
    }
}

impl ModSource for ArchiveSource {
    fn files(&self) -> &[SourceEntry] {
        &self.files
    }

    /// See [`ArchiveSource::read_many_with`].
    fn read_many(&self, paths: &[&str]) -> Vec<Result<Vec<u8>, String>> {
        self.read_many_with(paths, None)
    }

    fn read_many_until(&self, paths: &[&str], cancel: &AtomicBool) -> Vec<Result<Vec<u8>, String>> {
        self.read_many_with(paths, Some(cancel))
    }

    /// A zip entry is decompressed only up to `n` bytes; 7z / RAR read the file (callers keep
    /// that to random-access or small archives).
    fn read_head(&self, path: &str, n: usize) -> Result<Vec<u8>, String> {
        let &k = self
            .by_norm
            .get(&norm(path))
            .ok_or_else(|| format!("нет файла в архиве: {path}"))?;
        if let Some(d) = self.cache.lock().unwrap_or_else(|p| p.into_inner()).get(&k) {
            return Ok(d[..d.len().min(n)].to_vec());
        }
        match self.format {
            Format::Zip => zipfmt::read_head(&self.path, self.index[k], n),
            _ => {
                let mut d = self.read(path)?;
                d.truncate(n);
                Ok(d)
            }
        }
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let &k = self
            .by_norm
            .get(&norm(path))
            .ok_or_else(|| format!("нет файла в архиве: {path}"))?;
        if let Some(d) = self.cache.lock().unwrap_or_else(|p| p.into_inner()).get(&k) {
            return Ok(d.clone());
        }
        let missing = || format!("нет файла в архиве: {path}");
        match self.format {
            Format::Zip => zipfmt::read(&self.path, self.index[k]),
            Format::SevenZip => {
                let a = self.sevenz.as_ref().ok_or_else(|| corrupt(&self.path, "нет заголовка 7z"))?;
                let mut want = if self.solid { self.cache_candidates(k) } else { HashSet::from([k]) };
                // Only the block of the requested file is decoded.
                let block = |i: usize| a.stream_map.file_block_index.get(self.index[i]).copied().flatten();
                let b = block(k);
                want.retain(|&i| block(i) == b);
                let backend: HashSet<usize> = want.iter().map(|&i| self.index[i]).collect();
                let mut got = sevenz::read_many(&self.path, a, &backend, None)?;
                let data = got.remove(&self.index[k]).ok_or_else(missing)?;
                self.cache_put(want, &mut got);
                Ok(data)
            }
            Format::Rar => {
                let want = self.cache_candidates(k);
                let backend: HashSet<usize> = want.iter().map(|&i| self.index[i]).collect();
                let mut got = rar::read_many(&self.path, &backend, None)?;
                let data = got.remove(&self.index[k]).ok_or_else(missing)?;
                self.cache_put(want, &mut got);
                Ok(data)
            }
        }
    }
}
