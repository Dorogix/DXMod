//! Build script: Tauri codegen, plus the runtime helpers DXMod needs next to its exe:
//!
//! * `usvfs\` with the vendored usvfs 0.5.6.1 binaries (`vendor\usvfs\0.5.6.1`);
//! * `doryx-launch.exe` (hooked helper for executables inside `mods\`), built by a nested
//!   `cargo build -p doryx-launch --release` into its own target folder
//!   (`<target>\dxmod-helpers`, so it never contends for the outer build lock).
//!
//! Both are copied into the profile folder of the current build (`target\debug`,
//! `target\release`), which is where `doryx-app.exe` lives in dev and in `tauri build`.
//! Failures only produce warnings: the app still builds, and launching reports a clear
//! error when a helper is missing. Set `DXMOD_SKIP_HELPERS=1` to skip the nested build.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    tauri_build::build();
    // Test executables get no app manifest from tauri-build. The IPC tests (`tauri::test` mock
    // runtime) pull in Win32 calls of Common Controls 6 (TaskDialogIndirect); without the
    // manifest dependency the test exe fails to start with STATUS_ENTRYPOINT_NOT_FOUND.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-tests=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-tests=/MANIFESTDEPENDENCY:type='win32' \
             name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' \
             publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }

    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let workspace = manifest.join("..").join("..");
    let usvfs_src = workspace.join("vendor").join("usvfs").join("0.5.6.1");
    let launch_crate = workspace.join("crates").join("doryx-launch");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", usvfs_src.display());
    println!(
        "cargo:rerun-if-changed={}",
        launch_crate.join("src").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        launch_crate.join("Cargo.toml").display()
    );
    println!("cargo:rerun-if-env-changed=DXMOD_SKIP_HELPERS");

    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    // OUT_DIR = <target>\<profile>\build\<pkg>-<hash>\out (classic layout) or
    // <target>\<profile>\build\<pkg>\<hash>\out (newer cargo build-dir layout).
    let Some(profile_dir) = out_dir
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
    else {
        println!("cargo:warning=cannot locate the target profile folder from OUT_DIR");
        return;
    };
    let target_dir = profile_dir
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| profile_dir.clone());
    let helpers_target = target_dir.join("dxmod-helpers");
    let helpers_bin = helpers_target.join("release");

    println!("cargo:rustc-env=DXMOD_USVFS_SOURCE={}", usvfs_src.display());
    println!(
        "cargo:rustc-env=DXMOD_HELPERS_DIR={}",
        helpers_bin.display()
    );
    // Re-run (and copy again) when a copied helper was deleted.
    println!(
        "cargo:rerun-if-changed={}",
        profile_dir.join("doryx-launch.exe").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        profile_dir.join("usvfs").join("usvfs_x64.dll").display()
    );

    // 1. usvfs binaries -> <profile>\usvfs\
    let usvfs_dst = profile_dir.join("usvfs");
    for name in [
        "usvfs_x64.dll",
        "usvfs_x86.dll",
        "usvfs_proxy_x64.exe",
        "usvfs_proxy_x86.exe",
    ] {
        if let Err(e) = copy_if_changed(&usvfs_src.join(name), &usvfs_dst.join(name)) {
            println!("cargo:warning=copying {name} failed: {e}");
        }
    }

    // 2. doryx-launch.exe (+ doryx-probe.exe for tests) via a nested cargo build.
    if std::env::var_os("DXMOD_SKIP_HELPERS").is_some() {
        return;
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.arg("build")
        .arg("--manifest-path")
        .arg(workspace.join("Cargo.toml"))
        .args(["-p", "doryx-launch", "--bins", "--release", "--offline"])
        .arg("--target-dir")
        .arg(&helpers_target);
    for var in [
        "CARGO_TARGET_DIR",
        "CARGO_BUILD_TARGET_DIR",
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTFLAGS",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CARGO_MAKEFLAGS",
        "MAKEFLAGS",
        "MFLAGS",
    ] {
        cmd.env_remove(var);
    }
    // Static CRT: the helper must start on a clean Windows without the Visual C++
    // Redistributable (no VCRUNTIME140/MSVCP140/api-ms-win-crt imports). With crt-static, `cc`
    // also builds C/C++ code with /MT. tools/package-release.sh builds the same way.
    cmd.env("CARGO_ENCODED_RUSTFLAGS", "-Ctarget-feature=+crt-static");
    match cmd.output() {
        Ok(out) if out.status.success() => {
            let src = helpers_bin.join("doryx-launch.exe");
            if let Err(e) = copy_if_changed(&src, &profile_dir.join("doryx-launch.exe")) {
                println!("cargo:warning=copying doryx-launch.exe failed: {e}");
            }
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr);
            let tail: Vec<&str> = err.lines().rev().take(8).collect();
            println!(
                "cargo:warning=building doryx-launch failed ({}); tools inside mods\\ will not start. {}",
                out.status,
                tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
            );
        }
        Err(e) => println!("cargo:warning=cannot run cargo for doryx-launch: {e}"),
    }
}

/// Copies `src` to `dst` unless `dst` already has the same size and modification time.
fn copy_if_changed(src: &Path, dst: &Path) -> std::io::Result<()> {
    let sm = std::fs::metadata(src)?;
    if let Ok(dm) = std::fs::metadata(dst)
        && dm.len() == sm.len()
        && dm.modified().ok() == sm.modified().ok()
    {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(src, dst)?;
    // Keep the source time so the next build sees the copy as unchanged.
    if let Ok(t) = sm.modified()
        && let Ok(f) = std::fs::OpenOptions::new().write(true).open(dst)
    {
        let _ = f.set_modified(t);
    }
    Ok(())
}
