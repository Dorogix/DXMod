//! «Склад без дублей» engine (design: `docs\notes\dedup-store-design.md`).
//!
//! Identical files of different mods (and inside one mod) are stored once on disk through NTFS
//! hard links, inside the instance's `mods\` folder only.
//!
//! - [`policy`]: what may be linked and why the rest is not (§4);
//! - [`scan`]: the read-only background scan with the hash cache [`index`] (§5.2);
//! - [`links`]: `links.json`, every link set DXMod made; [`journal`]: the crash-safe journal;
//! - [`ops`]: apply, split and the recovery after a power cut (§5.4, §5.5); [`check`]: the
//!   guard against in-place writes (§5.7);
//! - [`fsops`]: the Win32 operations (also DXMod's own «temp + rename» copies).
#![cfg(windows)]

pub mod check;
pub mod fsops;
pub mod hash;
pub mod index;
pub mod journal;
pub mod links;
pub mod ops;
pub mod policy;
pub mod scan;
pub mod store;

pub use policy::{Kind, Reason};
pub use store::Store;
