//! Directory walker producing a compact listing of one origin (a mod folder, the
//! game's Data folder or overwrite), used by the conflict index.
//!
//! Names are stored once in a per-scan arena; each file carries a hash of its
//! case-folded relative path so the (sequential) merge step only does table lookups.

use std::hash::Hasher;
use std::path::{Path, PathBuf};

use rustc_hash::FxHasher;
use serde::Serialize;

use crate::text::fold_case;

/// Filters applied while walking, mirroring usvfs (`skip_file_suffixes`,
/// `skip_directories`) and MO2's `DirectoryRefresher::cleanStructure`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WalkOptions {
    /// Case-folded file-name suffixes to skip (default `.mohidden`).
    pub skip_file_suffixes: Vec<String>,
    /// Case-folded directory names to skip anywhere (default `.git`).
    pub skip_directories: Vec<String>,
    /// Skip `meta.ini` and `readme.txt` files and the `fomod` folder at the origin
    /// root, as MO2's conflict view does.
    pub clean_root: bool,
}

impl Default for WalkOptions {
    fn default() -> Self {
        WalkOptions {
            skip_file_suffixes: vec![".mohidden".into()],
            skip_directories: vec![".git".into()],
            clean_root: true,
        }
    }
}

impl WalkOptions {
    /// Options from instance settings (suffixes and directory names are folded).
    pub fn from_settings(suffixes: &[String], dirs: &[String]) -> WalkOptions {
        WalkOptions {
            skip_file_suffixes: suffixes.iter().map(|s| fold_case(s).into_owned()).collect(),
            skip_directories: dirs.iter().map(|s| fold_case(s).into_owned()).collect(),
            clean_root: true,
        }
    }

    fn skip_file(&self, folded: &str, at_root: bool) -> bool {
        (self.clean_root && at_root && (folded == "meta.ini" || folded == "readme.txt"))
            || self
                .skip_file_suffixes
                .iter()
                .any(|s| folded.ends_with(s.as_str()))
    }

    fn skip_dir(&self, folded: &str, at_root: bool) -> bool {
        (self.clean_root && at_root && folded == "fomod")
            || self.skip_directories.iter().any(|s| s == folded)
    }
}

/// A directory in a scan. Index 0 is the origin root.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanDir {
    /// Parent directory index (root points to itself).
    pub parent: u32,
    /// Name range in the arena.
    pub name: (u32, u32),
    /// Case-folded relative path with `\` separators (`""` for the root).
    pub folded_path: String,
}

/// A file in a scan.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ScanFile {
    /// Directory index.
    pub dir: u32,
    /// Name range in the arena.
    pub name: (u32, u32),
    /// [`path_hash`] of the folded relative path.
    pub hash: u64,
    /// Size in bytes (0 when unknown).
    pub size: u64,
    /// Last write time, milliseconds since the Unix epoch (0 when unknown).
    pub mtime_ms: i64,
}

/// Size and last write time of a directory entry. On Windows `DirEntry::metadata` comes from
/// the directory listing itself (no extra system call); a symbolic link is followed.
fn entry_meta(entry: &std::fs::DirEntry, symlink: bool) -> (u64, i64) {
    let meta = if symlink {
        std::fs::metadata(entry.path())
    } else {
        entry.metadata()
    };
    let Ok(m) = meta else {
        return (0, 0);
    };
    let mtime = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    (m.len(), mtime)
}

/// The listing of one origin.
#[derive(Debug, Default, Serialize)]
pub struct TreeScan {
    /// Directories, parents before children.
    pub dirs: Vec<ScanDir>,
    /// Files.
    pub files: Vec<ScanFile>,
    /// Concatenated original-case names.
    pub arena: String,
    /// Directories that could not be read.
    pub errors: Vec<(PathBuf, String)>,
}

impl TreeScan {
    /// Original-case name for an arena range.
    pub fn name(&self, r: (u32, u32)) -> &str {
        &self.arena[r.0 as usize..(r.0 + r.1) as usize]
    }
}

/// Hash of a relative path from its folded directory path and folded file name.
/// Used both when scanning and when looking paths up.
pub fn path_hash(folded_dir: &str, folded_name: &str) -> u64 {
    let mut h = FxHasher::default();
    h.write(folded_dir.as_bytes());
    h.write_u8(b'\\');
    h.write(folded_name.as_bytes());
    // FxHasher's low bits are weak for table indexing; mix them.
    let x = h.finish();
    (x ^ (x >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9) ^ (x >> 32)
}

fn push_name(arena: &mut String, name: &str) -> (u32, u32) {
    let off = arena.len() as u32;
    arena.push_str(name);
    (off, name.len() as u32)
}

/// Walks `root` recursively. A missing root yields an empty scan (no error).
pub fn scan_tree(root: &Path, opts: &WalkOptions) -> TreeScan {
    let mut scan = TreeScan {
        dirs: vec![ScanDir {
            parent: 0,
            name: (0, 0),
            folded_path: String::new(),
        }],
        ..TreeScan::default()
    };
    if !root.is_dir() {
        return scan;
    }
    let mut stack: Vec<(u32, PathBuf)> = vec![(0, root.to_path_buf())];
    while let Some((dir_idx, path)) = stack.pop() {
        let rd = match std::fs::read_dir(&path) {
            Ok(rd) => rd,
            Err(e) => {
                scan.errors.push((path, e.to_string()));
                continue;
            }
        };
        let at_root = dir_idx == 0;
        for entry in rd {
            let Ok(entry) = entry else { continue };
            let Ok(ft) = entry.file_type() else { continue };
            let os_name = entry.file_name();
            let name = os_name.to_string_lossy();
            let folded = fold_case(&name);
            let is_dir = if ft.is_symlink() {
                entry.path().is_dir()
            } else {
                ft.is_dir()
            };
            if is_dir {
                if opts.skip_dir(&folded, at_root) {
                    continue;
                }
                let parent_path = &scan.dirs[dir_idx as usize].folded_path;
                let folded_path = if parent_path.is_empty() {
                    folded.into_owned()
                } else {
                    format!("{parent_path}\\{folded}")
                };
                let name_range = push_name(&mut scan.arena, &name);
                let idx = scan.dirs.len() as u32;
                scan.dirs.push(ScanDir {
                    parent: dir_idx,
                    name: name_range,
                    folded_path,
                });
                stack.push((idx, entry.path()));
            } else {
                if opts.skip_file(&folded, at_root) {
                    continue;
                }
                let hash = path_hash(&scan.dirs[dir_idx as usize].folded_path, &folded);
                let name_range = push_name(&mut scan.arena, &name);
                let (size, mtime_ms) = entry_meta(&entry, ft.is_symlink());
                scan.files.push(ScanFile {
                    dir: dir_idx,
                    name: name_range,
                    hash,
                    size,
                    mtime_ms,
                });
            }
        }
    }
    scan
}

/// Lists the files (not folders) directly in `root`, with the same filters.
pub fn scan_root_files(root: &Path, opts: &WalkOptions) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    rd.flatten()
        .filter(|e| {
            e.file_type()
                .is_ok_and(|t| t.is_file() || (t.is_symlink() && e.path().is_file()))
        })
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !opts.skip_file(&fold_case(n), true))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::testutil::TempDir;

    #[test]
    fn walk_applies_filters() {
        let t = TempDir::new("walk");
        t.write("meta.ini", "");
        t.write("ReadMe.txt", "");
        t.write("Plugin.esp", "");
        t.write("textures/a.dds", "");
        t.write("textures/b.dds.mohidden", "");
        t.write("textures/sub/meta.ini", "");
        t.write(".git/config", "");
        t.write("fomod/ModuleConfig.xml", "");
        t.write("Sub/.GIT/x", "");
        let scan = scan_tree(t.path(), &WalkOptions::default());
        let mut paths: Vec<String> = scan
            .files
            .iter()
            .map(|f| {
                let d = &scan.dirs[f.dir as usize].folded_path;
                let n = scan.name(f.name);
                if d.is_empty() {
                    n.to_string()
                } else {
                    format!("{d}\\{n}")
                }
            })
            .collect();
        paths.sort();
        assert_eq!(
            paths,
            ["Plugin.esp", "textures\\a.dds", "textures\\sub\\meta.ini"]
        );
        assert!(scan.errors.is_empty());
        assert_eq!(
            path_hash("textures", "a.dds"),
            scan.files
                .iter()
                .find(|f| scan.name(f.name) == "a.dds")
                .unwrap()
                .hash
        );

        let root = scan_root_files(t.path(), &WalkOptions::default());
        assert_eq!(root, ["Plugin.esp"]);
        assert!(
            scan_tree(&t.path().join("missing"), &WalkOptions::default())
                .files
                .is_empty()
        );
    }
}
