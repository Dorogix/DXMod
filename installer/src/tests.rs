//! Scenarios on private folders with a private registry root and shortcut folders: the default
//! folder, every `checkDir` rule, install → update over it → removal with and without the data,
//! rollback on an error in the middle, cancel, refusals while DXMod runs, the mode of a run.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::check::{self, CheckCtx, DATA_MARGIN, Probe, RealProbe};
use crate::env::SetupEnv;
use crate::install::{self, Hooks, Job, Outcome};
use crate::manifest;
use crate::model::{DirCheck, InstallOptions, Installed, SetupMode, SetupProgress, SetupStage};
use crate::payload::{self, MANIFEST, Payload, UNINSTALLER};
use crate::registry;
use crate::setup;
use crate::shortcuts::{self, SHORTCUT_NAME};
use crate::system::{self, DriveKind};
use crate::testkit::*;
use crate::uninstall;

const MB: u64 = 1024 * 1024;

fn ctx<'a>(probe: &'a dyn Probe) -> CheckCtx<'a> {
    CheckCtx {
        need_bytes: 60 * MB + DATA_MARGIN,
        update_dir: None,
        installed_version: None,
        exe_names: vec!["DXMod.exe".into()],
        own_files: install::own_files(
            ["DXMod.exe", "LICENSE", "THIRD-PARTY.txt", "doryx-launch.exe", r"usvfs\usvfs_x64.dll", r"usvfs\usvfs_x86.dll"]
                .into_iter(),
        ),
        probe,
    }
}

fn check(dir: &Path) -> DirCheck {
    check::check_dir(&dir.to_string_lossy(), &ctx(&RealProbe))
}

fn problem(c: &DirCheck) -> String {
    assert!(!c.ok, "expected a refusal: {c:?}");
    c.problem.clone().unwrap()
}

// ------------------------------------------------------------------ default folder and mode

#[test]
fn the_default_folder_is_d_program_files_or_local_programs() {
    assert_eq!(setup::default_dir_for(true, None), r"D:\Program Files\DXMod");
    assert_eq!(
        setup::default_dir_for(false, Some(PathBuf::from(r"C:\Users\Аня\AppData\Local"))),
        r"C:\Users\Аня\AppData\Local\Programs\DXMod"
    );
    let real = setup::default_dir();
    if system::drive_kind('D') == DriveKind::Fixed && system::system_drive() != 'D' {
        assert_eq!(real, r"D:\Program Files\DXMod");
    } else {
        assert!(real.ends_with(r"\Programs\DXMod"), "{real}");
    }
}

#[test]
fn the_mode_follows_payload_name_argument_and_registry() {
    let setup_exe = Path::new(r"D:\Downloads\DXMod-Setup.exe");
    let none: [String; 0] = [];
    assert!(!setup::removal_asked(setup_exe, &none, true));
    assert!(setup::removal_asked(setup_exe, &none, false), "no payload");
    assert!(setup::removal_asked(Path::new(r"D:\P\DXMod\удалить dxmod.EXE"), &none, true), "the name");
    assert!(setup::removal_asked(setup_exe, &["--Uninstall".to_string()], true), "the argument");
    let inst = Installed { dir: r"D:\P\DXMod".into(), version: "0.1.0".into() };
    assert_eq!(setup::decide_mode(false, None), SetupMode::Install);
    assert_eq!(setup::decide_mode(false, Some(&inst)), SetupMode::Update);
    assert_eq!(setup::decide_mode(true, Some(&inst)), SetupMode::Uninstall);
    assert_eq!(setup::decide_mode(true, None), SetupMode::Uninstall);
}

#[test]
fn the_window_title_follows_the_mode() {
    let setup_exe = Path::new(r"D:\Downloads\DXMod-Setup.exe");
    let none: [String; 0] = [];
    let title = |exe: &Path, args: &[String], payload: bool| setup::window_title(setup::removal_asked(exe, args, payload));
    assert_eq!(title(setup_exe, &none, true), "Установка DXMod");
    assert_eq!(title(setup_exe, &none, false), "Удаление DXMod", "no payload");
    assert_eq!(title(Path::new(r"D:\P\DXMod\Удалить DXMod.exe"), &none, true), "Удаление DXMod", "the name");
    assert_eq!(title(setup_exe, &["--uninstall".to_string()], true), "Удаление DXMod", "the argument");
}

#[test]
fn webview2_is_found_on_this_pc_and_the_message_names_the_page() {
    assert!(system::webview2_version().is_some(), "Windows 11 ships WebView2");
    let text = system::no_webview2_text();
    assert!(text.contains("WebView2") && text.contains(system::WEBVIEW2_PAGE), "{text}");
    assert!(system::WEBVIEW2_PAGE.starts_with("https://developer.microsoft.com/"));
}

// ------------------------------------------------------------------ checkDir

#[test]
fn check_accepts_a_fresh_folder_and_normalizes_it() {
    let t = TestDir::new("check-ok");
    let typed = format!("  \"{}/Programs//DXMod/\"  ", t.path.display());
    let c = check::check_dir(&typed, &ctx(&RealProbe));
    assert!(c.ok, "{c:?}");
    assert_eq!(c.dir, format!(r"{}\Programs\DXMod", t.path.display()));
    assert_eq!(c.drive, format!("{}:", t.path.to_string_lossy().chars().next().unwrap().to_ascii_uppercase()));
    assert!(c.free_bytes > 0);
    assert_eq!(c.need_bytes, 60 * MB + DATA_MARGIN);
    assert_eq!((c.warning.clone(), c.running), (None, false));
    assert!(temp_names(&t.path).is_empty(), "the write probe is gone");
}

#[test]
fn check_refuses_system_folders() {
    let windows = system::system_dirs().0[0].clone();
    assert!(problem(&check(&windows.join("DXMod"))).contains("системная папка Windows"));
    let sd = system::system_drive();
    for pf in ["Program Files", "Program Files (x86)", "program files\\DXMod"] {
        let p = PathBuf::from(format!(r"{sd}:\{pf}\DXMod"));
        assert!(problem(&check(&p)).contains("права администратора"), "{pf}");
    }
}

#[test]
fn check_refuses_files_mod_builds_and_games() {
    let t = TestDir::new("check-builds");
    std::fs::write(t.join("afile"), b"x").unwrap();
    assert!(problem(&check(&t.join("afile"))).contains("это файл"));
    assert!(problem(&check(&t.join(r"afile\DXMod"))).contains("это файл"));

    write_tree(&t.join("mo2"), &[("ModOrganizer.ini", b"[General]".to_vec())]);
    let p = problem(&check(&t.join(r"mo2\tools\DXMod")));
    assert!(p.contains("внутри сборки модов") && p.contains("mo2"), "{p}");

    std::fs::create_dir_all(t.join(r"build\mods")).unwrap();
    std::fs::create_dir_all(t.join(r"build\profiles")).unwrap();
    assert!(problem(&check(&t.join(r"build\DXMod"))).contains("внутри сборки модов"));

    std::fs::create_dir_all(t.join(r"only-mods\mods")).unwrap();
    assert!(check(&t.join(r"only-mods\DXMod")).ok, "mods without profiles is not a build");

    write_tree(&t.join("game"), &[("SkyrimSE.exe", b"MZ".to_vec())]);
    assert!(problem(&check(&t.join(r"game\DXMod"))).contains("папки игры"));
}

#[test]
fn check_refuses_a_folder_without_write_right() {
    let t = TestDir::new("check-acl");
    let locked = t.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    {
        let _deny = DenyWrite::new(&locked);
        let p = problem(&check(&locked.join("DXMod")));
        assert!(p.contains("Нет права записи") && p.contains("locked"), "{p}");
        assert!(problem(&check(&locked)).contains("Нет права записи"));
    }
    assert!(check(&locked.join("DXMod")).ok, "fine again once the right is back");
}

#[test]
fn check_refuses_when_space_or_drive_is_missing() {
    let t = TestDir::new("check-space");
    let small = TestProbe { free: Some(20 * MB), drive: None };
    let mut c = ctx(&small);
    c.need_bytes = 60 * MB;
    let r = check::check_dir(&t.join("DXMod").to_string_lossy(), &c);
    let p = problem(&r);
    assert!(p.contains("не хватает места: нужно 60 МБ, свободно 20 МБ"), "{p}");
    assert_eq!(r.free_bytes, 20 * MB);

    for (kind, needle) in [
        (DriveKind::Missing, "нет на этом компьютере"),
        (DriveKind::Network, "сетевой диск"),
        (DriveKind::Optical, "CD/DVD"),
    ] {
        let probe = TestProbe { free: None, drive: Some(kind) };
        let r = check::check_dir(&t.join("DXMod").to_string_lossy(), &ctx(&probe));
        assert!(problem(&r).contains(needle), "{kind:?}");
    }
    let r = check::check_dir(r"Q:", &ctx(&RealProbe));
    assert!(problem(&r).contains("полный путь"));
    assert!(problem(&check::check_dir(r"\\nas\share\DXMod", &ctx(&RealProbe))).contains("Сетевые папки"));
}

#[test]
fn check_warns_about_a_full_folder_and_an_existing_dxmod() {
    let t = TestDir::new("check-warn");
    write_tree(&t.join("full"), &[("notes.txt", b"x".to_vec())]);
    let c = check(&t.join("full"));
    assert!(c.ok);
    assert_eq!(c.warning.as_deref(), Some("Папка не пустая — DXMod положит свои файлы рядом."));

    let m = manifest::Manifest {
        product: "DXMod".into(),
        version: "0.0.9".into(),
        files: vec!["DXMod.exe".into()],
        shortcuts: vec![],
    };
    std::fs::create_dir_all(t.join("old")).unwrap();
    std::fs::write(t.join(r"old\uninstall.json"), manifest::to_bytes(&m)).unwrap();
    let c = check(&t.join("old"));
    assert_eq!(c.warning.as_deref(), Some("Здесь уже стоит DXMod 0.0.9 — он обновится, настройки останутся."));

    // A DXMod.exe without our list is a file of unknown origin: refused like any other clash.
    write_tree(&t.join("bare"), &[("DXMod.exe", b"MZ".to_vec())]);
    assert!(problem(&check(&t.join("bare"))).contains("DXMod.exe"));

    // Update: only the installed folder.
    let installed = t.join("old").to_string_lossy().into_owned();
    let mut c = ctx(&RealProbe);
    c.update_dir = Some(&installed);
    c.installed_version = Some("0.0.9");
    assert!(check::check_dir(&installed, &c).ok);
    let other = check::check_dir(&t.join("other").to_string_lossy(), &c);
    assert!(problem(&other).contains("обновление ставится туда же"));
}

#[test]
fn check_refuses_someone_elses_files_with_our_names() {
    let t = TestDir::new("check-clash");
    // A folder of another program: a LICENSE and an uninstall.json that are not ours.
    let foreign = manifest::Manifest {
        product: "OtherApp".into(),
        version: "1.0".into(),
        files: vec!["LICENSE".into()],
        shortcuts: vec![],
    };
    write_tree(
        &t.join("other"),
        &[
            ("LICENSE", b"MIT".to_vec()),
            ("app.exe", b"MZ".to_vec()),
            ("uninstall.json", manifest::to_bytes(&foreign)),
        ],
    );
    let c = check(&t.join("other"));
    assert_eq!(
        problem(&c),
        "В папке уже есть файлы с теми же именами, что у DXMod: LICENSE, uninstall.json — выберите пустую папку \
         или папку прежней установки DXMod."
    );

    // Up to five names, then how many more; a file in a subfolder counts too.
    write_tree(
        &t.join("many"),
        &[
            ("DXMod.exe", b"MZ".to_vec()),
            ("LICENSE", b"x".to_vec()),
            ("THIRD-PARTY.txt", b"x".to_vec()),
            ("doryx-launch.exe", b"x".to_vec()),
            ("usvfs/usvfs_x64.dll", b"x".to_vec()),
            ("usvfs/usvfs_x86.dll", b"x".to_vec()),
            ("Удалить DXMod.exe", b"x".to_vec()),
        ],
    );
    let msg = problem(&check(&t.join("many")));
    assert!(
        msg.contains(r"DXMod.exe, LICENSE, THIRD-PARTY.txt, doryx-launch.exe, usvfs\usvfs_x64.dll и ещё 2 — "),
        "{msg}"
    );

    // Other names only: allowed with the usual warning.
    write_tree(&t.join("notes"), &[("readme.md", b"x".to_vec()), ("usvfs/other.dll", b"x".to_vec())]);
    let c = check(&t.join("notes"));
    assert!(c.ok, "{c:?}");
    assert_eq!(c.warning.as_deref(), Some("Папка не пустая — DXMod положит свои файлы рядом."));

    // Our own list: an update over our files, no refusal.
    let ours = manifest::Manifest {
        product: "DXMod".into(),
        version: "0.0.9".into(),
        files: vec!["DXMod.exe".into(), "LICENSE".into()],
        shortcuts: vec![],
    };
    write_tree(
        &t.join("ours"),
        &[("DXMod.exe", b"MZ".to_vec()), ("LICENSE", b"x".to_vec()), ("uninstall.json", manifest::to_bytes(&ours))],
    );
    assert!(check(&t.join("ours")).ok);

    // The folder of the update (from the registry) even without the list.
    let bare = t.join("many").to_string_lossy().into_owned();
    let mut c = ctx(&RealProbe);
    c.update_dir = Some(&bare);
    assert!(check::check_dir(&bare, &c).ok);

    // The install itself refuses too (the window could be bypassed) and touches nothing.
    let rig = Rig::new("clash-install");
    let dir = rig.dir("Other");
    write_tree(&dir, &[("LICENSE", b"MIT of another program".to_vec())]);
    let (env, p) = rig.setup("DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
    let before = tree(&dir);
    let (out, _) = run_install(&env, &p, &opts(&dir, false, false), None, &AtomicBool::new(false), &Hooks::default());
    match out {
        Outcome::Failed(why) => assert!(why.contains("LICENSE"), "{why}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert_eq!(tree(&dir), before);
}

#[test]
fn only_our_own_uninstall_json_counts() {
    let t = TestDir::new("manifest-product");
    let write = |name: &str, product: &str| {
        let m = manifest::Manifest {
            product: product.into(),
            version: "1.0".into(),
            files: vec!["LICENSE".into()],
            shortcuts: vec![],
        };
        std::fs::create_dir_all(t.join(name)).unwrap();
        std::fs::write(t.join(name).join(MANIFEST), manifest::to_bytes(&m)).unwrap();
    };
    write("ours", "DXMod");
    write("theirs", "OtherApp");
    write("lower", "dxmod");
    assert_eq!(manifest::read(&t.join("ours")).unwrap().product, "DXMod");
    for name in ["theirs", "lower"] {
        let e = manifest::read(&t.join(name)).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData, "{name}");
    }
    // No product at all is not ours either.
    std::fs::write(t.join(r"theirs\uninstall.json"), br#"{"version":"1","files":["LICENSE"]}"#).unwrap();
    assert!(manifest::read(&t.join("theirs")).is_err());
    // Removal refuses a folder whose list is someone else's, and touches nothing.
    write("theirs", "OtherApp");
    write_tree(&t.join("theirs"), &[("LICENSE", b"x".to_vec())]);
    let before = tree(&t.join("theirs"));
    let env = SetupEnv::test_root(&unique("product"), &t.join("sys"), t.join("Удалить DXMod.exe"));
    let err = uninstall::uninstall(&t.join("theirs"), &env, false).unwrap_err();
    assert!(err.contains("uninstall.json"), "{err}");
    assert_eq!(tree(&t.join("theirs")), before);
}

#[test]
fn check_sees_dxmod_running_from_the_folder() {
    let t = TestDir::new("check-running");
    let dir = t.join("DXMod");
    std::fs::create_dir_all(&dir).unwrap();
    {
        let _run = FakeRunning::start(&dir);
        let c = check(&dir);
        assert!(c.running, "{c:?}");
    }
    // The fake DXMod.exe stays as a file; nothing runs any more.
    assert!(!check(&dir).running);
}

// ------------------------------------------------------------------ install / update / remove

struct Rig {
    t: TestDir,
    reg: TestEnv,
}

impl Rig {
    fn new(tag: &str) -> Rig {
        let t = TestDir::new(tag);
        let own = t.join("DXMod-Setup.exe");
        let reg = TestEnv::new(tag, &t.join("sys"), &own);
        Rig { t, reg }
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.t.join(name)
    }

    fn setup(&self, name: &str, v: &str, files: &[(&str, Vec<u8>)]) -> (SetupEnv, Payload) {
        let (exe, p) = fake_setup(&self.t.path, name, v, files);
        (self.reg.with_exe(&exe), p)
    }

    fn desktop_lnk(&self) -> PathBuf {
        self.t.join(r"sys\Desktop").join(SHORTCUT_NAME)
    }

    fn start_lnk(&self) -> PathBuf {
        self.t.join(r"sys\Programs").join(SHORTCUT_NAME)
    }
}

fn opts(dir: &Path, desktop: bool, start: bool) -> InstallOptions {
    InstallOptions {
        dir: dir.to_string_lossy().into_owned(),
        desktop_shortcut: desktop,
        start_menu_shortcut: start,
        launch_after: true,
    }
}

/// Runs an install; returns the outcome and every progress event.
fn run_install(
    env: &SetupEnv,
    p: &Payload,
    o: &InstallOptions,
    update_dir: Option<&str>,
    cancel: &AtomicBool,
    hooks: &Hooks,
) -> (Outcome, Vec<SetupProgress>) {
    let mut events = Vec::new();
    let job = Job { payload: p, env, opts: o, update_dir, probe: &RealProbe, cancel, hooks };
    let out = install::install(&job, &mut |e| events.push(e));
    (out, events)
}

fn install_ok(env: &SetupEnv, p: &Payload, o: &InstallOptions, update_dir: Option<&str>) -> Vec<SetupProgress> {
    let (out, ev) = run_install(env, p, o, update_dir, &AtomicBool::new(false), &Hooks::default());
    assert_eq!(out, Outcome::Done(PathBuf::from(&o.dir)), "{:?}", ev.last());
    ev
}

/// Everything outside the program folder the install writes, for before/after comparisons.
/// (registry values, desktop shortcut, «Пуск» shortcut).
type Outside = (Option<Vec<(String, Vec<u8>)>>, Option<Vec<u8>>, Option<Vec<u8>>);

fn outside(rig: &Rig) -> Outside {
    let snap = registry::snapshot(&rig.reg.env).unwrap().map(|v| {
        let mut v: Vec<(String, Vec<u8>)> = v.into_iter().map(|(n, x)| (n, x.bytes.to_vec())).collect();
        v.sort();
        v
    });
    (snap, std::fs::read(rig.desktop_lnk()).ok(), std::fs::read(rig.start_lnk()).ok())
}

#[test]
fn install_then_update_then_remove_keeping_the_data() {
    let rig = Rig::new("flow");
    let dir = rig.dir(r"Programs\DXMod");
    let mut v1 = dist_files("0.1.0");
    v1.push(("old-only.dll", b"gone in 0.2.0".to_vec()));
    let (env1, p1) = rig.setup("DXMod-Setup.exe", "0.1.0", &v1);

    // Fresh: install mode, proposed folder.
    let info = setup::info(&env1, &[], Some(&p1));
    assert_eq!((info.mode, info.installed.clone()), (SetupMode::Install, None));
    assert_eq!((info.version.as_str(), info.files), ("0.1.0", 7));

    // 1. Install.
    let ev = install_ok(&env1, &p1, &opts(&dir, true, true), None);
    assert_eq!(ev.first().unwrap().stage, SetupStage::Preparing);
    let stages: Vec<SetupStage> = ev.iter().map(|e| e.stage).collect();
    for s in [SetupStage::Copying, SetupStage::Shortcuts, SetupStage::Registering] {
        assert!(stages.contains(&s), "{s:?}");
    }
    let last = ev.last().unwrap();
    assert_eq!(last.stage, SetupStage::Done);
    assert_eq!((last.files_done, last.files_total), (7, 7));
    assert_eq!((last.bytes_done, last.bytes_total), (p1.unpacked_bytes(), p1.unpacked_bytes()));
    assert!(ev.iter().any(|e| e.current.as_deref() == Some("Документы\\Прочти меня.txt")));
    assert!(ev.iter().filter(|e| e.current.as_deref() == Some("DXMod.exe")).count() >= 2, "progress inside a big file");
    for (rel, bytes) in &v1 {
        assert_eq!(&std::fs::read(dir.join(rel)).unwrap(), bytes, "{rel}");
    }
    let un = dir.join(UNINSTALLER);
    assert_eq!(std::fs::read(&un).unwrap(), fake_pe(), "the uninstaller is the setup without payload");
    assert!(payload::read_payload(&un).unwrap().is_none());
    let list = manifest::read(&dir).unwrap();
    assert_eq!(list.version, "0.1.0");
    assert_eq!(list.files.len(), 7);
    assert!(list.files.contains(&UNINSTALLER.to_string()) && list.files.contains(&"usvfs\\usvfs_x64.dll".to_string()));
    assert_eq!(list.shortcuts.len(), 2);
    for lnk in [rig.desktop_lnk(), rig.start_lnk()] {
        assert!(lnk.is_file(), "{}", lnk.display());
        assert!(shortcuts::is_ours(&lnk, &dir, None), "the link names the folder");
    }
    let env = &rig.reg.env;
    let s = |n: &str| registry::get_string(env, n);
    assert_eq!(s("DisplayName").as_deref(), Some("DXMod"));
    assert_eq!(s("DisplayVersion").as_deref(), Some("0.1.0"));
    assert_eq!(s("Publisher").as_deref(), Some("DoryX"));
    assert_eq!(s("InstallLocation"), Some(dir.to_string_lossy().into_owned()));
    assert_eq!(s("DisplayIcon"), Some(format!(r"{}\DXMod.exe", dir.display())));
    assert_eq!(s("UninstallString"), Some(format!(r#""{}\Удалить DXMod.exe""#, dir.display())));
    assert_eq!(registry::get_u32(env, "NoModify"), Some(1));
    assert_eq!(registry::get_u32(env, "NoRepair"), Some(1));
    assert_eq!(registry::get_u32(env, "EstimatedSize"), Some(p1.unpacked_bytes().div_ceil(1024) as u32));
    assert!(temp_names(&rig.t.path).is_empty(), "{:?}", temp_names(&rig.t.path));

    // The user's data and own files.
    write_tree(
        &dir,
        &[
            ("dxmod-data/settings.json", b"{\"theme\":\"night\"}".to_vec()),
            ("dxmod-data/EBWebView/Default/x.bin", vec![1u8; 100]),
            ("мои заметки.txt", "моё".as_bytes().to_vec()),
            ("usvfs/user-extra.ini", b"mine".to_vec()),
        ],
    );
    let data_before = tree(&dir.join("dxmod-data"));

    // 2. Update: a new setup finds the install.
    let mut v2 = dist_files("0.2.0");
    v2.push(("new.dll", b"new in 0.2.0".to_vec()));
    let (env2, p2) = rig.setup("DXMod-Setup-0.2.0.exe", "0.2.0", &v2);
    let info = setup::info(&env2, &[], Some(&p2));
    assert_eq!(info.mode, SetupMode::Update);
    assert_eq!(info.installed, Some(Installed { dir: dir.to_string_lossy().into_owned(), version: "0.1.0".into() }));
    assert_eq!(info.default_dir, dir.to_string_lossy());
    let installed = dir.to_string_lossy().into_owned();
    // Another folder is refused, nothing changes.
    let (out, _) = run_install(
        &env2,
        &p2,
        &opts(&rig.dir("Elsewhere"), true, true),
        Some(&installed),
        &AtomicBool::new(false),
        &Hooks::default(),
    );
    assert!(matches!(&out, Outcome::Failed(m) if m.contains("обновление ставится туда же")), "{out:?}");
    assert!(!rig.dir("Elsewhere").exists());
    // The real update, without the desktop shortcut this time.
    install_ok(&env2, &p2, &opts(&dir, false, true), Some(&installed));
    for (rel, bytes) in &v2 {
        assert_eq!(&std::fs::read(dir.join(rel)).unwrap(), bytes, "{rel}");
    }
    assert!(!dir.join("old-only.dll").exists(), "a file the new version dropped is removed");
    assert_eq!(tree(&dir.join("dxmod-data")), data_before, "dxmod-data untouched");
    assert_eq!(std::fs::read(dir.join("мои заметки.txt")).unwrap(), "моё".as_bytes());
    assert_eq!(registry::get_string(env, "DisplayVersion").as_deref(), Some("0.2.0"));
    let list = manifest::read(&dir).unwrap();
    assert_eq!(list.version, "0.2.0");
    assert!(list.files.contains(&"new.dll".to_string()) && !list.files.contains(&"old-only.dll".to_string()));
    assert_eq!(list.shortcuts.len(), 2, "the desktop shortcut of 0.1.0 is still ours");
    assert!(rig.desktop_lnk().is_file());
    assert!(temp_names(&rig.t.path).is_empty(), "{:?}", temp_names(&rig.t.path));

    // 3. The uninstaller started from the folder.
    let un_env = rig.reg.with_exe(&un);
    let info = setup::info(&un_env, &[], None);
    assert_eq!(info.mode, SetupMode::Uninstall);
    assert_eq!(info.installed.as_ref().map(|i| i.version.as_str()), Some("0.2.0"));
    assert_eq!(info.files, 7);
    let removal = uninstall::uninstall(&dir, &un_env, true).unwrap();
    assert_eq!(removal.result.removed_files, 7);
    assert!(removal.result.kept_data && removal.result.leftovers.is_empty(), "{:?}", removal.result);
    assert_eq!(removal.self_delete, Some(uninstall::SelfDelete { exe: un.clone(), dir: dir.clone() }));
    let left: Vec<String> = tree(&dir).into_keys().filter(|k| !k.starts_with("dxmod-data")).collect();
    assert_eq!(left, ["usvfs\\", "usvfs\\user-extra.ini", "Удалить DXMod.exe", "мои заметки.txt"]);
    assert_eq!(tree(&dir.join("dxmod-data")), data_before);
    assert!(!rig.desktop_lnk().exists() && !rig.start_lnk().exists());
    assert_eq!(registry::snapshot(env).unwrap().map(|v| v.len()), None, "the entry is gone");
    assert!(!dir.join(MANIFEST).exists());

    // After exit: the detached cleanup deletes the uninstaller (here run and awaited).
    let script = uninstall::cleanup_script(std::slice::from_ref(&un), &[], std::slice::from_ref(&dir)).unwrap();
    let status = uninstall::cleanup_command(&script).status().unwrap();
    assert!(status.success());
    assert!(!un.exists(), "the uninstaller deleted itself");
    assert!(dir.is_dir(), "the folder keeps the user's files and data");
}

#[test]
fn remove_without_keeping_data_leaves_nothing() {
    let rig = Rig::new("purge");
    let dir = rig.dir(r"Apps\DXMod");
    let (env, p) = rig.setup("DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
    install_ok(&env, &p, &opts(&dir, true, false), None);
    write_tree(&dir, &[("dxmod-data/settings.json", b"{}".to_vec()), ("dxmod-data/cache/a/b.bin", vec![2u8; 10])]);
    // A mod build someone put inside dxmod-data is never deleted.
    write_tree(&dir, &[("dxmod-data/my-build/ModOrganizer.ini", b"x".to_vec())]);
    // Removal started from the setup (not from the folder): no self-deletion needed.
    let removal = uninstall::uninstall(&dir, &env, false).unwrap();
    assert_eq!(removal.self_delete, None);
    assert_eq!(removal.result.removed_files, 6);
    assert!(!removal.result.kept_data);
    let build = dir.join(r"dxmod-data\my-build");
    assert_eq!(removal.result.leftovers, [build.to_string_lossy().into_owned()]);
    assert_eq!(tree(&dir).into_keys().collect::<Vec<_>>(), ["dxmod-data\\", "dxmod-data\\my-build\\", "dxmod-data\\my-build\\ModOrganizer.ini"]);
    std::fs::remove_dir_all(dir.join("dxmod-data")).unwrap();

    // Without the build: everything goes, the folder too.
    install_ok(&env, &p, &opts(&dir, false, false), None);
    write_tree(&dir, &[("dxmod-data/settings.json", b"{}".to_vec())]);
    let removal = uninstall::uninstall(&dir, &env, false).unwrap();
    assert!(removal.result.leftovers.is_empty(), "{:?}", removal.result);
    assert!(!dir.exists(), "the empty program folder is removed");
    assert!(rig.dir("Apps").is_dir(), "the folder above is not ours");
    assert!(!rig.desktop_lnk().exists());
    assert_eq!(registry::snapshot(&rig.reg.env).unwrap().map(|v| v.len()), None);
}

#[test]
fn an_error_in_the_middle_puts_everything_back() {
    let rig = Rig::new("rollback");
    let dir = rig.dir("DXMod");
    let (env1, p1) = rig.setup("v1.exe", "0.1.0", &dist_files("0.1.0"));

    // A fresh install that fails leaves no trace at all.
    let hooks = Hooks { fail_after_files: Some(3), ..Hooks::default() };
    let (out, ev) = run_install(&env1, &p1, &opts(&dir, true, true), None, &AtomicBool::new(false), &hooks);
    let Outcome::Failed(msg) = out else { panic!("{out:?}") };
    assert!(msg.contains("файл занят другой программой") && msg.contains("папка возвращена как была"), "{msg}");
    assert_eq!(ev.last().unwrap().stage, SetupStage::Failed);
    assert_eq!(ev.last().unwrap().error.as_deref(), Some(msg.as_str()));
    assert!(!dir.exists(), "the folder the setup made is gone");
    assert_eq!(outside(&rig), (None, None, None));

    // An update that fails in the middle of the copy, after shortcuts / at the registry, and on a
    // file held open by another program: each time the install is exactly as before.
    install_ok(&env1, &p1, &opts(&dir, true, true), None);
    write_tree(&dir, &[("dxmod-data/settings.json", b"{}".to_vec()), ("чужое.txt", b"x".to_vec())]);
    let before = (tree(&dir), outside(&rig));
    let mut v2 = dist_files("0.2.0");
    v2.push(("new.dll", b"n".to_vec()));
    let (env2, p2) = rig.setup("v2.exe", "0.2.0", &v2);
    let installed = dir.to_string_lossy().into_owned();
    for (case, hooks) in [
        ("copy", Hooks { fail_after_files: Some(2), ..Hooks::default() }),
        ("last file", Hooks { fail_after_files: Some(5), ..Hooks::default() }),
        ("registry", Hooks { fail_after_registry: true, ..Hooks::default() }),
    ] {
        let (out, _) = run_install(&env2, &p2, &opts(&dir, true, true), Some(&installed), &AtomicBool::new(false), &hooks);
        assert!(matches!(&out, Outcome::Failed(m) if m.contains("папка возвращена как была")), "{case}: {out:?}");
        assert_eq!((tree(&dir), outside(&rig)), before, "{case}");
    }
    {
        let _held = std::os::windows::fs::OpenOptionsExt::share_mode(
            std::fs::OpenOptions::new().read(true),
            0,
        )
        .open(dir.join("LICENSE"))
        .unwrap();
        let (out, _) = run_install(&env2, &p2, &opts(&dir, true, true), Some(&installed), &AtomicBool::new(false), &Hooks::default());
        assert!(matches!(&out, Outcome::Failed(m) if m.contains("«LICENSE»: файл занят другой программой")), "{out:?}");
    }
    assert_eq!((tree(&dir), outside(&rig)), before, "held file");
    // And the update still works afterwards.
    install_ok(&env2, &p2, &opts(&dir, true, true), Some(&installed));
    assert_eq!(registry::get_string(&rig.reg.env, "DisplayVersion").as_deref(), Some("0.2.0"));
}

#[test]
fn cancel_stops_the_copy_and_rolls_back() {
    let rig = Rig::new("cancel");
    let dir = rig.dir("DXMod");
    let (env1, p1) = rig.setup("v1.exe", "0.1.0", &dist_files("0.1.0"));
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let hooks = Hooks { after_file: Some(Box::new(move |n| if n == 2 { c2.store(true, Ordering::SeqCst) })), ..Hooks::default() };
    let (out, ev) = run_install(&env1, &p1, &opts(&dir, true, true), None, &cancel, &hooks);
    assert_eq!(out, Outcome::Cancelled);
    let last = ev.last().unwrap();
    assert_eq!((last.stage, last.error.clone()), (SetupStage::Cancelled, None));
    assert!(!dir.exists());
    assert_eq!(outside(&rig), (None, None, None));

    // Over an existing install: it stays as it was.
    install_ok(&env1, &p1, &opts(&dir, true, true), None);
    let before = (tree(&dir), outside(&rig));
    let (env2, p2) = rig.setup("v2.exe", "0.2.0", &dist_files("0.2.0"));
    cancel.store(false, Ordering::SeqCst);
    let installed = dir.to_string_lossy().into_owned();
    let (out, _) = run_install(&env2, &p2, &opts(&dir, true, true), Some(&installed), &cancel, &hooks);
    assert_eq!(out, Outcome::Cancelled);
    assert_eq!((tree(&dir), outside(&rig)), before);
}

#[test]
fn a_running_dxmod_blocks_install_and_removal() {
    let rig = Rig::new("running");
    let dir = rig.dir("DXMod");
    let (env, p) = rig.setup("DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
    install_ok(&env, &p, &opts(&dir, false, false), None);
    let list_before = manifest::read(&dir).unwrap();
    {
        let _run = FakeRunning::start(&dir);
        let installed = dir.to_string_lossy().into_owned();
        let (out, _) = run_install(&env, &p, &opts(&dir, false, false), Some(&installed), &AtomicBool::new(false), &Hooks::default());
        assert!(matches!(&out, Outcome::Failed(m) if m.contains("закройте его")), "{out:?}");
        let err = uninstall::uninstall(&dir, &env, true).unwrap_err();
        assert!(err.contains("DXMod запущен"), "{err}");
        assert_eq!(manifest::read(&dir).unwrap(), list_before, "nothing removed");
    }
    let removal = uninstall::uninstall(&dir, &env, true).unwrap();
    assert!(removal.result.leftovers.is_empty(), "{:?}", removal.result);
    assert!(!dir.exists());
}

#[test]
fn removal_needs_the_list_and_cleans_a_vanished_folder() {
    let rig = Rig::new("nolist");
    let dir = rig.dir("DXMod");
    let (env, p) = rig.setup("DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
    install_ok(&env, &p, &opts(&dir, true, false), None);
    std::fs::remove_file(dir.join(MANIFEST)).unwrap();
    let before = tree(&dir);
    let err = uninstall::uninstall(&dir, &env, false).unwrap_err();
    assert!(err.contains("uninstall.json") && err.contains("наугад"), "{err}");
    assert_eq!(tree(&dir), before, "no guessing");

    // The folder deleted by hand: the entry and the shortcut are still cleaned.
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(rig.desktop_lnk().is_file());
    // A stale entry does not make an update.
    assert_eq!(setup::info(&env, &[], Some(&p)).mode, SetupMode::Install);
    let removal = uninstall::uninstall(&dir, &env, true).unwrap();
    assert_eq!(removal.result.removed_files, 0);
    assert!(!rig.desktop_lnk().exists());
    assert_eq!(registry::snapshot(&rig.reg.env).unwrap().map(|v| v.len()), None);
}

#[test]
fn shortcuts_of_someone_else_are_left_alone() {
    let rig = Rig::new("foreign-lnk");
    let dir = rig.dir("DXMod");
    let other = rig.dir("OtherApp");
    std::fs::create_dir_all(&other).unwrap();
    // A «DXMod.lnk» on the desktop that points somewhere else.
    shortcuts::create(&[rig.desktop_lnk()], &other.join("app.exe"), &other).unwrap();
    let foreign = std::fs::read(rig.desktop_lnk()).unwrap();
    let (env, p) = rig.setup("DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
    install_ok(&env, &p, &opts(&dir, false, false), None);
    uninstall::uninstall(&dir, &env, false).unwrap();
    assert_eq!(std::fs::read(rig.desktop_lnk()).unwrap(), foreign);
    assert!(!shortcuts::is_ours(&rig.desktop_lnk(), &dir, None));
}

#[test]
fn the_cleanup_script_refuses_paths_cmd_would_misread() {
    let ok = uninstall::cleanup_script(&[PathBuf::from(r"D:\P\DXMod\Удалить DXMod.exe")], &[], &[PathBuf::from(r"D:\P\DXMod")])
        .unwrap();
    assert!(ok.starts_with("for /l %i in (1,1,40) do @(ping -n 2 127.0.0.1 >nul & del /f /q \"D:\\P\\DXMod\\Удалить DXMod.exe\""), "{ok}");
    assert!(ok.ends_with("if not exist \"D:\\P\\DXMod\\Удалить DXMod.exe\" (rmdir \"D:\\P\\DXMod\" >nul 2>&1 & exit 0))"), "{ok}");
    assert_eq!(uninstall::cleanup_script(&[PathBuf::from(r"D:\100%\x.exe")], &[], &[]), None);
    assert_eq!(uninstall::cleanup_script(&[], &[], &[PathBuf::from(r"D:\x")]), None);
}

// ------------------------------------------------------------------ nxm:// links on removal

mod nxm_links {
    use super::*;
    use crate::model::NxmOutcome;
    use crate::nxm;
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    fn hkcu() -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER)
    }

    /// A handler key the way programs write it: `<classes>\nxm` with its command and icon.
    fn set_handler(env: &SetupEnv, command: &str, icon: &str) {
        assert!(env.is_test_root());
        let base = format!(r"{}\nxm", env.classes_key);
        let (k, _) = hkcu().create_subkey(&base).unwrap();
        k.set_value("", &"URL:NXM Protocol").unwrap();
        k.set_value("URL Protocol", &"").unwrap();
        let (k, _) = hkcu().create_subkey(format!(r"{base}\DefaultIcon")).unwrap();
        k.set_value("", &icon).unwrap();
        let (k, _) = hkcu().create_subkey(format!(r"{base}\shell\open\command")).unwrap();
        k.set_value("", &command).unwrap();
    }

    /// Every key and value under `<classes>\nxm`, sorted (`None`: no key).
    fn handler_tree(env: &SetupEnv) -> Option<Vec<(String, String, Vec<u8>)>> {
        fn walk(k: &RegKey, rel: &str, out: &mut Vec<(String, String, Vec<u8>)>) {
            for v in k.enum_values() {
                let (n, x) = v.unwrap();
                out.push((rel.to_lowercase(), n, x.bytes.to_vec()));
            }
            out.push((rel.to_lowercase(), "<key>".into(), vec![]));
            for name in k.enum_keys().map(Result::unwrap).collect::<Vec<_>>() {
                let child = k.open_subkey(&name).unwrap();
                walk(&child, &format!(r"{rel}\{name}"), out);
            }
        }
        let k = hkcu().open_subkey(format!(r"{}\nxm", env.classes_key)).ok()?;
        let mut out = Vec::new();
        walk(&k, "", &mut out);
        out.sort();
        Some(out)
    }

    fn b64(bytes: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in bytes.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            for i in 0..4 {
                if i <= c.len() {
                    s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    }

    fn sz(s: &str) -> String {
        b64(&s.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect::<Vec<_>>())
    }

    /// `nxm-handler.json` exactly as the app writes it (`os_integration::HandlerRecord`), with
    /// Vortex as the previous handler (or `null`).
    fn record(dxmod_cmd: &str, vortex: Option<&str>) -> String {
        let previous = match vortex {
            None => "null".to_string(),
            Some(cmd) => format!(
                r#"{{"keys":[
                  {{"path":"","values":[{{"name":"","type":1,"data":"{}"}},{{"name":"URL Protocol","type":1,"data":"{}"}}]}},
                  {{"path":"DefaultIcon","values":[{{"name":"","type":1,"data":"{}"}}]}},
                  {{"path":"shell","values":[]}},
                  {{"path":"shell\\open","values":[]}},
                  {{"path":"shell\\open\\command","values":[{{"name":"","type":1,"data":"{}"}}]}}
                ]}}"#,
                sz("URL:NXM Protocol"),
                sz(""),
                sz(r#""C:\Vortex\Vortex.exe",0"#),
                sz(cmd)
            ),
        };
        format!(
            r#"{{"version":1,"registeredCommand":{},"previousCommand":{},"previousKey":{previous},"savedAt":"2026-12-12T10:00:00+03:00"}}"#,
            serde_json::to_string(dxmod_cmd).unwrap(),
            vortex.map(|v| serde_json::to_string(v).unwrap()).unwrap_or_else(|| "null".into())
        )
    }

    const VORTEX: &str = r#""C:\Vortex\Vortex.exe" -d "%1""#;

    fn dxmod_cmd(dir: &Path) -> String {
        format!(r#""{}\DXMod.exe" "%1""#, dir.display())
    }

    #[test]
    fn removal_gives_the_links_back_to_the_previous_handler() {
        let rig = Rig::new("nxm-restore");
        let dir = rig.dir("DXMod");
        let (env, p) = rig.setup("DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
        // Vortex had the links; DXMod saved its key and took them.
        set_handler(&env, VORTEX, r#""C:\Vortex\Vortex.exe",0"#);
        let vortex_tree = handler_tree(&env).unwrap();
        install_ok(&env, &p, &opts(&dir, false, false), None);
        assert_eq!(setup::info(&env, &[], Some(&p)).sandbox, Some(rig.t.join("sys").to_string_lossy().into_owned()));
        write_tree(&dir, &[("dxmod-data/nxm-handler.json", record(&dxmod_cmd(&dir), Some(VORTEX)).into_bytes())]);
        set_handler(&env, &dxmod_cmd(&dir), &format!(r#""{}\DXMod.exe",0"#, dir.display()));

        let removal = uninstall::uninstall(&dir, &env, false).unwrap();
        assert_eq!(removal.result.nxm, Some(NxmOutcome::Restored), "{:?}", removal.result);
        assert!(removal.result.leftovers.is_empty(), "{:?}", removal.result.leftovers);
        assert_eq!(nxm::command(&env).as_deref(), Some(VORTEX));
        assert_eq!(handler_tree(&env).unwrap(), vortex_tree, "Vortex's key exactly as it was");
        assert!(!dir.exists());
        let json = serde_json::to_value(&removal.result).unwrap();
        assert_eq!(json["nxm"], "restored");
    }

    #[test]
    fn removal_drops_dxmods_key_when_nothing_was_saved_and_keeps_the_data() {
        let rig = Rig::new("nxm-remove");
        let dir = rig.dir("DXMod");
        let (env, p) = rig.setup("DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
        install_ok(&env, &p, &opts(&dir, false, false), None);
        write_tree(
            &dir,
            &[
                ("dxmod-data/nxm-handler.json", record(&dxmod_cmd(&dir), None).into_bytes()),
                ("dxmod-data/settings.json", b"{}".to_vec()),
            ],
        );
        set_handler(&env, &dxmod_cmd(&dir), "x");
        let removal = uninstall::uninstall(&dir, &env, true).unwrap();
        assert_eq!(removal.result.nxm, Some(NxmOutcome::Removed));
        assert_eq!(handler_tree(&env), None, "DXMod's key is gone");
        assert!(dir.join(r"dxmod-data\settings.json").is_file(), "the data stays");
        assert!(!dir.join(r"dxmod-data\nxm-handler.json").exists(), "the stale record goes");
        assert_eq!(serde_json::to_value(&removal.result).unwrap()["nxm"], "removed");

        // A damaged record: nothing to restore, DXMod's key still goes.
        let dir = rig.dir("DXMod2");
        let (env, p) = rig.setup("DXMod-Setup-2.exe", "0.1.0", &dist_files("0.1.0"));
        install_ok(&env, &p, &opts(&dir, false, false), None);
        write_tree(&dir, &[("dxmod-data/nxm-handler.json", b"{ broken".to_vec())]);
        set_handler(&env, &dxmod_cmd(&dir), "x");
        assert_eq!(uninstall::uninstall(&dir, &env, false).unwrap().result.nxm, Some(NxmOutcome::Removed));
        assert_eq!(handler_tree(&env), None);
    }

    #[test]
    fn someone_elses_handler_is_left_alone() {
        let rig = Rig::new("nxm-foreign");
        let dir = rig.dir("DXMod");
        let (env, p) = rig.setup("DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
        install_ok(&env, &p, &opts(&dir, false, false), None);
        // DXMod had the links once, then Vortex took them back: the record is stale.
        write_tree(&dir, &[("dxmod-data/nxm-handler.json", record(&dxmod_cmd(&dir), Some(VORTEX)).into_bytes())]);
        set_handler(&env, VORTEX, "v");
        // An extra value of Vortex's own must survive too.
        hkcu()
            .open_subkey_with_flags(format!(r"{}\nxm", env.classes_key), winreg::enums::KEY_WRITE)
            .unwrap()
            .set_value("Vortex", &"yes")
            .unwrap();
        let before = handler_tree(&env).unwrap();
        let saved = nxm::read_saved(&dir);
        assert!(matches!(saved, nxm::Saved::Record(_)), "{saved:?}");
        assert_eq!(nxm::release(&dir, &env, &saved).unwrap(), None);
        assert_eq!(handler_tree(&env).unwrap(), before);

        // A DXMod in a folder whose name starts the same is another folder.
        let other_dir = rig.dir("DXMod-old");
        set_handler(&env, &dxmod_cmd(&other_dir), "v");
        let before = handler_tree(&env).unwrap();
        let removal = uninstall::uninstall(&dir, &env, true).unwrap();
        assert_eq!(removal.result.nxm, None);
        assert_eq!(handler_tree(&env).unwrap(), before);
        assert_eq!(serde_json::to_value(&removal.result).unwrap()["nxm"], serde_json::Value::Null);
        assert!(dir.join(r"dxmod-data\nxm-handler.json").is_file(), "not ours to tidy");

        // No handler at all: nothing happens.
        hkcu().delete_subkey_all(format!(r"{}\nxm", env.classes_key)).unwrap();
        assert_eq!(nxm::release(&dir, &env, &nxm::Saved::Nothing).unwrap(), None);
        assert_eq!(handler_tree(&env), None);
    }

    #[test]
    fn a_vanished_folder_still_frees_the_links() {
        let rig = Rig::new("nxm-vanished");
        let dir = rig.dir("DXMod");
        let (env, p) = rig.setup("DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
        install_ok(&env, &p, &opts(&dir, false, false), None);
        set_handler(&env, &dxmod_cmd(&dir), "x");
        std::fs::remove_dir_all(&dir).unwrap();
        let removal = uninstall::uninstall(&dir, &env, false).unwrap();
        assert_eq!(removal.result.nxm, Some(NxmOutcome::Removed));
        assert_eq!(handler_tree(&env), None);
    }

    #[test]
    fn a_saved_key_that_runs_the_same_folder_is_not_restored() {
        let rig = Rig::new("nxm-self");
        let dir = rig.dir("DXMod");
        let (env, p) = rig.setup("DXMod-Setup.exe", "0.1.0", &dist_files("0.1.0"));
        install_ok(&env, &p, &opts(&dir, false, false), None);
        let cmd = dxmod_cmd(&dir);
        write_tree(&dir, &[("dxmod-data/nxm-handler.json", record(&cmd, Some(&cmd)).into_bytes())]);
        set_handler(&env, &cmd, "x");
        assert_eq!(uninstall::uninstall(&dir, &env, false).unwrap().result.nxm, Some(NxmOutcome::Removed));
        assert_eq!(handler_tree(&env), None);
    }

    #[test]
    fn a_saved_key_cannot_escape_the_nxm_key() {
        let t = TestDir::new("nxm-escape");
        let env = SetupEnv::test_root(&unique("nxm-escape"), &t.join("sys"), t.join("x.exe"));
        let dir = t.join("DXMod");
        set_handler(&env, &dxmod_cmd(&dir), "x");
        let snap: nxm::KeySnapshot =
            serde_json::from_str(r#"{"keys":[{"path":"..\\..\\Evil","values":[]}]}"#).unwrap();
        let saved = nxm::Saved::Record(nxm::HandlerRecord { previous_key: Some(snap) });
        assert!(nxm::release(&dir, &env, &saved).is_err());
        assert!(hkcu().open_subkey(format!(r"{}\..\Evil", env.classes_key)).is_err());
        assert!(hkcu().open_subkey(r"Software\DXModTest\Evil").is_err());
        registry::delete_test_root(&env).unwrap();
    }
}
