//! Tests of `os_integration`. Registry tests write only under
//! `HKCU\Software\DXModTest\<random>` (removed on drop) and assert that the real
//! `HKCU\Software\Classes\nxm` is byte-for-byte unchanged afterwards.

use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

const VORTEX: &str = r#""D:\VORTEXALL\Vortex\Vortex.exe" -d "%1""#;
const MO2: &str = r#""D:\TrueAE\TRUEAE_V54_EXT\nxmhandler.exe" "%1""#;

// ------------------------------------------------------------------ links

#[test]
fn valid_links_parse() {
    let l = parse_nxm_link(
        "nxm://skyrimspecialedition/mods/12604/files/35407?key=Ab-c_9&expires=1731600000&user_id=123",
    )
    .unwrap();
    assert_eq!(l.game, "skyrimspecialedition");
    assert_eq!((l.mod_id, l.file_id), (Some(12604), Some(35407)));
    assert_eq!(l.public(), "nxm://skyrimspecialedition/mods/12604/files/35407");
    let up = parse_nxm_link("NXM://SkyrimSpecialEdition/mods/1/files/2?key=K").unwrap();
    assert_eq!(up.url, "nxm://skyrimspecialedition/mods/1/files/2?key=K");
    let coll = parse_nxm_link("nxm://skyrimspecialedition/collections/abc/revisions/3").unwrap();
    assert_eq!((coll.mod_id, coll.file_id), (None, None));
    assert!(parse_nxm_link("nxm://skyrimspecialedition/mods/1/files/2?key=a%2Bb").is_ok());
}

#[test]
fn foreign_schemes_are_not_links() {
    for s in [
        "http://www.nexusmods.com/skyrimspecialedition/mods/1",
        "https://x",
        "file:///C:/Windows/System32/calc.exe",
        "javascript:alert(1)",
        "nxm:skyrimspecialedition/mods/1",
        "nxmx://a/b",
        r"C:\Windows\System32\calc.exe",
        "",
    ] {
        assert_eq!(parse_nxm_link(s), Err(LinkError::NotNxm), "{s}");
    }
}

#[test]
fn quotes_spaces_and_shell_characters_are_refused() {
    for (s, e) in [
        (r#"nxm://skyrimspecialedition/mods/1/files/2" --evil"#, LinkError::BadChar('"')),
        ("nxm://skyrimspecialedition/mods/1 & calc.exe", LinkError::BadChar(' ')),
        (r#""nxm://skyrimspecialedition/mods/1""#, LinkError::NotNxm),
        ("nxm://a/b'&calc", LinkError::BadChar('\'')),
        ("nxm://a/b|calc", LinkError::BadChar('|')),
        ("nxm://a/b^&calc", LinkError::BadChar('^')),
        ("nxm://a/b<x>", LinkError::BadChar('<')),
        ("nxm://a/b\tc", LinkError::BadChar('\t')),
        ("nxm://a/b\r\nc", LinkError::BadChar('\r')),
        ("nxm://a/b`c", LinkError::BadChar('`')),
        ("nxm://a/b\\c", LinkError::BadChar('\\')),
        ("nxm://a/игра", LinkError::BadChar('и')),
        ("nxm://a/b%2", LinkError::BadEscape),
        ("nxm://a/b%zz", LinkError::BadEscape),
        ("nxm:///mods/1", LinkError::BadGame),
        ("nxm://a.b/mods/1", LinkError::BadGame),
        ("nxm://", LinkError::BadGame),
    ] {
        assert_eq!(parse_nxm_link(s), Err(e), "{s}");
    }
    let long = format!("nxm://a/{}", "x".repeat(MAX_LINK_LEN));
    assert_eq!(parse_nxm_link(&long), Err(LinkError::TooLong));
    assert!(LinkError::BadChar('"').message().contains('"'));
}

#[test]
fn only_nxm_arguments_are_considered() {
    let found = nxm_args([
        "--flag",
        "nxm://skyrimspecialedition/mods/1/files/2",
        "http://x",
        "NXM://a/mods/3",
        r#""nxm://a/b c""#,
    ]);
    assert_eq!(found.len(), 3);
    assert!(found[0].is_ok() && found[1].is_ok());
    assert!(found[2].is_err());
}

// ------------------------------------------------------------------ inbox

fn link(n: u64) -> NxmLink {
    parse_nxm_link(&format!("nxm://skyrimspecialedition/mods/{n}/files/{n}?key=k")).unwrap()
}

#[test]
fn links_wait_until_dispatch_is_possible() {
    let inbox = NxmInbox::default();
    assert!(inbox.push(link(1)));
    assert!(!inbox.push(link(1)), "duplicate");
    assert!(inbox.push(link(2)));
    // Core not ready / no instance: nothing is handed over.
    assert!(inbox.drain(false, |_| panic!("must not dispatch")).is_empty());
    assert_eq!(inbox.len(), 2);
    // Download manager not available yet: the first link goes back, order kept.
    let r = inbox.drain(true, |_| Dispatch::NotYet);
    assert_eq!(r.len(), 1);
    assert_eq!(inbox.len(), 2);
    // Ready: FIFO, failures reported and dropped.
    let mut seen = Vec::new();
    let r = inbox.drain(true, |l| {
        seen.push(l.mod_id.unwrap());
        if l.mod_id == Some(2) {
            Dispatch::Failed(AppError::new("x"))
        } else {
            Dispatch::Queued
        }
    });
    assert_eq!(seen, [1, 2]);
    assert_eq!(r[1].1, Dispatch::Failed(AppError::new("x")));
    assert!(inbox.is_empty());
}

#[test]
fn a_collection_link_is_a_link_for_the_window_not_for_the_queue() {
    let c = parse_nxm_link("nxm://SkyrimSpecialEdition/collections/tckf0m/revisions/12").unwrap();
    assert!(c.is_collection());
    assert_eq!(c.public(), "nxm://skyrimspecialedition/collections/tckf0m/revisions/12");
    assert_eq!((c.mod_id, c.file_id), (None, None));
    assert!(!link(5).is_collection());
    // A collection link of any game is handed over as it is (the window says it is another game).
    assert!(parse_nxm_link("nxm://fallout4/collections/abc123/revisions/latest").unwrap().is_collection());
    let inbox = NxmInbox::default();
    inbox.push(c.clone());
    inbox.push(link(7));
    let r = inbox.drain(true, |l| if l.is_collection() { Dispatch::Collection } else { Dispatch::Queued });
    assert_eq!(r, vec![(c, Dispatch::Collection), (link(7), Dispatch::Queued)]);
}

#[test]
fn inbox_keeps_the_newest_links() {
    let inbox = NxmInbox::default();
    for n in 0..(MAX_PENDING as u64 + 3) {
        inbox.push(link(n));
    }
    assert_eq!(inbox.len(), MAX_PENDING);
    let mut first = None;
    inbox.drain(true, |l| {
        first.get_or_insert(l.mod_id);
        Dispatch::Queued
    });
    assert_eq!(first, Some(Some(3)));
}

#[test]
fn single_instance_scope_follows_the_data_dir() {
    let a = scoped_identifier("com.doryx.modmanager", Path::new(r"D:\X\data"));
    assert_eq!(a, scoped_identifier("com.doryx.modmanager", Path::new(r"d:\x\DATA\")));
    assert_ne!(a, scoped_identifier("com.doryx.modmanager", Path::new(r"D:\X\other")));
    assert!(a.starts_with("com.doryx.modmanager.data-"));
}

#[test]
fn dxmod_command_is_quoted_exe_and_arg() {
    let exe = Path::new(r"D:\Игры\DX Mod\DXMod.exe");
    assert_eq!(dxmod_command(exe), r#""D:\Игры\DX Mod\DXMod.exe" "%1""#);
    assert_eq!(
        dxmod_command(Path::new(r"\\?\D:\t\doryx-app.exe")),
        r#""D:\t\doryx-app.exe" "%1""#
    );
    assert_eq!(dxmod_key(exe).command().as_deref(), Some(dxmod_command(exe).as_str()));
}

// ------------------------------------------------------------------ registry

fn real_nxm() -> Option<KeySnapshot> {
    NxmRegistry::system()
        .read_nxm()
        .expect("read the real nxm key")
        .map(|k| k.normalized())
}

/// A private root `HKCU\Software\DXModTest\<id>`; removed on drop, then the real key must be
/// unchanged.
struct TestReg {
    base: String,
    reg: NxmRegistry,
    dir: PathBuf,
    real_before: Option<KeySnapshot>,
}

impl TestReg {
    fn new(tag: &str) -> TestReg {
        static N: AtomicU32 = AtomicU32::new(0);
        let real_before = real_nxm();
        let id = format!(
            "{tag}-{}-{}-{}",
            std::process::id(),
            crate::runtime::now_ms(),
            N.fetch_add(1, Ordering::SeqCst)
        );
        let base = format!("{TEST_ROOT_PREFIX}{id}");
        let reg = NxmRegistry::test_root(&id);
        assert!(reg.is_test_root());
        assert_eq!(reg.user_classes.path, format!(r"{base}\Classes"));
        let dir = PathBuf::from(env!("DXMOD_HELPERS_DIR"))
            .join("..")
            .join("..")
            .join("dxmod-tests")
            .join(format!("nxm-{id}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TestReg {
            base,
            reg,
            dir,
            real_before,
        }
    }

    fn handler(&self, exe: &str) -> NxmHandler {
        NxmHandler {
            reg: self.reg.clone(),
            record_path: self.dir.join(RECORD_FILE),
            exe: PathBuf::from(exe),
        }
    }

    /// Writes a key under the test root (never anywhere else).
    fn seed(&self, root: &RegPath, name: &str, key: &KeySnapshot) {
        assert!(root.path.starts_with(TEST_ROOT_PREFIX) && root.hive == Hive::CurrentUser);
        super::reg::delete_tree(root, name).unwrap();
        super::reg::write_tree(root, name, key).unwrap();
    }

    fn user_nxm(&self) -> Option<KeySnapshot> {
        self.reg.read_nxm().unwrap().map(|k| k.normalized())
    }
}

impl Drop for TestReg {
    fn drop(&mut self) {
        let root = RegPath::new(Hive::CurrentUser, self.base.clone());
        assert!(root.path.starts_with(TEST_ROOT_PREFIX));
        let _ = super::reg::delete_tree(&root, "");
        // The shared parent goes when no other test uses it (fails harmlessly otherwise).
        let _ = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .delete_subkey(TEST_ROOT_PREFIX.trim_end_matches('\\'));
        let _ = std::fs::remove_dir_all(&self.dir);
        if !std::thread::panicking() {
            assert_eq!(real_nxm(), self.real_before, "the real HKCU nxm key changed");
        }
    }
}

fn sz(name: &str, s: &str) -> ValueEntry {
    ValueEntry {
        name: name.into(),
        kind: REG_SZ_CODE,
        data: b64_encode(&sz_bytes(s)),
    }
}

fn raw(name: &str, kind: u32, bytes: &[u8]) -> ValueEntry {
    ValueEntry {
        name: name.into(),
        kind,
        data: b64_encode(bytes),
    }
}

fn entry(path: &str, values: Vec<ValueEntry>) -> KeyEntry {
    KeyEntry {
        path: path.into(),
        values,
    }
}

/// A Vortex-like key with odd extras (types, a default verb, a deep subkey).
fn previous_key() -> KeySnapshot {
    KeySnapshot {
        keys: vec![
            entry("", vec![sz("", "URL:nxm"), sz("URL Protocol", "")]),
            entry("shell", vec![sz("", "open")]),
            entry(r"shell\open", vec![]),
            entry(
                r"shell\open\command",
                vec![
                    sz("", VORTEX),
                    raw("Expand", REG_EXPAND_SZ_CODE, &sz_bytes(r"%TEMP%\x")),
                    raw("Flags", 4, &7u32.to_le_bytes()),
                ],
            ),
            entry("Custom", vec![]),
            entry(r"Custom\Deep", vec![raw("Multi", 7, &sz_bytes("a\0b\0"))]),
        ],
    }
}

fn command_key(cmd: &str) -> KeySnapshot {
    KeySnapshot {
        keys: vec![
            entry("", vec![sz("URL Protocol", "")]),
            entry(r"shell\open\command", vec![sz("", cmd)]),
        ],
    }
}

const EXE_A: &str = r"D:\DX Mod\A\doryx-app.exe";
const EXE_B: &str = r"D:\DX Mod\B\DXMod.exe";

#[test]
fn enable_then_disable_restores_the_previous_key_exactly() {
    let t = TestReg::new("roundtrip");
    let previous = previous_key();
    t.seed(&t.reg.user_classes, NXM, &previous);
    let h = t.handler(EXE_A);
    let s0 = h.state().unwrap();
    assert!(!s0.registered);
    assert_eq!(s0.current_command.as_deref(), Some(VORTEX));
    assert_eq!(s0.previous_command, None);
    assert_eq!(s0.dxmod_command, dxmod_command(Path::new(EXE_A)));
    assert_eq!(t.user_nxm(), Some(previous.normalized()), "state() must not write");

    let (s1, changed) = h.set(true, None).unwrap();
    assert!(changed && s1.registered);
    assert_eq!(s1.current_command, Some(s1.dxmod_command.clone()));
    assert_eq!(s1.previous_command.as_deref(), Some(VORTEX));
    assert_eq!(t.user_nxm(), Some(dxmod_key(Path::new(EXE_A)).normalized()));
    let rec = h.load_record().unwrap().unwrap();
    assert_eq!(rec.previous_key.unwrap().normalized(), previous.normalized());

    // Again: no change, the saved previous key is never replaced by DXMod's own.
    let (s2, changed) = h.set(true, None).unwrap();
    assert!(!changed);
    assert_eq!(s2, s1);

    let (s3, changed) = h.set(false, None).unwrap();
    assert!(changed && !s3.registered);
    assert_eq!(s3.current_command.as_deref(), Some(VORTEX));
    assert_eq!(t.user_nxm(), Some(previous.normalized()));
    assert!(!h.record_path.exists());
    assert!(!h.set(false, None).unwrap().1);
}

#[test]
fn without_a_previous_key_disable_removes_dxmods_key() {
    let t = TestReg::new("empty");
    let h = t.handler(EXE_A);
    assert_eq!(h.state().unwrap().current_command, None);
    let (s, _) = h.set(true, None).unwrap();
    assert!(s.registered && s.previous_command.is_none());
    h.set(false, None).unwrap();
    assert_eq!(t.user_nxm(), None);
}

#[test]
fn machine_key_and_user_choice_are_reported() {
    let t = TestReg::new("override");
    t.seed(&t.reg.machine_classes, NXM, &command_key(MO2));
    let h = t.handler(EXE_A);
    let s = h.state().unwrap();
    assert_eq!(s.current_command.as_deref(), Some(MO2));
    assert_eq!(s.machine_command.as_deref(), Some(MO2));
    assert!(s.override_warning.is_none());
    // HKCU wins over HKLM; off brings HKLM's handler back.
    let (s, _) = h.set(true, None).unwrap();
    assert_eq!(s.current_command, Some(s.dxmod_command.clone()));
    assert_eq!(s.previous_command.as_deref(), Some(MO2));
    // A UserChoice naming another ProgId wins over HKCU.
    t.seed(&t.reg.user_classes, "Foo.Handler", &command_key(VORTEX));
    t.seed(
        &t.reg.url_associations,
        r"nxm\UserChoice",
        &KeySnapshot {
            keys: vec![entry("", vec![sz("ProgId", "Foo.Handler")])],
        },
    );
    let s = h.state().unwrap();
    assert!(s.registered);
    assert_eq!(s.current_command.as_deref(), Some(VORTEX));
    assert_eq!(s.user_choice_prog_id.as_deref(), Some("Foo.Handler"));
    assert!(s.override_warning.unwrap().contains("Foo.Handler"));
    h.set(false, None).unwrap();
    assert_eq!(t.user_nxm().map(|k| k.command()), None);
}

#[test]
fn foreign_takeover_and_moved_exe_and_damaged_record() {
    let t = TestReg::new("misc");
    t.seed(&t.reg.user_classes, NXM, &previous_key());
    let a = t.handler(EXE_A);
    a.set(true, None).unwrap();
    // Exe moved: still recognised, re-pointed, previous kept.
    let b = t.handler(EXE_B);
    assert!(b.state().unwrap().registered);
    let (s, changed) = b.set(true, None).unwrap();
    assert!(changed);
    assert_eq!(s.current_command, Some(dxmod_command(Path::new(EXE_B))));
    assert_eq!(s.previous_command.as_deref(), Some(VORTEX));
    // Damaged record: off is refused, the key stays DXMod's.
    let good = std::fs::read(&b.record_path).unwrap();
    std::fs::write(&b.record_path, "{ broken").unwrap();
    assert!(b.set(false, None).unwrap_err().to_string().contains("повреждён"));
    assert!(b.state().unwrap().registered);
    std::fs::write(&b.record_path, good).unwrap();
    // Another program took nxm over: off leaves it alone and forgets the stale record.
    t.seed(&t.reg.user_classes, NXM, &command_key(MO2));
    assert!(!b.state().unwrap().registered);
    assert!(!b.set(false, None).unwrap().1);
    assert_eq!(t.user_nxm().unwrap().command().as_deref(), Some(MO2));
    assert!(!b.record_path.exists());
}

#[test]
fn real_registry_is_only_read() {
    let before = real_nxm();
    let real = NxmHandler {
        reg: NxmRegistry::system(),
        record_path: PathBuf::from(r"Z:\no\such\nxm-handler.json"),
        exe: PathBuf::from(EXE_A),
    };
    let s = real.state().unwrap();
    println!("real nxm handler: {s:?}");
    // No write to the real key: not without the user's command, and not from a test run
    // even with one (this is a test build and a cargo test binary).
    assert!(NxmRegistry::system().check_writable(None).is_err());
    let e = NxmRegistry::system()
        .check_writable(Some(UserCommand::from_ui()))
        .unwrap_err();
    assert!(e.to_string().contains("Тестовый запуск"), "{e}");
    assert!(real.set(true, Some(UserCommand::from_ui())).is_err());
    assert!(real.set(false, None).is_err());
    assert!(NxmRegistry::system().replace_nxm(None, Some(UserCommand::from_ui())).is_err());
    assert!(is_test_or_qa_run());
    assert_eq!(real_nxm(), before);
}

#[test]
fn tests_and_qa_runs_get_their_own_root() {
    // This test process: a test root, never the real classes.
    let mine = NxmRegistry::for_process();
    assert!(mine.is_test_root(), "{mine:?}");
    assert_ne!(mine, NxmRegistry::system());
    // The choice itself.
    let qa = registry_for(Some("e2e run#1"), None, false);
    assert_eq!(qa.user_classes.path, r"Software\DXModTest\e2erun1\Classes");
    assert!(registry_for(Some(r"..\..\Classes"), None, false).is_test_root());
    assert_eq!(registry_for(Some(""), None, false).user_classes.path, r"Software\DXModTest\qa\Classes");
    let data = registry_for(None, Some(Path::new(r"D:\QA\data")), false);
    assert!(data.is_test_root() && data.user_classes.path.starts_with(r"Software\DXModTest\data-"), "{data:?}");
    assert_eq!(data, registry_for(None, Some(Path::new(r"d:\qa\DATA\")), false));
    assert!(registry_for(None, None, true).is_test_root());
    // Only the normal app (no test env, not a test binary) uses the real locations.
    assert_eq!(registry_for(None, None, false), NxmRegistry::system());
    // Any other location is refused even with the user's command.
    let other = NxmRegistry {
        user_classes: RegPath::new(Hive::CurrentUser, r"Software\Other\Classes"),
        ..NxmRegistry::system()
    };
    assert!(!other.is_test_root());
    assert!(other.check_writable(Some(UserCommand::from_ui())).is_err());
    // A test root that only looks like one is not.
    let sneaky = NxmRegistry {
        user_classes: RegPath::new(Hive::CurrentUser, r"Software\DXModTest\x\\..\Classes"),
        ..NxmRegistry::test_root("x")
    };
    assert!(!sneaky.is_test_root());
    let hklm = NxmRegistry {
        user_classes: RegPath::new(Hive::LocalMachine, r"Software\DXModTest\x\Classes"),
        ..NxmRegistry::test_root("x")
    };
    assert!(!hklm.is_test_root());
    assert!(NxmRegistry::test_root("x").check_writable(None).is_ok());
    // Cargo test binaries are recognised in both layouts, the app is not.
    assert!(is_test_binary(Path::new(r"D:\t\debug\deps\doryx_app_lib-0123456789abcdef.exe")));
    assert!(is_test_binary(Path::new(r"D:\t\debug\build\doryx-app\0a1b\out\e2e-fedcba9876543210.exe")));
    assert!(!is_test_binary(Path::new(r"D:\t\debug\doryx-app.exe")));
    assert!(!is_test_binary(Path::new(r"D:\Games\DXMod\DXMod.exe")));
}
