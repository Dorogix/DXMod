//! Command-layer tests on a synthetic MO2 instance (under the target folder, path with
//! spaces and Cyrillic), plus one ignored read-only run against the live instance.
//!
//! Nothing here writes to `D:\TrueAE`. The launch test starts only `doryx-probe.exe`
//! (built by `build.rs` next to `doryx-launch.exe`), never the game.

use std::collections::BTreeMap;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::api::{FolderKind, FolderLink, GameState};
use crate::events::{EV_GAME_STATE, EV_MODS_CHANGED, EV_TASKS, EventLog, recorder};
use crate::launch::{enabled_root_dirs, root_deployer, root_deployer_in};
use crate::recovery::{TASK_RECOVERED, legacy_root_state_dir};
use crate::runtime::RuntimePaths;
use crate::state::{Core, CoreOptions, UserDirs, lock};

/// Smart sort wiring (`tests/sort.rs`).
mod sort;

/// Mod installation wiring (`tests/install.rs`).
mod install;

/// Requirements and automatic sections (`tests/insight.rs`).
mod insight;

/// Nexus account, nxm downloads, updates against the loopback mock (`tests/nexus.rs`).
mod nexus;

/// Starter pack: runtime, plan, run with the loopback mock (`tests/starter.rs`).
mod starter;

/// Preflight v1: checks, fixes, ignores, modes, the launch gate; real-build run
/// (`tests/preflight.rs`).
mod preflight;

/// Built-in tools: detection, arguments, output mod, runs through the VFS, installs
/// (`tests/tools.rs`).
mod tools;

/// «Машина времени»: events, bursts, external changes, migration, restores, game sessions
/// (`tests/timeline.rs`).
mod timeline;

/// «Охотник на виновника вылета»: crash reports and saves (`tests/hunt.rs`).
mod hunt;

/// «Доктор сейвов»: the saves list, diagnosis, ReSaver-exact cleaning, restore, trash, power
/// cuts (`tests/saves.rs`).
mod saves;

/// «Поднять уровень»: the new save, refusals, power cuts (`tests/levelup.rs`).
mod levelup;

/// Steam: opened before the game, never waited on, honest timeline titles (`tests/steam.rs`).
mod steam;

/// «Пульс Papyrus»: a fake game's log with rotation, a load, dumps and a save; a power cut;
/// imports; the logging chain and its changes (`tests/pulse.rs`).
mod pulse;

/// «Автоперегенерация»: records at runs, verdicts, the unattended Pandora rebuild, undo, power
/// cuts, per-profile outputs; real-build run (`tests/regen.rs`).
mod regen;

/// «Конфликты наглядно» / «Виртуальный Data»: lists, search, origins, compare, previews through
/// the `dxpreview` handler, reveal, changed files, profile switches; real-build runs
/// (`tests/vdata.rs`).
mod vdata;

/// «Склад без дублей»: scan, plan, apply, protection, checks, changes, split, refusals, power
/// cuts with the recovery at open; real-build run (`tests/dedup.rs`).
mod dedup;

/// «Примерочная»: plan, start, runs through the real VFS, keep, discard, Pandora, power cuts,
/// refusals; real-build read-only plan (`tests/tryon.rs`).
mod tryon;

/// «BSA/BA2»: the archive list, browse, search, previews, the integrity check, extraction into a
/// new disabled mod and outside the build, power cuts, refusals, the preflight's scripts inside
/// archives; real-build read-only runs (`tests/archives.rs`).
mod archives;

/// «INI»: the list, documents with the chain and issues, profile / mod / My Games edits and their
/// undo, `INI_CHANGED`, refusals; real-build read-only runs (`tests/ini.rs`).
mod ini;

/// «Карта клавиш»: sources, conflicts, rebinds through the INI writer and their undo, refusals,
/// the «невидимые» list; real-build read-only run (`tests/keymap.rs`).
mod keymap;

/// «Помощник установки»: hints (slots, same mod, learned names, versions, FOMOD option badges,
/// the background path), mod cards, settings; real-build read-only runs (`tests/helper.rs`).
mod helper;

/// «Докачать недостающее»: the read-only plan and the Nexus page's requirements against the
/// loopback Nexus look-alike (`tests/fetch.rs`).
mod fetch;

/// «Русификатор-радар», stage A: owners, translations, tool copies, BSA strings and menus,
/// regressions, the language gate, hiding, the MCM copies; real-build read-only run
/// (`tests/ru_radar.rs`).
mod ru_radar;

/// «Русификатор-радар», stage B: the Nexus search of translations against the loopback Nexus
/// look-alike, its cache, budget, stop and the merge into the rows (`tests/ru_search.rs`).
mod ru_search;

/// «Русификатор-радар», stage C: plan, install right after the original, the report's
/// translations, removal, refusals, copies, new plugins, strings, FOMOD; a real-build read-only
/// re-plan of the installed translation pairs (`tests/ru_install.rs`).
mod ru_install;

/// «Русификатор», stage D «Русские названия» through DSD: other mods' DSD files, the plan, the
/// build, the rescan, a rebuild, `stale`, «Убрать», the refusals (`tests/ru_names.rs`).
mod ru_names;

/// «Разбор вылета», «База известных вылетов»: `explainCrash`, its cache, settings, actions and
/// build facts (`tests/crash_explain.rs`).
mod crash_explain;

/// «Умные патчи», stage A «Советы LOOT»: the cache and refresh, hiding per profile, «Включить» /
/// «Выключить лишний» with a backup and a timeline event, the refusal while MO2 runs, the Root
/// mapping, the preflight's Info issue (`tests/loot_advice.rs`).
mod loot_advice;

/// «Умные патчи», stage B: `findPairPatches` against the loopback Nexus look-alike — the build's
/// ids, the cache, the build facts on a cache hit, the refusals (`tests/pair_patches.rs`).
mod pair_patches;

/// «Карта мира конфликтов»: the scan, the memory answer, a changed plugin, `refresh`, the map, the
/// cell panel, the pictures (paper map and relief) through `dxpreview` (`tests/worldmap.rs`).
mod worldmap;

/// «Удалить мод»: folders to `dxmod\replaced`, the lines and plugins out of the lists, plugins
/// another layer provides kept, several mods at once, a folder gone by hand, the refusals, the
/// undo through «Машина времени» (`tests/uninstall.rs`).
mod uninstall;

/// MO2 parity, part 1: rename, separators, the empty mod, notes, «Сведения», ignored updates,
/// copies, the export, the refusals (`tests/listedit.rs`).
mod listedit;

/// MO2 parity, part 2: Overwrite (listing, create a mod, back into mods, clear, refusals) and
/// hidden files (`.mohidden`: conflicts, «Данные», plugins, «Склад» follow) (`tests/overwrite.rs`).
mod overwrite;

/// «Рецепты» research: an ignored read-only probe of the live instance (`tests/recipes.rs`).
mod recipes;

/// «Рецепты» A «Сравнение»: profiles and snapshots of any profile side by side, the places and
/// sections of moved mods, plugins, INI keys, the refusals, read-only; real-build run
/// (`tests/compare.rs`).
mod compare;

/// «Рецепты» B «Экспорт рецепта»: classes, Nexus files, days, edited files, foreign copies, the
/// addon's include / exclude, the user's decisions, the `.dxrecipe` zip, cancel, refusals, the
/// recorded FOMOD choices; real-build run (`tests/recipe_export.rs`).
mod recipe_export;

/// «Рецепты» C «Проверка перед публикацией» against the loopback Nexus look-alike: every state, the
/// kept answers, the picks, refusals and early ends, what an export takes; a request estimate on the
/// real build (`tests/recipe_check.rs`).
mod recipe_check;

/// «Рецепты» D1 «План установки»: a recipe exported by stage B laid against another build — every
/// action, renamed folders, the build unchanged; refusals, sources, states, texts and limits of
/// hand-made recipes; links; real-build run (`tests/recipe_install.rs`).
mod recipe_install;

/// «Рецепты» D2 «Установка из скачанного»: a recipe of stage B installed into another build — archives
/// of Downloads (FOMOD choices replayed or DXMod's own), bundled mods, Overwrite, the new profile's
/// files, nothing else changed; the timeline event; undo; stop, a power cut and resume; refusals
/// (`tests/recipe_run.rs`).
mod recipe_run;

/// «Рецепты» D4 «Сверка с автором»: an install of D2 laid against the author's prints — every line's
/// state, the generators, changed folders (sizes, files gone or extra, MCM settings, FOMOD choices,
/// bundled files, DXMod's own files), the build unchanged; refusals; a probe of the live build
/// (`tests/recipe_verify.rs`).
mod recipe_verify;

/// «Коллекции Nexus» E1 against the loopback Nexus look-alike: the card by every link, the import
/// into a recipe D1 plans, the order by the rules, optional mods, cancel, refusals
/// (`tests/collections.rs`).
mod collections;

/// «Коллекции Nexus» E2: a collection's recipe installed by D2 — the profile's own INIs and saves,
/// the INI tweaks, the plugins outside the author's list, the collection's rules for its profile
/// only, a FOMOD option by its position, resume and undo (`tests/collection_install.rs`).
mod collection_install;

/// «Коллекции Nexus» E4: binary patches (applied, skipped, failed, a patched mod's own folder, a
/// cut in the middle), «как у автора» and the update policies (`tests/collection_e4.rs`).
mod collection_e4;

/// «Коллекции Nexus» E3 «Скачивание» (= «Рецепты» D3) against the loopback Nexus look-alike:
/// Premium and a free account, checks, refusals, the profile laid out, stop, a cut, the limit
/// (`tests/recipe_fetch.rs`).
mod recipe_fetch;

/// «Безопасное обновление» part 1 «Что изменится»: a safe update, plugins removed / ESL / masters /
/// records, scripts, your changes (old archive, file times, the mod card), FOMOD with and without
/// its session, conflicts, rebuilds, a DLL that does not fit, refusals; read-only
/// (`tests/update_plan.rs`).
mod update_plan;

/// «Безопасное обновление» part 3 «Обновление как было»: FOMOD steps with last time's options, renamed
/// plugins in place, the update batch with its pinned snapshot (`tests/update_again.rs`).
mod update_again;

/// MO2 parity, part 2: profiles — list, new (empty / copies, own INIs and saves), names, renames
/// with MO2's `selected_profile` and DXMod's records, removal, own saves / INIs on and off
/// (`tests/profiles.rs`).
mod profiles;

/// MO2 parity, part 2: own programs (`[customExecutables]` byte for byte, output mods, the primary
/// entry) and categories by hand (`tests/programs.rs`).
mod programs;

/// MO2 parity, part 3 stage 2: BAIN archives — analysis, the chosen packages installed, the
/// recorded choice, «Что изменится» and the try-on refusal (`tests/bain.rs`).
mod bain;

/// MO2 parity, part 3 stage 2: «необязательные» plugins — list, both ways, the lists, the timeline
/// and its restore, refusals (`tests/optional_plugins.rs`).
mod optional_plugins;

/// MO2 parity, part 3, stage 1: Nexus marks against the loopback mock and the colour of a mod
/// (`tests/marks.rs`).
mod marks;

/// MO2 parity, part 3, stage 4 «Новая сборка»: games found, the folder, the check, the creation
/// byte for byte as MO2 2.5, the rollback, the refusals (`tests/new_instance.rs`).
mod new_instance;

/// Stale `DXMod/NexusApiKey-apptest-…` copies of cut-short runs: the sweep and its guards
/// (`tests/apptest_keys.rs`).
pub(crate) mod apptest_keys;

/// Tests that start processes (fake MO2, VFS launch) must not overlap: usvfs refuses to
/// start while any `ModOrganizer.exe` runs, and there is one VFS per process.
static PROCESS_TESTS: Mutex<()> = Mutex::new(());

fn helpers_dir() -> PathBuf {
    PathBuf::from(env!("DXMOD_HELPERS_DIR"))
}

fn probe_exe() -> PathBuf {
    let p = helpers_dir().join("doryx-probe.exe");
    assert!(
        p.is_file(),
        "{} missing: build.rs did not build doryx-launch",
        p.display()
    );
    p
}

/// Scratch folder under the target dir (stays on the build volume), emptied first.
fn scratch(name: &str) -> PathBuf {
    let p = helpers_dir()
        .join("..")
        .join("..")
        .join("dxmod-tests")
        .join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    doryx_core::paths::absolute(&p)
}

fn write(p: &Path, data: impl AsRef<[u8]>) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, data).unwrap();
}

/// Minimal TES4 header-only plugin.
fn tes4(master: bool, light: bool, masters: &[&str]) -> Vec<u8> {
    let mut sub = Vec::new();
    sub.extend_from_slice(b"HEDR");
    sub.extend_from_slice(&12u16.to_le_bytes());
    sub.extend_from_slice(&1.71f32.to_le_bytes());
    sub.extend_from_slice(&0i32.to_le_bytes());
    sub.extend_from_slice(&0x800u32.to_le_bytes());
    for m in masters {
        let mut z = m.as_bytes().to_vec();
        z.push(0);
        sub.extend_from_slice(b"MAST");
        sub.extend_from_slice(&(z.len() as u16).to_le_bytes());
        sub.extend_from_slice(&z);
        sub.extend_from_slice(b"DATA");
        sub.extend_from_slice(&8u16.to_le_bytes());
        sub.extend_from_slice(&0u64.to_le_bytes());
    }
    let flags = u32::from(master) | (u32::from(light) << 9);
    let mut out = Vec::new();
    out.extend_from_slice(b"TES4");
    out.extend_from_slice(&(sub.len() as u32).to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&44u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&sub);
    out
}

/// QSettings escaping for values written into the fake `ModOrganizer.ini`.
fn qs(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn q(p: &Path) -> String {
    format!("\"{}\"", p.display())
}

struct Fake {
    base: PathBuf,
    inst: PathBuf,
    game: PathBuf,
    data: PathBuf,
    mods: PathBuf,
    profile: PathBuf,
    my_games: PathBuf,
    lad: PathBuf,
    out: PathBuf,
}

/// Mods, ascending priority: SKSE64 (Root with the loader = probe), separator
/// "Gameplay", Base Mod (BaseMod.esm), Off Mod (disabled), Patch Mod (Patch.esp, wins
/// textures\a.txt), Broken Mod (Broken.esp needs Missing.esm), Tools Mod (tool.exe).
fn fake_instance(name: &str) -> Fake {
    let base = scratch(name);
    let inst = base.join("inst Тест");
    let game = inst.join("Stock Game");
    let f = Fake {
        data: game.join("Data"),
        mods: inst.join("mods"),
        profile: inst.join("profiles").join("Default"),
        my_games: base
            .join("docs")
            .join("My Games")
            .join("Skyrim Special Edition"),
        lad: base.join("lad").join("Skyrim Special Edition"),
        out: base.join("out"),
        game,
        inst,
        base,
    };
    let probe = probe_exe();
    let out = f.out.clone();
    let play_args = [
        format!("--out {}", q(&out.join("play.txt"))),
        format!("--read {}", q(&f.data.join(r"textures\a.txt"))),
        format!("--read {}", q(&f.lad.join("plugins.txt"))),
        format!("--list {}", q(&f.my_games.join("__MO_Saves"))),
        "--env SteamAPPId".into(),
        format!(
            "--create {} boom",
            q(&f.my_games.join(r"SKSE\crash-2026-11-14-10-00-00.log"))
        ),
        "--exit 3".into(),
    ]
    .join(" ");
    let tool_args = format!(
        "--out {} --cwd --read {} --exit 0",
        q(&out.join("tool.txt")),
        q(&f.data.join(r"textures\a.txt"))
    );
    write(
        &f.inst.join("ModOrganizer.ini"),
        format!(
            "[General]\r\ngameName=Skyrim Special Edition\r\nselected_profile=@ByteArray(Default)\r\n\
             gamePath=@ByteArray({})\r\nversion=2.5.2\r\n\r\n[customExecutables]\r\nsize=3\r\n\
             1\\title=Play\r\n1\\binary=./Stock Game/skse64_loader.exe\r\n1\\arguments={}\r\n\
             2\\title=Tool\r\n2\\binary=./mods/Tools Mod/tool.exe\r\n2\\arguments={}\r\n\
             3\\title=Old xEdit\r\n3\\binary=E:/Nowhere/SSEEdit.exe\r\n\r\n\
             [Plugins]\r\nRootBuilder\\exclusions=\"Saves,Morrowind.ini,Data,Data Files\"\r\n",
            qs(&f.game.display().to_string()),
            qs(&play_args),
            qs(&tool_args)
        ),
    );
    write(&f.game.join("SkyrimSE.exe"), "vanilla exe");
    write(&f.data.join("Skyrim.esm"), tes4(true, false, &[]));
    let m = &f.mods;
    write(&m.join(r"SKSE64\Root\skse64_1_6_1170.dll"), "skse dll");
    fs::copy(&probe, m.join(r"SKSE64\Root\skse64_loader.exe")).unwrap();
    write(
        &m.join(r"SKSE64\meta.ini"),
        "[General]\r\nmodid=30379\r\nversion=2.2.6\r\nnewestVersion=2.2.8\r\ncategory=\"24,\"\r\n\
         author=ianpatt\r\nnotes=\"<html><head><style>p {}</style></head><body><p>Root &amp; loader</p></body></html>\"\r\n",
    );
    write(&m.join(r"Gameplay_separator\meta.ini"), "[General]\r\n");
    write(
        &m.join(r"Base Mod\BaseMod.esm"),
        tes4(true, false, &["Skyrim.esm"]),
    );
    write(&m.join(r"Base Mod\textures\a.txt"), "base a");
    write(&m.join(r"Base Mod\textures\only_base.txt"), "only base");
    write(
        &m.join(r"Off Mod\Off.esp"),
        tes4(false, false, &["Skyrim.esm"]),
    );
    write(&m.join(r"Off Mod\textures\a.txt"), "off a");
    write(
        &m.join(r"Patch Mod\Patch.esp"),
        tes4(false, false, &["Skyrim.esm", "BaseMod.esm"]),
    );
    write(&m.join(r"Patch Mod\textures\a.txt"), "patch a");
    write(
        &m.join(r"Broken Mod\Broken.esp"),
        tes4(false, false, &["Missing.esm"]),
    );
    fs::create_dir_all(m.join("Tools Mod")).unwrap();
    fs::copy(&probe, m.join(r"Tools Mod\tool.exe")).unwrap();
    fs::create_dir_all(f.inst.join("overwrite")).unwrap();
    let p = &f.profile;
    write(
        &p.join("modlist.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n+Tools Mod\r\n+Broken Mod\r\n\
         +Patch Mod\r\n-Off Mod\r\n+Base Mod\r\n-Gameplay_separator\r\n+SKSE64\r\n",
    );
    write(
        &p.join("plugins.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n*BaseMod.esm\r\n*Patch.esp\r\n*Broken.esp\r\n",
    );
    write(
        &p.join("loadorder.txt"),
        "# This file was automatically generated by Mod Organizer.\r\nSkyrim.esm\r\nBaseMod.esm\r\nPatch.esp\r\nBroken.esp\r\n",
    );
    write(
        &p.join("settings.ini"),
        "[General]\r\nLocalSaves=true\r\nLocalSettings=true\r\nAutomaticArchiveInvalidation=false\r\n",
    );
    write(&p.join("Skyrim.ini"), "[General]\r\nsLanguage=RUSSIAN\r\n");
    write(&p.join("SkyrimCustom.ini"), "[Display]\r\nfGamma=1.0\r\n");
    write(&p.join(r"saves\save1.ess"), "save");
    fs::create_dir_all(f.inst.join(r"profiles\Second")).unwrap();
    fs::create_dir_all(f.my_games.join("SKSE")).unwrap();
    fs::create_dir_all(&f.lad).unwrap();
    fs::create_dir_all(&f.out).unwrap();
    f
}

fn options(f: &Fake) -> CoreOptions {
    CoreOptions {
        paths: RuntimePaths {
            data_dir: f.base.join("dxmod-data"),
            usvfs_dir: PathBuf::from(env!("DXMOD_USVFS_SOURCE")),
            helper_exe: helpers_dir().join(doryx_vfs::HELPER_EXE),
        },
        user_dirs: Some(UserDirs {
            my_games: f.my_games.clone(),
            local_app_data: f.lad.clone(),
        }),
    }
}

fn new_core(f: &Fake) -> (Arc<Core>, EventLog) {
    let (sink, log) = recorder();
    let core = Core::new(options(f), sink);
    core.mark_ready();
    (core, log)
}

/// A new core that starts like the app: auto-open of the last instance plus recovery.
fn restart(f: &Fake) -> (Arc<Core>, EventLog) {
    let (sink, log) = recorder();
    let core = Core::new(options(f), sink);
    core.startup();
    core.wait_ready();
    (core, log)
}

fn open(f: &Fake) -> (Arc<Core>, EventLog) {
    let (core, log) = new_core(f);
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    (core, log)
}

fn id_of(core: &Core, name: &str) -> u32 {
    core.list_mods()
        .unwrap()
        .into_iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("mod {name} not listed"))
        .id
}

fn modlist(f: &Fake) -> String {
    fs::read_to_string(f.profile.join("modlist.txt")).unwrap()
}

/// Recursive listing (rel path → size, mtime, contents) to prove a folder is unchanged.
/// DXMod's own history (`dxmod\timeline`, written on open) is left out.
fn tree(root: &Path) -> BTreeMap<String, (u64, u64, Vec<u8>)> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            let m = fs::symlink_metadata(&p).unwrap();
            let rel = p.strip_prefix(root).unwrap().display().to_string();
            if rel.eq_ignore_ascii_case(r"dxmod\timeline") {
                continue;
            }
            if m.is_dir() {
                out.insert(rel, (0, 0, Vec::new()));
                stack.push(p);
            } else {
                out.insert(rel, (m.len(), m.last_write_time(), fs::read(&p).unwrap()));
            }
        }
    }
    out
}

fn cleanup(f: &Fake) {
    let _ = fs::remove_dir_all(&f.base);
}

/// `<instance>\dxmod` holds nothing but the timeline (which opening an instance records).
fn dxmod_only_timeline(inst: &Path) -> bool {
    fs::read_dir(inst.join("dxmod")).map_or(true, |rd| {
        rd.flatten()
            .all(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("timeline"))
    })
}

#[test]
fn open_list_and_conflicts() {
    let f = fake_instance("open");
    let (core, log) = open(&f);

    let inst = core.get_instance().unwrap().expect("instance open");
    assert_eq!(inst.active_profile, "Default");
    assert_eq!(inst.profiles, ["Default", "Second"]);
    assert_eq!(inst.variant, "steam");
    assert!(!inst.mo2_running && !inst.portable);
    assert_eq!(
        inst.game_version, None,
        "the fake SkyrimSE.exe has no version resource"
    );

    let mods = core.list_mods().unwrap();
    let names: Vec<&str> = mods.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "SKSE64",
            "Gameplay_separator",
            "Base Mod",
            "Off Mod",
            "Patch Mod",
            "Broken Mod",
            "Tools Mod"
        ]
    );
    assert!(mods.iter().enumerate().all(|(i, m)| m.priority == i as u32));
    let by = |n: &str| mods.iter().find(|m| m.name == n).unwrap();
    let sep = by("Gameplay_separator");
    assert!(sep.is_separator && sep.display_name == "Gameplay" && sep.section_id.is_none());
    assert_eq!(by("SKSE64").section_id, None);
    assert_eq!(by("Base Mod").section_id, Some(sep.id));
    let skse = by("SKSE64");
    assert!(skse.has_root && skse.has_plugins == 0);
    assert_eq!(skse.category.as_deref(), Some("Исправления"));
    assert_eq!(skse.version.as_deref(), Some("2.2.6"));
    assert_eq!(skse.newest_version.as_deref(), Some("2.2.8"));
    assert_eq!(skse.nexus_id, Some(30379));
    assert_eq!(skse.author.as_deref(), Some("ianpatt"));
    assert_eq!(skse.notes.as_deref(), Some("Root & loader"));
    assert!(skse.url.as_deref().unwrap().ends_with("/mods/30379"));
    assert_eq!(by("Base Mod").has_plugins, 1);
    assert!(!by("Off Mod").enabled);

    // Background pass: conflict counters and sizes.
    let patch = by("Patch Mod");
    assert_eq!((patch.overwrites, patch.overwritten), (1, 0));
    let base = by("Base Mod");
    assert_eq!(
        (base.overwrites, base.overwritten, base.fully_overwritten),
        (0, 1, false)
    );
    assert_eq!(
        by("Off Mod").overwritten,
        0,
        "disabled mods have no conflicts"
    );
    assert_eq!(
        base.size_bytes,
        Some(
            fs::metadata(f.mods.join(r"Base Mod\BaseMod.esm"))
                .unwrap()
                .len()
                + 6
                + 9
        )
    );

    let c = core.get_mod_conflicts(patch.id).unwrap();
    assert_eq!(c.overwrites.len(), 1);
    assert_eq!(c.overwrites[0].path, "textures/a.txt");
    assert_eq!(c.overwrites[0].other_mod_id, i64::from(base.id));
    assert_eq!(c.overwrites[0].other_mod_name, "Base Mod");
    assert_eq!(c.non_conflicting, 1, "Patch.esp");
    let c = core.get_mod_conflicts(base.id).unwrap();
    assert_eq!(c.overwritten_by[0].other_mod_name, "Patch Mod");
    assert_eq!(
        (c.overwrites_total, c.overwritten_by_total, c.truncated),
        (0, 1, false)
    );
    let off = core.get_mod_conflicts(by("Off Mod").id).unwrap();
    assert!(off.overwrites.is_empty() && off.overwritten_by.is_empty());

    let plugins = core.list_plugins().unwrap();
    let pn: Vec<(&str, Option<&str>, bool)> = plugins
        .iter()
        .map(|p| (p.name.as_str(), p.load_index.as_deref(), p.enabled))
        .collect();
    assert_eq!(
        pn,
        [
            ("Skyrim.esm", Some("00"), true),
            ("BaseMod.esm", Some("01"), true),
            ("Patch.esp", Some("02"), true),
            ("Broken.esp", Some("03"), true),
        ]
    );
    assert!(plugins[0].is_primary && plugins[0].provider_mod_id.is_none());
    assert_eq!(plugins[1].provider_mod_name.as_deref(), Some("Base Mod"));
    assert_eq!(plugins[1].provider_mod_id, Some(base.id));
    assert!(plugins[1].is_master && !plugins[2].is_master);
    assert_eq!(plugins[2].masters, ["Skyrim.esm", "BaseMod.esm"]);
    assert_eq!(plugins[3].problems[0].kind, "missingMaster");
    assert_eq!(plugins[3].problems[0].severity, "error");
    let limits = core.get_plugin_limits().unwrap();
    assert_eq!(
        (limits.full, limits.full_max, limits.light, limits.light_max),
        (4, 254, 0, 4096)
    );

    let exes = core.list_executables().unwrap();
    let e: Vec<(&str, &str, bool, bool)> = exes
        .iter()
        .map(|e| (e.title.as_str(), e.icon, e.is_primary, e.missing))
        .collect();
    assert_eq!(
        e,
        [
            ("Play", "game", true, false),
            ("Tool", "tool", false, false),
            ("Old xEdit", "xedit", false, true),
        ],
        "the loader comes from SKSE64\\Root"
    );

    let pack = core.list_starter_pack().unwrap();
    assert!(pack.iter().any(|p| p.id == "skse64" && p.installed));
    assert!(
        pack.iter()
            .any(|p| p.id == "address-library" && !p.installed)
    );

    assert_eq!(core.get_sort_mode().unwrap(), crate::api::SortMode::Manual);
    core.set_sort_mode(crate::api::SortMode::Suggest).unwrap();
    assert_eq!(core.get_sort_mode().unwrap(), crate::api::SortMode::Suggest);
    assert!(core.wait_sort_idle(Duration::from_secs(120)));

    let log = lock(&log);
    assert!(
        log.iter().filter(|(n, _)| n == EV_MODS_CHANGED).count() >= 2,
        "open + index"
    );
    assert!(log.iter().any(|(n, v)| {
        n == EV_TASKS
            && v.as_array()
                .is_some_and(|a| a.iter().any(|t| t["id"] == "conflicts"))
    }));
    drop(log);

    // Profile switch and auto-open of the last instance by a new core.
    core.set_active_profile("Second").unwrap();
    assert_eq!(
        core.get_instance().unwrap().unwrap().active_profile,
        "Second"
    );
    core.set_active_profile("Default").unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(core.wait_sort_idle(Duration::from_secs(120)));
    drop(core);
    let (core2, _log2) = {
        let (sink, log) = recorder();
        let c = Core::new(
            CoreOptions {
                paths: RuntimePaths {
                    data_dir: f.base.join("dxmod-data"),
                    usvfs_dir: PathBuf::new(),
                    helper_exe: PathBuf::new(),
                },
                // The fake's own folders, not the owner's «Документы» and %LOCALAPPDATA%.
                user_dirs: options(&f).user_dirs,
            },
            sink,
        );
        c.startup();
        (c, log)
    };
    let again = core2.get_instance().unwrap().expect("auto-opened");
    assert_eq!(PathBuf::from(&again.path), f.inst);
    assert_eq!(
        core2.get_sort_mode().unwrap(),
        crate::api::SortMode::Suggest
    );
    assert!(core2.wait_background(Duration::from_secs(60)));
    assert!(core2.wait_sort_idle(Duration::from_secs(120)));
    drop(core2);
    cleanup(&f);
}

#[test]
fn toggle_move_lock_write_modlist() {
    let f = fake_instance("toggle");
    let (core, _log) = open(&f);
    let off = id_of(&core, "Off Mod");
    let tools = id_of(&core, "Tools Mod");
    let base = id_of(&core, "Base Mod");
    let sep = id_of(&core, "Gameplay_separator");

    core.set_mods_enabled(&[off, sep], true).unwrap();
    assert!(modlist(&f).contains("\r\n+Off Mod\r\n"));
    assert!(
        modlist(&f).contains("\r\n-Gameplay_separator\r\n"),
        "separators are not toggled"
    );
    let plugins = core.list_plugins().unwrap();
    let offp = plugins
        .iter()
        .find(|p| p.name == "Off.esp")
        .expect("plugin of the enabled mod");
    assert!(
        !offp.enabled && offp.load_index.is_none(),
        "new plugins start inactive"
    );
    assert!(core.wait_background(Duration::from_secs(60)));
    let off_row = core
        .list_mods()
        .unwrap()
        .into_iter()
        .find(|m| m.id == off)
        .unwrap();
    assert_eq!(off_row.overwritten, 1, "conflicts rebuilt after the toggle");

    // Move "Tools Mod" to the bottom priority (top row) and "Off Mod" + separator below Patch Mod.
    core.move_mods(&[tools], 0).unwrap();
    let patch = id_of(&core, "Patch Mod");
    let patch_prio = core
        .list_mods()
        .unwrap()
        .into_iter()
        .find(|m| m.id == patch)
        .unwrap()
        .priority;
    core.move_mods(&[off, sep], patch_prio + 1).unwrap();
    assert_eq!(
        modlist(&f),
        "# This file was automatically generated by Mod Organizer.\r\n+Broken Mod\r\n+Off Mod\r\n\
         +Patch Mod\r\n+Base Mod\r\n-Gameplay_separator\r\n+SKSE64\r\n+Tools Mod\r\n"
    );
    let rows = core.list_mods().unwrap();
    assert!(rows.iter().enumerate().all(|(i, m)| m.priority == i as u32));
    assert_eq!(rows[0].name, "Tools Mod");

    // Locked mods do not move; the lock lives in dxmod-data, not in the instance.
    core.set_mod_locked(&[base], true).unwrap();
    let before = modlist(&f);
    core.move_mods(&[base], 0).unwrap();
    assert_eq!(modlist(&f), before);
    assert!(
        core.list_mods()
            .unwrap()
            .iter()
            .any(|m| m.id == base && m.locked)
    );
    let settings = fs::read_to_string(f.base.join(r"dxmod-data\settings.json")).unwrap();
    assert!(settings.contains("\"Base Mod\""), "{settings}");
    core.set_mod_locked(&[base], false).unwrap();
    assert!(core.list_mods().unwrap().iter().all(|m| !m.locked));

    // Writes are refused while MO2 runs for this instance (a probe named ModOrganizer.exe).
    let _g = lock(&PROCESS_TESTS);
    let mo2 = f.inst.join("ModOrganizer.exe");
    fs::copy(probe_exe(), &mo2).unwrap();
    let mut child = std::process::Command::new(&mo2)
        .args(["--sleep", "20000"])
        .current_dir(&f.base)
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let err = core.set_mods_enabled(&[off], false).unwrap_err();
    assert!(err.0.contains("Mod Organizer 2 запущен"), "{err}");
    assert!(
        core.list_mods()
            .unwrap()
            .iter()
            .any(|m| m.id == off && m.enabled),
        "memory unchanged"
    );
    let err = core
        .set_plugins_enabled(&["Patch.esp".into()], false)
        .unwrap_err();
    assert!(err.0.contains("Mod Organizer 2"), "{err}");
    assert!(core.get_instance().unwrap().unwrap().mo2_running);
    let issues = core.preflight().unwrap();
    assert!(
        issues
            .iter()
            .any(|i| i.id == "mo2-running" && i.severity == "error")
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn plugin_writes() {
    let f = fake_instance("plugins");
    let (core, _log) = open(&f);
    let read = |n: &str| fs::read_to_string(f.profile.join(n)).unwrap();

    core.set_plugins_enabled(&["patch.ESP".into(), "Skyrim.esm".into()], false)
        .unwrap();
    assert_eq!(
        read("plugins.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n*BaseMod.esm\r\nPatch.esp\r\n*Broken.esp\r\n"
    );
    assert!(
        core.list_plugins().unwrap()[0].enabled,
        "primary plugins stay enabled"
    );

    // Move Patch.esp above BaseMod.esm; re-enable: master-below-dependent problem.
    core.move_plugins(&["Patch.esp".into()], 1).unwrap();
    core.move_plugins(&["BaseMod.esm".into()], 0).unwrap(); // cannot go above Skyrim.esm
    assert_eq!(
        read("loadorder.txt"),
        "# This file was automatically generated by Mod Organizer.\r\nSkyrim.esm\r\nBaseMod.esm\r\nPatch.esp\r\nBroken.esp\r\n",
        "BaseMod.esm moved back to index 1 (directly below the primary block)"
    );
    core.move_plugins(&["Patch.esp".into()], 1).unwrap();
    assert_eq!(
        read("loadorder.txt"),
        "# This file was automatically generated by Mod Organizer.\r\nSkyrim.esm\r\nPatch.esp\r\nBaseMod.esm\r\nBroken.esp\r\n"
    );
    core.set_plugins_enabled(&["Patch.esp".into()], true)
        .unwrap();
    let rows = core.list_plugins().unwrap();
    let patch = rows.iter().find(|p| p.name == "Patch.esp").unwrap();
    assert_eq!(patch.load_index.as_deref(), Some("01"));
    assert!(
        patch
            .problems
            .iter()
            .any(|p| p.kind == "masterBelowDependent")
    );
    assert!(read("lockedorder.txt").starts_with("# This file was automatically generated"));

    // Mod toggles keep the plugin order from the files.
    let broken = id_of(&core, "Broken Mod");
    core.set_mods_enabled(&[broken], false).unwrap();
    assert!(
        core.list_plugins()
            .unwrap()
            .iter()
            .all(|p| p.name != "Broken.esp")
    );
    core.set_mods_enabled(&[broken], true).unwrap();
    let names: Vec<String> = core
        .list_plugins()
        .unwrap()
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(
        names,
        ["Skyrim.esm", "Patch.esp", "BaseMod.esm", "Broken.esp"]
    );
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn preflight_on_fake_data() {
    let f = fake_instance("preflight");
    // A versioned exe as SkyrimSE.exe: the SKSE DLL (1_6_1170) does not match it.
    let notepad = Path::new(&std::env::var_os("WINDIR").unwrap()).join(r"System32\notepad.exe");
    fs::copy(&notepad, f.game.join("SkyrimSE.exe")).unwrap();
    // A Root file that replaces a game file.
    write(&f.game.join("steam_api64.dll"), "original steam api");
    write(
        &f.mods.join(r"SKSE64\Root\steam_api64.dll"),
        "patched steam api",
    );
    let key = doryx_vfs::path_safe(&f.game.to_string_lossy());
    write(
        &f.inst.join(format!(
            r"plugins\data\RootBuilder\{key}\1_6_1170_0\BuildData.json"
        )),
        "{}",
    );
    let (core, _log) = open(&f);
    let issues = core.preflight().unwrap();
    let ids: Vec<&str> = issues.iter().map(|i| i.id.as_str()).collect();
    for want in [
        "mo2-root-build",
        "skse-version",
        "plugins-missing-masters",
        "exe-tools-missing",
    ] {
        assert!(ids.contains(&want), "{want} missing in {ids:?}");
    }
    assert!(
        !ids.contains(&"root-stale") && !ids.contains(&"exe-primary-missing"),
        "{ids:?}"
    );
    let mm = issues
        .iter()
        .find(|i| i.id == "plugins-missing-masters")
        .unwrap();
    assert!(
        mm.detail.contains("Broken.esp") && mm.detail.contains("Missing.esm"),
        "{}",
        mm.detail
    );
    // v1: the only automatic fix here unchecks the plugin whose master is nowhere.
    assert!(
        issues
            .iter()
            .all(|i| i.fix_label.is_none() || i.id == "plugins-missing-masters")
    );
    assert_eq!(mm.fix_label.as_deref(), Some("Отключить плагин"));
    assert_eq!(mm.fix_risk, Some("safe"));
    assert_eq!(mm.category, "plugins");
    assert_eq!(mm.items[0].label, "Broken.esp");
    let plan = issues
        .iter()
        .find(|i| i.id == "root-plan")
        .expect("root-plan item");
    assert_eq!(plan.severity, "warning", "a game file is replaced");
    assert_eq!(
        plan.title,
        "Root: будут созданы 3 ссылки в папке игры, заменён 1 файл игры (будет возвращён после \
         выхода)"
    );
    assert!(plan.detail.contains("steam_api64.dll"), "{}", plan.detail);
    assert!(dxmod_only_timeline(&f.inst), "the plan writes nothing");
    let ver = issues.iter().find(|i| i.id == "skse-version").unwrap();
    assert!(ver.detail.contains("skse64_1_6_1170.dll"), "{}", ver.detail);
    assert!(
        core.fix_preflight("skse-version").is_err(),
        "no automatic fix"
    );

    // A stale DXMod Root deployment (crash before clear) is detected and fixed.
    fs::remove_dir_all(f.inst.join("plugins")).unwrap();
    let game_before = tree(&f.game);
    let deployer = core
        .with_session(|s| Ok(root_deployer(&s.instance, enabled_root_dirs(s))))
        .unwrap();
    deployer.deploy().unwrap();
    assert!(f.game.join("skse64_loader.exe").is_file());
    assert!(
        deployer
            .state_path()
            .starts_with(f.inst.join(r"dxmod\root-state")),
        "Root state lives in the instance"
    );
    let issues = core.preflight().unwrap();
    assert!(
        issues.iter().all(|i| i.id != "root-plan"),
        "no plan while a stale deployment exists"
    );
    let stale = issues
        .iter()
        .find(|i| i.id == "root-stale")
        .expect("stale Root found");
    assert_eq!(stale.fix_label.as_deref(), Some("Исправить"));
    core.fix_preflight("root-stale").unwrap();
    assert!(
        !core
            .preflight()
            .unwrap()
            .iter()
            .any(|i| i.id == "root-stale")
    );
    assert_eq!(tree(&f.game), game_before, "game folder restored");
    assert!(
        core.preflight()
            .unwrap()
            .iter()
            .any(|i| i.id == "root-plan")
    );
    drop(core);
    cleanup(&f);
}

fn game_states(log: &EventLog) -> Vec<Value> {
    lock(log)
        .iter()
        .filter(|(n, _)| n == EV_GAME_STATE)
        .map(|(_, v)| v.clone())
        .collect()
}

fn wait_exited(log: &EventLog, n: usize) -> Value {
    let start = Instant::now();
    loop {
        let exited: Vec<Value> = game_states(log)
            .into_iter()
            .filter(|v| v["state"] == "exited")
            .collect();
        if exited.len() >= n {
            return exited[n - 1].clone();
        }
        assert!(start.elapsed() < Duration::from_secs(90), "no exited event");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn probe_value(report: &Path, kind: &str, key: &str) -> Option<String> {
    let text = fs::read_to_string(report).unwrap_or_else(|e| panic!("{}: {e}", report.display()));
    text.lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .find(|c| c.first() == Some(&kind) && c.get(1).is_some_and(|k| k.eq_ignore_ascii_case(key)))
        .map(|c| {
            c[2..]
                .join("\t")
                .replace("\\r", "\r")
                .replace("\\n", "\n")
                .replace("\\\\", "\\")
        })
}

#[test]
fn launch_pipeline_on_fake_instance() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(
        mo2.is_empty(),
        "ModOrganizer.exe is running ({mo2:?}); close it before this test"
    );
    let f = fake_instance("launch");
    let game_before = tree(&f.game);
    let custom_before = fs::read_to_string(f.profile.join("SkyrimCustom.ini")).unwrap();
    let (core, log) = open(&f);

    core.launch("Play").unwrap();
    let exited = wait_exited(&log, 1);
    // The profile files were backed up before the launch rewrote them.
    let backups = backup_dirs(&f);
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(
        fs::read_to_string(backups[0].join("SkyrimCustom.ini")).unwrap(),
        custom_before
    );
    for name in ["modlist.txt", "plugins.txt", "loadorder.txt", "Skyrim.ini"] {
        assert!(backups[0].join(name).is_file(), "{name} backed up");
    }
    assert_eq!(
        exited,
        serde_json::json!({"state": "exited", "exe": "Play", "code": 3, "crashed": true}),
        "exit code of the loader; the probe wrote a new crash log"
    );
    // Root is cleared before `exited` is announced.
    assert!(!f.game.join("skse64_loader.exe").exists());
    assert_eq!(
        tree(&f.game),
        game_before,
        "fake game folder exactly as before"
    );

    let states = game_states(&log);
    let kinds: Vec<&str> = states
        .iter()
        .map(|v| v["state"].as_str().unwrap())
        .collect();
    let running = kinds.iter().position(|k| *k == "running").expect("running");
    assert!(
        running > 0 && kinds[..running].iter().all(|k| *k == "preparing"),
        "{kinds:?}"
    );
    assert_eq!(&kinds[running + 1..], ["exited"], "{kinds:?}");
    let steps: Vec<&str> = states[..running]
        .iter()
        .map(|v| v["step"].as_str().unwrap())
        .collect();
    assert!(steps.iter().any(|s| s.contains("Root")), "{steps:?}");
    assert!(steps.iter().any(|s| s.contains("виртуальной")), "{steps:?}");
    assert_eq!(states[running]["exe"], "Play");
    assert!(states[running]["pid"].as_u64().unwrap() > 0);
    assert!(states[running]["sinceMs"].as_i64().unwrap() > 0);
    assert!(lock(&log).iter().any(|(n, v)| n == EV_TASKS
        && v.as_array().is_some_and(|a| {
            a.iter()
                .any(|t| t["id"] == "vfs" && t["progress"].is_number())
        })));

    // What the hooked probe saw.
    let rep = f.out.join("play.txt");
    assert_eq!(
        probe_value(
            &rep,
            "READ",
            &f.data.join(r"textures\a.txt").display().to_string()
        )
        .as_deref(),
        Some("patch a"),
        "higher-priority mod wins in the virtual Data folder"
    );
    let plugins_txt = probe_value(
        &rep,
        "READ",
        &f.lad.join("plugins.txt").display().to_string(),
    )
    .unwrap();
    assert!(plugins_txt.contains("*BaseMod.esm"), "{plugins_txt}");
    assert_eq!(
        probe_value(&rep, "ENV", "SteamAPPId").as_deref(),
        Some("489830")
    );
    let text = fs::read_to_string(&rep).unwrap();
    assert!(
        text.contains("save1.ess"),
        "profile saves mapped into My Games:\n{text}"
    );

    // INI prep added only the missing keys, in the profile copies.
    let custom = fs::read_to_string(f.profile.join("SkyrimCustom.ini")).unwrap();
    assert!(
        custom.contains("sLocalSavePath=__MO_Saves\\") && custom.contains("bUseMyGamesDirectory=1")
    );
    assert!(custom.starts_with("[Display]\r\nfGamma=1.0\r\n"));
    let skyrim = fs::read_to_string(f.profile.join("Skyrim.ini")).unwrap();
    assert!(
        skyrim.contains("[Launcher]\r\nbEnableFileSelection=1"),
        "{skyrim}"
    );

    // A tool inside mods\ starts through doryx-launch.exe with a virtual working folder.
    assert!(
        helpers_dir().join(doryx_vfs::HELPER_EXE).is_file(),
        "doryx-launch.exe built by build.rs"
    );
    core.launch("Tool").unwrap();
    let exited = wait_exited(&log, 2);
    assert_eq!(exited["code"], 0);
    assert_eq!(exited["crashed"], false);
    let rep = f.out.join("tool.txt");
    assert_eq!(
        probe_value(
            &rep,
            "READ",
            &f.data.join(r"textures\a.txt").display().to_string()
        )
        .as_deref(),
        Some("patch a")
    );
    let cwd = fs::read_to_string(&rep)
        .unwrap()
        .lines()
        .find(|l| l.starts_with("CWD\t"))
        .map(|l| l[4..].to_string());
    assert!(
        cwd.as_deref()
            .is_some_and(|c| c.to_lowercase().ends_with(r"stock game\data")),
        "{cwd:?}"
    );
    assert_eq!(tree(&f.game), game_before);

    // Preparation errors are reported and reset the state.
    let err = core.launch("Nope").unwrap_err();
    assert!(err.0.contains("не найдена"), "{err}");
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(!core.events.game().is_busy());
    drop(core);
    cleanup(&f);
}

fn backup_dirs(f: &Fake) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(f.inst.join(r"dxmod\backups"))
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Title of the `root-recovered` task announced in `log`, if any.
fn recovered_title(log: &EventLog) -> Option<String> {
    lock(log).iter().find_map(|(n, v)| {
        if n != EV_TASKS {
            return None;
        }
        v.as_array()?
            .iter()
            .find(|t| t["id"] == TASK_RECOVERED)
            .map(|t| {
                assert_eq!(t["progress"], 1.0, "reported as finished");
                t["title"].as_str().unwrap().to_string()
            })
    })
}

#[test]
fn startup_recovers_a_stale_root_deploy() {
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("recover");
    // One Root file replaces a game file, so the backup of originals is exercised too.
    write(&f.game.join("steam_api64.dll"), "original steam api");
    write(
        &f.mods.join(r"SKSE64\Root\steam_api64.dll"),
        "patched steam api",
    );
    let game_before = tree(&f.game);
    let (core, _log) = open(&f);
    assert!(dxmod_only_timeline(&f.inst), "opening writes nothing but the timeline");
    let (inst, roots) = core
        .with_session(|s| Ok((s.instance.clone(), enabled_root_dirs(s))))
        .unwrap();
    let current = root_deployer(&inst, Vec::new());

    // A crash: deployed, never cleared.
    root_deployer(&inst, roots.clone()).deploy().unwrap();
    assert!(current.is_deployed());
    assert!(
        current
            .state_path()
            .starts_with(f.inst.join(r"dxmod\root-state"))
    );
    assert_eq!(
        fs::read_to_string(f.game.join("steam_api64.dll")).unwrap(),
        "patched steam api"
    );
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);

    // The deployed loader still runs: startup touches nothing and leaves it to preflight.
    let mut game = std::process::Command::new(f.game.join("skse64_loader.exe"))
        .args(["--sleep", "30000"])
        .current_dir(&f.base)
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let (core, log) = restart(&f);
    assert!(core.get_instance().unwrap().is_some(), "auto-opened");
    assert!(current.is_deployed(), "nothing undone while the game runs");
    assert!(recovered_title(&log).is_none());
    let _ = game.kill();
    let _ = game.wait();
    std::thread::sleep(Duration::from_millis(300));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);

    // Next start: undone, reported as a finished task, game folder exactly as before.
    let (core, log) = restart(&f);
    assert!(!current.is_deployed());
    assert_eq!(tree(&f.game), game_before, "game folder restored");
    assert_eq!(
        recovered_title(&log).as_deref(),
        Some("Восстановлено после незавершённого запуска: убраны 3 ссылки Root")
    );
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);

    // A deployment recorded next to the exe (old layout) is moved into the instance and
    // undone as well.
    let legacy = root_deployer_in(
        legacy_root_state_dir(&f.base.join("dxmod-data")),
        &inst,
        roots,
    );
    legacy.deploy().unwrap();
    assert!(legacy.is_deployed() && legacy.backup_dir().is_dir());
    let (core, log) = restart(&f);
    assert!(!legacy.is_deployed() && !legacy.backup_dir().exists());
    assert!(!current.is_deployed());
    assert_eq!(tree(&f.game), game_before, "game folder restored");
    assert!(recovered_title(&log).is_some());
    let dxlog = fs::read_to_string(f.base.join(r"dxmod-data\logs\dxmod.log")).unwrap();
    assert!(dxlog.contains("legacy Root state moved"), "{dxlog}");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Adds a fourth executable, "Wait", that runs for `ms` milliseconds.
fn add_wait_exe(f: &Fake, ms: u32) {
    let ini = f.inst.join("ModOrganizer.ini");
    let text = fs::read_to_string(&ini).unwrap();
    let last = "3\\binary=E:/Nowhere/SSEEdit.exe\r\n";
    assert!(text.contains("size=3\r\n") && text.contains(last));
    let text = text.replace("size=3\r\n", "size=4\r\n").replace(
        last,
        &format!(
            "{last}4\\title=Wait\r\n4\\binary=./mods/Tools Mod/tool.exe\r\n\
             4\\arguments=--sleep {ms} --exit 0\r\n"
        ),
    );
    fs::write(&ini, text).unwrap();
}

#[test]
fn close_during_a_launch_quits_after_cleanup() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?})");
    let f = fake_instance("close");
    add_wait_exe(&f, 3000);
    let game_before = tree(&f.game);
    let (core, log) = open(&f);
    // What the exit handler saw: (Root link still in the game folder, `exited` announced).
    let seen: Arc<Mutex<Vec<(bool, bool)>>> = Arc::default();
    {
        let (seen, loader, log) = (seen.clone(), f.game.join("skse64_loader.exe"), log.clone());
        core.set_exit_handler(Arc::new(move || {
            let exited = game_states(&log).iter().any(|v| v["state"] == "exited");
            lock(&seen).push((loader.exists(), exited));
        }));
    }

    core.launch("Wait").unwrap();
    assert!(f.game.join("skse64_loader.exe").is_file(), "Root deployed");
    assert!(core.request_close(), "deferred while the program runs");
    assert!(core.request_close(), "a second close is deferred too");
    assert!(core.close_pending());
    assert!(
        lock(&seen).is_empty(),
        "nothing quits while the program runs"
    );

    wait_exited(&log, 1);
    let start = Instant::now();
    while lock(&seen).is_empty() {
        assert!(start.elapsed() < Duration::from_secs(30), "exit not called");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        *lock(&seen),
        [(false, true)],
        "quit once, after the Root clear and the `exited` event"
    );
    assert_eq!(tree(&f.game), game_before);
    let err = core.launch("Play").unwrap_err();
    assert!(err.0.contains("закрывается"), "{err}");
    drop(core);
    cleanup(&f);
}

#[test]
fn close_decisions() {
    let f = fake_instance("close-logic");
    let quits = Arc::new(Mutex::new(0u32));
    let counting = |core: &Arc<Core>| {
        let quits = quits.clone();
        core.set_exit_handler(Arc::new(move || *lock(&quits) += 1));
    };

    // Closed while preparing; the preparation fails: the close is honoured too.
    let (core, log) = new_core(&f);
    counting(&core);
    core.begin_launch().unwrap();
    assert!(core.request_close());
    assert_eq!(*lock(&quits), 0);
    assert!(core.end_launch(GameState::Idle));
    assert_eq!(*lock(&quits), 1);
    assert_eq!(game_states(&log).last().unwrap()["state"], "idle");

    // Idle: the window closes at once and no launch may start afterwards.
    let (core, _log) = new_core(&f);
    counting(&core);
    assert!(!core.request_close());
    assert!(!core.close_pending());
    assert!(core.begin_launch().unwrap_err().0.contains("закрывается"));

    // A launch that ends without a close request keeps the app running.
    let (core, _log) = new_core(&f);
    counting(&core);
    core.begin_launch().unwrap();
    assert!(!core.end_launch(GameState::Idle));
    assert_eq!(*lock(&quits), 1);
    cleanup(&f);
}

/// `setBuildName`: the owner's own build name, kept per instance in the DXMod settings.
#[test]
fn build_name_set_clear_persist_and_limits() {
    let f = fake_instance("build-name");
    let settings_json = || fs::read_to_string(f.base.join(r"dxmod-data\settings.json")).unwrap();

    // No instance open: refused.
    let (core, _log) = new_core(&f);
    assert!(core.set_build_name(Some("X"), None).is_err());
    drop(core);

    let (core, _log) = open(&f);
    let inst = core.get_instance().unwrap().unwrap();
    assert_eq!(
        (inst.build_title.clone(), inst.build_subtitle.clone()),
        (None, None)
    );
    let json = serde_json::to_value(&inst).unwrap();
    assert!(json["buildTitle"].is_null() && json["buildSubtitle"].is_null());
    let instance_before = tree(&f.inst);

    // Set: trimmed, returned and seen by getInstance.
    let set = core
        .set_build_name(Some("  Моя   сборка DoryX \n"), Some("  Своя редакция  "))
        .unwrap();
    assert_eq!(set.build_title.as_deref(), Some("Моя сборка DoryX"));
    assert_eq!(set.build_subtitle.as_deref(), Some("Своя редакция"));
    assert_eq!(set.active_profile, "Default");
    let json = serde_json::to_value(&set).unwrap();
    assert_eq!(json["buildTitle"], "Моя сборка DoryX");
    assert_eq!(json["buildSubtitle"], "Своя редакция");
    let got = core.get_instance().unwrap().unwrap();
    assert_eq!(got.build_title, set.build_title);
    assert!(settings_json().contains("Моя сборка DoryX"));
    // Only the DXMod settings changed: the MO2 instance is untouched.
    assert_eq!(
        tree(&f.inst),
        instance_before,
        "the MO2 instance must not change"
    );

    // Per instance, not per profile.
    core.set_active_profile("Second").unwrap();
    let second = core.get_instance().unwrap().unwrap();
    assert_eq!(second.active_profile, "Second");
    assert_eq!(second.build_title.as_deref(), Some("Моя сборка DoryX"));

    // Empty subtitle = none (the stage shows the profile name).
    let no_sub = core
        .set_build_name(Some("Моя сборка DoryX"), Some("   "))
        .unwrap();
    assert_eq!(no_sub.build_subtitle, None);

    // Limits: 48 / 64 characters pass, one more is refused and nothing changes.
    let t48 = "Ж".repeat(48);
    let s64 = "ы".repeat(64);
    let max = core.set_build_name(Some(&t48), Some(&s64)).unwrap();
    assert_eq!(max.build_title.as_deref(), Some(t48.as_str()));
    assert_eq!(max.build_subtitle.as_deref(), Some(s64.as_str()));
    let e = core
        .set_build_name(Some(&format!("{t48}Ж")), None)
        .unwrap_err();
    assert!(e.0.contains("не больше 48"), "{e}");
    let e = core
        .set_build_name(Some("Ок"), Some(&format!("{s64}ы")))
        .unwrap_err();
    assert!(e.0.contains("не больше 64"), "{e}");
    let kept = core.get_instance().unwrap().unwrap();
    assert_eq!(kept.build_title.as_deref(), Some(t48.as_str()));
    assert_eq!(kept.build_subtitle.as_deref(), Some(s64.as_str()));

    // Persistence: a new core (auto-open of the last instance) and an explicit open.
    core.set_build_name(Some("Ночной Скайрим"), Some("Сборка DoryX"))
        .unwrap();
    drop(core);
    let (core, _log) = restart(&f);
    let again = core.get_instance().unwrap().unwrap();
    assert_eq!(again.build_title.as_deref(), Some("Ночной Скайрим"));
    assert_eq!(again.build_subtitle.as_deref(), Some("Сборка DoryX"));
    assert_eq!(again.active_profile, "Second");
    drop(core);
    let (core, _log) = new_core(&f);
    let opened = core.open_instance(&f.inst.display().to_string()).unwrap();
    assert_eq!(opened.build_title.as_deref(), Some("Ночной Скайрим"));
    assert!(core.wait_background(Duration::from_secs(60)));

    // Clear: a blank title removes the name, the subtitle with it, and stays cleared.
    let cleared = core
        .set_build_name(Some(" \t "), Some("Сборка DoryX"))
        .unwrap();
    assert_eq!((cleared.build_title, cleared.build_subtitle), (None, None));
    let cleared = core.set_build_name(None, None).unwrap();
    assert_eq!(cleared.build_title, None);
    assert!(!settings_json().contains("Ночной Скайрим"));
    drop(core);
    let (core, _log) = restart(&f);
    let after = core.get_instance().unwrap().unwrap();
    assert_eq!((after.build_title, after.build_subtitle), (None, None));
    assert_eq!(
        tree(&f.inst),
        instance_before,
        "the MO2 instance must not change"
    );
    drop(core);
    cleanup(&f);
}

#[test]
fn profile_backups() {
    let f = fake_instance("backup");
    let (core, _log) = open(&f);
    assert!(backup_dirs(&f).is_empty());
    let before = modlist(&f);
    let off = id_of(&core, "Off Mod");
    core.set_mods_enabled(&[off], true).unwrap();
    let dirs = backup_dirs(&f);
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    let first = dirs[0].clone();
    assert_eq!(
        fs::read_to_string(first.join("modlist.txt")).unwrap(),
        before,
        "taken before the write"
    );
    for name in [
        "plugins.txt",
        "loadorder.txt",
        "Skyrim.ini",
        "SkyrimCustom.ini",
    ] {
        assert!(first.join(name).is_file(), "{name}");
    }
    assert!(
        !first.join("SkyrimPrefs.ini").exists(),
        "missing files are skipped"
    );
    assert!(
        !first.join(crate::backup::MY_GAMES_SUBDIR).exists(),
        "local settings: no My Games INIs"
    );

    // Within a minute further edits add no backups.
    core.set_plugins_enabled(&["Patch.esp".into()], false)
        .unwrap();
    core.move_mods(&[off], 0).unwrap();
    core.move_plugins(&["Broken.esp".into()], 1).unwrap();
    assert_eq!(backup_dirs(&f), std::slice::from_ref(&first));

    // Forced backups (before a launch) always happen; only the newest 20 are kept.
    let backups = f.inst.join(r"dxmod\backups");
    for i in 0..25 {
        fs::create_dir_all(backups.join(format!("2020-01-01_00-00-{i:02}"))).unwrap();
    }
    fs::create_dir_all(backups.join("keep me")).unwrap();
    let forced = core
        .with_session(|s| Ok(core.backup_profile(s, true, crate::backup::reason::LAUNCH)))
        .unwrap()
        .expect("forced backup");
    let left = backup_dirs(&f);
    assert_eq!(left.len(), 21, "20 backups plus the foreign folder");
    assert!(left.contains(&first) && left.contains(&forced));
    assert!(left.contains(&backups.join("keep me")));
    assert!(!backups.join("2020-01-01_00-00-06").exists());
    assert!(backups.join("2020-01-01_00-00-07").exists());

    // Profiles without local settings also save the My Games INIs.
    write(&f.my_games.join("Skyrim.ini"), "[General]\r\n");
    let dir = crate::backup::write_backup(&backups, &f.profile, Some(&f.my_games))
        .unwrap()
        .unwrap();
    assert!(dir.join(r"My Games\Skyrim.ini").is_file());
    assert!(dir.join("Skyrim.ini").is_file());
    assert_eq!(backup_dirs(&f).len(), 21);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

fn folder(links: &[FolderLink], kind: FolderKind) -> &FolderLink {
    links
        .iter()
        .find(|l| l.kind == kind)
        .unwrap_or_else(|| panic!("{kind:?} not listed"))
}

#[test]
fn folders_and_icons_on_fake_instance() {
    use FolderKind as K;
    let f = fake_instance("folders");
    // A game exe with a real icon: Play (skse64_loader.exe, only in SKSE64\Root) can fall
    // back to it.
    let windir = std::env::var_os("WINDIR").unwrap();
    fs::copy(
        Path::new(&windir).join("explorer.exe"),
        f.game.join("SkyrimSE.exe"),
    )
    .unwrap();
    let (core, _log) = new_core(&f);
    let s = |p: &Path| p.display().to_string();

    // No instance: the menu is complete, only DXMod's own folders resolve.
    let links = core.list_folders().unwrap();
    assert_eq!(links.len(), 19);
    let groups: Vec<&str> = links.iter().map(|l| l.group).collect();
    let mut sorted = groups.clone();
    sorted.dedup();
    assert_eq!(
        sorted,
        ["game", "instance", "mo2", "dxmod"],
        "grouped in menu order"
    );
    assert_eq!(folder(&links, K::Game).title, "Папка с игрой");
    assert_eq!(
        folder(&links, K::DxmodBackups).title,
        "Резервные копии DXMod"
    );
    for l in links
        .iter()
        .filter(|l| l.group != "dxmod" || l.kind == K::DxmodBackups)
    {
        assert!(!l.exists && l.path.is_empty(), "{l:?}");
    }
    let data = f.base.join("dxmod-data");
    assert_eq!(folder(&links, K::DxmodData).path, s(&data));
    assert!(folder(&links, K::DxmodData).exists);
    assert_eq!(folder(&links, K::DxmodLogs).path, s(&data.join("logs")));
    let exe_dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    assert_eq!(folder(&links, K::Dxmod).path, s(&exe_dir));
    assert!(folder(&links, K::Dxmod).exists);
    let err = core.resolve_folder(K::Game).unwrap_err();
    assert_eq!(err.0, "Папка не найдена: сборка MO2 не открыта");
    assert_eq!(core.resolve_folder(K::DxmodData).unwrap(), data);

    // Instance with local INIs and saves.
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));

    // «Открыть файлы»: a mod opens its own folder; separators and unknown ids do not.
    let rows = core.list_mods().unwrap();
    let m = rows.iter().find(|r| !r.is_separator).expect("a mod");
    let dir = core.resolve_mod_folder(m.id).unwrap();
    assert!(dir.is_dir() && dir.ends_with(&m.name), "{}", dir.display());
    if let Some(sep) = rows.iter().find(|r| r.is_separator) {
        assert_eq!(
            core.resolve_mod_folder(sep.id).unwrap_err().0,
            "У раздела нет своей папки"
        );
    }
    assert!(core.resolve_mod_folder(u32::MAX).is_err());

    let links = core.list_folders().unwrap();
    let expect = |kind: K, path: &Path, exists: bool| {
        let l = folder(&links, kind);
        assert_eq!(
            (l.path.as_str(), l.exists),
            (s(path).as_str(), exists),
            "{kind:?}"
        );
    };
    expect(K::Game, &f.game, true);
    expect(K::MyGames, &f.my_games, true);
    expect(K::Ini, &f.profile, true);
    expect(K::Saves, &f.profile.join("saves"), true);
    expect(K::SkseLogs, &f.my_games.join("SKSE"), true);
    expect(K::CrashLogs, &f.my_games.join("SKSE"), true);
    expect(K::Instance, &f.inst, true);
    expect(K::Mods, &f.mods, true);
    expect(K::Profile, &f.profile, true);
    expect(K::Overwrite, &f.inst.join("overwrite"), true);
    expect(K::Downloads, &f.inst.join("downloads"), false);
    expect(K::Mo2Logs, &f.inst.join("logs"), false);
    expect(K::DxmodBackups, &f.inst.join(r"dxmod\backups"), false);
    for k in [K::Mo2, K::Mo2Plugins, K::Mo2Styles] {
        let l = folder(&links, k);
        assert!(!l.exists && l.path.is_empty(), "no ModOrganizer.exe: {l:?}");
    }
    assert!(
        core.resolve_folder(K::Mo2)
            .unwrap_err()
            .0
            .contains("ModOrganizer.exe")
    );
    assert_eq!(core.resolve_folder(K::Mods).unwrap(), f.mods);
    assert_eq!(
        core.resolve_folder(K::Downloads).unwrap_err().0,
        format!("Папка не найдена: {}", f.inst.join("downloads").display())
    );
    // Listing and resolving never create folders.
    assert!(!f.inst.join("downloads").exists());
    assert!(!f.inst.join("logs").exists());
    assert!(dxmod_only_timeline(&f.inst));

    // Profile without local INIs/saves → My Games; a portable MO2 next to the instance.
    write(
        &f.profile.join("settings.ini"),
        "[General]\r\nLocalSaves=false\r\nLocalSettings=false\r\n",
    );
    write(&f.inst.join("ModOrganizer.exe"), "not really MO2");
    fs::create_dir_all(f.inst.join("stylesheets")).unwrap();
    core.set_active_profile("Default").unwrap();
    let links = core.list_folders().unwrap();
    let expect = |kind: K, path: &Path, exists: bool| {
        let l = folder(&links, kind);
        assert_eq!(
            (l.path.as_str(), l.exists),
            (s(path).as_str(), exists),
            "{kind:?}"
        );
    };
    expect(K::Ini, &f.my_games, true);
    expect(K::Saves, &f.my_games.join("Saves"), false);
    expect(K::Mo2, &f.inst, true);
    expect(K::Mo2Plugins, &f.inst.join("plugins"), false);
    expect(K::Mo2Styles, &f.inst.join("stylesheets"), true);

    // Icons: Play resolves through SKSE64\Root (the probe) and then SkyrimSE.exe.
    let exes = core.list_executables().unwrap();
    let exe = |t: &str| exes.iter().find(|e| e.title == t).unwrap().clone();
    let play = exe("Play");
    assert!(!play.missing && play.is_primary);
    let url = play.icon_url.as_deref().expect("Play has an icon");
    let (w, h, _) = crate::icons::tests::decode_data_url(url);
    assert_eq!((w, h), (64, 64));
    let old = exe("Old xEdit");
    assert!(old.missing && old.icon_url.is_none());
    let cache = crate::icons::cache_dir(&data);
    assert!(
        fs::read_dir(&cache)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".png"))
    );
    let again = core.list_executables().unwrap();
    assert_eq!(
        again.iter().map(|e| e.icon_url.clone()).collect::<Vec<_>>(),
        exes.iter().map(|e| e.icon_url.clone()).collect::<Vec<_>>()
    );
    drop(core);
    cleanup(&f);
}

/// Read-only: prints the «Открыть папку» list of the live instance and how many programs
/// got icons, with cold / warm timings:
/// `tools\dev.cmd cargo test -p doryx-app --target-dir target-icons --lib -- --ignored --nocapture real_instance_folders`
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_instance_folders_and_icons() {
    const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
    let inst_dir = Path::new(INSTANCE);
    let root_state = inst_dir.join(r"dxmod\root-state");
    assert!(
        fs::read_dir(&root_state).map_or(true, |mut d| d.next().is_none()),
        "{} is not empty: opening would recover a Root deployment; not touching the instance",
        root_state.display()
    );
    let ini_before = fs::metadata(inst_dir.join("ModOrganizer.ini"))
        .unwrap()
        .last_write_time();
    let base = scratch("real-icons");
    let data = base.join("dxmod-data");
    let (sink, _log) = recorder();
    let core = Core::new(
        CoreOptions {
            paths: RuntimePaths {
                data_dir: data.clone(),
                usvfs_dir: PathBuf::new(),
                helper_exe: PathBuf::new(),
            },
            user_dirs: None,
        },
        sink,
    );
    core.mark_ready();
    let summary = core.open_instance(INSTANCE).unwrap();
    let profile_dir = inst_dir.join("profiles").join(&summary.active_profile);
    let profile_before = tree_meta(&profile_dir);
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    let links = core.list_folders().unwrap();
    println!(
        "listFolders: {:.1} ms (profile {:?})",
        ms(t),
        summary.active_profile
    );
    for l in &links {
        println!(
            "  [{:8}] {:22} {:5} {}",
            l.group,
            l.title,
            l.exists,
            if l.path.is_empty() { "-" } else { &l.path }
        );
    }

    crate::icons::clear_memory_cache();
    let t = Instant::now();
    let cold = core.list_executables().unwrap();
    let cold_ms = ms(t);
    let t = Instant::now();
    let warm = core.list_executables().unwrap();
    let warm_ms = ms(t);
    crate::icons::clear_memory_cache();
    let t = Instant::now();
    let disk = core.list_executables().unwrap();
    let disk_ms = ms(t);
    if let Some(dump) = std::env::var_os("DXMOD_ICON_DUMP") {
        // Look at the extracted icons: copies the cached PNGs named after the programs.
        let dump = PathBuf::from(dump);
        fs::create_dir_all(&dump).unwrap();
        for e in &cold {
            if let Some(url) = &e.icon_url {
                let (w, h, px) = crate::icons::tests::decode_data_url(url);
                let png = crate::icons::encode_png(&px, w.min(h)).unwrap();
                let name: String = e
                    .title
                    .chars()
                    .map(|c| if c.is_alphanumeric() { c } else { '_' })
                    .collect();
                fs::write(dump.join(format!("{name}.png")), png).unwrap();
            }
        }
    }
    let _ = fs::remove_dir_all(crate::icons::cache_dir(&data));
    crate::icons::clear_memory_cache();
    let t = Instant::now();
    let cold2 = core.list_executables().unwrap();
    let cold2_ms = ms(t);
    let urls =
        |v: &[crate::api::Executable]| v.iter().map(|e| e.icon_url.clone()).collect::<Vec<_>>();
    assert_eq!(urls(&warm), urls(&cold));
    assert_eq!(urls(&disk), urls(&cold));
    assert_eq!(urls(&cold2), urls(&cold));
    let with_icon = cold.iter().filter(|e| e.icon_url.is_some()).count();
    println!(
        "listExecutables: {} programs, {with_icon} with icons | cold {cold_ms:.1} ms, warm (memory) \
         {warm_ms:.1} ms, warm (disk cache) {disk_ms:.1} ms, cold again (OS file cache warm) {cold2_ms:.1} ms",
        cold.len()
    );
    for e in &cold {
        println!(
            "  {}{:28} [{:9}] {}{} {}",
            if e.is_primary { "* " } else { "  " },
            e.title,
            e.icon,
            if e.icon_url.is_some() { "icon" } else { "----" },
            if e.missing { " (missing)" } else { "" },
            e.binary
        );
    }

    // Nothing in the instance was written.
    assert_eq!(tree_meta(&profile_dir), profile_before, "profile unchanged");
    assert_eq!(
        fs::metadata(inst_dir.join("ModOrganizer.ini"))
            .unwrap()
            .last_write_time(),
        ini_before
    );
    drop(core);
    let _ = fs::remove_dir_all(&base);
}

/// Names, sizes and mtimes of the files directly in `dir`.
fn tree_meta(dir: &Path) -> Vec<(String, u64, u64)> {
    let mut v: Vec<(String, u64, u64)> = fs::read_dir(dir)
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
}

/// Read-only run against the live instance:
/// `tools\dev.cmd cargo test -p doryx-app --target-dir target-app -- --ignored --nocapture real_instance`
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_instance_read_only() {
    const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
    let profile_files = |p: &Path| -> Vec<(String, u64, u64)> {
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
    let inst_dir = Path::new(INSTANCE);
    let ini_before = fs::metadata(inst_dir.join("ModOrganizer.ini"))
        .unwrap()
        .last_write_time();

    let base = scratch("real");
    let (sink, log) = recorder();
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
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    let summary = core.open_instance(INSTANCE).unwrap();
    let open_ms = ms(t);
    let profile_dir = inst_dir.join("profiles").join(&summary.active_profile);
    let before = profile_files(&profile_dir);
    println!(
        "open: {open_ms:.0} ms | profile {:?} of {:?} | game {:?} {:?} | MO2 running {}",
        summary.active_profile,
        summary.profiles,
        summary.game_version,
        summary.variant,
        summary.mo2_running
    );
    let t = Instant::now();
    let _ = core.get_instance().unwrap();
    println!("getInstance: {:.1} ms", ms(t));

    let t = Instant::now();
    let mods = core.list_mods().unwrap();
    let list_ms = ms(t);
    let json = serde_json::to_vec(&mods).unwrap();
    println!(
        "listMods (before index): {} rows, {:.1} ms, {} KiB JSON",
        mods.len(),
        list_ms,
        json.len() / 1024
    );

    let t = Instant::now();
    let plugins = core.list_plugins().unwrap();
    let pjson = serde_json::to_vec(&plugins).unwrap();
    println!(
        "listPlugins: {} rows, {:.1} ms, {} KiB JSON, {} with problems; limits {:?}",
        plugins.len(),
        ms(t),
        pjson.len() / 1024,
        plugins.iter().filter(|p| !p.problems.is_empty()).count(),
        core.get_plugin_limits().unwrap()
    );

    let t = Instant::now();
    let mut index_ms = None;
    while index_ms.is_none() {
        if core.with_session(|s| Ok(s.index.is_some())).unwrap() {
            index_ms = Some(ms(t));
        } else {
            assert!(t.elapsed() < Duration::from_secs(600));
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let stats = core
        .with_session(|s| Ok(s.index.as_ref().unwrap().build_stats().clone()))
        .unwrap();
    println!(
        "conflict index ready after {:.0} ms (build {:.0} ms: {} origins, {} files, {} conflicted)",
        index_ms.unwrap(),
        stats.total_ms,
        stats.origins,
        stats.unique_files,
        stats.conflicted_files
    );
    assert!(core.wait_background(Duration::from_secs(900)));
    println!("sizes ready after {:.0} ms", ms(t));

    let t = Instant::now();
    let mods = core.list_mods().unwrap();
    let json = serde_json::to_vec(&mods).unwrap();
    println!(
        "listMods (after index+sizes): {} rows, {:.1} ms, {} KiB JSON, total size {:.1} GiB",
        mods.len(),
        ms(t),
        json.len() / 1024,
        mods.iter().filter_map(|m| m.size_bytes).sum::<u64>() as f64 / (1u64 << 30) as f64
    );
    let top = mods
        .iter()
        .max_by_key(|m| m.overwrites + m.overwritten)
        .unwrap();
    let t = Instant::now();
    let c = core.get_mod_conflicts(top.id).unwrap();
    let cjson = serde_json::to_vec(&c).unwrap();
    println!(
        "getModConflicts({:?}): {} / {} shown of {} / {} (truncated {}), {:.1} ms, {} KiB JSON",
        top.name,
        c.overwrites.len(),
        c.overwritten_by.len(),
        c.overwrites_total,
        c.overwritten_by_total,
        c.truncated,
        ms(t),
        cjson.len() / 1024
    );

    let t = Instant::now();
    let issues = core.preflight().unwrap();
    println!("preflight: {:.1} ms", ms(t));
    for i in &issues {
        println!(
            "  [{}] {} — {}",
            i.severity,
            i.title,
            i.detail.chars().take(200).collect::<String>()
        );
    }
    let t = Instant::now();
    let exes = core.list_executables().unwrap();
    println!("listExecutables: {} in {:.1} ms", exes.len(), ms(t));
    for e in exes.iter().take(40) {
        println!(
            "  {}{} [{}]{}",
            if e.is_primary { "* " } else { "  " },
            e.title,
            e.icon,
            if e.missing { " (missing)" } else { "" }
        );
    }
    let t = Instant::now();
    let crashes = core.list_crashes().unwrap();
    println!("listCrashes: {} in {:.1} ms", crashes.len(), ms(t));
    for c in crashes.iter().take(5) {
        println!(
            "  {} {} | {:?} | {:?}",
            c.time, c.file, c.probable_cause, c.suspects
        );
    }
    let t = Instant::now();
    let pack = core.list_starter_pack().unwrap();
    println!(
        "listStarterPack: {} entries, {} installed, {:.1} ms",
        pack.len(),
        pack.iter().filter(|p| p.installed).count(),
        ms(t)
    );
    let (changed, tasks) = {
        let log = lock(&log);
        (
            log.iter().filter(|(n, _)| n == EV_MODS_CHANGED).count(),
            log.iter().filter(|(n, _)| n == EV_TASKS).count(),
        )
    };
    println!("events: {changed} mods-changed, {tasks} tasks");

    // Nothing in the instance was written.
    assert_eq!(
        profile_files(&profile_dir),
        before,
        "profile files unchanged"
    );
    assert_eq!(
        fs::metadata(inst_dir.join("ModOrganizer.ini"))
            .unwrap()
            .last_write_time(),
        ini_before
    );
    drop(core);
    let _ = fs::remove_dir_all(&base);
}
