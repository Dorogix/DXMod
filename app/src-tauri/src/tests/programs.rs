//! MO2 parity, part 2: own programs (`ModOrganizer.ini` `[customExecutables]` byte for byte in
//! the owner's file's shape, unknown keys kept, renumbering, the output mod in `settings.ini`
//! following a new title in every profile, the primary entry kept, refusals) and categories by
//! hand (MO2's `category` values, `ModRow.category` / `categoryIds`, refusals, no event).

use super::*;

use crate::api::{ExecutableEdit, TimelineQuery};
use crate::listedit::categories::category_value;
use crate::programs;
use crate::uninstall::GONE;

/// The fake's `ModOrganizer.ini` in the owner's shape: LF, every entry's keys in Qt's order,
/// one key MO2 writes that DXMod does not know (`zzExtra`).
fn owner_shaped_ini(f: &Fake) -> String {
    let fake = fs::read_to_string(f.inst.join("ModOrganizer.ini")).unwrap();
    let raw = |key: &str| {
        fake.lines()
            .find_map(|l| l.strip_prefix(&format!("{key}=")))
            .unwrap_or_else(|| panic!("{key}"))
            .to_string()
    };
    format!(
        "[General]\ngameName=Skyrim Special Edition\nselected_profile=@ByteArray(Default)\ngamePath={}\nversion=2.5.2\n\n\
         [customExecutables]\nsize=3\n\
         1\\arguments={}\n1\\binary=./Stock Game/skse64_loader.exe\n1\\hide=false\n1\\ownicon=true\n1\\steamAppID=\n1\\title=Play\n1\\toolbar=false\n1\\workingDirectory=\n\
         2\\arguments={}\n2\\binary=./mods/Tools Mod/tool.exe\n2\\hide=false\n2\\ownicon=false\n2\\steamAppID=\n2\\title=Tool\n2\\toolbar=true\n2\\workingDirectory=\n2\\zzExtra=@Variant(\\0\\0\\0\\x7f)\n\
         3\\arguments=\n3\\binary=E:/Nowhere/SSEEdit.exe\n3\\hide=false\n3\\ownicon=false\n3\\steamAppID=\n3\\title=Old xEdit\n3\\toolbar=false\n3\\workingDirectory=\n\
         \n[Plugins]\nRootBuilder\\exclusions=\"Saves,Morrowind.ini,Data,Data Files\"\n",
        raw("gamePath"),
        raw("1\\arguments"),
        raw("2\\arguments"),
    )
}

fn edit(title: &str, binary: &Path, output: Option<&str>) -> ExecutableEdit {
    ExecutableEdit {
        title: title.into(),
        binary: binary.display().to_string(),
        arguments: String::new(),
        working_directory: String::new(),
        output_mod: output.map(Into::into),
        hide: false,
        toolbar: false,
    }
}

fn titles(core: &Core) -> Vec<String> {
    core.list_executables().unwrap().into_iter().map(|e| e.title).collect()
}

fn overwrites(dir: &Path) -> Vec<(String, String)> {
    let s = doryx_core::ProfileSettings::parse(&fs::read(dir.join("settings.ini")).unwrap_or_default());
    s.custom_overwrites.into_iter().map(|c| (c.executable, c.mod_name)).collect()
}

#[test]
fn programs_are_written_as_mo2_writes_them() {
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("pg-programs");
    let ini_path = f.inst.join("ModOrganizer.ini");
    let ini = owner_shaped_ini(&f);
    write(&ini_path, &ini);
    let default_settings = format!(
        "{}\r\n[custom_overwrites]\r\nTool=Patch Mod\r\n\r\n[forced_libraries]\r\nTool\\enabled=true\r\nTool\\size=1\r\n\
         Tool\\1\\process=tool.exe\r\nTool\\1\\library=x.dll\r\nTool\\1\\enabled=true\r\n",
        fs::read_to_string(f.profile.join("settings.ini")).unwrap()
    );
    write(&f.profile.join("settings.ini"), &default_settings);
    let second = f.inst.join(r"profiles\Second");
    write(&second.join("settings.ini"), "[General]\nLocalSaves=false\n\n[custom_overwrites]\nTool=Patch Mod\n");
    let tool = f.inst.join(r"tools\Мой\run.exe");
    write(&tool, "exe");
    write(&f.inst.join(r"tools\Мой\readme.txt"), "txt");
    let (core, _log) = open(&f);
    let before_events = core.list_timeline(&TimelineQuery { limit: 1000, before: None }).unwrap().len();
    assert_eq!(titles(&core), ["Play", "Tool", "Old xEdit"]);

    // The editor's fields.
    let e = core.get_executable("tool").unwrap();
    assert_eq!(e.title, "Tool");
    assert_eq!(PathBuf::from(&e.binary), f.mods.join(r"Tools Mod\tool.exe"));
    assert_eq!((e.output_mod.as_deref(), e.toolbar, e.hide, e.working_directory.as_str()), (Some("Patch Mod"), true, false, ""));
    assert_eq!(core.get_executable("Нет").unwrap_err().0, "Программы «Нет» нет");

    // Refusals change nothing.
    let mut bad = edit("tool", &tool, None);
    assert_eq!(core.add_executable(&bad).unwrap_err().0, "Программа «tool» уже есть");
    bad.title = "  ".into();
    assert_eq!(core.add_executable(&bad).unwrap_err().0, programs::NO_TITLE);
    bad.title = "Новая".into();
    bad.binary = String::new();
    assert_eq!(core.add_executable(&bad).unwrap_err().0, programs::NO_BINARY);
    bad.binary = f.inst.join(r"tools\Мой\readme.txt").display().to_string();
    assert_eq!(core.add_executable(&bad).unwrap_err().0, programs::NOT_PROGRAM);
    bad.binary = f.inst.join(r"tools\Нет\x.exe").display().to_string();
    assert!(core.add_executable(&bad).unwrap_err().0.starts_with("Файл программы не найден"));
    let unknown = edit("Новая", &tool, Some("Нет такого"));
    assert_eq!(core.add_executable(&unknown).unwrap_err().0, "Мода «Нет такого» нет в списке — выберите существующий мод");
    let sep = edit("Новая", &tool, Some("Gameplay_separator"));
    assert!(core.add_executable(&sep).unwrap_err().0.starts_with("Раздел не может быть"));
    assert_eq!(fs::read_to_string(&ini_path).unwrap(), ini);

    // Added: the last entry, the owner's keys in Qt's order, everything else byte for byte; the
    // output mod in the open profile's settings.ini, one event.
    let mut add = edit("Мой инструмент", &tool, Some("patch mod"));
    add.arguments = "--x \"a,b\"".into();
    let list = core.add_executable(&add).unwrap();
    assert_eq!(list.last().unwrap().title, "Мой инструмент");
    let new_entry = format!(
        "4\\arguments=\"--x \\\"a,b\\\"\"\n4\\binary={}\n4\\hide=false\n4\\ownicon=false\n4\\steamAppID=\n\
         4\\title=Мой инструмент\n4\\toolbar=false\n4\\workingDirectory=\n",
        tool.display().to_string().replace('\\', "/")
    );
    let want = ini.replace("size=3\n", "size=4\n").replace("\n\n[Plugins]", &format!("\n{new_entry}\n[Plugins]"));
    assert_eq!(fs::read_to_string(&ini_path).unwrap(), want);
    assert!(overwrites(&f.profile).contains(&("Мой инструмент".into(), "Patch Mod".into())));
    assert_eq!(titles(&core), ["Play", "Tool", "Old xEdit", "Мой инструмент"]);
    let evs = core.list_timeline(&TimelineQuery { limit: 1000, before: None }).unwrap();
    assert_eq!(evs.len(), before_events + 1);
    assert_eq!(evs[0].title, "Добавлена программа «Мой инструмент»");
    let got = core.get_executable("Мой инструмент").unwrap();
    assert_eq!((got.arguments.as_str(), got.output_mod.as_deref()), ("--x \"a,b\"", Some("Patch Mod")));

    // A new title: its keys follow in every profile; the binary as written stays; unknown keys stay.
    let mut upd = edit("Инструмент", &f.mods.join(r"Tools Mod\tool.exe"), Some("Base Mod"));
    upd.arguments = "-new".into();
    upd.toolbar = true;
    core.update_executable("Tool", &upd).unwrap();
    let text = fs::read_to_string(&ini_path).unwrap();
    assert!(
        text.contains(
            "2\\arguments=-new\n2\\binary=./mods/Tools Mod/tool.exe\n2\\hide=false\n2\\ownicon=false\n2\\steamAppID=\n\
             2\\title=Инструмент\n2\\toolbar=true\n2\\workingDirectory=\n2\\zzExtra=@Variant(\\0\\0\\0\\x7f)\n"
        ),
        "{text}"
    );
    assert!(overwrites(&f.profile).contains(&("Инструмент".into(), "Base Mod".into())));
    assert!(!overwrites(&f.profile).iter().any(|(t, _)| t == "Tool"));
    let ds = doryx_core::ProfileSettings::parse(&fs::read(f.profile.join("settings.ini")).unwrap());
    assert_eq!(ds.forced_libraries[0].executable, "Инструмент");
    assert_eq!(overwrites(&second), [("Инструмент".to_string(), "Patch Mod".to_string())], "another profile keeps its mod");
    assert!(fs::read_to_string(second.join("settings.ini")).unwrap().starts_with("[General]\nLocalSaves=false\n\n"));
    // The launch and the tools' detection see the new list at once.
    assert!(core.with_session(|s| Ok(s.instance.executables.iter().any(|e| e.title == "Инструмент"))).unwrap());
    // Output back to Overwrite: the line goes.
    let mut upd2 = upd.clone();
    upd2.output_mod = None;
    core.update_executable("Инструмент", &upd2).unwrap();
    assert!(!overwrites(&f.profile).iter().any(|(t, _)| t == "Инструмент"));

    // The primary entry stays; another one goes and the rest is numbered again.
    assert_eq!(core.remove_executable("Play").unwrap_err().0, programs::PRIMARY);
    let list = core.remove_executable("old xedit").unwrap();
    assert_eq!(list.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Play", "Инструмент", "Мой инструмент"]);
    let text = fs::read_to_string(&ini_path).unwrap();
    assert!(text.contains("size=3\n") && text.contains("3\\title=Мой инструмент\n") && !text.contains("Old xEdit"), "{text}");
    core.remove_executable("Мой инструмент").unwrap();
    assert!(!overwrites(&f.profile).iter().any(|(t, _)| t == "Мой инструмент"));
    assert!(fs::read_to_string(&ini_path).unwrap().ends_with("\n\n[Plugins]\nRootBuilder\\exclusions=\"Saves,Morrowind.ini,Data,Data Files\"\n"));

    // While MO2 runs nothing is written.
    let mo2 = f.inst.join("ModOrganizer.exe");
    fs::copy(probe_exe(), &mo2).unwrap();
    let mut child = std::process::Command::new(&mo2).args(["--sleep", "20000"]).current_dir(&f.base).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let before = fs::read(&ini_path).unwrap();
    let r = core.add_executable(&edit("Ещё", &tool, None));
    let _ = child.kill();
    let _ = child.wait();
    assert!(r.unwrap_err().0.contains("Mod Organizer 2"));
    assert_eq!(fs::read(&ini_path).unwrap(), before);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Reviewer's finding on part 2: the editor keeps the spaces inside the arguments (only line
/// breaks go), and arguments that did not change keep their key exactly as MO2 wrote it.
#[test]
fn arguments_keep_their_inner_spaces() {
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("pg-arguments");
    let ini_path = f.inst.join("ModOrganizer.ini");
    // MO2 may quote a value DXMod would not quote; two spaces inside.
    let mo2_args = "3\\arguments=\"-quickautoclean  -autoexit\"\n";
    write(&ini_path, owner_shaped_ini(&f).replace("3\\arguments=\n", mo2_args));
    let tool = f.inst.join(r"tools\Мой\run.exe");
    write(&tool, "exe");
    let (core, _log) = open(&f);
    // A new program: line breaks become one space, the spaces inside a line stay.
    let mut e = edit("Пробелы", &tool, None);
    e.arguments = " -title \"Мой  мод\"\r\n  -x   1 ".into();
    core.add_executable(&e).unwrap();
    assert_eq!(core.get_executable("Пробелы").unwrap().arguments, "-title \"Мой  мод\" -x   1");
    // Saved with the arguments as they came (another field changed): the key stays as written.
    let mut x = core.get_executable("Old xEdit").unwrap();
    assert_eq!(x.arguments, "-quickautoclean  -autoexit");
    x.toolbar = true;
    core.update_executable("Old xEdit", &x).unwrap();
    let text = fs::read_to_string(&ini_path).unwrap();
    assert!(text.contains(mo2_args) && text.contains("3\\toolbar=true\n"), "{text}");
    // Changed: written, inner spaces kept.
    x.arguments = "-quickautoclean   -autoexit\n-IKnowWhatImDoing".into();
    core.update_executable("Old xEdit", &x).unwrap();
    assert_eq!(core.get_executable("Old xEdit").unwrap().arguments, "-quickautoclean   -autoexit -IKnowWhatImDoing");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Supervisor's finding (01.12): a program saved with «Скрыть в списке» left the editor for good.
/// `listProgramEntries` keeps hidden entries (marked), `listExecutables` still leaves them out,
/// and clearing the flag brings the program back to «Инструменты».
#[test]
fn hidden_programs_stay_in_the_editor() {
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("pg-hidden");
    write(&f.inst.join("ModOrganizer.ini"), owner_shaped_ini(&f));
    let tool = f.inst.join(r"tools\Мой\run.exe");
    write(&tool, "exe");
    let (core, _log) = open(&f);
    let mut e = edit("Скрытая", &tool, None);
    e.hide = true;
    core.add_executable(&e).unwrap();
    assert_eq!(titles(&core), ["Play", "Tool", "Old xEdit"]);
    let visible = core.list_executables().unwrap();
    let entries = core.list_program_entries().unwrap();
    let rows: Vec<(String, bool)> = entries.iter().map(|p| (p.exe.title.clone(), p.hidden)).collect();
    assert_eq!(
        rows,
        [("Play".to_string(), false), ("Tool".into(), false), ("Old xEdit".into(), false), ("Скрытая".into(), true)]
    );
    // The primary entry is the same as in `listExecutables`; a hidden one is never primary.
    for (v, p) in visible.iter().zip(&entries) {
        assert_eq!((v.title.as_str(), v.is_primary), (p.exe.title.as_str(), p.exe.is_primary));
    }
    assert!(!entries[3].exe.is_primary);
    assert!(core.get_executable("Скрытая").unwrap().hide);
    e.hide = false;
    core.update_executable("Скрытая", &e).unwrap();
    assert_eq!(titles(&core), ["Play", "Tool", "Old xEdit", "Скрытая"]);
    assert!(core.list_program_entries().unwrap().iter().all(|p| !p.hidden));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn categories_by_hand_are_mo2s_values() {
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("pg-categories");
    write(&f.mods.join(r"Off Mod\meta.ini"), "[General]\r\nmodid=0\r\ncategory=\"5,12\"\r\n");
    let (core, _log) = open(&f);
    let before_events = core.list_timeline(&TimelineQuery { limit: 1000, before: None }).unwrap().len();
    let row = |name: &str| core.list_mods().unwrap().into_iter().find(|m| m.name == name).unwrap();
    // `categoryIds` in MO2's order; none for a section or a mod without any.
    assert_eq!(row("Off Mod").category_ids, [5, 12]);
    assert_eq!(row("SKSE64").category_ids, [24]);
    assert!(row("Gameplay_separator").category_ids.is_empty() && row("Base Mod").category_ids.is_empty());
    // MO2's default list when there is no categories.dat.
    let list = crate::categories::list(&f.inst);
    assert_eq!(list.len(), 56);
    let base = id_of(&core, "Base Mod");
    let sep = id_of(&core, "Gameplay_separator");
    let sep_meta = fs::read(f.mods.join(r"Gameplay_separator\meta.ini")).unwrap();

    core.set_mod_categories(&[base, sep], &[24, 9, 24]).unwrap();
    let meta = fs::read_to_string(f.mods.join(r"Base Mod\meta.ini")).unwrap();
    assert!(meta.contains("category=\"24,9\""), "{meta}");
    assert_eq!(fs::read(f.mods.join(r"Gameplay_separator\meta.ini")).unwrap(), sep_meta, "sections are skipped");
    let r = row("Base Mod");
    assert_eq!((r.category.as_deref(), r.category_ids.clone()), (Some("Исправления"), vec![24, 9]));
    core.set_mod_categories(&[base], &[9, 24]).unwrap();
    assert!(fs::read_to_string(f.mods.join(r"Base Mod\meta.ini")).unwrap().contains("category=\"9,24\""));
    assert_eq!(row("Base Mod").category.as_deref(), Some("Геймплей"));
    // Cleared: MO2's «no primary».
    core.set_mod_categories(&[base, id_of(&core, "Off Mod")], &[]).unwrap();
    assert!(fs::read_to_string(f.mods.join(r"Base Mod\meta.ini")).unwrap().contains("category=\"-1,\""));
    assert!(fs::read_to_string(f.mods.join(r"Off Mod\meta.ini")).unwrap().contains(&format!("category=\"{}\"", category_value(&[]))));
    let r = row("Base Mod");
    assert!(r.category.is_none() && r.category_ids.is_empty());
    // Refusals.
    assert_eq!(
        core.set_mod_categories(&[base], &[999]).unwrap_err().0,
        "Нет категории с номером 999 — обновите список категорий."
    );
    assert_eq!(core.set_mod_categories(&[9999], &[24]).unwrap_err().0, GONE);
    // The instance's own categories.dat.
    write(&f.inst.join("categories.dat"), "24|Мои исправления|0\n99|Своё|24\n");
    core.set_mod_categories(&[base], &[99, 24]).unwrap();
    assert_eq!(row("Base Mod").category.as_deref(), Some("Своё"));
    assert_eq!(crate::categories::list(&f.inst).len(), 2);
    assert_eq!(core.set_mod_categories(&[base], &[9]).unwrap_err().0, "Нет категории с номером 9 — обновите список категорий.");
    // Metadata only: no event.
    assert_eq!(core.list_timeline(&TimelineQuery { limit: 1000, before: None }).unwrap().len(), before_events);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}
