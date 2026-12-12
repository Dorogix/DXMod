//! Small synthetic logs (built from the formats of the owner's real logs and the binaries'
//! strings), plus `#[ignore]` read-only checks of the owner's real `Papyrus.{0..3}.log` against the
//! numbers of the design note §1.3 / §1.4.

use super::*;
use crate::ess::{RunningFacts, ThreadGroupFacts};

/// `[11/16/2026 - 05:42:25PM] text` at naive second `t` of 16.11.2026 (t = seconds after 17:00).
fn at(t: i64, text: &str) -> String {
    let base = naive_secs(2026, 11, 16, 17, 0, 0) + t;
    let (y, mo, d, h, mi, s) = naive_parts(base);
    let (h12, p) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("[{mo:02}/{d:02}/{y} - {h12:02}:{mi:02}:{s:02}{p}] {text}\n")
}

fn t0(t: i64) -> i64 {
    naive_secs(2026, 11, 16, 17, 0, 0) + t
}

/// A session: main menu, a load from the menu (burst, freeze, thaw, post-load), play with a
/// repeating error, a stack dump with a Papyrus Tweaks summary, a save, a failed stack write.
fn session_log() -> String {
    let mut s = String::new();
    s += &at(0, "Papyrus log opened (PC)");
    s += &at(0, "Update budget: 1.200000ms (Extra tasklet budget: 1.200000ms, Load screen budget: 2000.000000ms)");
    s += &at(0, "Memory page: 128 (min) 512 (max) 500000 (max total)");
    s += &at(1, "Cannot open store for class \"raf_pantheontrackerstoragescript\", missing file?");
    s += &at(2, "Error: Script CYR_SF_CYRMountainWatchMS02Av_020E5B6C cannot be bound to  (1F0E5B6C) because the script does not exist or is not currently loaded");
    s += &at(2, "Error: Unable to bind script DefeatDALeftForDead (DefeatDALeftForDead->daymoyl_QuestTemplate) to DefeatPALeftForDead (D60C1173) because their base types do not match");
    s += &at(3, "Error: Unable to link \"sslAnimationFactory\" - the parent of \"zbfsexlab\".");
    s += &at(3, "Error: Failed to find variable ::Squishing_var used in zbfsexlab.PillorySex02()");
    s += &at(3, "error: Native static function DetachMesh could find no matching static function on linked type NiOverride. Function will not be bound.");
    // Quiet in the menu, then the load: a burst one second before the freeze.
    for k in 0..3 {
        s += &at(300, &format!("WARNING: Property CookingRecipe on script MAG_RecipeRead_Script attached to Item {k} in container  (000A6C0A) cannot be initialized because the script no longer contains that property"));
    }
    s += &at(301, "VM is freezing...");
    s += &at(301, "VM is frozen");
    s += &at(305, "Error: Property RewardAmount on script bqscript attached to CYRBQ02 (1F0D3796) cannot be initialized because the value is the incorrect type");
    s += &at(310, "VM is thawing...");
    // Post-load (10 s): mod checks.
    s += &at(311, "Error: File \"KaidanNSFW.esp\" does not exist or is not currently loaded.");
    s += "stack:\n";
    s += "\t<unknown self>.Game.GetFormFromFile() - \"<native>\" Line ?\n";
    s += "\t[KaiOstimCheck (E94FE9CD)].KaiOstimScript.Maintenance() - \"------------------\" Line 10\n";
    s += "\t[alias Player on quest KaiOstimCheck (E94FE9CD)].OstimPlayerAliasCheck.OnPlayerLoadGame() - \"-------------------------\" Line 6\n";
    s += &at(311, "Error: Cannot call GetFormID() on a None object, aborting function call");
    s += "stack:\n";
    s += "\t[KaiOstimCheck (E94FE9CD)].KaiOstimScript.Maintenance() - \"------------------\" Line 11\n";
    s += &at(312, "[Campfire]============================================");
    // Play: onpcmain.OnUpdate every 30 s, 6 times.
    for k in 0..6 {
        s += &at(330 + k * 30, "Error: Cannot call Is3DLoaded() on a None object, aborting function call");
        s += "stack:\n";
        s += "\t[onpcmainquest (2A000D62)].onpcmain.OnUpdate() - \"onpcmain.psc\" Line 120\n";
    }
    // A stack dump (untimestamped dump lines) and the Papyrus Tweaks summary.
    s += &at(600, "Suspended stack count is over our warning threshold, dumping stacks:");
    for k in 0..4 {
        s += &format!("Dumping stack {k}:\n");
        s += "\tWaiting on other stack for call\n";
        s += "\t[OCollectorMCM (FE123800)].OCollectorMCM.OnConfigManagerReady()\n";
        s += "\t\t\t[akSender]: None\n";
    }
    s += "Dumping stack 4:\n\tWaiting on latent function\n\t[ocollectorarsenal (FE123801)].ocollectorarsenal.ScanArmor()\n";
    s += "\t[ocollectormain (FE123802)].ocollectormain.OnInit()\n";
    s += "###############Stack Dump Summary Start################\n";
    s += "Event: OCollectorMCM.OnConfigManagerReady, Frequency: 192\n";
    s += "Event: ocollectormain.OnInit, Frequency: 1\n";
    s += "###############Stack Dump Summary End##################\n";
    // A save at 700 (the app notes the new .ess), then a failed suspended-stack write.
    s += &at(699, "[Spell Organizer] Saving");
    s += &at(700, "VM is freezing...");
    s += &at(700, "VM is frozen");
    s += &at(701, "VM is thawing...");
    s += &at(702, "Error: Cannot call Is3DLoaded() on a None object, aborting function call");
    s += "stack:\n\t[onpcmainquest (2A000D62)].onpcmain.OnUpdate() - \"onpcmain.psc\" Line 120\n";
    s += &at(800, "Failed to write suspended stack to save game");
    s
}

#[test]
fn stamps_with_and_without_am_pm() {
    let (st, text) = parse_stamp("[11/16/2026 - 05:36:33PM] Papyrus log opened (PC)").unwrap();
    assert_eq!((st.month, st.day, st.year, st.hour, st.pm), (11, 16, 2026, 5, Some(true)));
    assert_eq!(text, "Papyrus log opened (PC)");
    let mut c = Clock::new(None);
    assert_eq!(c.resolve(&st), naive_secs(2026, 11, 16, 17, 36, 33));
    // 12 AM is midnight, 12 PM noon; 1-digit fields.
    let (am12, _) = parse_stamp("[1/2/2026 - 12:00:05AM] x").unwrap();
    assert_eq!(Clock::new(None).resolve(&am12), naive_secs(2026, 1, 2, 0, 0, 5));
    let (pm12, _) = parse_stamp("[1/2/2026 - 12:00:05PM] x").unwrap();
    assert_eq!(Clock::new(None).resolve(&pm12), naive_secs(2026, 1, 2, 12, 0, 5));
    // No designator: the hour that keeps the log monotonic, anchored to the session start.
    let anchor = naive_secs(2026, 11, 13, 23, 26, 0);
    let mut c = Clock::new(Some(anchor));
    let s = |t: &str| parse_stamp(t).unwrap().0;
    assert_eq!(c.resolve(&s("[11/13/2026 - 11:27:00] a")), naive_secs(2026, 11, 13, 23, 27, 0));
    assert_eq!(c.resolve(&s("[11/13/2026 - 11:59:59] b")), naive_secs(2026, 11, 13, 23, 59, 59));
    // Past midnight: the next day's 12 is 00.
    assert_eq!(c.resolve(&s("[11/14/2026 - 12:07:22] c")), naive_secs(2026, 11, 14, 0, 7, 22));
    assert_eq!(c.resolve(&s("[11/14/2026 - 01:00:00] d")), naive_secs(2026, 11, 14, 1, 0, 0));
    let mut c = Clock::new(None);
    assert_eq!(c.resolve(&s("[11/14/2026 - 11:59:00] e")), naive_secs(2026, 11, 14, 11, 59, 0));
    assert_eq!(c.resolve(&s("[11/14/2026 - 12:00:01] f")), naive_secs(2026, 11, 14, 12, 0, 1));
    assert_eq!(c.resolve(&s("[11/14/2026 - 01:00:01] g")), naive_secs(2026, 11, 14, 13, 0, 1));
    // A 24-hour clock is taken as is; not a stamp.
    assert_eq!(Clock::new(None).resolve(&s("[11/14/2026 - 17:05:00] h")), naive_secs(2026, 11, 14, 17, 5, 0));
    assert!(parse_stamp("\t[KaiOstimCheck (E94FE9CD)].KaiOstimScript.Maintenance()").is_none());
    assert!(parse_stamp("[Campfire]=====").is_none());
    assert!(parse_stamp("stack:").is_none());
    // Round trip of the calendar helpers.
    for t in [0i64, 951_782_400, 1_794_825_393, -86_400] {
        let (y, mo, d, h, mi, s) = naive_parts(t);
        assert_eq!(naive_secs(y as i32, mo, d, h, mi, s), t);
    }
}

#[test]
fn categories_frames_and_subjects() {
    let cases = [
        ("Papyrus log opened (PC)", Category::Session),
        ("Memory page: 128 (min) 512 (max) 500000 (max total)", Category::Session),
        ("VM is thawing...", Category::Vm),
        ("Suspended stack count is over our warning threshold, dumping stacks:", Category::Stress),
        ("Failed to write suspended stack to save game", Category::Stress),
        ("Cannot open store for class \"BOBSImodScript\", missing file?", Category::MissingStore),
        ("Error: Script zbfsexlab cannot be bound to zbfSexLab (3D00CD14) because the script does not exist or is not currently loaded", Category::ScriptMissing),
        ("Error: Unable to bind script MagicTweaks_ModObjectsScript (MagicTweaks_ModObjectsScript) to MagicTweaks_ModObjectsQuest (FE09A800) because their base types do not match", Category::BaseTypeMismatch),
        ("Error: Unable to link \"daymoyl_QuestTemplate\" - the parent of \"defeatdatrigger\".", Category::LinkFailed),
        ("Error: Failed to find variable ::Sucking_var used in zbfsexlab.DefineSkullFuck01()", Category::MissingVariable),
        ("error: Native static function AttachMesh could find no matching static function on linked type NiOverride. Function will not be bound.", Category::NativeUnbound),
        ("WARNING: Property weap on script NA_WhipScript attached to Item 1 in container  (FE814A1C) cannot be initialized because the script no longer contains that property", Category::PropertyGone),
        ("Error: Property BaboQuest on script BaboBrawlingREF attached to alias Bandit3 on quest BaboEncounter03 (CC22EBCE) cannot be bound because BaboEncounter03 (CC22EBCE) is not the right type", Category::PropertyType),
        ("Error: Cannot call Clear() on a None object, aborting function call", Category::NoneCall),
        ("Error: File \"Dirt and Blood - Dynamic Visuals.esp\" does not exist or is not currently loaded.", Category::FileNotLoaded),
        ("WARNING: Assigning None to a non-object variable named \"::temp1\"", Category::NoneAssign),
        ("error: Unbound native function \"SetWeatherInstant\" called", Category::OtherError),
        ("[Dynamic Activation Key] Настройки загружены автоматически!", Category::Trace),
        ("zbfExternal: something", Category::Trace),
    ];
    for (text, want) in cases {
        assert_eq!(classify(text), want, "{text}");
    }
    let f = parse_frame("\t[alias Player on quest KaiOstimCheck (E94FE9CD)].OstimPlayerAliasCheck.OnPlayerLoadGame() - \"-------------------------\" Line 6").unwrap();
    assert_eq!(
        (f.script.as_str(), f.function.as_str(), f.native, f.form),
        ("OstimPlayerAliasCheck", "OnPlayerLoadGame", false, Some(0xE94F_E9CD))
    );
    let n = parse_frame("\t<unknown self>.Game.GetFormFromFile() - \"<native>\" Line ?").unwrap();
    assert_eq!((n.script.as_str(), n.native), ("Game", true));
    let d = parse_frame("\t\t[None].Namespace:Script.OnUpdate()").unwrap();
    assert_eq!(d.script, "Namespace:Script");
    assert!(parse_frame("stack:").is_none());

    let s = subject(
        Category::ScriptMissing,
        "Error: Script CYR_SF_X cannot be bound to  (1F0E5B6C) because the script does not exist or is not currently loaded",
        &[],
    );
    assert_eq!((s.script.as_deref(), s.form), (Some("CYR_SF_X"), Some(0x1F0E_5B6C)));
    let s = subject(
        Category::BaseTypeMismatch,
        "Error: Unable to bind script defaultOnHitActivateLinkedRef (defaultOnHitActivateLinkedRef->ObjectReference) to  (8402E828) because their base types do not match",
        &[],
    );
    assert_eq!((s.script.as_deref(), s.form), (Some("defaultOnHitActivateLinkedRef"), Some(0x8402_E828)));
    let s = subject(Category::PropertyType, "Error: Property ReferenceArray on script BaboPrisonerDetectorScript attached to  (CCB43B78) cannot be initialized because the value is the incorrect type", &[]);
    assert_eq!((s.script.as_deref(), s.form), (Some("BaboPrisonerDetectorScript"), Some(0xCCB4_3B78)));
    let s = subject(Category::MissingVariable, "Error: Failed to find variable ::Squishing_var used in zbfsexlab.PillorySex02()", &[]);
    assert_eq!((s.script.as_deref(), s.function.as_deref()), (Some("zbfsexlab"), Some("PillorySex02")));
    let s = subject(Category::NativeUnbound, "error: Native static function DetachMesh could find no matching static function on linked type NiOverride. Function will not be bound.", &[]);
    assert_eq!((s.script.as_deref(), s.function.as_deref()), (Some("NiOverride"), Some("DetachMesh")));
    let s = subject(Category::LinkFailed, "Error: Unable to link \"sslAnimationFactory\" - the parent of \"zbfsexlab\".", &[]);
    assert_eq!(s.script.as_deref(), Some("zbfsexlab"));
    // Runtime errors: the first frame that is not native.
    let frames = vec![n.clone(), f.clone()];
    let s = subject(Category::FileNotLoaded, "Error: File \"X.esp\" does not exist or is not currently loaded.", &frames);
    assert_eq!((s.script.as_deref(), s.function.as_deref()), (Some("OstimPlayerAliasCheck"), Some("OnPlayerLoadGame")));

    // FormID → plugin through the session's load order.
    let full: Vec<String> = ["Skyrim.esm", "Update.esm", "Mod.esp"].iter().map(|s| s.to_string()).collect();
    let light: Vec<String> = (0..0x9B).map(|i| format!("L{i:03X}.esl")).collect();
    assert_eq!(plugin_of_form(0x0200_0D62, &full, &light), Some("Mod.esp"));
    assert_eq!(plugin_of_form(0xFE09_A800, &full, &light), Some("L09A.esl"));
    assert_eq!(plugin_of_form(0xFF00_0E34, &full, &light), None);
    assert_eq!(plugin_of_form(0x1F00_0001, &full, &light), None);
}

#[test]
fn dump_lines_with_and_without_context() {
    assert_eq!(dump_line("Dumping stack 12:", false), Some(DumpLine::Stack(12)));
    assert_eq!(
        dump_line("Event: OCollectorMCM.OnConfigManagerReady, Frequency: 192", false),
        Some(DumpLine::Event {
            name: "OCollectorMCM.OnConfigManagerReady".into(),
            frequency: 192
        })
    );
    assert_eq!(dump_line("Waiting on other stack for call", false), None);
    assert_eq!(
        dump_line("Waiting on other stack for return - no pop", true),
        Some(DumpLine::Waiting("Waiting on other stack for return - no pop".into()))
    );
    assert_eq!(dump_line("\t\t<untranslated stack frame: 3>", true), Some(DumpLine::Untranslated));
    assert_eq!(dump_line("\t\t\t[akSender]: None", true), Some(DumpLine::Variable));
    assert!(matches!(dump_line("\tOCollectorMCM.OCollectorMCM.OnConfigManagerReady()", true), Some(DumpLine::Frame(_))));
    assert_eq!(
        dump_line("Wait offset for stack ID 12 is over the maximum - forcing to 1 second before save", false),
        Some(DumpLine::WaitOffset)
    );
}

#[test]
fn a_session_in_phases_with_dumps_signals_and_caps() {
    let log = session_log();
    let mut a = Aggregator::new(Config::default(), Some(t0(-90)));
    // Fed in odd pieces: a line cut in the middle waits for its newline.
    let bytes = log.as_bytes();
    let save_at = t0(700);
    let mut fed = 0;
    for chunk in bytes.chunks(97) {
        a.feed(chunk);
        fed += chunk.len();
        if fed > bytes.len() / 2 {
            a.note_save(save_at);
        }
    }
    a.finish();
    assert_eq!(a.first_line.as_deref(), Some("Papyrus log opened (PC)"));
    assert_eq!(a.opened, Some(t0(0)));
    assert_eq!(a.categories.get(&Category::Session), Some(&3));
    assert_eq!(a.categories.get(&Category::Vm), Some(&6));
    assert_eq!(a.categories.get(&Category::PropertyGone), Some(&3));
    assert_eq!(a.categories.get(&Category::NoneCall), Some(&8));
    assert_eq!(a.categories.get(&Category::Trace), Some(&2));

    // One load (the burst of 3 one second before the freeze + freeze/frozen + 1 + thaw) and one save.
    let loads: Vec<&Window> = a.loads().collect();
    assert_eq!(loads.len(), 1);
    assert_eq!((loads[0].start, loads[0].freeze, loads[0].thaw), (t0(300), t0(301), Some(t0(310))));
    assert_eq!(loads[0].entries, 3 + 2 + 1 + 1);
    assert_eq!(loads[0].seconds(), 10);
    assert_eq!(loads[0].post, 3, "File…, Cannot call…, the trace");
    assert_eq!(a.saves().count(), 1);
    let m_load = a.minutes.iter().find(|m| m.start == t0(300)).unwrap();
    assert!(m_load.load && !m_load.save);
    assert!(a.minutes.iter().any(|m| m.save));
    assert_eq!(a.phase, Phase::Playing);

    // Play errors: 6 + 1 onpcmain (the save's burst stays play), nothing from the load.
    assert_eq!(a.play_errors, 7);
    let top = a.play_errors_sorted();
    assert_eq!(top[0].script, "onpcmain");
    assert_eq!(top[0].function.as_deref(), Some("OnUpdate"));
    assert_eq!(top[0].play, 7);
    assert_eq!(top[0].form, Some(0x2A00_0D62));
    assert_eq!(regular_period(top[0]), Some(30));
    assert!(top[0].samples.len() == 1, "identical samples once");

    // Dumps: 5 stacks; the queue holds 8 of 10 frames; the summary names it ×192.
    assert_eq!(a.dumps, 5);
    assert_eq!(a.dump_headers, 1);
    assert_eq!(a.dump_frames, 6);
    let holders = a.holders_sorted();
    assert_eq!(holders[0].script, "OCollectorMCM");
    assert_eq!(holders[0].function, "OnConfigManagerReady");
    assert_eq!((holders[0].stacks, holders[0].frames, holders[0].summary), (4, 4, 192));
    assert!((a.dump_share(holders[0]) - 4.0 / 6.0).abs() < 1e-9);
    assert_eq!(a.summary[0], ("OCollectorMCM.OnConfigManagerReady".to_string(), 192));
    assert_eq!(a.save_write_failed, vec![t0(800)]);
    assert_eq!(a.minutes.iter().map(|m| m.dumps).sum::<u32>(), 5);

    let sig = log_signals(&a, Some(2), &Thresholds::default());
    let dumps = sig
        .iter()
        .find_map(|s| match s {
            LogSignal::StackDumps { dumps, danger, more_than_prev, sustained, .. } => {
                Some((*dumps, *danger, *more_than_prev, *sustained))
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(dumps, (5, true, Some(2), None), "more than the previous session");
    let first = log_signals(&a, Some(0), &Thresholds::default());
    assert!(first.iter().any(|s| matches!(s, LogSignal::StackDumps { danger: false, .. })));
    assert!(sig.iter().any(|s| matches!(s, LogSignal::Dominant { script, .. } if script == "OCollectorMCM")));
    assert!(sig.iter().any(|s| matches!(s, LogSignal::Repeat { every: 30, count: 7, .. })));
    assert!(sig.iter().any(|s| matches!(s, LogSignal::LoadNoise { entries: 7, seconds: 10, .. })));
    assert!(sig.iter().any(|s| matches!(s, LogSignal::SaveWriteFailed { .. })));
    assert!(a.kinds().contains(&"none-call|onpcmain".to_string()));
}

#[test]
fn sustained_dumps_and_a_save_noted_late() {
    let mut s = String::new();
    s += &at(0, "Papyrus log opened (PC)");
    // 6 minutes of 40 dumps a minute (timestamped dump lines).
    for m in 0..6 {
        for k in 0..40 {
            s += &at(60 + m * 60 + k, "Dumping stack 1:");
            s += "\t[x (FE000801)].Busy.OnUpdate()\n";
        }
    }
    s += &at(500, "VM is freezing...");
    s += &at(500, "VM is frozen");
    s += &at(501, "VM is thawing...");
    s += &at(503, "Error: Cannot call Clear() on a None object, aborting function call");
    let mut a = Aggregator::new(Config::default(), None);
    a.feed(s.as_bytes());
    a.finish();
    assert_eq!(a.dumps, 240);
    assert_eq!(a.max_dumps_per_minute(), 40);
    let ((run, avg), _) = a.dump_runs(30);
    assert_eq!((run, avg as u32), (6, 40));
    let sig = log_signals(&a, None, &Thresholds::default());
    assert!(sig.iter().any(|s| matches!(s, LogSignal::StackDumps { danger: true, sustained: Some((6, _)), .. })));
    // The window looked like a load; the save file shows up afterwards: a save after all.
    assert_eq!(a.loads().count(), 1);
    assert_eq!(a.play_errors, 0, "post-load");
    a.note_save(t0(500));
    assert_eq!(a.loads().count(), 0);
    assert_eq!(a.saves().count(), 1);
}

#[test]
fn caps_hold() {
    let cfg = Config {
        max_keys: 10,
        max_minutes: 5,
        ring: 4,
        ..Config::default()
    };
    let mut a = Aggregator::new(cfg, None);
    let mut s = at(0, "Papyrus log opened (PC)");
    for k in 0..30 {
        s += &at(k * 60, &format!("Cannot open store for class \"S{k}\", missing file?"));
    }
    a.feed(s.as_bytes());
    a.finish();
    assert_eq!(a.counters.len(), 10);
    assert_eq!(a.other, 20);
    assert_eq!(a.minutes.len(), 5);
    assert_eq!(a.ring.len(), 4);
    assert_eq!(a.minutes.back().unwrap().start, t0(29 * 60));
}

fn facts(n: i64, suspended: u32, held: bool) -> SaveFacts {
    SaveFacts {
        saved_ms: Some(n * 60_000),
        groups: vec![ThreadGroupFacts {
            script: "OCollectorMCM".into(),
            event: Some("OnConfigManagerReady".into()),
            count: suspended,
            suspended,
            running: 0,
            terminated: 0,
            max_depth: 1,
        }],
        running_threads: if held {
            vec![RunningFacts {
                script: "ocollectorarsenal".into(),
                event: "ScanArmor".into(),
                scripts: vec!["ocollectorarsenal".into(), "ocollectormcm".into()],
                depth: 3,
                waits_on: None,
                suspended: false,
            }]
        } else {
            Vec::new()
        },
        ..SaveFacts::default()
    }
}

#[test]
fn queue_growth_needs_three_growing_saves_and_a_live_holder() {
    let s = [facts(1, 28, true), facts(2, 56, true), facts(3, 89, true), facts(4, 193, true)];
    let refs: Vec<&SaveFacts> = s.iter().collect();
    let g = queue_growth(&refs, 10);
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].counts, vec![28, 56, 89, 193]);
    assert_eq!((g[0].from_ms, g[0].to_ms), (Some(60_000), Some(240_000)));
    // Only two growing saves: none.
    assert!(queue_growth(&refs[2..], 10).is_empty());
    // A drop breaks the run.
    let s2 = [facts(1, 90, true), facts(2, 56, true), facts(3, 89, true)];
    assert!(queue_growth(&s2.iter().collect::<Vec<_>>(), 10).is_empty());
    // No running holder in the newest save: the queue drains after loading.
    let s3 = [facts(1, 28, true), facts(2, 56, true), facts(3, 89, false)];
    assert!(queue_growth(&s3.iter().collect::<Vec<_>>(), 10).is_empty());
}

// ------------------------------------------------------------------------ the owner's logs

/// `<user profile>\{OneDrive\Документы | Documents}\My Games\Skyrim Special Edition\Logs\Script`,
/// built from `USERPROFILE` at run time (no user name in the code); `None` when neither exists.
fn logs_dir() -> Option<std::path::PathBuf> {
    let home = std::path::PathBuf::from(std::env::var_os("USERPROFILE")?);
    [home.join("OneDrive").join("Документы"), home.join("Documents")]
        .into_iter()
        .map(|docs| docs.join("My Games").join("Skyrim Special Edition").join("Logs").join("Script"))
        .find(|p| p.is_dir())
}

fn real(n: u32) -> Option<Vec<u8>> {
    std::fs::read(logs_dir()?.join(format!("Papyrus.{n}.log"))).ok()
}

fn required() -> bool {
    std::env::var("DXMOD_REAL_DATA").is_ok_and(|v| v == "1")
}

/// §1.3 / §1.4 on the four real logs (read only). The logs rotate at every game start, so with
/// `DXMOD_REAL_DATA=1` a missing log fails; the numbers are those of 16.11.2026 (a newer game
/// rotates them away: the test then only prints).
#[test]
#[ignore]
fn real_logs_match_the_design_note() {
    use Category::*;
    // (entries, lines, store, script-missing, base-type, link+variable, property-gone,
    //  property-type, file-not-loaded, none-call, none-assign, trace)
    let want: [(u64, u64, [u64; 10]); 4] = [
        (182, 182, [86, 29, 27, 35, 0, 0, 0, 0, 0, 0]),
        (2298, 3104, [92, 88, 202, 35, 1419, 134, 100, 69, 3, 117]),
        (182, 182, [86, 29, 27, 35, 0, 0, 0, 0, 0, 0]),
        (2295, 3106, [92, 88, 202, 35, 1414, 134, 96, 72, 5, 116]),
    ];
    let mut checked = 0;
    for n in 0..4u32 {
        let Some(data) = real(n) else {
            assert!(!required(), "Papyrus.{n}.log missing");
            eprintln!("SKIPPED: Papyrus.{n}.log is not there");
            continue;
        };
        let t0 = std::time::Instant::now();
        let mut a = Aggregator::new(Config::default(), None);
        for chunk in data.chunks(4 * 1024 * 1024) {
            a.feed(chunk);
        }
        a.finish();
        let ms = t0.elapsed().as_millis();
        let c = |k: Category| a.categories.get(&k).copied().unwrap_or(0);
        let row = [
            c(MissingStore),
            c(ScriptMissing),
            c(BaseTypeMismatch),
            c(LinkFailed) + c(MissingVariable),
            c(PropertyGone),
            c(PropertyType),
            c(FileNotLoaded),
            c(NoneCall),
            c(NoneAssign),
            c(Trace),
        ];
        let opened = a.opened.map(naive_parts);
        println!(
            "Papyrus.{n}.log: opened {opened:?}, {} bytes, entries {}, lines {}, session {}, vm {}, stress {}, native {}, other {}, \
             [store, missing, base, link+var, prop-gone, prop-type, file, none-call, none-assign, trace] = {row:?}, \
             peak/s {}, dumps {}, parse {ms} ms",
            data.len(),
            a.entries,
            a.raw_lines,
            c(Session),
            c(Vm),
            c(Stress),
            c(NativeUnbound),
            c(OtherError),
            a.peak_per_second,
            a.dumps,
        );
        let menu_end = a
            .windows
            .first()
            .map(|w| w.start)
            .or(a.last_ts)
            .unwrap_or(0);
        // Main menu: the entries before the load's burst.
        let menu_entries = a
            .minutes
            .iter()
            .filter(|m| m.start < menu_end.div_euclid(60) * 60)
            .map(|m| m.lines)
            .sum::<u32>();
        for w in &a.windows {
            println!(
                "  window {:?}: start {:?} freeze {:?} thaw {:?} → {} entries in {} s, post-load {} entries",
                w.kind,
                naive_parts(w.start),
                naive_parts(w.freeze),
                w.thaw.map(naive_parts),
                w.entries,
                w.seconds(),
                w.post
            );
        }
        println!(
            "  main menu ≈ {menu_entries} entries before the load minute; play errors {}, phase {:?}",
            a.play_errors, a.phase
        );
        let (entries, lines, cats) = want[n as usize];
        if a.opened.map(naive_parts).map(|p| (p.0, p.1, p.2)) != Some(match n {
            0 => (2026, 11, 16),
            1 => (2026, 11, 16),
            2 => (2026, 11, 15),
            _ => (2026, 11, 14),
        }) {
            eprintln!("  (a newer log: not the one of the note, numbers not checked)");
            continue;
        }
        assert_eq!((a.entries, a.raw_lines), (entries, lines), "Papyrus.{n}.log");
        assert_eq!(row, cats, "Papyrus.{n}.log categories");
        assert_eq!(c(Session), 3);
        assert_eq!(c(Stress), 0, "no dumps in the current logs");
        assert_eq!(a.dumps, 0);
        if n == 1 || n == 3 {
            assert_eq!(c(Vm), 3, "one freeze/frozen/thaw triple");
            let w = a.loads().next().expect("one load");
            assert_eq!(a.loads().count(), 1);
            assert!((10..=12).contains(&w.seconds()), "load in 10–12 s: {}", w.seconds());
            let want_load = if n == 1 { 1832 } else { 1845 };
            assert_eq!(w.entries, want_load, "load entries (§1.4)");
            if n == 1 {
                assert_eq!(w.post, 249, "post-load burst (§1.4)");
                assert_eq!(a.peak_per_second, 839, "peak entries in one second (§1.4)");
            }
        } else {
            assert_eq!(c(Vm), 0);
            assert_eq!(a.entries, 182, "main menu only");
        }
        checked += 1;
    }
    println!("checked {checked} logs against the note");
}
