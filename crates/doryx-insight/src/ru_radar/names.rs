//! The final-name pass (§1.2 «Final names», §3.1 #4): every active plugin in load order, the last
//! writer of every record of a visible type kept. A record whose final name is Latin while an
//! earlier version had a Cyrillic one is a «regression»: a later plugin brings the English name
//! back over a translation. Grouped by the winning plugin.
//!
//! Stage D (§12.1): the names that the build's other DSD files replace count too. A regression
//! another DSD file names in Russian (no `conditions`) is none; one another DSD file changes in any
//! other way stays, marked [`RegressionRecord::other_dsd`]. Every regression record is kept with
//! its exact Russian and English names ([`FinalNames::records`]) for «Русские названия».

use std::collections::HashMap;

use doryx_core::text::fold_case;

use super::dsd::{DsdOverrides, local_id};
use super::text::{clip, type_label, type_str};
use super::walk::{NameRec, SELF};
use super::{RuRegression, RuRegressionExample, RuRegressionType};

/// Characters of a name in an example (the exact name is kept for stage D).
pub const EXAMPLE_CHARS: usize = 80;

/// One plugin of the pass, in load order.
pub struct NamedPlugin<'a> {
    /// File name as loaded.
    pub name: &'a str,
    /// Loads in a light slot (DSD reads its record ids `& 0xFFF`).
    pub light: bool,
    pub masters: &'a [String],
    pub names: &'a [NameRec],
    /// The mod whose copy the game loads.
    pub winner_mod: &'a str,
}

/// Totals of the pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FinalStats {
    /// Records of a visible type that have a name somewhere (first writers without one are not
    /// counted).
    pub records: u32,
    /// Final names, other DSD files' Russian names included.
    pub cyrillic: u32,
    pub latin: u32,
    pub no_name: u32,
    pub regressions: u32,
    /// English final names of the plugins that another DSD file names in Russian (no regression).
    pub dsd_russian: u32,
    /// Regressions another DSD file changes otherwise (Latin, or with `conditions`).
    pub dsd_other: u32,
}

/// One regression record, for «Русские названия».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegressionRecord {
    /// The winning plugin as loaded (the DSD folder).
    pub winner: Box<str>,
    /// The plugin that defines the record: as loaded, or as a master entry names one that is not
    /// active.
    pub origin: Box<str>,
    pub origin_active: bool,
    /// The local id as DSD reads it: `& 0xFFFFFF`, `& 0xFFF` for a light origin.
    pub id: u32,
    pub ty: [u8; 4],
    /// The exact decoded `FULL` of the last Cyrillic writer.
    pub russian: Box<str>,
    /// The exact final (Latin) name.
    pub english: Box<str>,
    /// Another DSD file changes this name (Latin, or with `conditions`).
    pub other_dsd: bool,
}

/// What the pass gives.
#[derive(Debug, Clone, Default)]
pub struct FinalNames {
    /// Sorted by records (most first), then plugin.
    pub regressions: Vec<RuRegression>,
    pub stats: FinalStats,
    /// Every regression record, by winning plugin (load order), then origin and id.
    pub records: Vec<RegressionRecord>,
}

struct Slot {
    /// Load-order index of the last writer.
    by: u32,
    code: u8,
    ty: [u8; 4],
    /// An earlier writer had a Cyrillic name.
    had_cyr: bool,
    /// The last Cyrillic name and who wrote it.
    russian: Option<(Box<str>, u32)>,
    /// The final name when Latin.
    latin: Option<Box<str>>,
}

/// Generated plugins: rebuilt by their tool, not translated.
pub fn tool_output(plugin: &str, winner_mod: &str) -> Option<&'static str> {
    let p = plugin.to_lowercase();
    let m = winner_mod.to_lowercase();
    if p == "synthesis.esp" || m.contains("synthesis") {
        Some("synthesis")
    } else if matches!(p.as_str(), "dyndolod.esp" | "dyndolod.esm" | "occlusion.esp") || m.contains("dyndolod") {
        Some("dyndolod")
    } else if m.contains("eslifier") {
        Some("eslifier")
    } else {
        None
    }
}

/// Runs the pass without DSD files. Regressions sorted by records (most first), then plugin.
pub fn regressions(plugins: &[NamedPlugin<'_>]) -> (Vec<RuRegression>, FinalStats) {
    let f = final_names(plugins, None);
    (f.regressions, f.stats)
}

/// Runs the pass; `dsd`: the names the build's other DSD files change.
pub fn final_names(plugins: &[NamedPlugin<'_>], dsd: Option<&DsdOverrides>) -> FinalNames {
    // Plugin names → ids: active plugins by load order, masters that are not active after them.
    let mut ids: HashMap<String, u32> = HashMap::new();
    for (i, p) in plugins.iter().enumerate() {
        ids.entry(fold_case(p.name).into_owned()).or_insert(i as u32);
    }
    let mut inactive: Vec<String> = Vec::new();
    let mut slots: HashMap<u64, Slot> = HashMap::new();
    for (i, p) in plugins.iter().enumerate() {
        let i = i as u32;
        let master_ids: Vec<u32> = p
            .masters
            .iter()
            .map(|m| {
                *ids.entry(fold_case(m).into_owned()).or_insert_with(|| {
                    inactive.push(m.clone());
                    (plugins.len() + inactive.len() - 1) as u32
                })
            })
            .collect();
        for r in p.names {
            let owner = if r.master == SELF { i } else { master_ids.get(r.master as usize).copied().unwrap_or(i) };
            let key = (u64::from(owner) << 32) | u64::from(r.id);
            match slots.get_mut(&key) {
                Some(s) => {
                    if s.code == 1 {
                        s.had_cyr = true;
                    }
                    s.by = i;
                    s.code = r.code;
                    s.ty = r.ty;
                    s.latin = None;
                    match r.code {
                        1 => s.russian = r.text.clone().map(|t| (t, i)),
                        2 => s.latin = r.text.clone(),
                        _ => {}
                    }
                }
                None => {
                    slots.insert(
                        key,
                        Slot {
                            by: i,
                            code: r.code,
                            ty: r.ty,
                            had_cyr: false,
                            russian: if r.code == 1 { r.text.clone().map(|t| (t, i)) } else { None },
                            latin: if r.code == 2 { r.text.clone() } else { None },
                        },
                    );
                }
            }
        }
    }
    // The origin of a slot: (name, light, active).
    let origin_of = |owner: u32| -> (&str, bool, bool) {
        match plugins.get(owner as usize) {
            Some(p) => (p.name, p.light, true),
            None => (inactive.get((owner as usize).saturating_sub(plugins.len())).map_or("", String::as_str), false, false),
        }
    };
    let mut stats = FinalStats { records: slots.len() as u32, ..FinalStats::default() };
    // (slot key, slot, another DSD file changes it).
    let mut hits: Vec<(u64, &Slot, bool)> = Vec::new();
    for (k, s) in &slots {
        match s.code {
            1 => stats.cyrillic += 1,
            2 => {
                stats.latin += 1;
                if !s.had_cyr {
                    continue;
                }
                let (origin, light, _) = origin_of((k >> 32) as u32);
                match dsd.and_then(|d| d.get(origin, local_id(*k as u32, light), &s.ty)) {
                    Some(o) if o.russian() => {
                        stats.dsd_russian += 1;
                        stats.latin -= 1;
                        stats.cyrillic += 1;
                    }
                    Some(_) => {
                        stats.dsd_other += 1;
                        hits.push((*k, s, true));
                    }
                    None => hits.push((*k, s, false)),
                }
            }
            _ => stats.no_name += 1,
        }
    }
    stats.regressions = hits.len() as u32;
    hits.sort_by_key(|(k, s, _)| (s.by, *k));
    let mut out: Vec<RuRegression> = Vec::new();
    let mut records: Vec<RegressionRecord> = Vec::with_capacity(hits.len());
    let mut by_type: HashMap<[u8; 4], u32> = HashMap::new();
    let mut cur: Option<u32> = None;
    let flush = |out: &mut Vec<RuRegression>, by_type: &mut HashMap<[u8; 4], u32>| {
        if let Some(r) = out.last_mut() {
            let mut t: Vec<([u8; 4], u32)> = by_type.drain().collect();
            t.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            r.by_type = t
                .into_iter()
                .map(|(ty, count)| {
                    let s = type_str(&ty);
                    RuRegressionType { label: type_label(&s), ty: s, count }
                })
                .collect();
        }
    };
    for (k, s, other_dsd) in hits {
        let p = &plugins[s.by as usize];
        if cur != Some(s.by) {
            flush(&mut out, &mut by_type);
            cur = Some(s.by);
            out.push(RuRegression {
                plugin: p.name.to_string(),
                mod_name: p.winner_mod.to_string(),
                records: 0,
                by_type: Vec::new(),
                examples: Vec::new(),
                tool_output: tool_output(p.name, p.winner_mod).map(str::to_string),
                fixed: 0,
                included: true,
            });
        }
        let Some(r) = out.last_mut() else { continue };
        r.records += 1;
        *by_type.entry(s.ty).or_default() += 1;
        if r.examples.len() < 3
            && let (Some(en), Some((ru, from))) = (&s.latin, &s.russian)
        {
            r.examples.push(RuRegressionExample {
                english: clip(en, EXAMPLE_CHARS),
                russian: clip(ru, EXAMPLE_CHARS),
                russian_from: plugins.get(*from as usize).map(|p| p.name.to_string()).unwrap_or_default(),
            });
        }
        let (origin, light, active) = origin_of((k >> 32) as u32);
        records.push(RegressionRecord {
            winner: p.name.into(),
            origin: origin.into(),
            origin_active: active,
            id: local_id(k as u32, light),
            ty: s.ty,
            russian: s.russian.as_ref().map(|(t, _)| t.clone()).unwrap_or_default(),
            english: s.latin.clone().unwrap_or_default(),
            other_dsd,
        });
    }
    flush(&mut out, &mut by_type);
    out.sort_by(|a, b| b.records.cmp(&a.records).then_with(|| a.plugin.to_lowercase().cmp(&b.plugin.to_lowercase())));
    FinalNames { regressions: out, stats, records }
}
