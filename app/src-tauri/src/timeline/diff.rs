//! Comparing two states ([`super::capture::State`]) by meaning, not bytes, and the Russian
//! texts made from the comparison.
//!
//! - **Mods.** Present = a folder of the mod set (when both sides have one), else a line of
//!   `modlist.txt`; separators, backups and unmanaged (`*`) lines are not mods. Enabled =
//!   `+` in `modlist.txt`. Updated = present on both sides with another `meta.ini` version.
//! - **Plugins.** Present = in `loadorder.txt` or `plugins.txt`; enabled = `*` in `plugins.txt`
//!   (compared only for plugins listed there on both sides: primary plugins are not).
//! - **Moves.** Among the entries both sides have (mods and separators; plugins), the moved
//!   ones are all but the longest subsequence that kept its relative order. That is exactly
//!   the minimal number of single moves that turns one order into the other.
//! - **INIs.** `settings.ini`, the profile INIs and `lockedorder.txt` compare as sets of
//!   (section, key) → value, case-insensitive, ignoring comments, blank lines, order and line
//!   ends; a file present on one side only counts as changed, unless that side is a partial
//!   snapshot (an old backup without `settings.ini`).
//!
//! So the game rewriting `plugins.txt` with another header and line ends is no change.

use std::collections::{BTreeMap, HashMap, HashSet};

use doryx_core::ModKind;
use doryx_core::modlist::{ModListPrefix, parse_modlist};
use doryx_core::pluginlists::{parse_loadorder_txt, parse_lockedorder_txt, parse_plugins_txt};
use doryx_core::text::fold_case;

use super::capture::{ModFp, State};
use crate::api::{ModVersionChange, SnapshotDiff, TimelineEventKind};
use crate::ru;

/// Files compared as INIs (`iniChanged`).
const INI_LIKE: [&str; 5] = [
    "settings.ini",
    "Skyrim.ini",
    "SkyrimPrefs.ini",
    "SkyrimCustom.ini",
    "lockedorder.txt",
];

/// A modlist entry that is a mod (not a separator, a backup or an unmanaged line).
pub fn is_mod_name(name: &str) -> bool {
    ModKind::from_folder_name(name) == ModKind::Regular
}

/// `modlist.txt` lines (highest priority first) without unmanaged ones: (name, enabled).
pub fn modlist_entries(st: &State) -> Vec<(String, bool)> {
    st.file("modlist.txt")
        .map(parse_modlist)
        .unwrap_or_default()
        .into_iter()
        .filter(|l| l.prefix != ModListPrefix::Foreign)
        .map(|l| (l.name, l.prefix.enabled()))
        .collect()
}

/// Present mods: folded name → spelling.
fn present_mods(st: &State, use_set: bool) -> BTreeMap<String, String> {
    match (&st.mods, use_set) {
        (Some(mods), true) => mods
            .iter()
            .filter(|m| is_mod_name(&m.name))
            .map(|m| (fold_case(&m.name).into_owned(), m.name.clone()))
            .collect(),
        _ => modlist_entries(st)
            .into_iter()
            .filter(|(n, _)| is_mod_name(n))
            .map(|(n, _)| (fold_case(&n).into_owned(), n))
            .collect(),
    }
}

/// Plugins: load order (names), active set (folded) and the folded names `plugins.txt` lists.
pub(crate) struct Plugins {
    /// `loadorder.txt`, then the names only `plugins.txt` has; unique by folded name.
    pub order: Vec<String>,
    pub active: HashSet<String>,
    pub listed: HashSet<String>,
}

/// Plugins added / removed / enabled / disabled from `a` to `b`, in `b`'s (added, enabled,
/// disabled) or `a`'s (removed) load order.
pub(crate) struct PluginChanges {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
}

/// Present = in the load order; enabled is compared only for plugins `plugins.txt` lists on both
/// sides (primary plugins are not listed).
pub(crate) fn plugin_changes(a: &Plugins, b: &Plugins) -> PluginChanges {
    let fa: HashSet<String> = a.order.iter().map(|n| fold_case(n).into_owned()).collect();
    let fb: HashSet<String> = b.order.iter().map(|n| fold_case(n).into_owned()).collect();
    let added = b
        .order
        .iter()
        .filter(|n| !fa.contains(fold_case(n).as_ref()))
        .cloned()
        .collect();
    let removed = a
        .order
        .iter()
        .filter(|n| !fb.contains(fold_case(n).as_ref()))
        .cloned()
        .collect();
    let (mut enabled, mut disabled) = (Vec::new(), Vec::new());
    for n in &b.order {
        let k = fold_case(n).into_owned();
        if !(a.listed.contains(&k) && b.listed.contains(&k)) {
            continue;
        }
        match (a.active.contains(&k), b.active.contains(&k)) {
            (false, true) => enabled.push(n.clone()),
            (true, false) => disabled.push(n.clone()),
            _ => {}
        }
    }
    PluginChanges {
        added,
        removed,
        enabled,
        disabled,
    }
}

pub(crate) fn plugins_of(st: &State) -> Plugins {
    let cp = doryx_core::platform::ansi_code_page();
    let txt = st
        .file("plugins.txt")
        .map(|d| parse_plugins_txt(d, cp))
        .unwrap_or_default();
    let lo = st
        .file("loadorder.txt")
        .map(parse_loadorder_txt)
        .unwrap_or_default();
    let mut order: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for n in lo.iter().chain(txt.iter().map(|l| &l.name)) {
        if seen.insert(fold_case(n).into_owned()) {
            order.push(n.clone());
        }
    }
    Plugins {
        order,
        active: txt
            .iter()
            .filter(|l| l.active)
            .map(|l| fold_case(&l.name).into_owned())
            .collect(),
        listed: txt
            .iter()
            .map(|l| fold_case(&l.name).into_owned())
            .collect(),
    }
}

/// An INI-like file as a set of (section, key) → value.
pub fn ini_map(name: &str, data: &[u8]) -> BTreeMap<(String, String), String> {
    if name.eq_ignore_ascii_case("lockedorder.txt") {
        let mut out = BTreeMap::new();
        for e in parse_lockedorder_txt(data).entries {
            out.insert(
                (String::new(), fold_case(&e.name).into_owned()),
                e.index.to_string(),
            );
        }
        return out;
    }
    ini_entries(data)
        .into_iter()
        .map(|(k, e)| (k, e.value))
        .collect()
}

/// One key of an INI file, as spelled in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniEntry {
    /// The section header it sits under (`""` before the first one).
    pub section: String,
    pub key: String,
    pub value: String,
}

/// An INI file as (section, key) lowercased → the entry as spelled: comments, blank lines,
/// order and line ends do not count; a key written twice keeps its last value.
pub fn ini_entries(data: &[u8]) -> BTreeMap<(String, String), IniEntry> {
    let mut out = BTreeMap::new();
    let text = String::from_utf8_lossy(data);
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = s.trim().to_string();
            continue;
        }
        let (k, v) = line.split_once('=').unwrap_or((line, ""));
        out.insert(
            (section.to_lowercase(), k.trim().to_lowercase()),
            IniEntry {
                section: section.clone(),
                key: k.trim().to_string(),
                value: v.trim().to_string(),
            },
        );
    }
    out
}

/// Number of entries of `to` (among those both lists have) that changed their relative order:
/// common entries minus the longest common subsequence in order (= the minimal moves).
pub fn moved_count(from: &[String], to: &[String]) -> usize {
    moved_entries(from, to).len()
}

/// The entries of `to` (indices, ascending) that changed their relative order: of the entries
/// both lists have (case-insensitive; a name listed twice counts once), all but one longest
/// common subsequence in order. Their number is the minimal number of single moves that turns
/// `from` into `to`; one mod moved from the top to the bottom is that one mod.
pub fn moved_entries(from: &[String], to: &[String]) -> Vec<usize> {
    let pos: HashMap<String, usize> = from
        .iter()
        .enumerate()
        .map(|(i, n)| (fold_case(n).into_owned(), i))
        .collect();
    let mut seen = HashSet::new();
    // (index in `to`, position in `from`) of the common entries, in `to` order.
    let seq: Vec<(usize, usize)> = to
        .iter()
        .enumerate()
        .filter_map(|(j, n)| {
            let k = fold_case(n).into_owned();
            let p = *pos.get(&k)?;
            seen.insert(k).then_some((j, p))
        })
        .collect();
    // Longest strictly increasing subsequence of the `from` positions (patience sorting with
    // back links); the positions are distinct, so "strictly" loses nothing.
    let mut tails: Vec<usize> = Vec::new();
    let mut back: Vec<Option<usize>> = vec![None; seq.len()];
    for (i, &(_, p)) in seq.iter().enumerate() {
        let at = tails.partition_point(|&t| seq[t].1 < p);
        if at > 0 {
            back[i] = Some(tails[at - 1]);
        }
        if at == tails.len() {
            tails.push(i);
        } else {
            tails[at] = i;
        }
    }
    let mut kept = vec![false; seq.len()];
    let mut cur = tails.last().copied();
    while let Some(i) = cur {
        kept[i] = true;
        cur = back[i];
    }
    seq.iter()
        .zip(kept)
        .filter(|(_, k)| !k)
        .map(|((j, _), _)| *j)
        .collect()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort_by(|a, b| doryx_core::text::cmp_fold(a, b));
    v
}

/// The difference `from` → `to`.
pub fn diff(from: &State, to: &State, from_id: &str, to_id: &str) -> SnapshotDiff {
    let use_set = from.mods.is_some() && to.mods.is_some();
    let (pa, pb) = (present_mods(from, use_set), present_mods(to, use_set));
    let mods_added = sorted(
        pb.iter()
            .filter(|(k, _)| !pa.contains_key(*k))
            .map(|(_, n)| n.clone())
            .collect(),
    );
    let mods_removed = sorted(
        pa.iter()
            .filter(|(k, _)| !pb.contains_key(*k))
            .map(|(_, n)| n.clone())
            .collect(),
    );

    let (la, lb) = (modlist_entries(from), modlist_entries(to));
    let flags_a: HashMap<String, bool> = la
        .iter()
        .map(|(n, e)| (fold_case(n).into_owned(), *e))
        .collect();
    let (mut mods_enabled, mut mods_disabled) = (Vec::new(), Vec::new());
    for (n, on) in &lb {
        let k = fold_case(n).into_owned();
        if !is_mod_name(n) || !pa.contains_key(&k) || !pb.contains_key(&k) {
            continue;
        }
        match flags_a.get(&k) {
            Some(was) if was != on => {
                if *on {
                    mods_enabled.push(n.clone());
                } else {
                    mods_disabled.push(n.clone());
                }
            }
            _ => {}
        }
    }
    let mut mods_updated = Vec::new();
    if let (Some(_), Some(mb)) = (&from.mods, &to.mods) {
        for m in mb.iter().filter(|m| is_mod_name(&m.name)) {
            if let Some(old) = from.find_mod(&m.name)
                && old.version != m.version
            {
                mods_updated.push(ModVersionChange {
                    name: m.name.clone(),
                    from: old.version.clone(),
                    to: m.version.clone(),
                });
            }
        }
    }
    let names = |l: &[(String, bool)]| l.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    let mods_moved = moved_count(&names(&la), &names(&lb));

    let (qa, qb) = (plugins_of(from), plugins_of(to));
    let pc = plugin_changes(&qa, &qb);
    let plugins_moved = moved_count(&qa.order, &qb.order);

    let mut ini_changed = Vec::new();
    for name in INI_LIKE {
        let (a, b) = (from.file(name), to.file(name));
        let changed = match (a, b) {
            (None, None) => false,
            (Some(a), Some(b)) => a != b && ini_map(name, a) != ini_map(name, b),
            // A partial snapshot (old backup) does not know this file; else a missing file is
            // an empty one (MO2 writes an empty `lockedorder.txt` with its header only).
            (None, Some(b)) => !from.partial && !ini_map(name, b).is_empty(),
            (Some(a), None) => !to.partial && !ini_map(name, a).is_empty(),
        };
        if changed {
            let shown = to
                .files
                .iter()
                .chain(&from.files)
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map_or(name.to_string(), |(n, _)| n.clone());
            ini_changed.push(shown);
        }
    }

    let mut d = SnapshotDiff {
        from: from_id.to_string(),
        to: to_id.to_string(),
        mods_added,
        mods_removed,
        mods_enabled: sorted(mods_enabled),
        mods_disabled: sorted(mods_disabled),
        mods_updated,
        mods_moved,
        plugins_added: pc.added,
        plugins_removed: pc.removed,
        plugins_enabled: pc.enabled,
        plugins_disabled: pc.disabled,
        plugins_moved,
        ini_changed,
        mods_renamed: Vec::new(),
        identical: false,
    };
    d.identical = is_empty(&d);
    d
}

/// Nothing changed.
pub fn is_empty(d: &SnapshotDiff) -> bool {
    d.mods_added.is_empty()
        && d.mods_removed.is_empty()
        && d.mods_enabled.is_empty()
        && d.mods_disabled.is_empty()
        && d.mods_updated.is_empty()
        && d.mods_moved == 0
        && d.plugins_added.is_empty()
        && d.plugins_removed.is_empty()
        && d.plugins_enabled.is_empty()
        && d.plugins_disabled.is_empty()
        && d.plugins_moved == 0
        && d.ini_changed.is_empty()
        && d.mods_renamed.is_empty()
}

// ------------------------------------------------------------------------------- texts

const MODS: [&str; 3] = ["мод", "мода", "модов"];
const PLUGINS: [&str; 3] = ["плагин", "плагина", "плагинов"];
/// Longest detail line.
const DETAIL_MAX: usize = 180;

fn q(name: &str) -> String {
    format!("«{name}»")
}

/// The count takes the singular verb when it ends in 1 (not 11): «включён 21 мод», else
/// «включено 5 модов».
fn singular(n: usize) -> bool {
    n % 10 == 1 && n % 100 != 11
}

/// `<verb> <n> <noun>` with the verb agreeing with the count.
fn agreed(n: usize, one: &str, many: &str, forms: [&'static str; 3]) -> String {
    format!(
        "{} {}",
        if singular(n) { one } else { many },
        ru::count(n, forms)
    )
}

/// `N модов перемещено` / `1 мод перемещён`.
fn moved_text(n: usize, forms: [&'static str; 3]) -> String {
    format!(
        "{} {}",
        ru::count(n, forms),
        if singular(n) {
            "перемещён"
        } else {
            "перемещено"
        }
    )
}

/// A short Russian summary of `d`, e.g. «включён «Improved Camera SE»» or
/// «+3 мода, 2 плагина перемещено». `None` when nothing changed.
pub fn detail(d: &SnapshotDiff) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    // One item by name; more as a count, with the verb agreeing («включён 21 мод»).
    let one_or = |v: &[String], one: &str, many: (&str, &str), forms| match v.len() {
        0 => None,
        1 => Some(format!("{one} {}", q(&v[0]))),
        n if many.0.is_empty() => Some(format!("{}{}", many.1, ru::count(n, forms))),
        n => Some(agreed(n, many.0, many.1, forms)),
    };
    match d.mods_renamed.as_slice() {
        [] => {}
        [r] => parts.push(format!("переименован {} → {}", q(&r.from), q(&r.to))),
        v => parts.push(agreed(v.len(), "переименован", "переименовано", MODS)),
    }
    parts.extend(one_or(&d.mods_added, "добавлен", ("", "+"), MODS));
    parts.extend(one_or(&d.mods_removed, "убран", ("", "−"), MODS));
    parts.extend(one_or(
        &d.mods_enabled,
        "включён",
        ("включён", "включено"),
        MODS,
    ));
    parts.extend(one_or(
        &d.mods_disabled,
        "выключен",
        ("выключен", "выключено"),
        MODS,
    ));
    match d.mods_updated.as_slice() {
        [] => {}
        [u] => parts.push(format!(
            "{} {} → {}",
            q(&u.name),
            u.from.as_deref().unwrap_or("?"),
            u.to.as_deref().unwrap_or("?")
        )),
        v => parts.push(agreed(v.len(), "обновлён", "обновлено", MODS)),
    }
    if d.mods_moved > 0 {
        parts.push(moved_text(d.mods_moved, MODS));
    }
    let plugin_parts = [
        one_or(&d.plugins_added, "плагин добавлен:", ("", "+"), PLUGINS),
        one_or(&d.plugins_removed, "плагин убран:", ("", "−"), PLUGINS),
        one_or(
            &d.plugins_enabled,
            "включён плагин",
            ("включён", "включено"),
            PLUGINS,
        ),
        one_or(
            &d.plugins_disabled,
            "выключен плагин",
            ("выключен", "выключено"),
            PLUGINS,
        ),
    ];
    parts.extend(plugin_parts.into_iter().flatten());
    if d.plugins_moved > 0 {
        parts.push(moved_text(d.plugins_moved, PLUGINS));
    }
    match d.ini_changed.as_slice() {
        [] => {}
        [one] => parts.push(format!("изменён {one}")),
        many => parts.push(format!("изменены {}", many.join(", "))),
    }
    if parts.is_empty() {
        return None;
    }
    let mut out = String::new();
    for p in parts {
        let sep = if out.is_empty() { "" } else { ", " };
        if out.chars().count() + sep.len() + p.chars().count() > DETAIL_MAX {
            out.push_str(", …");
            break;
        }
        out.push_str(sep);
        out.push_str(&p);
    }
    Some(out)
}

/// The title of a change event from its kind and diff (when the operation gave none).
pub fn title(kind: TimelineEventKind, d: &SnapshotDiff) -> String {
    use TimelineEventKind as K;
    let one = |v: &[String]| (v.len() == 1).then(|| v[0].clone());
    match kind {
        K::Install => match (one(&d.mods_added), d.mods_added.len()) {
            (Some(m), _) => format!("Установлен {}", q(&m)),
            (None, 0) => "Установка мода".into(),
            (None, n) => agreed(n, "Установлен", "Установлено", MODS),
        },
        K::Update => match d.mods_updated.as_slice() {
            [u] => format!("Обновлён {}", q(&u.name)),
            [] => "Обновление мода".into(),
            v => agreed(v.len(), "Обновлён", "Обновлено", MODS),
        },
        K::Uninstall => match one(&d.mods_removed) {
            Some(m) => format!("Удалён {}", q(&m)),
            None => agreed(d.mods_removed.len(), "Удалён", "Удалено", MODS),
        },
        K::Enable => match (one(&d.mods_enabled), d.mods_enabled.len()) {
            (Some(m), _) => format!("Включён {}", q(&m)),
            (None, 0) => "Моды включены".into(),
            (None, n) => agreed(n, "Включён", "Включено", MODS),
        },
        K::Disable => match (one(&d.mods_disabled), d.mods_disabled.len()) {
            (Some(m), _) => format!("Выключен {}", q(&m)),
            (None, 0) => "Моды выключены".into(),
            (None, n) => agreed(n, "Выключен", "Выключено", MODS),
        },
        K::Order => "Изменён порядок модов".into(),
        K::Plugins => "Изменены плагины".into(),
        K::Sort => "Умная сортировка".into(),
        K::Tool => "Запуск инструмента".into(),
        K::PreflightFix => "Исправление перед запуском".into(),
        K::Dedup => "Склад без дублей".into(),
        K::TryOn => "Примерочная".into(),
        K::Ini => "Правка INI".into(),
        K::Recipe => "Установка рецепта".into(),
        K::Edit => match d.mods_renamed.as_slice() {
            [r] => format!("Переименован: {} → {}", q(&r.from), q(&r.to)),
            _ => "Правка списка модов".into(),
        },
        K::Starter => "Стартовый набор".into(),
        K::Restore => "Откат сборки".into(),
        K::External => "Изменено вне DXMod (MO2 или вручную)".into(),
        K::Game => "Игра".into(),
        K::Manual => "Снимок вручную".into(),
    }
}

/// The kind of a burst of mod toggles whose direction was not known (old reason
/// `mods on/off`): disable when the diff only disables.
pub fn refine_toggle(kind: TimelineEventKind, d: &SnapshotDiff) -> TimelineEventKind {
    if kind == TimelineEventKind::Enable && d.mods_enabled.is_empty() && !d.mods_disabled.is_empty()
    {
        TimelineEventKind::Disable
    } else {
        kind
    }
}

/// Helper for tests and the plan: present mods (`use_set` = compare mod sets).
pub fn present(st: &State, use_set: bool) -> BTreeMap<String, String> {
    present_mods(st, use_set)
}

/// The fingerprint of a mod, when the state has a mod set.
pub fn fp<'a>(st: &'a State, name: &str) -> Option<&'a ModFp> {
    st.find_mod(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(
        modlist: &str,
        plugins: &str,
        loadorder: &str,
        extra: &[(&str, &str)],
        mods: Option<&[(&str, &str)]>,
    ) -> State {
        let mut files: Vec<(String, Vec<u8>)> = vec![
            ("modlist.txt".into(), modlist.as_bytes().to_vec()),
            ("plugins.txt".into(), plugins.as_bytes().to_vec()),
            ("loadorder.txt".into(), loadorder.as_bytes().to_vec()),
        ];
        files.extend(
            extra
                .iter()
                .map(|(n, d)| (n.to_string(), d.as_bytes().to_vec())),
        );
        State {
            profile: "Default".into(),
            files,
            mods: mods.map(|m| {
                let mut v: Vec<ModFp> = m
                    .iter()
                    .map(|(n, ver)| ModFp {
                        name: n.to_string(),
                        version: (!ver.is_empty()).then(|| ver.to_string()),
                        nexus: None,
                        file: None,
                        mtime: 1,
                        size: 1,
                    })
                    .collect();
                v.sort_by(|a, b| fold_case(&a.name).cmp(&fold_case(&b.name)));
                v
            }),
            partial: false,
        }
    }

    #[test]
    fn moves_are_the_minimal_count() {
        let v = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert_eq!(moved_count(&v("a b c d e"), &v("a b c d e")), 0);
        assert_eq!(
            moved_count(&v("a b c d e"), &v("b c d e a")),
            1,
            "one block shift = 1 move"
        );
        assert_eq!(moved_count(&v("a b c d e"), &v("e d c b a")), 4);
        assert_eq!(
            moved_count(&v("a b c d e"), &v("a x b c d e")),
            0,
            "insertions are not moves"
        );
        assert_eq!(
            moved_count(&v("a b c d e"), &v("a c e")),
            0,
            "removals are not moves"
        );
        assert_eq!(
            moved_count(&v("a b c d e"), &v("B A C D E")),
            1,
            "case-insensitive"
        );
        // Brute force on small permutations: n - LIS is the minimal number of moves.
        let base = v("a b c d e f");
        let mut perm: Vec<usize> = (0..6).collect();
        let mut checked = 0;
        loop {
            let to: Vec<String> = perm.iter().map(|&i| base[i].clone()).collect();
            let lis = {
                let n = perm.len();
                let mut best = vec![1usize; n];
                for i in 0..n {
                    for j in 0..i {
                        if perm[j] < perm[i] {
                            best[i] = best[i].max(best[j] + 1);
                        }
                    }
                }
                best.into_iter().max().unwrap_or(0)
            };
            assert_eq!(moved_count(&base, &to), 6 - lis, "{perm:?}");
            checked += 1;
            // next permutation
            let Some(i) = (0..5).rev().find(|&i| perm[i] < perm[i + 1]) else {
                break;
            };
            let j = (i + 1..6).rev().find(|&j| perm[j] > perm[i]).unwrap();
            perm.swap(i, j);
            perm[i + 1..].reverse();
        }
        assert_eq!(checked, 720);
    }

    #[test]
    fn moved_entries_name_the_fewest() {
        let v = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        let names = |from: &str, to: &str| -> Vec<String> {
            let to = v(to);
            moved_entries(&v(from), &to)
                .into_iter()
                .map(|j| to[j].clone())
                .collect()
        };
        assert_eq!(names("a b c d e", "b c d e a"), ["a"], "top to bottom = 1");
        assert_eq!(names("a b c d e", "e a b c d"), ["e"], "bottom to top = 1");
        assert_eq!(names("a b c d e", "a b c d e"), Vec::<String>::new());
        assert_eq!(names("a b c d e", "a d b c e"), ["d"]);
        assert_eq!(names("a b c d e", "x a c b"), ["c"], "only common entries");
        assert_eq!(names("a b c", "C B A").len(), 2, "case-insensitive");
        assert!(
            names("a b c", "a b a c").is_empty(),
            "a name twice counts once"
        );
        // Every permutation of 6: as many as `moved_count`, and the rest keeps its order.
        let base = v("a b c d e f");
        let mut perm: Vec<usize> = (0..6).collect();
        loop {
            let to: Vec<String> = perm.iter().map(|&i| base[i].clone()).collect();
            let moved = moved_entries(&base, &to);
            assert_eq!(moved.len(), moved_count(&base, &to));
            let rest: Vec<usize> = (0..6)
                .filter(|j| !moved.contains(j))
                .map(|j| perm[j])
                .collect();
            assert!(rest.windows(2).all(|w| w[0] < w[1]), "{perm:?} {moved:?}");
            let Some(i) = (0..5).rev().find(|&i| perm[i] < perm[i + 1]) else {
                break;
            };
            let j = (i + 1..6).rev().find(|&j| perm[j] > perm[i]).unwrap();
            perm.swap(i, j);
            perm[i + 1..].reverse();
        }
    }

    #[test]
    fn ini_entries_keep_the_spelling() {
        let e = ini_entries(
            "\u{feff}; comment\r\nglobal = 1\r\n[Display]\r\nfGamma = 1.0\r\n[display]\r\nFGAMMA=1.2\r\nbFull Screen=0\n"
                .as_bytes(),
        );
        assert_eq!(e.len(), 3, "{e:?}");
        let g = &e[&("display".to_string(), "fgamma".to_string())];
        assert_eq!(
            (g.section.as_str(), g.key.as_str(), g.value.as_str()),
            ("display", "FGAMMA", "1.2"),
            "the last write wins"
        );
        assert_eq!(e[&(String::new(), "global".to_string())].value, "1");
        assert_eq!(
            e[&("display".to_string(), "bfull screen".to_string())].key,
            "bFull Screen"
        );
        assert_eq!(
            ini_map("Skyrim.ini", b"[Display]\r\nfGamma=1.0\r\n"),
            BTreeMap::from([(
                ("display".to_string(), "fgamma".to_string()),
                "1.0".to_string()
            )])
        );
    }

    #[test]
    fn diff_by_meaning() {
        let a = state(
            "# MO2\r\n+Patch\r\n-Off\r\n+Base\r\n+Gameplay_separator\r\n*DLC: Dawnguard\r\n+SKSE\r\n",
            "# x\r\n*Base.esm\r\n*Patch.esp\r\nOff.esp\r\n",
            "Skyrim.esm\r\nBase.esm\r\nPatch.esp\r\nOff.esp\r\n",
            &[
                ("settings.ini", "[General]\r\nLocalSettings=true\r\n"),
                ("Skyrim.ini", "[Display]\r\nfGamma=1.0\r\n"),
            ],
            Some(&[
                ("Patch", "1.0"),
                ("Off", ""),
                ("Base", "2.0"),
                ("SKSE", "2.2.6"),
                ("Gameplay_separator", ""),
            ]),
        );
        // Same meaning, other bytes: the game's plugins.txt header and LF, reordered INI keys.
        let same = state(
            "# MO2\r\n+Patch\r\n-Off\r\n+Base\r\n+Gameplay_separator\r\n*DLC: Dawnguard\r\n+SKSE\r\n",
            "# This file is used by Skyrim to keep track of your downloaded content.\n*Base.esm\n*Patch.esp\nOff.esp\n",
            "Skyrim.esm\r\nBase.esm\r\nPatch.esp\r\nOff.esp\r\n",
            &[
                (
                    "settings.ini",
                    "; c\r\n[general]\r\nlocalsettings = true\r\n",
                ),
                ("SKYRIM.INI", "[Display]\nfGamma=1.0"),
            ],
            Some(&[
                ("Patch", "1.0"),
                ("Off", ""),
                ("Base", "2.0"),
                ("SKSE", "2.2.6"),
                ("Gameplay_separator", ""),
            ]),
        );
        let d = diff(&a, &same, "a", "b");
        assert!(d.identical, "{d:?}");
        assert_eq!(detail(&d), None);

        let b = state(
            "# MO2\r\n+New Mod\r\n+Off\r\n+Patch\r\n-Base\r\n+Gameplay_separator\r\n+SKSE\r\n",
            "*Base.esm\r\nPatch.esp\r\n*Off.esp\r\n*New.esp\r\n",
            "Skyrim.esm\r\nBase.esm\r\nOff.esp\r\nPatch.esp\r\nNew.esp\r\n",
            &[
                ("settings.ini", "[General]\r\nLocalSettings=true\r\n"),
                ("Skyrim.ini", "[Display]\r\nfGamma=1.5\r\n"),
                ("lockedorder.txt", "Base.esm|1\r\n"),
            ],
            Some(&[
                ("Patch", "1.0"),
                ("Off", ""),
                ("Base", "2.1"),
                ("SKSE", "2.2.6"),
                ("New Mod", "1"),
                ("Gameplay_separator", ""),
            ]),
        );
        let d = diff(&a, &b, "a", "current");
        assert_eq!(d.mods_added, ["New Mod"]);
        assert!(d.mods_removed.is_empty());
        assert_eq!(d.mods_enabled, ["Off"]);
        assert_eq!(d.mods_disabled, ["Base"]);
        assert_eq!(
            d.mods_updated,
            [ModVersionChange {
                name: "Base".into(),
                from: Some("2.0".into()),
                to: Some("2.1".into())
            }]
        );
        assert_eq!(d.mods_moved, 1, "Off moved above Patch");
        assert_eq!(d.plugins_added, ["New.esp"]);
        assert_eq!(d.plugins_enabled, ["Off.esp"]);
        assert_eq!(d.plugins_disabled, ["Patch.esp"]);
        assert_eq!(d.plugins_moved, 1);
        assert_eq!(d.ini_changed, ["Skyrim.ini", "lockedorder.txt"]);
        assert!(!d.identical);
        let text = detail(&d).unwrap();
        assert_eq!(
            text,
            "добавлен «New Mod», включён «Off», выключен «Base», «Base» 2.0 → 2.1, 1 мод перемещён, \
             плагин добавлен: «New.esp», включён плагин «Off.esp», выключен плагин «Patch.esp», …"
        );
        let mut short = d.clone();
        short.mods_enabled.clear();
        short.mods_disabled.clear();
        short.mods_updated.clear();
        short.plugins_enabled.clear();
        short.plugins_disabled.clear();
        assert_eq!(
            detail(&short).unwrap(),
            "добавлен «New Mod», 1 мод перемещён, плагин добавлен: «New.esp», 1 плагин перемещён, \
             изменены Skyrim.ini, lockedorder.txt"
        );
        assert_eq!(
            title(TimelineEventKind::Install, &d),
            "Установлен «New Mod»"
        );
        assert_eq!(title(TimelineEventKind::Update, &d), "Обновлён «Base»");

        // Without mod sets on one side (an old backup), presence comes from modlist.txt and
        // files the partial side does not know are not "changed".
        let mut old = b.clone();
        old.mods = None;
        old.partial = true;
        old.files.retain(|(n, _)| n != "settings.ini");
        let d = diff(&old, &b, "x", "y");
        assert!(d.identical, "{d:?}");
    }

    #[test]
    fn russian_counts() {
        let mut d = SnapshotDiff {
            mods_added: (0..3).map(|i| format!("m{i}")).collect(),
            plugins_moved: 2,
            ..SnapshotDiff::default()
        };
        assert_eq!(detail(&d).unwrap(), "+3 мода, 2 плагина перемещено");
        d.mods_added.clear();
        d.mods_enabled = vec!["Improved Camera SE".into()];
        d.plugins_moved = 0;
        assert_eq!(detail(&d).unwrap(), "включён «Improved Camera SE»");
        assert_eq!(
            title(TimelineEventKind::Enable, &d),
            "Включён «Improved Camera SE»"
        );
        d.mods_enabled = (0..21).map(|i| format!("m{i}")).collect();
        assert_eq!(title(TimelineEventKind::Enable, &d), "Включён 21 мод");
        d.mods_enabled.truncate(5);
        assert_eq!(title(TimelineEventKind::Enable, &d), "Включено 5 модов");
        assert_eq!(detail(&d).unwrap(), "включено 5 модов");
        d.mods_enabled = (0..300)
            .map(|i| format!("very long mod name number {i}"))
            .collect();
        d.mods_disabled = vec!["x".repeat(400)];
        let t = detail(&d).unwrap();
        assert!(t.ends_with(", …"), "{t}");
        assert_eq!(
            refine_toggle(
                TimelineEventKind::Enable,
                &SnapshotDiff {
                    mods_disabled: vec!["a".into()],
                    ..Default::default()
                }
            ),
            TimelineEventKind::Disable
        );
    }
}
