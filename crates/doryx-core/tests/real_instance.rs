//! Read-only checks against the real TrueAE instance (research-mo2.md §2.4).
//! Nothing under the instance is written: round trips compare bytes in memory.
//!
//! Run with: `cargo test -p doryx-core --release --test real_instance -- --ignored --nocapture`

use std::path::Path;

use doryx_core::modlist::{ModListPrefix, parse_modlist, serialize_modlist};
use doryx_core::mods::modlist_lines;
use doryx_core::pluginlists::{
    parse_lockedorder_txt, parse_plugins_txt, serialize_loadorder_txt, serialize_lockedorder_txt,
    serialize_plugins_txt,
};
use doryx_core::{ConflictIndex, Instance, PluginList};

const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
const PROFILE: &str = "V5.4 NO-LORE";

fn read(rel: &str) -> Vec<u8> {
    std::fs::read(Path::new(INSTANCE).join("profiles").join(PROFILE).join(rel)).unwrap()
}

#[test]
#[ignore = "needs the real instance at D:\\TrueAE\\TRUEAE_V54_EXT"]
fn real_instance_numbers_and_round_trips() {
    let inst = Instance::open(INSTANCE).unwrap();
    assert_eq!(inst.selected_profile.as_deref(), Some(PROFILE));
    assert!(inst.portable && inst.portable_txt);
    assert_eq!(inst.executables.len(), 35);
    assert_eq!(
        inst.game.primary_plugins.len(),
        80,
        "5 base + 75 Skyrim.ccc lines"
    );

    // modlist.txt raw counts.
    let modlist_raw = read("modlist.txt");
    let lines = parse_modlist(&modlist_raw);
    assert_eq!(lines.len(), 3639);
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.prefix == ModListPrefix::Enabled)
            .count(),
        3443
    );
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.prefix == ModListPrefix::Disabled)
            .count(),
        196
    );
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.prefix == ModListPrefix::Foreign)
            .count(),
        0
    );

    // Resolved profile.
    let prof = inst.load_profile(Some(PROFILE)).unwrap();
    let (total, enabled, seps, seps_on) = prof.counts();
    assert_eq!((total, enabled, seps, seps_on), (3639, 3443, 154, 26));
    assert!(prof.modlist_report.unknown.is_empty() && prof.modlist_report.inserted.is_empty());
    assert!(!prof.modlist_report.needs_rewrite);
    assert_eq!(prof.mods.iter().filter(|m| m.meta.is_some()).count(), 3568);
    assert_eq!(prof.settings.local_saves, Some(true));
    assert_eq!(prof.settings.local_settings, Some(true));
    assert_eq!(prof.settings.automatic_archive_invalidation, Some(false));

    // modlist.txt round trip through the resolved mod list.
    let rewritten = serialize_modlist(modlist_lines(&prof.mods)).unwrap();
    assert!(rewritten == modlist_raw, "modlist.txt round trip differs");

    // Plugin list files.
    let plugins_raw = read("plugins.txt");
    let pt = prof.plugins_txt.as_ref().unwrap();
    assert_eq!(pt.len(), 3627);
    assert!(pt.iter().all(|l| l.active));
    let reparsed = parse_plugins_txt(&plugins_raw, prof.code_page);
    let enc = serialize_plugins_txt(
        reparsed.iter().map(|l| (l.name.as_str(), l.active)),
        prof.code_page,
    )
    .unwrap();
    assert!(enc.unencodable.is_empty());
    assert!(enc.bytes == plugins_raw, "plugins.txt round trip differs");

    let loadorder_raw = read("loadorder.txt");
    let lo = prof.loadorder.as_ref().unwrap();
    assert_eq!(lo.len(), 3707);
    assert!(serialize_loadorder_txt(lo.iter().map(String::as_str)).unwrap() == loadorder_raw);

    let locked_raw = read("lockedorder.txt");
    let locked = prof.locked_order.as_ref().unwrap();
    assert_eq!(locked.entries.len(), 74);
    assert!(locked.invalid_lines.is_empty());
    assert!(
        serialize_lockedorder_txt(&parse_lockedorder_txt(&locked_raw).entries).unwrap()
            == locked_raw
    );

    assert_eq!(prof.archives.as_ref().unwrap().len(), 488);

    // Conflict index + plugin list as MO2 sees them: regenerating the three plugin
    // files from the computed list must reproduce what MO2 last wrote.
    let index = ConflictIndex::for_profile(&inst, &prof);
    let b = index.build_stats();
    println!(
        "index: {} origins, {} entries, {} unique files, {} conflicted, {:.0} ms, ~{:.1} MiB",
        b.origins,
        b.entries,
        b.unique_files,
        b.conflicted_files,
        b.total_ms,
        b.memory_bytes as f64 / 1048576.0
    );
    assert_eq!(b.origins, 3443 + 2, "enabled mods + Data + Overwrite");
    assert_eq!(b.unreadable_dirs, 0);

    let list = PluginList::load(&inst, &prof, Some(&index));
    assert_eq!(list.plugins.len(), 3707);
    assert_eq!(list.counts.active, 3707);
    assert!(list.counts.active_full <= 254 && list.counts.active_light <= 4096);
    assert!(
        list.lock_moves.is_empty(),
        "MO2 already applied the locks: {:?}",
        list.lock_moves
    );
    assert!(list.listed_missing.is_empty() && list.unlisted.is_empty());
    let p = serialize_plugins_txt(list.plugins_txt_lines(), prof.code_page).unwrap();
    assert!(
        p.bytes == plugins_raw,
        "plugins.txt regenerated from the plugin list differs"
    );
    assert!(serialize_loadorder_txt(list.loadorder_names()).unwrap() == loadorder_raw);
    assert!(serialize_lockedorder_txt(&list.locks).unwrap() == locked_raw);
    println!("plugin problems: {:?}", list.problems);

    // The quick root scan must agree with the index.
    let quick = PluginList::load(&inst, &prof, None);
    let a: Vec<(&str, &str)> = list
        .plugins
        .iter()
        .map(|p| (p.name.as_str(), p.origin_name.as_str()))
        .collect();
    let q: Vec<(&str, &str)> = quick
        .plugins
        .iter()
        .map(|p| (p.name.as_str(), p.origin_name.as_str()))
        .collect();
    assert_eq!(a, q);
}
