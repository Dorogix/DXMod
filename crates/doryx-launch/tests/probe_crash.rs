//! `doryx-probe --crash-if`: the fake game of the crash hunter's tests (no VFS needed here; the
//! hunter's end-to-end tests run it through the real VFS launch).

use std::fs;
use std::process::Command;

#[test]
fn crashes_only_when_every_file_is_visible() {
    let dir = std::env::temp_dir().join(format!("doryx-probe-crash-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.dll");
    let b = dir.join("b.esp");
    let logs = dir.join("SKSE");
    fs::write(&a, "a").unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_doryx-probe"))
            .arg("--crash-if")
            .arg(&logs)
            .arg("Culprit.dll+0001234")
            .arg(format!("{}|{}", a.display(), b.display()))
            .args(["--exit", "0"])
            .output()
            .unwrap()
    };
    let calm = run();
    assert_eq!(calm.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&calm.stdout).contains("CRASH_IF\tCulprit.dll+0001234\tfalse"));
    assert!(!logs.exists());
    fs::write(&b, "b").unwrap();
    let crash = run();
    assert_eq!(crash.status.code(), Some(0xC000_0005_u32 as i32));
    let log: Vec<_> = fs::read_dir(&logs).unwrap().flatten().collect();
    assert_eq!(log.len(), 1);
    let name = log[0].file_name().to_string_lossy().into_owned();
    assert!(
        name.starts_with("crash-") && name.ends_with(".log"),
        "{name}"
    );
    let text = fs::read_to_string(log[0].path()).unwrap();
    assert!(
        text.contains("at 0x7FF600001234 Culprit.dll+0001234"),
        "{text}"
    );

    // The same from a spec file, with spaces in the paths; no spec file = no crash.
    let spaced = dir.join("with space");
    fs::create_dir_all(&spaced).unwrap();
    fs::write(spaced.join("c d.dll"), "c").unwrap();
    let spec = dir.join("spec.txt");
    let run_spec = || {
        Command::new(env!("CARGO_BIN_EXE_doryx-probe"))
            .arg("--crash-spec")
            .arg(&spec)
            .args(["--exit", "0"])
            .output()
            .unwrap()
    };
    assert_eq!(run_spec().status.code(), Some(0), "no spec file");
    let logs2 = spaced.join("My Games");
    fs::write(
        &spec,
        format!(
            "{}
Pair.dll+0000042
{}
{}
",
            logs2.display(),
            spaced.join("c d.dll").display(),
            a.display()
        ),
    )
    .unwrap();
    assert_eq!(run_spec().status.code(), Some(0xC000_0005_u32 as i32));
    assert_eq!(fs::read_dir(&logs2).unwrap().count(), 1);
    let _ = fs::remove_dir_all(&dir);
}
