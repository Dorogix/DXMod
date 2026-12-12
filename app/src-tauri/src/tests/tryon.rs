//! «Примерочная» on fake instances through the real VFS: the game is `doryx-probe.exe` as
//! `SkyrimSE.exe` (started by the loader of «Play») with a `--crash-spec` that writes like a game
//! (a new file, a save, configs changed in place, a Root INI) and crashes when given files are
//! visible. Nothing here touches the real build, except the ignored read-only plan run.

use super::*;

use crate::tryon::TRY_ON_PROFILE;
use crate::tryon::model::*;

/// The fake instance plus try-on material:
/// - «Tried Mod» (off): `Tried.esp` (light), `SKSE\Plugins\TriedDll.dll`, `Tried.json`, a texture;
/// - «Needs Lib» (off): `NeedsLib.esp` needs `Lib.esm` of «Lib Mod» (off);
/// - «UI 16X9» (on) and «UI 21X9» (off): variants with the same `UI.esp`;
/// - «Base Mod» gets `SKSE\Plugins\Base.json` and `MCM\Settings\Base.ini` (configs the game
///   rewrites in place); «SKSE64» a Root `skse64.ini`; Overwrite `SKSE\Plugins\Shared.json`;
/// - the real profile's saves: `Save7` (Лунарис) with its co-save and `Save8` (another place);
/// - the game: the probe as `SkyrimSE.exe` with `--crash-spec <spec>`.
fn tryon_instance(name: &str) -> (Fake, PathBuf) {
    let f = fake_instance(name);
    let m = &f.mods;
    write(&m.join(r"Tried Mod\Tried.esp"), tes4(false, true, &["Skyrim.esm"]));
    write(&m.join(r"Tried Mod\SKSE\Plugins\TriedDll.dll"), "dll");
    write(&m.join(r"Tried Mod\SKSE\Plugins\Tried.json"), "tried original");
    write(&m.join(r"Tried Mod\textures\tried.dds"), "tried");
    write(&m.join(r"Tried Mod\meta.ini"), "[General]\r\nmodid=70134\r\nversion=1.0\r\n");
    write(&m.join(r"Needs Lib\NeedsLib.esp"), tes4(false, false, &["Skyrim.esm", "Lib.esm"]));
    write(&m.join(r"Lib Mod\Lib.esm"), tes4(true, false, &["Skyrim.esm"]));
    write(&m.join(r"UI 16X9\UI.esp"), tes4(false, true, &["Skyrim.esm"]));
    write(&m.join(r"UI 16X9\interface\ui.swf"), "16x9");
    write(&m.join(r"UI 21X9\UI.esp"), tes4(false, true, &["Skyrim.esm"]));
    write(&m.join(r"UI 21X9\interface\ui.swf"), "21x9");
    write(&m.join(r"Base Mod\SKSE\Plugins\Base.json"), "base original");
    write(&m.join(r"Base Mod\MCM\Settings\Base.ini"), "[Base]");
    write(&m.join(r"SKSE64\Root\skse64.ini"), "[Display]");
    write(&f.inst.join(r"overwrite\SKSE\Plugins\Shared.json"), "original shared");
    write(&f.inst.join(r"overwrite\Existing.ini"), "[Existing]");
    let ml = modlist(&f);
    let (head, rest) = ml.split_once("\r\n").unwrap();
    fs::write(
        f.profile.join("modlist.txt"),
        format!("{head}\r\n-Tried Mod\r\n-Needs Lib\r\n-Lib Mod\r\n-UI 21X9\r\n+UI 16X9\r\n{rest}"),
    )
    .unwrap();
    let pt = fs::read_to_string(f.profile.join("plugins.txt")).unwrap();
    fs::write(f.profile.join("plugins.txt"), format!("{pt}*UI.esp\r\n")).unwrap();
    let lo = fs::read_to_string(f.profile.join("loadorder.txt")).unwrap();
    fs::write(f.profile.join("loadorder.txt"), format!("{lo}UI.esp\r\n")).unwrap();
    let ft = (1_794_613_864_000u64 + 11_644_473_600_000) * 10_000;
    write(
        &f.profile.join(SAVE7),
        doryx_insight::save::test_save(7, "Лунарис", 2, "Ривервуд", ft),
    );
    write(&f.profile.join(SAVE7).with_extension("skse"), "co-save 7");
    write(
        &f.profile.join(r"saves\Save8_2ABE283C_0_4C756E61726973_Whiterun_000090_20261110_2_1.ess"),
        doryx_insight::save::test_save(8, "Лунарис", 2, "Вайтран", ft - 10_000_000),
    );
    // Save7 is the newest by time.
    let newest = std::time::SystemTime::now() + Duration::from_secs(5);
    fs::File::options().write(true).open(f.profile.join(SAVE7)).unwrap().set_modified(newest).unwrap();
    let game = f.game.join("SkyrimSE.exe");
    fs::copy(probe_exe(), &game).unwrap();
    let spec = f.base.join("crash-spec.txt");
    let ini = f.inst.join("ModOrganizer.ini");
    let text = fs::read_to_string(&ini).unwrap();
    let args = format!(
        "--spawn {} \"--out {} --crash-spec {} --exit 0\" --exit 0",
        q(&game),
        f.base.join("game.txt").display(),
        spec.display()
    );
    let text: String = text
        .split("\r\n")
        .map(|l| if l.starts_with("1\\arguments=") { format!("1\\arguments={}", qs(&args)) } else { l.to_string() })
        .collect::<Vec<_>>()
        .join("\r\n");
    fs::write(&ini, text).unwrap();
    (f, spec)
}

const SAVE7: &str = r"saves\Save7_2ABE283C_0_4C756E61726973_Riverwood_000100_20261116_2_1.ess";
/// The save the fake game makes in a try-on run.
const RUN_SAVE: &str = "Save8_2ABE283C_0_4C756E61726973_Tamriel_000150_20261118160000_2_1.ess";
const SIG: &str = "TriedDll.dll+0001234";

/// The spec of a run: writes like a game (a new file in Data, a new MCM INI, «Base Mod»'s JSON
/// and Overwrite's `Shared.json` changed in place, the Root INI, a save), then a crash with
/// [`SIG`] when every file of `crash_if` is visible (none: never).
fn game_writes(f: &Fake, spec: &Path, crash_if: &[PathBuf]) {
    let mut s = format!("{}\n{SIG}\n", f.my_games.join("SKSE").display());
    let w = |p: PathBuf, t: &str| format!("write|{}|{t}\n", p.display());
    s.push_str(&w(f.data.join(r"SKSE\Plugins\NewFromGame.json"), "new from the game"));
    s.push_str(&w(f.data.join(r"MCM\Settings\Tried.ini"), "[Tried] bOn=1"));
    s.push_str(&w(f.data.join(r"SKSE\Plugins\Base.json"), "changed by the game"));
    s.push_str(&w(f.data.join(r"SKSE\Plugins\Shared.json"), "changed in the copy"));
    s.push_str(&w(f.game.join("skse64.ini"), "changed root ini"));
    s.push_str(&w(f.my_games.join("__MO_Saves").join(RUN_SAVE), "save made in the try-on"));
    if crash_if.is_empty() {
        s.push_str(&format!("{}\n", f.data.join("never-there.dll").display()));
    }
    for p in crash_if {
        s.push_str(&format!("{}\n", p.display()));
    }
    fs::write(spec, s).unwrap();
}

/// Everything a try-on must leave byte-identical.
struct Untouched {
    profile: BTreeMap<String, (u64, u64, Vec<u8>)>,
    mods: BTreeMap<String, (u64, u64, Vec<u8>)>,
    overwrite: BTreeMap<String, (u64, u64, Vec<u8>)>,
    game: BTreeMap<String, (u64, u64, Vec<u8>)>,
    lad: BTreeMap<String, (u64, u64, Vec<u8>)>,
}

impl Untouched {
    fn of(f: &Fake) -> Untouched {
        Untouched {
            profile: tree(&f.profile),
            mods: tree(&f.mods),
            overwrite: tree(&f.inst.join("overwrite")),
            game: tree(&f.game),
            lad: tree(&f.lad),
        }
    }

    fn check(&self, f: &Fake, when: &str) {
        assert_eq!(tree(&f.profile), self.profile, "{when}: the real profile");
        assert_eq!(tree(&f.mods), self.mods, "{when}: the mod folders");
        assert_eq!(tree(&f.inst.join("overwrite")), self.overwrite, "{when}: the real Overwrite");
        assert_eq!(tree(&f.game), self.game, "{when}: the game folder");
        assert_eq!(tree(&f.lad), self.lad, "{when}: AppData plugins.txt");
    }
}

fn tryon_open(f: &Fake) -> (Arc<Core>, EventLog) {
    let (core, log) = open(f);
    core.timeline_set_ok_min(Duration::ZERO);
    core.timeline_set_timing(Duration::from_secs(30), Duration::from_millis(200));
    (core, log)
}

fn tryon_restart(f: &Fake) -> (Arc<Core>, EventLog) {
    let (core, log) = restart(f);
    core.timeline_set_ok_min(Duration::ZERO);
    (core, log)
}

fn mod_source(core: &Core, name: &str) -> TryOnSource {
    TryOnSource::Mod { mod_id: id_of(core, name) }
}

fn opts(source: TryOnSource, save: Option<&Path>) -> TryOnOptions {
    TryOnOptions {
        source,
        save: save.map(|p| p.display().to_string()),
        requirements: Vec::new(),
        instead: Vec::new(),
        pandora: false,
    }
}

/// One try-on game: launched, waited for, the state after it.
fn play(core: &Arc<Core>, log: &EventLog, n: usize) -> TryOnState {
    core.try_on_launch().unwrap();
    let exited = wait_exited(log, n);
    assert_eq!(exited["exe"], "Play");
    core.get_try_on().unwrap()
}

fn work_of(st: &TryOnState, f: &Fake) -> PathBuf {
    f.inst.join(r"dxmod\tryon").join(st.id.clone().unwrap())
}

fn files_below(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = crate::tryon::overwrite::list(dir).into_iter().map(|(r, _, _)| r).collect();
    v.sort();
    v
}

fn history(core: &Core) -> Vec<TryOnHistoryItem> {
    core.list_try_on_history().unwrap()
}

/// §15 e2e 1: an installed disabled mod, one run that writes like a game, «Выбросить»: the real
/// profile, its saves, every mod folder, the real Overwrite, the game folder and AppData are
/// byte-identical; `replaced\tryon` has the save and the new files; the timeline has the note.
#[test]
fn installed_mod_tried_then_discarded_leaves_the_build_byte_identical() {
    let _g = lock(&PROCESS_TESTS);
    assert!(doryx_vfs::pids_by_name("ModOrganizer.exe").is_empty(), "MO2 is running");
    let (f, spec) = tryon_instance("tryon-discard");
    game_writes(&f, &spec, &[]);
    let before = Untouched::of(&f);
    let (core, log) = tryon_open(&f);
    let src = mod_source(&core, "Tried Mod");
    // The plan: read-only.
    let plan = core.plan_try_on(&src).unwrap();
    assert_eq!(plan.blocked, None, "{plan:#?}");
    assert_eq!(plan.title, "Tried Mod");
    assert_eq!(plan.items.len(), 1);
    let it = &plan.items[0];
    assert_eq!((it.role, it.staged, it.mod_id), (TryOnRole::Tried, false, Some(id_of(&core, "Tried Mod"))));
    assert!(it.placement.starts_with("На своём месте"), "{}", it.placement);
    assert_eq!(it.plugins.len(), 1);
    assert_eq!((it.plugins[0].name.as_str(), it.plugins[0].light), ("Tried.esp", true));
    assert!(it.plugins[0].load_index.as_deref().is_some_and(|i| i.starts_with("FE:")), "{:?}", it.plugins[0]);
    assert!(plan.suggestions.is_empty(), "{:?}", plan.suggestions);
    assert_eq!(plan.default_save.as_deref(), Some(f.profile.join(SAVE7).display().to_string().as_str()));
    assert!(plan.needs_bytes > 0 && plan.free_bytes > plan.needs_bytes);
    assert!(plan.warnings.iter().any(|w| w.starts_with("Журналы SKSE и Papyrus общие")), "{:?}", plan.warnings);
    let v = serde_json::to_value(&plan).unwrap();
    assert_eq!(v["source"]["kind"], "mod");
    assert!(v["installedAs"].is_null() && v["slots"]["fullMax"] == 254, "{v}");
    before.check(&f, "after the plan");
    // The start.
    let st = core.start_try_on(&opts(src.clone(), Some(&f.profile.join(SAVE7)))).unwrap();
    assert!(st.active);
    assert_eq!(st.phase, TryOnPhase::Ready);
    assert_eq!(st.profile.as_deref(), Some(TRY_ON_PROFILE));
    assert_eq!(st.real_profile.as_deref(), Some("Default"));
    assert_eq!(st.save.as_deref(), Some(Path::new(SAVE7).file_name().unwrap().to_str().unwrap()));
    let tp = f.inst.join("profiles").join(TRY_ON_PROFILE);
    let mut saves: Vec<String> = fs::read_dir(tp.join("saves")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    saves.sort();
    assert_eq!(saves.len(), 2, "only the chosen save and its co-save: {saves:?}");
    let pt = fs::read_to_string(tp.join("plugins.txt")).unwrap();
    assert!(pt.contains("*Tried.esp"), "{pt}");
    let ml = fs::read_to_string(tp.join("modlist.txt")).unwrap();
    assert!(ml.contains("+Tried Mod"), "{ml}");
    let work = work_of(&st, &f);
    assert_eq!(fs::read_to_string(work.join(r"overwrite\SKSE\Plugins\Shared.json")).unwrap(), "original shared");
    assert!(work.join("overwrite.seed.json").is_file());
    assert!(core.start_try_on(&opts(src.clone(), None)).unwrap_err().0.contains("Примерка уже идёт"));
    assert!(core.plan_try_on(&src).unwrap().blocked.unwrap().contains("Примерка уже идёт"));
    // The UI knows the try-on.
    assert_eq!(core.get_instance().unwrap().unwrap().active_profile, "Default");
    assert!(core.get_instance().unwrap().unwrap().test_profiles.contains(&TRY_ON_PROFILE.to_string()));
    let row = core.list_mods().unwrap().into_iter().find(|m| m.name == "Tried Mod").unwrap();
    assert_eq!(row.try_on, Some(TryOnRole::Tried));
    assert!(!row.enabled, "the real profile still has it off");
    before.check(&f, "after the start");
    // One run.
    let st = play(&core, &log, 1);
    assert_eq!(st.phase, TryOnPhase::Deciding, "{}", st.message);
    assert_eq!(st.runs.len(), 1);
    assert_eq!(st.runs[0].outcome, RunOutcome::Ok, "{:?}", st.runs[0]);
    assert!(st.runs[0].event_id.is_some());
    assert_eq!(st.new_saves.len(), 1, "{:?}", st.new_saves);
    assert!(st.new_saves[0].file.ends_with(RUN_SAVE));
    let paths: Vec<(&str, bool, bool)> = st.files.iter().map(|x| (x.path.as_str(), x.changed, x.suggested)).collect();
    assert!(paths.contains(&(r"MCM\Settings\Tried.ini", false, true)), "{paths:?}");
    assert!(paths.contains(&(r"SKSE\Plugins\NewFromGame.json", false, true)), "{paths:?}");
    assert!(paths.contains(&(r"SKSE\Plugins\Shared.json", true, false)), "{paths:?}");
    assert!(paths.iter().any(|p| p.0.eq_ignore_ascii_case(r"Root\skse64.ini")), "the isolated Root sync: {paths:?}");
    assert_eq!(st.files_total, st.files.len());
    assert!(st.guard_notes.iter().any(|n| n.contains("вернул его как было")), "{:?}", st.guard_notes);
    assert_eq!(fs::read_to_string(f.mods.join(r"Base Mod\SKSE\Plugins\Base.json")).unwrap(), "base original");
    assert_eq!(fs::read_to_string(work.join(r"overwrite\SKSE\Plugins\Shared.json")).unwrap(), "changed in the copy");
    assert!(st.message.starts_with("1 запуск"), "{}", st.message);
    // The timeline: the game under the try-on profile, titled by the try-on.
    let evs = core.timeline_all_events();
    let game = evs.iter().find(|e| e.game.is_some() && e.profile == TRY_ON_PROFILE).expect("try-on game event");
    assert!(game.title.starts_with("Примерка «Tried Mod» — Игра"), "{}", game.title);
    assert_eq!(game.to_api().game.unwrap().try_on.as_deref(), Some("Tried Mod"));
    assert!(!evs.iter().any(|e| e.game.is_some() && e.profile == "Default"));
    // The JSON shape of the state.
    let v = serde_json::to_value(&st).unwrap();
    assert_eq!(v["phase"], "deciding");
    assert!(v["guardNotes"].is_array() && v["filesTotal"].is_number() && v["baseChanged"] == false, "{v}");
    before.check(&f, "after a run");
    // «Выбросить».
    let r = core.discard_try_on().unwrap();
    assert!(r.ok && !r.state.active);
    assert!(r.message.starts_with("Профиль «Default» не менялся и не изменится."), "{}", r.message);
    let archived = PathBuf::from(r.archived.clone().unwrap());
    assert!(archived.starts_with(f.inst.join(r"dxmod\replaced\tryon")), "{}", archived.display());
    assert!(archived.join("profile").join("saves").join(RUN_SAVE).is_file(), "the try-on save is kept");
    let kept = files_below(&archived.join("overwrite-new"));
    assert!(kept.contains(&r"MCM\Settings\Tried.ini".to_string()) && kept.contains(&r"SKSE\Plugins\Shared.json".to_string()), "{kept:?}");
    assert!(!work.exists(), "DXMod's copies are deleted");
    assert!(!tp.exists(), "the try-on profile is gone from profiles\\");
    let note = core.timeline_all_events().into_iter().rfind(|e| e.profile == "Default").unwrap();
    assert_eq!(note.kind, crate::api::TimelineEventKind::TryOn);
    assert_eq!(note.title, "Примерка: «Tried Mod» выброшен");
    assert_eq!(note.snapshot, None);
    assert_eq!(serde_json::to_value(note.to_api()).unwrap()["kind"], "try-on");
    let h = history(&core);
    assert_eq!(h.len(), 1);
    assert_eq!((h[0].decision, h[0].runs, h[0].crashes), (Decision::Discarded, 1, 0));
    let idle = core.get_try_on().unwrap();
    assert!(!idle.active && idle.phase == TryOnPhase::Idle);
    // The owner's own decision is no warning: said in `message`, with the archive's path.
    assert_eq!((idle.recovery.as_deref(), r.state.recovery.as_deref()), (None, None));
    assert!(
        idle.message.starts_with("Сейчас ничего не примеряется. Последняя примерка «Tried Mod» — выброшена. Профиль «Default» не менялся"),
        "{}",
        idle.message
    );
    assert!(idle.message.contains(&archived.display().to_string()), "{}", idle.message);
    assert_eq!(r.state.message, idle.message);
    assert!(core.list_mods().unwrap().iter().all(|m| m.try_on.is_none()));
    assert!(!core.get_instance().unwrap().unwrap().test_profiles.contains(&TRY_ON_PROFILE.to_string()));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    before.check(&f, "after «Выбросить»");
    cleanup(&f);
}

/// §15 e2e 2: «Оставить» for an installed mod with one save and one new MCM file: the real lists
/// differ only by the mod and its plugin; the save is copied as the next free number; the MCM
/// file is in the real Overwrite; the backup exists and the event has a snapshot; a timeline
/// restore brings the lists back byte for byte.
#[test]
fn installed_mod_kept_with_its_save_and_settings() {
    let _g = lock(&PROCESS_TESTS);
    let (f, spec) = tryon_instance("tryon-keep");
    game_writes(&f, &spec, &[]);
    let lists_before: Vec<(String, Vec<u8>)> =
        ["modlist.txt", "plugins.txt", "loadorder.txt"].iter().map(|n| (n.to_string(), fs::read(f.profile.join(n)).unwrap())).collect();
    let mods_before = tree(&f.mods);
    let (core, log) = tryon_open(&f);
    core.timeline_flush_now();
    let snap_before = core.timeline_all_events().into_iter().rev().find_map(|e| e.snapshot).expect("a snapshot before");
    core.start_try_on(&opts(mod_source(&core, "Tried Mod"), Some(&f.profile.join(SAVE7)))).unwrap();
    let st = play(&core, &log, 1);
    assert_eq!(st.phase, TryOnPhase::Deciding);
    // The keep plan on the current profile.
    let kp = core.plan_keep_try_on().unwrap();
    assert_eq!(kp.blocked, None, "{kp:?}");
    assert_eq!(kp.name, None, "an installed mod keeps its folder");
    assert!(kp.changes[0].contains("«Tried Mod» будет включён в «Default» на том же месте"), "{:?}", kp.changes);
    // The real folder has Save7 and Save8: the try-on Save8 becomes Save9.
    assert_eq!(kp.saves.len(), 1);
    assert_eq!(kp.saves[0].target, RUN_SAVE.replace("Save8_", "Save9_"));
    let carry: Vec<&str> = kp.files.iter().map(|x| x.path.as_str()).collect();
    assert!(carry.contains(&r"MCM\Settings\Tried.ini") && !carry.contains(&r"SKSE\Plugins\Shared.json"), "{carry:?}");
    let backups = super::backup_dirs(&f).len();
    let r = core
        .keep_try_on(&TryOnKeepOptions {
            copy_saves: vec![st.new_saves[0].file.clone()],
            carry_files: vec![r"MCM\Settings\Tried.ini".into()],
            name: None,
            section: None,
        })
        .unwrap();
    assert!(r.ok && !r.state.active, "{}", r.message);
    assert!(r.message.contains("Перенесено сохранений: 1") && r.message.contains("файлов настроек: 1"), "{}", r.message);
    assert_eq!(r.state.recovery, None, "a normal keep is no warning");
    assert_eq!(r.state.message, format!("Сейчас ничего не примеряется. Последняя примерка «Tried Mod» — оставлена. {}", r.message));
    // The lists: the mod on where it is, its plugin active; nothing else changed.
    let ml = modlist(&f);
    assert!(ml.contains("+Tried Mod\r\n") && !ml.contains("-Tried Mod"), "{ml}");
    let strip = |s: &str, x: &str| s.replace(x, "");
    assert_eq!(strip(&ml, "+Tried Mod\r\n"), strip(&String::from_utf8(lists_before[0].1.clone()).unwrap(), "-Tried Mod\r\n"));
    let pt = fs::read_to_string(f.profile.join("plugins.txt")).unwrap();
    assert!(pt.contains("*Tried.esp"), "{pt}");
    // The save: copied with its number changed only.
    let copied = f.profile.join("saves").join(RUN_SAVE.replace("Save8_", "Save9_"));
    assert_eq!(fs::read_to_string(&copied).unwrap(), "save made in the try-on");
    assert!(f.profile.join("saves").join("Save8_2ABE283C_0_4C756E61726973_Whiterun_000090_20261110_2_1.ess").is_file());
    // The settings file in the real Overwrite; the run's other files were not carried.
    assert_eq!(fs::read_to_string(f.inst.join(r"overwrite\MCM\Settings\Tried.ini")).unwrap(), "[Tried] bOn=1");
    assert_eq!(fs::read_to_string(f.inst.join(r"overwrite\SKSE\Plugins\Shared.json")).unwrap(), "original shared");
    assert!(!f.inst.join(r"overwrite\SKSE\Plugins\NewFromGame.json").exists());
    assert!(super::backup_dirs(&f).len() > backups, "a profile backup first");
    // The event: an enable with a snapshot.
    let ev = core.timeline_all_events().into_iter().rfind(|e| e.profile == "Default").unwrap();
    assert_eq!(ev.kind, crate::api::TimelineEventKind::Enable);
    assert_eq!(ev.title, "Оставлен после примерки: «Tried Mod»");
    assert!(ev.snapshot.is_some());
    assert_eq!(r.event_id.as_deref(), Some(ev.id.as_str()));
    assert!(ev.detail.as_deref().is_some_and(|d| d.contains("перенесено сохранений: 1")), "{:?}", ev.detail);
    // The try-on profile went to replaced, its saves with it (they were copied, not moved).
    let archived = PathBuf::from(r.archived.unwrap());
    assert!(archived.join("profile").join("saves").join(RUN_SAVE).is_file());
    assert!(!f.inst.join("profiles").join(TRY_ON_PROFILE).exists());
    assert_eq!(history(&core)[0].decision, Decision::Kept);
    assert_eq!(tree(&f.mods), mods_before, "an installed mod: no mod folder changed");
    // «Машина времени» brings the lists back byte for byte.
    core.restore_snapshot(&snap_before).unwrap();
    for (n, data) in &lists_before {
        assert_eq!(&fs::read(f.profile.join(n)).unwrap(), data, "{n} after the restore");
    }
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

fn zip_to(path: &Path, files: &[(&str, Vec<u8>)]) {
    use std::io::Write as _;
    let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    for (n, d) in files {
        w.start_file(*n, o).unwrap();
        w.write_all(d).unwrap();
    }
    w.finish().unwrap();
}

/// §15 e2e 3: an archive (simple zip) is unpacked into DXMod's own folder outside `mods\`, tried,
/// then kept: the name-taken path first, then the folder renamed into `mods\` with its `meta.ini`
/// like an install, `.meta installed=true`, the downloads list says installed. A FOMOD archive's
/// finished session is tried and kept the same way.
#[test]
fn archives_simple_and_fomod_tried_and_kept() {
    let _g = lock(&PROCESS_TESTS);
    let (f, spec) = tryon_instance("tryon-archive");
    game_writes(&f, &spec, &[]);
    let downloads = f.inst.join("downloads");
    fs::create_dir_all(&downloads).unwrap();
    let zip_path = downloads.join("Fresh Screens-167786-3-0-1700000000.zip");
    zip_to(
        &zip_path,
        &[("Fresh Screens/Fresh.esp", tes4(false, true, &["Skyrim.esm"])), ("Fresh Screens/textures/screen.dds", b"screen".to_vec())],
    );
    write(
        &PathBuf::from(format!("{}.meta", zip_path.display())),
        "[General]\r\ngameName=skyrimspecialedition\r\nmodID=167786\r\nfileID=500\r\nversion=3.0\r\ninstalled=false\r\n",
    );
    let real_before = tree(&f.profile);
    let (core, log) = tryon_open(&f);
    assert!(!core.list_downloads().unwrap().iter().find(|d| d.file.starts_with("Fresh Screens")).unwrap().installed);
    let src = TryOnSource::Archive { archive: zip_path.display().to_string(), fomod_session: None };
    let plan = core.plan_try_on(&src).unwrap();
    assert_eq!(plan.blocked, None, "{plan:#?}");
    assert_eq!(plan.installed_as, None);
    let it = &plan.items[0];
    assert!(it.staged && it.mod_id.is_none(), "{it:?}");
    assert_eq!(it.plugins.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Fresh.esp"]);
    // No save: «Новая игра».
    let st = core.start_try_on(&opts(src, None)).unwrap();
    let work = work_of(&st, &f);
    let staged_name = st.items[0].name.clone();
    assert!(work.join("mods").join(&staged_name).join("Fresh.esp").is_file(), "staged outside mods\\");
    assert!(!f.mods.join(&staged_name).exists(), "nothing in mods\\");
    assert_eq!(fs::read_dir(f.inst.join("profiles").join(TRY_ON_PROFILE).join("saves")).unwrap().count(), 0);
    assert_eq!(tree(&f.profile), real_before);
    let tp_plugins = fs::read_to_string(f.inst.join("profiles").join(TRY_ON_PROFILE).join("plugins.txt")).unwrap();
    assert!(tp_plugins.contains("*Fresh.esp"), "{tp_plugins}");
    let st = play(&core, &log, 1);
    assert_eq!(st.runs[0].outcome, RunOutcome::Ok);
    let row = core.list_downloads().unwrap().into_iter().find(|d| d.file.starts_with("Fresh Screens")).unwrap();
    assert!(!row.installed, "not installed while only tried");
    // A taken name is refused before anything changes.
    fs::create_dir_all(f.mods.join("Taken Name")).unwrap();
    let e = core
        .keep_try_on(&TryOnKeepOptions { name: Some("Taken Name".into()), ..TryOnKeepOptions::default() })
        .unwrap_err();
    assert!(e.0.contains("Мод с именем «Taken Name» уже есть"), "{e}");
    assert_eq!(core.get_try_on().unwrap().phase, TryOnPhase::Deciding);
    assert_eq!(tree(&f.profile), real_before, "a refused keep changes nothing");
    let kp = core.plan_keep_try_on().unwrap();
    assert_eq!(kp.name.as_deref(), Some(staged_name.as_str()));
    assert!(!kp.name_taken);
    let r = core.keep_try_on(&TryOnKeepOptions::default()).unwrap();
    assert!(r.ok, "{}", r.message);
    let dir = f.mods.join(&staged_name);
    assert!(dir.join("Fresh.esp").is_file() && dir.join("meta.ini").is_file());
    let meta = fs::read_to_string(dir.join("meta.ini")).unwrap();
    assert!(meta.contains("modid=167786") && meta.contains("installationFile="), "{meta}");
    assert!(modlist(&f).contains(&format!("+{staged_name}\r\n")));
    assert!(fs::read_to_string(f.profile.join("plugins.txt")).unwrap().contains("*Fresh.esp"));
    assert!(fs::read_to_string(format!("{}.meta", zip_path.display())).unwrap().contains("installed=true"));
    assert!(core.list_downloads().unwrap().iter().find(|d| d.file.starts_with("Fresh Screens")).unwrap().installed);
    assert!(!work.exists());
    let ev = core.timeline_all_events().into_iter().rfind(|e| e.profile == "Default").unwrap();
    assert_eq!(ev.kind, crate::api::TimelineEventKind::Install);
    // The same Nexus mod, an older file of it: already installed (`installedAs`).
    let older = downloads.join("Fresh Screens-167786-2-0-1600000000.zip");
    zip_to(&older, &[("Fresh Screens/Fresh.esp", tes4(false, true, &["Skyrim.esm"]))]);
    let plan = core.plan_try_on(&TryOnSource::Archive { archive: older.display().to_string(), fomod_session: None }).unwrap();
    let ia = plan.installed_as.clone().expect("installed as");
    assert_eq!((ia.name.as_str(), ia.enabled), (staged_name.as_str(), true));
    assert!(plan.warnings.iter().any(|w| w.contains("уже установлен как")), "{:?}", plan.warnings);
    assert!(core.list_downloads().unwrap().iter().find(|d| d.file.starts_with("Fresh Screens-167786-2")).unwrap().installed);
    // FOMOD: the finished session of the wizard is tried and kept.
    let fz = downloads.join("Body Pack-42-1-0-1700000000.zip");
    zip_to(
        &fz,
        &[
            ("fomod/ModuleConfig.xml", FOMOD_CONFIG.as_bytes().to_vec()),
            ("Core/BodyPack.esp", tes4(false, true, &["Skyrim.esm"])),
            ("CBBE/meshes/body.nif", b"cbbe".to_vec()),
            ("UNP/meshes/body.nif", b"unp".to_vec()),
        ],
    );
    let crate::install::FomodNext::Step { step } = core.fomod_start(&fz.display().to_string()).unwrap() else { panic!("a step") };
    let v = serde_json::to_value(&step).unwrap();
    let group = v["groups"][0]["id"].as_str().unwrap().to_string();
    let unp = v["groups"][0]["options"][1]["id"].as_str().unwrap().to_string();
    let sel = std::collections::HashMap::from([(group, vec![unp])]);
    assert!(matches!(core.fomod_next(&step.session, &sel).unwrap(), crate::install::FomodNext::Done { .. }));
    let src = TryOnSource::Archive { archive: fz.display().to_string(), fomod_session: Some(step.session.clone()) };
    let plan = core.plan_try_on(&src).unwrap();
    assert_eq!(plan.title, "Body Pack");
    let st = core.start_try_on(&opts(src, None)).unwrap();
    let staged = work_of(&st, &f).join("mods").join("Body Pack");
    assert_eq!(fs::read(staged.join(r"meshes\body.nif")).unwrap(), b"unp");
    assert!(!staged.join("fomod").exists());
    play(&core, &log, 2);
    // «Рецепты»: nothing is recorded while it is only tried; the keep records the choices under
    // the name it was kept as.
    let choices = || crate::recipes::fomod_choices::load(&f.inst.join("dxmod"));
    assert!(choices().mods.is_empty(), "a try-on alone records nothing");
    // The same choices of another archive, an earlier mod of this name: not «recorded already».
    let same = vec![crate::recipes::fomod_choices::FomodStepChoice { step: "Тело".into(), group: "Body".into(), options: vec!["UNP".into()] }];
    crate::recipes::fomod_choices::record(&f.inst.join("dxmod"), "body pack", "Body Pack-42-0-9-1600000000.zip", same).unwrap();
    let r = core
        .keep_try_on(&TryOnKeepOptions { name: Some("Body Pack".into()), ..TryOnKeepOptions::default() })
        .unwrap();
    assert!(r.ok);
    let rec = choices();
    let rec = rec.get("Body Pack").expect("the keep records the FOMOD choices");
    assert_eq!(rec.archive, "Body Pack-42-1-0-1700000000.zip");
    assert_eq!(
        rec.steps,
        [crate::recipes::fomod_choices::FomodStepChoice { step: "Тело".into(), group: "Body".into(), options: vec!["UNP".into()] }]
    );
    assert_eq!(fs::read(f.mods.join(r"Body Pack\meshes\body.nif")).unwrap(), b"unp");
    assert!(fs::read_to_string(f.profile.join("plugins.txt")).unwrap().contains("*BodyPack.esp"));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

const FOMOD_CONFIG: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<config xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://qconsulting.ca/fo3/ModConfig5.0.xsd">
  <moduleName>Body Pack</moduleName>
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

/// §15 e2e 4–5: «Вместо» (variants with the same plugin name: the tried one's plugin placed,
/// the other mod off; the keep disables it) and a requirement (a master in a disabled mod:
/// refused until ticked, then the run loads).
#[test]
fn instead_variants_and_requirements() {
    let _g = lock(&PROCESS_TESTS);
    let (f, spec) = tryon_instance("tryon-instead");
    game_writes(&f, &spec, &[]);
    let (core, log) = tryon_open(&f);
    // «Вместо»: UI 21X9 suggests turning UI 16X9 off.
    let plan = core.plan_try_on(&mod_source(&core, "UI 21X9")).unwrap();
    let s = plan.suggestions.iter().find(|s| s.name == "UI 16X9").unwrap_or_else(|| panic!("{:?}", plan.suggestions));
    assert_eq!((s.role, s.checked), (SuggestionRole::Instead, true));
    assert!(s.reason.contains("вариант"), "{}", s.reason);
    assert!(plan.items.iter().any(|i| i.role == TryOnRole::Instead && i.name == "UI 16X9"), "checked suggestions applied");
    let mut o = opts(mod_source(&core, "UI 21X9"), None);
    o.instead = vec![id_of(&core, "UI 16X9")];
    core.start_try_on(&o).unwrap();
    let tp = f.inst.join("profiles").join(TRY_ON_PROFILE);
    let ml = fs::read_to_string(tp.join("modlist.txt")).unwrap();
    assert!(ml.contains("+UI 21X9") && ml.contains("-UI 16X9"), "{ml}");
    assert!(fs::read_to_string(tp.join("plugins.txt")).unwrap().contains("*UI.esp"));
    play(&core, &log, 1);
    assert!(core.list_mods().unwrap().iter().any(|m| m.name == "UI 16X9" && m.try_on == Some(TryOnRole::Instead)));
    core.keep_try_on(&TryOnKeepOptions::default()).unwrap();
    let ml = modlist(&f);
    assert!(ml.contains("+UI 21X9") && ml.contains("-UI 16X9"), "{ml}");
    assert!(fs::read_to_string(f.profile.join("plugins.txt")).unwrap().contains("*UI.esp"));
    // A requirement: NeedsLib.esp needs Lib.esm of the disabled «Lib Mod».
    let src = mod_source(&core, "Needs Lib");
    let plan = core.plan_try_on(&src).unwrap();
    let req = plan.suggestions.iter().find(|s| s.name == "Lib Mod").unwrap_or_else(|| panic!("{:?}", plan.suggestions));
    assert_eq!((req.role, req.checked), (SuggestionRole::Requirement, true));
    assert!(req.reason.contains("Lib.esm"), "{}", req.reason);
    assert_eq!(plan.blocked, None, "the ticked requirement is applied: {:?}", plan.blocked);
    let e = core.start_try_on(&opts(src.clone(), None)).unwrap_err();
    assert!(e.0.contains("нет мастера «Lib.esm»") && e.0.contains("Включите «Lib Mod»"), "{e}");
    assert!(!tp.exists() && !f.inst.join(r"dxmod\tryon\tryon.json").exists(), "a refusal leaves nothing");
    let mut o = opts(src, None);
    o.requirements = vec![id_of(&core, "Lib Mod")];
    core.start_try_on(&o).unwrap();
    let pt = fs::read_to_string(tp.join("plugins.txt")).unwrap();
    let lo = fs::read_to_string(tp.join("loadorder.txt")).unwrap();
    assert!(pt.contains("*Lib.esm") && pt.contains("*NeedsLib.esp"), "{pt}");
    let (a, b) = (lo.find("Lib.esm").unwrap(), lo.find("NeedsLib.esp").unwrap());
    assert!(a < b, "the master loads first: {lo}");
    let st = play(&core, &log, 2);
    assert_eq!(st.items.iter().find(|i| i.name == "Lib Mod").unwrap().role, TryOnRole::Requirement);
    core.discard_try_on().unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// §15 e2e 6: a crash when the tried mod's DLL is visible: the run's `crash`, `CrashReport.tryOn`,
/// the suspect's mod is the tried mod; the same signature already in the logs outside try-ons is
/// `seenBefore`; a hunt is refused during the try-on.
#[test]
fn a_crash_in_a_try_on_is_linked_and_mapped_to_the_set() {
    let _g = lock(&PROCESS_TESTS);
    let (f, spec) = tryon_instance("tryon-crash");
    game_writes(&f, &spec, &[f.data.join(r"SKSE\Plugins\TriedDll.dll")]);
    // The same crash happened before, without a try-on.
    write(
        &f.my_games.join(r"SKSE\crash-2026-11-10-10-00-00.log"),
        "Skyrim SSE v1.6.1170\nCrashLoggerSSE v1-27-0-0\n\nUnhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FF600001234 TriedDll.dll+0001234\tmov rcx, [rcx+0x130]\n\nCALL STACK ([P]robable / [S]tack scan):\n\t[ 0][P] 0x7FF600001234 TriedDll.dll+0001234\n\nPLUGINS:\n\t[ 0]     Skyrim.esm\n",
    );
    let (core, log) = tryon_open(&f);
    core.start_try_on(&opts(mod_source(&core, "Tried Mod"), None)).unwrap();
    let st = play(&core, &log, 1);
    assert_eq!(st.runs[0].outcome, RunOutcome::Crash, "{:?}\n{}", st.runs[0], fs::read_to_string(f.base.join("game.txt")).unwrap_or_default());
    let crash = st.crash.clone().expect("the crash of the run");
    assert_eq!(crash.signature, SIG);
    let dll = crash.suspects.iter().find(|s| s.name.eq_ignore_ascii_case("TriedDll.dll")).unwrap_or_else(|| panic!("{:?}", crash.suspects));
    assert_eq!(dll.r#mod.as_deref(), Some("Tried Mod"), "mapped against the try-on set");
    assert!(crash.set_suspected);
    let seen = crash.seen_before.clone().expect("seen before");
    assert_eq!(seen.count, 1);
    assert!(seen.last.starts_with("2026-11-10"), "{}", seen.last);
    // The crash report knows its try-on.
    let reports = core.list_crash_reports().unwrap();
    let r = reports.iter().find(|r| Some(&r.id) == st.runs[0].crash_id.as_ref()).unwrap();
    assert_eq!(r.try_on.as_ref().map(|t| t.title.as_str()), Some("Tried Mod"));
    assert_eq!(serde_json::to_value(r).unwrap()["tryOn"]["title"], "Tried Mod");
    let old = reports.iter().find(|r| r.id == "crash-2026-11-10-10-00-00.log").unwrap();
    assert!(old.try_on.is_none() && serde_json::to_value(old).unwrap().get("tryOn").is_none());
    // A hunt is refused meanwhile.
    let e = core
        .start_hunt(&crate::api::HuntOptions { signature: None, candidates: crate::api::HuntCandidates::AllEnabled, save: None })
        .unwrap_err();
    assert!(e.0.contains("Идёт примерка «Tried Mod»"), "{e}");
    let h = core.discard_try_on().unwrap();
    assert!(h.ok);
    assert_eq!(history(&core)[0].crashes, 1);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// A simulated power cut during a try-on game: DXMod never saw the exit and never restored what
/// the game changed in place — `tryon.json` has the run open, the guard has the restore due.
fn cut_during_game(f: &Fake, text: &str) {
    std::thread::sleep(Duration::from_millis(20));
    fs::write(f.mods.join(r"Base Mod\SKSE\Plugins\Base.json"), text).unwrap();
    let file = f.inst.join(r"dxmod\tryon\tryon.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let runs = v["runs"].as_array_mut().unwrap();
    let last = runs.last_mut().unwrap();
    last["endedMs"] = Value::Null;
    last["outcome"] = Value::Null;
    v["phase"] = Value::String("running".into());
    fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    let guard = f.inst.join(r"dxmod\tryon\guard\manifest.json");
    let mut g: Value = serde_json::from_slice(&fs::read(&guard).unwrap()).unwrap();
    g["pending"] = Value::Bool(true);
    fs::write(&guard, serde_json::to_vec(&g).unwrap()).unwrap();
}

fn fresh_zip(f: &Fake) -> PathBuf {
    let downloads = f.inst.join("downloads");
    fs::create_dir_all(&downloads).unwrap();
    let z = downloads.join("Cut Mod-555-1-0-1700000000.zip");
    if !z.exists() {
        zip_to(&z, &[("Cut Mod/Cut.esp", tes4(false, true, &["Skyrim.esm"])), ("Cut Mod/textures/cut.dds", b"cut".to_vec())]);
    }
    z
}

fn work_folders(f: &Fake) -> Vec<String> {
    fs::read_dir(f.inst.join(r"dxmod\tryon"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "guard" && n != "history")
        .collect()
}

/// §15 e2e 7: a power cut at every journal point — preparing after `staged` / the profile
/// rename / the profile / the Overwrite copy; running (guard pending); keeping before and after
/// the point of no return, after the lists, during the saves; discarding. Each ends in the state
/// of §8 with the real profile byte-identical (or fully kept).
#[test]
fn power_cuts_at_every_journal_point() {
    let _g = lock(&PROCESS_TESTS);
    let (f, spec) = tryon_instance("tryon-cuts");
    game_writes(&f, &spec, &[]);
    let zip = fresh_zip(&f);
    let arch = || TryOnSource::Archive { archive: zip.display().to_string(), fomod_session: None };
    let before = Untouched::of(&f);
    // Preparing.
    for at in ["staged", "profile-pending", "profile", "overwrite"] {
        let (core, _log) = tryon_open(&f);
        *lock(&core.tryon.cut_at) = Some(at);
        let e = core.start_try_on(&opts(arch(), Some(&f.profile.join(SAVE7)))).unwrap_err();
        assert_eq!(e.0, crate::tryon::CUT, "{at}");
        assert!(f.inst.join(r"dxmod\tryon\tryon.json").is_file(), "{at}: the journal stays");
        assert!(core.wait_background(Duration::from_secs(60)));
        drop(core);
        let (core, _log) = tryon_restart(&f);
        let st = core.get_try_on().unwrap();
        assert!(!st.active, "{at}");
        assert!(st.recovery.as_deref().is_some_and(|r| r.starts_with("Подготовка примерки прервалась")), "{at}: {:?}", st.recovery);
        assert!(!f.inst.join(r"dxmod\tryon\tryon.json").exists(), "{at}");
        assert!(!f.inst.join("profiles").join(TRY_ON_PROFILE).exists(), "{at}: the try-on profile is removed");
        assert!(work_folders(&f).is_empty(), "{at}: {:?}", work_folders(&f));
        assert_eq!(history(&core)[0].decision, Decision::Interrupted, "{at}");
        assert!(core.wait_background(Duration::from_secs(60)));
        drop(core);
        before.check(&f, at);
    }
    // Running: the game changed a config in place and DXMod died.
    let (core, log) = tryon_open(&f);
    core.start_try_on(&opts(mod_source(&core, "Tried Mod"), Some(&f.profile.join(SAVE7)))).unwrap();
    play(&core, &log, 1);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cut_during_game(&f, "changed during the cut");
    let (core, _log) = tryon_restart(&f);
    let st = core.get_try_on().unwrap();
    assert_eq!(st.phase, TryOnPhase::Deciding);
    assert!(st.recovery.as_deref().is_some_and(|r| r.starts_with("Примерка прервалась")), "{:?}", st.recovery);
    assert_eq!(st.runs[0].outcome, RunOutcome::Unknown);
    assert!(st.runs[0].note.as_deref().is_some_and(|n| n.contains("DXMod не видел")), "{:?}", st.runs[0]);
    assert_eq!(fs::read_to_string(f.mods.join(r"Base Mod\SKSE\Plugins\Base.json")).unwrap(), "base original", "put back at open");
    before.check(&f, "running");
    // Keeping before the point of no return: back to «решите», nothing changed.
    *lock(&core.tryon.cut_at) = Some("keep-backup");
    assert_eq!(core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, crate::tryon::CUT);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let (core, _log) = tryon_restart(&f);
    let st = core.get_try_on().unwrap();
    assert_eq!(st.phase, TryOnPhase::Deciding);
    assert_eq!(st.recovery.as_deref(), Some("Оставление прервалось до изменений — решите снова."));
    before.check(&f, "keep before the point of no return");
    core.discard_try_on().unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    before.check(&f, "the discard after it");
    // Keeping an archive after its point of no return, after the lists, during the saves.
    for at in ["keep-moved", "keep-lists", "keep-save"] {
        let (core, log) = tryon_open(&f);
        let st = core.start_try_on(&opts(arch(), Some(&f.profile.join(SAVE7)))).unwrap();
        let name = st.items[0].name.clone();
        let n = game_states(&log).iter().filter(|v| v["state"] == "exited").count() + 1;
        let st = play(&core, &log, n);
        let save = st.new_saves[0].file.clone();
        *lock(&core.tryon.cut_at) = Some(at);
        let e = core.keep_try_on(&TryOnKeepOptions { copy_saves: vec![save], ..TryOnKeepOptions::default() }).unwrap_err();
        assert_eq!(e.0, crate::tryon::CUT, "{at}");
        assert!(core.wait_background(Duration::from_secs(60)));
        drop(core);
        let (core, _log) = tryon_restart(&f);
        let st = core.get_try_on().unwrap();
        assert!(!st.active, "{at}: finished forward: {:?} {:?}", st.recovery, st.message);
        assert!(st.recovery.as_deref().is_some_and(|r| r.starts_with("Оставление прервалось: мод уже в папке модов")), "{at}: {:?}", st.recovery);
        assert!(f.mods.join(&name).join("Cut.esp").is_file(), "{at}");
        assert!(modlist(&f).contains(&format!("+{name}\r\n")), "{at}");
        let copies: Vec<String> = fs::read_dir(f.profile.join("saves"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with("_Tamriel_000150_20261118160000_2_1.ess"))
            .collect();
        assert_eq!(copies.len(), 1, "{at}: the save is copied exactly once: {copies:?}");
        let ev = core.timeline_all_events().into_iter().rfind(|e| e.profile == "Default").unwrap();
        assert!(ev.title.starts_with("Оставлен после примерки"), "{at}: {}", ev.title);
        assert_eq!(history(&core)[0].decision, Decision::Kept, "{at}");
        assert!(work_folders(&f).is_empty(), "{at}");
        // Back to the start for the next point: the kept mod and the copied save go away.
        core.set_mods_enabled(&[id_of(&core, &name)], false).unwrap();
        assert!(core.wait_background(Duration::from_secs(60)));
        drop(core);
        for c in copies {
            fs::remove_file(f.profile.join("saves").join(&c)).unwrap();
        }
        let ml = modlist(&f).replace(&format!("-{name}\r\n"), "");
        fs::write(f.profile.join("modlist.txt"), ml).unwrap();
        fs::remove_dir_all(f.mods.join(&name)).unwrap();
        let _ = fs::remove_file(format!("{}.meta", zip.display()));
    }
    // Discarding, after the profile and after the files.
    for at in ["discard-profile", "discard-files"] {
        let (core, log) = tryon_open(&f);
        core.start_try_on(&opts(mod_source(&core, "Tried Mod"), None)).unwrap();
        let n = game_states(&log).iter().filter(|v| v["state"] == "exited").count() + 1;
        play(&core, &log, n);
        *lock(&core.tryon.cut_at) = Some(at);
        assert_eq!(core.discard_try_on().unwrap_err().0, crate::tryon::CUT, "{at}");
        assert!(core.wait_background(Duration::from_secs(60)));
        drop(core);
        let (core, _log) = tryon_restart(&f);
        assert!(!core.get_try_on().unwrap().active, "{at}");
        assert!(!f.inst.join("profiles").join(TRY_ON_PROFILE).exists(), "{at}");
        assert!(work_folders(&f).is_empty(), "{at}");
        let note = core.timeline_all_events().into_iter().rfind(|e| e.profile == "Default").unwrap();
        assert_eq!(note.title, "Примерка: «Tried Mod» выброшен", "{at}");
        assert!(core.wait_background(Duration::from_secs(60)));
        drop(core);
    }
    cleanup(&f);
}

/// §15 e2e 9: ИГРАТЬ during a try-on stays the normal game: an unseen try-on run is settled and
/// put back first, and the normal session's crash log never counts for the try-on.
#[test]
fn normal_play_during_a_try_on_settles_it_first_and_never_counts_for_it() {
    let _g = lock(&PROCESS_TESTS);
    let (f, spec) = tryon_instance("tryon-normal");
    game_writes(&f, &spec, &[]);
    let (core, log) = tryon_open(&f);
    core.start_try_on(&opts(mod_source(&core, "Tried Mod"), None)).unwrap();
    play(&core, &log, 1);
    // The run «did not end» (as after a cut), the game changed a config in place.
    cut_during_game(&f, "changed during the cut");
    core.tryon_session_changed();
    // The normal game writes nothing and crashes (Base Mod's file is visible there).
    fs::write(&spec, format!("{}\n{SIG}\n{}\n", f.my_games.join("SKSE").display(), f.data.join(r"textures\a.txt").display())).unwrap();
    core.launch("Play").unwrap();
    let exited = wait_exited(&log, 2);
    assert_eq!(exited["crashed"], true, "the normal session crashed");
    assert_eq!(fs::read_to_string(f.mods.join(r"Base Mod\SKSE\Plugins\Base.json")).unwrap(), "base original");
    let st = core.get_try_on().unwrap();
    assert_eq!(st.phase, TryOnPhase::Deciding);
    assert_ne!(st.runs[0].outcome, RunOutcome::Crash, "the normal session's crash log is not the try-on's: {:?}", st.runs[0]);
    assert!(st.runs[0].note.as_deref().is_some_and(|n| n.contains("DXMod не видел")), "{:?}", st.runs[0]);
    assert!(st.crash.is_none());
    // The normal game was the user's profile: the timeline has it under «Default».
    assert!(core.timeline_all_events().iter().any(|e| e.game.is_some() && e.profile == "Default"));
    core.discard_try_on().unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// §15 e2e 8: refusals — a hunt, MO2 and the game running, a restore, «Склад», not enough
/// space, the slot limit; the tried mod enabled meanwhile.
#[test]
fn refusals_of_the_try_on() {
    let _g = lock(&PROCESS_TESTS);
    let (f, spec) = tryon_instance("tryon-refuse");
    game_writes(&f, &spec, &[]);
    let (core, log) = tryon_open(&f);
    let src = mod_source(&core, "Tried Mod");
    // A hunt.
    core.start_hunt(&crate::api::HuntOptions { signature: None, candidates: crate::api::HuntCandidates::AllEnabled, save: None })
        .unwrap();
    let plan = core.plan_try_on(&src).unwrap();
    assert_eq!(plan.blocked.as_deref(), Some("Идёт охота на виновника вылета. Завершите её, затем начинайте примерку."));
    assert!(core.start_try_on(&opts(src.clone(), None)).unwrap_err().0.starts_with("Идёт охота"));
    core.stop_hunt(false).unwrap();
    assert_eq!(core.plan_try_on(&src).unwrap().blocked, None);
    // «Склад» works.
    lock(&core.dedup.st).busy = Some("applying");
    assert!(core.plan_try_on(&src).unwrap().blocked.is_some());
    assert!(core.start_try_on(&opts(src.clone(), None)).is_err());
    lock(&core.dedup.st).busy = None;
    // Not enough space.
    *lock(&core.tryon.free_space) = Some(1000);
    let plan = core.plan_try_on(&src).unwrap();
    assert!(plan.blocked.as_deref().is_some_and(|b| b.starts_with("Мало места на диске")), "{:?}", plan.blocked);
    assert!(core.start_try_on(&opts(src.clone(), None)).unwrap_err().0.starts_with("Мало места"));
    *lock(&core.tryon.free_space) = None;
    // MO2 of this instance, then the game.
    for exe in [f.inst.join("ModOrganizer.exe"), f.base.join(r"other\SkyrimSE.exe")] {
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::copy(probe_exe(), &exe).unwrap();
        let mut child = std::process::Command::new(&exe).args(["--sleep", "20000"]).current_dir(&f.base).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let plan = core.plan_try_on(&src).unwrap();
        assert!(plan.blocked.as_deref().is_some_and(|b| b.contains("закройте игру и MO2")), "{}: {:?}", exe.display(), plan.blocked);
        assert!(core.start_try_on(&opts(src.clone(), None)).is_err());
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_file(&exe);
    }
    assert!(!f.inst.join("profiles").join(TRY_ON_PROFILE).exists(), "nothing was created");
    // What is never tried.
    let e = core.plan_try_on(&mod_source(&core, "Base Mod")).unwrap_err();
    assert_eq!(e.0, "Этот мод уже включён в «Default» — примерять нечего.");
    let e = core.plan_try_on(&mod_source(&core, "Gameplay_separator")).unwrap_err();
    assert!(e.0.contains("разделитель"), "{e}");
    write(&f.mods.join(r"Pandora_Output\meshes\x.hkx"), "out");
    let ml = modlist(&f);
    let (head, rest) = ml.split_once("\r\n").unwrap();
    fs::write(f.profile.join("modlist.txt"), format!("{head}\r\n-Pandora_Output\r\n{rest}")).unwrap();
    core.set_active_profile("Default").unwrap();
    let e = core.plan_try_on(&mod_source(&core, "Pandora_Output")).unwrap_err();
    assert!(e.0.starts_with("Это вывод генератора"), "{e}");
    // The tried mod enabled meanwhile: the launch refuses, the try-on can only be discarded.
    core.start_try_on(&opts(mod_source(&core, "Tried Mod"), None)).unwrap();
    core.set_mods_enabled(&[id_of(&core, "Tried Mod")], true).unwrap();
    let e = core.try_on_launch().unwrap_err();
    assert!(e.0.contains("уже включён в «Default»"), "{e}");
    assert!(core.discard_try_on().unwrap().ok);
    core.set_mods_enabled(&[id_of(&core, "Tried Mod")], false).unwrap();
    // The slot limit: 251 full plugins more make the 254 full; a mod with 2 more is refused.
    for i in 0..251 {
        write(&f.mods.join("Many Plugins").join(format!("Full{i:03}.esp")), tes4(false, false, &["Skyrim.esm"]));
    }
    write(&f.mods.join(r"Two Full\TwoA.esp"), tes4(false, false, &["Skyrim.esm"]));
    write(&f.mods.join(r"Two Full\TwoB.esp"), tes4(false, false, &["Skyrim.esm"]));
    let ml = modlist(&f);
    let (head, rest) = ml.split_once("\r\n").unwrap();
    fs::write(f.profile.join("modlist.txt"), format!("{head}\r\n-Two Full\r\n+Many Plugins\r\n{rest}")).unwrap();
    let pt = fs::read_to_string(f.profile.join("plugins.txt")).unwrap();
    let extra: String = (0..251).map(|i| format!("*Full{i:03}.esp\r\n")).collect();
    fs::write(f.profile.join("plugins.txt"), format!("{pt}{extra}")).unwrap();
    core.set_active_profile("Default").unwrap();
    let full = core.with_session(|s| Ok(s.plugins.counts.active_full)).unwrap();
    assert!(full >= 253, "{full}");
    let plan = core.plan_try_on(&mod_source(&core, "Two Full")).unwrap();
    assert!(plan.slots.full > 254, "{:?}", plan.slots);
    // A tick resolves it: not `blocked` (the dialog keeps «Начать» enabled), a warning.
    assert_eq!(plan.blocked, None, "{plan:#?}");
    assert!(plan.warnings.iter().any(|w| w.starts_with("Полных плагинов будет")), "{:?}", plan.warnings);
    let free = plan.suggestions.iter().find(|s| s.reason == "освобождает полный слот" && s.name == "Many Plugins");
    let free = free.unwrap_or_else(|| panic!("{:?}", plan.suggestions));
    assert_eq!((free.role, free.checked), (SuggestionRole::Instead, false));
    // Without the tick the start refuses with what to tick…
    let e = core.start_try_on(&opts(mod_source(&core, "Two Full"), None)).unwrap_err();
    assert!(e.0.starts_with("Полных плагинов будет") && e.0.contains("освобождает полный слот"), "{e}");
    assert!(!f.inst.join("profiles").join(TRY_ON_PROFILE).exists(), "a refusal leaves nothing");
    // …and with the owner's slot-freeing «вместо» it starts.
    let mut o = opts(mod_source(&core, "Two Full"), None);
    o.instead = vec![free.mod_id];
    let st = core.start_try_on(&o).unwrap();
    assert_eq!(st.phase, TryOnPhase::Ready, "{}", st.message);
    assert!(st.items.iter().any(|i| i.role == TryOnRole::Instead && i.name == "Many Plugins"), "{:?}", st.items);
    let tp = f.inst.join("profiles").join(TRY_ON_PROFILE);
    let pt = fs::read_to_string(tp.join("plugins.txt")).unwrap();
    assert!(pt.contains("*TwoA.esp") && pt.contains("*TwoB.esp") && !pt.contains("*Full000.esp"), "{pt}");
    assert!(core.discard_try_on().unwrap().ok);
    let _ = log;
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// §15 e2e 10: the try-on Pandora build (the fake Pandora): the output goes to `<work>\pandora`,
/// Pandora's `Settings.json` is put back, the real «Pandora_Output OSTIM» and `dxmod\regen` are
/// untouched, the new patch is ticked in the try-on's selection; the try-on launch maps the
/// try-on output in place of the real one.
#[test]
fn the_try_on_pandora_build_never_touches_the_real_output() {
    use super::tools::{MASTER, backdate, pandora_instance, read, sim_files, tools_core};
    let _g = lock(&PROCESS_TESTS);
    let pre = scratch("tryon-pandora-report");
    let report = pre.join("pandora.txt");
    let f = pandora_instance("tryon-pandora", &format!("--out {} --pandora-sim {}", q(&report), sim_files()));
    // A disabled animation mod with a new Nemesis patch.
    write(&f.mods.join(r"Anim Try\Nemesis_Engine\mod\trynew\info.ini"), "name=Try New\r\n");
    write(&f.mods.join(r"Anim Try\Nemesis_Engine\mod\trynew\0_master\#0001.txt"), "patch");
    let ml = read(&f.profile.join("modlist.txt"));
    write(&f.profile.join("modlist.txt"), format!("{ml}-Anim Try\r\n"));
    // The game: the probe as SkyrimSE.exe; «Play» reads Pandora's master file through the VFS.
    fs::copy(probe_exe(), f.game.join("SkyrimSE.exe")).unwrap();
    let play_out = f.out.join("play.txt");
    let ini = f.inst.join("ModOrganizer.ini");
    let text = read(&ini).replace("size=7\r\n", "size=8\r\n");
    let args = format!("--out {} --read {}", q(&play_out), q(&f.data.join(MASTER)));
    let play = format!(
        "8\\arguments={}\r\n8\\binary=./Stock Game/SkyrimSE.exe\r\n8\\hide=false\r\n8\\ownicon=false\r\n8\\steamAppID=\r\n8\\title=Play\r\n8\\toolbar=true\r\n8\\workingDirectory=\r\n",
        qs(&args)
    );
    write(&ini, format!("{text}{play}"));
    backdate(&f.base);
    let (core, log) = tools_core(&f);
    core.timeline_set_ok_min(Duration::ZERO);
    core.set_tool_output_mod("pandora", Some("Pandora_Output OSTIM")).unwrap();
    let out = f.mods.join("Pandora_Output OSTIM");
    let settings = f.mods.join(r"Pandora Behaviour Engine v4.4.0-beta\Settings.json");
    let (out_before, settings_before) = (tree(&out), fs::read(&settings).unwrap());
    let regen = f.inst.join(r"dxmod\regen");
    let regen_before = if regen.is_dir() { tree(&regen) } else { BTreeMap::new() };
    let tools_json = fs::read(f.inst.join(r"dxmod\tools.json")).ok();
    let src = TryOnSource::Mod { mod_id: core.list_mods().unwrap().iter().find(|m| m.name == "Anim Try").unwrap().id };
    let plan = core.plan_try_on(&src).unwrap();
    let g = plan.generators.iter().find(|g| g.tool == GenTool::Pandora).unwrap_or_else(|| panic!("{:?}", plan.generators));
    assert_eq!(g.need, GenNeed::Needed);
    assert!(g.text.contains("«Try New»"), "{}", g.text);
    assert_eq!(g.build.as_ref().unwrap().blocked, None, "{:?}", g.build);
    let st = core
        .start_try_on(&TryOnOptions { source: src, save: None, requirements: Vec::new(), instead: Vec::new(), pandora: false })
        .unwrap();
    let work = f.inst.join(r"dxmod\tryon").join(st.id.clone().unwrap());
    // A crash while the build runs: Pandora's Settings.json points at the try-on folder, the
    // journal says so, and the next open puts the file back.
    *lock(&core.tryon.cut_at) = Some("pandora-settings");
    assert_eq!(core.build_try_on_pandora().unwrap_err().0, crate::tryon::CUT);
    *lock(&core.tryon.cut_at) = None;
    assert_ne!(fs::read(&settings).unwrap(), settings_before, "the build pointed Pandora at the try-on folder");
    let journal = || -> Value { serde_json::from_slice(&fs::read(f.inst.join(r"dxmod\tryon\tryon.json")).unwrap()).unwrap() };
    assert!(journal()["pandoraSettings"]["written"].is_u64(), "{}", journal());
    assert!(journal()["pandoraBuilding"]["pid"].is_u64(), "{}", journal());
    core.tryon_recover_instance();
    assert_eq!(fs::read(&settings).unwrap(), settings_before, "put back from the journal");
    assert!(journal()["pandoraSettings"].is_null(), "{}", journal());
    assert!(journal()["pandoraBuilding"].is_null(), "the mark a crash left is dropped: {}", journal());
    let st = core.build_try_on_pandora().unwrap();
    assert!(journal()["pandoraSettings"].is_null(), "{}", journal());
    assert!(journal()["pandoraBuilding"].is_null(), "{}", journal());
    assert!(st.generators.iter().any(|g| g.tool == GenTool::Pandora && g.built), "{:?} {}", st.generators, st.message);
    assert_eq!(read(&work.join("pandora").join(MASTER)), format!("pandora-sim {MASTER}"));
    let active = read(&work.join(r"pandora\Pandora_Engine\ActiveMods.json"));
    assert!(active.contains("\"trynew\"") && active.contains("\"tkds\""), "{active}");
    assert_eq!(fs::read(&settings).unwrap(), settings_before, "Pandora's own setting is put back");
    assert_eq!(tree(&out), out_before, "the real output is untouched");
    let regen_after = if regen.is_dir() { tree(&regen) } else { BTreeMap::new() };
    assert_eq!(regen_after, regen_before, "no regen record of the try-on build");
    assert_eq!(fs::read(f.inst.join(r"dxmod\tools.json")).ok(), tools_json, "no lastRun of the real profile");
    // The try-on game sees the try-on output in place of the real one.
    core.try_on_launch().unwrap();
    wait_exited(&log, 2);
    assert_eq!(super::probe_value(&play_out, "READ", &f.data.join(MASTER).display().to_string()).as_deref(), Some(format!("pandora-sim {MASTER}").as_str()));
    assert!(core.get_try_on().unwrap().runs.len() == 1);
    core.discard_try_on().unwrap();
    assert_eq!(tree(&out), out_before);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

/// Review 18.11 findings 1 and 2: the try-on Pandora build writes its result only into a journal
/// it holds and that is still its try-on, ready or deciding; Pandora's `Settings.json` goes back
/// by the build's own record either way; nothing fallible runs between the write of
/// `Settings.json` and the run; while the build runs (its mark in the journal), another window
/// refuses keep, discard and a second build.
#[test]
fn the_try_on_pandora_build_records_its_result_only_in_a_journal_it_holds() {
    use super::tools::{backdate, pandora_instance, read, sim_files, tools_core};
    let _g = lock(&PROCESS_TESTS);
    let pre = scratch("tryon-pandora-lock-report");
    let report = pre.join("pandora.txt");
    let f = pandora_instance("tryon-pandora-lock", &format!("--sleep 4000 --out {} --pandora-sim {}", q(&report), sim_files()));
    write(&f.mods.join(r"Anim Try\Nemesis_Engine\mod\trynew\info.ini"), "name=Try New\r\n");
    let ml = read(&f.profile.join("modlist.txt"));
    write(&f.profile.join("modlist.txt"), format!("{ml}-Anim Try\r\n"));
    backdate(&f.base);
    let (a, _la) = tools_core(&f);
    a.timeline_set_ok_min(Duration::ZERO);
    a.set_tool_output_mod("pandora", Some("Pandora_Output OSTIM")).unwrap();
    let settings = f.mods.join(r"Pandora Behaviour Engine v4.4.0-beta\Settings.json");
    let settings_before = fs::read(&settings).unwrap();
    let file = f.inst.join(r"dxmod\tryon\tryon.json");
    let journal = || -> Value { serde_json::from_slice(&fs::read(&file).unwrap()).unwrap() };
    let src = TryOnSource::Mod { mod_id: a.list_mods().unwrap().iter().find(|m| m.name == "Anim Try").unwrap().id };
    a.start_try_on(&TryOnOptions { source: src, save: None, requirements: Vec::new(), instead: Vec::new(), pandora: false })
        .unwrap();
    // Finding 2: the try-on session fails (its profile is away): Settings.json is never written.
    let tp = f.inst.join("profiles").join(TRY_ON_PROFILE);
    let away = f.inst.join("profiles").join("away");
    fs::rename(&tp, &away).unwrap();
    let e = a.build_try_on_pandora().unwrap_err();
    fs::rename(&away, &tp).unwrap();
    assert!(e.0.contains(TRY_ON_PROFILE), "the session failed: {e}");
    assert_eq!(fs::read(&settings).unwrap(), settings_before, "Pandora's setting never pointed at the try-on");
    assert!(journal()["pandoraSettings"].is_null() && journal()["pandoraBuilding"].is_null(), "{}", journal());
    // Finding 1: the journal held by another DXMod at the end: nothing written into it, the
    // setting put back.
    *lock(&a.tryon.fail_at) = Some("pandora-end-lock");
    let e = a.build_try_on_pandora().unwrap_err();
    *lock(&a.tryon.fail_at) = None;
    assert!(e.0.contains("её журнал занят другой копией DXMod"), "{e}");
    assert_eq!(fs::read(&settings).unwrap(), settings_before, "put back by the build's own record");
    assert!(journal()["pandora"].is_null(), "no result written: {}", journal());
    // Another window B while A's build runs: refused by the journal's mark; then the try-on is
    // gone before the build ends: A writes nothing and never brings the journal back.
    let (b, _lb) = tools_core(&f);
    let dxmod = f.inst.join("dxmod");
    let builder = {
        let a = a.clone();
        std::thread::spawn(move || a.build_try_on_pandora())
    };
    let t0 = std::time::Instant::now();
    while fs::read(&settings).unwrap_or_default() == settings_before || crate::tryon::file_lock(&dxmod).is_err() {
        assert!(t0.elapsed() < Duration::from_secs(60), "the build did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    let building = crate::tryon::pandora::PANDORA_BUILDING;
    assert_eq!(b.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, building);
    assert_eq!(b.discard_try_on().unwrap_err().0, building);
    assert_eq!(b.build_try_on_pandora().unwrap_err().0, building);
    assert!(journal()["phase"] == "ready", "{}", journal());
    fs::remove_file(&file).unwrap();
    let e = builder.join().unwrap().unwrap_err();
    assert!(e.0.contains("за это время её оставили, выбросили или изменили"), "{e}");
    assert!(!file.exists(), "the journal is not brought back");
    assert_eq!(fs::read(&settings).unwrap(), settings_before, "put back");
    close(b);
    close(a);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

/// Read-only on the owner's build (`--ignored`): `planTryOn` for the note's candidates (§15) and
/// its time; nothing is written (profile and saves metadata unchanged).
#[test]
#[ignore]
fn real_build_try_on_plans() {
    use std::os::windows::fs::MetadataExt as _;
    const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
    let meta = |p: &Path| -> Vec<(String, u64, u64)> {
        let mut v: Vec<(String, u64, u64)> = fs::read_dir(p)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| {
                let m = e.metadata().unwrap();
                (e.file_name().to_string_lossy().into_owned(), m.len(), m.last_write_time())
            })
            .collect();
        v.sort();
        v
    };
    let base = scratch("real-tryon");
    let (sink, _log) = crate::events::recorder();
    let core = Core::new(
        CoreOptions {
            paths: RuntimePaths { data_dir: base.join("dxmod-data"), usvfs_dir: PathBuf::new(), helper_exe: PathBuf::new() },
            user_dirs: None,
        },
        sink,
    );
    core.mark_ready();
    let summary = core.open_instance(INSTANCE).unwrap();
    let profile_dir = Path::new(INSTANCE).join("profiles").join(&summary.active_profile);
    let before = meta(&profile_dir);
    let saves_before = meta(&profile_dir.join("saves"));
    let ow_before = crate::tryon::overwrite::size_of(&Path::new(INSTANCE).join("overwrite"));
    assert!(core.wait_background(Duration::from_secs(120)));
    let mods = core.list_mods().unwrap();
    for name in [
        "БЕСКОНЕЧНАЯ СТАМИНА",
        "СПУТНИК ДАГОТ УР",
        "Vel'dun UI 21X9",
        "ENB - AMON REBORN",
        "ANIM - FlufyFox Animations for OStim Standalone",
    ] {
        let Some(m) = mods.iter().find(|m| m.name == name) else {
            println!("{name}: not in the list");
            continue;
        };
        let t = Instant::now();
        match core.plan_try_on(&TryOnSource::Mod { mod_id: m.id }) {
            Ok(p) => println!(
                "{name}: {:?}; slots {}/{} {}/{}; blocked {:?}; suggestions {:?}; generators {:?}; issues {}; needs {} B",
                t.elapsed(),
                p.slots.full,
                p.slots.full_max,
                p.slots.light,
                p.slots.light_max,
                p.blocked,
                p.suggestions.iter().map(|s| format!("{} ({}, {})", s.name, s.reason, s.checked)).collect::<Vec<_>>(),
                p.generators.iter().map(|g| g.tool).collect::<Vec<_>>(),
                p.issues.len(),
                p.needs_bytes
            ),
            Err(e) => println!("{name}: refused: {e}"),
        }
    }
    // Downloads: the archives the old rule called «not installed».
    let rows = core.list_downloads().unwrap();
    println!(
        "downloads: {} archives, {} installed, {} not installed",
        rows.len(),
        rows.iter().filter(|r| r.installed).count(),
        rows.iter().filter(|r| !r.installed).count()
    );
    if let Some(a) = rows.iter().find(|r| r.file.contains("Lifecast")) {
        let p = core.plan_try_on(&TryOnSource::Archive { archive: a.path.clone(), fomod_session: None });
        println!("{}: {:?}", a.file, p.map(|p| p.installed_as));
    }
    assert!(core.wait_background(Duration::from_secs(120)));
    drop(core);
    assert_eq!(meta(&profile_dir), before, "the real profile is unchanged");
    assert_eq!(meta(&profile_dir.join("saves")), saves_before, "the saves are unchanged");
    assert_eq!(crate::tryon::overwrite::size_of(&Path::new(INSTANCE).join("overwrite")), ow_before);
    assert!(!Path::new(INSTANCE).join(r"dxmod\tryon").exists(), "no try-on folder");
    let _ = fs::remove_dir_all(&base);
}

/// The «вместо» suggestions of the plan without a run: another ENB preset (`Root\d3d11.dll`), a
/// mod whose files the tried one overrides (≥ 80 % ticked) — and, when that mod is ABOVE the tried
/// one, only «совпадает» unticked (finding 11) —, another variant (a different tag) and a copy
/// with the same tag; the plan's Russian texts have no double spaces.
#[test]
fn instead_suggestions_for_enb_and_overridden_mods() {
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("tryon-suggest");
    write(&f.mods.join(r"ENB A\Root\d3d11.dll"), "enb a");
    write(&f.mods.join(r"ENB A\Root\enbseries.ini"), "[a]");
    write(&f.mods.join(r"ENB B\Root\d3d11.dll"), "enb b");
    write(&f.mods.join(r"Old Retex\textures\x1.dds"), "old");
    write(&f.mods.join(r"Old Retex\textures\x2.dds"), "old");
    write(&f.mods.join(r"New Retex\textures\x1.dds"), "new");
    write(&f.mods.join(r"New Retex\textures\x2.dds"), "new");
    write(&f.mods.join(r"New Retex\textures\x3.dds"), "new");
    write(&f.mods.join(r"Low Retex\textures\x1.dds"), "low");
    write(&f.mods.join(r"Low Retex\textures\x2.dds"), "low");
    write(&f.mods.join(r"Menu 21X9\interface\menu.swf"), "21x9");
    write(&f.mods.join(r"Menu (21X9)\interface\other.swf"), "copy");
    write(&f.mods.join(r"Menu 16X9\interface\third.swf"), "16x9");
    let ml = modlist(&f);
    let (head, rest) = ml.split_once("\r\n").unwrap();
    fs::write(
        f.profile.join("modlist.txt"),
        format!(
            "{head}\r\n-ENB B\r\n+ENB A\r\n-New Retex\r\n+Old Retex\r\n-Low Retex\r\n-Menu 21X9\r\n+Menu (21X9)\r\n+Menu 16X9\r\n{rest}"
        ),
    )
    .unwrap();
    let (core, _log) = open(&f);
    let plan = core.plan_try_on(&mod_source(&core, "ENB B")).unwrap();
    let s = plan.suggestions.iter().find(|s| s.name == "ENB A").unwrap_or_else(|| panic!("{:?}", plan.suggestions));
    assert_eq!((s.role, s.checked, s.reason.as_str()), (SuggestionRole::Instead, true, "тоже пресет ENB (Root\\d3d11.dll)"));
    let plan = core.plan_try_on(&mod_source(&core, "New Retex")).unwrap();
    let s = plan.suggestions.iter().find(|s| s.name == "Old Retex").unwrap_or_else(|| panic!("{:?}", plan.suggestions));
    assert_eq!((s.role, s.checked, s.reason.as_str()), (SuggestionRole::Instead, true, "перекрывает 100 % его файлов"));
    for t in plan.warnings.iter().chain(plan.items.iter().map(|i| &i.placement)) {
        assert!(!t.contains("  "), "a double space: «{t}»");
    }
    // Low Retex is below Old Retex: Old Retex's files win, nothing is overridden.
    let plan = core.plan_try_on(&mod_source(&core, "Low Retex")).unwrap();
    let s = plan.suggestions.iter().find(|s| s.name == "Old Retex").unwrap_or_else(|| panic!("{:?}", plan.suggestions));
    assert_eq!(
        (s.role, s.checked, s.reason.as_str()),
        (SuggestionRole::Instead, false, "совпадает 100 % файлов (его файлы важнее примеряемого)")
    );
    assert!(!plan.items.iter().any(|i| i.name == "Old Retex"), "an unticked suggestion is not in items");
    // Variants: a different tag, and the same tag (another copy or version).
    let plan = core.plan_try_on(&mod_source(&core, "Menu 21X9")).unwrap();
    let reason = |n: &str| plan.suggestions.iter().find(|s| s.name == n).map(|s| (s.checked, s.reason.clone()));
    assert_eq!(reason("Menu 16X9"), Some((true, "другой вариант того же мода (16X9)".to_string())), "{:?}", plan.suggestions);
    assert_eq!(
        reason("Menu (21X9)"),
        Some((true, "тот же мод с той же пометкой (21X9) — другая копия или версия".to_string())),
        "{:?}",
        plan.suggestions
    );
    drop(core);
    cleanup(&f);
}

/// The Russian texts of a state after a run, a keep plan and a discard: no double spaces.
#[test]
fn russian_texts_have_no_double_spaces() {
    let _g = lock(&PROCESS_TESTS);
    let (f, spec) = tryon_instance("tryon-texts");
    game_writes(&f, &spec, &[]);
    let (core, log) = tryon_open(&f);
    core.start_try_on(&opts(mod_source(&core, "Tried Mod"), Some(&f.profile.join(SAVE7)))).unwrap();
    let st = play(&core, &log, 1);
    let kp = core.plan_keep_try_on().unwrap();
    let r = core.discard_try_on().unwrap();
    let texts: Vec<&String> = std::iter::once(&st.message)
        .chain(&st.guard_notes)
        .chain(kp.changes.iter())
        .chain(kp.warnings.iter())
        .chain(std::iter::once(&r.message))
        .chain(st.generators.iter().map(|g| &g.text))
        .collect();
    for t in texts {
        assert!(!t.contains("  "), "a double space: «{t}»");
    }
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Stops the core like a closed window: background work done, then dropped.
fn close(core: Arc<Core>) {
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
}

/// Findings 1 and 6: the keep's points of no return are read from the disk too. An archive: a
/// cut after the intent but before the rename goes back to «решите» with nothing moved; a cut
/// right after the rename (the journal still says «not moved») is finished at the next open. An
/// installed mod: an ordinary failure before the list write goes back to «решите» WITHOUT a hold
/// and with the real profile untouched; a cut right after the list write (`lists` not saved yet)
/// is finished at the next open.
#[test]
fn keep_points_of_no_return_are_read_from_the_disk() {
    let _g = lock(&PROCESS_TESTS);
    let (f, spec) = tryon_instance("tryon-keep-points");
    game_writes(&f, &spec, &[]);
    let zip = fresh_zip(&f);
    let arch = || TryOnSource::Archive { archive: zip.display().to_string(), fomod_session: None };
    let before = Untouched::of(&f);
    // An archive, cut after the intent and before the rename.
    let (core, _log) = tryon_open(&f);
    let st = core.start_try_on(&opts(arch(), None)).unwrap();
    let name = st.items[0].name.clone();
    let work = work_of(&st, &f);
    *lock(&core.tryon.cut_at) = Some("keep-moving");
    assert_eq!(core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, crate::tryon::CUT);
    close(core);
    let (core, _log) = tryon_restart(&f);
    let st = core.get_try_on().unwrap();
    assert_eq!(st.phase, TryOnPhase::Deciding, "{:?}", st.recovery);
    assert_eq!(st.recovery.as_deref(), Some("Оставление прервалось до изменений — решите снова."));
    assert!(work.join("mods").join(&name).join("Cut.esp").is_file() && !f.mods.join(&name).exists());
    assert!(core.tryon_writes_allowed().is_ok());
    before.check(&f, "a cut before the rename");
    // The same keep, cut right after the rename: the folders say it moved.
    *lock(&core.tryon.cut_at) = Some("keep-renamed");
    assert_eq!(core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, crate::tryon::CUT);
    let j: Value = serde_json::from_slice(&fs::read(f.inst.join(r"dxmod\tryon\tryon.json")).unwrap()).unwrap();
    assert_eq!((j["keep"]["moving"].as_bool(), j["keep"]["moved"].as_bool()), (Some(true), Some(false)), "{j}");
    assert!(f.mods.join(&name).join("Cut.esp").is_file() && !work.join("mods").join(&name).exists());
    close(core);
    // As if two placements had ended DXMod already (a panic aborts the release build): this one
    // places the mod without the sort engines.
    let file = f.inst.join(r"dxmod\tryon\tryon.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    v["keepAttempts"] = Value::from(2);
    fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    let (core, _log) = tryon_restart(&f);
    let st = core.get_try_on().unwrap();
    assert!(!st.active, "finished forward: {:?} {}", st.recovery, st.message);
    assert!(
        st.recovery.as_deref().is_some_and(|r| r.starts_with("Оставление прервалось: мод уже в папке модов")),
        "{:?}",
        st.recovery
    );
    assert!(st.recovery.as_deref().is_some_and(|r| r.contains("без автосортировки")), "{:?}", st.recovery);
    assert!(modlist(&f).contains(&format!("+{name}\r\n")));
    assert!(fs::read_to_string(f.profile.join("plugins.txt")).unwrap().contains("*Cut.esp"));
    assert!(!work.exists(), "the copies are gone");
    assert_eq!(history(&core)[0].decision, Decision::Kept);
    assert!(core.tryon_writes_allowed().is_ok());
    // Back to the start: the kept mod goes away.
    core.set_mods_enabled(&[id_of(&core, &name)], false).unwrap();
    close(core);
    let ml = modlist(&f).replace(&format!("-{name}\r\n"), "");
    fs::write(f.profile.join("modlist.txt"), ml).unwrap();
    fs::remove_dir_all(f.mods.join(&name)).unwrap();
    // An installed mod: an ordinary failure before the list write (MO2 started, a file held…).
    let (core, _log) = tryon_open(&f);
    core.start_try_on(&opts(mod_source(&core, "Tried Mod"), None)).unwrap();
    let lists = |f: &Fake| -> Vec<Vec<u8>> {
        ["modlist.txt", "plugins.txt", "loadorder.txt"].iter().map(|n| fs::read(f.profile.join(n)).unwrap_or_default()).collect()
    };
    let lists_before = lists(&f);
    *lock(&core.tryon.fail_at) = Some("keep-lists");
    assert_eq!(core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, crate::tryon::FAULT);
    *lock(&core.tryon.fail_at) = None;
    assert!(core.tryon_writes_allowed().is_ok(), "no hold: the real profile was not touched");
    let st = core.get_try_on().unwrap();
    assert_eq!(st.phase, TryOnPhase::Deciding);
    assert_eq!(lists(&f), lists_before);
    // A cut right after the list write.
    *lock(&core.tryon.cut_at) = Some("keep-lists-written");
    assert_eq!(core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, crate::tryon::CUT);
    assert!(modlist(&f).contains("+Tried Mod\r\n"));
    close(core);
    let (core, _log) = tryon_restart(&f);
    let st = core.get_try_on().unwrap();
    assert!(!st.active, "finished forward: {:?} {}", st.recovery, st.message);
    assert!(
        st.recovery.as_deref().is_some_and(|r| r.starts_with("Оставление прервалось: списки профиля уже записаны")),
        "{:?}",
        st.recovery
    );
    assert!(modlist(&f).contains("+Tried Mod\r\n") && fs::read_to_string(f.profile.join("plugins.txt")).unwrap().contains("*Tried.esp"));
    assert_eq!(history(&core)[0].decision, Decision::Kept);
    let ev = core.timeline_all_events().into_iter().rfind(|e| e.profile == "Default").unwrap();
    assert_eq!(ev.title, "Оставлен после примерки: «Tried Mod»");
    close(core);
    cleanup(&f);
}

/// Review 18.11 finding 3: an installed mod whose keep placement ends DXMod (a panic in the sort
/// engines aborts the release build; here a cut right before the placement) goes back to «решите»
/// at the next open with the attempt still counted on the journal's root; after two such
/// attempts the third «Оставить» places it without the sort engines.
#[test]
fn a_keep_whose_placement_kept_ending_dxmod_is_placed_without_the_sort_engines() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _spec) = tryon_instance("tryon-keep-attempts");
    let file = f.inst.join(r"dxmod\tryon\tryon.json");
    let journal = || -> Value { serde_json::from_slice(&fs::read(&file).unwrap()).unwrap() };
    let (mut core, _log) = tryon_open(&f);
    core.start_try_on(&opts(mod_source(&core, "Tried Mod"), None)).unwrap();
    for n in 1..=2u64 {
        *lock(&core.tryon.cut_at) = Some("keep-placing");
        assert_eq!(core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, crate::tryon::CUT);
        assert_eq!(journal()["keepAttempts"].as_u64(), Some(n), "counted before the placement: {}", journal());
        close(core);
        core = tryon_restart(&f).0;
        let st = core.get_try_on().unwrap();
        assert_eq!(st.phase, TryOnPhase::Deciding, "{:?}", st.recovery);
        assert_eq!(st.recovery.as_deref(), Some("Оставление прервалось до изменений — решите снова."));
        assert_eq!(journal()["keepAttempts"].as_u64(), Some(n), "kept on the way back to «решите»: {}", journal());
        assert!(modlist(&f).contains("-Tried Mod\r\n"));
    }
    let r = core.keep_try_on(&TryOnKeepOptions::default()).unwrap();
    assert!(r.message.contains("без автосортировки (оставление уже прерывалось)"), "{}", r.message);
    assert!(modlist(&f).contains("+Tried Mod\r\n") && fs::read_to_string(f.profile.join("plugins.txt")).unwrap().contains("*Tried.esp"));
    assert_eq!(history(&core)[0].decision, Decision::Kept);
    close(core);
    cleanup(&f);
}

/// Finding 2: the keep's folder name follows the installer's rules and never leaves `mods\`:
/// a refused name changes nothing; a trailing dot or space is trimmed.
#[test]
fn keep_names_are_checked_like_an_install() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _spec) = tryon_instance("tryon-keep-name");
    let zip = fresh_zip(&f);
    let (core, _log) = tryon_open(&f);
    core.start_try_on(&opts(TryOnSource::Archive { archive: zip.display().to_string(), fomod_session: None }, None)).unwrap();
    let real = tree(&f.profile);
    let mods_before: Vec<String> = fs::read_dir(&f.mods).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    for bad in [r"AE\SE", r"..\Escape", r"C:\Escape", "CON", "COM1", "Name_separator", ".dxmod-tryon"] {
        let e = core.keep_try_on(&TryOnKeepOptions { name: Some(bad.into()), ..TryOnKeepOptions::default() }).unwrap_err();
        assert!(e.0.starts_with(&format!("Имя папки «{}» не подходит", bad.trim())), "{bad}: {e}");
        assert_eq!(core.get_try_on().unwrap().phase, TryOnPhase::Ready, "{bad}");
    }
    assert_eq!(tree(&f.profile), real, "a refused name changes nothing");
    let mods_now: Vec<String> = fs::read_dir(&f.mods).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(mods_now, mods_before);
    assert!(!f.inst.join("Escape").exists() && !f.mods.join("AE").exists());
    let r = core.keep_try_on(&TryOnKeepOptions { name: Some("Cut Name. ".into()), ..TryOnKeepOptions::default() }).unwrap();
    assert!(r.ok, "{}", r.message);
    assert!(f.mods.join(r"Cut Name\Cut.esp").is_file(), "trimmed like an install");
    assert!(modlist(&f).contains("+Cut Name\r\n"));
    close(core);
    cleanup(&f);
}

/// Finding 3: the plan ticks a disabled mod that provides a missing master and shows it in
/// `items`; a master in a mod turned off «вместо» is a warning naming it (finding 9); a master no
/// mod has is the only set problem in `blocked`.
#[test]
fn masters_in_the_plan_providers_ticked_and_named() {
    // No game of another test may run meanwhile: the plan would say «закройте игру».
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("tryon-masters");
    let m = &f.mods;
    // Needs Lib → Lib.esm (Lib Mod, off) → Core.esm (Core Mod, off): the requirement checker
    // knows only the first; the second is found by the masters of the set.
    write(&m.join(r"Needs Lib\NeedsLib.esp"), tes4(false, false, &["Skyrim.esm", "Lib.esm"]));
    write(&m.join(r"Lib Mod\Lib.esm"), tes4(true, false, &["Skyrim.esm", "Core.esm"]));
    write(&m.join(r"Core Mod\Core.esm"), tes4(true, false, &["Skyrim.esm"]));
    // HUD 21X9 needs HudBase.esm, which only HUD 16X9 (on, the other variant) has.
    write(&m.join(r"HUD 21X9\Hud.esp"), tes4(false, true, &["Skyrim.esm", "HudBase.esm"]));
    write(&m.join(r"HUD 16X9\HudBase.esm"), tes4(true, false, &["Skyrim.esm"]));
    // Lost Mod needs a master nobody has.
    write(&m.join(r"Lost Mod\Lost.esp"), tes4(false, false, &["Skyrim.esm", "Nowhere.esm"]));
    let ml = modlist(&f);
    let (head, rest) = ml.split_once("\r\n").unwrap();
    fs::write(
        f.profile.join("modlist.txt"),
        format!("{head}\r\n-Needs Lib\r\n-Lib Mod\r\n-Core Mod\r\n-HUD 21X9\r\n+HUD 16X9\r\n-Lost Mod\r\n{rest}"),
    )
    .unwrap();
    let pt = fs::read_to_string(f.profile.join("plugins.txt")).unwrap();
    fs::write(f.profile.join("plugins.txt"), format!("{pt}*HudBase.esm\r\n")).unwrap();
    let (core, _log) = open(&f);
    let plan = core.plan_try_on(&mod_source(&core, "Needs Lib")).unwrap();
    assert_eq!(plan.blocked, None, "{plan:#?}");
    let core_mod = plan.suggestions.iter().find(|s| s.name == "Core Mod").unwrap_or_else(|| panic!("{:?}", plan.suggestions));
    assert_eq!((core_mod.role, core_mod.checked, core_mod.reason.as_str()), (SuggestionRole::Requirement, true, "нужен как мастер Core.esm"));
    let req: Vec<&str> = plan.items.iter().filter(|i| i.role == TryOnRole::Requirement).map(|i| i.name.as_str()).collect();
    assert!(req.contains(&"Lib Mod") && req.contains(&"Core Mod"), "the ticked provider is in items: {:?}", plan.items);
    assert!(!plan.warnings.iter().any(|w| w.contains("нет мастера")), "{:?}", plan.warnings);
    // The start with exactly these ticks works; without Core Mod it refuses, naming the tick.
    let e = core
        .start_try_on(&TryOnOptions {
            source: mod_source(&core, "Needs Lib"),
            save: None,
            requirements: vec![id_of(&core, "Lib Mod")],
            instead: Vec::new(),
            pandora: false,
        })
        .unwrap_err();
    assert!(e.0.contains("нет мастера «Core.esm»") && e.0.contains("Включите «Core Mod»"), "{e}");
    // «Вместо» holds the master.
    let plan = core.plan_try_on(&mod_source(&core, "HUD 21X9")).unwrap();
    assert!(plan.suggestions.iter().any(|s| s.name == "HUD 16X9" && s.role == SuggestionRole::Instead && s.checked), "{:?}", plan.suggestions);
    assert_eq!(plan.blocked, None, "{plan:#?}");
    assert!(
        plan.warnings.iter().any(|w| w == "Мастер «HudBase.esm» есть в «HUD 16X9», который выключен на время примерки, — снимите галочку."),
        "{:?}",
        plan.warnings
    );
    // Nobody has it: the only set problem that blocks.
    let plan = core.plan_try_on(&mod_source(&core, "Lost Mod")).unwrap();
    assert_eq!(
        plan.blocked.as_deref(),
        Some("Для «Lost.esp» нет мастера «Nowhere.esm» — игра вылетит при загрузке. Такого мастера нет ни в одном моде сборки.")
    );
    close(core);
    cleanup(&f);
}

/// Finding 4: two DXMod windows (two cores) on one build. Each step takes the try-on lock and
/// reads the journal from disk, so a window never acts on what it cached before the other one
/// changed it.
#[test]
fn two_windows_on_one_build_never_act_on_a_stale_journal() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _spec) = tryon_instance("tryon-two-windows");
    let (a, _la) = tryon_open(&f);
    let (b, _lb) = tryon_open(&f);
    let dxmod = f.inst.join("dxmod");
    // B has looked: nothing is tried on.
    assert!(!b.get_try_on().unwrap().active);
    a.start_try_on(&opts(mod_source(&a, "Tried Mod"), None)).unwrap();
    // B refuses a second try-on although its cache said «none».
    let e = b.start_try_on(&opts(mod_source(&b, "UI 21X9"), None)).unwrap_err();
    assert!(e.0.starts_with("Примерка уже идёт: «Tried Mod»"), "{e}");
    // While A holds the lock, B neither discards nor launches.
    {
        let _held = crate::tryon::file_lock(&dxmod).unwrap();
        assert_eq!(b.discard_try_on().unwrap_err().0, crate::tryon::BUSY_ELSEWHERE);
        assert_eq!(b.try_on_launch().unwrap_err().0, crate::tryon::BUSY_ELSEWHERE);
        assert_eq!(b.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, crate::tryon::BUSY_ELSEWHERE);
        // ИГРАТЬ settles the try-on first: under the same lock.
        assert_eq!(b.launch("Play").unwrap_err().0, crate::tryon::BUSY_ELSEWHERE);
    }
    // B discards it…
    assert!(b.discard_try_on().unwrap().ok);
    // …and A, whose cache still says «ready», does not keep a try-on that is gone.
    assert_eq!(a.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, "Примерка не идёт.");
    assert!(!modlist(&f).contains("+Tried Mod"));
    assert!(!a.get_try_on().unwrap().active);
    // A can start again.
    a.start_try_on(&opts(mod_source(&a, "Tried Mod"), None)).unwrap();
    assert!(a.discard_try_on().unwrap().ok);
    close(b);
    close(a);
    cleanup(&f);
}

/// Finding 5: «Выбросить» deletes nothing while a file of the runs cannot be archived; it says so,
/// a click again does no harm, and the next open finishes it.
#[test]
fn discard_keeps_everything_while_a_file_cannot_be_archived() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _spec) = tryon_instance("tryon-discard-fail");
    let (core, _log) = tryon_open(&f);
    let st = core.start_try_on(&opts(mod_source(&core, "Tried Mod"), None)).unwrap();
    let work = work_of(&st, &f);
    // What a run left: a new MCM file, a changed Overwrite file, a run version of a restored file.
    write(&work.join(r"overwrite\MCM\Settings\Tried.ini"), "[Tried]");
    std::thread::sleep(Duration::from_millis(20));
    write(&work.join(r"overwrite\SKSE\Plugins\Shared.json"), "changed in the copy");
    write(&work.join(r"changed\2026-11-18_10-00-00-run-1\Base Mod\Base.json"), "the game's version");
    *lock(&core.tryon.fail_at) = Some("archive-file");
    let e = core.discard_try_on().unwrap_err();
    assert!(e.0.starts_with("Выбрасывание «Tried Mod» не закончено: 2 файла не удалось перенести"), "{e}");
    assert!(e.0.contains("Ничего не удалено"), "{e}");
    assert!(work.join(r"overwrite\MCM\Settings\Tried.ini").is_file() && work.join(r"overwrite\SKSE\Plugins\Shared.json").is_file());
    let st = core.get_try_on().unwrap();
    assert_eq!(st.phase, TryOnPhase::Discarding);
    assert!(st.message.contains("не закончено"), "{}", st.message);
    // Another click while the file is still held: the same, still nothing deleted.
    let e = core.discard_try_on().unwrap_err();
    assert!(e.0.contains("Ничего не удалено") && work.join(r"overwrite\MCM\Settings\Tried.ini").is_file(), "{e}");
    close(core);
    // The next open finishes it.
    let (core, _log) = tryon_restart(&f);
    let st = core.get_try_on().unwrap();
    assert!(!st.active, "{:?} {}", st.recovery, st.message);
    assert!(st.recovery.as_deref().is_some_and(|r| r.starts_with("Выбрасывание примерки прервалось и доведено до конца.")), "{:?}", st.recovery);
    assert_eq!(st.message, "Сейчас ничего не примеряется.", "a recovery is said in `recovery` only");
    let h = history(&core);
    assert_eq!(h[0].decision, Decision::Discarded);
    let archived = PathBuf::from(h[0].archived.clone().unwrap());
    assert_eq!(fs::read_to_string(archived.join(r"overwrite-new\MCM\Settings\Tried.ini")).unwrap(), "[Tried]");
    assert_eq!(fs::read_to_string(archived.join(r"overwrite-new\SKSE\Plugins\Shared.json")).unwrap(), "changed in the copy");
    assert_eq!(fs::read_to_string(archived.join(r"changed\2026-11-18_10-00-00-run-1\Base Mod\Base.json")).unwrap(), "the game's version");
    assert!(!work.exists());
    assert!(st.recovery.as_deref().is_some_and(|r| r.contains("Файлы, которые создала или изменила игра")), "{:?}", st.recovery);
    close(core);
    cleanup(&f);
}

/// Findings 7 and 13: «Оставить» archives the runs' new / changed Overwrite files it did not
/// carry over and the run versions of restored files (never deletes them with the work folder);
/// a carry-over that fails is not counted and is said.
#[test]
fn keep_archives_what_it_does_not_carry_and_counts_only_real_copies() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _spec) = tryon_instance("tryon-keep-archive");
    for fail in [false, true] {
        let (core, _log) = tryon_open(&f);
        let st = core.start_try_on(&opts(mod_source(&core, "Tried Mod"), None)).unwrap();
        let work = work_of(&st, &f);
        write(&work.join(r"overwrite\MCM\Settings\Tried.ini"), "[Tried]");
        write(&work.join(r"overwrite\SKSE\Plugins\Other.json"), "other");
        std::thread::sleep(Duration::from_millis(20));
        write(&work.join(r"overwrite\SKSE\Plugins\Shared.json"), "changed in the copy");
        write(&work.join(r"changed\run-1\Base Mod\Base.json"), "the game's version");
        if fail {
            *lock(&core.tryon.fail_at) = Some("keep-carry");
        }
        let r = core.keep_try_on(&TryOnKeepOptions { carry_files: vec![r"MCM\Settings\Tried.ini".into()], ..TryOnKeepOptions::default() }).unwrap();
        *lock(&core.tryon.fail_at) = None;
        let archived = PathBuf::from(r.archived.clone().unwrap());
        let kept = files_below(&archived.join("overwrite-new"));
        assert!(kept.contains(&r"SKSE\Plugins\Other.json".to_string()) && kept.contains(&r"SKSE\Plugins\Shared.json".to_string()), "{kept:?}");
        assert_eq!(fs::read_to_string(archived.join(r"changed\run-1\Base Mod\Base.json")).unwrap(), "the game's version");
        assert!(!work.exists());
        if fail {
            assert!(!r.message.contains("Перенесено файлов настроек"), "{}", r.message);
            assert!(r.message.contains("Не перенесены файлы настроек: Tried.ini"), "{}", r.message);
            assert!(kept.contains(&r"MCM\Settings\Tried.ini".to_string()), "a file not carried is archived: {kept:?}");
            let ev = core.timeline_all_events().into_iter().rfind(|e| e.profile == "Default").unwrap();
            assert!(!ev.detail.as_deref().unwrap_or_default().contains("файлов настроек"), "{:?}", ev.detail);
        } else {
            assert!(r.message.contains("Перенесено файлов настроек: 1"), "{}", r.message);
            assert!(!kept.contains(&r"MCM\Settings\Tried.ini".to_string()), "carried, not archived: {kept:?}");
            assert_eq!(fs::read_to_string(f.inst.join(r"overwrite\MCM\Settings\Tried.ini")).unwrap(), "[Tried]");
            // Back to the start for the second round.
            fs::remove_file(f.inst.join(r"overwrite\MCM\Settings\Tried.ini")).unwrap();
            core.set_mods_enabled(&[id_of(&core, "Tried Mod")], false).unwrap();
        }
        close(core);
    }
    cleanup(&f);
}

/// Self-review: the plugin locks (`lockedorder.txt`) of the real profile hold in the try-on
/// profile and after «Оставить».
#[test]
fn plugin_locks_hold_in_the_try_on_and_after_the_keep() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _spec) = tryon_instance("tryon-locks");
    // Patch.esp is locked at the active index 3 (after Broken.esp).
    write(&f.profile.join("lockedorder.txt"), "# This file was automatically generated by Mod Organizer.\r\nPatch.esp|3\r\n");
    let index_of = |dir: &Path, name: &str| -> Option<usize> {
        let pt = fs::read_to_string(dir.join("plugins.txt")).unwrap();
        let on: Vec<String> = pt.lines().filter_map(|l| l.strip_prefix('*')).map(|l| l.to_lowercase()).collect();
        let lo = fs::read_to_string(dir.join("loadorder.txt")).unwrap();
        lo.lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .filter(|l| l.eq_ignore_ascii_case("Skyrim.esm") || on.contains(&l.to_lowercase()))
            .position(|l| l.eq_ignore_ascii_case(name))
    };
    let (core, _log) = tryon_open(&f);
    core.start_try_on(&opts(mod_source(&core, "Tried Mod"), None)).unwrap();
    let tp = f.inst.join("profiles").join(TRY_ON_PROFILE);
    assert!(fs::read_to_string(tp.join("lockedorder.txt")).unwrap().contains("Patch.esp|3"));
    assert_eq!(index_of(&tp, "Patch.esp"), Some(3), "{}", fs::read_to_string(tp.join("loadorder.txt")).unwrap());
    assert!(index_of(&tp, "Tried.esp").is_some());
    let r = core.keep_try_on(&TryOnKeepOptions::default()).unwrap();
    assert!(r.ok, "{}", r.message);
    assert!(fs::read_to_string(f.profile.join("lockedorder.txt")).unwrap().contains("Patch.esp|3"));
    assert_eq!(index_of(&f.profile, "Patch.esp"), Some(3), "{}", fs::read_to_string(f.profile.join("loadorder.txt")).unwrap());
    assert!(index_of(&f.profile, "Tried.esp").is_some());
    close(core);
    cleanup(&f);
}

/// Self-review: a try-on run's isolated Root deploy that a crash left in the game folder is
/// cleared BEFORE an interrupted «Выбросить» is finished at the next open: the run's change of a
/// Root file reaches the archive, and the deleted work folder is never re-created by the sync.
#[test]
fn a_crashed_runs_root_files_reach_the_archive_before_the_copy_is_deleted() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _spec) = tryon_instance("tryon-root-order");
    let game_before = tree(&f.game);
    let (core, _log) = tryon_open(&f);
    let st = core.start_try_on(&opts(mod_source(&core, "Tried Mod"), None)).unwrap();
    let work = work_of(&st, &f);
    // «Выбросить» interrupted after the profile step.
    *lock(&core.tryon.cut_at) = Some("discard-profile");
    assert_eq!(core.discard_try_on().unwrap_err().0, crate::tryon::CUT);
    // The isolated Root deploy of a run that a crash left, with a Root file the game changed.
    let (inst, roots) = core.with_session(|s| Ok((s.instance.clone(), crate::launch::enabled_root_dirs(s)))).unwrap();
    crate::launch::root_deployer_test(&inst, roots, work.join(r"overwrite\Root")).deploy().unwrap();
    assert!(f.game.join("skse64.ini").is_file());
    fs::write(f.game.join("skse64.ini"), "changed by the crashed run").unwrap();
    close(core);
    let (core, _log) = tryon_restart(&f);
    let st = core.get_try_on().unwrap();
    assert!(!st.active, "{:?}", st.recovery);
    let h = history(&core);
    let archived = PathBuf::from(h[0].archived.clone().unwrap());
    assert_eq!(fs::read_to_string(archived.join(r"overwrite-new\Root\skse64.ini")).unwrap(), "changed by the crashed run");
    assert!(!work.exists(), "the work folder is not re-created by a later Root sync");
    assert_eq!(tree(&f.game), game_before, "the game folder is put back");
    assert_eq!(fs::read_to_string(f.mods.join(r"SKSE64\Root\skse64.ini")).unwrap(), "[Display]", "the mod's file untouched");
    close(core);
    cleanup(&f);
}

// ------------------------------------------------------- «Безопасное обновление» part 4

/// «Patch Mod» (on, mid-list) as the installed mod an update replaces: `Patch.esp` and an active
/// `Patch Extra.esp`, a `meta.ini` with version 1.0 and the owner's notes. Returns the FOMOD
/// archive of version 2.0: `Core` (Patch.esp, `Patch Extra.esl` — the renamed plugin —, a texture
/// changed) and a choice «UNP» / «CBBE».
fn update_instance(name: &str) -> (Fake, PathBuf) {
    let (f, _) = tryon_instance(name);
    write(&f.mods.join(r"Patch Mod\Patch Extra.esp"), tes4(false, false, &["Skyrim.esm"]));
    write(&f.mods.join(r"Patch Mod\meta.ini"), "[General]\r\nmodid=9\r\nversion=1.0\r\nnotes=мои заметки\r\n");
    let pt = fs::read_to_string(f.profile.join("plugins.txt")).unwrap().replace("*Patch.esp\r\n", "*Patch.esp\r\n*Patch Extra.esp\r\n");
    fs::write(f.profile.join("plugins.txt"), pt).unwrap();
    let lo = fs::read_to_string(f.profile.join("loadorder.txt")).unwrap().replace("Patch.esp\r\n", "Patch.esp\r\nPatch Extra.esp\r\n");
    fs::write(f.profile.join("loadorder.txt"), lo).unwrap();
    let downloads = f.inst.join("downloads");
    fs::create_dir_all(&downloads).unwrap();
    let a = downloads.join("Patch Mod-80009-2-0-1700000000.zip");
    let config = FOMOD_CONFIG.replace("Body Pack", "Patch Mod");
    zip_to(
        &a,
        &[
            ("fomod/ModuleConfig.xml", config.into_bytes()),
            ("Core/Patch.esp", tes4(false, false, &["Skyrim.esm", "BaseMod.esm"])),
            ("Core/Patch Extra.esl", tes4(false, true, &["Skyrim.esm"])),
            ("Core/textures/a.txt", b"patch v2".to_vec()),
            ("CBBE/meshes/body.nif", b"cbbe".to_vec()),
            ("UNP/meshes/body.nif", b"unp".to_vec()),
        ],
    );
    (f, a)
}

/// The FOMOD wizard of `archive` finished with «UNP»: the session id.
fn fomod_unp(core: &Core, archive: &Path) -> String {
    let crate::install::FomodNext::Step { step } = core.fomod_start(&archive.display().to_string()).unwrap() else { panic!("a step") };
    let v = serde_json::to_value(&step).unwrap();
    let group = v["groups"][0]["id"].as_str().unwrap().to_string();
    let unp = v["groups"][0]["options"][1]["id"].as_str().unwrap().to_string();
    let sel = std::collections::HashMap::from([(group, vec![unp])]);
    assert!(matches!(core.fomod_next(&step.session, &sel).unwrap(), crate::install::FomodNext::Done { .. }));
    step.session
}

fn lines_of(p: &Path) -> Vec<String> {
    fs::read_to_string(p).unwrap().lines().filter(|l| !l.starts_with('#')).map(str::to_string).collect()
}

/// Part 4: an archive tried as the new version of an installed mod — in its place, its plugins in
/// the old places (a renamed one after the masters), the old version off in the try-on only — and
/// kept as the installer's «Заменить»: the old folder in `dxmod\replaced`, the same place and state,
/// the owner's `meta.ini` fields, the renamed plugin, the update batch, the FOMOD choices, one
/// timeline event «update».
#[test]
fn an_update_is_tried_in_the_installed_mods_place_and_kept_as_a_replace() {
    let _g = lock(&PROCESS_TESTS);
    let (f, archive) = update_instance("tryon-update");
    let (core, _log) = tryon_open(&f);
    let real_before = tree(&f.profile);
    let mods_before = tree(&f.mods);
    let modlist_before = lines_of(&f.profile.join("modlist.txt"));
    let sid = fomod_unp(&core, &archive);
    let patch_id = id_of(&core, "Patch Mod");
    let src = TryOnSource::Update { archive: archive.display().to_string(), fomod_session: Some(sid.clone()), mod_id: patch_id };
    let plan = core.plan_try_on(&src).unwrap();
    assert_eq!(plan.blocked, None, "{plan:#?}");
    assert_eq!(plan.title, "Обновление «Patch Mod»");
    assert_eq!(plan.installed_as, None);
    let u = plan.update.clone().expect("update");
    assert_eq!(
        (u.mod_id, u.name.as_str(), u.version_from.as_deref(), u.version_to.as_deref()),
        (patch_id, "Patch Mod", Some("1.0"), Some("2.0"))
    );
    let tried = &plan.items[0];
    assert_eq!((tried.role, tried.staged, tried.placement.as_str()), (TryOnRole::Tried, true, "На месте «Patch Mod»"));
    let old = plan.items.iter().find(|i| i.name == "Patch Mod").expect("the old version as a fixed item");
    assert_eq!((old.role, old.placement.as_str()), (TryOnRole::Instead, crate::tryon::flow::OLD_VERSION_PLACEMENT));
    assert!(plan.suggestions.iter().all(|s| s.name != "Patch Mod"), "{:?}", plan.suggestions);
    let v = serde_json::to_value(&plan).unwrap();
    assert_eq!(
        v["source"],
        serde_json::json!({"kind": "update", "archive": archive.display().to_string(), "fomodSession": sid, "modId": patch_id})
    );
    assert_eq!((v["update"]["versionTo"].as_str(), v["update"]["displayName"].as_str()), (Some("2.0"), Some("Patch Mod")));
    // The start: the new version right above the old one, which is off — in the try-on profile only.
    let st = core.start_try_on(&opts(src, None)).unwrap();
    assert_eq!(st.update.as_ref().map(|u| u.name.as_str()), Some("Patch Mod"));
    assert_eq!(st.title.as_deref(), Some("Обновление «Patch Mod»"));
    let staged = st.items[0].name.clone();
    let tp = f.inst.join("profiles").join(TRY_ON_PROFILE);
    let ml = lines_of(&tp.join("modlist.txt"));
    let at = ml.iter().position(|l| l == "-Patch Mod").expect("the old version off");
    assert_eq!(ml[at - 1], format!("+{staged}"), "{ml:?}");
    assert_eq!(
        lines_of(&tp.join("loadorder.txt")),
        ["Skyrim.esm", "BaseMod.esm", "Patch Extra.esl", "Patch.esp", "Broken.esp", "UI.esp"],
        "Patch.esp keeps its place; the renamed light plugin goes after the last master"
    );
    let tpl = lines_of(&tp.join("plugins.txt"));
    assert!(tpl.contains(&"*Patch.esp".to_string()) && tpl.contains(&"*Patch Extra.esl".to_string()), "{tpl:?}");
    assert_eq!(tree(&f.profile), real_before, "the real profile is untouched");
    assert_eq!(tree(&f.mods), mods_before, "the mod folders are untouched");
    let su = core.get_try_on().unwrap().update.unwrap();
    assert_eq!((su.mod_id, su.display_name.as_deref()), (patch_id, Some("Patch Mod")));
    // The keep plan: no name, the replace in Russian.
    let kp = core.plan_keep_try_on().unwrap();
    assert_eq!((kp.name.clone(), kp.blocked.clone(), kp.section.clone()), (None, None, None), "{kp:#?}");
    assert!(kp.changes[0].starts_with("«Patch Mod» будет заменён новой версией (1.0 → 2.0)"), "{:?}", kp.changes);
    assert!(kp.changes.iter().any(|c| c.contains("«Перед обновлениями»")), "{:?}", kp.changes);
    // The keep = the installer's replace.
    let r = core.keep_try_on(&TryOnKeepOptions::default()).unwrap();
    assert!(r.ok, "{}", r.message);
    assert!(r.message.starts_with("«Patch Mod» обновлён в «Default»"), "{}", r.message);
    let res = r.install.clone().expect("the install's result");
    assert_eq!(res.plugin_renames, [crate::install::PluginRename { from: "Patch Extra.esp".into(), to: "Patch Extra.esl".into() }]);
    let batch = res.update_batch.clone().expect("the update batch");
    assert_eq!(batch.mods, ["Patch Mod"]);
    assert_eq!(fs::read(f.mods.join(r"Patch Mod\textures\a.txt")).unwrap(), b"patch v2");
    assert_eq!(fs::read(f.mods.join(r"Patch Mod\meshes\body.nif")).unwrap(), b"unp");
    assert!(!f.mods.join(r"Patch Mod\Patch Extra.esp").exists());
    let replaced: Vec<PathBuf> = fs::read_dir(f.inst.join(r"dxmod\replaced"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("Patch Mod-"))
        .collect();
    assert_eq!(replaced.len(), 1, "{replaced:?}");
    assert_eq!(fs::read(replaced[0].join(r"textures\a.txt")).unwrap(), b"patch a");
    let meta = fs::read_to_string(f.mods.join(r"Patch Mod\meta.ini")).unwrap();
    assert!(meta.contains("notes=мои заметки"), "{meta}");
    assert_eq!(lines_of(&f.profile.join("modlist.txt")), modlist_before, "the same place and state");
    let pl = lines_of(&f.profile.join("plugins.txt"));
    assert!(pl.contains(&"*Patch Extra.esl".to_string()) && !pl.iter().any(|l| l.contains("Patch Extra.esp")), "{pl:?}");
    let rec = crate::recipes::fomod_choices::load(&f.inst.join("dxmod"));
    let rec = rec.get("Patch Mod").expect("the FOMOD choices recorded");
    assert_eq!(rec.steps[0].options, ["UNP"]);
    let ev = core.timeline_all_events().into_iter().rfind(|e| e.profile == "Default").unwrap();
    assert_eq!(
        (ev.kind, ev.title.as_str()),
        (crate::api::TimelineEventKind::Update, "Обновлён «Patch Mod» после примерки")
    );
    assert!(!work_of(&st, &f).exists());
    assert_eq!(core.get_update_batch().unwrap().map(|b| b.mods), Some(vec!["Patch Mod".to_string()]));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Part 4: the refusals of an update, the keep refused once the installed mod is renamed, and the
/// discard that leaves the real profile and the mod folder as they were.
#[test]
fn an_update_keep_is_refused_after_a_rename_and_the_discard_leaves_the_build() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _) = update_instance("tryon-update-rename");
    let zip = f.inst.join(r"downloads\Patch Mod-9-3-0.zip");
    zip_to(&zip, &[("Patch.esp", tes4(false, false, &["Skyrim.esm", "BaseMod.esm"])), ("textures/a.txt", b"patch v3".to_vec())]);
    let (core, _log) = tryon_open(&f);
    let a = zip.display().to_string();
    let refuse = |mod_id: u32| core.plan_try_on(&TryOnSource::Update { archive: a.clone(), fomod_session: None, mod_id }).unwrap_err().0;
    assert!(refuse(99_999).contains("Мод не найден"));
    assert!(refuse(id_of(&core, "Gameplay_separator")).contains("разделитель"));
    let src = TryOnSource::Update { archive: a.clone(), fomod_session: None, mod_id: id_of(&core, "Patch Mod") };
    let st = core.start_try_on(&opts(src, None)).unwrap();
    let before = Untouched::of(&f);
    // Renamed after the start (the session read again).
    fs::rename(f.mods.join("Patch Mod"), f.mods.join("Patch Mod Renamed")).unwrap();
    core.set_active_profile("Default").unwrap();
    let kp = core.plan_keep_try_on().unwrap();
    assert!(kp.blocked.as_deref().is_some_and(|b| b.contains("переименован в «Patch Mod Renamed»")), "{kp:#?}");
    let e = core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err();
    assert!(e.0.contains("переименован"), "{e}");
    assert_eq!(core.get_try_on().unwrap().phase, TryOnPhase::Ready);
    fs::rename(f.mods.join("Patch Mod Renamed"), f.mods.join("Patch Mod")).unwrap();
    core.set_active_profile("Default").unwrap();
    // The discard: the real profile and the mod folders as they were.
    let r = core.discard_try_on().unwrap();
    assert!(r.ok && r.install.is_none(), "{}", r.message);
    before.check(&f, "after the discard");
    assert!(!work_of(&st, &f).exists());
    drop(core);
    cleanup(&f);
}

/// Part 4: a power cut during the keep of an update — before the installer's replace: back to
/// «решите», the mod folder as it was; after it: finished at the next open (the new version in
/// place, the event «Обновлён», the try-on gone).
#[test]
fn power_cuts_in_an_update_keep() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _) = update_instance("tryon-update-cuts");
    let zip = f.inst.join(r"downloads\Patch Mod-80009-3-0-1700000000.zip");
    zip_to(&zip, &[("Patch.esp", tes4(false, false, &["Skyrim.esm", "BaseMod.esm"])), ("textures/a.txt", b"patch v3".to_vec())]);
    let (core, _log) = tryon_open(&f);
    let src = TryOnSource::Update { archive: zip.display().to_string(), fomod_session: None, mod_id: id_of(&core, "Patch Mod") };
    core.start_try_on(&opts(src, None)).unwrap();
    let mods_before = tree(&f.mods);
    *lock(&core.tryon.cut_at) = Some("keep-moving");
    assert_eq!(core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, crate::tryon::CUT);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let (core, _log) = tryon_restart(&f);
    let st = core.get_try_on().unwrap();
    assert_eq!(st.phase, TryOnPhase::Deciding);
    assert_eq!(st.recovery.as_deref(), Some("Оставление прервалось до изменений — решите снова."));
    assert_eq!(tree(&f.mods), mods_before, "before the replace nothing changed");
    // After the replace.
    *lock(&core.tryon.cut_at) = Some("keep-moved");
    assert_eq!(core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, crate::tryon::CUT);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let (core, _log) = tryon_restart(&f);
    let st = core.get_try_on().unwrap();
    assert!(!st.active, "{:?}", st.recovery);
    assert!(
        st.recovery.as_deref().is_some_and(|r| r.starts_with("Оставление обновления прервалось: новая версия «Patch Mod» уже на месте")),
        "{:?}",
        st.recovery
    );
    assert_eq!(fs::read(f.mods.join(r"Patch Mod\textures\a.txt")).unwrap(), b"patch v3");
    let ev = core.timeline_all_events().into_iter().rfind(|e| e.profile == "Default").unwrap();
    assert_eq!((ev.kind, ev.title.as_str()), (crate::api::TimelineEventKind::Update, "Обновлён «Patch Mod» после примерки"));
    assert_eq!(history(&core)[0].decision, Decision::Kept);
    assert!(work_folders(&f).is_empty(), "{:?}", work_folders(&f));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Part 4 (review): an update keep whose replace left no mod folder is an error, not a keep done —
/// the try-on stays «решите», the staged copy whole; the retry installs the new version into the
/// mod's place with its on / off state.
#[test]
fn an_update_keep_that_lost_the_folder_is_an_error_and_can_be_tried_again() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _) = update_instance("tryon-update-lost");
    let zip = f.inst.join(r"downloads\Patch Mod-80009-3-0-1700000000.zip");
    zip_to(&zip, &[("Patch.esp", tes4(false, false, &["Skyrim.esm", "BaseMod.esm"])), ("textures/a.txt", b"patch v3".to_vec())]);
    let (core, _log) = tryon_open(&f);
    let modlist_before = lines_of(&f.profile.join("modlist.txt"));
    let src = TryOnSource::Update { archive: zip.display().to_string(), fomod_session: None, mod_id: id_of(&core, "Patch Mod") };
    let st = core.start_try_on(&opts(src, None)).unwrap();
    // The installer «loses» the folder: it is gone when the install stops (cancelled here).
    let weak = Arc::downgrade(&core);
    let (from, away) = (f.mods.join("Patch Mod"), f.base.join("Patch Mod away"));
    lock(&core.install.hooks).extracted = Some(Arc::new(move || {
        if let Some(c) = weak.upgrade() {
            fs::rename(&from, &away).unwrap();
            c.cancel_install();
        }
    }));
    let e = core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err();
    lock(&core.install.hooks).extracted = None;
    assert!(e.0.starts_with("Папка мода пропала во время замены"), "{e}");
    assert!(e.0.ends_with("повторите «Оставить обновление»."), "{e}");
    let now = core.get_try_on().unwrap();
    assert_eq!(now.phase, TryOnPhase::Deciding, "not settled as kept");
    assert!(work_of(&st, &f).join("mods").join(&st.items[0].name).join("textures").join("a.txt").is_file(), "the staged copy is whole");
    let j: Value = serde_json::from_slice(&fs::read(f.inst.join(r"dxmod\tryon\tryon.json")).unwrap()).unwrap();
    assert_eq!(j["updateLost"], Value::Bool(true), "{j}");
    let kp = core.plan_keep_try_on().unwrap();
    assert_eq!(kp.blocked, None, "{kp:#?}");
    assert!(kp.warnings.iter().any(|w| w.contains("пропала при прошлой попытке")), "{:?}", kp.warnings);
    // The retry: the new version in the mod's place, still on.
    let r = core.keep_try_on(&TryOnKeepOptions::default()).unwrap();
    assert!(r.ok, "{}", r.message);
    assert_eq!(fs::read(f.mods.join(r"Patch Mod\textures\a.txt")).unwrap(), b"patch v3");
    assert_eq!(lines_of(&f.profile.join("modlist.txt")), modlist_before, "the same place and state");
    assert!(!core.get_try_on().unwrap().active);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Part 4 (review): a power cut during an update keep that leaves no mod folder is no replace
/// done: the next open returns to «решите» and says so, and the keep tried again installs it.
#[test]
fn a_power_cut_that_lost_the_folder_returns_to_deciding() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _) = update_instance("tryon-update-lost-cut");
    let zip = f.inst.join(r"downloads\Patch Mod-80009-3-0-1700000000.zip");
    zip_to(&zip, &[("Patch.esp", tes4(false, false, &["Skyrim.esm", "BaseMod.esm"])), ("textures/a.txt", b"patch v3".to_vec())]);
    let (core, _log) = tryon_open(&f);
    let src = TryOnSource::Update { archive: zip.display().to_string(), fomod_session: None, mod_id: id_of(&core, "Patch Mod") };
    core.start_try_on(&opts(src, None)).unwrap();
    *lock(&core.tryon.cut_at) = Some("keep-moving");
    assert_eq!(core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, crate::tryon::CUT);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    // The cut came between the old folder moving out and the new one moving in.
    fs::rename(f.mods.join("Patch Mod"), f.base.join("Patch Mod away")).unwrap();
    let (core, _log) = tryon_restart(&f);
    let st = core.get_try_on().unwrap();
    assert_eq!(st.phase, TryOnPhase::Deciding, "{:?}", st.recovery);
    assert!(
        st.recovery.as_deref().is_some_and(|r| r.starts_with("Оставление обновления прервалось во время замены: папки «Patch Mod» нет")),
        "{:?}",
        st.recovery
    );
    let r = core.keep_try_on(&TryOnKeepOptions::default()).unwrap();
    assert!(r.ok, "{}", r.message);
    assert_eq!(fs::read(f.mods.join(r"Patch Mod\textures\a.txt")).unwrap(), b"patch v3");
    assert!(lines_of(&f.profile.join("modlist.txt")).contains(&"+Patch Mod".to_string()), "still on");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Part 4 (review): the retry after a lost folder starts with no folder; a power cut once the new
/// one is in place is the replace done — the next open finishes the keep (never «папки нет»).
#[test]
fn a_power_cut_after_the_retry_put_the_folder_back_finishes_the_keep() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _) = update_instance("tryon-update-lost-retry-cut");
    let zip = f.inst.join(r"downloads\Patch Mod-80009-3-0-1700000000.zip");
    zip_to(&zip, &[("Patch.esp", tes4(false, false, &["Skyrim.esm", "BaseMod.esm"])), ("textures/a.txt", b"patch v3".to_vec())]);
    let (core, _log) = tryon_open(&f);
    let src = TryOnSource::Update { archive: zip.display().to_string(), fomod_session: None, mod_id: id_of(&core, "Patch Mod") };
    core.start_try_on(&opts(src, None)).unwrap();
    let weak = Arc::downgrade(&core);
    let (from, away) = (f.mods.join("Patch Mod"), f.base.join("Patch Mod away"));
    lock(&core.install.hooks).extracted = Some(Arc::new(move || {
        if let Some(c) = weak.upgrade() {
            fs::rename(&from, &away).unwrap();
            c.cancel_install();
        }
    }));
    assert!(core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0.starts_with("Папка мода пропала во время замены"));
    lock(&core.install.hooks).extracted = None;
    // The retry puts the new folder in place; the power goes right after.
    *lock(&core.tryon.cut_at) = Some("keep-moved");
    assert_eq!(core.keep_try_on(&TryOnKeepOptions::default()).unwrap_err().0, crate::tryon::CUT);
    assert!(f.mods.join(r"Patch Mod\textures\a.txt").is_file());
    let j: Value = serde_json::from_slice(&fs::read(f.inst.join(r"dxmod\tryon\tryon.json")).unwrap()).unwrap();
    assert_eq!(j["keep"]["updateFrom"], serde_json::json!(crate::tryon::decide::NO_FOLDER), "{j}");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let (core, _log) = tryon_restart(&f);
    let st = core.get_try_on().unwrap();
    assert!(!st.active, "{:?}", st.recovery);
    assert!(
        st.recovery.as_deref().is_some_and(|r| r.starts_with("Оставление обновления прервалось: новая версия «Patch Mod» уже на месте")),
        "{:?}",
        st.recovery
    );
    assert_eq!(fs::read(f.mods.join(r"Patch Mod\textures\a.txt")).unwrap(), b"patch v3");
    assert_eq!(history(&core)[0].decision, Decision::Kept);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}
