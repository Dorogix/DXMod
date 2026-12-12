//! Where a try-on set goes in a profile's lists (design §3.2 items 2–4, §6.1): a pure function
//! of a `LoadedProfile` (nothing is written), shared by the plan, the start (the try-on lists)
//! and «Оставить» (the real lists, computed again on the CURRENT profile).
//!
//! - Installed mods of the set are enabled (tried, requirements) or disabled («вместо») where
//!   they are: the owner's chosen spot.
//! - A staged archive mod goes where `installMod` with automatic sections would put it: the end
//!   of its section when that section exists (then only High rules may move it), otherwise
//!   `doryx_sort::mods::place_new` (above the generator outputs). A missing section is created
//!   in the list only when asked (the keep, like an install); the try-on never creates one.
//! - «Безопасное обновление» part 4: a staged new version of an installed mod (`NewMod.replaces`)
//!   goes right above that mod, which is turned off; its plugins keep the old ones' places (the
//!   same names are in the lists already) and a plugin renamed by its stem (X.esp → X.esl / X.esm)
//!   takes the old one's place and state ([`crate::install::rename_in_place`]: a new master after
//!   the last master). No sort engine moves it.
//! - Plugins that appear in the list (of the enabled set) are activated and placed by
//!   `doryx_sort::plugins::place_new` («fix» rules), the locks re-applied, as an install with
//!   «включить» does (`install.rs`, `compute_placement`).

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use doryx_core::metaini::MetaIni;
use doryx_core::text::{eq_fold, fold_case};
use doryx_core::vfs::{profile_origins, walk_options};
use doryx_core::{ConflictIndex, Instance, LoadedProfile, ModEntry, ModKind, PluginList};
use doryx_sort::SortRule;
use doryx_sort::mods::{self as sort_mods, ModsContext};
use doryx_sort::plugins::{self as sort_plugins, PluginsContext};

use crate::install::apply_to;

/// A mod folder new to the list (a staged archive mod, or the keep's folder in `mods\`).
#[derive(Debug, Clone)]
pub struct NewMod {
    pub name: String,
    pub dir: PathBuf,
    /// The automatic section's display name (`None` = no section: `place_new`).
    pub section: Option<String>,
    /// Create the section when it is not in the list (the keep, like an install).
    pub create_section: bool,
    /// Part 4: the installed mod this folder is a new version of (it takes that mod's place,
    /// the mod is turned off).
    pub replaces: Option<String>,
}

/// What to do to a profile.
#[derive(Debug, Clone, Default)]
pub struct SetSpec {
    /// Installed mods to enable (the tried mod, requirements).
    pub enable: Vec<String>,
    /// Enabled mods to disable («вместо»).
    pub disable: Vec<String>,
    pub new_mod: Option<NewMod>,
}

/// The lists after the set.
#[derive(Debug, Clone)]
pub struct Placed {
    pub mods: Vec<ModEntry>,
    pub plugins: PluginList,
    /// Plugins that appeared and were activated.
    pub new_plugins: Vec<String>,
    /// Russian placement of the new mod (`None` without one).
    pub placement: Option<String>,
    /// The section the new mod went to.
    pub section: Option<String>,
    /// The separator folder this placement created in the list (`create_section`).
    pub created_section: Option<String>,
    /// Part 4: plugins of the replaced mod the new version ships under another extension.
    pub renames: Vec<crate::install::PluginRename>,
}

/// The `ModEntry` of a mod folder that is not in the list yet.
pub fn entry_of(name: &str, dir: &Path, priority: u32) -> ModEntry {
    let meta = std::fs::read(dir.join("meta.ini")).ok().map(|d| MetaIni::parse(&d));
    ModEntry {
        name: name.to_string(),
        display_name: name.to_string(),
        kind: ModKind::Regular,
        is_separator: false,
        priority,
        enabled: true,
        path: Some(dir.to_path_buf()),
        reference_file: None,
        in_modlist: true,
        meta,
        meta_error: None,
    }
}

fn renumber(mods: &mut [ModEntry]) {
    for (i, m) in mods.iter_mut().enumerate() {
        m.priority = i as u32;
    }
}

/// Applies `spec` to `profile` (see the module docs). `base_plugins`: the folded names of the
/// plugins of the list the set starts from (new ones are those not there).
///
/// Panics of the sort engines are caught only where panics unwind (debug builds, tests): the
/// release build has `panic = "abort"`, so there a panic ends DXMod. Every caller is covered by
/// the journal: the plan writes nothing, a start in `preparing` is removed at the next open, and
/// a keep counts each placement before it (`keepAttempts`, kept on the way back to «решите»):
/// after two placements that never returned it places
/// with `engines: false` (no sort engine at all: a new mod goes into its section or to the end
/// of the list, new plugins to the end; the plugin locks are applied either way), so a panic
/// that repeats can never stop DXMod from opening.
#[allow(clippy::too_many_arguments)]
pub fn place_set(
    instance: &Instance,
    mut profile: LoadedProfile,
    base_plugins: &HashSet<String>,
    spec: &SetSpec,
    rules: &[SortRule],
    locked: &[String],
    loot_dir: &Path,
    log: &dyn Fn(&str),
    engines: bool,
) -> Placed {
    let on: HashSet<String> = spec.enable.iter().map(|n| fold_case(n).into_owned()).collect();
    let off: HashSet<String> = spec.disable.iter().map(|n| fold_case(n).into_owned()).collect();
    // Part 4: the plugins of the list before the set, with the replaced mod's own ones marked.
    let replaces = spec.new_mod.as_ref().and_then(|n| n.replaces.clone());
    let old_rows: Vec<crate::install::OldPlugin> = match &replaces {
        Some(old) => PluginList::load(instance, &profile, None)
            .plugins
            .iter()
            .map(|p| crate::install::OldPlugin { name: p.name.clone(), active: p.active, ours: eq_fold(&p.origin_name, old) })
            .collect(),
        None => Vec::new(),
    };
    for m in &mut profile.mods {
        if m.kind != ModKind::Regular {
            continue;
        }
        let k = fold_case(&m.name);
        if on.contains(k.as_ref()) {
            m.enabled = true;
        } else if off.contains(k.as_ref()) {
            m.enabled = false;
        }
    }
    let mut placement = None;
    let mut section_name = None;
    let mut created_section = None;
    // Part 4: the new version right above the installed one, which is turned off.
    let old_at = replaces.as_deref().and_then(|old| profile.mods.iter().position(|m| eq_fold(&m.name, old) && m.kind == ModKind::Regular));
    if let (Some(nm), Some(at)) = (&spec.new_mod, old_at)
        && !profile.mods.iter().any(|m| eq_fold(&m.name, &nm.name))
    {
        profile.mods[at].enabled = false;
        placement = Some(format!("На месте «{}»", profile.mods[at].display_name));
        profile.mods.insert(at + 1, entry_of(&nm.name, &nm.dir, (at + 1) as u32));
        renumber(&mut profile.mods);
    } else if let Some(nm) = &spec.new_mod
        && !profile.mods.iter().any(|m| eq_fold(&m.name, &nm.name))
    {
        // The output block at the bottom (sections and new mods go above it).
        let index = ConflictIndex::build(profile_origins(instance, &profile), &walk_options(instance));
        let block = if !engines {
            None
        } else {
            let plugins = PluginList::load(instance, &profile, Some(&index));
            let ctx = ModsContext {
                instance,
                profile: &profile,
                conflicts: &index,
                plugins: Some(&plugins),
                locked,
                rules,
            };
            catch_unwind(AssertUnwindSafe(|| sort_mods::shared::output_block_start(&ctx))).ok().flatten()
        };
        let mut in_section = false;
        if let Some(sec) = &nm.section {
            let found = profile.mods.iter().position(|m| {
                m.is_separator
                    && (eq_fold(&doryx_insight::sections::section_display(&m.name), sec)
                        || eq_fold(&m.name, &format!("{sec}_separator")))
            });
            let at_sep = match found {
                Some(i) => Some(i),
                None if nm.create_section => {
                    match doryx_insight::sections::plan_section(&instance.paths.mods, &mut profile.mods, sec, block) {
                        Ok(made) => {
                            if made.created {
                                created_section = Some(made.folder.clone());
                            }
                            Some(made.index)
                        }
                        Err(e) => {
                            log(&format!("try-on: section «{sec}» not used: {e}"));
                            None
                        }
                    }
                }
                None => None,
            };
            if let Some(i) = at_sep {
                // `plan_section` may have inserted above the block: its index moved by one.
                let block = block.map(|b| if created_section.is_some() && b >= i { b + 1 } else { b });
                let at = doryx_insight::sections::section_end(&profile.mods, i, block);
                profile.mods.insert(at, entry_of(&nm.name, &nm.dir, at as u32));
                renumber(&mut profile.mods);
                in_section = true;
                section_name = Some(doryx_insight::sections::section_display(&profile.mods[i].name));
            }
        }
        if !in_section {
            let end = profile.mods.iter().position(|m| m.kind == ModKind::Backup).unwrap_or(profile.mods.len());
            profile.mods.insert(end, entry_of(&nm.name, &nm.dir, end as u32));
            renumber(&mut profile.mods);
        }
        let key = fold_case(&nm.name).into_owned();
        let index = ConflictIndex::build(profile_origins(instance, &profile), &walk_options(instance));
        let plugins = PluginList::load(instance, &profile, Some(&index));
        let ctx = ModsContext {
            instance,
            profile: &profile,
            conflicts: &index,
            plugins: Some(&plugins),
            locked,
            rules,
        };
        let new = std::slice::from_ref(&nm.name);
        let out = if !engines {
            Err(Box::new("engines off") as Box<dyn std::any::Any + Send>)
        } else {
            catch_unwind(AssertUnwindSafe(|| {
                if in_section {
                    sort_mods::place_new_in_place(&ctx, new)
                } else {
                    sort_mods::place_new(&ctx, new)
                }
            }))
        };
        let mut moved: Option<Vec<ModEntry>> = None;
        match out {
            Ok(out) => {
                let mv = out.moves.iter().find(|m| fold_case(&m.name) == key);
                if let Some(m) = mv {
                    let after = m
                        .after
                        .as_deref()
                        .and_then(|a| profile.mods.iter().find(|x| x.name == a))
                        .map(|x| x.display_name.clone());
                    placement = Some(match (in_section, after) {
                        (true, Some(a)) => format!("Раздел «{}», затем ниже «{a}»: {}", section_name.clone().unwrap_or_default(), m.reason),
                        (_, Some(a)) => format!("После «{a}»: {}", m.reason),
                        (_, None) => format!("В начало списка: {}", m.reason),
                    });
                }
                moved = apply_to(&profile.mods, |m| m.name.as_str(), &out.moves);
            }
            Err(_) if !engines => log("try-on: placed without the sort engines"),
            Err(_) => log("try-on: the mod engine panicked; the mod stays where it was put"),
        }
        drop(plugins);
        drop(index);
        if let Some(mods) = moved {
            profile.mods = mods;
        }
        if placement.is_none() {
            let at = profile.mods.iter().position(|m| fold_case(&m.name) == key).unwrap_or(0);
            let prev = at.checked_sub(1).and_then(|i| profile.mods.get(i)).map(|m| m.display_name.clone());
            placement = Some(match (&section_name, prev) {
                (Some(s), Some(p)) => format!("Раздел «{s}», после «{p}»"),
                (Some(s), None) => format!("Раздел «{s}»"),
                (None, Some(p)) => format!("После «{p}»"),
                (None, None) => "В начало списка".to_string(),
            });
        }
    }
    // Backups last, priorities renumbered.
    let (mut mods, backups): (Vec<ModEntry>, Vec<ModEntry>) =
        std::mem::take(&mut profile.mods).into_iter().partition(|m| m.kind != ModKind::Backup);
    mods.extend(backups);
    renumber(&mut mods);
    profile.mods = mods;

    // Plugins of the set that appeared: activated and placed.
    let mut plugins = PluginList::load(instance, &profile, None);
    let set_dirs: Vec<PathBuf> = profile
        .mods
        .iter()
        .filter(|m| {
            let k = fold_case(&m.name);
            on.contains(k.as_ref()) || spec.new_mod.as_ref().is_some_and(|n| eq_fold(&n.name, &m.name))
        })
        .filter_map(|m| m.path.clone())
        .collect();
    let from_set = |p: &doryx_core::plugins::PluginEntry| set_dirs.iter().any(|d| p.path.parent().is_some_and(|pp| crate::launch::same_dir(pp, d)));
    // Part 4: a plugin of the replaced mod renamed by the new version keeps its place and state.
    let renames = match (&spec.new_mod, old_at) {
        (Some(nm), Some(_)) => crate::install::rename_in_place(&mut plugins, &old_rows, &root_plugins(&nm.dir), base_plugins),
        _ => Vec::new(),
    };
    let renamed: HashSet<String> = renames.iter().map(|r| fold_case(&r.to).into_owned()).collect();
    let new_plugins: Vec<String> = plugins
        .plugins
        .iter()
        .filter(|p| !base_plugins.contains(fold_case(&p.name).as_ref()) && from_set(p))
        .filter(|p| !renamed.contains(fold_case(&p.name).as_ref()))
        .map(|p| p.name.clone())
        .collect();
    if !new_plugins.is_empty() {
        let wanted: HashSet<String> = new_plugins.iter().map(|n| fold_case(n).into_owned()).collect();
        for p in &mut plugins.plugins {
            if wanted.contains(fold_case(&p.name).as_ref()) && !p.force_loaded {
                p.active = true;
            }
        }
        plugins.refresh();
        let ctx = PluginsContext {
            instance,
            profile: &profile,
            plugins: &plugins,
            rules,
            loot_dir,
        };
        let out = if engines {
            catch_unwind(AssertUnwindSafe(|| sort_plugins::place_new(&ctx, &new_plugins, &|_, _| {})))
        } else {
            Ok(Err("the sort engines are off: new plugins stay at the end".to_string()))
        };
        match out {
            Ok(Ok(out)) => {
                if let Some(ordered) = apply_to(&plugins.plugins, |p| p.name.as_str(), &out.moves) {
                    plugins.plugins = ordered;
                }
            }
            Ok(Err(e)) => log(&format!("try-on: plugin placement: {e}")),
            Err(_) => log("try-on: the plugin engine panicked; new plugins stay at the end"),
        }
        let moved = plugins.reapply_locks();
        if !moved.is_empty() {
            log(&format!("try-on: pinned plugins kept at their index: {moved:?}"));
        }
    } else if !renames.is_empty() {
        plugins.reapply_locks();
    }
    Placed {
        mods: profile.mods,
        plugins,
        new_plugins,
        placement,
        section: section_name,
        created_section,
        renames,
    }
}

/// Per plugin of a list: (light, load index, the active plugin right before it).
pub fn plugin_facts(list: &PluginList) -> HashMap<String, (bool, Option<String>, Option<String>)> {
    let mut out = HashMap::new();
    let mut prev: Option<String> = None;
    for p in &list.plugins {
        out.insert(fold_case(&p.name).into_owned(), (p.is_light, p.index.clone(), if p.active { prev.clone() } else { None }));
        if p.active {
            prev = Some(p.name.clone());
        }
    }
    out
}

/// The root plugins of a mod folder (`.esp/.esm/.esl` names, sorted).
pub fn root_plugins(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl")
        })
        .collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}
