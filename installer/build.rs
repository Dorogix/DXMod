//! Build script of `DXMod-Setup.exe`: Tauri codegen with our own application manifest.
//!
//! The manifest matters for an installer: Windows guesses that an exe named «…Setup…» without a
//! `requestedExecutionLevel` is a legacy installer and asks for administrator rights. DXMod
//! installs per user (HKCU, a folder the user can write), so it says `asInvoker` explicitly. The
//! Common Controls 6 dependency is the one tauri-build would add by itself (the dialogs need it).

fn main() {
    let manifest = include_str!("setup.manifest");
    let windows = tauri_build::WindowsAttributes::new().app_manifest(manifest);
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("tauri-build failed");

    println!("cargo:rerun-if-changed=setup.manifest");
}
