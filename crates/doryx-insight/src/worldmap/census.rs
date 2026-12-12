//! The real-build census of the production code (`#[ignore]`d): the active profile of
//! `D:\TrueAE\TRUEAE_V54_EXT`, read only, against the numbers of
//! `docs\notes\conflict-map-design.md` (§1.1–§1.7), with the timings of a cold scan (no cache), a
//! warm one (disk cache), one from memory and one after a plugin change.
//!
//! Read-only: the profile folder, `overwrite\` and the instance's top-level files are stamped
//! (path, size, write time) before and after and must not change. The cache goes to a new folder
//! under the system temp folder; its files are removed afterwards by their exact names.
//!
//! ```text
//! cargo test -p doryx-insight --release worldmap::census -- --ignored --nocapture
//! ```

use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use doryx_core::{Instance, PluginEntry, PluginList};

use super::cache::{CacheKey, WalkStore, cache_file};
use super::model::Picture;
use super::{Links, PluginInput, Scan};

const REAL: &str = r"D:\TrueAE\TRUEAE_V54_EXT";

type Stamp = Vec<(String, u64, u128)>;

fn stamp(dir: &Path, deep: bool) -> Stamp {
    let mut v = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if deep {
                    stack.push(e.path());
                }
            } else {
                let t = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                v.push((e.path().display().to_string(), m.len(), t));
            }
        }
    }
    v.sort();
    v
}

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 10_000.0).round() / 10.0
}

/// `got` within ±`pct` % of `want` (or ±`abs`).
fn near(what: &str, got: f64, want: f64, pct: f64, abs: f64) -> bool {
    let ok = (got - want).abs() <= (want.abs() * pct / 100.0).max(abs);
    println!(
        "   {} {what}: {got} (note {want}, ±{pct} % / ±{abs})",
        if ok { "ok  " } else { "DIFF" }
    );
    ok
}

pub(crate) fn inputs(list: &PluginList) -> Vec<PluginInput> {
    let mut lo: Vec<&PluginEntry> = list.plugins.iter().filter(|p| p.active).collect();
    lo.sort_by_key(|p| p.load_order.unwrap_or(u32::MAX));
    lo.iter()
        .map(|p| PluginInput {
            name: p.name.clone(),
            path: p.path.clone(),
            is_base: p.primary,
            generator: doryx_sort::generated::is_generator_output(&p.name),
            index: p.index.clone().unwrap_or_default(),
            mod_name: (p.origin_name != "Data").then(|| p.origin_name.clone()),
        })
        .collect()
}

#[test]
#[ignore = "reads D:\\TrueAE\\TRUEAE_V54_EXT (read-only)"]
fn census() {
    let inst = Instance::open(REAL).unwrap();
    let prof = inst.load_profile(None).unwrap();
    let watched = [prof.dir.clone(), inst.paths.overwrite.clone()];
    let before: Vec<Stamp> = watched.iter().map(|d| stamp(d, true)).collect();
    let top_before = stamp(&inst.dir, false);
    let cache = std::env::temp_dir().join(format!("dxmod-worldmap-census-{}", std::process::id()));
    assert!(
        !doryx_core::text::fold_case(&cache.to_string_lossy())
            .starts_with(&*doryx_core::text::fold_case(REAL))
    );
    std::fs::create_dir_all(&cache).unwrap();

    let t = Instant::now();
    let list = PluginList::load(&inst, &prof, None);
    let plugins = inputs(&list);
    let paths: Vec<PathBuf> = plugins.iter().map(|p| p.path.clone()).collect();
    println!(
        "profile «{}»: {} active plugins; list {} ms",
        prof.name,
        plugins.len(),
        ms(t)
    );

    // 1. Cold: no cache.
    let mut store = WalkStore::new(Some(cache.clone()));
    let t = Instant::now();
    let (walks, s) = store.load(&paths, false, &|_, _| {});
    let t_walk = ms(t);
    let t2 = Instant::now();
    let scan = Scan::build(plugins.clone(), walks, 1);
    let cold = (t_walk, ms(t2), ms(t));
    println!(
        "cold: walk {} ms ({:?}), merge+compare+cells {} ms, total {} ms; {:?}",
        cold.0, s, cold.1, cold.2, scan.stats
    );
    let cache_bytes: u64 = std::fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum();
    println!(
        "cache: {} files, {:.1} MiB",
        std::fs::read_dir(&cache).unwrap().count(),
        cache_bytes as f64 / 1048576.0
    );
    drop(scan);

    // 2. Warm: a new session, the disk cache.
    let mut store = WalkStore::new(Some(cache.clone()));
    let t = Instant::now();
    let (walks, s) = store.load(&paths, false, &|_, _| {});
    let t_walk = ms(t);
    let scan = Scan::build(plugins.clone(), walks, 2);
    println!(
        "warm (disk): load {t_walk} ms ({:?}), total {} ms",
        s,
        ms(t)
    );
    drop(scan);

    // 3. From memory (the list changed, the plugins did not): only the merge.
    let t = Instant::now();
    let (walks, s) = store.load(&paths, false, &|_, _| {});
    let t_walk = ms(t);
    let scan = Scan::build(plugins.clone(), walks, 3);
    println!("memory: load {t_walk} ms ({:?}), total {} ms", s, ms(t));
    drop(scan);

    // 4. One plugin changed: the biggest non-base plugin with world data is walked again.
    let changed = plugins
        .iter()
        .filter(|p| !p.is_base)
        .max_by_key(|p| std::fs::metadata(&p.path).map(|m| m.len()).unwrap_or(0))
        .unwrap();
    let key = CacheKey::of(&changed.path).unwrap();
    store.forget(&changed.path);
    let _ = std::fs::remove_file(cache_file(&cache, &key));
    let t = Instant::now();
    let (walks, s) = store.load(&paths, false, &|_, _| {});
    let t_walk = ms(t);
    let scan = Scan::build(plugins.clone(), walks, 4);
    println!(
        "one plugin changed ({}): load {t_walk} ms ({:?}), total {} ms",
        changed.name,
        s,
        ms(t)
    );

    // Numbers against the note.
    let mut ok = true;
    println!("against the note:");
    ok &= near("active plugins", plugins.len() as f64, 3710.0, 1.0, 0.0);
    ok &= near(
        "plugins with world children",
        f64::from(scan.plugins_with_world()),
        1384.0,
        2.0,
        0.0,
    );
    ok &= near(
        "record versions with a grid",
        scan.stats.versions as f64,
        1_430_000.0,
        10.0,
        0.0,
    );
    ok &= near(
        "unreadable plugins",
        scan.unreadable.len() as f64,
        0.0,
        0.0,
        0.0,
    );
    let counts = scan.class_counts();
    let all = counts.iter().fold([0u32; 5], |mut a, c| {
        for i in 0..5 {
            a[i] += c.2[i];
        }
        a
    });
    println!(
        "   worlds listed: {}; cells by class, all worlds: {all:?}",
        counts.len()
    );
    ok &= near(
        "lost cells, all worlds",
        f64::from(all[0]),
        2005.0,
        10.0,
        0.0,
    );
    // `DynDOLOD.esm` is DynDOLOD 3's output (here in «Seasonal DynDOLOD_Output»), so its lost
    // edits are violet, as in the probe (`is_generator_output`; the sort rules keep it a master).
    println!(
        "   info generator cells, all worlds: {} (note 136 with DynDOLOD.esm as a generator)",
        all[1]
    );
    ok &= near(
        "lost + generator cells, all worlds",
        f64::from(all[0] + all[1]),
        2005.0 + 136.0,
        10.0,
        0.0,
    );
    ok &= near(
        "kept cells, all worlds",
        f64::from(all[2]),
        1775.0,
        10.0,
        0.0,
    );
    let tam = counts
        .iter()
        .find(|c| c.0 == "Skyrim.esm|0000003C")
        .expect("Tamriel");
    assert_eq!(counts[0].0, "Skyrim.esm|0000003C", "Tamriel first");
    println!(
        "   Tamriel: {:?}, new seams (one winner, two winners) {:?}",
        tam.2, tam.3
    );
    ok &= near("Tamriel lost cells", f64::from(tam.2[0]), 1799.0, 10.0, 0.0);
    ok &= near(
        "Tamriel generator cells",
        f64::from(tam.2[1]),
        87.0,
        10.0,
        0.0,
    );
    ok &= near("Tamriel kept cells", f64::from(tam.2[2]), 1438.0, 10.0, 0.0);
    ok &= near(
        "Tamriel new seams > 16 units",
        f64::from(tam.3[0] + tam.3[1]),
        82.0,
        10.0,
        0.0,
    );
    for (key, edid, c, seams) in counts.iter().take(12) {
        println!("   {edid:<28} {key:<40} {c:?} seams {seams:?}");
    }
    // The probe's wider generator test (`starts_with("dyndolod")`, `smash*`, `bashed patch*`).
    let probe_gen = |n: &str| {
        let n = n.to_lowercase();
        n == "synthesis.esp"
            || n == "occlusion.esp"
            || n.starts_with("dyndolod")
            || (n.starts_with("pg_") && n.ends_with(".esp"))
            || n.starts_with("bashed patch")
            || n.starts_with("smash")
    };
    let wider: Vec<&str> = plugins
        .iter()
        .filter(|p| probe_gen(&p.name) && !p.generator)
        .map(|p| p.name.as_str())
        .collect();
    println!(
        "   generator outputs: {:?}; only by the probe's wider test: {wider:?}",
        plugins
            .iter()
            .filter(|p| p.generator)
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
    );
    // Where the bounds come from: cells outside the exterior cells' extent.
    {
        let w = scan
            .worlds
            .iter()
            .find(|w| w.key_text == "Skyrim.esm|0000003C")
            .unwrap();
        let mut ext: Option<[i16; 4]> = None;
        let mut out: std::collections::BTreeMap<(i16, i16), Vec<String>> = Default::default();
        for e in &scan.entries {
            if scan.world_of(e) != Some(w.key) {
                continue;
            }
            let r = scan.row(e);
            if r.kind == super::Kind::Cell {
                let b = ext.get_or_insert([r.x, r.x, r.y, r.y]);
                b[0] = b[0].min(r.x);
                b[1] = b[1].max(r.x);
                b[2] = b[2].min(r.y);
                b[3] = b[3].max(r.y);
            }
        }
        let ext = ext.unwrap();
        for e in &scan.entries {
            if scan.world_of(e) != Some(w.key) {
                continue;
            }
            let r = scan.row(e);
            if r.x < ext[0] || r.x > ext[1] || r.y < ext[2] || r.y > ext[3] {
                let v = out.entry((r.x, r.y)).or_default();
                if v.len() < 3 {
                    v.push(format!(
                        "{:?} {}",
                        r.kind,
                        scan.plugins[usize::from(e.plugin)].name
                    ));
                }
            }
        }
        println!(
            "   Tamriel CELL extent {ext:?}; {} grids outside it: {:?}",
            out.len(),
            out.iter().take(12).collect::<Vec<_>>()
        );
    }
    let map = scan
        .world_map("Skyrim.esm|0000003C", Picture::Grid, None, &Links::NONE)
        .unwrap();
    let two_land: usize = scan
        .worlds
        .iter()
        .map(|w| w.cells.values().filter(|c| c.lands >= 2).count())
        .sum();
    let del_navm: u32 = scan
        .worlds
        .iter()
        .map(|w| w.cells.values().map(|c| c.deleted_navm).sum::<u32>())
        .sum();
    ok &= near("cells with two LAND", two_land as f64, 14.0, 0.0, 2.0);
    ok &= near(
        "deleted navmeshes (cell markers)",
        f64::from(del_navm),
        6.0,
        0.0,
        2.0,
    );
    println!(
        "   Tamriel bounds {:?}, {} cells on the map",
        map.bounds,
        map.cells.len()
    );
    for p in map.pairs.iter().take(8) {
        println!(
            "   pair {} → {}: {:?}, {} cells{}",
            p.loser,
            p.winner,
            p.lost,
            p.cells,
            if p.generator { " (generator)" } else { "" }
        );
    }
    // The cell panel of two hot cells (§1.3 «What a click shows»).
    for (x, y) in [(26, 25), (5, -12)] {
        let t = Instant::now();
        let d = scan
            .cell_detail("Skyrim.esm|0000003C", x, y, &Links::NONE)
            .unwrap();
        let lost_records = d.records.iter().filter(|r| !r.losers.is_empty()).count();
        println!(
            "   cell {}: {} records, {} plugins, {} listed lost, pairs {:?}; {} ms (second call below)",
            d.title,
            d.records_total,
            d.plugins.len(),
            lost_records,
            d.pairs
                .iter()
                .take(4)
                .map(|p| format!("{} → {} {} {:?}", p.loser, p.winner, p.lost, p.what))
                .collect::<Vec<_>>(),
            ms(t)
        );
        let t = Instant::now();
        let _ = scan
            .cell_detail("Skyrim.esm|0000003C", x, y, &Links::NONE)
            .unwrap();
        println!(
            "     again: {} ms; first record {:?}",
            ms(t),
            d.records.first()
        );
    }

    // Pictures (stage B): which worlds get a paper map, a relief or a grid; nothing is written.
    let t = Instant::now();
    let origins: Vec<(String, PathBuf)> = doryx_core::vfs::profile_origins(&inst, &prof)
        .into_iter()
        .map(|o| (o.name, o.path))
        .collect();
    let files = super::picture::LooseFiles::new(origins);
    let t_files = ms(t);
    let t = Instant::now();
    let (mut paper, mut relief, mut grid) = (Vec::new(), Vec::new(), Vec::new());
    let fits = super::picture::FitCache::default();
    for (key, edid) in scan.world_keys() {
        match super::picture::find_paper(&files, &edid, &scan.touched_cells(&key), &fits) {
            Some(p) => paper.push((edid, p)),
            None if scan.has_land(&key) => relief.push(edid),
            None => grid.push(edid),
        }
    }
    println!(
        "pictures: loose origins read in {t_files} ms, paper maps searched in {} ms ({} meshes)",
        ms(t),
        fits.len()
    );
    let t = Instant::now();
    for (key, edid) in scan.world_keys() {
        let _ = super::picture::find_paper(&files, &edid, &scan.touched_cells(&key), &fits);
    }
    println!("   again with the parsed meshes kept: {} ms", ms(t));
    for (edid, p) in &paper {
        println!(
            "   paper {edid}: {} [{}] {}×{}; u = x·{:e} + {:.6}, v = y·{:e} + {:.6}; from {}",
            p.texture.display(),
            p.origin,
            p.width,
            p.height,
            p.au,
            p.bu,
            p.av,
            p.bv,
            p.btr.display()
        );
    }
    println!("   relief ({}): {relief:?}", relief.len());
    println!("   grid ({}): {grid:?}", grid.len());
    if let Some((_, p)) = paper.iter().find(|(e, _)| e == "Tamriel") {
        ok &= near("Tamriel paper au·524000", p.au * 524_000.0, 1.0, 0.01, 0.0);
        ok &= near("Tamriel paper bu", p.bu, 0.5, 0.01, 0.0);
        ok &= near("Tamriel paper av·524000", p.av * 524_000.0, -1.0, 0.01, 0.0);
        ok &= near("Tamriel paper bv", p.bv, 0.5, 0.01, 0.0);
        let t = Instant::now();
        let f = std::fs::File::open(&p.texture).unwrap();
        let len = f.metadata().unwrap().len();
        let mut src = crate::dds::FileSource { file: f, len };
        let h = crate::dds::read_header(&mut src).unwrap();
        let dec = crate::dds::decode_preview(
            &mut src,
            &h,
            crate::dds::DecodeOptions {
                size: super::picture::MAX_IMAGE,
                view: crate::dds::View::Rgb,
                face: None,
                exact: false,
            },
        )
        .unwrap();
        println!(
            "   Tamriel paper preview {}×{} (mip {}) decoded in {} ms",
            dec.image.width,
            dec.image.height,
            dec.mip,
            ms(t)
        );
    } else {
        ok = false;
        println!("   DIFF no paper map for Tamriel");
    }
    if let Some((_, p)) = paper.iter().find(|(e, _)| e == "DLC2SolstheimWorld") {
        ok &= near(
            "Solstheim paper au·152000",
            p.au * 152_000.0,
            1.0,
            0.01,
            0.0,
        );
        ok &= near(
            "Solstheim paper bu·152000",
            p.bu * 152_000.0,
            24_800.0,
            0.01,
            0.0,
        );
        ok &= near(
            "Solstheim paper bv·152000",
            p.bv * 152_000.0,
            126_856.0,
            0.01,
            0.0,
        );
    }
    let t = Instant::now();
    let job = scan.relief_job("Skyrim.esm|0000003C").unwrap();
    let img = super::picture::render_relief(&job).unwrap();
    let t_render = ms(t);
    let png = super::picture::encode_png(&img);
    println!(
        "   Tamriel relief {}×{} ({} px per cell): drawn in {t_render} ms, PNG {:.1} MiB in {} ms total",
        img.width,
        img.height,
        job.px,
        png.len() as f64 / 1048576.0,
        ms(t)
    );
    if let Some(sol) = scan.relief_job("Dragonborn.esm|00000800") {
        println!(
            "   Solstheim relief would be {}×{} ({} px per cell)",
            sol.width(),
            sol.height(),
            sol.px
        );
    }

    // Lost records whose lost subrecords all hold FormIDs: mapped now (the lock's key, the room
    // marker's lighting / image space, the horse) or still compared raw (scripts in VMAD).
    {
        let only = |set: &[&[u8; 4]]| {
            let mut records = std::collections::HashSet::new();
            for (&i, types) in &scan.lost_subs {
                let e = scan.entries[i as usize];
                if !scan.plugins[usize::from(e.plugin)].is_base
                    && types.iter().all(|t| set.contains(&t))
                {
                    records.insert(e.key);
                }
            }
            records.len()
        };
        let all: std::collections::HashSet<u64> = scan
            .lost_subs
            .keys()
            .map(|&i| scan.entries[i as usize])
            .filter(|e| !scan.plugins[usize::from(e.plugin)].is_base)
            .map(|e| e.key)
            .collect();
        println!(
            "   lost records (mods): {}; only in mapped FormID fields XLOC / LNAM / INAM / XHOR: {}; only in VMAD (compared raw): {}",
            all.len(),
            only(&[b"XLOC", b"LNAM", b"INAM", b"XHOR"]),
            only(&[b"VMAD"])
        );
    }

    // World names (read-only): who wins the WRLD records, and the names the game language's
    // strings give (loose, else the interface archive or the plugin's own archive).
    for key in [
        "Skyrim.esm|0000003C",
        "Dragonborn.esm|00000800",
        "Skyrim.esm|0001A26F",
        "Dawnguard.esm|00001408",
    ] {
        let Some(w) = scan.worlds.iter().find(|w| w.key_text == key) else {
            continue;
        };
        let mut versions = Vec::new();
        for (p, walk) in scan.walks.iter().enumerate() {
            let Some(walk) = walk else { continue };
            for r in &walk.worlds {
                if scan.resolve(p as u16, r.form) == Some(w.key) {
                    versions.push(format!("{}: {:?}", scan.plugins[p].name, r.full));
                }
            }
        }
        println!(
            "   WRLD {} {key}: {} versions, the last {:?}",
            w.edid,
            versions.len(),
            versions.iter().rev().take(4).collect::<Vec<_>>()
        );
    }
    // SkyrimCustom.ini overrides Skyrim.ini.
    let lang = ["SkyrimCustom.ini", "Skyrim.ini"]
        .iter()
        .filter_map(|n| std::fs::read(prof.dir.join(n)).ok())
        .find_map(|d| crate::ini::IniDoc::parse(&d).value("General", "sLanguage"))
        .unwrap_or_else(|| "english".into())
        .trim()
        .to_lowercase();
    let in_bsa = |bsa: &Path, file: &str| -> Option<Vec<u8>> {
        let dir = crate::bsa::BsaDirectory::read(bsa).ok()?;
        let e = dir.entries.iter().find(|e| {
            doryx_core::text::fold_case(dir.folder_of(e)).replace('/', "\\") == "strings"
                && doryx_core::text::fold_case(dir.name(e)) == doryx_core::text::fold_case(file)
        })?;
        crate::bsa::read_entry(bsa, &dir, e, 128 << 20).ok()
    };
    let t = Instant::now();
    let mut resolved = 0;
    for (key, p, id) in scan.names_needed() {
        let name = &scan.plugins[usize::from(p)].name;
        let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
        let file = format!("{stem}_{lang}.strings");
        let data = files
            .find(&format!("strings\\{file}"))
            .and_then(|(p, _)| std::fs::read(p).ok())
            .or_else(|| in_bsa(&inst.game.data_dir.join("Skyrim - Interface.bsa"), &file))
            .or_else(|| {
                files
                    .find(&format!("{stem}.bsa"))
                    .and_then(|(p, _)| in_bsa(&p, &file))
            });
        let found = data.and_then(|d| {
            crate::ru_radar::strings::parse_table(&d, crate::ru_radar::text::TableKind::Strings)
                .get(&id)
                .map(|s| s.to_string())
        });
        resolved += usize::from(found.is_some());
        scan.set_name(&key, found);
    }
    println!(
        "   names: game language «{lang}», {} localized names looked up, {resolved} found in {} ms",
        scan.names_needed().len(),
        ms(t)
    );
    let names: Vec<String> = scan
        .summaries(&|_| Picture::Grid)
        .iter()
        .take(14)
        .map(|w| format!("{} = {:?}", w.editor_id, w.name))
        .collect();
    println!("   names shown: {names:?}");

    // Read-only check, then our own cache files by their exact names.
    let after: Vec<Stamp> = watched.iter().map(|d| stamp(d, true)).collect();
    assert_eq!(before, after, "profile / overwrite changed");
    assert_eq!(
        top_before,
        stamp(&inst.dir, false),
        "instance top-level files changed"
    );
    println!(
        "read-only check: profile ({} files), overwrite ({} files), {} top-level files unchanged",
        before[0].len(),
        before[1].len(),
        top_before.len()
    );
    for p in &paths {
        if let Some(k) = CacheKey::of(p) {
            let _ = std::fs::remove_file(cache_file(&cache, &k));
        }
    }
    let _ = std::fs::remove_dir(&cache);
    assert!(ok, "numbers differ from the note (see DIFF above)");
}
