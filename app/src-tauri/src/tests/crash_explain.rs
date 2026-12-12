//! «Разбор вылета», «База известных вылетов»: `explainCrash` on the fake instance — the cache per
//! log hash, the settings (`off` refuses), the actions checked against the build, the build facts,
//! the group, same-event logs, the build's Address Library for a log without IDs, and the speed
//! of cached answers. Nothing here touches the real build.

use std::sync::Arc;

use doryx_insight::crash_explain::CrashAction;
use doryx_insight::crash_signatures::SignatureSet;

use super::*;
use crate::crash_explain::{CRASH_GONE, CrashExplainSettings, EXPLAIN_OFF, ExplainSource, TEST_SET, checked_action};

/// The shipped dataset with every entry marked as checked (the base is empty before the fact
/// check, so the wiring is tested with this switch).
fn all_checked() -> Arc<SignatureSet> {
    let raw = doryx_insight::crash_signatures::EMBEDDED
        .unwrap()
        .replace("\"checked\": null", "\"checked\": {\"by\": \"test\", \"on\": \"2026-11-20\"}");
    let set = doryx_insight::crash_signatures::parse(&raw);
    assert!(set.unchecked == 0 && set.entries.len() >= 30, "{:?}", set.rejected);
    Arc::new(set)
}

fn use_set(set: Option<Arc<SignatureSet>>) {
    TEST_SET.with(|t| *t.borrow_mut() = set);
}

/// A Crash Logger 1.27 log crashing in the fake «Patch Mod»'s DLL.
fn dll_crash(time: &str, offset: &str) -> String {
    format!(
        "CRASH TIME: {time}\nSkyrim SSE v1.6.1170\nCrashLoggerSSE v1-27-0-0 Oct 25 2026 06:20:14\n\n\
Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FFC759CD626 PatchDll.dll+{offset}\tmov r15, [rax+0x18]\n\n\
POSSIBLE RELEVANT OBJECTS:\n\tRDI: (TESObjectREFR*) \"Сундук\" [0x01000800] (\"Patch.esp\")\n\n\
CALL STACK ([P]robable / [S]tack scan):\n\t[ 0][P] 0x7FFC759CD626 PatchDll.dll+{offset}\n\
\t[ 1][P] 0x7FF74E3CCE85 SkyrimSE.exe+09CCE85 -> 54041+0x395\ttest al, al\n\n\
SKSE PLUGINS:\n\tPatchDll.dll v1.0\n\n\
PLUGINS:\n\tLight: 0\tRegular: 251\tTotal: 251\n\t[ 0]     Skyrim.esm\n\t[ 1]     BaseMod.esm\n"
    )
}

#[test]
fn explain_crash_cache_settings_actions_and_build_facts() {
    let f = fake_instance("crash-explain");
    write(&f.mods.join(r"Patch Mod\SKSE\Plugins\PatchDll.dll"), "dll");
    let skse = f.my_games.join("SKSE");
    write(&skse.join("crash-2026-11-15-10-00-00.log"), dll_crash("2026-11-15 10:00:00", "0001234"));
    write(
        &skse.join("skse64.log"),
        "SKSE64 runtime: initialize (version = 2.2.6 01064920 01DD7414300B1622, os = 6.2 (9200))\n\
plugin OldThing.dll (00000001 OldThing 01000000) disabled, incompatible with current version of the game 0 (handle 0)\n\
plugin Good.dll (00000001 Good 01000000) loaded correctly (handle 61)\n",
    );
    let (core, _log) = open(&f);
    let id = "crash-2026-11-15-10-00-00.log";

    // The shipped dataset after the 20.11 fact check: the plugin DLL entry is checked and answers;
    // the two entries still waiting for a source are counted.
    use_set(None);
    let r = core.explain_crash(id).unwrap();
    assert_eq!(r.primary.as_ref().map(|p| p.id.as_str()), Some("plugin-dll-crash"));
    let shipped = doryx_insight::crash_signatures::signatures();
    assert_eq!((r.unchecked, r.dataset_version), (shipped.unchecked, shipped.version));
    assert_eq!(r.unchecked, 2);

    // Every entry checked: a plugin DLL crash, mapped to the mod that gives the DLL.
    use_set(Some(all_checked()));
    let r = core.explain_crash(id).unwrap();
    let bytes = fs::read(skse.join(id)).unwrap();
    assert_eq!(r.log_sha256, crate::crash_explain::sha_hex(&bytes));
    let p = r.primary.clone().unwrap();
    assert_eq!((p.id.as_str(), p.confidence, p.level.as_str(), p.tier.as_str()), ("plugin-dll-crash", 0.7, "medium", "class"));
    assert!(p.text.contains("плагина SKSE PatchDll.dll") && p.text.contains("Его даёт мод «Patch Mod»."), "{}", p.text);
    let acts: Vec<(&str, Option<&str>)> = p.actions.iter().map(|a| (a.kind.as_str(), a.target.as_deref())).collect();
    assert_eq!(
        acts,
        [("show-mod", Some("Patch Mod")), ("hunt", None)]
    );
    assert!(p.sources.iter().all(|s| s.url.starts_with("https://")));
    // Build facts: SKSE refused a plugin (skse64.log), a plugin misses its master (the fake's
    // Broken.esp needs Missing.esm); plugin slots: the newest crash of the build.
    let sec: Vec<&str> = r.secondary.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(sec, ["plugin-slots-near-limit", "skse-refused-plugin", "missing-master"]);
    assert!(r.secondary[1].evidence[0].contains("OldThing.dll") && !r.secondary[1].evidence[0].contains("Good.dll"), "{:?}", r.secondary[1].evidence);
    assert!(r.secondary[2].evidence[0].contains("Broken.esp → Missing.esm"), "{:?}", r.secondary[2].evidence);
    assert_eq!(r.same_event_as, None);
    // The contract's JSON (`CrashBaseResult` / `KnownCrashMatch` / `CrashAction`).
    let v = serde_json::to_value(&r).unwrap();
    for k in ["crashId", "logSha256", "primary", "alternatives", "secondary", "sameEventAs", "datasetVersion", "unchecked"] {
        assert!(v.get(k).is_some(), "{k}: {v}");
    }
    assert_eq!(v["primary"]["fixedBy"], serde_json::Value::Null);
    assert_eq!(v["primary"]["actions"][0], serde_json::json!({"kind": "show-mod", "label": "Показать мод «Patch Mod»", "target": "Patch Mod"}));

    // Cached per log hash with the last answer.
    let cache = crate::crash_explain::cache_dir(&f.base.join("dxmod-data"));
    let entry: serde_json::Value = serde_json::from_slice(&fs::read(cache.join(format!("{}.json", r.log_sha256))).unwrap()).unwrap();
    assert_eq!(entry["analyzer"], doryx_insight::crashlog::ANALYZER_VERSION);
    assert_eq!(entry["dataset"], all_checked().hash);
    assert_eq!(entry["base"]["primary"]["id"], "plugin-dll-crash");
    assert_eq!(entry["facts"]["signature"], "PatchDll.dll+0001234");
    // The same answer again (from the cache).
    assert_eq!(core.explain_crash(id).unwrap(), r);

    // A second log of the same signature: the repeat bonus; 1 s later: one event with the first.
    write(&skse.join("crash-2026-11-15-10-00-01.log"), dll_crash("2026-11-15 10:00:01", "0001234"));
    let r2 = core.explain_crash("crash-2026-11-15-10-00-01.log").unwrap();
    assert_eq!(r2.primary.as_ref().unwrap().confidence, 0.75);
    assert_eq!(r2.same_event_as.as_deref(), Some(id));
    assert!(r2.secondary.iter().any(|m| m.id == "plugin-slots-near-limit"), "the newest log");
    let r1 = core.explain_crash(id).unwrap();
    assert_eq!(r1.primary.as_ref().unwrap().confidence, 0.75);
    assert!(!r1.secondary.iter().any(|m| m.id == "plugin-slots-near-limit"), "no longer the newest");

    // A log that is gone, a name that never was.
    assert_eq!(core.explain_crash("crash-2020-01-01-00-00-00.log").unwrap_err().0, CRASH_GONE);

    // Settings: `base` by default; `off` refuses; stored in settings.json.
    assert_eq!(core.get_crash_explain_settings(), CrashExplainSettings { source: ExplainSource::Base });
    core.set_crash_explain_settings(CrashExplainSettings { source: ExplainSource::Off }).unwrap();
    assert_eq!(core.explain_crash(id).unwrap_err().0, EXPLAIN_OFF);
    let stored: serde_json::Value = serde_json::from_slice(&fs::read(f.base.join(r"dxmod-data\settings.json")).unwrap()).unwrap();
    assert_eq!(stored["crashExplain"], serde_json::json!({"source": "off"}));
    drop(core);
    let (core, _log) = open(&f);
    assert_eq!(core.get_crash_explain_settings().source, ExplainSource::Off);
    core.set_crash_explain_settings(CrashExplainSettings::default()).unwrap();
    assert!(core.explain_crash(id).is_ok());
    use_set(None);
    drop(core);
    cleanup(&f);
}

#[test]
fn actions_are_checked_against_the_build() {
    let f = fake_instance("crash-explain-actions");
    let (core, _log) = open(&f);
    let build = core.with_session(|s| Ok(crate::insight::build_view(s, true))).unwrap();
    let mods = vec![("Patch Mod".to_string(), true), ("Off Mod".to_string(), false)];
    let act = |kind: &str, target: Option<&str>| CrashAction { kind: kind.into(), label: "x".into(), target: target.map(str::to_string) };
    let check = |a: CrashAction| checked_action(a, &mods, &build).map(|a| a.target);
    assert_eq!(check(act("show-mod", Some("patch mod"))), Some(Some("Patch Mod".into())), "the profile's spelling");
    assert_eq!(check(act("reinstall-mod", Some("Off Mod"))), Some(Some("Off Mod".into())));
    assert_eq!(check(act("try-on-without", Some("Off Mod"))), None, "only an enabled mod can be left out");
    assert_eq!(check(act("update-mod", Some("Ghost Mod"))), None, "a mod that is not in the build");
    assert_eq!(check(act("show-mod", None)), None);
    assert_eq!(check(act("vdata", Some(r"textures\a.txt"))), Some(Some(r"textures\a.txt".into())));
    assert_eq!(check(act("vdata", Some(r"meshes\nowhere.nif"))), None, "a file that is not in the build");
    assert_eq!(check(act("vdata", None)), Some(None), "the screen without a file");
    assert_eq!(check(act("ini", Some("General|sLanguage"))), Some(Some("General|sLanguage".into())));
    assert_eq!(check(act("ini", Some("sLanguage"))), None);
    assert_eq!(check(act("open-url", Some("http://example.invalid"))), None);
    assert_eq!(check(act("open-url", Some("https://example.invalid"))), Some(Some("https://example.invalid".into())));
    assert_eq!(check(act("hunt", Some("anything"))), Some(None), "screens without a target");
    assert_eq!(check(act("folders", Some("instance"))), Some(Some("instance".into())));
    assert_eq!(check(act("folders", None)), Some(None), "the crash logs folder");
    assert_eq!(check(act("folders", Some("C:\\Windows"))), None, "only known folders");
    drop(core);
    cleanup(&f);
}

/// A game crash without Address Library IDs (an old Crash Logger) is translated with the build's
/// own `versionlib-<runtime>.bin`.
#[test]
fn a_log_without_ids_uses_the_builds_address_library() {
    let f = fake_instance("crash-explain-addrlib");
    write(
        &f.mods.join(r"Base Mod\SKSE\Plugins\versionlib-1-6-1170-0.bin"),
        doryx_insight::addrlib::AddressTable::encode([1, 6, 1170, 0], &[(18978, 0x2B7840)]),
    );
    let log = "CRASH TIME: 2026-11-16 12:00:00\nSkyrim SSE v1.6.1170\nCrashLoggerSSE v1-9-0-0\n\n\
Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FF6F9FE789A SkyrimSE.exe+02B789A\tmov rcx, [rcx+0x130]\n\
PROBABLE CALL STACK:\n\t[0] 0x7FF6F9FE789A SkyrimSE.exe+02B789A\n";
    write(&f.my_games.join(r"SKSE\crash-2026-11-16-12-00-00.log"), log);
    let set = doryx_insight::crash_signatures::parse(
        r#"{ "version": 7, "entries": [ { "id": "exact", "tier": "known", "specificity": 0.9,
        "when": { "crashAt": { "module": "$game", "ae": { "id": 18978, "off": "0x5A" } } },
        "title": "Т", "text": "Функция {function}.", "sources": [ { "url": "https://example.invalid/x" } ],
        "checked": { "on": "2026-11-20" } } ] }"#,
    );
    use_set(Some(Arc::new(set)));
    let (core, _log) = open(&f);
    let r = core.explain_crash("crash-2026-11-16-12-00-00.log").unwrap();
    let p = r.primary.unwrap();
    assert_eq!((p.id.as_str(), p.text.as_str()), ("exact", "Функция 18978+0x5A."));
    assert_eq!(r.dataset_version, 7);
    // Without the database: no ID, no answer.
    fs::remove_file(f.mods.join(r"Base Mod\SKSE\Plugins\versionlib-1-6-1170-0.bin")).unwrap();
    drop(core);
    let (core, _log) = open(&f);
    assert!(core.explain_crash("crash-2026-11-16-12-00-00.log").unwrap().primary.is_none());
    use_set(None);
    drop(core);
    cleanup(&f);
}

/// Design note §7: 20 cached analyses take less than a second.
#[test]
fn twenty_cached_explanations_take_under_a_second() {
    let f = fake_instance("crash-explain-speed");
    write(&f.mods.join(r"Patch Mod\SKSE\Plugins\PatchDll.dll"), "dll");
    let mut ids = Vec::new();
    for i in 0..20 {
        let id = format!("crash-2026-11-15-10-{i:02}-00.log");
        // A big log, like the real ones: thousands of plugin lines.
        let mut text = dll_crash(&format!("2026-11-15 10:{i:02}:00"), &format!("{:07X}", 0x1000 + i));
        for k in 0..3000 {
            text.push_str(&format!("\t[FE:{k:03X}] Light Plugin Number {k}.esp\n"));
        }
        write(&f.my_games.join("SKSE").join(&id), text);
        ids.push(id);
    }
    use_set(Some(all_checked()));
    let (core, _log) = open(&f);
    let t = Instant::now();
    for id in &ids {
        assert!(core.explain_crash(id).unwrap().primary.is_some());
    }
    let first = t.elapsed();
    let t = Instant::now();
    for id in &ids {
        assert!(core.explain_crash(id).unwrap().primary.is_some());
    }
    let cached = t.elapsed();
    println!("20 explanations: first {first:?}, cached {cached:?}");
    assert!(cached < Duration::from_secs(1), "{cached:?}");
    use_set(None);
    drop(core);
    cleanup(&f);
}
