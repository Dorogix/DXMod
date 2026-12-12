//! Loose-file conflict index of the virtual Data folder (MO2's `DirectoryEntry` /
//! `FileEntry::addOrigin`, loose files only, which is what usvfs serves when
//! `archive_parsing_experimental` is off).
//!
//! Every origin (game Data, enabled mods ascending, overwrite) is walked in parallel;
//! the merge interns directories and files case-insensitively. Per file the origins
//! providing it are kept sorted by priority (the last one wins), in one flat CSR
//! array of `u32` origin ids. Names live in a single string arena.

use std::path::PathBuf;
use std::time::Instant;

use hashbrown::HashTable;
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde::{Serialize, Serializer};

use crate::instance::Instance;
use crate::profile::LoadedProfile;
use crate::text::{eq_fold, fold_case};
use crate::vfs::{Origin, OriginId, RootFile, profile_origins, walk_options};
use crate::walk::{TreeScan, WalkOptions, path_hash, scan_tree};

#[derive(Debug, Clone, Copy)]
struct NameRec {
    /// Parent directory (for files: their directory).
    parent: u32,
    off: u32,
    len: u32,
}

/// Size and last write time of one copy of a file (one origin), read in the walk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMeta {
    /// Bytes.
    pub size: u64,
    /// Last write time, milliseconds since the Unix epoch (0 when unknown).
    pub mtime_ms: i64,
}

/// Per-origin conflict counters (MO2's conflict flags).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginStats {
    /// Loose files this origin provides.
    pub file_count: u32,
    /// Files where this origin wins over at least one other origin.
    pub overwrites_count: u32,
    /// Files where another origin wins over this one.
    pub overwritten_count: u32,
    /// Every file is overwritten (MO2's "redundant" mod).
    pub fully_overwritten: bool,
}

/// How the index was built.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildStats {
    /// Parallel directory walk.
    pub walk_ms: f64,
    /// Interning, sorting and counting.
    pub merge_ms: f64,
    /// Whole build.
    pub total_ms: f64,
    /// Number of origins.
    pub origins: usize,
    /// (file, origin) pairs: every loose file of every origin.
    pub entries: usize,
    /// Distinct virtual paths.
    pub unique_files: usize,
    /// Distinct virtual directories.
    pub dirs: usize,
    /// Files provided by more than one origin.
    pub conflicted_files: usize,
    /// Approximate heap size of the finished index.
    pub memory_bytes: usize,
    /// Directories that could not be read.
    pub unreadable_dirs: usize,
}

/// Who provides one virtual file.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileProviders {
    /// Relative path with `\` separators: folders in the case first seen, the file
    /// name in the case of the winning copy.
    pub path: String,
    /// Winning origin.
    pub winner: OriginId,
    /// Winning origin's name.
    pub winner_name: String,
    /// Physical path of the winning copy.
    pub physical_path: PathBuf,
    /// Overwritten origins, ascending priority.
    pub losers: Vec<OriginId>,
}

/// A conflicting file seen from one origin.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictFile {
    /// Relative path (original case, `\` separators).
    pub path: String,
    /// The other origins: the ones overwritten (for [`ConflictIndex::overwrites`]) or
    /// the winner (for [`ConflictIndex::overwritten_by`]).
    pub others: Vec<OriginId>,
}

/// Number of files shared with another origin.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginFileCount {
    /// The other origin.
    pub origin: OriginId,
    /// Its name.
    pub name: String,
    /// Files involved.
    pub files: u32,
}

/// Conflicts of one origin, grouped by the other origin.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginConflicts {
    /// Origins this one overwrites (it wins), most files first.
    pub overwrites: Vec<OriginFileCount>,
    /// Origins that overwrite this one (they win), most files first.
    pub overwritten_by: Vec<OriginFileCount>,
}

/// Serializable overview of an index (what `Serialize` on the index produces).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictSummary {
    /// Build statistics.
    pub build: BuildStats,
    /// Origins, lowest priority first.
    pub origins: Vec<Origin>,
    /// Stats per origin (same order).
    pub stats: Vec<OriginStats>,
}

/// The conflict index. Build it with [`ConflictIndex::build`] or
/// [`ConflictIndex::for_profile`].
pub struct ConflictIndex {
    origins: Vec<Origin>,
    names: String,
    dirs: Vec<NameRec>,
    dir_lookup: FxHashMap<Box<str>, u32>,
    files: Vec<NameRec>,
    table: HashTable<u32>,
    offsets: Vec<u32>,
    providers: Vec<OriginId>,
    /// Size and time of each provider entry (same CSR layout as `providers`).
    meta: Vec<FileMeta>,
    stats: Vec<OriginStats>,
    build: BuildStats,
    scan_errors: Vec<(PathBuf, String)>,
}

impl std::fmt::Debug for ConflictIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConflictIndex")
            .field("build", &self.build)
            .finish_non_exhaustive()
    }
}

/// Serializes as [`ConflictSummary`]; per-file data is fetched on demand.
impl Serialize for ConflictIndex {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.summary().serialize(s)
    }
}

fn push_name(arena: &mut String, name: &str) -> (u32, u32) {
    let off = arena.len() as u32;
    arena.push_str(name);
    (off, name.len() as u32)
}

fn name_of<'a>(names: &'a str, r: &NameRec) -> &'a str {
    &names[r.off as usize..(r.off + r.len) as usize]
}

/// Folded relative path of a directory, rebuilt from the tree.
fn folded_dir_path(names: &str, dirs: &[NameRec], mut dir: u32) -> String {
    let mut parts = Vec::new();
    while dir != 0 {
        let d = &dirs[dir as usize];
        parts.push(fold_case(name_of(names, d)).into_owned());
        dir = d.parent;
    }
    parts.reverse();
    parts.join("\\")
}

impl ConflictIndex {
    /// Builds the index for a profile: game Data, enabled mods, overwrite.
    pub fn for_profile(instance: &Instance, profile: &LoadedProfile) -> ConflictIndex {
        Self::build(profile_origins(instance, profile), &walk_options(instance))
    }

    /// Builds the index over `origins` (lowest priority first).
    pub fn build(origins: Vec<Origin>, opts: &WalkOptions) -> ConflictIndex {
        let start = Instant::now();
        let scans: Vec<TreeScan> = origins
            .par_iter()
            .map(|o| scan_tree(&o.path, opts))
            .collect();
        let walk_ms = start.elapsed().as_secs_f64() * 1000.0;

        let merge_start = Instant::now();
        let entries: usize = scans.iter().map(|s| s.files.len()).sum();
        let dir_estimate: usize = scans.iter().map(|s| s.dirs.len()).max().unwrap_or(1);

        let mut names = String::new();
        let mut dirs: Vec<NameRec> = vec![NameRec {
            parent: 0,
            off: 0,
            len: 0,
        }];
        let mut dir_lookup: FxHashMap<Box<str>, u32> = FxHashMap::default();
        dir_lookup.reserve(dir_estimate * 2);
        let mut files: Vec<NameRec> = Vec::new();
        let mut table: HashTable<u32> = HashTable::with_capacity(entries);
        let mut entry_files: Vec<u32> = Vec::with_capacity(entries);
        let mut entry_meta: Vec<FileMeta> = Vec::with_capacity(entries);
        let mut origin_starts: Vec<usize> = Vec::with_capacity(origins.len() + 1);
        let mut last_origin: Vec<u32> = Vec::new();
        let mut scan_errors = Vec::new();

        for (oid, mut scan) in scans.into_iter().enumerate() {
            let oid = oid as u32;
            origin_starts.push(entry_files.len());
            scan_errors.append(&mut scan.errors);

            let mut local_to_global: Vec<u32> = Vec::with_capacity(scan.dirs.len());
            for (i, d) in scan.dirs.iter().enumerate() {
                if i == 0 {
                    local_to_global.push(0);
                    continue;
                }
                let g = match dir_lookup.get(d.folded_path.as_str()) {
                    Some(&g) => g,
                    None => {
                        let (off, len) = push_name(&mut names, scan.name(d.name));
                        let g = dirs.len() as u32;
                        dirs.push(NameRec {
                            parent: local_to_global[d.parent as usize],
                            off,
                            len,
                        });
                        dir_lookup.insert(d.folded_path.as_str().into(), g);
                        g
                    }
                };
                local_to_global.push(g);
            }

            for f in &scan.files {
                let dir = local_to_global[f.dir as usize];
                let name = scan.name(f.name);
                let found = table
                    .find(f.hash, |&id| {
                        let r = &files[id as usize];
                        r.parent == dir && eq_fold(name_of(&names, r), name)
                    })
                    .copied();
                let id = match found {
                    Some(id) => {
                        // Keep the spelling of the highest-priority copy (the one
                        // that is served), e.g. for plugin names in plugins.txt.
                        if name_of(&names, &files[id as usize]) != name {
                            let (off, len) = push_name(&mut names, name);
                            let r = &mut files[id as usize];
                            r.off = off;
                            r.len = len;
                        }
                        id
                    }
                    None => {
                        let (off, len) = push_name(&mut names, name);
                        let id = files.len() as u32;
                        files.push(NameRec {
                            parent: dir,
                            off,
                            len,
                        });
                        last_origin.push(u32::MAX);
                        // Capacity was reserved for every entry, so this never rehashes;
                        // the hasher is still exact in case it does.
                        table.insert_unique(f.hash, id, |&other| {
                            let r = &files[other as usize];
                            path_hash(
                                &folded_dir_path(&names, &dirs, r.parent),
                                &fold_case(name_of(&names, r)),
                            )
                        });
                        id
                    }
                };
                // A case-sensitive folder could list the same name twice.
                if last_origin[id as usize] == oid {
                    continue;
                }
                last_origin[id as usize] = oid;
                entry_files.push(id);
                entry_meta.push(FileMeta {
                    size: f.size,
                    mtime_ms: f.mtime_ms,
                });
            }
        }
        origin_starts.push(entry_files.len());
        drop(last_origin);

        // CSR: providers of each file, ascending origin (= priority) order.
        let n_files = files.len();
        let mut offsets = vec![0u32; n_files + 1];
        for &id in &entry_files {
            offsets[id as usize + 1] += 1;
        }
        for i in 0..n_files {
            offsets[i + 1] += offsets[i];
        }
        let mut cursor: Vec<u32> = offsets[..n_files].to_vec();
        let mut providers = vec![0u32; entry_files.len()];
        let mut meta = vec![FileMeta::default(); entry_files.len()];
        for oid in 0..origins.len() {
            for k in origin_starts[oid]..origin_starts[oid + 1] {
                let c = &mut cursor[entry_files[k] as usize];
                providers[*c as usize] = oid as u32;
                meta[*c as usize] = entry_meta[k];
                *c += 1;
            }
        }
        drop(cursor);
        drop(entry_files);
        drop(entry_meta);

        let mut stats = vec![OriginStats::default(); origins.len()];
        let mut conflicted = 0usize;
        for id in 0..n_files {
            let p = &providers[offsets[id] as usize..offsets[id + 1] as usize];
            for &o in p {
                stats[o as usize].file_count += 1;
            }
            if let Some((&winner, losers)) = p.split_last()
                && !losers.is_empty()
            {
                conflicted += 1;
                stats[winner as usize].overwrites_count += 1;
                for &o in losers {
                    stats[o as usize].overwritten_count += 1;
                }
            }
        }
        for s in &mut stats {
            s.fully_overwritten = s.file_count > 0 && s.overwritten_count == s.file_count;
        }

        names.shrink_to_fit();
        let mut index = ConflictIndex {
            build: BuildStats {
                walk_ms,
                merge_ms: merge_start.elapsed().as_secs_f64() * 1000.0,
                total_ms: 0.0,
                origins: origins.len(),
                entries: providers.len(),
                unique_files: n_files,
                dirs: dirs.len(),
                conflicted_files: conflicted,
                memory_bytes: 0,
                unreadable_dirs: scan_errors.len(),
            },
            origins,
            names,
            dirs,
            dir_lookup,
            files,
            table,
            offsets,
            providers,
            meta,
            stats,
            scan_errors,
        };
        index.build.memory_bytes = index.memory_bytes();
        index.build.total_ms = start.elapsed().as_secs_f64() * 1000.0;
        index
    }

    /// Approximate heap usage of the index.
    pub fn memory_bytes(&self) -> usize {
        use std::mem::size_of;
        let dir_keys: usize = self.dir_lookup.keys().map(|k| k.len()).sum();
        self.names.capacity()
            + self.dirs.capacity() * size_of::<NameRec>()
            + self.dir_lookup.capacity() * (size_of::<(Box<str>, u32)>() + 1)
            + dir_keys
            + self.files.capacity() * size_of::<NameRec>()
            + self.table.capacity() * (size_of::<u32>() + 1)
            + self.offsets.capacity() * size_of::<u32>()
            + self.providers.capacity() * size_of::<u32>()
            + self.meta.capacity() * size_of::<FileMeta>()
            + self.stats.capacity() * size_of::<OriginStats>()
    }

    /// Origins, lowest priority first.
    pub fn origins(&self) -> &[Origin] {
        &self.origins
    }

    /// Finds an origin by name (case-insensitive).
    pub fn origin_id(&self, name: &str) -> Option<OriginId> {
        self.origins
            .iter()
            .position(|o| eq_fold(&o.name, name))
            .map(|i| i as OriginId)
    }

    /// Counters of one origin.
    pub fn stats(&self, origin: OriginId) -> OriginStats {
        self.stats.get(origin as usize).copied().unwrap_or_default()
    }

    /// Counters of all origins (same order as [`Self::origins`]).
    pub fn all_stats(&self) -> &[OriginStats] {
        &self.stats
    }

    /// Build statistics.
    pub fn build_stats(&self) -> &BuildStats {
        &self.build
    }

    /// Directories that could not be read during the walk.
    pub fn scan_errors(&self) -> &[(PathBuf, String)] {
        &self.scan_errors
    }

    /// Number of distinct virtual files.
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Serializable overview.
    pub fn summary(&self) -> ConflictSummary {
        ConflictSummary {
            build: self.build.clone(),
            origins: self.origins.clone(),
            stats: self.stats.clone(),
        }
    }

    fn providers_of(&self, id: usize) -> &[OriginId] {
        &self.providers[self.offsets[id] as usize..self.offsets[id + 1] as usize]
    }

    fn dir_path(&self, mut dir: u32) -> String {
        let mut parts: Vec<&str> = Vec::new();
        while dir != 0 {
            let d = &self.dirs[dir as usize];
            parts.push(name_of(&self.names, d));
            dir = d.parent;
        }
        parts.reverse();
        parts.join("\\")
    }

    fn file_path(&self, id: usize) -> String {
        let r = &self.files[id];
        let name = name_of(&self.names, r);
        if r.parent == 0 {
            name.to_string()
        } else {
            format!("{}\\{}", self.dir_path(r.parent), name)
        }
    }

    fn lookup(&self, rel_path: &str) -> Option<usize> {
        let norm = rel_path.replace('/', "\\");
        let norm = norm.trim_matches('\\');
        let (dir_part, name) = match norm.rsplit_once('\\') {
            Some((d, n)) => (d, n),
            None => ("", norm),
        };
        let folded_dir = fold_case(dir_part);
        let dir = if folded_dir.is_empty() {
            0
        } else {
            *self.dir_lookup.get(folded_dir.as_ref())?
        };
        let hash = path_hash(&folded_dir, &fold_case(name));
        self.table
            .find(hash, |&id| {
                let r = &self.files[id as usize];
                r.parent == dir && eq_fold(name_of(&self.names, r), name)
            })
            .map(|&id| id as usize)
    }

    /// Who provides `rel_path` (relative to Data, `\` or `/`, any case).
    pub fn who_provides(&self, rel_path: &str) -> Option<FileProviders> {
        let id = self.lookup(rel_path)?;
        let p = self.providers_of(id);
        let (&winner, losers) = p.split_last()?;
        let path = self.file_path(id);
        let origin = &self.origins[winner as usize];
        Some(FileProviders {
            physical_path: origin.path.join(&path),
            winner,
            winner_name: origin.name.clone(),
            losers: losers.to_vec(),
            path,
        })
    }

    /// Every origin providing `rel_path`, ascending priority (the last one wins). Cheaper
    /// than [`Self::who_provides`]: nothing is allocated.
    pub fn providers(&self, rel_path: &str) -> Option<&[OriginId]> {
        let id = self.lookup(rel_path)?;
        Some(self.providers_of(id))
    }

    /// The origin that wins `rel_path`.
    pub fn winner(&self, rel_path: &str) -> Option<OriginId> {
        self.providers(rel_path)?.last().copied()
    }

    /// Virtual paths (relative, `\`, original case) longer than `max` UTF-16 units, with their
    /// winning origin. Path lengths are computed per folder, so only long paths are built.
    pub fn long_paths(&self, max: usize) -> Vec<(String, OriginId)> {
        let units = |s: &str| {
            if s.is_ascii() {
                s.len()
            } else {
                s.encode_utf16().count()
            }
        };
        // Folders are interned parent first, so one forward pass gives every length.
        let mut dir_len = vec![0usize; self.dirs.len()];
        for i in 1..self.dirs.len() {
            let d = &self.dirs[i];
            let own = units(name_of(&self.names, d));
            dir_len[i] = if d.parent == 0 {
                own
            } else {
                dir_len[d.parent as usize] + 1 + own
            };
        }
        let mut out = Vec::new();
        for (id, r) in self.files.iter().enumerate() {
            let parent = dir_len[r.parent as usize];
            let len = if r.parent == 0 { 0 } else { parent + 1 } + units(name_of(&self.names, r));
            if len > max
                && let Some(&w) = self.providers_of(id).last()
            {
                out.push((self.file_path(id), w));
            }
        }
        out
    }

    /// Files where `origin` wins over others; `others` are the overwritten origins.
    pub fn overwrites(&self, origin: OriginId) -> Vec<ConflictFile> {
        (0..self.files.len())
            .filter_map(|id| {
                let p = self.providers_of(id);
                let (&winner, losers) = p.split_last()?;
                (winner == origin && !losers.is_empty()).then(|| ConflictFile {
                    path: self.file_path(id),
                    others: losers.to_vec(),
                })
            })
            .collect()
    }

    /// Files of `origin` that another origin overwrites; `others` is the winner.
    pub fn overwritten_by(&self, origin: OriginId) -> Vec<ConflictFile> {
        (0..self.files.len())
            .filter_map(|id| {
                let p = self.providers_of(id);
                let (&winner, losers) = p.split_last()?;
                losers.contains(&origin).then(|| ConflictFile {
                    path: self.file_path(id),
                    others: vec![winner],
                })
            })
            .collect()
    }

    /// Conflicts of `origin` grouped by the other origin.
    pub fn origin_conflicts(&self, origin: OriginId) -> OriginConflicts {
        let mut over: FxHashMap<OriginId, u32> = FxHashMap::default();
        let mut under: FxHashMap<OriginId, u32> = FxHashMap::default();
        for id in 0..self.files.len() {
            let p = self.providers_of(id);
            if p.len() < 2 || !p.contains(&origin) {
                continue;
            }
            let (&winner, losers) = p.split_last().expect("len >= 2");
            if winner == origin {
                for &l in losers {
                    *over.entry(l).or_default() += 1;
                }
            } else {
                *under.entry(winner).or_default() += 1;
            }
        }
        let to_list = |m: FxHashMap<OriginId, u32>| {
            let mut v: Vec<OriginFileCount> = m
                .into_iter()
                .map(|(o, files)| OriginFileCount {
                    origin: o,
                    name: self.origins[o as usize].name.clone(),
                    files,
                })
                .collect();
            v.sort_by(|a, b| b.files.cmp(&a.files).then(a.origin.cmp(&b.origin)));
            v
        };
        OriginConflicts {
            overwrites: to_list(over),
            overwritten_by: to_list(under),
        }
    }

    /// Calls `f` with the providers of every file that more than one origin provides,
    /// ascending priority (the last one wins). One pass over the whole index, for
    /// analyses of the full list such as the smart sort.
    pub fn for_each_conflict(&self, mut f: impl FnMut(&[OriginId])) {
        for id in 0..self.files.len() {
            let p = self.providers_of(id);
            if p.len() > 1 {
                f(p);
            }
        }
    }

    /// Files at the root of the virtual Data folder with their winning origin.
    pub fn root_files(&self) -> Vec<RootFile> {
        let mut out: Vec<RootFile> = (0..self.files.len())
            .filter(|&id| self.files[id].parent == 0)
            .filter_map(|id| {
                let winner = *self.providers_of(id).last()?;
                let name = name_of(&self.names, &self.files[id]).to_string();
                Some(RootFile {
                    path: self.origins[winner as usize].path.join(&name),
                    origin: winner,
                    name,
                })
            })
            .collect();
        out.sort_by(|a, b| crate::text::cmp_fold(&a.name, &b.name));
        out
    }

    /// Origins sorted by the number of files they overwrite (descending), with stats.
    pub fn top_overwriters(&self, n: usize) -> Vec<(OriginId, OriginStats)> {
        let mut v: Vec<(OriginId, OriginStats)> = self
            .stats
            .iter()
            .enumerate()
            .map(|(i, s)| (i as OriginId, *s))
            .collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.1.overwrites_count));
        v.truncate(n);
        v
    }

    // ------------------------------------------------------------------ raw view
    // Ids for consumers that build their own structures on top of the index (the «Виртуальный
    // Data» explorer): folder ids `0..dir_count()` (0 = the Data root, parents before children),
    // file ids `0..file_count()`.

    /// Number of folders, the Data root (id 0) included.
    pub fn dir_count(&self) -> usize {
        self.dirs.len()
    }

    /// Parent folder of a folder (the root is its own parent).
    pub fn dir_parent(&self, dir: u32) -> u32 {
        self.dirs[dir as usize].parent
    }

    /// Folder name in the case first seen (`""` for the root).
    pub fn dir_name(&self, dir: u32) -> &str {
        name_of(&self.names, &self.dirs[dir as usize])
    }

    /// Relative path of a folder (`""` for the root).
    pub fn dir_rel_path(&self, dir: u32) -> String {
        self.dir_path(dir)
    }

    /// Folder of a file.
    pub fn file_parent(&self, file: u32) -> u32 {
        self.files[file as usize].parent
    }

    /// File name in the winner's case.
    pub fn file_name(&self, file: u32) -> &str {
        name_of(&self.names, &self.files[file as usize])
    }

    /// Relative path of a file.
    pub fn file_rel_path(&self, file: u32) -> String {
        self.file_path(file as usize)
    }

    /// Providers of a file, ascending priority (the last one wins).
    pub fn file_providers(&self, file: u32) -> &[OriginId] {
        self.providers_of(file as usize)
    }

    /// Size and time of each copy of a file, aligned with [`Self::file_providers`].
    pub fn file_metas(&self, file: u32) -> &[FileMeta] {
        let id = file as usize;
        &self.meta[self.offsets[id] as usize..self.offsets[id + 1] as usize]
    }

    /// Folder id of a relative folder path (any case, `\` or `/`; `""` = the root).
    pub fn find_dir(&self, rel_path: &str) -> Option<u32> {
        let norm = rel_path.replace('/', "\\");
        let folded = fold_case(norm.trim_matches('\\'));
        if folded.is_empty() {
            return Some(0);
        }
        self.dir_lookup.get(folded.as_ref()).copied()
    }

    /// File id of a relative path (any case, `\` or `/`).
    pub fn find_file(&self, rel_path: &str) -> Option<u32> {
        self.lookup(rel_path).map(|id| id as u32)
    }

    /// File id of `name` in folder `dir`, whose folded path is `folded_dir` (as built by
    /// [`crate::text::fold_case`] over the relative folder path): no path is rebuilt.
    pub fn find_in_dir(&self, dir: u32, folded_dir: &str, name: &str) -> Option<u32> {
        let hash = path_hash(folded_dir, &fold_case(name));
        self.table
            .find(hash, |&id| {
                let r = &self.files[id as usize];
                r.parent == dir && eq_fold(name_of(&self.names, r), name)
            })
            .copied()
    }

    /// Lists every virtual file path (original case); mainly for debugging.
    pub fn par_paths(&self) -> Vec<String> {
        (0..self.files.len())
            .into_par_iter()
            .map(|id| self.file_path(id))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::testutil::TempDir;
    use crate::vfs::OriginKind;

    fn origin(t: &TempDir, name: &str, kind: OriginKind) -> Origin {
        Origin {
            name: name.into(),
            kind,
            path: t.path().join(name),
            mod_priority: None,
        }
    }

    #[test]
    fn winner_is_highest_priority_case_insensitive() {
        let t = TempDir::new("conflicts");
        t.write("Data/Skyrim.esm", "");
        t.write("Data/textures/sky.dds", "vanilla");
        t.write("ModA/meta.ini", "[General]");
        t.write("ModA/Textures/Sky.DDS", "a");
        t.write("ModA/textures/only_a.dds", "a");
        t.write("ModA/scripts/x.pex", "a");
        t.write("ModB/TEXTURES/sky.dds", "b");
        t.write("ModB/scripts/X.PEX", "b");
        t.write("ModB/readme.txt", "b");
        t.write("ModC/scripts/X.Pex", "c");
        t.write("ModC/scripts/hidden.pex.mohidden", "c");
        t.write("Overwrite/textures/sky.dds", "ow");
        let origins = vec![
            origin(&t, "Data", OriginKind::GameData),
            origin(&t, "ModA", OriginKind::Mod),
            origin(&t, "ModB", OriginKind::Mod),
            origin(&t, "ModC", OriginKind::Mod),
            origin(&t, "Overwrite", OriginKind::Overwrite),
        ];
        let idx = ConflictIndex::build(origins, &WalkOptions::default());
        let b = idx.build_stats();
        assert_eq!(b.unique_files, 4, "esm, sky.dds, only_a.dds, x.pex");
        assert_eq!(b.entries, 9);
        assert_eq!(b.conflicted_files, 2);

        let sky = idx.who_provides("textures/SKY.dds").unwrap();
        assert_eq!(sky.winner_name, "Overwrite");
        assert_eq!(sky.losers, [0, 1, 2]);
        assert_eq!(
            sky.path, "textures\\sky.dds",
            "folder as first seen, name as the winner"
        );
        assert!(sky.physical_path.ends_with("Overwrite\\textures\\sky.dds"));

        let pex = idx.who_provides("Scripts\\x.pex").unwrap();
        assert_eq!(pex.winner, 3);
        assert_eq!(pex.path, "scripts\\X.Pex", "winner's spelling");
        assert_eq!(pex.losers, [1, 2]);
        assert!(
            idx.who_provides("meta.ini").is_none(),
            "root meta.ini skipped"
        );
        assert!(idx.who_provides("readme.txt").is_none());
        assert!(idx.who_provides("scripts\\hidden.pex.mohidden").is_none());
        assert!(idx.who_provides("nope\\x.pex").is_none());

        let a = idx.stats(1);
        assert_eq!(
            (a.file_count, a.overwrites_count, a.overwritten_count),
            (3, 0, 2)
        );
        assert!(!a.fully_overwritten);
        let bstats = idx.stats(2);
        assert_eq!((bstats.file_count, bstats.overwritten_count), (2, 2));
        assert!(bstats.fully_overwritten);
        let c = idx.stats(3);
        assert_eq!(
            (c.file_count, c.overwrites_count, c.overwritten_count),
            (1, 1, 0)
        );
        assert_eq!(idx.stats(4).overwrites_count, 1);

        let over = idx.overwrites(3);
        assert_eq!(over.len(), 1);
        assert_eq!(over[0].others, [1, 2]);
        let under = idx.overwritten_by(1);
        assert_eq!(under.len(), 2);
        let grouped = idx.origin_conflicts(1);
        assert!(grouped.overwrites.is_empty());
        assert_eq!(grouped.overwritten_by.len(), 2);
        assert_eq!(idx.origin_id("modb"), Some(2));
        let mut conflicts: Vec<Vec<OriginId>> = Vec::new();
        idx.for_each_conflict(|p| conflicts.push(p.to_vec()));
        conflicts.sort();
        assert_eq!(conflicts, [vec![0, 1, 2, 4], vec![1, 2, 3]]);

        assert_eq!(idx.winner("scripts/x.pex"), Some(3));
        assert_eq!(idx.providers("Scripts\\X.pex"), Some(&[1u32, 2, 3][..]));
        assert_eq!(idx.winner("nope.txt"), None);
        let mut long = idx.long_paths(14);
        long.sort();
        assert_eq!(
            long,
            [
                ("textures\\only_a.dds".to_string(), 1),
                ("textures\\sky.dds".to_string(), 4)
            ]
        );
        assert!(idx.long_paths(100).is_empty());

        let roots = idx.root_files();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].name, "Skyrim.esm");
        assert!(idx.memory_bytes() > 0);
        let json = serde_json::to_value(&idx).unwrap();
        assert_eq!(json["build"]["uniqueFiles"], 4);
    }

    #[test]
    fn raw_view_sizes_and_times() {
        let t = TempDir::new("conflicts-raw");
        t.write("Data/textures/sky.dds", "vanilla");
        t.write("ModA/Textures/Sky.DDS", "a");
        t.write("ModB/textures/SUB/x.nif", "bb");
        t.write("Overwrite/textures/sky.dds", "ow");
        let origins = vec![
            origin(&t, "Data", OriginKind::GameData),
            origin(&t, "ModA", OriginKind::Mod),
            origin(&t, "ModB", OriginKind::Mod),
            origin(&t, "Overwrite", OriginKind::Overwrite),
        ];
        let idx = ConflictIndex::build(origins, &WalkOptions::default());
        let sky = idx.find_file(r"TEXTURES\sky.dds").unwrap();
        assert_eq!(idx.file_providers(sky), [0, 1, 3]);
        let sizes: Vec<u64> = idx.file_metas(sky).iter().map(|m| m.size).collect();
        assert_eq!(sizes, [7, 1, 2], "aligned with the providers");
        assert!(idx.file_metas(sky).iter().all(|m| m.mtime_ms > 1_600_000_000_000));
        let tex = idx.find_dir("Textures/").unwrap();
        assert_eq!(idx.dir_name(tex), "textures", "first spelling");
        assert_eq!(idx.dir_parent(tex), 0);
        let sub = idx.find_dir(r"textures\sub").unwrap();
        assert_eq!(idx.dir_rel_path(sub), r"textures\SUB");
        assert_eq!(idx.find_dir(""), Some(0));
        assert_eq!(idx.find_dir("nope"), None);
        let x = idx.find_in_dir(sub, r"textures\sub", "X.NIF").unwrap();
        assert_eq!(idx.file_name(x), "x.nif");
        assert_eq!(idx.file_parent(x), sub);
        assert_eq!(idx.file_rel_path(x), r"textures\SUB\x.nif");
        assert_eq!(idx.find_in_dir(sub, r"textures\sub", "y.nif"), None);
        assert_eq!(idx.dir_count(), 3);
    }
}
