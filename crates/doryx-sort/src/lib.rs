//! DXMod smart sort.
//!
//! - [`order`]: the shared core. Given the current list and "A must be above B" constraints, it
//!   finds a new order that satisfies them with as few moved items as possible, never moves
//!   locked items, explains every move and applies any subset of moves.
//! - [`mods`]: rule graph for the mod list (left pane, file priority): patches below what
//!   they patch, generator outputs last, master providers, user and builtin rules.
//! - [`plugins`]: plugin load order: "fix" style (masters, LOOT masterlist/userlist rules, user
//!   rules) and "loot" style (the full libloot order), masterlist download and cache.
//! - [`generated`]: generator outputs (Synthesis, Bashed Patch, ParallaxGen, DynDOLOD, Occlusion).
//!
//! Engines only READ the instance. Writing the new order is the caller's job (DXMod core
//! writes MO2 files with backups).

pub mod generated;
#[cfg(feature = "mods")]
pub mod mods;
pub mod order;
#[cfg(feature = "plugins")]
pub mod plugins;
mod types;

pub use types::*;
