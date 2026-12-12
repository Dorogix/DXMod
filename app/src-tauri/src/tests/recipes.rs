//! «Рецепты и сравнение» research probe (design note `docs\notes\recipes-design.md`): read-only
//! statistics of the live TrueAE instance — how much of the build a recipe could take from Nexus,
//! what is left (own files, other sites, generator outputs), what MO2 recorded about the install
//! (file ids, FOMOD choices), and what «compare two profiles» finds between the two profiles.
//!
//! `tools\dev.cmd cargo test -p doryx-app --lib -- --ignored --nocapture real_build_recipe_stats`
//!
//! Nothing is written: no hashing of mod files (the «Склад без дублей» index is only read), no
//! network, the profile folders and `ModOrganizer.ini` are stamped before and after.

use super::*;

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use doryx_core::ModKind;
use doryx_core::text::fold_case;
use rayon::prelude::*;

const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
const OTHER_PROFILE: &str = "V5.4 LORE";

/// Size and file count of a folder tree (metadata only; links are not followed).
fn tree_size(dir: &Path) -> (u64, u64) {
    let (b, f, _) = tree_stats(dir, u64::MAX);
    (b, f)
}

/// [`tree_size`] plus the files (not `meta.ini`) written more than an hour after `since`
/// (FILETIME): a sign of an edit after the install (archives keep their files' times).
fn tree_stats(dir: &Path, since: u64) -> (u64, u64, u64) {
    const HOUR: u64 = 3600 * 10_000_000;
    let (mut bytes, mut files, mut later) = (0u64, 0u64, 0u64);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(e.path());
            } else if let Ok(m) = e.metadata() {
                bytes += m.len();
                files += 1;
                if since != u64::MAX
                    && m.last_write_time() > since.saturating_add(HOUR)
                    && !e.file_name().eq_ignore_ascii_case("meta.ini")
                {
                    later += 1;
                }
            }
        }
    }
    (bytes, files, later)
}

fn host(url: &str) -> String {
    let u = url.trim();
    let rest = u.split_once("://").map_or(u, |(_, r)| r);
    let h = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    h.strip_prefix("www.").unwrap_or(&h).to_string()
}

fn gib(b: u64) -> String {
    format!("{:.1} GiB", b as f64 / (1u64 << 30) as f64)
}

/// Profile files with their sizes and mtimes (to prove nothing was written).
fn profile_stamps(dir: &Path) -> Vec<(String, u64, u64)> {
    let mut v: Vec<(String, u64, u64)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file().then(|| {
                (
                    e.file_name().to_string_lossy().into_owned(),
                    m.len(),
                    m.last_write_time(),
                )
            })
        })
        .collect();
    v.sort();
    v
}

/// Generator outputs and tool folders by name (Pandora / Nemesis / BodySlide / DynDOLOD ...).
fn looks_generated(name: &str, plugins: &[String]) -> bool {
    let l = name.to_lowercase();
    const WORDS: [&str; 16] = [
        "output",
        "dyndolod",
        "nemesis",
        "pandora",
        "bodyslide",
        "xlodgen",
        "texgen",
        "synthesis",
        "occlusion",
        "parallaxgen",
        "pgpatcher",
        "bashed patch",
        "fnis",
        "lodgen",
        "grass cache",
        "grasscache",
    ];
    WORDS.iter().any(|w| l.contains(w))
        || plugins
            .iter()
            .any(|p| doryx_sort::generated::is_generator_output(p))
}

#[derive(Default, Clone)]
struct ModStat {
    name: String,
    enabled: bool,
    page: Option<i64>,
    raw_wrong: bool,
    game: String,
    file_ids: Vec<(i64, i64)>,
    meta_file_id: Option<i64>,
    archive_present: bool,
    has_meta_ini: bool,
    url_host: Option<String>,
    repository: String,
    fomod_plus: bool,
    bain: bool,
    bytes: u64,
    files: u64,
    plugins: Vec<String>,
    created_day: String,
    generated: bool,
    /// `installationFile` is a Nexus download name of the mod's page (the file id can be found
    /// in the page's files list by `file_name`).
    nexus_name: bool,
    has_version: bool,
    /// Files written more than an hour after the folder was created (not `meta.ini`).
    edited: u64,
}

#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_recipe_stats() {
    let t0 = Instant::now();
    let inst = doryx_core::Instance::open(INSTANCE).unwrap();
    let ini_before = fs::metadata(&inst.ini_path).unwrap().last_write_time();
    let prof = inst.load_profile(None).unwrap();
    let stamps_a = profile_stamps(&prof.dir);
    let stamps_b = profile_stamps(&inst.profile_dir(OTHER_PROFILE));
    println!(
        "profile «{}»: {} entries, loaded in {:.1} s",
        prof.name,
        prof.mods.len(),
        t0.elapsed().as_secs_f64()
    );

    // ---------------------------------------------------------------- kinds
    let mut kinds: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for m in &prof.mods {
        let k = kinds.entry(format!("{:?}", m.kind)).or_default();
        k.0 += 1;
        if m.enabled {
            k.1 += 1;
        }
    }
    println!("kinds (total, enabled): {kinds:?}");

    // ---------------------------------------------------------------- downloads folder
    let dl = &inst.paths.downloads;
    let mut dl_archives = 0usize;
    let mut dl_metas = 0usize;
    let mut dl_bytes = 0u64;
    let mut dl_names: HashSet<String> = HashSet::new();
    for e in fs::read_dir(dl).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let l = n.to_lowercase();
        if l.ends_with(".meta") {
            dl_metas += 1;
        } else if [".7z", ".zip", ".rar"].iter().any(|x| l.ends_with(x)) {
            dl_archives += 1;
            dl_bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
            dl_names.insert(fold_case(&n).into_owned());
        }
    }
    println!(
        "downloads: {dl_archives} archives ({}), {dl_metas} .meta",
        gib(dl_bytes)
    );

    // ---------------------------------------------------------------- per mod
    let regular: Vec<&doryx_core::ModEntry> = prof
        .mods
        .iter()
        .filter(|m| m.kind == ModKind::Regular && m.path.is_some())
        .collect();
    let stats: Vec<ModStat> = regular
        .par_iter()
        .map(|m| {
            let dir = m.path.clone().unwrap();
            let since = fs::metadata(&dir)
                .map(|md| md.creation_time())
                .unwrap_or(u64::MAX);
            let (bytes, files, edited) = tree_stats(&dir, since);
            let mut plugins = Vec::new();
            for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                let l = n.to_lowercase();
                if [".esp", ".esm", ".esl"].iter().any(|x| l.ends_with(x)) {
                    plugins.push(n);
                }
            }
            let created_day = fs::metadata(&dir)
                .and_then(|md| md.created())
                .ok()
                .map(|t| {
                    let secs = t
                        .duration_since(std::time::SystemTime::UNIX_EPOCH)
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    // Days since the epoch → yyyy-mm-dd (civil from days, UTC).
                    let z = secs.div_euclid(86_400) + 719_468;
                    let era = z.div_euclid(146_097);
                    let doe = z - era * 146_097;
                    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
                    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
                    let mp = (5 * doy + 2) / 153;
                    let d = doy - (153 * mp + 2) / 5 + 1;
                    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
                    let y = yoe + era * 400 + i64::from(mo <= 2);
                    format!("{y:04}-{mo:02}-{d:02}")
                })
                .unwrap_or_default();
            let meta = m.meta.as_ref();
            let page = crate::nexus::installed_page_id(m);
            let file = meta
                .and_then(|x| x.installation_file.as_deref())
                .map(|f| f.rsplit(['\\', '/']).next().unwrap_or(f).to_string());
            let archive_present = meta
                .and_then(|x| x.installation_file.as_deref())
                .is_some_and(|f| {
                    let p = Path::new(f);
                    (p.is_absolute() && p.is_file())
                        || file
                            .as_deref()
                            .is_some_and(|n| dl_names.contains(fold_case(n).as_ref()))
                });
            let meta_file_id = file.as_deref().and_then(|n| {
                doryx_install::archive::DownloadMeta::read_for(&dl.join(n)).and_then(|d| d.file_id)
            });
            let plug =
                |p: &str| meta.is_some_and(|x| x.plugin_settings.iter().any(|s| s.plugin == p));
            ModStat {
                name: m.name.clone(),
                enabled: m.enabled,
                page,
                raw_wrong: meta
                    .and_then(|x| x.mod_id)
                    .is_some_and(|raw| page.is_some() && page != Some(raw)),
                game: meta.and_then(|x| x.game_name.clone()).unwrap_or_default(),
                file_ids: meta
                    .map(|x| {
                        x.installed_files
                            .iter()
                            .filter(|f| f.file_id > 0)
                            .map(|f| (f.mod_id, f.file_id))
                            .collect()
                    })
                    .unwrap_or_default(),
                meta_file_id,
                archive_present,
                has_meta_ini: meta.is_some(),
                url_host: meta
                    .and_then(|x| x.url.as_deref())
                    .map(host)
                    .filter(|h| !h.is_empty()),
                repository: meta.and_then(|x| x.repository.clone()).unwrap_or_default(),
                fomod_plus: plug("FOMOD%20Plus") || plug("FOMOD Plus"),
                bain: plug("BAIN%20Installer") || plug("BAIN Installer"),
                generated: looks_generated(&m.name, &plugins),
                nexus_name: page.is_some()
                    && file.as_deref().is_some_and(|f| {
                        doryx_install::archive::layout::parse_archive_name(f).1 == page
                    }),
                has_version: meta
                    .and_then(|x| x.version.as_deref())
                    .is_some_and(|v| !v.trim().is_empty()),
                edited,
                bytes,
                files,
                plugins,
                created_day,
            }
        })
        .collect();
    println!(
        "walked {} regular mods in {:.1} s",
        stats.len(),
        t0.elapsed().as_secs_f64()
    );

    for (label, only_enabled) in [("ALL regular", false), ("ENABLED regular", true)] {
        let s: Vec<&ModStat> = stats
            .iter()
            .filter(|x| !only_enabled || x.enabled)
            .collect();
        let n = s.len();
        let page: Vec<&&ModStat> = s.iter().filter(|x| x.page.is_some()).collect();
        let no_page: Vec<&&ModStat> = s.iter().filter(|x| x.page.is_none()).collect();
        let fid_match = page
            .iter()
            .filter(|x| {
                x.file_ids.iter().any(|(mid, _)| Some(*mid) == x.page) || x.meta_file_id.is_some()
            })
            .count();
        let fid_any = page
            .iter()
            .filter(|x| !x.file_ids.is_empty() || x.meta_file_id.is_some())
            .count();
        let multi = page.iter().filter(|x| x.file_ids.len() > 1).count();
        let other_page_fid = page
            .iter()
            .filter(|x| x.file_ids.iter().any(|(mid, _)| Some(*mid) != x.page))
            .count();
        let bytes = |v: &[&&ModStat]| v.iter().map(|x| x.bytes).sum::<u64>();
        let files = |v: &[&&ModStat]| v.iter().map(|x| x.files).sum::<u64>();
        println!("\n== {label}: {n}");
        println!(
            "  with Nexus page: {} ({}; {} files)  raw modid wrong: {}",
            page.len(),
            gib(bytes(&page)),
            files(&page),
            page.iter().filter(|x| x.raw_wrong).count()
        );
        println!(
            "  page + file id of that page: {fid_match}; any file id: {fid_any}; several file ids: {multi}; a file id of another page: {other_page_fid}"
        );
        println!(
            "  page + archive name of that page (file id by the files list): {}; page + none of file id / that name: {} (of them with a version: {})",
            page.iter().filter(|x| x.nexus_name).count(),
            page.iter()
                .filter(|x| !x.nexus_name && x.file_ids.is_empty() && x.meta_file_id.is_none())
                .count(),
            page.iter()
                .filter(|x| !x.nexus_name
                    && x.file_ids.is_empty()
                    && x.meta_file_id.is_none()
                    && x.has_version)
                .count()
        );
        println!(
            "  page + archive still in downloads: {}; any mod with archive in downloads: {}",
            page.iter().filter(|x| x.archive_present).count(),
            s.iter().filter(|x| x.archive_present).count()
        );
        println!(
            "  NO Nexus page: {} ({}; {} files); without meta.ini: {}",
            no_page.len(),
            gib(bytes(&no_page)),
            files(&no_page),
            no_page.iter().filter(|x| !x.has_meta_ini).count()
        );
        let gen_: Vec<&&ModStat> = no_page.iter().copied().filter(|x| x.generated).collect();
        println!(
            "    of them generator outputs / tool folders by name: {} ({})",
            gen_.len(),
            gib(bytes(&gen_))
        );
        let mut hosts: BTreeMap<String, (usize, u64)> = BTreeMap::new();
        for x in &no_page {
            let h = x.url_host.clone().unwrap_or_else(|| "(no url)".into());
            let e = hosts.entry(h).or_default();
            e.0 += 1;
            e.1 += x.bytes;
        }
        let mut hv: Vec<_> = hosts.into_iter().collect();
        hv.sort_by_key(|a| Reverse(a.1.0));
        println!("    url hosts (count, size):");
        for (h, (c, b)) in hv.iter().take(15) {
            println!("      {h}: {c} ({})", gib(*b));
        }
        let mut games: BTreeMap<String, usize> = BTreeMap::new();
        for x in &s {
            *games.entry(x.game.clone()).or_default() += 1;
        }
        println!("  gameName: {games:?}");
        let mut repos: BTreeMap<String, usize> = BTreeMap::new();
        for x in &s {
            *repos.entry(x.repository.clone()).or_default() += 1;
        }
        println!("  repository: {repos:?}");
        println!(
            "  FOMOD Plus choices in meta.ini: {}; BAIN options: {}",
            s.iter().filter(|x| x.fomod_plus).count(),
            s.iter().filter(|x| x.bain).count()
        );
        let edited_page: Vec<&&ModStat> = page
            .iter()
            .copied()
            .filter(|x| x.edited > 0 && !x.generated)
            .collect();
        println!(
            "  mods with a page and files written > 1 h after the folder was made: {} mods, {} files (≥ 10 files: {} mods)",
            edited_page.len(),
            edited_page.iter().map(|x| x.edited).sum::<u64>(),
            edited_page.iter().filter(|x| x.edited >= 10).count()
        );
        let mut top: Vec<&&ModStat> = edited_page.clone();
        top.sort_by_key(|a| Reverse(a.edited));
        for x in top.iter().take(8) {
            println!("    {} | {} files", x.name, x.edited);
        }
        let plug_no_page: usize = no_page.iter().map(|x| x.plugins.len()).sum();
        println!(
            "  plugins in mods with no page: {plug_no_page} (in {} mods)",
            no_page.iter().filter(|x| !x.plugins.is_empty()).count()
        );
        println!(
            "  names with «TrueAE»: {} (no page: {}); names «SYS - »: {} (no page: {})",
            s.iter().filter(|x| x.name.contains("TrueAE")).count(),
            no_page.iter().filter(|x| x.name.contains("TrueAE")).count(),
            s.iter().filter(|x| x.name.starts_with("SYS - ")).count(),
            no_page
                .iter()
                .filter(|x| x.name.starts_with("SYS - "))
                .count()
        );
    }

    // Examples of mods with no Nexus page, largest first (enabled).
    let mut ex: Vec<&ModStat> = stats
        .iter()
        .filter(|x| x.enabled && x.page.is_none())
        .collect();
    ex.sort_by_key(|a| Reverse(a.bytes));
    println!("\nlargest enabled mods without a Nexus page:");
    for x in ex.iter().take(30) {
        println!(
            "  {} | {} | {} | plugins {} | {}{}",
            x.name,
            gib(x.bytes),
            x.url_host.as_deref().unwrap_or("-"),
            x.plugins.len(),
            x.created_day,
            if x.generated { " | generated" } else { "" }
        );
    }
    println!("\na sample of small enabled mods without a page (every 25th by name):");
    let mut by_name = ex.clone();
    by_name.sort_by(|a, b| a.name.cmp(&b.name));
    for x in by_name.iter().step_by(25) {
        println!(
            "  {} | {} | {} | {}",
            x.name,
            gib(x.bytes),
            x.url_host.as_deref().unwrap_or("-"),
            x.created_day
        );
    }

    // Folder creation days (authored build unpacked vs the owner's later additions).
    let mut days: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    for x in &stats {
        let e = days.entry(x.created_day.clone()).or_default();
        e.0 += 1;
        if x.page.is_none() {
            e.1 += 1;
        }
        if x.enabled {
            e.2 += 1;
        }
    }
    println!("\nmod folders created per day (all, no page, enabled):");
    for (d, (a, b, c)) in &days {
        println!("  {d}: {a} / {b} / {c}");
    }

    // ---------------------------------------------------------------- «Склад без дублей» index
    let idx_path = inst.dir.join("dxmod").join("dedup").join("index.bin");
    if let Some(recs) = doryx_dedup::index::load(&idx_path) {
        let page_of: HashMap<String, bool> = stats
            .iter()
            .map(|x| (fold_case(&x.name).into_owned(), x.page.is_some()))
            .collect();
        let mut by_digest: HashMap<[u8; 32], Vec<usize>> = HashMap::new();
        for (i, r) in recs.iter().enumerate() {
            if let Some(d) = r.full {
                by_digest.entry(d).or_default().push(i);
            }
        }
        let (mut own_files, mut own_bytes, mut copied_files, mut copied_bytes) =
            (0u64, 0u64, 0u64, 0u64);
        let mut copied_mods: HashSet<String> = HashSet::new();
        for r in &recs {
            let (m, _) = r.split();
            let key = fold_case(m).into_owned();
            if page_of.get(&key) != Some(&false) {
                continue;
            }
            own_files += 1;
            own_bytes += r.size;
            let copied = r.full.is_some_and(|d| {
                by_digest[&d].iter().any(|&j| {
                    let (om, _) = recs[j].split();
                    let ok = fold_case(om).into_owned();
                    ok != key && page_of.get(&ok) == Some(&true)
                })
            });
            if copied {
                copied_files += 1;
                copied_bytes += r.size;
                copied_mods.insert(key);
            }
        }
        println!(
            "\ndedup index: {} records; in mods without a page: {own_files} files ({}), byte-identical to a file of a Nexus mod: {copied_files} files ({}) in {} mods",
            recs.len(),
            gib(own_bytes),
            gib(copied_bytes),
            copied_mods.len()
        );
    } else {
        println!("\ndedup index: not readable");
    }

    // ---------------------------------------------------------------- overwrite, plugins
    let (ow_b, ow_f) = tree_size(&inst.paths.overwrite);
    println!("\noverwrite: {} in {ow_f} files", gib(ow_b));
    let mut ow_top: Vec<(String, u64, u64)> = fs::read_dir(&inst.paths.overwrite)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let (b, f) = if e.path().is_dir() {
                tree_size(&e.path())
            } else {
                (e.metadata().map(|m| m.len()).unwrap_or(0), 1)
            };
            (n, b, f)
        })
        .collect();
    ow_top.sort_by_key(|a| Reverse(a.1));
    for (n, b, f) in ow_top.iter().take(12) {
        println!("  {n}: {} in {f} files", gib(*b));
    }
    let txt = prof.plugins_txt.clone().unwrap_or_default();
    println!(
        "plugins.txt: {} lines, {} active; loadorder.txt: {}",
        txt.len(),
        txt.iter().filter(|l| l.active).count(),
        prof.loadorder.as_ref().map_or(0, Vec::len)
    );

    // ---------------------------------------------------------------- compare two profiles
    let t = Instant::now();
    let cache = crate::timeline::capture::ModCache::default();
    let a =
        crate::timeline::capture::capture(&prof.name, &prof.dir, &inst.paths.mods, &cache).unwrap();
    let b = crate::timeline::capture::capture(
        OTHER_PROFILE,
        &inst.profile_dir(OTHER_PROFILE),
        &inst.paths.mods,
        &cache,
    )
    .unwrap();
    let d = crate::timeline::diff::diff(&a, &b, &prof.name, OTHER_PROFILE);
    println!(
        "\ncompare «{}» → «{OTHER_PROFILE}» in {:.1} s: mods added {} removed {} enabled {} disabled {} updated {} moved {}; plugins added {} removed {} enabled {} disabled {} moved {}; ini changed {:?}",
        prof.name,
        t.elapsed().as_secs_f64(),
        d.mods_added.len(),
        d.mods_removed.len(),
        d.mods_enabled.len(),
        d.mods_disabled.len(),
        d.mods_updated.len(),
        d.mods_moved,
        d.plugins_added.len(),
        d.plugins_removed.len(),
        d.plugins_enabled.len(),
        d.plugins_disabled.len(),
        d.plugins_moved,
        d.ini_changed
    );
    println!(
        "  enabled only in «{OTHER_PROFILE}» (first 12): {:?}",
        d.mods_enabled.iter().take(12).collect::<Vec<_>>()
    );
    println!(
        "  disabled in «{OTHER_PROFILE}» (first 12): {:?}",
        d.mods_disabled.iter().take(12).collect::<Vec<_>>()
    );

    // Nothing was written.
    assert_eq!(
        profile_stamps(&prof.dir),
        stamps_a,
        "active profile unchanged"
    );
    assert_eq!(
        profile_stamps(&inst.profile_dir(OTHER_PROFILE)),
        stamps_b,
        "second profile unchanged"
    );
    assert_eq!(
        fs::metadata(&inst.ini_path).unwrap().last_write_time(),
        ini_before
    );
    println!("\ntotal {:.1} s", t0.elapsed().as_secs_f64());
}
