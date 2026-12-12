//! The merge per load order (§2.2 #3, #4): every row's FormID becomes a load-order key through
//! its plugin's own master list (the top byte indexes the masters; past them it is the plugin
//! itself, ESL included), versions are sorted per key in load order, and every non-winning
//! override gets a [`Fate`]:
//! - **no edit**: equal (hash) to the latest version among the plugins it lists as masters;
//! - **carried**: equal to the winner;
//! - **known**: the winner has its plugin as a direct master (a patch decided);
//! - otherwise the subrecord [`compare`](super::compare): **merged** or **lost**.
//!
//! Only records with ≥ 2 overrides are judged: a single override replacing the owner is the point
//! of overriding.

use std::collections::HashMap;
use std::fs::File;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rayon::prelude::*;

use super::compare::{Decision, Subs, decide, read_subs};
use super::walk::PluginWalk;
use super::{Entry, Fate, NO_PLUGIN, PluginInput, Scan, ScanStats, resolve_with};

const NONE32: u32 = u32::MAX;

fn fold(s: &str) -> String {
    doryx_core::text::fold_case(s).into_owned()
}

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 10_000.0).round() / 10.0
}

/// A compare to make: (loser entry, master-state entry or [`NONE32`], winner entry).
type Job = (u32, u32, u32);

impl Scan {
    /// Merges the walks of `plugins` (load order; `walks[i]` is plugin `i`'s walk, `None` when the
    /// file could not be read) and judges every contested record. Reads the plugins again only
    /// for the subrecord compare of undecided versions.
    pub fn build(
        plugins: Vec<PluginInput>,
        walks: Vec<Option<Arc<PluginWalk>>>,
        generation: u64,
    ) -> Scan {
        let t = Instant::now();
        let n = plugins.len().min(usize::from(NO_PLUGIN));
        let by_name: HashMap<String, u16> = plugins
            .iter()
            .take(n)
            .enumerate()
            .map(|(i, p)| (fold(&p.name), i as u16))
            .collect();
        let masters: Vec<Vec<u16>> = walks
            .iter()
            .map(|w| {
                w.as_ref()
                    .map(|w| {
                        w.masters
                            .iter()
                            .map(|m| by_name.get(&fold(m)).copied().unwrap_or(NO_PLUGIN))
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        let master_sets: Vec<Vec<u16>> = masters
            .iter()
            .map(|m| {
                let mut v: Vec<u16> = m.iter().copied().filter(|&x| x != NO_PLUGIN).collect();
                v.sort_unstable();
                v.dedup();
                v
            })
            .collect();
        let mut unreadable: Vec<String> = Vec::new();
        for (i, p) in plugins.iter().enumerate() {
            match walks.get(i).and_then(|w| w.as_deref()) {
                Some(w) if w.ok && w.complete => {}
                _ => unreadable.push(p.name.clone()),
            }
        }
        // Entries.
        let mut unresolved = 0u64;
        let mut entries: Vec<Entry> =
            Vec::with_capacity(walks.iter().flatten().map(|w| w.rows.len()).sum());
        for (p, w) in walks.iter().enumerate().take(n) {
            let Some(w) = w else { continue };
            let p = p as u16;
            for (ri, r) in w.rows.iter().enumerate() {
                match resolve_with(&masters[usize::from(p)], p, r.form) {
                    Some(key) => entries.push(Entry {
                        key,
                        plugin: p,
                        row: ri as u32,
                    }),
                    None => unresolved += 1,
                }
            }
        }
        entries.par_sort_unstable();
        let mut starts: Vec<u32> = Vec::new();
        for (i, e) in entries.iter().enumerate() {
            if i == 0 || entries[i - 1].key != e.key {
                starts.push(i as u32);
            }
        }
        starts.push(entries.len() as u32);
        let merge_ms = ms(t);
        let mut scan = Scan {
            generation,
            stats: ScanStats {
                plugins: plugins.len(),
                with_world: walks
                    .iter()
                    .flatten()
                    .filter(|w| !w.rows.is_empty())
                    .count(),
                versions: entries.len(),
                records: starts.len() - 1,
                unresolved,
                merge_ms,
                ..ScanStats::default()
            },
            fates: vec![Fate::None; entries.len()],
            plugins,
            walks,
            masters,
            master_sets,
            entries,
            starts,
            lost_subs: HashMap::new(),
            worlds: Vec::new(),
            base_names: Mutex::new(HashMap::new()),
            names: Mutex::new(HashMap::new()),
            unreadable,
        };
        let t = Instant::now();
        let jobs = scan.judge_by_hash();
        scan.stats.fates_ms = ms(t);
        let t = Instant::now();
        scan.judge_by_compare(&jobs);
        scan.stats.compare_ms = ms(t);
        scan.stats.compares = jobs.len();
        let t = Instant::now();
        scan.aggregate();
        scan.stats.cells_ms = ms(t);
        scan
    }

    /// Fates by hashes and masters; returns the versions left for the subrecord compare.
    fn judge_by_hash(&mut self) -> Vec<Job> {
        let mut jobs: Vec<Job> = Vec::new();
        for g in 0..self.groups() {
            let r = self.group(g);
            if r.len() < 2 {
                continue;
            }
            let owner = (self.entries[r.start].key >> 32) as u16;
            let overs = r
                .clone()
                .filter(|&i| self.entries[i].plugin != owner)
                .count();
            if overs < 2 {
                continue;
            }
            let win = r.end - 1;
            let win_plugin = self.entries[win].plugin;
            let win_hash = self.row(&self.entries[win]).hash;
            for i in r.start..win {
                let e = self.entries[i];
                if e.plugin == owner {
                    continue;
                }
                let hash = self.row(&e).hash;
                let mstate = (r.start..i)
                    .rev()
                    .find(|&j| self.is_master_of(self.entries[j].plugin, e.plugin));
                let fate = if mstate.is_some_and(|j| self.row(&self.entries[j]).hash == hash) {
                    Fate::NoEdit
                } else if hash == win_hash {
                    Fate::Carried
                } else if self.is_master_of(e.plugin, win_plugin) {
                    Fate::Known
                } else {
                    jobs.push((i as u32, mstate.map_or(NONE32, |j| j as u32), win as u32));
                    Fate::Unread
                };
                self.fates[i] = fate;
            }
        }
        jobs
    }

    /// Re-reads the versions of `jobs` (in parallel, per plugin, in file order) and decides them.
    fn judge_by_compare(&mut self, jobs: &[Job]) {
        let mut need: Vec<u32> = jobs
            .iter()
            .flat_map(|&(l, m, w)| [l, m, w])
            .filter(|&x| x != NONE32)
            .collect();
        need.sort_unstable();
        need.dedup();
        let mut by_plugin: HashMap<u16, Vec<u32>> = HashMap::new();
        for &i in &need {
            by_plugin
                .entry(self.entries[i as usize].plugin)
                .or_default()
                .push(i);
        }
        let this = &*self;
        let subs: HashMap<u32, Subs> = by_plugin
            .par_iter()
            .flat_map_iter(|(&p, items)| {
                let Ok(mut f) = File::open(&this.plugins[usize::from(p)].path) else {
                    return Vec::new();
                };
                let masters = &this.masters[usize::from(p)];
                let remap = |form: u32| -> u64 {
                    if form == 0 {
                        return 0;
                    }
                    let top = (form >> 24) as usize;
                    // +1 keeps the null FormID apart; a missing master is 0x10000.
                    let owner = if top < masters.len() {
                        u64::from(masters[top]) + 1
                    } else {
                        u64::from(p) + 1
                    };
                    (owner << 24) | u64::from(form & 0x00FF_FFFF)
                };
                let mut items = items.clone();
                items.sort_by_key(|&i| this.row(&this.entries[i as usize]).offset);
                items
                    .into_iter()
                    .filter_map(|i| {
                        read_subs(&mut f, this.row(&this.entries[i as usize]).offset, &remap)
                            .map(|s| (i, s))
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        self.stats.reread = subs.len();
        for &(l, m, w) in jobs {
            let kind = self.row(&self.entries[w as usize]).kind;
            let (Some(ls), Some(ws)) = (subs.get(&l), subs.get(&w)) else {
                self.fates[l as usize] = Fate::Unread;
                continue;
            };
            let ms = if m == NONE32 { None } else { subs.get(&m) };
            if m != NONE32 && ms.is_none() {
                self.fates[l as usize] = Fate::Unread;
                continue;
            }
            self.fates[l as usize] = match decide(kind, ls, ms, ws) {
                Decision::NoEdit => Fate::NoEdit,
                Decision::Merged => Fate::Merged,
                Decision::Lost(types) => {
                    self.lost_subs.insert(l, types.into_boxed_slice());
                    Fate::Lost
                }
            };
        }
    }
}
