//! Test helpers: private folders inside the cargo target folder (never `%TEMP%` on C:), a tiny
//! fake PE image, packed fake setups, private registry roots, a fake «running DXMod».

use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::check::Probe;
use crate::env::{SetupEnv, UNINSTALL_KEY};
use crate::payload::{self, Payload};
use crate::registry;
use crate::system::DriveKind;

static N: AtomicU32 = AtomicU32::new(0);

pub fn unique(tag: &str) -> String {
    format!("{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst))
}

/// A private folder `<target>\dxmod-setup-tests\<tag>-<pid>-<n>`, removed on drop.
pub struct TestDir {
    pub path: PathBuf,
}

impl TestDir {
    pub fn new(tag: &str) -> TestDir {
        let exe = std::env::current_exe().expect("test exe");
        // <target>\debug\deps\x.exe, or <target>\debug\build\<pkg>\<hash>\out\x.exe (newer cargo).
        let target = exe
            .ancestors()
            .find(|p| p.file_name().is_some_and(|n| n == "debug" || n == "release"))
            .and_then(Path::parent)
            .expect("target folder");
        let path = target.join("dxmod-setup-tests").join(unique(tag));
        if path.exists() {
            std::fs::remove_dir_all(&path).expect("clean the old test folder");
        }
        std::fs::create_dir_all(&path).expect("make the test folder");
        TestDir { path }
    }

    pub fn join(&self, rel: impl AsRef<Path>) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// A minimal valid PE32+ image: headers (0x200) and one 0x200-byte section; nothing after it.
pub fn fake_pe() -> Vec<u8> {
    let mut b = vec![0u8; 0x400];
    b[0..2].copy_from_slice(b"MZ");
    b[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    b[0x80..0x84].copy_from_slice(b"PE\0\0");
    let coff = 0x84;
    b[coff..coff + 2].copy_from_slice(&0x8664u16.to_le_bytes());
    b[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
    b[coff + 16..coff + 18].copy_from_slice(&0xF0u16.to_le_bytes());
    b[coff + 18..coff + 20].copy_from_slice(&0x22u16.to_le_bytes());
    let opt = coff + 20;
    b[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
    b[opt + 60..opt + 64].copy_from_slice(&0x200u32.to_le_bytes());
    b[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
    let sec = opt + 0xF0;
    b[sec..sec + 8].copy_from_slice(b".text\0\0\0");
    b[sec + 8..sec + 12].copy_from_slice(&0x200u32.to_le_bytes());
    b[sec + 12..sec + 16].copy_from_slice(&0x1000u32.to_le_bytes());
    b[sec + 16..sec + 20].copy_from_slice(&0x200u32.to_le_bytes());
    b[sec + 20..sec + 24].copy_from_slice(&0x200u32.to_le_bytes());
    for (i, x) in b[0x200..].iter_mut().enumerate() {
        *x = (i % 251) as u8;
    }
    b
}

/// Offset of the security directory entry in [`fake_pe`].
pub const FAKE_PE_SECURITY_DIR: usize = 0x98 + 112 + 4 * 8;

/// Writes `files` (relative name, bytes) under `dir`.
pub fn write_tree(dir: &Path, files: &[(&str, Vec<u8>)]) {
    for (rel, bytes) in files {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
}

/// Every file and folder under `dir` (relative name → bytes; folders end with `\`).
pub fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    if !dir.exists() {
        return out;
    }
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let rel = p.strip_prefix(dir).unwrap().display().to_string();
            if p.is_dir() {
                out.insert(format!("{rel}\\"), Vec::new());
                stack.push(p);
            } else {
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

/// Names under `dir` that a setup run must never leave behind.
pub fn temp_names(dir: &Path) -> Vec<String> {
    tree(dir)
        .into_keys()
        .filter(|k| k.contains(".dxsetup-") || k.contains(".dxmod-setup-probe"))
        .collect()
}

/// A packed fake setup: `<dir>\<name>` = fake PE + a payload of `files`.
pub fn fake_setup(dir: &Path, name: &str, version: &str, files: &[(&str, Vec<u8>)]) -> (PathBuf, Payload) {
    let base = dir.join(format!("{name}.base.exe"));
    std::fs::write(&base, fake_pe()).unwrap();
    let dist = dir.join(format!("{name}.dist"));
    write_tree(&dist, files);
    let out = dir.join(name);
    payload::pack(&base, &dist, version, &out).expect("pack");
    let p = payload::read_payload(&out).expect("read").expect("payload");
    (out, p)
}

/// The usual payload of the tests, version `v` (contents depend on it).
pub fn dist_files(v: &str) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("DXMod.exe", format!("DXMod {v} ").repeat(500_000).into_bytes()),
        ("doryx-launch.exe", format!("launch {v}").into_bytes()),
        ("usvfs/usvfs_x64.dll", vec![7u8; 3000]),
        ("LICENSE", b"GPL-3.0".to_vec()),
        ("Документы/Прочти меня.txt", "Привет".as_bytes().to_vec()),
    ]
}

/// A private registry root and shortcut folders; the root is removed on drop and the real
/// `Uninstall\DXMod` must be the same as before.
pub struct TestEnv {
    pub env: SetupEnv,
    real_before: registry::Snapshot,
    real_nxm_before: Option<String>,
}

/// The real key, for reading only (snapshots before and after a test).
fn real_env() -> SetupEnv {
    SetupEnv {
        uninstall_key: UNINSTALL_KEY.into(),
        classes_key: crate::env::CLASSES_KEY.into(),
        desktop: None,
        programs: None,
        own_exe: PathBuf::new(),
        sandbox: None,
    }
}

fn values(s: &registry::Snapshot) -> Option<Vec<(String, Vec<u8>)>> {
    s.as_ref().map(|v| v.iter().map(|(n, x)| (n.clone(), x.bytes.to_vec())).collect())
}

impl TestEnv {
    pub fn new(tag: &str, sys_dir: &Path, own_exe: &Path) -> TestEnv {
        let real_before = registry::snapshot(&real_env()).expect("read the real key");
        let real_nxm_before = crate::nxm::command(&real_env());
        let env = SetupEnv::test_root(&unique(&format!("setup-{tag}")), sys_dir, own_exe.to_path_buf());
        assert!(env.is_test_root());
        TestEnv { env, real_before, real_nxm_before }
    }

    /// The same root with another own exe (the update's setup, the uninstaller).
    pub fn with_exe(&self, own_exe: &Path) -> SetupEnv {
        SetupEnv { own_exe: own_exe.to_path_buf(), ..self.env.clone() }
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        registry::delete_test_root(&self.env).expect("remove the test root");
        let after = registry::snapshot(&real_env()).expect("read the real key");
        assert_eq!(values(&after), values(&self.real_before), "the real Uninstall\\DXMod key changed");
        assert_eq!(crate::nxm::command(&real_env()), self.real_nxm_before, "the real nxm handler changed");
    }
}

/// The real system with some answers replaced.
#[derive(Default)]
pub struct TestProbe {
    pub free: Option<u64>,
    pub drive: Option<DriveKind>,
}

impl Probe for TestProbe {
    fn drive_kind(&self, letter: char) -> DriveKind {
        self.drive.unwrap_or_else(|| crate::system::drive_kind(letter))
    }
    fn free_bytes(&self, existing: &Path) -> Option<u64> {
        self.free.or_else(|| crate::system::free_bytes(existing))
    }
}

/// A process named `DXMod.exe` running from `dir` (a copy of cmd.exe waiting on its input);
/// killed on drop.
pub struct FakeRunning {
    child: Child,
}

impl FakeRunning {
    pub fn start(dir: &Path) -> FakeRunning {
        let exe = dir.join("DXMod.exe");
        let cmd = crate::system::system_dirs().0[0].join(r"System32\cmd.exe");
        std::fs::copy(&cmd, &exe).expect("copy cmd.exe");
        let child = Command::new(&exe)
            .arg("/q")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(crate::system::CREATE_NO_WINDOW)
            .spawn()
            .expect("start the fake DXMod");
        for _ in 0..100 {
            if !crate::system::running_from(dir, &["DXMod.exe".into()]).is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        FakeRunning { child }
    }
}

impl Drop for FakeRunning {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Denies «write» on `dir` to every signed-in user (icacls); undone on drop.
pub struct DenyWrite {
    dir: PathBuf,
}

impl DenyWrite {
    pub fn new(dir: &Path) -> DenyWrite {
        let ok = Command::new("icacls")
            .arg(dir)
            .args(["/deny", "*S-1-5-11:(W)"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("icacls")
            .success();
        assert!(ok, "icacls /deny failed");
        DenyWrite { dir: dir.to_path_buf() }
    }
}

impl Drop for DenyWrite {
    fn drop(&mut self) {
        let _ = Command::new("icacls")
            .arg(&self.dir)
            .args(["/remove:d", "*S-1-5-11"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}
