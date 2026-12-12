//! Rule 2 helpers: which mods are patches and which mods they patch, by name.
//!
//! Every mod name is reduced to "key words": lower-case, punctuation split, versions,
//! texture sizes, noise words (`SE`, `RU`, `Main File`, ...) and author tails (`by X`)
//! removed. Mods are then indexed by several keys:
//! * `Full`: all key words (`open world loot`);
//! * `Core`: without a category prefix the list itself uses for many mods
//!   (`SYS - X` -> `x` when `SYS` is not a mod but prefixes 3+ names);
//! * `Head`: the first ` - ` segment of the core (`open world loot` of
//!   `Open World Loot - SkyPatcher Version`), fuzzy;
//! * `Prefix`: the core without its last word or two, when that is unique, fuzzy;
//! * `Acronym`: initials of a 3+ word core (`owl`), fuzzy.
//!
//! A patch name is scanned for word n-grams that are keys of other mods; the longest
//! non-overlapping matches win.

use std::collections::{HashMap, HashSet};

use super::data::Data;
use super::names::{glob_words, is_resolution_word, is_version_token, strip_nexus_suffix, words};

/// How a target was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum KeyKind {
    Full,
    Core,
    Alias,
    Head,
    Prefix,
    Acronym,
}

impl KeyKind {
    pub fn exact(self) -> bool {
        matches!(self, KeyKind::Full | KeyKind::Core | KeyKind::Alias)
    }
}

/// Words of one mod name.
#[derive(Debug, Clone, Default)]
pub(crate) struct NameInfo {
    /// All words (for globs).
    pub plain: Vec<String>,
    /// Key words per ` - ` / bracket segment.
    pub segments: Vec<Vec<String>>,
    /// All key words joined with spaces.
    pub key: String,
}

fn is_segment_break(raw: &str) -> bool {
    matches!(raw, "-" | "–" | "—" | "|" | "+" | "&" | "/")
}

/// Splits a name into key-word segments.
pub(crate) fn name_info(name: &str, data: &Data) -> NameInfo {
    let base = strip_nexus_suffix(name);
    let plain = words(base);
    // Brackets and commas also separate segments.
    let spaced: String = base
        .chars()
        .map(|c| if matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';') { '|' } else { c })
        .collect::<String>()
        .replace('|', " | ");
    let mut segments: Vec<Vec<String>> = vec![Vec::new()];
    let mut author_tail = false;
    for raw in spaced.split_whitespace() {
        if is_segment_break(raw) {
            segments.push(Vec::new());
            author_tail = false;
            continue;
        }
        if is_version_token(raw) {
            continue;
        }
        for w in words(raw) {
            if data.author_words.contains(&w) {
                author_tail = true;
            }
            if author_tail || data.noise_words.contains(&w) || is_resolution_word(&w) {
                continue;
            }
            segments.last_mut().expect("never empty").push(w);
        }
    }
    segments.retain(|s| !s.is_empty());
    if segments.is_empty() && !plain.is_empty() {
        segments.push(plain.clone());
    }
    let key = segments.iter().flatten().cloned().collect::<Vec<_>>().join(" ");
    NameInfo { plain, segments, key }
}

/// Lookup of mods by name keys.
#[derive(Default)]
pub(crate) struct KeyIndex {
    map: HashMap<String, Vec<(usize, KeyKind)>>,
    /// First-segment keys used as category prefixes by the list.
    categories: HashSet<String>,
}

impl KeyIndex {
    /// `infos[i]` = name of item `i`; `indexed[i]` = whether item `i` can be a target.
    pub fn build(infos: &[NameInfo], indexed: &[bool], data: &Data) -> KeyIndex {
        let mut first_count: HashMap<&str, usize> = HashMap::new();
        let full: HashSet<&str> = infos.iter().map(|n| n.key.as_str()).collect();
        let mut firsts: Vec<String> = Vec::with_capacity(infos.len());
        for n in infos {
            let f = if n.segments.len() >= 2 { n.segments[0].join(" ") } else { String::new() };
            firsts.push(f);
        }
        for f in &firsts {
            if !f.is_empty() {
                *first_count.entry(f.as_str()).or_default() += 1;
            }
        }
        let categories: HashSet<String> = first_count
            .into_iter()
            .filter(|(f, c)| *c >= 3 && !full.contains(f))
            .map(|(f, _)| f.to_owned())
            .collect();

        let mut idx = KeyIndex { map: HashMap::new(), categories };
        let mut prefix_owners: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, n) in infos.iter().enumerate() {
            if !indexed[i] || n.key.is_empty() {
                continue;
            }
            idx.add(&n.key, i, KeyKind::Full);
            let core = idx.core_segments(n);
            let core_words: Vec<&String> = core.iter().flatten().collect();
            if core.len() < n.segments.len() && !core_words.is_empty() {
                idx.add(&join(&core_words), i, KeyKind::Core);
            }
            if core.len() >= 2 {
                let head = core[0].join(" ");
                if (core[0].len() >= 2 || head.chars().count() >= 5) && !idx.categories.contains(&head) {
                    idx.add(&head, i, KeyKind::Head);
                }
            }
            // Prefix: drop the last one or two words of a 3+ word core.
            for drop in 1..=2 {
                if core_words.len() >= 2 + drop {
                    let p = join(&core_words[..core_words.len() - drop]);
                    prefix_owners.entry(p).or_default().push(i);
                }
            }
            let content: Vec<&&String> =
                core_words.iter().filter(|w| !data.connector_words.contains(w.as_str())).collect();
            if content.len() >= 3 {
                let acro: String = content.iter().filter_map(|w| w.chars().next()).collect();
                if acro.chars().count() >= 3 {
                    idx.add(&acro, i, KeyKind::Acronym);
                }
            }
        }
        for (p, owners) in prefix_owners {
            // Only unique prefixes: «open world» must not point at every «open world X».
            let mut owners = owners;
            owners.dedup();
            if owners.len() == 1 && !idx.map.contains_key(&p) {
                idx.add(&p, owners[0], KeyKind::Prefix);
            }
        }
        idx
    }

    fn add(&mut self, key: &str, item: usize, kind: KeyKind) {
        let v = self.map.entry(key.to_owned()).or_default();
        if !v.iter().any(|&(i, k)| i == item && k == kind) {
            v.push((item, kind));
        }
    }

    /// Segments without a leading category prefix.
    pub fn core_segments<'n>(&self, n: &'n NameInfo) -> &'n [Vec<String>] {
        if n.segments.len() >= 2 && self.categories.contains(&n.segments[0].join(" ")) {
            &n.segments[1..]
        } else {
            &n.segments
        }
    }

    pub fn get(&self, key: &str) -> &[(usize, KeyKind)] {
        self.map.get(key).map_or(&[], Vec::as_slice)
    }

    /// Exact `Full`/`Core` owners of `key`.
    pub fn exact(&self, key: &str) -> impl Iterator<Item = usize> + '_ {
        self.get(key).iter().filter(|(_, k)| matches!(k, KeyKind::Full | KeyKind::Core)).map(|&(i, _)| i)
    }
}

fn join(ws: &[&String]) -> String {
    ws.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ")
}

/// Why a mod counts as a patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PatchSignal {
    /// «patch», «патч», «compatibility», «fix»...
    Word,
    /// «X for Y»: only targets after «for».
    For,
    /// «X x Y» / «X vs Y»: both sides must name mods exactly.
    Cross,
}

/// A target found for a patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub item: usize,
    pub kind: KeyKind,
    pub signal: PatchSignal,
}

/// Is the mod a patch of another mod by its name, and how.
pub(crate) fn patch_signal(n: &NameInfo, data: &Data) -> Option<PatchSignal> {
    if data.not_patches.iter().any(|g| glob_words(g, &n.plain)) {
        return None;
    }
    if n.plain.iter().any(|w| data.patch_words.contains(w)) {
        return Some(PatchSignal::Word);
    }
    if n.plain.iter().any(|w| w == "for" || w == "для") {
        return Some(PatchSignal::For);
    }
    let len = n.plain.len();
    if n.plain.iter().enumerate().any(|(k, w)| (w == "x" || w == "vs") && k > 0 && k + 1 < len) {
        return Some(PatchSignal::Cross);
    }
    None
}

/// Targets named in patch `me` (item index `me_item`). `is_patch[i]`: item `i` is itself
/// a patch by name (such items are never fuzzy targets: they are siblings, not the base).
pub(crate) fn find_targets(
    me_item: usize,
    me: &NameInfo,
    signal: PatchSignal,
    infos: &[NameInfo],
    is_patch: &[bool],
    index: &KeyIndex,
    data: &Data,
) -> Vec<Target> {
    let core = index.core_segments(me);
    let seq: Vec<&String> = core.iter().flatten().collect();
    let n = seq.len();
    if n == 0 {
        return Vec::new();
    }
    // «for» position: with PatchSignal::For only words after it count.
    let for_pos = seq.iter().position(|w| *w == "for" || *w == "для");
    let boundary = |w: &str| data.patch_words.contains(w) || data.connector_words.contains(w);

    struct Cand {
        s: usize,
        e: usize,
        item: usize,
        kind: KeyKind,
    }
    let mut cands: Vec<Cand> = Vec::new();
    for len in (1..=n.min(8)).rev() {
        for s in 0..=n - len {
            let e = s + len;
            if len == n {
                continue; // the whole name is the patch itself
            }
            if signal == PatchSignal::For && for_pos.is_none_or(|f| s <= f) {
                continue;
            }
            let key = join(&seq[s..e]);
            let edge = boundary(seq[s]) || boundary(seq[e - 1]);
            let mut found: Vec<(usize, KeyKind)> = index.get(&key).to_vec();
            if len == 1
                && let Some(alias) = data.aliases.get(seq[s].as_str())
            {
                found.extend(index.exact(alias).map(|i| (i, KeyKind::Alias)));
            }
            for (item, kind) in found {
                if item == me_item || infos[item].key == me.key {
                    continue;
                }
                if edge && kind != KeyKind::Full {
                    continue;
                }
                if !kind.exact() && is_patch[item] {
                    continue;
                }
                if len == 1 {
                    let w = seq[s].as_str();
                    let chars = w.chars().count();
                    let ok = match kind {
                        KeyKind::Alias => true,
                        KeyKind::Acronym => chars >= 3 && !data.stop_targets.contains(w),
                        // A one-word key must come from a short name («Lux», «Precision
                        // 2K»), not from a long one cut down by noise and author removal
                        // («Eyes by Melonica» -> «eyes»).
                        KeyKind::Full | KeyKind::Core => {
                            chars >= 3 && !data.stop_targets.contains(w) && infos[item].plain.len() <= 2
                        }
                        KeyKind::Prefix | KeyKind::Head => chars >= 5 && !data.stop_targets.contains(w),
                    };
                    if !ok {
                        continue;
                    }
                }
                // A multi-word key made only of stop words is too generic («better armor»).
                if seq[s..e].iter().all(|w| data.stop_targets.contains(w.as_str())) && kind != KeyKind::Alias {
                    continue;
                }
                cands.push(Cand { s, e, item, kind });
            }
        }
    }
    // Within one range, exact names beat fuzzy ones (siblings sharing a head).
    let exact_ranges: HashSet<(usize, usize)> =
        cands.iter().filter(|c| c.kind.exact()).map(|c| (c.s, c.e)).collect();
    cands.retain(|c| c.kind.exact() || !exact_ranges.contains(&(c.s, c.e)));
    // Longest first (already in that order), no overlaps with a longer accepted range;
    // within one range keep the best kind per item.
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut out: Vec<Target> = Vec::new();
    for c in cands {
        let overlaps = taken.iter().any(|&(s, e)| c.s < e && s < c.e && !(s == c.s && e == c.e));
        if overlaps {
            continue;
        }
        if !taken.contains(&(c.s, c.e)) {
            taken.push((c.s, c.e));
        }
        match out.iter_mut().find(|t| t.item == c.item) {
            Some(t) if c.kind < t.kind => t.kind = c.kind,
            Some(_) => {}
            None => out.push(Target { item: c.item, kind: c.kind, signal }),
        }
    }
    if signal == PatchSignal::Cross {
        // Both sides must be exact names of mods.
        out.retain(|t| t.kind.exact());
        if out.len() < 2 {
            return Vec::new();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::data::data;
    use super::*;

    fn infos(names: &[&str]) -> Vec<NameInfo> {
        names.iter().map(|n| name_info(n, data())).collect()
    }

    fn targets_of(names: &[&str], patch: usize) -> Vec<(String, KeyKind)> {
        let d = data();
        let inf = infos(names);
        let idx = KeyIndex::build(&inf, &vec![true; names.len()], d);
        let sig = patch_signal(&inf[patch], d).expect("is a patch");
        let is_patch: Vec<bool> = inf.iter().map(|n| patch_signal(n, d).is_some()).collect();
        let mut v: Vec<(String, KeyKind)> = find_targets(patch, &inf[patch], sig, &inf, &is_patch, &idx, d)
            .into_iter()
            .map(|t| (names[t.item].to_owned(), t.kind))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn keys_strip_noise() {
        let d = data();
        assert_eq!(name_info("Obi's Druchii Armor 4K 3BA - RUS", d).key, "obis druchii armor 3ba");
        assert_eq!(name_info("Pandora Behaviour Engine v4.4.0-beta", d).key, "pandora behaviour engine");
        assert_eq!(name_info("Werewolf Patch by WallHeaD", d).key, "werewolf patch");
        assert_eq!(name_info("SkyUI_5_2_SE-12604-5-2SE-1573681327", d).key, "skyui 5 2");
        let n = name_info("Race Compatibility SKSE - Patch Hub (Scion, USMP, Dawnguard)", d);
        assert_eq!(n.segments.len(), 5);
    }

    #[test]
    fn patch_targets_exact_and_fuzzy() {
        let names = [
            "Open World Loot",
            "Open World Loot - CC Crossbows Patch",
            "Open World Loot - Animated Armoury Patch",
            "Animated Armoury",
            "Lux",
            "Lux Orbis",
            "Lux Orbis Patch - Parallax",
            "USSEP Patch - Headhunter",
            "Unofficial Skyrim Special Edition Patch",
            "Headhunter - Bounties Redone",
        ];
        assert_eq!(
            targets_of(&names, 1),
            [("Open World Loot".to_owned(), KeyKind::Full)]
        );
        assert_eq!(
            targets_of(&names, 2),
            [("Animated Armoury".to_owned(), KeyKind::Full), ("Open World Loot".to_owned(), KeyKind::Full)]
        );
        // «lux orbis» beats «lux» (longest match).
        assert_eq!(targets_of(&names, 6), [("Lux Orbis".to_owned(), KeyKind::Full)]);
        assert_eq!(
            targets_of(&names, 7),
            [
                ("Headhunter - Bounties Redone".to_owned(), KeyKind::Head),
                ("Unofficial Skyrim Special Edition Patch".to_owned(), KeyKind::Alias)
            ]
        );
    }

    #[test]
    fn general_patches_are_not_patches_of_other_mods() {
        let d = data();
        for n in [
            "Unofficial Skyrim Special Edition Patch",
            "SSE Engine Fixes (skse64 plugin)",
            "Scrambled Bugs",
            "SSE Display Tweaks",
        ] {
            assert_eq!(patch_signal(&name_info(n, d), d), None, "{n}");
        }
        assert_eq!(patch_signal(&name_info("Lux - Patch Hub", d), d), Some(PatchSignal::Word));
        assert_eq!(patch_signal(&name_info("Sovngarde Paper Map for FWMF", d), d), Some(PatchSignal::For));
        assert_eq!(patch_signal(&name_info("Lux x JK's Skyrim", d), d), Some(PatchSignal::Cross));
    }

    #[test]
    fn category_prefixes_are_ignored() {
        let names = [
            "SYS - Alpha Tweak",
            "SYS - Beta Tweak",
            "SYS - Gamma Tweak",
            "Wonderful Mod",
            "SYS - Wonderful Mod Patch",
        ];
        assert_eq!(targets_of(&names, 4), [("Wonderful Mod".to_owned(), KeyKind::Full)]);
    }
}
