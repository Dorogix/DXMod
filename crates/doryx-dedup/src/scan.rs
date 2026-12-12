//! The scan (design note §5.2): read-only, in the background, incremental.
//!
//! 1. Every folder of `mods\` (enabled or not) is listed; generator outputs first, so the paths
//!    they provide are known; `overwrite` only to count what is kept out.
//! 2. The policy filter runs on the listing (no other I/O): 950 k → ~131 k files on TrueAE.
//! 3. Eligible files are stamped by handle (size, times, attributes, file id, link count).
//! 4. Size groups of ≥ 2 physical files (same file id = one file) → XXH3 of the first and last
//!    64 KiB → BLAKE3 of the whole file for the ones that still collide. Hashes come from the
//!    cache (`index.bin`) when the stamps and the file id are unchanged.
//!
//! Reads share read + write + delete and use sequential-scan hints; the worker threads run
//! below normal CPU priority with the low I/O priority hint; the scan stops between files when cancelled and waits while `pause` says
//! so (the game runs). Nothing is written but the store's own files.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use doryx_core::text::fold_case;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::fsops::{self, FileId, FileStat};
use crate::hash::{self, Digest};
use crate::index::{self, Rec};
use crate::policy::{self, Class, Kind, Place, Reason};
use crate::store::{self, Store};

/// Bump when the summary layout or the policy changes in a way old summaries mislead.
pub const SUMMARY_VERSION: u32 = 1;

/// What to scan.
#[derive(Debug, Clone)]
pub struct ScanInput {
    pub mods_dir: PathBuf,
    pub overwrite: Option<PathBuf>,
    /// Folded folder names of the mods that are generator outputs.
    pub generators: HashSet<String>,
    pub kinds: BTreeSet<Kind>,
    /// Scan threshold (at least [`policy::MIN_FLOOR`]); the plan may use a higher one.
    pub min: u64,
    pub threads: usize,
    /// Worker threads below normal priority, reads with the low I/O priority hint.
    pub background: bool,
}

/// Progress of a running scan.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanProgress {
    /// `walk`, `stat`, `partial`, `full`, `save`.
    pub phase: &'static str,
    pub fraction: f64,
    pub files_seen: u64,
    pub files_hashed: u64,
    pub bytes_read: u64,
    /// Why the scan waits (Russian), `None` while it runs.
    pub paused: Option<String>,
}

/// How the caller steers a scan.
pub struct ScanControl<'a> {
    pub cancel: &'a AtomicBool,
    /// A reason to wait (the game runs), polled at most once a second.
    pub pause: &'a (dyn Fn() -> Option<String> + Sync),
    pub progress: &'a (dyn Fn(&ScanProgress) + Sync),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScanError::Cancelled => write!(f, "Поиск остановлен."),
            ScanError::Failed(m) => write!(f, "{m}"),
        }
    }
}

/// Files and bytes a rule keeps out (all the files it excludes, not only duplicates: finding
/// duplicates among them would mean reading them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    pub reason: Reason,
    pub files: u64,
    pub bytes: u64,
}

/// What the last complete scan found besides the records (`scan.json`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub version: u32,
    pub mods_dir: String,
    pub started_ms: i64,
    pub finished_ms: i64,
    pub duration_ms: u64,
    pub min: u64,
    pub kinds: Vec<Kind>,
    pub mods: u64,
    pub files_walked: u64,
    /// Eligible files (after the policy filter).
    pub files_seen: u64,
    /// Files hashed by this scan (the rest came from the cache).
    pub files_hashed: u64,
    pub bytes_read: u64,
    pub left_out: Vec<LeftOut>,
    /// Sizes of the eligible files, ascending (the plan's own threshold counts from them).
    pub sizes: Vec<u64>,
    /// First problems (unreadable folders or files).
    pub errors: Vec<String>,
    pub phases_ms: BTreeMap<String, u64>,
}

/// A duplicate group of the scan: the same size and BLAKE3 in ≥ 2 physical files.
#[derive(Debug, Clone)]
pub struct DupGroup {
    pub size: u64,
    pub full: Digest,
    /// Every name with this content (indices into the records), by path.
    pub recs: Vec<u32>,
}

impl DupGroup {
    pub fn id(&self) -> String {
        hash::group_id(&self.full, self.size)
    }
}

/// The last scan: summary, records, groups.
#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    pub summary: ScanSummary,
    pub recs: Vec<Rec>,
    pub groups: Vec<DupGroup>,
}

/// Groups of identical files among the records (by size and BLAKE3, ≥ 2 file ids).
pub fn groups_of(recs: &[Rec]) -> Vec<DupGroup> {
    let mut by: HashMap<(u64, Digest), Vec<u32>> = HashMap::new();
    for (i, r) in recs.iter().enumerate() {
        if let Some(f) = r.full {
            by.entry((r.size, f)).or_default().push(i as u32);
        }
    }
    let mut out: Vec<DupGroup> = by
        .into_iter()
        .filter(|(_, v)| {
            let ids: HashSet<FileId> = v.iter().map(|&i| recs[i as usize].id).collect();
            ids.len() >= 2
        })
        .map(|((size, full), mut recs_of)| {
            recs_of.sort_by(|a, b| recs[*a as usize].path.cmp(&recs[*b as usize].path));
            DupGroup { size, full, recs: recs_of }
        })
        .collect();
    out.sort_by(|a, b| b.size.cmp(&a.size).then(a.full.cmp(&b.full)));
    out
}

/// The last complete scan of this store (`None`: never scanned, or an older format).
pub fn load_last(st: &Store) -> Option<ScanResult> {
    let summary: ScanSummary = st.read_json(store::SCAN)?;
    if summary.version != SUMMARY_VERSION {
        return None;
    }
    let recs = index::load(&st.path(store::INDEX))?;
    let groups = groups_of(&recs);
    Some(ScanResult { summary, recs, groups })
}

/// A listed file that passed the policy.
struct Eligible {
    path: String,
}

/// Counters of one walk.
#[derive(Default)]
struct Tally {
    walked: u64,
    out: HashMap<Reason, (u64, u64)>,
    eligible: Vec<Eligible>,
    errors: Vec<String>,
}

impl Tally {
    fn merge(mut self, o: Tally) -> Tally {
        self.walked += o.walked;
        for (r, (f, b)) in o.out {
            let e = self.out.entry(r).or_default();
            e.0 += f;
            e.1 += b;
        }
        self.eligible.extend(o.eligible);
        self.errors.extend(o.errors);
        self
    }
}

fn path_key(folded: &str) -> u64 {
    twox_hash::XxHash3_128::oneshot(folded.as_bytes()) as u64
}

/// Lists `root` recursively: `f(rel on-disk, folded rel, size, attrs)` per file. Folders that
/// are reparse points (junctions, links) are not entered.
fn walk(root: &Path, errors: &mut Vec<String>, f: &mut dyn FnMut(&str, &str, u64, u32)) {
    let mut stack: Vec<(PathBuf, String, String)> = vec![(root.to_path_buf(), String::new(), String::new())];
    while let Some((dir, rel, folded)) = stack.pop() {
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) => {
                errors.push(format!("{}: {e}", dir.display()));
                continue;
            }
        };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let r = if rel.is_empty() { name.to_string() } else { format!("{rel}\\{name}") };
            let fo = if folded.is_empty() {
                fold_case(&name).into_owned()
            } else {
                format!("{folded}\\{}", fold_case(&name))
            };
            if ft.is_dir() {
                stack.push((entry.path(), r, fo));
            } else if ft.is_file() || ft.is_symlink() {
                if ft.is_symlink() && entry.path().is_dir() {
                    continue;
                }
                let (size, attrs) = entry.metadata().map(|m| (m.len(), m.file_attributes())).unwrap_or((0, 0));
                f(&r, &fo, size, attrs);
            }
        }
    }
}

/// Polls the pause callback at most once a second.
struct Gate<'a> {
    ctl: &'a ScanControl<'a>,
    last: Mutex<(Option<Instant>, Option<String>)>,
}

impl Gate<'_> {
    fn paused_now(&self) -> Option<String> {
        let mut l = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if l.0.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            l.1 = (self.ctl.pause)();
            l.0 = Some(Instant::now());
        }
        l.1.clone()
    }

    /// Stops when cancelled; waits while paused (`report` hears when a wait starts and ends).
    fn check(&self, report: &dyn Fn(Option<String>)) -> Result<(), ScanError> {
        let mut waited = false;
        loop {
            if self.ctl.cancel.load(Ordering::Relaxed) {
                return Err(ScanError::Cancelled);
            }
            match self.paused_now() {
                None => {
                    if waited {
                        report(None);
                    }
                    return Ok(());
                }
                Some(why) => {
                    if !waited {
                        report(Some(why));
                        waited = true;
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
        }
    }
}

/// Runs a scan and saves its result (`index.bin`, `scan.json`). A cancelled scan saves nothing.
pub fn scan(input: &ScanInput, st: &Store, ctl: &ScanControl) -> Result<ScanResult, ScanError> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(input.threads.max(1))
        .thread_name(|i| format!("dxmod-dedup-{i}"))
        .start_handler({
            let bg = input.background;
            move |_| {
                if bg {
                    fsops::low_priority_thread();
                }
            }
        })
        .build()
        .map_err(|e| ScanError::Failed(format!("Не удалось запустить поиск: {e}")))?;
    pool.install(|| scan_in_pool(input, st, ctl))
}

fn scan_in_pool(input: &ScanInput, st: &Store, ctl: &ScanControl) -> Result<ScanResult, ScanError> {
    let started = Instant::now();
    let started_ms = now_ms();
    let gate = Gate { ctl, last: Mutex::new((None, None)) };
    let mut phases: BTreeMap<String, u64> = BTreeMap::new();
    let hashed = AtomicU64::new(0);
    let bytes = AtomicU64::new(0);
    let seen = AtomicU64::new(0);
    let paused: Mutex<Option<String>> = Mutex::new(None);
    let last_emit = Mutex::new(Instant::now() - Duration::from_secs(1));
    let emit = |phase: &'static str, fraction: f64, force: bool| {
        let mut l = last_emit.lock().unwrap_or_else(|e| e.into_inner());
        if !force && l.elapsed() < Duration::from_millis(200) {
            return;
        }
        *l = Instant::now();
        drop(l);
        (ctl.progress)(&ScanProgress {
            phase,
            fraction: fraction.clamp(0.0, 1.0),
            files_seen: seen.load(Ordering::Relaxed),
            files_hashed: hashed.load(Ordering::Relaxed),
            bytes_read: bytes.load(Ordering::Relaxed),
            paused: paused.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        });
    };
    let pause_report = |phase: &'static str, why: Option<String>| {
        *paused.lock().unwrap_or_else(|e| e.into_inner()) = why;
        emit(phase, 0.0, true);
    };
    emit("walk", 0.0, true);

    // ---- 1. the mod folders
    let mods_dir = &input.mods_dir;
    let rd = std::fs::read_dir(mods_dir).map_err(|e| {
        ScanError::Failed(format!("Не удалось прочитать папку модов {}: {e}", mods_dir.display()))
    })?;
    let mut folders: Vec<(String, bool)> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !is_service_folder(e))
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_gen = input.generators.contains(fold_case(&name).as_ref());
            (name, is_gen)
        })
        .collect();
    folders.sort();
    let mod_count = folders.len() as u64;

    // Generator outputs first: their paths.
    let gen_results: Vec<(Vec<u64>, Tally)> = folders
        .par_iter()
        .filter(|(_, g)| *g)
        .map(|(name, _)| {
            let mut t = Tally::default();
            let mut keys = Vec::new();
            let mut errs = Vec::new();
            walk(&mods_dir.join(name), &mut errs, &mut |_, fo, size, _| {
                t.walked += 1;
                keys.push(path_key(fo));
                let e = t.out.entry(Reason::GeneratorOutput).or_default();
                e.0 += 1;
                e.1 += size;
            });
            t.errors = errs;
            (keys, t)
        })
        .collect();
    let mut targets: HashSet<u64> = HashSet::new();
    let mut tally = Tally::default();
    for (keys, t) in gen_results {
        targets.extend(keys);
        tally = tally.merge(t);
    }
    gate.check(&|w| pause_report("walk", w))?;
    let kinds = &input.kinds;
    let is_target = |fo: &str| targets.contains(&path_key(fo));
    let walked = AtomicU64::new(0);
    let rest: Tally = folders
        .par_iter()
        .filter(|(_, g)| !*g)
        .map(|(name, _)| {
            let mut t = Tally::default();
            let mut errs = Vec::new();
            walk(&mods_dir.join(name), &mut errs, &mut |rel, fo, size, attrs| {
                t.walked += 1;
                match policy::classify(Place::Mod { generator: false }, fo, size, attrs, input.min, kinds, &is_target) {
                    Class::In(_) => t.eligible.push(Eligible { path: format!("{name}\\{rel}") }),
                    Class::Out(r) => {
                        let e = t.out.entry(r).or_default();
                        e.0 += 1;
                        e.1 += size;
                    }
                    Class::KindOff(_) => {}
                }
            });
            t.errors = errs;
            let n = walked.fetch_add(1, Ordering::Relaxed) + 1;
            emit("walk", n as f64 / mod_count.max(1) as f64, false);
            t
        })
        .reduce(Tally::default, Tally::merge);
    tally = tally.merge(rest);
    if let Some(ow) = &input.overwrite {
        let mut errs = Vec::new();
        let mut t = Tally::default();
        walk(ow, &mut errs, &mut |_, _, size, _| {
            t.walked += 1;
            let e = t.out.entry(Reason::Overwrite).or_default();
            e.0 += 1;
            e.1 += size;
        });
        t.errors = errs;
        tally = tally.merge(t);
    }
    drop(targets);
    phases.insert("walk".into(), started.elapsed().as_millis() as u64);
    seen.store(tally.eligible.len() as u64, Ordering::Relaxed);
    gate.check(&|w| pause_report("walk", w))?;

    // ---- 2. stamps by handle
    let t_stat = Instant::now();
    let total = tally.eligible.len().max(1) as f64;
    let done = AtomicU64::new(0);
    let stamped: Vec<Option<(String, FileStat)>> = tally
        .eligible
        .par_iter()
        .map(|e| {
            if ctl.cancel.load(Ordering::Relaxed) {
                return None;
            }
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(4096) {
                emit("stat", n as f64 / total, false);
            }
            let s = fsops::stat(&mods_dir.join(&e.path)).ok()?;
            Some((e.path.clone(), s))
        })
        .collect();
    if ctl.cancel.load(Ordering::Relaxed) {
        return Err(ScanError::Cancelled);
    }
    let mut recs: Vec<Rec> = Vec::with_capacity(stamped.len());
    let mut late_out: HashMap<Reason, (u64, u64)> = HashMap::new();
    for (path, s) in stamped.into_iter().flatten() {
        // The listing may have been stale: the handle decides.
        let reason = if s.attrs & fsops::ATTR_NEVER != 0 {
            Some(Reason::Attributes)
        } else if s.size < input.min.max(policy::MIN_FLOOR) {
            Some(Reason::Small)
        } else {
            None
        };
        if let Some(r) = reason {
            let e = late_out.entry(r).or_default();
            e.0 += 1;
            e.1 += s.size;
            continue;
        }
        recs.push(Rec {
            path,
            size: s.size,
            mtime: s.mtime,
            ctime: s.ctime,
            attrs: s.attrs,
            nlink: s.nlink,
            id: s.id,
            partial: None,
            full: None,
        });
    }
    for (r, (f, b)) in late_out {
        let e = tally.out.entry(r).or_default();
        e.0 += f;
        e.1 += b;
    }
    recs.sort_by(|a, b| a.path.cmp(&b.path));
    seen.store(recs.len() as u64, Ordering::Relaxed);
    phases.insert("stat".into(), t_stat.elapsed().as_millis() as u64);

    // ---- 3. hashes from the cache
    let old = index::load(&st.path(store::INDEX)).unwrap_or_default();
    {
        let by_path: HashMap<String, &Rec> = old.iter().map(|r| (fold_case(&r.path).into_owned(), r)).collect();
        let by_id: HashMap<FileId, &Rec> = old.iter().filter(|r| r.partial.is_some()).map(|r| (r.id, r)).collect();
        for r in &mut recs {
            let hit = by_path
                .get(fold_case(&r.path).as_ref())
                .filter(|o| o.size == r.size && o.mtime == r.mtime && o.id == r.id)
                .or_else(|| by_id.get(&r.id).filter(|o| o.size == r.size && o.mtime == r.mtime));
            if let Some(o) = hit {
                r.partial = o.partial;
                r.full = o.full;
            }
        }
    }

    // ---- 4. size groups of physical files → partial hashes
    let t_part = Instant::now();
    let mut phys: HashMap<FileId, Vec<usize>> = HashMap::new();
    for (i, r) in recs.iter().enumerate() {
        phys.entry(r.id).or_default().push(i);
    }
    let mut by_size: HashMap<u64, Vec<FileId>> = HashMap::new();
    for (id, idx) in &phys {
        by_size.entry(recs[idx[0]].size).or_default().push(*id);
    }
    let mut cand: Vec<FileId> = by_size.values().filter(|v| v.len() >= 2).flatten().copied().collect();
    cand.sort_by(|a, b| recs[phys[a][0]].path.cmp(&recs[phys[b][0]].path));
    let need_partial: Vec<FileId> = cand.iter().filter(|id| recs[phys[id][0]].partial.is_none()).copied().collect();
    let total = need_partial.len().max(1) as f64;
    let done = AtomicU64::new(0);
    let failures: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let partials: Vec<Option<(FileId, hash::Partial)>> = need_partial
        .par_iter()
        .map(|id| {
            gate.check(&|w| pause_report("partial", w)).ok()?;
            let r = &recs[phys[id][0]];
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            emit("partial", n as f64 / total, false);
            match hash::partial(&mods_dir.join(&r.path), r.size) {
                Ok(Some(p)) => {
                    hashed.fetch_add(1, Ordering::Relaxed);
                    bytes.fetch_add(p.bytes, Ordering::Relaxed);
                    Some((*id, p))
                }
                Ok(None) => None,
                Err(e) => {
                    let mut f = failures.lock().unwrap_or_else(|e| e.into_inner());
                    if f.len() < 50 {
                        f.push(format!("{}: {e}", r.path));
                    }
                    None
                }
            }
        })
        .collect();
    if ctl.cancel.load(Ordering::Relaxed) {
        return Err(ScanError::Cancelled);
    }
    for (id, p) in partials.into_iter().flatten() {
        for &i in &phys[&id] {
            recs[i].partial = Some(p.xxh);
            if p.full.is_some() {
                recs[i].full = p.full;
            }
        }
    }
    phases.insert("partial".into(), t_part.elapsed().as_millis() as u64);

    // ---- 5. full hashes where the partial ones collide
    let t_full = Instant::now();
    let mut by_part: HashMap<(u64, u128), Vec<FileId>> = HashMap::new();
    for id in &cand {
        let r = &recs[phys[id][0]];
        if let Some(p) = r.partial {
            by_part.entry((r.size, p)).or_default().push(*id);
        }
    }
    let mut need_full: Vec<FileId> = by_part
        .values()
        .filter(|v| v.len() >= 2)
        .flatten()
        .filter(|id| recs[phys[id][0]].full.is_none())
        .copied()
        .collect();
    need_full.sort_by(|a, b| recs[phys[b][0]].size.cmp(&recs[phys[a][0]].size));
    let total_bytes: u64 = need_full.iter().map(|id| recs[phys[id][0]].size).sum::<u64>().max(1);
    let done_bytes = AtomicU64::new(0);
    let stop = || ctl.cancel.load(Ordering::Relaxed);
    let fulls: Vec<Option<(FileId, Digest)>> = need_full
        .par_iter()
        .map(|id| {
            gate.check(&|w| pause_report("full", w)).ok()?;
            let r = &recs[phys[id][0]];
            let res = hash::full(&mods_dir.join(&r.path), r.size, &stop);
            let n = done_bytes.fetch_add(r.size, Ordering::Relaxed) + r.size;
            emit("full", n as f64 / total_bytes as f64, false);
            match res {
                Ok(Some(d)) => {
                    hashed.fetch_add(1, Ordering::Relaxed);
                    bytes.fetch_add(r.size, Ordering::Relaxed);
                    Some((*id, d))
                }
                Ok(None) => None,
                Err(e) => {
                    let mut f = failures.lock().unwrap_or_else(|e| e.into_inner());
                    if f.len() < 50 {
                        f.push(format!("{}: {e}", r.path));
                    }
                    None
                }
            }
        })
        .collect();
    if ctl.cancel.load(Ordering::Relaxed) {
        return Err(ScanError::Cancelled);
    }
    for (id, d) in fulls.into_iter().flatten() {
        for &i in &phys[&id] {
            recs[i].full = Some(d);
        }
    }
    phases.insert("full".into(), t_full.elapsed().as_millis() as u64);

    // ---- 6. the result
    emit("save", 1.0, true);
    let t_save = Instant::now();
    let groups = groups_of(&recs);
    let mut left_out: Vec<LeftOut> = tally
        .out
        .iter()
        .map(|(r, (f, b))| LeftOut { reason: *r, files: *f, bytes: *b })
        .collect();
    left_out.sort_by_key(|l| l.reason);
    let mut sizes: Vec<u64> = recs.iter().map(|r| r.size).collect();
    sizes.sort_unstable();
    let mut errors = tally.errors;
    errors.extend(failures.into_inner().unwrap_or_default());
    errors.truncate(50);
    let mut summary = ScanSummary {
        version: SUMMARY_VERSION,
        mods_dir: mods_dir.display().to_string(),
        started_ms,
        finished_ms: 0,
        duration_ms: 0,
        min: input.min.max(policy::MIN_FLOOR),
        kinds: input.kinds.iter().copied().collect(),
        mods: mod_count,
        files_walked: tally.walked,
        files_seen: recs.len() as u64,
        files_hashed: hashed.load(Ordering::Relaxed),
        bytes_read: bytes.load(Ordering::Relaxed),
        left_out,
        sizes,
        errors,
        phases_ms: phases,
    };
    // Nothing new: the cache on disk is this very list.
    if hashed.load(Ordering::Relaxed) > 0 || recs != old {
        index::save(&st.path(store::INDEX), &recs)
            .map_err(|e| ScanError::Failed(format!("Не удалось сохранить кэш поиска: {e}")))?;
    }
    summary.phases_ms.insert("save".into(), t_save.elapsed().as_millis() as u64);
    summary.finished_ms = now_ms();
    summary.duration_ms = started.elapsed().as_millis() as u64;
    st.write_json(store::SCAN, &summary)
        .map_err(|e| ScanError::Failed(format!("Не удалось сохранить итог поиска: {e}")))?;
    Ok(ScanResult { summary, recs, groups })
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// A folder of `mods\` that is never a mod, as doryx-core and MO2 see it
/// (`doryx_core::mods::scan_mod_folders`, MO2's `QDir(Dirs | NoDotAndDotDot)`): DXMod's own service
/// folders `.dxmod-*` (the cross-volume `.dxmod-replaced`, «Примерочная»'s `.dxmod-tryon`), even
/// when their hidden flag is lost, and every hidden folder.
pub fn is_service_folder(e: &std::fs::DirEntry) -> bool {
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    e.file_name().to_string_lossy().starts_with(".dxmod-")
        || e.metadata().is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
}
