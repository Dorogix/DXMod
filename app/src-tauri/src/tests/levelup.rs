//! «Поднять уровень» on the fake instance: the plan, the NEW save next to the original (the
//! original never changes), the `.skse` copy, refusals and a power cut at every step.
//! Saves are synthetic (`doryx_insight::ess::fixture` with the player's ACHR form).

use super::*;
use crate::api::TimelineQuery;
use crate::saves::test_hooks;
use doryx_insight::ess::fixture::{Fixture, fixture_save};
use doryx_insight::ess::{Compression, Ess, level};

const BASE_FT: u64 = 134_077_755_940_000_000;

fn save_path(f: &Fake, n: u32) -> PathBuf {
    f.profile.join("saves").join(format!(
        "Save{n}_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000141_202611132351{n:02}_2_1.ess"
    ))
}

fn player(n: u32) -> Fixture {
    Fixture {
        number: n,
        player_form: true,
        filetime: BASE_FT + n as u64 * 600_000_000,
        ..Fixture::default()
    }
}

fn put(f: &Fake, n: u32, fx: &Fixture) -> (PathBuf, Vec<u8>) {
    let p = save_path(f, n);
    let data = fixture_save(fx);
    write(&p, &data);
    write(&p.with_extension("skse"), format!("co-save of {n}"));
    (p, data)
}

/// The file `applyLevelUp` must write for `data` and `target`.
fn expected(data: &[u8], target: u32) -> Vec<u8> {
    let ess = Ess::parse(data.to_vec()).unwrap();
    let up = level::plan(&level::locate_player_xp(&ess).unwrap(), target).unwrap();
    level::write(&ess, &up).unwrap()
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

fn titles(core: &Core) -> Vec<String> {
    core.list_timeline(&TimelineQuery {
        limit: 200,
        before: None,
    })
    .unwrap()
    .into_iter()
    .map(|e| e.title)
    .collect()
}

/// No journal, no temp files.
fn assert_tidy(f: &Fake) {
    assert!(!f.inst.join(r"dxmod\saves-backup\journal.json").exists(), "journal left");
    let tmp: Vec<String> = names(&f.profile.join("saves"))
        .into_iter()
        .filter(|n| n.contains("dxmod-"))
        .collect();
    assert!(tmp.is_empty(), "temp files left: {tmp:?}");
}

/// The files of saves numbered 42 and up (the tests' sources are 30–41): `.ess`, `.skse` and
/// the level-up record `.dxmod.json`.
fn new_saves(f: &Fake) -> Vec<String> {
    names(&f.profile.join("saves"))
        .into_iter()
        .filter(|n| {
            n.strip_prefix("Save")
                .map(|r| r.chars().take_while(char::is_ascii_digit).collect::<String>())
                .and_then(|d| d.parse::<u32>().ok())
                .is_some_and(|k| k >= 42)
        })
        .collect()
}

/// The level-up record next to `save`.
fn record(save: &Path) -> Value {
    serde_json::from_slice(&fs::read(save.with_extension("dxmod.json")).expect("level-up record")).unwrap()
}

fn sha(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// The record says what DXMod made: the source, the target, the XP added, the file's SHA-256.
fn assert_record(save: &Path, source: &Path, target: u32, xp: u64) {
    let r = record(save);
    assert_eq!(r["kind"], "levelup", "{r}");
    assert_eq!(r["source"], source.file_name().unwrap().to_string_lossy().as_ref(), "{r}");
    assert_eq!(r["targetLevel"], target, "{r}");
    assert_eq!(r["xpAdded"], xp, "{r}");
    assert_eq!(r["sha256"], sha(&fs::read(save).unwrap()).as_str(), "{r}");
    assert!(
        chrono::DateTime::parse_from_rfc3339(r["createdAt"].as_str().unwrap()).is_ok(),
        "{r}"
    );
    assert_eq!(r.as_object().unwrap().len(), 6, "{r}");
}

#[test]
fn level_up_writes_a_new_save_and_never_touches_the_original() {
    // Writes saves, which DXMod refuses while a game runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("levelup");
    let (s41, orig) = put(&f, 41, &player(41));
    let (s40, _) = put(&f, 40, &player(40));
    let file = s41.to_string_lossy().into_owned();
    let (core, log) = open(&f);

    let plan = core.plan_level_up(&file, 5).unwrap();
    assert_eq!(plan.blocked, None, "{plan:?}");
    assert_eq!(
        (plan.current_level, plan.current_xp, plan.threshold, plan.target_level),
        (2, 103.0, 125.0, 5)
    );
    assert_eq!((plan.xp_to_add, plan.new_xp, plan.level_ups), (450, 553.0, 3));
    // Exactly the game's own name: the next number, the source's fields, nothing of DXMod's
    // (16.11: «…_2_1_DXModLv5» made the game read the character ID 00000000).
    let want_name = format!(
        "Save42_{}.ess",
        s41.file_stem().unwrap().to_string_lossy().trim_start_matches("Save41_")
    );
    assert_eq!(
        want_name,
        "Save42_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000141_20261113235141_2_1.ess"
    );
    assert_eq!(plan.new_file, want_name);
    assert!(
        !plan.warnings.iter().any(|w| w.contains("не в формате игры")),
        "{:?}",
        plan.warnings
    );
    assert!(plan.warnings.iter().any(|w| w.contains("по одному")), "{:?}", plan.warnings);
    assert!(plan.warnings.iter().any(|w| w.contains("новую ячейку")));
    let v = serde_json::to_value(&plan).unwrap();
    for k in ["currentLevel", "currentXp", "threshold", "targetLevel", "xpToAdd", "newXp", "levelUps", "newFile", "warnings", "blocked"] {
        assert!(v.get(k).is_some(), "{k}");
    }
    // Out of range: blocked, and no file name for a save that will not be made (the live plan
    // for target 82 used to show «…_DXModLv82.ess»).
    for t in [1, 2, 82] {
        let p = core.plan_level_up(&file, t).unwrap();
        assert!(p.blocked.is_some(), "{t}: {p:?}");
        assert_eq!(p.level_ups, 0);
        assert_eq!(p.new_file, "", "{t}: {p:?}");
        assert!(p.warnings.is_empty(), "{t}: {p:?}");
        assert_eq!((p.current_level, p.target_level), (2, t));
        assert!(core.apply_level_up(&file, t).is_err());
    }
    assert_eq!(
        core.plan_level_up(&file, 82).unwrap().blocked.as_deref(),
        Some("Самый высокий уровень, который поднимает DXMod, — 81 (все навыки на 100).")
    );
    assert!(new_saves(&f).is_empty());

    let info = core.apply_level_up(&file, 5).unwrap();
    let new = s41.with_file_name(&want_name);
    assert_eq!(info.file, new.to_string_lossy());
    assert_eq!((info.level, info.number), (Some(2), Some(41)));
    assert_eq!(fs::read(&s41).unwrap(), orig, "the original is never changed");
    assert_eq!(fs::read(s41.with_extension("skse")).unwrap(), b"co-save of 41");
    let got = fs::read(&new).unwrap();
    assert_eq!(got, expected(&orig, 5));
    let changed = (0..got.len()).filter(|&i| got[i] != orig[i]).count();
    assert!(changed > 0 && changed <= 8, "{changed}");
    assert_eq!(fs::read(new.with_extension("skse")).unwrap(), b"co-save of 41");
    assert_eq!(Ess::read(&new).unwrap().header.cur_xp, 553.0);
    // DXMod's marker is the record next to it.
    assert_record(&new, &s41, 5, 450);
    let mark = crate::api::SaveLevelUp {
        source: s41.file_name().unwrap().to_string_lossy().into_owned(),
        target_level: 5,
    };
    assert_eq!(info.level_up.as_ref(), Some(&mark));
    let v = serde_json::to_value(&info).unwrap();
    assert_eq!(v["levelUp"]["targetLevel"], 5);
    assert_eq!(v["levelUp"]["source"], mark.source.as_str());
    assert_tidy(&f);
    assert!(lock(&log).iter().any(|(n, _)| n == crate::saves::EV_SAVES));
    let stem = new.file_stem().unwrap().to_string_lossy().into_owned();
    assert!(titles(&core).contains(&format!("Сейв с повышением уровня: {stem}")), "{:?}", titles(&core));
    let list = core.list_save_infos().unwrap();
    assert!(list.iter().any(|s| s.file == info.file && s.level_up.as_ref() == Some(&mark)));
    let orig_info = list.iter().find(|s| s.file == file).unwrap();
    assert_eq!(orig_info.level_up, None);
    assert!(serde_json::to_value(orig_info).unwrap()["levelUp"].is_null());

    // The new save has a banked level-up: it is not levelled again.
    let again = core.plan_level_up(&info.file, 7).unwrap();
    assert!(again.blocked.as_deref().is_some_and(|b| b.contains("неиспользованное")), "{again:?}");
    // The next one takes the next free number.
    let p40 = core.plan_level_up(&s40.to_string_lossy(), 3).unwrap();
    assert!(p40.new_file.starts_with("Save43_"), "{}", p40.new_file);

    // Compressed saves and saves without the player's form are refused with a reason.
    let (z, _) = put(&f, 30, &Fixture { compression: Compression::Lz4, ..player(30) });
    let pz = core.plan_level_up(&z.to_string_lossy(), 4).unwrap();
    assert!(pz.blocked.as_deref().is_some_and(|b| b.contains("сжат")), "{pz:?}");
    assert_eq!((pz.current_level, pz.current_xp), (2, 103.0));
    assert!(core.apply_level_up(&z.to_string_lossy(), 4).is_err());
    let (bare, _) = put(&f, 31, &Fixture { number: 31, ..Fixture::default() });
    let pb = core.plan_level_up(&bare.to_string_lossy(), 4).unwrap();
    assert!(pb.blocked.as_deref().is_some_and(|b| b.contains("не тронут")), "{pb:?}");
    assert_eq!(new_saves(&f).len(), 3, "one .ess, its .skse and the record");
    // Only the active profile's saves.
    assert!(core.plan_level_up(r"C:\Windows\win.ess", 3).is_err());
    drop(core);
    cleanup(&f);
}

#[test]
fn level_81_and_above_is_refused_plainly() {
    let f = fake_instance("levelup-max");
    let (s81, orig) = put(
        &f,
        41,
        &Fixture {
            level: 81,
            xp: 900.0,
            ..player(41)
        },
    );
    let file = s81.to_string_lossy().into_owned();
    let (core, _log) = open(&f);
    let want = "Персонаж уже на уровне 81. DXMod поднимает уровень только до 81 — это все навыки \
                на 100.";
    // The UI asks for the level above the current one (82).
    for t in [82, 81, 5] {
        let plan = core.plan_level_up(&file, t).unwrap();
        assert_eq!(plan.blocked.as_deref(), Some(want), "{t}: {plan:?}");
        assert_eq!(
            (plan.current_level, plan.current_xp, plan.threshold, plan.target_level),
            (81, 900.0, 2100.0, t),
            "current level filled, the asked target echoed"
        );
        assert_eq!((plan.xp_to_add, plan.level_ups, plan.new_xp), (0, 0, 900.0));
        assert_eq!(plan.new_file, "", "no file name for a save that cannot be made");
        assert!(plan.warnings.is_empty());
        let e = core.apply_level_up(&file, t).unwrap_err();
        assert_eq!(e.0, want);
    }
    assert!(new_saves(&f).is_empty());
    assert_eq!(fs::read(&s81).unwrap(), orig);
    drop(core);
    cleanup(&f);
}

#[test]
fn level_up_survives_a_power_cut_at_every_step() {
    // Writes saves, which DXMod refuses while a game runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("levelup-power");
    let (s41, orig) = put(&f, 41, &player(41));
    let file = s41.to_string_lossy().into_owned();
    let want = expected(&orig, 4);
    let xp4 = {
        let ess = Ess::parse(orig.clone()).unwrap();
        level::plan(&level::locate_player_xp(&ess).unwrap(), 4).unwrap().xp_to_add
    };
    for (step, done) in [
        ("levelup:prepared", false),
        ("levelup:tmp", false),
        ("levelup:commit", true),
        ("levelup:skse", true),
        // The save is in place, its record not yet: the repair puts the record.
        ("levelup:ess", true),
        ("levelup:renamed", true),
    ] {
        for n in new_saves(&f) {
            fs::remove_file(f.profile.join("saves").join(n)).unwrap();
        }
        let (core, _log) = open(&f);
        test_hooks::cut_at(Some(step));
        let e = core.apply_level_up(&file, 4).unwrap_err();
        test_hooks::cut_at(None);
        assert!(test_hooks::is_power_cut(&e), "{step}: {e}");
        drop(core);
        let (core, _log) = open(&f);
        for _ in 0..2 {
            core.list_save_infos().unwrap();
            assert_tidy(&f);
            assert_eq!(fs::read(&s41).unwrap(), orig, "{step}: the original");
            let made = new_saves(&f);
            if done {
                assert_eq!(made.len(), 3, "{step}: {made:?}");
                let ess = made.iter().find(|n| n.ends_with(".ess")).unwrap();
                assert!(!ess.contains("DXModLv"), "{step}: {ess}");
                let p = f.profile.join("saves").join(ess);
                assert_eq!(fs::read(&p).unwrap(), want, "{step}");
                assert_eq!(fs::read(p.with_extension("skse")).unwrap(), b"co-save of 41");
                assert_record(&p, &s41, 4, xp4);
                let info = core.list_save_infos().unwrap().into_iter().find(|s| s.file == p.to_string_lossy()).unwrap();
                assert_eq!(info.level_up.map(|l| l.target_level), Some(4), "{step}");
            } else {
                assert!(made.is_empty(), "{step}: {made:?}");
            }
        }
        if done {
            assert!(
                titles(&core)
                    .iter()
                    .any(|t| t.starts_with("Сейв с повышением уровня") && t.ends_with("(доведено после сбоя)")),
                "{step}: {:?}",
                titles(&core)
            );
        }
        drop(core);
    }
    cleanup(&f);
}

#[test]
fn level_up_waits_for_an_unfinished_journal_and_never_replaces() {
    // Writes saves, which DXMod refuses while a game runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("levelup-journal");
    let (s41, orig) = put(&f, 41, &player(41));
    let file = s41.to_string_lossy().into_owned();
    let (core, _log) = open(&f);
    // A level-up cut at «commit»; the temp .ess is held by another program.
    test_hooks::cut_at(Some("levelup:commit"));
    assert!(core.apply_level_up(&file, 3).is_err());
    test_hooks::cut_at(None);
    let tmp = names(&f.profile.join("saves"))
        .into_iter()
        .find(|n| n.ends_with(".ess.dxmod-levelup.tmp"))
        .unwrap();
    let tmp = f.profile.join("saves").join(tmp);
    let held = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).share_mode(0).open(&tmp).unwrap()
    };
    let plan = core.plan_level_up(&file, 3).unwrap();
    assert!(
        plan.blocked.as_deref().is_some_and(|b| b.contains("не доведена до конца")),
        "{plan:?}"
    );
    assert_eq!(plan.new_file, "", "blocked for any reason: no file name");
    let e = core.apply_level_up(&file, 3).unwrap_err();
    assert!(e.0.contains("не доведена до конца") && e.0.contains("journal.json"), "{e}");
    drop(held);
    core.list_save_infos().unwrap();
    assert_tidy(&f);
    assert_eq!(new_saves(&f).len(), 3, "{:?}", new_saves(&f));

    // A foreign file appears at the new name between the check and the rename: never replaced.
    let target_name = core.plan_level_up(&file, 4).unwrap().new_file;
    let target = s41.with_file_name(&target_name);
    test_hooks::set_before_rename(Some(Box::new(|d: &Path| {
        if d.extension().is_some_and(|x| x == "ess") && !d.exists() {
            fs::write(d, "raced in").unwrap();
        }
    })));
    let e = core.apply_level_up(&file, 4).unwrap_err();
    test_hooks::set_before_rename(None);
    assert!(e.0.contains("не создан"), "{e}");
    assert_eq!(fs::read(&target).unwrap(), b"raced in");
    assert_eq!(fs::read(&s41).unwrap(), orig);
    core.list_save_infos().unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"raced in", "the repair does not replace it either");
    assert_tidy(&f);
    drop(core);
    cleanup(&f);
}

fn info_of(core: &Arc<Core>, p: &Path) -> crate::api::SaveInfo {
    core.list_save_infos()
        .unwrap()
        .into_iter()
        .find(|s| s.file == p.to_string_lossy())
        .unwrap_or_else(|| panic!("{} not listed", p.display()))
}

fn mark(source: &str, target: u32) -> Option<crate::api::SaveLevelUp> {
    Some(crate::api::SaveLevelUp {
        source: source.into(),
        target_level: target,
    })
}

#[test]
fn old_names_renamed_copies_and_records_without_a_save() {
    // Writes records, which DXMod does not do while a game runs: no fake game meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("levelup-marks");
    let saves = f.profile.join("saves");
    let (s41, orig) = put(&f, 41, &player(41));
    let (s40, _) = put(&f, 40, &player(40));
    let tail = s41.file_stem().unwrap().to_string_lossy().trim_start_matches("Save41_").to_string();
    let s41_name = s41.file_name().unwrap().to_string_lossy().into_owned();
    let bytes5 = expected(&orig, 5);
    // 1. A save the old DXMod made (16.11): still recognized by its name, its source found by
    //    the header number (the source's) and the same fields.
    let legacy = saves.join(format!("Save42_{tail}_DXModLv5.ess"));
    write(&legacy, &bytes5);
    write(&legacy.with_extension("skse"), "co-save of 41");
    // …and one whose source is gone: «Save<header number>».
    let gone = saves.join("Save50_zz_DXModLv7.ess");
    write(&gone, fixture_save(&player(49)));
    let (core, _log) = open(&f);
    assert_eq!(info_of(&core, &legacy).level_up, mark(&s41_name, 5));
    assert_eq!(info_of(&core, &gone).level_up, mark("Save49", 7));
    assert_eq!(info_of(&core, &s41).level_up, None);
    assert_eq!(info_of(&core, &s40).level_up, None);
    fs::remove_file(&gone).unwrap();
    drop(core);

    // 2. The owner renamed the old copy to the game's format (17.11: Save43_…_2_1, no tag):
    //    no record and no tag. The «Машина времени» note of its level-up is matched by SHA-256
    //    (the level-up computed again from Save41) and gives it its record, once.
    let renamed = saves.join(format!("Save43_{tail}.ess"));
    fs::rename(&legacy, &renamed).unwrap();
    fs::rename(legacy.with_extension("skse"), renamed.with_extension("skse")).unwrap();
    // Temp files a power cut left: only DXMod's own record temp files of another process go.
    let leftover = saves.join(".Save43_x.dxmod.json.dxmod-tmp.999999.0");
    let not_ours = saves.join(".Save43_x.ess.dxmod-tmp.999999.0");
    let in_flight = saves.join(format!(".Save43_y.dxmod.json.dxmod-tmp.{}.0", std::process::id()));
    for p in [&leftover, &not_ours, &in_flight] {
        fs::write(p, "x").unwrap();
    }
    // A same-size save that is not it (Save40 has the same size): never matched.
    assert_eq!(fs::metadata(&s40).unwrap().len(), fs::metadata(&renamed).unwrap().len());
    let (core, _log) = open(&f);
    let inst = core.with_session(|s| Ok(s.instance.clone())).unwrap();
    let note = core
        .timeline_note_event(
            &inst,
            "Default",
            &format!("Сейв с повышением уровня: Save42_{tail}_DXModLv5"),
            Some(format!(
                "из Save41_{tail}: уровень 2 → 5 (+450 опыта, было 103 из 125); игра предложит 3 \
                 повышения в меню навыков"
            )),
        )
        .unwrap();
    let t0 = Instant::now();
    let rec = renamed.with_extension("dxmod.json");
    while !rec.exists() {
        core.list_save_infos().unwrap();
        assert!(t0.elapsed() < Duration::from_secs(30), "no record for the renamed copy");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_record(&renamed, &s41, 5, 450);
    assert_eq!(record(&renamed)["createdAt"], note.at.as_str(), "the note's time");
    assert!(!leftover.exists(), "the scan removed the leftover record temp file");
    assert!(not_ours.exists() && in_flight.exists());
    fs::remove_file(&not_ours).unwrap();
    fs::remove_file(&in_flight).unwrap();
    assert_eq!(info_of(&core, &renamed).level_up, mark(&s41_name, 5));
    assert!(!s40.with_extension("dxmod.json").exists());
    assert!(!s41.with_extension("dxmod.json").exists());
    let first = fs::read(&rec).unwrap();
    drop(core);
    // Idempotent: another start writes nothing.
    let (core, _log) = open(&f);
    core.list_save_infos().unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    core.list_save_infos().unwrap();
    assert_eq!(fs::read(&rec).unwrap(), first);
    let records: Vec<String> = names(&saves).into_iter().filter(|n| n.ends_with(".dxmod.json")).collect();
    assert_eq!(records.len(), 1, "{records:?}");

    // 3. A record whose save is gone is removed; a .dxmod.json of another kind is not DXMod's
    //    level-up record and stays.
    let orphan = saves.join("Save60_x.dxmod.json");
    fs::write(&orphan, &first).unwrap();
    let foreign = saves.join("Save61_y.dxmod.json");
    fs::write(&foreign, r#"{"kind":"something-else"}"#).unwrap();
    core.list_save_infos().unwrap();
    assert!(!orphan.exists(), "a record without its save goes");
    assert!(foreign.exists());

    // 4. «Убрать сейв»: the record goes with it to dxmod\replaced\saves.
    core.trash_save(&renamed.to_string_lossy()).unwrap();
    assert!(!renamed.exists() && !rec.exists());
    let replaced = f.inst.join(r"dxmod\replaced\saves").join(renamed.file_name().unwrap());
    assert_eq!(fs::read(&replaced).unwrap(), bytes5);
    assert_eq!(fs::read(replaced.with_extension("dxmod.json")).unwrap(), first);
    assert_tidy(&f);
    drop(core);
    cleanup(&f);
}

#[test]
fn a_source_outside_the_games_format_is_warned_about() {
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("levelup-odd-name");
    let p = f.profile.join("saves").join("Мой сейв.ess");
    let data = fixture_save(&player(41));
    write(&p, &data);
    let (core, _log) = open(&f);
    let plan = core.plan_level_up(&p.to_string_lossy(), 3).unwrap();
    assert_eq!(plan.blocked, None, "{plan:?}");
    assert_eq!(plan.new_file, "Save42.ess");
    assert!(
        plan.warnings.iter().any(|w| w
            == "Имя исходного сейва не в формате игры — в меню загрузки новый сейв может оказаться \
                отдельно от персонажа."),
        "{:?}",
        plan.warnings
    );
    // Still allowed.
    let info = core.apply_level_up(&p.to_string_lossy(), 3).unwrap();
    assert!(info.file.ends_with("Save42.ess"), "{}", info.file);
    assert_eq!(info.level_up, mark("Мой сейв.ess", 3));
    assert_tidy(&f);
    drop(core);
    cleanup(&f);
}

/// The owner's saves, READ ONLY (`--ignored`, `DXMOD_OWNER_SAVES` = the profile's saves folder):
/// the level-up of Save41 to level 5 computed again gives the SHA-256 of the renamed Save43, so
/// the migration gives Save43 its record. Nothing is written anywhere.
#[test]
#[ignore]
fn owner_save43_matches_the_level_up_of_save41() {
    let Ok(dir) = std::env::var("DXMOD_OWNER_SAVES") else {
        eprintln!("SKIPPED: set DXMOD_OWNER_SAVES");
        return;
    };
    let find = |prefix: &str| {
        fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                let n = p.file_name().unwrap().to_string_lossy().to_string();
                n.starts_with(prefix) && n.ends_with(".ess")
            })
            .unwrap_or_else(|| panic!("{prefix} not found"))
    };
    let s41 = find("Save41_");
    let s43 = find("Save43_");
    let orig = fs::read(&s41).unwrap();
    let ess = Ess::parse(orig.clone()).unwrap();
    let up = level::plan(&level::locate_player_xp(&ess).unwrap(), 5).unwrap();
    let got = expected(&orig, 5);
    let s43_data = fs::read(&s43).unwrap();
    println!(
        "Save41 → 5: +{} XP, {} bytes, sha256 {}; Save43 {} bytes, sha256 {}; record {}",
        up.xp_to_add,
        got.len(),
        sha(&got),
        s43_data.len(),
        sha(&s43_data),
        s43.with_extension("dxmod.json").exists()
    );
    assert_eq!(up.xp_to_add, 450);
    assert_eq!(sha(&got), sha(&s43_data), "the migration matches Save43");
}

/// Real saves (`--ignored`): COPIES of the owner's saves (`DXMOD_LEVELUP_SAVES`, a folder of
/// copies; never the build itself) are put into the fake instance; for Save41, Save35, Save29,
/// Save11 and Save1: plan → apply → the original copy unchanged, the new file differs only in
/// the two XP fields, its `.skse` is a byte copy, it parses with the new XP. Save28 (a banked
/// level-up) is refused.
#[test]
#[ignore]
fn level_up_real_save_copies() {
    let Ok(src) = std::env::var("DXMOD_LEVELUP_SAVES") else {
        assert!(
            std::env::var("DXMOD_REAL_DATA").ok().as_deref() != Some("1"),
            "DXMOD_REAL_DATA=1, but DXMOD_LEVELUP_SAVES (a folder of save copies) is not set"
        );
        eprintln!("SKIPPED: set DXMOD_LEVELUP_SAVES to a folder of save copies");
        return;
    };
    let f = fake_instance("levelup-real");
    let saves = f.profile.join("saves");
    let mut picked = Vec::new();
    for n in ["Save41_", "Save35_", "Save29_", "Save28_", "Save11_", "Save1_"] {
        let Some(p) = fs::read_dir(&src)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                let name = p.file_name().unwrap().to_string_lossy().to_string();
                name.starts_with(n) && name.ends_with(".ess")
            })
        else {
            assert!(std::env::var("DXMOD_REAL_DATA").ok().as_deref() != Some("1"), "{n} missing");
            continue;
        };
        let to = saves.join(p.file_name().unwrap());
        fs::create_dir_all(&saves).unwrap();
        fs::copy(&p, &to).unwrap();
        fs::copy(p.with_extension("skse"), to.with_extension("skse")).unwrap();
        picked.push(to);
    }
    let (core, _log) = open(&f);
    for p in &picked {
        let file = p.to_string_lossy().into_owned();
        let orig = fs::read(p).unwrap();
        let h = Ess::parse(orig.clone()).unwrap().header;
        let target = h.level + 3;
        let plan = core.plan_level_up(&file, target).unwrap();
        let short = p.file_name().unwrap().to_string_lossy().split('_').next().unwrap().to_string();
        if short == "Save28" {
            assert!(plan.blocked.as_deref().is_some_and(|b| b.contains("неиспользованное")), "{plan:?}");
            println!("{short}: refused — {}", plan.blocked.unwrap());
            continue;
        }
        assert_eq!(plan.blocked, None, "{short}: {plan:?}");
        let t = Instant::now();
        let info = core.apply_level_up(&file, target).unwrap();
        let ms = t.elapsed().as_millis();
        let new = PathBuf::from(&info.file);
        assert_eq!(fs::read(p).unwrap(), orig, "{short}: the original copy is unchanged");
        let got = fs::read(&new).unwrap();
        assert_eq!(got.len(), orig.len());
        let diff: Vec<usize> = (0..got.len()).filter(|&i| got[i] != orig[i]).collect();
        let ess = Ess::parse(got.clone()).unwrap();
        let px = level::locate_player_xp(&ess).unwrap();
        for i in &diff {
            assert!(
                (px.header_offset..px.header_offset + 4).contains(i)
                    || (px.skills_offset..px.skills_offset + 4).contains(i),
                "{short}: byte {i}"
            );
        }
        assert_eq!((ess.header.cur_xp, px.xp, plan.new_xp), (px.xp, plan.new_xp as f32, px.xp as f64));
        assert_eq!(fs::read(new.with_extension("skse")).unwrap(), fs::read(p.with_extension("skse")).unwrap());
        println!(
            "{short}: level {} xp {} → target {target}: +{} = {}; new file {} ({} bytes differ, in the 2 XP fields; {ms} ms)",
            plan.current_level,
            plan.current_xp,
            plan.xp_to_add,
            plan.new_xp,
            plan.new_file,
            diff.len()
        );
    }
    drop(core);
    cleanup(&f);
}
