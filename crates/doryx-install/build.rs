//! Build script: `doryx-unrar.exe`, the RAR helper `archive::rar` starts as a separate process
//! (the UnRAR licence is not GPL-compatible, so this crate never links UnRAR).
//!
//! With the `archive` feature, a nested `cargo build -p doryx-unrar --release` builds it into
//! `<target>\dxmod-helpers` (the folder the app's build script uses for `doryx-launch`, so it
//! never contends for the outer build lock) and copies it into the profile folder of the current
//! build (`target\debug`, `target\release`), next to `doryx-app.exe`. `DXMOD_UNRAR_BUILT` (the
//! nested build's exe) is how tests and debug builds find it wherever their exe lives.
//! Failures only produce warnings: RAR archives then report the missing helper. Set
//! `DXMOD_SKIP_HELPERS=1` to skip the nested build.

use std::path::{Path, PathBuf};
use std::process::Command;

const EXE: &str = "doryx-unrar.exe";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=DXMOD_SKIP_HELPERS");
    if std::env::var_os("CARGO_FEATURE_ARCHIVE").is_none() {
        return;
    }
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let workspace = manifest.join("..").join("..");
    let unrar_crate = workspace.join("crates").join("doryx-unrar");
    println!("cargo:rerun-if-changed={}", unrar_crate.join("src").display());
    println!("cargo:rerun-if-changed={}", unrar_crate.join("Cargo.toml").display());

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
    let built = helpers_target.join("release").join(EXE);
    println!("cargo:rustc-env=DXMOD_UNRAR_BUILT={}", built.display());
    // Re-run (and copy again) when the copied helper was deleted.
    println!("cargo:rerun-if-changed={}", profile_dir.join(EXE).display());

    if std::env::var_os("DXMOD_SKIP_HELPERS").is_some() {
        return;
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.arg("build")
        .arg("--manifest-path")
        .arg(workspace.join("Cargo.toml"))
        .args(["-p", "doryx-unrar", "--bins", "--release", "--offline"])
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
            if let Err(e) = copy_if_changed(&built, &profile_dir.join(EXE)) {
                println!("cargo:warning=copying {EXE} failed: {e}");
            }
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr);
            let tail: Vec<&str> = err.lines().rev().take(8).collect();
            println!(
                "cargo:warning=building doryx-unrar failed ({}); RAR archives will not open. {}",
                out.status,
                tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
            );
        }
        Err(e) => println!("cargo:warning=cannot run cargo for doryx-unrar: {e}"),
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
