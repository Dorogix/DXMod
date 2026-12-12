//! «Доктор сейвов» on the fake instance: the list with thumbnails and health from the
//! background scan, the diagnosis, ReSaver-exact cleaning with backups, restore, trash, and a
//! power cut at every step of each write. Saves are synthetic (`doryx_insight::ess::fixture`);
//! nothing here touches the real build.

use super::*;
use crate::api::{ProblemSeverity, SaveFix, SaveHealth, SaveInfo, TimelineQuery};
use crate::saves::test_hooks;
use doryx_insight::ess::fixture::{Fixture, fixture_save};
use doryx_insight::ess::{self, CleanSpec, Ess};

const BASE_FT: u64 = 134_077_755_940_000_000;
const MINUTE: u64 = 60 * 10_000_000;

fn save_path(f: &Fake, n: u32) -> PathBuf {
    f.profile.join("saves").join(format!(
        "Save{n}_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000134_202611132206{n:02}_2_1.ess"
    ))
}

fn put_save(f: &Fake, n: u32, fx: &Fixture) -> (PathBuf, Vec<u8>) {
    let p = save_path(f, n);
    let data = fixture_save(fx);
    write(&p, &data);
    write(&p.with_extension("skse"), format!("co-save of {n}"));
    (p, data)
}

/// The Save35 picture: 60 stuck `OCollectorMCM.OnConfigManagerReady` while The Collector runs.
fn stuck(n: u32, minute: u64) -> Fixture {
    Fixture {
        number: n,
        stuck: 60,
        filetime: BASE_FT + minute * MINUTE,
        ..Fixture::default()
    }
}

/// A calm save after the cleaning: no queue, no running Collector.
fn calm(n: u32, minute: u64) -> Fixture {
    Fixture {
        number: n,
        stuck: 0,
        collector_running: false,
        undefined_instances: 0,
        filetime: BASE_FT + minute * MINUTE,
        padding: 40,
        ..Fixture::default()
    }
}

/// `listSaveInfos` until the background scan has judged every save.
fn infos_settled(core: &Arc<Core>) -> Vec<SaveInfo> {
    let t0 = Instant::now();
    loop {
        let list = core.list_save_infos().unwrap();
        if list.iter().all(|s| s.health != SaveHealth::Unknown) {
            return list;
        }
        assert!(t0.elapsed() < Duration::from_secs(90), "scan did not finish: {list:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn info<'a>(list: &'a [SaveInfo], p: &Path) -> &'a SaveInfo {
    list.iter()
        .find(|s| s.file == p.to_string_lossy())
        .unwrap_or_else(|| panic!("{} not listed", p.display()))
}

fn timeline_titles(core: &Core) -> Vec<String> {
    core.list_timeline(&TimelineQuery {
        limit: 200,
        before: None,
    })
    .unwrap()
    .into_iter()
    .map(|e| e.title)
    .collect()
}

fn backup_dir(f: &Fake) -> PathBuf {
    f.inst.join(r"dxmod\saves-backup\Default")
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn zero_collector() -> (Vec<SaveFix>, Vec<String>) {
    (
        vec![SaveFix::ZeroThreads],
        vec!["OCollectorMCM".into(), "ocollectormain".into()],
    )
}

fn expected_clean(data: &[u8], spec: &CleanSpec) -> Vec<u8> {
    ess::clean(&Ess::parse(data.to_vec()).unwrap(), spec)
        .unwrap()
        .bytes
}

fn collector_spec() -> CleanSpec {
    CleanSpec {
        zero_scripts: vec!["OCollectorMCM".into(), "ocollectormain".into()],
        ..CleanSpec::default()
    }
}

/// No journal and no temp files left anywhere.
fn assert_tidy(f: &Fake) {
    assert!(
        !f.inst.join(r"dxmod\saves-backup\journal.json").exists(),
        "journal left"
    );
    let tmp: Vec<String> = names(&f.profile.join("saves"))
        .into_iter()
        .filter(|n| n.contains("dxmod-"))
        .collect();
    assert!(tmp.is_empty(), "temp files left: {tmp:?}");
}

#[test]
fn save_doctor_lists_scans_and_diagnoses() {
    let f = fake_instance("saves-doctor");
    let (s30, _) = put_save(&f, 30, &stuck(30, 0));
    let (s31, _) = put_save(&f, 31, &calm(31, 10));
    // The Collector's MCM script is loose in a mod: its threads name that mod.
    write(&f.mods.join(r"Patch Mod\Scripts\OCollectorMCM.pex"), "pex");
    let garbage = f.profile.join(r"saves\save1.ess");
    let (core, log) = open(&f);

    let first = core.list_save_infos().unwrap();
    assert_eq!(first.len(), 3);
    let list = infos_settled(&core);
    assert!(
        lock(&log).iter().any(|(n, _)| n == crate::saves::EV_SAVES),
        "the scan sends the list"
    );
    // Newest first by the save's own time (the broken file has none: its file time).
    let order: Vec<&str> = list.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(order[0], "save1");
    assert!(order[1].starts_with("Save31_") && order[2].starts_with("Save30_"));

    let a = info(&list, &s30);
    assert_eq!(a.health, SaveHealth::Bad);
    assert_eq!(
        a.health_note.as_deref(),
        Some("60 зависших потоков OCollectorMCM.OnConfigManagerReady")
    );
    assert_eq!(
        (a.number, a.level, a.character.as_deref()),
        (Some(30), Some(2), Some("Лунарис"))
    );
    assert_eq!(a.location.as_deref(), Some("Riverwood Trader"));
    assert_eq!(a.game_date.as_deref(), Some("001.41.00"));
    assert_eq!(a.race.as_deref(), Some("NordRace"));
    assert_eq!(a.plugins, Some(4));
    assert_eq!(a.co_save_bytes, Some("co-save of 30".len() as u64));
    assert!(!a.has_backup);
    let shot = a.screenshot.as_deref().unwrap();
    assert!(shot.starts_with("data:image/png;base64,"), "{shot}");
    let b = info(&list, &s31);
    assert_eq!(b.health, SaveHealth::Warning, "{:?}", b.health_note);
    let g = info(&list, &garbage);
    assert_eq!(
        (g.health, g.health_note.as_deref()),
        (SaveHealth::Bad, Some("Сейв не читается"))
    );
    // The contract's field names.
    let v = serde_json::to_value(a).unwrap();
    for k in ["coSaveBytes", "healthNote", "hasBackup", "gameDate", "sizeBytes"] {
        assert!(v.get(k).is_some(), "{k}");
    }
    assert_eq!(v["health"], "bad");

    let d = core.diagnose_save(&s30.to_string_lossy()).unwrap();
    assert_eq!(d.counts.active_threads, 2 + 2 + 1 + 60 + 1);
    assert_eq!(d.counts.suspended_stacks, 61);
    assert_eq!(d.counts.unattached_instances, 3);
    assert_eq!(d.counts.function_messages, 2);
    let g0 = &d.thread_groups[0];
    assert_eq!(
        (g0.script.as_str(), g0.event.as_deref(), g0.count, g0.suspended),
        ("OCollectorMCM", Some("OnConfigManagerReady"), 60, 60)
    );
    assert_eq!(g0.r#mod.as_deref(), Some("Patch Mod"));
    let p0 = &d.problems[0];
    assert!(p0.id.starts_with("stuck:"), "{:?}", d.problems);
    assert_eq!((p0.severity, p0.fix), (ProblemSeverity::Error, Some(SaveFix::ZeroThreads)));
    assert!(p0.detail.contains("OCollectorMCM.OnInit"), "{}", p0.detail);
    assert_eq!(d.missing_plugins, ["Update.esm", "OCollector.esp", "Light.esl"]);
    assert!(d.problems.iter().any(|p| p.id == "missing-plugins"));
    let removed = d
        .undefined_scripts
        .iter()
        .find(|u| u.script == "RemovedModScript")
        .unwrap();
    assert_eq!(removed.instances, 1);
    assert!(
        !d.undefined_scripts.iter().any(|u| u.script == "OCollectorMCM"),
        "its .pex is in Patch Mod"
    );
    assert!(
        d.problems
            .iter()
            .any(|p| p.id == "undefined-saved" && p.fix == Some(SaveFix::RemoveUndefined))
    );
    assert!(
        d.problems
            .iter()
            .any(|p| p.id == "unattached" && p.severity == ProblemSeverity::Info)
    );
    assert!(d.growth.is_none(), "the oldest save of Лунарис");
    let v = serde_json::to_value(&d).unwrap();
    assert_eq!(v["threadGroups"][0]["mod"], "Patch Mod");
    assert!(v["counts"]["activeThreads"].is_number() && v["papyrusBytes"].is_number());

    let d = core.diagnose_save(&s31.to_string_lossy()).unwrap();
    let gr = d.growth.as_ref().unwrap();
    assert_eq!(gr.prev_file, s30.to_string_lossy());
    assert_eq!(gr.threads_delta, -63, "60 stuck, 2 Collector and 1 removed mod's thread gone");
    assert!(gr.size_delta < 0 && gr.instances_delta == -1);
    assert!(!d.problems.iter().any(|p| p.id.starts_with("stuck:")));

    // Facts are cached on disk; a restart judges the saves again from the cache.
    let cache = f.base.join(r"dxmod-data\cache\saves");
    assert!(names(&cache).iter().filter(|n| n.ends_with(".json")).count() >= 3);
    drop(core);
    let (core, _log) = open(&f);
    let again = infos_settled(&core);
    assert_eq!(info(&again, &s30).health_note, a.health_note);

    // Only the active profile's saves.
    assert!(core.diagnose_save(r"C:\Windows\win.ess").is_err());
    assert!(
        core.trash_save(&f.data.join("Skyrim.esm").to_string_lossy())
            .is_err()
    );
    drop(core);
    cleanup(&f);
}

#[test]
fn save_doctor_cleans_restores_and_trashes_like_resaver() {
    // Writes saves, which DXMod refuses while a game runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("saves-clean");
    // No running thread of a removed mod here, so the cleaned save is only «warning».
    let (s30, orig) = put_save(
        &f,
        30,
        &Fixture {
            undefined_instances: 0,
            ..stuck(30, 0)
        },
    );
    let (s31, _) = put_save(&f, 31, &calm(31, 10));
    let file = s30.to_string_lossy().into_owned();
    let (core, log) = open(&f);
    let (fixes, scripts) = zero_collector();

    let plan = core.plan_save_clean(&file, &fixes, &scripts).unwrap();
    assert_eq!(plan.blocked, None, "{plan:?}");
    assert_eq!(plan.fixes.len(), 1);
    assert_eq!(plan.fixes[0].count, 2);
    assert!(
        plan.fixes[0].detail.contains("OCollectorMCM.OnInit")
            && plan.fixes[0].detail.contains("ocollectormain.OnInit"),
        "{}",
        plan.fixes[0].detail
    );
    let w = plan.warnings.join("\n");
    assert!(w.contains("нативную функцию Armor.HasKeywordString"), "{w}");
    assert!(w.contains("60 приостановленных потоков OCollectorMCM"), "{w}");
    assert!(
        core.plan_save_clean(&file, &[], &[])
            .unwrap()
            .blocked
            .is_some()
    );
    let p = core
        .plan_save_clean(&file, &[SaveFix::RemoveUnattached, SaveFix::RemoveUndefined], &[])
        .unwrap();
    assert_eq!(p.fixes[0].count, 3);
    assert_eq!(p.fixes[1].count, 1 + 1, "the undefined script and its reference");

    // Clean: the file is exactly ReSaver's output; the original is backed up first.
    let r = core.clean_save(&file, &fixes, &scripts).unwrap();
    let want = expected_clean(&orig, &collector_spec());
    assert_eq!(fs::read(&s30).unwrap(), want);
    let original = backup_dir(&f).join(s30.file_name().unwrap());
    assert_eq!(fs::read(&original).unwrap(), orig);
    assert_eq!(
        fs::read(original.with_extension("skse")).unwrap(),
        b"co-save of 30"
    );
    assert_eq!(fs::read(s30.with_extension("skse")).unwrap(), b"co-save of 30");
    assert_eq!(r.backup, original.to_string_lossy());
    assert_eq!(r.before.active_threads, r.after.active_threads);
    assert_eq!((r.before.script_instances, r.after.script_instances), (25, 25));
    assert!(r.message.contains("saves-backup"), "{}", r.message);
    assert_tidy(&f);
    let titles = timeline_titles(&core);
    let stem = s30.file_stem().unwrap().to_string_lossy().into_owned();
    assert!(titles.contains(&format!("Сейв очищен: {stem}")), "{titles:?}");
    assert!(lock(&log).iter().any(|(n, _)| n == crate::saves::EV_SAVES));
    let list = infos_settled(&core);
    let a = info(&list, &s30);
    assert!(a.has_backup);
    assert_eq!(
        a.health,
        SaveHealth::Warning,
        "the queue stays but nothing holds it now: {:?}",
        a.health_note
    );
    // Nothing left to stop.
    let again = core.plan_save_clean(&file, &fixes, &scripts).unwrap();
    assert_eq!(again.fixes[0].count, 0);
    assert!(again.blocked.is_some());
    assert!(core.clean_save(&file, &fixes, &scripts).is_err());
    assert_eq!(fs::read(&s30).unwrap(), want, "a refused clean changes nothing");

    // A second clean keeps the first original; the earlier cleaned file is kept too.
    core.clean_save(&file, &[SaveFix::RemoveUnattached], &[])
        .unwrap();
    let twice = expected_clean(
        &want,
        &CleanSpec {
            remove_unattached: true,
            ..CleanSpec::default()
        },
    );
    assert_eq!(fs::read(&s30).unwrap(), twice);
    assert_eq!(fs::read(&original).unwrap(), orig);
    let kept: Vec<String> = names(&backup_dir(&f))
        .into_iter()
        .filter(|n| n.contains(".cleaned-") && n.ends_with(".ess"))
        .collect();
    assert_eq!(kept.len(), 1, "{:?}", names(&backup_dir(&f)));
    assert_eq!(fs::read(backup_dir(&f).join(&kept[0])).unwrap(), want);

    // Restore: the original is back, the cleaned file is kept.
    core.restore_save_backup(&file).unwrap();
    assert_eq!(fs::read(&s30).unwrap(), orig);
    assert!(!original.exists(), "its identical copy is not kept twice");
    let kept: Vec<String> = names(&backup_dir(&f))
        .into_iter()
        .filter(|n| n.contains(".cleaned-") && n.ends_with(".ess"))
        .collect();
    assert_eq!(kept.len(), 2);
    assert!(
        kept.iter()
            .any(|k| fs::read(backup_dir(&f).join(k)).unwrap() == twice)
    );
    assert_tidy(&f);
    assert!(!info(&core.list_save_infos().unwrap(), &s30).has_backup);
    assert!(
        timeline_titles(&core).contains(&format!("Сейв возвращён к оригиналу: {stem}"))
    );
    let e = core.restore_save_backup(&file).unwrap_err();
    assert!(e.0.contains("Оригинала"), "{e}");

    // Trash: .ess + .skse move to dxmod\replaced\saves.
    let file31 = s31.to_string_lossy().into_owned();
    core.trash_save(&file31).unwrap();
    let replaced = f.inst.join(r"dxmod\replaced\saves");
    assert!(replaced.join(s31.file_name().unwrap()).is_file());
    assert!(replaced.join(s31.with_extension("skse").file_name().unwrap()).is_file());
    assert!(!s31.exists() && !s31.with_extension("skse").exists());
    let list = core.list_save_infos().unwrap();
    assert!(!list.iter().any(|s| s.file == file31));
    let stem31 = s31.file_stem().unwrap().to_string_lossy().into_owned();
    assert!(timeline_titles(&core).contains(&format!("Сейв убран: {stem31}")));
    assert!(core.trash_save(&file31).is_err(), "already gone");
    drop(core);
    cleanup(&f);
}

#[test]
fn save_writes_survive_a_power_cut_at_every_step() {
    // Writes saves, which DXMod refuses while a game runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("saves-power");
    let (s30, orig) = put_save(&f, 30, &stuck(30, 0));
    let file = s30.to_string_lossy().into_owned();
    let original = backup_dir(&f).join(s30.file_name().unwrap());
    let cleaned = expected_clean(&orig, &collector_spec());
    let (fixes, scripts) = zero_collector();
    let reset = || {
        let _ = fs::remove_dir_all(f.inst.join(r"dxmod\saves-backup"));
        write(&s30, &orig);
        write(&s30.with_extension("skse"), "co-save of 30");
    };

    for (step, done) in [
        ("clean:prepared", false),
        ("clean:backup", false),
        ("clean:tmp", false),
        ("clean:commit", true),
        ("clean:renamed", true),
    ] {
        reset();
        let (core, _log) = open(&f);
        test_hooks::cut_at(Some(step));
        let e = core.clean_save(&file, &fixes, &scripts).unwrap_err();
        test_hooks::cut_at(None);
        assert!(test_hooks::is_power_cut(&e), "{step}: {e}");
        drop(core);
        // The next start repairs it on the first saves call.
        let (core, _log) = open(&f);
        for _ in 0..2 {
            core.list_save_infos().unwrap();
            assert_tidy(&f);
            if done {
                assert_eq!(fs::read(&s30).unwrap(), cleaned, "{step}: finished");
                assert_eq!(fs::read(&original).unwrap(), orig, "{step}: backup");
            } else {
                assert_eq!(fs::read(&s30).unwrap(), orig, "{step}: rolled back");
                assert!(
                    names(&backup_dir(&f)).is_empty(),
                    "{step}: {:?}",
                    names(&backup_dir(&f))
                );
            }
        }
        if done {
            let titles = timeline_titles(&core);
            assert!(
                titles.iter().any(|t| t.starts_with("Сейв очищен") && t.ends_with("(доведено после сбоя)")),
                "{step}: {titles:?}"
            );
        }
        drop(core);
    }

    for (step, done) in [
        ("restore:prepared", false),
        ("restore:kept", false),
        ("restore:tmp", false),
        ("restore:commit", true),
        ("restore:renamed", true),
    ] {
        reset();
        let (core, _log) = open(&f);
        core.clean_save(&file, &fixes, &scripts).unwrap();
        // The co-save changed since the clean: the restore puts the original's back too.
        write(&s30.with_extension("skse"), "co-save written later");
        test_hooks::cut_at(Some(step));
        let e = core.restore_save_backup(&file).unwrap_err();
        test_hooks::cut_at(None);
        assert!(test_hooks::is_power_cut(&e), "{step}: {e}");
        drop(core);
        let (core, _log) = open(&f);
        for _ in 0..2 {
            core.list_save_infos().unwrap();
            assert_tidy(&f);
            let kept: Vec<String> = names(&backup_dir(&f))
                .into_iter()
                .filter(|n| n.contains(".cleaned-") && n.ends_with(".ess"))
                .collect();
            let live_skse = fs::read(s30.with_extension("skse")).unwrap();
            if done {
                assert_eq!(fs::read(&s30).unwrap(), orig, "{step}: restored");
                assert_eq!(live_skse, b"co-save of 30", "{step}: the original's .skse");
                assert!(!original.exists(), "{step}");
                assert!(!original.with_extension("dxmod.json").exists(), "{step}");
                assert_eq!(kept.len(), 1, "{step}");
                let k = backup_dir(&f).join(&kept[0]);
                assert_eq!(fs::read(&k).unwrap(), cleaned);
                assert_eq!(
                    fs::read(k.with_extension("skse")).unwrap(),
                    b"co-save written later",
                    "{step}: the replaced .skse is kept"
                );
            } else {
                assert_eq!(fs::read(&s30).unwrap(), cleaned, "{step}: still cleaned");
                assert_eq!(live_skse, b"co-save written later", "{step}");
                assert_eq!(fs::read(&original).unwrap(), orig, "{step}");
                assert!(kept.is_empty(), "{step}: {kept:?}");
                assert!(
                    !names(&backup_dir(&f)).iter().any(|n| n.contains(".cleaned-")),
                    "{step}"
                );
            }
        }
        drop(core);
    }

    for step in ["trash:journal", "trash:moved"] {
        reset();
        let (core, _log) = open(&f);
        test_hooks::cut_at(Some(step));
        let e = core.trash_save(&file).unwrap_err();
        test_hooks::cut_at(None);
        assert!(test_hooks::is_power_cut(&e), "{step}: {e}");
        drop(core);
        let (core, _log) = open(&f);
        core.list_save_infos().unwrap();
        assert_tidy(&f);
        assert!(!s30.exists() && !s30.with_extension("skse").exists(), "{step}");
        let replaced = names(&f.inst.join(r"dxmod\replaced\saves"));
        assert!(
            replaced.iter().filter(|n| n.starts_with("Save30_")).count() >= 2,
            "{step}: {replaced:?}"
        );
        let _ = fs::remove_dir_all(f.inst.join(r"dxmod\replaced\saves"));
        drop(core);
    }
    cleanup(&f);
}

/// A file-locking handle (no sharing): every other open of the file fails, as when OneDrive or
/// an antivirus holds it.
fn lock_file(p: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(p)
        .unwrap()
}

#[test]
fn save_backups_belong_to_the_very_file_dxmod_cleaned() {
    // Writes saves, which DXMod refuses while a game runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("saves-owner");
    let (s30, orig) = put_save(&f, 30, &stuck(30, 0));
    let file = s30.to_string_lossy().into_owned();
    let skse = s30.with_extension("skse");
    let original = backup_dir(&f).join(s30.file_name().unwrap());
    let record = original.with_extension("dxmod.json");
    let (fixes, scripts) = zero_collector();
    let (core, _log) = open(&f);

    // The record is there and hasBackup follows it; the .skse copy is the co-save's.
    core.clean_save(&file, &fixes, &scripts).unwrap();
    let cleaned = fs::read(&s30).unwrap();
    assert!(record.is_file());
    assert_eq!(fs::read(original.with_extension("skse")).unwrap(), b"co-save of 30");
    assert!(info(&core.list_save_infos().unwrap(), &s30).has_backup);

    // Another file under the same name (or the cleaned one changed): no «Вернуть оригинал».
    let other = fixture_save(&calm(30, 5));
    write(&s30, &other);
    assert!(!info(&core.list_save_infos().unwrap(), &s30).has_backup);
    let e = core.restore_save_backup(&file).unwrap_err();
    assert!(e.0.contains("изменился после очистки"), "{e}");
    assert_eq!(fs::read(&s30).unwrap(), other, "refused: nothing changed");
    assert_eq!(fs::read(&original).unwrap(), orig);

    // Cleaning that other file puts the old set aside (never deleted) and starts its own.
    core.clean_save(&file, &[SaveFix::RemoveUnattached], &[])
        .unwrap();
    let stale: Vec<String> = names(&backup_dir(&f))
        .into_iter()
        .filter(|n| n.contains(".stale-"))
        .collect();
    assert_eq!(stale.len(), 3, "ess, skse, record: {stale:?}");
    let stale_ess = stale.iter().find(|n| n.ends_with(".ess")).unwrap();
    assert_eq!(fs::read(backup_dir(&f).join(stale_ess)).unwrap(), orig);
    assert_eq!(fs::read(&original).unwrap(), other);
    core.restore_save_backup(&file).unwrap();
    assert_eq!(fs::read(&s30).unwrap(), other);
    assert!(!original.exists() && !record.exists());

    // The original already in place: its identical copy goes, with a note; a .skse copy that
    // differs from the co-save in place is put aside, not deleted.
    write(&s30, &orig);
    core.clean_save(&file, &fixes, &scripts).unwrap();
    assert_eq!(fs::read(&s30).unwrap(), cleaned);
    write(&s30, &orig);
    write(&skse, "co-save written later");
    core.restore_save_backup(&file).unwrap();
    assert!(!original.exists() && !record.exists());
    assert!(!original.with_extension("skse").exists());
    let aside: Vec<String> = names(&backup_dir(&f))
        .into_iter()
        .filter(|n| n.contains(".stale-") && n.ends_with(".skse"))
        .collect();
    assert_eq!(aside.len(), 2, "{aside:?}");
    assert!(
        aside
            .iter()
            .any(|n| fs::read(backup_dir(&f).join(n)).unwrap() == b"co-save of 30")
    );
    assert_eq!(fs::read(&skse).unwrap(), b"co-save written later");
    let stem = s30.file_stem().unwrap().to_string_lossy().into_owned();
    assert!(timeline_titles(&core).contains(&format!("Оригинал сейва уже на месте: {stem}")));

    // A backup without DXMod's record (an older DXMod, or made by hand) is never restored.
    write(&skse, "co-save of 30");
    core.clean_save(&file, &fixes, &scripts).unwrap();
    fs::remove_file(&record).unwrap();
    let e = core.restore_save_backup(&file).unwrap_err();
    assert!(e.0.contains("нет записи DXMod"), "{e}");
    assert_eq!(fs::read(&s30).unwrap(), cleaned);
    assert_tidy(&f);
    drop(core);
    cleanup(&f);
}

#[test]
fn locked_files_wait_and_trash_moves_only_what_it_recorded() {
    // Writes saves, which DXMod refuses while a game runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("saves-locked");
    let (s30, orig) = put_save(&f, 30, &stuck(30, 0));
    let (s31, _) = put_save(&f, 31, &calm(31, 10));
    let file = s30.to_string_lossy().into_owned();
    let file31 = s31.to_string_lossy().into_owned();
    let cleaned = expected_clean(&orig, &collector_spec());
    let (fixes, scripts) = zero_collector();
    let journal = f.inst.join(r"dxmod\saves-backup\journal.json");

    // A clean cut at «commit»; then the save is held by another program.
    let (core, _log) = open(&f);
    test_hooks::cut_at(Some("clean:commit"));
    assert!(core.clean_save(&file, &fixes, &scripts).is_err());
    test_hooks::cut_at(None);
    drop(core);
    let held = lock_file(&s30);
    let (core, _log) = open(&f);
    let _ = core.list_save_infos();
    assert!(journal.is_file(), "an unreadable save means «try again later»");
    // Every write is refused while it waits, naming the journal; nothing is overwritten.
    let before = fs::read(&journal).unwrap();
    for e in [
        core.clean_save(&file31, &[SaveFix::RemoveUnattached], &[])
            .unwrap_err(),
        core.trash_save(&file31).unwrap_err(),
    ] {
        assert!(e.0.contains("не доведена до конца"), "{e}");
        assert!(e.0.contains("занят другой программой"), "the actual reason: {e}");
        assert!(e.0.contains("journal.json"), "{e}");
    }
    let plan = core
        .plan_save_clean(&file31, &[SaveFix::RemoveUnattached], &[])
        .unwrap();
    assert!(
        plan.blocked
            .as_deref()
            .is_some_and(|b| b.contains("не доведена до конца")),
        "{plan:?}"
    );
    assert_eq!(fs::read(&journal).unwrap(), before);
    assert!(s31.is_file());
    // Released: the next call finishes the clean, then the refused write goes through.
    drop(held);
    core.list_save_infos().unwrap();
    assert!(!journal.exists());
    assert_eq!(fs::read(&s30).unwrap(), cleaned);
    assert_tidy(&f);

    // Trash cut after its journal: the .ess changed meanwhile, so only the .skse moves.
    test_hooks::cut_at(Some("trash:journal"));
    assert!(core.trash_save(&file31).is_err());
    test_hooks::cut_at(None);
    let changed = fixture_save(&calm(31, 11));
    write(&s31, &changed);
    // The journaled target is taken by something else: it is never replaced.
    let replaced = f.inst.join(r"dxmod\replaced\saves");
    let skse_target = replaced.join(s31.with_extension("skse").file_name().unwrap());
    write(&skse_target, "someone else's file");
    drop(core);
    let (core, _log) = open(&f);
    core.list_save_infos().unwrap();
    assert!(!journal.exists());
    assert_eq!(fs::read(&s31).unwrap(), changed, "a changed .ess stays in place");
    assert!(!s31.with_extension("skse").exists(), "the unchanged .skse moved");
    assert_eq!(fs::read(&skse_target).unwrap(), b"someone else's file");
    let moved: Vec<String> = names(&replaced)
        .into_iter()
        .filter(|n| n.contains(".moved-") && n.ends_with(".skse"))
        .collect();
    assert_eq!(moved.len(), 1, "{:?}", names(&replaced));
    assert_eq!(fs::read(replaced.join(&moved[0])).unwrap(), b"co-save of 31");
    assert!(!names(&replaced).iter().any(|n| n.ends_with(".ess")));
    // The note says what happened, not «убран».
    let stem31 = s31.file_stem().unwrap().to_string_lossy().into_owned();
    let titles = timeline_titles(&core);
    assert!(titles.contains(&format!("Сейв убран не полностью: {stem31}")), "{titles:?}");
    assert!(!titles.iter().any(|t| t.starts_with(&format!("Сейв убран: {stem31}"))));
    drop(core);
    cleanup(&f);
}

#[test]
fn restore_refuses_an_original_whose_skse_is_not_the_recorded_one() {
    // Writes saves, which DXMod refuses while a game runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("saves-skse-record");
    let (s30, _) = put_save(&f, 30, &stuck(30, 0));
    let file = s30.to_string_lossy().into_owned();
    let original = backup_dir(&f).join(s30.file_name().unwrap());
    let backup_skse = original.with_extension("skse");
    let (fixes, scripts) = zero_collector();
    let (core, _log) = open(&f);
    core.clean_save(&file, &fixes, &scripts).unwrap();
    let cleaned = fs::read(&s30).unwrap();
    for change in ["replaced", "deleted"] {
        if change == "replaced" {
            write(&backup_skse, "someone else's co-save");
        } else {
            fs::remove_file(&backup_skse).unwrap();
        }
        let e = core.restore_save_backup(&file).unwrap_err();
        assert!(e.0.contains("не тот, что был при очистке"), "{change}: {e}");
        assert_eq!(fs::read(&s30).unwrap(), cleaned, "{change}: nothing restored");
        assert_eq!(fs::read(s30.with_extension("skse")).unwrap(), b"co-save of 30");
        assert!(original.is_file(), "{change}: the original copy stays");
        assert_tidy(&f);
    }
    // With its own .skse back, the restore goes through.
    write(&backup_skse, "co-save of 30");
    core.restore_save_backup(&file).unwrap();
    assert!(!original.exists());
    drop(core);
    cleanup(&f);
}

#[test]
fn a_target_that_appears_before_the_rename_is_never_replaced() {
    // Writes saves, which DXMod refuses while a game runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("saves-race");
    let (s31, data31) = put_save(&f, 31, &calm(31, 10));
    let file31 = s31.to_string_lossy().into_owned();
    let replaced = f.inst.join(r"dxmod\replaced\saves");
    let target = replaced.join(s31.file_name().unwrap());
    let (core, _log) = open(&f);
    // Another program creates the very target between DXMod's check and its rename.
    test_hooks::set_before_rename(Some(Box::new(|d: &Path| {
        if d.extension().is_some_and(|x| x == "ess") && !d.exists() {
            fs::write(d, "raced in").unwrap();
        }
    })));
    let e = core.trash_save(&file31).unwrap_err();
    test_hooks::set_before_rename(None);
    assert!(e.0.contains("не перенесён"), "{e}");
    assert_eq!(fs::read(&target).unwrap(), b"raced in", "never replaced");
    assert_eq!(fs::read(&s31).unwrap(), data31, "the save is still in place");
    // The next call finishes it under a free name, still without replacing anything.
    core.list_save_infos().unwrap();
    assert!(!s31.exists() && !s31.with_extension("skse").exists());
    assert_eq!(fs::read(&target).unwrap(), b"raced in");
    let moved: Vec<String> = names(&replaced)
        .into_iter()
        .filter(|n| n.contains(".moved-") && n.ends_with(".ess"))
        .collect();
    assert_eq!(moved.len(), 1, "{:?}", names(&replaced));
    assert_eq!(fs::read(replaced.join(&moved[0])).unwrap(), data31);
    assert_tidy(&f);

    // A trash where every file changed after it began moves nothing and says so.
    let (s32, _) = put_save(&f, 32, &calm(32, 20));
    let file32 = s32.to_string_lossy().into_owned();
    test_hooks::cut_at(Some("trash:journal"));
    assert!(core.trash_save(&file32).is_err());
    test_hooks::cut_at(None);
    write(&s32, fixture_save(&calm(32, 21)));
    write(&s32.with_extension("skse"), "co-save written later");
    core.list_save_infos().unwrap();
    assert!(s32.is_file() && s32.with_extension("skse").is_file());
    let stem32 = s32.file_stem().unwrap().to_string_lossy().into_owned();
    let titles = timeline_titles(&core);
    assert!(titles.contains(&format!("Сейв не убран: {stem32}")), "{titles:?}");
    assert_tidy(&f);
    drop(core);
    cleanup(&f);
}

/// Read-only run on the owner's TrueAE build (`--ignored`): health of every real save against
/// the real build (loose scripts through the VFS, scripts in the game's and mods' BSAs), a few
/// diagnoses and a plan. Nothing is written into the build: the saves folder is compared before
/// and after, and no `dxmod\saves-backup` appears.
#[test]
#[ignore]
fn real_saves_health_read_only() {
    const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
    let inst = Path::new(INSTANCE);
    if !inst.is_dir() {
        assert!(
            std::env::var("DXMOD_REAL_DATA").ok().as_deref() != Some("1"),
            "DXMOD_REAL_DATA=1, but {INSTANCE} is not there"
        );
        eprintln!("SKIPPED: {INSTANCE} is not there (set DXMOD_REAL_DATA=1 to make this a failure)");
        return;
    }
    let base = scratch("real-saves");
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
    let summary = core.open_instance(INSTANCE).unwrap();
    let saves = inst.join("profiles").join(&summary.active_profile).join("saves");
    let backup = inst.join(r"dxmod\saves-backup");
    let had_backup = backup.exists();
    let before = tree_meta(&saves);

    let t = Instant::now();
    let first = core.list_save_infos().unwrap();
    println!(
        "listSaveInfos (headers + thumbnails): {} saves, {:.0} ms",
        first.len(),
        t.elapsed().as_secs_f64() * 1000.0
    );
    let t = Instant::now();
    let list = infos_settled(&core);
    println!(
        "background scan (index + BSA scripts + {} saves): {:.1} s",
        list.len(),
        t.elapsed().as_secs_f64()
    );
    let t = Instant::now();
    let _ = core.list_save_infos().unwrap();
    println!(
        "listSaveInfos again (all cached): {:.0} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    println!("| save | MB | co-save KB | health | note |");
    println!("|---|---|---|---|---|");
    for s in &list {
        println!(
            "| {} | {:.1} | {} | {:?} | {} |",
            s.name.split('_').next().unwrap_or(&s.name),
            s.size_bytes as f64 / 1_048_576.0,
            s.co_save_bytes.unwrap_or(0) / 1024,
            s.health,
            s.health_note.as_deref().unwrap_or("")
        );
        assert!(s.screenshot.is_some(), "{}", s.name);
    }
    for n in ["Save1_", "Save34_", "Save35_", "Save41_"] {
        let Some(s) = list.iter().find(|s| s.name.starts_with(n)) else {
            continue;
        };
        let d = core.diagnose_save(&s.file).unwrap();
        println!(
            "\n{n}: counts {:?}\n  groups: {}\n  undefined: {} (first: {})\n  missing plugins: {}\n  growth: {:?}",
            d.counts,
            d.thread_groups
                .iter()
                .take(4)
                .map(|g| format!(
                    "{}.{} ×{} ({} susp., mod {:?})",
                    g.script,
                    g.event.as_deref().unwrap_or("?"),
                    g.count,
                    g.suspended,
                    g.r#mod
                ))
                .collect::<Vec<_>>()
                .join("; "),
            d.undefined_scripts.len(),
            d.undefined_scripts
                .iter()
                .take(8)
                .map(|u| format!("{} ({})", u.script, u.instances))
                .collect::<Vec<_>>()
                .join(", "),
            d.missing_plugins.len(),
            d.growth
        );
        for p in &d.problems {
            println!("  [{:?}] {} — fix {:?}", p.severity, p.title, p.fix);
        }
    }
    if let Some(s) = list.iter().find(|s| s.name.starts_with("Save34_")) {
        let (fixes, scripts) = zero_collector();
        let plan = core.plan_save_clean(&s.file, &fixes, &scripts).unwrap();
        println!("\nplan Save34 zero-threads: {plan:#?}");
    }
    assert_eq!(tree_meta(&saves), before, "the saves folder is untouched");
    assert_eq!(backup.exists(), had_backup, "no saves-backup appeared");
    drop(core);
    let _ = fs::remove_dir_all(&base);
}
