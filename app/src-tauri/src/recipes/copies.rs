//! «Рецепты», stage B: copies of Nexus mods' files inside a mod of the owner's (another site's, an
//! unknown one, a guessed generator output). Two looks, what neither covers is said in a warning:
//! - by content: the «Склад без дублей» index (`<instance>\dxmod\dedup\index.bin`) — files ≥ 64 KiB
//!   of its kinds, as of its last scan, still there with that size ([`by_index`], for every such mod);
//! - by place: a file at the same path and of the same size in a mod with a Nexus page, compared
//!   byte by byte (a file over 8 MiB by its beginning, middle and end) — the small files, plugins
//!   and whatever the index does not hold ([`of_whole`], for the mods that go in whole only). The
//!   answer is kept with the scan; plans that ask at the same time wait for one look and share it.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, TryLockError};
use std::time::Duration;

use doryx_core::text::{cmp_fold, fold_case};
use rayon::prelude::*;

use super::scan::{Scan, ScanMod, folder_link};
use crate::api::{RecipeForeignCopies, RecipeForeignExample, RecipeModClass};
use crate::state::lock;

/// Examples per mod.
const EXAMPLES: usize = 3;
/// Files up to this size are compared whole.
const WHOLE: u64 = 8 << 20;
/// A part of a larger one.
const PART: usize = 1 << 20;

/// A path inside a mod folder, case and slashes aside.
pub fn path_key(rel: &str) -> u64 {
    let mut h = DefaultHasher::new();
    fold_case(&rel.replace('\\', "/")).hash(&mut h);
    h.finish()
}

/// A file of a mod folder.
fn file_key(mod_name: &str, path: u64) -> u64 {
    let mut h = DefaultHasher::new();
    fold_case(mod_name).hash(&mut h);
    path.hash(&mut h);
    h.finish()
}

/// What the dedup index says: copies per mod folder (folded name), with the paths counted, and the
/// files it holds.
#[derive(Debug, Default)]
pub struct ByIndex {
    pub copies: HashMap<String, (RecipeForeignCopies, HashSet<u64>)>,
    pub indexed: HashSet<u64>,
}

fn empty() -> RecipeForeignCopies {
    RecipeForeignCopies {
        files: 0,
        bytes: 0,
        examples: Vec::new(),
    }
}

fn add(to: &mut RecipeForeignCopies, size: u64, rel: &str, other: &str, other_rel: &str) {
    to.files += 1;
    to.bytes += size;
    to.examples.push(RecipeForeignExample {
        file: rel.replace('/', "\\"),
        same_as: format!("{other}\\{}", other_rel.replace('/', "\\")),
    });
}

fn trim(c: &mut RecipeForeignCopies) {
    c.examples.sort_by(|a, b| cmp_fold(&a.file, &b.file));
    c.examples.truncate(EXAMPLES);
}

/// Copies of Nexus mods' files in the mods that may be bundled, by the dedup index.
pub fn by_index(index: &[doryx_dedup::index::Rec], mods: &[ScanMod], mods_dir: &Path) -> ByIndex {
    let of: HashMap<String, &ScanMod> = mods
        .iter()
        .filter(|m| m.is_mod())
        .map(|m| (fold_case(&m.name).into_owned(), m))
        .collect();
    let mut nexus: HashMap<&[u8; 32], (&str, &str)> = HashMap::new();
    let mut out = ByIndex::default();
    for r in index {
        let (m, rel) = r.split();
        let Some(of) = of.get(fold_case(m).as_ref()) else { continue };
        if of.class == RecipeModClass::Nexus || of.may_be_bundled() {
            out.indexed.insert(file_key(m, path_key(rel)));
        }
        if let Some(d) = r.full.as_ref().filter(|_| of.class == RecipeModClass::Nexus) {
            nexus.entry(d).or_insert((m, rel));
        }
    }
    for r in index {
        let Some(d) = r.full.as_ref() else { continue };
        let (m, rel) = r.split();
        let key = fold_case(m).into_owned();
        if !of.get(&key).is_some_and(|m| m.may_be_bundled()) {
            continue;
        }
        let Some((om, orel)) = nexus.get(d) else { continue };
        if !std::fs::metadata(mods_dir.join(&r.path)).is_ok_and(|md| md.len() == r.size) {
            continue;
        }
        let (copies, paths) = out
            .copies
            .entry(key)
            .or_insert_with(|| (empty(), HashSet::new()));
        add(copies, r.size, rel, om, orel);
        paths.insert(path_key(rel));
    }
    for (c, _) in out.copies.values_mut() {
        trim(c);
    }
    out
}

/// A file of a mod with a Nexus page.
#[derive(Debug, Clone, Copy)]
struct Place {
    path: u64,
    size: u64,
    /// Its mod's place in [`Scan::mods`].
    of: u32,
}

/// What [`of_whole`] keeps with a scan.
#[derive(Default)]
pub struct PlaceCache {
    /// Held while the files are listed and compared: one look at a time.
    one: Mutex<()>,
    places: OnceLock<Vec<Place>>,
    done: Mutex<HashMap<String, Option<RecipeForeignCopies>>>,
    #[cfg(test)]
    pub(crate) test: PlaceTest,
}

#[cfg(test)]
impl PlaceCache {
    /// Tests: a look that goes on while the guard lives.
    pub(crate) fn looking(&self) -> std::sync::MutexGuard<'_, ()> {
        lock(&self.one)
    }
}

impl std::fmt::Debug for PlaceCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaceCache").finish_non_exhaustive()
    }
}

/// Tests: how often the files were listed and a mod compared, who waits, a pause inside the look.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct PlaceTest {
    pub listed: AtomicUsize,
    pub compared: AtomicUsize,
    pub waiting: AtomicUsize,
    pub pause: Mutex<Option<std::sync::Arc<dyn Fn() + Send + Sync>>>,
}

/// How a look goes: a cancel ends it, its steps are told (what, done, total).
pub struct Run<'a> {
    pub cancelled: &'a (dyn Fn() -> bool + Sync),
    pub progress: &'a (dyn Fn(&str, usize, usize) + Sync),
}

/// The files of a folder tree: (path with `/`, size); what cannot be read is left out.
fn files_of(dir: &Path) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, prefix)) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            if ft.is_dir() {
                stack.push((e.path(), rel));
            } else if !folder_link(&e)
                && let Ok(m) = e.metadata()
            {
                out.push((rel, m.len()));
            }
        }
    }
    out
}

/// The copies inside the mods that go in whole, by folder name (the index's and those at the same
/// path). `None`: cancelled. Asked by several at once, one looks and the others wait for it.
pub fn of_whole<'a>(
    scan: &Scan,
    whole: &[&'a ScanMod],
    run: &Run<'_>,
) -> Option<HashMap<&'a str, RecipeForeignCopies>> {
    let cache = &scan.place_cache;
    let key = |m: &ScanMod| fold_case(&m.name).into_owned();
    let known = || {
        let done = lock(&cache.done);
        whole
            .iter()
            .map(|m| done.get(&key(m)).map(|c| (m.name.as_str(), c.clone())))
            .collect::<Option<Vec<_>>>()
    };
    let shared = |all: Vec<(&'a str, Option<RecipeForeignCopies>)>| {
        all.into_iter()
            .filter_map(|(n, c)| Some((n, c?)))
            .collect::<HashMap<_, _>>()
    };
    if let Some(all) = known() {
        return Some(shared(all));
    }
    // The look of another plan: its end is waited for (a cancel is not).
    #[cfg(test)]
    let mut told = false;
    let _one = loop {
        match cache.one.try_lock() {
            Ok(g) => break g,
            Err(TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(TryLockError::WouldBlock) => {
                #[cfg(test)]
                if !std::mem::replace(&mut told, true) {
                    cache.test.waiting.fetch_add(1, Ordering::SeqCst);
                }
                if (run.cancelled)() {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    };
    if let Some(all) = known() {
        return Some(shared(all));
    }
    if !list_places(scan, run) {
        return None;
    }
    let todo: Vec<&&ScanMod> = {
        let done = lock(&cache.done);
        whole.iter().filter(|m| !done.contains_key(&key(m))).collect()
    };
    let compared = AtomicUsize::new(0);
    todo.par_iter().for_each(|m| {
        let Some(found) = by_place(scan, m, run) else { return };
        #[cfg(test)]
        cache.test.compared.fetch_add(1, Ordering::SeqCst);
        lock(&cache.done).insert(key(m), found);
        let n = compared.fetch_add(1, Ordering::Relaxed) + 1;
        (run.progress)("Копии чужих файлов", n, todo.len());
    });
    if (run.cancelled)() {
        return None;
    }
    known().map(shared)
}

/// Lists the Nexus mods' files, once per scan (the caller holds [`PlaceCache::one`]). `false`:
/// cancelled.
fn list_places(scan: &Scan, run: &Run<'_>) -> bool {
    if scan.place_cache.places.get().is_some() {
        return true;
    }
    #[cfg(test)]
    {
        scan.place_cache.test.listed.fetch_add(1, Ordering::SeqCst);
        let pause = lock(&scan.place_cache.test.pause).clone();
        if let Some(pause) = pause {
            pause();
        }
    }
    let nexus: Vec<(u32, &ScanMod)> = scan
        .mods
        .iter()
        .enumerate()
        .filter(|(_, m)| m.is_mod() && m.class == RecipeModClass::Nexus)
        .map(|(i, m)| (i as u32, m))
        .collect();
    let total = nexus.len();
    let listed = AtomicUsize::new(0);
    let mut places: Vec<Place> = nexus
        .par_iter()
        .flat_map_iter(|(i, m)| {
            let files = if (run.cancelled)() {
                Vec::new()
            } else {
                files_of(&scan.mods_dir.join(&m.name))
            };
            let n = listed.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(64) || n == total {
                (run.progress)("Файлы модов с Nexus", n, total);
            }
            let of = *i;
            files
                .into_iter()
                .filter(|(_, size)| *size > 0)
                .map(move |(rel, size)| Place {
                    path: path_key(&rel),
                    size,
                    of,
                })
        })
        .collect();
    if (run.cancelled)() {
        return false;
    }
    places.par_sort_unstable_by_key(|p| (p.path, p.size, p.of));
    let _ = scan.place_cache.places.set(places);
    true
}

/// Two files of the same size hold the same bytes (over [`WHOLE`]: the beginning, the middle and the
/// end do).
fn same_content(a: &Path, b: &Path, size: u64) -> bool {
    let compare = || -> std::io::Result<bool> {
        let (mut a, mut b) = (File::open(a)?, File::open(b)?);
        let (mut x, mut y) = (vec![0u8; PART], vec![0u8; PART]);
        let mut part = |from: u64, len: usize| -> std::io::Result<bool> {
            a.seek(SeekFrom::Start(from))?;
            b.seek(SeekFrom::Start(from))?;
            a.read_exact(&mut x[..len])?;
            b.read_exact(&mut y[..len])?;
            Ok(x[..len] == y[..len])
        };
        let starts: Vec<u64> = if size <= WHOLE {
            (0..size).step_by(PART).collect()
        } else {
            vec![0, size / 2, size - PART as u64]
        };
        for s in starts {
            let len = (size - s).min(PART as u64) as usize;
            if !part(s, len)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    compare().unwrap_or(false)
}

/// The copies inside one mod that goes in whole: `None` = cancelled, `Some(None)` = none found.
fn by_place(scan: &Scan, m: &ScanMod, run: &Run<'_>) -> Option<Option<RecipeForeignCopies>> {
    let places = scan.place_cache.places.get()?;
    let dir = scan.mods_dir.join(&m.name);
    let mut found = m.foreign.clone().unwrap_or_else(empty);
    for (rel, size) in files_of(&dir) {
        if (run.cancelled)() {
            return None;
        }
        let path = path_key(&rel);
        if size == 0 || rel.eq_ignore_ascii_case("meta.ini") || m.foreign_paths.contains(&path) {
            continue;
        }
        let mine = scan.indexed.contains(&file_key(&m.name, path));
        let from = places.partition_point(|p| (p.path, p.size) < (path, size));
        let same = places[from..]
            .iter()
            .take_while(|p| p.path == path && p.size == size)
            .filter_map(|p| scan.mods.get(p.of as usize))
            // Both in the index: it compared them already.
            .filter(|o| !(mine && scan.indexed.contains(&file_key(&o.name, path))))
            .find(|o| same_content(&dir.join(&rel), &scan.mods_dir.join(&o.name).join(&rel), size));
        if let Some(o) = same {
            add(&mut found, size, &rel, &o.name, &rel);
        }
    }
    trim(&mut found);
    Some((found.files > 0).then_some(found))
}
