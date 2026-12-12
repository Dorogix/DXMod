//! The virtual Data tree of one index generation: folders and files of the conflict index
//! (no second walk), plus an archive layer (the files inside the archives the game loads).
//!
//! Ids: folders `0..dirs()` — the index's folders first (0 = the Data root), then folders that
//! exist only in archives; files `0..files()` — the index's files first, then files that exist
//! only in archives. Parents always have smaller ids than their children.
//!
//! Children are kept per folder in name order (case-insensitive), folder totals per source
//! (all / loose / archives). A counted «conflict» (folder totals, «Только конфликты», the status)
//! is, as in MO2 and the design note, a path with two or more LOOSE copies (the mod lower in the
//! list wins). Overlaps with archives are shown on the file (`over-archive`: a loose file always
//! wins, by design; `archives`: the archive loaded later wins) but counted only in the
//! «archives» view, where a conflict is two or more archive copies (on the owner's build mostly
//! the EN/RU voice packs: counting them in the main view would bury the 41 669 real ones).

use std::cmp::Ordering;
use std::hash::Hasher;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use doryx_core::text::fold_case;
use doryx_core::{ConflictIndex, FileMeta, OriginKind};
use doryx_insight::bsa::BsaDirectory;
use hashbrown::HashTable;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHasher};

use super::model::*;

/// One archive the game loads, in load order.
#[derive(Debug, Clone)]
pub struct ArchiveInfo {
    /// File name at the Data root (the winning copy's spelling).
    pub name: String,
    /// Physical path of the winning copy.
    pub path: PathBuf,
    /// Index origin providing the archive file.
    pub origin: u32,
    /// The plugin that loads it; `None` = the INI lists.
    pub loaded_by: Option<String>,
    pub len: u64,
    pub mtime_ms: i64,
    pub dir: Option<Arc<BsaDirectory>>,
    /// Russian reason when the directory could not be read.
    pub error: Option<String>,
}

/// An archive copy of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchRef {
    pub archive: u32,
    pub entry: u32,
}

/// Source modes, in [`Totals`] order.
pub fn mode_of(s: VDataSource) -> usize {
    match s {
        VDataSource::All => 0,
        VDataSource::Loose => 1,
        VDataSource::Archives => 2,
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ModeTotals {
    pub files: u32,
    pub conflicts: u32,
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Totals {
    pub m: [ModeTotals; 3],
}

impl Totals {
    fn add(&mut self, o: &Totals) {
        for i in 0..3 {
            self.m[i].files += o.m[i].files;
            self.m[i].conflicts += o.m[i].conflicts;
            self.m[i].bytes += o.m[i].bytes;
        }
    }

    fn sub(&mut self, o: &Totals) {
        for i in 0..3 {
            self.m[i].files = self.m[i].files.saturating_sub(o.m[i].files);
            self.m[i].conflicts = self.m[i].conflicts.saturating_sub(o.m[i].conflicts);
            self.m[i].bytes = self.m[i].bytes.saturating_sub(o.m[i].bytes);
        }
    }
}

/// A child in a listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Child {
    Dir(u32),
    File(u32),
}

/// Filters in a form that is cheap to test.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Filter {
    pub mode: usize,
    pub only_conflicts: bool,
    /// Origins and archives of the mod (`modId`).
    pub mod_id: Option<u32>,
    pub kinds: u16,
    /// Folded, with the dot.
    pub extensions: Vec<String>,
}

impl Filter {
    pub fn from(f: &VDataFilters) -> Filter {
        let mut extensions: Vec<String> = f
            .extensions
            .iter()
            .flatten()
            .map(|e| {
                let e = fold_case(e.trim()).into_owned();
                if e.starts_with('.') { e } else { format!(".{e}") }
            })
            .filter(|e| e.len() > 1)
            .collect();
        extensions.sort();
        extensions.dedup();
        Filter {
            mode: mode_of(f.source.unwrap_or_default()),
            only_conflicts: f.only_conflicts.unwrap_or(false),
            mod_id: f.mod_id,
            kinds: f.kinds.iter().flatten().fold(0, |m, k| m | k.bit()),
            extensions,
        }
    }

    /// Only the source and «only conflicts»: answered by the folder totals.
    fn simple(&self) -> bool {
        self.mod_id.is_none() && self.kinds == 0 && self.extensions.is_empty()
    }
}

/// Kind of a file by its extension and top folder.
pub fn kind_of(path_or_name: &str, top: Option<&str>) -> VDataFileKind {
    let name = path_or_name.rsplit(['\\', '/']).next().unwrap_or(path_or_name);
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    match ext.as_str() {
        "dds" | "tga" | "png" | "bmp" => VDataFileKind::Texture,
        "nif" | "tri" | "bto" | "btr" | "egm" => VDataFileKind::Mesh,
        "hkx" | "kf" | "hko" => VDataFileKind::Animation,
        "pex" | "psc" => VDataFileKind::Script,
        "wav" | "xwm" | "fuz" | "lip" | "mp3" | "ogg" => VDataFileKind::Sound,
        "esp" | "esm" | "esl" => VDataFileKind::Plugin,
        "bsa" | "ba2" => VDataFileKind::Archive,
        "swf" => VDataFileKind::Interface,
        _ if top.is_some_and(|t| t.eq_ignore_ascii_case("interface")) => VDataFileKind::Interface,
        _ => VDataFileKind::Other,
    }
}

/// Case-insensitive name order (ASCII fast path).
pub fn cmp_name(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        a.bytes()
            .map(|c| c.to_ascii_lowercase())
            .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
    } else {
        doryx_core::text::cmp_fold(a, b)
    }
}

fn name_hash(dir: u32, folded: &str) -> u64 {
    let mut h = FxHasher::default();
    h.write_u32(dir);
    h.write(folded.as_bytes());
    h.finish()
}

/// Splits `data` by CSR offsets and sorts each group in parallel.
fn par_sort_groups(data: &mut [u32], off: &[u32], cmp: impl Fn(u32, u32) -> Ordering + Sync) {
    let mut slices: Vec<&mut [u32]> = Vec::with_capacity(off.len());
    let mut rest = data;
    for w in off.windows(2) {
        let (a, b) = rest.split_at_mut((w[1] - w[0]) as usize);
        slices.push(a);
        rest = b;
    }
    slices
        .into_par_iter()
        .filter(|s| s.len() > 1)
        .for_each(|s| s.sort_unstable_by(|&a, &b| cmp(a, b)));
}

/// CSR (offsets, items) of `parent_of(i)` for `0..n` items over `groups` groups, in item order.
fn csr(groups: usize, items: impl Iterator<Item = (u32, u32)> + Clone) -> (Vec<u32>, Vec<u32>) {
    let mut off = vec![0u32; groups + 1];
    for (g, _) in items.clone() {
        off[g as usize + 1] += 1;
    }
    for i in 0..groups {
        off[i + 1] += off[i];
    }
    let mut cur = off[..groups].to_vec();
    let mut out = vec![0u32; off[groups] as usize];
    for (g, it) in items {
        out[cur[g as usize] as usize] = it;
        cur[g as usize] += 1;
    }
    (off, out)
}

/// The tree. Immutable once built, apart from its small caches.
pub struct VTree {
    pub generation: u64,
    pub profile: String,
    pub index: Arc<ConflictIndex>,
    /// Mod id (`ModRow.id`) of each index origin (`None` for game Data and Overwrite).
    pub origin_mod: Vec<Option<u32>>,
    /// The archive layer is part of this tree.
    pub archives_ready: bool,
    pub archives: Vec<ArchiveInfo>,
    pub not_loaded: Vec<String>,
    pub missing_in_ini: Vec<String>,
    n_idirs: u32,
    n_loose: u32,
    xdir_parent: Vec<u32>,
    xdir_name: Vec<String>,
    xdir_lookup: FxHashMap<String, u32>,
    xfile_parent: Vec<u32>,
    /// Name of an archive-only file: (archive, entry) of its first copy (no second arena).
    xfile_name: Vec<(u32, u32)>,
    sub_off: Vec<u32>,
    subs: Vec<u32>,
    file_off: Vec<u32>,
    files_csr: Vec<u32>,
    ap_off: Vec<u32>,
    ap: Vec<ArchRef>,
    totals: Vec<Totals>,
    /// The `Root` folder at the Data root (shown as the pseudo-root).
    pub root_dir: Option<u32>,
    pub built_ms: f64,
    sorted: Mutex<Vec<(SortKey, Arc<Vec<Child>>)>>,
    matches: Mutex<Vec<(Filter, Arc<Vec<u32>>)>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SortKey {
    dir: u32,
    sort: VDataSort,
    desc: bool,
    filter: Filter,
}

impl std::fmt::Debug for VTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VTree")
            .field("generation", &self.generation)
            .field("dirs", &self.dirs())
            .field("files", &self.files())
            .finish_non_exhaustive()
    }
}

/// Archive-only additions for [`VTree::assemble`].
#[derive(Default)]
struct Extra {
    xdir_parent: Vec<u32>,
    xdir_name: Vec<String>,
    xdir_lookup: FxHashMap<String, u32>,
    xfile_parent: Vec<u32>,
    /// Name of an archive-only file: (archive, entry) of its first copy (no second arena).
    xfile_name: Vec<(u32, u32)>,
    ap_off: Vec<u32>,
    ap: Vec<ArchRef>,
}

impl VTree {
    /// The loose-file tree of an index (the archive layer comes later).
    pub fn build_loose(index: Arc<ConflictIndex>, generation: u64, profile: &str, origin_mod: Vec<Option<u32>>) -> VTree {
        let n = index.file_count();
        let extra = Extra {
            ap_off: vec![0; n + 1],
            ..Extra::default()
        };
        VTree::assemble(index, generation, profile, origin_mod, extra, Vec::new(), Vec::new(), Vec::new(), false)
    }

    /// This tree plus the archive layer: `archives` in load order.
    pub fn with_archives(&self, archives: Vec<ArchiveInfo>, not_loaded: Vec<String>, missing_in_ini: Vec<String>) -> VTree {
        let index = &self.index;
        let n_idirs = index.dir_count() as u32;
        let n_loose = index.file_count() as u32;
        let mut ex = Extra::default();
        // Folder path (folded) → id, shared by all archives.
        let mut folder_ids: FxHashMap<String, u32> = FxHashMap::default();
        let mut xfiles: HashTable<u32> = HashTable::new();
        let mut pairs: Vec<(u32, ArchRef)> = Vec::new();
        for (ai, a) in archives.iter().enumerate() {
            let Some(dir) = &a.dir else { continue };
            pairs.reserve(dir.entries.len());
            let resolved: Vec<(u32, String)> = dir
                .folders
                .iter()
                .map(|f| {
                    let norm = f.trim_matches(['\\', '.']).to_string();
                    let folded = fold_case(&norm).into_owned();
                    if let Some(&id) = folder_ids.get(&folded) {
                        return (id, folded);
                    }
                    let id = resolve_folder(index, &mut ex, &norm, n_idirs);
                    folder_ids.insert(folded.clone(), id);
                    (id, folded)
                })
                .collect();
            for (ei, e) in dir.entries.iter().enumerate() {
                let (did, folded_dir) = &resolved[e.folder as usize];
                let name = dir.name(e);
                if name.is_empty() {
                    continue;
                }
                let loose = if *did < n_idirs {
                    index.find_in_dir(*did, folded_dir, name)
                } else {
                    None
                };
                let vf = match loose {
                    Some(f) => f,
                    None => {
                        let fname = fold_case(name);
                        let h = name_hash(*did, &fname);
                        let found = xfiles
                            .find(h, |&x| {
                                let x = x as usize;
                                ex.xfile_parent[x] == *did && fold_case(entry_name(&archives, ex.xfile_name[x])) == fname
                            })
                            .copied();
                        match found {
                            Some(x) => n_loose + x,
                            None => {
                                let x = ex.xfile_parent.len() as u32;
                                ex.xfile_parent.push(*did);
                                ex.xfile_name.push((ai as u32, ei as u32));
                                let (parents, names) = (&ex.xfile_parent, &ex.xfile_name);
                                xfiles.insert_unique(h, x, |&y| {
                                    name_hash(parents[y as usize], &fold_case(entry_name(&archives, names[y as usize])))
                                });
                                n_loose + x
                            }
                        }
                    }
                };
                pairs.push((
                    vf,
                    ArchRef {
                        archive: ai as u32,
                        entry: ei as u32,
                    },
                ));
            }
        }
        let total = n_loose as usize + ex.xfile_parent.len();
        // CSR by file, archives in load order; a path listed twice in one archive counts once.
        let mut off = vec![0u32; total + 1];
        for (f, _) in &pairs {
            off[*f as usize + 1] += 1;
        }
        for i in 0..total {
            off[i + 1] += off[i];
        }
        let mut cur = off[..total].to_vec();
        let mut ap = vec![ArchRef { archive: 0, entry: 0 }; pairs.len()];
        for (f, r) in pairs {
            ap[cur[f as usize] as usize] = r;
            cur[f as usize] += 1;
        }
        drop(cur);
        // Copies of one file are in load order, so a repeat inside one archive is adjacent:
        // keep its last entry only.
        let mut new_off = Vec::with_capacity(total + 1);
        let mut kept: Vec<ArchRef> = Vec::with_capacity(ap.len());
        new_off.push(0u32);
        for i in 0..total {
            let slice = &ap[off[i] as usize..off[i + 1] as usize];
            for (k, r) in slice.iter().enumerate() {
                if slice.get(k + 1).is_none_or(|n| n.archive != r.archive) {
                    kept.push(*r);
                }
            }
            new_off.push(kept.len() as u32);
        }
        ex.ap_off = new_off;
        ex.ap = kept;
        VTree::assemble(
            self.index.clone(),
            self.generation,
            &self.profile,
            self.origin_mod.clone(),
            ex,
            archives,
            not_loaded,
            missing_in_ini,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn assemble(
        index: Arc<ConflictIndex>,
        generation: u64,
        profile: &str,
        origin_mod: Vec<Option<u32>>,
        ex: Extra,
        archives: Vec<ArchiveInfo>,
        not_loaded: Vec<String>,
        missing_in_ini: Vec<String>,
        archives_ready: bool,
    ) -> VTree {
        let start = Instant::now();
        let n_idirs = index.dir_count() as u32;
        let n_loose = index.file_count() as u32;
        let mut t = VTree {
            generation,
            profile: profile.to_string(),
            index,
            origin_mod,
            archives_ready,
            archives,
            not_loaded,
            missing_in_ini,
            n_idirs,
            n_loose,
            xdir_parent: ex.xdir_parent,
            xdir_name: ex.xdir_name,
            xdir_lookup: ex.xdir_lookup,
            xfile_parent: ex.xfile_parent,
            xfile_name: ex.xfile_name,
            sub_off: Vec::new(),
            subs: Vec::new(),
            file_off: Vec::new(),
            files_csr: Vec::new(),
            ap_off: ex.ap_off,
            ap: ex.ap,
            totals: Vec::new(),
            root_dir: None,
            built_ms: 0.0,
            sorted: Mutex::new(Vec::new()),
            matches: Mutex::new(Vec::new()),
        };
        let nd = t.dirs();
        let nf = t.files();
        let (sub_off, mut subs) = csr(nd, (1..nd as u32).map(|d| (t.dir_parent(d), d)));
        let (file_off, mut files) = csr(nd, (0..nf as u32).map(|f| (t.file_parent(f), f)));
        par_sort_groups(&mut subs, &sub_off, |a, b| cmp_name(t.dir_name(a), t.dir_name(b)).then(a.cmp(&b)));
        par_sort_groups(&mut files, &file_off, |a, b| cmp_name(t.file_name(a), t.file_name(b)).then(a.cmp(&b)));
        t.root_dir = subs[sub_off[0] as usize..sub_off[1] as usize]
            .iter()
            .copied()
            .find(|&d| t.dir_name(d).eq_ignore_ascii_case("root"));
        // Totals: each file into its folder, then folders bottom-up (parents have smaller ids).
        let per_file: Vec<Totals> = (0..nf as u32).into_par_iter().map(|f| t.file_totals(f)).collect();
        let mut totals = vec![Totals::default(); nd];
        for (f, ft) in per_file.iter().enumerate() {
            totals[t.file_parent(f as u32) as usize].add(ft);
        }
        for d in (1..nd as u32).rev() {
            let p = t.dir_parent(d) as usize;
            let child = totals[d as usize];
            totals[p].add(&child);
        }
        t.sub_off = sub_off;
        t.subs = subs;
        t.file_off = file_off;
        t.files_csr = files;
        t.totals = totals;
        t.built_ms = start.elapsed().as_secs_f64() * 1000.0;
        t
    }

    // ---------------------------------------------------------------- accessors

    pub fn dirs(&self) -> usize {
        self.n_idirs as usize + self.xdir_parent.len()
    }

    pub fn files(&self) -> usize {
        self.n_loose as usize + self.xfile_parent.len()
    }

    pub fn loose_files(&self) -> usize {
        self.n_loose as usize
    }

    pub fn dir_parent(&self, d: u32) -> u32 {
        if d < self.n_idirs {
            self.index.dir_parent(d)
        } else {
            self.xdir_parent[(d - self.n_idirs) as usize]
        }
    }

    pub fn dir_name(&self, d: u32) -> &str {
        if d < self.n_idirs {
            self.index.dir_name(d)
        } else {
            &self.xdir_name[(d - self.n_idirs) as usize]
        }
    }

    pub fn file_parent(&self, f: u32) -> u32 {
        if f < self.n_loose {
            self.index.file_parent(f)
        } else {
            self.xfile_parent[(f - self.n_loose) as usize]
        }
    }

    pub fn file_name(&self, f: u32) -> &str {
        if f < self.n_loose {
            self.index.file_name(f)
        } else {
            entry_name(&self.archives, self.xfile_name[(f - self.n_loose) as usize])
        }
    }

    /// Loose providers (ascending priority) and their sizes/times.
    pub fn loose(&self, f: u32) -> (&[u32], &[FileMeta]) {
        if f < self.n_loose {
            (self.index.file_providers(f), self.index.file_metas(f))
        } else {
            (&[], &[])
        }
    }

    /// Archive copies, in load order (the last one wins among archives).
    pub fn arch(&self, f: u32) -> &[ArchRef] {
        let f = f as usize;
        match (self.ap_off.get(f), self.ap_off.get(f + 1)) {
            (Some(&a), Some(&b)) => &self.ap[a as usize..b as usize],
            _ => &[],
        }
    }

    pub fn totals(&self, d: u32) -> Totals {
        let mut t = self.totals[d as usize];
        if d == 0
            && let Some(r) = self.root_dir
        {
            t.sub(&self.totals[r as usize]);
        }
        t
    }

    /// Totals of the whole tree (Root included).
    pub fn grand_totals(&self) -> Totals {
        self.totals.first().copied().unwrap_or_default()
    }

    /// Internal relative path of a folder.
    pub fn dir_path(&self, mut d: u32) -> String {
        let mut parts = Vec::new();
        while d != 0 {
            parts.push(self.dir_name(d));
            d = self.dir_parent(d);
        }
        parts.reverse();
        parts.join("\\")
    }

    /// Internal relative path of a file.
    pub fn file_path(&self, f: u32) -> String {
        let d = self.file_parent(f);
        if d == 0 {
            self.file_name(f).to_string()
        } else {
            format!("{}\\{}", self.dir_path(d), self.file_name(f))
        }
    }

    /// The folder is the Root folder or inside it.
    pub fn under_root(&self, mut d: u32) -> bool {
        let Some(r) = self.root_dir else { return false };
        for _ in 0..512 {
            if d == r {
                return true;
            }
            if d == 0 {
                return false;
            }
            d = self.dir_parent(d);
        }
        false
    }

    /// Path shown to the UI: `Root\…` becomes `<root>\…`.
    pub fn external(&self, internal: String, root: bool) -> String {
        if !root {
            return internal;
        }
        match internal.split_once('\\') {
            Some((_, rest)) => format!("{ROOT_PATH}\\{rest}"),
            None => ROOT_PATH.to_string(),
        }
    }

    pub fn dir_external(&self, d: u32) -> String {
        self.external(self.dir_path(d), self.under_root(d))
    }

    pub fn file_external(&self, f: u32) -> String {
        self.external(self.file_path(f), self.under_root(self.file_parent(f)))
    }

    /// UI path → internal path (`<root>\x` → `Root\x`); `None` when there is no Root folder.
    pub fn internal(&self, path: &str) -> Option<String> {
        let p = path.trim().replace('/', "\\");
        let p = p.trim_matches('\\');
        if let Some(rest) = p.strip_prefix(ROOT_PATH) {
            let r = self.root_dir?;
            let rest = rest.trim_start_matches('\\');
            let name = self.dir_name(r);
            return Some(if rest.is_empty() { name.to_string() } else { format!("{name}\\{rest}") });
        }
        Some(p.to_string())
    }

    /// Folder id of a UI path (`""` = the Data root, [`ROOT_PATH`] = the Root folder).
    pub fn find_dir(&self, path: &str) -> Option<u32> {
        let p = self.internal(path)?;
        if p.is_empty() {
            return Some(0);
        }
        if let Some(d) = self.index.find_dir(&p) {
            return Some(d);
        }
        self.xdir_lookup.get(fold_case(&p).as_ref()).copied()
    }

    /// File id of a UI path.
    pub fn find_file(&self, path: &str) -> Option<u32> {
        let p = self.internal(path)?;
        if let Some(f) = self.index.find_file(&p) {
            return Some(f);
        }
        let (dir, name) = match p.rsplit_once('\\') {
            Some((d, n)) => (self.find_dir(d)?, n),
            None => (0, p.as_str()),
        };
        let lo = self.file_off[dir as usize] as usize;
        let hi = self.file_off[dir as usize + 1] as usize;
        let list = &self.files_csr[lo..hi];
        let i = list
            .binary_search_by(|&f| cmp_name(self.file_name(f), name))
            .ok()?;
        Some(list[i])
    }

    /// Direct sub-folders in name order.
    pub fn subdirs(&self, d: u32) -> &[u32] {
        &self.subs[self.sub_off[d as usize] as usize..self.sub_off[d as usize + 1] as usize]
    }

    /// Direct files in name order.
    pub fn dir_files(&self, d: u32) -> &[u32] {
        &self.files_csr[self.file_off[d as usize] as usize..self.file_off[d as usize + 1] as usize]
    }

    // ---------------------------------------------------------------- per file

    /// Copies seen in a mode: (loose, archives).
    pub fn counts(&self, f: u32, mode: usize) -> (usize, usize) {
        let l = self.loose(f).0.len();
        let a = self.arch(f).len();
        match mode {
            1 => (l, 0),
            2 => (0, a),
            _ => (l, a),
        }
    }

    pub fn conflict(&self, f: u32, mode: usize) -> VDataConflict {
        match self.counts(f, mode) {
            (l, _) if l >= 2 => VDataConflict::Loose,
            (1, a) if a >= 1 => VDataConflict::OverArchive,
            (0, a) if a >= 2 => VDataConflict::Archives,
            _ => VDataConflict::None,
        }
    }

    pub fn counted_conflict(&self, f: u32, mode: usize) -> bool {
        let (l, a) = self.counts(f, mode);
        if mode == 2 { a >= 2 } else { l >= 2 }
    }

    /// Stored size of an archive copy without its name prefix and size field.
    pub fn arch_size(&self, r: ArchRef) -> u64 {
        let a = &self.archives[r.archive as usize];
        let Some(dir) = &a.dir else { return 0 };
        let e = &dir.entries[r.entry as usize];
        let mut s = e.size as u64;
        if dir.embeds_names() {
            s = s.saturating_sub(1 + dir.path(e).len() as u64);
        }
        if e.compressed {
            s = s.saturating_sub(4);
        }
        s
    }

    /// Size of the copy the game uses in a mode.
    pub fn winner_size(&self, f: u32, mode: usize) -> Option<u64> {
        let (l, m) = self.loose(f);
        let a = self.arch(f);
        match mode {
            2 => a.last().map(|r| self.arch_size(*r)),
            1 => (!l.is_empty()).then(|| m.last().map_or(0, |x| x.size)),
            _ if !l.is_empty() => m.last().map(|x| x.size),
            _ => a.last().map(|r| self.arch_size(*r)),
        }
    }

    fn file_totals(&self, f: u32) -> Totals {
        let mut t = Totals::default();
        for (mode, m) in t.m.iter_mut().enumerate() {
            let (l, a) = self.counts(f, mode);
            if l + a == 0 {
                continue;
            }
            m.files = 1;
            m.conflicts = u32::from(self.counted_conflict(f, mode));
            m.bytes = self.winner_size(f, mode).unwrap_or(0);
        }
        t
    }

    pub fn origin_label(&self, o: u32) -> (VDataOriginKind, Option<u32>, String) {
        let origin = &self.index.origins()[o as usize];
        match origin.kind {
            OriginKind::GameData => (VDataOriginKind::Game, None, "Файлы игры (Data)".to_string()),
            OriginKind::Overwrite => (VDataOriginKind::Overwrite, None, "Overwrite".to_string()),
            OriginKind::Mod => (
                VDataOriginKind::Mod,
                self.origin_mod.get(o as usize).copied().flatten(),
                origin.name.clone(),
            ),
        }
    }

    /// Who an archive belongs to: (mod id, display name).
    pub fn archive_owner(&self, a: u32) -> (Option<u32>, String) {
        let info = &self.archives[a as usize];
        let (_, id, name) = self.origin_label(info.origin);
        (id, name)
    }

    /// The winner in a mode.
    pub fn winner(&self, f: u32, mode: usize) -> Option<VDataWinner> {
        let (l, _) = self.loose(f);
        let a = self.arch(f);
        let loose_last = (mode != 2).then(|| l.last()).flatten();
        if let Some(&o) = loose_last {
            let (kind, mod_id, name) = self.origin_label(o);
            return Some(VDataWinner { kind, mod_id, name, archive: None });
        }
        if mode == 1 {
            return None;
        }
        let r = a.last()?;
        let (mod_id, name) = self.archive_owner(r.archive);
        Some(VDataWinner {
            kind: VDataOriginKind::Archive,
            mod_id,
            name,
            archive: Some(self.archives[r.archive as usize].name.clone()),
        })
    }

    pub fn kind(&self, f: u32) -> VDataFileKind {
        let mut d = self.file_parent(f);
        let mut top = d;
        while d != 0 {
            top = d;
            d = self.dir_parent(d);
        }
        kind_of(self.file_name(f), (top != 0).then(|| self.dir_name(top)))
    }

    /// The file passes the filter.
    pub fn file_matches(&self, f: u32, flt: &Filter) -> bool {
        let (l, a) = self.counts(f, flt.mode);
        if l + a == 0 {
            return false;
        }
        if flt.only_conflicts && !self.counted_conflict(f, flt.mode) {
            return false;
        }
        if flt.kinds != 0 && flt.kinds & self.kind(f).bit() == 0 {
            return false;
        }
        if !flt.extensions.is_empty() {
            let name = fold_case(self.file_name(f));
            if !flt.extensions.iter().any(|e| name.ends_with(e.as_str())) {
                return false;
            }
        }
        if let Some(m) = flt.mod_id {
            let (lo, _) = self.loose(f);
            let in_loose = flt.mode != 2 && lo.iter().any(|&o| self.origin_mod.get(o as usize).copied().flatten() == Some(m));
            let in_arch = flt.mode != 1
                && self.arch(f).iter().any(|r| {
                    let o = self.archives[r.archive as usize].origin;
                    self.origin_mod.get(o as usize).copied().flatten() == Some(m)
                });
            if !in_loose && !in_arch {
                return false;
            }
        }
        true
    }

    /// Matching files below each folder for a non-simple filter (one pass, cached).
    fn match_counts(&self, flt: &Filter) -> Arc<Vec<u32>> {
        {
            let cache = self.matches.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, v)) = cache.iter().find(|(k, _)| k == flt) {
                return v.clone();
            }
        }
        let hits: Vec<u32> = (0..self.files() as u32)
            .into_par_iter()
            .filter(|&f| self.file_matches(f, flt))
            .collect();
        let mut counts = vec![0u32; self.dirs()];
        for f in hits {
            counts[self.file_parent(f) as usize] += 1;
        }
        for d in (1..self.dirs() as u32).rev() {
            let c = counts[d as usize];
            counts[self.dir_parent(d) as usize] += c;
        }
        let v = Arc::new(counts);
        let mut cache = self.matches.lock().unwrap_or_else(|e| e.into_inner());
        cache.push((flt.clone(), v.clone()));
        if cache.len() > 8 {
            cache.remove(0);
        }
        v
    }

    /// The folder shows under the filter.
    pub fn dir_visible(&self, d: u32, flt: &Filter, counts: Option<&[u32]>) -> bool {
        if let Some(c) = counts {
            return c[d as usize] > 0;
        }
        let t = self.totals(d).m[flt.mode];
        if flt.only_conflicts { t.conflicts > 0 } else { t.files > 0 }
    }

    /// Visible children of a folder, sorted (cached per folder, sort and filter).
    pub fn list(&self, dir: u32, sort: VDataSort, desc: bool, flt: &Filter) -> Arc<Vec<Child>> {
        let key = SortKey {
            dir,
            sort,
            desc,
            filter: flt.clone(),
        };
        {
            let cache = self.sorted.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, v)) = cache.iter().find(|(k, _)| *k == key) {
                return v.clone();
            }
        }
        let counts = (!flt.simple()).then(|| self.match_counts(flt));
        let counts = counts.as_deref().map(|v| v.as_slice());
        let mut dirs: Vec<u32> = self
            .subdirs(dir)
            .iter()
            .copied()
            .filter(|&d| !(dir == 0 && Some(d) == self.root_dir))
            .filter(|&d| self.dir_visible(d, flt, counts))
            .collect();
        let mut files: Vec<u32> = self
            .dir_files(dir)
            .par_iter()
            .copied()
            .filter(|&f| self.file_matches(f, flt))
            .collect();
        let mode = flt.mode;
        match sort {
            VDataSort::Name => {}
            VDataSort::Size => {
                dirs.sort_by_key(|&d| std::cmp::Reverse(self.totals(d).m[mode].bytes));
                files.par_sort_by_key(|&f| std::cmp::Reverse(self.winner_size(f, mode).unwrap_or(0)));
            }
            VDataSort::Providers => {
                dirs.sort_by_key(|&d| std::cmp::Reverse(self.totals(d).m[mode].files));
                files.par_sort_by_key(|&f| {
                    let (l, a) = self.counts(f, mode);
                    std::cmp::Reverse(l + a)
                });
            }
            VDataSort::Winner => {
                let label = |f: u32| self.winner(f, mode).map(|w| w.archive.unwrap_or(w.name)).unwrap_or_default();
                let mut keyed: Vec<(String, u32)> = files.par_iter().map(|&f| (label(f), f)).collect();
                keyed.par_sort_by(|a, b| cmp_name(&a.0, &b.0));
                files = keyed.into_iter().map(|(_, f)| f).collect();
            }
        }
        if desc {
            dirs.reverse();
            files.reverse();
        }
        let mut out: Vec<Child> = Vec::with_capacity(dirs.len() + files.len());
        out.extend(dirs.into_iter().map(Child::Dir));
        out.extend(files.into_iter().map(Child::File));
        let v = Arc::new(out);
        let mut cache = self.sorted.lock().unwrap_or_else(|e| e.into_inner());
        cache.push((key, v.clone()));
        if cache.len() > 32 {
            cache.remove(0);
        }
        v
    }

    /// Number of direct children before filters (the Data root without `Root`).
    pub fn child_count(&self, d: u32) -> u32 {
        let hidden = u32::from(d == 0 && self.root_dir.is_some());
        (self.subdirs(d).len() + self.dir_files(d).len()) as u32 - hidden
    }

    /// Matches for a search (dirs and files, in id order), `under` a folder.
    pub fn search(&self, query: &str, under: Option<u32>, flt: &Filter) -> (Vec<u32>, Vec<u32>) {
        let q = Query::new(query);
        // Folders inside `under` (memo per folder).
        let inside: Option<Vec<bool>> = under.map(|u| {
            let mut v = vec![false; self.dirs()];
            v[u as usize] = true;
            for d in 1..self.dirs() as u32 {
                let p = self.dir_parent(d);
                if v[p as usize] {
                    v[d as usize] = true;
                }
            }
            if u == 0 && self.root_dir.is_some() {
                // The Data root does not contain the pseudo-root.
                for d in 0..self.dirs() as u32 {
                    if self.under_root(d) {
                        v[d as usize] = false;
                    }
                }
            }
            v
        });
        let in_scope = |d: u32| inside.as_ref().is_none_or(|v| v[d as usize]);
        let counts = (!flt.simple()).then(|| self.match_counts(flt));
        let counts = counts.as_deref().map(|v| v.as_slice());
        // Folder paths (folded) when the query has a separator.
        let dir_paths: Option<Vec<String>> = q.with_path.then(|| {
            let mut v = vec![String::new(); self.dirs()];
            for d in 1..self.dirs() as u32 {
                let p = &v[self.dir_parent(d) as usize];
                let own = fold_case(self.dir_name(d));
                v[d as usize] = if p.is_empty() { own.into_owned() } else { format!("{p}\\{own}") };
            }
            v
        });
        let dirs: Vec<u32> = (1..self.dirs() as u32)
            .into_par_iter()
            .filter(|&d| {
                let parent = self.dir_parent(d);
                in_scope(parent)
                    && Some(d) != under
                    && self.dir_visible(d, flt, counts)
                    && match &dir_paths {
                        Some(p) => q.matches(&p[d as usize]),
                        None => q.matches(self.dir_name(d)),
                    }
            })
            .collect();
        let files: Vec<u32> = (0..self.files() as u32)
            .into_par_iter()
            .filter(|&f| {
                let d = self.file_parent(f);
                in_scope(d)
                    && match &dir_paths {
                        Some(p) => {
                            let dp = &p[d as usize];
                            let full = if dp.is_empty() {
                                fold_case(self.file_name(f)).into_owned()
                            } else {
                                format!("{dp}\\{}", fold_case(self.file_name(f)))
                            };
                            q.matches(&full)
                        }
                        None => q.matches(self.file_name(f)),
                    }
                    && self.file_matches(f, flt)
            })
            .collect();
        (dirs, files)
    }

    /// The first `limit` of the hits in tree order: from `under` (or the Data root), each
    /// folder's sub-folders by name (a hit folder before its contents), then its files by name.
    /// Without `under` the pseudo-root `Root` comes last.
    pub fn in_tree_order(&self, under: Option<u32>, dirs: &[u32], files: &[u32], limit: usize) -> Vec<Child> {
        let mut dir_hit = vec![false; self.dirs()];
        for &d in dirs {
            dir_hit[d as usize] = true;
        }
        let file_hit: rustc_hash::FxHashSet<u32> = files.iter().copied().collect();
        let mut out = Vec::with_capacity(limit.min(dirs.len() + files.len()));
        let start = under.unwrap_or(0);
        // Iterative DFS: (folder, next sub-folder index); files once the sub-folders are done.
        let mut stack: Vec<(u32, usize)> = vec![(start, 0)];
        while let Some((d, i)) = stack.pop() {
            if out.len() >= limit {
                break;
            }
            let subs = self.subdirs(d);
            if let Some(&sub) = subs.get(i) {
                stack.push((d, i + 1));
                // `Root` is not inside Data: only an unscoped search visits it, at the end.
                if d == 0 && Some(sub) == self.root_dir {
                    continue;
                }
                if dir_hit[sub as usize] {
                    out.push(Child::Dir(sub));
                }
                stack.push((sub, 0));
                continue;
            }
            if i == subs.len() {
                for &f in self.dir_files(d) {
                    if out.len() >= limit {
                        break;
                    }
                    if file_hit.contains(&f) {
                        out.push(Child::File(f));
                    }
                }
                if d == 0
                    && under.is_none()
                    && let Some(r) = self.root_dir
                {
                    if dir_hit[r as usize] && out.len() < limit {
                        out.push(Child::Dir(r));
                    }
                    stack.push((r, 0));
                }
            }
        }
        out.truncate(limit);
        out
    }

    /// Approximate heap size.
    pub fn memory_bytes(&self) -> usize {
        use std::mem::size_of;
        self.subs.capacity() * 4
            + self.sub_off.capacity() * 4
            + self.files_csr.capacity() * 4
            + self.file_off.capacity() * 4
            + self.ap_off.capacity() * 4
            + self.ap.capacity() * size_of::<ArchRef>()
            + self.totals.capacity() * size_of::<Totals>()
            + self.xfile_parent.capacity() * 4
            + self.xfile_name.capacity() * 8
            + self.xdir_name.iter().map(|s| s.capacity() + 24).sum::<usize>()
            + self.archives.iter().map(|a| a.dir.as_ref().map_or(0, |d| d.memory_bytes())).sum::<usize>()
    }
}

/// File name of an archive entry `(archive, entry)`.
fn entry_name(archives: &[ArchiveInfo], (a, e): (u32, u32)) -> &str {
    archives
        .get(a as usize)
        .and_then(|x| x.dir.as_deref())
        .and_then(|d| d.entries.get(e as usize).map(|en| d.name(en)))
        .unwrap_or("")
}

/// Finds or creates the folder of an archive path (`textures\sky`), creating archive-only
/// folders component by component.
fn resolve_folder(index: &ConflictIndex, ex: &mut Extra, path: &str, n_idirs: u32) -> u32 {
    if path.is_empty() {
        return 0;
    }
    if let Some(d) = index.find_dir(path) {
        return d;
    }
    let mut cur = 0u32;
    let mut sofar = String::new();
    for comp in path.split('\\').filter(|c| !c.is_empty()) {
        if !sofar.is_empty() {
            sofar.push('\\');
        }
        sofar.push_str(comp);
        let folded = fold_case(&sofar).into_owned();
        if let Some(&x) = ex.xdir_lookup.get(&folded) {
            cur = x;
            continue;
        }
        if cur < n_idirs
            && let Some(d) = index.find_dir(&sofar)
        {
            cur = d;
            continue;
        }
        let id = n_idirs + ex.xdir_parent.len() as u32;
        ex.xdir_parent.push(cur);
        ex.xdir_name.push(comp.to_string());
        ex.xdir_lookup.insert(folded, id);
        cur = id;
    }
    cur
}

/// A search query: case-insensitive substring, or `*` / `?` wildcards over the whole name (or
/// the whole path when it has a separator).
pub struct Query {
    text: String,
    wild: bool,
    pub with_path: bool,
}

impl Query {
    pub fn new(q: &str) -> Query {
        let t = fold_case(q.trim().replace('/', "\\").trim_matches('\\')).into_owned();
        Query {
            wild: t.contains(['*', '?']),
            with_path: t.contains('\\'),
            text: t,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn matches(&self, s: &str) -> bool {
        if self.text.is_empty() {
            return false;
        }
        if self.wild {
            let f = fold_case(s);
            return wildcard(self.text.as_bytes(), f.as_bytes());
        }
        if s.is_ascii() && self.text.is_ascii() {
            let (h, n) = (s.as_bytes(), self.text.as_bytes());
            return h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
        }
        fold_case(s).contains(self.text.as_str())
    }
}

/// `*` / `?` glob over bytes (UTF-8: `?` matches one byte of a multi-byte char only when the
/// pattern is ASCII-only around it; names are compared folded).
pub(crate) fn wildcard(p: &[u8], s: &[u8]) -> bool {
    let (mut pi, mut si) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while si < s.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_and_kinds() {
        assert!(wildcard(b"*.dds", b"textures\\sky.dds"));
        assert!(wildcard(b"sky?.dds", b"sky1.dds"));
        assert!(!wildcard(b"sky?.dds", b"sky12.dds"));
        assert!(wildcard(b"*sky*", b"skyrim.esm"));
        assert!(!wildcard(b"*.nif", b"a.dds"));
        let q = Query::new("SKY");
        assert!(q.matches("Skyrim.esm") && !q.matches("tree.nif"));
        let q = Query::new("Новая");
        assert!(q.matches("новая папка"));
        assert!(Query::new("textures/sky").with_path);
        assert_eq!(kind_of("a.DDS", None), VDataFileKind::Texture);
        assert_eq!(kind_of("x.txt", Some("Interface")), VDataFileKind::Interface);
        assert_eq!(kind_of("x.fuz", None), VDataFileKind::Sound);
        assert_eq!(kind_of("x.bsa", None), VDataFileKind::Archive);
        assert_eq!(kind_of("README", None), VDataFileKind::Other);
        assert_eq!(cmp_name("B", "a"), Ordering::Greater);
        assert_eq!(cmp_name("a", "A"), Ordering::Equal);
    }
}
