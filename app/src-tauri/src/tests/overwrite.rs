//! MO2 parity, part 2 on synthetic instances: Overwrite listed (kinds, owners by priority, the
//! program that wrote a folder, hidden entries left out, the 2000 limit), a mod made of chosen
//! files and of all of them (the tree moved, emptied folders removed, the root kept, the place,
//! switched on, a taken name skipped), files put back into their mods (the mod's copy kept in
//! `dxmod\replaced`, files without an owner left), Overwrite cleared into `dxmod\replaced`, the
//! refusals (MO2 running, «Охотник», a taken name, a path leaving Overwrite); hidden files
//! (hide / show / list, a file and a folder, a clash skipped, `..` refused, the conflict index,
//! «Данные» and the plugin list leave them out, «Склад без дублей» keeps the hard link's name).

use super::*;

use crate::api::{TimelineEvent, TimelineQuery};
use crate::dedup::model::{CheckOpts, DedupPlanOptions, DedupTarget};
use crate::listedit::hidden::{self, HiddenItem};
use crate::listedit::overwrite::{self, OverwriteKind as K, owner_of};
use crate::uninstall::GONE;

fn events(core: &Core) -> Vec<TimelineEvent> {
    core.list_timeline(&TimelineQuery { limit: 1000, before: None }).unwrap()
}

fn ow(f: &Fake) -> PathBuf {
    f.inst.join("overwrite")
}

/// Writes `rel` into Overwrite, written `mins` minutes after a fixed moment.
fn put(f: &Fake, rel: &str, data: &str, mins: u64) {
    let p = ow(f).join(rel);
    write(&p, data);
    let t = std::time::UNIX_EPOCH + Duration::from_secs(1_790_000_000 + mins * 60);
    fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap()
}

fn row(core: &Core, name: &str) -> crate::api::ModRow {
    core.list_mods().unwrap().into_iter().find(|m| m.name == name).unwrap()
}

fn item(mod_id: u32, path: &str) -> HiddenItem {
    HiddenItem { mod_id: i64::from(mod_id), path: path.into() }
}

fn paths(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// The single folder `dxmod\replaced\<prefix>-…` (exact spelling).
fn replaced_dirs(f: &Fake, prefix: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(f.inst.join(r"dxmod\replaced"))
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(&format!("{prefix}-2")))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn overwrite_is_listed_with_kinds_owners_tools_and_a_limit() {
    let f = fake_instance("ow-list");
    write(&f.mods.join(r"Off Mod\textures\only_off.txt"), "off only");
    let hkx = "h".repeat(5000);
    let files: [(&str, &str); 9] = [
        (r"textures\a.txt", "ow a"),
        (r"textures\only_base.txt", "ow base"),
        (r"textures\only_off.txt", "ow off"),
        (r"SKSE\Plugins\ConsoleUtilSSE.log", "log"),
        (r"SKSE\Plugins\StorageUtilData\MCM.json", "{}"),
        (r"MCM\Settings\SkyUI_SE.ini", "[x]"),
        (r"meshes\actors\character\behaviors\0_master.hkx", hkx.as_str()),
        (r"Pandora_Engine\PreviousOutput.txt", "prev"),
        (r"CalienteTools\BodySlide\SliderPresets\Мой пресет.xml", "<x/>"),
    ];
    for (i, (rel, data)) in files.iter().enumerate() {
        put(&f, rel, data, i as u64 + 1);
    }
    // Hidden entries (a file, a folder) are left out.
    put(&f, r"textures\x.dds.mohidden", "hidden", 20);
    put(&f, r"Скрытая.MOHIDDEN\a.txt", "hidden folder", 21);
    let (core, _log) = open(&f);
    let info = core.get_overwrite().unwrap();
    assert_eq!(info.files, 9);
    assert_eq!(info.bytes, files.iter().map(|(_, d)| d.len() as u64).sum::<u64>());
    assert!(!info.truncated);
    let order: Vec<&str> = info.entries.iter().map(|e| e.path.as_str()).collect();
    let mut newest_first: Vec<&str> = files.iter().map(|(r, _)| *r).collect();
    newest_first.reverse();
    assert_eq!(order, newest_first, "newest first");
    let e = |p: &str| info.entries.iter().find(|e| e.path == p).unwrap().clone();
    // The owner: the highest-priority ENABLED mod with the path (Patch Mod beats Base Mod; Off
    // Mod is switched off).
    assert_eq!((e(r"textures\a.txt").kind, e(r"textures\a.txt").owner.as_deref()), (K::Other, Some("Patch Mod")));
    assert_eq!(e(r"textures\only_base.txt").owner.as_deref(), Some("Base Mod"));
    assert_eq!(e(r"textures\only_off.txt").owner, None);
    assert_eq!(e(r"SKSE\Plugins\ConsoleUtilSSE.log").kind, K::Log);
    assert_eq!(e(r"SKSE\Plugins\StorageUtilData\MCM.json").kind, K::SaveData);
    assert_eq!(e(r"MCM\Settings\SkyUI_SE.ini").kind, K::Settings);
    assert_eq!(e(r"meshes\actors\character\behaviors\0_master.hkx").kind, K::Generated);
    assert_eq!(e(r"CalienteTools\BodySlide\SliderPresets\Мой пресет.xml").kind, K::Settings);
    let first = e(r"textures\a.txt");
    assert_eq!(first.bytes, 4);
    assert!(chrono::DateTime::parse_from_rfc3339(&first.modified).is_ok(), "{}", first.modified);
    // Top folders, biggest first, with the program that likely wrote them.
    let folders: Vec<(&str, usize, u64, Option<&str>)> =
        info.folders.iter().map(|x| (x.folder.as_str(), x.files, x.bytes, x.tool.as_deref())).collect();
    assert_eq!(
        folders,
        [
            ("meshes", 1, 5000, Some("Pandora")),
            ("textures", 3, 17, None),
            ("SKSE", 2, 5, Some(overwrite::GAME)),
            ("CalienteTools", 1, 4, Some("BodySlide")),
            ("Pandora_Engine", 1, 4, Some("Pandora")),
            ("MCM", 1, 3, Some(overwrite::GAME)),
        ]
    );
    // The contract's shape.
    let v = serde_json::to_value(&info).unwrap();
    for k in ["files", "bytes", "folders", "entries", "truncated"] {
        assert!(v.get(k).is_some(), "{k}");
    }
    let saves = v["entries"].as_array().unwrap().iter().find(|x| x["path"] == r"SKSE\Plugins\StorageUtilData\MCM.json").unwrap();
    assert_eq!((saves["kind"].as_str(), saves["owner"].is_null()), (Some("save-data"), true));
    assert!(saves.get("modified").is_some() && v["folders"][0].get("tool").is_some());
    // At most 2000 entries; `files` counts them all.
    for i in 0..2000 {
        write(&ow(&f).join(format!(r"CellOffsets\c{i}.fco")), "c");
    }
    let info = core.get_overwrite().unwrap();
    assert_eq!((info.files, info.entries.len(), info.truncated), (2009, overwrite::ENTRIES_MAX, true));
    assert!(info.entries.iter().all(|e| e.path.starts_with("CellOffsets") && e.kind == K::Cache), "the newest");
    let cells = info.folders.iter().find(|x| x.folder == "CellOffsets").unwrap();
    assert_eq!((cells.files, cells.tool.as_deref()), (2000, Some(overwrite::GAME)));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn a_mod_is_made_of_chosen_files_and_of_all_of_them() {
    let f = fake_instance("ow-create");
    put(&f, r"SKSE\Plugins\ConsoleUtilSSE.log", "log", 1);
    put(&f, r"SKSE\Plugins\StorageUtilData\MCM.json", "{}", 2);
    put(&f, r"SKSE\Plugins\StorageUtilData\Деталь\b.json", "b", 3);
    put(&f, r"MCM\Settings\SkyUI_SE.ini", "[x]", 4);
    put(&f, r"textures\a.txt", "ow a", 5);
    put(&f, "meta.ini", "[General]\r\n", 6);
    put(&f, r"textures\x.dds.mohidden", "hidden", 7);
    let (core, _log) = open(&f);
    let before = events(&core).len();
    let ow_before = tree(&ow(&f));
    let mods_before = tree(&f.mods);
    let base_priority = row(&core, "Base Mod").priority;

    // Refusals: nothing changes, nothing is recorded.
    let one = |v: &[&str]| Some(paths(v));
    for (name, chosen, said) in [
        ("base MOD", None, "Мод «base MOD» уже есть: в папке mods есть папка с таким именем".to_string()),
        ("Новый", one(&[]), overwrite::NOTHING_SELECTED.to_string()),
        ("Новый", one(&["нет такого"]), "Выбранных файлов уже нет в Overwrite (нет такого) — обновите список.".to_string()),
        ("a:b", None, crate::listedit::names::FORBIDDEN.to_string()),
    ] {
        assert_eq!(core.create_mod_from_overwrite(name, chosen.as_deref(), None).unwrap_err().0, said, "{name}");
    }
    for bad in [r"..\Base Mod", r"SKSE\..\..\x", "C:\\Windows"] {
        let e = core.create_mod_from_overwrite("Новый", Some(&paths(&[bad])), None).unwrap_err().0;
        assert!(e.contains("за пределы Overwrite"), "{bad}: {e}");
    }
    assert_eq!(tree(&ow(&f)), ow_before);
    assert_eq!(tree(&f.mods), mods_before);
    assert_eq!(events(&core).len(), before, "a refusal records nothing");

    // Chosen: a folder and a file (any slashes), in front of Base Mod; a path that is not there is
    // skipped and named.
    let chosen = paths(&[r"SKSE\Plugins\StorageUtilData", "MCM/Settings/SkyUI_SE.ini", "нет.txt"]);
    let r = core
        .create_mod_from_overwrite("  Настройки \t из Overwrite ", Some(&chosen), Some(i64::from(base_priority)))
        .unwrap();
    let name = "Настройки из Overwrite";
    let dir = f.mods.join(name);
    assert_eq!((r.moved, r.skipped.clone()), (3, paths(&["нет.txt"])));
    assert_eq!(
        r.message,
        "Создан мод «Настройки из Overwrite» из Overwrite: 3 файла. Остались на месте: 1 — их уже нет в Overwrite (нет.txt)."
    );
    assert_eq!(r.moved_to.as_deref(), Some(dir.display().to_string().as_str()));
    assert_eq!(read(&dir.join(r"SKSE\Plugins\StorageUtilData\MCM.json")), "{}");
    assert_eq!(read(&dir.join(r"SKSE\Plugins\StorageUtilData\Деталь\b.json")), "b");
    assert_eq!(read(&dir.join(r"MCM\Settings\SkyUI_SE.ini")), "[x]");
    assert_eq!(read(&dir.join("meta.ini")), crate::tools::overwrites::empty_mod_meta_ini(), "createEmptyMod's meta.ini");
    // Emptied folders of Overwrite went, the others and the root stay.
    assert!(!ow(&f).join(r"SKSE\Plugins\StorageUtilData").exists());
    assert!(!ow(&f).join("MCM").exists());
    assert!(ow(&f).join(r"SKSE\Plugins\ConsoleUtilSSE.log").is_file());
    // Placed and switched on, active profile only.
    let new = row(&core, name);
    assert_eq!((Some(new.id), new.enabled, new.priority), (r.mod_id, true, base_priority));
    assert_eq!(row(&core, "Base Mod").priority, base_priority + 1);
    assert!(modlist(&f).contains("+Base Mod\r\n+Настройки из Overwrite\r\n-Gameplay_separator\r\n"), "{}", modlist(&f));
    let evs = events(&core);
    assert_eq!(evs.len(), before + 1, "one event");
    assert_eq!(Some(evs[0].id.clone()), r.timeline_event_id);
    assert_eq!(evs[0].title, "Создан мод «Настройки из Overwrite» из Overwrite: 3 файла");
    assert!(read(&f.inst.join(r"dxmod\timeline\outside.json")).contains(name), "outside.json, like an install");

    // All of them, at the end: the root meta.ini clashes with the new mod's own and stays; hidden
    // files stay.
    let r = core.create_mod_from_overwrite("Всё остальное", None, None).unwrap();
    assert_eq!((r.moved, r.skipped.clone()), (2, paths(&["meta.ini"])));
    assert!(r.message.ends_with("Остались на месте: 1 — такие файлы уже есть в новом моде (meta.ini)."), "{}", r.message);
    let all = f.mods.join("Всё остальное");
    assert_eq!(read(&all.join(r"textures\a.txt")), "ow a");
    assert_eq!(read(&all.join(r"SKSE\Plugins\ConsoleUtilSSE.log")), "log");
    assert_eq!(read(&all.join("meta.ini")), crate::tools::overwrites::empty_mod_meta_ini());
    assert_eq!(read(&ow(&f).join("meta.ini")), "[General]\r\n");
    assert!(ow(&f).join(r"textures\x.dds.mohidden").is_file() && !ow(&f).join("SKSE").exists());
    let rows = core.list_mods().unwrap();
    assert_eq!(rows.iter().max_by_key(|m| m.priority).map(|m| m.name.as_str()), Some("Всё остальное"));
    // The conflict index follows: the new mod now wins textures\a.txt.
    assert!(core.wait_background(Duration::from_secs(60)));
    let index = core.providers_index().unwrap();
    assert_eq!(owner_of(&index, r"textures\a.txt").as_deref(), Some("Всё остальное"));

    // Only a clash left: no mod, no folder, no event.
    let before = events(&core).len();
    let e = core.create_mod_from_overwrite("Третий", None, None).unwrap_err().0;
    assert_eq!(e, "Ни один файл не перенесён, мод не создан. Остались на месте: 1 — такие файлы уже есть в новом моде (meta.ini).");
    assert!(!f.mods.join("Третий").exists());
    assert_eq!(events(&core).len(), before);
    // Empty (hidden files do not count).
    core.clear_overwrite(None).unwrap();
    assert_eq!(core.create_mod_from_overwrite("Третий", None, None).unwrap_err().0, overwrite::EMPTY);
    assert!(ow(&f).is_dir(), "the Overwrite folder itself stays");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn files_go_back_into_their_mods_and_the_mods_copies_are_kept() {
    let f = fake_instance("ow-sync");
    write(&f.mods.join(r"Off Mod\textures\only_off.txt"), "off only");
    put(&f, r"textures\a.txt", "ow a", 1);
    put(&f, r"textures\only_base.txt", "ow base", 2);
    put(&f, r"textures\only_off.txt", "ow off", 3);
    put(&f, r"textures\новый.txt", "new", 4);
    let (core, _log) = open(&f);
    let before = events(&core).len();
    let r = core.move_overwrite_to_mods(None).unwrap();
    assert_eq!(r.moved, 2);
    let mut skipped = r.skipped.clone();
    skipped.sort();
    assert_eq!(skipped, paths(&[r"textures\only_off.txt", r"textures\новый.txt"]), "no enabled mod ships them");
    // Into the owner (the highest-priority enabled mod); the mod's copy kept in dxmod\replaced.
    assert_eq!(read(&f.mods.join(r"Patch Mod\textures\a.txt")), "ow a");
    assert_eq!(read(&f.mods.join(r"Base Mod\textures\only_base.txt")), "ow base");
    assert_eq!(read(&f.mods.join(r"Base Mod\textures\a.txt")), "base a", "a lower mod is not touched");
    let kept = replaced_dirs(&f, "overwrite-sync");
    assert_eq!(kept.len(), 1);
    assert_eq!(r.moved_to.as_deref(), Some(kept[0].display().to_string().as_str()));
    assert_eq!(read(&kept[0].join(r"Patch Mod\textures\a.txt")), "patch a");
    assert_eq!(read(&kept[0].join(r"Base Mod\textures\only_base.txt")), "only base");
    let kept_name = kept[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        r.message.starts_with(&format!(
            "Возвращено в моды: 2 файла. Прежние копии этих файлов из модов — в dxmod\\replaced\\{kept_name}. Остались на месте: 2 — их нет ни в одном включённом моде ("
        )),
        "{}",
        r.message
    );
    assert!(!ow(&f).join(r"textures\a.txt").exists() && ow(&f).join(r"textures\новый.txt").is_file());
    let evs = events(&core);
    assert_eq!(evs.len(), before + 1);
    assert_eq!(Some(evs[0].id.clone()), r.timeline_event_id);
    assert_eq!(evs[0].title, "Overwrite: возвращено в моды 2 файла");
    assert!(evs[0].detail.as_deref().unwrap_or("").contains("«Patch Mod»: 1"), "{:?}", evs[0].detail);
    // Nothing owned left: nothing moves, nothing is recorded.
    let r = core.move_overwrite_to_mods(Some(&paths(&[r"textures\новый.txt"]))).unwrap();
    assert_eq!((r.moved, r.moved_to.clone(), r.timeline_event_id.clone()), (0, None, None));
    assert_eq!(r.message, "Вернуть в моды нечего. Остались на месте: 1 — их нет ни в одном включённом моде (textures\\новый.txt).");
    assert_eq!(events(&core).len(), before + 1);
    let e = core.move_overwrite_to_mods(Some(&paths(&[".."]))).unwrap_err().0;
    assert!(e.contains("за пределы Overwrite"), "{e}");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn clearing_moves_the_files_into_replaced() {
    let f = fake_instance("ow-clear");
    put(&f, r"SKSE\Plugins\a.log", "a", 1);
    put(&f, r"SKSE\Plugins\StorageUtilData\b.json", "b", 2);
    put(&f, r"textures\a.txt", "ow a", 3);
    write(&ow(&f).join("Synthesis.esp"), tes4(false, false, &["Skyrim.esm"]));
    put(&f, r"textures\x.dds.mohidden", "hidden", 4);
    let (core, _log) = open(&f);
    assert!(core.list_plugins().unwrap().iter().any(|p| p.name == "Synthesis.esp"), "a plugin at Overwrite's root");
    let before = events(&core).len();
    let r = core.clear_overwrite(Some(&paths(&["skse"]))).unwrap();
    let first = replaced_dirs(&f, "overwrite");
    assert_eq!((r.moved, r.skipped.len(), first.len()), (2, 0, 1));
    assert_eq!(r.moved_to.as_deref(), Some(first[0].display().to_string().as_str()));
    let name = first[0].file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(r.message, format!("Из Overwrite убрано файлов: 2 — они в dxmod\\replaced\\{name}."));
    assert_eq!(read(&first[0].join(r"SKSE\Plugins\a.log")), "a");
    assert_eq!(read(&first[0].join(r"SKSE\Plugins\StorageUtilData\b.json")), "b");
    assert!(!ow(&f).join("SKSE").exists() && ow(&f).join(r"textures\a.txt").is_file());
    let evs = events(&core);
    assert_eq!(evs.len(), before + 1);
    assert_eq!((evs[0].title.as_str(), Some(evs[0].id.clone())), ("Overwrite: убрано 2 файла", r.timeline_event_id));
    // All of it: another folder; hidden files stay; the plugin leaves the list.
    let r = core.clear_overwrite(None).unwrap();
    assert_eq!(r.moved, 2);
    let both = replaced_dirs(&f, "overwrite");
    assert_eq!(both.len(), 2, "{both:?}");
    let second = both.iter().find(|d| **d != first[0]).unwrap();
    assert!(second.join("Synthesis.esp").is_file() && second.join(r"textures\a.txt").is_file());
    assert!(ow(&f).join(r"textures\x.dds.mohidden").is_file());
    assert!(!core.list_plugins().unwrap().iter().any(|p| p.name == "Synthesis.esp"));
    assert_eq!(core.get_overwrite().unwrap().files, 0);
    // Nothing left: no event.
    let r = core.clear_overwrite(None).unwrap();
    assert_eq!((r.moved, r.message.as_str(), r.timeline_event_id.clone()), (0, "Убирать из Overwrite нечего.", None));
    assert_eq!(events(&core).len(), before + 2);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn overwrite_and_hidden_file_writes_are_refused_while_mo2_or_the_hunt_runs() {
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("ow-mo2");
    put(&f, r"textures\a.txt", "ow a", 1);
    put(&f, r"SKSE\Plugins\a.log", "a", 2);
    let (core, _log) = open(&f);
    let base = id_of(&core, "Base Mod");
    let ow_before = tree(&ow(&f));
    let mods_before = tree(&f.mods);
    let before = events(&core).len();
    let mo2 = f.inst.join("ModOrganizer.exe");
    fs::copy(probe_exe(), &mo2).unwrap();
    let mut child = std::process::Command::new(&mo2).args(["--sleep", "20000"]).current_dir(&f.base).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let refusals = [
        ("create", core.create_mod_from_overwrite("Новый", None, None).unwrap_err().0),
        ("sync", core.move_overwrite_to_mods(None).unwrap_err().0),
        ("clear", core.clear_overwrite(None).unwrap_err().0),
        ("hide", core.set_files_hidden(&[item(base, r"textures\a.txt")], true).unwrap_err().0),
    ];
    // Reading works while MO2 runs.
    let listed = core.get_overwrite().map(|i| i.files);
    let hidden_list = core.list_hidden_files(i64::from(base));
    let _ = child.kill();
    let _ = child.wait();
    for (what, e) in refusals {
        assert!(e.contains("Mod Organizer 2"), "{what}: {e}");
    }
    assert_eq!(listed.unwrap(), 2);
    assert_eq!(hidden_list.unwrap(), Vec::<String>::new());
    assert_eq!(tree(&ow(&f)), ow_before);
    assert_eq!(tree(&f.mods), mods_before);
    assert_eq!(events(&core).len(), before, "a refusal records nothing");
    // «Охотник» keeps a copy of Overwrite between its runs.
    *lock(&core.listedit.hunt_after) = Some(0);
    assert_eq!(core.clear_overwrite(None).unwrap_err().0, overwrite::HUNT);
    assert_eq!(core.set_files_hidden(&[item(base, r"textures\a.txt")], true).unwrap_err().0, overwrite::HUNT);
    *lock(&core.listedit.hunt_after) = None;
    assert_eq!(tree(&ow(&f)), ow_before);
    assert_eq!(core.clear_overwrite(None).unwrap().moved, 2, "allowed once both are gone");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn files_are_hidden_shown_and_listed_the_mo2_way() {
    let f = fake_instance("ow-hidden");
    let (core, _log) = open(&f);
    let patch = id_of(&core, "Patch Mod");
    let base = id_of(&core, "Base Mod");
    let off = id_of(&core, "Off Mod");
    let sep = id_of(&core, "Gameplay_separator");
    let mods_before = tree(&f.mods);

    // Refusals: nothing changes.
    assert_eq!(core.set_files_hidden(&[], true).unwrap_err().0, hidden::NOTHING);
    let overwrite_row = HiddenItem { mod_id: -1, path: "a.txt".into() };
    assert_eq!(core.set_files_hidden(&[overwrite_row], true).unwrap_err().0, hidden::OVERWRITE);
    assert_eq!(core.set_files_hidden(&[item(sep, "meta.ini")], true).unwrap_err().0, hidden::SECTION);
    assert_eq!(core.set_files_hidden(&[item(9999, "a.txt")], true).unwrap_err().0, GONE);
    for bad in [r"..\Base Mod\BaseMod.esm", r"textures\..\..\Base Mod\BaseMod.esm", "C:\\Windows\\x", "", r"textures\.. "] {
        let e = core.set_files_hidden(&[item(patch, bad)], true).unwrap_err().0;
        assert!(e.contains("за пределы папки мода «Patch Mod»"), "{bad:?}: {e}");
    }
    // All or nothing: one bad row and the good one is not renamed either.
    assert_eq!(core.set_files_hidden(&[item(patch, r"textures\a.txt"), item(9999, "x")], true).unwrap_err().0, GONE);
    assert_eq!(tree(&f.mods), mods_before);

    // A texture and a plugin; the mod's meta.ini and a missing file are skipped and named.
    let r = core
        .set_files_hidden(
            &[item(patch, r"textures\a.txt"), item(patch, "Patch.esp"), item(base, "META.INI"), item(base, "нет.txt")],
            true,
        )
        .unwrap();
    assert_eq!((r.changed, r.skipped.clone()), (2, paths(&[r"Base Mod\нет.txt", r"Base Mod\META.INI"])));
    assert!(r.message.starts_with("Скрыто файлов: 2 — игра и конфликты их больше не видят. Не тронуты: "), "{}", r.message);
    assert!(r.message.contains("их нет в папке мода (Base Mod\\нет.txt)") && r.message.contains("meta.ini — сведения мода"), "{}", r.message);
    assert!(f.mods.join(r"Patch Mod\textures\a.txt.mohidden").is_file() && !f.mods.join(r"Patch Mod\textures\a.txt").exists());
    assert!(f.mods.join(r"Patch Mod\Patch.esp.mohidden").is_file());
    assert_eq!(core.list_hidden_files(i64::from(patch)).unwrap(), paths(&["Patch.esp", r"textures\a.txt"]));
    // The conflict index, «Данные» and the plugin list leave them out.
    assert!(core.wait_background(Duration::from_secs(60)));
    let index = core.providers_index().unwrap();
    assert_eq!(owner_of(&index, r"textures\a.txt").as_deref(), Some("Base Mod"));
    assert!(index.providers(r"textures\a.txt.mohidden").is_none());
    assert!(core.wait_vdata(Duration::from_secs(60)));
    let o = core.get_file_origins(r"textures\a.txt").unwrap();
    assert!(o.origins.iter().all(|x| x.name != "Patch Mod"), "{:?}", o.origins);
    assert!(o.origins.iter().any(|x| x.name == "Base Mod" && x.wins));
    assert!(!core.list_plugins().unwrap().iter().any(|p| p.name.eq_ignore_ascii_case("Patch.esp")));
    // The VFS skips the suffix the instance names (MO2's default).
    let skip = core.with_session(|s| Ok(s.instance.settings.skip_file_suffixes.clone())).unwrap();
    assert!(skip.iter().any(|x| x == ".mohidden"), "{skip:?}");
    // Already hidden: nothing to do.
    let r = core.set_files_hidden(&[item(patch, r"textures\a.txt")], true).unwrap();
    assert_eq!((r.changed, r.skipped.len(), r.message.as_str()), (0, 0, "Ничего не скрыто."));

    // A clash is never renamed over: skipped and named, both files as they were.
    write(&f.mods.join(r"Base Mod\textures\a.txt.mohidden"), "old hidden");
    let r = core.set_files_hidden(&[item(base, "textures/a.txt")], true).unwrap();
    assert_eq!((r.changed, r.skipped.clone()), (0, paths(&[r"Base Mod\textures\a.txt"])));
    assert!(r.message.contains("рядом уже есть скрытый файл с тем же именем (Base Mod\\textures\\a.txt)"), "{}", r.message);
    assert_eq!(read(&f.mods.join(r"Base Mod\textures\a.txt")), "base a");
    assert_eq!(read(&f.mods.join(r"Base Mod\textures\a.txt.mohidden")), "old hidden");
    let r = core.set_files_hidden(&[item(base, r"textures\a.txt")], false).unwrap();
    assert_eq!((r.changed, r.skipped.clone()), (0, paths(&[r"Base Mod\textures\a.txt"])));
    assert!(r.message.contains("рядом уже есть файл с тем же именем"), "{}", r.message);

    // Shown again (the path with or without the suffix).
    let r = core.set_files_hidden(&[item(patch, r"textures\a.txt"), item(patch, "Patch.esp.mohidden")], false).unwrap();
    assert_eq!((r.changed, r.message.as_str()), (2, "Возвращено файлов: 2 — игра снова их видит."));
    assert_eq!(read(&f.mods.join(r"Patch Mod\textures\a.txt")), "patch a");
    assert!(core.list_hidden_files(i64::from(patch)).unwrap().is_empty());
    assert!(core.list_plugins().unwrap().iter().any(|p| p.name.eq_ignore_ascii_case("Patch.esp")));
    assert!(core.wait_background(Duration::from_secs(60)));
    assert_eq!(owner_of(&core.providers_index().unwrap(), r"textures\a.txt").as_deref(), Some("Patch Mod"));

    // A folder, as MO2 hides one.
    let r = core.set_files_hidden(&[item(off, "Textures")], true).unwrap();
    assert_eq!(r.changed, 1);
    assert!(f.mods.join(r"Off Mod\Textures.mohidden").is_dir() && !f.mods.join(r"Off Mod\textures").exists());
    assert_eq!(core.list_hidden_files(i64::from(off)).unwrap(), paths(&["Textures"]));
    assert_eq!(core.set_files_hidden(&[item(off, "textures")], false).unwrap().changed, 1);
    assert_eq!(read(&f.mods.join(r"Off Mod\textures\a.txt")), "off a");
    // A file hidden inside a hidden folder: «Вернуть все» (every path `listHiddenFiles` names,
    // the folder first) brings both back — the deeper path is renamed first.
    assert_eq!(core.set_files_hidden(&[item(off, r"textures\a.txt")], true).unwrap().changed, 1);
    assert_eq!(core.set_files_hidden(&[item(off, "textures")], true).unwrap().changed, 1);
    let all = core.list_hidden_files(i64::from(off)).unwrap();
    assert_eq!(all, paths(&["textures", r"textures.mohidden\a.txt"]));
    let every: Vec<HiddenItem> = all.iter().map(|p| item(off, p)).collect();
    let r = core.set_files_hidden(&every, false).unwrap();
    assert_eq!((r.changed, r.skipped.clone(), r.message.as_str()), (2, Vec::new(), "Возвращено файлов: 2 — игра снова их видит."));
    assert_eq!(read(&f.mods.join(r"Off Mod\textures\a.txt")), "off a");
    assert!(core.list_hidden_files(i64::from(off)).unwrap().is_empty());
    // Lists: Overwrite and rows without a folder have none; unknown ids are refused.
    assert!(core.list_hidden_files(-1).unwrap().is_empty());
    assert!(core.list_hidden_files(i64::from(sep)).unwrap().is_empty());
    assert_eq!(core.list_hidden_files(9999).unwrap_err().0, GONE);
    assert_eq!(core.list_hidden_files(i64::from(base)).unwrap(), paths(&[r"textures\a.txt"]));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn a_hidden_hard_link_stays_in_its_dedup_set() {
    // Process probes of other tests carry tool names: they would refuse the apply.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("ow-hidden-dedup");
    let big: String = (0..100_000u32).map(|i| char::from(b'a' + (i.wrapping_mul(7919) % 26) as u8)).collect();
    write(&f.mods.join(r"Base Mod\textures\big.dds"), &big);
    write(&f.mods.join(r"Patch Mod\textures\big.dds"), &big);
    let (core, _log) = open(&f);
    core.scan_duplicates().unwrap();
    assert!(core.wait_dedup_scan(Duration::from_secs(60)));
    let r = core.apply_dedup(DedupTarget::Word("all".into()), DedupPlanOptions::default()).unwrap();
    assert!(r.groups >= 1, "{r:?}");
    let inst = core.with_session(|s| Ok(s.instance.clone())).unwrap();
    let names = || -> Vec<String> {
        let mut v: Vec<String> = doryx_dedup::links::LinksFile::load(&crate::dedup::store_of(&inst))
            .sets
            .iter()
            .flat_map(|s| s.names.iter().map(|n| n.path.clone()))
            .filter(|n| n.contains("big.dds"))
            .collect();
        v.sort();
        v
    };
    assert_eq!(names(), paths(&[r"Base Mod\textures\big.dds", r"Patch Mod\textures\big.dds"]));
    let linked = core.get_dedup_status().unwrap().linked_files;
    let patch = id_of(&core, "Patch Mod");
    assert_eq!(core.set_files_hidden(&[item(patch, r"textures\big.dds")], true).unwrap().changed, 1);
    assert_eq!(names(), paths(&[r"Base Mod\textures\big.dds", r"Patch Mod\textures\big.dds.mohidden"]));
    assert_eq!(core.check_links(CheckOpts::default()).unwrap().linked_files, linked, "the hidden name is still linked");
    assert_eq!(core.set_files_hidden(&[item(patch, r"textures\big.dds")], false).unwrap().changed, 1);
    assert_eq!(names(), paths(&[r"Base Mod\textures\big.dds", r"Patch Mod\textures\big.dds"]));
    assert_eq!(core.check_links(CheckOpts::default()).unwrap().linked_files, linked);
    // Hidden inside a hidden folder, then «Вернуть все»: the names follow every rename in turn.
    assert_eq!(core.set_files_hidden(&[item(patch, r"textures\big.dds")], true).unwrap().changed, 1);
    assert_eq!(core.set_files_hidden(&[item(patch, "textures")], true).unwrap().changed, 1);
    assert_eq!(names(), paths(&[r"Base Mod\textures\big.dds", r"Patch Mod\textures.mohidden\big.dds.mohidden"]));
    let every: Vec<HiddenItem> = core.list_hidden_files(i64::from(patch)).unwrap().iter().map(|p| item(patch, p)).collect();
    assert_eq!(every.len(), 2, "the folder and the file in it");
    assert_eq!(core.set_files_hidden(&every, false).unwrap().changed, 2);
    assert_eq!(names(), paths(&[r"Base Mod\textures\big.dds", r"Patch Mod\textures\big.dds"]));
    assert_eq!(core.check_links(CheckOpts::default()).unwrap().linked_files, linked);
    assert_eq!(read(&f.mods.join(r"Patch Mod\textures\big.dds")), big);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Read-only probe of the owner's build: the listing, kinds, tools and owners of its Overwrite and
/// the hidden entries of its mods, without a core (nothing is opened for writing); the Overwrite
/// folder's files are the same before and after.
/// `tools\dev.cmd cargo test -p doryx-app --lib -- --ignored --nocapture real_overwrite_read_only`
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_overwrite_read_only() {
    const REAL: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
    let inst = doryx_core::Instance::open(REAL).unwrap();
    let stamps = || -> BTreeMap<String, (u64, u64)> {
        overwrite::list_files(&inst.paths.overwrite)
            .into_iter()
            .map(|f| {
                let m = fs::metadata(&f.path).unwrap();
                (f.rel, (m.len(), m.last_write_time()))
            })
            .collect()
    };
    let before = stamps();
    let profile = inst.load_profile(None).unwrap();
    let index = doryx_core::ConflictIndex::for_profile(&inst, &profile);
    let files = overwrite::list_files(&inst.paths.overwrite);
    let bytes: u64 = files.iter().map(|f| f.bytes).sum();
    println!("Overwrite {}: {} files, {bytes} bytes", inst.paths.overwrite.display(), files.len());
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut owned = 0usize;
    let mut tools: BTreeMap<String, (usize, u64, BTreeMap<String, usize>)> = BTreeMap::new();
    for f in &files {
        let folded = doryx_core::text::fold_case(&f.rel).into_owned();
        let tool = overwrite::tool_of(&folded, Default::default());
        *kinds.entry(format!("{:?}", overwrite::kind_of(&f.rel, tool))).or_default() += 1;
        owned += usize::from(owner_of(&index, &f.rel).is_some());
        let top = f.rel.split('\\').next().unwrap_or("").to_string();
        let t = tools.entry(top).or_default();
        t.0 += 1;
        t.1 += f.bytes;
        *t.2.entry(tool.unwrap_or("—").to_string()).or_default() += 1;
    }
    println!("kinds: {kinds:?}; files a mod ships too: {owned}");
    for (top, (n, b, t)) in &tools {
        println!("  {top}: {n} files, {b} bytes, tools {t:?}");
    }
    let mut hidden = 0usize;
    let mut mods_with = 0usize;
    for m in profile.mods.iter().filter_map(|m| m.path.as_ref()) {
        let h = hidden::hidden_below(m);
        hidden += h.len();
        mods_with += usize::from(!h.is_empty());
    }
    println!("hidden entries in the profile's mods: {hidden} in {mods_with} mods");
    assert_eq!(stamps(), before, "read-only");
}
