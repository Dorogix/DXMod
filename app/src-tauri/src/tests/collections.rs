//! «Коллекции Nexus» E1 against the loopback Nexus look-alike (`doryx_nexus::mock`): the card of a
//! collection by every kind of link (no key sent, `viewAdultContent` never), «есть новее», an unknown
//! slug / revision, another game, no network; the import — its archive (a zip under the `.7z` name:
//! the archive reader goes by the content; 7z itself is the installer's tests' matter), the recipe
//! that D1 reads and plans, the order by the collection's rules with a cycle, skipped rules, optional
//! mods both ways, INI tweaks, E4's policies, binary patches (their `.diff` files carried) and
//! author's lists, `later`, a retracted revision, no key, a cancel that leaves nothing,
//! a second import of the same revision; the build itself (mods, profiles, Downloads) unchanged.
//! The key goes to a TEST credential target only; no real network.

use super::*;

use std::io::Write as _;
use std::sync::atomic::{AtomicU32, Ordering};

use doryx_nexus::credentials;
use doryx_nexus::mock::{MockCollection, MockConfig, MockServer};
use serde_json::json;

use crate::api::{
    CollectionImportOptions, CollectionOptional, CollectionStatus, RecipeInstallAction as Act,
    RecipeInstallOptions, TaskOutcome,
};
use crate::recipes::collection::{self, BUSY, CANCELLED, NO_KEY, NOT_COLLECTION, OFFLINE, RETRACTED, TASK};
use crate::recipes::collection_recipe::{COLLECTION_JSON, INI_TWEAKS_PREFIX};
use crate::recipes::read::{self, Source};

const KEY: &str = "mock-api-key-0001";
const SSE: &str = "skyrimspecialedition";
const LINK: &str = "https://www.nexusmods.com/games/skyrimspecialedition/collections/tckf0m";

struct TestTarget(String);

impl TestTarget {
    fn new(tag: &str) -> TestTarget {
        static N: AtomicU32 = AtomicU32::new(0);
        let t = format!("{}-apptest-{tag}-{}-{}", credentials::KEY_TARGET, std::process::id(), N.fetch_add(1, Ordering::SeqCst));
        assert_ne!(t, credentials::KEY_TARGET);
        TestTarget(t)
    }
}

impl Drop for TestTarget {
    fn drop(&mut self) {
        let _ = credentials::delete(&self.0);
    }
}

const MD5_SKSE: &str = "0123456789abcdef0123456789abcdef";

/// A collection.json of 8 mods: Nexus files (one with FOMOD choices, «latest», «prefer», hashes,
/// patches), a bundled mod, a «browse» and a «direct» one, an optional one; rules with a cycle,
/// one naming the optional mod, one naming nobody, one `requires`; plugins and plugin rules.
fn collection_json() -> serde_json::Value {
    json!({
        "info": {
            "author": "Iskra", "authorUrl": "", "name": "Северная классика", "description": "",
            "installInstructions": "Ставьте на чистую игру.", "domainName": SSE, "gameVersions": ["1.6.1170.0"]
        },
        "mods": [
            {"name": "SKSE Core", "version": "2.2.6", "optional": false, "domainName": SSE,
             "source": {"type": "nexus", "modId": 30379, "fileId": 1001, "md5": MD5_SKSE.to_uppercase(), "fileSize": 1000,
                        "updatePolicy": "exact", "logicalFilename": "SKSE Core Main", "tag": "t-skse"},
             "choices": {"type": "fomod", "options": [
                 {"name": "Выбор", "groups": [{"name": "Версия", "choices": [{"name": "AE", "idx": 1}]}, {"name": "Доп", "choices": []}]}
             ]}},
            {"name": "USSEP", "version": "4.3.6", "optional": false, "domainName": SSE,
             "source": {"type": "nexus", "modId": "266", "fileId": "2660", "fileSize": 2000, "updatePolicy": "latest", "tag": "t-ussep"}},
            {"name": "Lux", "version": "6.0", "optional": false, "domainName": SSE,
             "source": {"type": "nexus", "modId": 43158, "fileId": 33, "updatePolicy": "prefer", "logicalFilename": "Lux Main"},
             "hashes": [{"path": "Lux.esp", "md5": "x"}]},
            {"name": "Lux Via", "version": "1.0", "optional": false, "domainName": SSE,
             "source": {"type": "nexus", "modId": 4, "fileId": 44, "logicalFilename": "Lux Via Main", "fileExpression": "luxvia-44", "tag": "t-luxvia"},
             "patches": {"LuxVia.esp": "DEADBEEF"}},
            {"name": "Grass LOD", "version": "1", "optional": false, "domainName": SSE,
             "source": {"type": "bundle", "fileExpression": "Bundled - Grass LOD v1", "tag": "t-grass"}},
            {"name": "LL Mod", "version": "1", "optional": false, "domainName": SSE,
             "source": {"type": "browse", "url": "https://www.loverslab.com/files/file/1-ll/", "instructions": "Скачайте основной файл."}},
            {"name": "Optional Tweaks", "version": "1", "optional": true, "domainName": SSE,
             "source": {"type": "nexus", "modId": 6, "fileId": 66, "tag": "t-opt"}},
            {"name": "Name: Bad/Chars?", "version": "1", "optional": false, "domainName": SSE,
             "source": {"type": "direct", "url": "https://example.com/f.7z"}}
        ],
        "modRules": [
            // Lux Via above SKSE Core.
            {"type": "before", "source": {"tag": "t-luxvia"}, "reference": {"fileMD5": MD5_SKSE}},
            // Lux before Lux Via …
            {"type": "before", "source": {"repo": {"repository": "nexus", "gameId": SSE, "modId": "43158", "fileId": "33"}}, "reference": {"logicalFileName": "Lux Via Main"}},
            // … and Lux after Lux Via: a cycle.
            {"type": "after", "source": {"logicalFileName": "lux main"}, "reference": {"fileExpression": "LUXVIA-44"}},
            // USSEP after the bundled grass.
            {"type": "after", "source": {"tag": "t-ussep"}, "reference": {"tag": "t-grass"}},
            // The optional mod (left out by default) and a mod nobody has: skipped.
            {"type": "before", "source": {"tag": "t-opt"}, "reference": {"tag": "t-ussep"}},
            {"type": "after", "source": {"tag": "t-ussep"}, "reference": {"tag": "t-nobody"}},
            // Not about the order.
            {"type": "requires", "source": {"tag": "t-ussep"}, "reference": {"tag": "t-skse"}}
        ],
        "plugins": [{"name": "Skyrim.esm"}, {"name": "Unofficial Skyrim Special Edition Patch.esp"}, {"name": "Lux.esp", "enabled": false}, {"name": "LuxVia.esp", "enabled": true}],
        "pluginRules": {"plugins": [{"name": "Lux.esp", "after": ["Unofficial Skyrim Special Edition Patch.esp"]}], "groups": []},
        "collectionConfig": {"recommendNewProfile": true, "excludePluginRules": false}
    })
}

/// The collection's archive: a zip (named `.7z` by Nexus's link; the reader goes by the content).
fn archive() -> Vec<u8> {
    archive_padded(0)
}

/// [`archive`] with `pad` more bytes stored under `patches\` (a slow download to cancel).
fn archive_padded(pad: usize) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut add = |name: &str, data: &[u8]| {
            w.start_file(name, o).unwrap();
            w.write_all(data).unwrap();
        };
        add("collection.json", serde_json::to_string_pretty(&collection_json()).unwrap().as_bytes());
        add("bundled/Bundled - Grass LOD v1/textures/terrain/grass.dds", b"DDS grass");
        add("bundled/Bundled - Grass LOD v1/meshes/x.nif", b"nif");
        add("INI Tweaks/Северная классика [Skyrim].ini", b"[Grass]\r\nbAllowCreateGrass=1\r\n");
        add("INI Tweaks/(optional).Тени дальше [SkyrimPrefs].ini", b"[Display]\r\nfShadowDistance=8000\r\n");
        add("patches/Lux Via/LuxVia.esp.diff", b"BSDIFF40");
        if pad > 0 {
            let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            w.start_file("patches/Lux Via/big.diff", stored).unwrap();
            w.write_all(&(0..pad).map(|i| (i % 251) as u8).collect::<Vec<u8>>()).unwrap();
        }
        w.finish().unwrap();
    }
    buf.into_inner()
}

fn mock_collection(data: Vec<u8>) -> MockCollection {
    let mut c = MockCollection::new(SSE, "tckf0m", "Северная классика", "Iskra", 12, data);
    c.mods = 7;
    c.optional_mods = 1;
    c.install_notes = Some("Ставьте на чистую игру.".into());
    c.statuses.insert(3, "retracted".into());
    c
}

fn opts(link: &str, revision: u32, optional: CollectionOptional) -> CollectionImportOptions {
    CollectionImportOptions { link: link.into(), revision, optional }
}

/// The build's own folders, to prove they stay as they were.
type Tree = BTreeMap<String, (u64, u64, Vec<u8>)>;

fn build_state(f: &Fake) -> Vec<Tree> {
    [f.mods.clone(), f.inst.join("profiles"), f.inst.join("downloads"), f.inst.join("overwrite")]
        .iter()
        .map(|d| if d.is_dir() { tree(d) } else { BTreeMap::new() })
        .collect()
}

#[test]
fn the_card_of_a_collection_by_every_link_without_a_key() {
    let f = fake_instance("coll-info");
    let server = MockServer::start(MockConfig::default());
    server.add_collection(mock_collection(archive()));
    let mut adult = MockCollection::new(SSE, "adlt18", "Ночные истории", "Velvet", 4, Vec::new());
    adult.adult = true;
    adult.game_versions = vec!["1.6.640.0".into()];
    server.add_collection(adult);
    let target = TestTarget::new("coll-info");
    let (core, _log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    let before = build_state(&f);

    let i = core.get_collection_info(LINK).unwrap();
    assert_eq!((i.domain.as_str(), i.slug.as_str(), i.revision, i.latest_revision), (SSE, "tckf0m", 12, Some(12)));
    assert_eq!((i.status, i.name.as_str(), i.author.as_str()), (CollectionStatus::Published, "Северная классика", "Iskra"));
    assert_eq!((i.mods, i.optional_mods, i.total_bytes, i.adult), (7, 1, Some(1 << 30), false));
    assert_eq!(i.url, LINK);
    assert_eq!(i.install_notes.as_deref(), Some("Ставьте на чистую игру."));
    assert_eq!(i.game_versions, ["1.6.1170.0"]);
    assert_eq!(i.premium, None, "no key, no account check");
    // The fake game has no version: the note says so.
    assert_eq!(i.game.same, None);
    // Every kind of link.
    for (link, rev) in [
        ("https://next.nexusmods.com/skyrimspecialedition/collections/tckf0m", 12),
        ("https://www.nexusmods.com/games/skyrimspecialedition/collections/tckf0m/revisions/10", 10),
        ("nxm://skyrimspecialedition/collections/tckf0m/revisions/latest", 12),
        ("nxm://skyrimspecialedition/collections/tckf0m/revisions/11", 11),
        ("tckf0m", 12),
    ] {
        let i = core.get_collection_info(link).unwrap();
        assert_eq!((i.revision, i.latest_revision), (rev, Some(12)), "{link}");
    }
    let r3 = core.get_collection_info("nxm://skyrimspecialedition/collections/tckf0m/revisions/3").unwrap();
    assert_eq!(r3.status, CollectionStatus::Retracted);
    let a = core.get_collection_info("adlt18").unwrap();
    assert!(a.adult);
    assert_eq!(a.game.note, Some("Версия вашей игры не определена: сверить с коллекцией (1.6.640) нельзя.".into()));
    // Refusals.
    assert_eq!(core.get_collection_info("просто текст").unwrap_err().0, NOT_COLLECTION);
    assert_eq!(
        core.get_collection_info("https://www.nexusmods.com/games/fallout4/collections/qwe123").unwrap_err().0,
        "Это коллекция другой игры (fallout4). DXMod открывает коллекции Skyrim Special Edition."
    );
    assert_eq!(core.get_collection_info("nope00").unwrap_err().0, "Коллекция «nope00» не найдена на Nexus. Проверьте ссылку.");
    assert_eq!(
        core.get_collection_info("https://www.nexusmods.com/games/skyrimspecialedition/collections/tckf0m/revisions/13").unwrap_err().0,
        "У коллекции «Северная классика» нет ревизии 13."
    );
    // No key went with any request, and never viewAdultContent.
    let log = server.requests();
    assert!(!log.is_empty() && log.iter().all(|r| r.path == "/v2/graphql" && !r.had_api_key && !r.body.contains("viewAdultContent")));
    // Nothing was written.
    assert_eq!(build_state(&f), before);
    assert!(!f.inst.join(r"dxmod\collections").exists());
    // Nexus gone.
    drop(server);
    assert_eq!(core.get_collection_info(LINK).unwrap_err().0, OFFLINE);
    drop(core);
    cleanup(&f);
}

#[test]
fn an_import_makes_a_recipe_that_d1_reads_and_plans() {
    let f = fake_instance("coll-import");
    let server = MockServer::start(MockConfig::default());
    server.add_collection(mock_collection(archive()));
    let target = TestTarget::new("coll-import");
    let (core, log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    let before = build_state(&f);

    // No key: refused before anything is asked or written.
    assert_eq!(core.import_collection(&opts(LINK, 12, CollectionOptional::None)).unwrap_err().0, NO_KEY);
    assert!(server.requests().is_empty());
    assert!(!core.set_nexus_api_key(KEY).unwrap().is_premium);

    let r = core.import_collection(&opts(LINK, 12, CollectionOptional::None)).unwrap();
    let dir = f.inst.join(r"dxmod\collections\tckf0m-r12");
    assert_eq!(r.recipe, dir.join("Северная классика.dxrecipe").display().to_string());
    assert_eq!(r.archive, dir.join("collection.7z").display().to_string());
    assert_eq!(fs::read(&r.archive).unwrap(), archive());
    assert_eq!((r.info.revision, r.info.premium), (12, Some(false)));
    // Only the archive and the recipe are left: no work folder, no unpacked files.
    let mut names: Vec<String> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["collection.7z", "Северная классика.dxrecipe"]);
    assert_eq!(fs::read_dir(f.inst.join(r"dxmod\collections")).unwrap().count(), 1);
    let c = &r.converted;
    assert_eq!((c.mods, c.nexus, c.bundled, c.manual, c.fomod_choices, c.optional_left_out), (7, 4, 1, 2, 1, 1));
    // 4 rules matched, the cycle's later one dropped: 3 used for the order.
    assert_eq!((c.plugins, c.rules, c.rules_skipped), (4, 3, 2));
    // The later rule of the cycle (Lux after Lux Via) is the one dropped; the cycle starts with it.
    assert_eq!(c.cycles, vec![vec!["Lux Via".to_string(), "Lux".to_string()]]);
    assert_eq!(c.ini_tweaks, ["(optional).Тени дальше [SkyrimPrefs].ini", "Северная классика [Skyrim].ini"]);
    // E4 does patches, author's lists and policies: nothing is left for later.
    assert!(c.later.is_empty(), "{:?}", c.later);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    // The task ended done, naming the recipe.
    let tasks: Vec<Value> = log.lock().unwrap().iter().filter(|(n, _)| n == EV_TASKS).map(|(_, v)| v.clone()).collect();
    let ours: Vec<&Value> = tasks.iter().flat_map(|v| v.as_array().into_iter().flatten()).filter(|t| t["id"] == TASK).collect();
    let end = ours.last().unwrap();
    assert_eq!((&end["outcome"], end["detail"].as_str()), (&serde_json::to_value(TaskOutcome::Done).unwrap(), Some(r.recipe.as_str())));

    // The recipe as D1 reads it.
    let file = read::read(Path::new(&r.recipe), &|_, _| {}).unwrap();
    let names: Vec<&str> = file.lines.iter().map(|l| l.name.as_str()).collect();
    // Lux Via above SKSE Core; the cycle keeps «Lux before Lux Via»; USSEP below the grass.
    assert_eq!(
        names,
        ["Коллекция «Северная классика»_separator", "Lux", "Lux Via", "SKSE Core", "Grass LOD", "USSEP", "LL Mod", "Name_ Bad_Chars_"]
    );
    assert!(file.lines[0].separator);
    let line = |n: &str| file.lines.iter().find(|l| l.name == n).unwrap();
    assert!(matches!(
        &line("SKSE Core").source,
        Source::Nexus { mod_id: 30379, file_id: Some(1001), version: Some(v), size: Some(1000), md5: Some(m), .. } if v == "2.2.6" && m == MD5_SKSE
    ));
    assert!(matches!(&line("USSEP").source, Source::Nexus { mod_id: 266, file_id: Some(2660), policy: read::Policy::Latest, .. }));
    // «prefer» with the author's list: the exact file (the list is of it).
    assert!(matches!(&line("Lux").source, Source::Nexus { policy: read::Policy::Exact, .. }));
    assert_eq!(line("Lux").hashes, [read::HashIn { path: "Lux.esp".into(), md5: Some("x".into()), xxh64: None }]);
    assert!(matches!(&line("SKSE Core").source, Source::Nexus { policy: read::Policy::Exact, .. }));
    // The patches of «Lux Via»: the CRC as written, the .diff carried.
    assert_eq!(
        line("Lux Via").patches,
        [read::PatchIn { path: "LuxVia.esp".into(), crc32: "DEADBEEF".into(), diff: Some("files/patches/Lux Via/LuxVia.esp.diff".into()) }]
    );
    assert!(line("SKSE Core").patches.is_empty() && line("SKSE Core").hashes.is_empty());
    let fomod = line("SKSE Core").fomod.clone().unwrap();
    assert_eq!(fomod.steps.len(), 2);
    assert_eq!((fomod.steps[0].step.as_str(), fomod.steps[0].group.as_str(), fomod.steps[0].options.clone()), ("Выбор", "Версия", vec!["AE".to_string()]));
    let Source::Bundle { files, bytes, .. } = &line("Grass LOD").source else { panic!() };
    let mut rels: Vec<&str> = files.iter().map(|b| b.rel.as_str()).collect();
    rels.sort();
    assert_eq!((rels, *bytes), (vec!["meshes/x.nif", "textures/terrain/grass.dds"], 12));
    assert!(matches!(
        &line("LL Mod").source,
        Source::Manual { url: Some(u), instructions: Some(i), .. } if u == "https://www.loverslab.com/files/file/1-ll/" && i == "Скачайте основной файл."
    ));
    assert!(matches!(&line("Name_ Bad_Chars_").source, Source::Manual { url: Some(u), .. } if u == "https://example.com/f.7z"));
    assert!(file.lines.iter().all(|l| l.enabled));
    assert_eq!(file.json.plugins.loadorder.len(), 4);
    assert_eq!(file.json.plugins.active, ["Skyrim.esm", "Unofficial Skyrim Special Edition Patch.esp", "LuxVia.esp"]);
    assert_eq!((file.json.adult, file.json.game.runtime.as_deref(), file.json.version.as_str()), (Some(false), Some("1.6.1170"), "12"));
    assert!(file.readme.as_deref().is_some_and(|t| t.contains("Ставьте на чистую игру.")));
    // What schema 1 does not hold: in the zip and in `collection`.
    let mut z = zip::ZipArchive::new(fs::File::open(&r.recipe).unwrap()).unwrap();
    let mut original = String::new();
    std::io::Read::read_to_string(&mut z.by_name(COLLECTION_JSON).unwrap(), &mut original).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&original).unwrap(), collection_json());
    assert!(z.by_name(&format!("{INI_TWEAKS_PREFIX}Северная классика [Skyrim].ini")).is_ok());
    let mut diff = Vec::new();
    std::io::Read::read_to_end(&mut z.by_name("files/patches/Lux Via/LuxVia.esp.diff").unwrap(), &mut diff).unwrap();
    assert_eq!(diff, b"BSDIFF40");
    let mut rj = String::new();
    std::io::Read::read_to_string(&mut z.by_name("recipe.json").unwrap(), &mut rj).unwrap();
    let rj: Value = serde_json::from_str(&rj).unwrap();
    let coll = &rj["collection"];
    assert_eq!((coll["slug"].as_str(), coll["revision"].as_u64(), coll["optional"].as_str()), (Some("tckf0m"), Some(12), Some("none")));
    assert_eq!(coll["pluginRules"], collection_json()["pluginRules"]);
    assert_eq!(coll["iniTweaks"][0]["optional"], true);
    assert_eq!(coll["patchFiles"], 1);
    let skse = rj["mods"].as_array().unwrap().iter().find(|m| m["name"] == "SKSE Core").unwrap();
    assert_eq!(skse["fomod"]["optionIdx"], json!([[1], []]));
    assert_eq!(skse["source"]["policy"], "exact");
    let line_json = |n: &str| rj["mods"].as_array().unwrap().iter().find(|m| m["name"] == n).unwrap().clone();
    assert_eq!(line_json("USSEP")["source"]["policy"], "latest");
    assert_eq!(line_json("Lux")["source"]["policy"], "exact");
    assert_eq!(line_json("Lux")["hashes"], json!([{"path": "Lux.esp", "md5": "x"}]));
    assert_eq!(
        line_json("Lux Via")["patches"],
        json!([{"path": "LuxVia.esp", "crc32": "DEADBEEF", "diff": "files/patches/Lux Via/LuxVia.esp.diff"}])
    );
    assert!(skse.get("patches").is_none() && skse.get("hashes").is_none(), "absent when empty");
    let ll = rj["mods"].as_array().unwrap().iter().find(|m| m["name"] == "LL Mod").unwrap();
    assert_eq!(ll["source"]["instructions"], "Скачайте основной файл.");
    drop(z);

    // D1 plans it without an error.
    let plan = core
        .plan_recipe_install(&RecipeInstallOptions { path: r.recipe.clone(), profile_name: String::new(), ..Default::default() })
        .unwrap();
    let act = |n: &str| plan.rows.iter().find(|row| row.name == n).unwrap_or_else(|| panic!("{n}: {:?}", plan.rows)).action;
    assert_eq!((act("SKSE Core"), act("USSEP"), act("Grass LOD"), act("LL Mod")), (Act::Download, Act::Download, Act::Bundled, Act::Manual));
    assert!(plan.rows.iter().find(|row| row.name == "SKSE Core").unwrap().fomod);
    // The author's instructions of a manual line reach the plan (and its JSON, camelCase).
    let row = |n: &str| plan.rows.iter().find(|row| row.name == n).unwrap();
    assert_eq!(row("LL Mod").instructions.as_deref(), Some("Скачайте основной файл."));
    assert_eq!(serde_json::to_value(row("LL Mod")).unwrap()["instructions"], "Скачайте основной файл.");
    // A manual line without them (written without the field, as older recipes are): none.
    assert_eq!((act("Name_ Bad_Chars_"), row("Name_ Bad_Chars_").instructions.as_deref()), (Act::Manual, None));
    assert_eq!(row("Name_ Bad_Chars_").url.as_deref(), Some("https://example.com/f.7z"));
    assert!(plan.rows.iter().filter(|r| r.action != Act::Manual).all(|r| r.instructions.is_none()));
    assert_eq!(plan.profile.name, "Северная классика");
    assert_eq!(plan.recipe.adult, Some(false));
    let pc = plan.collection.clone().unwrap();
    assert_eq!(pc.patches, Some(crate::api::RecipePlanPatches { mods: vec!["Lux Via".into()], files: 1 }));
    // «как у автора» for Lux (its «prefer» is «exact» then); USSEP's «latest» to download.
    assert_eq!(pc.replicate, Some(vec!["Lux".to_string()]));
    assert_eq!(pc.newer, Some(crate::api::RecipePlanNewer { latest: vec!["USSEP".into()], prefer: vec![] }));

    // Optional mods taken as lines switched off: the same revision imported again replaces it.
    let r2 = core.import_collection(&opts("tckf0m", 12, CollectionOptional::All)).unwrap();
    assert_eq!((r2.converted.mods, r2.converted.optional_left_out, r2.converted.rules, r2.converted.rules_skipped), (8, 0, 4, 1));
    let file = read::read(Path::new(&r2.recipe), &|_, _| {}).unwrap();
    let opt = file.lines.iter().find(|l| l.name == "Optional Tweaks").unwrap();
    assert!(!opt.enabled);
    // It went above USSEP by its rule.
    let at = |n: &str| file.lines.iter().position(|l| l.name == n).unwrap();
    assert!(at("Optional Tweaks") < at("USSEP"));
    assert_eq!(fs::read_dir(f.inst.join(r"dxmod\collections")).unwrap().count(), 1, "replaced, no old copy left");

    // A retracted revision is refused; nothing is left of it.
    assert_eq!(core.import_collection(&opts(LINK, 3, CollectionOptional::None)).unwrap_err().0, RETRACTED);
    assert!(!f.inst.join(r"dxmod\collections\tckf0m-r3").exists());
    // Another game, not a link.
    assert_eq!(core.import_collection(&opts("x y", 1, CollectionOptional::None)).unwrap_err().0, NOT_COLLECTION);

    // The build itself is as it was.
    assert_eq!(build_state(&f), before);
    // The key never reached the download server.
    assert!(server.requests().iter().filter(|q| q.path.starts_with("/cdn/")).all(|q| !q.had_api_key));
    let _ = core.forget_nexus_api_key();
    drop(core);
    cleanup(&f);
}

#[test]
fn a_cancelled_import_leaves_nothing_and_a_second_one_waits_its_turn() {
    let f = fake_instance("coll-cancel");
    let server = MockServer::start(MockConfig { cdn_chunk: 4096, cdn_delay: Duration::from_millis(20), ..MockConfig::default() });
    // A big archive: the cancel comes while it downloads.
    server.add_collection(mock_collection(archive_padded(400_000)));
    let target = TestTarget::new("coll-cancel");
    let (core, log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    core.set_nexus_api_key(KEY).unwrap();
    let c2 = core.clone();
    let t = std::thread::spawn(move || c2.import_collection(&opts(LINK, 12, CollectionOptional::None)));
    // Wait for the download to start, then a second import is refused and the first one cancelled.
    let started = Instant::now();
    while !server.requests().iter().any(|r| r.path.starts_with("/cdn/")) {
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(core.import_collection(&opts(LINK, 12, CollectionOptional::None)).unwrap_err().0, BUSY);
    // Some of it arrives first (the task shows the bytes).
    std::thread::sleep(Duration::from_millis(600));
    core.cancel_collection_import();
    assert_eq!(t.join().unwrap().unwrap_err().0, CANCELLED);
    let root = f.inst.join(r"dxmod\collections");
    assert_eq!(fs::read_dir(&root).map(|d| d.count()).unwrap_or(0), 0, "nothing half-made is left");
    let ours: Vec<Value> = log
        .lock()
        .unwrap()
        .iter()
        .filter(|(n, _)| n == EV_TASKS)
        .flat_map(|(_, v)| v.as_array().cloned().unwrap_or_default())
        .filter(|t| t["id"] == TASK)
        .collect();
    assert_eq!(ours.last().unwrap()["outcome"], serde_json::to_value(TaskOutcome::Cancelled).unwrap());
    // The download showed its bytes.
    assert!(ours.iter().any(|t| t["detail"].as_str().is_some_and(|d| d.contains(" из ") && d.ends_with(" МБ"))), "{ours:?}");
    // A cancel before the command starts its work counts too (the ticket of the click).
    let ticket = core.collection_import_ticket();
    core.cancel_collection_import();
    assert_eq!(core.import_collection_since(&opts(LINK, 12, CollectionOptional::None), ticket).unwrap_err().0, CANCELLED);
    // And the next import runs to the end.
    server.set(|c| c.cdn_delay = Duration::ZERO);
    let r = core.import_collection(&opts(LINK, 12, CollectionOptional::None)).unwrap();
    assert!(Path::new(&r.recipe).is_file());
    assert!(fs::read_dir(&root).unwrap().flatten().all(|e| !collection::is_work_folder(&e.path())));
    let _ = core.forget_nexus_api_key();
    drop(core);
    cleanup(&f);
}

/// A zip of `entries` (names as given, `..` included: the writer does not check them).
fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            w.start_file(*name, o).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }
    buf.into_inner()
}

/// A collection.json of `mods` and `rules` (Skyrim SE).
fn small_json(mods: Value, rules: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "info": {"author": "Iskra", "name": "Малая", "domainName": SSE, "gameVersions": ["1.6.1170.0"]},
        "mods": mods,
        "modRules": rules,
        "plugins": []
    }))
    .unwrap()
}

/// An open fake build with the key set and a mock Nexus.
struct Setup {
    f: Fake,
    server: MockServer,
    core: Arc<Core>,
    _target: TestTarget,
}

impl Setup {
    fn new(tag: &str) -> Setup {
        let f = fake_instance(tag);
        let server = MockServer::start(MockConfig::default());
        let target = TestTarget::new(tag);
        let (core, _log) = open(&f);
        core.nexus.use_test_server(&server.api_base, &target.0);
        core.set_nexus_api_key(KEY).unwrap();
        Setup { f, server, core, _target: target }
    }

    /// Imports `tckf0m` r12 whose archive is `data`.
    fn import(&self, data: Vec<u8>) -> crate::error::AppResult<crate::api::CollectionImport> {
        self.server.add_collection(mock_collection(data));
        self.core.import_collection(&opts(LINK, 12, CollectionOptional::None))
    }

    fn root(&self) -> PathBuf {
        self.f.inst.join(r"dxmod\collections")
    }

    /// The names inside `dxmod\collections`.
    fn left(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.root())
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    fn end(self) {
        let _ = self.core.forget_nexus_api_key();
        drop(self.core);
        cleanup(&self.f);
    }
}

/// Every file under `dir`, relative, `/` separators.
fn files_under(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = tree(dir).into_keys().map(|k| k.replace('\\', "/")).collect();
    out.sort();
    out
}

#[test]
fn a_bundle_name_with_dots_or_slashes_stays_inside_the_recipe() {
    let s = Setup::new("coll-bundle-names");
    let before = build_state(&s.f);
    let mods = json!([
        {"name": "Fine", "source": {"type": "bundle", "fileExpression": "Fine"}},
        {"name": "Up", "source": {"type": "bundle", "fileExpression": "../INI Tweaks"}},
        {"name": "Dots", "source": {"type": "bundle", "fileExpression": ".."}},
        {"name": "Slash", "source": {"type": "bundle", "fileExpression": "Fine/sub"}},
        {"name": "Back", "source": {"type": "bundle", "fileExpression": "..\\..\\dxmod"}},
        {"name": "Abs", "source": {"type": "bundle", "fileExpression": "C:\\Windows"}}
    ]);
    let data = zip_of(&[
        ("collection.json", &small_json(mods, json!([]))),
        ("bundled/Fine/a.txt", b"a"),
        ("bundled/Fine/sub/b.txt", b"b"),
        ("INI Tweaks/t [Skyrim].ini", b"[x]\r\n"),
    ]);
    let r = s.import(data).unwrap();
    // The five others carry no files: their folder is not taken from outside `bundled\`.
    assert_eq!(r.warnings.len(), 5, "{:?}", r.warnings);
    for n in ["Up", "Dots", "Slash", "Back", "Abs"] {
        assert!(r.warnings.iter().any(|w| w.contains(&format!("«{n}»"))), "{n}: {:?}", r.warnings);
    }
    let file = read::read(Path::new(&r.recipe), &|_, _| {}).unwrap();
    let files_of = |n: &str| match &file.lines.iter().find(|l| l.name == n).unwrap().source {
        Source::Bundle { files, .. } => {
            let mut v: Vec<String> = files.iter().map(|f| f.rel.clone()).collect();
            v.sort();
            v
        }
        other => panic!("{n}: {other:?}"),
    };
    assert_eq!(files_of("Fine"), ["a.txt", "sub/b.txt"]);
    for n in ["Up", "Dots", "Slash", "Back", "Abs"] {
        assert!(files_of(n).is_empty(), "{n}");
    }
    // Every name in the recipe's zip is a plain relative one under its own prefix.
    let mut z = zip::ZipArchive::new(fs::File::open(&r.recipe).unwrap()).unwrap();
    for i in 0..z.len() {
        let n = z.by_index(i).unwrap().name().unwrap().into_owned();
        assert!(!n.split(['/', '\\']).any(|p| p == ".."), "{n}");
        assert!(!n.starts_with('/') && !n.contains(':'), "{n}");
    }
    drop(z);
    // Only the collection's folder; the build as it was.
    assert_eq!(s.left(), ["tckf0m-r12"]);
    assert_eq!(build_state(&s.f), before);
    s.end();
}

#[test]
fn an_archive_entry_with_dot_dot_is_refused_and_nothing_lands_outside() {
    let s = Setup::new("coll-zip-slip");
    let before = build_state(&s.f);
    let dxmod_before = files_under(&s.f.inst.join("dxmod"));
    let mods = json!([{"name": "Fine", "source": {"type": "bundle", "fileExpression": "Fine"}}]);
    let json_bytes = small_json(mods, json!([]));
    for evil in ["bundled/../x.txt", "bundled/../../escaped.txt", "INI Tweaks/../../../y.txt", "bundled\\..\\..\\z.txt"] {
        let data = zip_of(&[("collection.json", &json_bytes), ("bundled/Fine/a.txt", b"a"), (evil, b"EVIL")]);
        let e = s.import(data).unwrap_err().0;
        assert!(e.starts_with("Архив коллекции"), "{evil}: {e}");
        // Nothing half-made, nothing written anywhere around.
        assert_eq!(s.left(), Vec::<String>::new(), "{evil}");
        for name in ["x.txt", "escaped.txt", "y.txt", "z.txt"] {
            for dir in [s.root(), s.f.inst.join("dxmod"), s.f.inst.clone(), s.f.inst.parent().unwrap().to_path_buf()] {
                assert!(!dir.join(name).exists(), "{evil}: {}", dir.join(name).display());
            }
        }
    }
    // Only the (empty) folder of collections is new in `dxmod`.
    let mut now = files_under(&s.f.inst.join("dxmod"));
    now.retain(|n| n != "collections");
    assert_eq!(now, dxmod_before);
    assert_eq!(build_state(&s.f), before);
    s.end();
}

#[test]
fn a_broken_collection_json_is_said_in_russian_and_leaves_nothing() {
    let s = Setup::new("coll-broken-json");
    let before = build_state(&s.f);
    let no_mods = "Архив коллекции повреждён: в collection.json нет списка модов.";
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (serde_json::to_vec(&json!({"info": {"name": "x"}, "modRules": []})).unwrap(), no_mods),
        (serde_json::to_vec(&json!({"info": {"name": "x"}, "mods": {"a": 1}})).unwrap(), no_mods),
        (serde_json::to_vec(&json!({"info": {"name": "x"}, "mods": "many"})).unwrap(), no_mods),
        (serde_json::to_vec(&json!([{"name": "a"}])).unwrap(), no_mods),
        (b"\"just text\"".to_vec(), no_mods),
        (b"{\"mods\": [".to_vec(), "Архив коллекции повреждён: collection.json не читается"),
    ];
    for (body, want) in cases {
        let e = s.import(zip_of(&[("collection.json", &body), ("bundled/Fine/a.txt", b"a")])).unwrap_err().0;
        assert!(e.starts_with(want), "{}: {e}", String::from_utf8_lossy(&body));
        assert_eq!(s.left(), Vec::<String>::new(), "{}", String::from_utf8_lossy(&body));
    }
    // No collection.json at all.
    assert_eq!(s.import(zip_of(&[("bundled/Fine/a.txt", b"a")])).unwrap_err().0, collection::NO_JSON);
    assert_eq!(s.left(), Vec::<String>::new());
    assert_eq!(build_state(&s.f), before);
    s.end();
}

#[test]
fn two_mods_of_one_name_get_two_folders_and_their_own_rules() {
    let s = Setup::new("coll-same-name");
    let mods = json!([
        {"name": "Same Name", "version": "1", "source": {"type": "nexus", "modId": 10, "fileId": 100, "tag": "t-a", "logicalFilename": "Same A"}},
        {"name": "same name", "version": "2", "source": {"type": "nexus", "modId": 20, "fileId": 200, "tag": "t-b", "logicalFilename": "Same B"}},
        {"name": "Other", "version": "1", "source": {"type": "nexus", "modId": 30, "fileId": 300, "tag": "t-c"}}
    ]);
    let rules = json!([
        // The second «Same Name» above the first; the first after «Other».
        {"type": "before", "source": {"tag": "t-b"}, "reference": {"tag": "t-a"}},
        {"type": "after", "source": {"logicalFileName": "Same A"}, "reference": {"tag": "t-c"}}
    ]);
    let r = s.import(zip_of(&[("collection.json", &small_json(mods, rules))])).unwrap();
    assert_eq!((r.converted.mods, r.converted.rules, r.converted.rules_skipped), (3, 2, 0));
    assert!(r.converted.cycles.is_empty());
    let file = read::read(Path::new(&r.recipe), &|_, _| {}).unwrap();
    let names: Vec<&str> = file.lines.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Коллекция «Малая»_separator", "same name (2)", "Other", "Same Name"]);
    let id_of = |n: &str| match &file.lines.iter().find(|l| l.name == n).unwrap().source {
        Source::Nexus { mod_id, .. } => *mod_id,
        other => panic!("{n}: {other:?}"),
    };
    assert_eq!((id_of("Same Name"), id_of("same name (2)")), (10, 20));
    // D1 plans two folders.
    let plan = s
        .core
        .plan_recipe_install(&RecipeInstallOptions { path: r.recipe.clone(), profile_name: String::new(), ..Default::default() })
        .unwrap();
    let folders: Vec<&str> = plan.rows.iter().filter(|r| r.action != Act::Separator).map(|r| r.folder.as_str()).collect();
    assert_eq!(folders, ["same name (2)", "Other", "Same Name"]);
    s.end();
}

#[test]
fn a_real_7z_collection_archive_is_read() {
    let s = Setup::new("coll-7z");
    let dir = s.f.inst.parent().unwrap().join("coll-7z-src");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("collection.7z");
    // Patches: one under a name the archive reader repairs («Nexus: One» → «Nexus_ One»), in
    // another case and with `\`; one the archive lacks; one leading out of the mod.
    let mods = json!([
        {"name": "Grass", "source": {"type": "bundle", "fileExpression": "Bundled - Grass"}},
        {"name": "Nexus: One", "version": "1", "source": {"type": "nexus", "modId": 5, "fileId": 55, "tag": "t-n"},
         "patches": {"Meshes\\A.nif": "0000abcd", "b.esp": "1234ABCD", "..\\evil.esp": "00000001"}}
    ]);
    let json_bytes = small_json(mods, json!([]));
    {
        let mut w = sevenz_rust2::ArchiveWriter::create(&path).unwrap();
        let entries: [(&str, &[u8]); 5] = [
            ("collection.json", &json_bytes),
            ("bundled/Bundled - Grass/textures/grass.dds", b"DDS grass"),
            ("INI Tweaks/Малая [Skyrim].ini", b"[Grass]\r\n"),
            ("patches/x.diff", b"BSDIFF40"),
            ("patches/Nexus: One/meshes/a.NIF.diff", b"BSDIFF40 a"),
        ];
        for (n, d) in entries {
            w.push_archive_entry(sevenz_rust2::ArchiveEntry::new_file(n), Some(d)).unwrap();
        }
        w.finish().unwrap();
    }
    let data = fs::read(&path).unwrap();
    assert_eq!(&data[..6], b"7z\xBC\xAF\x27\x1C");
    let r = s.import(data.clone()).unwrap();
    assert_eq!(fs::read(&r.archive).unwrap(), data);
    assert_eq!((r.converted.mods, r.converted.bundled, r.converted.nexus), (2, 1, 1));
    assert_eq!(r.converted.ini_tweaks, ["Малая [Skyrim].ini"]);
    assert_eq!(r.warnings, ["В архиве коллекции нет файлов патчей: 2 — эти патчи при установке не применятся."]);
    let file = read::read(Path::new(&r.recipe), &|_, _| {}).unwrap();
    let Source::Bundle { files, bytes, .. } = &file.lines.iter().find(|l| l.name == "Grass").unwrap().source else { panic!() };
    assert_eq!((files.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(), *bytes), (vec!["textures/grass.dds"], 9));
    let one = file.lines.iter().find(|l| l.name == "Nexus_ One").unwrap();
    let got: Vec<(&str, &str, Option<&str>)> = one.patches.iter().map(|p| (p.path.as_str(), p.crc32.as_str(), p.diff.as_deref())).collect();
    assert_eq!(
        got,
        [
            ("..\\evil.esp", "00000001", None),
            ("Meshes\\A.nif", "0000ABCD", Some("files/patches/Nexus_ One/Meshes/A.nif.diff")),
            ("b.esp", "1234ABCD", None),
        ]
    );
    let mut z = zip::ZipArchive::new(fs::File::open(&r.recipe).unwrap()).unwrap();
    let mut diff = Vec::new();
    std::io::Read::read_to_end(&mut z.by_name("files/patches/Nexus_ One/Meshes/A.nif.diff").unwrap(), &mut diff).unwrap();
    assert_eq!(diff, b"BSDIFF40 a");
    drop(z);
    assert_eq!(s.left(), ["tckf0m-r12"]);
    let _ = fs::remove_dir_all(&dir);
    s.end();
}

#[test]
fn an_import_sweeps_the_work_folders_earlier_imports_left() {
    let s = Setup::new("coll-sweep");
    let root = s.root();
    fs::create_dir_all(&root).unwrap();
    let me = std::process::id();
    // A live process of another «DXMod»: its folder stays.
    let mut other = std::process::Command::new("cmd")
        .arg("/q")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mk = |name: &str| {
        let d = root.join(name);
        fs::create_dir_all(d.join("unpacked")).unwrap();
        fs::write(d.join("unpacked").join("f.txt"), b"x").unwrap();
        d
    };
    let left_by_me = mk(&format!(".tckf0m-r12.dxmod-tmp.{me}.900"));
    let old_copy = mk(&format!(".tckf0m-r11.dxmod-old.{me}.901"));
    let dead = mk(".tckf0m-r10.dxmod-tmp.4294967290.3");
    let no_pid = mk(".tckf0m-r9.dxmod-tmp.x");
    let running = mk(&format!(".abc-r1.dxmod-tmp.{}.0", other.id()));
    let kept_dir = mk("abc-r1");
    let hidden_other = mk(".something-else");
    // A file named like a work folder, and a work folder outside `collections`: not touched.
    let file_like = root.join(".z-r1.dxmod-tmp.1.1");
    fs::write(&file_like, b"file").unwrap();
    let outside = s.f.inst.join(format!(r"dxmod\.tckf0m-r12.dxmod-tmp.{me}.902"));
    fs::create_dir_all(&outside).unwrap();

    // The import sweeps before its own work folder is made.
    s.server.add_collection(mock_collection(archive()));
    let r = s.core.import_collection(&opts(LINK, 12, CollectionOptional::None)).unwrap();
    for gone in [&left_by_me, &old_copy, &dead, &no_pid] {
        assert!(!gone.exists(), "{}", gone.display());
    }
    for kept in [&running, &kept_dir, &hidden_other, &file_like, &outside] {
        assert!(kept.exists(), "{}", kept.display());
    }
    assert!(Path::new(&r.recipe).is_file());
    // The running one goes once its process has ended.
    other.kill().unwrap();
    other.wait().unwrap();
    assert_eq!(collection::sweep_work_folders(&root), 1);
    assert!(!running.exists());
    assert!(kept_dir.exists() && hidden_other.exists() && file_like.exists());
    let _ = fs::remove_dir_all(&outside);
    s.end();
}
