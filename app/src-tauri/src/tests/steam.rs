//! Steam and the game launch (16.11.2026: Steam was closed, `SkyrimSE.exe` opened it inside
//! DXMod's job and exited with code 53; DXMod waited ~5 minutes on Steam and the timeline said
//! «Игра: 4 мин, закрылась с кодом 53 — итог неизвестен»).
//!
//! The «game» and «Steam» are copies of `doryx-probe.exe`; the real Steam is never started
//! (the Steam check runs against a fake [`SteamEnv`] or, by default in tests, a Steam that
//! already runs).

use super::*;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::api::{GameOutcome, TimelineEvent, TimelineQuery};
use crate::steam::{STEP_OPENING, SteamEnv, SteamRegistry, test_hooks};

fn events(core: &Core) -> Vec<TimelineEvent> {
    core.list_timeline(&TimelineQuery {
        limit: 1000,
        before: None,
    })
    .unwrap()
}

/// Waits until the game event `id` is no longer `running`.
fn finished_game(core: &Core, id: &str) -> TimelineEvent {
    let start = Instant::now();
    loop {
        if let Some(e) = events(core).into_iter().find(|e| e.id == id)
            && e.game
                .as_ref()
                .is_some_and(|g| g.outcome != GameOutcome::Running)
        {
            return e;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "game event {id} not updated"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Adds «Play Steam»: the loader starts the game and stays 5 s; the game starts «Steam» (a probe
/// named `steam.exe`, which writes `done` after 12 s) and exits 53 after 1.5 s.
fn add_steam_game(f: &Fake, steam: &Path, done: &Path) {
    let game = f.game.join("SkyrimSE.exe");
    fs::copy(probe_exe(), &game).unwrap();
    fs::create_dir_all(steam.parent().unwrap()).unwrap();
    fs::copy(probe_exe(), steam).unwrap();
    // Nested arguments are split on spaces (and `+`, not `;`: MO2's INI reads `;` as a
    // comment): these two paths must have none.
    assert!(
        !steam.display().to_string().contains(' '),
        "{}",
        steam.display()
    );
    assert!(
        !done.display().to_string().contains(' '),
        "{}",
        done.display()
    );
    let game_args = format!(
        "--spawn-sep + {} --sleep+12000+--create+{}+done+--exit+0 --sleep 1500 --exit 53",
        steam.display(),
        done.display()
    );
    let loader_args = format!("--spawn {} \"{game_args}\" --sleep 5000 --exit 0", q(&game));
    let ini = f.inst.join("ModOrganizer.ini");
    let text = fs::read_to_string(&ini).unwrap();
    let last = "3\\binary=E:/Nowhere/SSEEdit.exe\r\n";
    assert!(text.contains("size=3\r\n") && text.contains(last));
    let text = text.replace("size=3\r\n", "size=4\r\n").replace(
        last,
        &format!(
            "{last}4\\title=Play Steam\r\n4\\binary=./Stock Game/skse64_loader.exe\r\n4\\arguments={}\r\n",
            qs(&loader_args)
        ),
    );
    fs::write(&ini, text).unwrap();
}

#[test]
fn a_game_that_opens_steam_ends_without_waiting_and_is_titled_honestly() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?})");
    let f = fake_instance("steam-tree");
    let steam = f.base.join("FakeSteam").join("steam.exe");
    let done = f.out.join("steam-done.txt");
    add_steam_game(&f, &steam, &done);
    let game_before = tree(&f.game);
    let (core, log) = open(&f);

    let started = Instant::now();
    core.launch("Play Steam").unwrap();
    let exited = wait_exited(&log, 1);
    let took = started.elapsed();
    assert!(
        !done.exists(),
        "the launch ended while «Steam» still ran (after {took:?})"
    );
    assert_eq!(exited["exe"], "Play Steam");
    assert_eq!(exited["crashed"], false);
    // Root was cleared with the game, not when Steam closed.
    assert_eq!(tree(&f.game), game_before);

    let id = events(&core)[0].id.clone();
    let game = finished_game(&core, &id);
    let g = game.game.clone().unwrap();
    assert_eq!(g.outcome, GameOutcome::Unknown);
    assert_eq!(game.title, "Игра не запустилась: Steam не был открыт");
    // The fake game folder has no steam_api64.dll: DXMod did not check Steam and says so.
    assert_eq!(
        game.detail.as_deref(),
        Some(
            "Игра сама открыла Steam и закрылась (код 53). DXMod не открывал Steam: в папке игры \
             не нашлось steam_api64.dll. Откройте Steam сами и запустите игру снова."
        )
    );
    // The game's own run time (1.5 s), not its loader's 5 s or Steam's 12 s.
    let d = g.duration_ms.unwrap();
    assert!((1_400..4_500).contains(&d), "game duration {d} ms");
    let stored = core
        .timeline_events()
        .into_iter()
        .find(|e| e.id == id)
        .unwrap()
        .game
        .unwrap();
    assert_eq!(stored.exit_code, Some(53));
    assert_eq!(
        stored.steam_fail,
        Some(crate::timeline::model::SteamFail::NotChecked)
    );

    let dxlog = fs::read_to_string(f.base.join(r"dxmod-data\logs\dxmod.log")).unwrap();
    assert!(
        dxlog.contains("Steam was in the launch's processes; not waited on, left running"),
        "{dxlog}"
    );
    assert!(dxlog.contains("game code Some(53) after "), "{dxlog}");

    // «Steam» was not killed: it ends by itself and writes its file.
    let wait = Instant::now();
    while !done.exists() {
        assert!(
            wait.elapsed() < Duration::from_secs(30),
            "«Steam» did not finish by itself"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    std::thread::sleep(Duration::from_millis(300));
    cleanup(&f);
}

/// Steam closed: started on the first look that finds the client up and logged in after
/// `ready_after` registry reads. `seen_at_start` records what the launch had written by then.
struct FakeSteam {
    exe: Option<PathBuf>,
    running: Cell<bool>,
    reads: Cell<u32>,
    ready_after: u32,
    started: Cell<u32>,
    backups: PathBuf,
    game: PathBuf,
    /// (backups made, Root deployed) when Steam was started.
    seen_at_start: RefCell<Option<(usize, bool)>>,
}

impl SteamEnv for FakeSteam {
    fn steam_pids(&self) -> Vec<u32> {
        if self.running.get() {
            vec![4242]
        } else {
            Vec::new()
        }
    }
    fn webhelper_running(&self) -> bool {
        self.running.get()
    }
    fn registry(&self) -> SteamRegistry {
        let mut r = SteamRegistry {
            steam_exe: self.exe.as_ref().map(|p| p.display().to_string()),
            ..SteamRegistry::default()
        };
        if self.started.get() > 0 {
            self.reads.set(self.reads.get() + 1);
            if self.reads.get() >= self.ready_after {
                r.pid = 4242;
                r.active_user = 7;
            }
        }
        r
    }
    fn start(&self, exe: &Path) -> std::io::Result<u32> {
        assert_eq!(Some(exe), self.exe.as_deref());
        let backups = fs::read_dir(&self.backups).map_or(0, |rd| rd.count());
        let root = self.game.join("skse64_loader.exe").exists();
        *self.seen_at_start.borrow_mut() = Some((backups, root));
        self.started.set(self.started.get() + 1);
        self.running.set(true);
        Ok(4242)
    }
    fn sleep(&self, _d: Duration) {}
}

#[test]
fn closed_steam_is_opened_before_the_launch_writes_anything() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?})");
    let f = fake_instance("steam-open");
    // The Steam copy of the game.
    write(&f.game.join("steam_api64.dll"), "steam api");
    let steam_exe = f.base.join("Fake Steam").join("steam.exe");
    write(&steam_exe, "not run");
    let (core, log) = open(&f);
    let backups = f.inst.join(r"dxmod\backups");
    let env = Rc::new(FakeSteam {
        exe: Some(steam_exe.clone()),
        running: Cell::new(false),
        reads: Cell::new(0),
        ready_after: 3,
        started: Cell::new(0),
        backups: backups.clone(),
        game: f.game.clone(),
        seen_at_start: RefCell::default(),
    });
    test_hooks::set_env(Some(env.clone()));

    core.launch("Play").unwrap();
    wait_exited(&log, 1);
    assert_eq!(env.started.get(), 1, "Steam opened once");
    assert_eq!(
        *env.seen_at_start.borrow(),
        Some((0, false)),
        "Steam was opened before the profile backup and the Root deploy"
    );
    assert_eq!(backup_dirs(&f).len(), 1, "then the launch went on");
    let steps: Vec<String> = game_states(&log)
        .iter()
        .filter_map(|v| v["step"].as_str().map(str::to_string))
        .collect();
    let opening = steps
        .iter()
        .position(|s| s == STEP_OPENING)
        .expect("step shown");
    let saving = steps
        .iter()
        .position(|s| s == "Сохранение профиля…")
        .expect("profile step");
    assert!(opening < saving, "{steps:?}");
    let dxlog = fs::read_to_string(f.base.join(r"dxmod-data\logs\dxmod.log")).unwrap();
    assert!(dxlog.contains("steam: not running; starting"), "{dxlog}");
    assert!(dxlog.contains("steam: ready after 1.0 s"), "{dxlog}");

    // Steam already runs: nothing is started.
    core.launch("Play").unwrap();
    wait_exited(&log, 2);
    assert_eq!(env.started.get(), 1);

    // Steam closed and not installed: the launch stops before writing anything.
    let missing = Rc::new(FakeSteam {
        exe: None,
        running: Cell::new(false),
        reads: Cell::new(0),
        ready_after: 1,
        started: Cell::new(0),
        backups: backups.clone(),
        game: f.game.clone(),
        seen_at_start: RefCell::default(),
    });
    test_hooks::set_env(Some(missing.clone()));
    let game_before = tree(&f.game);
    let profile_before = tree(&f.profile);
    let n_backups = backup_dirs(&f).len();
    let err = core.launch("Play").unwrap_err();
    assert_eq!(
        err.0,
        "Steam не запущен, и DXMod не нашёл его: в реестре нет пути к Steam \
         (HKCU\\Software\\Valve\\Steam). Откройте Steam сами и запустите игру снова."
    );
    assert_eq!(missing.started.get(), 0);
    assert_eq!(backup_dirs(&f).len(), n_backups, "no backup");
    assert_eq!(tree(&f.game), game_before, "no Root deploy");
    assert_eq!(tree(&f.profile), profile_before, "profile files untouched");
    assert!(!core.events.game().is_busy(), "back to idle");
    // A program that is not the game never waits for Steam.
    core.launch("Tool").unwrap();
    wait_exited(&log, 3);
    assert_eq!(missing.started.get(), 0);

    test_hooks::set_env(None);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}
