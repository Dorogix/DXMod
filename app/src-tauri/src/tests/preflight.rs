//! Preflight v1 on synthetic fixtures (checks, fixes, ignores, modes, the launch gate) and one
//! ignored read-only run against the live TrueAE instance.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::api::PreflightReport;

/// Read-only run on the live instance: cold and warm scan, report timings, every issue.
/// `tools\dev.cmd cargo test -p doryx-app --release -- --ignored --nocapture real_instance_preflight`
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_instance_preflight() {
    const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
    let inst_dir = Path::new(INSTANCE);
    let stamp = |p: &Path| fs::metadata(p).map(|m| (m.len(), m.last_write_time())).ok();
    let watched: Vec<PathBuf> = {
        let profile = inst_dir.join("profiles").join("V5.4 NO-LORE");
        let mut v = vec![
            inst_dir.join("ModOrganizer.ini"),
            inst_dir.join(r"dxmod\preflight.json"),
        ];
        for n in [
            "modlist.txt",
            "plugins.txt",
            "loadorder.txt",
            "lockedorder.txt",
            "Skyrim.ini",
            "SkyrimCustom.ini",
            "SkyrimPrefs.ini",
        ] {
            v.push(profile.join(n));
        }
        v
    };
    let before: Vec<_> = watched.iter().map(|p| stamp(p)).collect();

    let base = scratch("real-preflight");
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
    let t = Instant::now();
    let summary = core.open_instance(INSTANCE).unwrap();
    println!(
        "open: {:.0} ms, profile {}, game {:?}",
        ms(t),
        summary.active_profile,
        summary.game_version
    );
    assert!(core.wait_background(Duration::from_secs(900)));
    println!("index + sizes ready after {:.0} ms", ms(t));

    // Quick part only (no heavy results yet).
    for i in 0..3 {
        let t = Instant::now();
        let r = core.preflight_report().unwrap();
        println!(
            "preflightReport #{i} (quick only): {:.0} ms, {} issues",
            ms(t),
            r.issues.len()
        );
    }
    let t = Instant::now();
    let cold = core.run_preflight_scan().unwrap();
    println!(
        "COLD scan: {:.1} s | {}",
        ms(t) / 1000.0,
        serde_json::to_string(&cold).unwrap()
    );
    let t = Instant::now();
    let warm = core.run_preflight_scan().unwrap();
    println!(
        "WARM scan: {:.1} s | {}",
        ms(t) / 1000.0,
        serde_json::to_string(&warm).unwrap()
    );
    // A new core: cache from disk, nothing in memory.
    let mut times = Vec::new();
    for _ in 0..3 {
        let t = Instant::now();
        let r = core.preflight_report().unwrap();
        times.push(ms(t));
        assert!(!r.issues.is_empty());
    }
    println!("preflightReport with heavy results: {times:.0?} ms");
    let report = core.preflight_report().unwrap();
    print_report(&report);
    if let Ok(dump) = std::env::var("DXMOD_PREFLIGHT_DUMP") {
        fs::write(&dump, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
        println!("full report written to {dump}");
    }
    // Audit replay, in memory only (nothing is written): the two audit cases the owner fixed by
    // disabling the mods — S.L.A.C.K. (DLL vanished, .pdb and .ini stayed) and the old
    // «Player Eyes Blink Fix» (SE-only PlayerBlink.dll, «no version data») — are enabled in the
    // session again and the scan must find them.
    let replay = [
        "Save & Load Accelerator for SKSE Cosaves (S.L.A.C.K.)",
        "Player Eyes Blink Fix",
    ];
    core.with_session_mut(|s| {
        for m in s.profile.mods.iter_mut() {
            if replay.contains(&m.name.as_str()) {
                m.enabled = true;
            }
        }
        s.generation += 1;
        Ok(())
    })
    .unwrap();
    core.request_rebuild();
    assert!(core.wait_background(Duration::from_secs(900)));
    let t = Instant::now();
    core.run_preflight_scan().unwrap();
    println!("\nAUDIT REPLAY (in memory) scan: {:.1} s", ms(t) / 1000.0);
    let r = core.preflight_report().unwrap();
    for i in r
        .issues
        .iter()
        .filter(|i| i.id.starts_with("skse-dll-missing:Save") || i.id == "skse-dll-runtime")
    {
        println!("[{}] {} | {}\n    {}", i.severity, i.id, i.title, i.detail);
        for it in &i.items {
            println!(
                "    - {} | {} | {}",
                it.label,
                it.mod_name.as_deref().unwrap_or("-"),
                it.note.as_deref().unwrap_or("")
            );
        }
    }
    assert!(r.issues.iter().any(|i| i.id
        == "skse-dll-missing:Save & Load Accelerator for SKSE Cosaves (S.L.A.C.K.)"
        && i.severity == "error"));
    assert!(r.issues.iter().any(
        |i| i.id == "skse-dll-runtime" && i.items.iter().any(|x| x.label == "PlayerBlink.dll")
    ));

    let after: Vec<_> = watched.iter().map(|p| stamp(p)).collect();
    assert_eq!(before, after, "the live instance was not touched");
    drop(core);
    let _ = fs::remove_dir_all(&base);
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn print_report(r: &PreflightReport) {
    println!(
        "REPORT: {} issues, {} ignored, scanning {}, blocking {}, {} ms",
        r.issues.len(),
        r.ignored.len(),
        r.scanning,
        r.blocking,
        r.duration_ms
    );
    for i in &r.issues {
        println!(
            "\n[{}] {} | {} | items {} | fix {:?} ({:?})\n    {}",
            i.severity,
            i.id,
            i.title,
            i.item_count,
            i.fix_label,
            i.fix_risk,
            i.detail.chars().take(400).collect::<String>()
        );
        for it in i.items.iter().take(12) {
            println!(
                "    - {} | {} | {}",
                it.label,
                it.mod_name.as_deref().unwrap_or("-"),
                it.note.as_deref().unwrap_or("")
            );
        }
    }
}

// ------------------------------------------------------------------ synthetic fixtures

use std::io::Write as _;

use doryx_insight::assets::sample;
use doryx_insight::pex::{GLOBAL_NATIVE, MEMBER_NATIVE, PLAIN, write_minimal as pex};
use doryx_insight::skse::{
    INDEPENDENT_ADDRESS_LIBRARY, INDEPENDENT_SIGNATURES, INDEPENDENT_STRUCTS_POST629, VersionData,
    pack_version, write_dll,
};

use crate::api::{PREFLIGHT_BLOCKED, PreflightIssue, PreflightMode};
use crate::preflight::{EV_PREFLIGHT, ids};

const G: u8 = GLOBAL_NATIVE;

fn ng(name: &str, independence: u32) -> VersionData {
    VersionData {
        data_version: 1,
        plugin_version: 1,
        name: name.into(),
        author: String::new(),
        independence_ex: 0,
        independence,
        compatible: vec![],
        se_required: 0,
    }
}

fn plugin_dll(name: &str, independence: u32, extra: &[u8]) -> Vec<u8> {
    write_dll(
        true,
        &["SKSEPlugin_Load", "SKSEPlugin_Version"],
        Some(&ng(name, independence)),
        extra,
    )
}

fn zip_of(path: &Path, files: &[(&str, &[u8])]) {
    let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in files {
        w.start_file(*name, opts).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap();
}

/// The fake instance plus one mod per audit case.
fn audit_fixture(name: &str) -> Fake {
    let f = fake_instance(name);
    let m = &f.mods;
    let sigs = INDEPENDENT_SIGNATURES | INDEPENDENT_STRUCTS_POST629;
    // Vanilla scripts in the game's archive; SKSE's own scripts in its mod.
    write(
        &f.data.join("Skyrim - Misc.bsa"),
        doryx_insight::files::test_bsa(&[("scripts", &["actor.pex", "debug.pex"])]),
    );
    let five = [("a", G), ("b", G), ("c", G), ("d", G), ("e", G)];
    write(
        &m.join(r"SKSE64\Scripts\StringUtil.pex"),
        pex("StringUtil", "", &five, 1_720_000_000),
    );
    // 4: an old bundled copy of an SKSE script above SKSE.
    write(
        &m.join(r"Old Bundle\Scripts\StringUtil.pex"),
        pex("StringUtil", "", &five[..3], 1_560_000_000),
    );
    // 1: natives with their DLL (fine), vanilla natives (fine), a script re-declaring a game
    // function as native (fine), natives without a DLL and a lonely .pdb (S.L.A.C.K.), natives
    // whose DLL the mod's archive still has, a mod whose own DLL lacks its scripts' class.
    write(
        &m.join(r"Good Natives\SKSE\Plugins\Good.dll"),
        plugin_dll(
            "Good",
            INDEPENDENT_ADDRESS_LIBRARY | INDEPENDENT_STRUCTS_POST629,
            b"\0GoodUtil\0Data/SKSE/Plugins/versionlib-{}.bin\0",
        ),
    );
    write(
        &m.join(r"Good Natives\Scripts\GoodUtil.pex"),
        pex("GoodUtil", "", &[("Go", G)], 5),
    );
    write(
        &m.join(r"Good Natives\Scripts\Actor.pex"),
        pex("Actor", "ObjectReference", &[("X", G)], 5),
    );
    write(
        &m.join(r"Good Natives\SKSE\Plugins\msdia140.dll"),
        write_dll(true, &["DllGetClassObject"], None, b""),
    );
    write(
        &m.join(r"Good Natives\Scripts\HD1DeathDenied1.pex"),
        pex(
            "HD1DeathDenied1",
            "ReferenceAlias",
            &[
                ("OnDying", PLAIN),
                ("OnHit", PLAIN),
                ("SetEssential", MEMBER_NATIVE),
            ],
            5,
        ),
    );
    write(
        &m.join(r"Slack Mod\Scripts\SLACK_Util.pex"),
        pex("SLACK_Util", "", &[("Accelerate", G)], 5),
    );
    write(&m.join(r"Slack Mod\DLLPlugins\SaveAccel.pdb"), "pdb");
    write(
        &m.join(r"Slack Mod\DLLPlugins\SaveAccel.ini"),
        "[General]\r\n",
    );
    write(
        &m.join(r"Restore Mod\Scripts\RestoreUtil.pex"),
        pex("RestoreUtil", "", &[("R", G)], 5),
    );
    write(&m.join(r"Restore Mod\SKSE\Plugins\Restore.ini"), "x=1\r\n");
    write(
        &m.join(r"Restore Mod\meta.ini"),
        "[General]\r\nmodid=1\r\nversion=1.0\r\ninstallationFile=Restore Mod-1-1-0.zip\r\n",
    );
    fs::create_dir_all(f.inst.join("downloads")).unwrap();
    let restore_dll = plugin_dll("Restore", sigs, b"\0RestoreUtil\0");
    zip_of(
        &f.inst.join(r"downloads\Restore Mod-1-1-0.zip"),
        &[
            ("SKSE/Plugins/Restore.dll", &restore_dll),
            ("SKSE/Plugins/Restore.ini", b"x=1\r\n"),
            (
                "Scripts/RestoreUtil.pex",
                &pex("RestoreUtil", "", &[("R", G)], 5),
            ),
        ],
    );
    write(
        &m.join(r"Mismatch Mod\SKSE\Plugins\Luma.dll"),
        plugin_dll("Luma", sigs, b"\0CLUtil\0"),
    );
    write(
        &m.join(r"Mismatch Mod\Scripts\CLUtil.pex"),
        pex("CLUtil", "", &[("C", G)], 5),
    );
    write(
        &m.join(r"Mismatch Mod\Scripts\WeatherUtil.pex"),
        pex(
            "WeatherUtil",
            "",
            &[("GetAmbient", G), ("SetAmbient", G)],
            5,
        ),
    );
    // 2: DLLs not for 1.6.1170.
    write(
        &m.join(r"Old Plugin\SKSE\Plugins\OldSE.dll"),
        write_dll(true, &["SKSEPlugin_Load", "SKSEPlugin_Query"], None, b""),
    );
    let mut v640 = ng("Old640", 0);
    v640.compatible = vec![pack_version(1, 6, 640, 0)];
    write(
        &m.join(r"Old Plugin\SKSE\Plugins\Old640.dll"),
        write_dll(
            true,
            &["SKSEPlugin_Load", "SKSEPlugin_Version"],
            Some(&v640),
            b"",
        ),
    );
    write(
        &m.join(r"Old Plugin\SKSE\Plugins\LogFail.dll"),
        plugin_dll("LogFail", sigs, b""),
    );
    let mut newer = ng("Newer", sigs);
    newer.se_required = pack_version(2, 2, 8, 0);
    write(
        &m.join(r"Old Plugin\SKSE\Plugins\NeedsNewSkse.dll"),
        write_dll(
            true,
            &["SKSEPlugin_Load", "SKSEPlugin_Version"],
            Some(&newer),
            b"",
        ),
    );
    // 5: requirements.
    write(
        &m.join(r"Uses PapyrusUtil\Scripts\UsesPU.pex"),
        pex("UsesPU", "StorageUtil", &[("OnInit", PLAIN)], 5),
    );
    write(
        &m.join(r"PapyrusUtil Mod\SKSE\Plugins\PapyrusUtil.dll"),
        plugin_dll("PapyrusUtil", sigs, b"\0StorageUtil\0"),
    );
    write(
        &m.join(r"Uses JMap\Scripts\UsesJ.pex"),
        pex("UsesJ", "JMap", &[("OnInit", PLAIN)], 5),
    );
    // 6: a master only in a disabled mod.
    write(
        &m.join(r"Master Mod\Needed.esm"),
        tes4(true, false, &["Skyrim.esm"]),
    );
    write(
        &m.join(r"Uses Needed\UsesNeeded.esp"),
        tes4(false, false, &["Skyrim.esm", "Needed.esm"]),
    );
    // 7: SPID / KID.
    write(
        &m.join(r"Distr Mod\Broken_DISTR.ini"),
        "; test\r\nSpell = 0x12~Skyrim.esm|ActorTypeNPC\r\nSpel = 0x13~Skyrim.esm\r\n\
         Outfit = 0x803~Missing.esp|NONE|NONE|NONE|F/3C\r\nItem = 0x14~Skyrim.esm|||5/\u{ff13}0\r\n\
         ========================================\r\n",
    );
    write(
        &m.join(r"Distr Mod\Good_KID.ini"),
        "Keyword = ArmorHeavy|Armor|Steel,*Iron\r\n",
    );
    write(&m.join(r"Distr Mod\Sub\Ignored_DISTR.ini"), "Spel = x\r\n");
    // 8 and 9: animations and meshes.
    let anims = m.join(r"Anim Mod\meshes\actors\character\animations\x");
    write(&anims.join("le.hkx"), sample::hkx(4));
    write(&anims.join("se.hkx"), sample::hkx(8));
    write(
        &anims.join("xml.hkx"),
        "<?xml version=\"1.0\"?><hkpackfile>",
    );
    write(&anims.join("empty.hkx"), "");
    write(
        &m.join(r"Armor Mod\meshes\armor\x\cuirass_1.nif"),
        sample::nif_with(
            83,
            &[
                "NiNode",
                "NiTriStrips",
                "NiTriStripsData",
                "BSDismemberSkinInstance",
            ],
        ),
    );
    write(
        &m.join(r"Armor Mod\meshes\armor\x\gloves_1.nif"),
        sample::nif_with(83, &["NiNode", "NiTriShape", "NiSkinInstance"]),
    );
    write(
        &m.join(r"Armor Mod\meshes\armor\x\boots_1.nif"),
        sample::nif(100),
    );
    write(
        &m.join(r"Armor Mod\meshes\architecture\old.nif"),
        sample::nif_with(83, &["NiTriStrips"]),
    );
    // 10: a behaviour patch Pandora's last run did not know.
    write(
        &m.join(r"Pandora_Output\Pandora_Engine\ActiveMods.json"),
        r#"[{"code":"abc","active":true,"priority":1}]"#,
    );
    write(
        &m.join(r"Pandora_Output\Engine.log"),
        "INFO : Skyrim Patcher 4.4.0-beta\r\nINFO : Pandora Mod 1 : abc - v.1.0.0\r\n",
    );
    write(
        &m.join(r"Patch Mod X\Nemesis_Engine\mod\xyz\info.ini"),
        "name=xyz",
    );
    write(
        &m.join(r"Patch Mod Y\Nemesis_Engine\mod\abc\info.ini"),
        "name=abc",
    );
    // 11: Engine Fixes with a tiny MaxStdio.
    write(
        &m.join(r"Engine Fixes\SKSE\Plugins\EngineFixes.dll"),
        plugin_dll("EngineFixes", sigs, b""),
    );
    write(
        &m.join(r"Engine Fixes\SKSE\Plugins\EngineFixes.toml"),
        "[Patches]\r\nbMaxStdIO = 3   # files\r\n",
    );
    // 12: a path too long for the game.
    let room = 259usize.saturating_sub(f.data.display().to_string().encode_utf16().count() + 1);
    let long_name = format!("{}.dds", "a".repeat(room.saturating_sub(9).clamp(20, 240)));
    write(&m.join("Long Mod").join("textures").join(&long_name), "x");
    // Game INI trap in the profile (local settings).
    write(
        &f.profile.join("Skyrim.ini"),
        "[General]\r\nsLanguage=RUSSIAN\r\n[Archive]\r\nbInvalidateOlderFiles=1\r\nsResourceDataDirsFinal=\r\n",
    );
    write(
        &f.profile.join("modlist.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n+Old Bundle\r\n+Pandora_Output\r\n\
         +Patch Mod X\r\n+Patch Mod Y\r\n+Restore Mod\r\n+Slack Mod\r\n+Mismatch Mod\r\n+Good Natives\r\n\
         +Old Plugin\r\n+Uses PapyrusUtil\r\n-PapyrusUtil Mod\r\n+Uses JMap\r\n+Distr Mod\r\n+Anim Mod\r\n\
         +Armor Mod\r\n+Uses Needed\r\n-Master Mod\r\n+Long Mod\r\n+Engine Fixes\r\n+Tools Mod\r\n\
         +Broken Mod\r\n+Patch Mod\r\n-Off Mod\r\n+Base Mod\r\n-Gameplay_separator\r\n+SKSE64\r\n",
    );
    write(
        &f.profile.join("plugins.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n*BaseMod.esm\r\n*Patch.esp\r\n\
         *Broken.esp\r\n*UsesNeeded.esp\r\n",
    );
    write(
        &f.profile.join("loadorder.txt"),
        "# This file was automatically generated by Mod Organizer.\r\nSkyrim.esm\r\nBaseMod.esm\r\n\
         Needed.esm\r\nPatch.esp\r\nBroken.esp\r\nUsesNeeded.esp\r\n",
    );
    // The last SKSE start, newer than every DLL above.
    std::thread::sleep(Duration::from_millis(50));
    write(
        &f.my_games.join(r"SKSE\skse64.log"),
        "SKSE64 runtime: initialize (version = 2.2.6 01064920 01DD7414300B1622, os = 6.2 (9200))\r\n\
         plugin OldSE.dll (00000000  00000000) no version data 0 (handle 0)\r\n\
         plugin LogFail.dll (00000000  00000000) couldn't load plugin 126 (handle 0)\r\n\
         plugin Good.dll (00000001 Good 00000001) loaded correctly (handle 3)\r\n",
    );
    f
}

/// Opens the fixture as the 1.6.1170 game and runs the heavy scan.
fn open_scanned(f: &Fake) -> (Arc<Core>, EventLog) {
    let (core, log) = open(f);
    set_game_version(&core);
    core.run_preflight_scan().unwrap();
    (core, log)
}

fn set_game_version(core: &Arc<Core>) {
    core.with_session_mut(|s| {
        s.game_version = Some("1.6.1170.0".into());
        Ok(())
    })
    .unwrap();
}

/// After a fix changed files: wait for the new index, then scan again.
fn rescan(core: &Arc<Core>) {
    assert!(core.wait_background(Duration::from_secs(60)));
    core.run_preflight_scan().unwrap();
}

fn find<'a>(r: &'a [PreflightIssue], id: &str) -> Option<&'a PreflightIssue> {
    r.iter().find(|i| i.id == id)
}

fn labels(i: &PreflightIssue) -> Vec<String> {
    i.items.iter().map(|x| x.label.clone()).collect()
}

fn dump(r: &[PreflightIssue]) -> String {
    serde_json::to_string_pretty(r).unwrap()
}

#[test]
fn preflight_v1_finds_the_audit_cases() {
    let f = audit_fixture("pf-audit");
    let (core, _log) = open_scanned(&f);
    let r = core.preflight_report().unwrap();
    let d = dump(&r.issues);
    assert!(!r.scanning, "on-demand mode: nothing pending");
    assert!(r.ignored.is_empty());
    // Sorted: errors first, then by category.
    let rank = |s: &str| match s {
        "error" => 0,
        "warning" => 1,
        _ => 2,
    };
    assert!(
        r.issues
            .windows(2)
            .all(|w| rank(w[0].severity) <= rank(w[1].severity)),
        "{d}"
    );
    for i in &r.issues {
        assert!(i.item_count >= i.items.len(), "{}", i.id);
        assert_eq!(i.fix_label.is_some(), i.fix_risk.is_some(), "{}", i.id);
    }

    // 1. Natives without their DLL: S.L.A.C.K. (no archive) and a mod whose archive has it.
    let slack = find(&r.issues, "skse-dll-missing:Slack Mod").unwrap_or_else(|| panic!("{d}"));
    assert_eq!((slack.severity, slack.category), ("error", "skse"));
    let l = labels(slack);
    assert!(l.iter().any(|x| x.ends_with("SLACK_Util.pex")), "{l:?}");
    assert!(l.iter().any(|x| x.ends_with("SaveAccel.dll")), "{l:?}");
    assert!(slack.fix_label.is_none(), "no archive: no fix");
    let restore = find(&r.issues, "skse-dll-missing:Restore Mod").unwrap();
    assert_eq!(restore.fix_label.as_deref(), Some("Восстановить из архива"));
    assert_eq!(restore.fix_risk, Some("changes-files"));
    assert!(
        labels(restore).iter().any(|x| x.ends_with("Restore.dll")),
        "{:?}",
        labels(restore)
    );
    let mismatch = find(&r.issues, "skse-dll-missing:Mismatch Mod").unwrap();
    assert_eq!(
        mismatch.severity, "warning",
        "own DLL, nobody calls the class"
    );
    assert!(mismatch.title.contains("не подходит"), "{}", mismatch.title);
    assert_eq!(labels(mismatch), [r"Scripts\WeatherUtil.pex"]);
    assert!(
        !r.issues
            .iter()
            .any(|i| i.id == "skse-dll-missing:Good Natives"),
        "a DLL with the class, vanilla scripts and a re-declared game function are fine: {d}"
    );

    // 2. DLLs not for 1.6.1170 (log cross-check; the helper DLL and the good one are fine).
    let rt = find(&r.issues, ids::SKSE_DLL_RUNTIME).unwrap_or_else(|| panic!("{d}"));
    let mut l = labels(rt);
    l.sort();
    assert_eq!(
        l,
        ["LogFail.dll", "NeedsNewSkse.dll", "Old640.dll", "OldSE.dll"],
        "{d}"
    );
    let note = |name: &str| {
        rt.items
            .iter()
            .find(|i| i.label == name)
            .unwrap()
            .note
            .clone()
            .unwrap()
    };
    assert!(
        note("OldSE.dll").contains("журнал SKSE это подтверждает"),
        "{}",
        note("OldSE.dll")
    );
    assert!(
        note("Old640.dll").contains("1.6.640"),
        "{}",
        note("Old640.dll")
    );
    assert!(note("LogFail.dll").contains("couldn't load plugin"));
    assert!(
        note("NeedsNewSkse.dll").contains("2.2.8"),
        "SKSE version from the log"
    );

    // 3. Address Library (Good.dll needs it; reported once, not as a runtime refusal) and
    // Crash Logger.
    let al = find(&r.issues, ids::ADDRESS_LIBRARY).unwrap();
    assert_eq!(labels(al), ["Good.dll"]);
    assert!(!labels(rt).contains(&"Good.dll".to_string()));
    assert_eq!(find(&r.issues, ids::CRASH_LOGGER).unwrap().severity, "info");

    // 4. SKSE scripts overridden by an older copy.
    let ov = find(&r.issues, ids::SKSE_SCRIPTS_OVERRIDDEN).unwrap();
    assert_eq!(ov.severity, "warning");
    assert_eq!(ov.items[0].mod_name.as_deref(), Some("Old Bundle"));
    assert!(
        ov.items[0].note.as_deref().unwrap().contains("3 из 5"),
        "{:?}",
        ov.items[0].note
    );
    assert_eq!(ov.fix_label.as_deref(), Some("Скрыть устаревшие копии"));

    // 5. Requirements: missing by content (SPID ini, behaviour patches), missing only in
    // scripts (a warning), only in a disabled mod (fix: enable it).
    let missing = find(&r.issues, ids::REQUIREMENTS_MISSING).unwrap();
    assert_eq!(missing.severity, "error");
    assert!(
        labels(missing)
            .iter()
            .any(|x| x.contains("Spell Perk Item Distributor")),
        "{:?}",
        labels(missing)
    );
    let soft = find(&r.issues, ids::REQUIREMENTS_SCRIPTS).unwrap();
    assert_eq!(soft.severity, "warning");
    assert!(
        labels(soft).iter().any(|x| x.contains("JContainers")),
        "{:?}",
        labels(soft)
    );
    let dis = find(&r.issues, "requirements-disabled:PapyrusUtil Mod").unwrap();
    assert_eq!(dis.fix_risk, Some("safe"));
    assert_eq!(labels(dis), ["Uses PapyrusUtil"]);

    // 6. Plugins: masters (mixed fix: enable a mod, uncheck a plugin).
    let mm = find(&r.issues, ids::MISSING_MASTERS).unwrap();
    assert_eq!(mm.fix_label.as_deref(), Some("Исправить"));
    let mut l = labels(mm);
    l.sort();
    assert_eq!(l, ["Broken.esp", "UsesNeeded.esp"]);

    // 7. SPID / KID: errors with line numbers; the subfolder INI is not read by SPID; the
    // ===== decoration is no error.
    let de = find(&r.issues, ids::DISTR_ERRORS).unwrap();
    let notes: Vec<String> = de.items.iter().map(|i| i.note.clone().unwrap()).collect();
    assert_eq!(de.item_count, 2, "{notes:?}");
    assert!(
        notes
            .iter()
            .any(|n| n.contains("строка 3") && n.contains("Spel")),
        "{notes:?}"
    );
    assert!(notes.iter().any(|n| n.contains("строка 5")), "{notes:?}");
    let dw = find(&r.issues, ids::DISTR_WARNINGS).unwrap();
    assert_eq!(
        dw.item_count,
        1,
        "the KID wildcard is fine: {}",
        dump(std::slice::from_ref(dw))
    );
    assert!(dw.items[0].note.as_deref().unwrap().contains("3C"));
    let dp = find(&r.issues, ids::DISTR_PLUGINS).unwrap();
    assert_eq!(dp.severity, "info");
    assert_eq!(labels(dp), ["Missing.esp"]);

    // 8 and 9: LE / XML / empty animations; LE armour with strips only (not shapes, not
    // architecture).
    assert_eq!(find(&r.issues, ids::ANIMATIONS_LE).unwrap().item_count, 2);
    assert_eq!(
        find(&r.issues, ids::ANIMATIONS_EMPTY).unwrap().item_count,
        1
    );
    let nif = find(&r.issues, ids::MESHES_LE).unwrap();
    assert_eq!(labels(nif), [r"meshes\armor\x\cuirass_1.nif"]);

    // 10. Pandora («Автоперегенерация»): patch xyz unknown to the last run; abc was in it.
    assert!(find(&r.issues, "generator-outdated:pandora").is_none(), "the old check is gone");
    let pan = find(&r.issues, "regen:pandora").unwrap_or_else(|| panic!("{d}"));
    assert_eq!(pan.severity, "warning");
    assert_eq!(pan.regen_tool, Some(crate::regen::model::RegenTool::Pandora));
    let mods: Vec<&str> = pan.items.iter().filter_map(|i| i.mod_name.as_deref()).collect();
    assert_eq!(mods, ["Patch Mod X"], "{}", dump(std::slice::from_ref(pan)));
    assert!(pan.items[0].label.starts_with("Новый патч поведения «xyz» (xyz) из мода «Patch Mod X»"), "{}", pan.items[0].label);

    // 11. INI traps and Engine Fixes.
    assert_eq!(
        find(&r.issues, ids::INI_ARCHIVE_INVALIDATION)
            .unwrap()
            .fix_risk,
        Some("safe")
    );
    assert!(
        find(&r.issues, ids::INI_MAX_STDIO)
            .unwrap()
            .title
            .contains(" 3 ")
    );

    // 12. Long paths.
    let long = find(&r.issues, ids::LONG_PATHS).unwrap_or_else(|| panic!("{d}"));
    assert_eq!(long.items[0].mod_name.as_deref(), Some("Long Mod"));

    // The report wrote nothing into the instance.
    assert!(!f.inst.join(r"dxmod\preflight.json").exists());
    // A second scan reads nothing again (cache by size + mtime).
    let warm = core.run_preflight_scan().unwrap();
    assert_eq!(warm.cache_misses, 0, "{warm:?}");
    assert!(warm.cache_hits > 0);
    assert_eq!(warm.needs_computed, 0);
    // A new core reads the cache from disk.
    drop(core);
    let (core2, _) = open(&f);
    set_game_version(&core2);
    let again = core2.run_preflight_scan().unwrap();
    assert_eq!(again.cache_misses, 0, "{again:?}");
    assert_eq!(
        core2.preflight_report().unwrap().issues.len(),
        r.issues.len()
    );
    drop(core2);
    cleanup(&f);
}

#[test]
fn preflight_v1_fixes() {
    let f = audit_fixture("pf-fixes");
    let (core, log) = open_scanned(&f);
    let backups = || {
        fs::read_dir(f.inst.join(r"dxmod\backups"))
            .map(|d| d.count())
            .unwrap_or(0)
    };
    let before = backups();

    // Restore the DLL from the mod's archive.
    let res = core.fix_preflight("skse-dll-missing:Restore Mod").unwrap();
    let dll = f.mods.join(r"Restore Mod\SKSE\Plugins\Restore.dll");
    assert!(dll.is_file(), "{}", res.message);
    let backup = PathBuf::from(res.backup.clone().unwrap());
    assert!(backup.join("modlist.txt").is_file());
    let manifest = fs::read_to_string(backup.join("preflight-fix.json")).unwrap();
    assert!(manifest.contains("Restore.dll"), "{manifest}");
    let staging_left = fs::read_dir(f.inst.join(r"dxmod\staging"))
        .map(|mut d| d.next().is_some())
        .unwrap_or(false);
    assert!(!staging_left, "staging cleaned up");
    assert!(lock(&log).iter().any(|(n, _)| n == EV_PREFLIGHT));

    // Hide the old SKSE script copy (not deleted).
    rescan(&core);
    core.fix_preflight(ids::SKSE_SCRIPTS_OVERRIDDEN).unwrap();
    assert!(!f.mods.join(r"Old Bundle\Scripts\StringUtil.pex").exists());
    assert!(
        f.mods
            .join(r"Old Bundle\Scripts\StringUtil.pex.mohidden")
            .is_file()
    );

    rescan(&core);
    let r = core.preflight_report().unwrap();
    assert!(
        find(&r.issues, "skse-dll-missing:Restore Mod").is_none(),
        "{}",
        dump(&r.issues)
    );
    assert!(find(&r.issues, ids::SKSE_SCRIPTS_OVERRIDDEN).is_none());
    assert!(
        find(&r.issues, "skse-dll-missing:Slack Mod").is_some(),
        "nothing to restore it from"
    );

    // Safe fixes at once: masters, the disabled framework, the INI.
    let all = core.fix_all_safe_preflight().unwrap();
    assert!(all.backup.is_some(), "{}", all.message);
    let ml = modlist(&f);
    assert!(
        ml.contains("+PapyrusUtil Mod") && ml.contains("+Master Mod"),
        "{ml}"
    );
    let plugins = fs::read_to_string(f.profile.join("plugins.txt")).unwrap();
    assert!(plugins.contains("*Needed.esm"), "{plugins}");
    assert!(!plugins.contains("*Broken.esp"), "{plugins}");
    let ini = fs::read_to_string(f.profile.join("Skyrim.ini")).unwrap();
    assert!(
        !ini.contains("bInvalidateOlderFiles") && !ini.contains("sResourceDataDirsFinal"),
        "{ini}"
    );
    assert!(ini.contains("sLanguage=RUSSIAN"));
    rescan(&core);
    let r = core.preflight_report().unwrap();
    for gone in [
        ids::MISSING_MASTERS,
        "requirements-disabled:PapyrusUtil Mod",
        ids::INI_ARCHIVE_INVALIDATION,
    ] {
        assert!(
            find(&r.issues, gone).is_none(),
            "{gone}: {}",
            dump(&r.issues)
        );
    }
    assert_eq!(backups(), before + 3, "one backup per fix run");
    // No automatic fix / no such issue: clear errors.
    assert!(core.fix_preflight(ids::ANIMATIONS_LE).is_err());
    assert!(core.fix_preflight("no-such-issue").is_err());
    let none = core.fix_all_safe_preflight().unwrap();
    assert!(none.backup.is_none(), "nothing safe left: {}", none.message);
    drop(core);
    cleanup(&f);
}

#[test]
fn preflight_v1_ignores_and_modes() {
    let f = audit_fixture("pf-modes");
    let (core, log) = open_scanned(&f);
    assert_eq!(core.get_preflight_mode().unwrap(), PreflightMode::Warn);

    // Ignore: hidden until its items change.
    let r = core.ignore_preflight(ids::ANIMATIONS_EMPTY, true).unwrap();
    assert!(find(&r.issues, ids::ANIMATIONS_EMPTY).is_none());
    assert!(find(&r.ignored, ids::ANIMATIONS_EMPTY).is_some());
    let stored = fs::read_to_string(f.inst.join(r"dxmod\preflight.json")).unwrap();
    assert!(stored.contains(ids::ANIMATIONS_EMPTY), "{stored}");
    assert!(
        lock(&log)
            .iter()
            .any(|(n, v)| n == EV_PREFLIGHT
                && v["ignored"].as_array().is_some_and(|a| !a.is_empty()))
    );
    core.run_preflight_scan().unwrap();
    assert!(
        find(
            &core.preflight_report().unwrap().ignored,
            ids::ANIMATIONS_EMPTY
        )
        .is_some(),
        "still hidden after a rescan"
    );
    write(
        &f.mods
            .join(r"Anim Mod\meshes\actors\character\animations\x\empty2.hkx"),
        "",
    );
    core.with_session_mut(|s| {
        s.generation += 1;
        Ok(())
    })
    .unwrap();
    core.request_rebuild();
    rescan(&core);
    let r = core.preflight_report().unwrap();
    assert!(
        find(&r.issues, ids::ANIMATIONS_EMPTY).is_some(),
        "items changed: shown again"
    );
    // Unignore; unknown ids are refused.
    core.ignore_preflight(ids::ANIMATIONS_EMPTY, true).unwrap();
    let r = core.ignore_preflight(ids::ANIMATIONS_EMPTY, false).unwrap();
    assert!(find(&r.issues, ids::ANIMATIONS_EMPTY).is_some());
    assert!(core.ignore_preflight("no-such-issue", true).is_err());

    // Modes: block refuses the game, not the tools; off and warn never refuse.
    core.set_preflight_mode(PreflightMode::Block).unwrap();
    assert_eq!(core.get_preflight_mode().unwrap(), PreflightMode::Block);
    assert!(core.preflight_report().unwrap().blocking);
    let err = core.launch("Play").unwrap_err();
    assert_eq!(err.0, PREFLIGHT_BLOCKED);
    assert_eq!(
        core.events.game(),
        crate::api::GameState::Idle,
        "nothing started"
    );
    assert!(
        core.preflight_gate("Tool").is_ok(),
        "tools fix the errors: never blocked"
    );
    core.set_preflight_mode(PreflightMode::Warn).unwrap();
    assert!(!core.preflight_report().unwrap().blocking);
    assert!(core.preflight_gate("Play").is_ok());
    core.set_preflight_mode(PreflightMode::Off).unwrap();
    assert!(core.preflight_gate("Play").is_ok());
    let stored = fs::read_to_string(f.inst.join(r"dxmod\preflight.json")).unwrap();
    assert!(stored.contains("\"off\""), "{stored}");
    // Errors the user ignored do not block either.
    core.set_preflight_mode(PreflightMode::Block).unwrap();
    let errors: Vec<String> = core
        .preflight_report()
        .unwrap()
        .issues
        .iter()
        .filter(|i| i.severity == "error" && i.ignorable)
        .map(|i| i.id.clone())
        .collect();
    assert!(!errors.is_empty());
    for id in &errors {
        core.ignore_preflight(id, true).unwrap();
    }
    let r = core.preflight_report().unwrap();
    assert!(!r.blocking, "{}", dump(&r.issues));
    assert!(core.preflight_gate("Play").is_ok());
    drop(core);
    cleanup(&f);
}

#[test]
fn preflight_v1_background_scan_and_event() {
    let f = audit_fixture("pf-bg");
    let (core, log) = open(&f);
    core.preflight.set_auto(true);
    core.preflight_list_changed();
    assert!(core.wait_preflight(Duration::from_secs(120)));
    let r = core.preflight_report().unwrap();
    assert!(!r.scanning);
    assert!(
        find(&r.issues, ids::ANIMATIONS_LE).is_some(),
        "{}",
        dump(&r.issues)
    );
    let log = lock(&log);
    assert!(
        log.iter().any(
            |(n, v)| n == EV_PREFLIGHT && v["issues"].as_array().is_some_and(|a| !a.is_empty())
        )
    );
    assert!(
        log.iter().any(|(n, v)| n == EV_TASKS
            && v.as_array().is_some_and(|a| a
                .iter()
                .any(|t| t["id"] == "preflight-scan" && t["outcome"] == "done"))),
        "the scan task ends as done"
    );
    drop(log);
    core.preflight.set_auto(false);
    drop(core);
    cleanup(&f);
}

/// The newest backup folder of the fake instance.
fn newest_backup(f: &Fake) -> PathBuf {
    let mut dirs: Vec<PathBuf> = fs::read_dir(f.inst.join(r"dxmod\backups"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    dirs.sort();
    dirs.pop().unwrap()
}

#[test]
fn preflight_v1_restore_records_files_before_a_failure() {
    let f = fake_instance("pf-restore-fail");
    let m = f.mods.join("Restore Mod");
    write(&m.join(r"SKSE\Plugins\Restore.ini"), "x=1\r\n");
    // A file where the second restored file needs a folder: its move must fail.
    write(&m.join("Blocked"), "not a folder");
    write(
        &m.join("meta.ini"),
        "[General]\r\ninstallationFile=Restore Mod-1-1-0.zip\r\n",
    );
    fs::create_dir_all(f.inst.join("downloads")).unwrap();
    let archive = f.inst.join(r"downloads\Restore Mod-1-1-0.zip");
    zip_of(
        &archive,
        &[
            ("SKSE/Plugins/Restore.dll", b"dll"),
            ("Blocked/Second.dll", b"dll 2"),
        ],
    );
    write(
        &f.profile.join("modlist.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n+Restore Mod\r\n+SKSE64\r\n",
    );
    let (core, _log) = open(&f);
    let plan = crate::preflight::FixPlan::RestoreFromArchive {
        mod_name: "Restore Mod".into(),
        mod_dir: m.clone(),
        archive: archive.clone(),
        files: vec![
            (
                "SKSE/Plugins/Restore.dll".into(),
                "SKSE/Plugins/Restore.dll".into(),
            ),
            ("Blocked/Second.dll".into(), "Blocked/Second.dll".into()),
        ],
    };
    let err = core.apply_fixes(&[("Нет DLL".into(), plan)]).unwrap_err();
    assert!(
        m.join(r"SKSE\Plugins\Restore.dll").is_file(),
        "the first file is in place"
    );
    assert!(err.0.contains("Уже восстановлены"), "{err}");
    assert!(err.0.contains("Restore.dll"), "{err}");
    let manifest = fs::read_to_string(newest_backup(&f).join("preflight-fix.json")).unwrap();
    assert!(manifest.contains("Restore.dll"), "{manifest}");
    assert!(!manifest.contains("Second.dll"), "{manifest}");
    let staging_left = fs::read_dir(f.inst.join(r"dxmod\staging"))
        .map(|mut d| d.next().is_some())
        .unwrap_or(false);
    assert!(!staging_left, "staging cleaned up after the failure too");
    drop(core);
    cleanup(&f);
}

#[test]
fn preflight_v1_ini_fix_only_touches_backed_up_inis() {
    // Local settings: the profile's own Skyrim.ini, its original in the backup.
    let f = fake_instance("pf-ini-local");
    let trap = "[General]\r\nsLanguage=RUSSIAN\r\n[Archive]\r\nbInvalidateOlderFiles=1\r\nsResourceDataDirsFinal=\r\n";
    write(&f.profile.join("Skyrim.ini"), trap);
    let (core, _log) = open(&f);
    let r = core.preflight_report().unwrap();
    let issue = find(&r.issues, ids::INI_ARCHIVE_INVALIDATION).unwrap();
    assert_eq!(issue.items.len(), 1);
    assert_eq!(
        issue.items[0].path.as_deref(),
        Some(f.profile.join("Skyrim.ini").display().to_string().as_str())
    );
    let res = core.fix_preflight(ids::INI_ARCHIVE_INVALIDATION).unwrap();
    let backup = PathBuf::from(res.backup.unwrap());
    assert_eq!(
        fs::read_to_string(backup.join("Skyrim.ini")).unwrap(),
        trap,
        "original kept"
    );
    assert!(
        !fs::read_to_string(f.profile.join("Skyrim.ini"))
            .unwrap()
            .contains("bInvalidate")
    );
    // A file outside the profile and My Games is refused.
    let outside = f.base.join("Other.ini");
    write(&outside, trap);
    let plan = crate::preflight::FixPlan::IniRemoveKeys {
        files: vec![outside.clone()],
        section: "Archive".into(),
        keys: vec!["bInvalidateOlderFiles".into()],
    };
    assert!(core.apply_fixes(&[("INI".into(), plan)]).is_err());
    assert_eq!(fs::read_to_string(&outside).unwrap(), trap, "untouched");
    drop(core);
    cleanup(&f);

    // No local settings: the game reads My Games; that INI is in the backup («My Games»).
    let f = fake_instance("pf-ini-mygames");
    write(
        &f.profile.join("settings.ini"),
        "[General]\r\nLocalSaves=true\r\nLocalSettings=false\r\n",
    );
    write(&f.my_games.join("Skyrim.ini"), trap);
    write(&f.profile.join("Skyrim.ini"), trap);
    let (core, _log) = open(&f);
    let r = core.preflight_report().unwrap();
    let issue = find(&r.issues, ids::INI_ARCHIVE_INVALIDATION).unwrap();
    assert_eq!(
        issue.items[0].path.as_deref(),
        Some(f.my_games.join("Skyrim.ini").display().to_string().as_str()),
        "the INI the game reads, not the profile copy"
    );
    let res = core.fix_preflight(ids::INI_ARCHIVE_INVALIDATION).unwrap();
    let backup = PathBuf::from(res.backup.unwrap());
    assert_eq!(
        fs::read_to_string(backup.join(r"My Games\Skyrim.ini")).unwrap(),
        trap,
        "original kept"
    );
    assert!(
        !fs::read_to_string(f.my_games.join("Skyrim.ini"))
            .unwrap()
            .contains("bInvalidate")
    );
    assert_eq!(
        fs::read_to_string(f.profile.join("Skyrim.ini")).unwrap(),
        trap,
        "the unused profile copy is not touched"
    );
    drop(core);
    cleanup(&f);
}

#[test]
fn preflight_v1_empty_core_hkx_is_a_warning() {
    let f = fake_instance("pf-hkx-core");
    let m = f.mods.join("Creature Mod");
    write(
        &m.join(r"meshes\actors\wolf\character assets\skeleton.hkx"),
        "",
    );
    write(
        &m.join(r"meshes\actors\wolf\behaviors\wolfbehavior.hkx"),
        "",
    );
    write(
        &m.join(r"meshes\actors\character\animations\x\stub.hkx"),
        "",
    );
    write(
        &f.profile.join("modlist.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n+Creature Mod\r\n+SKSE64\r\n",
    );
    let (core, _log) = open(&f);
    core.run_preflight_scan().unwrap();
    let r = core.preflight_report().unwrap();
    let core_issue = find(&r.issues, ids::ANIMATIONS_EMPTY_CORE).unwrap();
    assert_eq!(core_issue.severity, "warning");
    assert_eq!(core_issue.item_count, 2);
    let stub = find(&r.issues, ids::ANIMATIONS_EMPTY).unwrap();
    assert_eq!(stub.severity, "info");
    assert_eq!(
        labels(stub),
        [r"meshes\actors\character\animations\x\stub.hkx"]
    );
    drop(core);
    cleanup(&f);
}

#[test]
fn preflight_v1_bodyslide_rule() {
    use std::os::windows::fs::FileTimesExt;
    let f = fake_instance("pf-bodyslide");
    let m = &f.mods;
    let osp = |set: &str, path: &str, file: &str| {
        format!(
            "<SliderSetInfo version=\"1\"><SliderSet name=\"{set}\"><OutputPath>{path}</OutputPath>\
             <OutputFile GenWeights=\"true\">{file}</OutputFile></SliderSet></SliderSetInfo>"
        )
    };
    let sets = r"CalienteTools\BodySlide\SliderSets";
    // The last BodySlide build (an hour ago) holds the output of a 3BA project.
    let built = m.join(r"BodySlide Output\meshes\armor\old\a_1.nif");
    write(&built, sample::nif(100));
    let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(&built)
        .unwrap()
        .set_times(
            fs::FileTimes::new()
                .set_modified(hour_ago)
                .set_created(hour_ago),
        )
        .unwrap();
    write(
        &m.join("Old 3BA Armor").join(sets).join("Old 3BA.osp"),
        osp("Old 3BA", r"meshes\armor\old", "a"),
    );
    // Installed after it: a 3BA project with no model at all, one the author ships ready-made,
    // and a project for another body (BHUNP).
    write(
        &m.join("New 3BA Mod").join(sets).join("New Outfit 3BA.osp"),
        osp("New Outfit 3BA", r"meshes\armor\new", "b"),
    );
    write(
        &m.join("Prebuilt 3BA Mod").join(sets).join("Pre 3BA.osp"),
        osp("Pre 3BA", r"meshes\armor\pre", "c"),
    );
    write(
        &m.join(r"Prebuilt 3BA Mod\meshes\armor\pre\c_1.nif"),
        sample::nif(100),
    );
    write(
        &m.join("BHUNP Mod").join(sets).join("Thing BHUNP.osp"),
        osp("Thing BHUNP", r"meshes\armor\unp", "d"),
    );
    write(
        &f.profile.join("modlist.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n+BodySlide Output\r\n\
         +BHUNP Mod\r\n+Prebuilt 3BA Mod\r\n+New 3BA Mod\r\n+Old 3BA Armor\r\n+SKSE64\r\n",
    );
    let (core, _log) = open(&f);
    core.run_preflight_scan().unwrap();
    let r = core.preflight_report().unwrap();
    let bs = find(&r.issues, "regen:bodyslide")
        .unwrap_or_else(|| panic!("{}", dump(&r.issues)));
    assert_eq!(bs.severity, "warning", "a project has no model at all");
    assert_eq!(bs.regen_tool, Some(crate::regen::model::RegenTool::Bodyslide));
    let mut l: Vec<String> = bs.items.iter().filter_map(|i| i.mod_name.clone()).collect();
    l.sort();
    assert_eq!(
        l,
        ["New 3BA Mod", "Prebuilt 3BA Mod"],
        "BHUNP is another body; Old is built"
    );
    let text = |name: &str| {
        bs.items
            .iter()
            .find(|i| i.mod_name.as_deref() == Some(name))
            .unwrap()
            .label
            .clone()
    };
    assert!(text("New 3BA Mod").contains("невидимыми"), "{}", text("New 3BA Mod"));
    assert!(
        text("Prebuilt 3BA Mod").contains("1 готовая модель автора — они под его тело"),
        "{}",
        text("Prebuilt 3BA Mod")
    );
    assert!(!text("Prebuilt 3BA Mod").contains("невидимыми"));
    drop(core);
    cleanup(&f);
}
