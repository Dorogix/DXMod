//! Requirements and automatic sections wired to the core (`insight.rs`) on the synthetic
//! instance: `getModRequirements`, the settings round trip, the install hooks.

use super::*;

use doryx_insight::{NexusMeta, ReqStatus};

fn req<'a>(reqs: &'a [crate::insight::Requirement], id: &str) -> &'a crate::insight::Requirement {
    reqs.iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no {id} in {reqs:#?}"))
}

#[test]
fn requirements_of_listed_mods() {
    let f = fake_instance("insight-reqs");
    let (core, _log) = open(&f);
    let patch = core
        .get_mod_requirements(id_of(&core, "Patch Mod"))
        .unwrap();
    let base = req(&patch, "master:BaseMod.esm");
    assert_eq!(
        (base.status, base.provider.as_deref()),
        (ReqStatus::Ok, Some("Base Mod"))
    );
    assert!(
        patch.iter().all(|r| r.id != "master:Skyrim.esm"),
        "base game masters are not listed"
    );
    let broken = core
        .get_mod_requirements(id_of(&core, "Broken Mod"))
        .unwrap();
    assert_eq!(
        req(&broken, "master:Missing.esm").status,
        ReqStatus::Missing
    );
    let sep = core
        .get_mod_requirements(id_of(&core, "Gameplay_separator"))
        .unwrap();
    assert!(sep.is_empty());
    // JSON shape of the contract.
    let json = serde_json::to_value(&patch).unwrap();
    assert_eq!(json[0]["status"], "ok");
    assert_eq!(json[0]["severity"], "required");
    assert!(json[0].get("provider").is_some() && json[0].get("url").is_some());
}

/// SkyUI's scripts are inside `SkyUI_SE.bsa`, which the requirements check does not read yet:
/// the starter pack's `requires` (SKSE64) stands in for them; a mod outside the pack gets
/// nothing from it; `meta.ini` decides the Nexus id.
#[test]
fn starter_pack_mods_get_the_pack_requirements() {
    let f = fake_instance("insight-pack-reqs");
    write(
        &f.mods.join(r"SkyUI\meta.ini"),
        "[General]\r\ngameName=SkyrimSE\r\nmodid=12604\r\nversion=5.2\r\n",
    );
    write(&f.mods.join(r"SkyUI\SkyUI_SE.esp"), tes4(false, false, &["Skyrim.esm"]));
    write(&f.mods.join(r"SkyUI\SkyUI_SE.bsa"), "BSA\0 packed scripts");
    // MCM Helper (pack: SKSE64, Address Library, SkyUI) without loose scripts.
    write(
        &f.mods.join(r"MCM Helper\meta.ini"),
        "[General]\r\ngameName=SkyrimSE\r\nmodid=53000\r\nversion=1.5.0\r\n",
    );
    write(&f.mods.join(r"MCM Helper\readme.txt"), "x");
    let list = fs::read_to_string(f.profile.join("modlist.txt"))
        .unwrap()
        .replace("+Tools Mod\r\n", "+SkyUI\r\n+MCM Helper\r\n+Tools Mod\r\n");
    write(&f.profile.join("modlist.txt"), list);
    let (core, _log) = open(&f);
    let skyui = core.get_mod_requirements(id_of(&core, "SkyUI")).unwrap();
    let skse = req(&skyui, "skse");
    assert!(
        skse.reason.contains("стартовый набор DXMod") && skse.reason.contains("SkyUI"),
        "{}",
        skse.reason
    );
    // The fake build has SKSE64 (Root\skse64_loader.exe in the «SKSE64» mod).
    assert_eq!(skse.status, ReqStatus::Ok, "{skse:?}");
    // MCM Helper: SKSE64, Address Library and SkyUI from the pack (SkyUI is in the build).
    let mcm = core.get_mod_requirements(id_of(&core, "MCM Helper")).unwrap();
    for id in ["skse", "address-library", "skyui"] {
        assert!(req(&mcm, id).reason.contains("стартовый набор DXMod"), "{id}");
    }
    assert_eq!(req(&mcm, "skyui").status, ReqStatus::Ok);
    // A mod outside the pack: nothing declared.
    let base = core.get_mod_requirements(id_of(&core, "Base Mod")).unwrap();
    assert!(base.iter().all(|r| !r.reason.contains("стартовый набор")), "{base:#?}");
    // The install analysis of a pack mod's archive says it too (its Nexus id from the .meta).
    let (reqs, _) = core
        .analyze_insight(
            &[("SkyUI_SE.esp".into(), 10), ("SkyUI_SE.bsa".into(), 10)],
            &|_| None,
            "SkyUI new",
            Some(NexusMeta {
                category: None,
                mod_id: Some(12604),
            }),
        )
        .unwrap();
    assert!(reqs.iter().any(|r| r.id == "skse"), "{reqs:#?}");
    drop(core);
    cleanup(&f);
}

#[test]
fn auto_section_settings_round_trip() {
    let f = fake_instance("insight-settings");
    let (core, _log) = open(&f);
    let s = core.get_auto_sections().unwrap();
    assert!(s.enabled && s.create_missing);
    assert!(
        s.map
            .iter()
            .any(|e| e.category == "animations" && e.title == "Анимации" && e.section.is_none())
    );
    assert!(s.map.iter().all(|e| e.category != "generator-output"));
    let mut changed = s.clone();
    changed.create_missing = false;
    changed
        .map
        .iter_mut()
        .find(|e| e.category == "animations")
        .unwrap()
        .section = Some("Gameplay".into());
    core.set_auto_sections(changed.clone()).unwrap();
    assert_eq!(core.get_auto_sections().unwrap(), changed);
    // Stored per instance in DXMod's settings, nothing in the instance.
    let json = fs::read_to_string(f.base.join("dxmod-data").join("settings.json")).unwrap();
    assert!(
        json.contains("\"autoSections\"") && json.contains("\"createMissing\": false"),
        "{json}"
    );
    let (again, _log) = restart(&f);
    assert_eq!(again.get_auto_sections().unwrap(), changed);
}

#[test]
fn install_hooks_analyze_and_prepare_section() {
    let f = fake_instance("insight-install");
    let (core, _log) = open(&f);

    // Analysis of files about to be installed (in memory, as an archive gives them).
    let mut files: Vec<(String, u64)> = (0..6)
        .map(|i| {
            (
                format!("meshes/actors/character/animations/OpenAnimationReplacer/Walk/w{i}.hkx"),
                10,
            )
        })
        .collect();
    files.push(("WalkAnims.esp".into(), 100));
    let plugin = tes4(false, false, &["Skyrim.esm", "BaseMod.esm", "Nowhere.esm"]);
    let read = |rel: &str| (rel == "WalkAnims.esp").then(|| plugin.clone());
    let (reqs, target) = core
        .analyze_insight(&files, &read, "Walk Anims", None)
        .unwrap();
    assert_eq!(req(&reqs, "master:BaseMod.esm").status, ReqStatus::Ok);
    assert_eq!(req(&reqs, "master:Nowhere.esm").status, ReqStatus::Missing);
    assert_eq!(req(&reqs, "oar").status, ReqStatus::Missing);
    let target = target.unwrap();
    assert_eq!(
        (
            target.category.as_str(),
            target.section.as_str(),
            target.exists
        ),
        ("animations", "Анимации", false)
    );

    // After the files are in place: the section is created and the mod's slot returned.
    for (rel, _) in &files {
        write(&f.mods.join("Walk Anims").join(rel), "x");
    }
    let before = modlist(&f);
    let placed = core
        .prepare_section(
            "Walk Anims",
            &f.mods.join("Walk Anims"),
            None,
            Some(NexusMeta {
                category: Some(51),
                mod_id: None,
            }),
        )
        .unwrap();
    assert_eq!(placed.section.as_deref(), Some("Анимации"));
    assert!(placed.created);
    let list = modlist(&f);
    assert_ne!(list, before);
    assert!(list.contains("\r\n-Анимации_separator\r\n"), "{list}");
    assert!(f.mods.join("Анимации_separator").join("meta.ini").is_file());
    let rows = core.list_mods().unwrap();
    let sep = rows
        .iter()
        .find(|r| r.name == "Анимации_separator")
        .expect("separator listed");
    assert!(sep.is_separator && !sep.enabled);
    // The new section is the last one (no outputs here): the mod goes to the very end.
    assert_eq!(placed.target, Some(rows.len()));
    // A second install of the same kind reuses it.
    write(
        &f.mods
            .join("Run Anims")
            .join("meshes/actors/character/animations/OpenAnimationReplacer/Run/r.hkx"),
        "x",
    );
    let again = core
        .prepare_section("Run Anims", &f.mods.join("Run Anims"), None, None)
        .unwrap();
    assert_eq!(
        (again.section.as_deref(), again.created),
        (Some("Анимации"), false)
    );
    // "" = no section; a mod already in the list keeps its place.
    assert_eq!(
        core.prepare_section("X", &f.mods.join("X"), Some(""), None)
            .unwrap(),
        Default::default()
    );
    assert_eq!(
        core.prepare_section(
            "Tools Mod",
            &f.mods.join("Tools Mod"),
            Some("Gameplay"),
            None
        )
        .unwrap(),
        Default::default()
    );

    // Moving an existing mod (above every section) to the end of a named section.
    let (section, created) = core.apply_section("SKSE64", Some("Gameplay")).unwrap();
    assert_eq!((section.as_deref(), created), (Some("Gameplay"), false));
    let names: Vec<String> = core
        .list_mods()
        .unwrap()
        .into_iter()
        .map(|r| r.name)
        .collect();
    let pos = |n: &str| names.iter().position(|x| x == n).unwrap();
    assert!(pos("Gameplay_separator") < pos("Tools Mod"), "{names:?}");
    assert_eq!(pos("SKSE64"), pos("Tools Mod") + 1, "{names:?}");
    assert_eq!(pos("Анимации_separator"), pos("SKSE64") + 1, "{names:?}");
    assert!(
        modlist(&f).contains("+SKSE64\r\n+Tools Mod\r\n"),
        "{}",
        modlist(&f)
    );
}

/// A new separator is created only after MO2 is checked and the profile backed up, and only
/// right before the list that names it is written: with MO2 running nothing is created, and a
/// list that cannot be written takes the new folder away again (no orphan separator).
#[test]
fn separator_folder_only_with_a_written_list() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = fake_instance("insight-orphan");
    let (core, _log) = open(&f);
    let sep = f.mods.join("Новый раздел_separator");
    let before = modlist(&f);

    // 1. MO2 runs on the instance: refused, no folder.
    {
        let _g = lock(&PROCESS_TESTS);
        let mo2 = f.inst.join("ModOrganizer.exe");
        fs::copy(probe_exe(), &mo2).unwrap();
        let mut child = std::process::Command::new(&mo2)
            .args(["--sleep", "20000"])
            .current_dir(&f.base)
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let moved = core.apply_section("SKSE64", Some("Новый раздел"));
        write(&f.mods.join(r"Fresh Mod\textures\x.dds"), "x");
        let prepared = core.prepare_section("Fresh Mod", &f.mods.join("Fresh Mod"), Some("Новый раздел"), None);
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_file(&mo2);
        let e = moved.unwrap_err();
        assert!(e.0.contains("Mod Organizer 2 запущен"), "{e}");
        let e = prepared.unwrap_err();
        assert!(e.0.contains("Mod Organizer 2 запущен"), "{e}");
        assert!(!sep.exists(), "no separator folder while MO2 runs");
        assert_eq!(modlist(&f), before);
        assert!(backup_dirs(&f).is_empty(), "MO2 is checked before the backup");
    }

    // 2. modlist.txt cannot be replaced (held open without sharing): the folder made for the
    //    new separator is removed again.
    {
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(f.profile.join("modlist.txt"))
            .unwrap();
        let e = core.apply_section("SKSE64", Some("Новый раздел")).unwrap_err();
        drop(held);
        assert!(!e.0.is_empty());
        assert!(!sep.exists(), "orphan separator folder left: {e}");
        assert_eq!(modlist(&f), before);
        assert!(core.list_mods().unwrap().iter().all(|m| m.name != "Новый раздел_separator"));
    }

    // 3. Writable again: folder and list line together.
    let (section, created) = core.apply_section("SKSE64", Some("Новый раздел")).unwrap();
    assert_eq!((section.as_deref(), created), (Some("Новый раздел"), true));
    assert!(sep.join("meta.ini").is_file());
    assert!(modlist(&f).contains("\r\n+SKSE64\r\n-Новый раздел_separator\r\n"), "{}", modlist(&f));
    drop(core);
    cleanup(&f);
}
