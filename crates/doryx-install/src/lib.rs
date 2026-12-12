//! DXMod mod installer.
//!
//! - [`source`]: read access to a mod archive or an extracted folder (shared by both parts).
//! - [`plan`]: the install plan (source file -> destination inside the mod folder).
//! - [`archive`] (feature `archive`): 7z / zip / rar reading and extraction with progress,
//!   layout detection (Data root, wrapper folders, Root files), simple install plans, staging and
//!   writing the mod folder + meta.ini. MO2 list updates are done by the caller (DXMod core).
//! - [`fomod`] (feature `fomod`): FOMOD `ModuleConfig.xml` engine: steps, groups, option types,
//!   flags, conditions (file/plugin state, game version), the wizard session and the final plan.
//! - [`bspatch`] (feature `bspatch`): BSDIFF40 binary patches (Nexus collections) and the CRC-32
//!   of a file.
//!
//! Nothing here touches a profile's list files; the caller writes modlist/plugins with backups.

#[cfg(feature = "archive")]
pub mod archive;
#[cfg(feature = "bspatch")]
pub mod bspatch;
#[cfg(feature = "fomod")]
pub mod fomod;
pub mod plan;
pub mod source;
