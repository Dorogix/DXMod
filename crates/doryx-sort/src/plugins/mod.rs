//! Plugin load order engine (feature `plugins`): LOOT (libloot 0.29) plus DXMod rules.
//!
//! Two styles (`PluginSortStyle` of the contract):
//! - [`PluginStyle::Fix`]: only real problems get moves. Constraints:
//!   - a master loads before its dependent (High);
//!   - master files (`.esm`, `.esl`, master flag) load before regular plugins, as the engine
//!     does anyway (High);
//!   - LOOT masterlist `after`/`req` metadata whose conditions hold: `after` = Medium,
//!     requirement = High; the LOOT userlist (read-only) = High;
//!   - generator outputs keep the documented pipeline order: patchers (Synthesis, Bashed,
//!     Smashed) and ParallaxGen outputs before `DynDOLOD.esp`, `DynDOLOD.esp` before
//!     `Occlusion.esp` (Medium). Everything else about generators is covered by their masters;
//!   - DXMod user rules for plugins (High).
//!
//!   LOOT groups are not used here (they would move many plugins for taste, not for bugs).
//! - [`PluginStyle::Loot`]: the full libloot sort of all enabled plugins (records loaded for
//!   overlap detection), turned into the minimum number of moves; every move is explained
//!   (masters/requirements High, masterlist `after`/groups Medium, record overlap Low).
//!
//! Locked (never moved): base game, DLC and Creation Club primaries (`Skyrim.ccc`),
//! `_ResourcePack.esl`, and plugins pinned in `lockedorder.txt`. Inactive plugins keep their
//! place; rules only concern enabled plugins.
//!
//! How plugins in ~3500 mod folders meet LOOT (no VFS): plugins are loaded by the absolute
//! path of their winning copy; `active()` comes from a scratch `plugins.txt`; file conditions
//! (`file()`, `checksum()`, `many()`, ...) are evaluated against a small "condition view":
//! a scratch folder that mirrors exactly the files the evaluated conditions mention, as the
//! virtual Data folder (game Data + enabled mods by priority + overwrite) shows them. See
//! `view.rs`. Nothing is ever written into the instance, the game folder or
//! `%LOCALAPPDATA%\Skyrim Special Edition`; libloot's load-order writers are never called.
//!
//! «Советы LOOT» ([`advice`], «Умные патчи» stage A) use the same session and view for the
//! masterlist's messages, requirements, incompatibilities and dirty data, with the enabled mods'
//! `Root\` files mapped to `../` (Root Builder). The sort does not map them: in today's
//! masterlist `../` only appears in messages and in non-plugin requirements, which it ignores.
//!
//! Network access happens only in [`update_masterlist`].

mod advice;
mod engine;
mod items;
mod loot;
mod masterlist;
mod rules;
mod view;

#[cfg(test)]
mod tests;

/// «Советы LOOT» on synthetic builds (invented masterlist, prelude and plugins).
#[cfg(test)]
mod advice_tests;

/// Research probe for «Умные патчи» (`docs\notes\smart-patches-design.md`), `#[ignore]`d.
#[cfg(test)]
mod advice_probe;

use std::path::Path;
use std::time::Instant;

use doryx_core::{Instance, LoadedProfile, PluginList};
use serde::{Deserialize, Serialize};

use crate::{Confidence, EngineOutput, ItemKind, Severity, SortRule, SortWarning, WarningKind};

pub use advice::{
    AdviceAction, AdviceCounts, AdviceGroup, AdviceInput, AdviceSeverity, LootAdvice, LootAdviceItem,
    NOTE_NO_INSTANCE, NOTE_NO_MASTERLIST, NOTE_UNREADABLE, PatchStatus, advice, plain as plain_text,
};
pub use masterlist::{
    MASTERLIST_BRANCH, MASTERLIST_URL, PRELUDE_URL, find_userlist, masterlist_dir,
};

/// `MasterlistInfo` of the contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MasterlistInfo {
    /// A LOOT masterlist is available locally.
    pub present: bool,
    /// Where it comes from (URL).
    pub source: String,
    /// ISO time (UTC) of the local copy.
    pub updated: Option<String>,
    /// Git revision of the masterlist (short SHA and commit date), if known.
    pub revision: Option<String>,
}

/// `PluginSortStyle` of the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginStyle {
    /// Smallest set of moves that fixes real problems.
    Fix,
    /// The full LOOT order (may move many plugins).
    Loot,
}

/// Everything the plugin engine reads. Nothing here is written.
pub struct PluginsContext<'a> {
    pub instance: &'a Instance,
    pub profile: &'a LoadedProfile,
    /// The profile's plugin list (load order, flags, masters, winning paths, locks).
    pub plugins: &'a PluginList,
    /// User rules; only `kind == Plugin` ones are used.
    pub rules: &'a [SortRule],
    /// DXMod data folder for LOOT: masterlist cache in `<loot_dir>\skyrimse\`, scratch
    /// folders (removed after each run). Must not be inside the instance or game folder.
    pub loot_dir: &'a Path,
}

/// Computes the suggested moves for the plugin list. `progress(fraction 0..=1, Russian text)`
/// is called regularly. Reads only; the "loot" style can take tens of seconds on 3700 plugins.
pub fn preview(
    ctx: &PluginsContext,
    style: PluginStyle,
    progress: &dyn Fn(f32, &str),
) -> Result<EngineOutput, String> {
    let start = Instant::now();
    let out = match style {
        PluginStyle::Fix => engine::fix(ctx, None, progress),
        PluginStyle::Loot => engine::loot(ctx, progress),
    }?;
    progress(1.0, &format!("Готово за {:.1} с", start.elapsed().as_secs_f64()));
    Ok(out)
}

/// Auto mode: places only `new_plugins` (names as in the list); every other plugin is treated
/// as locked for this call. Uses High and Medium "fix" constraints (masters, master/regular
/// boundary, LOOT `after`/`req`, generator pipeline, user rules) plus one auto-only rule: a
/// new regular plugin goes above generator outputs (Synthesis, DynDOLOD, Occlusion, ...),
/// which are rebuilt last. LOOT's full-sort position is NOT used: it needs every plugin's
/// records (tens of seconds) and would only add Low-confidence overlap hints.
pub fn place_new(
    ctx: &PluginsContext,
    new_plugins: &[String],
    progress: &dyn Fn(f32, &str),
) -> Result<EngineOutput, String> {
    let start = Instant::now();
    let out = engine::fix(ctx, Some(new_plugins), progress)?;
    progress(1.0, &format!("Готово за {:.1} с", start.elapsed().as_secs_f64()));
    Ok(out)
}

/// State of the local masterlist copy (no network).
pub fn masterlist_info(loot_dir: &Path) -> MasterlistInfo {
    masterlist::info(loot_dir)
}

/// Downloads the official LOOT metadata for Skyrim SE (masterlist + prelude, branch
/// [`MASTERLIST_BRANCH`]) into `<loot_dir>\skyrimse\`. The only function that uses the network.
pub fn update_masterlist(loot_dir: &Path) -> Result<MasterlistInfo, String> {
    masterlist::update(loot_dir)
}

fn warning(kind: WarningKind, severity: Severity, text: String, names: Vec<String>) -> SortWarning {
    SortWarning { kind, severity, text, names }
}

/// Keeps `SortMove.selected` consistent with the confidence after reasons were rewritten.
fn selected_for(confidence: Confidence) -> bool {
    confidence != Confidence::Low
}

const KIND: ItemKind = ItemKind::Plugin;
