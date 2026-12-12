//! The per-plugin cache of walks (`<dxmod-data>\cache\worldmap\<hash of the path>.bin`, §2.2 #2)
//! and the in-memory store the app keeps between scans.
//!
//! A cache file is valid for one (folded path, size, modification time) and [`VERSION`]; anything
//! else, or a damaged file, reads as a miss and the plugin is walked again. Files are written
//! through a temporary file and a rename (a cut write never looks complete). Only plugins with
//! world data, or damaged ones, get a file: the others cost one pass over their top-group headers.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;

use super::walk::{Edges, FullName, Kind, PluginWalk, Row, WorldRec, walk_file};

const MAGIC: &[u8; 4] = b"DXWM";
/// Bumped whenever the walk or this format changes (other versions are walked again).
pub const VERSION: u32 = 1;

/// What a cached walk is valid for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CacheKey {
    /// Folded physical path.
    pub path: String,
    pub size: u64,
    pub mtime_ms: i64,
}

impl CacheKey {
    /// The key of the file at `path` now (`None` when it cannot be read).
    pub fn of(path: &Path) -> Option<CacheKey> {
        let m = std::fs::metadata(path).ok()?;
        let mtime_ms = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        Some(CacheKey {
            path: fold(path),
            size: m.len(),
            mtime_ms,
        })
    }
}

fn fold(path: &Path) -> String {
    doryx_core::text::fold_case(&path.to_string_lossy()).into_owned()
}

/// FNV-1a 64 of a folded path: the cache file's name.
fn name_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The cache file of a plugin path.
pub fn cache_file(dir: &Path, key: &CacheKey) -> PathBuf {
    dir.join(format!("{:016x}.bin", name_hash(&key.path)))
}

struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }
    fn str(&mut self, s: &str) {
        let n = s.len().min(u32::MAX as usize);
        self.u32(n as u32);
        self.0.extend_from_slice(&s.as_bytes()[..n]);
    }
    fn opt_u32(&mut self, v: Option<u32>) {
        match v {
            Some(v) => {
                self.u8(1);
                self.u32(v);
            }
            None => self.u8(0),
        }
    }
    fn opt_f32(&mut self, v: Option<f32>) {
        self.opt_u32(v.map(f32::to_bits));
    }
}

struct R<'a> {
    d: &'a [u8],
    at: usize,
}

impl R<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.d.get(self.at..end)?;
        self.at = end;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])))
    }
    fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    fn opt_u32(&mut self) -> Option<Option<u32>> {
        match self.u8()? {
            0 => Some(None),
            1 => Some(Some(self.u32()?)),
            _ => None,
        }
    }
    fn opt_f32(&mut self) -> Option<Option<f32>> {
        Some(self.opt_u32()?.map(f32::from_bits))
    }
    /// A count that cannot be larger than the bytes left / `min_item`.
    fn count(&mut self, min_item: usize) -> Option<usize> {
        let n = self.u32()? as usize;
        (n.saturating_mul(min_item) <= self.d.len().saturating_sub(self.at)).then_some(n)
    }
}

/// The bytes of a cache file for `walk` of the file `key`.
pub fn encode(key: &CacheKey, walk: &PluginWalk) -> Vec<u8> {
    let mut w = W(Vec::with_capacity(
        64 + walk.rows.len() * 28 + walk.edges.len() * 272,
    ));
    w.0.extend_from_slice(MAGIC);
    w.u32(VERSION);
    w.str(&key.path);
    w.u64(key.size);
    w.u64(key.mtime_ms as u64);
    w.u8(u8::from(walk.ok));
    w.u8(u8::from(walk.complete));
    w.u8(u8::from(walk.localized));
    match &walk.error {
        Some(e) => {
            w.u8(1);
            w.str(e);
        }
        None => w.u8(0),
    }
    w.u32(walk.masters.len() as u32);
    for m in &walk.masters {
        w.str(m);
    }
    w.u32(walk.world_forms.len() as u32);
    for f in &walk.world_forms {
        w.u32(*f);
    }
    w.u32(walk.worlds.len() as u32);
    for x in &walk.worlds {
        w.u32(x.form);
        w.str(&x.edid);
        match &x.full {
            None => w.u8(0),
            Some(FullName::Text(t)) => {
                w.u8(1);
                w.str(t);
            }
            Some(FullName::Id(i)) => {
                w.u8(2);
                w.u32(*i);
            }
        }
        w.opt_u32(x.parent);
        w.opt_f32(x.default_land);
        w.opt_f32(x.default_water);
    }
    w.u32(walk.rows.len() as u32);
    for r in &walk.rows {
        w.u32(r.form);
        w.u16(r.world);
        w.u8(r.kind as u8);
        w.u8(r.flags);
        w.u16(r.x as u16);
        w.u16(r.y as u16);
        w.u64(r.hash);
        w.u64(r.offset);
    }
    w.u32(walk.edges.len() as u32);
    for (row, e) in &walk.edges {
        w.u32(*row);
        w.f32(e.offset);
        for s in e.sums {
            w.u16(s as u16);
        }
    }
    w.0
}

/// Reads a cache file made for `key`; `None` for another file, version or damage.
pub fn decode(data: &[u8], key: &CacheKey) -> Option<PluginWalk> {
    let mut r = R { d: data, at: 0 };
    if r.take(4)? != MAGIC || r.u32()? != VERSION {
        return None;
    }
    if r.str()? != key.path || r.u64()? != key.size || r.u64()? as i64 != key.mtime_ms {
        return None;
    }
    let mut out = PluginWalk {
        ok: r.u8()? != 0,
        complete: r.u8()? != 0,
        localized: r.u8()? != 0,
        ..PluginWalk::default()
    };
    out.error = match r.u8()? {
        0 => None,
        1 => Some(r.str()?),
        _ => return None,
    };
    for _ in 0..r.count(4)? {
        out.masters.push(r.str()?);
    }
    for _ in 0..r.count(4)? {
        out.world_forms.push(r.u32()?);
    }
    for _ in 0..r.count(8)? {
        let form = r.u32()?;
        let edid = r.str()?;
        let full = match r.u8()? {
            0 => None,
            1 => Some(FullName::Text(r.str()?)),
            2 => Some(FullName::Id(r.u32()?)),
            _ => return None,
        };
        out.worlds.push(WorldRec {
            form,
            edid,
            full,
            parent: r.opt_u32()?,
            default_land: r.opt_f32()?,
            default_water: r.opt_f32()?,
        });
    }
    let n = r.count(28)?;
    out.rows.reserve_exact(n);
    for _ in 0..n {
        let form = r.u32()?;
        let world = r.u16()?;
        let kind = Kind::from_u8(r.u8()?)?;
        let flags = r.u8()?;
        let x = r.u16()? as i16;
        let y = r.u16()? as i16;
        if usize::from(world) >= out.world_forms.len() {
            return None;
        }
        out.rows.push(Row {
            form,
            world,
            kind,
            flags,
            x,
            y,
            hash: r.u64()?,
            offset: r.u64()?,
        });
    }
    let n = r.count(272)?;
    out.edges.reserve_exact(n);
    for _ in 0..n {
        let row = r.u32()?;
        let offset = r.f32()?;
        let mut sums = [0i16; 132];
        for s in &mut sums {
            *s = r.u16()? as i16;
        }
        if row as usize >= out.rows.len()
            || out.edges.last().is_some_and(|l: &(u32, Edges)| l.0 >= row)
        {
            return None;
        }
        out.edges.push((row, Edges { offset, sums }));
    }
    (r.at == data.len()).then_some(out)
}

/// Where a walk came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Got {
    Memory,
    Disk,
    Walked,
}

/// Counts of one [`WalkStore::load`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadStats {
    pub memory: usize,
    pub disk: usize,
    pub walked: usize,
    /// Cache files that could not be written (the walk is still used).
    pub write_errors: usize,
    pub bytes_walked: u64,
}

/// The walks of the last scan, kept in memory, plus the disk cache.
#[derive(Debug, Default)]
pub struct WalkStore {
    dir: Option<PathBuf>,
    mem: HashMap<CacheKey, Arc<PluginWalk>>,
}

impl WalkStore {
    /// A store with its disk cache in `dir` (`None` = memory only).
    pub fn new(dir: Option<PathBuf>) -> WalkStore {
        WalkStore {
            dir,
            mem: HashMap::new(),
        }
    }

    /// Walks kept in memory.
    pub fn len(&self) -> usize {
        self.mem.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mem.is_empty()
    }

    /// Drops the walk of `path` from memory, so the next load takes it from the disk cache or
    /// walks it again. Returns whether it was kept.
    pub fn forget(&mut self, path: &Path) -> bool {
        let folded = fold(path);
        let before = self.mem.len();
        self.mem.retain(|k, _| k.path != folded);
        self.mem.len() != before
    }

    /// The walk of every path (in parallel): from memory, the disk cache or a new walk
    /// (`refresh`: always a new walk). `progress(done, total)` is called from worker threads.
    /// Afterwards the store keeps only these plugins. A file that cannot be read gives `None`.
    pub fn load(
        &mut self,
        paths: &[PathBuf],
        refresh: bool,
        progress: &(dyn Fn(usize, usize) + Sync),
    ) -> (Vec<Option<Arc<PluginWalk>>>, LoadStats) {
        let keys: Vec<Option<CacheKey>> = paths.par_iter().map(|p| CacheKey::of(p)).collect();
        let done = std::sync::atomic::AtomicUsize::new(0);
        let total = paths.len();
        let mem = &self.mem;
        let dir = self.dir.as_deref();
        let got: Vec<Option<Loaded>> = paths
            .par_iter()
            .zip(keys.par_iter())
            .map(|(path, key)| {
                let key = key.clone()?;
                let r = load_one(path, &key, mem, dir, refresh);
                let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                progress(n, total);
                Some((key, r.0, r.1, r.2, r.3))
            })
            .collect();
        let mut stats = LoadStats::default();
        let mut next = HashMap::with_capacity(got.len());
        let mut out = Vec::with_capacity(got.len());
        for g in got {
            match g {
                Some((key, walk, how, write_failed, bytes)) => {
                    match how {
                        Got::Memory => stats.memory += 1,
                        Got::Disk => stats.disk += 1,
                        Got::Walked => {
                            stats.walked += 1;
                            stats.bytes_walked += bytes;
                        }
                    }
                    stats.write_errors += usize::from(write_failed);
                    next.insert(key, walk.clone());
                    out.push(Some(walk));
                }
                None => out.push(None),
            }
        }
        self.mem = next;
        (out, stats)
    }
}

/// One plugin's load: (key, walk, where from, a cache write failed, bytes walked).
type Loaded = (CacheKey, Arc<PluginWalk>, Got, bool, u64);

/// (walk, where from, a cache write failed, bytes walked).
fn load_one(
    path: &Path,
    key: &CacheKey,
    mem: &HashMap<CacheKey, Arc<PluginWalk>>,
    dir: Option<&Path>,
    refresh: bool,
) -> (Arc<PluginWalk>, Got, bool, u64) {
    if !refresh {
        if let Some(w) = mem.get(key) {
            return (w.clone(), Got::Memory, false, 0);
        }
        if let Some(dir) = dir
            && let Ok(d) = std::fs::read(cache_file(dir, key))
            && let Some(w) = decode(&d, key)
        {
            return (Arc::new(w), Got::Disk, false, 0);
        }
    }
    let walk = walk_file(path);
    let mut failed = false;
    if let Some(dir) = dir
        && (walk.has_world_data() || !walk.complete)
    {
        let file = cache_file(dir, key);
        failed = std::fs::create_dir_all(dir).is_err()
            || doryx_core::fsutil::atomic_write(&file, &encode(key, &walk)).is_err();
    }
    (Arc::new(walk), Got::Walked, failed, key.size)
}
