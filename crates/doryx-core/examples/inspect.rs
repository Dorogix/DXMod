//! Opens an MO2 instance read-only and prints a summary.
//!
//! Usage: `cargo run --release -p doryx-core --example inspect -- <instance dir> [profile] [--light]`
//! (`--light` additionally full-parses plugins to find ESL candidates; slow.)

use std::collections::BTreeMap;
use std::time::Instant;

use doryx_core::plugins::PluginProblem;
use doryx_core::{ConflictIndex, Instance, PluginList, platform};

fn mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let light = args.iter().any(|a| a == "--light");
    args.retain(|a| a != "--light");
    let Some(path) = args.first().cloned() else {
        eprintln!("usage: inspect <instance dir> [profile] [--light]");
        std::process::exit(2);
    };
    if let Err(e) = run(&path, args.get(1).map(String::as_str), light) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run(path: &str, profile: Option<&str>, light: bool) -> doryx_core::Result<()> {
    let t = Instant::now();
    let inst = Instance::open(path)?;
    let open_ms = t.elapsed().as_secs_f64() * 1000.0;

    println!("== Instance {}", inst.dir.display());
    println!(
        "   MO2 {} | portable {} (portable.txt {}) | global {} | MO2 running: {:?}",
        inst.mo2_version.as_deref().unwrap_or("?"),
        inst.portable,
        inst.portable_txt,
        inst.global,
        inst.mo2_process()?
    );
    let g = &inst.game;
    println!(
        "   game {:?} at {} ({:?}, exe present {})",
        g.name,
        g.path.display(),
        g.variant,
        g.exe_exists
    );
    println!(
        "   My Games: {:?} (exists {})",
        g.my_games_dir, g.my_games_exists
    );
    println!("   LocalAppData: {:?}", g.local_app_data_dir);
    println!(
        "   primary plugins: {} ({} from Skyrim.ccc)",
        g.primary_plugins.len(),
        g.cc_plugins.len()
    );
    println!(
        "   mods dir {} | overwrite {} | profiles {}",
        inst.paths.mods.display(),
        inst.paths.overwrite.display(),
        inst.paths.profiles.display()
    );
    let stale = inst.executables.iter().filter(|e| !e.binary_exists).count();
    let in_mods = inst.executables.iter().filter(|e| e.binary_in_mods).count();
    println!(
        "   executables: {} ({} missing binary, {} inside mods)",
        inst.executables.len(),
        stale,
        in_mods
    );
    println!(
        "   profiles: {:?}, selected {:?}",
        inst.profile_names()?,
        inst.selected_profile
    );

    let t = Instant::now();
    let prof = inst.load_profile(profile)?;
    let profile_ms = t.elapsed().as_secs_f64() * 1000.0;
    let (total, enabled, seps, seps_on) = prof.counts();
    let with_meta = prof.mods.iter().filter(|m| m.meta.is_some()).count();
    let meta_errors = prof.mods.iter().filter(|m| m.meta_error.is_some()).count();
    println!("\n== Profile {}", prof.name);
    println!(
        "   mods {total}, enabled {enabled}, separators {seps} ({seps_on} enabled), meta.ini {with_meta} ({meta_errors} unreadable)"
    );
    let r = &prof.modlist_report;
    println!(
        "   modlist lines {}, unknown {}, inserted {}, duplicates {}, needs rewrite {}",
        r.lines,
        r.unknown.len(),
        r.inserted.len(),
        r.duplicates.len(),
        r.needs_rewrite
    );
    println!("   settings: {:?}", prof.settings);
    println!(
        "   plugins.txt {:?} lines, loadorder.txt {:?}, lockedorder {:?}, archives {:?}, ACP {}",
        prof.plugins_txt.as_ref().map(Vec::len),
        prof.loadorder.as_ref().map(Vec::len),
        prof.locked_order.as_ref().map(|l| l.entries.len()),
        prof.archives.as_ref().map(Vec::len),
        prof.code_page
    );

    let mem_before = platform::process_memory();
    let t = Instant::now();
    let index = ConflictIndex::for_profile(&inst, &prof);
    let index_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mem_after = platform::process_memory();
    let b = index.build_stats();
    println!("\n== Conflict index");
    println!(
        "   origins {}, entries {}, unique files {}, dirs {}, conflicted files {}, unreadable dirs {}",
        b.origins, b.entries, b.unique_files, b.dirs, b.conflicted_files, b.unreadable_dirs
    );
    println!(
        "   walk {:.0} ms + merge {:.0} ms = {:.0} ms; index heap ~{:.1} MiB",
        b.walk_ms,
        b.merge_ms,
        b.total_ms,
        mb(b.memory_bytes as u64)
    );
    if let (Some(a), Some(z)) = (mem_before, mem_after) {
        println!(
            "   process working set {:.0} -> {:.0} MiB (peak {:.0} MiB), private {:.0} MiB",
            mb(a.0),
            mb(z.0),
            mb(z.1),
            mb(z.2)
        );
    }
    let fully = index
        .all_stats()
        .iter()
        .filter(|s| s.fully_overwritten)
        .count();
    println!("   fully overwritten origins: {fully}");
    println!("   top overwriters:");
    for (id, s) in index.top_overwriters(10) {
        println!(
            "     {:>7} wins / {:>7} lost / {:>7} files  {}",
            s.overwrites_count,
            s.overwritten_count,
            s.file_count,
            index.origins()[id as usize].name
        );
    }
    if let Some(p) = index
        .who_provides("skse/plugins/po3_Tweaks.dll")
        .or_else(|| index.who_provides("Skyrim.esm"))
    {
        println!(
            "   who_provides({}) = {} (+{} overwritten)",
            p.path,
            p.winner_name,
            p.losers.len()
        );
    }

    let t = Instant::now();
    let mut plugins = PluginList::load(&inst, &prof, Some(&index));
    let plugins_ms = t.elapsed().as_secs_f64() * 1000.0;
    let c = &plugins.counts;
    println!("\n== Plugins ({:?})", plugins.order_source);
    println!(
        "   files {}, active {} (full {}/{}, light {}/{}), active masters {}",
        c.total, c.active, c.active_full, c.max_full, c.active_light, c.max_light, c.active_masters
    );
    println!(
        "   unreadable headers {}, listed but missing {}, unlisted {}, locks {} (moved {})",
        plugins
            .plugins
            .iter()
            .filter(|p| p.header_error.is_some())
            .count(),
        plugins.listed_missing.len(),
        plugins.unlisted.len(),
        plugins.locks.len(),
        plugins.lock_moves.len()
    );
    if let Some(last) = plugins.plugins.iter().rev().find(|p| p.active) {
        println!(
            "   last active: {} [{}]",
            last.name,
            last.index.as_deref().unwrap_or("-")
        );
    }
    if light {
        let ms = plugins.check_light_eligibility();
        let n = plugins
            .plugins
            .iter()
            .filter(|p| p.light_eligible == Some(true))
            .count();
        println!("   light-eligible: {n} (full parse {ms:.0} ms)");
    }
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for p in &plugins.problems {
        let k = match p {
            PluginProblem::MissingMaster { .. } => "missing master",
            PluginProblem::InactiveMaster { .. } => "inactive master",
            PluginProblem::MasterLoadsAfter { .. } => "master loads after",
            PluginProblem::NonMasterBeforeMaster { .. } => "non-master before master",
            PluginProblem::LockNotHonored { .. } => "lock not honoured",
            PluginProblem::UnreadableHeader { .. } => "unreadable header",
            PluginProblem::TooManyFullPlugins { .. } => "too many full",
            PluginProblem::TooManyLightPlugins { .. } => "too many light",
            PluginProblem::LightEligible { .. } => "light eligible",
        };
        *kinds.entry(k).or_default() += 1;
    }
    println!("   problems: {kinds:?}");
    for p in plugins
        .problems
        .iter()
        .filter(|p| !matches!(p, PluginProblem::LightEligible { .. }))
        .take(8)
    {
        println!("     {p:?}");
    }

    println!("\n== Timings");
    println!("   open instance      {open_ms:>8.1} ms");
    println!(
        "   load profile       {profile_ms:>8.1} ms (scan {:.1}, meta.ini {:.1}, lists {:.1})",
        prof.timings.scan_ms, prof.timings.meta_ms, prof.timings.lists_ms
    );
    println!("   open + profile     {:>8.1} ms", open_ms + profile_ms);
    println!("   conflict index     {index_ms:>8.1} ms");
    println!(
        "   plugin list        {plugins_ms:>8.1} ms (headers {:.1})",
        plugins.timings.headers_ms
    );
    Ok(())
}
