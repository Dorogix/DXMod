//! «Коллекции Nexus» E2 «Поставить из скачанного»: a recipe made from a collection (stage E1's
//! converter, no network) installed by D2 into a fake build whose Downloads hold its archives. The
//! new profile: its own INIs (copies of the open profile's, else My Games) and `saves\`; the
//! mandatory INI tweak applied, the optional one not, an unknown target in `failed`; My Games and
//! the other profiles byte for byte as before; the plugins outside the author's list switched on
//! and placed (the collection's rule), the author's `enabled: false` plugin off, the author's order
//! kept; the collection's rules in the profile's folder, used by «Умная сортировка» of that profile
//! only, and not removable from the window; a FOMOD option found by its position. Then a stop, a
//! half-made profile left by a cut and «Продолжить» (each tweak once), and the undo (the profile
//! goes with its INIs and rules).

use super::*;

use std::collections::BTreeMap;

use serde_json::json;

use super::recipe_install::{opts, settle_timeline};
use super::recipe_run::set_game_version;
use crate::api::{
    PluginSortStyle, RecipeIniTweak, RecipeIniTweakFailure, RecipeInstallAction as Act,
    RecipeInstallCollection, RecipeInstallRunState as RunState, SortScope,
};
use crate::recipes::collection_recipe::{self, Meta};
use crate::recipes::run::STOPPED_NOTE;
use crate::sort::{PROFILE_RULES_FILE, read_rules_for};
use doryx_insight::ini::IniDoc;
use doryx_sort::{ItemKind, Relation};

const NAME: &str = "Северная классика";
const SEPARATOR: &str = "Коллекция «Северная классика»_separator";
const TWEAK: &str = "Северная классика [Skyrim].ini";
const OPTIONAL: &str = "(optional).Тени [SkyrimPrefs].ini";
const ALIEN: &str = "Чужое [Fallout4].ini";

const FOMOD_CONFIG: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<config xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://qconsulting.ca/fo3/ModConfig5.0.xsd">
  <moduleName>Fomod Mod</moduleName>
  <requiredInstallFiles><folder source="Core" destination="" /></requiredInstallFiles>
  <installSteps order="Explicit">
    <installStep name="Тело">
      <optionalFileGroups order="Explicit">
        <group name="Body" type="SelectExactlyOne">
          <plugins order="Explicit">
            <plugin name="CBBE"><description>c</description><files><folder source="CBBE" destination="" /></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
            <plugin name="UNP Special"><description>u</description><files><folder source="UNP" destination="" /></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
          </plugins>
        </group>
      </optionalFileGroups>
    </installStep>
  </installSteps>
</config>"#;

fn esp() -> Vec<u8> {
    tes4(false, false, &["Skyrim.esm"])
}

fn zip_to(path: &Path, files: &[(&str, &[u8])]) {
    use std::io::Write as _;
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for (name, data) in files {
        w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap();
}

/// The collection: two Nexus mods in Downloads (one a FOMOD whose recorded option was renamed by
/// its author since: found by its position), one the build has, a bundled one; plugins in the
/// author's order (one off); one plugin rule naming a plugin the list does not hold, a LOOT
/// group; three INI tweaks.
fn collection_json() -> Value {
    json!({
        "info": {"author": "Iskra", "name": NAME, "domainName": "skyrimspecialedition", "gameVersions": ["1.6.1170.0"]},
        "mods": [
            {"name": "Main Mod", "version": "1.0", "optional": false,
             "source": {"type": "nexus", "modId": 500, "fileId": 5001}},
            {"name": "Fomod Mod", "version": "1.0", "optional": false,
             "source": {"type": "nexus", "modId": 501, "fileId": 5011},
             "choices": {"type": "fomod", "options": [
                 {"name": "тело", "groups": [{"name": "BODY", "choices": [{"name": "UNP", "idx": 1}]}]}
             ]}},
            {"name": "Lux", "version": "1.0", "optional": false,
             "source": {"type": "nexus", "modId": 502, "fileId": 5021}},
            {"name": "Grass LOD", "version": "1", "optional": false,
             "source": {"type": "bundle", "fileExpression": "Bundled - Grass LOD v1"}}
        ],
        "modRules": [],
        "plugins": [{"name": "Skyrim.esm"}, {"name": "Main.esp"}, {"name": "Lux.esp", "enabled": false}, {"name": "FomodMod.esp"}],
        "pluginRules": {
            "plugins": [{"name": "FomodMod.esp", "after": ["Outside.esp", {"name": "Main.esp"}]}, {"name": "Lux.esp", "group": "Lighting"}],
            "groups": [{"name": "Lighting", "after": ["default"]}]
        }
    })
}

/// The recipe of [`collection_json`] (E1's converter), written into `dir`.
fn make_recipe(dir: &Path) -> PathBuf {
    let staging = dir.join("staging");
    write(&staging.join(r"bundled\Bundled - Grass LOD v1\textures\terrain\grass.dds"), "DDS grass");
    write(&staging.join(r"INI Tweaks").join(TWEAK), "[General]\r\nuGridsToLoad=7\r\n[Grass]\r\nbAllowCreateGrass=1\r\n");
    write(&staging.join(r"INI Tweaks").join(OPTIONAL), "[Display]\r\nfShadowDistance=8000\r\n");
    write(&staging.join(r"INI Tweaks").join(ALIEN), "[General]\r\nx=1\r\n");
    let meta = Meta {
        domain: "skyrimspecialedition".into(),
        slug: "tckf0m".into(),
        revision: 12,
        url: "https://www.nexusmods.com/games/skyrimspecialedition/collections/tckf0m".into(),
        adult: false,
        name: NAME.into(),
        author: "Iskra".into(),
        game_versions: vec!["1.6.1170.0".into()],
    };
    let coll = collection_json();
    let conv = collection_recipe::convert(&coll, &meta, &staging, crate::api::CollectionOptional::None, 0).unwrap();
    let target = dir.join(format!("{NAME}.dxrecipe"));
    collection_recipe::write(&conv, &serde_json::to_vec(&coll).unwrap(), &target, &|| false, &|_| {}).unwrap();
    target
}

/// A fake build with the collection's archives in Downloads (by their `.meta`), the mod «Lux» in
/// place, My Games with its own INIs.
fn player(tag: &str) -> (Fake, PathBuf) {
    let f = fake_instance(&format!("coll-e2-{tag}"));
    let dl = f.inst.join("downloads");
    zip_to(&dl.join("main.zip"), &[("Main.esp", &esp()), ("Outside.esp", &esp()), ("textures/main.dds", b"main")]);
    write(&dl.join("main.zip.meta"), "[General]\r\ngameName=skyrimse\r\nmodID=500\r\nfileID=5001\r\nversion=1.0\r\n");
    zip_to(
        &dl.join("fomod.zip"),
        &[
            ("fomod/ModuleConfig.xml", FOMOD_CONFIG.as_bytes()),
            ("Core/FomodMod.esp", &esp()),
            ("CBBE/meshes/body.nif", b"cbbe"),
            ("UNP/meshes/body.nif", b"unp special"),
        ],
    );
    write(&dl.join("fomod.zip.meta"), "[General]\r\ngameName=skyrimse\r\nmodID=501\r\nfileID=5011\r\nversion=1.0\r\n");
    write(
        &f.mods.join(r"Lux\meta.ini"),
        "[General]\r\ngameName=SkyrimSE\r\nmodid=502\r\nversion=1.0\r\n[installedFiles]\r\n1\\modid=502\r\n1\\fileid=5021\r\nsize=1\r\n",
    );
    write(&f.mods.join(r"Lux\Lux.esp"), esp());
    write(&f.mods.join(r"Lux\LuxExtra.esp"), esp());
    write(&f.my_games.join("Skyrim.ini"), "[General]\r\nsLanguage=ENGLISH\r\n");
    write(&f.my_games.join("SkyrimPrefs.ini"), "[Display]\r\nfShadowDistance=3000\r\n");
    let lab = f.base.join("lab");
    let recipe = make_recipe(&lab);
    (f, recipe)
}

fn lines(p: &Path) -> Vec<String> {
    fs::read_to_string(p)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn ini_value(p: &Path, section: &str, key: &str) -> Option<String> {
    IniDoc::parse(&fs::read(p).unwrap()).value(section, key)
}

/// A folder's files: size, time, bytes.
type Tree = BTreeMap<String, (u64, u64, Vec<u8>)>;

/// The build's folders that must stay as they were: My Games, the other profiles.
fn untouched(f: &Fake) -> Vec<Tree> {
    [f.my_games.clone(), f.profile.clone(), f.inst.join(r"profiles\Second")].iter().map(|d| tree(d)).collect()
}

/// The new profile as E2 makes it.
fn check_profile(f: &Fake) {
    let dir = f.inst.join("profiles").join(NAME);
    // Its own INIs: the open profile's own (Skyrim.ini, SkyrimCustom.ini), My Games' for the one it
    // lacks (SkyrimPrefs.ini); the mandatory tweak only in Skyrim.ini, each key once.
    let sky = dir.join("Skyrim.ini");
    assert_eq!(ini_value(&sky, "General", "sLanguage").as_deref(), Some("RUSSIAN"), "the open profile's own");
    assert_eq!(ini_value(&sky, "General", "uGridsToLoad").as_deref(), Some("7"));
    assert_eq!(ini_value(&sky, "Grass", "bAllowCreateGrass").as_deref(), Some("1"));
    let text = fs::read_to_string(&sky).unwrap();
    assert_eq!((text.matches("uGridsToLoad").count(), text.matches("[Grass]").count()), (1, 1), "{text}");
    assert!(text.ends_with("\r\n") && !text.replace("\r\n", "").contains('\n'), "the file's line ends: {text:?}");
    assert_eq!(fs::read(dir.join("SkyrimPrefs.ini")).unwrap(), fs::read(f.my_games.join("SkyrimPrefs.ini")).unwrap(), "the optional tweak not applied");
    assert_eq!(fs::read(dir.join("SkyrimCustom.ini")).unwrap(), fs::read(f.profile.join("SkyrimCustom.ini")).unwrap());
    // Its own saves.
    assert!(dir.join("saves").is_dir());
    assert_eq!(fs::read_dir(dir.join("saves")).unwrap().count(), 0);
    assert_eq!(fs::read_to_string(dir.join("settings.ini")).unwrap(), "[General]\r\nLocalSaves=true\r\nLocalSettings=true\r\n");
    // The mods: the collection's section, its mods in the list order.
    assert_eq!(
        lines(&dir.join("modlist.txt")),
        ["+Grass LOD", "+Lux", "+Fomod Mod", "+Main Mod", &format!("+{SEPARATOR}")]
    );
    assert_eq!(fs::read(f.mods.join(r"Fomod Mod\meshes\body.nif")).unwrap(), b"unp special", "the option by its position");
    // The plugins: the author's in their order, «Lux.esp» off as the author had it; the ones the
    // list does not name switched on, «Outside.esp» above «FomodMod.esp» by the collection's rule.
    let lo = lines(&dir.join("loadorder.txt"));
    let at = |n: &str| lo.iter().position(|x| x == n).unwrap_or_else(|| panic!("{n}: {lo:?}"));
    assert_eq!(lo.len(), 6, "{lo:?}");
    assert!(at("Skyrim.esm") < at("Main.esp") && at("Main.esp") < at("Lux.esp") && at("Lux.esp") < at("FomodMod.esp"), "{lo:?}");
    assert!(at("Outside.esp") < at("FomodMod.esp") && at("Main.esp") < at("Outside.esp"), "{lo:?}");
    assert_eq!(at("LuxExtra.esp"), 5, "{lo:?}");
    let pt = lines(&dir.join("plugins.txt"));
    let order: Vec<&str> = lo.iter().filter(|n| *n != "Skyrim.esm").map(String::as_str).collect();
    let flags: Vec<String> = order.iter().map(|n| if *n == "Lux.esp" { n.to_string() } else { format!("*{n}") }).collect();
    assert_eq!(pt, flags);
    // The collection's rule: this profile's only.
    let rules: Value = serde_json::from_slice(&fs::read(dir.join(PROFILE_RULES_FILE)).unwrap()).unwrap();
    assert_eq!(rules["version"], 1);
    assert_eq!(
        rules["rules"],
        json!([
            {"id": "coll-1", "kind": "plugin", "subject": "FomodMod.esp", "relation": "below", "target": "Outside.esp", "source": "user", "note": format!("Коллекция «{NAME}»")},
            {"id": "coll-2", "kind": "plugin", "subject": "FomodMod.esp", "relation": "below", "target": "Main.esp", "source": "user", "note": format!("Коллекция «{NAME}»")}
        ])
    );
    assert!(!f.inst.join(r"dxmod\sort-rules.json").exists(), "the build's own rules are not written");
}

#[test]
fn a_collection_gets_its_own_profile_inis_saves_plugins_and_rules() {
    let (f, recipe) = player("full");
    let (core, _log) = open(&f);
    settle_timeline(&f);
    set_game_version(&core);
    let before = untouched(&f);

    let plan = core.plan_recipe_install(&opts(&recipe, "")).unwrap();
    let act = |n: &str| plan.rows.iter().find(|r| r.name == n).unwrap().action;
    assert_eq!((act("Main Mod"), act("Fomod Mod"), act("Lux"), act("Grass LOD")), (Act::Install, Act::Install, Act::Have, Act::Bundled));
    assert_eq!(
        plan.collection,
        Some(RecipeInstallCollection {
            name: NAME.into(),
            revision: 12,
            ini_tweaks: vec![
                RecipeIniTweak { name: OPTIONAL.into(), target: "SkyrimPrefs.ini".into(), optional: true, applies: false },
                RecipeIniTweak { name: TWEAK.into(), target: "Skyrim.ini".into(), optional: false, applies: true },
                RecipeIniTweak { name: ALIEN.into(), target: "Fallout4.ini".into(), optional: false, applies: false },
            ],
            local_settings: true,
            local_saves: true,
            plugin_rules: 2,
            // «LuxExtra.esp» of the mod the build has; the archives to install are not looked into.
            plugins_outside: 1,
            patches: None,
            replicate: None,
            newer: None,
        })
    );
    assert!(plan.warnings.iter().any(|w| w.starts_with("Группы LOOT коллекции не перенесены: 2")), "{:?}", plan.warnings);
    let pv = serde_json::to_value(&plan).unwrap();
    assert_eq!((pv["collection"]["localSettings"].clone(), pv["collection"]["localSaves"].clone()), (json!(true), json!(true)));
    assert_eq!(pv["collection"]["iniTweaks"][1], json!({"name": TWEAK, "target": "Skyrim.ini", "optional": false, "applies": true}));

    let run = core.install_recipe(&opts(&recipe, "")).unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    assert_eq!((run.installed, run.failed.len(), run.fomod_auto.len()), (3, 0, 0), "{run:?}");
    let c = run.collection.clone().unwrap();
    assert_eq!(c.ini_tweaks.applied, [TWEAK]);
    assert_eq!(c.ini_tweaks.optional_skipped, [OPTIONAL]);
    assert_eq!(
        c.ini_tweaks.failed,
        [RecipeIniTweakFailure {
            name: ALIEN.into(),
            reason: "Неизвестный INI «Fallout4.ini»: у профиля есть только Skyrim.ini, SkyrimPrefs.ini, SkyrimCustom.ini.".into()
        }]
    );
    assert_eq!(c.plugins_enabled, ["Outside.esp", "LuxExtra.esp"]);
    assert_eq!((c.plugins_placed, c.rules, c.fomod_by_index.as_slice()), (1, 2, ["Fomod Mod".to_string()].as_slice()));
    assert!(run.warnings.iter().any(|w| w == "Правки INI коллекции не применены: 1 — причины в списке."), "{:?}", run.warnings);
    assert_eq!(run.plugins.written, 6);
    check_profile(&f);
    assert_eq!(untouched(&f), before, "My Games and the other profiles as they were");
    // The JSON of the run, as the window reads it.
    let v = serde_json::to_value(&run).unwrap();
    assert_eq!(v["collection"]["iniTweaks"]["optionalSkipped"], json!([OPTIONAL]));
    assert_eq!(v["collection"]["fomodByIndex"], json!(["Fomod Mod"]));
    assert_eq!(v["collection"]["pluginsPlaced"], 1);

    // The rules: in the sort of the collection's profile only.
    let inst = core.with_session(|s| Ok(s.instance.clone())).unwrap();
    let ids = |p: &str| read_rules_for(&inst, p).unwrap().into_iter().map(|r| r.id).collect::<Vec<_>>();
    assert_eq!(ids(NAME), ["coll-1", "coll-2"]);
    assert!(ids("Default").is_empty() && ids("Second").is_empty());
    let r = &read_rules_for(&inst, NAME).unwrap()[0];
    assert_eq!((r.kind, r.relation, r.subject.as_str(), r.target.as_str()), (ItemKind::Plugin, Relation::Below, "FomodMod.esp", "Outside.esp"));
    // Default with the same plugins in the order the rule forbids.
    let wrong = "# This file was automatically generated by Mod Organizer.\r\n";
    write(
        &f.profile.join("modlist.txt"),
        format!("{wrong}+Main Mod\r\n+Fomod Mod\r\n+Tools Mod\r\n+Broken Mod\r\n+Patch Mod\r\n-Off Mod\r\n+Base Mod\r\n-Gameplay_separator\r\n+SKSE64\r\n"),
    );
    write(&f.profile.join("plugins.txt"), format!("{wrong}*BaseMod.esm\r\n*Patch.esp\r\n*Main.esp\r\n*FomodMod.esp\r\n*Outside.esp\r\n"));
    write(&f.profile.join("loadorder.txt"), format!("{wrong}Skyrim.esm\r\nBaseMod.esm\r\nPatch.esp\r\nMain.esp\r\nFomodMod.esp\r\nOutside.esp\r\n"));
    let coll = f.inst.join("profiles").join(NAME);
    write(&coll.join("plugins.txt"), format!("{wrong}*Main.esp\r\nLux.esp\r\n*FomodMod.esp\r\n*Outside.esp\r\n*LuxExtra.esp\r\n"));
    write(&coll.join("loadorder.txt"), format!("{wrong}Skyrim.esm\r\nMain.esp\r\nLux.esp\r\nFomodMod.esp\r\nOutside.esp\r\nLuxExtra.esp\r\n"));
    let rule_moves = |core: &Arc<Core>| {
        core.preview_sort(SortScope::Plugins, PluginSortStyle::Fix)
            .unwrap()
            .moves
            .into_iter()
            .filter(|m| m.rule_id.as_deref().is_some_and(|id| id.starts_with("coll-")))
            .map(|m| m.name)
            .collect::<Vec<_>>()
    };
    core.set_active_profile(NAME).unwrap();
    assert!(!rule_moves(&core).is_empty(), "the collection's profile: its rule moves a plugin");
    // Its rule cannot be removed from the window.
    let err = core.remove_sort_rule("coll-1").unwrap_err().0;
    assert!(err.starts_with(&format!("Это правило коллекции, оно живёт в профиле «{NAME}»")), "{err}");
    assert!(coll.join(PROFILE_RULES_FILE).is_file());
    core.set_active_profile("Default").unwrap();
    assert!(rule_moves(&core).is_empty(), "another profile: not its rules");
    assert_eq!(core.remove_sort_rule("coll-1").unwrap_err().0, "Правило не найдено (список правил устарел, обновите его).");

    // The undo: the profile goes with its INIs, saves and rules.
    let undone = core.undo_recipe_install(&run.id).unwrap();
    assert_eq!(undone.state, RunState::Undone);
    assert!(undone.collection.is_some());
    assert!(!coll.exists());
    let replaced = f.inst.join(r"dxmod\replaced");
    let kept: Vec<String> = tree(&replaced).into_keys().filter(|k| k.ends_with(PROFILE_RULES_FILE) || k.ends_with("Skyrim.ini")).collect();
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert_eq!(untouched(&f)[0], before[0], "My Games still as it was");
    drop(core);
    cleanup(&f);
}

#[test]
fn a_stopped_collection_install_goes_on_and_applies_each_tweak_once() {
    let (f, recipe) = player("resume");
    let (core, _log) = open(&f);
    settle_timeline(&f);
    set_game_version(&core);
    let before = untouched(&f);
    core.plan_recipe_install(&opts(&recipe, "")).unwrap();
    let weak = Arc::downgrade(&core);
    core.set_recipe_run_hook(Some(Arc::new(move |i| {
        if i == 0
            && let Some(c) = weak.upgrade()
        {
            c.stop_recipe_install();
        }
    })));
    let run = core.install_recipe(&opts(&recipe, "")).unwrap();
    core.set_recipe_run_hook(None);
    assert_eq!((run.state, run.warnings.as_slice()), (RunState::Stopped, [STOPPED_NOTE.to_string()].as_slice()));
    let c = run.collection.clone().unwrap();
    assert!(c.ini_tweaks.applied.is_empty() && c.plugins_enabled.is_empty(), "nothing of the profile yet: {c:?}");
    assert!(!f.inst.join("profiles").join(NAME).exists());
    // A cut while the profile was being built: a half-made staging profile with the tweak in it.
    let staging = f.inst.join(r"dxmod\recipes").join(&run.id).join("profile");
    write(&staging.join("Skyrim.ini"), "[General]\r\nuGridsToLoad=7\r\nuGridsToLoad=7\r\n[Grass]\r\nbAllowCreateGrass=1\r\n");
    write(&staging.join(PROFILE_RULES_FILE), "{}");

    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    let c = done.collection.clone().unwrap();
    assert_eq!((c.ini_tweaks.applied.as_slice(), c.rules, c.plugins_placed), ([TWEAK.to_string()].as_slice(), 2, 1));
    check_profile(&f);
    assert!(!staging.exists());
    assert_eq!(untouched(&f), before);
    drop(core);
    cleanup(&f);
}

/// The build's own plugin rules (`dxmod\sort-rules.json`) and its Overwrite: byte for byte as
/// before a collection's install.
#[test]
fn a_collection_leaves_the_builds_rules_and_overwrite_alone() {
    let (f, recipe) = player("own");
    let rules = f.inst.join(r"dxmod\sort-rules.json");
    let own = "{\n  \"version\": 1,\n  \"rules\": [ {\"id\": \"r1\", \"kind\": \"plugin\", \"subject\": \"Main.esp\", \"relation\": \"below\", \"target\": \"Skyrim.esm\", \"source\": \"user\", \"note\": \"моё\"} ]\n}\n";
    write(&rules, own);
    write(&f.inst.join(r"overwrite\SKSE\Plugins\mine.ini"), "[Main]\r\nx=1\r\n");
    let (core, _log) = open(&f);
    settle_timeline(&f);
    set_game_version(&core);
    let overwrite = tree(&f.inst.join("overwrite"));
    core.plan_recipe_install(&opts(&recipe, "")).unwrap();
    let run = core.install_recipe(&opts(&recipe, "")).unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    assert_eq!(run.collection.as_ref().unwrap().plugins_placed, 1);
    assert_eq!(fs::read(&rules).unwrap(), own.as_bytes(), "the build's rules byte for byte");
    assert_eq!(tree(&f.inst.join("overwrite")), overwrite, "the build's Overwrite as it was");
    let dir = f.inst.join("profiles").join(NAME);
    assert!(dir.join(PROFILE_RULES_FILE).is_file(), "the collection's rules in its profile");
    drop(core);
    cleanup(&f);
}

/// «Умная сортировка» fails on the plugins outside the author's list: they are switched on at
/// the end of the list, the author's order whole, and the run says so.
#[test]
fn plugins_outside_the_list_stay_at_the_end_when_the_sort_fails() {
    let (f, recipe) = player("nosort");
    let (core, _log) = open(&f);
    settle_timeline(&f);
    set_game_version(&core);
    core.plan_recipe_install(&opts(&recipe, "")).unwrap();
    core.set_recipe_place_error(Some("проверка".into()));
    let run = core.install_recipe(&opts(&recipe, "")).unwrap();
    core.set_recipe_place_error(None);
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    let c = run.collection.clone().unwrap();
    assert_eq!((c.plugins_enabled.as_slice(), c.plugins_placed), (["Outside.esp".to_string(), "LuxExtra.esp".to_string()].as_slice(), 0));
    assert!(
        run.warnings.iter().any(|w| w
            == "Плагины вне списка автора включены, но остались в конце списка: «Умная сортировка» их не расставила (проверка)."),
        "{:?}",
        run.warnings
    );
    let dir = f.inst.join("profiles").join(NAME);
    assert_eq!(lines(&dir.join("loadorder.txt")), ["Skyrim.esm", "Main.esp", "Lux.esp", "FomodMod.esp", "Outside.esp", "LuxExtra.esp"]);
    assert_eq!(lines(&dir.join("plugins.txt")), ["*Main.esp", "Lux.esp", "*FomodMod.esp", "*Outside.esp", "*LuxExtra.esp"]);
    drop(core);
    cleanup(&f);
}
