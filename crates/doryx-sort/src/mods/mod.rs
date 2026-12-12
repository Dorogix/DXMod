//! Mod list engine: the left pane of MO2 (file priority). Row 0 = top = lowest
//! priority; the bottom row wins file conflicts.
//!
//! The engine turns the instance into "A must be above B" constraints and lets
//! [`crate::order`] find the smallest set of moves. Precision comes first: apart from
//! explicit user/builtin rules, every constraint is **conflict-driven**: it exists only
//! when the two mods really share loose files (from [`doryx_core::ConflictIndex`]), and it
//! produces a move only when the "wrong" mod currently wins those files.
//!
//! Rules (constraint `above -> below`, confidence):
//! 1. **Generator outputs win** (High). Outputs of Pandora/Nemesis/FNIS, BodySlide,
//!    DynDOLOD/TexGen/xLODGen, Synthesis, ParallaxGen/PGPatcher, Occlusion, Bashed/Smashed
//!    patches, grass cache, ESLifier... are found by name patterns and file signatures
//!    from `data/mod-rules.json`. Only the **bottom block** of outputs counts (outputs
//!    joined while fewer than max(40, n/20) normal mods separate them, plus the separators
//!    heading the block); an output kept mid-list is deliberate. A normal mod after the last
//!    output that overwrites an output goes above the block. Not reported: mods inside the
//!    block (curated), mods named as fixes/patches, maps and LOD mods over LOD outputs.
//! 2. **A patch is below what it patches.** Patch mods are found by name («patch»,
//!    «патч», «compatibility», «fix», «X for Y», «X x Y»), their targets by name matching
//!    against the other mods (see `patches.rs`). High for «patch»-like words plus an exact
//!    name, Medium otherwise (fuzzy name: head, prefix, acronym; «for»/«x» forms). General
//!    patches (USSEP, Engine Fixes...) are not patches of other mods.
//! 3. **Plugin masters** (Medium): a mod whose plugin has a master provided by another
//!    mod is below that mod. Only plugins with one normal provider count (an overridden
//!    plugin — update, translation, replacer — says nothing about dependencies).
//! 4. **User rules** (High, always, conflict or not) and **builtin rules** (High, only when
//!    the mods share files). User rules naming mods that are not in the list give Info
//!    warnings.
//!
//! Disabled mods and separators take no part in rules 1-3. Locked mods never move; a
//! locked separator locks its whole section. Items that no constraint touches are frozen
//! too, so every move is explained by a rule.
//!
//! Usage (the wiring code owns the instance, profile and conflict index):
//! ```ignore
//! let ctx = ModsContext { instance: &inst, profile: &prof, conflicts: &index,
//!                         plugins: Some(&plugins), locked: &locked, rules: &rules };
//! let out = doryx_sort::mods::preview(&ctx);           // suggest mode / preview
//! let out = doryx_sort::mods::place_new(&ctx, &new);   // auto mode, new mods only
//! let builtin = doryx_sort::mods::builtin_rules();     // read-only «Правила» tab
//! ```
//! `SortMove::from_index` is the mod's priority (= its index in `profile.mods`).

mod data;
mod engine;
mod names;
mod patches;
#[cfg(test)]
mod real_build;
#[cfg(test)]
mod tests;

use doryx_core::{ConflictIndex, Instance, LoadedProfile, PluginList};

use crate::{EngineOutput, SortRule};

/// Everything the mod engine reads. Nothing is written.
pub struct ModsContext<'a> {
    pub instance: &'a Instance,
    pub profile: &'a LoadedProfile,
    /// Conflict index built for this profile (`ConflictIndex::for_profile`).
    pub conflicts: &'a ConflictIndex,
    /// Plugin list of this profile, for master relations (rule 3); `None` skips rule 3.
    pub plugins: Option<&'a PluginList>,
    /// Locked mod folder names (case-insensitive). A locked separator locks its section.
    pub locked: &'a [String],
    /// User rules; only `kind == Mod` ones are used. Builtin rules come from the data file.
    pub rules: &'a [SortRule],
}

/// Suggested moves for the whole list (in `to_index` order) and warnings.
pub fn preview(ctx: &ModsContext) -> EngineOutput {
    engine::Engine::new(ctx).preview()
}

/// Auto mode: places `new_mods` (just installed or first seen; folder names). They go to
/// the bottom of the list, above the block of generator outputs there, and then follow the
/// High-confidence rules that involve them. Every other mod is treated as locked, so only
/// the new mods move. Returns their moves.
pub fn place_new(ctx: &ModsContext, new_mods: &[String]) -> EngineOutput {
    engine::Engine::new(ctx).place_new(new_mods)
}

/// Like [`place_new`], but each new mod starts where it already is (e.g. at the end of the
/// section an install put it in) instead of above the output block. Only High-confidence rules
/// that involve the new mods move them (a patch below its target, a new generator output to
/// the very bottom), even out of their section; otherwise they stay. Every other mod is treated
/// as locked. Returns their moves (empty when nothing has to move).
pub fn place_new_in_place(ctx: &ModsContext, new_mods: &[String]) -> EngineOutput {
    engine::Engine::new(ctx).place_new_in_place(new_mods)
}

/// Builtin rules from the data file (shown read-only in the UI «Правила» tab). They are
/// matched against mods by normalised name (case, punctuation, versions, `SE`/`RU`...).
pub fn builtin_rules() -> Vec<SortRule> {
    data::data().builtin_rules.clone()
}

/// Helpers shared with other crates (`doryx-insight`: categories and automatic sections), so
/// separator names and generator-output detection follow one set of rules.
pub mod shared {
    use super::data::data;
    use super::names::glob_words;
    use super::patches::name_info;

    /// Display name of a separator folder as the UI shows it: without `_separator` and the
    /// decorative `-_=~*.` runs (`--- ГРАФИКА ---_separator` -> `ГРАФИКА`).
    pub fn section_display(name: &str) -> String {
        super::names::section_display(name)
    }

    /// Lower-case words of a name (letters and digits; apostrophes dropped).
    pub fn words(name: &str) -> Vec<String> {
        super::names::words(name)
    }

    /// Generator whose output this mod is, as `(id, title)` (`("pandora", "Pandora")`; the
    /// generic «… Output» pattern has an empty title): name patterns first, then the file
    /// signatures (`has_file` gets Data-relative paths with `\`, e.g. `DynDOLOD.esp`).
    pub fn generator_output(
        name: &str,
        has_file: &dyn Fn(&str) -> bool,
    ) -> Option<(&'static str, &'static str)> {
        let d = data();
        let plain = name_info(name, d).plain;
        if d.not_outputs.iter().any(|g| glob_words(g, &plain)) {
            return None;
        }
        d.generators
            .iter()
            .find(|g| g.names.iter().any(|p| glob_words(p, &plain)))
            .or_else(|| d.generators.iter().find(|g| g.files.iter().any(|f| has_file(f))))
            .map(|g| (g.id.as_str(), g.title.as_str()))
    }

    /// Index in `profile.mods` of the first item of the block of generator outputs at the
    /// bottom of the list (the separators heading it included); `None` without outputs. New
    /// mods and sections go right above it, like smart sort's auto mode.
    pub fn output_block_start(ctx: &super::ModsContext) -> Option<usize> {
        super::engine::Engine::new(ctx).block_start()
    }
}
