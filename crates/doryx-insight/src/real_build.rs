//! Read-only measurement on the real TrueAE build. Nothing is written to the instance.
//!
//! Run: `cargo test -p doryx-insight --release real_build -- --ignored --nocapture`
//! Set `DXMOD_INSIGHT_DUMP=<file>` to also write every finding to a text file.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::time::Instant;

use doryx_core::{ConflictIndex, Instance, ModKind, PluginList};
use rayon::prelude::*;

use crate::section_display;
use crate::sections::section_categories;
use crate::types::{NexusMeta, ReqStatus};
use crate::{
    AutoSectionsSettings, BuildView, classify, list_mod_files, match_section, read_mod_file,
    requirements, requirements_for_mod,
};

const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
const PROFILE: &str = "V5.4 NO-LORE";
/// `SkyrimSE.exe` of the build's Stock Game (SKSE 2.2.6 log, PROGRESS.md).
const GAME_VERSION: &str = "1.6.1170.0";

#[test]
#[ignore = "needs the real instance at D:\\TrueAE\\TRUEAE_V54_EXT"]
fn real_build_requirements_and_sections() {
    let t0 = Instant::now();
    let inst = Instance::open(INSTANCE).unwrap();
    let prof = inst.load_profile(Some(PROFILE)).unwrap();
    let index = std::sync::Arc::new(ConflictIndex::for_profile(&inst, &prof));
    let plugins = PluginList::load(&inst, &prof, Some(&index));
    let t_open = t0.elapsed();
    let t1 = Instant::now();
    let build = BuildView::from_profile(
        &inst,
        &prof,
        &plugins,
        Some(index.clone()),
        Some(GAME_VERSION),
    );
    let t_view = t1.elapsed();

    let mut report = String::new();
    let _ = writeln!(
        report,
        "profile {} | {} entries | open+index+plugins {:?} | view {:?}",
        prof.name,
        prof.mods.len(),
        t_open,
        t_view
    );

    // ---------------------------------------------------------------- requirements
    let enabled: Vec<&doryx_core::ModEntry> = prof
        .mods
        .iter()
        .filter(|m| m.enabled && m.kind == ModKind::Regular && m.path.is_some())
        .collect();
    let t2 = Instant::now();
    let results: Vec<(String, usize, f64, Vec<crate::Requirement>)> = enabled
        .par_iter()
        .map(|m| {
            let dir = m.path.clone().unwrap();
            let s = Instant::now();
            let files = list_mod_files(&dir);
            let read = |rel: &str| read_mod_file(&dir, rel);
            let reqs = requirements_for_mod(&files, &read, &build, Some(&m.name));
            (
                m.name.clone(),
                files.len(),
                s.elapsed().as_secs_f64() * 1000.0,
                reqs,
            )
        })
        .collect();
    let t_all = t2.elapsed();
    let mut by_status: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_id_status: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut problems: Vec<String> = Vec::new();
    let mut mods_with_problem = 0usize;
    for (name, _, _, reqs) in &results {
        let mut had = false;
        for r in reqs {
            let st = format!(
                "{:?}{}",
                r.status,
                if r.severity == crate::Severity::Optional {
                    "/opt"
                } else {
                    ""
                }
            )
            .to_lowercase();
            *by_status.entry(st.clone()).or_default() += 1;
            let key_id = if r.id.starts_with("master:") {
                "master".to_owned()
            } else {
                r.id.clone()
            };
            *by_id_status.entry((key_id, st)).or_default() += 1;
            if r.status != ReqStatus::Ok {
                had = true;
                problems.push(format!(
                    "{:?} [{}] {} <- {} ({}){}",
                    r.status,
                    r.id,
                    r.name,
                    name,
                    r.reason,
                    r.provider
                        .as_ref()
                        .map(|p| format!(" provider={p}"))
                        .unwrap_or_default()
                ));
            }
        }
        if had {
            mods_with_problem += 1;
        }
    }
    let biggest = results.iter().max_by_key(|r| r.1).unwrap();
    let slowest = results.iter().max_by(|a, b| a.2.total_cmp(&b.2)).unwrap();
    let _ = writeln!(
        report,
        "requirements: {} enabled mods in {:?} (parallel) | biggest {} ({} files) {:.1} ms | slowest {} ({} files) {:.1} ms",
        results.len(),
        t_all,
        biggest.0,
        biggest.1,
        biggest.2,
        slowest.0,
        slowest.1,
        slowest.2
    );
    // Single-threaded timing of the biggest mod (what getModRequirements does).
    {
        let m = enabled.iter().find(|m| m.name == biggest.0).unwrap();
        let dir = m.path.clone().unwrap();
        let s = Instant::now();
        let files = list_mod_files(&dir);
        let t_list = s.elapsed();
        let read = |rel: &str| read_mod_file(&dir, rel);
        let reqs = requirements(&files, &read, &build);
        let _ = writeln!(
            report,
            "biggest mod alone: list {:?}, total {:?}, {} requirements",
            t_list,
            s.elapsed(),
            reqs.len()
        );
        let m = enabled.iter().find(|m| m.name == slowest.0).unwrap();
        let dir = m.path.clone().unwrap();
        let s = Instant::now();
        let files = list_mod_files(&dir);
        let read = |rel: &str| read_mod_file(&dir, rel);
        let _ = requirements(&files, &read, &build);
        let _ = writeln!(report, "slowest mod alone: {:?}", s.elapsed());
    }
    let _ = writeln!(
        report,
        "statuses: {by_status:?}; mods with a non-ok requirement: {mods_with_problem}"
    );
    for ((id, st), n) in &by_id_status {
        let _ = writeln!(report, "  {id:24} {st:9} {n}");
    }
    problems.sort();
    let _ = writeln!(report, "non-ok requirements ({}):", problems.len());
    for p in &problems {
        let _ = writeln!(report, "  {p}");
    }

    // ---------------------------------------------------------------- categories
    // Section of each mod (nearest separator above) and its group (nearest decorated one).
    let mut section: Vec<Option<usize>> = Vec::new();
    let mut group: Vec<Option<usize>> = Vec::new();
    let (mut cur, mut cur_group) = (None, None);
    for (i, m) in prof.mods.iter().enumerate() {
        if m.is_separator {
            cur = Some(i);
            if crate::sections::is_header_name(&m.name) {
                cur_group = Some(i);
            }
        }
        section.push(cur);
        group.push(cur_group);
    }
    let disp = |i: Option<usize>| {
        i.map(|i| section_display(&prof.mods[i].name))
            .unwrap_or_else(|| "(нет)".into())
    };
    let sections = crate::sections_of(&prof.mods);
    let group_of_section: HashMap<String, Option<usize>> = sections
        .iter()
        .map(|s| (s.name.to_lowercase(), group[s.index]))
        .collect();
    let settings = AutoSectionsSettings::default();
    {
        // Where a new section would go: above the bottom block of generator outputs.
        let ctx = doryx_sort::mods::ModsContext {
            instance: &inst,
            profile: &prof,
            conflicts: &index,
            plugins: Some(&plugins),
            locked: &[],
            rules: &[],
        };
        let s = Instant::now();
        let block = doryx_sort::mods::shared::output_block_start(&ctx);
        let _ = writeln!(
            report,
            "output block starts at {:?} ({}) of {} entries, found in {:?}; group headers: {}",
            block,
            block.map(|b| prof.mods[b].name.clone()).unwrap_or_default(),
            prof.mods.len(),
            s.elapsed(),
            sections.iter().filter(|s| s.header).count()
        );
    }

    let t3 = Instant::now();
    let regular: Vec<(usize, &doryx_core::ModEntry)> = prof
        .mods
        .iter()
        .enumerate()
        .filter(|(_, m)| m.kind == ModKind::Regular && m.path.is_some())
        .collect();
    let classified: Vec<(usize, crate::Category)> = regular
        .par_iter()
        .map(|(i, m)| {
            let dir = m.path.clone().unwrap();
            let mut files = list_mod_files(&dir);
            files.extend(crate::files::archive_entries(&dir, &files));
            let meta = m.meta.as_ref().map(NexusMeta::from_meta_ini);
            let read = |rel: &str| read_mod_file(&dir, rel);
            (*i, classify(&files, &read, meta, &m.name))
        })
        .collect();
    let t_cls = t3.elapsed();

    #[derive(Default)]
    struct Acc {
        n: usize,
        exact: usize,
        group: usize,
        labelled: usize,
        agree: usize,
        new_section: usize,
        conf: [usize; 3],
        examples: Vec<String>,
    }
    let mut acc: BTreeMap<&'static str, Acc> = BTreeMap::new();
    let mut confusion: BTreeMap<(String, &'static str), usize> = BTreeMap::new();
    let mut dump_cls = String::new();
    for (i, c) in &classified {
        let a = acc.entry(c.id).or_default();
        a.n += 1;
        a.conf[c.confidence as usize] += 1;
        let actual = section[*i];
        let actual_name = disp(actual);
        let actual_group = group[*i];
        // The categories the real section (or else its group) stands for: all those its name
        // says most strongly (`БОЕВЫЕ АНИМАЦИИ` = animations and gameplay).
        let mut real_cats: Vec<&'static str> = actual
            .map(|s| {
                section_categories(&section_display(&prof.mods[s].name))
                    .into_iter()
                    .map(|c| c.0)
                    .collect()
            })
            .unwrap_or_default();
        if real_cats.is_empty() {
            real_cats = actual_group
                .map(|g| {
                    section_categories(&section_display(&prof.mods[g].name))
                        .into_iter()
                        .map(|c| c.0)
                        .collect()
                })
                .unwrap_or_default();
        }
        if !real_cats.is_empty() {
            a.labelled += 1;
            if real_cats.contains(&c.id) {
                a.agree += 1;
            } else {
                *confusion.entry((real_cats.join("|"), c.id)).or_default() += 1;
            }
        }
        let target = match_section(c, &sections, &settings);
        let (pred, exists) = target
            .as_ref()
            .map(|t| (t.section.clone(), t.exists))
            .unwrap_or_default();
        if target.is_some() && !exists {
            a.new_section += 1;
        }
        let exact = exists && pred.to_lowercase() == actual_name.to_lowercase();
        let pred_group = group_of_section
            .get(&pred.to_lowercase())
            .copied()
            .flatten();
        let same_group = exact || (exists && pred_group.is_some() && pred_group == actual_group);
        if exact {
            a.exact += 1;
        }
        if same_group {
            a.group += 1;
        }
        let line = format!(
            "{:22} {:?} | {} | real: {} / {} | pred: {}{} | {}",
            c.id,
            c.confidence,
            prof.mods[*i].name,
            actual_name,
            disp(actual_group),
            if target.is_none() {
                "-".to_owned()
            } else {
                pred.clone()
            },
            if target.is_some() && !exists {
                " (new)"
            } else {
                ""
            },
            c.reason
        );
        let _ = writeln!(dump_cls, "{line}");
        if !same_group && a.examples.len() < 6 {
            a.examples.push(line);
        }
    }
    let total: usize = acc.values().map(|a| a.n).sum();
    let exact: usize = acc.values().map(|a| a.exact).sum();
    let grp: usize = acc.values().map(|a| a.group).sum();
    let labelled: usize = acc.values().map(|a| a.labelled).sum();
    let agree: usize = acc.values().map(|a| a.agree).sum();
    let pct = |a: usize, b: usize| {
        if b == 0 {
            0.0
        } else {
            a as f64 * 100.0 / b as f64
        }
    };
    let _ = writeln!(
        report,
        "\nclassification: {total} mods in {t_cls:?} | matched section = real section {exact} ({:.1}%) | same group {grp} ({:.1}%) | category = real section's category {agree}/{labelled} ({:.1}%)",
        pct(exact, total),
        pct(grp, total),
        pct(agree, labelled)
    );
    let _ = writeln!(
        report,
        "{:22} {:>5} {:>7} {:>7} {:>9} {:>5}  low/med/high",
        "category", "mods", "exact%", "group%", "agree%", "new"
    );
    for (id, a) in &acc {
        let _ = writeln!(
            report,
            "{:22} {:>5} {:>6.1}% {:>6.1}% {:>5}/{:<4} {:>4}  {}/{}/{}",
            id,
            a.n,
            pct(a.exact, a.n),
            pct(a.group, a.n),
            a.agree,
            a.labelled,
            a.new_section,
            a.conf[0],
            a.conf[1],
            a.conf[2]
        );
    }
    let mut conf: Vec<(&(String, &'static str), &usize)> = confusion.iter().collect();
    conf.sort_by(|a, b| b.1.cmp(a.1));
    let _ = writeln!(
        report,
        "top confusions (real section category -> predicted):"
    );
    for ((r, p), n) in conf.iter().take(25) {
        let _ = writeln!(report, "  {r:22} -> {p:22} {n}");
    }
    let _ = writeln!(report, "disagreement examples:");
    for (id, a) in &acc {
        for e in &a.examples {
            let _ = writeln!(report, "  [{id}] {e}");
        }
    }
    println!("{report}");
    if let Ok(path) = std::env::var("DXMOD_INSIGHT_DUMP") {
        std::fs::write(&path, format!("{report}\n\nALL MODS\n{dump_cls}")).unwrap();
    }
}

/// How many real `.pex` files of the enabled mods the parser reads completely.
#[test]
#[ignore = "needs the real instance at D:\\TrueAE\\TRUEAE_V54_EXT"]
fn real_build_pex_parser() {
    let inst = Instance::open(INSTANCE).unwrap();
    let prof = inst.load_profile(Some(PROFILE)).unwrap();
    let dirs: Vec<std::path::PathBuf> = prof
        .mods
        .iter()
        .filter(|m| m.enabled && m.kind == ModKind::Regular)
        .filter_map(|m| m.path.clone())
        .collect();
    let t = Instant::now();
    let counts: Vec<(usize, usize, usize)> = dirs
        .par_iter()
        .map(|dir| {
            let (mut ok, mut body, mut bad) = (0, 0, 0);
            for (rel, _) in list_mod_files(dir) {
                if !rel.to_ascii_lowercase().ends_with(".pex") {
                    continue;
                }
                let Some(data) = read_mod_file(dir, &rel) else {
                    continue;
                };
                match crate::pex::parse(&data) {
                    Ok(_) => ok += 1,
                    Err(crate::pex::PexError::Body { .. }) => body += 1,
                    Err(crate::pex::PexError::NotPex) => bad += 1,
                }
            }
            (ok, body, bad)
        })
        .collect();
    let (ok, body, bad) = counts
        .iter()
        .fold((0, 0, 0), |a, c| (a.0 + c.0, a.1 + c.1, a.2 + c.2));
    println!(
        "pex: {ok} parsed fully, {body} string table only, {bad} not pex, in {:?}",
        t.elapsed()
    );
    assert!(
        ok > 0 && body * 100 <= ok,
        "parser fails on more than 1% of real scripts"
    );
}
