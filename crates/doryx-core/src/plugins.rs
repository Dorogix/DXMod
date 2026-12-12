//! Plugins as the game sees them: discovery in the virtual Data root, TES4 headers
//! (via `esplugin`, the parser libloot uses), and MO2's plugin list
//! (`pluginlist.cpp` + `game_bethesda`): load order from `loadorder.txt` (or
//! `plugins.txt`), active flags from `plugins.txt`, primary plugins first, locked
//! indices from `lockedorder.txt`, load-order indices and problems. No sorting.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Instant;

use esplugin::{GameId, ParseOptions, Plugin};
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde::Serialize;

use crate::conflicts::ConflictIndex;
use crate::game::GameInfo;
use crate::instance::Instance;
use crate::pluginlists::{self, LockedEntry};
use crate::profile::LoadedProfile;
use crate::text::{cmp_fold, fold_case};
use crate::vfs::{OriginId, RootFile, profile_origins, scan_data_root, walk_options};
use crate::{Result, platform};

/// Results of [`PluginList::check_light_eligibility_cached`]: path → (size, mtime ns, eligible).
#[derive(Debug, Clone, Default)]
pub struct LightCache(pub FxHashMap<PathBuf, (u64, u64, Option<bool>)>);

/// Whether a plugin file may be flagged light without renumbering (esplugin's rule: every new
/// record's object id in the light range of its HEDR version). `None` = it cannot be parsed.
pub fn light_eligible_file(path: &Path) -> Option<bool> {
    let mut plugin = Plugin::new(GameId::SkyrimSE, path);
    plugin.parse_file(ParseOptions::whole_plugin()).ok()?;
    plugin.is_valid_as_light_plugin().ok()
}

/// Full (non-light) plugins the engine can load: indices `00`..`FD`.
pub const MAX_FULL_PLUGINS: usize = 254;
/// Light plugins in the `FE` slot: `FE:000`..`FE:FFF`.
pub const MAX_LIGHT_PLUGINS: usize = 4096;

/// TES4 header information of one plugin file.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginHeader {
    /// Header flag `0x1`.
    pub master_flag: bool,
    /// Header flag `0x200` (light / ESL).
    pub light_flag: bool,
    /// `MAST` entries in order.
    pub masters: Vec<String>,
    /// `SNAM` description (Windows-1252).
    pub description: Option<String>,
    /// `HEDR` version (1.7 / 1.71 for SSE).
    pub header_version: Option<f32>,
}

/// Reads the TES4 header of `path` (header only, no records).
pub fn read_header(path: &Path) -> std::result::Result<PluginHeader, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut head = [0u8; 12];
    file.read_exact(&mut head)
        .map_err(|e| format!("file too short: {e}"))?;
    if &head[0..4] != b"TES4" {
        return Err("not a TES4 plugin".into());
    }
    let flags = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut plugin = Plugin::new(GameId::SkyrimSE, path);
    plugin
        .parse_reader(file, ParseOptions::header_only())
        .map_err(|e| e.to_string())?;
    Ok(PluginHeader {
        master_flag: flags & 0x1 != 0,
        light_flag: flags & 0x200 != 0,
        masters: plugin.masters().map_err(|e| e.to_string())?,
        description: plugin
            .description()
            .ok()
            .flatten()
            .filter(|d| !d.is_empty()),
        header_version: plugin.header_version(),
    })
}

/// One plugin in the list.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginEntry {
    /// File name (case of the winning copy).
    pub name: String,
    /// Physical path of the winning copy.
    pub path: PathBuf,
    /// Providing origin (see [`crate::vfs::profile_origins`]).
    pub origin: OriginId,
    /// Providing origin's name (mod name, `Data` or `Overwrite`).
    pub origin_name: String,
    /// Position in the load order (0 = first). Includes inactive plugins.
    pub priority: u32,
    /// Active (enabled) in this profile.
    pub active: bool,
    /// One of the game's primary plugins (base masters + `Skyrim.ccc`).
    pub primary: bool,
    /// Primary and `force_enable_core_files` is on: cannot be disabled or moved.
    pub force_loaded: bool,
    /// `.esm` extension.
    pub has_master_extension: bool,
    /// `.esl` extension.
    pub has_light_extension: bool,
    /// Header flag `0x1`.
    pub master_flag: bool,
    /// Header flag `0x200`.
    pub light_flag: bool,
    /// Sorts with masters: `.esm`, `.esl` or master-flagged.
    pub is_master: bool,
    /// Loads in the `FE` light slot: `.esl` or light-flagged.
    pub is_light: bool,
    /// Masters from the header.
    pub masters: Vec<String>,
    /// Header description.
    pub description: Option<String>,
    /// Header version.
    pub header_version: Option<f32>,
    /// Why the header could not be read.
    pub header_error: Option<String>,
    /// Position among active plugins (what `lockedorder.txt` refers to).
    pub load_order: Option<u32>,
    /// Display index: `00`..`FD` for full plugins, `FE:000`.. for light ones;
    /// `None` when inactive.
    pub index: Option<String>,
    /// Locked load-order index from `lockedorder.txt`.
    pub locked_index: Option<u32>,
    /// `Some(true)` if the plugin could be ESL-flagged (only after
    /// [`PluginList::check_light_eligibility`]).
    pub light_eligible: Option<bool>,
}

/// Where the load order came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OrderSource {
    /// `loadorder.txt` (MO2's choice when it exists).
    LoadOrderTxt,
    /// `plugins.txt` (no `loadorder.txt`).
    PluginsTxt,
    /// Neither file exists.
    None,
}

/// Plugin counts against the engine limits.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCounts {
    /// Plugin files found.
    pub total: usize,
    /// Active plugins.
    pub active: usize,
    /// Active full plugins (count against 254).
    pub active_full: usize,
    /// Active light plugins (count against 4096).
    pub active_light: usize,
    /// Active master-type plugins (`.esm`/`.esl`/flag).
    pub active_masters: usize,
    /// [`MAX_FULL_PLUGINS`].
    pub max_full: usize,
    /// [`MAX_LIGHT_PLUGINS`].
    pub max_light: usize,
}

/// Something wrong with the plugin list.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PluginProblem {
    /// An active plugin needs a master that is not present at all.
    MissingMaster {
        /// Dependent plugin.
        plugin: String,
        /// Missing master.
        master: String,
    },
    /// An active plugin needs a master that is present but inactive.
    InactiveMaster {
        /// Dependent plugin.
        plugin: String,
        /// Inactive master.
        master: String,
    },
    /// A master loads after a plugin that depends on it.
    MasterLoadsAfter {
        /// Dependent plugin.
        plugin: String,
        /// Master positioned below it.
        master: String,
    },
    /// A master-type plugin is placed after a non-master; the engine loads masters
    /// first, so the real order differs from the list.
    NonMasterBeforeMaster {
        /// The master-type plugin.
        master: String,
        /// The first active non-master above it.
        non_master: String,
    },
    /// A locked plugin is not at its locked index.
    LockNotHonored {
        /// Locked plugin.
        plugin: String,
        /// Index from `lockedorder.txt` (after MO2's adjustment).
        locked_index: u32,
        /// Current load-order index (`None` if inactive).
        actual: Option<u32>,
    },
    /// The header could not be parsed.
    UnreadableHeader {
        /// Plugin.
        plugin: String,
        /// Parser error.
        error: String,
    },
    /// More active full plugins than the engine supports.
    TooManyFullPlugins {
        /// Active full plugins.
        count: usize,
        /// Limit.
        limit: usize,
    },
    /// More active light plugins than the engine supports.
    TooManyLightPlugins {
        /// Active light plugins.
        count: usize,
        /// Limit.
        limit: usize,
    },
    /// A full plugin whose new records all fit the light FormID range.
    LightEligible {
        /// Plugin.
        plugin: String,
    },
}

/// Timings of [`PluginList::build`].
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginTimings {
    /// Data root scan (0 when root files were supplied).
    pub discover_ms: f64,
    /// Parallel header parsing.
    pub headers_ms: f64,
    /// Whole build.
    pub total_ms: f64,
}

/// The profile's plugin list.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginList {
    /// Plugins in load order.
    pub plugins: Vec<PluginEntry>,
    /// Counts and limits.
    pub counts: PluginCounts,
    /// Problems found.
    pub problems: Vec<PluginProblem>,
    /// Effective locks (after MO2's adjustment), sorted by name.
    pub locks: Vec<LockedEntry>,
    /// Plugins moved to honour locks (empty when the files already honour them).
    pub lock_moves: Vec<String>,
    /// Source of the order.
    pub order_source: OrderSource,
    /// Non-primary names in the order file without a plugin file (dropped).
    pub listed_missing: Vec<String>,
    /// Plugin files not in the order file (appended at the end, by name).
    pub unlisted: Vec<String>,
    /// Timings.
    pub timings: PluginTimings,
}

/// Input for [`PluginList::build`].
pub struct PluginListInput<'a> {
    /// The game (primary plugins).
    pub game: &'a GameInfo,
    /// `[Settings] force_enable_core_files`.
    pub force_enable_core_files: bool,
    /// The loaded profile (list files).
    pub profile: &'a LoadedProfile,
    /// Origin names, indexed by [`OriginId`].
    pub origin_names: Vec<String>,
    /// Files at the Data root with their winning origin.
    pub root_files: Vec<RootFile>,
}

fn is_plugin_name(folded: &str) -> bool {
    folded.ends_with(".esp") || folded.ends_with(".esm") || folded.ends_with(".esl")
}

impl PluginList {
    /// Builds the list for a profile. Uses the conflict index's Data root when given,
    /// otherwise scans the top level of every origin (fast).
    pub fn load(
        instance: &Instance,
        profile: &LoadedProfile,
        index: Option<&ConflictIndex>,
    ) -> PluginList {
        let start = Instant::now();
        let (origin_names, root_files) = match index {
            Some(idx) => (
                idx.origins().iter().map(|o| o.name.clone()).collect(),
                idx.root_files(),
            ),
            None => {
                let origins = profile_origins(instance, profile);
                let roots = scan_data_root(&origins, &walk_options(instance));
                (origins.into_iter().map(|o| o.name).collect(), roots)
            }
        };
        let discover_ms = start.elapsed().as_secs_f64() * 1000.0;
        let mut list = Self::build(PluginListInput {
            game: &instance.game,
            force_enable_core_files: instance.settings.force_enable_core_files,
            profile,
            origin_names,
            root_files,
        });
        list.timings.discover_ms = discover_ms;
        list.timings.total_ms = start.elapsed().as_secs_f64() * 1000.0;
        list
    }

    /// Builds the list from explicit inputs.
    pub fn build(input: PluginListInput<'_>) -> PluginList {
        let start = Instant::now();
        let game = input.game;
        let profile = input.profile;

        // 1. Discover plugin files and read their headers in parallel.
        let candidates: Vec<RootFile> = input
            .root_files
            .into_iter()
            .filter(|f| is_plugin_name(&fold_case(&f.name)))
            .collect();
        let t = Instant::now();
        let headers: Vec<std::result::Result<PluginHeader, String>> = candidates
            .par_iter()
            .map(|f| read_header(&f.path))
            .collect();
        let headers_ms = t.elapsed().as_secs_f64() * 1000.0;

        let primary_folded: Vec<String> = game
            .primary_plugins
            .iter()
            .map(|p| fold_case(p).into_owned())
            .collect();
        let mut entries: Vec<PluginEntry> = candidates
            .into_iter()
            .zip(headers)
            .map(|(f, header)| {
                let folded = fold_case(&f.name).into_owned();
                let primary = primary_folded.contains(&folded);
                let has_master_extension = folded.ends_with(".esm");
                let has_light_extension = folded.ends_with(".esl");
                let (h, header_error) = match header {
                    Ok(h) => (h, None),
                    Err(e) => (PluginHeader::default(), Some(e)),
                };
                PluginEntry {
                    origin_name: input
                        .origin_names
                        .get(f.origin as usize)
                        .cloned()
                        .unwrap_or_default(),
                    origin: f.origin,
                    path: f.path,
                    priority: 0,
                    active: false,
                    primary,
                    force_loaded: primary && input.force_enable_core_files,
                    is_master: has_master_extension || has_light_extension || h.master_flag,
                    is_light: has_light_extension || h.light_flag,
                    has_master_extension,
                    has_light_extension,
                    master_flag: h.master_flag,
                    light_flag: h.light_flag,
                    masters: h.masters,
                    description: h.description,
                    header_version: h.header_version,
                    header_error,
                    load_order: None,
                    index: None,
                    locked_index: None,
                    light_eligible: None,
                    name: f.name,
                }
            })
            .collect();
        entries.sort_by(|a, b| cmp_fold(&a.name, &b.name));
        let by_name: FxHashMap<String, usize> = entries
            .iter()
            .enumerate()
            .map(|(i, e)| (fold_case(&e.name).into_owned(), i))
            .collect();

        // 2. Order: primary plugins + loadorder.txt (or plugins.txt), MO2's
        //    readLoadOrderList / readPluginList + setLoadOrder.
        let (order_source, listed): (OrderSource, Vec<String>) =
            match (&profile.loadorder, &profile.plugins_txt) {
                (Some(lo), _) => (OrderSource::LoadOrderTxt, lo.clone()),
                (None, Some(pt)) => (
                    OrderSource::PluginsTxt,
                    pt.iter().map(|l| l.name.clone()).collect(),
                ),
                (None, None) => (OrderSource::None, Vec::new()),
            };
        let mut placed = vec![false; entries.len()];
        let mut order: Vec<usize> = Vec::with_capacity(entries.len());
        let mut listed_missing = Vec::new();
        let mut seen = rustc_hash::FxHashSet::default();
        for (is_primary, name) in game
            .primary_plugins
            .iter()
            .map(|n| (true, n))
            .chain(listed.iter().map(|n| (false, n)))
        {
            let folded = fold_case(name).into_owned();
            if !seen.insert(folded.clone()) {
                continue;
            }
            match by_name.get(&folded) {
                Some(&i) if !placed[i] => {
                    placed[i] = true;
                    order.push(i);
                }
                Some(_) => {}
                None if !is_primary && !primary_folded.contains(&folded) => {
                    listed_missing.push(name.clone())
                }
                None => {}
            }
        }
        let mut unlisted = Vec::new();
        for (i, e) in entries.iter().enumerate() {
            if !placed[i] {
                unlisted.push(e.name.clone());
                order.push(i);
            }
        }

        // Spelling: MO2 writes whichever case variant its refresh threads inserted
        // first, so keep the spelling the profile lists already use (regenerated
        // files stay identical); plugins not listed keep the winning copy's name.
        let mut spelling: FxHashMap<String, &str> = FxHashMap::default();
        for name in profile
            .plugins_txt
            .iter()
            .flatten()
            .map(|l| l.name.as_str())
            .chain(profile.loadorder.iter().flatten().map(String::as_str))
        {
            spelling.insert(fold_case(name).into_owned(), name);
        }
        for e in entries.iter_mut() {
            if let Some(listed) = spelling.get(fold_case(&e.name).as_ref())
                && *listed != e.name
            {
                e.name = listed.to_string();
            }
        }

        // 3. Active flags: primary plugins that exist, then plugins.txt.
        for e in entries.iter_mut() {
            e.active = e.primary;
        }
        if let Some(lines) = &profile.plugins_txt {
            for line in lines {
                if let Some(&i) = by_name.get(fold_case(&line.name).as_ref())
                    && !entries[i].primary
                {
                    entries[i].active = line.active;
                }
            }
        }

        // 4. fixPrimaryPlugins: present primary plugins first, in primary order.
        if input.force_enable_core_files {
            let mut prim: Vec<usize> = Vec::new();
            for p in &primary_folded {
                if let Some(&i) = by_name.get(p) {
                    prim.push(i);
                }
            }
            let rest: Vec<usize> = order
                .iter()
                .copied()
                .filter(|i| !entries[*i].primary)
                .collect();
            let mut leftover_primary: Vec<usize> = order
                .iter()
                .copied()
                .filter(|i| entries[*i].primary && !prim.contains(i))
                .collect();
            order = prim;
            order.append(&mut leftover_primary);
            order.extend(rest);
        }

        // 5. Locks (readLockedOrderFrom + refreshLoadOrder).
        let mut ordered: Vec<PluginEntry> = Vec::with_capacity(entries.len());
        let mut slots: Vec<Option<PluginEntry>> = entries.into_iter().map(Some).collect();
        for i in order {
            if let Some(e) = slots[i].take() {
                ordered.push(e);
            }
        }
        let locks = effective_locks(
            &ordered,
            profile.locked_order.as_ref().map(|f| f.entries.as_slice()),
        );
        let lock_moves = apply_locks(&mut ordered, &locks);

        let mut list = PluginList {
            plugins: ordered,
            counts: PluginCounts::default(),
            problems: Vec::new(),
            locks,
            lock_moves,
            order_source,
            listed_missing,
            unlisted,
            timings: PluginTimings {
                discover_ms: 0.0,
                headers_ms,
                total_ms: 0.0,
            },
        };
        list.refresh();
        list.timings.total_ms = start.elapsed().as_secs_f64() * 1000.0;
        list
    }

    /// Recomputes priorities, indices, counts and problems after the order or the
    /// active flags changed.
    pub fn refresh(&mut self) {
        let lock_map: FxHashMap<String, u32> = self
            .locks
            .iter()
            .map(|l| (fold_case(&l.name).into_owned(), l.index))
            .collect();
        let (mut n_full, mut n_light, mut n_active) = (0usize, 0usize, 0u32);
        let mut counts = PluginCounts {
            total: self.plugins.len(),
            max_full: MAX_FULL_PLUGINS,
            max_light: MAX_LIGHT_PLUGINS,
            ..PluginCounts::default()
        };
        for (pos, p) in self.plugins.iter_mut().enumerate() {
            p.priority = pos as u32;
            p.locked_index = lock_map.get(fold_case(&p.name).as_ref()).copied();
            if !p.active {
                p.load_order = None;
                p.index = None;
                continue;
            }
            p.load_order = Some(n_active);
            n_active += 1;
            counts.active += 1;
            if p.is_master {
                counts.active_masters += 1;
            }
            if p.is_light {
                p.index = Some(format!(
                    "{:02X}:{:03X}",
                    254 + n_light / 4096,
                    n_light % 4096
                ));
                n_light += 1;
            } else {
                p.index = Some(format!("{n_full:02X}"));
                n_full += 1;
            }
        }
        counts.active_full = n_full;
        counts.active_light = n_light;
        self.counts = counts;
        let eligible: Vec<String> = self
            .plugins
            .iter()
            .filter(|p| p.light_eligible == Some(true))
            .map(|p| p.name.clone())
            .collect();
        self.problems = find_problems(&self.plugins, &self.locks, &self.counts);
        self.problems.extend(
            eligible
                .into_iter()
                .map(|plugin| PluginProblem::LightEligible { plugin }),
        );
    }

    /// Moves locked plugins back to their locked indices after the order or the active
    /// flags changed (MO2 runs `refreshLoadOrder` after every move), then refreshes.
    /// Returns the names of the plugins that were moved.
    pub fn reapply_locks(&mut self) -> Vec<String> {
        let moves = apply_locks(&mut self.plugins, &self.locks);
        self.refresh();
        moves
    }

    /// Looks a plugin up by name (case-insensitive).
    pub fn find(&self, name: &str) -> Option<&PluginEntry> {
        let f = fold_case(name);
        self.plugins.iter().find(|p| fold_case(&p.name) == f)
    }

    /// Full-parses every non-light, non-primary plugin (in parallel) and marks those
    /// whose new records fit the light FormID range. This reads whole files, so it
    /// is much slower than header parsing; call it on demand. Returns the time spent
    /// in milliseconds.
    pub fn check_light_eligibility(&mut self) -> f64 {
        self.check_light_eligibility_cached(&mut LightCache::default())
    }

    /// [`PluginList::check_light_eligibility`] with a cache keyed by the plugin's path, size and
    /// modification time: only new or changed plugins are parsed again (the whole-file parse of
    /// a build's full plugins is ~0.5 GB on the owner's build).
    pub fn check_light_eligibility_cached(&mut self, cache: &mut LightCache) -> f64 {
        let start = Instant::now();
        let stamps: Vec<Option<(u64, u64)>> = self
            .plugins
            .iter()
            .map(|p| {
                if p.is_light || p.primary || p.header_error.is_some() {
                    return None;
                }
                let m = std::fs::metadata(&p.path).ok()?;
                let t = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos() as u64);
                Some((m.len(), t))
            })
            .collect();
        let results: Vec<Option<bool>> = self
            .plugins
            .par_iter()
            .zip(&stamps)
            .map(|(p, stamp)| {
                let stamp = (*stamp)?;
                if let Some(&(s, t, r)) = cache.0.get(&p.path)
                    && (s, t) == stamp
                {
                    return r;
                }
                light_eligible_file(&p.path)
            })
            .collect();
        for ((p, r), stamp) in self.plugins.iter_mut().zip(results).zip(stamps) {
            if let Some((s, t)) = stamp {
                cache.0.insert(p.path.clone(), (s, t, r));
            }
            p.light_eligible = r;
        }
        self.refresh();
        start.elapsed().as_secs_f64() * 1000.0
    }

    /// Every plugin name in load order (`loadorder.txt` content).
    pub fn loadorder_names(&self) -> Vec<&str> {
        self.plugins.iter().map(|p| p.name.as_str()).collect()
    }

    /// `plugins.txt` content: non-primary plugins in load order with active flags.
    pub fn plugins_txt_lines(&self) -> Vec<(&str, bool)> {
        self.plugins
            .iter()
            .filter(|p| !p.primary)
            .map(|p| (p.name.as_str(), p.active))
            .collect()
    }
}

/// Port of `PluginList::readLockedOrderFrom`: locks on missing plugins are kept,
/// locks on force-loaded plugins dropped, and a lock whose target position holds a
/// force-loaded plugin or another lock moves to the next free position. (MO2
/// compares the locked load-order index with list positions here; kept as is.)
fn effective_locks(plugins: &[PluginEntry], file: Option<&[LockedEntry]>) -> Vec<LockedEntry> {
    let Some(file) = file else { return Vec::new() };
    let n = plugins.len() as u32;
    let by_name: FxHashMap<String, usize> = plugins
        .iter()
        .enumerate()
        .map(|(i, p)| (fold_case(&p.name).into_owned(), i))
        .collect();
    let mut locked: Vec<LockedEntry> = Vec::new();
    let set = |locked: &mut Vec<LockedEntry>, name: &str, index: u32| match locked
        .iter_mut()
        .find(|l| crate::text::eq_fold(&l.name, name))
    {
        Some(l) => l.index = index,
        None => locked.push(LockedEntry {
            name: name.to_string(),
            index,
        }),
    };
    for entry in file {
        let Some(&i) = by_name.get(fold_case(&entry.name).as_ref()) else {
            set(&mut locked, &entry.name, entry.index);
            continue;
        };
        if plugins[i].force_loaded {
            continue;
        }
        let mut priority = entry.index;
        if priority >= n {
            set(&mut locked, &entry.name, priority);
            continue;
        }
        let taken = |locked: &Vec<LockedEntry>, p: u32| {
            plugins[p as usize].force_loaded || locked.iter().any(|l| l.index == p)
        };
        if !taken(&locked, priority) {
            set(&mut locked, &entry.name, priority);
            continue;
        }
        loop {
            priority += 1;
            if priority >= n {
                set(&mut locked, &entry.name, priority);
                break;
            }
            if !taken(&locked, priority) {
                set(&mut locked, &entry.name, priority);
                break;
            }
        }
    }
    locked.sort_by(|a, b| cmp_fold(&a.name, &b.name));
    locked
}

/// Port of `PluginList::refreshLoadOrder`: moves each locked plugin (by ascending
/// locked index) to the first position whose active load order reaches the lock.
/// MO2's extra move constraints (masters above dependents) are not applied; any
/// resulting violation shows up as a problem instead.
fn apply_locks(plugins: &mut Vec<PluginEntry>, locks: &[LockedEntry]) -> Vec<String> {
    let mut by_index: std::collections::BTreeMap<u32, &str> = std::collections::BTreeMap::new();
    for l in locks {
        by_index.insert(l.index, l.name.as_str());
    }
    let load_orders = |plugins: &[PluginEntry]| -> Vec<i64> {
        let mut n = 0i64;
        plugins
            .iter()
            .map(|p| {
                if p.active {
                    n += 1;
                    n - 1
                } else {
                    -1
                }
            })
            .collect()
    };
    let mut lo = load_orders(plugins);
    let mut moves = Vec::new();
    let mut target = 0usize;
    let len = plugins.len();
    for (&locked, &name) in &by_index {
        let folded = fold_case(name);
        let Some(pos) = plugins.iter().position(|p| fold_case(&p.name) == folded) else {
            continue;
        };
        while target + 1 < len && lo[target] < i64::from(locked) {
            target += 1;
        }
        if target >= len || pos == target {
            continue;
        }
        let entry = plugins.remove(pos);
        moves.push(entry.name.clone());
        plugins.insert(target, entry);
        lo = load_orders(plugins);
    }
    moves
}

fn find_problems(
    plugins: &[PluginEntry],
    locks: &[LockedEntry],
    counts: &PluginCounts,
) -> Vec<PluginProblem> {
    let mut problems = Vec::new();
    let by_name: FxHashMap<String, usize> = plugins
        .iter()
        .enumerate()
        .map(|(i, p)| (fold_case(&p.name).into_owned(), i))
        .collect();

    for (pos, p) in plugins.iter().enumerate() {
        if let Some(error) = &p.header_error {
            problems.push(PluginProblem::UnreadableHeader {
                plugin: p.name.clone(),
                error: error.clone(),
            });
        }
        if !p.active {
            continue;
        }
        for m in &p.masters {
            match by_name.get(fold_case(m).as_ref()) {
                None => problems.push(PluginProblem::MissingMaster {
                    plugin: p.name.clone(),
                    master: m.clone(),
                }),
                Some(&mi) if !plugins[mi].active => problems.push(PluginProblem::InactiveMaster {
                    plugin: p.name.clone(),
                    master: m.clone(),
                }),
                Some(&mi) if mi > pos => problems.push(PluginProblem::MasterLoadsAfter {
                    plugin: p.name.clone(),
                    master: plugins[mi].name.clone(),
                }),
                Some(_) => {}
            }
        }
    }

    let mut first_non_master: Option<&str> = None;
    for p in plugins.iter().filter(|p| p.active) {
        if !p.is_master {
            first_non_master.get_or_insert(p.name.as_str());
        } else if let Some(nm) = first_non_master {
            problems.push(PluginProblem::NonMasterBeforeMaster {
                master: p.name.clone(),
                non_master: nm.to_string(),
            });
        }
    }

    for l in locks {
        if let Some(&i) = by_name.get(fold_case(&l.name).as_ref()) {
            let actual = plugins[i].load_order;
            if actual != Some(l.index) {
                problems.push(PluginProblem::LockNotHonored {
                    plugin: plugins[i].name.clone(),
                    locked_index: l.index,
                    actual,
                });
            }
        }
    }

    if counts.active_full > MAX_FULL_PLUGINS {
        problems.push(PluginProblem::TooManyFullPlugins {
            count: counts.active_full,
            limit: MAX_FULL_PLUGINS,
        });
    }
    if counts.active_light > MAX_LIGHT_PLUGINS {
        problems.push(PluginProblem::TooManyLightPlugins {
            count: counts.active_light,
            limit: MAX_LIGHT_PLUGINS,
        });
    }
    problems
}

impl Instance {
    /// Writes `plugins.txt`, `loadorder.txt` and `lockedorder.txt` from `list`, like
    /// MO2's `PluginList::saveTo`. Refuses while Mod Organizer runs. Returns plugin
    /// names that could not be encoded in the ANSI code page.
    pub fn write_plugin_list(&self, profile: &str, list: &PluginList) -> Result<Vec<String>> {
        self.ensure_mo2_not_running()?;
        let enc = pluginlists::serialize_plugins_txt(
            list.plugins_txt_lines(),
            platform::ansi_code_page(),
        )?;
        let loadorder = pluginlists::serialize_loadorder_txt(list.loadorder_names())?;
        let locked = pluginlists::serialize_lockedorder_txt(&list.locks)?;
        self.write_profile_file(profile, "plugins.txt", &enc.bytes)?;
        self.write_profile_file(profile, "loadorder.txt", &loadorder)?;
        self.write_profile_file(profile, "lockedorder.txt", &locked)?;
        Ok(enc.unencodable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, active: bool, master: bool, light: bool) -> PluginEntry {
        PluginEntry {
            name: name.into(),
            path: PathBuf::from(name),
            origin: 0,
            origin_name: String::new(),
            priority: 0,
            active,
            primary: false,
            force_loaded: false,
            has_master_extension: master,
            has_light_extension: false,
            master_flag: false,
            light_flag: light,
            is_master: master,
            is_light: light,
            masters: Vec::new(),
            description: None,
            header_version: None,
            header_error: None,
            load_order: None,
            index: None,
            locked_index: None,
            light_eligible: None,
        }
    }

    fn list(plugins: Vec<PluginEntry>, locks: Vec<LockedEntry>) -> PluginList {
        let mut l = PluginList {
            plugins,
            counts: PluginCounts::default(),
            problems: Vec::new(),
            locks,
            lock_moves: Vec::new(),
            order_source: OrderSource::None,
            listed_missing: Vec::new(),
            unlisted: Vec::new(),
            timings: PluginTimings::default(),
        };
        l.refresh();
        l
    }

    #[test]
    fn load_order_index_formatting() {
        let mut plugins = vec![
            entry("Skyrim.esm", true, true, false),
            entry("A.esl", true, true, true),
            entry("Off.esp", false, false, false),
            entry("B.esp", true, false, false),
            entry("C.esp", true, false, true),
        ];
        for i in 0..300 {
            plugins.push(entry(&format!("full{i}.esp"), true, false, false));
        }
        let l = list(plugins, Vec::new());
        let idx: Vec<Option<&str>> = l
            .plugins
            .iter()
            .take(5)
            .map(|p| p.index.as_deref())
            .collect();
        assert_eq!(
            idx,
            [Some("00"), Some("FE:000"), None, Some("01"), Some("FE:001")]
        );
        assert_eq!(l.plugins[3].load_order, Some(2));
        assert_eq!(l.plugins[5].index.as_deref(), Some("02"));
        assert_eq!(l.plugins[5 + 253].index.as_deref(), Some("FF"));
        assert_eq!(l.counts.active_full, 302);
        assert_eq!(l.counts.active_light, 2);
        assert!(l.problems.contains(&PluginProblem::TooManyFullPlugins {
            count: 302,
            limit: 254
        }));
    }

    #[test]
    fn master_problems() {
        let mut dep = entry("Dep.esp", true, false, false);
        dep.masters = vec!["Late.esm".into(), "Gone.esm".into(), "Off.esm".into()];
        let l = list(
            vec![
                entry("Skyrim.esm", true, true, false),
                entry("Plain.esp", true, false, false),
                dep,
                entry("Late.esm", true, true, false),
                entry("Off.esm", false, true, false),
            ],
            vec![LockedEntry {
                name: "Plain.esp".into(),
                index: 3,
            }],
        );
        assert!(l.problems.contains(&PluginProblem::MasterLoadsAfter {
            plugin: "Dep.esp".into(),
            master: "Late.esm".into()
        }));
        assert!(l.problems.contains(&PluginProblem::MissingMaster {
            plugin: "Dep.esp".into(),
            master: "Gone.esm".into()
        }));
        assert!(l.problems.contains(&PluginProblem::InactiveMaster {
            plugin: "Dep.esp".into(),
            master: "Off.esm".into()
        }));
        assert!(l.problems.contains(&PluginProblem::NonMasterBeforeMaster {
            master: "Late.esm".into(),
            non_master: "Plain.esp".into()
        }));
        assert!(l.problems.contains(&PluginProblem::LockNotHonored {
            plugin: "Plain.esp".into(),
            locked_index: 3,
            actual: Some(1)
        }));
        assert_eq!(l.plugins[1].locked_index, Some(3));
    }

    #[test]
    fn locks_are_adjusted_and_applied_like_mo2() {
        let mut sky = entry("Skyrim.esm", true, true, false);
        sky.force_loaded = true;
        let plugins = vec![
            sky,
            entry("a.esp", true, false, false),
            entry("b.esp", true, false, false),
            entry("c.esp", true, false, false),
            entry("d.esp", true, false, false),
        ];
        let file = vec![
            LockedEntry {
                name: "d.esp".into(),
                index: 1,
            },
            LockedEntry {
                name: "Skyrim.esm".into(),
                index: 3,
            },
            LockedEntry {
                name: "c.esp".into(),
                index: 1,
            },
            LockedEntry {
                name: "ghost.esp".into(),
                index: 2,
            },
        ];
        let locks = effective_locks(&plugins, Some(&file));
        // forced plugin dropped; c.esp collides with d.esp at 1 and moves to 2 even
        // though ghost.esp (missing) also claims 2 later.
        assert_eq!(
            locks,
            [
                LockedEntry {
                    name: "c.esp".into(),
                    index: 2
                },
                LockedEntry {
                    name: "d.esp".into(),
                    index: 1
                },
                LockedEntry {
                    name: "ghost.esp".into(),
                    index: 2
                },
            ]
        );
        let mut ordered = plugins;
        let moves = apply_locks(&mut ordered, &locks);
        let names: Vec<&str> = ordered.iter().map(|p| p.name.as_str()).collect();
        // Index 2 is claimed by both c.esp and the missing ghost.esp; MO2's
        // index->name map keeps the later name (ghost), so c.esp is not moved.
        assert_eq!(names, ["Skyrim.esm", "d.esp", "a.esp", "b.esp", "c.esp"]);
        assert_eq!(moves, ["d.esp"]);
        let l = list(ordered, locks);
        assert_eq!(l.plugins[1].load_order, Some(1));
        let not_honored: Vec<&PluginProblem> = l
            .problems
            .iter()
            .filter(|p| matches!(p, PluginProblem::LockNotHonored { .. }))
            .collect();
        assert_eq!(
            not_honored,
            [&PluginProblem::LockNotHonored {
                plugin: "c.esp".into(),
                locked_index: 2,
                actual: Some(4)
            }]
        );
    }
}
