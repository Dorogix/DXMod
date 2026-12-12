//! «База известных вылетов»: the matcher on synthetic logs (one per predicate kind), scoring,
//! the background-DLL and same-event rules, `fixedBy`, placeholders; plus a read-only run over the
//! owner's real crash logs (`--ignored`) that prints the table of design note §2.8.
//!
//! No test prints a user name, a path, a save name or a character name.

use super::*;
use crate::crash_signatures::{parse, parse_trusting_unchecked};

/// The owner's Crash Logger folder, found without naming the user: `DXMOD_CRASH_LOGS`, else
/// `<Documents>\My Games\Skyrim Special Edition\SKSE` under the profile or OneDrive.
pub(crate) fn real_logs_dir() -> Option<std::path::PathBuf> {
    if let Ok(d) = std::env::var("DXMOD_CRASH_LOGS") {
        return Some(d.into());
    }
    let tail = std::path::Path::new("My Games").join("Skyrim Special Edition").join("SKSE");
    let mut bases: Vec<std::path::PathBuf> = Vec::new();
    for v in ["OneDrive", "OneDriveConsumer", "USERPROFILE"] {
        if let Ok(b) = std::env::var(v) {
            bases.push(b.into());
        }
    }
    for b in bases {
        let mut cands = vec![b.join(&tail)];
        if let Ok(rd) = std::fs::read_dir(&b) {
            cands.extend(rd.flatten().map(|e| e.path().join(&tail)));
        }
        for c in cands {
            let has = std::fs::read_dir(&c).is_ok_and(|rd| {
                rd.flatten().any(|e| {
                    let n = e.file_name().to_string_lossy().to_ascii_lowercase();
                    n.starts_with("crash-") && n.ends_with(".log")
                })
            });
            if has {
                return Some(c);
            }
        }
    }
    None
}

/// The shipped dataset with every entry treated as checked (the measurement switch).
fn base() -> SignatureSet {
    let raw = crate::crash_signatures::EMBEDDED.expect("data/crash-signatures.json is embedded");
    let set = parse_trusting_unchecked(raw);
    assert!(set.error.is_none() && set.entries.len() >= 30, "{:?}", set.error);
    set
}

fn facts(text: &str, set: &SignatureSet) -> Facts {
    Facts::from_log(&crashlog::parse(text), set)
}

fn ids(m: &[KnownCrashMatch]) -> Vec<&str> {
    m.iter().map(|x| x.id.as_str()).collect()
}

const HEAD: &str = "CRASH TIME: 2026-11-13 22:12:29\nSkyrim SSE v1.6.1170\nCrashLoggerSSE v1-27-0-0 Oct 25 2026 06:20:14\n\n";

/// Background actor load with a null pointer (the shape of the owner's 13.11 crash).
fn actor_log(version: &str, with_ids: bool) -> String {
    let id = |s: &str| if with_ids { s.to_string() } else { String::new() };
    format!(
        "CRASH TIME: 2026-11-13 22:12:29\nSkyrim SSE v{version}\nCrashLoggerSSE v1-27-0-0 Oct 25 2026 06:20:14\n\n\
Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FF6F9FE789A SkyrimSE.exe+02B789A\tmov rcx, [rcx+0x130]\n\
Access Violation: Tried to read memory at 0x000000000130\n\
ACCESS VIOLATION ANALYSIS:\n\tBase Register: rcx = 0x0000000000000000 (likely invalid)\n\n\
POSSIBLE RELEVANT OBJECTS:\n\tRDI: (Character*) \"Кролик\" [0x0006E296] (\"Skyrim.esm\")\n\tRSP+A0: (QueuedCharacter*)\n\n\
SYSTEM SPECS:\n\tPHYSICAL MEMORY: 28.11 GB/31.15 GB\n\tGPU MEMORY: 10.32/14.87 GB\n\tGPU #1: Test GPU\n\n\
CALL STACK ([P]robable / [S]tack scan):\n\
\t[ 0][P] 0x7FF6F9FE789A   SkyrimSE.exe+02B789A{}\tmov rcx, [rcx+0x130]\n\
\t[ 1][P] 0x7FF6F9ED0ACE   SkyrimSE.exe+01A0ACE{}\tmov rcx, [0x00007FF6FBD63060]\n\
\t[ 2][P] 0x7FFD11C8DDA7   KERNEL32.DLL+002DDA7\n\n\
REGISTERS:\n\tRCX 0x0                (size_t) [0]\n\
\tRDI 0x25CC8969600      (Character*) \"Кролик\" [0x0006E296] (\"Skyrim.esm\")\n\
\t\tModified by: Skyrim.esm -> CreatureMod.esp -> AnimalPatch.esp\n\n\
PLUGINS:\n\tLight: 3453\tRegular: 253\tTotal: 3706\n\t[ 0]     Skyrim.esm\n",
        id(" -> 18978+0x5A"),
        id(" -> 13355+0x1AE"),
    )
}

/// SKSE writing the co-save while Papyrus is overstressed (the 14.11 shape).
const SAVE: &str = "CRASH TIME: 2026-11-14 00:07:22\nSkyrim SSE v1.6.1170\nCrashLoggerSSE v1-27-0-0\n\n\
Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FFC759CD626 skse64_1_6_1170.dll+005D626\tmov r15, [rax+0x18]\n\
POSSIBLE RELEVANT OBJECTS:\n\tR13: (SKSEPersistentObjectStorage*)\n\tRSP+1A8: (SaveStorageWrapper*)\n\n\
CALL STACK ([P]robable / [S]tack scan):\n\t[ 0][P] 0x7FFC759CD626       skse64_1_6_1170.dll+005D626\n\
\t[ 4][P] 0x7FF74E3CCE85              SkyrimSE.exe+09CCE85 -> 54041+0x395\ttest al, al\n\
\t[ 6][P] 0x7FFC46AF8AC3            OverlayFix.dll+0008AC3\txor edi, edi\n\n\
REGISTERS:\n\tR12 0x2FEA223E100      (BSScript::Internal::VirtualMachine*)\n\t\tOverstressed: true\n\
\t\tFreeze State: kFrozen\n\t\tRunning Stacks Count: 215\n\n\
SKSE PLUGINS:\n\tOverlayFix.dll v1.0\n\tOldFix.dll v1.0.0\n\n\
PLUGINS:\n\t[ 0]     Skyrim.esm\n";

/// A C++ exception thrown by JContainers (the 11.10 shape).
const JCONT: &str = "Skyrim SSE v1.6.1170\nCrashLoggerSSE v1-24-0-0\n\n\
Unhandled exception \"C++ Exception\" at 0x7FFE516F483A KERNELBASE.dll+00C483A\tnop [rax+rax*1], eax\n\n\
C++ EXCEPTION:\n\tType: (boost::filesystem::filesystem_error*)\n\tInfo: boost::filesystem::directory_iterator::construct\n\
\tThrow Location: JContainers64.dll+018BF04\n\n\
POSSIBLE RELEVANT OBJECTS:\n\tRSP+48: (boost::filesystem::filesystem_error*)\n\n\
CALL STACK ([P]robable / [S]tack scan):\n\t[ 0][P] 0x7FFE516F483A      KERNELBASE.dll+00C483A\n\
\t[ 1][P] 0x7FFD902ABF04   JContainers64.dll+018BF04\n\n\
PLUGINS:\n\tLight: 65\tRegular: 15\tTotal: 80\n";

/// A plugin DLL crash cut short before the call stack (the 939-byte log of 31.10).
const TRUNCATED: &str = "CRASH TIME: 2026-10-31 01:01:09\nSkyrim SSE v1.6.1170\nCrashLoggerSSE v1-25-0-0\n\n\
Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FFFDEF2B99C oxygenMeter2.dll+002B99C\tmov r8, [r14+0x60]\n\
ACCESS VIOLATION ANALYSIS:\n\tBase Register: r14 = 0x0000000000000000 (likely invalid)\n\n\
POSSIBLE RELEVANT OBJECTS:\n\tRBX: (oxygenMenu*)\n";

fn plugin_dll(stack: &str) -> String {
    format!(
        "{HEAD}Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FFC00001234 SomeMod.dll+0001234\tmov rax, [rcx]\n\n\
CALL STACK ([P]robable / [S]tack scan):\n{stack}\n"
    )
}

#[test]
fn parser_additions() {
    let log = crashlog::parse(&actor_log("1.6.1170", true));
    assert_eq!((log.frames[0].al_id, log.frames[0].al_off), (Some(18978), Some(0x5A)));
    assert_eq!((log.frames[1].al_id, log.frames[1].al_off), (Some(13355), Some(0x1AE)));
    assert_eq!(log.frames[2].al_id, None);
    let s = log.specs.clone().unwrap();
    assert_eq!((s.ram_used_gb, s.ram_total_gb), (Some(28.11), Some(31.15)));
    assert_eq!((s.vram_used_gb, s.vram_total_gb), (Some(10.32), Some(14.87)));
    assert_eq!(s.gpus, ["Test GPU"]);
    assert!((s.ram_share().unwrap() - 0.9024).abs() < 0.001);
    assert_eq!(log.plugin_counts, Some(PluginCounts { total: 3706, regular: 253, light: 3453 }));
    // The function name before the ID (Crash Logger 1.24 / 1.25).
    let named = "Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x1 SkyrimSE.exe+0ADB41B\tcmp byte ptr [rcx+0x70], 0x00 |  hkbStateMachine::sub_140A19750_ADB41B)\n\
CALL STACK ([P]robable / [S]tack scan):\n\t[ 0][P] 0x1 SkyrimSE.exe+0ADB41B\tcmp byte ptr [rcx+0x70], 0x00 |  hkbStateMachine::sub_140A19750_ADB41B -> 59380+0xFB\tcmp byte ptr [rcx+0x70], 0x00\n";
    let f = facts(named, &SignatureSet::default());
    assert_eq!(f.crash_al, Some((59380, Some(0xFB))), "from the frame of the crash address");
    // C++ EXCEPTION.
    let c = crashlog::parse(JCONT).cpp.unwrap();
    assert_eq!(c.type_name.as_deref(), Some("boost::filesystem::filesystem_error"));
    assert_eq!(c.info.as_deref(), Some("boost::filesystem::directory_iterator::construct"));
    assert_eq!((c.thrower.as_deref(), c.thrower_offset.as_deref()), (Some("JContainers64.dll"), Some("018BF04")));
    // Counts from the lines when the counts line is missing; none without a plugin list.
    let counted = crashlog::parse("Unhandled exception \"X\" at 0x1\nPLUGINS:\n\t[ 0]     Skyrim.esm\n\t[ 1]     A.esp\n\t[FE:001] B.esp\n");
    assert_eq!(crashlog::plugin_counts(&counted), Some(PluginCounts { total: 3, regular: 2, light: 1 }));
    assert_eq!(crashlog::plugin_counts(&crashlog::parse(TRUNCATED)), None);
    // The analysis the hunter caches is unchanged by the new fields.
    assert!(crashlog::analyze(&actor_log("1.6.1170", true)).probable_cause.unwrap().contains("«Кролик»"));
}

/// A tiny base with one exact AL entry checked on 1.6.1170.
fn al_set() -> SignatureSet {
    parse(
        r#"{ "version": 1, "entries": [
      { "id": "exact-18978", "tier": "known", "specificity": 0.9, "runtime": "1.6.1170",
        "when": { "crashAt": { "module": "SkyrimSE.exe", "ae": { "id": 18978, "off": "0x5A" }, "se": { "id": 12345, "off": null },
                               "offsets": { "1.6.1170": "02B789A" } } },
        "title": "Известный вылет", "text": "Функция {function}.", "sources": [ { "url": "https://example.invalid/x" } ],
        "checked": { "on": "2026-11-20" } } ] }"#,
    )
}

#[test]
fn al_id_on_1_6_1170_and_another_runtime_and_se() {
    let set = al_set();
    assert_eq!(set.entries.len(), 1, "{:?}", set.rejected);
    let cx = Context::default();
    // 1.6.1170: the exact offset of the checked runtime.
    let e = explain(&facts(&actor_log("1.6.1170", true), &set), &set, &cx);
    let p = e.primary.unwrap();
    assert_eq!((p.id.as_str(), p.confidence, p.level.as_str()), ("exact-18978", 0.9, "high"));
    assert!(p.evidence[0].contains("точный адрес"), "{:?}", p.evidence);
    assert_eq!(p.text, "Функция 18978+0x5A.");
    // Another AE runtime: the same function by its Address Library ID, ×0.9.
    let e = explain(&facts(&actor_log("1.6.640", true).replace("02B789A", "02B1234"), &set), &set, &cx);
    let p = e.primary.unwrap();
    assert_eq!(p.confidence, 0.81);
    assert!(p.evidence[0].contains("Address Library ID 18978+0x5A"), "{:?}", p.evidence);
    // Another offset inside the function: not this crash.
    let other = actor_log("1.6.640", true).replace("18978+0x5A", "18978+0x60");
    assert!(explain(&facts(&other, &set), &set, &cx).primary.is_none());
    // SE 1.5.97: the SE ID of the pair.
    let se = actor_log("1.5.97", true).replace("18978+0x5A", "12345+0x10");
    assert_eq!(explain(&facts(&se, &set), &set, &cx).primary.unwrap().confidence, 0.81);
    // AE ID on SE: no.
    assert!(explain(&facts(&actor_log("1.5.97", true), &set), &set, &cx).primary.is_none());
}

#[test]
fn offset_only_log_through_a_fake_versionlib() {
    let set = al_set();
    // A log without IDs on another runtime (as NSF or an old Crash Logger prints it).
    let text = actor_log("1.6.640", false).replace("02B789A", "02B1234");
    let f = facts(&text, &set);
    assert_eq!(f.crash_al, None);
    assert!(explain(&f, &set, &Context::default()).primary.is_none(), "no IDs, no table");
    let table = AddressTable::parse(&AddressTable::encode([1, 6, 640, 0], &[(13355, 0x1A0920), (18978, 0x2B11DA)])).unwrap();
    let cx = Context { address_table: Some(&table), ..Context::default() };
    let p = explain(&f, &set, &cx).primary.unwrap();
    assert_eq!((p.id.as_str(), p.confidence), ("exact-18978", 0.81));
    assert!(p.evidence[0].contains("18978+0x5A"), "{:?}", p.evidence);
    // The frames get IDs too (a `frame` predicate by ID).
    let frame_set = parse(
        r#"{ "version": 1, "entries": [ { "id": "by-frame", "tier": "class", "specificity": 0.6,
        "when": { "frame": { "al": [13355], "top": 4 } }, "title": "Т", "text": "Т.",
        "sources": [ { "url": "https://example.invalid/x" } ], "checked": { "on": "2026-11-20" } } ] }"#,
    );
    assert!(explain(&f, &frame_set, &Context::default()).primary.is_none());
    let p = explain(&f, &frame_set, &cx).primary.unwrap();
    assert!(p.evidence[0].contains("строка 1") && p.evidence[0].contains("ID 13355+0x1AE"), "{:?}", p.evidence);
}

#[test]
fn shipped_entries_on_synthetic_logs() {
    let set = base();
    let cx = Context::default();
    // Background actor load: class 0.75 (lowered by the 20.11 fact check) with the actor and the
    // chain; memory as a finding.
    let e = explain(&facts(&actor_log("1.6.1170", true), &set), &set, &cx);
    let p = e.primary.clone().unwrap();
    assert_eq!((p.id.as_str(), p.confidence, p.level.as_str()), ("actor-background-load-null", 0.75, "medium"));
    assert!(p.text.contains("«Кролик»") && p.text.contains("CreatureMod.esp → AnimalPatch.esp"), "{}", p.text);
    assert!(p.evidence.iter().any(|x| x.contains("QueuedCharacter")), "{:?}", p.evidence);
    assert!(p.evidence.iter().any(|x| x.contains("пустой указатель")), "{:?}", p.evidence);
    assert_eq!(ids(&e.secondary), ["memory-pressure"]);
    assert!(e.secondary[0].evidence[0].starts_with("оперативная память: занято 28.1 из") && e.secondary[0].evidence[0].ends_with("ГБ (90 %)"), "{:?}", e.secondary[0].evidence);
    // Plugin slots are a per-build finding: only with the newest crash.
    let newest = Context { newest: true, ..Context::default() };
    let e = explain(&facts(&actor_log("1.6.1170", true), &set), &set, &newest);
    assert_eq!(ids(&e.secondary), ["memory-pressure", "plugin-slots-near-limit"]);
    assert!(e.secondary[1].text.contains("Обычных (не лёгких) плагинов 253"), "{}", e.secondary[1].text);

    // Papyrus VM: SKSE co-save with an overstressed VM; the weaker save rule and the separate
    // overload finding are superseded.
    let e = explain(&facts(SAVE, &set), &set, &cx);
    let p = e.primary.unwrap();
    assert_eq!((p.id.as_str(), p.confidence), ("skse-cosave-papyrus-overload", 0.85));
    assert!(p.text.contains("Работающих скриптов в журнале: 215."), "{}", p.text);
    assert!(p.evidence.iter().any(|x| x.contains("Overstressed = true, работающих стеков 215, Freeze State = kFrozen")), "{:?}", p.evidence);
    assert!(!e.matched.contains(&"skse-save-write".to_string()));
    assert!(e.secondary.is_empty(), "{:?}", ids(&e.secondary));
    assert_eq!(p.actions.iter().map(|a| a.kind.as_str()).collect::<Vec<_>>(), ["pulse", "save-doctor", "hunt"]);

    // C++ exception thrown by JContainers.
    let e = explain(&facts(JCONT, &set), &set, &cx);
    let p = e.primary.unwrap();
    assert_eq!((p.id.as_str(), p.confidence, p.level.as_str()), ("jcontainers-filesystem", 0.7, "medium"));
    assert!(p.evidence[0].contains("boost::filesystem::filesystem_error, выброшено в JContainers64.dll"), "{:?}", p.evidence);
    assert!(e.alternatives.is_empty(), "cpp-exception-mod is superseded: {:?}", ids(&e.alternatives));
    // Without a mod resolver the «Показать мод «{mod}»» button is dropped, the others stay.
    assert_eq!(p.actions.iter().map(|a| a.kind.as_str()).collect::<Vec<_>>(), ["folders", "hunt"]);

    // Truncated log: ×0.85 → 0.59 «вероятно».
    let e = explain(&facts(TRUNCATED, &set), &set, &cx);
    let p = e.primary.unwrap();
    assert_eq!((p.id.as_str(), p.confidence, p.level.as_str()), ("plugin-dll-crash", 0.59, "medium"));
    assert!(p.text.starts_with("Игра упала внутри плагина SKSE oxygenMeter2.dll."), "{}", p.text);
    assert!(!p.text.contains("{mod}") && !p.text.contains("Его даёт мод"), "unfilled sentence dropped: {}", p.text);

    // Only stack-scan frames: ×0.9.
    let scan = plugin_dll("\t[ 3][S] 0x1 Other.dll+0000001\n");
    assert_eq!(explain(&facts(&scan, &set), &set, &cx).primary.unwrap().confidence, 0.63);
    let probable = plugin_dll("\t[ 0][P] 0x7FFC00001234 SomeMod.dll+0001234\n");
    assert_eq!(explain(&facts(&probable, &set), &set, &cx).primary.unwrap().confidence, 0.7);

    // Text in a pointer, stack overflow, outside every module.
    let text_ptr = format!(
        "{HEAD}Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x1 SkyrimSE.exe+0CDE0AE\tmov [r14+rbx*1+0x168], r8b |  BSWin32KeyboardDevice::Process_CDE0AE)\n\
ACCESS VIOLATION ANALYSIS:\n\tBase Register: r14 = 0x000000007361636F\n\n\
CALL STACK ([P]robable / [S]tack scan):\n\t[ 0][P] 0x1 SkyrimSE.exe+0CDE0AE\tmov |  BSWin32KeyboardDevice::Process_CDE0AE -> 68782+0xFE\tmov\n\
\t[ 1][P] 0x2 OStimPrism.dll+00230FA\n"
    );
    let e = explain(&facts(&text_ptr, &set), &set, &cx);
    assert_eq!(e.primary.as_ref().unwrap().id, "keyboard-input");
    assert_eq!(ids(&e.alternatives), ["mod-dll-near-top"]);
    assert_eq!(e.alternatives[0].confidence, 0.55);
    assert!(e.alternatives[0].text.contains("плагин SKSE OStimPrism.dll"), "{}", e.alternatives[0].text);
    assert_eq!(ids(&e.secondary), ["pointer-is-text"]);
    assert!(e.secondary[0].evidence[0].contains("текст «ocas»"), "{:?}", e.secondary[0].evidence);
    let so = format!("{HEAD}Unhandled exception \"EXCEPTION_STACK_OVERFLOW\" at 0x1 SkyrimSE.exe+0000010\n");
    assert_eq!(explain(&facts(&so, &set), &set, &cx).primary.unwrap().id, "stack-overflow");
    let wild = format!("{HEAD}Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x01DB1251C640\n\
CALL STACK ([P]robable / [S]tack scan):\n\t[ 0][P] 0x01DB1251C640\n\t[ 1][S] 0x7FF73427AD8D SkyrimSE.exe+014AD8D -> 11290+0xD\tcmp eax, 0x0A\n");
    let p = explain(&facts(&wild, &set), &set, &cx).primary.unwrap();
    assert_eq!((p.id.as_str(), p.level.as_str()), ("outside-modules", "low"));
    assert!(p.evidence[0].contains("вне модулей игры (адрес 0x01DB1251C640), вызов из SkyrimSE.exe+014AD8D"), "{:?}", p.evidence);

    // A garbage text explains nothing.
    let e = explain(&facts("hello", &set), &set, &newest);
    assert!(e.primary.is_none() && e.secondary.is_empty());
}

#[test]
fn unchecked_entries_explain_nothing() {
    let raw = crate::crash_signatures::EMBEDDED.unwrap();
    let real = parse(raw);
    let all = parse_trusting_unchecked(raw);
    assert_eq!(real.entries.len() + real.unchecked + real.dropped, all.entries.len() + all.dropped);
    // The two entries still waiting for a source (20.11) are not loaded, and never answer.
    for id in ["jcontainers-filesystem", "streamline-dlss"] {
        assert!(real.get(id).is_none() && all.get(id).is_some(), "{id}");
    }
    assert_eq!(real.unchecked, 2);
    let cx = Context { newest: true, ..Context::default() };
    // The JContainers C++ exception falls back to the checked generic entry.
    let e = explain(&facts(JCONT, &real), &real, &cx);
    assert_eq!(e.primary.as_ref().map(|p| p.id.as_str()), Some("cpp-exception-mod"));
    assert!(!e.matched.iter().any(|m| m == "jcontainers-filesystem"));
}

#[test]
fn scoring_levels_ties_and_group_bonus() {
    assert_eq!((level(0.8), level(0.79), level(0.55), level(0.54)), ("high", "medium", "medium", "low"));
    let set = parse(
        r#"{ "version": 1, "entries": [
      { "id": "a-class", "tier": "class", "specificity": 0.7, "when": { "crashModule": "$mod" },
        "title": "A", "text": "A.", "sources": [ { "url": "https://example.invalid/a" } ], "checked": { "on": "2026-11-20" } },
      { "id": "b-known", "tier": "known", "specificity": 0.7, "when": { "crashModule": "somemod.dll" },
        "title": "B", "text": "B.", "sources": [ { "url": "https://example.invalid/b" } ], "checked": { "on": "2026-11-20" } },
      { "id": "c-weak", "tier": "class", "specificity": 0.5, "when": { "crashModule": "some*.dll" },
        "title": "C", "text": "C.", "sources": [ { "url": "https://example.invalid/c" } ], "checked": { "on": "2026-11-20" } },
      { "id": "d-also", "tier": "class", "specificity": 0.95, "when": { "crashModule": "nothere.dll" },
        "title": "D", "text": "D.", "sources": [ { "url": "https://example.invalid/d" } ], "checked": { "on": "2026-11-20" } }
    ] }"#,
    );
    let f = facts(&plugin_dll("\t[ 0][P] 0x1 SomeMod.dll+0001234\n"), &set);
    let e = explain(&f, &set, &Context::default());
    // A tie: known before class; «также возможно» only ≥ 0.55.
    assert_eq!(e.primary.as_ref().unwrap().id, "b-known");
    assert_eq!(ids(&e.alternatives), ["a-class"]);
    assert_eq!(e.matched, ["a-class", "b-known", "c-weak"]);
    // Another log of the group matched the class entry: +0.05.
    let hits = ["a-class".to_string()];
    let e = explain(&f, &set, &Context { group_hits: &hits, ..Context::default() });
    let p = e.primary.unwrap();
    assert_eq!((p.id.as_str(), p.confidence), ("a-class", 0.75));
    // The cap.
    let big = parse(r#"{ "version": 1, "entries": [ { "id": "x", "tier": "class", "specificity": 0.95,
        "when": { "crashModule": "$mod" }, "title": "X", "text": "X.", "sources": [ { "url": "https://example.invalid/x" } ],
        "checked": { "on": "2026-11-20" } } ] }"#);
    let hits = ["x".to_string()];
    let e = explain(&facts(&plugin_dll("\t[ 0][P] 0x1 SomeMod.dll+0001234\n"), &big), &big, &Context { group_hits: &hits, ..Context::default() });
    assert_eq!(e.primary.unwrap().confidence, 0.97);
    // A repeat never lifts the label: 0.78 + 0.05 stops at 0.79 («вероятно»), 0.52 at 0.54.
    for (spec, want, lvl) in [(0.78, 0.79, "medium"), (0.52, 0.54, "low"), (0.8, 0.85, "high")] {
        let one = parse(&format!(
            r#"{{ "version": 1, "entries": [ {{ "id": "x", "tier": "class", "specificity": {spec},
            "when": {{ "crashModule": "$mod" }}, "title": "X", "text": "X.", "sources": [ {{ "url": "https://example.invalid/x" }} ],
            "checked": "2026-11-20" }} ] }}"#
        ));
        let e = explain(&facts(&plugin_dll("\t[ 0][P] 0x1 SomeMod.dll+0001234\n"), &one), &one, &Context { group_hits: &hits, ..Context::default() });
        let p = e.primary.unwrap();
        assert_eq!((p.confidence, p.level.as_str()), (want, lvl), "specificity {spec}");
    }
}

#[test]
fn background_dll_rule() {
    let set = base();
    let mk = |sig: &str, frames: &str| {
        let t = format!(
            "{HEAD}Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x1 SkyrimSE.exe+{sig}\tmov\n\
CALL STACK ([P]robable / [S]tack scan):\n\t[ 0][P] 0x1 SkyrimSE.exe+{sig}\tmov\n{frames}\n"
        );
        facts(&t, &set)
    };
    let logs = [
        mk("0000001", "\t[ 1][P] 0x2 hdtSMP64.dll+0000001\n"),
        mk("0000002", "\t[ 9][P] 0x2 hdtSMP64.dll+0000001\n"),
        mk("0000003", "\t[ 7][P] 0x2 hdtSMP64.dll+0000001\n\t[ 8][P] 0x3 Rare.dll+0000001\n"),
        mk("0000004", ""),
        mk("0000005", ""),
        mk("0000006", ""),
        mk("0000007", ""),
        mk("0000008", ""),
    ];
    let refs: Vec<&Facts> = logs.iter().collect();
    // 3 of 8 logs (≥ 25 %) with 3 different signatures.
    assert_eq!(background_dlls(&refs), ["hdtsmp64.dll"]);
    // The same DLL in logs of one signature only is not background.
    let same: Vec<Facts> = (0..4).map(|_| mk("0000001", "\t[ 1][P] 0x2 hdtSMP64.dll+0000001\n")).collect();
    assert!(background_dlls(&same.iter().collect::<Vec<_>>()).is_empty());
    assert!(background_dlls(&refs[..3]).is_empty(), "too few logs");
    // Near the top: «mod DLL near the top» does not fire for a background DLL, and the answer
    // says it is background.
    let bg = background_dlls(&refs);
    let e = explain(&logs[0], &set, &Context::default());
    assert_eq!(e.primary.as_ref().unwrap().id, "mod-dll-near-top");
    let e = explain(&logs[0], &set, &Context { background: &bg, ..Context::default() });
    assert!(e.primary.is_none(), "{:?}", e.primary.map(|p| p.id));
    let with_answer = mk("0000001", "\t[ 1][P] 0x2 hdtSMP64.dll+0000001\n\t[ 2][P] 0x3 Rare.dll+0000001\n");
    let e = explain(&with_answer, &set, &Context { background: &bg, ..Context::default() });
    let p = e.primary.unwrap();
    assert!(p.text.contains("Rare.dll"), "{}", p.text);
    assert!(p.evidence.iter().any(|x| x == "hdtSMP64.dll часто в стеке у всех ваших вылетов — скорее фон, а не причина"), "{:?}", p.evidence);
}

#[test]
fn same_event_rule() {
    let t = |s: &str| crash_secs(s).unwrap();
    assert_eq!(t("2026-10-31 01:01:09") - t("2026-10-31 01:01:08"), 1);
    assert_eq!(t("2026-11-01 00:00:00") - t("2026-10-31 23:59:59"), 1, "over midnight and a month");
    assert_eq!(t("2024-03-01 00:00:00") - t("2024-02-29 00:00:00"), 86_400, "leap day");
    let logs = vec![
        ("a.log".to_string(), t("2026-10-31 01:01:08")),
        ("b.log".to_string(), t("2026-10-31 01:01:09")),
        ("c.log".to_string(), t("2026-10-31 01:01:11")),
        ("d.log".to_string(), t("2026-10-31 01:01:14")),
        ("e.log".to_string(), t("2026-10-31 01:12:03")),
    ];
    let m = same_events(&logs);
    assert_eq!(m.get("b.log").map(String::as_str), Some("a.log"));
    assert_eq!(m.get("c.log").map(String::as_str), Some("a.log"), "a chain of ≤ 2 s steps");
    assert_eq!(m.get("d.log"), None, "3 s later: a new event");
    assert_eq!(m.get("a.log"), None);
    assert_eq!(m.len(), 2);
}

#[test]
fn fixed_by_and_fix_logs() {
    let set = parse(
        r#"{ "version": 1, "entries": [ { "id": "fixable", "tier": "known", "specificity": 0.9,
        "when": { "crashModule": "$skse" }, "title": "Т", "text": "Т.",
        "fixedBy": [ { "dll": "NewFix.dll" }, { "dll": "OldFix.dll", "minVersion": "1.2" }, { "plugin": "Fix.esp" } ],
        "sources": [ { "url": "https://example.invalid/x" } ], "checked": { "on": "2026-11-20" } } ] }"#,
    );
    let f = facts(SAVE, &set);
    assert_eq!(f.fixes_in_log, [("oldfix.dll".to_string(), Some("1.0.0".to_string()))]);
    let run = |on: &dyn Fn(&FixDef) -> Option<Option<String>>| {
        explain(&f, &set, &Context { enabled_now: Some(on), ..Context::default() }).primary.unwrap().fixed_by
    };
    // Nothing enabled now: no claim.
    assert_eq!(run(&|_| None), None);
    // A fix enabled after the crash (not in the log).
    assert_eq!(
        run(&|fx| (fx.name() == "NewFix.dll").then_some(Some("2.0".into()))).as_deref(),
        Some("похоже, уже исправлено: после этого вылета в сборке включён NewFix.dll 2.0")
    );
    // In the log already in an older version, the fixing version now.
    assert!(run(&|fx| (fx.name() == "OldFix.dll").then_some(Some("1.2.1".into()))).is_some());
    // The same old version now, or an unknown version: no claim.
    assert_eq!(run(&|fx| (fx.name() == "OldFix.dll").then_some(Some("1.0.0".into()))), None);
    assert_eq!(run(&|fx| (fx.name() == "OldFix.dll").then_some(None)), None);
    assert_eq!(run(&|fx| (fx.name() == "Fix.esp").then_some(None)).as_deref(), Some("похоже, уже исправлено: после этого вылета в сборке включён Fix.esp"));
    // A fix log of this PC naming the crash function: a fact, never a fix.
    let base = base();
    let text = actor_log("1.6.1170", true);
    let fl = [("SomeCrashFix.log".to_string(), vec![18978u32])];
    let e = explain(&facts(&text, &base), &base, &Context { fix_logs: &fl, ..Context::default() });
    let p = e.primary.unwrap();
    assert!(p.fixed_by.is_none());
    assert!(p.evidence.iter().any(|x| x.contains("SomeCrashFix.log") && x.contains("ID 18978") && x.contains("не подтверждённое исправление")), "{:?}", p.evidence);
}

#[test]
fn placeholders_actions_and_mods() {
    let vals: HashMap<&'static str, String> = [("dll", "X.dll".to_string())].into_iter().collect();
    assert_eq!(fill_text("Вылет в {dll}. Мод «{mod}». Конец! Ещё {stacks}? Да.", &vals), "Вылет в X.dll. Конец! Да.");
    assert_eq!(fill_text("Файл .skse рядом. Версия 1.6.1170 и {dll}.", &vals), "Файл .skse рядом. Версия 1.6.1170 и X.dll.");
    assert_eq!(fill("{JSON} {dll}", &vals).as_deref(), Some("{JSON} X.dll"), "not a placeholder name");
    // With a resolver the mod buttons appear, with the mod name as their target.
    let set = base();
    let resolve = |kind: &str, name: &str| (kind == "dll" && name.eq_ignore_ascii_case("SomeMod.dll")).then(|| "Some Mod".to_string());
    let f = facts(&plugin_dll("\t[ 0][P] 0x1 SomeMod.dll+0001234\n"), &set);
    let p = explain(&f, &set, &Context { mod_of: Some(&resolve), ..Context::default() }).primary.unwrap();
    assert!(p.text.contains("Его даёт мод «Some Mod»."), "{}", p.text);
    let show = p.actions.iter().find(|a| a.kind == "show-mod").unwrap();
    assert_eq!((show.label.as_str(), show.target.as_deref()), ("Показать мод «Some Mod»", Some("Some Mod")));
    assert_eq!(p.actions.iter().map(|a| a.kind.as_str()).collect::<Vec<_>>(), ["show-mod", "hunt"]);
    // The JSON of the contract (`KnownCrashMatch`).
    let v = serde_json::to_value(&p).unwrap();
    for k in ["id", "tier", "title", "text", "confidence", "level", "evidence", "actions", "fixedBy", "sources"] {
        assert!(v.get(k).is_some(), "{k}: {v}");
    }
    assert_eq!(v["actions"][0]["kind"], "show-mod");
    assert!(v["sources"][0]["url"].as_str().unwrap().starts_with("https://"));
}

// ------------------------------------------------------------------------------- real logs

/// The base's answer for one real log, for the table.
struct Row {
    name: String,
    signature: String,
    primary: Option<(String, f64, String)>,
    secondary: Vec<String>,
    alternatives: Vec<String>,
}

fn table(rows: &[Row]) -> String {
    let mut s = String::new();
    for r in rows {
        let (id, c, l) = r.primary.clone().unwrap_or(("—".into(), 0.0, "—".into()));
        s.push_str(&format!(
            "{}\t{}\t{id}\t{c:.2}\t{l}\t[{}]\t{{{}}}\n",
            r.name,
            r.signature,
            r.alternatives.join(", "),
            r.secondary.join(", ")
        ));
    }
    s
}

/// Read-only run over the owner's crash logs (`--ignored`): with every entry treated as checked,
/// the base gives exactly the table of design note §2.8; with the real (unchecked) state it gives
/// nothing. Prints only log file names (dates), signatures, entry ids and numbers.
#[test]
#[ignore]
fn real_crash_logs_table() {
    let Some(dir) = real_logs_dir() else {
        panic!("the owner's crash logs were not found (set DXMOD_CRASH_LOGS)");
    };
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("crash-") && n.ends_with(".log"))
        .collect();
    names.sort();
    assert!(names.len() >= 20, "{} logs", names.len());
    let names: Vec<String> = names.into_iter().take(20).collect();
    let set = base();
    let t0 = std::time::Instant::now();
    let texts: Vec<String> = names
        .iter()
        .map(|n| String::from_utf8_lossy(&std::fs::read(dir.join(n)).unwrap()).into_owned())
        .collect();
    let read_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let t1 = std::time::Instant::now();
    let all: Vec<Facts> = texts.iter().map(|t| facts(t, &set)).collect();
    let parse_ms = t1.elapsed().as_secs_f64() * 1000.0;
    let refs: Vec<&Facts> = all.iter().collect();
    let bg = background_dlls(&refs);
    assert_eq!(bg, ["hdtsmp64.dll", "overlayfix.dll"]);
    let t2 = std::time::Instant::now();
    let mut rows = Vec::new();
    for (n, f) in names.iter().zip(&all) {
        let e = explain(f, &set, &Context { background: &bg, ..Context::default() });
        rows.push(Row {
            name: n.clone(),
            signature: f.signature.clone(),
            primary: e.primary.map(|p| (p.id, p.confidence, p.level)),
            secondary: ids(&e.secondary).iter().map(|s| s.to_string()).collect(),
            alternatives: ids(&e.alternatives).iter().map(|s| s.to_string()).collect(),
        });
    }
    let match_ms = t2.elapsed().as_secs_f64() * 1000.0;
    println!("{}", table(&rows));
    let expected = [
        ("crash-2026-10-08-15-00-03.log", Some(("streamline-dlss", 0.70))),
        ("crash-2026-10-08-16-32-06.log", None),
        ("crash-2026-10-11-17-18-55.log", Some(("jcontainers-filesystem", 0.70))),
        ("crash-2026-10-12-23-11-50.log", Some(("outside-modules", 0.35))),
        ("crash-2026-10-22-11-23-55.log", Some(("havok-behavior", 0.60))),
        ("crash-2026-10-22-11-27-38.log", Some(("havok-behavior", 0.60))),
        ("crash-2026-10-24-18-19-47.log", Some(("mesh-skin-partition", 0.85))),
        ("crash-2026-10-26-13-16-24.log", Some(("outside-modules", 0.35))),
        ("crash-2026-10-30-17-22-41.log", Some(("outside-modules", 0.35))),
        ("crash-2026-10-30-17-28-37.log", Some(("keyboard-input", 0.60))),
        ("crash-2026-10-31-01-01-08.log", Some(("allocator-damaged-memory", 0.35))),
        ("crash-2026-10-31-01-01-09.log", Some(("plugin-dll-crash", 0.59))),
        ("crash-2026-10-31-01-12-03.log", Some(("plugin-dll-crash", 0.70))),
        ("crash-2026-11-02-15-33-11.log", Some(("allocator-damaged-memory", 0.35))),
        ("crash-2026-11-13-16-55-25.log", Some(("ostim-dll", 0.85))),
        ("crash-2026-11-13-19-42-24.log", Some(("quickloot-stack", 0.70))),
        ("crash-2026-11-13-22-12-29.log", Some(("actor-background-load-null", 0.75))),
        ("crash-2026-11-13-23-15-28.log", Some(("actor-background-load-null", 0.75))),
        ("crash-2026-11-14-00-07-22.log", Some(("skse-cosave-papyrus-overload", 0.85))),
        ("crash-2026-11-14-00-34-13.log", Some(("skse-cosave-papyrus-overload", 0.85))),
    ];
    let mut diff = Vec::new();
    for (r, (name, want)) in rows.iter().zip(expected) {
        assert_eq!(r.name, name);
        let got = r.primary.as_ref().map(|(id, c, _)| (id.as_str(), *c));
        if got != want {
            diff.push(format!("{name}: want {want:?}, got {got:?}"));
        }
    }
    assert!(diff.is_empty(), "the §2.8 table changed:\n{}", diff.join("\n"));
    // The counts of §2.8.
    let level_of = |l: &str| rows.iter().filter(|r| r.primary.as_ref().is_some_and(|p| p.2 == l)).count();
    let (high, medium, low) = (level_of("high"), level_of("medium"), level_of("low"));
    let unknown = rows.iter().filter(|r| r.primary.is_none()).count();
    println!("answered with a next step (≥ medium): {}, high: {high}, low only: {low}, unknown: {unknown}", high + medium);
    assert_eq!((high + medium, high, low, unknown), (14, 4, 5, 1));
    let count = |id: &str| rows.iter().filter(|r| r.secondary.iter().any(|s| s == id)).count();
    println!(
        "secondary: memory {}, papyrus overload {}, save load {}, text in a pointer {}",
        count("memory-pressure"),
        count("papyrus-overload"),
        count("save-load-in-progress"),
        count("pointer-is-text")
    );
    // Papyrus overload: 1 — on the two save crashes the primary answer already says it (superseded).
    assert_eq!(
        (count("memory-pressure"), count("papyrus-overload"), count("save-load-in-progress"), count("pointer-is-text")),
        (5, 1, 3, 1)
    );
    // The plugin-slot note is per build: here measured on every log (as if each were the newest).
    let slots = all
        .iter()
        .filter(|f| {
            explain(f, &set, &Context { background: &bg, newest: true, ..Context::default() })
                .secondary
                .iter()
                .any(|s| s.id == "plugin-slots-near-limit")
        })
        .count();
    println!("plugin-slot note would fire on {slots} logs (shown with the newest crash only)");
    // 14 logs have ≥ 250 regular plugins (the draft of §2.8 said 15; the 02.11 log has 246 and
    // the truncated one has no plugin list).
    assert_eq!(slots, 14);
    // Same event: the 939-byte log 1 s after the allocator crash.
    let times: Vec<(String, i64)> = names.iter().zip(&all).filter_map(|(n, f)| Some((n.clone(), f.crash_secs()?))).collect();
    let ev = same_events(&times);
    println!("same event: {ev:?}");
    assert_eq!(ev.len(), 1);
    assert_eq!(ev.get("crash-2026-10-31-01-01-09.log").map(String::as_str), Some("crash-2026-10-31-01-01-08.log"));
    // The group bonus as the app applies it (same signature, same entry): labels unchanged.
    let mut bonus = Vec::new();
    for (i, f) in all.iter().enumerate() {
        let mut hits: Vec<String> = Vec::new();
        for (j, g) in all.iter().enumerate() {
            if i != j && g.signature == f.signature {
                hits.extend(explain(g, &set, &Context { background: &bg, ..Context::default() }).matched);
            }
        }
        if let Some(p) = explain(f, &set, &Context { background: &bg, group_hits: &hits, ..Context::default() }).primary
            && Some(p.confidence) != rows[i].primary.as_ref().map(|r| r.1)
        {
            bonus.push(format!("{} {} {:.2} ({})", names[i], p.id, p.confidence, p.level));
            assert_eq!(Some(p.level.as_str()), rows[i].primary.as_ref().map(|r| r.2.as_str()));
        }
    }
    println!("with the repeat bonus: {bonus:?}");
    // The real state of the dataset after the 20.11 fact check: two entries still wait for a
    // source (jcontainers-filesystem, streamline-dlss) and are not loaded.
    let real = parse(crate::crash_signatures::EMBEDDED.unwrap());
    assert_eq!(real.unchecked, 2);
    let answered = all.iter().filter(|f| explain(f, &real, &Context::default()).primary.is_some()).count();
    println!(
        "real state: {} checked entries, {} waiting for the fact check, {} dropped; answered {answered}/20",
        real.entries.len(),
        real.unchecked,
        real.dropped
    );
    println!("timings: read {read_ms:.0} ms, parse + facts {parse_ms:.0} ms, 20 matches {match_ms:.1} ms");
    // The build's own Address Library translates the logs' offsets into the IDs Crash Logger
    // printed (read-only; skipped when the build is not there).
    let al = std::path::Path::new(r"D:\TrueAE\TRUEAE_V54_EXT\mods\All in one Address Library (Anniversary Edition)\SKSE\Plugins\versionlib-1-6-1170-0.bin");
    if al.is_file() {
        let t = std::time::Instant::now();
        let table = AddressTable::load(al).unwrap();
        let load_ms = t.elapsed().as_secs_f64() * 1000.0;
        let (mut same, mut total) = (0, 0);
        for f in &all {
            for fr in &f.frames {
                let (Some(id), Some(m), Some(off)) = (fr.al_id, fr.module.as_deref(), fr.offset.as_deref()) else { continue };
                if !crashlog::is_game_module(m) {
                    continue;
                }
                total += 1;
                let o = u64::from_str_radix(off, 16).unwrap();
                let at_crash = f.module.as_deref() == Some(m) && f.offset.as_deref() == Some(off);
                let got = if at_crash { table.id_of(o) } else { table.id_of_return(o) };
                if got == Some((id, fr.al_off.unwrap_or(0))) {
                    same += 1;
                } else {
                    println!("  differs: {m}+{off}: log {id}+{:?}, table {got:?}", fr.al_off);
                }
            }
        }
        println!("Address Library {} ({} entries, {load_ms:.0} ms): {same}/{total} frame IDs equal", table.version, table.len());
        assert!(total > 100 && same == total, "{same}/{total}");
    }
}
