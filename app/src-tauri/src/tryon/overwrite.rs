//! The Overwrite copy of a try-on (design §3.2 item 5): `<work>\overwrite` is a full COPY of the
//! instance's Overwrite made at the start, mapped in place of the real one for every try-on run,
//! so the game can neither create, rewrite nor delete anything in the real Overwrite. The seed
//! (`overwrite.seed.json`: path, size, write time of every copied file) gives the runs' new and
//! changed files for the decision dialog and the carry-over of «Оставить».

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use doryx_core::text::fold_case;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::model::{FileKind, TryOnFile};

/// The seed file inside the work folder.
pub const SEED: &str = "overwrite.seed.json";
/// The copy inside the work folder.
pub const COPY: &str = "overwrite";

/// One copied file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeedEntry {
    /// Relative to Overwrite, `\`.
    pub rel: String,
    pub size: u64,
    /// Write time, ns since 1970.
    pub mtime: u64,
}

/// `overwrite.seed.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seed {
    pub files: Vec<SeedEntry>,
    pub bytes: u64,
}

fn ns(m: &std::fs::Metadata) -> u64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

/// Every file below `dir` as (relative path, full path, size).
pub fn list(dir: &Path) -> Vec<(String, PathBuf, u64)> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, prefix)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let n = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() { n } else { format!("{prefix}\\{n}") };
            if ft.is_dir() {
                stack.push((e.path(), rel));
            } else if ft.is_file() {
                let size = e.metadata().map_or(0, |m| m.len());
                out.push((rel, e.path(), size));
            }
        }
    }
    out
}

/// Total size of the files below `dir`.
pub fn size_of(dir: &Path) -> u64 {
    list(dir).iter().map(|f| f.2).sum()
}

/// Copies every file of `src` into `dst` (which must not exist), each copy flushed to disk (a
/// power cut must never leave the run a file with its size but without its data), and returns
/// the seed. `progress(done_bytes, total_bytes)`. On an error the half copy is left for the
/// caller to remove; the real Overwrite is only read.
pub fn copy(src: &Path, dst: &Path, progress: &(dyn Fn(u64, u64) + Sync)) -> io::Result<Seed> {
    std::fs::create_dir_all(dst)?;
    let files = list(src);
    let total: u64 = files.iter().map(|f| f.2).sum();
    let done = AtomicU64::new(0);
    // Folders first (empty ones too: a mod may expect one).
    let mut stack = vec![(src.to_path_buf(), dst.to_path_buf())];
    while let Some((s, d)) = stack.pop() {
        std::fs::create_dir_all(&d)?;
        for e in std::fs::read_dir(&s)?.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push((e.path(), d.join(e.file_name())));
            }
        }
    }
    let entries: Vec<SeedEntry> = files
        .par_iter()
        .map(|(rel, from, _)| -> io::Result<SeedEntry> {
            let to = dst.join(rel);
            std::fs::copy(from, &to)?;
            // Flushed to disk (a read-only copy cannot be opened for that: best effort).
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&to) {
                f.sync_all()?;
            }
            let m = std::fs::metadata(&to)?;
            let n = done.fetch_add(m.len(), Ordering::Relaxed) + m.len();
            progress(n, total);
            Ok(SeedEntry { rel: rel.clone(), size: m.len(), mtime: ns(&m) })
        })
        .collect::<io::Result<Vec<SeedEntry>>>()?;
    Ok(Seed { bytes: entries.iter().map(|e| e.size).sum(), files: entries })
}

pub fn save_seed(work: &Path, seed: &Seed) -> io::Result<()> {
    let data = serde_json::to_vec(seed).map_err(io::Error::other)?;
    crate::timeline::store::write_durable(&work.join(SEED), &data)
}

pub fn load_seed(work: &Path) -> Option<Seed> {
    std::fs::read(work.join(SEED)).ok().and_then(|d| serde_json::from_slice(&d).ok())
}

/// A file of the copy that the runs made or changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub rel: String,
    pub size: u64,
    /// `false` = new; `true` = an existing Overwrite file the runs changed.
    pub changed: bool,
}

/// The copy's files that are new or changed against the seed (sorted by path), and the seed's
/// files the runs deleted.
pub fn diff(copy: &Path, seed: &Seed) -> (Vec<Diff>, Vec<String>) {
    let by: HashMap<String, &SeedEntry> = seed.files.iter().map(|e| (fold_case(&e.rel).into_owned(), e)).collect();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (rel, path, size) in list(copy) {
        let key = fold_case(&rel).into_owned();
        seen.insert(key.clone());
        match by.get(&key) {
            None => out.push(Diff { rel, size, changed: false }),
            Some(e) => {
                let mtime = std::fs::metadata(&path).map_or(0, |m| ns(&m));
                if e.size != size || e.mtime != mtime {
                    out.push(Diff { rel, size, changed: true });
                }
            }
        }
    }
    out.sort_by(|a, b| fold_case(&a.rel).cmp(&fold_case(&b.rel)));
    let mut gone: Vec<String> = seed
        .files
        .iter()
        .filter(|e| !seen.contains(fold_case(&e.rel).as_ref()))
        .map(|e| e.rel.clone())
        .collect();
    gone.sort();
    (out, gone)
}

/// What a file of the runs is for the carry-over (design §6.1): settings the mods wrote
/// (ticked), caches, logs, per-character data, other. `set_dirs`: the folded relative folders of
/// the try-on set's own files (a JSON written next to them is the mod's settings).
pub fn kind_of(rel: &str, set_dirs: &std::collections::HashSet<String>) -> FileKind {
    let r = fold_case(rel).replace('/', "\\");
    let ext = r.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    let dir = r.rsplit_once('\\').map(|(d, _)| d).unwrap_or("");
    if r.contains("storageutildata\\") || r.starts_with("jcuser\\") {
        return FileKind::SaveData;
    }
    if ext == "log" {
        return FileKind::Log;
    }
    if ext == "decomp" || ext == "fco" || r.contains("shadercache\\") || r.contains("bsamemorymap_cache\\") || r.starts_with("celloffsets\\") {
        return FileKind::Cache;
    }
    let config = matches!(ext, "ini" | "json" | "toml" | "yaml" | "yml");
    if r.starts_with("mcm\\settings\\") && ext == "ini" {
        return FileKind::Settings;
    }
    if r.starts_with("skse\\plugins\\") && config {
        return FileKind::Settings;
    }
    if ext == "json" && !dir.is_empty() && set_dirs.contains(dir) {
        return FileKind::Settings;
    }
    FileKind::Other
}

/// The contract rows of a diff (at most `cap`, settings first), and the total.
pub fn rows(diffs: &[Diff], set_dirs: &std::collections::HashSet<String>, cap: usize) -> (Vec<TryOnFile>, usize) {
    let mut all: Vec<TryOnFile> = diffs
        .iter()
        .map(|d| {
            let kind = kind_of(&d.rel, set_dirs);
            TryOnFile {
                path: d.rel.clone(),
                bytes: d.size,
                kind,
                changed: d.changed,
                suggested: !d.changed && kind == FileKind::Settings,
            }
        })
        .collect();
    all.sort_by_key(|f| (!f.suggested, f.changed, f.path.to_lowercase()));
    let total = all.len();
    all.truncate(cap);
    (all, total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_seed_tells_new_changed_and_deleted_files() {
        let base = std::env::temp_dir().join(format!("dxmod-tryon-ow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("overwrite");
        let w = |p: &Path, d: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, d).unwrap();
        };
        w(&real.join(r"SKSE\Plugins\a.json"), "a");
        w(&real.join(r"SKSE\Plugins\BSAMemoryMap_cache\x.decomp"), "cache");
        w(&real.join(r"textures\t.dds"), "t");
        std::fs::create_dir_all(real.join("empty")).unwrap();
        let copy_dir = base.join(r"work\overwrite");
        let seed = copy(&real, &copy_dir, &|_, _| {}).unwrap();
        assert_eq!(seed.files.len(), 3);
        assert_eq!(seed.bytes, 1 + 5 + 1);
        assert!(copy_dir.join("empty").is_dir(), "empty folders are copied too");
        let (d, gone) = diff(&copy_dir, &seed);
        assert!(d.is_empty() && gone.is_empty(), "{d:?} {gone:?}");
        // A run: a new MCM file, the cache rewritten, a texture deleted.
        std::thread::sleep(std::time::Duration::from_millis(20));
        w(&copy_dir.join(r"MCM\Settings\Tried.ini"), "[x]");
        w(&copy_dir.join(r"SKSE\Plugins\BSAMemoryMap_cache\x.decomp"), "cache, longer");
        std::fs::remove_file(copy_dir.join(r"textures\t.dds")).unwrap();
        let (d, gone) = diff(&copy_dir, &seed);
        assert_eq!(
            d,
            [
                Diff { rel: r"MCM\Settings\Tried.ini".into(), size: 3, changed: false },
                Diff { rel: r"SKSE\Plugins\BSAMemoryMap_cache\x.decomp".into(), size: 13, changed: true },
            ]
        );
        assert_eq!(gone, [r"textures\t.dds"]);
        let set = std::collections::HashSet::new();
        let (rows, total) = rows(&d, &set, 200);
        assert_eq!(total, 2);
        assert_eq!((rows[0].kind, rows[0].suggested), (FileKind::Settings, true));
        assert_eq!((rows[1].kind, rows[1].suggested, rows[1].changed), (FileKind::Cache, false, true));
        // The real Overwrite was only read.
        assert_eq!(std::fs::read_to_string(real.join(r"SKSE\Plugins\BSAMemoryMap_cache\x.decomp")).unwrap(), "cache");
        assert!(real.join(r"textures\t.dds").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn carry_over_kinds() {
        let mut set = std::collections::HashSet::new();
        set.insert(r"skse\plugins\tried".to_string());
        set.insert(r"interface\tried".to_string());
        let k = |p: &str| kind_of(p, &set);
        assert_eq!(k(r"MCM\Settings\Tried.ini"), FileKind::Settings);
        assert_eq!(k(r"SKSE\Plugins\Tried.toml"), FileKind::Settings);
        assert_eq!(k(r"interface\Tried\list.json"), FileKind::Settings, "next to the set's own files");
        assert_eq!(k(r"interface\Other\list.json"), FileKind::Other);
        assert_eq!(k(r"SKSE\Plugins\StorageUtilData\Lunaris.json"), FileKind::SaveData);
        assert_eq!(k(r"SKSE\Plugins\Tried.log"), FileKind::Log);
        assert_eq!(k(r"SKSE\Plugins\BSAMemoryMap_cache\Skyrim - Textures0.bsa.decomp"), FileKind::Cache);
        assert_eq!(k(r"CellOffsets\x.fco"), FileKind::Cache);
        assert_eq!(k(r"ShaderCache\a.bin"), FileKind::Cache);
        assert_eq!(k(r"textures\new.dds"), FileKind::Other);
    }
}
