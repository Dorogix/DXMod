//! «Охотник на виновника вылета»: crash reports (parse, cache, mapping to mods) and saves on the
//! fake instance. Nothing here touches the real build.

use super::*;

/// A Crash Logger 1.27 log crashing in the fake «Patch Mod»'s DLL, with its plugin as a
/// relevant object.
fn patch_crash_log(time: &str) -> String {
    format!(
        "CRASH TIME: {time}\nSkyrim SSE v1.6.1170\nCrashLoggerSSE v1-27-0-0 Oct 25 2026 06:20:14\n\n\
Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FFC759CD626 PatchDll.dll+0001234\tmov r15, [rax+0x18]\n\n\
POSSIBLE RELEVANT OBJECTS:\n\tRDI: (TESObjectREFR*) \"Сундук\" [0x01000800] (\"Patch.esp\")\n\n\
CALL STACK ([P]robable / [S]tack scan):\n\t[ 0][P] 0x7FFC759CD626 PatchDll.dll+0001234\n\
\t[ 1][P] 0x7FF74E3CCE85 SkyrimSE.exe+09CCE85 -> 54041+0x395\ttest al, al\n\n\
STACK:\n\t[RSP+230] 0x16CB7CF3838      (char*) \"data\\MESHES\\base\\thing.nif\"\n\n\
PLUGINS:\n\t[ 0]     Skyrim.esm\n\t[ 1]     BaseMod.esm\n"
    )
}

#[test]
fn crash_reports_are_parsed_cached_and_mapped_to_mods() {
    let f = fake_instance("crash-reports");
    write(&f.mods.join(r"Patch Mod\SKSE\Plugins\PatchDll.dll"), "dll");
    write(&f.mods.join(r"Base Mod\meshes\base\thing.nif"), "nif");
    write(
        &f.my_games.join(r"SKSE\crash-2026-11-15-10-00-00.log"),
        patch_crash_log("2026-11-15 10:00:00"),
    );
    write(
        &f.my_games.join(r"SKSE\crash-2026-11-15-11-00-00.log"),
        "garbage",
    );
    let (core, _log) = open(&f);
    let reports = core.list_crash_reports().unwrap();
    assert_eq!(reports.len(), 2);
    // Newest first; an unreadable log still has an entry with an honest «unknown».
    assert_eq!(reports[0].id, "crash-2026-11-15-11-00-00.log");
    assert_eq!(reports[0].probable_cause, None);
    let r = &reports[1];
    assert_eq!(r.signature, "PatchDll.dll+0001234");
    assert!(r.time.starts_with("2026-11-15T10:00:00"), "{}", r.time);
    assert_eq!(r.game_version.as_deref(), Some("1.6.1170"));
    assert_eq!(
        r.probable_cause.as_deref(),
        Some("Ошибка доступа к памяти в плагине SKSE PatchDll.dll")
    );
    let by = |n: &str| {
        r.suspects
            .iter()
            .find(|s| s.name == n)
            .unwrap_or_else(|| panic!("{n}: {:?}", r.suspects))
    };
    assert_eq!(by("PatchDll.dll").r#mod.as_deref(), Some("Patch Mod"));
    assert_eq!(by("Patch.esp").r#mod.as_deref(), Some("Patch Mod"));
    assert_eq!(
        by(r"meshes\base\thing.nif").r#mod.as_deref(),
        Some("Base Mod")
    );
    assert_eq!(r.timeline_event_id, None, "no game session ran then");
    // The contract's field names.
    let v = serde_json::to_value(r).unwrap();
    assert_eq!(v["suspects"][0]["mod"], "Patch Mod");
    assert_eq!(v["suspects"][0]["kind"], "dll");
    assert!(v["timelineEventId"].is_null() && v["probableCause"].is_string());
    // Cached by name + size + time: a second listing reads the cache, a changed log is parsed again.
    let cache = crate::crashes::cache_dir(&f.base.join("dxmod-data"));
    assert!(cache.join("crash-2026-11-15-10-00-00.log.json").is_file());
    assert_eq!(core.list_crash_reports().unwrap(), reports);
    write(
        &f.my_games.join(r"SKSE\crash-2026-11-15-10-00-00.log"),
        patch_crash_log("2026-11-15 10:00:00")
            .replace("PatchDll.dll+0001234", "PatchDll.dll+0005678"),
    );
    let again = core.list_crash_reports().unwrap();
    assert_eq!(again[1].signature, "PatchDll.dll+0005678");
    drop(core);
    cleanup(&f);
}

#[test]
fn saves_of_the_active_profile() {
    let f = fake_instance("saves");
    // The fake profile has LocalSaves=true and a dummy save1.ess.
    let ft = (1_794_613_864_000u64 + 11_644_473_600_000) * 10_000;
    write(
        &f.profile.join(r"saves\Save41_Lunaris.ess"),
        doryx_insight::save::test_save(41, "Лунарис", 2, "Таверна Спящий великан", ft),
    );
    write(&f.profile.join(r"saves\Save41_Lunaris.skse"), "co-save");
    let (core, _log) = open(&f);
    let saves = core.list_saves().unwrap();
    assert_eq!(saves.len(), 2, "{saves:?}");
    let s = saves.iter().find(|s| s.name == "Save41_Lunaris").unwrap();
    assert_eq!(s.character.as_deref(), Some("Лунарис"));
    assert_eq!(s.level, Some(2));
    assert_eq!(s.location.as_deref(), Some("Таверна Спящий великан"));
    assert!(s.file.ends_with(r"saves\Save41_Lunaris.ess"));
    let dummy = saves.iter().find(|s| s.name == "save1").unwrap();
    assert_eq!((dummy.character.clone(), dummy.level), (None, None));
    // Without local saves: My Games\<sLocalSavePath>.
    let settings = f.profile.join("settings.ini");
    fs::write(
        &settings,
        "[General]\r\nLocalSaves=false\r\nLocalSettings=true\r\n",
    )
    .unwrap();
    write(
        &f.profile.join("SkyrimCustom.ini"),
        "[General]\r\nsLocalSavePath=MySaves\\\r\n",
    );
    write(
        &f.my_games.join(r"MySaves\Save1.ess"),
        doryx_insight::save::test_save(1, "Другой", 5, "Вайтран", ft),
    );
    drop(core);
    let (core, _log) = open(&f);
    let saves = core.list_saves().unwrap();
    assert_eq!(saves.len(), 1, "{saves:?}");
    assert_eq!(saves[0].character.as_deref(), Some("Другой"));
    drop(core);
    cleanup(&f);
}

/// Crash groups and the timeline: an ok game, then «Off Mod» enabled, then two crashes with the
/// same signature pointing at a plugin of that mod → «Вылеты начались после включения».
#[test]
fn crash_groups_correlate_with_the_timeline() {
    use crate::timeline::model::{EventRec, GameRec, LogRecord};
    use crate::timeline::store::Store;
    // Starts a hunt below: no fake game may run meanwhile (the hunt refuses then).
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("crash-groups");
    write(&f.mods.join(r"Patch Mod\SKSE\Plugins\PatchDll.dll"), "dll");
    write(&f.mods.join(r"Base Mod\meshes\base\thing.nif"), "nif");
    // Old crash before any history: its group gets the honest note.
    write(
        &f.my_games.join(r"SKSE\crash-2026-10-01-10-00-00.log"),
        patch_crash_log("2026-10-01 10:00:00")
            .replace("PatchDll.dll+0001234", "OldDll.dll+0000001"),
    );
    let (core, _log) = open(&f);
    core.timeline_set_timing(Duration::from_millis(50), Duration::from_millis(50));
    let base = core.timeline_all_events();
    let baseline = base.last().unwrap().clone();
    assert!(baseline.snapshot.is_some());
    // An ok game session with the baseline state.
    let now = chrono::Local::now().timestamp_millis();
    let store = Store::new(crate::timeline::timeline_dir(
        &doryx_core::Instance::open(&f.inst).unwrap(),
    ));
    store
        .append(&LogRecord::Event(EventRec {
            id: "game-ok".into(),
            ms: now + 1,
            at: "2026-11-15T12:00:00+02:00".into(),
            kind: crate::api::TimelineEventKind::Game,
            title: "Игра: 10 мин, без вылета".into(),
            detail: None,
            profile: "Default".into(),
            snapshot: None,
            game: Some(GameRec {
                exe: "Play".into(),
                started_ms: now + 1,
                duration_ms: Some(10),
                outcome: crate::api::GameOutcome::Ok,
                crash_log: None,
                exit_code: Some(0),
                game_seen: Some(true),
                launch_snapshot: baseline.snapshot.clone(),
                crash_dir: None,
                hunt_step: None,
                try_on: None,
                steam_fail: None,
                pulse: None,
            }),
            pinned: false,
            label: None,
            source: None,
            regen: None,
            file_edits: Vec::new(),
        }))
        .unwrap();
    std::thread::sleep(Duration::from_millis(30));
    // Off Mod (with Off.esp) is enabled after that game.
    core.set_mods_enabled(&[id_of(&core, "Off Mod")], true)
        .unwrap();
    core.timeline_flush_now();
    let enabled = core
        .timeline_all_events()
        .into_iter()
        .rfind(|e| e.title.contains("Off Mod"))
        .expect("enable event");
    // Two crashes after it, same signature, the relevant object from Off.esp.
    let t1 = chrono::Local::now() + chrono::Duration::minutes(2);
    let t2 = t1 + chrono::Duration::minutes(30);
    for t in [t1, t2] {
        let stamp = t.format("%Y-%m-%d %H:%M:%S").to_string();
        let name = format!("crash-{}.log", t.format("%Y-%m-%d-%H-%M-%S"));
        write(
            &f.my_games.join("SKSE").join(name),
            patch_crash_log(&stamp).replace("Patch.esp", "Off.esp"),
        );
    }
    let groups = core.get_crash_groups().unwrap();
    assert_eq!(groups.len(), 2, "{groups:#?}");
    let g = &groups[0];
    assert_eq!(g.signature, "PatchDll.dll+0001234");
    assert_eq!(g.count, 2);
    assert!(g.first < g.last);
    assert_eq!(g.crash_ids.len(), 2);
    assert!(g.crash_ids[0] > g.crash_ids[1], "newest first");
    assert_eq!(g.last_good_event_id.as_deref(), Some(baseline.id.as_str()));
    assert_eq!(g.history_note, None);
    let top = &g.started_after[0];
    assert_eq!(top.event_id, enabled.id);
    assert_eq!(top.mods, ["Off Mod"]);
    assert!(top.score > 0.5, "{top:?}");
    assert!(top.reason.contains("Off.esp"), "{}", top.reason);
    let off = g.suspects.iter().find(|s| s.name == "Off.esp").unwrap();
    assert!(
        off.evidence.starts_with("в 2 из 2 вылетов"),
        "{}",
        off.evidence
    );
    assert_eq!(off.r#mod.as_deref(), Some("Off Mod"));
    // The old group: nothing to compare with.
    let old = &groups[1];
    assert_eq!(old.signature, "OldDll.dll+0000001");
    assert!(old.started_after.is_empty());
    assert!(
        old.history_note
            .as_deref()
            .is_some_and(|n| n.starts_with("История DXMod начинается")),
        "{:?}",
        old.history_note
    );
    // The hunt's candidate modes for this group.
    use crate::api::{HuntCandidates as C, HuntOptions};
    let start = |c: C| {
        core.start_hunt(&HuntOptions {
            signature: Some("PatchDll.dll+0001234".into()),
            candidates: c,
            save: None,
        })
    };
    let st = start(C::SinceLastGood).unwrap();
    assert_eq!(
        st.candidates,
        ["Off Mod"],
        "changed since the last good game"
    );
    assert_eq!(st.signature.as_deref(), Some("PatchDll.dll+0001234"));
    core.stop_hunt(false).unwrap();
    let st = start(C::Suspects).unwrap();
    for m in ["Off Mod", "Patch Mod", "Base Mod"] {
        assert!(
            st.candidates.iter().any(|c| c == m),
            "{m}: {:?}",
            st.candidates
        );
    }
    assert!(!st.candidates.iter().any(|c| c == "SKSE64"));
    core.stop_hunt(false).unwrap();
    assert_eq!(
        core.get_instance().unwrap().unwrap().active_profile,
        "Default",
        "the user's profile stays active"
    );
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    // Snapshots that cannot be read: the change is «not determined», never «mods did not change».
    let objects = f.inst.join(r"dxmod\timeline\objects");
    assert!(objects.is_dir());
    fs::remove_dir_all(&objects).unwrap();
    let (core, _log) = open(&f);
    let groups = core.get_crash_groups().unwrap();
    let g = groups
        .iter()
        .find(|g| g.signature == "PatchDll.dll+0001234")
        .unwrap();
    // The enabling of «Off Mod» cannot be read any more: undetermined, with a low score. (A
    // later event with the very same snapshot id is a real «no change».)
    let unknown = g
        .started_after
        .iter()
        .find(|e| e.event_id == enabled.id)
        .expect("the enable event");
    assert!(
        unknown.reason.contains("не определить"),
        "{}",
        unknown.reason
    );
    assert!(
        unknown.score <= 0.1 && unknown.mods.is_empty(),
        "{unknown:?}"
    );
    drop(core);
    cleanup(&f);
}

/// The hunt's dependency graph on the fake instance: Patch.esp needs BaseMod.esm (Base Mod),
/// Skyrim.esm is the game's; «Tools Mod» needs PapyrusUtil from «Base Mod».
#[test]
fn dependency_graph_of_the_fake_build() {
    let f = fake_instance("hunt-graph");
    write(
        &f.mods.join(r"Base Mod\SKSE\Plugins\PapyrusUtil.dll"),
        "dll",
    );
    let (core, _log) = open(&f);
    let needs: std::collections::HashMap<String, Vec<String>> =
        [("tools mod".to_string(), vec!["papyrusutil".to_string()])].into();
    let g = core
        .with_session(|s| Ok(crate::hunt::dependency_graph(s, &needs)))
        .unwrap();
    let id = |n: &str| g.mods.iter().position(|m| m == n).unwrap() as u32;
    let set = |v: &[u32]| {
        v.iter()
            .copied()
            .collect::<std::collections::BTreeSet<u32>>()
    };
    // Disabling Base Mod pulls Patch Mod (master BaseMod.esm) and Tools Mod (PapyrusUtil).
    let off = g.closure(&set(&[id("Base Mod")]));
    assert_eq!(
        off,
        set(&[id("Base Mod"), id("Patch Mod"), id("Tools Mod")]),
        "{g:?}"
    );
    // Skyrim.esm is the game's: disabling Patch Mod pulls nothing else.
    assert_eq!(g.closure(&set(&[id("Patch Mod")])), set(&[id("Patch Mod")]));
    // Broken Mod needs Missing.esm that nobody has: it is never pulled by others.
    assert_eq!(
        g.closure(&set(&[id("Broken Mod")])),
        set(&[id("Broken Mod")])
    );
    assert!(
        !g.mods
            .iter()
            .any(|m| m.contains("separator") || m == "Off Mod")
    );
    drop(core);
    cleanup(&f);
}

/// Hard framework needs for the closure: an SPID INI needs SPID (a file need, so hard).
#[test]
fn hard_needs_for_the_closure() {
    let f = fake_instance("hunt-needs");
    write(
        &f.mods.join(r"Tools Mod\Tools_DISTR.ini"),
        "Spell = 0x12FCD|NONE",
    );
    let (core, _log) = open(&f);
    let mods: Vec<(String, PathBuf, Option<i64>)> = core
        .with_session(|s| {
            Ok(s.profile
                .enabled_mod_folders()
                .filter_map(|m| m.path.clone().map(|p| (m.name.clone(), p, None)))
                .collect())
        })
        .unwrap();
    let needs = crate::preflight::scan::hard_needs(&f.base.join("dxmod-data"), &f.inst, &mods);
    assert_eq!(
        needs.get("tools mod"),
        Some(&vec!["spid".to_string()]),
        "{needs:?}"
    );
    assert!(
        !needs.contains_key("skse64"),
        "SKSE itself is never a need here: {needs:?}"
    );
    drop(core);
    cleanup(&f);
}

// ------------------------------------------------------------------ end-to-end hunts (VFS)

use crate::api::{HuntCandidates, HuntOptions, HuntOutcome, HuntState};
use crate::hunt::TEST_PROFILE;

/// The fake instance plus 40 mods «Mod 01»…«Mod 40», each with `SKSE\Plugins\ModNN.dll`;
/// «Mod 05» has `Lib05.esm`, «Mod 06» has `Patch06.esp` that needs it. The game is the probe as
/// `SkyrimSE.exe`; «Play» (the primary executable) is the loader that starts it with
/// `--crash-spec <spec>`: it crashes with the spec's signature when every file of the spec is
/// visible in its virtual Data.
fn hunt_instance(name: &str) -> (Fake, PathBuf) {
    let f = fake_instance(name);
    let mut lines = String::new();
    for i in (1..=40).rev() {
        let n = format!("Mod {i:02}");
        write(
            &f.mods.join(&n).join(format!(r"SKSE\Plugins\Mod{i:02}.dll")),
            "dll",
        );
        lines.push_str(&format!("+{n}\r\n"));
    }
    write(
        &f.mods.join(r"Mod 05\Lib05.esm"),
        tes4(true, false, &["Skyrim.esm"]),
    );
    // A config the game changes in place during every run (see `crash_when`), in Data and in
    // a Root folder (deployed next to SkyrimSE.exe).
    write(&f.mods.join(r"Mod 05\SKSE\Plugins\Mod05.json"), "original");
    write(&f.mods.join(r"SKSE64\Root\skse64.ini"), "[Display]");
    // A file of the instance's overwrite (always watched) and an original game config file.
    write(
        &f.inst.join(r"overwrite\SKSE\Plugins\Shared.json"),
        "original shared",
    );
    write(&f.game.join("GameOriginal.ini"), "[Original]");
    // A game DLL (not a config file: a change to it cannot be put back) and a user INI in
    // overwrite (watched; normal play may edit it).
    write(&f.game.join("GameOriginal.dll"), "game dll");
    write(&f.inst.join(r"overwrite\User.ini"), "[User]");
    write(
        &f.mods.join(r"Mod 06\Patch06.esp"),
        tes4(false, false, &["Skyrim.esm", "Lib05.esm"]),
    );
    let ml = modlist(&f);
    let (head, rest) = ml.split_once("\r\n").unwrap();
    fs::write(
        f.profile.join("modlist.txt"),
        format!("{head}\r\n{lines}{rest}"),
    )
    .unwrap();
    let pt = fs::read_to_string(f.profile.join("plugins.txt")).unwrap();
    fs::write(
        f.profile.join("plugins.txt"),
        format!("{pt}*Lib05.esm\r\n*Patch06.esp\r\n"),
    )
    .unwrap();
    let lo = fs::read_to_string(f.profile.join("loadorder.txt")).unwrap();
    fs::write(
        f.profile.join("loadorder.txt"),
        format!("{lo}Lib05.esm\r\nPatch06.esp\r\n"),
    )
    .unwrap();
    let game = f.game.join("SkyrimSE.exe");
    fs::copy(probe_exe(), &game).unwrap();
    let spec = f.base.join("crash-spec.txt");
    let ini = f.inst.join("ModOrganizer.ini");
    let text = fs::read_to_string(&ini).unwrap();
    let args = format!(
        "--spawn {} \"--crash-spec {} --exit 0\" --exit 0",
        q(&game),
        spec.display()
    );
    let text: String = text
        .split("\r\n")
        .map(|l| {
            if l.starts_with("1\\arguments=") {
                format!("1\\arguments={}", qs(&args))
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\r\n");
    fs::write(&ini, text).unwrap();
    (f, spec)
}

/// The spec: crash with `sig` when the DLLs of `mods` (numbers) are all visible. Every run first
/// writes like a game: a new file in Data and «Mod 05»'s existing JSON changed in place.
fn crash_when(f: &Fake, spec: &Path, sig: &str, mods: &[u32]) {
    let mut s = format!("{}\n{sig}\n", f.my_games.join("SKSE").display());
    s.push_str(&format!(
        "write|{}|new from the game\n",
        f.data.join(r"SKSE\Plugins\NewFromGame.json").display()
    ));
    s.push_str(&format!(
        "write|{}|changed by the game\n",
        f.data.join(r"SKSE\Plugins\Mod05.json").display()
    ));
    s.push_str(&format!(
        "write|{}|changed root ini\n",
        f.game.join("skse64.ini").display()
    ));
    s.push_str(&format!(
        "write|{}|new root file\n",
        f.game.join("NewRoot.log").display()
    ));
    s.push_str(&format!(
        "write|{}|changed original\n",
        f.game.join("GameOriginal.ini").display()
    ));
    for i in mods {
        s.push_str(&format!(
            "{}\n",
            f.data
                .join(format!(r"SKSE\Plugins\Mod{i:02}.dll"))
                .display()
        ));
    }
    fs::write(spec, s).unwrap();
}

/// A power cut during a hunt game: the game changed the instance's `Shared.json` in place and
/// DXMod died before it saw the exit — `hunt.json` has the run open, the guard has the restore due.
fn simulate_cut(f: &Fake, text: &str) {
    std::thread::sleep(Duration::from_millis(20));
    fs::write(f.inst.join(r"overwrite\SKSE\Plugins\Shared.json"), text).unwrap();
    let file = f.inst.join(r"dxmod\hunt.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    v["launched"]["endedMs"] = Value::Null;
    v["current"]["detected"] = Value::Null;
    fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    let guard = f.inst.join(r"dxmod\hunt\guard\manifest.json");
    let mut g: Value = serde_json::from_slice(&fs::read(&guard).unwrap()).unwrap();
    g["pending"] = Value::Bool(true);
    fs::write(&guard, serde_json::to_vec(&g).unwrap()).unwrap();
}

/// The run versions DXMod kept for step `step` (every restore has its own folder
/// `<time>-step-N[_k]`).
fn kept_versions(f: &Fake, step: u32) -> Vec<String> {
    let tag = format!("-step-{step}");
    let mut out = Vec::new();
    for d in fs::read_dir(f.inst.join(r"dxmod\hunt\changed"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = d.file_name().to_string_lossy().into_owned();
        if name.ends_with(&tag) || name.contains(&format!("{tag}_")) {
            for e in fs::read_dir(d.path()).into_iter().flatten().flatten() {
                out.push(fs::read_to_string(e.path()).unwrap_or_default());
            }
        }
    }
    out
}

/// One launch of the current step: the state with what DXMod detected.
fn launch_step(core: &Arc<Core>, log: &EventLog, n: usize) -> HuntState {
    core.hunt_launch().unwrap();
    let exited = wait_exited(log, n);
    assert_eq!(exited["exe"], "Play");
    // `detected` is set before `exited` is announced.
    core.get_hunt().unwrap()
}

/// The test profile of the step keeps the game loadable: no plugin without its master.
fn assert_loadable(f: &Fake) {
    let pt = fs::read_to_string(
        f.inst
            .join("profiles")
            .join(TEST_PROFILE)
            .join("plugins.txt"),
    )
    .unwrap_or_default();
    if !pt.contains("Lib05.esm") {
        assert!(
            !pt.contains("Patch06.esp"),
            "Patch06.esp without its master:\n{pt}"
        );
    }
}

#[test]
fn hunt_finds_one_culprit_through_the_vfs_and_never_touches_the_real_profile() {
    let _g = lock(&PROCESS_TESTS);
    assert!(
        doryx_vfs::pids_by_name("ModOrganizer.exe").is_empty(),
        "MO2 is running"
    );
    let (f, spec) = hunt_instance("hunt-one");
    crash_when(&f, &spec, "Culprit.dll+0001234", &[17]);
    let ft = (1_794_613_864_000u64 + 11_644_473_600_000) * 10_000;
    let save = f.profile.join(r"saves\Save7.ess");
    write(
        &save,
        doryx_insight::save::test_save(7, "Лунарис", 2, "Ривервуд", ft),
    );
    write(&f.profile.join(r"saves\Save7.skse"), "co-save");
    let real_before = tree(&f.profile);
    let game_before = tree(&f.game);
    let mods_before = tree(&f.mods);
    let overwrite_before = tree(&f.inst.join("overwrite"));
    let lad_before = tree(&f.lad);
    let (core, log) = open(&f);
    core.timeline_set_ok_min(Duration::ZERO);
    core.timeline_set_timing(Duration::from_secs(30), Duration::from_millis(200));
    let opts = HuntOptions {
        signature: Some("Culprit.dll+0001234".into()),
        candidates: HuntCandidates::AllEnabled,
        save: Some(save.display().to_string()),
    };
    let st = core.start_hunt(&opts).unwrap();
    assert!(st.active);
    assert_eq!(st.profile.as_deref(), Some(TEST_PROFILE));
    assert_eq!(st.save.as_deref(), Some("Save7.ess"));
    assert_eq!(st.candidates.len(), 44, "{:?}", st.candidates);
    assert!(
        !st.candidates.contains(&"SKSE64".to_string()),
        "SKSE is never a candidate"
    );
    assert!(
        (6..=8).contains(&st.steps_left_estimate),
        "{}",
        st.steps_left_estimate
    );
    let test = f.inst.join("profiles").join(TEST_PROFILE);
    let mut saves: Vec<String> = fs::read_dir(test.join("saves"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    saves.sort();
    assert_eq!(saves, ["Save7.ess", "Save7.skse"], "only the chosen save");
    let settings = fs::read_to_string(test.join("settings.ini")).unwrap();
    assert!(settings.contains("LocalSaves=true") && settings.contains("LocalSettings=true"));
    assert!(core.start_hunt(&opts).is_err(), "one hunt at a time");
    // The user's session stays on the real profile.
    assert_eq!(
        core.get_instance().unwrap().unwrap().active_profile,
        "Default"
    );

    let mut launches = 0;
    let mut answered_unsure = false;
    // Mods proven innocent: disabled in a step where the crash still happened.
    let mut proven: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    loop {
        let st = core.get_hunt().unwrap();
        let Some(cur) = st.current.clone() else { break };
        // While the search runs only proven mods are cleared.
        for c in &st.cleared {
            assert!(proven.contains(c), "{c} is listed as cleared without proof");
        }
        if cur.disabled.iter().any(|m| m == "Mod 05") {
            assert!(
                cur.disabled.iter().any(|m| m == "Mod 06"),
                "closure: {:?}",
                cur.disabled
            );
        }
        launches += 1;
        let st = launch_step(&core, &log, launches);
        assert_loadable(&f);
        let off = cur.disabled.iter().any(|m| m == "Mod 17");
        let expect = if off {
            HuntOutcome::NoCrash
        } else {
            HuntOutcome::Crash
        };
        let got = st.current.clone().unwrap();
        assert_eq!(
            got.detected,
            Some(expect),
            "step {}: {}",
            got.step,
            st.message
        );
        if launches == 2 && !answered_unsure {
            // «Не уверен»: the same step again.
            answered_unsure = true;
            let next = core.hunt_answer(HuntOutcome::Unsure).unwrap();
            let again = next.current.unwrap();
            assert_eq!(
                again.disabled, cur.disabled,
                "an unsure answer repeats the step"
            );
            assert!(
                next.message.starts_with("Повторите этот же шаг"),
                "{}",
                next.message
            );
            continue;
        }
        if expect == HuntOutcome::Crash {
            proven.extend(cur.disabled.iter().cloned());
        }
        core.hunt_answer(expect).unwrap();
        assert!(launches < 15, "runaway hunt");
    }
    let st = core.get_hunt().unwrap();
    assert_eq!(
        st.culprit,
        Some(vec!["Mod 17".to_string()]),
        "{}",
        st.message
    );
    // ⌈log₂ 44⌉ = 6 halvings + the check that it is enough alone + the unsure repeat.
    assert!(launches <= 6 + 1 + 1 + 1, "{launches} launches");
    assert!(
        st.message.starts_with("Виновник найден: «Mod 17»"),
        "{}",
        st.message
    );
    // Hunt sessions are in the timeline under the test profile, titled by step.
    let evs = core.timeline_all_events();
    let hunt_games: Vec<_> = evs
        .iter()
        .filter(|e| e.game.is_some() && e.profile == TEST_PROFILE)
        .collect();
    assert_eq!(hunt_games.len(), launches);
    assert!(
        hunt_games
            .iter()
            .all(|e| e.title.starts_with("Охота: шаг ")),
        "{:?}",
        hunt_games[0].title
    );
    assert!(
        !evs.iter()
            .any(|e| e.game.is_some() && e.profile == "Default")
    );

    let st = core.stop_hunt(false).unwrap();
    assert!(!st.active && st.profile.is_none());
    assert_eq!(st.culprit, Some(vec!["Mod 17".to_string()]));
    assert!(!test.exists(), "the test profile went to dxmod\\replaced");
    let kept: Vec<String> = fs::read_dir(f.inst.join(r"dxmod\replaced"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(kept.iter().any(|k| k.starts_with(TEST_PROFILE)), "{kept:?}");
    let note = core
        .timeline_all_events()
        .into_iter()
        .rfind(|e| e.profile == "Default")
        .unwrap();
    assert_eq!(note.title, "Охота завершена: виновник «Mod 17»");
    assert_eq!(note.snapshot, None);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    // The real profile (lists, INIs, saves) is byte-identical; the game folder too.
    assert_eq!(
        tree(&f.profile),
        real_before,
        "the real profile was not touched"
    );
    assert_eq!(tree(&f.game), game_before);
    // Nothing the runs wrote stayed in the build: mods (the JSON changed in place every run was
    // put back, with its time), overwrite and the AppData plugin list are as before.
    assert_eq!(tree(&f.mods), mods_before, "mods unchanged");
    assert_eq!(
        tree(&f.inst.join("overwrite")),
        overwrite_before,
        "overwrite unchanged"
    );
    assert_eq!(tree(&f.lad), lad_before, "AppData plugins.txt unchanged");
    // New files of each run are in that step's own overwrite.
    let hunt_ow = f.inst.join(r"dxmod\hunt\overwrite");
    for k in 1..=launches {
        // The Root sync of a hunt run also goes there, never to the mod or overwrite\Root.
        let root = hunt_ow.join(format!(r"step-{k}\Root"));
        assert_eq!(
            fs::read_to_string(root.join("skse64.ini")).unwrap(),
            "changed root ini"
        );
        assert_eq!(
            fs::read_to_string(root.join("NewRoot.log")).unwrap(),
            "new root file"
        );
        // The game's own config file changed by the run: kept here, and put back in the game
        // folder (the game folder is compared byte for byte above).
        assert_eq!(
            fs::read_to_string(root.join("GameOriginal.ini")).unwrap(),
            "changed original"
        );
        let new = hunt_ow.join(format!(r"step-{k}\SKSE\Plugins\NewFromGame.json"));
        assert_eq!(
            fs::read_to_string(&new).unwrap(),
            "new from the game",
            "step {k}"
        );
    }
    // The run's version of the in-place change was kept for the user to see.
    let changed = f.inst.join(r"dxmod\hunt\changed");
    let kept: Vec<String> = fs::read_dir(&changed)
        .map(|rd| {
            rd.flatten()
                .flat_map(|d| {
                    fs::read_dir(d.path())
                        .unwrap()
                        .flatten()
                        .collect::<Vec<_>>()
                })
                .map(|e| fs::read_to_string(e.path()).unwrap())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        !kept.is_empty() && kept.iter().all(|k| k == "changed by the game"),
        "{kept:?}"
    );
    cleanup(&f);
}

#[test]
fn hunt_finds_a_pair_and_survives_restarts_and_a_cut_during_the_game() {
    let _g = lock(&PROCESS_TESTS);
    assert!(
        doryx_vfs::pids_by_name("ModOrganizer.exe").is_empty(),
        "MO2 is running"
    );
    let (f, spec) = hunt_instance("hunt-pair");
    crash_when(&f, &spec, "Pair.dll+0000042", &[8, 31]);
    let real_before = tree(&f.profile);
    let mods_before = tree(&f.mods);
    let (core, log) = open(&f);
    core.timeline_set_ok_min(Duration::ZERO);
    core.timeline_set_timing(Duration::from_secs(30), Duration::from_millis(200));
    let opts = HuntOptions {
        signature: Some("Pair.dll+0000042".into()),
        candidates: HuntCandidates::AllEnabled,
        save: None,
    };
    core.start_hunt(&opts).unwrap();
    let expect = |cur: &crate::api::HuntStep| {
        let off = |n: &str| cur.disabled.iter().any(|m| m == n);
        if off("Mod 08") || off("Mod 31") {
            HuntOutcome::NoCrash
        } else {
            HuntOutcome::Crash
        }
    };
    let (mut core, mut log) = (core, log);
    let mut launches = 0;
    let mut total = 0;
    loop {
        let st = core.get_hunt().unwrap();
        let Some(cur) = st.current.clone() else { break };
        launches += 1;
        total += 1;
        assert!(total < 30, "runaway hunt");
        let st = launch_step(&core, &log, launches);
        assert_loadable(&f);
        assert_eq!(st.current.clone().unwrap().detected, Some(expect(&cur)));
        if total == 2 {
            // A power cut during the game: DXMod never saw the exit and never restored what the
            // game changed in place (the files say so).
            assert!(core.wait_background(Duration::from_secs(60)));
            drop(core);
            let shared = f.inst.join(r"overwrite\SKSE\Plugins\Shared.json");
            let shared_before = (
                fs::read(&shared).unwrap(),
                fs::metadata(&shared).unwrap().modified().unwrap(),
            );
            simulate_cut(&f, "changed during the cut");
            let (c, l) = restart(&f);
            c.timeline_set_ok_min(Duration::ZERO);
            core = c;
            log = l;
            launches = 0;
            let st = core.get_hunt().unwrap();
            assert!(st.active, "resumed");
            let got = st.current.clone().unwrap();
            assert_eq!(got.step, cur.step, "same step after the restart");
            // Opening the hunt put the file back, with its time; the run's version is kept.
            assert_eq!(
                (
                    fs::read(&shared).unwrap(),
                    fs::metadata(&shared).unwrap().modified().unwrap()
                ),
                shared_before
            );
            assert!(
                kept_versions(&f, got.step).contains(&"changed during the cut".to_string()),
                "{:?}",
                kept_versions(&f, got.step)
            );
            assert!(st.message.contains("вернул его как было") || st.message.contains("вернул их как было"), "{}", st.message);
            match expect(&cur) {
                // The crash log written during the game settles it.
                HuntOutcome::Crash => assert_eq!(got.detected, Some(HuntOutcome::Crash)),
                _ => {
                    assert_eq!(got.detected, None, "{}", st.message);
                    assert!(st.message.contains("DXMod не видел"), "{}", st.message);
                }
            }
            assert_eq!(
                core.get_instance().unwrap().unwrap().active_profile,
                "Default"
            );
        }
        if total == 4 {
            // A plain restart between steps.
            assert!(core.wait_background(Duration::from_secs(60)));
            drop(core);
            let (c, l) = restart(&f);
            c.timeline_set_ok_min(Duration::ZERO);
            core = c;
            log = l;
            launches = 0;
            assert_eq!(core.get_hunt().unwrap().current.unwrap().step, cur.step);
        }
        core.hunt_answer(expect(&cur)).unwrap();
    }
    let st = core.get_hunt().unwrap();
    let mut culprit = st.culprit.clone().unwrap();
    culprit.sort();
    assert_eq!(culprit, ["Mod 08", "Mod 31"], "{}", st.message);
    assert!(
        st.message.starts_with("Вылет вызывают только вместе"),
        "{}",
        st.message
    );
    assert!(total <= 16, "{total} launches");
    let st = core.stop_hunt(true).unwrap();
    assert_eq!(st.profile.as_deref(), Some(TEST_PROFILE), "kept");
    assert!(f.inst.join("profiles").join(TEST_PROFILE).is_dir());
    let note = core
        .timeline_all_events()
        .into_iter()
        .rfind(|e| e.profile == "Default")
        .unwrap();
    assert_eq!(
        note.title,
        "Охота завершена: вылет вызывают вместе «Mod 08» и «Mod 31»"
    );
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    assert_eq!(
        tree(&f.profile),
        real_before,
        "the real profile was not touched"
    );
    assert_eq!(
        tree(&f.mods),
        mods_before,
        "mods unchanged, also after the cut during a game"
    );
    cleanup(&f);
}

#[test]
fn hunt_refusals_and_candidate_modes() {
    let _g = lock(&PROCESS_TESTS);
    let (f, _spec) = hunt_instance("hunt-refuse");
    let (core, _log) = open(&f);
    // No history: since-last-good has nothing to offer, honestly.
    let err = core
        .start_hunt(&HuntOptions {
            signature: None,
            candidates: HuntCandidates::SinceLastGood,
            save: None,
        })
        .unwrap_err();
    assert!(err.0.contains("не менялись"), "{err}");
    // A save from elsewhere is refused.
    let err = core
        .start_hunt(&HuntOptions {
            signature: None,
            candidates: HuntCandidates::AllEnabled,
            save: Some(f.base.join("x.ess").display().to_string()),
        })
        .unwrap_err();
    assert!(err.0.contains("Сохранение не найдено"), "{err}");
    // Answers and launches need a hunt.
    assert!(core.hunt_answer(HuntOutcome::Crash).is_err());
    assert!(core.hunt_launch().is_err());
    let idle = core.get_hunt().unwrap();
    assert!(!idle.active && idle.current.is_none());
    assert!(
        !f.inst.join("profiles").join(TEST_PROFILE).exists(),
        "nothing was created"
    );
    // Excluded: SKSE (Root loader), Address Library, sound-only mods; textures stay.
    write(
        &f.mods.join(r"AL\SKSE\Plugins\versionlib-1-6-1170-0.bin"),
        "bin",
    );
    write(&f.mods.join(r"Sounds\sound\fx\a.wav"), "wav");
    assert_eq!(
        crate::hunt::excluded_reason(&f.mods.join("SKSE64")),
        Some("SKSE")
    );
    assert_eq!(
        crate::hunt::excluded_reason(&f.mods.join("AL")),
        Some("Address Library")
    );
    assert!(crate::hunt::excluded_reason(&f.mods.join("Sounds")).is_some());
    assert_eq!(crate::hunt::excluded_reason(&f.mods.join("Base Mod")), None);
    // judge(): what DXMod suggests after a step.
    use crate::hunt::judge;
    let sig = Some("A.dll+0000001");
    let a = |s: &str| vec![s.to_string()];
    assert_eq!(
        judge(sig, &a("A.dll+0000001"), Some(0xC000_0005), true, 5, 0, false).0,
        Some(HuntOutcome::Crash)
    );
    let (d, note) = judge(sig, &a("B.dll+0000002"), Some(0xC000_0005), true, 5, 0, false);
    assert_eq!(d, Some(HuntOutcome::Unsure));
    assert!(note.unwrap().contains("B.dll+0000002"));
    assert_eq!(
        judge(sig, &[], Some(0), true, 200_000, 120_000, false).0,
        Some(HuntOutcome::NoCrash)
    );
    let (d, note) = judge(sig, &[], Some(0), true, 5_000, 120_000, false);
    assert_eq!(d, None, "too short");
    assert_eq!(
        note.as_deref(),
        Some("Игра закрылась слишком быстро — проверка не считается. Ответьте сами.")
    );
    // The game did not start because of Steam: the note names the cause.
    let (d, note) = judge(sig, &[], Some(53), true, 3_000, 120_000, true);
    assert_eq!(d, None);
    assert_eq!(
        note.as_deref(),
        Some("Игра не запустилась из-за Steam — проверка не считается. Ответьте сами.")
    );
    // A crash log still wins over the Steam cause.
    assert_eq!(
        judge(sig, &a("A.dll+0000001"), Some(53), true, 3_000, 120_000, true).0,
        Some(HuntOutcome::Crash)
    );
    assert_eq!(
        judge(sig, &[], Some(0xC000_0005), true, 5, 0, false).0,
        Some(HuntOutcome::Unsure)
    );
    assert_eq!(
        judge(None, &[], Some(0xC000_0005), true, 5, 0, false).0,
        Some(HuntOutcome::Crash)
    );
    drop(core);
    cleanup(&f);
}

/// Read-only run on the owner's build (`--ignored`): crash reports with mods, groups with the
/// timeline note, the saves of the active profile. Nothing in the build changes.
#[test]
#[ignore]
fn real_build_crash_reports_groups_and_saves() {
    use std::os::windows::fs::MetadataExt as _;
    const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
    let meta = |p: &Path| -> Vec<(String, u64, u64)> {
        let mut v: Vec<(String, u64, u64)> = fs::read_dir(p)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| {
                let m = e.metadata().unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    m.len(),
                    m.last_write_time(),
                )
            })
            .collect();
        v.sort();
        v
    };
    let base = scratch("real-hunt");
    let (sink, _log) = crate::events::recorder();
    let core = Core::new(
        CoreOptions {
            paths: RuntimePaths {
                data_dir: base.join("dxmod-data"),
                usvfs_dir: PathBuf::new(),
                helper_exe: PathBuf::new(),
            },
            user_dirs: None,
        },
        sink,
    );
    core.mark_ready();
    let summary = core.open_instance(INSTANCE).unwrap();
    let profile_dir = Path::new(INSTANCE)
        .join("profiles")
        .join(&summary.active_profile);
    let before = meta(&profile_dir);
    let saves_before = meta(&profile_dir.join("saves"));
    let t = Instant::now();
    let reports = core.list_crash_reports().unwrap();
    println!("listCrashReports: {} in {:?}", reports.len(), t.elapsed());
    for r in &reports {
        let top: Vec<String> = r
            .suspects
            .iter()
            .take(3)
            .map(|s| {
                format!(
                    "{} [{}] {:.2}",
                    s.name,
                    s.r#mod.as_deref().unwrap_or("-"),
                    s.weight
                )
            })
            .collect();
        println!(
            "{}\t{}\t{}\t{}",
            r.id,
            r.signature,
            r.probable_cause.as_deref().unwrap_or("-"),
            top.join("; ")
        );
    }
    assert!(reports.len() >= 20);
    let t = Instant::now();
    let groups = core.get_crash_groups().unwrap();
    println!("getCrashGroups: {} in {:?}", groups.len(), t.elapsed());
    for g in &groups {
        println!(
            "{} x{} {}..{} last good {:?} startedAfter {} note {:?}",
            g.signature,
            g.count,
            g.first,
            g.last,
            g.last_good_event_id,
            g.started_after.len(),
            g.history_note
        );
    }
    let saves = core.list_saves().unwrap();
    println!("listSaves: {}", saves.len());
    for s in saves.iter().take(5) {
        println!(
            "{}\t{:?}\t{:?}\t{:?}\t{}",
            s.name, s.character, s.level, s.location, s.time
        );
    }
    assert!(!saves.is_empty() && saves[0].character.is_some());
    assert!(core.wait_background(Duration::from_secs(120)));
    drop(core);
    assert_eq!(meta(&profile_dir), before, "the real profile is unchanged");
    assert_eq!(
        meta(&profile_dir.join("saves")),
        saves_before,
        "the saves are unchanged"
    );
    let _ = fs::remove_dir_all(&base);
}

/// A run DXMod did not see end (power cut) is put back before anything else: opening the hunt,
/// «Запустить» and «Завершить». A file that cannot be put back (locked) blocks the next run and
/// its original backup is kept; once it is free the launch goes on.
#[test]
fn an_unseen_run_end_is_restored_before_launch_and_stop() {
    use std::os::windows::fs::OpenOptionsExt;
    let _g = lock(&PROCESS_TESTS);
    assert!(
        doryx_vfs::pids_by_name("ModOrganizer.exe").is_empty(),
        "MO2 is running"
    );
    let (f, spec) = hunt_instance("hunt-cut");
    crash_when(&f, &spec, "Culprit.dll+0001234", &[17]);
    let shared = f.inst.join(r"overwrite\SKSE\Plugins\Shared.json");
    let original = || {
        (
            fs::read_to_string(&shared).unwrap(),
            fs::metadata(&shared).unwrap().modified().unwrap(),
        )
    };
    let before = original();
    let mods_before = tree(&f.mods);
    let restart_core = |f: &Fake| {
        let (c, l) = restart(f);
        c.timeline_set_ok_min(Duration::ZERO);
        (c, l)
    };
    // Every run also patches a game DLL (cannot be put back: reported in the step).
    let mut text = fs::read_to_string(&spec).unwrap();
    text.push_str(&format!(
        "write|{}|patched by the game\n",
        f.game.join("GameOriginal.dll").display()
    ));
    fs::write(&spec, text).unwrap();
    let (core, log) = open(&f);
    core.timeline_set_ok_min(Duration::ZERO);
    core.start_hunt(&HuntOptions {
        signature: Some("Culprit.dll+0001234".into()),
        candidates: HuntCandidates::AllEnabled,
        save: None,
    })
    .unwrap();
    let st = launch_step(&core, &log, 1);
    assert!(
        st.message.contains("GameOriginal.dll") && st.message.contains("вернуть не может"),
        "{}",
        st.message
    );
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);

    // «Запустить» right after a cut: the open run is closed and put back first, so the changed
    // file is never backed up as the original.
    simulate_cut(&f, "cut before a launch");
    let (core, log) = restart_core(&f);
    core.hunt_launch().unwrap();
    wait_exited(&log, 1);
    assert_eq!(original(), before);
    assert!(kept_versions(&f, 1).contains(&"cut before a launch".to_string()));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);

    // A locked file: the launch is refused with its name, the original backup stays; once the
    // file is free, the launch puts it back and goes on.
    simulate_cut(&f, "cut, then locked");
    let (core, log) = restart_core(&f);
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&shared)
        .unwrap();
    let err = core.hunt_launch().unwrap_err();
    assert!(
        err.0.contains("не смог вернуть") && err.0.contains("Shared.json"),
        "{err}"
    );
    let guard_dir = f.inst.join(r"dxmod\hunt\guard");
    let m: Value =
        serde_json::from_slice(&fs::read(guard_dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(m["pending"], true, "the restore stays due");
    let entry = m["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["path"].as_str().unwrap().ends_with("Shared.json"))
        .unwrap();
    let backup = guard_dir
        .join("files")
        .join(entry["backup"].as_str().unwrap());
    assert_eq!(fs::read_to_string(&backup).unwrap(), "original shared");
    let st = core.get_hunt().unwrap();
    assert!(st.message.contains("Не удалось вернуть"), "{}", st.message);
    drop(held);
    core.hunt_launch().unwrap();
    wait_exited(&log, 1);
    assert_eq!(original(), before);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);

    // «Ответить» right after a cut: put back first, then the answer counts.
    simulate_cut(&f, "cut before an answer");
    let (core, _log) = restart_core(&f);
    // (Not `get_hunt` first: that would already settle the cut.)
    let saved: Value =
        serde_json::from_slice(&fs::read(f.inst.join(r"dxmod\hunt.json")).unwrap()).unwrap();
    let step = saved["step"].as_u64().unwrap() as u32;
    let st = core.hunt_answer(HuntOutcome::Unsure).unwrap();
    assert_eq!(original(), before);
    assert!(kept_versions(&f, 1).contains(&"cut before an answer".to_string()));
    assert!(st.message.contains("вернул его как было") || st.message.contains("вернул их как было"), "{}", st.message);
    assert_eq!(st.step, step + 1, "the answer was taken");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);

    // «Завершить» while the file is still locked: the hunt ends, says what is not back, and the
    // restore stays due for that file only.
    let (core, log) = restart_core(&f);
    core.hunt_launch().unwrap();
    let step = core.get_hunt().unwrap().step;
    wait_exited(&log, 1);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    simulate_cut(&f, "cut before a stop");
    let (core, _log) = restart_core(&f);
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&shared)
        .unwrap();
    let st = core.stop_hunt(false).unwrap();
    assert!(!st.active);
    assert!(
        st.message.contains("Не удалось вернуть") && st.message.contains("Shared.json"),
        "{}",
        st.message
    );
    let m: Value =
        serde_json::from_slice(&fs::read(guard_dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(m["pending"], true);
    assert_eq!(
        m["files"].as_array().unwrap().len(),
        1,
        "only the failed file stays due: {m}"
    );
    drop(held);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    // Normal play edits another watched file meanwhile; the next hunt puts back only the file
    // that was due, never that edit.
    let user = f.inst.join(r"overwrite\User.ini");
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&user, "[User]\r\nedited=1").unwrap();
    let (core, log) = restart_core(&f);
    core.start_hunt(&HuntOptions {
        signature: Some("Culprit.dll+0001234".into()),
        candidates: HuntCandidates::AllEnabled,
        save: None,
    })
    .unwrap();
    core.hunt_launch().unwrap();
    wait_exited(&log, 1);
    assert_eq!(original(), before, "the due file is back");
    assert!(kept_versions(&f, step).contains(&"cut before a stop".to_string()));
    assert_eq!(
        fs::read_to_string(&user).unwrap(),
        "[User]\r\nedited=1",
        "the user's edit stays"
    );
    core.stop_hunt(false).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    assert_eq!(tree(&f.mods), mods_before, "mods unchanged");
    cleanup(&f);
}

/// A normal launch (ИГРАТЬ) after a cut during a hunt game: the hunt run is settled and put back
/// first, and the normal session's crash log never counts for the hunt step.
#[test]
fn normal_play_during_a_hunt_settles_it_first_and_never_counts_for_it() {
    let _g = lock(&PROCESS_TESTS);
    assert!(
        doryx_vfs::pids_by_name("ModOrganizer.exe").is_empty(),
        "MO2 is running"
    );
    let (f, spec) = hunt_instance("hunt-normal");
    let (core, log) = open(&f);
    core.timeline_set_ok_min(Duration::ZERO);
    let st = core
        .start_hunt(&HuntOptions {
            signature: Some("Culprit.dll+0001234".into()),
            candidates: HuntCandidates::AllEnabled,
            save: None,
        })
        .unwrap();
    // The culprit is disabled in step 1: the hunt run does not crash, a normal run does.
    let culprit: u32 = st
        .current
        .unwrap()
        .disabled
        .iter()
        .find_map(|m| m.strip_prefix("Mod ").and_then(|n| n.parse().ok()))
        .expect("a numbered mod is disabled in step 1");
    crash_when(&f, &spec, "Culprit.dll+0001234", &[culprit]);
    let st = launch_step(&core, &log, 1);
    assert_eq!(st.current.unwrap().detected, Some(HuntOutcome::NoCrash));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    simulate_cut(&f, "cut before normal play");
    let shared = f.inst.join(r"overwrite\SKSE\Plugins\Shared.json");
    let (core, log) = restart(&f);
    core.timeline_set_ok_min(Duration::ZERO);
    // ИГРАТЬ: the hunt run is settled and put back before the game starts.
    core.launch("Play").unwrap();
    let exited = wait_exited(&log, 1);
    assert_eq!(exited["crashed"], true, "the normal session crashed");
    assert_eq!(fs::read_to_string(&shared).unwrap(), "original shared");
    let st = core.get_hunt().unwrap();
    let cur = st.current.unwrap();
    assert_eq!(
        cur.detected, None,
        "the normal session's crash log is not the hunt step's: {}",
        st.message
    );
    assert!(st.message.contains("DXMod не видел"), "{}", st.message);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}
