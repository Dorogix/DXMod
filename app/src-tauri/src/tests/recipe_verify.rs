//! «Рецепты», stage D4 «Сверка с автором». The round trip of D2: an author's build exported by stage
//! B, installed into a player's build, then laid against the author's prints — every line's state
//! (the same files, the base's, the game's, generated, DXMod's own, a failed and a later archive,
//! a renamed «(рецепт)» folder), the generators; then the folders changed (a size, a file gone, an
//! extra file, MCM settings, other FOMOD choices, a bundled file, DXMod's own temp files, a mod
//! added by hand later): the counts, examples and notes. The build byte for byte as before each
//! check. The refusals (never installed, undone, before the profile, the profile gone, paths), a
//! recipe changed since. A read-only probe of the live build.

use super::*;

use std::time::SystemTime;

use super::recipe_install::{opts, set_mtime, settle_timeline};
use super::recipe_run::{AE_CONTENT, RECIPE, esp, make_recipe, player, set_game_version};
use crate::api::{
    RecipeInstallRunState as RunState, RecipeVerify, RecipeVerifyCount, RecipeVerifyFiles,
    RecipeVerifyRow, RecipeVerifyState as State,
};
use crate::recipes::fomod_choices::{self, FomodStepChoice};
use crate::recipes::verify::*;
use crate::regen::model::RegenTool;

const DSD: &str = "DXMod - Русские названия (DSD)";

/// A row as it must be.
fn row(name: &str, folder: Option<&str>, state: State, notes: &[&str]) -> RecipeVerifyRow {
    RecipeVerifyRow {
        name: name.into(),
        folder: folder.map(str::to_string),
        state,
        missing: 0,
        sized: 0,
        extra: 0,
        examples: Vec::new(),
        fomod: false,
        notes: notes.iter().map(|n| n.to_string()).collect(),
    }
}

fn with(mut r: RecipeVerifyRow, f: impl FnOnce(&mut RecipeVerifyRow)) -> RecipeVerifyRow {
    f(&mut r);
    r
}

fn fomod(r: RecipeVerifyRow) -> RecipeVerifyRow {
    with(r, |r| r.fomod = true)
}

/// The rows right after the install: everything installed is as the author had it.
fn rows_after_install() -> Vec<RecipeVerifyRow> {
    let same = |n: &str| row(n, Some(n), State::Same, &[]);
    vec![
        row("Base Present", Some("Base Present"), State::NoPrint, &[NOTE_BASE]),
        row("Base Missing", None, State::Absent, &[NOTE_BASE_ABSENT]),
        same("Plain Zip"),
        same("By Meta"),
        fomod(same("Fomod Fit")),
        fomod(same("Fomod Misfit")),
        row("Broken Arc", None, State::Absent, &[NOTE_FAILED]),
        same("Have It"),
        row("Taken", Some("Taken (рецепт)"), State::Same, &[]),
        row("Download Later", None, State::Absent, &[]),
        row("Bundle New", Some("Bundle New"), State::Same, &[NOTE_BUNDLE]),
        row(AE_CONTENT, Some(AE_CONTENT), State::NoPrint, &[NOTE_GAME]),
        row("AE Zombies", None, State::Absent, &[NOTE_GAME_ABSENT]),
        row("BodySlide Output", None, State::NoPrint, &[NOTE_GENERATED]),
        row("Seasonal DynDOLOD_Output", None, State::NoPrint, &[NOTE_GENERATED]),
        row(DSD, None, State::NoPrint, &[NOTE_DXMOD]),
    ]
}

fn count(state: State, mods: usize) -> RecipeVerifyCount {
    RecipeVerifyCount { state, mods }
}

fn files(checked: usize, missing: usize, sized: usize, extra: usize) -> RecipeVerifyFiles {
    RecipeVerifyFiles { checked, missing, sized, extra }
}

/// Verifies and checks that the build stayed byte for byte as it was.
fn verify(core: &Core, p: &Fake, recipe: &Path) -> RecipeVerify {
    let before = tree(&p.inst);
    let v = core.verify_recipe_install(&recipe.display().to_string()).unwrap();
    assert_eq!(tree(&p.inst), before, "the build is only read");
    assert_eq!(v.path, recipe.display().to_string());
    assert_eq!(v.profile, RECIPE);
    v
}

fn verify_outcomes(log: &EventLog) -> Vec<String> {
    lock(log)
        .iter()
        .filter(|(n, _)| n == EV_TASKS)
        .filter_map(|(_, v)| v.as_array().cloned())
        .flatten()
        .filter(|t| t["id"] == TASK_VERIFY && !t["outcome"].is_null())
        .map(|t| t["outcome"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn an_install_laid_against_the_authors_prints() {
    let (recipe, arch) = make_recipe("verify");
    let p = player("verify", &arch);
    let (core, log) = open(&p);
    settle_timeline(&p);
    set_game_version(&core);
    core.plan_recipe_install(&opts(&recipe, "")).unwrap();
    let run = core.install_recipe(&opts(&recipe, "")).unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);

    // Right after the install.
    let v = verify(&core, &p, &recipe);
    assert_eq!(v.rows, rows_after_install());
    assert_eq!(v.counts, [count(State::Same, 7), count(State::NoPrint, 5), count(State::Absent, 4)]);
    assert_eq!(v.files, files(13, 0, 0, 0));
    assert!(!v.active);
    type Gen<'a> = (&'a str, &'a str, Vec<&'a str>, Option<RegenTool>, &'a str);
    let gens: Vec<Gen<'_>> = v
        .generators
        .iter()
        .map(|g| (g.tool.as_str(), g.label.as_str(), g.mods.iter().map(String::as_str).collect(), g.regen_tool, g.note.as_str()))
        .collect();
    assert_eq!(
        gens,
        [
            ("bodyslide", "BodySlide", vec!["BodySlide Output"], Some(RegenTool::Bodyslide), "Соберите заново: «Пересобрать» в «Автоперегенерации» — когда профиль активен."),
            ("dyndolod", "DynDOLOD", vec!["Seasonal DynDOLOD_Output"], Some(RegenTool::Dyndolod), "Долгая сборка: откройте DynDOLOD кнопкой «Открыть с настройками» в «Автоперегенерации», когда всё остальное встанет."),
        ]
    );
    assert_eq!(v.warnings, ["Ещё не в профиле: 4 мода — сверка их пропустила."]);
    assert_eq!(verify_outcomes(&log), ["done"]);

    // The folders changed after the install.
    let m = &p.mods;
    let dxmod = p.inst.join("dxmod");
    write(&m.join(r"Plain Zip\textures\plain.dds"), "plain, but longer");
    write(&m.join(r"Plain Zip\textures\plain.dds.dxmod-copy12-3"), "DXMod's temp copy");
    write(&m.join(r"Plain Zip\.dxmod-names-old\x.json"), "DXMod's work folder");
    write(&m.join(r"Plain Zip\meta.ini"), "[General]\r\nnotes=the user's own\r\n");
    fs::remove_file(m.join(r"By Meta\textures\bymeta.dds")).unwrap();
    write(&m.join(r"Taken (рецепт)\extra.txt"), "mine");
    write(&m.join(r"Have It\MCM\Settings\HaveIt.ini"), "[General]\r\nx=1\r\n");
    let choice = |o: &str| vec![FomodStepChoice { step: "Тело".into(), group: "Body".into(), options: vec![o.into()] }];
    fomod_choices::record(&dxmod, "Have It", "Have It-305-1-0.zip", choice("X")).unwrap();
    fomod_choices::record(&dxmod, "Fomod Fit", "Fomod Fit-302-1-0.zip", choice("CBBE")).unwrap();
    write(&m.join(r"Fomod Fit\meshes\body.nif"), "cbbe");
    write(&m.join(r"Fomod Misfit\textures\b.dds"), "b");
    write(&m.join(r"Bundle New\textures\bn.dds"), "bundle, edited");
    // «Download Later» put in by hand later, into the new profile.
    write(&m.join(r"Download Later\DL.esp"), esp());
    let list = p.inst.join("profiles").join(RECIPE).join("modlist.txt");
    let text = fs::read_to_string(&list).unwrap();
    fs::write(&list, text.replacen("+Bundle New\r\n", "+Bundle New\r\n+Download Later\r\n", 1)).unwrap();

    let v = verify(&core, &p, &recipe);
    let mut want = rows_after_install();
    let differs = |r: &mut RecipeVerifyRow, (mi, si, ex): (usize, usize, usize), examples: &[&str], notes: &[&str]| {
        r.state = State::Differs;
        (r.missing, r.sized, r.extra) = (mi, si, ex);
        r.examples = examples.iter().map(|e| e.to_string()).collect();
        r.notes.extend(notes.iter().map(|n| n.to_string()));
    };
    differs(&mut want[2], (0, 1, 0), &[r"размер: textures\plain.dds"], &[]);
    differs(&mut want[3], (1, 0, 0), &[r"нет: textures\bymeta.dds"], &[]);
    differs(&mut want[4], (0, 1, 0), &[r"размер: meshes\body.nif"], &[NOTE_FOMOD_OTHER]);
    differs(&mut want[5], (0, 0, 1), &[r"лишний: textures\b.dds"], &[NOTE_FOMOD_OTHER]);
    differs(&mut want[7], (0, 0, 1), &[r"лишний: MCM\Settings\HaveIt.ini"], &[NOTE_FOMOD_UNKNOWN, NOTE_BY_GAME]);
    want[7].fomod = true;
    differs(&mut want[8], (0, 0, 1), &[r"лишний: extra.txt"], &[]);
    want[9] = row("Download Later", Some("Download Later"), State::Same, &[]);
    differs(&mut want[10], (0, 1, 0), &[r"размер: textures\bn.dds"], &[]);
    assert_eq!(v.rows, want);
    assert_eq!(v.counts, [count(State::Same, 1), count(State::Differs, 7), count(State::NoPrint, 5), count(State::Absent, 3)]);
    assert_eq!(v.files, files(14, 1, 3, 3));
    assert_eq!(
        v.warnings,
        [
            "Отличаются: 7 модов — у «Plain Zip» 1 файл другого размера.",
            "Ещё не в профиле: 3 мода — сверка их пропустила.",
        ]
    );
    // The player's own «Taken» (another file) is not the recipe's: the row looks at «Taken (рецепт)».
    assert!(fs::read(m.join(r"Taken\Taken.esp")).unwrap() != esp());

    // The new profile opened: the regen cards work.
    core.set_active_profile(RECIPE).unwrap();
    core.timeline_flush_now();
    assert!(core.wait_background(Duration::from_secs(60)));
    let v = verify(&core, &p, &recipe);
    assert!(v.active);
    assert_eq!(v.generators[0].note, "Соберите заново: «Пересобрать» в «Автоперегенерации».");

    // The recipe file touched since the install: verified by what it is now, with a warning.
    set_mtime(&recipe, SystemTime::now() - Duration::from_secs(3600));
    let v = verify(&core, &p, &recipe);
    assert_eq!(v.warnings.last().map(String::as_str), Some(WARN_CHANGED));
    assert_eq!(v.rows.iter().filter(|r| r.state == State::Differs).count(), 7);

    // Undone: nothing to verify.
    core.undo_recipe_install(&run.id).unwrap();
    assert_eq!(core.verify_recipe_install(&recipe.display().to_string()).unwrap_err().0, NOT_INSTALLED);
    assert_eq!(verify_outcomes(&log), ["done", "done", "done", "done"], "a refusal starts no task");
    drop(core);
    cleanup(&p);
    let _ = fs::remove_dir_all(recipe.parent().unwrap());
}

#[test]
fn a_verify_is_refused_when_there_is_nothing_to_lay_against() {
    let (recipe, arch) = make_recipe("verify-refuse");
    let p = player("verify-refuse", &arch);
    let (core, _log) = open(&p);
    settle_timeline(&p);
    set_game_version(&core);
    let given = recipe.display().to_string();
    let before = tree(&p.inst);
    assert_eq!(core.verify_recipe_install("  ").unwrap_err().0, crate::recipes::read::NO_PATH);
    assert_eq!(core.verify_recipe_install("рецепт.dxrecipe").unwrap_err().0, crate::recipes::install::NEED_FULL_PATH);
    assert_eq!(core.verify_recipe_install(&given).unwrap_err().0, NOT_INSTALLED, "never installed");
    assert_eq!(tree(&p.inst), before);

    // Stopped before the profile: refused until it is made.
    core.plan_recipe_install(&opts(&recipe, "")).unwrap();
    let weak = Arc::downgrade(&core);
    core.set_recipe_run_hook(Some(Arc::new(move |i| {
        if i == 0
            && let Some(c) = weak.upgrade()
        {
            c.stop_recipe_install();
        }
    })));
    let run = core.install_recipe(&opts(&recipe, "")).unwrap();
    core.set_recipe_run_hook(None);
    assert_eq!(run.state, RunState::Stopped);
    assert_eq!(core.verify_recipe_install(&given).unwrap_err().0, NO_PROFILE_YET);
    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done);
    let v = core.verify_recipe_install(&given).unwrap();
    assert_eq!(v.rows, rows_after_install(), "a resumed install verifies as a whole one");

    // The profile taken away by hand: refused.
    let profile = p.inst.join("profiles").join(RECIPE);
    let aside = p.base.join("aside-profile");
    fs::rename(&profile, &aside).unwrap();
    assert_eq!(
        core.verify_recipe_install(&given).unwrap_err().0,
        format!("Профиля «{RECIPE}» этой установки больше нет: сверять нечего.")
    );
    fs::rename(&aside, &profile).unwrap();
    // The recipe file gone: its own error.
    let moved = recipe.with_extension("moved");
    fs::rename(&recipe, &moved).unwrap();
    let e = core.verify_recipe_install(&given).unwrap_err().0;
    assert!(e.starts_with("Файл рецепта не найден"), "{e}");
    fs::rename(&moved, &recipe).unwrap();
    assert!(core.verify_recipe_install(&given).is_ok());
    drop(core);
    cleanup(&p);
    let _ = fs::remove_dir_all(recipe.parent().unwrap());
}

/// The addon recipe of the live build (stage C's) laid against the build's own folders of its
/// «have» lines, and every mod folder of the build laid against a print made of itself: the scale
/// of a full build's recipe. Reads only (the plan of D1 and the walks; no instance opened).
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_verify_walk() {
    use crate::api::{RecipeInstallAction as Act, RecipeInstallOptions};
    use crate::recipes::export::print_of;
    use crate::recipes::install::{BundleCache, Build, drive_of, plan};
    use rayon::prelude::*;
    const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
    const RECIPE_FILE: &str = r"D:\DORYX-ModManager\target-work\recipes-c\out\live-addon-c2.dxrecipe";
    let dir = Path::new(INSTANCE);
    let mods = dir.join("mods");
    let stamp = |p: &Path| fs::metadata(p).map(|m| (m.len(), m.last_write_time())).ok();
    let mods_stamp = stamp(&mods);
    let recipe_before = stamp(Path::new(RECIPE_FILE));

    // The addon recipe: «have» lines against their folders.
    let t = Instant::now();
    let file = crate::recipes::read::read(Path::new(RECIPE_FILE), &|_, _| {}).unwrap();
    let profiles: Vec<String> = fs::read_dir(dir.join("profiles")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let build = Build {
        mods_dir: mods.clone(),
        downloads_dir: dir.join("downloads"),
        profiles,
        runtime: None,
        premium: None,
        free_bytes: None,
        drive: drive_of(&mods),
        downloads_drive: drive_of(&dir.join("downloads")),
    };
    let o = RecipeInstallOptions { path: RECIPE_FILE.into(), profile_name: String::new(), ..Default::default() };
    let pl = plan(&file, 1, RECIPE_FILE, &build, &o, &BundleCache::default(), &|_, _| {});
    println!("read + plan: {} ms, {} lines", t.elapsed().as_millis(), pl.rows.len());
    let t = Instant::now();
    let have: Vec<(usize, String)> = pl
        .rows
        .iter()
        .enumerate()
        .filter(|(i, r)| r.action == Act::Have && file.json.mods[*i].print.is_some())
        .map(|(i, r)| (i, r.folder.clone()))
        .collect();
    let entries: Vec<(usize, String)> = have.iter().map(|(i, _)| (*i, file.json.mods[*i].print.clone().unwrap())).collect();
    let prints = read_prints(Path::new(RECIPE_FILE), &entries).unwrap();
    let lines: usize = prints.values().map(Vec::len).sum();
    let diffs: Vec<(String, Diff)> = have
        .par_iter()
        .map(|(i, folder)| (folder.clone(), folder_diff(&mods.join(folder), &prints[i]).unwrap()))
        .collect();
    let ms = t.elapsed().as_millis();
    let same = diffs.iter().filter(|(_, d)| d.same()).count();
    println!(
        "addon: {} «have» lines with prints ({lines} print lines): {same} same, {} differ; missing {}, sized {}, extra {}; {ms} ms",
        have.len(),
        diffs.len() - same,
        diffs.iter().map(|(_, d)| d.missing).sum::<usize>(),
        diffs.iter().map(|(_, d)| d.sized).sum::<usize>(),
        diffs.iter().map(|(_, d)| d.extra).sum::<usize>(),
    );
    for (f, d) in diffs.iter().filter(|(_, d)| !d.same()).take(15) {
        println!("  {f}: missing {} sized {} extra {} by game {} {:?}", d.missing, d.sized, d.extra, d.extra_by_game, d.examples);
    }

    // Every folder of the build against a print of itself (made first, as the exporter does).
    let folders: Vec<PathBuf> = fs::read_dir(&mods)
        .unwrap()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    let t = Instant::now();
    let own: Vec<(PathBuf, Vec<(String, u64)>)> = folders
        .par_iter()
        .filter_map(|d| print_of(d).ok().map(|p| (d.clone(), parse_print(p.as_bytes()))))
        .collect();
    let lines: usize = own.iter().map(|(_, p)| p.len()).sum();
    println!("full build: {} folders, {lines} print lines made in {} ms", own.len(), t.elapsed().as_millis());
    let t = Instant::now();
    let diffs: Vec<Diff> = own.par_iter().map(|(d, p)| folder_diff(d, p).unwrap()).collect();
    let ms = t.elapsed().as_millis();
    let same = diffs.iter().filter(|d| d.same()).count();
    println!("full build: walk + compare of {} folders ({} files checked): {same} same, {ms} ms", diffs.len(), diffs.iter().map(|d| d.checked).sum::<usize>());
    assert_eq!(stamp(&mods), mods_stamp, "the mods folder is unchanged");
    assert_eq!(stamp(Path::new(RECIPE_FILE)), recipe_before);
}
