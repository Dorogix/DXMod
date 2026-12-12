//! «Коллекции Nexus» E4 (`docs\notes\collections-import-design.md` §8d): a collection's recipe (E1's
//! converter) installed by D2 / E3.
//! - Binary patches: applied to the mod's own new folder (a matching file, another case and `\`),
//!   skipped when the file is not the one the author patched, «не применён» when the file, the
//!   `.diff` or a sound patch is missing — the file unchanged; a mod with patches never takes the
//!   build's folder of the same file (its own «(рецепт)» folder); a cut in the middle of a patch and
//!   «Продолжить» patch once.
//! - «Как у автора» (Replicate): no installer, the archive's files laid out by the author's list
//!   (md5; xxh64 when no item has an md5), the others left out, the missing ones named.

use super::*;

use serde_json::json;

use super::recipe_install::{opts, settle_timeline};
use super::recipe_run::set_game_version;
use crate::api::{RecipeInstallAction as Act, RecipeInstallRunState as RunState, RecipePlanPatches, RecipeRunPatchFile};
use crate::recipes::collection_recipe::{self, Meta};
use crate::recipes::run::JOURNAL;
use doryx_install::bspatch::{crc32, encode};

const SSE: &str = "skyrimspecialedition";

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

/// An archive of a Nexus file in Downloads with its `.meta`.
fn download(f: &Fake, archive: &str, mod_id: i64, file_id: i64, files: &[(&str, &[u8])]) {
    let dl = f.inst.join("downloads");
    zip_to(&dl.join(archive), files);
    write(
        &dl.join(format!("{archive}.meta")),
        format!("[General]\r\ngameName=skyrimse\r\nmodID={mod_id}\r\nfileID={file_id}\r\nversion=1.0\r\n"),
    );
}

/// A collection's recipe of `coll` written into `dir`; `staging` holds what its archive had
/// (`patches\…`, `bundled\…`).
fn collection_recipe(dir: &Path, name: &str, coll: &Value, staging: &Path) -> PathBuf {
    let meta = Meta {
        domain: SSE.into(),
        slug: "e4test".into(),
        revision: 3,
        url: "https://www.nexusmods.com/games/skyrimspecialedition/collections/e4test".into(),
        adult: false,
        name: name.into(),
        author: "Iskra".into(),
        game_versions: vec!["1.6.1170.0".into()],
    };
    fs::create_dir_all(staging).unwrap();
    let conv = collection_recipe::convert(coll, &meta, staging, crate::api::CollectionOptional::None, 0).unwrap();
    let target = dir.join(format!("{name}.dxrecipe"));
    collection_recipe::write(&conv, &serde_json::to_vec(coll).unwrap(), &target, &|| false, &|_| {}).unwrap();
    target
}

fn nexus_mod(name: &str, mod_id: i64, file_id: i64, extra: Value) -> Value {
    let mut m = json!({"name": name, "version": "1.0", "optional": false,
        "source": {"type": "nexus", "modId": mod_id, "fileId": file_id, "updatePolicy": "exact"}});
    if let Value::Object(e) = extra {
        for (k, v) in e {
            m[k] = v;
        }
    }
    m
}

fn coll_json(name: &str, mods: Value) -> Value {
    json!({
        "info": {"author": "Iskra", "name": name, "domainName": SSE, "gameVersions": ["1.6.1170.0"]},
        "mods": mods, "modRules": [], "plugins": []
    })
}

fn hex(c: u32) -> String {
    format!("{c:08X}")
}

/// Files of a folder whose names end with `.dxmod-patch`.
fn patch_temps(dir: &Path) -> Vec<String> {
    tree(dir).into_keys().filter(|k| k.ends_with(".dxmod-patch")).collect()
}

const P_OLD: &[u8] = b"patched file, as the archive has it";
const P_NEW: &[u8] = b"patched file, as the AUTHOR made it, and longer";
const N_OLD: &[u8] = b"bridge mesh v1";
const N_NEW: &[u8] = b"bridge mesh v1 fixed";
const O_OLD: &[u8] = b"other file";
const B_OLD: &[u8] = b"broken target";
const T_OLD: &[u8] = b"taken file";
const T_NEW: &[u8] = b"taken file patched";

#[test]
fn a_collections_patches_are_applied_skipped_or_failed_and_a_patched_mod_gets_its_own_folder() {
    let f = fake_instance("coll-e4-patches");
    let lab = f.base.join("lab");
    let staging = lab.join("staging");
    // The archive's patches: `patches\<mod name>\<path>.diff`.
    write(&staging.join(r"patches\Patched\Patched.bin.diff"), encode::simple(P_OLD, P_NEW));
    write(&staging.join(r"patches\Patched\meshes\bridge.nif.diff"), encode::simple(N_OLD, N_NEW));
    write(&staging.join(r"patches\Patched\other.txt.diff"), encode::simple(O_OLD, b"x"));
    write(&staging.join(r"patches\Patched\none.txt.diff"), encode::simple(b"", b"x"));
    // Its diff stream ends before the control stream says.
    write(&staging.join(r"patches\Patched\Broken.bin.diff"), encode::patch(&[(5, 0, 0)], b"ab", b"", 5));
    write(&staging.join(r"patches\Taken\Taken.bin.diff"), encode::simple(T_OLD, T_NEW));
    let coll = coll_json(
        "Патчи",
        json!([
            nexus_mod("Patched", 600, 6001, json!({"patches": {
                "Patched.bin": hex(crc32(P_OLD)),
                "MESHES\\bridge.NIF": hex(crc32(N_OLD)).to_lowercase(),
                "other.txt": "00000000",
                "none.txt": "00000001",
                "Broken.bin": hex(crc32(B_OLD)),
                "missing.txt": "00000002"
            }})),
            nexus_mod("Taken", 601, 6011, json!({"patches": {"Taken.bin": hex(crc32(T_OLD))}})),
            nexus_mod("Plain", 602, 6021, json!({}))
        ]),
    );
    let recipe = collection_recipe(&lab, "Патчи", &coll, &staging);
    download(&f, "Patched-600.zip", 600, 6001, &[("Patched.bin", P_OLD), ("Meshes/Bridge.nif", N_OLD), ("other.txt", O_OLD), ("Broken.bin", B_OLD)]);
    download(&f, "Taken-601.zip", 601, 6011, &[("Taken.bin", T_OLD)]);
    // The build has «Taken» and «Plain» of the very files the recipe names.
    for (name, id) in [("Taken", 601), ("Plain", 602)] {
        write(
            &f.mods.join(name).join("meta.ini"),
            format!("[General]\r\ngameName=SkyrimSE\r\nmodid={id}\r\nversion=1.0\r\n[installedFiles]\r\n1\\modid={id}\r\n1\\fileid={id}1\r\nsize=1\r\n"),
        );
    }
    write(&f.mods.join(r"Taken\Taken.bin"), T_OLD);
    write(&f.mods.join(r"Plain\plain.txt"), "plain");
    let taken_before = tree(&f.mods.join("Taken"));
    let (core, _log) = open(&f);
    settle_timeline(&f);
    set_game_version(&core);

    let plan = core.plan_recipe_install(&opts(&recipe, "")).unwrap();
    let row = |n: &str| plan.rows.iter().find(|r| r.name == n).unwrap();
    assert_eq!((row("Patched").action, row("Plain").action), (Act::Install, Act::Have));
    // A mod with patches never takes the build's folder, even of the same file.
    let taken = row("Taken");
    assert_eq!((taken.action, taken.folder.as_str(), taken.renamed), (Act::Install, "Taken (рецепт)", true));
    assert!(
        taken.notes.contains(&"В сборке уже есть «Taken»: у мода есть бинарные патчи коллекции, поэтому он встанет отдельно как «Taken (рецепт)», ваш останется как был.".to_string()),
        "{:?}",
        taken.notes
    );
    assert!(
        plan.warnings.contains(&"Моды с бинарными патчами коллекции ставятся отдельной папкой: 1 мод — готовые папки сборки патчи не тронут.".to_string()),
        "{:?}",
        plan.warnings
    );
    assert!(!plan.warnings.iter().any(|w| w.contains("занят")), "{:?}", plan.warnings);
    let pc = plan.collection.clone().unwrap();
    assert_eq!(pc.patches, Some(RecipePlanPatches { mods: vec!["Patched".into(), "Taken (рецепт)".into()], files: 7 }));
    let pv = serde_json::to_value(&plan).unwrap();
    assert_eq!(pv["collection"]["patches"], json!({"mods": ["Patched", "Taken (рецепт)"], "files": 7}));
    assert!(pv["collection"].get("replicate").is_none() && pv["collection"].get("newer").is_none());

    let run = core.install_recipe(&opts(&recipe, "")).unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    assert_eq!((run.installed, run.failed.len()), (2, 0), "{run:?}");
    let p = run.collection.clone().unwrap().patches.unwrap();
    let pf = |m: &str, file: &str, reason: &str| RecipeRunPatchFile { mod_name: m.into(), file: file.into(), reason: reason.into() };
    assert_eq!(p.applied, 3);
    assert_eq!(p.skipped, [pf("Patched", "other.txt", "файл не тот, что правил автор (другая версия мода) — оставлен как есть")]);
    assert_eq!(p.failed.len(), 3, "{:?}", p.failed);
    assert_eq!(
        p.failed,
        [
            pf("Patched", "Broken.bin", "патч повреждён: поток различий оборвался — файл не изменён"),
            pf("Patched", "missing.txt", "в коллекции нет файла патча"),
            pf("Patched", "none.txt", "в моде нет этого файла (другой выбор при установке или другая версия)"),
        ]
    );
    assert!(run.warnings.contains(&"Патчи коллекции не применены: 3 — причины в списке.".to_string()), "{:?}", run.warnings);
    let rv = serde_json::to_value(&run).unwrap();
    assert_eq!(rv["collection"]["patches"]["applied"], 3);
    assert_eq!(rv["collection"]["patches"]["skipped"][0]["mod"], "Patched");
    // The files: patched, or as the archive had them; no temp file left.
    let dir = f.mods.join("Patched");
    assert_eq!(fs::read(dir.join("Patched.bin")).unwrap(), P_NEW);
    assert_eq!(fs::read(dir.join(r"Meshes\Bridge.nif")).unwrap(), N_NEW);
    assert_eq!(fs::read(dir.join("other.txt")).unwrap(), O_OLD);
    assert_eq!(fs::read(dir.join("Broken.bin")).unwrap(), B_OLD);
    assert!(patch_temps(&dir).is_empty() && !dir.join("none.txt").exists());
    // «Taken»: the build's folder as it was, the recipe's own patched.
    assert_eq!(tree(&f.mods.join("Taken")), taken_before);
    assert_eq!(fs::read(f.mods.join(r"Taken (рецепт)\Taken.bin")).unwrap(), T_NEW);
    let modlist = fs::read_to_string(f.inst.join(r"profiles\Патчи\modlist.txt")).unwrap();
    let ml: Vec<&str> = modlist.lines().collect();
    assert!(ml.contains(&"+Taken (рецепт)") && ml.contains(&"+Plain") && !ml.contains(&"+Taken"), "{modlist}");
    // The journal keeps each patch's outcome.
    let j: Value = serde_json::from_slice(&fs::read(f.inst.join(r"dxmod\recipes").join(&run.id).join(JOURNAL)).unwrap()).unwrap();
    let step = j["steps"].as_array().unwrap().iter().find(|s| s["name"] == "Patched").unwrap();
    assert_eq!(step["patches"].as_array().unwrap().len(), 6);
    assert_eq!(step["patches"][2], json!({"file": "Patched.bin", "state": "applied"}));
    drop(core);
    cleanup(&f);
}

/// A cut while a patch was being written: the step was «working», its staging folder half made
/// with a half-written `.dxmod-patch`. «Продолжить» makes the folder again from the archive and
/// patches the file once.
#[test]
fn a_cut_in_the_middle_of_a_patch_patches_once_on_resume() {
    let f = fake_instance("coll-e4-patch-cut");
    let lab = f.base.join("lab");
    let staging = lab.join("staging");
    write(&staging.join(r"patches\Patched\Patched.bin.diff"), encode::simple(P_OLD, P_NEW));
    let coll = coll_json(
        "Обрыв",
        json!([
            nexus_mod("First", 610, 6101, json!({})),
            nexus_mod("Patched", 600, 6001, json!({"patches": {"Patched.bin": hex(crc32(P_OLD))}}))
        ]),
    );
    let recipe = collection_recipe(&lab, "Обрыв", &coll, &staging);
    download(&f, "First-610.zip", 610, 6101, &[("first.txt", b"first")]);
    download(&f, "Patched-600.zip", 600, 6001, &[("Patched.bin", P_OLD)]);
    let (core, _log) = open(&f);
    settle_timeline(&f);
    set_game_version(&core);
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
    assert_eq!(run.state, RunState::Stopped);
    assert!(!f.mods.join("Patched").exists());
    // The cut: «Patched» was being made, its staging half there with a half-written patch.
    let jpath = f.inst.join(r"dxmod\recipes").join(&run.id).join(JOURNAL);
    let mut j: Value = serde_json::from_slice(&fs::read(&jpath).unwrap()).unwrap();
    j["state"] = "running".into();
    for s in j["steps"].as_array_mut().unwrap() {
        if s["name"] == "Patched" {
            s["state"] = "working".into();
        }
    }
    fs::write(&jpath, serde_json::to_vec_pretty(&j).unwrap()).unwrap();
    let half = f.inst.join(r"dxmod\recipes").join(&run.id).join(r"work\mods\Patched");
    write(&half.join("Patched.bin"), P_OLD);
    write(&half.join("Patched.bin.dxmod-patch"), &P_NEW[..10]);

    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    let p = done.collection.unwrap().patches.unwrap();
    assert_eq!((p.applied, p.skipped.len(), p.failed.len()), (1, 0, 0), "{p:?}");
    assert_eq!(fs::read(f.mods.join(r"Patched\Patched.bin")).unwrap(), P_NEW);
    assert!(patch_temps(&f.mods.join("Patched")).is_empty());
    assert!(!half.exists());
    assert_eq!(core.recipe_staged(), ["First", "Patched"], "each folder made once");
    drop(core);
    cleanup(&f);
}

const FOMOD_CONFIG: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<config xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://qconsulting.ca/fo3/ModConfig5.0.xsd">
  <moduleName>Listed</moduleName>
  <requiredInstallFiles><folder source="Core" destination="" /></requiredInstallFiles>
  <installSteps order="Explicit">
    <installStep name="Тело">
      <optionalFileGroups order="Explicit">
        <group name="Body" type="SelectExactlyOne">
          <plugins order="Explicit">
            <plugin name="CBBE"><description>c</description><files><folder source="CBBE" destination="" /></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
            <plugin name="UNP"><description>u</description><files><folder source="UNP" destination="" /></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
          </plugins>
        </group>
      </optionalFileGroups>
    </installStep>
  </installSteps>
</config>"#;

fn md5(data: &[u8]) -> String {
    doryx_nexus::md5::md5_hex(data)
}

fn xxh64(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(twox_hash::XxHash64::oneshot(0, data).to_be_bytes())
}

/// The files of a folder (`/`-separated, by name in any case), `meta.ini` aside.
fn files_of(dir: &Path) -> Vec<String> {
    crate::recipes::export::tree_files(dir, true).unwrap().into_iter().map(|f| f.0).collect()
}

/// «Как у автора» (Replicate): no installer (a FOMOD archive and the author's choices unused),
/// each file of the list by its md5 (another case, the same file to two places), the archive's
/// other files left out, a missing one named; a list of xxh64 only; a mixed list goes by md5.
#[test]
fn a_mod_by_the_authors_list_takes_only_its_files_and_names_the_missing_ones() {
    let f = fake_instance("coll-e4-replicate");
    let lab = f.base.join("lab");
    // XXH64 of nothing, as Vortex writes it.
    let empty = lab.join("empty.bin");
    write(&empty, b"");
    assert_eq!(crate::install::xxh64_file(&empty).unwrap(), "70bbN1HY6Zk=");
    assert_eq!(xxh64(b""), "70bbN1HY6Zk=");
    let (l, x, h, g, m) = (&b"listed bytes"[..], &b"texture x"[..], &b"h file"[..], &b"g file"[..], &b"m file"[..]);
    let coll = coll_json(
        "Как у автора",
        json!([
            nexus_mod("Listed", 620, 6201, json!({
                "choices": {"type": "fomod", "options": [{"name": "Тело", "groups": [{"name": "Body", "choices": [{"name": "UNP", "idx": 1}]}]}]},
                "hashes": [
                    {"path": "Listed.bin", "md5": md5(l)},
                    {"path": r"textures\renamed.dds", "md5": md5(x)},
                    {"path": "copy/x2.dds", "md5": md5(x).to_uppercase()},
                    {"path": "missing.esp", "md5": md5(b"not in the archive")}
                ]
            })),
            nexus_mod("Hashed", 621, 6211, json!({"hashes": [
                {"path": "h.bin", "xxh64": xxh64(h)},
                {"path": r"sub\g.bin", "xxh64": xxh64(g)}
            ]})),
            nexus_mod("Mixed", 622, 6221, json!({"hashes": [
                {"path": "m.bin", "md5": md5(m)},
                {"path": "x.bin", "xxh64": xxh64(x)}
            ]}))
        ]),
    );
    let recipe = collection_recipe(&lab, "Как у автора", &coll, &lab.join("staging"));
    download(
        &f,
        "Listed-620.zip",
        620,
        6201,
        &[("fomod/ModuleConfig.xml", FOMOD_CONFIG.as_bytes()), ("Core/Listed.bin", l), ("Core/textures/x.dds", x), ("UNP/body.nif", b"unp"), ("extra.txt", b"extra")],
    );
    download(&f, "Hashed-621.zip", 621, 6211, &[("data/h.bin", h), ("data/g.bin", g), ("readme.txt", b"readme")]);
    download(&f, "Mixed-622.zip", 622, 6221, &[("m.bin", m), ("x.bin", x)]);
    let (core, _log) = open(&f);
    settle_timeline(&f);
    set_game_version(&core);

    let plan = core.plan_recipe_install(&opts(&recipe, "")).unwrap();
    let pc = plan.collection.clone().unwrap();
    assert_eq!(pc.replicate, Some(vec!["Listed".to_string(), "Hashed".into(), "Mixed".into()]));
    assert!(plan.rows.iter().all(|r| !r.fomod), "no installer runs");
    assert_eq!(serde_json::to_value(&plan).unwrap()["collection"]["replicate"], json!(["Listed", "Hashed", "Mixed"]));

    let run = core.install_recipe(&opts(&recipe, "")).unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    assert_eq!((run.installed, run.failed.len(), run.fomod_auto.len()), (3, 0, 0), "{run:?}");
    let c = run.collection.clone().unwrap();
    assert!(c.fomod_by_index.is_empty() && c.patches.is_none());
    let r = c.replicate.unwrap();
    assert_eq!(r.mods, ["Listed", "Hashed", "Mixed"]);
    let missing: Vec<(&str, &str)> = r.missing.iter().map(|x| (x.mod_name.as_str(), x.file.as_str())).collect();
    assert_eq!(missing, [("Listed", "missing.esp"), ("Mixed", "x.bin")]);
    assert!(
        run.warnings.contains(&"В архивах нет файлов из списка автора коллекции: 2 — моды поставлены без них, список в итоге.".to_string()),
        "{:?}",
        run.warnings
    );
    assert_eq!(serde_json::to_value(&run).unwrap()["collection"]["replicate"]["missing"][0], json!({"mod": "Listed", "file": "missing.esp"}));
    // Only the list's files, at the list's places.
    assert_eq!(files_of(&f.mods.join("Listed")), ["copy/x2.dds", "Listed.bin", "textures/renamed.dds"]);
    assert_eq!(fs::read(f.mods.join(r"Listed\copy\x2.dds")).unwrap(), x);
    assert_eq!(fs::read(f.mods.join(r"Listed\textures\renamed.dds")).unwrap(), x);
    assert_eq!(files_of(&f.mods.join("Hashed")), ["h.bin", "sub/g.bin"]);
    assert_eq!(fs::read(f.mods.join(r"Hashed\sub\g.bin")).unwrap(), g);
    assert_eq!(files_of(&f.mods.join("Mixed")), ["m.bin"]);
    let meta = fs::read_to_string(f.mods.join(r"Listed\meta.ini")).unwrap().to_lowercase();
    assert!(meta.contains("modid=620"), "{meta}");
    // The journal: no FOMOD, the list's outcome.
    let j: Value = serde_json::from_slice(&fs::read(f.inst.join(r"dxmod\recipes").join(&run.id).join(JOURNAL)).unwrap()).unwrap();
    let step = j["steps"].as_array().unwrap().iter().find(|s| s["name"] == "Listed").unwrap();
    assert_eq!((step["replicate"].clone(), step.get("fomod").cloned()), (json!(["missing.esp"]), Some(Value::Null)));
    drop(core);
    cleanup(&f);
}

/// A cut after the folder of a mod with patches and the author's list was renamed into mods, before
/// the journal said «done»: the outcome was written before the rename, so «Продолжить» still shows
/// the skipped and the failed patch, the file the archive lacks and the path leading out of the mod.
/// A path of the list leading out of the mod folder (`..`, absolute, a drive) is never written and
/// never «нет в архиве»: a note of the run says so.
#[test]
fn a_cut_after_the_rename_keeps_the_patches_and_the_list_outcome() {
    let f = fake_instance("coll-e4-rename-cut");
    let lab = f.base.join("lab");
    let staging = lab.join("staging");
    let both = &b"both file"[..];
    // The patch is of another file than the archive's: skipped.
    write(&staging.join(r"patches\Both\Both.bin.diff"), encode::simple(b"another", b"x"));
    let coll = coll_json(
        "Обрыв после переноса",
        json!([nexus_mod("Both", 630, 6301, json!({
            "patches": {"Both.bin": hex(crc32(b"another")), "gone.txt": "00000001"},
            "hashes": [
                {"path": "Both.bin", "md5": md5(both)},
                {"path": "absent.esp", "md5": md5(b"not in the archive")},
                {"path": r"..\evil.txt", "md5": md5(both)},
                {"path": r"C:\evil.txt", "md5": md5(both)},
                {"path": "/abs.txt", "md5": md5(both)}
            ]
        }))]),
    );
    let recipe = collection_recipe(&lab, "Обрыв после переноса", &coll, &staging);
    download(&f, "Both-630.zip", 630, 6301, &[("Both.bin", both)]);
    let (core, _log) = open(&f);
    settle_timeline(&f);
    set_game_version(&core);
    core.plan_recipe_install(&opts(&recipe, "")).unwrap();
    // The journal as it is right before the rename (what a cut there leaves).
    let recipes = f.inst.join(r"dxmod\recipes");
    type Snap = Option<(PathBuf, Vec<u8>)>;
    let snap: Arc<Mutex<Snap>> = Arc::default();
    let s = snap.clone();
    let rd = recipes.clone();
    core.set_recipe_move_hook(Some(Arc::new(move |folder| {
        if folder != "Both" {
            return;
        }
        for e in fs::read_dir(&rd).unwrap().flatten() {
            let jp = e.path().join(JOURNAL);
            if jp.is_file() {
                *lock(&s) = Some((jp.clone(), fs::read(&jp).unwrap()));
            }
        }
    })));
    let weak = Arc::downgrade(&core);
    core.set_recipe_run_hook(Some(Arc::new(move |_| {
        if let Some(c) = weak.upgrade() {
            c.stop_recipe_install();
        }
    })));
    let run = core.install_recipe(&opts(&recipe, "")).unwrap();
    core.set_recipe_run_hook(None);
    core.set_recipe_move_hook(None);
    assert_eq!(run.state, RunState::Stopped, "{:?}", run.warnings);
    assert!(f.mods.join(r"Both\Both.bin").is_file());
    let (jpath, before) = lock(&snap).take().expect("the journal before the rename");
    assert_eq!(jpath, recipes.join(&run.id).join(JOURNAL));
    let mut j: Value = serde_json::from_slice(&before).unwrap();
    let step = j["steps"].as_array().unwrap().iter().find(|s| s["name"] == "Both").unwrap().clone();
    assert_eq!(step["state"], "working");
    assert_eq!(step["patches"].as_array().map(Vec::len), Some(2), "{step}");
    assert_eq!(step["replicate"], json!(["absent.esp"]));
    // The cut: the folder is in mods, the journal still says «working».
    j["state"] = "running".into();
    fs::write(&jpath, serde_json::to_vec_pretty(&j).unwrap()).unwrap();

    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    assert_eq!((done.installed, done.failed.len()), (1, 0), "{done:?}");
    let c = done.collection.clone().unwrap();
    let pf = |file: &str, reason: &str| RecipeRunPatchFile { mod_name: "Both".into(), file: file.into(), reason: reason.into() };
    let p = c.patches.unwrap();
    assert_eq!(p.applied, 0);
    assert_eq!(p.skipped, [pf("Both.bin", "файл не тот, что правил автор (другая версия мода) — оставлен как есть")]);
    assert_eq!(p.failed, [pf("gone.txt", "в коллекции нет файла патча")]);
    let r = c.replicate.unwrap();
    let missing: Vec<(&str, &str)> = r.missing.iter().map(|x| (x.mod_name.as_str(), x.file.as_str())).collect();
    assert_eq!(missing, [("Both", "absent.esp")], "a path out of the mod is no «нет в архиве»");
    for p in [r"..\evil.txt", r"C:\evil.txt", "/abs.txt"] {
        let note = format!("Путь «{p}» в списке автора ведёт за пределы папки мода — файл не поставлен.");
        assert_eq!(done.warnings.iter().filter(|w| **w == note).count(), 1, "{note}: {:?}", done.warnings);
    }
    assert!(
        done.warnings.contains(&"В архивах нет файлов из списка автора коллекции: 1 — моды поставлены без них, список в итоге.".to_string()),
        "{:?}",
        done.warnings
    );
    // Nothing written outside the mod folder.
    assert_eq!(files_of(&f.mods.join("Both")), ["Both.bin"]);
    assert!(!f.mods.join("evil.txt").exists() && !f.mods.join(r"Both\evil.txt").exists());
    assert_eq!(core.recipe_staged(), ["Both"], "the folder made once");
    drop(core);
    cleanup(&f);
}
