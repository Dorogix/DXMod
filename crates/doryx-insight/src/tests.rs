//! Requirements against a synthetic build, classification samples and automatic sections
//! in a temporary MO2 instance (read back with doryx-core's own MO2 parser).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use doryx_core::vfs::{Origin, OriginKind};
use doryx_core::walk::WalkOptions;
use doryx_core::{ConflictIndex, Instance, ModKind, PluginList};

use crate::buildview::{BuildView, ModLoc};
use crate::pex::build::pex;
use crate::plugin::tes4;
use crate::types::{Confidence, NexusMeta, ReqStatus, Requirement, Severity};
use crate::{
    AutoSectionsSettings, classify, ensure_section, match_section, place_in_section, requirements,
    sections_of,
};

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "doryx-insight-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Temp(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    fn write(&self, rel: &str, data: impl AsRef<[u8]>) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn skse_dll(address_library: bool) -> Vec<u8> {
    let mut d = b"MZ\x90\0 fake SKSEPlugin_Load\0SKSEPlugin_Version\0".to_vec();
    if address_library {
        d.extend_from_slice(&utf16("Data/SKSE/Plugins/versionlib-{}.bin"));
    }
    d
}

/// Game Data + enabled mods (ascending) + disabled mods, as a `BuildView`.
fn build(t: &Temp, with_index: bool) -> BuildView {
    t.write("game/SkyrimSE.exe", "exe");
    t.write("game/Data/Skyrim.esm", tes4(&[]));
    t.write("mods/SKSE/Root/skse64_loader.exe", "loader");
    t.write(
        "mods/AddressLib/SKSE/Plugins/versionlib-1-6-1170-0.bin",
        "db",
    );
    t.write(
        "mods/PapyrusUtil/SKSE/Plugins/PapyrusUtil.dll",
        skse_dll(true),
    );
    t.write("mods/MasterMod/Master.esm", tes4(&["Skyrim.esm"]));
    t.write(
        "mods/OAR/SKSE/Plugins/OpenAnimationReplacer.dll",
        skse_dll(true),
    );
    t.write(
        "mods/JContainers/SKSE/Plugins/JContainers64.dll",
        skse_dll(true),
    );
    t.write("mods/OffMaster/Off.esm", tes4(&[]));
    t.write("overwrite/.keep", "");
    let enabled = ["SKSE", "AddressLib", "PapyrusUtil", "MasterMod", "OAR"];
    let disabled = ["JContainers", "OffMaster"];
    let loc = |n: &str| ModLoc {
        name: n.into(),
        path: t.path().join("mods").join(n),
    };
    let index = with_index.then(|| {
        let mut origins = vec![Origin {
            name: "Data".into(),
            kind: OriginKind::GameData,
            path: t.path().join("game/Data"),
            mod_priority: None,
        }];
        for (i, n) in enabled.iter().enumerate() {
            origins.push(Origin {
                name: (*n).into(),
                kind: OriginKind::Mod,
                path: t.path().join("mods").join(n),
                mod_priority: Some(i as u32),
            });
        }
        origins.push(Origin {
            name: "Overwrite".into(),
            kind: OriginKind::Overwrite,
            path: t.path().join("overwrite"),
            mod_priority: None,
        });
        Arc::new(ConflictIndex::build(origins, &WalkOptions::default()))
    });
    let mut plugins = HashMap::new();
    plugins.insert("skyrim.esm".to_owned(), (true, None));
    plugins.insert(
        "master.esm".to_owned(),
        (true, Some("MasterMod".to_owned())),
    );
    plugins.insert(
        "unchecked.esp".to_owned(),
        (false, Some("Unchecked Mod".to_owned())),
    );
    BuildView {
        known: true,
        game_dir: Some(t.path().join("game")),
        game_data: Some(t.path().join("game/Data")),
        overwrite: Some(t.path().join("overwrite")),
        game_version: Some("1.6.1170.0".into()),
        index,
        enabled: enabled.iter().map(|n| loc(n)).collect(),
        disabled: disabled.iter().map(|n| loc(n)).collect(),
        plugins,
        executables: vec![("Pandora".into(), "pandora behaviour engine+.exe".into())],
    }
}

/// The mod under test: in memory.
fn sample_mod() -> HashMap<String, Vec<u8>> {
    let mut m: HashMap<String, Vec<u8>> = HashMap::new();
    m.insert(
        "MyMod.esp".into(),
        tes4(&[
            "Skyrim.esm",
            "Master.esm",
            "Off.esm",
            "Unchecked.esp",
            "Gone.esm",
            "MyMod.esm",
        ]),
    );
    m.insert("MyMod.esm".into(), tes4(&["Skyrim.esm", "Gone.esm"]));
    m.insert(r"SKSE\Plugins\MyPlugin.dll".into(), skse_dll(true));
    m.insert("SKSE/Plugins/msdia140.dll".into(), b"MZ helper".to_vec());
    m.insert(
        "scripts/MyMCM.pex".into(),
        pex(
            "MyMCM",
            "SKI_ConfigBase",
            &[("Store", "JMap")],
            &[("MCM", "MyMCM")],
            &[],
            &[("StorageUtil", "SetIntValue"), ("StringUtil", "GetLength")],
            &["UIExtensions"],
        ),
    );
    m.insert("MyArmor_DISTR.ini".into(), b"Spell = 0x800|NONE".to_vec());
    m.insert(
        "meshes/actors/character/animations/OpenAnimationReplacer/MyAnim/config.json".into(),
        b"{}".to_vec(),
    );
    m.insert(
        "meshes/actors/character/animations/DynamicAnimationReplacer/_CustomConditions/100/_conditions.txt".into(),
        b"IsFemale()".to_vec(),
    );
    m.insert(
        "Nemesis_Engine/mod/mymod/info.ini".into(),
        b"name=x".to_vec(),
    );
    m.insert(
        "CalienteTools/BodySlide/SliderSets/My.osp".into(),
        b"<SliderSetInfo/>".to_vec(),
    );
    m.insert(
        "meshes/armor/my/hair.xml".into(),
        b"<?xml?><system><per-vertex-shape name=\"x\"/></system>".to_vec(),
    );
    m.insert("MCM/Config/MyMod/config.json".into(), b"{}".to_vec());
    m.insert(
        "interface/translations/mymod_english.txt".into(),
        b"$X\tY".to_vec(),
    );
    m
}

fn run(files: &HashMap<String, Vec<u8>>, b: &BuildView) -> Vec<Requirement> {
    let list: Vec<(String, u64)> = files
        .iter()
        .map(|(k, v)| (k.clone(), v.len() as u64))
        .collect();
    let read = |rel: &str| files.get(rel).cloned();
    requirements(&list, &read, b)
}

fn by_id<'a>(reqs: &'a [Requirement], id: &str) -> &'a Requirement {
    reqs.iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no {id} in {reqs:#?}"))
}

#[test]
fn every_requirement_kind_with_and_without_index() {
    for with_index in [true, false] {
        let t = Temp::new("reqs");
        let b = build(&t, with_index);
        let reqs = run(&sample_mod(), &b);
        let st = |id: &str| {
            let r = by_id(&reqs, id);
            (r.status, r.provider.clone())
        };
        assert_eq!(
            st("skse"),
            (ReqStatus::Ok, Some("SKSE".into())),
            "{with_index}"
        );
        assert!(by_id(&reqs, "skse").reason.contains("MyPlugin.dll"));
        assert!(
            !by_id(&reqs, "skse").reason.contains("msdia140"),
            "helper DLLs are not SKSE plugins"
        );
        assert!(by_id(&reqs, "skse").reason.contains("StringUtil"));
        assert_eq!(
            st("address-library"),
            (ReqStatus::Ok, Some("AddressLib".into()))
        );
        assert_eq!(
            st("papyrusutil"),
            (ReqStatus::Ok, Some("PapyrusUtil".into()))
        );
        assert_eq!(
            st("jcontainers"),
            (ReqStatus::Disabled, Some("JContainers".into()))
        );
        assert_eq!(st("skyui").0, ReqStatus::Missing);
        assert_eq!(
            by_id(&reqs, "skyui").url.as_deref(),
            Some("https://www.nexusmods.com/skyrimspecialedition/mods/12604")
        );
        assert!(by_id(&reqs, "skyui").reason.contains("SKI_ConfigBase"));
        assert_eq!(st("mcm-helper").0, ReqStatus::Missing, "MCM/Config files");
        assert!(
            by_id(&reqs, "mcm-helper").reason.contains("MCM/Config"),
            "not the property named MCM"
        );
        assert!(
            reqs.iter().all(|r| r.id != "uiextensions"),
            "string literals are not types"
        );
        assert_eq!(st("spid").0, ReqStatus::Missing);
        assert_eq!(st("oar"), (ReqStatus::Ok, Some("OAR".into())));
        assert_eq!(st("dar-or-oar"), (ReqStatus::Ok, Some("OAR".into())));
        assert_eq!(
            st("behavior-engine"),
            (ReqStatus::Ok, None),
            "Pandora is a configured executable"
        );
        assert_eq!(st("bodyslide").0, ReqStatus::Missing);
        assert_eq!(by_id(&reqs, "bodyslide").severity, Severity::Optional);
        assert_eq!(st("smp").0, ReqStatus::Missing);
        assert_eq!(
            st("master:Master.esm"),
            (ReqStatus::Ok, Some("MasterMod".into()))
        );
        assert_eq!(
            st("master:Off.esm"),
            (ReqStatus::Disabled, Some("OffMaster".into()))
        );
        assert_eq!(
            st("master:Unchecked.esp"),
            (ReqStatus::Disabled, Some("Unchecked Mod".into()))
        );
        assert_eq!(st("master:Gone.esm").0, ReqStatus::Missing);
        assert!(by_id(&reqs, "master:Gone.esm").reason.contains("MyMod.esp"));
        assert!(by_id(&reqs, "master:Gone.esm").reason.contains("MyMod.esm"));
        assert!(
            reqs.iter()
                .all(|r| r.id != "master:Skyrim.esm" && r.id != "master:MyMod.esm")
        );
        // Frameworks come first, in table order; masters last.
        assert_eq!(reqs[0].id, "skse");
        assert!(reqs.last().unwrap().id.starts_with("master:"));
        let json = serde_json::to_value(by_id(&reqs, "jcontainers")).unwrap();
        assert_eq!(json["status"], "disabled");
        assert_eq!(json["severity"], "required");
    }
}

#[test]
fn what_the_mod_ships_is_not_required() {
    let t = Temp::new("self");
    let b = build(&t, true);
    let mut m: HashMap<String, Vec<u8>> = HashMap::new();
    m.insert("SKSE/Plugins/PapyrusUtil.dll".into(), skse_dll(true));
    m.insert(
        "scripts/StorageUtil.pex".into(),
        pex("StorageUtil", "", &[], &[], &[], &[("MiscUtil", "x")], &[]),
    );
    m.insert("Root/skse64_loader.exe".into(), b"MZ".to_vec());
    m.insert(
        "SKSE/Plugins/versionlib-1-6-1170-0.bin".into(),
        b"db".to_vec(),
    );
    let reqs = run(&m, &b);
    assert!(reqs.is_empty(), "{reqs:#?}");
    // Address Library for another game version only.
    let t2 = Temp::new("addr");
    let mut b2 = build(&t2, true);
    b2.game_version = Some("1.6.640.0".into());
    let mut m2: HashMap<String, Vec<u8>> = HashMap::new();
    m2.insert("SKSE/Plugins/x.dll".into(), skse_dll(true));
    let reqs = run(&m2, &b2);
    let a = by_id(&reqs, "address-library");
    assert_eq!(a.status, ReqStatus::Unknown);
    assert!(
        a.reason.contains("versionlib-1-6-640-0.bin"),
        "{}",
        a.reason
    );
    // No build: unknown.
    let reqs = run(&m2, &BuildView::unknown());
    assert!(reqs.iter().all(|r| r.status == ReqStatus::Unknown));
}

/// A variable name never makes a framework need: `sSliderFormats` (Immersive World Encounters'
/// `jaxonzmcmhelper.pex` on the owner's build) is not SexLab's `ssl*` — neither in a script
/// `pex::parse` reads (types only) nor in one whose body is cut, where only the string table is
/// left and only EXACT script names count (`JFormMap` still means JContainers there).
#[test]
fn string_table_names_never_match_prefixes() {
    let b = BuildView::unknown();
    let vars = [("sSliderFormats", "String")];
    let full = pex("JaxonzMCMHelper", "Quest", &vars, &[], &[], &[("JFormMap", "setInt")], &[]);
    let mut cut = full.clone();
    cut.truncate(cut.len() - 3);
    match crate::pex::parse(&cut) {
        Err(crate::pex::PexError::Body { strings }) => assert!(strings.iter().any(|s| s == "sSliderFormats")),
        other => panic!("the fallback path is not taken: {other:?}"),
    }
    for (what, data) in [("parsed", full), ("string table", cut)] {
        let mut m: HashMap<String, Vec<u8>> = HashMap::new();
        m.insert("scripts/JaxonzMCMHelper.pex".into(), data);
        let reqs = run(&m, &b);
        assert!(reqs.iter().all(|r| r.id != "sexlab"), "{what}: {reqs:#?}");
        let jc = reqs.iter().find(|r| r.id == "jcontainers");
        assert!(jc.is_some_and(|r| r.reason.contains("JFormMap")), "{what}: {reqs:#?}");
    }
}

/// Scripts inside the mod's root `.bsa` count (`requirements_in`): a need only they bring
/// names its archives; a loose script of the same path wins; a framework the archive ships
/// itself is not required; DLLs, distributor INIs and other files inside an archive do not
/// count; the old entry point still sees loose files only.
#[test]
fn scripts_inside_root_archives() {
    use crate::bsa::{TestEntry, write_test_bsa};
    use crate::files::{ModFiles, list_mod_files, read_mod_file};
    use crate::requirements_in;
    let t = Temp::new("bsa-reqs");
    let b = build(&t, true);
    let m = t.path().join("mods").join("Packed");
    let mcm = pex("MyMCM", "SKI_ConfigBase", &[], &[], &[], &[], &[]);
    let ui = pex("MyUI", "", &[], &[], &[], &[("UIExtensions", "OpenMenu")], &[]);
    let fnis_user = pex("MyAnims", "", &[], &[], &[], &[("FNIS", "VersionCompare")], &[]);
    let fnis = pex("FNIS", "", &[], &[], &[], &[], &[]);
    let loose_ui = pex("MyUI", "", &[], &[], &[], &[], &[]);
    std::fs::create_dir_all(m.join("scripts")).unwrap();
    std::fs::write(
        m.join("Packed.bsa"),
        write_test_bsa(
            105,
            &[
                TestEntry { folder: "scripts", name: "MyMCM.pex", data: &mcm, compressed: true },
                TestEntry { folder: "scripts", name: "MyUI.pex", data: &ui, compressed: true },
                TestEntry { folder: "scripts", name: "MyAnims.pex", data: &fnis_user, compressed: false },
                TestEntry { folder: "scripts", name: "FNIS.pex", data: &fnis, compressed: true },
                TestEntry { folder: r"skse\plugins", name: "Packed.dll", data: &skse_dll(true), compressed: false },
                TestEntry { folder: "", name: "Packed_DISTR.ini", data: b"Spell = 0x800|NONE", compressed: false },
            ],
            true,
            false,
        ),
    )
    .unwrap();
    // A loose copy of MyUI.pex without the UIExtensions call: it wins over the archived one.
    std::fs::write(m.join(r"scripts\MyUI.pex"), &loose_ui).unwrap();
    std::fs::write(m.join("Packed.esp"), tes4(&["Skyrim.esm"])).unwrap();
    let list = list_mod_files(&m);
    let read = |rel: &str| read_mod_file(&m, rel);
    // Before: loose files only.
    let old = crate::requirements_declared(&list, &read, &b, Some("Packed"), &[]);
    assert!(old.iter().all(|r| r.id != "skyui"), "{old:#?}");
    // Now: the archive's scripts.
    let mf = ModFiles::open(&m, list.clone());
    assert_eq!(mf.archive_names(), ["Packed.bsa"]);
    assert_eq!(mf.archived_count(), 3, "MyMCM, MyAnims, FNIS (MyUI is loose)");
    let reqs = requirements_in(&mf, &read, &b, Some("Packed"), &[]);
    let sky = by_id(&reqs, "skyui");
    assert_eq!(sky.status, ReqStatus::Missing);
    assert_eq!(sky.archives, ["Packed.bsa"]);
    assert!(sky.reason.contains("scripts/MyMCM.pex в Packed.bsa"), "{}", sky.reason);
    assert!(sky.reason.starts_with("скрипты используют"), "the preflight's scripts-only rule");
    assert!(reqs.iter().all(|r| r.id != "uiextensions"), "the loose MyUI.pex wins: {reqs:#?}");
    assert!(reqs.iter().all(|r| r.id != "fnis"), "FNIS.pex ships in the same archive");
    assert!(reqs.iter().all(|r| r.id != "spid"), "a distributor INI inside an archive is never read by SPID");
    assert!(reqs.iter().all(|r| !r.reason.contains("Packed.dll")), "SKSE loads no DLL from an archive");
    assert!(mf.archive_reads() >= 3);
    // The contract shape is unchanged.
    let json = serde_json::to_value(sky).unwrap();
    assert!(json.get("archives").is_none());
    // A loose script bringing the same need: not archive-only any more.
    std::fs::write(m.join(r"scripts\Other.pex"), pex("Other", "SKI_QuestBase", &[], &[], &[], &[], &[])).unwrap();
    let mf = ModFiles::open(&m, list_mod_files(&m));
    let reqs = requirements_in(&mf, &read, &b, Some("Packed"), &[]);
    assert!(by_id(&reqs, "skyui").archives.is_empty());
    // A broken archive is left out without failing.
    std::fs::write(m.join("Broken.bsa"), b"BSA\0 nope").unwrap();
    let mf = ModFiles::open(&m, list_mod_files(&m));
    assert_eq!(mf.archive_names(), ["Packed.bsa"]);
}

fn files(paths: &[&str]) -> Vec<(String, u64)> {
    paths.iter().map(|p| (p.to_string(), 100)).collect()
}

fn cls(paths: &[&str], name: &str, nexus: Option<i64>) -> crate::Category {
    let f = files(paths);
    let meta = nexus.map(|c| NexusMeta {
        category: Some(c),
        mod_id: None,
    });
    classify(&f, &|_| None, meta, name)
}

#[test]
fn classification_samples() {
    let anim: Vec<String> = (0..12)
        .map(|i| format!("meshes/actors/character/animations/OpenAnimationReplacer/Walk/{i}.hkx"))
        .collect();
    let anim_refs: Vec<&str> = anim.iter().map(String::as_str).collect();
    let c = cls(&anim_refs, "Some Walk", None);
    assert_eq!(
        (c.id, c.confidence),
        ("animations", Confidence::High),
        "{}",
        c.reason
    );

    let c = cls(
        &[
            "textures/clutter/a.dds",
            "textures/clutter/b.dds",
            "textures/clutter/c_n.dds",
        ],
        "Clutter Retexture",
        None,
    );
    assert_eq!(c.id, "textures");
    let c = cls(
        &["meshes/clutter/a.nif", "meshes/clutter/b.nif"],
        "Better Bowls",
        None,
    );
    assert_eq!(c.id, "models");
    let c = cls(
        &[
            "Armor.esp",
            "meshes/armor/x/cuirass.nif",
            "textures/armor/x/cuirass.dds",
            "textures/armor/x/cuirass_n.dds",
        ],
        "X Armor",
        None,
    );
    assert_eq!((c.id, c.confidence), ("armor-weapons", Confidence::High));
    let c = cls(
        &["interface/inventorymenu.swf", "interface/skyui/config.txt"],
        "Better Menus",
        None,
    );
    assert_eq!(c.id, "ui");
    let c = cls(&["Foo - Bar Patch.esp"], "Foo - Bar Patch", None);
    assert_eq!(c.id, "patches");
    let c = cls(&["SKSE/Plugins/BugFix.dll"], "Some Bug Fixes", None);
    assert_eq!(c.id, "fixes");
    let c = cls(&["meshes/x.nif"], "Pandora_Output", None);
    assert_eq!((c.id, c.confidence), ("generator-output", Confidence::High));
    let c = cls(&["DynDOLOD.esp", "meshes/lod/x.nif"], "LODs 2026", None);
    assert_eq!(c.id, "generator-output", "file signature");
    let c = cls(
        &["SKSE/Plugins/PapyrusUtil.dll", "scripts/StorageUtil.pex"],
        "PapyrusUtil AE",
        None,
    );
    assert_eq!(c.id, "frameworks");
    let c = cls(
        &[
            "strings/foo_russian.strings",
            "strings/foo_russian.dlstrings",
            "interface/translations/foo_russian.txt",
        ],
        "Foo RU перевод",
        None,
    );
    assert_eq!(c.id, "translations");
    let c = cls(&["Bandits.esp", "Bandits.bsa"], "Bandits Hideout", Some(35));
    assert_eq!(c.id, "quests");
    let c = cls(
        &[
            "textures/landscape/grass/a.dds",
            "meshes/landscape/grass/a.nif",
        ],
        "Lush Grass",
        None,
    );
    assert_eq!(c.id, "landscape-environment");
    let c = cls(
        &["sound/fx/a.wav", "sound/fx/b.wav", "music/x.xwm"],
        "Immersive Sounds",
        None,
    );
    assert_eq!(c.id, "audio");
    let c = cls(
        &[
            "Root/enbseries.ini",
            "Root/enblocal.ini",
            "Root/enbseries/effect.txt",
        ],
        "Rudy ENB",
        None,
    );
    assert_eq!(c.id, "presets-enb");
    let c = cls(
        &[
            "meshes/actors/character/character assets/femalebody_1.nif",
            "textures/actors/character/female/femalebody_1.dds",
        ],
        "3BA",
        None,
    );
    assert_eq!(c.id, "body-physics");
    let c = cls(&["readme.txt"], "Thing", None);
    assert_eq!((c.id, c.confidence), ("other", Confidence::Low));
}

/// A temporary MO2 instance: game, mods (ascending: A, Sep, B, C, Pandora_Output), profile.
fn instance(t: &Temp) -> Instance {
    let game = t.path().join("Stock Game");
    t.write(
        "ModOrganizer.ini",
        format!(
            "[General]\r\ngameName=Skyrim Special Edition\r\nselected_profile=@ByteArray(Default)\r\ngamePath=@ByteArray({})\r\n",
            game.display().to_string().replace('\\', "\\\\")
        ),
    );
    t.write("Stock Game/SkyrimSE.exe", "exe");
    t.write("Stock Game/Data/Skyrim.esm", tes4(&[]));
    t.write("mods/A/a.txt", "a");
    t.write("mods/Gameplay_separator/meta.ini", "[General]\r\n");
    t.write("mods/B/textures/b.dds", "b");
    t.write("mods/C/textures/c.dds", "c");
    t.write(
        "mods/Pandora_Output/meshes/actors/character/behaviors/0_master.hkx",
        "out",
    );
    t.write(
        "profiles/Default/modlist.txt",
        "# This file was automatically generated by Mod Organizer.\r\n+Pandora_Output\r\n+C\r\n+B\r\n-Gameplay_separator\r\n+A\r\n",
    );
    Instance::open(t.path()).unwrap()
}

#[test]
fn ensure_section_writes_an_mo2_separator() {
    let t = Temp::new("sections");
    let inst = instance(&t);
    let prof = inst.load_profile(None).unwrap();
    let index = ConflictIndex::for_profile(&inst, &prof);
    let plugins = PluginList::load(&inst, &prof, Some(&index));
    let ctx = doryx_sort::mods::ModsContext {
        instance: &inst,
        profile: &prof,
        conflicts: &index,
        plugins: Some(&plugins),
        locked: &[],
        rules: &[],
    };
    let block = doryx_sort::mods::shared::output_block_start(&ctx);
    assert_eq!(block, Some(4), "Pandora_Output is the bottom block");

    let settings = AutoSectionsSettings::default();
    let cat = crate::Category {
        id: "animations",
        title: "Анимации",
        confidence: Confidence::High,
        reason: "тест".into(),
    };
    let target = match_section(&cat, &sections_of(&prof.mods), &settings).unwrap();
    assert_eq!(
        (target.section.as_str(), target.exists),
        ("Анимации", false)
    );

    let mut mods = prof.mods.clone();
    let made = ensure_section(&inst.paths.mods, &mut mods, &target.section, block).unwrap();
    assert!(made.created);
    assert_eq!(
        (made.folder.as_str(), made.index),
        ("Анимации_separator", 4)
    );
    // Idempotent: the second call finds it.
    let again = ensure_section(&inst.paths.mods, &mut mods, "анимации", block).unwrap();
    assert!(!again.created);
    assert_eq!(again.index, 4);
    // The new mod (here: A) goes to the end of the new section, above the outputs.
    let block_now = Some(5);
    let at = place_in_section(&mut mods, "A", made.index, block_now).unwrap();
    assert_eq!(at, 4);
    inst.write_modlist(&prof.name, &mods).unwrap();

    let meta = std::fs::read_to_string(inst.paths.mods.join("Анимации_separator").join("meta.ini"))
        .unwrap();
    assert_eq!(meta, crate::sections::SEPARATOR_META_INI);
    let modlist = std::fs::read_to_string(prof.dir.join("modlist.txt")).unwrap();
    assert!(modlist.contains("\r\n-Анимации_separator\r\n"), "{modlist}");

    // MO2's parser in doryx-core reads it back as a separator, in place.
    let back = inst.load_profile(None).unwrap();
    let names: Vec<(&str, ModKind, bool)> = back
        .mods
        .iter()
        .map(|m| (m.name.as_str(), m.kind, m.enabled))
        .collect();
    assert_eq!(
        names,
        [
            ("Gameplay_separator", ModKind::Separator, false),
            ("B", ModKind::Regular, true),
            ("C", ModKind::Regular, true),
            ("Анимации_separator", ModKind::Separator, false),
            ("A", ModKind::Regular, true),
            ("Pandora_Output", ModKind::Regular, true),
        ]
    );
    assert!(
        !back.modlist_report.needs_rewrite,
        "{:?}",
        back.modlist_report
    );
    assert_eq!(back.mods[3].display_name, "Анимации");
    assert_eq!(back.mods[3].meta.as_ref().unwrap().mod_id, None);
    let target = match_section(&cat, &sections_of(&back.mods), &settings).unwrap();
    assert_eq!((target.section.as_str(), target.exists), ("Анимации", true));
    assert_eq!(crate::section_end(&back.mods, 3, Some(5)), 5);
    assert_eq!(crate::section_end(&back.mods, 0, Some(5)), 3);
}

/// `plan_section` writes nothing; the folder appears only with `create_section_folder`, and
/// `remove_section_folder` takes away only a folder that still holds just MO2's new meta.ini.
#[test]
fn separator_folder_only_when_asked_and_removed_when_unused() {
    let t = Temp::new("sections-plan");
    let inst = instance(&t);
    let prof = inst.load_profile(None).unwrap();
    let mods_dir = inst.paths.mods.clone();
    let mut mods = prof.mods.clone();
    let made = crate::plan_section(&mods_dir, &mut mods, "Анимации", None).unwrap();
    assert!(made.created);
    assert_eq!(made.folder, "Анимации_separator");
    assert_eq!(mods[made.index].name, "Анимации_separator");
    let dir = mods_dir.join("Анимации_separator");
    assert!(!dir.exists(), "planning writes nothing");
    // An existing separator is found as is, nothing inserted.
    let mut again = prof.mods.clone();
    let found = crate::plan_section(&mods_dir, &mut again, "gameplay", None).unwrap();
    assert!(!found.created);
    assert_eq!(again.len(), prof.mods.len());

    assert!(crate::create_section_folder(&mods_dir, &made.folder).unwrap(), "made now");
    assert_eq!(
        std::fs::read_to_string(dir.join("meta.ini")).unwrap(),
        crate::sections::SEPARATOR_META_INI
    );
    assert!(!crate::create_section_folder(&mods_dir, &made.folder).unwrap(), "already there");
    assert!(crate::remove_section_folder(&mods_dir, &made.folder));
    assert!(!dir.exists());

    // A folder somebody put something into, or whose meta.ini changed, stays.
    crate::create_section_folder(&mods_dir, &made.folder).unwrap();
    std::fs::write(dir.join("notes.txt"), "mine").unwrap();
    assert!(!crate::remove_section_folder(&mods_dir, &made.folder));
    assert!(dir.join("meta.ini").is_file());
    std::fs::remove_file(dir.join("notes.txt")).unwrap();
    std::fs::write(dir.join("meta.ini"), "[General]\r\ncomments=red\r\n").unwrap();
    assert!(!crate::remove_section_folder(&mods_dir, &made.folder));
    assert!(dir.join("meta.ini").is_file());
    // An existing folder reused by plan_section keeps its own meta.ini.
    let mut reuse = prof.mods.clone();
    let made = crate::plan_section(&mods_dir, &mut reuse, "Анимации", None).unwrap();
    assert!(made.created, "not in the list yet");
    let meta = reuse[made.index].meta.as_ref().unwrap();
    assert_eq!(meta.comments.as_deref(), Some("red"));
}

/// README lines of a real WIP archive (Estrus Chaurus Reforged 0.1.1, BaboDialogue OStim
/// Edition 0.1.0): on a build that has SKSE64, Address Library, RaceMenu, SkyUI and XPMSE every
/// one of them is matched `ok`; a line DXMod cannot place is `unknown`, never `missing`.
const ESTRUS_README: &str = "Estrus Chaurus Reforged  (W.I.P.)\n=================================\n\n\
REQUIREMENTS\n------------\n\
- Skyrim Special Edition / Anniversary Edition\n\
- SKSE64 and Address Library\n\
- OStim Standalone\n\
- Estrus - OStim Edition 0.2.2 or newer (the tentacle, machine and creature\n  scenes and the birth pose)\n\
- RaceMenu (for the body changes)\n\
- An XPMSE-style skeleton (belly, breast and butt bones)\n\
- SkyUI (for the MCM)\n\
- SKSE + Address Library\n\
- BakaFactory animations converted for OStim\n\n\
INSTALL\n-------\n1. Install this archive with your mod manager.\n";

fn readme_build(t: &Temp, skeleton: bool) -> BuildView {
    t.write("game/SkyrimSE.exe", "exe");
    t.write("game/Data/Skyrim.esm", tes4(&[]));
    t.write("mods/BASE - SKSE64/Root/skse64_loader.exe", "loader");
    t.write("mods/BASE - Address Library/SKSE/Plugins/versionlib-1-6-1170-0.bin", "db");
    t.write("mods/BASE - RaceMenu/RaceMenu.esp", tes4(&[]));
    t.write("mods/BASE - RaceMenu/SKSE/Plugins/skee64.dll", skse_dll(true));
    t.write("mods/BASE - SkyUI/SkyUI_SE.esp", tes4(&[]));
    let mut enabled = vec!["BASE - SKSE64", "BASE - Address Library", "BASE - RaceMenu", "BASE - SkyUI"];
    if skeleton {
        t.write("mods/BASE - XP32 Maximum Skeleton/XPMSE.esp", tes4(&[]));
        enabled.push("BASE - XP32 Maximum Skeleton");
    }
    let plugins: HashMap<String, (bool, Option<String>)> = [("skyrim.esm", None), ("racemenu.esp", Some("BASE - RaceMenu")), ("skyui_se.esp", Some("BASE - SkyUI"))]
        .into_iter()
        .chain(skeleton.then_some(("xpmse.esp", Some("BASE - XP32 Maximum Skeleton"))))
        .map(|(p, m)| (p.to_owned(), (true, m.map(str::to_owned))))
        .collect();
    BuildView {
        known: true,
        game_dir: Some(t.path().join("game")),
        game_data: Some(t.path().join("game/Data")),
        overwrite: Some(t.path().join("overwrite")),
        game_version: Some("1.6.1170.0".into()),
        index: None,
        enabled: enabled.iter().map(|n| ModLoc { name: (*n).into(), path: t.path().join("mods").join(n) }).collect(),
        disabled: Vec::new(),
        plugins,
        executables: Vec::new(),
    }
}

#[test]
fn readme_items_of_installed_mods_are_ok_and_unplaced_ones_unknown() {
    let known = vec![crate::names::KnownMod {
        names: vec!["XP32 Maximum Skeleton Special Extended - XPMSSE".into(), "XPMSSE".into(), "XPMSE".into()],
        files: vec!["XPMSE.esp".into()],
        nexus_id: Some(1988),
    }];
    for skeleton in [true, false] {
        let t = Temp::new("readme-estrus");
        let build = readme_build(&t, skeleton);
        let refs: Vec<crate::names::ModRef> = build.enabled.iter().map(|m| crate::names::ModRef { name: m.name.clone(), enabled: true, ..Default::default() }).collect();
        let m = crate::names::Matcher::new(&refs, &build, crate::data::frameworks()).with_known(&known);
        let mut d = crate::readme::from_text("README.txt", crate::readme::DocKind::Readme, crate::readme::DocFormat::Txt, ESTRUS_README);
        d.match_items(&m);
        let got: Vec<(String, ReqStatus, Option<String>)> = d
            .of(crate::readme::Category::Requirements)
            .flat_map(|s| s.items.iter())
            .map(|i| (crate::names::item_core(&i.text), i.matched.status, i.matched.mod_name.clone()))
            .collect();
        let status = |name: &str| got.iter().find(|(n, _, _)| n == name).unwrap_or_else(|| panic!("{name} not in {got:#?}")).1;
        // «SKSE64 and Address Library» became two items; «SKSE + Address Library» repeats them.
        for name in ["SKSE64", "Address Library", "OStim Standalone", "RaceMenu", "SkyUI", "SKSE"] {
            let want = if name == "OStim Standalone" { ReqStatus::Missing } else { ReqStatus::Ok };
            assert_eq!(status(name), want, "{name} (skeleton {skeleton}): {got:#?}");
        }
        assert_eq!(got.iter().filter(|(n, _, _)| n == "Address Library").count(), 1, "{got:#?}");
        let skeleton_line = status("An XPMSE-style skeleton");
        assert_eq!(skeleton_line, if skeleton { ReqStatus::Ok } else { ReqStatus::Unknown }, "{got:#?}");
        for name in ["Estrus", "BakaFactory animations converted for OStim"] {
            assert_eq!(status(name), ReqStatus::Unknown, "{name}: {got:#?}");
        }
        assert!(!got.iter().any(|(n, s, _)| *s == ReqStatus::Missing && n != "OStim Standalone"), "{got:#?}");
    }
}
