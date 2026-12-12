//! «BSA/BA2» (design note §12, e2e 1–8): the archive list of a fake instance (loaded by the INI
//! list and by plugins, not loaded, shadowed, a disabled mod, a BA2, a v104 archive), browse /
//! search / previews, the integrity check, extraction into a new disabled mod and into a folder
//! outside the build (hard links, cancel, power cuts with the recovery at open, refusals), and
//! the preflight's scripts inside BSAs; plus ignored read-only runs on the owner's build.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::archives::EV_ARCHIVES;
use crate::archives::model::*;
use crate::vdata::model::{TexturePreviewOptions, VDataOriginKind};
use doryx_insight::bsa::{BsaDirectory, TestEntry, read_entry, write_test_bsa};
use doryx_insight::dds::{Format, write_test_dds};
use doryx_insight::nif::fixture::sample_mesh;

fn tex(seed: u8) -> Vec<u8> {
    write_test_dds(Format::Bc1, 16, 16, 1, false, None, move |_, _, i| [seed, 0x7C, seed, 0x03, 0, 0, 0, 0][i % 8])
}

fn ba2() -> Vec<u8> {
    let mut d = b"BTDX".to_vec();
    d.extend_from_slice(&1u32.to_le_bytes());
    d.extend_from_slice(b"GNRL");
    d.extend_from_slice(&3u32.to_le_bytes());
    d.extend_from_slice(&0u64.to_le_bytes());
    d.extend_from_slice(&[0u8; 64]);
    d
}

/// The fake instance plus archives (ascending priority: SKSE64, Base Mod (BaseMod.esm), Old Mod,
/// Off Mod (disabled), Patch Mod (Patch.esp), Broken Mod, Tools Mod):
/// - Data: `Skyrim - Misc.bsa` (INI list), `Unused.bsa` (no plugin), `Fallout.ba2`;
/// - Base Mod: `BaseMod.bsa` (its `textures\sky.dds` is also loose there, its `only.dds` loses to
///   `Patch.bsa`, a script that extends SkyUI's `SKI_ConfigBase`, two names that differ only by
///   case) and a `Patch.bsa` that loses to Patch Mod's;
/// - Old Mod: `Old.bsa` v104 (INI list); Off Mod: `Off.bsa`.
fn archives_instance(name: &str) -> Fake {
    let f = fake_instance(name);
    let m = &f.mods;
    let mesh = sample_mesh(r"textures\sky.dds");
    let mcm = doryx_insight::pex::write_minimal("BaseMCM", "SKI_ConfigBase", &[], 5);
    write(
        &f.data.join("Skyrim - Misc.bsa"),
        write_test_bsa(105, &[TestEntry { folder: r"textures\vanilla", name: "v.dds", data: &tex(1), compressed: true }], false, false),
    );
    write(
        &f.data.join("Unused.bsa"),
        write_test_bsa(
            105,
            &[
                TestEntry { folder: r"textures\unused", name: "u.dds", data: &tex(2), compressed: true },
                TestEntry { folder: r"meshes\unused", name: "u.nif", data: &mesh, compressed: true },
                TestEntry { folder: "interface", name: "readme.txt", data: "Привет, мир".as_bytes(), compressed: false },
                TestEntry { folder: r"scripts\source", name: "u.psc", data: b"Scriptname U", compressed: true },
            ],
            true,
            false,
        ),
    );
    write(&f.data.join("Fallout.ba2"), ba2());
    write(&m.join(r"Base Mod\textures\sky.dds"), tex(3));
    write(
        &m.join(r"Base Mod\BaseMod.bsa"),
        write_test_bsa(
            105,
            &[
                TestEntry { folder: "textures", name: "sky.dds", data: &tex(4), compressed: true },
                TestEntry { folder: r"textures\arch", name: "only.dds", data: &tex(5), compressed: true },
                TestEntry { folder: "meshes", name: "arch.nif", data: &mesh, compressed: false },
                TestEntry { folder: "scripts", name: "BaseMCM.pex", data: &mcm, compressed: true },
                TestEntry { folder: r"textures\many", name: "Same.dds", data: &tex(6), compressed: true },
                TestEntry { folder: r"textures\many", name: "same.DDS", data: b"other", compressed: false },
            ],
            true,
            true,
        ),
    );
    write(
        &m.join(r"Base Mod\Patch.bsa"),
        write_test_bsa(105, &[TestEntry { folder: "x", name: "old.txt", data: b"old", compressed: false }], false, false),
    );
    write(
        &m.join(r"Patch Mod\Patch.bsa"),
        write_test_bsa(105, &[TestEntry { folder: r"textures\arch", name: "only.dds", data: &tex(7), compressed: true }], false, true),
    );
    write(
        &m.join(r"Off Mod\Off.bsa"),
        write_test_bsa(105, &[TestEntry { folder: "y", name: "off.txt", data: b"off", compressed: false }], false, false),
    );
    write(
        &m.join(r"Old Mod\Old.bsa"),
        write_test_bsa(104, &[TestEntry { folder: r"textures\old", name: "o.dds", data: &tex(8), compressed: true }], true, false),
    );
    let ml = modlist(&f).replace("+Base Mod\r\n", "+Old Mod\r\n+Base Mod\r\n");
    write(&f.profile.join("modlist.txt"), ml);
    write(
        &f.profile.join("Skyrim.ini"),
        "[General]\r\nsLanguage=RUSSIAN\r\n[Archive]\r\nsResourceArchiveList=Skyrim - Misc.bsa, Old.bsa, Missing Thing.bsa\r\nsResourceArchiveList2=\r\n",
    );
    f
}

fn opened(f: &Fake) -> (Arc<Core>, EventLog) {
    let (core, log) = open(f);
    assert!(core.wait_archives(Duration::from_secs(60)), "the archive list never got built");
    (core, log)
}

fn list(core: &Core) -> ArchiveList {
    let l = core.list_archives().unwrap();
    assert!(!l.building, "{l:?}");
    l
}

fn row<'a>(l: &'a ArchiveList, name: &str, origin: &str) -> &'a ArchiveRow {
    l.archives
        .iter()
        .find(|r| r.name == name && r.origin == origin)
        .unwrap_or_else(|| panic!("{name} of {origin} not listed: {:#?}", l.archives.iter().map(|r| (&r.name, &r.origin)).collect::<Vec<_>>()))
}

fn page(core: &Core, id: &str, folder: &str) -> ArchivePage {
    core.list_archive(id, folder, &ArchivePageOptions { offset: 0, limit: 500, ..Default::default() })
        .unwrap()
}

fn entry<'a>(p: &'a ArchivePage, name: &str) -> &'a ArchiveEntry {
    p.entries.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("{name} not in {p:#?}"))
}

/// GET through the `dxpreview` handler.
fn serve(core: &Core, url: &str) -> u16 {
    core.vdata_serve("GET", url.strip_prefix("http://dxpreview.localhost").expect("dxpreview URL")).status
}

fn all() -> ExtractSelection {
    ExtractSelection::All(AllWord::All)
}

fn new_mod(name: &str) -> ExtractTarget {
    ExtractTarget::NewMod { name: name.into() }
}

/// Names in `mods\` (sorted).
fn mod_folders(f: &Fake) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(&f.mods).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

fn staging_extracts(f: &Fake) -> Vec<String> {
    fs::read_dir(f.inst.join(r"dxmod\staging"))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("extract-"))
                .collect()
        })
        .unwrap_or_default()
}

/// e2e 1: every state, the order, the counts, the problems, the event; a plugin toggled off
/// moves its archive to «Не загружаются» in a new generation, old ids answer «устарел».
#[test]
fn the_list_has_every_state() {
    let f = archives_instance("arch-list");
    let (core, log) = opened(&f);
    let l = list(&core);
    let names: Vec<(&str, &str)> = l.archives.iter().map(|r| (r.name.as_str(), r.origin.as_str())).collect();
    assert_eq!(
        names,
        [
            ("Skyrim - Misc.bsa", "Файлы игры (Data)"),
            ("BaseMod.bsa", "Base Mod"),
            ("Patch.bsa", "Patch Mod"),
            ("Fallout.ba2", "Файлы игры (Data)"),
            ("Off.bsa", "Off Mod"),
            ("Old.bsa", "Old Mod"),
            ("Patch.bsa", "Base Mod"),
            ("Unused.bsa", "Файлы игры (Data)"),
        ],
        "loaded in load order, then the rest by name"
    );
    assert_eq!(l.missing_in_ini, ["Missing Thing.bsa"]);
    let misc = row(&l, "Skyrim - Misc.bsa", "Файлы игры (Data)");
    assert_eq!((misc.state, misc.loaded_by.as_deref(), misc.load_order, misc.mod_id), (ArchiveState::Loaded, None, Some(1), None));
    let base = row(&l, "BaseMod.bsa", "Base Mod");
    assert_eq!((base.state, base.loaded_by.as_deref(), base.load_order), (ArchiveState::Loaded, Some("BaseMod.esm"), Some(2)));
    assert_eq!(base.mod_id, Some(id_of(&core, "Base Mod")));
    assert_eq!((base.files, base.folders, base.scripts, base.version), (6, 5, 1, Some(105)));
    assert!(base.compressed && base.embed_names);
    assert_eq!(base.hidden_by_loose, Some(1), "textures\\sky.dds is loose in Base Mod");
    assert_eq!(base.size_bytes, fs::metadata(f.mods.join(r"Base Mod\BaseMod.bsa")).unwrap().len());
    let patch = row(&l, "Patch.bsa", "Patch Mod");
    assert_eq!((patch.state, patch.loaded_by.as_deref(), patch.load_order), (ArchiveState::Loaded, Some("Patch.esp"), Some(3)));
    let shadowed = row(&l, "Patch.bsa", "Base Mod");
    assert_eq!((shadowed.state, shadowed.shadowed_by.as_deref()), (ArchiveState::Shadowed, Some("Patch Mod")));
    let off = row(&l, "Off.bsa", "Off Mod");
    assert_eq!(off.state, ArchiveState::DisabledMod);
    assert_eq!(off.mod_id, Some(id_of(&core, "Off Mod")));
    let unused = row(&l, "Unused.bsa", "Файлы игры (Data)");
    assert_eq!(unused.state, ArchiveState::NotLoaded);
    assert_eq!(unused.problem.as_deref(), Some("Не загружается: нет включённого плагина «Unused.esp»"));
    let fo = row(&l, "Fallout.ba2", "Файлы игры (Data)");
    assert_eq!((fo.state, fo.format, fo.version, fo.files), (ArchiveState::OtherGame, ArchiveFormat::Ba2, Some(1), 3));
    assert_eq!(fo.problem.as_deref(), Some("Архив Fallout 4/Starfield (BA2). Skyrim SE такие не загружает"));
    let old = row(&l, "Old.bsa", "Old Mod");
    assert_eq!((old.state, old.version), (ArchiveState::OtherGame, Some(104)));
    assert!(old.problem.as_deref().unwrap().starts_with("Архив Skyrim 2011 (версия 104)"));
    assert!(l.archives.iter().all(|r| r.check.is_none()));
    // The ids belong to the generation; the event carried this list.
    assert!(l.archives.iter().all(|r| r.id.starts_with(&format!("{}.", l.generation))));
    let ev = lock(&log).iter().rev().find(|(n, _)| n == EV_ARCHIVES).map(|(_, v)| v.clone()).unwrap();
    assert_eq!(ev["generation"], l.generation);
    assert_eq!(ev["archives"].as_array().unwrap().len(), 8);
    assert_eq!(ev["archives"][1]["loadedBy"], "BaseMod.esm");
    assert_eq!(ev["archives"][1]["hiddenByLoose"], 1);
    assert_eq!(ev["archives"][3]["format"], "ba2");
    assert_eq!(ev["archives"][4]["state"], "disabled-mod");
    // A plugin toggled off: a new generation without a new conflict index.
    core.set_plugins_enabled(&["Patch.esp".to_string()], false).unwrap();
    assert!(core.wait_archives(Duration::from_secs(60)));
    let l2 = list(&core);
    assert!(l2.generation > l.generation);
    let p2 = row(&l2, "Patch.bsa", "Patch Mod");
    assert_eq!(p2.state, ArchiveState::NotLoaded);
    assert_eq!(p2.problem.as_deref(), Some("Не загружается: плагин «Patch.esp» выключен"));
    assert_eq!(row(&l2, "Patch.bsa", "Base Mod").state, ArchiveState::Shadowed);
    let e = core.list_archive(&base.id, "", &ArchivePageOptions { limit: 10, ..Default::default() }).unwrap_err();
    assert!(e.0.contains("Список архивов обновился"), "{e}");
    // The only.dds of BaseMod.bsa is now the one the game uses.
    let b2 = row(&l2, "BaseMod.bsa", "Base Mod");
    let only = page(&core, &b2.id, r"textures\arch");
    assert_eq!(entry(&only, "only.dds").state, Some(ArchiveEntryState::Used));
    drop(core);
    cleanup(&f);
}

/// e2e 2: browse a loaded and a not-loaded archive, entry states, search, previews of a DDS, a
/// NIF and a text file from the archive the game does not load.
#[test]
fn browse_search_and_preview() {
    let f = archives_instance("arch-browse");
    let (core, _log) = opened(&f);
    let l = list(&core);
    let base = row(&l, "BaseMod.bsa", "Base Mod");
    let root = page(&core, &base.id, "");
    let names: Vec<&str> = root.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["meshes", "scripts", "textures"], "folders first, by name");
    assert_eq!(root.total, 3);
    let textures = entry(&root, "textures");
    assert!(textures.is_folder && textures.files == 4 && textures.packed && textures.unpacked_bytes.is_none());
    let t = page(&core, &base.id, "textures");
    assert_eq!(t.folder, "textures");
    let sky = entry(&t, "sky.dds");
    assert_eq!(sky.state, Some(ArchiveEntryState::HiddenByLoose));
    let w = sky.winner.as_ref().unwrap();
    assert_eq!((w.kind, w.name.as_str()), (VDataOriginKind::Mod, "Base Mod"));
    assert_eq!(sky.path, r"textures\sky.dds");
    assert_eq!(sky.unpacked_bytes, Some(tex(4).len() as u64), "read with one handle for the page");
    assert!(sky.packed && sky.r#ref.as_deref().unwrap().contains(".x"));
    let arch = page(&core, &base.id, r"TEXTURES/arch");
    let only = entry(&arch, "only.dds");
    assert_eq!(only.state, Some(ArchiveEntryState::HiddenByArchive));
    assert_eq!(only.winner.as_ref().unwrap().archive.as_deref(), Some("Patch.bsa"));
    let meshes = page(&core, &base.id, "meshes");
    let nif = entry(&meshes, "arch.nif");
    assert_eq!((nif.state, nif.winner.clone()), (Some(ArchiveEntryState::Used), None));
    assert!(!nif.packed && nif.unpacked_bytes == Some(nif.stored_bytes));
    // Sorts: by size (desc) and by state.
    let by_size = core
        .list_archive(&base.id, r"textures\many", &ArchivePageOptions { limit: 10, sort: Some(ArchiveSort::Size), desc: Some(true), ..Default::default() })
        .unwrap();
    assert_eq!(by_size.entries[0].name, "Same.dds");
    assert!(core.list_archive(&base.id, "nope", &ArchivePageOptions { limit: 5, ..Default::default() }).is_err());
    // The archive the game does not load.
    let unused = row(&l, "Unused.bsa", "Файлы игры (Data)");
    let u = page(&core, &unused.id, r"textures\unused");
    let ud = entry(&u, "u.dds");
    assert_eq!((ud.state, ud.winner.clone()), (Some(ArchiveEntryState::Unused), None));
    let p = core.preview_archive_entry(ud.r#ref.as_deref().unwrap(), 256.0 as u32, &TexturePreviewOptions::default()).unwrap();
    let t = p.texture.expect("a texture preview");
    assert_eq!((t.info.width, t.info.format.as_str()), (16, "BC1"));
    assert_eq!(serve(&core, t.url.as_deref().unwrap()), 200, "served by the dxpreview protocol");
    let n = page(&core, &unused.id, r"meshes\unused");
    let p = core
        .preview_archive_entry(entry(&n, "u.nif").r#ref.as_deref().unwrap(), 512, &TexturePreviewOptions::default())
        .unwrap();
    let mesh = p.mesh.expect("a mesh preview");
    assert!(mesh.info.parts > 0 && mesh.geometry_url.is_some());
    assert_eq!(serve(&core, mesh.geometry_url.as_deref().unwrap()), 200);
    let i = page(&core, &unused.id, "interface");
    let p = core.preview_archive_entry(entry(&i, "readme.txt").r#ref.as_deref().unwrap(), 512, &TexturePreviewOptions::default()).unwrap();
    assert_eq!(p.text.as_deref(), Some("Привет, мир"));
    let s = page(&core, &unused.id, r"scripts\source");
    let p = core.preview_archive_entry(entry(&s, "u.psc").r#ref.as_deref().unwrap(), 512, &TexturePreviewOptions::default()).unwrap();
    assert_eq!(p.text.as_deref(), Some("Scriptname U"), "a packed text file");
    assert!(core.preview_archive_entry("1.x0.0.9", 64, &TexturePreviewOptions::default()).is_err());
    // A BA2 cannot be browsed.
    let fo = row(&l, "Fallout.ba2", "Файлы игры (Data)");
    assert!(core.list_archive(&fo.id, "", &ArchivePageOptions { limit: 5, ..Default::default() }).unwrap_err().0.contains("BA2"));
    // Search: every archive (loaded or not), one archive, wildcards, paths, the cap.
    let r = core.search_archives("u.dds", &ArchiveSearchOptions { archive_id: None, limit: 100 }).unwrap();
    assert_eq!(r.total, 1);
    assert_eq!((r.hits[0].archive.as_str(), r.hits[0].path.as_str()), ("Unused.bsa", r"textures\unused\u.dds"));
    let r = core.search_archives("*.dds", &ArchiveSearchOptions { archive_id: None, limit: 100 }).unwrap();
    assert_eq!(r.total, 8, "{:#?}", r.hits);
    let r = core.search_archives("textures", &ArchiveSearchOptions { archive_id: Some(base.id.clone()), limit: 2 }).unwrap();
    assert_eq!((r.total, r.hits.len(), r.capped), (4, 2, true));
    let r = core.search_archives(r"arch\only", &ArchiveSearchOptions { archive_id: None, limit: 100 }).unwrap();
    assert_eq!(r.total, 2, "BaseMod.bsa and Patch.bsa");
    let p = core.preview_archive_entry(&r.hits[0].r#ref, 128, &TexturePreviewOptions::default()).unwrap();
    assert!(p.texture.is_some());
    assert_eq!(core.search_archives("  ", &ArchiveSearchOptions { archive_id: None, limit: 10 }).unwrap().total, 0);
    // Reveal selects the archive file.
    let seen: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let s2 = seen.clone();
    core.set_vdata_revealer(Arc::new(move |p: &Path| {
        lock(&s2).push(p.to_path_buf());
        Ok(())
    }));
    core.reveal_archive(&base.id).unwrap();
    assert_eq!(lock(&seen).as_slice(), [f.mods.join(r"Base Mod\BaseMod.bsa")]);
    drop(core);
    cleanup(&f);
}

/// The integrity check: one archive, then all; the badge survives a new list and goes stale
/// when the file changes; a broken archive has errors.
#[test]
fn integrity_check_and_badges() {
    let f = archives_instance("arch-check");
    // A broken entry: Unused.bsa with a byte of its LZ4 data flipped.
    let mut bad = write_test_bsa(
        105,
        &[TestEntry { folder: "b", name: "bad.dds", data: &vec![9u8; 20_000], compressed: true }],
        true,
        false,
    );
    let n = bad.len();
    bad[n - 30] ^= 0xFF;
    write(&f.mods.join(r"Base Mod\Broken.bsa"), &bad);
    let (core, log) = opened(&f);
    let l = list(&core);
    let base = row(&l, "BaseMod.bsa", "Base Mod");
    let r = core.check_archive(&base.id).unwrap();
    assert_eq!(r.len(), 1);
    assert!(r[0].summary.ok, "{:#?}", r[0].problems);
    assert_eq!((r[0].entries, r[0].checksums), (6, 4));
    assert!(lock(&log).iter().any(|(n, v)| n == EV_TASKS && v.as_array().is_some_and(|a| a.iter().any(|t| t["id"] == "archive-check" && t["outcome"] == "done"))));
    let l2 = list(&core);
    let badge = row(&l2, "BaseMod.bsa", "Base Mod").check.clone().unwrap();
    assert!(badge.ok && !badge.stale && badge.errors == 0);
    // Everything: the broken one has errors (errors first), the BA2 is not checked.
    let all = core.check_archive("all").unwrap();
    assert_eq!(all.len(), 8, "every BSA");
    let broken_id = row(&l2, "Broken.bsa", "Base Mod").id.clone();
    let broken = all.iter().find(|c| c.archive_id == broken_id).unwrap();
    assert!(!broken.summary.ok && broken.summary.errors >= 1, "{broken:#?}");
    assert_eq!(broken.problems[0].severity, ArchiveProblemSeverity::Error);
    assert!(matches!(broken.problems[0].kind, ArchiveProblemKind::Checksum | ArchiveProblemKind::Unpack), "{broken:#?}");
    let json = serde_json::to_value(&broken.problems[0]).unwrap();
    assert_eq!(json["severity"], "error");
    assert!(["checksum", "unpack"].contains(&json["kind"].as_str().unwrap()), "{json}");
    let fo = row(&l2, "Fallout.ba2", "Файлы игры (Data)");
    assert!(core.check_archive(&fo.id).unwrap_err().0.contains("BA2"));
    // A new core: the badges come from the cache; a changed file makes its badge stale.
    drop(core);
    let (core, _log) = opened(&f);
    let l3 = list(&core);
    assert!(row(&l3, "BaseMod.bsa", "Base Mod").check.as_ref().is_some_and(|c| c.ok && !c.stale));
    std::thread::sleep(Duration::from_millis(20));
    let p = f.mods.join(r"Off Mod\Off.bsa");
    let mut d = fs::read(&p).unwrap();
    d.extend_from_slice(b"tail");
    fs::write(&p, d).unwrap();
    core.set_mods_enabled(&[id_of(&core, "Off Mod")], true).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)) && core.wait_archives(Duration::from_secs(60)));
    let l4 = list(&core);
    assert!(row(&l4, "Off.bsa", "Off Mod").check.as_ref().is_some_and(|c| c.stale));
    // Cancel before it starts: nothing to return.
    core.archives.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    let ok = core.check_archive(&row(&l4, "Skyrim - Misc.bsa", "Файлы игры (Data)").id);
    assert!(ok.is_ok(), "the flag is reset when a task starts");
    drop(core);
    cleanup(&f);
}

/// e2e 3: into a new mod — disabled directly above the source, meta.ini, a timeline event,
/// every file byte for byte, the case twin skipped and reported; a second run gets « 2».
#[test]
fn extract_into_a_new_disabled_mod() {
    let _g = lock(&PROCESS_TESTS);
    let f = archives_instance("arch-newmod");
    let (core, _log) = opened(&f);
    let l = list(&core);
    let base = row(&l, "BaseMod.bsa", "Base Mod");
    let plan = core.plan_extract(&base.id, &all(), &new_mod("")).unwrap();
    assert_eq!(plan.blocked, None, "{plan:#?}");
    assert_eq!(plan.files, 6);
    assert_eq!(plan.resolved_path, f.mods.join("BaseMod (распаковано)").display().to_string());
    assert_eq!(plan.placement.as_deref(), Some("выключен, над «Base Mod»"));
    assert_eq!(plan.already_loose, 1, "textures\\sky.dds");
    let dir = BsaDirectory::read(&f.mods.join(r"Base Mod\BaseMod.bsa")).unwrap();
    let a = f.mods.join(r"Base Mod\BaseMod.bsa");
    let unpacked: u64 = dir.entries.iter().map(|e| read_entry(&a, &dir, e, u64::MAX).unwrap().len() as u64).sum();
    assert_eq!(plan.unpacked_bytes, unpacked);
    assert!(plan.warnings.iter().any(|w| w.contains("регистром")), "{:?}", plan.warnings);
    assert!(plan.free_bytes > 0);
    let before = modlist(&f);
    let r = core.extract_archive(&base.id, &all(), &new_mod("")).unwrap();
    assert!(!r.cancelled);
    assert_eq!((r.files, r.skipped.len()), (5, 1), "{r:#?}");
    assert!(r.skipped[0].reason.contains("регистром"));
    assert!(r.message.starts_with("Распаковано 5 файлов"), "{}", r.message);
    let out = f.mods.join("BaseMod (распаковано)");
    assert_eq!(r.path, out.display().to_string());
    assert!(out.join("meta.ini").is_file());
    for e in &dir.entries {
        let p = out.join(dir.path(e));
        if p.is_file() && !r.skipped.iter().any(|s| s.path == dir.path(e)) {
            assert_eq!(fs::read(&p).unwrap(), read_entry(&a, &dir, e, u64::MAX).unwrap(), "{}", dir.path(e));
        }
    }
    let ml = modlist(&f);
    assert!(ml.contains("+Base Mod\r\n-BaseMod (распаковано)\r\n"), "directly above Base Mod, disabled:\n{ml}");
    assert_eq!(ml.lines().count(), before.lines().count() + 1);
    assert_eq!(r.mod_id, Some(id_of(&core, "BaseMod (распаковано)")));
    let mods = core.list_mods().unwrap();
    let m = mods.iter().find(|m| m.name == "BaseMod (распаковано)").unwrap();
    assert!(!m.enabled);
    assert!(staging_extracts(&f).is_empty(), "the staging folder is gone");
    let ev = core.list_timeline(&crate::api::TimelineQuery { limit: 5, before: None }).unwrap();
    assert!(
        ev.iter().any(|e| e.title == "Распакован архив «BaseMod.bsa» в мод «BaseMod (распаковано)» (выключен)"),
        "{:#?}",
        ev.iter().map(|e| &e.title).collect::<Vec<_>>()
    );
    // A second extraction: « 2».
    assert!(core.wait_background(Duration::from_secs(60)) && core.wait_archives(Duration::from_secs(60)));
    let l = list(&core);
    let base = row(&l, "BaseMod.bsa", "Base Mod");
    let sel = ExtractSelection::Paths { paths: vec![r"textures\arch".into(), r"meshes\arch.nif".into()] };
    let r2 = core.extract_archive(&base.id, &sel, &new_mod("BaseMod (распаковано)")).unwrap();
    assert_eq!(r2.files, 2);
    assert_eq!(r2.path, f.mods.join("BaseMod (распаковано) 2").display().to_string());
    assert!(f.mods.join(r"BaseMod (распаковано) 2\textures\arch\only.dds").is_file());
    let ml = modlist(&f);
    assert!(ml.contains("+Base Mod\r\n-BaseMod (распаковано) 2\r\n-BaseMod (распаковано)\r\n"), "{ml}");
    // A name Windows refuses; a name every scan skips; a separator; a path the archive lacks.
    assert!(core.plan_extract(&base.id, &all(), &new_mod("a/b")).is_err());
    let e = core.plan_extract(&base.id, &all(), &new_mod(".Sky")).unwrap_err();
    assert!(e.0.contains("с точки"), "{e}");
    assert!(core.extract_archive(&base.id, &all(), &new_mod(".dxmod-x")).is_err());
    let e = core.plan_extract(&base.id, &all(), &new_mod("Sky_separator")).unwrap_err();
    assert!(e.0.contains("_separator"), "{e}");
    assert!(core.plan_extract(&base.id, &all(), &new_mod("COM¹")).is_err());
    assert!(!f.mods.join(".Sky").exists() && !f.mods.join(".dxmod-x").exists());
    let bad = ExtractSelection::Paths { paths: vec!["nope".into()] };
    assert!(core.plan_extract(&base.id, &bad, &new_mod("")).unwrap_err().0.contains("нет «nope»"));
    // Game Data's archive goes to the start of the list.
    let misc = row(&l, "Skyrim - Misc.bsa", "Файлы игры (Data)");
    let p = core.plan_extract(&misc.id, &all(), &new_mod("")).unwrap();
    assert_eq!(p.placement.as_deref(), Some("выключен, в начале списка"));
    drop(core);
    cleanup(&f);
}

/// e2e 4–5: into a folder outside the build — a new subfolder; folders inside the build and
/// Overwrite refused; a hard link that appears at a target is never written through.
#[test]
fn extract_into_a_folder_outside_the_build() {
    let f = archives_instance("arch-folder");
    let (core, _log) = opened(&f);
    let l = list(&core);
    let base = row(&l, "BaseMod.bsa", "Base Mod");
    let export = f.base.join("export");
    fs::create_dir_all(&export).unwrap();
    let target = ExtractTarget::Folder { path: export.display().to_string() };
    let plan = core.plan_extract(&base.id, &all(), &target).unwrap();
    assert_eq!(plan.blocked, None);
    assert!(plan.resolved_path.starts_with(&export.display().to_string()));
    assert!(plan.resolved_path.contains("BaseMod (распаковано "), "{}", plan.resolved_path);
    assert_eq!(plan.placement, None);
    assert_eq!(plan.already_loose, 0, "only counted for a new mod");
    // Refusals: every folder of the build, each on its own (planned and run; nothing created).
    let refused = |inside: &Path, why: &str| {
        fs::create_dir_all(inside).unwrap();
        let before: Vec<_> = fs::read_dir(inside).unwrap().flatten().map(|e| e.file_name()).collect();
        let t = ExtractTarget::Folder { path: inside.display().to_string() };
        let p = core.plan_extract(&base.id, &all(), &t).unwrap();
        assert!(p.blocked.as_deref().is_some_and(|b| b.contains(why)), "{}: {:?}", inside.display(), p.blocked);
        let e = core.extract_archive(&base.id, &all(), &t).unwrap_err();
        assert!(e.0.contains(why), "{}: {e}", inside.display());
        let after: Vec<_> = fs::read_dir(inside).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(before, after, "{}: nothing created", inside.display());
    };
    let inside_build = "Эта папка внутри сборки";
    refused(&f.mods, inside_build);
    refused(&f.mods.join("Base Mod"), inside_build);
    refused(&f.inst.join("overwrite"), "В Overwrite DXMod не распаковывает");
    refused(&f.inst.join(r"overwrite\SKSE"), "В Overwrite DXMod не распаковывает");
    refused(&f.inst.join("profiles"), inside_build);
    refused(&f.profile, inside_build);
    refused(&f.inst.join("dxmod"), inside_build);
    refused(&f.inst.join(r"dxmod\x"), inside_build);
    refused(&f.game, inside_build);
    refused(&f.data, inside_build);
    refused(&f.inst.join("downloads"), inside_build);
    refused(&f.inst, inside_build);
    assert!(core.plan_extract(&base.id, &all(), &ExtractTarget::Folder { path: "relative".into() }).is_err());
    // A hard link appears at the last target while the extraction runs: skipped, untouched.
    let dir = BsaDirectory::read(&f.mods.join(r"Base Mod\BaseMod.bsa")).unwrap();
    // The last one in offset order (one worker takes these few entries in that order), not
    // one of the two case twins.
    let last = dir
        .entries
        .iter()
        .filter(|e| !dir.name(e).eq_ignore_ascii_case("same.dds"))
        .max_by_key(|e| e.offset)
        .map(|e| dir.path(e))
        .unwrap();
    let keeper = f.base.join("keeper.dds");
    fs::write(&keeper, b"the other mod's bytes").unwrap();
    let (k2, last2) = (keeper.clone(), last.clone());
    lock(&core.archives.hooks).progress = Some(Arc::new(move |files: u64, root: &Path| {
        if files == 1 {
            let p = root.join(&last2);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            let _ = fs::hard_link(&k2, &p);
        }
    }));
    let r = core.extract_archive(&base.id, &all(), &target).unwrap();
    lock(&core.archives.hooks).progress = None;
    let dest = PathBuf::from(&r.path);
    assert!(dest.starts_with(&export));
    assert!(r.skipped.iter().any(|s| s.path == last && s.reason.contains("уже есть")), "{r:#?}");
    assert_eq!(fs::read(&keeper).unwrap(), b"the other mod's bytes");
    assert_eq!(doryx_dedup::fsops::stat(&keeper).unwrap().nlink, 2, "still linked, never written through");
    assert!(dest.join(r"meshes\arch.nif").is_file());
    assert_eq!(fs::read_dir(&export).unwrap().count(), 1, "one new subfolder");
    // A second run: another new subfolder, nothing overwritten.
    let r2 = core.extract_archive(&base.id, &all(), &target).unwrap();
    assert_ne!(r2.path, r.path);
    assert_eq!(fs::read_dir(&export).unwrap().count(), 2);
    // Cancelled after the first file: the file AND the folders made up front go, so the new
    // subfolder is gone (the clock could give the same name: count the folder's entries).
    let c2 = Arc::downgrade(&core);
    lock(&core.archives.hooks).progress = Some(Arc::new(move |files: u64, _: &Path| {
        if files >= 1
            && let Some(c) = c2.upgrade()
        {
            c.cancel_archive_task();
        }
    }));
    let r3 = core.extract_archive(&base.id, &all(), &target).unwrap();
    lock(&core.archives.hooks).progress = None;
    assert!(r3.cancelled, "{r3:?}");
    assert!(!Path::new(&r3.path).exists(), "no empty folder tree left: {}", r3.path);
    assert_eq!(fs::read_dir(&export).unwrap().count(), 2);
    // Paths of 260 characters or more: written, and said so without promising what the game does.
    let deep = export.join("д".repeat(200));
    fs::create_dir_all(&deep).unwrap();
    let t = ExtractTarget::Folder { path: deep.display().to_string() };
    let plan = core.plan_extract(&base.id, &all(), &t).unwrap();
    let w = plan.warnings.iter().find(|w| w.contains("длиннее 260")).unwrap_or_else(|| panic!("{:?}", plan.warnings));
    assert!(w.contains("игра и многие программы могут не прочитать такие файлы"), "{w}");
    let r4 = core.extract_archive(&base.id, &all(), &t).unwrap();
    assert!(r4.files > 0 && r4.message.contains("путь длиннее 260 символов — игра и многие программы могут не прочитать такие файлы."), "{}", r4.message);
    assert!(!r4.message.contains("не читает"), "{}", r4.message);
    drop(core);
    cleanup(&f);
}

/// e2e 6: cancel mid-way; power cuts after `writing`, after the move and after the list, and an
/// interrupted rename (`moving`) both ways: the open leaves nothing in `mods\` or the finished,
/// disabled mod — never a half state.
#[test]
fn cancel_and_power_cuts() {
    let _g = lock(&PROCESS_TESTS);
    let f = archives_instance("arch-cuts");
    let (core, _log) = opened(&f);
    let before = mod_folders(&f);
    let ml_before = modlist(&f);
    let base_id = |core: &Core| row(&list(core), "BaseMod.bsa", "Base Mod").id.clone();
    // Cancel after the first file.
    let c2 = Arc::downgrade(&core);
    lock(&core.archives.hooks).progress = Some(Arc::new(move |files: u64, _: &Path| {
        if files >= 1
            && let Some(c) = c2.upgrade()
        {
            c.cancel_archive_task();
        }
    }));
    let r = core.extract_archive(&base_id(&core), &all(), &new_mod("")).unwrap();
    lock(&core.archives.hooks).progress = None;
    assert!(r.cancelled);
    assert_eq!(r.message, "Распаковка остановлена — в папке модов ничего не появилось.");
    assert_eq!(mod_folders(&f), before);
    assert_eq!(modlist(&f), ml_before);
    assert!(staging_extracts(&f).is_empty());
    // A cut while writing: the open removes the staging folder.
    lock(&core.archives.hooks).cut_after = Some("writing");
    assert!(core.extract_archive(&base_id(&core), &all(), &new_mod("")).is_err());
    assert_eq!(staging_extracts(&f).len(), 1);
    drop(core);
    let (core, _log) = restart(&f);
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(staging_extracts(&f).is_empty());
    assert_eq!(mod_folders(&f), before);
    assert_eq!(modlist(&f), ml_before);
    // A cut after the move: the open lists the mod (disabled, above Base Mod).
    assert!(core.wait_archives(Duration::from_secs(60)));
    lock(&core.archives.hooks).cut_after = Some("moved");
    assert!(core.extract_archive(&base_id(&core), &all(), &new_mod("Cut Moved")).is_err());
    assert!(f.mods.join("Cut Moved").is_dir());
    assert!(!modlist(&f).contains("Cut Moved"));
    drop(core);
    let (core, _log) = restart(&f);
    assert!(core.wait_background(Duration::from_secs(60)));
    let ml = modlist(&f);
    assert!(ml.contains("+Base Mod\r\n-Cut Moved\r\n"), "{ml}");
    assert!(staging_extracts(&f).is_empty());
    assert!(core.list_mods().unwrap().iter().any(|m| m.name == "Cut Moved" && !m.enabled));
    // A cut after the list: the open only cleans up (listed once).
    assert!(core.wait_archives(Duration::from_secs(60)));
    lock(&core.archives.hooks).cut_after = Some("listed");
    assert!(core.extract_archive(&base_id(&core), &all(), &new_mod("Cut Listed")).is_err());
    assert_eq!(staging_extracts(&f).len(), 1);
    drop(core);
    let (core, _log) = restart(&f);
    assert!(core.wait_background(Duration::from_secs(60)));
    assert_eq!(modlist(&f).matches("Cut Listed").count(), 1);
    assert!(staging_extracts(&f).is_empty());
    // Cuts at `moving` (the journal written, the rename not yet / just done):
    // (a) staging there, target absent: everything removed, nothing in mods\;
    assert!(core.wait_archives(Duration::from_secs(60)));
    lock(&core.archives.hooks).cut_after = Some("moving");
    assert!(core.extract_archive(&base_id(&core), &all(), &new_mod("Moving A")).is_err());
    let ja = f.inst.join(r"dxmod\staging").join(&staging_extracts(&f)[0]);
    let journal: serde_json::Value = serde_json::from_slice(&fs::read(ja.join("extract.json")).unwrap()).unwrap();
    assert_eq!(journal["phase"], "moving");
    assert!(ja.join("Moving A").is_dir() && !f.mods.join("Moving A").exists());
    drop(core);
    let (core, _log) = restart(&f);
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(!f.mods.join("Moving A").exists() && staging_extracts(&f).is_empty());
    assert!(!modlist(&f).contains("Moving A"));
    // (b) staging gone, target there (the rename happened): listed, disabled, above its source;
    assert!(core.wait_archives(Duration::from_secs(60)));
    lock(&core.archives.hooks).cut_after = Some("renamed");
    assert!(core.extract_archive(&base_id(&core), &all(), &new_mod("Moving B")).is_err());
    let jb = f.inst.join(r"dxmod\staging").join(&staging_extracts(&f)[0]);
    let journal: serde_json::Value = serde_json::from_slice(&fs::read(jb.join("extract.json")).unwrap()).unwrap();
    assert_eq!(journal["phase"], "moving");
    assert!(!jb.join("Moving B").exists() && f.mods.join("Moving B").is_dir());
    assert!(!modlist(&f).contains("Moving B"));
    drop(core);
    let (core, _log) = restart(&f);
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(modlist(&f).contains("+Base Mod\r\n-Moving B\r\n"), "{}", modlist(&f));
    assert!(core.list_mods().unwrap().iter().any(|m| m.name == "Moving B" && !m.enabled));
    assert!(staging_extracts(&f).is_empty());
    // (c) both there (a foreign folder took the name after the journal): the foreign folder is
    // untouched and not listed, the staging folder goes.
    assert!(core.wait_archives(Duration::from_secs(60)));
    lock(&core.archives.hooks).cut_after = Some("moving");
    assert!(core.extract_archive(&base_id(&core), &all(), &new_mod("Moving C")).is_err());
    lock(&core.archives.hooks).cut_after = None;
    write(&f.mods.join(r"Moving C\theirs.txt"), "someone else's");
    drop(core);
    let (core, _log) = restart(&f);
    assert!(core.wait_background(Duration::from_secs(60)));
    assert_eq!(fs::read_to_string(f.mods.join(r"Moving C\theirs.txt")).unwrap(), "someone else's");
    assert_eq!(fs::read_dir(f.mods.join("Moving C")).unwrap().count(), 1, "nothing of ours in it");
    assert!(!modlist(&f).contains("Moving C"), "{}", modlist(&f));
    assert!(staging_extracts(&f).is_empty());
    fs::remove_dir_all(f.mods.join("Moving C")).unwrap();
    // A folder of that name appears while the files are written: refused before the move, the
    // foreign folder untouched, nothing listed, nothing left in staging.
    assert!(core.wait_archives(Duration::from_secs(60)));
    let theirs = f.mods.join("Appeared");
    let t2 = theirs.clone();
    lock(&core.archives.hooks).progress = Some(Arc::new(move |files: u64, _: &Path| {
        if files >= 1 && !t2.exists() {
            write(&t2.join("theirs.txt"), "someone else's");
        }
    }));
    let e = core.extract_archive(&base_id(&core), &all(), &new_mod("Appeared")).unwrap_err();
    lock(&core.archives.hooks).progress = None;
    assert!(e.0.contains("появилась папка «Appeared»") && e.0.contains("ничего не появилось"), "{e}");
    assert_eq!(fs::read_dir(&theirs).unwrap().count(), 1);
    assert!(!modlist(&f).contains("Appeared") && staging_extracts(&f).is_empty());
    fs::remove_dir_all(&theirs).unwrap();
    // The first journal write fails: no `extract-<id>` stays behind.
    lock(&core.archives.hooks).journal_fails = true;
    assert!(core.extract_archive(&base_id(&core), &all(), &new_mod("No Journal")).is_err());
    lock(&core.archives.hooks).journal_fails = false;
    assert!(staging_extracts(&f).is_empty() && !f.mods.join("No Journal").exists());
    // A cut after the move while another profile is opened before the next start: the list of
    // «Default» is not written behind its back (no backup there); it waits until «Default» is
    // the active profile again, then gets its backup, its event and the mod.
    assert!(core.wait_archives(Duration::from_secs(60)));
    lock(&core.archives.hooks).cut_after = Some("moved");
    assert!(core.extract_archive(&base_id(&core), &all(), &new_mod("Later")).is_err());
    lock(&core.archives.hooks).cut_after = None;
    core.set_active_profile("Second").unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let (core, _log) = restart(&f);
    assert!(core.wait_background(Duration::from_secs(60)));
    assert_eq!(core.with_session(|s| Ok(s.profile.name.clone())).unwrap(), "Second");
    assert!(!modlist(&f).contains("Later"), "not written while «Second» is open");
    assert_eq!(staging_extracts(&f).len(), 1, "the journal waits");
    let second = fs::read_to_string(f.inst.join(r"profiles\Second\modlist.txt")).unwrap_or_default();
    assert!(!second.contains("Later"), "{second}");
    core.set_active_profile("Default").unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(modlist(&f).contains("+Base Mod\r\n-Later\r\n"), "{}", modlist(&f));
    assert!(staging_extracts(&f).is_empty());
    let ev = core.list_timeline(&crate::api::TimelineQuery { limit: 5, before: None }).unwrap();
    assert!(ev.iter().any(|e| e.title.contains("«Later» (выключен; доведено после сбоя)")), "{:#?}", ev.iter().map(|e| &e.title).collect::<Vec<_>>());
    // A journal that names another folder is never followed.
    let foreign = f.inst.join(r"dxmod\staging\extract-zzz");
    fs::create_dir_all(&foreign).unwrap();
    fs::write(
        foreign.join("extract.json"),
        serde_json::json!({
            "id": "zzz", "phase": "writing", "profile": "Default", "name": "Base Mod",
            "stage": f.mods.join("Patch Mod").display().to_string(),
            "target": f.mods.join("Base Mod").display().to_string(),
            "above": null, "atEnd": false, "archive": "x.bsa", "created": "now"
        })
        .to_string(),
    )
    .unwrap();
    drop(core);
    let (core, _log) = restart(&f);
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(f.mods.join(r"Patch Mod\Patch.esp").is_file() && f.mods.join("Base Mod").is_dir(), "untouched");
    assert!(foreign.join("extract.json").is_file(), "left for the owner");
    // Nor are journals whose names match but whose folders are not in their places: a staging
    // folder inside a mod (`writing` would delete it) and a target outside mods\ (`moved` would
    // list it).
    let journal = |dir: &Path, id: &str, phase: &str, name: &str, stage: &Path, target: &Path| {
        fs::create_dir_all(dir).unwrap();
        let j = serde_json::json!({
            "id": id, "phase": phase, "profile": "Default", "name": name,
            "stage": stage.display().to_string(), "target": target.display().to_string(),
            "above": "Base Mod", "atEnd": false, "archive": "x.bsa", "created": "now"
        });
        fs::write(dir.join("extract.json"), j.to_string()).unwrap();
    };
    let jy = f.inst.join(r"dxmod\staging\extract-zzy");
    journal(&jy, "zzy", "writing", "textures", &f.mods.join(r"Base Mod\textures"), &f.mods.join("textures"));
    let outside = f.base.join(r"elsewhere\Stray");
    write(&outside.join("x.txt"), "x");
    let jx = f.inst.join(r"dxmod\staging\extract-zzx");
    journal(&jx, "zzx", "moved", "Stray", &jx.join("Stray"), &outside);
    let jw = f.inst.join(r"dxmod\staging\extract-zzw");
    write(&f.mods.join(r"Not Ours\x.txt"), "x");
    journal(&jw, "zzw", "moving", "Not Ours", &f.base.join(r"elsewhere\Not Ours"), &f.mods.join("Not Ours"));
    drop(core);
    let (core, _log) = restart(&f);
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(f.mods.join(r"Base Mod\textures\a.txt").is_file(), "a mod's folder is never removed by a journal");
    assert!(outside.join("x.txt").is_file());
    let ml = modlist(&f);
    assert!(!ml.contains("Stray") && !ml.contains("Not Ours"), "{ml}");
    for j in [&jy, &jx, &jw] {
        assert!(j.join("extract.json").is_file(), "{}: left for the owner", j.display());
    }
    drop(core);
    cleanup(&f);
}

/// e2e 7: refusals — «Склад», a launch, a timeline restore, a held try-on, low space, MO2 and
/// the game (each named) — for a new mod; the folder target only needs space.
#[test]
fn refusals_of_the_extraction() {
    use std::sync::atomic::Ordering::SeqCst;
    let _g = lock(&PROCESS_TESTS);
    let f = archives_instance("arch-refuse");
    let (core, _log) = opened(&f);
    let l = list(&core);
    let base = row(&l, "BaseMod.bsa", "Base Mod").id.clone();
    let blocked = |core: &Core| core.plan_extract(&base, &all(), &new_mod("")).unwrap().blocked;
    assert_eq!(blocked(&core), None);
    // «Склад» works.
    lock(&core.dedup.st).busy = Some("applying");
    assert!(blocked(&core).is_some());
    assert!(core.extract_archive(&base, &all(), &new_mod("")).is_err());
    lock(&core.dedup.st).busy = None;
    // A launch / a tool.
    assert!(core.events.try_begin_launch("тест"));
    assert!(blocked(&core).is_some_and(|b| b.contains("запущена игра или инструмент")), "{:?}", blocked(&core));
    core.events.set_game(GameState::Idle);
    // A timeline restore runs.
    core.timeline.restoring.store(true, SeqCst);
    let b = blocked(&core);
    assert!(b.as_deref().is_some_and(|b| b.starts_with("Идёт откат сборки")), "{b:?}");
    let e = core.extract_archive(&base, &all(), &new_mod("")).unwrap_err();
    assert!(e.0.starts_with("Идёт откат сборки"), "{e}");
    core.timeline.restoring.store(false, SeqCst);
    // A try-on «Оставить» that a power cut left unfinished holds every write.
    let hold = "Примерка «Тест»: «Оставить» не доведено после сбоя. Откройте сборку заново.";
    *lock(&core.tryon.hold) = Some(hold.into());
    assert_eq!(blocked(&core).as_deref(), Some(hold));
    assert_eq!(core.extract_archive(&base, &all(), &new_mod("")).unwrap_err().0, hold);
    *lock(&core.tryon.hold) = None;
    assert_eq!(blocked(&core), None);
    assert!(!f.mods.join("BaseMod (распаковано)").exists() && staging_extracts(&f).is_empty());
    // Low space.
    *lock(&core.archives.free_space) = Some(1000);
    let b = blocked(&core).unwrap();
    assert!(b.starts_with("Мало места на диске D:") || b.starts_with("Мало места на диске"), "{b}");
    let export = f.base.join("export");
    fs::create_dir_all(&export).unwrap();
    let t = ExtractTarget::Folder { path: export.display().to_string() };
    assert!(core.plan_extract(&base, &all(), &t).unwrap().blocked.is_some_and(|b| b.starts_with("Мало места")));
    assert!(core.extract_archive(&base, &all(), &t).unwrap_err().0.starts_with("Мало места"));
    *lock(&core.archives.free_space) = None;
    // MO2 of this instance, then the game: the refusal names what runs (§8).
    for (exe, said) in [
        (f.inst.join("ModOrganizer.exe"), "Сначала закройте MO2."),
        (f.base.join(r"other\SkyrimSE.exe"), "Сначала закройте игру."),
    ] {
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::copy(probe_exe(), &exe).unwrap();
        let mut child = std::process::Command::new(&exe).args(["--sleep", "20000"]).current_dir(&f.base).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let b = blocked(&core);
        assert_eq!(b.as_deref(), Some(said), "{}", exe.display());
        assert_eq!(core.extract_archive(&base, &all(), &new_mod("")).unwrap_err().0, said);
        // The folder target only reads the build: allowed.
        assert_eq!(core.plan_extract(&base, &all(), &t).unwrap().blocked, None);
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_file(&exe);
    }
    assert!(!f.mods.join("BaseMod (распаковано)").exists(), "nothing was created");
    assert!(staging_extracts(&f).is_empty());

    // While an extraction into a new mod runs, what changes the build waits for it: launches,
    // profile switches, opening a build, restores, «Склад», hunts, installs (plain list edits do
    // not: the extraction reads the list when it writes it).
    let first = core.extract_archive(&base, &all(), &new_mod("Snap")).unwrap();
    assert!(first.mod_id.is_some());
    let snap = core
        .list_timeline(&crate::api::TimelineQuery { limit: 5, before: None })
        .unwrap()
        .into_iter()
        .find_map(|e| e.snapshot_id)
        .expect("a snapshot to plan a restore of");
    assert!(core.wait_background(Duration::from_secs(60)) && core.wait_archives(Duration::from_secs(60)));
    let base = row(&list(&core), "BaseMod.bsa", "Base Mod").id.clone();
    let seen: Arc<Mutex<Vec<(&'static str, String)>>> = Arc::default();
    let (s2, c2, inst) = (seen.clone(), Arc::downgrade(&core), f.inst.display().to_string());
    let once = Arc::new(std::sync::atomic::AtomicBool::new(false));
    lock(&core.archives.hooks).progress = Some(Arc::new(move |files: u64, _: &Path| {
        if files < 1 || once.swap(true, SeqCst) {
            return;
        }
        let Some(c) = c2.upgrade() else { return };
        let err = |r: crate::error::AppResult<()>| r.err().map(|e| e.0).unwrap_or_else(|| "allowed".into());
        let mut out = lock(&s2);
        out.push(("launch", err(c.begin_launch())));
        out.push(("profile switch", err(c.set_active_profile("Second"))));
        out.push(("open", err(c.open_instance(&inst).map(|_| ()))));
        out.push(("restore", c.plan_restore(&snap).map(|p| p.blocked.unwrap_or_else(|| "allowed".into())).unwrap_or_else(|e| e.0)));
        out.push(("Склад", c.get_dedup_status().ok().and_then(|s| s.blocked_reason).unwrap_or_else(|| "allowed".into())));
        let hunt = crate::api::HuntOptions { signature: None, candidates: crate::api::HuntCandidates::AllEnabled, save: None };
        out.push(("hunt", err(c.start_hunt(&hunt).map(|_| ()))));
        let req = crate::install::InstallRequest {
            archive: "Nothing.7z".into(),
            name: "Nothing".into(),
            mode: crate::install::InstallModeArg::New,
            fomod_session: None,
            enable: false,
            section: None,
            version: None,
            card: None,
            bain_packages: None,
        };
        out.push(("install", err(c.install_mod(req).map(|_| ()))));
        out.push(("list edits", err(c.ensure_not_busy())));
    }));
    let r = core.extract_archive(&base, &all(), &new_mod("While")).unwrap();
    lock(&core.archives.hooks).progress = None;
    assert!(r.mod_id.is_some() && modlist(&f).contains("+Base Mod\r\n-While\r\n"), "{}", modlist(&f));
    let seen = lock(&seen).clone();
    assert_eq!(seen.len(), 8, "{seen:#?}");
    for (what, said) in &seen {
        if *what == "list edits" {
            assert_eq!(said, "allowed");
        } else {
            assert!(said.starts_with("Идёт распаковка архива в новый мод"), "{what}: {said}");
        }
    }
    assert_eq!(core.with_session(|s| Ok(s.profile.name.clone())).unwrap(), "Default");
    // Afterwards they are allowed again.
    assert!(core.archives_writes_allowed().is_ok());
    core.begin_launch().unwrap();
    core.events.set_game(GameState::Idle);

    // One that starts anyway while the files are written (it registered a moment before the
    // mark, or MO2 is opened): the move is refused, nothing reaches mods\ or the list.
    assert!(core.wait_background(Duration::from_secs(60)) && core.wait_archives(Duration::from_secs(60)));
    let base = row(&list(&core), "BaseMod.bsa", "Base Mod").id.clone();
    let ml = modlist(&f);
    let folders = mod_folders(&f);
    type Start = fn(&Core);
    let cases: [(&str, Start, Start, &str); 2] = [
        (
            "launch",
            |c| {
                c.events.try_begin_launch("тест");
            },
            |c| {
                c.events.set_game(GameState::Idle);
            },
            "Сейчас запущена игра или инструмент",
        ),
        (
            "restore",
            |c| {
                c.timeline.restoring.store(true, SeqCst);
            },
            |c| {
                c.timeline.restoring.store(false, SeqCst);
            },
            "Идёт откат сборки",
        ),
    ];
    for (what, start, end, said) in cases {
        let c2 = Arc::downgrade(&core);
        lock(&core.archives.hooks).progress = Some(Arc::new(move |files: u64, _: &Path| {
            if files >= 1
                && let Some(c) = c2.upgrade()
            {
                start(&c);
            }
        }));
        let e = core.extract_archive(&base, &all(), &new_mod("Late Start")).unwrap_err();
        lock(&core.archives.hooks).progress = None;
        end(&core);
        assert!(e.0.starts_with(said) && e.0.ends_with("Распаковка отменена — в папке модов ничего не появилось."), "{what}: {e}");
        assert_eq!(mod_folders(&f), folders, "{what}");
        assert_eq!(modlist(&f), ml, "{what}");
        assert!(staging_extracts(&f).is_empty(), "{what}");
    }
    drop(core);
    cleanup(&f);
}

/// e2e 8: the preflight reads the scripts inside a mod's BSA: «Нужно для работы» lists SkyUI,
/// the preflight warns that it is missing; a warm rescan reads no archive entry; a touched BSA
/// invalidates only its mod; an archive the profile does not load drops its needs.
#[test]
fn preflight_reads_scripts_inside_archives() {
    let f = archives_instance("arch-preflight");
    // An enabled mod whose archive no plugin loads, with a script that uses SexLab.
    let sl = doryx_insight::pex::write_minimal("PackedQuest", "SexLabFramework", &[], 5);
    write(
        &f.mods.join(r"Packed Off\Unloaded.bsa"),
        write_test_bsa(105, &[TestEntry { folder: "scripts", name: "PackedQuest.pex", data: &sl, compressed: true }], true, false),
    );
    let ml = modlist(&f).replace("+Tools Mod\r\n", "+Tools Mod\r\n+Packed Off\r\n");
    write(&f.profile.join("modlist.txt"), ml);
    let (core, _log) = opened(&f);
    // «Нужно для работы»: every root archive of the mod.
    let reqs = core.get_mod_requirements(id_of(&core, "Base Mod")).unwrap();
    let sky = reqs.iter().find(|r| r.id == "skyui").unwrap_or_else(|| panic!("{reqs:#?}"));
    assert!(sky.reason.contains("scripts/BaseMCM.pex в BaseMod.bsa"), "{}", sky.reason);
    let packed = core.get_mod_requirements(id_of(&core, "Packed Off")).unwrap();
    assert!(packed.iter().any(|r| r.id == "sexlab"), "{packed:#?}");
    // The preflight: SkyUI warned (scripts only), SexLab dropped (its archive is not loaded).
    let cold = core.run_preflight_scan().unwrap();
    assert!(cold.archive_scripts_read >= 2, "{cold:?}");
    assert_eq!(cold.archive_needs_dropped, 1, "{cold:?}");
    let r = core.preflight_report().unwrap();
    let w = r
        .issues
        .iter()
        .find(|i| i.id == crate::preflight::ids::REQUIREMENTS_SCRIPTS)
        .unwrap_or_else(|| panic!("{}", serde_json::to_string_pretty(&r.issues).unwrap()));
    assert!(w.title.contains("SkyUI") && !w.title.contains("SexLab"), "{}", w.title);
    assert!(w.items.iter().any(|i| i.mod_name.as_deref() == Some("Base Mod")));
    // Warm: nothing read from archives.
    let warm = core.run_preflight_scan().unwrap();
    assert_eq!((warm.archive_scripts_read, warm.needs_computed), (0, 0), "{warm:?}");
    // A touched BSA: only that mod is computed again.
    std::thread::sleep(Duration::from_millis(20));
    let p = f.mods.join(r"Base Mod\BaseMod.bsa");
    let mut d = fs::read(&p).unwrap();
    d.extend_from_slice(b"x");
    fs::write(&p, d).unwrap();
    let again = core.run_preflight_scan().unwrap();
    assert_eq!(again.needs_computed, 1, "{again:?}");
    assert!(again.archive_scripts_read >= 1);
    // With a plugin that loads «Unloaded.bsa», SexLab is warned too.
    write(&f.mods.join(r"Packed Off\Unloaded.esp"), tes4(false, false, &["Skyrim.esm"]));
    let pt = fs::read_to_string(f.profile.join("plugins.txt")).unwrap();
    fs::write(f.profile.join("plugins.txt"), format!("{pt}*Unloaded.esp\r\n")).unwrap();
    let lo = fs::read_to_string(f.profile.join("loadorder.txt")).unwrap();
    fs::write(f.profile.join("loadorder.txt"), format!("{lo}Unloaded.esp\r\n")).unwrap();
    core.set_active_profile("Default").unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    let s = core.run_preflight_scan().unwrap();
    assert_eq!(s.archive_needs_dropped, 0, "{s:?}");
    let r = core.preflight_report().unwrap();
    let w = r.issues.iter().find(|i| i.id == crate::preflight::ids::REQUIREMENTS_SCRIPTS).unwrap();
    assert!(w.title.contains("SexLab"), "{}", w.title);
    drop(core);
    cleanup(&f);
}

// ------------------------------------------------------------------ the owner's build

const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";

/// A new need of a mod: (framework id, name, status, optional, its archive is loaded).
type NewNeed = (String, String, doryx_insight::ReqStatus, bool, bool);

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// SHA-256 of every file below `dir` (relative path → hash), to prove nothing was written.
fn hash_tree(dir: &Path) -> std::collections::BTreeMap<String, String> {
    use sha2::{Digest, Sha256};
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(p);
            } else if let Ok(data) = fs::read(&p) {
                let rel = p.strip_prefix(dir).unwrap().display().to_string();
                out.insert(rel, format!("{:x}", Sha256::digest(&data)));
            }
        }
    }
    out
}

/// Names, sizes and times below `dir` (big folders: no content read).
fn stamp_tree(dir: &Path) -> std::collections::BTreeMap<String, (u64, u64)> {
    use std::os::windows::fs::MetadataExt as _;
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(p);
            } else {
                out.insert(p.strip_prefix(dir).unwrap().display().to_string(), (m.len(), m.last_write_time()));
            }
        }
    }
    out
}

fn real_core(tag: &str) -> (Arc<Core>, PathBuf) {
    let base = scratch(tag);
    let (sink, _log) = recorder();
    let core = Core::new(
        CoreOptions {
            paths: RuntimePaths { data_dir: base.join("dxmod-data"), usvfs_dir: PathBuf::new(), helper_exe: PathBuf::new() },
            user_dirs: None,
        },
        sink,
    );
    core.mark_ready();
    (core, base)
}

/// Read-only on the owner's build (`--ignored --nocapture`): the archive list (note §1.3: 499 /
/// 487 / 4 / 2 / 6), every directory's hashes and folder records, the biggest tree, a search,
/// checks of three archives (note §12), timings; the profile folder hashes before and after.
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_archive_list_and_checks() {
    let inst = Path::new(INSTANCE);
    let (core, base) = real_core("real-archives");
    let t = Instant::now();
    let summary = core.open_instance(INSTANCE).unwrap();
    let profile_dir = inst.join("profiles").join(&summary.active_profile);
    let profile_before = hash_tree(&profile_dir);
    let dxmod_before = stamp_tree(&inst.join("dxmod"));
    let mods_before: Vec<String> = fs::read_dir(inst.join("mods")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(core.wait_background(Duration::from_secs(900)));
    assert!(core.wait_archives(Duration::from_secs(900)));
    println!("open + index + vdata + list: {:.0} ms (profile {})", ms(t), summary.active_profile);
    let l = core.list_archives().unwrap();
    let count = |s: ArchiveState| l.archives.iter().filter(|r| r.state == s).count();
    println!(
        "rows {} | loaded {} | not loaded {} | shadowed {} | disabled {} | other {} | missing in INI {:?}",
        l.archives.len(),
        count(ArchiveState::Loaded),
        count(ArchiveState::NotLoaded),
        count(ArchiveState::Shadowed),
        count(ArchiveState::DisabledMod),
        count(ArchiveState::OtherGame),
        l.missing_in_ini
    );
    for r in l.archives.iter().filter(|r| r.state != ArchiveState::Loaded) {
        println!("  {:?} {} ({}) — {:?} {:?}", r.state, r.name, r.origin, r.problem, r.shadowed_by);
    }
    println!("archive list log line: see dxmod.log; timings below are fresh rebuilds");
    // A list rebuild on a warm cache (the vdata worker's step, timed through the log helper).
    let st = core.archives_state().unwrap();
    let job = crate::archives::ArchivesJob {
        session: st.session,
        index_generation: st.index_generation,
        profile: st.profile.clone(),
        index: st.tree.index.clone(),
        origin_mod: st.tree.origin_mod.clone(),
        disabled: core
            .with_session(|s| {
                Ok(s.profile
                    .mods
                    .iter()
                    .filter(|m| !m.enabled && m.kind == doryx_core::ModKind::Regular && !m.is_separator)
                    .filter_map(|m| m.path.clone().map(|p| (m.name.clone(), p, None)))
                    .collect())
            })
            .unwrap(),
        plugins: core.with_session(|s| Ok(s.plugins.plugins.iter().map(|p| (p.name.clone(), p.active)).collect())).unwrap(),
        ini_names: Vec::new(),
    };
    for i in 0..3 {
        let t = Instant::now();
        core.archives_rebuild(&job, &st.tree);
        println!("warm list rebuild #{i}: {:.1} ms", ms(t));
    }
    let shared: u32 = l.archives.iter().map(|r| r.shared_entries).sum();
    let files: u64 = l.archives.iter().map(|r| u64::from(r.files)).sum();
    println!(
        "entries {files}, shared {shared} in {} archives, embedded names {}, with scripts {}",
        l.archives.iter().filter(|r| r.shared_entries > 0).count(),
        l.archives.iter().filter(|r| r.embed_names).count(),
        l.archives.iter().filter(|r| r.scripts > 0).count()
    );
    // Every directory's hashes and folder records (what the check verifies first).
    let t = Instant::now();
    let (mut bad_files, mut bad_folders, mut bad_blocks, mut unsorted, mut non_ascii) = (0u64, 0u64, 0u64, 0u64, 0u64);
    for item in &st.items {
        let Ok((dir, h)) = BsaDirectory::read_with_hashes(&item.path) else { continue };
        bad_files += h.files.iter().filter(|(s, c)| s != c).count() as u64;
        bad_folders += h.folders.iter().filter(|(s, c)| s != c).count() as u64;
        bad_blocks += h.folder_blocks.iter().filter(|(s, c)| s != c).count() as u64;
        unsorted += u64::from(h.folders.windows(2).any(|w| w[1].0 < w[0].0));
        non_ascii += u64::from(h.non_ascii);
        let _ = dir;
    }
    println!(
        "hash pass over {} archives: {:.0} ms; file hash mismatches {bad_files}, folder {bad_folders}, folder records off {bad_blocks}, unsorted folder lists {unsorted}, non-ASCII names {non_ascii}",
        st.items.len(),
        ms(t)
    );
    // The biggest tree, a page, a search.
    if let Some(v) = l.archives.iter().find(|r| r.name == "Skyrim - Voices_en0.bsa") {
        let t = Instant::now();
        let p = core.list_archive(&v.id, "", &ArchivePageOptions { offset: 0, limit: 500, ..Default::default() }).unwrap();
        println!("Voices_en0 first page: {:.1} ms ({} entries, {} at root)", ms(t), v.files, p.total);
        let t = Instant::now();
        let _ = core.list_archive(&v.id, "", &ArchivePageOptions { offset: 0, limit: 500, ..Default::default() }).unwrap();
        println!("Voices_en0 first page again: {:.1} ms", ms(t));
    }
    for q in ["dragonborn", "*.pex", r"textures\sky"] {
        let t = Instant::now();
        let r = core.search_archives(q, &ArchiveSearchOptions { archive_id: None, limit: 1000 }).unwrap();
        println!("search {q:?}: {:.0} ms, total {}, capped {}", ms(t), r.total, r.capped);
    }
    // Checks (note §12).
    for name in ["Skyrim - Animations.bsa", "Midnight Sun - Textures.bsa", "Falskaar.bsa"] {
        let Some(r) = l.archives.iter().find(|r| r.name == name && r.state != ArchiveState::Shadowed) else {
            println!("{name}: not in the list");
            continue;
        };
        let t = Instant::now();
        let c = core.check_archive(&r.id).unwrap();
        let c = &c[0];
        println!(
            "check {name}: {:.0} ms, ok {}, entries {}, unpacked {} MiB, checksums {}, errors {}, warnings {}, problems {:?}",
            ms(t),
            c.summary.ok,
            c.entries,
            c.unpacked_bytes >> 20,
            c.checksums,
            c.summary.errors,
            c.summary.warnings,
            c.problems.iter().map(|p| (p.kind, p.severity, p.text.clone())).take(5).collect::<Vec<_>>()
        );
        assert!(c.summary.ok, "{name}");
    }
    drop(core);
    assert_eq!(hash_tree(&profile_dir), profile_before, "the profile folder is unchanged");
    let mods_after: Vec<String> = fs::read_dir(inst.join("mods")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(mods_after, mods_before);
    let dxmod_after = stamp_tree(&inst.join("dxmod"));
    let changed: Vec<&String> = dxmod_after.iter().filter(|(k, v)| dxmod_before.get(*k) != Some(v)).map(|(k, _)| k).collect();
    let gone: Vec<&String> = dxmod_before.keys().filter(|k| !dxmod_after.contains_key(*k)).collect();
    println!("dxmod folder: {} changed/new, {} gone: {changed:?} {gone:?}", changed.len(), gone.len());
    assert!(changed.is_empty() && gone.is_empty(), "nothing written into the build's dxmod folder");
    println!("profile folder: {} files, hashes identical", profile_before.len());
    let _ = fs::remove_dir_all(&base);
}

/// Read-only on the owner's build: the requirement extension (note §1.5: 57 mods / 78 new needs /
/// 1 missing, SexLab) — needs from loose files only against loose + scripts inside the mods' root
/// archives, against the live build, with and without the «archive not loaded» filter; the time
/// to read every archived script; a cold and a warm preflight scan. Nothing is written.
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_requirements_from_archives() {
    use doryx_insight::files::{ModFiles, list_mod_files, read_mod_file};
    use rayon::prelude::*;
    let inst = Path::new(INSTANCE);
    let (core, base) = real_core("real-arch-reqs");
    let summary = core.open_instance(INSTANCE).unwrap();
    let profile_dir = inst.join("profiles").join(&summary.active_profile);
    let profile_before = hash_tree(&profile_dir);
    assert!(core.wait_background(Duration::from_secs(900)));
    assert!(core.wait_archives(Duration::from_secs(900)));
    let (build, mods) = core
        .with_session(|s| {
            Ok((
                doryx_insight::BuildView::from_profile(&s.instance, &s.profile, &s.plugins, s.index.clone(), s.game_version.as_deref()),
                s.profile
                    .mods
                    .iter()
                    .filter(|m| m.enabled && m.kind == doryx_core::ModKind::Regular && !m.is_separator)
                    .filter_map(|m| m.path.clone().map(|p| (m.name.clone(), p)))
                    .collect::<Vec<_>>(),
            ))
        })
        .unwrap();
    let st = core.archives_state().unwrap();
    let loaded: std::collections::HashSet<String> = st
        .rows
        .iter()
        .zip(&st.items)
        .filter(|(r, _)| r.state == ArchiveState::Loaded)
        .map(|(_, i)| doryx_core::text::fold_case(&i.path.to_string_lossy()).into_owned())
        .collect();
    let t = Instant::now();
    let per_mod: Vec<(String, usize, usize, Vec<NewNeed>)> = mods
        .par_iter()
        .filter_map(|(name, dir)| {
            let list = list_mod_files(dir);
            if !list.iter().any(|(p, _)| !p.contains('/') && p.to_ascii_lowercase().ends_with(".bsa")) {
                return None;
            }
            let read = |rel: &str| read_mod_file(dir, rel);
            let old = doryx_insight::requirements_declared(&list, &read, &build, Some(name), &[]);
            let mf = ModFiles::open(dir, list);
            let scripts = mf.archived_count();
            let new = doryx_insight::requirements_in(&mf, &read, &build, Some(name), &[]);
            let fresh: Vec<NewNeed> = new
                .iter()
                .filter(|r| !r.id.starts_with("master:") && !old.iter().any(|o| o.id == r.id))
                .map(|r| {
                    let in_loaded = r.archives.is_empty()
                        || r.archives.iter().any(|a| loaded.contains(&doryx_core::text::fold_case(&dir.join(a).to_string_lossy()).into_owned()));
                    (r.id.clone(), r.name.clone(), r.status, r.severity == doryx_insight::Severity::Optional, in_loaded)
                })
                .collect();
            Some((name.clone(), mf.archive_names().len(), scripts, fresh))
        })
        .collect();
    let read_ms = ms(t);
    let archives: usize = per_mod.iter().map(|m| m.1).sum();
    let scripts: usize = per_mod.iter().map(|m| m.2).sum();
    let with_scripts = per_mod.iter().filter(|m| m.2 > 0).count();
    let needs: Vec<(&String, &NewNeed)> =
        per_mod.iter().flat_map(|m| m.3.iter().map(move |n| (&m.0, n))).collect();
    let mods_new = per_mod.iter().filter(|m| !m.3.is_empty()).count();
    println!(
        "enabled mods with root BSAs: {} ({archives} archives); mods with archived scripts {with_scripts}, scripts {scripts}; read + parse {read_ms:.0} ms",
        per_mod.len()
    );
    println!("NEW needs: {} in {mods_new} mods", needs.len());
    let mut by_fw: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for (_, n) in &needs {
        *by_fw.entry(n.1.as_str()).or_default() += 1;
    }
    println!("  by framework: {by_fw:?}");
    for (m, n) in needs.iter().filter(|(_, n)| n.2 != doryx_insight::ReqStatus::Ok) {
        println!("  not ok: {m}: {} {:?} optional={} loaded-archive={}", n.1, n.2, n.3, n.4);
    }
    let dropped = needs.iter().filter(|(_, n)| !n.4).count();
    println!("  needs only from archives the profile does not load: {dropped}");
    // What reading archived scripts adds to a cold scan (empty scan cache): two cold scans with
    // loose needs only (fresh cores; the first warms the OS cache), then the real one.
    for round in 0..2 {
        let (c2, b2) = real_core(&format!("real-arch-reqs-loose{round}"));
        c2.open_instance(INSTANCE).unwrap();
        assert!(c2.wait_background(Duration::from_secs(900)));
        crate::preflight::scan::LOOSE_ONLY_NEEDS.store(true, std::sync::atomic::Ordering::SeqCst);
        let t = Instant::now();
        let s = c2.run_preflight_scan();
        crate::preflight::scan::LOOSE_ONLY_NEEDS.store(false, std::sync::atomic::Ordering::SeqCst);
        let s = s.unwrap();
        println!("COLD scan #{round}, loose needs only: {:.1} s | walk {} ms, total {} ms", ms(t) / 1000.0, s.walk_ms, s.total_ms);
        drop(c2);
        let _ = fs::remove_dir_all(&b2);
    }
    // The preflight: cold (empty cache in the scratch data dir), then warm.
    let t = Instant::now();
    let cold = core.run_preflight_scan().unwrap();
    println!(
        "COLD scan {:.1} s: archive scripts read {}, needs dropped {}, needs computed {}, archive plan {} ms | {}",
        ms(t) / 1000.0,
        cold.archive_scripts_read,
        cold.archive_needs_dropped,
        cold.needs_computed,
        cold.archive_plan_ms,
        serde_json::to_string(&cold).unwrap()
    );
    let t = Instant::now();
    let warm = core.run_preflight_scan().unwrap();
    println!(
        "WARM scan {:.1} s: archive scripts read {}, needs computed {}, archive plan {} ms | {}",
        ms(t) / 1000.0,
        warm.archive_scripts_read,
        warm.needs_computed,
        warm.archive_plan_ms,
        serde_json::to_string(&warm).unwrap()
    );
    assert_eq!(warm.archive_scripts_read, 0);
    let r = core.preflight_report().unwrap();
    for id in [crate::preflight::ids::REQUIREMENTS_SCRIPTS, crate::preflight::ids::REQUIREMENTS_MISSING] {
        if let Some(i) = r.issues.iter().find(|i| i.id == id) {
            println!("{id}: {} — {:?}", i.title, i.items.iter().map(|x| (&x.label, &x.mod_name)).collect::<Vec<_>>());
        }
    }
    drop(core);
    assert_eq!(hash_tree(&profile_dir), profile_before, "the profile folder is unchanged");
    println!("profile folder: {} files, hashes identical", profile_before.len());
    let _ = fs::remove_dir_all(&base);
}

/// Read-only on the owner's build (the archives are read; the files go to a scratch folder on
/// the same disk as the build, removed afterwards): the extraction speed of note §1.4 / §6
/// (`BSHeartland.bsa`, 30 036 small files; `BSHeartland - Textures.bsa`, 4,3 GiB of textures)
/// with DXMod's extractor (one handle per worker, offset order, `create_new`).
#[test]
#[ignore = "reads the live TrueAE instance and writes ~5 GiB into a scratch folder; run explicitly"]
fn real_build_extraction_speed() {
    use doryx_insight::bsa::extract::{ExtractRequest, extract, unpacked_total};
    let threads = std::thread::available_parallelism().map_or(4, |x| x.get()).clamp(4, 8);
    for name in ["BSHeartland.bsa", "BSHeartland - Textures.bsa"] {
        let a = Path::new(INSTANCE).join(r"mods\Beyond Skyrim - Bruma").join(name);
        if !a.is_file() {
            println!("{name}: not found");
            continue;
        }
        let dir = BsaDirectory::read(&a).unwrap();
        let all: Vec<u32> = (0..dir.entries.len() as u32).collect();
        let t = Instant::now();
        let total = unpacked_total(&a, &dir, &all).unwrap();
        println!("{name}: {} entries, plan (unpacked sizes) {:.0} ms, {} MiB unpacked", all.len(), ms(t), total >> 20);
        // The build's drive; another drive too when DXMOD_EXTRACT_BENCH_DIR names a folder there.
        let mut outs = vec![scratch("real-extract")];
        if let Some(d) = std::env::var_os("DXMOD_EXTRACT_BENCH_DIR") {
            outs.push(PathBuf::from(d).join("dxmod-extract-bench"));
        }
        for out in outs {
            let _ = fs::remove_dir_all(&out);
            fs::create_dir_all(&out).unwrap();
            let t = Instant::now();
            let r = extract(&ExtractRequest {
                archive: &a,
                dir: &dir,
                entries: &all,
                dest: &out,
                threads,
                cancel: &std::sync::atomic::AtomicBool::new(false),
                progress: &|_, _| {},
            });
            let s = t.elapsed().as_secs_f64();
            println!(
                "{name} -> {}: {threads} threads, {} files, {} MiB in {s:.2} s = {:.0} MiB/s, {:.0} files/s; skipped {}, long paths {}, fatal {:?}",
                &out.display().to_string()[..3],
                r.files,
                r.bytes >> 20,
                (r.bytes >> 20) as f64 / s,
                r.files as f64 / s,
                r.skipped_total,
                r.long_paths,
                r.fatal
            );
            assert_eq!(r.bytes, total);
            let t = Instant::now();
            let _ = fs::remove_dir_all(&out);
            println!("  removed in {:.1} s", t.elapsed().as_secs_f64());
        }
    }
}
