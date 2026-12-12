//! DXMod mod insight: what a mod needs to work and where it belongs in the list.
//!
//! * [`requirements`]: masters, SKSE64, Address Library and known frameworks a mod needs,
//!   found from its own files and checked against the build ([`BuildView`]):
//!   `ok` / `disabled` / `missing` / `unknown`, with the providing mod and the framework's
//!   Nexus page.
//! * [`classify`]: the mod's category (`animations`, `textures`, ...) with a Russian title,
//!   confidence and reason.
//! * [`match_section`]: the existing separator for that category (Russian/English synonyms,
//!   user overrides) or a new one; [`ensure_section`] creates an MO2 separator and
//!   [`place_in_section`] puts a mod at the end of a section.
//!
//! Preflight helpers (DXMod's «Предполётная проверка»): [`skse`] (PE exports and
//! `SKSEPluginVersionData` of SKSE plugins, whether SKSE loads them), [`skselog`]
//! (`skse64.log`), [`pex`] natives, [`distr`]
//! (SPID / KID / BOS INI syntax), [`assets`] (LE / XML / empty `.hkx`, LE `.nif`).
//!
//! The INI tab: [`ini`] (a lossless INI model: parse, key-level edits, byte-exact serialize),
//! [`ini_keys`] (setting names scanned from `SkyrimSE.exe`, value types, typos) and
//! [`ini_hints`] (the checked hint dataset `data/ini-hints.json`, when present).
//!
//! «Карта клавиш»: [`keys`] (key codes, the code systems mods write keys in, the game's
//! `controlmap.txt`), [`mcm_helper`] (MCM Helper keymaps and `keybinds.json`), [`keymap_schema`]
//! (the checked key schema `data/keymap-schema.json`, when present) and [`keymap`] (conflicts,
//! free keys, the «возможно» rule).
//!
//! «Помощник установки»: [`plugin_scan`] (record walk of an archive's plugin: new / override
//! records, light class, CELL / QUST / WRLD, text language), [`versions`], [`names`] (README
//! names to installed mods, the owner's prefixes and learned sections) and [`readme`] (finder,
//! decoder, sections and items of README documents).
//!
//! «Русификатор-радар», stage A: [`ru_radar`] (text of plugins, strings tables and MCM menus in a
//! Russian game: owners, verdicts, statuses, the final-name regressions, MCM copies).
//!
//! «Карта мира конфликтов»: [`worldmap`] (who edits which exterior cell of every world, lost edits
//! by a subrecord compare, seams, the cell panel, the paper map / relief under the cells).
//!
//! «Разбор вылета», «База известных вылетов»: [`crashlog`] (the parser), [`crash_signatures`]
//! (the checked dataset `data/crash-signatures.json`), [`crash_explain`] (facts, matcher,
//! placeholders, `fixedBy`, background DLLs, same-event logs) and [`addrlib`] (the build's own
//! Address Library database, read to translate offsets into function IDs).
//!
//! Everything here only reads, except [`ensure_section`] / [`create_section_folder`] (create
//! the separator folder) and [`remove_section_folder`] (takes an unused new one away again).
//! Writing `modlist.txt` is the caller's job (DXMod core, after a profile backup).
//!
//! ```ignore
//! let files = doryx_insight::list_mod_files(&mod_dir);
//! let read = |rel: &str| doryx_insight::read_mod_file(&mod_dir, rel);
//! let build = BuildView::from_profile(&inst, &profile, &plugins, Some(index), game_version);
//! let needs = doryx_insight::requirements(&files, &read, &build);
//! let cat = doryx_insight::classify(&files, &read, meta, &name);
//! let target = doryx_insight::match_section(&cat, &sections_of(&profile.mods), &settings);
//! ```

pub mod addrlib;
pub mod assets;
pub mod bsa;
pub mod buildview;
pub mod classify;
pub mod crash_explain;
pub mod crash_signatures;
pub mod crashlog;
pub mod data;
pub mod dds;
pub mod distr;
pub mod dll;
pub mod ess;
pub mod files;
pub mod ini;
pub mod ini_hints;
pub mod ini_keys;
pub mod keymap;
pub mod keymap_schema;
pub mod keys;
pub mod mcm_helper;
pub mod names;
pub mod nexus;
pub mod nif;
pub mod papyrus_log;
pub mod pex;
pub mod regen;
pub mod plugin;
pub mod plugin_scan;
pub mod readme;
pub mod requirements;
pub mod ru_radar;
pub mod save;
pub mod sections;
pub mod skse;
pub mod skselog;
pub mod types;
pub mod versions;
pub mod worldmap;

#[cfg(test)]
mod real_build;
#[cfg(test)]
mod robust_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod world_probe;

pub use buildview::{BuildView, Presence};
pub use classify::{CATEGORIES, CategoryDef, classify};
pub use files::{ModFiles, list_mod_files, read_mod_file};
pub use requirements::{
    framework_status, requirements, requirements_declared, requirements_for_mod, requirements_in,
    requirements_observed,
};
pub use sections::{
    EnsuredSection, create_section_folder, ensure_section, match_section, place_in_section,
    plan_section, remove_section_folder, section_category, section_display, section_end,
    sections_of,
};
pub use types::{
    AutoSectionsSettings, Category, Confidence, NexusMeta, ReqStatus, Requirement, SectionMapEntry,
    SectionTarget, Severity,
};
