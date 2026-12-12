//! «Автоперегенерация» on fake instances (Pandora is a copy of `doryx-probe.exe` that does what
//! Pandora 4.4.0-beta does with its folders) and one ignored read-only run on the owner's build.

use super::tools::{ACTIVE, HORSE, MASTER, ToolsFake, backdate, pandora_instance, read, tools_core};
use super::*;

use crate::regen::model::*;
use crate::regen::store;

fn status(r: &RegenReport, t: RegenTool) -> RegenStatus {
    r.items.iter().find(|s| s.tool == t).cloned().unwrap_or_else(|| panic!("no status of {t:?}: {r:#?}"))
}

fn texts(s: &RegenStatus) -> String {
    s.reasons.iter().map(|r| format!("[{} {:?} {}] {}", r.kind, r.certainty, r.severity, r.text)).collect::<Vec<_>>().join("\n")
}

const LIST: &str = r"meshes\actors\character\animations\AnimA\FNIS_AnimA_List.txt";
const GRAPH: &str = r"meshes\actors\character\behaviors\FNIS_AnimA_Behavior.hkx";
const NEW_LIST: &str = r"meshes\actors\character\animations\WVLTest\FNIS_WVLTest_List.txt";
const NEW_GRAPH: &str = r"meshes\actors\character\behaviors\FNIS_WVLTest_Behavior.hkx";

/// The fake Pandora's `Engine.log` for a build of `lists` and `patches`.
fn engine_log(patches: &[&str], lists: &[&str]) -> String {
    let mut s = String::from("INFO : Skyrim Patcher 4.4.0-beta\r\nWARN : FNIS Parser > x > FAILED\r\n");
    for (i, p) in patches.iter().enumerate() {
        s.push_str(&format!("INFO : Pandora Mod {} : {p} - v.1.0.0\r\n", i + 1));
    }
    for (i, l) in lists.iter().enumerate() {
        s.push_str(&format!("INFO : FNIS Mod {} : {l}\r\n", i + 1));
    }
    s
}

/// The tools build with Pandora inputs: «TK Dodge RE» (patch `tkds`, in ActiveMods.json), «Anim
/// Mod A» (an FNIS list with its graph, and an OAR folder Pandora never takes), a list without
/// its graph («OJailbang»), and the fake Pandora writing `Engine.log` from `log_file`.
fn regen_instance(name: &str) -> (ToolsFake, PathBuf, PathBuf) {
    let pre = scratch(&format!("{name}-report"));
    let (report, log_file) = (pre.join("pandora.txt"), pre.join("log.txt"));
    let files = [HORSE, MASTER].join("|");
    let f = pandora_instance(
        name,
        &format!("--out {} --pandora-log-file {} --pandora-sim {files}", q(&report), q(&log_file)),
    );
    let m = &f.mods;
    write(&m.join(r"TK Dodge RE\Nemesis_Engine\mod\tkds\info.ini"), "name=TK Dodge Standalone\r\nauthor=Maxsu\r\nsite=x\r\n");
    write(&m.join(r"TK Dodge RE\Nemesis_Engine\mod\tkds\0_master\#0001.txt"), "patch");
    write(&m.join("Anim Mod A").join(LIST), "Version V1.0\r\nb -Tn A1 A1.hkx\r\nb A2 A2.hkx\r\n");
    write(&m.join("Anim Mod A").join(GRAPH), "graph");
    write(&m.join(r"Anim Mod A\meshes\actors\character\animations\OpenAnimationReplacer\X\config.json"), "{}");
    write(&m.join(r"OJail\meshes\actors\character\animations\OJailbang\FNIS_OJailbang_List.txt"), "b a a.hkx\r\n");
    let modlist = f.profile.join("modlist.txt");
    let text = read(&modlist);
    write(&modlist, format!("{text}+TK Dodge RE\r\n+Anim Mod A\r\n+OJail\r\n"));
    write(&log_file, engine_log(&["TK Dodge Standalone", "Pandora Base"], &["FNIS_AnimA_List"]));
    backdate(&f.base);
    (f, pre, log_file)
}

/// A record at a DXMod run makes Pandora «Актуален»; files the game writes into a mod change
/// nothing; a new mod with an FNIS list makes it «Устарел» with that mod's name and counts; a new
/// patch code waits for a tick; the issue `regen:pandora` and the tool card's badge follow.
#[test]
fn a_record_at_a_run_then_a_new_fnis_mod_makes_pandora_stale() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let (f, pre, log_file) = regen_instance("regen-record");
    let (core, _log) = tools_core(&f);
    core.set_tool_output_mod("pandora", Some("Pandora_Output OSTIM")).unwrap();
    // Before any DXMod run: the output's own log is the baseline (likely).
    let r = core.get_regen_status().unwrap();
    let p = status(&r, RegenTool::Pandora);
    assert_eq!(p.output.as_ref().unwrap().mod_name, "Pandora_Output OSTIM");
    assert_ne!(p.basis, RegenBasis::Record, "{p:#?}");
    // A run by hand: the record is written.
    let run = core.run_tool("pandora").unwrap();
    assert_eq!(run.exit_code, Some(0), "{run:?}");
    let rec = f.inst.join(r"dxmod\regen\records\Default\pandora--Pandora_Output OSTIM.json.deflate");
    let record = store::read_record(&rec).unwrap_or_else(|| panic!("no record: {}", read(&f.base.join(r"dxmod-data\logs\dxmod.log"))));
    assert!(record.units.contains_key("patch:tkds") && record.units.contains_key("fnis:character:anima:human"), "{:?}", record.units.keys());
    assert!(!record.units.keys().any(|k| k.contains("ojailbang")), "a list Pandora rejects is no input");
    assert_eq!(record.selection.as_ref().unwrap(), &vec![("tkds".to_string(), true, 1)]);
    let r = core.get_regen_status().unwrap();
    let p = status(&r, RegenTool::Pandora);
    assert_eq!((p.verdict, p.basis), (RegenVerdict::Fresh, RegenBasis::Record), "{}", texts(&p));
    assert!(p.notes.iter().any(|n| n.contains("Pandora не берёт") && n.contains("FNIS_OJailbang_List")), "{:?}", p.notes);
    assert_eq!(p.output.as_ref().unwrap().built_by, "dxmod");
    // The game writes into a mod (SKSE logs, MCM settings): not an input.
    write(&f.mods.join(r"Anim Mod A\SKSE\Plugins\AnimA.log"), "log");
    write(&f.mods.join(r"Anim Mod A\MCM\Settings\AnimA.ini"), "[x]");
    core.set_active_profile("Default").unwrap();
    let p = status(&core.get_regen_status().unwrap(), RegenTool::Pandora);
    assert_eq!(p.verdict, RegenVerdict::Fresh, "{}", texts(&p));
    // A new mod with an FNIS list (3 animations) and its graph, and a new patch code.
    let wvl = f.mods.join("WVL Test");
    write(&wvl.join(NEW_LIST), "b a1 a1.hkx\r\nb a2 a2.hkx\r\n' comment.hkx\r\nb a3 a3.hkx\r\n");
    write(&wvl.join(NEW_GRAPH), "graph");
    write(&f.mods.join(r"Estrus Mod\Nemesis_Engine\mod\estrus\info.ini"), "name=Estrus OStim\r\n");
    let modlist = f.profile.join("modlist.txt");
    let text = read(&modlist);
    write(&modlist, format!("{text}+WVL Test\r\n+Estrus Mod\r\n"));
    core.set_active_profile("Default").unwrap();
    let r = core.get_regen_status().unwrap();
    let p = status(&r, RegenTool::Pandora);
    assert_eq!((p.verdict, p.basis), (RegenVerdict::Stale, RegenBasis::Record), "{}", texts(&p));
    let added = p.reasons.iter().find(|x| x.kind == "mod-enabled").unwrap_or_else(|| panic!("{}", texts(&p)));
    assert!(added.text.contains("включён мод «WVL Test»: 1 список FNIS, 3 анимации."), "{}", added.text);
    assert_eq!((added.certainty, added.severity, added.mods.clone()), (Certainty::Exact, "warning", vec!["WVL Test".to_string()]));
    let new = p.reasons.iter().find(|x| x.kind == "patch-new").unwrap_or_else(|| panic!("{}", texts(&p)));
    assert!(
        new.text.starts_with("Новый патч поведения «Estrus OStim» (estrus) из мода «Estrus Mod» ещё не отмечен в Pandora."),
        "{}",
        new.text
    );
    assert_eq!(p.rebuild.new_patches, [NewPatch { code: "estrus".into(), name: "Estrus OStim".into(), mod_name: "Estrus Mod".into() }]);
    assert_eq!(p.rebuild.mode, "unattended");
    // The preflight issue and the tool card's badge.
    let report = core.preflight_report().unwrap();
    let issue = report.issues.iter().find(|i| i.id == "regen:pandora").unwrap_or_else(|| panic!("{:#?}", report.issues));
    assert_eq!((issue.severity, issue.category, issue.regen_tool), ("warning", "generators", Some(RegenTool::Pandora)));
    assert!(!report.issues.iter().any(|i| i.id.starts_with("generator-outdated")));
    let card = super::tools::tool(&core.list_tools().unwrap(), "pandora").clone();
    let badge = card.regen.clone().unwrap();
    assert_eq!((badge.verdict, badge.label.as_str(), badge.can_rebuild), (RegenVerdict::Stale, "Устарел: 2 причины", true));
    let json = serde_json::to_value(&card).unwrap();
    assert_eq!(json["regen"]["verdict"], "stale");
    let _ = log_file;
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

/// The unattended Pandora rebuild through the fake tool: the ticked patch is appended to
/// ActiveMods.json (copy first), the guard sees no other mod changed, the status is «Актуален»,
/// the timeline has one event with the `regen` badge; then undo brings the previous output and
/// the previous record back.
#[test]
fn an_unattended_pandora_rebuild_then_undo() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let (f, pre, log_file) = regen_instance("regen-rebuild");
    let out = f.mods.join("Pandora_Output OSTIM");
    let (core, _log) = tools_core(&f);
    core.set_tool_output_mod("pandora", Some("Pandora_Output OSTIM")).unwrap();
    core.run_tool("pandora").unwrap();
    let record_before_ended = store::read_record(&f.inst.join(r"dxmod\regen\records\Default\pandora--Pandora_Output OSTIM.json.deflate"))
        .unwrap()
        .ended_at;
    // Never rebuilt by DXMod: nothing to bring back.
    let p = status(&core.get_regen_status().unwrap(), RegenTool::Pandora);
    assert_eq!(p.undo.reason.as_deref(), Some("DXMod этот вывод не пересобирал: прежнего вывода у него нет."));
    let wvl = f.mods.join("WVL Test");
    write(&wvl.join(NEW_LIST), "b a1 a1.hkx\r\n");
    write(&wvl.join(NEW_GRAPH), "graph");
    write(&f.mods.join(r"Estrus Mod\Nemesis_Engine\mod\estrus\info.ini"), "name=Estrus OStim\r\n");
    let modlist = f.profile.join("modlist.txt");
    let text = read(&modlist);
    write(&modlist, format!("{text}+WVL Test\r\n+Estrus Mod\r\n"));
    core.set_active_profile("Default").unwrap();
    assert_eq!(status(&core.get_regen_status().unwrap(), RegenTool::Pandora).verdict, RegenVerdict::Stale);
    let before = tree(&out);
    let horse_before = read(&f.mods.join("Horsepower").join(HORSE));
    // Pandora now reports the new list and the ticked patch.
    write(
        &log_file,
        engine_log(&["TK Dodge Standalone", "Estrus OStim", "Pandora Base"], &["FNIS_AnimA_List", "FNIS_WVLTest_List"]),
    );
    // A code that is not new is refused.
    let e = core
        .rebuild_output(RegenTool::Pandora, true, RegenOpts { tick_patches: Some(vec!["tkds".into()]), ..RegenOpts::default() })
        .unwrap_err();
    assert!(e.0.contains("не из новых"), "{e}");
    let r = core
        .rebuild_output(RegenTool::Pandora, true, RegenOpts { tick_patches: Some(vec!["estrus".into()]), ..RegenOpts::default() })
        .unwrap();
    assert!(r.ok, "{}", r.message);
    assert!(r.message.contains("В сборку включены отмеченные патчи: estrus."), "{}", r.message);
    assert!(!r.message.contains("Pandora взяла"), "every list built: {}", r.message);
    let run = r.run.clone().unwrap();
    assert!(run.changed_in_other_mods.is_empty(), "{run:?}");
    assert_eq!(read(&f.mods.join("Horsepower").join(HORSE)), horse_before, "the guard: other mods untouched");
    assert_eq!((r.status.verdict, r.status.basis), (RegenVerdict::Fresh, RegenBasis::Record), "{}", texts(&r.status));
    let sel = rg_active(&out);
    assert_eq!(sel, [("tkds".to_string(), true, 1), ("estrus".to_string(), true, 2)]);
    // The timeline: one rebuild event with its badge (not a second «Инструмент: …»).
    let tl = core.list_timeline(&crate::api::TimelineQuery { limit: 50, before: None }).unwrap();
    let ev = tl.iter().find(|e| e.title == "Пересборка: Pandora Behaviour Engine+").unwrap_or_else(|| panic!("{tl:#?}"));
    assert_eq!(ev.regen, Some(TimelineRegen { tool: RegenTool::Pandora, result: "ok".into(), reasons: 2 }));
    assert_eq!(r.event_id.as_deref(), Some(ev.id.as_str()));
    assert!(ev.detail.as_deref().unwrap().contains("Причины пересборки: "), "{:?}", ev.detail);
    let json = serde_json::to_value(ev).unwrap();
    assert_eq!(json["regen"]["result"], "ok");
    let rec = store::read_record(&f.inst.join(r"dxmod\regen\records\Default\pandora--Pandora_Output OSTIM.json.deflate")).unwrap();
    assert_eq!(rec.event_id.as_deref(), Some(ev.id.as_str()));
    assert!(!f.inst.join(r"dxmod\regen\run.json").exists(), "the journal is gone");
    let hist = store::read_history(&f.inst.join("dxmod"));
    assert_eq!(hist.last().map(|h| h.result.as_str()), Some("ok"));
    // A failed rebuild after the good one: its copy is the output again (removed), and the good
    // rebuild's undo stays offered with the right reason.
    let good_out = tree_text(&out);
    write(&log_file, "INFO : Pandora Mod 1 : x - v.1\r\nFATAL : Export > defaultmale~0_master > FAILED > boom\r\n");
    let bad = core.rebuild_output(RegenTool::Pandora, true, RegenOpts::default()).unwrap();
    assert!(!bad.ok && bad.message.contains("Прежний вывод «Pandora_Output OSTIM» возвращён из копии"), "{}", bad.message);
    assert_eq!(tree_text(&out), good_out, "the good rebuild's output is back");
    assert_eq!(store::backups_of(&f.inst.join("dxmod"), RegenTool::Pandora).len(), 1, "the failed rebuild's copy is gone");
    assert!(bad.status.undo.available, "{:?}", bad.status.undo);
    // The report has no run and no recovery.
    let rep = core.get_regen_status().unwrap();
    assert!(rep.running.is_none() && rep.queued.is_none() && rep.recovery.is_none());
    // «Вернуть прежний вывод» is offered (the copy is there, the output untouched).
    let p = status(&rep, RegenTool::Pandora);
    assert!(p.undo.available && p.undo.reason.is_none(), "{:?}", p.undo);
    assert_eq!(p.undo.built_at, Some(record_before_ended.clone()), "built by the first run");
    let json = serde_json::to_value(&p).unwrap();
    assert_eq!(json["undo"]["available"], true);
    // Never alongside a rebuild: refused while one runs or waits.
    lock(&core.regen.run).running = Some(RegenRun {
        tool: RegenTool::Bodyslide,
        unattended: true,
        phase: RunPhase::Running,
        started_at: None,
        detail: None,
        event_id: None,
    });
    let e = core.undo_rebuild(RegenTool::Pandora).unwrap_err();
    assert!(e.0.contains("Сейчас идёт или ждёт пересборка BodySlide"), "{e}");
    // An undo cannot be interrupted, and says so.
    lock(&core.regen.run).undoing = true;
    let e = core.cancel_rebuild().unwrap_err();
    assert!(e.0.starts_with("Возврат прежнего вывода нельзя прервать"), "{e}");
    lock(&core.regen.run).undoing = false;
    let queued = lock(&core.regen.run).running.take();
    lock(&core.regen.run).queued = queued;
    assert!(core.undo_rebuild(RegenTool::Pandora).is_err(), "a queued rebuild blocks it too");
    lock(&core.regen.run).queued = None;
    // Undo: the previous output (of the good rebuild's predecessor) and its record come back.
    let u = core.undo_rebuild(RegenTool::Pandora).unwrap();
    assert!(!f.inst.join(r"dxmod\regen\run.json").exists(), "the undo journal is gone");
    assert!(u.ok, "{}", u.message);
    assert_eq!(tree_text(&out), tree_text_of(&before), "the previous output, byte for byte");
    let p = u.status;
    assert_eq!(p.verdict, RegenVerdict::Stale, "the previous record is back: {}", texts(&p));
    assert!(!p.undo.available);
    assert_eq!(p.undo.reason.as_deref(), Some("Прежний вывод уже возвращён."));
    assert!(lock(&core.regen.run).running.is_none(), "the undo's turn is released");
    let e = core.undo_rebuild(RegenTool::Pandora).unwrap_err();
    assert!(e.0.contains("Вернуть прежний вывод Pandora нечего."), "{e}");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

fn rg_active(out: &Path) -> Vec<(String, bool, i64)> {
    doryx_insight::regen::parse_active_mods(&read(&out.join(r"Pandora_Engine\ActiveMods.json")))
        .unwrap()
        .into_iter()
        .map(|e| (e.code, e.active, e.priority))
        .collect()
}

/// (relative path, bytes) of every file below `dir`.
fn tree_text(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    tree(dir).into_iter().map(|(k, (_, _, b))| (k, b)).collect()
}

fn tree_text_of(t: &BTreeMap<String, (u64, u64, Vec<u8>)>) -> BTreeMap<String, Vec<u8>> {
    t.iter().map(|(k, (_, _, b))| (k.clone(), b.clone())).collect()
}

/// A power cut in the middle of a Pandora rebuild (the journal says «running», the output is
/// half-written): at the next open the previous output comes back from the copy, the journal
/// goes, the timeline says what happened, and repeating it changes nothing. A cut before the copy
/// was finished leaves the output alone; a staged tool's cut in «merging» finishes the merge.
#[test]
fn a_power_cut_mid_rebuild_is_rolled_back_or_finished_at_the_next_open() {
    // No fake Pandora of another test may run: a running one postpones the recovery.
    let _g = lock(&PROCESS_TESTS);
    let (f, pre, _log_file) = regen_instance("regen-powercut");
    let out = f.mods.join("Pandora_Output OSTIM");
    let dxmod = f.inst.join("dxmod");
    write(&out.join(MASTER), "previous master");
    write(&out.join("Engine.log"), "previous log");
    let before = tree_text(&out);
    // The flow made its copy (with the record of the previous build) and started Pandora; the
    // power went after runTool wrote the NEW record, before «verifying».
    let backup = store::dir(&dxmod).join(r"backups\pandora-2026-11-17_10-00-00");
    let rec_path = store::record_path(&dxmod, "Default", RegenTool::Pandora, "Pandora_Output OSTIM");
    let old_rec = store::Record { tool_version: Some("old build".into()), output_mod: "Pandora_Output OSTIM".into(), ..Default::default() };
    store::write_record(&backup.join("record.json.deflate"), &old_rec).unwrap();
    store::backup_tree(
        &out,
        &backup,
        store::BackupManifest {
            kind: "copy".into(),
            profile: "Default".into(),
            tool: "pandora".into(),
            output_mod: Some("Pandora_Output OSTIM".into()),
            output_dir: out.clone(),
            prev_record: Some("record.json.deflate".into()),
            ..Default::default()
        },
    )
    .unwrap();
    store::write_record(&rec_path, &store::Record { tool_version: Some("new build".into()), ..old_rec.clone() }).unwrap();
    let j = store::Journal {
        tool: RegenTool::Pandora,
        profile: "Default".into(),
        output_mod: Some("Pandora_Output OSTIM".into()),
        output_dir: out.clone(),
        phase: RunPhase::Running,
        started_ms: chrono::Utc::now().timestamp_millis() - 60_000,
        unattended: true,
        backup: Some(backup.clone()),
        staging: None,
        merge_backup: None,
        exe_name: Some("Pandora Behaviour Engine+.exe".into()),
        staged: Vec::new(),
        bs_sets: Vec::new(),
        bs_preset: None,
        bs_preset_hash: None,
        undo_of: None,
        undo_aside: None,
        undo_step: 0,
    };
    store::write_journal(&dxmod, &j).unwrap();
    write(&out.join(MASTER), "half");
    write(&out.join(r"meshes\new.hkx"), "new");
    std::fs::remove_file(out.join("Engine.log")).unwrap();
    let (core, _log) = tools_core(&f);
    assert_eq!(tree_text(&out), before, "the previous output came back");
    assert!(!dxmod.join(r"regen\run.json").exists());
    assert_eq!(
        store::read_record(&rec_path).and_then(|r| r.tool_version).as_deref(),
        Some("old build"),
        "the record follows the output: no false «Актуален»"
    );
    assert!(!store::undo_state(&dxmod, "Default", RegenTool::Pandora, Some("Pandora_Output OSTIM"), None).1.available, "that copy is no undo");
    let tl = core.list_timeline(&crate::api::TimelineQuery { limit: 50, before: None }).unwrap();
    let ev = tl.iter().find(|e| e.title.starts_with("Пересборка Pandora прервалась")).unwrap_or_else(|| panic!("{tl:#?}"));
    assert!(ev.title.contains("прежний вывод «Pandora_Output OSTIM» возвращён"), "{}", ev.title);
    assert_eq!(ev.regen.as_ref().map(|r| r.result.as_str()), Some("interrupted"));
    let aside = fs::read_dir(f.inst.join(r"dxmod\replaced")).unwrap().flatten().find(|e| e.file_name().to_string_lossy().contains("regen-interrupted")).unwrap();
    assert_eq!(read(&aside.path().join(r"meshes\new.hkx")), "new", "the half-written file is kept aside");
    assert!(core.get_regen_status().unwrap().recovery.is_none());
    // Repeating the recovery (another open) changes nothing.
    store::write_journal(&dxmod, &j).unwrap();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert_eq!(tree_text(&out), before);
    // Without a previous record the new one goes (no record = not built by DXMod).
    let mut m = store::read_manifest(&backup).unwrap();
    m.prev_record = None;
    m.undone = false;
    store::write_manifest(&backup, &m).unwrap();
    store::write_record(&rec_path, &store::Record { tool_version: Some("new build".into()), ..old_rec.clone() }).unwrap();
    store::write_journal(&dxmod, &j).unwrap();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert!(!rec_path.exists(), "the new record of the rolled-back build is gone");
    // A cut in «verifying»: the tool finished and its run was accepted, so the new output and its
    // record stay, and the copy becomes the undo.
    write(&out.join(MASTER), "new master");
    let new_out = tree_text(&out);
    store::write_record(&rec_path, &store::Record { tool_version: Some("new build".into()), ..old_rec.clone() }).unwrap();
    let mut m = store::read_manifest(&backup).unwrap();
    m.undone = false;
    store::write_manifest(&backup, &m).unwrap();
    store::write_journal(&dxmod, &store::Journal { phase: RunPhase::Verifying, ..j.clone() }).unwrap();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert_eq!(tree_text(&out), new_out, "the finished build stays");
    assert_eq!(store::read_record(&rec_path).and_then(|r| r.tool_version).as_deref(), Some("new build"));
    let tl = core.list_timeline(&crate::api::TimelineQuery { limit: 50, before: None }).unwrap();
    assert!(tl.iter().any(|e| e.title.contains("сборка закончена, новый вывод «Pandora_Output OSTIM» оставлен")), "{tl:#?}");
    assert!(store::undo_state(&dxmod, "Default", RegenTool::Pandora, Some("Pandora_Output OSTIM"), None).1.available);
    // Back to the state the next checks expect.
    write(&out.join(MASTER), "previous master");
    // A cut before the copy was finished: the output is not touched, the partial copy goes.
    let partial = store::dir(&dxmod).join(r"backups\pandora-2026-11-17_11-00-00");
    write(&partial.join(r"files\Engine.log"), "partial");
    store::write_journal(&dxmod, &store::Journal { phase: RunPhase::Preparing, backup: Some(partial.clone()), ..j.clone() }).unwrap();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert_eq!(tree_text(&out), before);
    assert!(!partial.exists() && !dxmod.join(r"regen\run.json").exists());
    // A staged tool cut in «merging»: the merge is finished, the replaced file kept.
    let bs_out = f.mods.join("Bodyslide Output ORIGINAL");
    write(&bs_out.join(r"meshes\a\b_1.nif"), "old b");
    let staging = dxmod.join(r"tool-output\bodyslide-x");
    write(&staging.join(r"meshes\a\b_1.nif"), "new b");
    write(&staging.join(r"meshes\a\c_1.nif"), "new c");
    let merge_backup = dxmod.join(r"replaced\Bodyslide Output ORIGINAL x");
    store::write_journal(
        &dxmod,
        &store::Journal {
            tool: RegenTool::Bodyslide,
            output_mod: Some("Bodyslide Output ORIGINAL".into()),
            output_dir: bs_out.clone(),
            phase: RunPhase::Merging,
            backup: None,
            staging: Some(staging.clone()),
            merge_backup: Some(merge_backup.clone()),
            exe_name: None,
            staged: vec![r"meshes\a\b_1.nif".into(), r"meshes\a\c_1.nif".into()],
            bs_sets: vec!["New Outfit".into()],
            ..j.clone()
        },
    )
    .unwrap();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert_eq!(read(&bs_out.join(r"meshes\a\b_1.nif")), "new b");
    assert_eq!(read(&bs_out.join(r"meshes\a\c_1.nif")), "new c");
    assert_eq!(read(&merge_backup.join(r"meshes\a\b_1.nif")), "old b");
    assert!(!staging.exists() && !dxmod.join(r"regen\run.json").exists());
    // The finished merge has its undo, and its record is written by the next scan.
    let (found, undo) = store::undo_state(&dxmod, "Default", RegenTool::Bodyslide, Some("Bodyslide Output ORIGINAL"), None);
    assert!(undo.available && found.is_some_and(|(_, m)| m.kind == "merge" && m.merged.len() == 2), "{undo:?}");
    assert!(dxmod.join(r"regen\pending-record.json").exists());
    core.get_regen_status().unwrap();
    let rec = store::read_record(&store::record_path(&dxmod, "Default", RegenTool::Bodyslide, "Bodyslide Output ORIGINAL")).unwrap();
    assert_eq!(rec.sets, ["new outfit"]);
    assert!(!dxmod.join(r"regen\pending-record.json").exists());
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

/// The status is per profile: «Lore» has its own output mod «Pandora_Output» (OSTIM is off
/// there), records are kept per profile, and a profile whose only output is off says so.
#[test]
fn outputs_and_records_are_per_profile() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let (f, pre, _log_file) = regen_instance("regen-profiles");
    let lore_out = f.mods.join("Pandora_Output");
    write(&lore_out.join(r"Pandora_Engine\ActiveMods.json"), ACTIVE);
    write(&lore_out.join("Engine.log"), engine_log(&["TK Dodge Standalone", "Pandora Base"], &["FNIS_AnimA_List"]));
    // Built on the author's PC: its list names another drive.
    write(&lore_out.join(r"Pandora_Engine\PreviousOutput.txt"), "E:\\Author\\TRUE AE\\mods\\Pandora_Output\\meshes\\a.hkx\r\n");
    for (name, ostim, lore) in [("Lore", "-", "+"), ("Off", "-", "-")] {
        let dir = f.inst.join("profiles").join(name);
        for e in fs::read_dir(&f.profile).unwrap().flatten().filter(|e| e.path().is_file()) {
            let mut data = fs::read(e.path()).unwrap();
            if e.file_name() == "modlist.txt" {
                let t = String::from_utf8(data).unwrap();
                data = t
                    .replace("+Pandora_Output OSTIM\r\n", &format!("{ostim}Pandora_Output OSTIM\r\n"))
                    .replace("-Pandora_Output\r\n", &format!("{lore}Pandora_Output\r\n"))
                    .into_bytes();
            }
            write(&dir.join(e.file_name()), data);
        }
    }
    backdate(&f.base);
    let (core, _log) = tools_core(&f);
    core.set_tool_output_mod("pandora", Some("Pandora_Output OSTIM")).unwrap();
    core.run_tool("pandora").unwrap();
    assert_eq!(status(&core.get_regen_status().unwrap(), RegenTool::Pandora).basis, RegenBasis::Record);
    core.set_active_profile("Lore").unwrap();
    let r = core.get_regen_status().unwrap();
    assert_eq!(r.profile, "Lore");
    let p = status(&r, RegenTool::Pandora);
    let o = p.output.clone().unwrap();
    assert_eq!((o.mod_name.as_str(), o.built_by, o.enabled), ("Pandora_Output", "elsewhere", true), "{p:#?}");
    assert_eq!(p.basis, RegenBasis::Log, "Default's record is not Lore's");
    assert_eq!(p.verdict, RegenVerdict::Fresh, "{}", texts(&p));
    let elsewhere = p.reasons.iter().find(|r| r.kind == "built-elsewhere").unwrap();
    assert!(elsewhere.text.contains("собран не на этом ПК (автором сборки). Набор патчей и списков совпадает с нынешним"), "{}", elsewhere.text);
    assert!(!f.inst.join(r"dxmod\regen\records\Lore").exists());
    // A profile with every Pandora output off: «Вывод выключен в профиле», never turned on.
    core.set_active_profile("Off").unwrap();
    let p = status(&core.get_regen_status().unwrap(), RegenTool::Pandora);
    assert_eq!(p.verdict, RegenVerdict::OutputOff, "{p:#?}");
    assert!(p.rebuild.blocked.as_deref().is_some_and(|b| b.contains("выключен в этом профиле")), "{:?}", p.rebuild);
    let e = core.rebuild_output(RegenTool::Pandora, true, RegenOpts::default()).unwrap_err();
    assert!(e.0.contains("выключен"), "{e}");
    assert!(read(&f.inst.join(r"profiles\Off\modlist.txt")).contains("-Pandora_Output OSTIM\r\n"));
    // Window-only tools refuse an unattended rebuild with an honest text.
    let e = core.rebuild_output(RegenTool::Synthesis, true, RegenOpts::default()).unwrap_err();
    assert!(e.0.starts_with("Synthesis нельзя запустить без окна"), "{e}");
    // Settings round-trip; autoPandora is off by default.
    let s = core.get_regen_settings().unwrap();
    assert_eq!(s, RegenSettings { auto_pandora: false, toast: true, offer_before_launch: true });
    let s2 = core.set_regen_settings(RegenSettings { toast: false, ..s }).unwrap();
    assert!(!core.get_regen_settings().unwrap().toast && !s2.auto_pandora);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

/// Read-only on the owner's build (§1 of the design note): the numbers per tool, the scan time,
/// and nothing written into the instance.
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_regen() {
    const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
    let inst_dir = Path::new(INSTANCE);
    let stamp = |p: &Path| fs::metadata(p).map(|m| (m.len(), m.last_write_time())).ok();
    let mut watched = vec![inst_dir.join("ModOrganizer.ini")];
    for prof in ["V5.4 NO-LORE", "V5.4 LORE"] {
        for n in ["modlist.txt", "plugins.txt", "loadorder.txt", "settings.ini"] {
            watched.push(inst_dir.join("profiles").join(prof).join(n));
        }
    }
    for o in ["Pandora_Output OSTIM", "Pandora_Output"] {
        watched.push(inst_dir.join("mods").join(o).join(r"Pandora_Engine\ActiveMods.json"));
        watched.push(inst_dir.join("mods").join(o).join("Engine.log"));
    }
    let before: Vec<_> = watched.iter().map(|p| stamp(p)).collect();
    let dxmod_before: Vec<String> = fs::read_dir(inst_dir.join("dxmod")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    // DXMod's own records may exist (a live rebuild): this test only reads them.
    let regen_before = tree_meta(&inst_dir.join(r"dxmod\regen"));
    let base = scratch("real-regen");
    let (sink, _log) = recorder();
    let core = Core::new(
        CoreOptions {
            paths: RuntimePaths { data_dir: base.join("dxmod-data"), usvfs_dir: PathBuf::new(), helper_exe: PathBuf::new() },
            user_dirs: None,
        },
        sink,
    );
    core.mark_ready();
    let summary = core.open_instance(INSTANCE).unwrap();
    println!("profile {}", summary.active_profile);
    for prof in ["V5.4 NO-LORE", "V5.4 LORE"] {
        core.set_active_profile(prof).unwrap();
        assert!(core.wait_background(Duration::from_secs(900)));
        let t = Instant::now();
        let cold = core.run_preflight_scan().unwrap();
        println!(
            "\n===== {prof}: scan 1: {:.1} s (walk {} ms, read {} ms, checks {} ms; regen stage {} ms, plugin facts {} ms, units {})",
            t.elapsed().as_secs_f64(),
            cold.walk_ms,
            cold.read_ms,
            cold.checks_ms,
            cold.regen_ms,
            cold.regen_world_ms,
            cold.regen_units
        );
        let t = Instant::now();
        let warm = core.run_preflight_scan().unwrap();
        println!(
            "scan 2 (warm): {:.1} s (walk {} ms, read {} ms, checks {} ms; regen stage {} ms, plugin facts {} ms)",
            t.elapsed().as_secs_f64(),
            warm.walk_ms,
            warm.read_ms,
            warm.checks_ms,
            warm.regen_ms,
            warm.regen_world_ms
        );
        let t = Instant::now();
        let r = core.get_regen_status().unwrap();
        println!("getRegenStatus: {} ms, evaluation {} ms", t.elapsed().as_millis(), r.duration_ms);
        let snap = core.regen_snapshot().unwrap();
        println!(
            "snapshot: {} patches, {} without info {:?}, {} FNIS lists, {} rejected, {} slider sets, {} presets, {} active plugins",
            snap.pandora.patches.len(),
            snap.pandora.no_info.len(),
            snap.pandora.no_info,
            snap.pandora.fnis.len(),
            snap.pandora.rejected.len(),
            snap.bodyslide.sets.len(),
            snap.bodyslide.presets.len(),
            snap.plugins.len()
        );
        println!("rejected lists: {:?}", snap.pandora.rejected);
        for s in &r.items {
            println!(
                "\n--- {:?} {:?} basis {:?} | output {:?} | reasons {} | units {} files {}",
                s.tool,
                s.verdict,
                s.basis,
                s.output.as_ref().map(|o| (&o.mod_name, o.enabled, &o.built_at, o.built_at_source, o.built_by, &o.shared_with_profiles)),
                s.reason_count,
                s.inputs.units,
                s.inputs.files
            );
            for x in s.reasons.iter().take(12) {
                println!("  [{} {:?} {} count {:?}] {}", x.kind, x.certainty, x.severity, x.count, x.text);
            }
            for n in &s.notes {
                println!("  note: {n}");
            }
            println!("  plan: {} blocked {:?} est {:?} new {:?} warn {:?}", s.rebuild.mode, s.rebuild.blocked, s.rebuild.estimate_text, s.rebuild.new_patches.len(), s.rebuild.warnings);
        }
        let reason = |t: RegenTool, id: &str| status(&r, t).reasons.iter().find(|x| x.id == id).cloned();
        if prof == "V5.4 LORE" {
            let p = status(&r, RegenTool::Pandora);
            let o = p.output.clone().unwrap();
            assert_eq!((o.mod_name.as_str(), o.built_by), ("Pandora_Output", "elsewhere"), "LORE has its own output, built by the author");
            assert!(p.reasons.iter().any(|x| x.kind == "built-elsewhere"), "{}", texts(&p));
        }
        if prof == "V5.4 NO-LORE" {
            let p = status(&r, RegenTool::Pandora);
            assert_eq!(p.verdict, RegenVerdict::Fresh, "Pandora is fresh against DXMod's 16.11 20:41 run");
            let o = p.output.clone().unwrap();
            assert_eq!((o.mod_name.as_str(), o.built_by), ("Pandora_Output OSTIM", "dxmod"));
            assert_eq!(snap.pandora.fnis.len(), 188, "the lists Pandora takes (Engine.log: 188 «FNIS Mod»)");
            assert_eq!(snap.pandora.rejected.len(), 8);
            let syn = status(&r, RegenTool::Synthesis);
            assert_eq!(syn.verdict, RegenVerdict::LikelyStale);
            let order = reason(RegenTool::Synthesis, "plugin-order").unwrap();
            assert_eq!((order.count, order.plugins.len()), (Some(104), 46), "104 new, 46 relevant");
            assert!(order.text.starts_with("Synthesis.esp собран 29.10 автором сборки (по журналу Synthesis)."), "{}", order.text);
            assert!(order.text.contains("Убраны: «") && order.text.contains("и ещё 2.") && order.text.contains("в 3 местах."), "{}", order.text);
            assert_eq!(syn.reason_count, 1, "said once: {}", texts(&syn));
            let dl = status(&r, RegenTool::Dyndolod);
            assert_eq!(dl.undo.reason.as_deref(), Some("DXMod этот вывод не пересобирал: прежнего вывода у него нет."));
            let xl = reason(RegenTool::Xlodgen, "plugin-added").unwrap();
            assert!(xl.text.starts_with("LOD земли, вероятно, собран 11.09 (по журналу xLODGen) на 2193 плагинах."), "{}", xl.text);
            assert!(xl.text.contains("39 активных плагинов") && xl.text.contains("2786 участков") && xl.text.ends_with("Связь журнала с выводом не доказана."), "{}", xl.text);
            let tg = status(&r, RegenTool::Texgen);
            assert!(tg.reasons.iter().all(|x| !x.text.contains("сам DynDOLOD советует")), "TexGen has its own words: {}", texts(&tg));
            let dyn_ = status(&r, RegenTool::Dyndolod);
            assert_eq!(dyn_.verdict, RegenVerdict::MaybeStale);
            assert_eq!(reason(RegenTool::Dyndolod, "plugin-added").and_then(|x| x.count), Some(12));
            // The design note counted 3 733 built / 41 nowhere: its scratch script kept the trailing
            // `\` of `OutputPath` (`meshes\x\` + `\` + file), so 11 outputs were counted twice and
            // 25 not found. BodySlide adds the separator itself; with it trimmed the same script gives
            // these numbers (4 128 distinct outputs).
            let bs = status(&r, RegenTool::Bodyslide);
            assert!(
                bs.notes[0].starts_with("Моделей в проектах BodySlide: 4128. Собраны в выводы BodySlide: 3747; есть только готовые модели модов: 365; нет нигде: 16."),
                "{}",
                bs.notes[0]
            );
        }
    }
    let after: Vec<_> = watched.iter().map(|p| stamp(p)).collect();
    assert_eq!(before, after, "the instance's lists and Pandora outputs are untouched");
    let dxmod_after: Vec<String> = fs::read_dir(inst_dir.join("dxmod")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(dxmod_before, dxmod_after, "nothing new in <instance>\\dxmod");
    assert_eq!(regen_before, tree_meta(&inst_dir.join(r"dxmod\regen")), "dxmod\\regen untouched (only read)");
}

/// BodySlide by its command line (5.8.2: `--groupbuild` with DXMod's group file mapped into the
/// run's VFS): a new project with no model is «Вероятно устарел»; without a known preset the plan
/// stays in the window; with the owner's preset the build goes to a staging folder, is judged by
/// `Log_BS.txt` and the expected files, merged into the output mod and recorded; undo takes the
/// merged files out again.
#[test]
fn bodyslide_rebuilds_by_its_command_line_into_a_staging_folder() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let f = super::tools::tools_instance("regen-bodyslide");
    let m = &f.mods;
    let bs = m.join(r"BodySlide and Outfit Studio\CalienteTools\BodySlide");
    let osp = |set: &str, path: &str, file: &str| {
        format!(
            "<?xml version=\"1.0\"?>\r\n<SliderSetInfo version=\"1\">\r\n<SliderSet name=\"{set}\">\r\n<DataFolder>{set}</DataFolder>\r\n\
             <SourceFile>{set}.nif</SourceFile>\r\n<OutputPath>{path}</OutputPath>\r\n<OutputFile GenWeights=\"true\">{file}</OutputFile>\r\n\
             </SliderSet>\r\n</SliderSetInfo>\r\n"
        )
    };
    let sets = r"CalienteTools\BodySlide\SliderSets";
    write(&m.join("Old 3BA Armor").join(sets).join("Old 3BA.osp"), osp("Old 3BA", r"meshes\armor\old", "a"));
    write(&m.join(r"Bodyslide Output ORIGINAL\meshes\armor\old\a_0.nif"), "built a0");
    write(&m.join(r"Bodyslide Output ORIGINAL\meshes\armor\old\a_1.nif"), "built a1");
    write(&bs.join(r"SliderPresets\My.xml"), "<SliderPresets>\r\n<Preset name=\"My Preset\" set=\"CBBE 3BBB Body Amazing\">\r\n<SetSlider name=\"x\" size=\"big\" value=\"0\"/>\r\n</Preset>\r\n</SliderPresets>\r\n");
    write(&bs.join("BodySlide.xml"), "<BodySlideConfig>\r\n    <BuildMorphs>true</BuildMorphs>\r\n    <SelectedPreset>My Preset</SelectedPreset>\r\n</BodySlideConfig>\r\n");
    write(&bs.join("Log_BS.txt"), "[#Log Sun Nov  1 23:38:27 2026]\n[23:38:27][3]\tBodySlideApp.cpp(147): Initializing BodySlide...\n");
    let modlist = f.profile.join("modlist.txt");
    write(&modlist, format!("{}+Old 3BA Armor\r\n", read(&modlist)));
    backdate(&f.base);
    // Installed after the last build (the output's files are an hour old): a 3BA outfit with no
    // model anywhere.
    let new = m.join("New Outfit 3BA");
    write(&new.join(sets).join("New Outfit.osp"), osp("New Outfit 3BA", r"meshes\armor\new", "b"));
    write(&new.join(r"CalienteTools\BodySlide\ShapeData\New Outfit 3BA\New Outfit 3BA.nif"), "shape");
    write(&modlist, format!("{}+New Outfit 3BA\r\n", read(&modlist)));
    let (core, _log) = tools_core(&f);
    let s = status(&core.get_regen_status().unwrap(), RegenTool::Bodyslide);
    assert_eq!(s.verdict, RegenVerdict::LikelyStale, "{}", texts(&s));
    let unbuilt = s.reasons.iter().find(|x| x.kind == "set-new-unbuilt").unwrap_or_else(|| panic!("{}", texts(&s)));
    assert!(unbuilt.text.contains("установлен «New Outfit 3BA»: 1 модели нет в сборке — пока их не собрать, эти вещи могут быть невидимыми."), "{}", unbuilt.text);
    // The plan: one outfit, the preset of the window offered first, no preset chosen yet.
    let plan = core.plan_rebuild(RegenTool::Bodyslide).unwrap();
    assert_eq!((plan.outfits, plan.preset.as_deref(), plan.mode), (Some(1), None, "window"), "{plan:#?}");
    assert_eq!(plan.presets.first().map(String::as_str), Some("My Preset"));
    assert!(plan.warnings.iter().any(|w| w.contains("BodySlide 5.8.2 может показать окно")), "{:?}", plan.warnings);
    let e = core.rebuild_output(RegenTool::Bodyslide, true, RegenOpts::default()).unwrap_err();
    assert!(e.0.contains("Выберите пресет"), "{e}");
    let orig = m.join("Bodyslide Output ORIGINAL");
    let before = tree_text(&orig);
    let r = core
        .rebuild_output(RegenTool::Bodyslide, true, RegenOpts { preset: Some("My Preset".into()), ..RegenOpts::default() })
        .unwrap();
    assert!(r.ok, "{}", r.message);
    assert!(r.message.starts_with("BodySlide собрал 1 комплект с пресетом «My Preset» и перенёс в «Bodyslide Output ORIGINAL»"), "{}", r.message);
    for n in ["b_0.nif", "b_1.nif"] {
        assert_eq!(read(&orig.join(r"meshes\armor\new").join(n)), "bs-sim New Outfit 3BA My Preset");
    }
    assert!(read(&bs.join("Log_BS.txt")).contains("All group build sets processed successfully!"));
    assert!(!f.inst.join(r"dxmod\tool-input").read_dir().is_ok_and(|mut d| d.next().is_some()), "the group file is gone");
    let rec = store::read_record(&f.inst.join(r"dxmod\regen\records\Default\bodyslide--Bodyslide Output ORIGINAL.json.deflate")).unwrap();
    assert_eq!((rec.sets.clone(), rec.preset.as_deref()), (vec!["new outfit 3ba".to_string()], Some("My Preset")));
    assert!(rec.preset_hash.is_some());
    assert_eq!((r.status.verdict, r.status.basis), (RegenVerdict::Fresh, RegenBasis::Record), "{}", texts(&r.status));
    let tl = core.list_timeline(&crate::api::TimelineQuery { limit: 50, before: None }).unwrap();
    let ev = tl.iter().find(|e| e.title == "Пересборка: BodySlide").unwrap_or_else(|| panic!("{tl:#?}"));
    assert_eq!(ev.regen.as_ref().map(|x| (x.tool, x.result.as_str())), Some((RegenTool::Bodyslide, "ok")));
    // Undo: the merged models leave the output (kept aside), the record goes.
    let u = core.undo_rebuild(RegenTool::Bodyslide).unwrap();
    assert!(u.ok, "{}", u.message);
    assert_eq!(tree_text(&orig), before);
    assert_eq!(u.status.verdict, RegenVerdict::LikelyStale, "{}", texts(&u.status));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

/// An undo cut by a power cut (its journal written, the output half brought back) is finished at
/// the next open: the output equals the copy, the record is the previous one, the copy is used.
/// The same for a staged build's undo, whose replaced files sit in folders the output also has.
#[test]
fn an_undo_cut_by_a_power_cut_is_finished_at_the_next_open() {
    let _g = lock(&PROCESS_TESTS);
    let (f, pre, _log_file) = regen_instance("regen-undo-cut");
    let dxmod = f.inst.join("dxmod");
    let out = f.mods.join("Pandora_Output OSTIM");
    // The previous output and its record, copied by a rebuild.
    write(&out.join(MASTER), "previous master");
    write(&out.join("Engine.log"), "previous log");
    let previous = tree_text(&out);
    let backup = store::dir(&dxmod).join(r"backups\pandora-2026-11-17_12-00-00");
    let old_rec = store::Record { tool_version: Some("previous build".into()), output_mod: "Pandora_Output OSTIM".into(), ..Default::default() };
    store::write_record(&backup.join("record.json.deflate"), &old_rec).unwrap();
    let mut m = store::backup_tree(
        &out,
        &backup,
        store::BackupManifest {
            kind: "copy".into(),
            profile: "Default".into(),
            tool: "pandora".into(),
            output_mod: Some("Pandora_Output OSTIM".into()),
            output_dir: out.clone(),
            prev_record: Some("record.json.deflate".into()),
            ..Default::default()
        },
    )
    .unwrap();
    // The rebuild's output and record.
    write(&out.join(MASTER), "rebuilt master, longer");
    write(&out.join(r"meshes\new.hkx"), "new");
    m.set_after(store::list_tree(&out));
    store::write_manifest(&backup, &m).unwrap();
    let rec_path = store::record_path(&dxmod, "Default", RegenTool::Pandora, "Pandora_Output OSTIM");
    store::write_record(&rec_path, &store::Record { tool_version: Some("rebuilt".into()), ..old_rec.clone() }).unwrap();
    // The undo started: journal written, one file already back, then the power went.
    let aside = dxmod.join(r"replaced\Pandora_Output OSTIM undo x");
    let j = store::Journal {
        tool: RegenTool::Pandora,
        profile: "Default".into(),
        output_mod: Some("Pandora_Output OSTIM".into()),
        output_dir: out.clone(),
        phase: RunPhase::Running,
        started_ms: chrono::Utc::now().timestamp_millis(),
        unattended: false,
        backup: None,
        staging: None,
        merge_backup: None,
        exe_name: None,
        staged: Vec::new(),
        bs_sets: Vec::new(),
        bs_preset: None,
        bs_preset_hash: None,
        undo_of: Some(backup.clone()),
        undo_aside: Some(aside.clone()),
        undo_step: 1,
    };
    store::write_journal(&dxmod, &j).unwrap();
    write(&out.join(MASTER), "previous master");
    let (core, _log) = tools_core(&f);
    assert_eq!(tree_text(&out), previous, "the undo was finished");
    assert_eq!(store::read_record(&rec_path).and_then(|r| r.tool_version).as_deref(), Some("previous build"));
    assert!(store::read_manifest(&backup).unwrap().undone);
    assert!(!dxmod.join(r"regen\run.json").exists());
    assert_eq!(read(&aside.join(r"meshes\new.hkx")), "new", "the rebuild's file kept aside");
    let tl = core.list_timeline(&crate::api::TimelineQuery { limit: 50, before: None }).unwrap();
    assert!(tl.iter().any(|e| e.title.starts_with("Возврат прежнего вывода Pandora прервался") && e.regen.is_none()), "{tl:#?}");
    assert_eq!(
        store::undo_state(&dxmod, "Default", RegenTool::Pandora, Some("Pandora_Output OSTIM"), None).1.reason.as_deref(),
        Some("Прежний вывод уже возвращён.")
    );
    // A staged build's undo cut before anything moved: the merged model leaves, the replaced one
    // (in `meshes\…`, a folder the output also has) comes back.
    let bs = f.mods.join("Bodyslide Output ORIGINAL");
    write(&bs.join(r"meshes\a\b_1.nif"), "rebuilt b");
    write(&bs.join(r"meshes\a\keep.nif"), "keep");
    let replaced = dxmod.join(r"replaced\Bodyslide Output ORIGINAL t");
    write(&replaced.join(r"meshes\a\b_1.nif"), "old b");
    let bs_backup = store::dir(&dxmod).join(r"backups\bodyslide-2026-11-17_12-00-00");
    let mut bm = store::BackupManifest {
        kind: "merge".into(),
        profile: "Default".into(),
        tool: "bodyslide".into(),
        output_mod: Some("Bodyslide Output ORIGINAL".into()),
        output_dir: bs.clone(),
        complete: true,
        merged: vec![r"meshes\a\b_1.nif".into()],
        aside: Some(replaced.clone()),
        ..Default::default()
    };
    bm.set_after(bm.current());
    store::write_manifest(&bs_backup, &bm).unwrap();
    let bs_aside = dxmod.join(r"replaced\Bodyslide Output ORIGINAL undo x");
    store::write_journal(
        &dxmod,
        &store::Journal {
            tool: RegenTool::Bodyslide,
            output_mod: Some("Bodyslide Output ORIGINAL".into()),
            output_dir: bs.clone(),
            undo_of: Some(bs_backup.clone()),
            undo_aside: Some(bs_aside.clone()),
            ..j.clone()
        },
    )
    .unwrap();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert_eq!(read(&bs.join(r"meshes\a\b_1.nif")), "old b", "the replaced model is back");
    assert_eq!(read(&bs.join(r"meshes\a\keep.nif")), "keep");
    assert_eq!(read(&bs_aside.join(r"meshes\a\b_1.nif")), "rebuilt b");
    assert!(!replaced.exists(), "emptied");
    assert!(store::read_manifest(&bs_backup).unwrap().undone && !dxmod.join(r"regen\run.json").exists());
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

/// One folder with a list per creature (the real canine case: `<mod>_canine` without a graph,
/// `<mod>_dog` and `<mod>_wolf` taken by the dog and the wolf project): a record at a run is
/// «Актуален» right after it; a change of the dog list alone is exactly one reason naming it; a
/// version-1 record (one unit for the whole folder) is not used.
#[test]
fn every_creature_list_of_a_folder_is_its_own_input() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let (f, pre, log_file) = regen_instance("regen-canine");
    let canine = f.mods.join(r"BASE - Baka Motion Data Pack\meshes\actors\canine");
    let dog_list = canine.join(r"animations\BaboMotionData\FNIS_BaboMotionData_dog_List.txt");
    write(&canine.join(r"animations\BaboMotionData\FNIS_BaboMotionData_canine_List.txt"), "b c1 c1.hkx\r\n");
    write(&dog_list, "b d1 d1.hkx\r\nb d2 d2.hkx\r\n");
    write(&canine.join(r"animations\BaboMotionData\FNIS_BaboMotionData_wolf_List.txt"), "b w1 w1.hkx\r\n");
    write(&canine.join(r"behaviors\FNIS_BaboMotionData_dog_Behavior.hkx"), "dog graph");
    write(&canine.join(r"behaviors wolf\FNIS_BaboMotionData_wolf_Behavior.hkx"), "wolf graph");
    let modlist = f.profile.join("modlist.txt");
    write(&modlist, format!("{}+BASE - Baka Motion Data Pack\r\n", read(&modlist)));
    write(
        &log_file,
        engine_log(
            &["TK Dodge Standalone", "Pandora Base"],
            &["FNIS_AnimA_List", "FNIS_BaboMotionData_dog_List", "FNIS_BaboMotionData_wolf_List"],
        ),
    );
    backdate(&f.base);
    let (core, _log) = tools_core(&f);
    core.set_tool_output_mod("pandora", Some("Pandora_Output OSTIM")).unwrap();
    core.run_tool("pandora").unwrap();
    let rec_path = f.inst.join(r"dxmod\regen\records\Default\pandora--Pandora_Output OSTIM.json.deflate");
    let rec = store::read_record(&rec_path).unwrap();
    assert_eq!(rec.version, store::RECORD_VERSION);
    let fnis: Vec<&String> = rec.units.keys().filter(|k| k.starts_with("fnis:canine:")).collect();
    assert_eq!(fnis, ["fnis:canine:babomotiondata:dog", "fnis:canine:babomotiondata:wolf"]);
    // Right after the run: «Актуален», no reason at all.
    let p = status(&core.get_regen_status().unwrap(), RegenTool::Pandora);
    assert_eq!((p.verdict, p.basis, p.reason_count), (RegenVerdict::Fresh, RegenBasis::Record, 0), "{}", texts(&p));
    assert!(p.notes.iter().any(|n| n.contains("FNIS_BaboMotionData_canine_List")), "the canine list is rejected: {:?}", p.notes);
    // Only the dog list changes: exactly one reason, naming it.
    write(&dog_list, "b d1 d1.hkx\r\nb d2 d2.hkx\r\nb d3 d3.hkx\r\n");
    core.set_active_profile("Default").unwrap();
    let p = status(&core.get_regen_status().unwrap(), RegenTool::Pandora);
    assert_eq!((p.verdict, p.reason_count), (RegenVerdict::Stale, 1), "{}", texts(&p));
    let r = &p.reasons[0];
    assert_eq!((r.kind, r.id.as_str()), ("fnis-changed", "fnis-changed:fnis:canine:babomotiondata:dog"));
    assert!(r.text.contains("«FNIS_BaboMotionData_dog_List»") && r.text.contains("«BASE - Baka Motion Data Pack»"), "{}", r.text);
    // A record of the old scheme (version 1) is not used: the output falls back to Engine.log.
    let mut old = rec.clone();
    old.version = 1;
    store::write_record(&rec_path, &old).unwrap();
    core.set_active_profile("Default").unwrap();
    let p = status(&core.get_regen_status().unwrap(), RegenTool::Pandora);
    assert_eq!(p.basis, RegenBasis::Log, "{}", texts(&p));
    assert!(p.reasons.iter().all(|r| r.certainty != Certainty::Exact), "{}", texts(&p));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}
