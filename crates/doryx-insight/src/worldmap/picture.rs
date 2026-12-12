//! The pictures under the cells (`docs\notes\conflict-map-design.md` §1.8, §2.2 «Pictures»).
//!
//! * **Paper map**: a flat-map mod (FWMF and the paper maps made for it) puts a flat textured quad
//!   into the world's level-32 terrain LOD mesh `meshes\terrain\<world>\<world>.32.<x>.<y>.btr`.
//!   The winning loose copies are read; a part counts when it is flat, its slot-0 texture is one
//!   big DDS (≥ [`PAPER_MIN_SIDE`] px) used whole (UVs span 0..1), and `u = a·x + b`,
//!   `v = c·y + d` fit its vertices with a residual ≈ 0 ([`MAX_FIT_RESIDUAL`]). Positions are
//!   taken as world units, else relative to the chunk's corner; the variant that puts at least
//!   half of the world's touched cells on the picture wins, otherwise there is no paper map.
//!   The winning `<world>.32.0.0.btr` is always tried; other chunks only from origins that
//!   provide few level-32 files of the world (an LOD generator's output has many, none flat).
//! * **Relief**: the winning `LAND` heights (re-read by offset), hill-shaded with a height tint;
//!   water from the winning `CELL`'s `XCLW`, else the world's default. [`relief_px`] picks the
//!   pixels per cell so the long side stays ≤ [`MAX_IMAGE`] (Tamriel: 32 px, 3 808 × 3 008).
//!
//! Both are served at most [`MAX_IMAGE`] px on the long side (the DDS preview's own limit).
//! Read-only: meshes, textures and plugins are only read.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rayon::prelude::*;

use super::Scan;
use super::cache::CacheKey;
use super::compare::read_record;
use super::model::Transform;
use super::walk::{CELL_UNITS, f32_at, heights, subrecords};
use crate::{dds, nif};

/// The long side of a served picture.
pub const MAX_IMAGE: u32 = dds::MAX_SIZE;
/// The smallest paper-map texture (long side).
pub const PAPER_MIN_SIDE: u32 = 1024;
/// The largest UV residual of an accepted fit.
pub const MAX_FIT_RESIDUAL: f64 = 1e-4;
/// Level-32 files of one world an origin may provide and still be read as a paper map.
const MAX_PAPER_FILES: usize = 4;
/// The biggest `.btr` read.
const MAX_BTR_BYTES: u64 = 64 << 20;
/// The share of touched cells a paper map must show.
const MIN_COVERAGE: f64 = 0.5;
/// Bumped when the relief drawing changes (old PNGs are not reused).
pub const RELIEF_VERSION: u32 = 1;

fn fold(s: &str) -> String {
    doryx_core::text::fold_case(s).into_owned()
}

/// The profile's loose files by priority (Data, mods, Overwrite), with each origin's
/// `meshes\terrain` world folders read once.
#[derive(Debug, Clone, Default)]
pub struct LooseFiles {
    /// (origin name, folder), lowest priority first.
    roots: Vec<(String, PathBuf)>,
    /// Folded world folder → origins that have `meshes\terrain\<world>`, ascending.
    terrain: HashMap<String, Vec<usize>>,
}

impl LooseFiles {
    /// `roots`: (origin name, folder), lowest priority first.
    pub fn new(roots: Vec<(String, PathBuf)>) -> LooseFiles {
        let found: Vec<Vec<String>> = roots
            .par_iter()
            .map(|(_, root)| {
                std::fs::read_dir(root.join("meshes").join("terrain"))
                    .map(|rd| {
                        rd.flatten()
                            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                            .map(|e| fold(&e.file_name().to_string_lossy()))
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        let mut terrain: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, worlds) in found.into_iter().enumerate() {
            for w in worlds {
                terrain.entry(w).or_default().push(i);
            }
        }
        LooseFiles { roots, terrain }
    }

    /// The winning loose copy of `rel` (backslashes) and its origin.
    pub fn find(&self, rel: &str) -> Option<(PathBuf, String)> {
        self.roots.iter().rev().find_map(|(name, root)| {
            let p = root.join(rel);
            p.is_file().then(|| (p, name.clone()))
        })
    }

    /// Winning copies of `meshes\terrain\<world>\<world>.32.*.btr`: (folded file name, path,
    /// origin index).
    fn level32(&self, world: &str) -> Vec<(String, PathBuf, usize)> {
        let w = fold(world);
        let Some(origins) = self.terrain.get(&w) else {
            return Vec::new();
        };
        let prefix = format!("{w}.32.");
        let mut seen: HashMap<String, (PathBuf, usize)> = HashMap::new();
        for &oi in origins.iter().rev() {
            let Ok(rd) =
                std::fs::read_dir(self.roots[oi].1.join("meshes").join("terrain").join(&w))
            else {
                continue;
            };
            for e in rd.flatten() {
                let n = fold(&e.file_name().to_string_lossy());
                if n.starts_with(&prefix)
                    && n.ends_with(".btr")
                    && e.file_type().is_ok_and(|t| t.is_file())
                {
                    seen.entry(n).or_insert((e.path(), oi));
                }
            }
        }
        let mut out: Vec<(String, PathBuf, usize)> =
            seen.into_iter().map(|(n, (p, o))| (n, p, o)).collect();
        out.sort();
        out
    }
}

/// A flat part of a mesh with its whole texture: `u = au·x + bu`, `v = av·y + bv`.
#[derive(Debug, Clone, PartialEq)]
pub struct MeshFit {
    /// The slot-0 texture as the mesh names it.
    pub texture: String,
    pub au: f64,
    pub bu: f64,
    pub av: f64,
    pub bv: f64,
    /// The largest UV residual.
    pub residual: f64,
}

/// Least squares `y = a·x + b` and the largest residual; `None` without spread in x.
fn line_fit(pts: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let n = pts.len() as f64;
    let (sx, sy) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let (mx, my) = (sx / n, sy / n);
    let (mut sxx, mut sxy) = (0.0, 0.0);
    for p in pts {
        sxx += (p.0 - mx) * (p.0 - mx);
        sxy += (p.0 - mx) * (p.1 - my);
    }
    if sxx <= f64::EPSILON {
        return None;
    }
    let a = sxy / sxx;
    let b = my - a * mx;
    let res = pts
        .iter()
        .map(|p| (p.1 - (a * p.0 + b)).abs())
        .fold(0.0, f64::max);
    Some((a, b, res))
}

/// The parts of `mesh` that can be a paper map: flat (z spread ≤ 1 unit), UVs spanning ≥ 0.9 of
/// the texture both ways, a slot-0 texture, and a linear UV fit with a residual ≤
/// [`MAX_FIT_RESIDUAL`].
pub fn fit_mesh(mesh: &nif::Mesh) -> Vec<MeshFit> {
    let mut out = Vec::new();
    for part in &mesh.parts {
        let Some(uv) = &part.uvs else { continue };
        if part.positions.len() < 3 || uv.len() != part.positions.len() {
            continue;
        }
        let Some(tex) = part
            .textures
            .iter()
            .find(|t| t.slot == 0 && !t.path.trim().is_empty())
        else {
            continue;
        };
        let span = |vals: &mut dyn Iterator<Item = f32>| {
            vals.fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
        };
        let z = span(&mut part.positions.iter().map(|p| p[2]));
        let u = span(&mut uv.iter().map(|t| t[0]));
        let v = span(&mut uv.iter().map(|t| t[1]));
        if z.1 - z.0 > 1.0 || u.1 - u.0 < 0.9 || v.1 - v.0 < 0.9 {
            continue;
        }
        let xs: Vec<(f64, f64)> = part
            .positions
            .iter()
            .zip(uv)
            .map(|(p, t)| (f64::from(p[0]), f64::from(t[0])))
            .collect();
        let ys: Vec<(f64, f64)> = part
            .positions
            .iter()
            .zip(uv)
            .map(|(p, t)| (f64::from(p[1]), f64::from(t[1])))
            .collect();
        let (Some((au, bu, ru)), Some((av, bv, rv))) = (line_fit(&xs), line_fit(&ys)) else {
            continue;
        };
        let residual = ru.max(rv);
        if residual <= MAX_FIT_RESIDUAL {
            out.push(MeshFit {
                texture: tex.path.clone(),
                au,
                bu,
                av,
                bv,
                residual,
            });
        }
    }
    out
}

/// The fits of `.btr` files by (path, size, time): a mesh is parsed once per change.
#[derive(Debug, Default)]
pub struct FitCache {
    map: Mutex<HashMap<CacheKey, Arc<Vec<MeshFit>>>>,
}

impl FitCache {
    /// The fits of the mesh at `path` (none when it cannot be read).
    pub fn fits(&self, path: &Path) -> Arc<Vec<MeshFit>> {
        let Some(key) = CacheKey::of(path) else {
            return Arc::default();
        };
        if let Some(v) = self.map.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return v.clone();
        }
        let fits = if key.size > MAX_BTR_BYTES {
            Vec::new()
        } else {
            std::fs::read(path)
                .ok()
                .and_then(|b| nif::parse(&b).ok())
                .map(|m| fit_mesh(&m))
                .unwrap_or_default()
        };
        let fits = Arc::new(fits);
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, fits.clone());
        fits
    }

    /// Meshes kept.
    pub fn len(&self) -> usize {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A texture path of a mesh as a Data-relative path (`textures\…`).
fn texture_rel(p: &str) -> String {
    let mut s = fold(p).replace('/', "\\");
    s = s.trim_start_matches('\\').to_owned();
    if let Some(rest) = s.strip_prefix("data\\") {
        s = rest.to_owned();
    }
    if !s.starts_with("textures\\") {
        s = format!("textures\\{s}");
    }
    s
}

/// The DDS header of a file (`None` when it is not a DDS DXMod can draw).
fn dds_size(path: &Path) -> Option<(u32, u32)> {
    let mut f = File::open(path).ok()?;
    let mut head = vec![0u8; dds::HEADER_DX10_LEN];
    let n = f.read(&mut head).ok()?;
    head.truncate(n);
    let h = dds::DdsHeader::parse(&head).ok()?;
    h.supported().then_some((h.width, h.height))
}

/// An accepted paper map of one world.
#[derive(Debug, Clone, PartialEq)]
pub struct PaperMap {
    /// The texture (the winning loose copy) and its origin (mod name).
    pub texture: PathBuf,
    pub origin: String,
    pub width: u32,
    pub height: u32,
    /// `u = au·x + bu`, `v = av·y + bv` in world units.
    pub au: f64,
    pub bu: f64,
    pub av: f64,
    pub bv: f64,
    /// The mesh it was fitted from.
    pub btr: PathBuf,
}

impl PaperMap {
    /// The contract's transform for a picture of `w` × `h` px: grid units → pixels.
    pub fn transform(&self, w: u32, h: u32) -> Transform {
        let (w, h) = (f64::from(w), f64::from(h));
        let units = f64::from(CELL_UNITS);
        Transform {
            ax: self.au * units * w,
            bx: self.bu * w,
            ay: self.av * units * h,
            by: self.bv * h,
        }
    }
}

/// The chunk corner of `<world>.32.<x>.<y>.btr` (cells).
fn chunk_of(name: &str) -> Option<(i32, i32)> {
    let stem = name.strip_suffix(".btr")?;
    let mut it = stem.rsplitn(3, '.');
    let y = it.next()?.parse().ok()?;
    let x = it.next()?.parse().ok()?;
    Some((x, y))
}

/// The paper map of world `edid` among the loose files, checked against the world's touched
/// `cells`; `None` when there is none. Meshes are parsed through `cache`.
pub fn find_paper(
    files: &LooseFiles,
    edid: &str,
    cells: &[(i16, i16)],
    cache: &FitCache,
) -> Option<PaperMap> {
    let cands = files.level32(edid);
    let mut per_origin: HashMap<usize, usize> = HashMap::new();
    for c in &cands {
        *per_origin.entry(c.2).or_default() += 1;
    }
    // `<world>.32.0.0.btr` is always tried (FWMF replaces every level-32 chunk of Tamriel and puts
    // the flat map into this one); other chunks only from origins with few of them.
    let zero = format!("{}.32.0.0.btr", fold(edid));
    let mut cands: Vec<_> = cands
        .into_iter()
        .filter(|c| c.0 == zero || per_origin[&c.2] <= MAX_PAPER_FILES)
        .collect();
    cands.sort_by_key(|c| (c.0 != zero, c.0.clone()));
    let units = f64::from(CELL_UNITS);
    for (name, path, _) in cands {
        let chunk = chunk_of(&name).unwrap_or((0, 0));
        for fit in cache.fits(&path).iter() {
            let Some((tex, origin)) = files.find(&texture_rel(&fit.texture)) else {
                continue;
            };
            let Some((width, height)) = dds_size(&tex) else {
                continue;
            };
            if width.max(height) < PAPER_MIN_SIDE {
                continue;
            }
            let mut offsets = vec![(0.0, 0.0)];
            if chunk != (0, 0) {
                offsets.push((f64::from(chunk.0) * units, f64::from(chunk.1) * units));
            }
            for (ox, oy) in offsets {
                let (bu, bv) = (fit.bu - fit.au * ox, fit.bv - fit.av * oy);
                let inside = cells
                    .iter()
                    .filter(|(x, y)| {
                        let u = fit.au * (f64::from(*x) + 0.5) * units + bu;
                        let v = fit.av * (f64::from(*y) + 0.5) * units + bv;
                        (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)
                    })
                    .count();
                if cells.is_empty() || inside as f64 >= MIN_COVERAGE * cells.len() as f64 {
                    return Some(PaperMap {
                        texture: tex,
                        origin,
                        width,
                        height,
                        au: fit.au,
                        bu,
                        av: fit.av,
                        bv,
                        btr: path.clone(),
                    });
                }
            }
        }
    }
    None
}

/// Pixels per cell of a relief of `cells_w` × `cells_h` cells: the largest of 32, 16, 8, 4, 2, 1
/// that keeps the long side ≤ [`MAX_IMAGE`]; `None` for a world too big for 1 px per cell.
pub fn relief_px(cells_w: u32, cells_h: u32) -> Option<u32> {
    [32u32, 16, 8, 4, 2, 1]
        .into_iter()
        .find(|px| cells_w.max(cells_h).saturating_mul(*px) <= MAX_IMAGE)
}

/// What a relief is drawn from.
#[derive(Debug, Clone, PartialEq)]
pub struct ReliefJob {
    /// Changes whenever a winner, its file or the drawing changes (the PNG cache key).
    pub stamp: u64,
    pub min_x: i16,
    pub max_x: i16,
    pub min_y: i16,
    pub max_y: i16,
    pub px: u32,
    pub default_land: f32,
    pub default_water: f32,
    /// The winning `LAND` per grid: (grid, plugin file, record offset).
    pub lands: Vec<((i16, i16), PathBuf, u64)>,
    /// The winning `CELL` per grid (water height).
    pub cells: Vec<((i16, i16), PathBuf, u64)>,
}

impl ReliefJob {
    pub fn width(&self) -> u32 {
        (i32::from(self.max_x) - i32::from(self.min_x) + 1) as u32 * self.px
    }

    pub fn height(&self) -> u32 {
        (i32::from(self.max_y) - i32::from(self.min_y) + 1) as u32 * self.px
    }

    /// Grid units → pixels (north up).
    pub fn transform(&self) -> Transform {
        let px = f64::from(self.px);
        Transform {
            ax: px,
            bx: -f64::from(self.min_x) * px,
            ay: -px,
            by: (f64::from(self.max_y) + 1.0) * px,
        }
    }
}

/// FNV-1a 64.
struct Fnv(u64);

impl Fnv {
    fn write(&mut self, d: &[u8]) {
        for &b in d {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

impl Scan {
    /// The relief of world `key`; `None` without winning landscape or for a world too big.
    pub fn relief_job(&self, key: &str) -> Option<ReliefJob> {
        let w = self.world_by_key(key)?;
        if w.land.is_empty() {
            return None;
        }
        let (mut x0, mut x1, mut y0, mut y1) = (i16::MAX, i16::MIN, i16::MAX, i16::MIN);
        for ((x, y), _) in &w.land {
            x0 = x0.min(*x);
            x1 = x1.max(*x);
            y0 = y0.min(*y);
            y1 = y1.max(*y);
        }
        let px = relief_px(
            (i32::from(x1) - i32::from(x0) + 1) as u32,
            (i32::from(y1) - i32::from(y0) + 1) as u32,
        )?;
        let mut h = Fnv(0xcbf2_9ce4_8422_2325);
        h.write(&RELIEF_VERSION.to_le_bytes());
        h.write(key.as_bytes());
        h.write(&px.to_le_bytes());
        let mut stamps: HashMap<u16, (u64, i64)> = HashMap::new();
        let mut list =
            |items: &[((i16, i16), u32)], h: &mut Fnv| -> Vec<((i16, i16), PathBuf, u64)> {
                items
                    .iter()
                    .map(|&(g, e)| {
                        let en = self.entries[e as usize];
                        let p = &self.plugins[usize::from(en.plugin)].path;
                        let st = *stamps.entry(en.plugin).or_insert_with(|| {
                            CacheKey::of(p).map_or((0, 0), |k| (k.size, k.mtime_ms))
                        });
                        let off = self.row(&en).offset;
                        h.write(&g.0.to_le_bytes());
                        h.write(&g.1.to_le_bytes());
                        h.write(fold(&p.to_string_lossy()).as_bytes());
                        h.write(&st.0.to_le_bytes());
                        h.write(&st.1.to_le_bytes());
                        h.write(&off.to_le_bytes());
                        (g, p.clone(), off)
                    })
                    .collect()
            };
        let lands = list(&w.land, &mut h);
        h.write(b"|");
        let cells = list(&w.water, &mut h);
        let default_land = w.default_land.filter(|v| v.is_finite()).unwrap_or(-2048.0);
        let default_water = w.default_water.filter(|v| v.is_finite()).unwrap_or(0.0);
        h.write(&default_land.to_le_bytes());
        h.write(&default_water.to_le_bytes());
        Some(ReliefJob {
            stamp: h.0,
            min_x: x0,
            max_x: x1,
            min_y: y0,
            max_y: y1,
            px,
            default_land,
            default_water,
            lands,
            cells,
        })
    }

    /// The grids of world `key`'s touched cells (for the paper map's coverage check).
    pub fn touched_cells(&self, key: &str) -> Vec<(i16, i16)> {
        self.world_by_key(key)
            .map(|w| {
                w.cells
                    .iter()
                    .filter(|(_, c)| c.touched())
                    .map(|(g, _)| *g)
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// An RGB8 picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgb {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Reads records grouped per file (in parallel) and keeps what `f` makes of each body.
fn read_each<T: Send>(
    items: &[((i16, i16), PathBuf, u64)],
    f: impl Fn(&[u8]) -> Option<T> + Sync,
) -> HashMap<(i16, i16), T> {
    // File → (grid, record offset).
    type Wanted = Vec<((i16, i16), u64)>;
    let mut by_file: HashMap<&Path, Wanted> = HashMap::new();
    for (g, p, off) in items {
        by_file.entry(p.as_path()).or_default().push((*g, *off));
    }
    by_file
        .into_par_iter()
        .flat_map_iter(|(p, mut v)| {
            v.sort_by_key(|x| x.1);
            let file = File::open(p).ok();
            let mut out = Vec::with_capacity(v.len());
            if let Some(mut file) = file {
                for (g, off) in v {
                    if let Some((_, _, _, body)) = read_record(&mut file, off)
                        && let Some(t) = f(&body)
                    {
                        out.push((g, t));
                    }
                }
            }
            out
        })
        .collect()
}

/// Draws a relief (`None` when no landscape could be read).
pub fn render_relief(job: &ReliefJob) -> Option<Rgb> {
    let heights_of = read_each(&job.lands, |body| {
        subrecords(body)
            .find(|(t, _)| t == b"VHGT")
            .and_then(|(_, d)| heights(d))
    });
    if heights_of.is_empty() {
        return None;
    }
    let water_of = read_each(&job.cells, |body| {
        subrecords(body)
            .find(|(t, _)| t == b"XCLW")
            .and_then(|(_, d)| f32_at(d, 0))
            .filter(|h| h.is_finite() && h.abs() < 1e7)
    });
    let (px, w, h) = (job.px as usize, job.width() as usize, job.height() as usize);
    let step = 32 / px;
    let mut hm = vec![job.default_land; w * h];
    for (&(gx, gy), hs) in &heights_of {
        let cx = (i32::from(gx) - i32::from(job.min_x)) as usize * px;
        let cy = (i32::from(job.max_y) - i32::from(gy)) as usize * px;
        for r in 0..px {
            for c in 0..px {
                hm[(cy + px - 1 - r) * w + cx + c] = hs[(r * step) * 33 + c * step] * 8.0;
            }
        }
    }
    let spacing = CELL_UNITS / px as f32;
    let mut data = vec![0u8; w * h * 3];
    data.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        let at = |xx: usize, yy: usize| hm[yy.min(h - 1) * w + xx.min(w - 1)];
        let gy = i32::from(job.max_y) - (y / px) as i32;
        for x in 0..w {
            let dzdx = (at(x + 1, y) - at(x.saturating_sub(1), y)) / (2.0 * spacing);
            let dzdy = (at(x, y.saturating_sub(1)) - at(x, y + 1)) / (2.0 * spacing);
            let nrm = (dzdx * dzdx + dzdy * dzdy + 1.0).sqrt();
            let (lx, ly, lz) = (-0.5f32, 0.5f32, 0.707f32);
            let shade = ((-dzdx * lx - dzdy * ly + lz) / nrm).clamp(0.0, 1.0);
            let gx = i32::from(job.min_x) + (x / px) as i32;
            let grid = (gx as i16, gy as i16);
            let water = water_of.get(&grid).copied().unwrap_or(job.default_water);
            let z = hm[y * w + x];
            let base: [f32; 3] = if !heights_of.contains_key(&grid) {
                [58.0, 64.0, 70.0]
            } else if z < water {
                [70.0, 110.0, 150.0]
            } else {
                let t = ((z - water) / 30000.0).clamp(0.0, 1.0);
                [120.0 + 110.0 * t, 135.0 + 90.0 * t, 95.0 + 140.0 * t]
            };
            let k = 0.45 + 0.75 * shade;
            for c in 0..3 {
                row[x * 3 + c] = (base[c] * k).clamp(0.0, 255.0) as u8;
            }
        }
    });
    Some(Rgb {
        width: w as u32,
        height: h as u32,
        data,
    })
}

/// A PNG (RGB8, fast compression) of `img`.
pub fn encode_png(img: &Rgb) -> Vec<u8> {
    fn crc(data: &[u8]) -> u32 {
        static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
        let table = TABLE.get_or_init(|| {
            let mut t = [0u32; 256];
            for (n, e) in t.iter_mut().enumerate() {
                let mut c = n as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        0xEDB8_8320 ^ (c >> 1)
                    } else {
                        c >> 1
                    };
                }
                *e = c;
            }
            t
        });
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c = table[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
        }
        c ^ 0xFFFF_FFFF
    }
    fn chunk(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut c = ty.to_vec();
        c.extend_from_slice(data);
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc(&c).to_be_bytes());
    }
    let stride = img.width as usize * 3;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    for row in img.data.chunks(stride.max(1)) {
        let _ = z.write_all(&[0]);
        let _ = z.write_all(row);
    }
    let packed = z.finish().unwrap_or_default();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&img.width.to_be_bytes());
    ihdr.extend_from_slice(&img.height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &packed);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Test helper: a flat-map mesh like FWMF's `tamriel.32.0.0.btr` — the part «chunk:6», a quad at
/// z = 180 000 over x, y = ±262 000 with UV 0..1 textured with `paper`, and a terrain-like part
/// (not flat) with another texture. For the tests here and in the app.
#[cfg(any(test, feature = "test-fixtures"))]
pub mod fixture {
    use crate::nif::fixture::{ID, NifWriter, bstrishape, desc_sse, f, lighting, texset};
    use crate::nif::reader::to_half;

    /// SSE vertices (`desc_sse`) with the given UVs.
    fn verts(pts: &[([f32; 3], [f32; 2])]) -> Vec<u8> {
        let mut v = Vec::new();
        for (p, uv) in pts {
            for c in p {
                f(&mut v, *c);
            }
            f(&mut v, 0.0);
            v.extend_from_slice(&to_half(uv[0]).to_le_bytes());
            v.extend_from_slice(&to_half(uv[1]).to_le_bytes());
            v.extend_from_slice(&[128, 128, 255, 0]);
        }
        v
    }

    /// The mesh (see the module).
    pub fn flat_map_mesh(paper: &str) -> Vec<u8> {
        let mut w = NifWriter::new(100);
        let root = w.block("BSFadeNode", Vec::new());
        let quad = w.block("BSTriShape", Vec::new());
        let sh1 = w.block("BSLightingShaderProperty", Vec::new());
        let ts1 = w.block("BSShaderTextureSet", texset(&[paper, ""]));
        let hill = w.block("BSTriShape", Vec::new());
        let sh2 = w.block("BSLightingShaderProperty", Vec::new());
        let ts2 = w.block(
            "BSShaderTextureSet",
            texset(&[r"textures\terrain\tamriel\tamriel.32.0.0.dds", ""]),
        );
        let d = w.node("BSFadeNode", "Root", [0.0; 3], ID, 1.0, &[quad, hill]);
        w.set(root, d);
        let (lo, hi, z) = (-262_000.0, 262_000.0, 180_000.0);
        let q = verts(&[
            ([lo, lo, z], [0.0, 1.0]),
            ([hi, lo, z], [1.0, 1.0]),
            ([hi, hi, z], [1.0, 0.0]),
            ([lo, hi, z], [0.0, 0.0]),
        ]);
        let d = bstrishape(
            &mut w,
            "chunk:6",
            [0.0; 3],
            -1,
            sh1,
            -1,
            desc_sse(),
            4,
            &q,
            &[[0, 1, 2], [0, 2, 3]],
        );
        w.set(quad, d);
        let d = lighting(&mut w, 0, ts1);
        w.set(sh1, d);
        let h = verts(&[
            ([0.0, 0.0, 0.0], [0.0, 0.0]),
            ([4096.0, 0.0, 500.0], [1.0, 0.0]),
            ([0.0, 4096.0, 900.0], [0.0, 1.0]),
        ]);
        let d = bstrishape(
            &mut w,
            "chunk:0",
            [0.0; 3],
            -1,
            sh2,
            -1,
            desc_sse(),
            3,
            &h,
            &[[0, 1, 2]],
        );
        w.set(hill, d);
        let d = lighting(&mut w, 0, ts2);
        w.set(sh2, d);
        w.finish()
    }
}
