//! «Пульс Papyrus» on the fake instance: a fake game (`doryx-probe --papyrus-sim`) writes a
//! growing Papyrus log with a rotation, a load, a stack dump and a save while DXMod follows it;
//! a power cut in the middle (resume / finish from the log); old logs imported once; the logging
//! chain and its changes with backups; the hunter's «save first». Nothing here touches the real
//! build or the owner's My Games.

use super::*;
use crate::api::{
    PapyrusLoggingAction, PapyrusLoggingKind, PulseLaunchedBy, PulseLevel, PulseOutcome,
    PulsePhase, PulseSessionsQuery, PulseSignalId, SaveHealth, TimelineEventKind, TimelineQuery,
};
use doryx_insight::ess::fixture::{Fixture, fixture_save};
use std::io::Write;

const BASE_FT: u64 = 134_077_755_940_000_000;
const MINUTE: u64 = 60 * 10_000_000;

fn save_path(f: &Fake, n: u32) -> PathBuf {
    f.profile.join("saves").join(format!(
        "Save{n}_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000134_202611132206{n:02}_2_1.ess"
    ))
}

fn stuck(n: u32, minute: u64, stuck: u32) -> Fixture {
    Fixture {
        number: n,
        stuck,
        filetime: BASE_FT + minute * MINUTE,
        ..Fixture::default()
    }
}

/// A save with its co-save, its file time `age` ago.
fn put_save(f: &Fake, n: u32, fx: &Fixture, age: Duration) -> PathBuf {
    let p = save_path(f, n);
    write(&p, fixture_save(fx));
    write(&p.with_extension("skse"), format!("co-save of {n}"));
    let t = std::time::SystemTime::now() - age;
    for q in [p.clone(), p.with_extension("skse")] {
        fs::OpenOptions::new().write(true).open(&q).unwrap().set_modified(t).unwrap();
    }
    p
}

fn log_dir(f: &Fake) -> PathBuf {
    f.my_games.join("Logs").join("Script")
}

/// `[11/16/2026 - 05:36:33PM]` of Unix ms.
fn stamp(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap()
        .format("[%m/%d/%Y - %I:%M:%S%p]")
        .to_string()
}

fn now_ms() -> i64 {
    crate::pulse::now_ms()
}

/// The ess scan of «Сейвы» judged every save (the facts cache is filled).
fn facts_settled(core: &Arc<Core>) {
    let t0 = Instant::now();
    loop {
        let list = core.list_save_infos().unwrap();
        if list.iter().all(|s| s.health != SaveHealth::Unknown) {
            return;
        }
        assert!(t0.elapsed() < Duration::from_secs(90), "scan did not finish");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn sessions(core: &Core) -> Vec<crate::api::PulseSessionSummary> {
    core.list_pulse_sessions(&PulseSessionsQuery {
        limit: 50,
        before: None,
    })
    .unwrap()
}

fn wait_sessions(core: &Core, n: usize) -> Vec<crate::api::PulseSessionSummary> {
    let t0 = Instant::now();
    loop {
        let s = sessions(core);
        if s.len() >= n {
            return s;
        }
        assert!(t0.elapsed() < Duration::from_secs(90), "pulse session not written: {s:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn pulse_events(log: &EventLog) -> Vec<Value> {
    lock(log)
        .iter()
        .filter(|(n, _)| n == crate::pulse::EV_PULSE)
        .map(|(_, v)| v.clone())
        .collect()
}

/// Scripts in mods (for the script → mod attribution) and the fake game.
fn pulse_build(f: &Fake, spec: &str) {
    write(&f.mods.join(r"Base Mod\Scripts\onpcmain.pex"), "pex");
    write(&f.mods.join(r"Patch Mod\Scripts\OCollectorMCM.pex"), "pex");
    write(&f.mods.join(r"Patch Mod\Scripts\ocollectorarsenal.pex"), "pex");
    fs::copy(probe_exe(), f.game.join("SkyrimSE.exe")).unwrap();
    let spec_file = f.out.join("papyrus-sim.txt");
    fs::write(&spec_file, spec).unwrap();
    let ini = f.inst.join("ModOrganizer.ini");
    let text = fs::read_to_string(&ini).unwrap();
    let last = "3\\binary=E:/Nowhere/SSEEdit.exe\r\n";
    assert!(text.contains("size=3\r\n") && text.contains(last));
    let args = format!(
        "--out {} --papyrus-sim {} --exit 0",
        q(&f.out.join("game.txt")),
        q(&spec_file)
    );
    let text = text.replace("size=3\r\n", "size=4\r\n").replace(
        last,
        &format!(
            "{last}4\\title=Play Pulse\r\n4\\binary=./Stock Game/SkyrimSE.exe\r\n4\\arguments={}\r\n",
            qs(&args)
        ),
    );
    fs::write(&ini, text).unwrap();
}

#[test]
fn a_game_session_is_followed_through_log_saves_and_dumps() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?})");
    let f = fake_instance("pulse-game");
    let _ = fs::remove_file(f.profile.join(r"saves\save1.ess"));
    // The character's history: a queue growing over three saves, the newest «плохо».
    put_save(&f, 33, &stuck(33, 0, 20), Duration::from_secs(1800));
    put_save(&f, 34, &stuck(34, 10, 40), Duration::from_secs(1200));
    put_save(&f, 35, &stuck(35, 20, 60), Duration::from_secs(600));
    // The save the «game» writes: the queue is still there.
    let fx36 = f.out.join("save36.ess");
    write(&fx36, fixture_save(&stuck(36, 30, 70)));
    write(&f.out.join("save36.skse"), "co-save of 36");
    let s36 = save_path(&f, 36);
    // The previous game's log (yesterday): never this session's.
    let dir = log_dir(&f);
    let old = format!(
        "{} Papyrus log opened (PC)\n{} Cannot open store for class \"Old\", missing file?\n",
        stamp(now_ms() - 86_400_000),
        stamp(now_ms() - 86_400_000)
    );
    write(&dir.join("Papyrus.0.log"), &old);
    let spec = format!(
        "dir|{dir}\n\
         sleep|1500\n\
         rotate\n\
         line|Papyrus log opened (PC)\n\
         line|Update budget: 1.200000ms (Extra tasklet budget: 1.200000ms, Load screen budget: 2000.000000ms)\n\
         line|Memory page: 128 (min) 512 (max) 500000 (max total)\n\
         line|Cannot open store for class \"raf_pantheontrackerstoragescript\", missing file?\n\
         line|Error: Script zbfsexlab cannot be bound to zbfSexLab (01000D14) because the script does not exist or is not currently loaded\n\
         sleep|3200\n\
         burst|30|WARNING: Property CookingRecipe on script MAG_RecipeRead_Script attached to Item {{k}} in container  (000A6C0A) cannot be initialized because the script no longer contains that property\n\
         line|VM is freezing...\n\
         line|VM is frozen\n\
         sleep|1500\n\
         line|VM is thawing...\n\
         line|Error: File \"KaidanNSFW.esp\" does not exist or is not currently loaded.\n\
         raw|stack:\n\
         raw|\\t<unknown self>.Game.GetFormFromFile() - \"<native>\" Line ?\n\
         raw|\\t[KaiOstimCheck (01000D62)].KaiOstimScript.Maintenance() - \"KaiOstimScript.psc\" Line 10\n\
         sleep|4200\n\
         line|Error: Cannot call Is3DLoaded() on a None object, aborting function call\n\
         raw|stack:\n\
         raw|\\t[onpcmainquest (01000D62)].onpcmain.OnUpdate() - \"onpcmain.psc\" Line 120\n\
         line|Error: Cannot call Is3DLoaded() on a None object, aborting function call\n\
         raw|stack:\n\
         raw|\\t[onpcmainquest (01000D62)].onpcmain.OnUpdate() - \"onpcmain.psc\" Line 120\n\
         line|Suspended stack count is over our warning threshold, dumping stacks:\n\
         raw|Dumping stack 0:\n\
         raw|\\tWaiting on other stack for call\n\
         raw|\\t[OCollectorMCM (01000800)].OCollectorMCM.OnConfigManagerReady()\n\
         raw|Dumping stack 1:\n\
         raw|\\tWaiting on other stack for call\n\
         raw|\\t[OCollectorMCM (01000800)].OCollectorMCM.OnConfigManagerReady()\n\
         raw|Dumping stack 2:\n\
         raw|\\tWaiting on latent function\n\
         raw|\\t[ocollectorarsenal (01000801)].ocollectorarsenal.ScanArmor()\n\
         raw|###############Stack Dump Summary Start################\n\
         raw|Event: OCollectorMCM.OnConfigManagerReady, Frequency: 192\n\
         raw|###############Stack Dump Summary End##################\n\
         sleep|600\n\
         line|VM is freezing...\n\
         line|VM is frozen\n\
         copy|{fx}|{s36}\n\
         copy|{fxs}|{s36s}\n\
         line|VM is thawing...\n\
         sleep|5000\n\
         line|[Campfire] after the save\n\
         sleep|400\n",
        dir = dir.display(),
        fx = fx36.display(),
        s36 = s36.display(),
        fxs = f.out.join("save36.skse").display(),
        s36s = s36.with_extension("skse").display(),
    );
    pulse_build(&f, &spec);
    let (core, log) = new_core(&f);
    core.pulse_test_enable();
    lock(&core.pulse.test_hooks).post_load_secs = Some(2);
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    core.timeline_set_ok_min(Duration::ZERO);
    facts_settled(&core);
    // The previous game's log is imported once, as a game DXMod did not follow.
    let before = wait_sessions(&core, 1);
    assert_eq!((before[0].launched_by, before[0].lines), (PulseLaunchedBy::Other, 2));

    // Before the game: the newest save is «плохо» and its queue grew over three saves.
    let idle = core.get_pulse().unwrap();
    assert_eq!(idle.phase, PulsePhase::Idle);
    assert_eq!(idle.level, PulseLevel::Overloaded, "{idle:?}");
    assert_eq!(idle.level_source, Some(crate::api::PulseLevelSource::Save));
    let bad = idle.signals.iter().find(|s| s.id == PulseSignalId::SaveBad).expect("save-bad before the game");
    assert!(bad.detail.contains("В сейве «Save35» 61 зависший стек (OCollectorMCM.OnConfigManagerReady ×60"), "{}", bad.detail);
    assert!(bad.detail.contains("мод «Patch Mod»"), "{}", bad.detail);
    let growth = idle.signals.iter().find(|s| s.id == PulseSignalId::QueueGrowth).expect("queue-growth");
    assert!(growth.detail.contains("×20 → ×60"), "{}", growth.detail);

    let t0 = Instant::now();
    core.launch("Play Pulse").unwrap();
    // The game's pid and start time are in live.json while it runs (a restarted DXMod resumes).
    let live = f.inst.join(r"dxmod\pulse\live.json");
    let t1 = Instant::now();
    loop {
        let lf: Option<crate::pulse::store::LiveFile> =
            fs::read(&live).ok().and_then(|d| serde_json::from_slice(&d).ok());
        if lf.as_ref().is_some_and(|l| l.pid.is_some() && l.pid_created_ms.is_some()) {
            break;
        }
        assert!(t1.elapsed() < Duration::from_secs(20), "no pid in live.json: {lf:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
    wait_exited(&log, 1);
    let list = {
        let t = Instant::now();
        loop {
            let l = sessions(&core);
            if l.iter().any(|s| s.timeline_event_id.is_some()) {
                break l;
            }
            assert!(t.elapsed() < Duration::from_secs(90), "the game's pulse session not written");
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    assert_eq!(list.len(), 2, "the game's session and the imported old log, nothing twice");
    let secs = t0.elapsed().as_secs_f64();
    let report = fs::read_to_string(f.out.join("game.txt")).unwrap();
    assert!(report.contains("PAPYRUS_ROTATED\ttrue"), "{report}");
    assert!(report.contains("PAPYRUS_COPY\t"), "{report}");

    // The session = the timeline game event.
    let game = core
        .list_timeline(&TimelineQuery { limit: 50, before: None })
        .unwrap()
        .into_iter()
        .find(|e| e.kind == TimelineEventKind::Game)
        .unwrap();
    let s = &list[0];
    assert_eq!(s.id, game.id);
    assert_eq!(s.timeline_event_id.as_deref(), Some(game.id.as_str()));
    assert_eq!(s.launched_by, PulseLaunchedBy::Dxmod);
    assert_eq!(s.profile.as_deref(), Some("Default"));
    assert_eq!(s.outcome, PulseOutcome::Ok, "{s:?}");
    assert_eq!(s.loads, 1);
    assert!(s.saves >= 1);
    assert_eq!(s.dumps, 3);
    assert_eq!(s.level, PulseLevel::Overloaded);
    assert!(s.log_archived);
    assert!(s.error_count >= 2, "{s:?}");
    assert_eq!(
        s.lines,
        5 + 30 + 3 + 1 + 2 + 1 + 3 + 1,
        "only this session's log (the old one was rotated away, never read): {s:?}"
    );
    let top = s.top_holder.as_ref().unwrap();
    assert_eq!((top.script.as_str(), top.event.as_deref()), ("OCollectorMCM", Some("OnConfigManagerReady")));
    assert_eq!(top.r#mod.as_deref(), Some("Patch Mod"));
    assert_eq!(s.max_suspended, Some(71), "70 in the queue + 1 other suspended stack of the fixture");

    // The detail: phases, holders, errors with mod and plugin, snapshots, signals.
    let d = core.get_pulse_session(&s.id).unwrap();
    assert_eq!(d.load_noise.len(), 1);
    assert!(
        (33..=34).contains(&d.load_noise[0].entries),
        "the burst, freeze, frozen, thaw (and an entry of the thaw's second): {:?}",
        d.load_noise
    );
    assert!((d.holders[0].dump_share - 0.667).abs() < 0.01, "{:?}", d.holders[0]);
    assert_eq!(d.holders[0].suspended, Some(70));
    let onpc = d.errors.iter().find(|e| e.script == "onpcmain").expect("onpcmain in play");
    assert_eq!(onpc.errors, 2);
    assert_eq!(onpc.r#mod.as_deref(), Some("Base Mod"));
    assert_eq!(onpc.plugin.as_deref(), Some("BaseMod.esm"), "FormID 01… → load order slot 1");
    let snap = d.snapshots.iter().find(|x| x.file == s36.display().to_string()).expect("Save36 snapshot");
    assert_eq!(snap.health, SaveHealth::Bad);
    assert_eq!(snap.top.as_ref().unwrap().script, "OCollectorMCM");
    let ids: Vec<PulseSignalId> = d.signals.iter().map(|x| x.id).collect();
    for want in [
        PulseSignalId::StackDumps,
        PulseSignalId::DominantEvent,
        PulseSignalId::SavedOverloaded,
        PulseSignalId::SaveBad,
        PulseSignalId::QueueGrowth,
        PulseSignalId::LoadNoise,
    ] {
        assert!(ids.contains(&want), "{want:?} missing: {ids:?}");
    }
    let dumps = d.signals.iter().find(|x| x.id == PulseSignalId::StackDumps).unwrap();
    assert!(dumps.detail.starts_with("Papyrus перегружен: движок скриптов 3 раза сбросил"), "{}", dumps.detail);
    assert!(!d.signals.iter().any(|x| x.detail.contains("вылет скоро") || x.detail.contains("вылет через")));
    let growth = d.signals.iter().find(|x| x.id == PulseSignalId::QueueGrowth).unwrap();
    assert!(growth.detail.contains("×20 → ×70"), "{}", growth.detail);
    assert!(d.minutes.iter().any(|m| m.marks.contains(&crate::api::PulseMark::Load)));

    // Live: the phases the UI saw, at most 2 events a second, the end. The `ended` event comes a
    // moment after the session's line (the timeline badge is written in between).
    let t2 = Instant::now();
    while !pulse_events(&log).iter().any(|v| v["phase"] == "ended") && t2.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let events = pulse_events(&log);
    let phases: Vec<String> = events.iter().map(|v| v["phase"].as_str().unwrap_or("").to_string()).collect();
    for want in ["waiting-log", "main-menu", "loading", "playing", "ended"] {
        assert!(phases.iter().any(|p| p == want), "phase {want} never sent: {phases:?}");
    }
    assert!(
        (events.len() as f64) <= secs * 2.0 + 2.0,
        "{} pulse events in {secs:.1} s",
        events.len()
    );
    assert_eq!(events.last().unwrap()["phase"], "ended");
    assert!(events.iter().all(|v| v["sessionId"].is_null() || v["sessionId"] == game.id.as_str()));
    let ended = core.get_pulse().unwrap();
    assert_eq!(ended.phase, PulsePhase::Ended);

    // The timeline event carries the badge; the archived log is the log byte for byte.
    let game = core
        .list_timeline(&TimelineQuery { limit: 50, before: None })
        .unwrap()
        .into_iter()
        .find(|e| e.id == game.id)
        .unwrap();
    let badge = game.game.unwrap().pulse.expect("timeline badge");
    assert_eq!((badge.session_id.as_str(), badge.dumps, badge.level), (s.id.as_str(), 3, PulseLevel::Overloaded));
    assert_eq!(badge.top_holder.as_deref(), Some("OCollectorMCM.OnConfigManagerReady (Patch Mod)"));
    let unpacked = core.pulse_unpack_log(&s.id).unwrap();
    assert_eq!(fs::read(&unpacked).unwrap(), fs::read(dir.join("Papyrus.0.log")).unwrap());
    assert!(dir.join("Papyrus.1.log").is_file(), "the old log was rotated by the game");
    let pdir = f.inst.join(r"dxmod\pulse");
    assert!(!pdir.join("live.json").exists());
    assert!(pdir.join("sessions.jsonl").is_file());
    // DXMod never wrote into Logs\Script.
    let names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
}

#[test]
fn a_power_cut_mid_session_resumes_the_tail_or_finishes_from_the_log() {
    let f = fake_instance("pulse-cut");
    let dir = log_dir(&f);
    fs::create_dir_all(&dir).unwrap();
    let me = std::process::id();
    let started = now_ms() - 10_000;
    let mut text = format!("{} Papyrus log opened (PC)\n", stamp(now_ms() - 5_000));
    for k in 0..5 {
        text += &format!("{} Cannot open store for class \"S{k}\", missing file?\n", stamp(now_ms() - 4_000));
    }
    fs::write(dir.join("Papyrus.0.log"), &text).unwrap();

    let start_core = |alive: Option<u32>| {
        let (sink, log) = recorder();
        let core = Core::new(options(&f), sink);
        core.pulse_test_enable();
        lock(&core.pulse.test_hooks).alive_pid = alive;
        core.startup();
        core.wait_ready();
        if core.get_instance().unwrap().is_none() {
            core.open_instance(&f.inst.display().to_string()).unwrap();
        }
        (core, log)
    };
    // 1. A session follows the «game» (this test process).
    let (core, _log) = start_core(None);
    core.pulse_test_start_other(me, started);
    let t0 = Instant::now();
    while core.pulse_test_entries() != Some(6) {
        assert!(t0.elapsed() < Duration::from_secs(20), "not read: {:?}", core.pulse_test_entries());
        std::thread::sleep(Duration::from_millis(50));
    }
    let live = f.inst.join(r"dxmod\pulse\live.json");
    let t0 = Instant::now();
    while !fs::read_to_string(&live).is_ok_and(|t| t.contains("\"offset\":") && !t.contains("\"offset\":0,")) {
        assert!(t0.elapsed() < Duration::from_secs(20), "live.json not written");
        std::thread::sleep(Duration::from_millis(50));
    }
    // 2. Power cut: DXMod is gone without finishing; the game writes on.
    drop(core);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(live.is_file());
    let mut more = String::new();
    for _ in 0..4 {
        more += &format!(
            "{} Suspended stack count is over our warning threshold, dumping stacks:\nDumping stack 0:\n\t[x (FE000801)].Busy.OnUpdate()\n",
            stamp(now_ms())
        );
    }
    fs::OpenOptions::new()
        .append(true)
        .open(dir.join("Papyrus.0.log"))
        .unwrap()
        .write_all(more.as_bytes())
        .unwrap();
    // 3. DXMod again while the game still runs: the tail resumes (the whole log, once).
    let (core, log) = start_core(Some(me));
    let t0 = Instant::now();
    while core.pulse_test_entries() != Some(10) {
        assert!(t0.elapsed() < Duration::from_secs(20), "not resumed: {:?}", core.pulse_test_entries());
        std::thread::sleep(Duration::from_millis(50));
    }
    let st = core.get_pulse().unwrap();
    assert_eq!(st.launched_by, Some(PulseLaunchedBy::Other));
    assert_eq!(st.level, PulseLevel::Overloaded);
    assert!(st.message.contains("Papyrus перегружен") || st.phase != PulsePhase::Playing, "{}", st.message);
    let id = st.session_id.clone().unwrap();
    assert!(id.starts_with("log:"), "{id}");
    core.pulse_test_end();
    assert!(core.pulse_test_wait_idle(Duration::from_secs(40)));
    let list = sessions(&core);
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].id.as_str(), list[0].lines, list[0].dumps), (id.as_str(), 10, 4));
    assert!(list[0].log_archived);
    assert!(!live.exists());
    assert!(pulse_events(&log).iter().any(|v| v["phase"] == "ended"));
    drop(core);

    // 4. A cut whose game is gone too: the session is finished from the log as it is.
    let text2 = format!(
        "{} Papyrus log opened (PC)\n{} Error: Cannot call Clear() on a None object, aborting function call\nstack:\n\t[q (01000D62)].Q.OnUpdate() - \"q.psc\" Line 1\n",
        stamp(now_ms()),
        stamp(now_ms())
    );
    std::fs::rename(dir.join("Papyrus.0.log"), dir.join("Papyrus.1.log")).unwrap();
    fs::write(dir.join("Papyrus.0.log"), &text2).unwrap();
    // The tail state the cut left: this log, a pid that is not alive any more.
    let lf = crate::pulse::store::LiveFile {
        id: None,
        timeline_event_id: None,
        instance: f.inst.display().to_string(),
        profile: None,
        hunt_step: None,
        launched_by: PulseLaunchedBy::Other,
        started_ms: now_ms() - 2_000,
        pid: Some(4_000_000_000),
        pid_created_ms: None,
        log_dir: dir.display().to_string(),
        saves_dir: Some(f.profile.join("saves").display().to_string()),
        identity: crate::pulse::tail::identity_of(&dir.join("Papyrus.0.log")).unwrap(),
        offset: 40,
        entries: 1,
        dumps: 0,
        phase: "MainMenu".into(),
        snapshots: Vec::new(),
        full: Vec::new(),
        light: Vec::new(),
        updated_ms: now_ms(),
    };
    crate::pulse::store::write_live(&f.inst.join("dxmod").join("pulse"), &lf).unwrap();
    let (core, _log) = start_core(None);
    let t0 = Instant::now();
    while sessions(&core).len() < 2 {
        assert!(t0.elapsed() < Duration::from_secs(40), "not finished from the log");
        std::thread::sleep(Duration::from_millis(100));
    }
    let list = sessions(&core);
    assert_eq!((list[0].lines, list[0].launched_by), (2, PulseLaunchedBy::Other));
    assert!(list[0].log_archived);
    assert!(!live.exists());
    // Reopening imports nothing twice (both logs are archived with their sessions).
    drop(core);
    let (core, _log) = start_core(None);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(sessions(&core).len(), 2);
}

#[test]
fn earlier_logs_are_imported_once_with_their_numbers() {
    let f = fake_instance("pulse-import");
    let dir = log_dir(&f);
    fs::create_dir_all(&dir).unwrap();
    let t = now_ms() - 3_600_000;
    let mut text = format!("{} Papyrus log opened (PC)\n", stamp(t));
    text += &format!("{} Cannot open store for class \"A\", missing file?\n", stamp(t + 1000));
    text += &format!("{} VM is freezing...\n{} VM is frozen\n{} VM is thawing...\n", stamp(t + 60_000), stamp(t + 60_000), stamp(t + 70_000));
    for k in 0..3 {
        text += &format!(
            "{} Error: Cannot call Is3DLoaded() on a None object, aborting function call\nstack:\n\t[onpcmainquest (01000D62)].onpcmain.OnUpdate() - \"onpcmain.psc\" Line 120\n",
            stamp(t + 100_000 + k * 30_000)
        );
    }
    fs::write(dir.join("Papyrus.1.log"), &text).unwrap();
    let (core, _log) = new_core(&f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    let list = wait_sessions(&core, 1);
    assert_eq!(list.len(), 1);
    let s = &list[0];
    assert_eq!(s.launched_by, PulseLaunchedBy::Other);
    assert!(s.id.starts_with("log:"));
    assert_eq!((s.lines, s.loads, s.error_count), (8, 1, 3));
    assert!(s.log_archived);
    let d = core.get_pulse_session(&s.id).unwrap();
    assert_eq!(d.errors[0].script, "onpcmain");
    assert_eq!(d.errors[0].plugin.as_deref(), Some("BaseMod.esm"));
    // Opening again: nothing new.
    core.open_instance(&f.inst.display().to_string()).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(sessions(&core).len(), 1);
    assert!(core.get_pulse_session("nope").is_err());
}

/// LotD's INI turns the log on, as in the owner's build (design §1.8).
fn lotd(f: &Fake) {
    write(
        &f.mods.join(r"Legacy of the Dragonborn\LegacyoftheDragonborn.esm"),
        tes4(true, false, &["Skyrim.esm"]),
    );
    write(
        &f.mods.join(r"Legacy of the Dragonborn\LegacyoftheDragonborn.ini"),
        "[Papyrus]\r\nbEnableLogging=1\r\nbEnableProfiling=0\r\nbEnableTrace=1\r\nbLoadDebugInformation=0\r\nfPostLoadUpdateTimeMS=2000",
    );
    write(&f.mods.join(r"Papyrus Tweaks\SKSE\Plugins\PapyrusTweaks.dll"), "dll");
    write(
        &f.mods.join(r"Papyrus Tweaks\SKSE\Plugins\PapyrusTweaks.ini"),
        "[VM Tweaks]\r\niStackDumpTimeoutMS = 15000\r\nbEnableDebugInformation = true\r\n[Logging Tweaks]\r\nbSummarizeStackDumps = true\r\n",
    );
    let ml = fs::read_to_string(f.profile.join("modlist.txt")).unwrap();
    let ml = ml.replace(
        "+Tools Mod\r\n",
        "+Tools Mod\r\n+Papyrus Tweaks\r\n+Legacy of the Dragonborn\r\n",
    );
    fs::write(f.profile.join("modlist.txt"), ml).unwrap();
    let pl = fs::read_to_string(f.profile.join("plugins.txt")).unwrap();
    fs::write(f.profile.join("plugins.txt"), pl + "*LegacyoftheDragonborn.esm\r\n").unwrap();
    let lo = fs::read_to_string(f.profile.join("loadorder.txt")).unwrap();
    fs::write(f.profile.join("loadorder.txt"), lo + "LegacyoftheDragonborn.esm\r\n").unwrap();
    write(
        &f.profile.join("Skyrim.ini"),
        "[General]\r\nsLanguage=RUSSIAN\r\n\r\n[Papyrus]\r\nbEnableLogging=0\r\nbEnableTrace=0\r\nbEnableProfiling=0\r\n",
    );
    write(
        &f.profile.join("SkyrimCustom.ini"),
        "[Display]\r\nfGamma=1.0\r\n\r\n[Papyrus]\r\nbEnableLogging=0\r\nbEnableTrace=0\r\n",
    );
}

#[test]
fn logging_is_decided_by_the_plugin_ini_and_turned_off_through_an_override_mod() {
    // No fake game of another test may run: a running game blocks the change.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("pulse-logging");
    lotd(&f);
    let lotd_ini = f.mods.join(r"Legacy of the Dragonborn\LegacyoftheDragonborn.ini");
    let lotd_before = fs::read(&lotd_ini).unwrap();
    let (core, _log) = open(&f);
    let l = core.get_papyrus_logging().unwrap();
    assert_eq!((l.logging, l.trace, l.debug_info), (Some(true), Some(true), Some(true)));
    assert_eq!(
        l.decided_by.as_deref(),
        Some("мод «Legacy of the Dragonborn» (LegacyoftheDragonborn.ini)")
    );
    let kinds: Vec<PapyrusLoggingKind> = l.chain.iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        [
            PapyrusLoggingKind::Profile,
            PapyrusLoggingKind::Profile,
            PapyrusLoggingKind::PluginIni,
            PapyrusLoggingKind::PapyrusTweaks
        ]
    );
    assert!(l.note.starts_with(
        "Журнал Papyrus включает мод «Legacy of the Dragonborn» своим файлом LegacyoftheDragonborn.ini. \
         Настройка в Skyrim.ini профиля на него не влияет"
    ), "{}", l.note);
    assert_eq!(l.chain[3].values.get("iStackDumpTimeoutMS").map(String::as_str), Some("15000"));
    assert!(l.log_dir.unwrap().ends_with(r"Logs\Script"));

    // Busy (a launch is being prepared): refused, nothing written.
    assert!(core.events.try_begin_launch("test"));
    let plan = core.plan_papyrus_logging(false, None).unwrap();
    assert!(plan.blocked.is_some());
    assert!(core.set_papyrus_logging(false, None).is_err());
    core.events.set_game(GameState::Idle);

    // Off: a copy of LotD's INI in DXMod's own mod at the top; LotD's file is not touched.
    let plan = core.plan_papyrus_logging(false, Some(false)).unwrap();
    assert_eq!(plan.action, PapyrusLoggingAction::OverrideMod);
    assert!(plan.blocked.is_none(), "{plan:?}");
    let ours = f
        .mods
        .join(crate::pulse::logging::OVERRIDE_MOD)
        .join("LegacyoftheDragonborn.ini");
    assert_eq!(plan.file.as_deref(), Some(ours.display().to_string().as_str()));
    let l = core.set_papyrus_logging(false, Some(false)).unwrap();
    assert_eq!((l.logging, l.trace), (Some(false), Some(false)));
    assert_eq!(
        l.decided_by.as_deref(),
        Some("мод «DXMod — настройки Papyrus» (LegacyoftheDragonborn.ini)")
    );
    assert_eq!(fs::read(&lotd_ini).unwrap(), lotd_before, "LotD's own file never changes");
    assert_eq!(
        fs::read_to_string(&ours).unwrap(),
        "[Papyrus]\r\nbEnableLogging=0\r\nbEnableProfiling=0\r\nbEnableTrace=0\r\nbLoadDebugInformation=0\r\nfPostLoadUpdateTimeMS=2000"
    );
    let ml = fs::read_to_string(f.profile.join("modlist.txt")).unwrap();
    let first = ml.lines().find(|l| !l.starts_with('#')).unwrap();
    assert_eq!(first, "+DXMod — настройки Papyrus", "top priority, enabled");
    let titles: Vec<String> = core
        .list_timeline(&TimelineQuery { limit: 50, before: None })
        .unwrap()
        .into_iter()
        .map(|e| e.title)
        .collect();
    assert!(
        titles.iter().any(|t| t == "Журнал Papyrus выключен, трассировка выключена через мод «DXMod — настройки Papyrus»"),
        "{titles:?}"
    );
    // On again: DXMod's own copy changes (still not LotD's).
    let plan = core.plan_papyrus_logging(true, None).unwrap();
    assert_eq!(plan.action, PapyrusLoggingAction::OverrideMod);
    let l = core.set_papyrus_logging(true, None).unwrap();
    assert_eq!((l.logging, l.trace), (Some(true), Some(false)));
    assert_eq!(fs::read(&lotd_ini).unwrap(), lotd_before);
    // Already so: nothing.
    assert_eq!(core.plan_papyrus_logging(true, None).unwrap().action, PapyrusLoggingAction::Nothing);
    // bEnableProfiling is never touched.
    assert!(fs::read_to_string(&ours).unwrap().contains("bEnableProfiling=0"));
}

#[test]
fn logging_in_the_profile_ini_and_in_my_games_with_backups() {
    let _g = lock(&PROCESS_TESTS);
    // Profile INIs (LocalSettings): SkyrimCustom.ini, keys only, line ends kept.
    let f = fake_instance("pulse-logging-ini");
    let custom = "\u{feff}[Display]\r\nfGamma=1.0\r\n\r\n[Papyrus]\r\n; comment\r\nbEnableLogging = 0\r\n";
    write(&f.profile.join("SkyrimCustom.ini"), custom);
    let (core, _log) = open(&f);
    let l = core.get_papyrus_logging().unwrap();
    assert_eq!(l.logging, Some(false));
    assert!(l.note.starts_with("Журнал Papyrus выключен"), "{}", l.note);
    let plan = core.plan_papyrus_logging(true, None).unwrap();
    assert_eq!(plan.action, PapyrusLoggingAction::ProfileIni);
    let l = core.set_papyrus_logging(true, None).unwrap();
    assert_eq!(l.logging, Some(true));
    assert_eq!(
        fs::read_to_string(f.profile.join("SkyrimCustom.ini")).unwrap(),
        "\u{feff}[Display]\r\nfGamma=1.0\r\n\r\n[Papyrus]\r\n; comment\r\nbEnableLogging = 1\r\n"
    );
    let ev = core
        .list_timeline(&TimelineQuery { limit: 50, before: None })
        .unwrap()
        .into_iter()
        .find(|e| e.title == "Журнал Papyrus включён (SkyrimCustom.ini профиля)")
        .expect("timeline event");
    assert!(ev.snapshot_id.is_some(), "the profile INIs are in the snapshot");
    let backups: Vec<PathBuf> = fs::read_dir(f.inst.join(r"dxmod\backups"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("SkyrimCustom.ini").is_file())
        .collect();
    assert!(
        backups.iter().any(|b| fs::read_to_string(b.join("SkyrimCustom.ini")).unwrap() == custom),
        "the old SkyrimCustom.ini is in a profile backup"
    );
    drop(core);

    // My Games (no LocalSettings): a copy in dxmod\backups\ini\<time>\ first, a timeline note.
    let g = fake_instance("pulse-logging-mygames");
    write(
        &g.profile.join("settings.ini"),
        "[General]\r\nLocalSaves=true\r\nLocalSettings=false\r\n",
    );
    let mg = "[Papyrus]\nbEnableLogging=0\n";
    write(&g.my_games.join("SkyrimCustom.ini"), mg);
    let (core, _log) = open(&g);
    let plan = core.plan_papyrus_logging(true, None).unwrap();
    assert_eq!(plan.action, PapyrusLoggingAction::MyGamesIni);
    assert!(plan.backup.as_deref().unwrap().contains(r"dxmod\backups\ini"));
    core.set_papyrus_logging(true, None).unwrap();
    assert_eq!(fs::read_to_string(g.my_games.join("SkyrimCustom.ini")).unwrap(), "[Papyrus]\nbEnableLogging=1\n");
    let ini = g.inst.join(r"dxmod\backups\ini");
    let copy = fs::read_dir(&ini).unwrap().flatten().next().unwrap().path().join("SkyrimCustom.ini");
    assert_eq!(fs::read_to_string(copy).unwrap(), mg);
    assert!(
        core.list_timeline(&TimelineQuery { limit: 50, before: None })
            .unwrap()
            .iter()
            .any(|e| e.title == "Журнал Papyrus включён (SkyrimCustom.ini в «Документах»)")
    );
}

#[test]
fn the_hunter_says_save_first_for_an_overload_crash_on_a_bad_save() {
    let f = fake_instance("pulse-hunter");
    let _ = fs::remove_file(f.profile.join(r"saves\save1.ess"));
    put_save(&f, 35, &stuck(35, 20, 60), Duration::from_secs(600));
    let crash = "CRASH TIME: 2030-01-01 00:07:22\n\
Skyrim SSE v1.6.1170\n\
CrashLoggerSSE v1-27-0-0 Oct 25 2026 06:20:14\n\
\n\
Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FFC759CD626 skse64_1_6_1170.dll+005D626\tmov r15, [rax+0x18]\n\
\n\
POSSIBLE RELEVANT OBJECTS:\n\
\tR12: (BSScript::Internal::VirtualMachine*)\n\
\tRSP+1A8: (SaveStorageWrapper*)\n\
\n\
CALL STACK ([P]robable / [S]tack scan):\n\
\t[ 0][P] 0x7FFC759CD626       skse64_1_6_1170.dll+005D626\n\
\n\
REGISTERS:\n\
\tR12 0x2FEA223E100      (BSScript::Internal::VirtualMachine*)\n\
\t\tOverstressed: true\n\
\t\tFreeze State: kFrozen\n\
\t\tRunning Stacks Count: 215\n\
\n\
PLUGINS:\n\
\t[ 0]     Skyrim.esm\n";
    write(&f.my_games.join(r"SKSE\crash-2030-01-01-00-07-22.log"), crash);
    let (core, _log) = open(&f);
    facts_settled(&core);
    let reports = core.list_crash_reports().unwrap();
    assert!(reports[0].papyrus_overload);
    let groups = core.get_crash_groups().unwrap();
    let cause = groups[0].probable_cause.clone().unwrap();
    assert!(cause.starts_with(crate::crashes::SAVE_FIRST), "{cause}");
    assert!(cause.contains("Перегрузка Papyrus при сохранении"), "{cause}");
    // A calm save before it: the usual cause only.
    drop(core);
    let g = fake_instance("pulse-hunter-calm");
    let _ = fs::remove_file(g.profile.join(r"saves\save1.ess"));
    put_save(
        &g,
        36,
        &Fixture {
            stuck: 0,
            collector_running: false,
            undefined_instances: 0,
            ..stuck(36, 30, 0)
        },
        Duration::from_secs(600),
    );
    write(&g.my_games.join(r"SKSE\crash-2030-01-01-00-07-22.log"), crash);
    let (core, _log) = open(&g);
    facts_settled(&core);
    let groups = core.get_crash_groups().unwrap();
    assert!(!groups[0].probable_cause.clone().unwrap().starts_with(crate::crashes::SAVE_FIRST));
}

// ------------------------------------------------------------------ binding, repair, races

/// A timeline game event written straight into the fake instance's log.
fn game_event(f: &Fake, id: &str, started_ms: i64, duration_ms: u64, outcome: crate::api::GameOutcome, hunt: Option<u32>) {
    use crate::timeline::model::{EventRec, GameRec, LogRecord};
    let store = crate::timeline::store::Store::new(f.inst.join("dxmod").join("timeline"));
    store
        .append(&LogRecord::Event(EventRec {
            id: id.into(),
            ms: started_ms,
            at: crate::pulse::iso(started_ms),
            kind: TimelineEventKind::Game,
            title: "Игра".into(),
            detail: None,
            profile: "Default".into(),
            snapshot: None,
            game: Some(GameRec {
                exe: "Play".into(),
                started_ms,
                duration_ms: Some(duration_ms),
                outcome,
                crash_log: None,
                exit_code: Some(0),
                game_seen: Some(true),
                launch_snapshot: None,
                crash_dir: None,
                hunt_step: hunt,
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
}

/// A small Papyrus log that opened at `opened_ms`.
fn small_log(opened_ms: i64, script: &str) -> String {
    format!(
        "{} Papyrus log opened (PC)\n{} Cannot open store for class \"{script}\", missing file?\n",
        stamp(opened_ms),
        stamp(opened_ms + 1_000)
    )
}

fn game_badge(core: &Core, id: &str) -> Option<crate::api::PulseBadge> {
    core.timeline_all_events()
        .into_iter()
        .find(|e| e.id == id)
        .and_then(|e| e.game)
        .and_then(|g| g.pulse)
}

fn span(id: &str, start: i64, end: Option<i64>, outcome: crate::api::GameOutcome) -> crate::timeline::GameSpan {
    crate::timeline::GameSpan {
        id: id.into(),
        profile: "Default".into(),
        started_ms: start,
        ended_ms: end,
        outcome,
        crash_log: None,
        launch_snapshot: None,
        hunt_step: None,
        try_on: None,
    }
}

#[test]
fn a_log_belongs_to_the_game_that_ran_when_it_opened() {
    use crate::api::GameOutcome as O;
    // The owner's 16.11: a failed Steam launch 17:29:31 → 17:34:23, the real one 17:35:02 →
    // 17:43:30; the log opened 17:36:33.
    let t = |h: u32, m: u32, s: u32| doryx_insight::papyrus_log::naive_secs(2026, 11, 16, h, m, s) * 1000;
    let spans = vec![
        span("ev-fail", t(17, 29, 31), Some(t(17, 29, 31) + 291_570), O::Unknown),
        span("ev-real", t(17, 35, 2), Some(t(17, 43, 30)), O::Ok),
    ];
    assert_eq!(crate::pulse::bind_span(&spans, t(17, 36, 33)).map(|g| g.id.as_str()), Some("ev-real"));
    // MO2 a few minutes after DXMod's game: no DXMod game ran then.
    assert!(crate::pulse::bind_span(&spans, t(17, 47, 0)).is_none());
    assert!(crate::pulse::bind_span(&spans, t(17, 43, 40)).is_none(), "ended more than 5 s before");
    // Inside the slack at both ends.
    assert_eq!(crate::pulse::bind_span(&spans, t(17, 34, 58)).map(|g| g.id.as_str()), Some("ev-real"));
    assert_eq!(crate::pulse::bind_span(&spans, t(17, 34, 26)).map(|g| g.id.as_str()), Some("ev-fail"));
    // A game without an end only while it is running.
    let open = vec![span("ev-old", t(10, 0, 0), None, O::Unknown), span("ev-now", t(17, 0, 0), None, O::Running)];
    assert_eq!(crate::pulse::bind_span(&open, t(17, 2, 0)).map(|g| g.id.as_str()), Some("ev-now"));
    assert!(crate::pulse::bind_span(&open[..1], t(17, 2, 0)).is_none());
}

#[test]
fn imports_bind_by_the_window_and_a_wrong_binding_is_repaired_once() {
    use crate::api::GameOutcome as O;
    let f = fake_instance("pulse-bind");
    let base = now_ms() - 3 * 3_600_000;
    let (fail_start, real_start) = (base, base + 331_000);
    // The failed Steam launch, the real game, a hunt step later, then a game started from MO2.
    game_event(&f, "ev-fail", fail_start, 291_570, O::Unknown, None);
    game_event(&f, "ev-real", real_start, 508_000, O::Ok, None);
    game_event(&f, "ev-hunt", base + 1_800_000, 300_000, O::Ok, Some(2));
    let dir = log_dir(&f);
    fs::create_dir_all(&dir).unwrap();
    let real_open = real_start + 91_000;
    let hunt_open = base + 1_800_000 + 90_000;
    let mo2_open = real_start + 508_000 + 420_000;
    fs::write(dir.join("Papyrus.3.log"), small_log(real_open, "Real")).unwrap();
    fs::write(dir.join("Papyrus.2.log"), small_log(mo2_open, "Mo2")).unwrap();
    fs::write(dir.join("Papyrus.1.log"), small_log(hunt_open, "Hunt")).unwrap();
    let (core, _log) = new_core(&f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    let list = wait_sessions(&core, 3);
    let by_key = |script: &str| {
        list.iter()
            .find(|s| core.get_pulse_session(&s.id).unwrap().summary.lines == 2 && {
                let d = core.pulse_unpack_log(&s.id).unwrap();
                fs::read_to_string(d).unwrap().contains(script)
            })
            .cloned()
            .unwrap()
    };
    let real = by_key("Real");
    assert_eq!((real.id.as_str(), real.timeline_event_id.as_deref()), ("ev-real", Some("ev-real")));
    let mo2 = by_key("Mo2");
    assert_eq!((mo2.launched_by, mo2.timeline_event_id.as_deref()), (PulseLaunchedBy::Other, None));
    let hunt = by_key("Hunt");
    assert_eq!(hunt.timeline_event_id.as_deref(), Some("ev-hunt"));
    assert!(game_badge(&core, "ev-fail").is_none(), "the failed launch never gets the badge");
    assert_eq!(game_badge(&core, "ev-real").unwrap().session_id, "ev-real");
    // The hunt step's session keeps its step: never «прошлая игра» of the real profile.
    let pdir = f.inst.join(r"dxmod\pulse");
    let stored = crate::pulse::store::read_sessions(&pdir);
    assert_eq!(stored.iter().find(|s| s.summary.id == "ev-hunt").unwrap().hunt_step, Some(2));
    drop(core);

    // What the import of 16.11 left: the 17:36 log bound to the failed launch, its badge there.
    let mut wrong = stored.clone();
    let i = wrong.iter().position(|s| s.summary.id == "ev-real").unwrap();
    wrong[i].summary.id = "ev-fail".into();
    wrong[i].summary.timeline_event_id = Some("ev-fail".into());
    wrong[i].started_ms = fail_start;
    wrong[i].summary.started_at = crate::pulse::iso(fail_start);
    let fail_end = fail_start + 291_570;
    wrong[i].ended_ms = Some(fail_end);
    wrong[i].summary.ended_at = Some(crate::pulse::iso(fail_end));
    // …and an empty session of a «game outside DXMod» (a fake SkyrimSE.exe of another program).
    let mut junk = wrong[i].clone();
    junk.summary.id = "other:2026-11-16T22:52:53+02:00".into();
    junk.summary.timeline_event_id = None;
    junk.summary.launched_by = PulseLaunchedBy::Other;
    junk.summary.lines = 0;
    junk.summary.max_suspended = None;
    junk.log_key = None;
    junk.folder = "other_junk".into();
    fs::create_dir_all(pdir.join(r"sessions\other_junk")).unwrap();
    fs::write(pdir.join(r"sessions\other_junk\detail.json"), "{}").unwrap();
    wrong.push(junk);
    crate::pulse::store::rewrite_sessions(&pdir, &wrong).unwrap();
    let folder = wrong[i].folder.clone();
    let mut d = crate::pulse::store::read_detail(&pdir, &folder).unwrap();
    d.detail.summary = wrong[i].summary.clone();
    crate::pulse::store::write_detail(&pdir, &folder, &d).unwrap();
    {
        let (core, _log) = new_core(&f);
        core.open_instance(&f.inst.display().to_string()).unwrap();
        let inst = core.with_session(|s| Ok(s.instance.clone())).unwrap();
        assert!(core.timeline_set_game_pulse(&inst, "ev-real", None));
        assert!(core.timeline_set_game_pulse(&inst, "ev-fail", Some(crate::pulse::badge_of(&wrong[i]))));
        assert_eq!(game_badge(&core, "ev-fail").unwrap().session_id, "ev-fail");
    }
    let events = f.inst.join(r"dxmod\timeline\events.jsonl");
    // The next start repairs it.
    let (core, _log) = new_core(&f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    let t0 = Instant::now();
    while !sessions(&core).iter().any(|s| s.id == "ev-real") {
        assert!(t0.elapsed() < Duration::from_secs(30), "not repaired: {:?}", sessions(&core));
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(500));
    let fixed = crate::pulse::store::read_sessions(&pdir);
    assert_eq!(fixed.len(), 3, "nothing imported twice, the empty one gone: {fixed:?}");
    assert!(!pdir.join(r"sessions\other_junk").exists(), "its folder too");
    let s = fixed.iter().find(|s| s.summary.id == "ev-real").unwrap();
    assert_eq!(s.summary.timeline_event_id.as_deref(), Some("ev-real"));
    assert_eq!(s.rebound_from.as_deref(), Some("ev-fail"));
    assert_eq!(s.started_ms, real_start);
    let real_end = real_start + 508_000;
    assert_eq!(s.ended_ms, Some(real_end), "the end moves with the binding");
    assert_eq!(s.summary.ended_at.as_deref(), Some(crate::pulse::iso(real_end).as_str()));
    assert_eq!(s.summary.started_at, crate::pulse::iso(real_start));
    let detail = crate::pulse::store::read_detail(&pdir, &s.folder).unwrap().detail.summary;
    assert_eq!((detail.id.as_str(), detail.ended_at.clone()), ("ev-real", s.summary.ended_at.clone()));
    assert!(game_badge(&core, "ev-fail").is_none(), "the wrong badge is removed");
    assert_eq!(game_badge(&core, "ev-real").unwrap().session_id, "ev-real");
    assert_eq!(game_badge(&core, "ev-hunt").unwrap().session_id, "ev-hunt");
    assert!(core.get_pulse_session("ev-real").is_ok());
    drop(core);
    // Idempotent: another start changes nothing (no new timeline lines, the same sessions).
    let lines = fs::read_to_string(&events).unwrap().lines().count();
    let before = fs::read(pdir.join("sessions.jsonl")).unwrap();
    let (core, _log) = new_core(&f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(fs::read_to_string(&events).unwrap().lines().count(), lines);
    assert_eq!(fs::read(pdir.join("sessions.jsonl")).unwrap(), before);
    drop(core);

    // The owner's state after the first repair of 16.11: bound right, but the end is still the
    // failed launch's (17:34:23 after a 17:35:02 start). The next start fixes the end only.
    let mut half = crate::pulse::store::read_sessions(&pdir);
    let j = half.iter().position(|s| s.summary.id == "ev-real").unwrap();
    half[j].ended_ms = Some(fail_end);
    half[j].summary.ended_at = Some(crate::pulse::iso(fail_end));
    crate::pulse::store::rewrite_sessions(&pdir, &half).unwrap();
    let mut d = crate::pulse::store::read_detail(&pdir, &half[j].folder).unwrap();
    d.detail.summary.ended_at = half[j].summary.ended_at.clone();
    crate::pulse::store::write_detail(&pdir, &half[j].folder, &d).unwrap();
    let (core, _log) = new_core(&f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    let t0 = Instant::now();
    loop {
        let s = crate::pulse::store::read_sessions(&pdir);
        let s = s.iter().find(|s| s.summary.id == "ev-real").unwrap();
        if s.ended_ms == Some(real_end) {
            assert_eq!(s.summary.ended_at.as_deref(), Some(crate::pulse::iso(real_end).as_str()));
            let dd = crate::pulse::store::read_detail(&pdir, &s.folder).unwrap().detail.summary;
            assert_eq!(dd.ended_at, s.summary.ended_at, "detail.json too");
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "the end is not fixed: {:?}", s.summary.ended_at);
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(500));
    drop(core);
    let lines = fs::read_to_string(&events).unwrap().lines().count();
    let before = fs::read(pdir.join("sessions.jsonl")).unwrap();
    let (core, _log) = new_core(&f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(fs::read_to_string(&events).unwrap().lines().count(), lines, "idempotent again");
    assert_eq!(fs::read(pdir.join("sessions.jsonl")).unwrap(), before);
    drop(core);
}

#[test]
fn a_game_that_ends_before_its_deferred_session_starts_is_finished_at_once() {
    let f = fake_instance("pulse-deferred");
    let _ = fs::remove_file(f.profile.join(r"saves\save1.ess"));
    let me = std::process::id();
    let (core, _log) = new_core(&f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    let launch = core
        .with_session(|s| {
            let (full, light) = crate::pulse::load_order(&s.plugins);
            Ok(crate::pulse::PulseLaunch {
                instance: s.instance.clone(),
                profile: s.profile.name.clone(),
                my_games: f.my_games.clone(),
                saves_dir: None,
                full,
                light,
                hunt_step: None,
            })
        })
        .unwrap();
    // An older session is still open; the next game's session has to wait for it…
    core.pulse_test_start_other(me, now_ms() - 10_000);
    core.pulse_game_started(&launch, Some("ev-quick"), None);
    // …and that game is over before its session starts (a quick Steam failure).
    core.pulse_game_finished(Some("ev-quick"), PulseOutcome::Unknown, None);
    assert!(core.pulse_test_wait_idle(Duration::from_secs(40)), "the deferred session hangs");
    let t0 = Instant::now();
    while !sessions(&core).iter().any(|s| s.id == "ev-quick") {
        assert!(t0.elapsed() < Duration::from_secs(40), "not written: {:?}", sessions(&core));
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(core.pulse_test_wait_idle(Duration::from_secs(40)));
    // A failed launch remembered while nothing was live never ends a later game's session.
    core.pulse_launch_failed(now_ms() - 1_000);
    std::thread::sleep(Duration::from_millis(50));
    core.pulse_game_started(&launch, Some("ev-later"), None);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(core.get_pulse().unwrap().session_id.as_deref(), Some("ev-later"), "still live");
    core.pulse_game_finished(Some("ev-later"), PulseOutcome::Unknown, None);
    assert!(core.pulse_test_wait_idle(Duration::from_secs(40)));
}

#[test]
fn recovery_and_import_at_once_keep_the_store_whole() {
    for round in 0..3 {
        let f = fake_instance(&format!("pulse-race-{round}"));
        let dir = log_dir(&f);
        fs::create_dir_all(&dir).unwrap();
        let now = now_ms();
        for (n, ago) in [(3, 4), (2, 3), (1, 2)] {
            let mut text = small_log(now - ago * 3_600_000, &format!("Old{n}"));
            for k in 0..2000 {
                text += &format!("{} Cannot open store for class \"S{k}\", missing file?\n", stamp(now - ago * 3_600_000 + 2_000));
            }
            fs::write(dir.join(format!("Papyrus.{n}.log")), text).unwrap();
        }
        fs::write(dir.join("Papyrus.0.log"), small_log(now - 60_000, "Cut")).unwrap();
        // The tail state a power cut left (its game is gone): finished from the log.
        let lf = crate::pulse::store::LiveFile {
            id: None,
            timeline_event_id: None,
            instance: f.inst.display().to_string(),
            profile: None,
            hunt_step: None,
            launched_by: PulseLaunchedBy::Other,
            started_ms: now - 62_000,
            pid: Some(4_000_000_000),
            pid_created_ms: None,
            log_dir: dir.display().to_string(),
            saves_dir: None,
            identity: crate::pulse::tail::identity_of(&dir.join("Papyrus.0.log")).unwrap(),
            offset: 10,
            entries: 1,
            dumps: 0,
            phase: "MainMenu".into(),
            snapshots: Vec::new(),
            full: Vec::new(),
            light: Vec::new(),
            updated_ms: now,
        };
        let pdir = f.inst.join("dxmod").join("pulse");
        crate::pulse::store::write_live(&pdir, &lf).unwrap();
        let (core, _log) = new_core(&f);
        core.pulse_test_enable();
        // Opened twice in a row: one import, run next to the recovery's finish.
        core.open_instance(&f.inst.display().to_string()).unwrap();
        core.open_instance(&f.inst.display().to_string()).unwrap();
        let list = wait_sessions(&core, 4);
        std::thread::sleep(Duration::from_millis(1000));
        let stored = crate::pulse::store::read_sessions(&pdir);
        assert_eq!(stored.len(), 4, "round {round}: {stored:?}");
        assert_eq!(list.len(), 4);
        let mut keys: Vec<String> = stored.iter().map(|s| s.log_key.clone().unwrap()).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), 4, "no log twice");
        for s in &stored {
            let sd = pdir.join("sessions").join(&s.folder);
            assert!(sd.join("detail.json").is_file() && sd.join("papyrus.log.deflate").is_file(), "{}", s.folder);
        }
        let folders = fs::read_dir(pdir.join("sessions")).unwrap().count();
        assert_eq!(folders, 4, "no orphan folder, none deleted under a session");
        let raw = fs::read_to_string(pdir.join("sessions.jsonl")).unwrap();
        assert_eq!(raw.lines().filter(|l| !l.trim().is_empty()).count(), 4, "{raw}");
        assert!(!pdir.join("live.json").exists());
        assert!(
            fs::read_dir(pdir.join("sessions"))
                .unwrap()
                .flatten()
                .all(|e| fs::read_dir(e.path()).unwrap().flatten().all(|x| !x.file_name().to_string_lossy().contains("dxmod-tmp"))),
            "no temp file left"
        );
    }
}

#[test]
fn a_session_left_open_never_blocks_the_next_game_and_known_logs_are_not_followed_twice() {
    let f = fake_instance("pulse-stale");
    // (The fake's `save1.ess` is new: it would count as a save written during the session.)
    let _ = fs::remove_file(f.profile.join(r"saves\save1.ess"));
    let dir = log_dir(&f);
    fs::create_dir_all(&dir).unwrap();
    let me = std::process::id();
    let (core, _log) = new_core(&f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    // A session that never got its end (here: a game outside DXMod, still «running»).
    core.pulse_test_start_other(me, now_ms() - 10_000);
    assert!(core.pulse_test_entries().is_some());
    let launch = core
        .with_session(|s| {
            let (full, light) = crate::pulse::load_order(&s.plugins);
            Ok(crate::pulse::PulseLaunch {
                instance: s.instance.clone(),
                profile: s.profile.name.clone(),
                my_games: f.my_games.clone(),
                saves_dir: None,
                full,
                light,
                hunt_step: None,
            })
        })
        .unwrap();
    core.pulse_game_started(&launch, Some("ev-next"), None);
    let t0 = Instant::now();
    loop {
        let st = core.get_pulse().unwrap();
        if st.session_id.as_deref() == Some("ev-next") {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(40), "the next game is not followed: {:?}", st.session_id);
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(
        sessions(&core).len(),
        0,
        "the old one was ended first (a game outside DXMod without a log or a save: not written): {:?}",
        sessions(&core)
    );
    // A launch that fails after the session began: the session ends, nothing hangs.
    let t = now_ms() - 60_000;
    core.pulse_launch_failed(t);
    assert!(core.pulse_test_wait_idle(Duration::from_secs(40)));
    assert_eq!(sessions(&core).len(), 1);
    assert!(sessions(&core).iter().any(|s| s.id == "ev-next"));

    // A game outside DXMod whose log is already a session (DXMod restarted while it ran).
    let opened = now_ms() - 5_000;
    fs::write(dir.join("Papyrus.0.log"), small_log(opened, "Known")).unwrap();
    core.pulse_test_start_other(me, opened - 1_000);
    let t0 = Instant::now();
    while core.pulse_test_entries() != Some(2) {
        assert!(t0.elapsed() < Duration::from_secs(20), "not read: {:?}", core.pulse_test_entries());
        std::thread::sleep(Duration::from_millis(50));
    }
    core.pulse_test_end();
    assert!(core.pulse_test_wait_idle(Duration::from_secs(40)));
    let n = sessions(&core).len();
    assert_eq!(n, 2, "followed once");
    core.pulse_test_start_other(me, opened - 1_000);
    assert!(core.pulse_test_wait_idle(Duration::from_secs(40)));
    assert_eq!(sessions(&core).len(), n, "the same log is not a second session");
    assert!(lock(&core.pulse.skip_pids).contains(&me));
}

#[test]
fn danger_texts_say_what_the_numbers_are() {
    let f = fake_instance("pulse-texts");
    let (core, _log) = open(&f);
    // 3 dumps over 2 minutes: no sustained run, only «more than the previous game» (1).
    let t = now_ms() - 600_000;
    let mut text = format!("{} Papyrus log opened (PC)\n", stamp(t));
    for k in 0..3 {
        text += &format!(
            "{} Suspended stack count is over our warning threshold, dumping stacks:\nDumping stack 0:\n\t[x (FE000801)].Busy.OnUpdate()\n",
            stamp(t + 10_000 + k * 60_000)
        );
    }
    let log = f.out.join("dumps.log");
    fs::write(&log, &text).unwrap();
    let crashes = vec![t - 86_400_000, t - 80_000_000];
    let d = core.pulse_test_view_with(&log, Some(1), crashes);
    let danger = d
        .signals
        .iter()
        .find(|s| s.id == PulseSignalId::StackDumps && s.level == crate::api::PulseSignalLevel::Danger)
        .expect("danger: more than the previous game");
    assert!(
        danger.detail.starts_with("С первого дампа прошло 3 мин, всего 3 дампа — больше, чем в прошлой игре (1)."),
        "{}",
        danger.detail
    );
    assert!(!danger.detail.contains("в минуту"), "no rate that rounds to 0: {}", danger.detail);
    assert!(danger.detail.contains("при сохранении или загрузке: 2 раза"), "{}", danger.detail);
    assert!(danger.detail.contains("Предсказать вылет нельзя"));
    let warn = d
        .signals
        .iter()
        .find(|s| s.id == PulseSignalId::StackDumps && s.level == crate::api::PulseSignalLevel::Warning)
        .unwrap();
    assert!(warn.detail.ends_with("дольше 5 секунд подряд."), "{}", warn.detail);
    // Without a previous game: the warning only.
    let d = core.pulse_test_view_with(&log, None, Vec::new());
    assert!(!d.signals.iter().any(|s| s.level == crate::api::PulseSignalLevel::Danger));
    assert!(!crate::pulse::logging::under_onedrive(Path::new(r"D:\Games\My Games\Skyrim Special Edition\Logs\Script")));
    assert!(crate::pulse::logging::under_onedrive(Path::new(
        r"C:\Users\x\OneDrive\Документы\My Games\Skyrim Special Edition\Logs\Script"
    )));
}

#[test]
fn logging_in_my_games_without_a_skyrimcustom_ini_says_it_was_created() {
    let _g = lock(&PROCESS_TESTS);
    let g = fake_instance("pulse-logging-nofile");
    write(
        &g.profile.join("settings.ini"),
        "[General]\r\nLocalSaves=true\r\nLocalSettings=false\r\n",
    );
    let _ = fs::remove_file(g.my_games.join("SkyrimCustom.ini"));
    let (core, _log) = open(&g);
    let plan = core.plan_papyrus_logging(true, None).unwrap();
    assert_eq!(plan.action, PapyrusLoggingAction::MyGamesIni);
    assert_eq!(plan.backup, None, "nothing to copy");
    assert!(plan.warnings.iter().any(|w| w.contains("создаст новый файл")), "{:?}", plan.warnings);
    assert!(
        !plan.warnings.iter().any(|w| w.contains("OneDrive")),
        "the test folder is not in OneDrive: {:?}",
        plan.warnings
    );
    core.set_papyrus_logging(true, None).unwrap();
    assert_eq!(
        fs::read_to_string(g.my_games.join("SkyrimCustom.ini")).unwrap(),
        "[Papyrus]\r\nbEnableLogging=1\r\n"
    );
    let ev = core
        .list_timeline(&TimelineQuery { limit: 50, before: None })
        .unwrap()
        .into_iter()
        .find(|e| e.title == "Журнал Papyrus включён (SkyrimCustom.ini в «Документах»)")
        .unwrap();
    assert_eq!(ev.detail.as_deref(), Some("файла не было, создан новый с bEnableLogging=1"));
    assert!(!g.inst.join(r"dxmod\backups\ini").exists());
}

// ----------------------------------------------------------------- the owner's build (read only)

const REAL: &str = r"D:\TrueAE\TRUEAE_V54_EXT";

fn real_core(name: &str) -> Option<Arc<Core>> {
    if !Path::new(REAL).is_dir() {
        assert!(
            std::env::var("DXMOD_REAL_DATA").ok().as_deref() != Some("1"),
            "DXMOD_REAL_DATA=1, but {REAL} is not there"
        );
        eprintln!("SKIPPED: {REAL} is not there");
        return None;
    }
    let base = scratch(name);
    let (sink, _log) = recorder();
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
    core.open_instance(REAL).unwrap();
    Some(core)
}

/// The owner's build: the log is decided by LotD's INI (bEnableLogging=1, bEnableTrace=1),
/// though both profile INIs say 0; the plan to turn it off is the override mod (not applied).
/// Nothing is written: the profile and LotD's folder are compared before and after.
#[test]
#[ignore]
fn real_build_papyrus_logging_chain() {
    let Some(core) = real_core("pulse-real-logging") else { return };
    let profile = core.with_session(|s| Ok(s.profile.dir.clone())).unwrap();
    let lotd = Path::new(REAL).join(r"mods\Legacy of the Dragonborn");
    let (p0, l0) = (tree_meta(&profile), tree_meta(&lotd));
    let t = Instant::now();
    let l = core.get_papyrus_logging().unwrap();
    println!("chain in {:.0} ms:", t.elapsed().as_secs_f64() * 1000.0);
    for c in &l.chain {
        println!("  {:?} {} [{:?}] {:?}", c.kind, c.file, c.r#mod, c.values);
    }
    println!("decided by: {:?}\nnote: {}", l.decided_by, l.note);
    assert_eq!((l.logging, l.trace), (Some(true), Some(true)));
    assert_eq!(l.debug_info, Some(true), "Papyrus Tweaks NG bEnableDebugInformation");
    assert_eq!(
        l.decided_by.as_deref(),
        Some("мод «Legacy of the Dragonborn» (LegacyoftheDragonborn.ini)")
    );
    let profile_links: Vec<_> = l
        .chain
        .iter()
        .filter(|c| c.kind == PapyrusLoggingKind::Profile)
        .collect();
    let off_in = |name: &str| {
        profile_links.iter().any(|c| {
            c.file.ends_with(name) && c.values.get("bEnableLogging").map(String::as_str) == Some("0")
        })
    };
    assert!(off_in("Skyrim.ini") && off_in("SkyrimCustom.ini"));
    let plugin: Vec<_> = l
        .chain
        .iter()
        .filter(|c| c.kind == PapyrusLoggingKind::PluginIni)
        .collect();
    assert_eq!(plugin.len(), 1, "only LotD's INI has [Papyrus] (§1.8)");
    let pt = l
        .chain
        .iter()
        .find(|c| c.kind == PapyrusLoggingKind::PapyrusTweaks)
        .expect("Papyrus Tweaks NG");
    assert_eq!(pt.values.get("iStackDumpTimeoutMS").map(String::as_str), Some("15000"));
    let plan = core.plan_papyrus_logging(false, None).unwrap();
    println!("plan off: {plan:?}");
    assert_eq!(plan.action, PapyrusLoggingAction::OverrideMod);
    assert!(plan.file.unwrap().ends_with(r"mods\DXMod — настройки Papyrus\LegacyoftheDragonborn.ini"));
    assert_eq!((tree_meta(&profile), tree_meta(&lotd)), (p0, l0), "nothing written");
}

/// The cost of one snapshot next to the running game: the newest real save through the app's
/// path (read + parse + facts), wall and CPU time of this thread at background priority, and the
/// memory it needs. Read only.
#[test]
#[ignore]
fn real_save_parse_cost() {
    let saves = Path::new(REAL).join(r"profiles\V5.4 NO-LORE\saves");
    let mut files = crate::saves::ess_files(&saves);
    if files.is_empty() {
        eprintln!("SKIPPED: no saves in {}", saves.display());
        return;
    }
    files.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    let p = files.last().unwrap().clone();
    let size = std::fs::metadata(&p).unwrap().len();
    crate::pulse::tail::background_priority(true);
    let mut worst = 0;
    for round in 0..3 {
        let mem0 = doryx_core::platform::process_memory();
        let cpu0 = crate::pulse::tail::thread_cpu_ms().unwrap_or(0);
        let t = Instant::now();
        let f = crate::saves::facts_of_file(&p);
        let wall = t.elapsed().as_millis();
        let cpu = crate::pulse::tail::thread_cpu_ms().unwrap_or(0) - cpu0;
        let mem1 = doryx_core::platform::process_memory();
        assert!(f.error.is_none(), "{:?}", f.error);
        worst = worst.max(wall);
        println!(
            "round {round}: {} ({:.1} MB): wall {wall} ms, CPU {cpu} ms, threads {}, suspended {}, \
             working set {:?} → {:?} MB, peak {:?} MB",
            p.file_name().unwrap().to_string_lossy(),
            size as f64 / 1_048_576.0,
            f.threads,
            f.suspended_stacks,
            mem0.map(|m| m.0 / 1_048_576),
            mem1.map(|m| m.0 / 1_048_576),
            mem1.map(|m| m.1 / 1_048_576),
        );
    }
    crate::pulse::tail::background_priority(false);
    println!("worst wall {worst} ms for one save (the owner saves about every 7 min)");
}

/// The owner's real logs through the whole view with the real build's attribution (read only):
/// the play-phase errors of Papyrus.3 (14.11) name `onpcmain` and its mod (§1.4 / §1.5).
#[test]
#[ignore]
fn real_logs_through_the_view() {
    let Some(core) = real_core("pulse-real-view") else { return };
    // `<user profile>\{OneDrive\Документы | Documents}\My Games\…\Logs\Script`, built at run time
    // from `USERPROFILE` (no user name in the code); skipped when neither exists.
    let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) else { return };
    let Some(dir) = [home.join("OneDrive").join("Документы"), home.join("Documents")]
        .into_iter()
        .map(|d| d.join("My Games").join("Skyrim Special Edition").join("Logs").join("Script"))
        .find(|d| d.is_dir())
    else {
        println!("no My Games Logs\\Script folder under the user profile: skipped");
        return;
    };
    for n in 0..4 {
        let p = dir.join(format!("Papyrus.{n}.log"));
        if !p.is_file() {
            continue;
        }
        let t = Instant::now();
        let d = core.pulse_test_view_of_log(&p);
        let s = &d.summary;
        println!(
            "Papyrus.{n}.log: {:.0} ms; lines {}, loads {}, play errors {}, dumps {}, level {:?}, load noise {:?}",
            t.elapsed().as_secs_f64() * 1000.0,
            s.lines,
            s.loads,
            s.error_count,
            s.dumps,
            s.level,
            d.load_noise
        );
        for e in d.errors.iter().take(8) {
            println!(
                "   error {}.{} ×{} mod {:?} plugin {:?} every {:?}",
                e.script,
                e.event.as_deref().unwrap_or("?"),
                e.errors,
                e.r#mod,
                e.plugin,
                e.every_sec
            );
        }
        for sig in &d.signals {
            println!("   signal {:?}/{:?}: {}", sig.id, sig.level, sig.detail);
        }
        assert_eq!(s.dumps, 0, "no dumps in the current logs");
        assert!(!d.signals.iter().any(|x| x.id == PulseSignalId::StackDumps));
        let first = std::fs::read_to_string(&p).unwrap_or_default();
        if n == 3 && first.starts_with("[11/14/2026 - 10:44:42AM]") {
            let onpc = d
                .errors
                .iter()
                .find(|e| e.script.eq_ignore_ascii_case("onpcmain"))
                .expect("onpcmain in play");
            assert_eq!(onpc.r#mod.as_deref(), Some("GMPL - OStim NPCs - NPC Sex Lives Improved"));
            assert_eq!(d.load_noise[0].entries, 1845);
        }
    }
}

// ------------------------------------------------- «Новые ошибки» baseline, outcome = timeline's

/// A stored session of profile `profile` (summary as the store writes it).
fn stored_session(id: &str, profile: &str, started_ms: i64, loads: u32, hunt: Option<u32>) -> crate::pulse::store::Stored {
    crate::pulse::store::Stored {
        summary: crate::api::PulseSessionSummary {
            id: id.into(),
            timeline_event_id: Some(id.into()),
            profile: Some(profile.into()),
            launched_by: PulseLaunchedBy::Dxmod,
            started_at: crate::pulse::iso(started_ms),
            ended_at: Some(crate::pulse::iso(started_ms + 300_000)),
            outcome: PulseOutcome::Unknown,
            crash_id: None,
            level: PulseLevel::Calm,
            loads,
            saves: 0,
            lines: if loads == 0 { 182 } else { 2298 },
            error_count: 0,
            dumps: 0,
            max_dumps_per_min: 0,
            max_suspended: None,
            top_holder: None,
            new_error_kinds: 0,
            log_archived: false,
            try_on: None,
        },
        folder: crate::pulse::store::folder_of(id),
        started_ms,
        ended_ms: Some(started_ms + 300_000),
        hunt_step: hunt,
        log_key: None,
        top_holder_text: None,
        bytes: 0,
        rebound_from: None,
    }
}

/// A Papyrus log with a save load and then one «None object» error of each script of `scripts`
/// in play.
fn errors_log(f: &Fake, name: &str, scripts: &[&str]) -> PathBuf {
    let t = now_ms() - 3_600_000;
    let mut text = format!("{} Papyrus log opened (PC)\n", stamp(t));
    text += &format!(
        "{} VM is freezing...\n{} VM is frozen\n{} VM is thawing...\n",
        stamp(t + 60_000),
        stamp(t + 60_000),
        stamp(t + 70_000)
    );
    for (k, c) in scripts.iter().enumerate() {
        text += &format!(
            "{} Error: Cannot call Is3DLoaded() on a None object, aborting function call\nstack:\n\t[q (01000D62)].{c}.OnUpdate() - \"{c}.psc\" Line 1\n",
            stamp(t + 100_000 + k as i64 * 30_000)
        );
    }
    let p = f.out.join(name);
    fs::write(&p, text).unwrap();
    p
}

#[test]
fn new_errors_compare_with_the_last_game_that_loaded_a_save() {
    use crate::pulse::{prev_baseline, prev_session};
    let f = fake_instance("pulse-new-errors");
    let (core, _log) = open(&f);
    let pdir = f.inst.join(r"dxmod\pulse");
    let now = now_ms();
    // The previous play session (a save loaded): its error kinds are the baseline.
    let played = core.pulse_test_finish(&errors_log(&f, "played.log", &["AlphaScript"]), None, Vec::new());
    assert!(!played.kinds.is_empty());
    let play = stored_session("ev-play", "Default", now - 6 * 3_600_000, 1, None);
    crate::pulse::store::write_detail(&pdir, &play.folder, &played).unwrap();
    // The owner's 18:45: the main menu only (182 lines, no load), so no baseline. Then a hunt
    // run and another profile's game, both with a load: never «прошлая игра» of this profile.
    let mut menu = stored_session("ev-menu", "default", now - 3_600_000, 0, None);
    menu.summary.dumps = 2;
    let menu_detail = core.pulse_test_finish(&errors_log(&f, "menu.log", &[]), None, Vec::new());
    crate::pulse::store::write_detail(&pdir, &menu.folder, &menu_detail).unwrap();
    let hunt = stored_session("ev-hunt", "Default", now - 1_800_000, 1, Some(3));
    let other = stored_session("ev-other", "LORE", now - 1_200_000, 1, None);
    // A session that started after this one (a clock change, a repair): never the previous.
    let later = stored_session("ev-later", "Default", now + 60_000, 1, None);
    let list = vec![play.clone(), menu.clone(), hunt, other, later];

    assert_eq!(prev_session(&list, Some("Default"), "ev-now", now, true).map(|s| s.summary.id.as_str()), Some("ev-play"));
    assert_eq!(prev_session(&list, Some("Default"), "ev-now", now, false).map(|s| s.summary.id.as_str()), Some("ev-menu"));
    assert!(prev_session(&list, None, "ev-now", now, true).is_none(), "a game outside DXMod has no profile");
    assert!(prev_session(&list[..1], Some("Default"), "ev-play", now, true).is_none(), "never itself");
    let prev = prev_baseline(&pdir, &list, Some("Default"), "ev-now", now).unwrap();
    assert_eq!(prev.kinds, played.kinds.iter().cloned().collect(), "the kinds of the play session");
    assert_eq!(prev.dumps, 2, "the dumps still compare with the last session");
    assert_eq!(prev.kinds_from.as_deref(), Some("ev-play"), "recorded in the new session's detail");

    // This game: the old error and a new one: exactly 1 new kind.
    let log = errors_log(&f, "now.log", &["AlphaScript", "BetaScript"]);
    let d = core.pulse_test_finish(&log, Some(prev), Vec::new());
    assert_eq!(d.detail.summary.new_error_kinds, 1);
    let s = d.detail.signals.iter().find(|s| s.id == PulseSignalId::NewErrors).expect("new-errors");
    assert!(s.detail.starts_with("Новое по сравнению с прошлой игрой: 1 вид ошибок"), "{}", s.detail);
    let beta = d.detail.errors.iter().find(|e| e.script == "BetaScript").unwrap();
    let alpha = d.detail.errors.iter().find(|e| e.script == "AlphaScript").unwrap();
    assert!(beta.is_new && !alpha.is_new);

    // Only the main-menu session before it (the owner's 23:48 after 18:45): no comparison at all.
    let only_menu = vec![menu.clone()];
    let prev = prev_baseline(&pdir, &only_menu, Some("Default"), "ev-now", now).unwrap();
    assert!(prev.kinds.is_empty() && prev.kinds_from.is_none());
    let d = core.pulse_test_finish(&log, Some(prev), Vec::new());
    assert_eq!(d.detail.summary.new_error_kinds, 0);
    assert!(!d.detail.signals.iter().any(|s| s.id == PulseSignalId::NewErrors), "{:?}", d.detail.signals);
    assert!(d.detail.errors.iter().all(|e| !e.is_new));
    // No session at all before it: none either.
    assert!(prev_baseline(&pdir, &[], Some("Default"), "ev-now", now).is_none());
}

/// The timeline record of a game that changed (a crash log found later).
fn game_changed(f: &Fake, id: &str, started_ms: i64, duration_ms: u64, outcome: crate::api::GameOutcome, crash_log: Option<&str>) {
    use crate::timeline::model::{GameRec, LogRecord};
    let store = crate::timeline::store::Store::new(f.inst.join("dxmod").join("timeline"));
    store
        .append(&LogRecord::Game {
            id: id.into(),
            title: "Игра".into(),
            detail: None,
            game: GameRec {
                exe: "Play".into(),
                started_ms,
                duration_ms: Some(duration_ms),
                outcome,
                crash_log: crash_log.map(str::to_string),
                exit_code: Some(0),
                game_seen: Some(true),
                launch_snapshot: None,
                crash_dir: None,
                hunt_step: None,
                try_on: None,
                steam_fail: None,
                pulse: None,
            },
        })
        .unwrap();
}

#[test]
fn a_session_ends_with_its_timeline_games_outcome() {
    use crate::api::GameOutcome as O;
    let f = fake_instance("pulse-outcome");
    let _ = fs::remove_file(f.profile.join(r"saves\save1.ess"));
    let base = now_ms() - 2 * 3_600_000;
    game_event(&f, "ev-ok", base, 453_570, O::Ok, None);
    game_event(&f, "ev-late", base + 900_000, 300_000, O::Ok, None);
    let (core, _log) = new_core(&f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    let launch = core
        .with_session(|s| {
            let (full, light) = crate::pulse::load_order(&s.plugins);
            Ok(crate::pulse::PulseLaunch {
                instance: s.instance.clone(),
                profile: s.profile.name.clone(),
                my_games: f.my_games.clone(),
                saves_dir: None,
                full,
                light,
                hunt_step: None,
            })
        })
        .unwrap();
    let pdir = f.inst.join(r"dxmod\pulse");
    let stored = |id: &str| crate::pulse::store::read_sessions(&pdir).into_iter().find(|s| s.summary.id == id);
    // 1. The game ended «без вылета» in the timeline: so does the session and its end message
    //    (16.11 23:55: «итог неясен» against «Игра: 7 мин, без вылета»).
    core.pulse_game_started(&launch, Some("ev-ok"), None);
    core.pulse_game_finished(Some("ev-ok"), PulseOutcome::Ok, None);
    assert!(core.pulse_test_wait_idle(Duration::from_secs(40)));
    let s = stored("ev-ok").expect("written");
    assert_eq!(s.summary.outcome, PulseOutcome::Ok);
    let ended = core.get_pulse().unwrap();
    assert_eq!(ended.phase, PulsePhase::Ended);
    assert!(ended.message.contains(", без вылета;"), "{}", ended.message);
    let d = crate::pulse::store::read_detail(&pdir, &s.folder).unwrap();
    assert_eq!(d.detail.summary.outcome, PulseOutcome::Ok);

    // 2. A crash log the timeline found after the game's end, before the session was written:
    //    the session takes the timeline's outcome as it is when it is finished.
    core.pulse_game_started(&launch, Some("ev-late"), None);
    game_changed(&f, "ev-late", base + 900_000, 300_000, O::Crash, Some(r"C:\x\crash-2030-01-01-00-07-22.log"));
    core.pulse_game_finished(Some("ev-late"), PulseOutcome::Ok, None);
    assert!(core.pulse_test_wait_idle(Duration::from_secs(40)));
    let s = stored("ev-late").unwrap();
    assert_eq!(
        (s.summary.outcome, s.summary.crash_id.as_deref()),
        (PulseOutcome::Crash, Some("crash-2030-01-01-00-07-22.log"))
    );
    let msg = core.get_pulse().unwrap().message;
    assert!(msg.contains(", вылет;"), "{msg}");

    // 3. …and one found after the session was written (the timeline's crash watch): the stored
    //    session, its detail and the ended message follow.
    game_changed(&f, "ev-ok", base, 453_570, O::Crash, Some(r"C:\x\crash-2030-01-02.log"));
    let inst = core.with_session(|s| Ok(s.instance.clone())).unwrap();
    core.pulse_outcome_changed(&inst, "ev-ok");
    let s = stored("ev-ok").unwrap();
    assert_eq!((s.summary.outcome, s.summary.crash_id.as_deref()), (PulseOutcome::Crash, Some("crash-2030-01-02.log")));
    assert_eq!(crate::pulse::store::read_detail(&pdir, &s.folder).unwrap().detail.summary.outcome, PulseOutcome::Crash);
    let msg = core.get_pulse().unwrap().message;
    assert!(msg.contains(", вылет;"), "the ended view is ev-late's, unchanged: {msg}");
    game_changed(&f, "ev-late", base + 900_000, 300_000, O::Unknown, None);
    core.pulse_outcome_changed(&inst, "ev-late");
    let s = stored("ev-late").unwrap();
    assert_eq!((s.summary.outcome, s.summary.crash_id.as_deref()), (PulseOutcome::Unknown, None));
    let msg = core.get_pulse().unwrap().message;
    assert!(msg.contains(", итог неясен;"), "the ended view follows: {msg}");
    // Unchanged: nothing written again.
    let before = fs::read(pdir.join("sessions.jsonl")).unwrap();
    core.pulse_outcome_changed(&inst, "ev-late");
    assert_eq!(fs::read(pdir.join("sessions.jsonl")).unwrap(), before);
}

#[test]
fn the_startup_repair_gives_old_sessions_their_games_outcome_once() {
    use crate::api::GameOutcome as O;
    let f = fake_instance("pulse-outcome-repair");
    let base = now_ms() - 5 * 3_600_000;
    // The owner's timeline: games «без вылета», a crash, one that never ended.
    game_event(&f, "ev-1a1e654e151-5190-0", base, 453_570, O::Ok, None);
    game_event(&f, "ev-menu", base + 3_600_000, 206_455, O::Ok, None);
    game_event(&f, "ev-crash", base + 7_200_000, 120_000, O::Ok, None);
    game_changed(&f, "ev-crash", base + 7_200_000, 120_000, O::Crash, Some(r"C:\x\crash-2030-01-03.log"));
    game_event(&f, "ev-run", base + 10_800_000, 0, O::Running, None);
    let pdir = f.inst.join(r"dxmod\pulse");
    let mut list = vec![
        stored_session("ev-1a1e654e151-5190-0", "Default", base, 1, None),
        stored_session("ev-menu", "Default", base + 3_600_000, 0, None),
        stored_session("ev-crash", "Default", base + 7_200_000, 1, None),
        stored_session("ev-run", "Default", base + 10_800_000, 1, None),
        stored_session("log:x", "Default", base + 12_000_000, 1, None),
    ];
    list[4].summary.timeline_event_id = None;
    list[4].summary.launched_by = PulseLaunchedBy::Other;
    list[4].log_key = Some("[x] Papyrus log opened (PC)".into());
    crate::pulse::store::rewrite_sessions(&pdir, &list).unwrap();
    for s in &list {
        let d = crate::pulse::store::StoredDetail {
            detail: crate::api::PulseSessionDetail {
                summary: s.summary.clone(),
                minutes: Vec::new(),
                holders: Vec::new(),
                errors: Vec::new(),
                snapshots: Vec::new(),
                signals: Vec::new(),
                load_noise: Vec::new(),
            },
            kinds: Vec::new(),
            baseline: None,
        };
        crate::pulse::store::write_detail(&pdir, &s.folder, &d).unwrap();
    }
    // A power cut after a detail.json was written and before sessions.jsonl: the line still
    // says «unknown»; the repair writes the same again.
    let menu_folder = list[1].folder.clone();
    let mut half = crate::pulse::store::read_detail(&pdir, &menu_folder).unwrap();
    half.detail.summary.outcome = PulseOutcome::Ok;
    crate::pulse::store::write_detail(&pdir, &menu_folder, &half).unwrap();

    let (core, _log) = new_core(&f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    let t0 = Instant::now();
    let fixed = loop {
        let s = crate::pulse::store::read_sessions(&pdir);
        if s.iter().any(|s| s.summary.id == "ev-crash" && s.summary.outcome == PulseOutcome::Crash) {
            break s;
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "not repaired: {s:?}");
        std::thread::sleep(Duration::from_millis(100));
    };
    let by = |id: &str| fixed.iter().find(|s| s.summary.id == id).unwrap().clone();
    assert_eq!(by("ev-1a1e654e151-5190-0").summary.outcome, PulseOutcome::Ok, "the owner's 23:48 → ok");
    assert_eq!(by("ev-menu").summary.outcome, PulseOutcome::Ok);
    assert_eq!(by("ev-crash").summary.crash_id.as_deref(), Some("crash-2030-01-03.log"));
    assert_eq!(by("ev-run").summary.outcome, PulseOutcome::Unknown, "a game still «running»: nothing yet");
    assert_eq!(by("log:x").summary.outcome, PulseOutcome::Unknown, "not bound: untouched");
    for s in &fixed {
        let d = crate::pulse::store::read_detail(&pdir, &s.folder).unwrap();
        assert_eq!(
            (d.detail.summary.outcome, &d.detail.summary.crash_id),
            (s.summary.outcome, &s.summary.crash_id),
            "{}",
            s.summary.id
        );
    }
    std::thread::sleep(Duration::from_millis(500));
    drop(core);
    // Idempotent: the next start writes nothing.
    let events = f.inst.join(r"dxmod\timeline\events.jsonl");
    let lines = fs::read_to_string(&events).unwrap().lines().count();
    let before = fs::read(pdir.join("sessions.jsonl")).unwrap();
    let (core, _log) = new_core(&f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(fs::read(pdir.join("sessions.jsonl")).unwrap(), before);
    assert_eq!(fs::read_to_string(&events).unwrap().lines().count(), lines);
    drop(core);
}

/// The owner's build, READ ONLY (`--ignored`, `DXMOD_OWNER_INSTANCE` = the build folder): what the
/// startup repair changes in «Пульс» (outcomes from the timeline) and what «Новые ошибки» of each
/// session would be against its previous play session. Nothing is written anywhere.
#[test]
#[ignore]
fn owner_pulse_repair_simulation() {
    let Ok(inst) = std::env::var("DXMOD_OWNER_INSTANCE") else {
        eprintln!("SKIPPED: set DXMOD_OWNER_INSTANCE");
        return;
    };
    let inst = PathBuf::from(inst);
    let pdir = inst.join(r"dxmod\pulse");
    let store = crate::timeline::store::Store::new(inst.join(r"dxmod\timeline"));
    let events = crate::timeline::model::fold(store.read_log().unwrap().0);
    let spans: Vec<crate::timeline::GameSpan> = events
        .iter()
        .filter_map(|e| {
            let g = e.game.as_ref()?;
            Some(crate::timeline::GameSpan {
                id: e.id.clone(),
                profile: e.profile.clone(),
                started_ms: g.started_ms,
                ended_ms: g.duration_ms.map(|d| g.started_ms + d as i64),
                outcome: g.outcome,
                crash_log: g.crash_log.clone(),
                launch_snapshot: g.launch_snapshot.clone(),
                hunt_step: g.hunt_step,
                try_on: g.try_on.clone(),
            })
        })
        .collect();
    let list = crate::pulse::store::read_sessions(&pdir);
    let marker = crate::pulse::store::read_repairs(&pdir);
    println!("repairs.json: {marker:?}");
    // Step 3 first (as in the repair), then step 4 with the same «kept by age» window.
    let pinned: std::collections::HashSet<String> = events.iter().filter(|e| e.pinned).map(|e| e.id.clone()).collect();
    let mut synced = Vec::new();
    for s in &list {
        let mut sum = s.summary.clone();
        let g = sum.timeline_event_id.as_deref().and_then(|ev| spans.iter().find(|g| g.id == ev));
        let change = g.is_some_and(|g| crate::pulse::sync_outcome(&mut sum, g));
        synced.push((sum, change));
    }
    let oldest_regular = list
        .iter()
        .zip(&synced)
        .filter(|(s, (sum, _))| {
            sum.outcome != PulseOutcome::Crash
                && !s.summary.timeline_event_id.as_ref().is_some_and(|e| pinned.contains(e))
        })
        .map(|(s, _)| s.started_ms)
        .min();
    for (s, (sum, change)) in list.iter().zip(&synced) {
        let Some(before) = crate::pulse::store::read_detail(&pdir, &s.folder) else {
            println!("{}: no detail.json", s.summary.id);
            continue;
        };
        let fix = crate::pulse::new_errors_fix(&pdir, &list, s, &before, oldest_regular);
        println!(
            "{} ({}, loads {}, lines {}): outcome {:?} -> {:?}{}; new-errors {} (line {}), baseline {:?}: {}",
            s.summary.id,
            s.summary.started_at,
            s.summary.loads,
            s.summary.lines,
            s.summary.outcome,
            sum.outcome,
            if *change { " [REPAIRED]" } else { "" },
            before.detail.summary.new_error_kinds,
            s.summary.new_error_kinds,
            before.baseline,
            match &fix {
                crate::pulse::NewErrorsFix::Keep => "keep".to_string(),
                crate::pulse::NewErrorsFix::Retry => "retry".to_string(),
                crate::pulse::NewErrorsFix::Against(id, _) => format!("RECOMPUTE against {id}"),
            }
        );
        // What the first start of 16.11's version found (273 against 18:45): recomputed once, and
        // a second start keeps it.
        if s.summary.id == "ev-1a1e654e151-5190-0" {
            let mut old = before.clone();
            old.detail.summary.new_error_kinds = 273;
            old.baseline = None;
            match crate::pulse::new_errors_fix(&pdir, &list, s, &old, oldest_regular) {
                crate::pulse::NewErrorsFix::Against(id, kinds) => {
                    let at = s.summary.ended_at.clone().unwrap_or_default();
                    crate::pulse::renew_new_errors(&mut old, Some(&kinds), &at);
                    old.baseline = Some(id.clone());
                    let again = crate::pulse::new_errors_fix(&pdir, &list, s, &old, oldest_regular);
                    println!(
                        "  as stored before (273, no baseline): against {id} -> {}; a second start: {again:?}",
                        old.detail.summary.new_error_kinds
                    );
                }
                other => println!("  as stored before (273, no baseline): {other:?}"),
            }
        }
    }
}

/// A main-menu-only Papyrus log (no save loaded) with «missing script» lines of `classes`.
fn menu_log(f: &Fake, name: &str, classes: &[&str]) -> PathBuf {
    let t = now_ms() - 3_600_000;
    let mut text = format!("{} Papyrus log opened (PC)\n", stamp(t));
    for (k, c) in classes.iter().enumerate() {
        text += &format!("{} Cannot open store for class \"{c}\", missing file?\n", stamp(t + 1_000 + k as i64 * 1_000));
    }
    let p = f.out.join(name);
    fs::write(&p, text).unwrap();
    p
}

/// Starts DXMod on the fake instance with «Пульс» on (the repair runs at the open).
fn start_pulse(f: &Fake) -> (Arc<Core>, EventLog) {
    let (core, log) = new_core(f);
    core.pulse_test_enable();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    (core, log)
}

/// Waits for `repairs.json` (the repair's last write), then a moment more.
fn wait_repaired(pdir: &Path) {
    let t0 = Instant::now();
    while crate::pulse::store::read_repairs(pdir).new_errors_baseline == 0 {
        assert!(t0.elapsed() < Duration::from_secs(30), "repairs.json not written");
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(300));
}

/// `sessions.jsonl` and every `detail.json` of `pdir`, byte for byte.
fn store_bytes(pdir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![("sessions.jsonl".to_string(), fs::read(pdir.join("sessions.jsonl")).unwrap())];
    let mut dirs: Vec<PathBuf> = fs::read_dir(pdir.join("sessions")).unwrap().flatten().map(|e| e.path()).collect();
    dirs.sort();
    for d in dirs {
        out.push((d.display().to_string(), fs::read(d.join("detail.json")).unwrap_or_default()));
    }
    out
}

#[test]
fn the_startup_repair_measures_new_errors_against_the_previous_play_session() {
    use crate::pulse::Prev;
    let f = fake_instance("pulse-new-errors-repair");
    let pdir = f.inst.join(r"dxmod\pulse");
    let base = now_ms() - 10 * 3_600_000;
    // What an earlier DXMod stored: each session against the session right before it.
    //   m0  main menu only (Gamma)              — the first, nothing before it;
    //   s0  play (Alpha)       against m0       — 1 «new» kind; no play session before it, so
    //                                             nothing proves the right count: kept;
    //   m1  main menu only (Gamma) against s0   — 1, right as it is (s0 is a play session);
    //   s1  play (Alpha, Beta) against m1       — 2 «new» kinds; right: against s0 → 1 (Beta);
    //   h   a hunt run: never compared.
    let (core, _log) = open(&f);
    let detail_of = |log: PathBuf, prev: Option<&crate::pulse::store::StoredDetail>| {
        core.pulse_test_finish(
            &log,
            prev.map(|p| Prev {
                dumps: 0,
                kinds: p.kinds.iter().cloned().collect(),
                kinds_from: None, // stored by the earlier DXMod: no baseline recorded
            }),
            Vec::new(),
        )
    };
    let m0 = detail_of(menu_log(&f, "m0.log", &["Gamma"]), None);
    let s0 = detail_of(errors_log(&f, "s0.log", &["AlphaScript"]), Some(&m0));
    let m1 = detail_of(menu_log(&f, "m1.log", &["Gamma"]), Some(&s0));
    let s1 = detail_of(errors_log(&f, "s1.log", &["AlphaScript", "BetaScript"]), Some(&m1));
    let h = detail_of(errors_log(&f, "h.log", &["AlphaScript", "DeltaScript"]), None);
    assert_eq!(
        [&m0, &s0, &m1, &s1, &h].map(|d| d.detail.summary.new_error_kinds),
        [0, 1, 1, 2, 0],
        "what was stored"
    );
    drop(core);
    let entries = [
        ("ev-m0", m0, 0u32, None),
        ("ev-s0", s0, 1, None),
        ("ev-m1", m1, 0, None),
        ("ev-s1", s1, 1, None),
        ("ev-h", h, 1, Some(2u32)),
    ];
    let mut list = Vec::new();
    for (k, (id, mut d, loads, hunt)) in entries.into_iter().enumerate() {
        let mut s = stored_session(id, "Default", base + k as i64 * 3_600_000, loads, hunt);
        s.summary.new_error_kinds = d.detail.summary.new_error_kinds;
        d.detail.summary = s.summary.clone();
        crate::pulse::store::write_detail(&pdir, &s.folder, &d).unwrap();
        list.push(s);
    }
    crate::pulse::store::rewrite_sessions(&pdir, &list).unwrap();
    let read = |id: &str| {
        let s = crate::pulse::store::read_sessions(&pdir).into_iter().find(|s| s.summary.id == id).unwrap();
        let d = crate::pulse::store::read_detail(&pdir, &s.folder).unwrap();
        (s, d)
    };
    let s1_at = read("ev-s1").1.detail.signals.iter().find(|x| x.id == PulseSignalId::NewErrors).unwrap().at.clone();
    let before = store_bytes(&pdir);

    let (core, _log) = start_pulse(&f);
    wait_repaired(&pdir);
    drop(core);
    // s1: 1 new kind (Beta); the signal says so and keeps its time; only Beta's row is new; the
    // baseline it was measured against is kept in the detail.
    let (s, d) = read("ev-s1");
    assert_eq!((s.summary.new_error_kinds, d.detail.summary.new_error_kinds), (1, 1));
    assert_eq!(d.baseline.as_deref(), Some("ev-s0"));
    let sig = d.detail.signals.iter().find(|x| x.id == PulseSignalId::NewErrors).unwrap();
    assert_eq!(sig.at, s1_at, "the signal's own time is kept");
    assert!(sig.detail.starts_with("Новое по сравнению с прошлой игрой: 1 вид ошибок, например «Error: Cannot call"), "{}", sig.detail);
    let row = |d: &crate::pulse::store::StoredDetail, script: &str| d.detail.errors.iter().find(|e| e.script == script).unwrap().is_new;
    assert!(row(&d, "BetaScript") && !row(&d, "AlphaScript"));
    // Everything else byte for byte as it was (s0 too: never zeroed without a baseline).
    let after = store_bytes(&pdir);
    for ((name, b), (_, a)) in before.iter().zip(&after) {
        if name == "sessions.jsonl" || name.ends_with("ev-s1") {
            continue;
        }
        assert_eq!(a, b, "{name}");
    }
    assert_eq!(read("ev-s0").0.summary.new_error_kinds, 1);
    assert_eq!(read("ev-m1").0.summary.new_error_kinds, 1);
    assert_eq!(read("ev-h").0.summary.new_error_kinds, 0);

    // Once: the next start writes nothing.
    let done = store_bytes(&pdir);
    let (core, _log) = start_pulse(&f);
    std::thread::sleep(Duration::from_millis(1500));
    drop(core);
    assert_eq!(store_bytes(&pdir), done);

    // A power cut after s1's detail.json and before sessions.jsonl (so before repairs.json): the
    // line still says 2; the step runs again and only puts the line right.
    let mut cut = crate::pulse::store::read_sessions(&pdir);
    cut.iter_mut().find(|s| s.summary.id == "ev-s1").unwrap().summary.new_error_kinds = 2;
    crate::pulse::store::rewrite_sessions(&pdir, &cut).unwrap();
    fs::remove_file(pdir.join(crate::pulse::store::REPAIRS)).unwrap();
    let (core, _log) = start_pulse(&f);
    wait_repaired(&pdir);
    drop(core);
    assert_eq!(store_bytes(&pdir), done);
}

/// A stored detail with these error kinds (and a `new-errors` signal when `count` > 0).
fn plain_detail(s: &crate::pulse::store::Stored, kinds: &[&str], baseline: Option<&str>) -> crate::pulse::store::StoredDetail {
    let mut signals = Vec::new();
    if s.summary.new_error_kinds > 0 {
        signals.push(crate::api::PulseSignal {
            id: PulseSignalId::NewErrors,
            level: crate::api::PulseSignalLevel::Info,
            title: "Новые ошибки по сравнению с прошлой игрой".into(),
            detail: format!("Новое по сравнению с прошлой игрой: {} видов ошибок.", s.summary.new_error_kinds),
            scripts: Vec::new(),
            save: None,
            at: s.summary.started_at.clone(),
        });
    }
    crate::pulse::store::StoredDetail {
        detail: crate::api::PulseSessionDetail {
            summary: s.summary.clone(),
            minutes: Vec::new(),
            holders: Vec::new(),
            errors: Vec::new(),
            snapshots: Vec::new(),
            signals,
            load_noise: Vec::new(),
        },
        kinds: kinds.iter().map(|k| k.to_string()).collect(),
        baseline: baseline.map(str::to_string),
    }
}

#[test]
fn the_new_errors_repair_never_rewrites_what_it_cannot_prove() {
    let f = fake_instance("pulse-new-errors-keep");
    let pdir = f.inst.join(r"dxmod\pulse");
    let base = now_ms() - 40 * 3_600_000;
    let put = |list: &mut Vec<crate::pulse::store::Stored>, id: &str, k: i64, loads: u32, count: u32, kinds: &[&str], baseline: Option<&str>| {
        let mut s = stored_session(id, "Default", base + k * 600_000, loads, None);
        s.summary.new_error_kinds = count;
        crate::pulse::store::write_detail(&pdir, &s.folder, &plain_detail(&s, kinds, baseline)).unwrap();
        list.push(s);
    };
    // 1. Retention kept an old crash session (play) and the newest 30; the sessions between were
    //    dropped. The oldest kept one is a main-menu session; the play session after it was
    //    measured against it by the earlier DXMod (2 = {a, b} − {g}), but its real previous play
    //    session is gone: the old crash session is no baseline for it.
    let mut list = Vec::new();
    put(&mut list, "ev-crash", 0, 1, 0, &["x|a"], None);
    list[0].summary.outcome = PulseOutcome::Crash;
    let crash_detail = plain_detail(&list[0], &["x|a"], None);
    crate::pulse::store::write_detail(&pdir, &list[0].folder, &crash_detail).unwrap();
    put(&mut list, "ev-menu-0", 100, 0, 0, &["x|g"], None);
    put(&mut list, "ev-play-0", 101, 1, 2, &["x|a", "x|b"], None);
    // …then 30 sessions the current DXMod measured (their baseline is recorded), and one the
    // earlier DXMod measured against a play session (right as it is).
    for k in 0..30 {
        let id = format!("ev-new-{k}");
        if k % 2 == 0 {
            put(&mut list, &id, 102 + k, 0, 0, &["x|g"], None);
        } else {
            put(&mut list, &id, 102 + k, 1, 1, &["x|a", "x|b", "x|c"], Some("ev-play-0"));
        }
    }
    put(&mut list, "ev-old-right", 140, 1, 1, &["x|a", "x|b", "x|d"], None);
    assert!(list.len() > crate::pulse::store::KEEP_SESSIONS);
    crate::pulse::store::rewrite_sessions(&pdir, &list).unwrap();
    let before = store_bytes(&pdir);
    let (core, _log) = start_pulse(&f);
    wait_repaired(&pdir);
    drop(core);
    assert_eq!(store_bytes(&pdir), before, "nothing rewritten");

    // 2. The owner's case, but the play session's detail.json does not read (and then the main
    //    menu session's): nothing changes and the step runs again at the next start; once it
    //    reads, the count is put right.
    let g = fake_instance("pulse-new-errors-unreadable");
    let pdir = g.inst.join(r"dxmod\pulse");
    let base = now_ms() - 10 * 3_600_000;
    let mut list = Vec::new();
    let mut put = |id: &str, k: i64, loads: u32, count: u32, kinds: &[&str]| {
        let mut s = stored_session(id, "Default", base + k * 600_000, loads, None);
        s.summary.new_error_kinds = count;
        crate::pulse::store::write_detail(&pdir, &s.folder, &plain_detail(&s, kinds, None)).unwrap();
        list.push(s);
    };
    put("ev-1735", 0, 1, 0, &["x|a"]);
    put("ev-1845", 1, 0, 0, &["x|g"]);
    put("ev-2348", 2, 1, 2, &["x|a", "x|b"]);
    crate::pulse::store::rewrite_sessions(&pdir, &list).unwrap();
    let play_detail = pdir.join(r"sessions\ev-1735\detail.json");
    let menu_detail = pdir.join(r"sessions\ev-1845\detail.json");
    let good_play = fs::read(&play_detail).unwrap();
    let good_menu = fs::read(&menu_detail).unwrap();
    for broken in [&play_detail, &menu_detail] {
        fs::write(broken, b"{ torn").unwrap();
        let before = store_bytes(&pdir);
        let (core, _log) = start_pulse(&g);
        std::thread::sleep(Duration::from_millis(1500));
        drop(core);
        assert_eq!(store_bytes(&pdir), before, "{}", broken.display());
        assert_eq!(crate::pulse::store::read_repairs(&pdir).new_errors_baseline, 0, "it runs again");
        fs::write(&play_detail, &good_play).unwrap();
        fs::write(&menu_detail, &good_menu).unwrap();
    }
    let (core, _log) = start_pulse(&g);
    wait_repaired(&pdir);
    drop(core);
    let s = crate::pulse::store::read_sessions(&pdir).into_iter().find(|s| s.summary.id == "ev-2348").unwrap();
    let d = crate::pulse::store::read_detail(&pdir, &s.folder).unwrap();
    assert_eq!((s.summary.new_error_kinds, d.detail.summary.new_error_kinds, d.baseline.as_deref()), (1, 1, Some("ev-1735")));
    assert_eq!(fs::read(&play_detail).unwrap(), good_play);
    assert_eq!(fs::read(&menu_detail).unwrap(), good_menu);
}

/// A new session keeps the play session it was measured against.
#[test]
fn a_new_session_records_its_baseline() {
    use crate::pulse::Prev;
    let f = fake_instance("pulse-baseline-id");
    let (core, _log) = open(&f);
    let d = core.pulse_test_finish(
        &errors_log(&f, "now.log", &["AlphaScript"]),
        Some(Prev {
            dumps: 0,
            kinds: ["x|other".to_string()].into_iter().collect(),
            kinds_from: Some("ev-play".into()),
        }),
        Vec::new(),
    );
    assert_eq!(d.baseline.as_deref(), Some("ev-play"));
    assert_eq!(serde_json::to_value(&d).unwrap()["baseline"], "ev-play");
    let none = core.pulse_test_finish(&errors_log(&f, "none.log", &["AlphaScript"]), None, Vec::new());
    assert_eq!(none.baseline, None);
    assert!(serde_json::to_value(&none).unwrap().get("baseline").is_none(), "not written when there is none");
}
