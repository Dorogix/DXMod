//! Core data layer of DXMod (DORYX Mod Manager): reads and writes Mod Organizer 2
//! instances for Skyrim Special Edition without changing their format, so an
//! existing MO2 setup keeps working side by side.
//!
//! Typical use:
//!
//! ```no_run
//! use doryx_core::{ConflictIndex, Instance, PluginList};
//!
//! let instance = Instance::open(r"D:\Games\MyInstance")?;   // ModOrganizer.ini, game, settings
//! let profile = instance.load_profile(None)?;              // selected profile, mods + meta.ini
//! let index = ConflictIndex::for_profile(&instance, &profile); // loose-file VFS view
//! let plugins = PluginList::load(&instance, &profile, Some(&index));
//! println!("{} mods, {} plugins", profile.mods.len(), plugins.plugins.len());
//! # Ok::<(), doryx_core::Error>(())
//! ```
//!
//! Module map (see each module for the MO2 source it mirrors):
//! * [`qsettings`]: Qt `QSettings` INI reader (`ModOrganizer.ini`, `meta.ini`, ...).
//! * [`instance`], [`game`], [`executables`]: the instance, its folders and settings.
//! * [`profile`], [`modlist`], [`mods`], [`metaini`]: profiles and mods.
//! * [`pluginlists`], [`plugins`]: plugin list files and the plugin list.
//! * [`vfs`], [`walk`], [`conflicts`]: the virtual Data folder and file conflicts.
//!
//! Every public data type implements `serde::Serialize` (camelCase fields) for the
//! Tauri layer. Bad data never panics; it is reported in the returned structures.

pub mod conflicts;
pub mod error;
pub mod executables;
pub mod fsutil;
pub mod game;
pub mod instance;
pub mod metaini;
pub mod modlist;
pub mod mods;
pub mod paths;
pub mod platform;
pub mod pluginlists;
pub mod plugins;
pub mod profile;
pub mod qsettings;
pub mod text;
pub mod vfs;
pub mod walk;

pub use conflicts::{ConflictIndex, ConflictSummary, FileMeta, FileProviders, OriginStats};
pub use error::{Error, Result};
pub use executables::Executable;
pub use game::{GameInfo, GameVariant};
pub use instance::{Instance, InstancePaths, InstanceSettings};
pub use metaini::MetaIni;
pub use mods::{ModEntry, ModKind, ModListReport};
pub use plugins::{PluginEntry, PluginList, PluginProblem};
pub use profile::{LoadedProfile, ProfileSettings};
pub use vfs::{Origin, OriginId, OriginKind};
