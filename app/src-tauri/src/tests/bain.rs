//! MO2 parity part 3 stage 2: BAIN archives on a synthetic instance — the analysis (packages in
//! name order with Cyrillic names, the default «00», ignored and unsure folders, `package.txt`),
//! the install of the chosen packages only (merged in name order, a later package wins, Root
//! files of a package, top-level files and other packages left out), the refusals (no package, a
//! name the archive does not have), the recorded choice (`dxmod\bain-choices.json`: ticked again
//! for an update, kept through `renameMod`, forgotten by a plain install), `planModUpdate` with and
//! without the packages and the try-on refusal.

use std::io::Write as _;

use serde_json::json;

use super::*;
use crate::install::{InstallModeArg, InstallRequest, bain};
use crate::tryon::model::TryOnSource;

fn downloads(f: &Fake) -> PathBuf {
    f.inst.join("downloads")
}

fn zip_of(path: &Path, files: &[(&str, &[u8])]) {
    let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in files {
        w.start_file(*name, opts).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap();
}

/// «Ruined Towers»: four packages (one with a Cyrillic name, one with a file for the game
/// folder), an unsure folder, ignored folders and the package description.
fn towers(f: &Fake, file: &str) -> PathBuf {
    let a = downloads(f).join(file);
    let core_esp = tes4(false, false, &["Skyrim.esm"]);
    let lux_esp = tes4(false, false, &["Skyrim.esm", "RuinedTowers.esp"]);
    zip_of(
        &a,
        &[
            ("00 Core/RuinedTowers.esp", &core_esp),
            ("00 Core/meshes/tower.nif", b"core nif"),
            ("00 Core/textures/tower.dds", b"core dds"),
            ("10 Фонари/meshes/tower.nif", b"lantern nif"),
            ("10 Фонари/textures/lamp.dds", b"lamp"),
            ("20 Patch - Lux/RuinedTowers - Lux Patch.esp", &lux_esp),
            ("20 Patch - Lux/meshes/tower.nif", b"lux nif"),
            ("30 Engine/SKSE/Plugins/engine.dll", b"dll"),
            ("30 Engine/d3dx9_42.dll", b"preloader"),
            ("Optional Bits/notes.txt", b"notes"),
            ("Docs/readme.txt", b"readme"),
            ("screenshots/1.png", b"png"),
            ("package.txt", "Руины башен 1.4\r\n00 Core — обязательно.\r\n".as_bytes()),
        ],
    );
    a
}

fn req(archive: &Path, name: &str, mode: InstallModeArg, packages: Option<&[&str]>) -> InstallRequest {
    InstallRequest {
        archive: archive.display().to_string(),
        name: name.into(),
        mode,
        fomod_session: None,
        enable: true,
        section: Some(String::new()),
        version: None,
        card: Some(false),
        bain_packages: packages.map(|p| p.iter().map(|s| s.to_string()).collect()),
    }
}

/// (name, checked, previous) of every package of an analysis.
fn ticks(v: &Value) -> Vec<(String, bool, bool)> {
    v["bain"]["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["name"].as_str().unwrap().to_string(), p["checked"].as_bool().unwrap(), p["previous"].as_bool().unwrap()))
        .collect()
}

fn t(name: &str, checked: bool, previous: bool) -> (String, bool, bool) {
    (name.to_string(), checked, previous)
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap()
}

fn record(f: &Fake, name: &str) -> Option<bain::BainRecord> {
    bain::load(&f.inst.join("dxmod")).get(name).cloned()
}

#[test]
fn bain_archives_are_analysed_installed_and_remembered() {
    let f = fake_instance("bain-install");
    fs::create_dir_all(downloads(&f)).unwrap();
    let a = towers(&f, "Ruined Towers-1-1-4.zip");
    let (core, _log) = open(&f);

    // The analysis.
    let v = serde_json::to_value(core.analyze_archive(&a.display().to_string()).unwrap()).unwrap();
    assert_eq!(v["layout"], "bain");
    assert!(v["dataRoot"].is_null());
    assert_eq!(
        ticks(&v),
        [t("00 Core", true, false), t("10 Фонари", false, false), t("20 Patch - Lux", false, false), t("30 Engine", false, false)]
    );
    let p = &v["bain"]["packages"];
    assert_eq!((p[0]["files"].as_u64(), p[0]["sizeBytes"].as_u64()), (Some(3), Some(16 + tes4(false, false, &["Skyrim.esm"]).len() as u64)));
    assert_eq!(p[0]["plugins"], json!(["RuinedTowers.esp"]));
    assert_eq!(p[2]["plugins"], json!(["RuinedTowers - Lux Patch.esp"]));
    assert_eq!(v["bain"]["ignored"], json!(["Docs", "screenshots"]));
    assert_eq!(v["bain"]["unsure"], json!(["Optional Bits"]));
    assert_eq!(v["bain"]["readme"], "Руины башен 1.4\n00 Core — обязательно.");
    // Plugins and preview of the default packages, paths inside the mod.
    assert_eq!(v["plugins"], json!(["RuinedTowers.esp"]));
    assert_eq!(v["preview"], json!(["meshes/tower.nif", "RuinedTowers.esp", "textures/tower.dds"]));
    assert_eq!(v["rootFiles"], 0);
    assert!(v["existingMod"].is_null());

    // Refusals: nothing chosen, a name the archive does not have. Nothing is installed.
    for none in [Some(&[][..]), Some(&["  "][..])] {
        let e = core.install_mod(req(&a, "Ruined Towers", InstallModeArg::New, none)).unwrap_err();
        assert_eq!(e.0, bain::NONE_CHOSEN);
    }
    let e = core.install_mod(req(&a, "Ruined Towers", InstallModeArg::New, Some(&["00 Core", "99 Nope"]))).unwrap_err();
    assert!(e.0.contains("нет части «99 Nope»"), "{e}");
    assert!(!f.mods.join("Ruined Towers").exists());
    assert!(record(&f, "Ruined Towers").is_none());

    // The chosen packages (any order and case), merged in name order: the later one wins.
    let r = core
        .install_mod(req(&a, "Ruined Towers", InstallModeArg::New, Some(&["20 patch - lux", "00 Core", "30 Engine"])))
        .unwrap();
    assert_eq!(r.plugins, ["RuinedTowers - Lux Patch.esp", "RuinedTowers.esp"]);
    let dir = f.mods.join("Ruined Towers");
    assert_eq!(read(&dir.join(r"meshes\tower.nif")), "lux nif");
    assert_eq!(read(&dir.join(r"textures\tower.dds")), "core dds");
    assert_eq!(read(&dir.join(r"Root\d3dx9_42.dll")), "preloader");
    assert_eq!(read(&dir.join(r"SKSE\Plugins\engine.dll")), "dll");
    // Top-level files, other packages and the package folders themselves are not in the mod.
    for gone in ["package.txt", "Docs", "screenshots", "Optional Bits", "00 Core", r"textures\lamp.dds", "d3dx9_42.dll"] {
        assert!(!dir.join(gone).exists(), "{gone}");
    }
    let plugins = core.list_plugins().unwrap();
    assert!(plugins.iter().any(|p| p.name == "RuinedTowers.esp" && p.enabled), "{plugins:?}");
    // The choice is recorded (name order, the archive's spelling).
    let rec = record(&f, "ruined towers").unwrap();
    assert_eq!(rec.packages, ["00 Core", "20 Patch - Lux", "30 Engine"]);
    assert_eq!(rec.archive, "Ruined Towers-1-1-4.zip");

    // An update archive of the mod: last time's packages are ticked and marked.
    let upd = towers(&f, "Ruined Towers-1-1-5.zip");
    let v = serde_json::to_value(core.analyze_archive(&upd.display().to_string()).unwrap()).unwrap();
    assert_eq!(v["existingMod"], "Ruined Towers");
    assert_eq!(
        ticks(&v),
        [t("00 Core", true, true), t("10 Фонари", false, false), t("20 Patch - Lux", true, true), t("30 Engine", true, true)]
    );
    assert_eq!(v["plugins"], json!(["RuinedTowers - Lux Patch.esp", "RuinedTowers.esp"]));
    assert_eq!(v["rootFiles"], 1);

    // «Что изменится»: by default last time's packages (nothing changes); with other packages.
    let id = id_of(&core, "Ruined Towers");
    let upd_s = upd.display().to_string();
    let plan = core.plan_mod_update(&upd_s, id, None).unwrap();
    assert_eq!((plan.files.added.count, plan.files.removed.count, plan.files.changed.count), (0, 0, 0), "{plan:?}");
    let other: Vec<String> = vec!["00 core".into(), "10 Фонари".into()];
    let plan = core.plan_mod_update_bain(&upd_s, id, None, Some(&other)).unwrap();
    assert_eq!(plan.files.added.examples, [r"textures/lamp.dds"], "{plan:?}");
    assert_eq!(plan.files.changed.examples, ["meshes/tower.nif"], "{plan:?}");
    assert_eq!(plan.files.removed.count, 3, "{plan:?}");
    let lux = plan.plugins.iter().find(|p| p.name == "RuinedTowers - Lux Patch.esp").unwrap();
    assert_eq!(serde_json::to_value(lux.change).unwrap(), "removed");
    let e = core.plan_mod_update_bain(&upd_s, id, None, Some(&[])).unwrap_err();
    assert_eq!(e.0, bain::NONE_CHOSEN);

    // «Примерочная» does not take a BAIN archive yet.
    let e = core.plan_try_on(&TryOnSource::Archive { archive: upd_s.clone(), fomod_session: None }).unwrap_err();
    assert_eq!(e.0, bain::TRYON);

    // A replace with another choice: the folder and the record follow it.
    core.install_mod(req(&upd, "Ruined Towers", InstallModeArg::Replace, Some(&["10 Фонари"]))).unwrap();
    assert_eq!(read(&dir.join(r"meshes\tower.nif")), "lantern nif");
    assert!(dir.join(r"textures\lamp.dds").is_file() && !dir.join("RuinedTowers.esp").exists());
    assert_eq!(record(&f, "Ruined Towers").unwrap().packages, ["10 Фонари"]);
    assert_eq!(record(&f, "Ruined Towers").unwrap().archive, "Ruined Towers-1-1-5.zip");

    // `renameMod` carries the record.
    core.rename_mod(id, "Башни").unwrap();
    assert!(record(&f, "Ruined Towers").is_none());
    assert_eq!(record(&f, "башни").unwrap().packages, ["10 Фонари"]);

    // A plain archive installed over it: the record is forgotten.
    let plain = downloads(&f).join("Bashni-2.zip");
    zip_of(&plain, &[("meshes/tower.nif", b"plain")]);
    core.install_mod(req(&plain, "Башни", InstallModeArg::Replace, None)).unwrap();
    assert!(record(&f, "Башни").is_none());
    drop(core);
    cleanup(&f);
}

/// «Объединить»: a merge into the mod adds its packages to the recorded ones (the earlier files
/// stay), so the next update ticks them all; a plain archive merged in keeps the record; a merge
/// into a new folder of a removed mod's name records only its own packages.
#[test]
fn a_bain_merge_adds_its_packages_to_the_record() {
    let f = fake_instance("bain-merge");
    fs::create_dir_all(downloads(&f)).unwrap();
    let a = towers(&f, "Ruined Towers-1-1-4.zip");
    let (core, _log) = open(&f);
    let dir = f.mods.join("Ruined Towers");
    core.install_mod(req(&a, "Ruined Towers", InstallModeArg::New, Some(&["00 Core"]))).unwrap();
    core.install_mod(req(&a, "Ruined Towers", InstallModeArg::Merge, Some(&["10 Фонари"]))).unwrap();
    assert!(dir.join("RuinedTowers.esp").is_file() && dir.join(r"textures\lamp.dds").is_file());
    let rec = record(&f, "Ruined Towers").unwrap();
    assert_eq!(rec.packages, ["00 Core", "10 Фонари"]);
    assert_eq!(rec.archive, "Ruined Towers-1-1-4.zip");
    // A package recorded already and one more: each once, in name order.
    core.install_mod(req(&a, "Ruined Towers", InstallModeArg::Merge, Some(&["30 Engine", "00 Core"]))).unwrap();
    assert_eq!(record(&f, "Ruined Towers").unwrap().packages, ["00 Core", "10 Фонари", "30 Engine"]);
    // The next update ticks them all.
    let upd = towers(&f, "Ruined Towers-1-1-5.zip");
    let v = serde_json::to_value(core.analyze_archive(&upd.display().to_string()).unwrap()).unwrap();
    assert_eq!(
        ticks(&v),
        [t("00 Core", true, true), t("10 Фонари", true, true), t("20 Patch - Lux", false, false), t("30 Engine", true, true)]
    );
    // A plain archive merged in keeps the record.
    let plain = downloads(&f).join("Towers Extra-1.zip");
    zip_of(&plain, &[("textures/extra.dds", b"extra")]);
    core.install_mod(req(&plain, "Ruined Towers", InstallModeArg::Merge, None)).unwrap();
    assert!(dir.join(r"textures\extra.dds").is_file());
    assert_eq!(record(&f, "Ruined Towers").unwrap().packages, ["00 Core", "10 Фонари", "30 Engine"]);
    // A merge into a new folder: a removed mod's record of that name is not merged with.
    let dxmod = f.inst.join("dxmod");
    bain::record(&dxmod, "Gone Towers", "old.zip", vec!["20 Patch - Lux".into()]).unwrap();
    core.install_mod(req(&a, "Gone Towers", InstallModeArg::Merge, Some(&["00 Core"]))).unwrap();
    assert_eq!(record(&f, "Gone Towers").unwrap().packages, ["00 Core"]);
    // The record's own union: another spelling of a name is the same package (the earlier spelling
    // stays), any spelling of the folder is the same record.
    bain::record(&dxmod, "Mod B", "b.zip", vec!["10 Extra".into(), "00 Base".into()]).unwrap();
    bain::record_merge(&dxmod, "MOD b", r"D:\dl\b2.zip", vec!["00 BASE".into(), "05 Mid".into()]).unwrap();
    let r = record(&f, "mod b").unwrap();
    assert_eq!((r.packages.as_slice(), r.archive.as_str()), (&["00 Base".to_string(), "05 Mid".into(), "10 Extra".into()][..], "b2.zip"));
    assert_eq!(bain::load(&dxmod).mods.keys().filter(|k| k.eq_ignore_ascii_case("mod b")).count(), 1);
    drop(core);
    cleanup(&f);
}

/// Installs without a choice (the starter pack and «Русификатор» send `bainPackages: null`, a
/// recipe's archive step has no window): the mod's last choice, else «00…»; none — a refusal.
#[test]
fn bain_without_a_choice_takes_the_default() {
    let f = fake_instance("bain-default");
    fs::create_dir_all(downloads(&f)).unwrap();
    let a = towers(&f, "Ruined Towers-1-1-4.zip");
    let variants = downloads(&f).join("Variants-1.zip");
    zip_of(&variants, &[("1K/textures/a.dds", b"1k"), ("2K/textures/a.dds", b"2k")]);
    let (core, _log) = open(&f);
    let dir = f.mods.join("Ruined Towers");

    // `null`: «00 Core» only, recorded.
    let r = core.install_mod(req(&a, "Ruined Towers", InstallModeArg::New, None)).unwrap();
    assert_eq!(r.plugins, ["RuinedTowers.esp"]);
    assert_eq!(read(&dir.join(r"meshes\tower.nif")), "core nif");
    assert!(!dir.join(r"textures\lamp.dds").exists() && !dir.join(r"Root\d3dx9_42.dll").exists());
    assert_eq!(record(&f, "Ruined Towers").unwrap().packages, ["00 Core"]);
    // The installer's choice, then an update with `null`: last time's packages again.
    core.install_mod(req(&a, "Ruined Towers", InstallModeArg::Replace, Some(&["10 Фонари", "20 Patch - Lux"]))).unwrap();
    let upd = towers(&f, "Ruined Towers-1-1-5.zip");
    let r = core.install_mod(req(&upd, "Ruined Towers", InstallModeArg::Replace, None)).unwrap();
    assert_eq!(r.plugins, ["RuinedTowers - Lux Patch.esp"]);
    assert_eq!(read(&dir.join(r"meshes\tower.nif")), "lux nif");
    assert!(dir.join(r"textures\lamp.dds").is_file() && !dir.join("RuinedTowers.esp").exists());
    assert_eq!(record(&f, "Ruined Towers").unwrap().packages, ["10 Фонари", "20 Patch - Lux"]);
    // No «00…» and nothing recorded: refused, nothing installed.
    let e = core.install_mod(req(&variants, "Variants", InstallModeArg::New, None)).unwrap_err();
    assert_eq!(e.0, bain::NO_DEFAULT);
    assert!(!f.mods.join("Variants").exists());
    // «Что изменится» without packages has the same default and the same refusal.
    let id = id_of(&core, "Ruined Towers");
    let plan = core.plan_mod_update(&upd.display().to_string(), id, None).unwrap();
    assert_eq!((plan.files.added.count, plan.files.removed.count, plan.files.changed.count), (0, 0, 0), "{plan:?}");
    let e = core.plan_mod_update(&variants.display().to_string(), id, None).unwrap_err();
    assert_eq!(e.0, bain::NO_DEFAULT);

    // «Рецепты» D2: an archive step installs the default and records it for the folder.
    core.recipe_archive_step_for_test("Ruined Towers-1-1-4.zip", "Башни из рецепта").unwrap();
    let staged = f.mods.join("Башни из рецепта");
    assert!(staged.join("RuinedTowers.esp").is_file() && !staged.join(r"textures\lamp.dds").exists());
    let rec = record(&f, "башни из рецепта").unwrap();
    assert_eq!((rec.packages, rec.archive), (vec!["00 Core".to_string()], "Ruined Towers-1-1-4.zip".to_string()));
    // …the folder's last choice when there is one…
    bain::record(&f.inst.join("dxmod"), "Рецепт 2", "old.zip", vec!["30 Engine".into()]).unwrap();
    core.recipe_archive_step_for_test("Ruined Towers-1-1-4.zip", "Рецепт 2").unwrap();
    let second = f.mods.join("Рецепт 2");
    assert!(second.join(r"Root\d3dx9_42.dll").is_file() && !second.join("RuinedTowers.esp").exists());
    assert_eq!(record(&f, "Рецепт 2").unwrap().packages, ["30 Engine"]);
    // …and the refusal without a default.
    let e = core.recipe_archive_step_for_test("Variants-1.zip", "Варианты").unwrap_err();
    assert_eq!(e, bain::NO_DEFAULT);
    assert!(!f.mods.join("Варианты").exists() && record(&f, "Варианты").is_none());
    drop(core);
    cleanup(&f);
}
