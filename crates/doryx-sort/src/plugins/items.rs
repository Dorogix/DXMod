//! The plugin list as sortable items: item `i` = plugin at position `i` of the full list
//! (inactive plugins included), so `fromIndex` is the index in the full plugin list.
//!
//! Locked plugins are walls. MO2 pins a `lockedorder.txt` plugin to an ABSOLUTE active load
//! order index: `PluginList::reapply_locks` (doryx-core `apply_locks`, a port of MO2's
//! `refreshLoadOrder`) moves a pinned plugin back to the first position whose active index
//! (inactive plugins do not count) reaches its pin. So a free plugin may never cross a pin:
//! the list is cut into segments between locked plugins, and moves stay inside their segment.
//! Then the set of active plugins above every pin, hence its index, never changes.

use std::collections::HashMap;

use doryx_core::PluginList;
use doryx_core::plugins::PluginEntry;
use doryx_core::text::{eq_fold, fold_case};

/// Plugin names that always load first and are never moved, besides `PluginEntry::primary`
/// (base masters + `Skyrim.ccc`, which on AE also lists `_ResourcePack.esl`).
const ALWAYS_LOCKED: [&str; 6] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
    "_ResourcePack.esl",
];

pub(crate) struct Items {
    pub names: Vec<String>,
    pub active: Vec<bool>,
    /// Sorts with masters: `.esm`, `.esl` or master flag (the engine loads these first).
    pub master: Vec<bool>,
    /// Never moved: primaries and `lockedorder.txt` pins.
    pub locked: Vec<bool>,
    /// `lockedorder.txt` index of pinned plugins.
    pub pin: Vec<Option<u32>>,
    /// Segment between walls (locked items); every wall has a segment of its own.
    pub seg: Vec<u32>,
    /// Nearest wall above / below each item (strictly).
    pub prev_wall: Vec<Option<usize>>,
    pub next_wall: Vec<Option<usize>>,
    by_name: HashMap<String, usize>,
}

impl Items {
    pub fn new(list: &PluginList) -> Items {
        let p = &list.plugins;
        let n = p.len();
        let locked: Vec<bool> = p.iter().map(is_locked).collect();
        let (mut seg, mut prev_wall, mut next_wall) = (vec![0u32; n], vec![None; n], vec![None; n]);
        let (mut s, mut last) = (0u32, None);
        for i in 0..n {
            prev_wall[i] = last;
            if locked[i] {
                seg[i] = s + 1;
                s += 2;
                last = Some(i);
            } else {
                seg[i] = s;
            }
        }
        let mut next = None;
        for i in (0..n).rev() {
            next_wall[i] = next;
            if locked[i] {
                next = Some(i);
            }
        }
        Items {
            names: p.iter().map(|e| e.name.clone()).collect(),
            active: p.iter().map(|e| e.active).collect(),
            master: p.iter().map(|e| e.is_master).collect(),
            locked,
            pin: p.iter().map(|e| e.locked_index).collect(),
            seg,
            prev_wall,
            next_wall,
            by_name: p
                .iter()
                .enumerate()
                .map(|(i, e)| (fold_case(&e.name).into_owned(), i))
                .collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Case-insensitive lookup.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.by_name.get(fold_case(name).as_ref()).copied()
    }

    /// Indices of active plugins in list order.
    pub fn active_indices(&self) -> Vec<usize> {
        (0..self.len()).filter(|&i| self.active[i]).collect()
    }

    /// Both free and between the same two walls (may be reordered relative to each other).
    pub fn same_segment(&self, a: usize, b: usize) -> bool {
        !self.locked[a] && !self.locked[b] && self.seg[a] == self.seg[b]
    }

    /// First wall strictly between positions `a` and `b`.
    pub fn wall_between(&self, a: usize, b: usize) -> Option<usize> {
        let (lo, hi) = (a.min(b), a.max(b));
        self.next_wall[lo].filter(|&w| w < hi)
    }

    /// First / last position of the segment of free item `i`.
    pub fn segment_bounds(&self, i: usize) -> (usize, usize) {
        let first = self.prev_wall[i].map_or(0, |w| w + 1);
        let last = self.next_wall[i].map_or(self.len().saturating_sub(1), |w| w - 1);
        (first, last)
    }

    /// "закреплённый «P» (позиция 12 в lockedorder.txt)" / "основной файл игры «Skyrim.esm»".
    pub fn wall_label(&self, w: usize) -> String {
        match self.pin[w] {
            Some(idx) => format!("закреплённый «{}» (позиция {idx} в lockedorder.txt)", self.names[w]),
            None => format!("основной файл игры «{}»", self.names[w]),
        }
    }
}

pub(crate) fn is_locked(e: &PluginEntry) -> bool {
    e.primary
        || e.force_loaded
        || e.locked_index.is_some()
        || ALWAYS_LOCKED.iter().any(|n| eq_fold(n, &e.name))
}

/// `.esp`, `.esm` or `.esl` (case-insensitive).
pub(crate) fn has_plugin_extension(name: &str) -> bool {
    let f = fold_case(name);
    f.ends_with(".esp") || f.ends_with(".esm") || f.ends_with(".esl")
}
