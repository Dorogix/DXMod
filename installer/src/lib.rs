//! The core of `DXMod-Setup.exe` — the DoryX installer of DXMod (`docs\notes\installer-design.md`).
//! One exe, three modes ([`setup`]): install, update, uninstall. This library has no window
//! code: the Tauri shell (`src\app`, the commands of `app\src\installer\tauri.ts`) and the packer
//! (`src\bin\pack.rs`) are thin layers over it, and its tests run without a WebView.
//!
//! * [`payload`] — the zip of `dist-release\DXMod\` appended to the exe, its trailer and hash;
//!   the packer used by `tools\package-setup.sh`.
//! * [`setup`] — the mode, the proposed folder, `setup_info`.
//! * [`check`] — `checkDir`: normalization, system folders, mod builds, write right, free space.
//! * [`install`] — all-or-nothing install / update with a rollback journal.
//! * [`uninstall`] — removal by `uninstall.json`, self-deletion after exit.
//! * [`nxm`] — on removal, the `nxm://` handler goes back to the one DXMod replaced.
//! * [`registry`], [`shortcuts`], [`env`] — the HKCU entry, the `.lnk` files and their test
//!   stand-ins (`HKCU\Software\DXModTest\<id>`, private folders; `DXMOD_SETUP_SANDBOX`).
//!
//! Runs per user (`asInvoker`), never needs administrator rights, never touches a game build.

pub mod check;
pub mod env;
pub mod install;
pub mod manifest;
pub mod model;
pub mod nxm;
pub mod paths;
pub mod payload;
pub mod registry;
pub mod setup;
pub mod shortcuts;
pub mod system;
pub mod uninstall;

#[cfg(test)]
mod testkit;
#[cfg(test)]
mod tests;
