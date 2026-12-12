//! «Рецепты», stage A «Сравнение»: two states of the build ([`State`]: a profile as it is on
//! disk now, or a «Машина времени» snapshot of any profile) compared for the UI
//! ([`BuildCompare`]). Pure: the caller loads the states.
//!
//! - **Mods.** A mod is in a side when its line is in that side's `modlist.txt` (separators,
//!   backups and the game's own `*` entries are not mods; a name listed twice counts once, its
//!   first line wins) or, when the side has a mod set (a profile now: the mods folder; a
//!   snapshot: its mod set), when its folder is there without a line: then it is in, disabled,
//!   as MO2 shows it at the end of the list. An old snapshot without a mod set has its lines
//!   only. Added / removed = only on the right / only on the left; enabled / disabled = on both
//!   sides, enabled on the right only / on the left only. Updated = on both sides, both with a
//!   mod set, another `meta.ini` version.
//! - **Places.** The rows as the «Моды» screen shows them: MO2's priority resolution
//!   ([`resolve_mod_list`]) of the side's `modlist.txt` against its mod set and the game's own
//!   entries the screen lists. A place is the priority the screen shows (`ModRow.priority`,
//!   0-based, «0042» there): 0 = the top row = the lowest priority = the last line of
//!   `modlist.txt`. The section of a mod is the separator above it on that screen (its name
//!   without `_separator`).
//! - **Moves.** Over the mods with a line and a row on both sides, those outside one longest
//!   common order ([`diff::moved_entries`]): the fewest single moves. A folder without a line
//!   has no order of its own (MO2 appends such folders after every listed row, by name), so it
//!   never counts as moved and does not shift the places of the listed rows. A separator that
//!   moved is not listed; mods that kept their order but not their section make a note (and the
//!   sides not identical).
//! - **Plugins.** As in [`diff`]: present = in `loadorder.txt` or `plugins.txt`, enabled = `*`
//!   in `plugins.txt`; places are 0-based in that load order (`Skyrim.esm` = 0), as MO2's
//!   plugin priority.
//! - **INI.** The profile INIs and `settings.ini`, per section and key (case-insensitive,
//!   comments and order ignored); a file a partial snapshot (an old backup) does not hold is not
//!   compared, a file missing from a full state is an empty one.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use doryx_core::ModKind;
use doryx_core::modlist::{ModListLine, ModListPrefix, parse_modlist};
use doryx_core::mods::{ForeignMod, ModFolder, resolve_mod_list};
use doryx_core::text::{cmp_fold, eq_fold, fold_case};

use crate::api::{
    BuildCompare, CompareSide, CompareSideInfo, IniFileChanges, IniKeyChange, ModMove,
    ModVersionChange, PluginMove,
};
use crate::ru;
use crate::timeline::capture::{ModFp, State};
use crate::timeline::diff::{self, Plugins, ini_entries, is_mod_name, moved_entries, plugins_of};

/// The INI files compared, in the order shown.
pub const INI_FILES: [&str; 4] = [
    "Skyrim.ini",
    "SkyrimPrefs.ini",
    "SkyrimCustom.ini",
    "settings.ini",
];

/// Notes.
pub const SAME_SIDE_NOTE: &str = "Слева и справа одно и то же состояние.";
pub const IDENTICAL_NOTE: &str = "Разницы нет: состояния совпадают.";
/// Two profiles now: one mods folder.
pub const PROFILES_NOTE: &str =
    "Разные профили: папка модов общая, поэтому разница — в основном включено / выключено.";
/// Different profiles with a snapshot on a side (its mod set is of its own time).
pub const PROFILES_SNAPSHOT_NOTE: &str =
    "Разные профили: разница — в основном включено / выключено.";

/// One side to compare.
pub struct SideInput<'a> {
    pub side: CompareSide,
    /// Russian: «Профиль «X» сейчас», «Снимок 24.11 14:03 — …».
    pub title: String,
    /// ISO time of a snapshot; `None` = now.
    pub at: Option<String>,
    /// «24.11 14:03» of a snapshot (for the notes); `None` = now.
    pub when: Option<String>,
    pub state: &'a State,
}

impl SideInput<'_> {
    /// «профиля «X»» / «снимка 24.11 14:03» (genitive, for the notes).
    fn of(&self) -> String {
        match &self.when {
            Some(w) => format!("снимка {w}"),
            None => format!("профиля «{}»", self.state.profile),
        }
    }
}

/// A mod row of the «Моды» screen.
#[derive(Debug, Clone)]
struct Row {
    key: String,
    name: String,
    /// The screen's priority (0-based).
    place: usize,
    section: Option<String>,
}

/// One side, read.
struct Analysed {
    /// The mods of the side: folded name → (spelling, enabled).
    mods: HashMap<String, (String, bool)>,
    /// The mods with a line and a row, in screen order (top first).
    rows: Vec<Row>,
    /// Of `mods`, the folders without a line (disabled). Empty without a mod set.
    unlisted: usize,
    plugins: Plugins,
}

/// Whether a `modlist.txt` line is a mod (not a separator, backup, `*` entry or `overwrite`).
fn is_mod_line(l: &ModListLine) -> bool {
    l.prefix != ModListPrefix::Foreign && is_mod_name(&l.name) && !eq_fold(&l.name, "overwrite")
}

/// The mods of a side: its mod lines (folded name → (spelling, enabled); the first line wins),
/// plus, with a mod set, the mod folders no line names (disabled); and how many those are.
fn side_mods(
    lines: &[ModListLine],
    set: Option<&[ModFp]>,
) -> (HashMap<String, (String, bool)>, usize) {
    let mut out: HashMap<String, (String, bool)> = HashMap::new();
    for l in lines.iter().filter(|l| is_mod_line(l)) {
        out.entry(fold_case(&l.name).into_owned())
            .or_insert_with(|| (l.name.clone(), l.prefix.enabled()));
    }
    let Some(set) = set else {
        return (out, 0);
    };
    // A line of any kind names its folder (as MO2 matches them).
    let named: HashSet<String> = lines
        .iter()
        .map(|l| fold_case(&l.name).into_owned())
        .collect();
    let mut unlisted = 0;
    for m in set.iter().filter(|m| is_mod_name(&m.name)) {
        let k = fold_case(&m.name).into_owned();
        if !named.contains(&k) && !out.contains_key(&k) {
            out.insert(k, (m.name.clone(), false));
            unlisted += 1;
        }
    }
    (out, unlisted)
}

/// (mods, enabled) of a profile's `modlist.txt` with the mods folder's set, counted as
/// [`compare`] counts a side.
pub fn mod_counts(modlist: &[u8], set: Option<&[ModFp]>) -> (usize, usize) {
    let (m, _) = side_mods(&parse_modlist(modlist), set);
    let on = m.values().filter(|(_, e)| *e).count();
    (m.len(), on)
}

fn analyse(st: &State, foreign: &[ForeignMod], mods_dir: &Path) -> Analysed {
    let lines = st
        .file("modlist.txt")
        .map(parse_modlist)
        .unwrap_or_default();
    let (mods, unlisted) = side_mods(&lines, st.mods.as_deref());
    // The folders MO2 would find: the mod set, or (an old snapshot without one) every name
    // the list has.
    let mut seen: HashSet<String> = HashSet::new();
    let names: Vec<String> = match &st.mods {
        Some(set) => set.iter().map(|m| m.name.clone()).collect(),
        None => lines
            .iter()
            .filter(|l| l.prefix != ModListPrefix::Foreign)
            .map(|l| l.name.clone())
            .collect(),
    };
    let folders: Vec<ModFolder> = names
        .into_iter()
        .filter(|n| seen.insert(fold_case(n).into_owned()))
        .map(|n| ModFolder {
            path: mods_dir.join(&n),
            name: n,
        })
        .collect();
    let metas = std::iter::repeat_with(|| (None, None))
        .take(folders.len())
        .collect();
    let (entries, _) = resolve_mod_list(&lines, folders, metas, foreign.to_vec());
    // Only listed mods get a row here: a folder without a line has no order of its own.
    let mut rows = Vec::new();
    let mut section: Option<String> = None;
    for e in &entries {
        match e.kind {
            ModKind::Separator => section = Some(e.display_name.clone()),
            ModKind::Regular if e.in_modlist => rows.push(Row {
                key: fold_case(&e.name).into_owned(),
                name: e.name.clone(),
                place: e.priority as usize,
                section: section.clone(),
            }),
            _ => {}
        }
    }
    Analysed {
        mods,
        rows,
        unlisted,
        plugins: plugins_of(st),
    }
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort_by(|a, b| cmp_fold(a, b));
    v
}

/// The file's name as the state holds it.
fn file_name<'a>(st: &'a State, name: &str) -> Option<&'a str> {
    st.files
        .iter()
        .find(|(n, _)| eq_fold(n, name))
        .map(|(n, _)| n.as_str())
}

/// The INI changes of one file; `None` when it is not compared.
fn ini_changes(name: &str, left: &State, right: &State) -> Option<Vec<IniKeyChange>> {
    let (a, b) = (left.file(name), right.file(name));
    // A partial snapshot (an old backup) does not know the file it lacks.
    if (a.is_none() && left.partial) || (b.is_none() && right.partial) || a == b {
        return None;
    }
    let (ma, mb) = (
        a.map(ini_entries).unwrap_or_default(),
        b.map(ini_entries).unwrap_or_default(),
    );
    let keys: BTreeSet<&(String, String)> = ma.keys().chain(mb.keys()).collect();
    let mut out = Vec::new();
    for k in keys {
        let (ea, eb) = (ma.get(k), mb.get(k));
        let (va, vb) = (ea.map(|e| e.value.clone()), eb.map(|e| e.value.clone()));
        if va == vb {
            continue;
        }
        let Some(e) = eb.or(ea) else { continue };
        out.push(IniKeyChange {
            section: e.section.clone(),
            key: e.key.clone(),
            left: va,
            right: vb,
        });
    }
    Some(out)
}

fn info(s: &SideInput, a: &Analysed) -> CompareSideInfo {
    CompareSideInfo {
        side: s.side.clone(),
        title: s.title.clone(),
        profile: s.state.profile.clone(),
        at: s.at.clone(),
        mods: a.mods.len(),
        enabled: a.mods.values().filter(|(_, on)| *on).count(),
        plugins: a.plugins.active.len(),
    }
}

/// `left` → `right`. `foreign` = the game's own entries the «Моды» screen lists (for the
/// places), `mods_dir` = the instance's mods folder. `ms` is left 0 for the caller.
pub fn compare(
    left: &SideInput,
    right: &SideInput,
    foreign: &[ForeignMod],
    mods_dir: &Path,
) -> BuildCompare {
    let la = analyse(left.state, foreign, mods_dir);
    let ra = analyse(right.state, foreign, mods_dir);

    // Mods.
    let only = |a: &Analysed, b: &Analysed| {
        sorted(
            a.mods
                .iter()
                .filter(|(k, _)| !b.mods.contains_key(*k))
                .map(|(_, (n, _))| n.clone())
                .collect(),
        )
    };
    let mods_added = only(&ra, &la);
    let mods_removed = only(&la, &ra);
    let (mut mods_enabled, mut mods_disabled) = (Vec::new(), Vec::new());
    for (k, (n, on)) in &ra.mods {
        match la.mods.get(k) {
            Some((_, was)) if was != on => {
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
    if left.state.mods.is_some() && right.state.mods.is_some() {
        for (k, (n, _)) in &ra.mods {
            if !la.mods.contains_key(k) {
                continue;
            }
            if let (Some(a), Some(b)) = (left.state.find_mod(n), right.state.find_mod(n))
                && a.version != b.version
            {
                mods_updated.push(ModVersionChange {
                    name: n.clone(),
                    from: a.version.clone(),
                    to: b.version.clone(),
                });
            }
        }
    }
    mods_updated.sort_by(|a, b| cmp_fold(&a.name, &b.name));
    let keys = |a: &Analysed| a.rows.iter().map(|r| r.key.clone()).collect::<Vec<_>>();
    let left_rows: HashMap<&str, &Row> = la.rows.iter().map(|r| (r.key.as_str(), r)).collect();
    let moved = moved_entries(&keys(&la), &keys(&ra));
    let mods_moved: Vec<ModMove> = moved
        .iter()
        .filter_map(|&j| {
            let r = &ra.rows[j];
            let l = left_rows.get(r.key.as_str())?;
            Some(ModMove {
                name: r.name.clone(),
                from: l.place,
                to: r.place,
                from_section: l.section.clone(),
                to_section: r.section.clone(),
            })
        })
        .collect();
    // Mods that kept their order but not their section (a separator moved, came or went, or
    // was renamed): no move, yet not the same list.
    let resectioned = ra
        .rows
        .iter()
        .enumerate()
        .filter(|(j, r)| {
            moved.binary_search(j).is_err()
                && left_rows
                    .get(r.key.as_str())
                    .is_some_and(|l| l.section != r.section)
        })
        .count();

    // Plugins.
    let (qa, qb) = (&la.plugins, &ra.plugins);
    let pc = diff::plugin_changes(qa, qb);
    let left_place: HashMap<String, usize> = qa
        .order
        .iter()
        .enumerate()
        .map(|(i, n)| (fold_case(n).into_owned(), i))
        .collect();
    let plugins_moved: Vec<PluginMove> = moved_entries(&qa.order, &qb.order)
        .into_iter()
        .filter_map(|j| {
            let n = &qb.order[j];
            Some(PluginMove {
                plugin: n.clone(),
                from: *left_place.get(fold_case(n).as_ref())?,
                to: j,
            })
        })
        .collect();

    // INI.
    let ini: Vec<IniFileChanges> = INI_FILES
        .iter()
        .filter_map(|name| {
            let changes = ini_changes(name, left.state, right.state)?;
            (!changes.is_empty()).then(|| IniFileChanges {
                file: file_name(right.state, name)
                    .or_else(|| file_name(left.state, name))
                    .unwrap_or(name)
                    .to_string(),
                changes,
            })
        })
        .collect();

    let mut out = BuildCompare {
        left: info(left, &la),
        right: info(right, &ra),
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
        ini,
        identical: false,
        notes: Vec::new(),
        ms: 0,
    };
    out.identical = is_empty(&out) && resectioned == 0;
    out.notes = notes(left, right, &la, &ra, out.identical, resectioned);
    out
}

/// Nothing differs.
pub fn is_empty(c: &BuildCompare) -> bool {
    c.mods_added.is_empty()
        && c.mods_removed.is_empty()
        && c.mods_enabled.is_empty()
        && c.mods_disabled.is_empty()
        && c.mods_updated.is_empty()
        && c.mods_moved.is_empty()
        && c.plugins_added.is_empty()
        && c.plugins_removed.is_empty()
        && c.plugins_enabled.is_empty()
        && c.plugins_disabled.is_empty()
        && c.plugins_moved.is_empty()
        && c.ini.is_empty()
}

/// «у 1 мода», «у 5 модов».
const MODS_GEN: [&str; 3] = ["мода", "модов", "модов"];
/// «1 мод», «3 мода», «5 модов».
const MODS: [&str; 3] = ["мод", "мода", "модов"];

fn notes(
    left: &SideInput,
    right: &SideInput,
    la: &Analysed,
    ra: &Analysed,
    identical: bool,
    resectioned: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    let same = left.side == right.side;
    if same {
        out.push(SAME_SIDE_NOTE.to_string());
    } else if identical {
        out.push(IDENTICAL_NOTE.to_string());
    }
    if resectioned > 0 {
        out.push(format!(
            "У {} другой раздел, хотя сами моды не переставлены: разделы перенесены, добавлены \
             или переименованы.",
            ru::count(resectioned, MODS_GEN)
        ));
    }
    if !eq_fold(&left.state.profile, &right.state.profile) {
        let now = |s: &SideInput| matches!(s.side, CompareSide::Profile { .. });
        // Only two profiles now share one mods folder; a snapshot has the set of its time.
        out.push(if now(left) && now(right) {
            PROFILES_NOTE.to_string()
        } else {
            PROFILES_SNAPSHOT_NOTE.to_string()
        });
    }
    // (side, the other side, its analysis, the side is the left one)
    let pairs: &[(&SideInput, &SideInput, &Analysed, bool)] = if same {
        &[(left, right, ra, true)]
    } else {
        &[(left, right, ra, true), (right, left, la, false)]
    };
    for (s, other, oa, is_left) in pairs {
        let Some(when) = &s.when else { continue };
        if s.state.mods.is_none() {
            let mut note = format!(
                "Снимок {when} — из старой резервной копии: набора модов в нём нет, поэтому \
                 версии модов не сравниваются."
            );
            // The other side counts its folders without a line; this one knows lines only.
            if !same && other.state.mods.is_some() && oa.unlisted > 0 {
                note.push_str(&format!(
                    " Моды без строки в списке {} здесь могут оказаться среди {}, хотя их папки \
                     тогда, возможно, уже были.",
                    other.of(),
                    if *is_left {
                        "добавленных"
                    } else {
                        "убранных"
                    }
                ));
            }
            out.push(note);
        }
        if s.state.partial {
            out.push(format!(
                "В снимке {when} есть не все файлы профиля: INI, которых в нём нет, не \
                 сравниваются."
            ));
        }
    }
    // Mod folders without a line: in the side, disabled.
    let analysed: &[(&SideInput, &Analysed)] = if same {
        &[(left, la)]
    } else {
        &[(left, la), (right, ra)]
    };
    for (s, a) in analysed {
        let n = a.unlisted;
        if n == 0 {
            continue;
        }
        let one = n % 10 == 1 && n % 100 != 11;
        out.push(format!(
            "{} без строки в списке {} {}, как в MO2.",
            ru::count(n, MODS),
            s.of(),
            if one {
                "считается выключенным"
            } else {
                "считаются выключенными"
            }
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genitive_counts() {
        assert_eq!(ru::count(1, MODS_GEN), "1 мода");
        assert_eq!(ru::count(21, MODS_GEN), "21 мода");
        assert_eq!(ru::count(3, MODS_GEN), "3 модов");
        assert_eq!(ru::count(75, MODS_GEN), "75 модов");
    }
}
