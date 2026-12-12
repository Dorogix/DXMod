//! `<instance>\dxmod\timeline\list-edits.json`: what DXMod's own list edits (MO2 parity, part 1,
//! [`crate::listedit`]) change in a way the snapshots alone would misread:
//!
//! - **renames** (`renameMod` / `renameSeparator`): folder `A` became `B`. A snapshot names `A`,
//!   the build now `B`: [`align`] puts `B` in place of `A` on the older side, so a diff shows
//!   «переименован «A» → «B»» (`SnapshotDiff.modsRenamed`) instead of a removal and an addition,
//!   a profile opened later sees no change made «вне DXMod», and a restore of a snapshot from
//!   before the rename keeps the mod under its current name (with the snapshot's place and
//!   state). Names chain (`A` → `B` → `C`) and work both ways (a diff from a newer state to an
//!   older one shows `C` → `A`);
//! - **versions** (`setModInfo`): the `meta.ini` version of a mod changed by hand. Only a
//!   metadata change: a diff does not show it as an update and a restore does not take the mod
//!   for a replaced one (it never tries to bring an «older version» back);
//! - **swaps** (`restoreModBackup`): the mod's folder went to `dxmod\replaced` and a copy came in
//!   under the same name (often with the same version). A restore of a snapshot from before it
//!   brings that very folder back (matched by its fingerprint: the move keeps its time and size)
//!   — see [`super::restore::plan_with`];
//! - **plugin moves** (`setPluginOptional`, MO2 parity part 3 stage 2): a plugin went from `from` to
//!   `to` inside the mod's folder (`X.esp` ↔ `optional\X.esp`). Neither the lists nor the mod set
//!   see where a file lies inside a folder, so a restore of a snapshot from before the move puts
//!   the file back ([`plugin_moves_since`]).
//!
//! The records stay (like `outside.json`): a later folder of the same name is a rare case, and
//! nothing of a profile is hidden while its lists name it. Written crash-safely under the
//! timeline lock; a file that cannot be read counts as empty.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use doryx_core::Instance;
use doryx_core::modlist::{ModListPrefix, parse_modlist};
use doryx_core::text::fold_case;
use serde::{Deserialize, Serialize};

use super::capture::State;
use super::diff;
use crate::api::{ModRename, SnapshotDiff};

/// The file inside `<instance>\dxmod\timeline`.
pub const FILE: &str = "list-edits.json";
/// Its `format`.
pub const FORMAT: &str = "dxmod-timeline-list-edits";

/// One folder rename.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameRec {
    pub from: String,
    pub to: String,
    pub ms: i64,
}

/// One version set by hand (the cleaned `meta.ini` values, as a snapshot holds them).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionRec {
    #[serde(rename = "mod")]
    pub name: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub ms: i64,
}

/// One mod folder replaced by a copy (`kept` = where the old folder went).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwapRec {
    #[serde(rename = "mod")]
    pub name: String,
    pub kept: String,
    pub ms: i64,
}

/// One plugin moved inside a mod folder (paths relative to the folder, `\`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveRec {
    #[serde(rename = "mod")]
    pub name: String,
    pub from: String,
    pub to: String,
    pub ms: i64,
}

/// A plugin to put back by a restore ([`plugin_moves_since`]): in mod `name` (its current
/// folder name), from `now` to `then` (relative to the folder).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveBack {
    pub name: String,
    pub now: String,
    pub then: String,
}

/// The whole file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListEdits {
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub renames: Vec<RenameRec>,
    #[serde(default)]
    pub versions: Vec<VersionRec>,
    #[serde(default)]
    pub swaps: Vec<SwapRec>,
    /// Profiles renamed (`renameProfile`, MO2 parity part 2): the events moved to the new name,
    /// but a snapshot names the profile it was taken of — a restore of a snapshot of `from` in
    /// `to` is allowed ([`profile_became`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<RenameRec>,
    /// Plugins moved inside a mod folder (`setPluginOptional`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<MoveRec>,
}

/// The plugins moved since `since` (Unix ms) that a restore of the state of that time puts back:
/// per plugin (its mod as renamed since, its file name), where it was before the first of those
/// moves and where the last one put it; a plugin back where it was is left out. Mod names follow
/// the folder renames made after each move.
pub fn plugin_moves_since(e: &ListEdits, since: i64) -> Vec<MoveBack> {
    // A move at the time of the snapshot's event is already in it (recorded just before it).
    let mut moves: Vec<&MoveRec> = e.moves.iter().filter(|m| m.ms > since).collect();
    moves.sort_by_key(|m| m.ms);
    let mut renames: Vec<&RenameRec> = e.renames.iter().collect();
    renames.sort_by_key(|r| r.ms);
    let mut out: Vec<MoveBack> = Vec::new();
    for m in moves {
        let mut name = m.name.clone();
        for r in renames.iter().filter(|r| r.ms > m.ms) {
            if fold(&r.from) == fold(&name) {
                name = r.to.clone();
            }
        }
        // The next move of a plugin starts where the last one put it.
        match out.iter_mut().find(|b| fold(&b.name) == fold(&name) && fold(&b.now) == fold(&m.from)) {
            Some(b) => b.now = m.to.clone(),
            None => out.push(MoveBack { name, now: m.to.clone(), then: m.from.clone() }),
        }
    }
    out.retain(|b| fold(&b.now) != fold(&b.then));
    out
}

/// Whether profile `from` became `to` by DXMod's renames (in their order; names compared
/// ignoring case, as profile folders are).
pub fn profile_became(e: &ListEdits, from: &str, to: &str) -> bool {
    let mut cur = fold_case(from).into_owned();
    let to = fold_case(to).into_owned();
    if cur == to {
        return true;
    }
    let mut renames: Vec<&RenameRec> = e.profiles.iter().collect();
    renames.sort_by_key(|r| r.ms);
    for r in renames {
        if fold_case(&r.from) == cur.as_str() {
            cur = fold_case(&r.to).into_owned();
        }
    }
    cur == to
}

/// `<instance>\dxmod\timeline\list-edits.json`.
pub fn path(inst: &Instance) -> PathBuf {
    super::timeline_dir(inst).join(FILE)
}

/// The records of `inst` (none when the file is missing or cannot be read).
pub fn load(inst: &Instance) -> ListEdits {
    std::fs::read(path(inst))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

/// Folded names joined by renames (union–find; a name never renamed is its own class).
struct Classes {
    parent: HashMap<String, String>,
}

impl Classes {
    fn of(e: &ListEdits) -> Classes {
        let mut c = Classes {
            parent: HashMap::new(),
        };
        for r in &e.renames {
            let (a, b) = (c.find(&fold(&r.from)), c.find(&fold(&r.to)));
            if a != b {
                c.parent.insert(a, b);
            }
        }
        c
    }

    fn find(&mut self, k: &str) -> String {
        let mut cur = k.to_string();
        let mut seen = Vec::new();
        while let Some(p) = self.parent.get(&cur) {
            seen.push(cur.clone());
            cur = p.clone();
        }
        for s in seen {
            self.parent.insert(s, cur.clone());
        }
        cur
    }

    fn known(&self, k: &str) -> bool {
        self.parent.contains_key(k) || self.parent.values().any(|v| v == k)
    }
}

fn fold(s: &str) -> String {
    fold_case(s).into_owned()
}

/// Folded name → spelling of every folder of the mod set and every line of `modlist.txt`
/// (unmanaged lines are not folders).
fn names(st: &State) -> HashMap<String, String> {
    let mut out: HashMap<String, String> = HashMap::new();
    for m in st.mods.iter().flatten() {
        out.entry(fold(&m.name)).or_insert_with(|| m.name.clone());
    }
    for (n, _) in diff::modlist_entries(st) {
        out.entry(fold(&n)).or_insert(n);
    }
    out
}

/// `modlist.txt` bytes with the names of `map` (folded → new spelling) replaced; every other
/// byte (prefixes, comments, line ends) kept.
pub fn rename_lines(data: &[u8], map: &HashMap<String, String>) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 64);
    for raw in data.split_inclusive(|&c| c == b'\n') {
        let line = raw.strip_suffix(b"\n").unwrap_or(raw);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let eol = &raw[line.len()..];
        let parsed = parse_modlist(line).into_iter().next();
        match parsed {
            Some(l) if l.prefix != ModListPrefix::Foreign && map.contains_key(&fold(&l.name)) => {
                let prefix: &[u8] = match l.prefix {
                    ModListPrefix::Disabled => b"-",
                    ModListPrefix::Enabled | ModListPrefix::Bare => b"+",
                    ModListPrefix::Foreign => b"*",
                };
                out.extend_from_slice(prefix);
                out.extend_from_slice(map[&fold(&l.name)].as_bytes());
                out.extend_from_slice(eol);
            }
            _ => out.extend_from_slice(raw),
        }
    }
    out
}

/// Whether versions `a` and `b` of the mods of class `class` are joined by hand-set versions.
fn versions_joined(
    e: &ListEdits,
    classes: &mut Classes,
    class: &str,
    a: &Option<String>,
    b: &Option<String>,
) -> bool {
    let norm = |v: &Option<String>| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let (a, b) = (norm(a), norm(b));
    let edges: Vec<(Option<String>, Option<String>)> = e
        .versions
        .iter()
        .filter(|v| classes.find(&fold(&v.name)) == class)
        .map(|v| (norm(&v.from), norm(&v.to)))
        .collect();
    let mut seen: HashSet<Option<String>> = HashSet::from([a.clone()]);
    let mut todo = vec![a];
    while let Some(cur) = todo.pop() {
        if cur == b {
            return true;
        }
        for (x, y) in &edges {
            let next = if *x == cur {
                y
            } else if *y == cur {
                x
            } else {
                continue;
            };
            if seen.insert(next.clone()) {
                todo.push(next.clone());
            }
        }
    }
    false
}

/// `from` as `to` names and versions it (see the module docs): the folders and `modlist.txt`
/// lines DXMod renamed between the two take `to`'s names, and versions set by hand take `to`'s
/// version. Returns the aligned state and the renamed pairs (`from`'s name, `to`'s name), sorted.
pub fn align(from: &State, to: &State, e: &ListEdits) -> (State, Vec<(String, String)>) {
    if e.renames.is_empty() && e.versions.is_empty() {
        return (from.clone(), Vec::new());
    }
    let mut classes = Classes::of(e);
    let (a, b) = (names(from), names(to));
    // The newest rename target first: the pick when a class has several candidates.
    let order: Vec<String> = e.renames.iter().rev().map(|r| fold(&r.to)).collect();
    let mut map: HashMap<String, String> = HashMap::new();
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    let mut gone: Vec<(&String, &String)> = a.iter().filter(|(k, _)| !b.contains_key(*k)).collect();
    gone.sort();
    for (k, spelled) in gone {
        if !classes.known(k) {
            continue;
        }
        let root = classes.find(k);
        let mut cands: Vec<&String> = b
            .keys()
            .filter(|t| !a.contains_key(*t) && !taken.contains(*t))
            .filter(|t| classes.known(t) && classes.find(t) == root)
            .collect();
        cands.sort();
        let pick = match cands.as_slice() {
            [] => continue,
            [one] => (*one).clone(),
            many => order
                .iter()
                .find(|o| many.contains(o))
                .cloned()
                .unwrap_or_else(|| many[0].clone()),
        };
        taken.insert(pick.clone());
        map.insert(k.clone(), b[&pick].clone());
        pairs.push((spelled.clone(), b[&pick].clone()));
    }
    let mut st = from.clone();
    if !map.is_empty() {
        if let Some(mods) = st.mods.as_mut() {
            for m in mods.iter_mut() {
                if let Some(n) = map.get(&fold(&m.name)) {
                    m.name = n.clone();
                }
            }
            mods.sort_by_key(|m| fold(&m.name));
        }
        if let Some(f) = st
            .files
            .iter_mut()
            .find(|(n, _)| n.eq_ignore_ascii_case("modlist.txt"))
        {
            f.1 = rename_lines(&f.1, &map);
        }
        // A tool's output mod (`[custom_overwrites]`) follows the rename too.
        if let Some(f) = st
            .files
            .iter_mut()
            .find(|(n, _)| n.eq_ignore_ascii_case("settings.ini"))
        {
            for (k, v) in &map {
                if let Some(b) = crate::tools::overwrites::rename_custom_overwrites(&f.1, k, v) {
                    f.1 = b;
                }
            }
        }
    }
    if !e.versions.is_empty()
        && let (Some(mods), Some(_)) = (st.mods.as_mut(), to.mods.as_ref())
    {
        for m in mods.iter_mut() {
            let Some(t) = to.find_mod(&m.name) else { continue };
            if t.version == m.version {
                continue;
            }
            let class = classes.find(&fold(&m.name));
            if versions_joined(e, &mut classes, &class, &m.version, &t.version) {
                m.version = t.version.clone();
            }
        }
    }
    pairs.sort();
    (st, pairs)
}

/// [`diff::diff`] of `from` → `to` with DXMod's list edits ([`align`]): renamed mods in
/// `modsRenamed` (not removed and added), hand-set versions not updates.
pub fn diff_edited(from: &State, to: &State, from_id: &str, to_id: &str, e: &ListEdits) -> SnapshotDiff {
    let (aligned, pairs) = align(from, to, e);
    let mut d = diff::diff(&aligned, to, from_id, to_id);
    d.mods_renamed = pairs
        .into_iter()
        .filter(|(f, t)| diff::is_mod_name(f) && diff::is_mod_name(t))
        .map(|(from, to)| ModRename { from, to })
        .collect();
    d.identical = diff::is_empty(&d);
    d
}

/// The names of the mods with a swap record (folded).
pub fn swapped(e: &ListEdits) -> HashSet<String> {
    e.swaps.iter().map(|s| fold(&s.name)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::capture::ModFp;

    fn fp(name: &str, version: Option<&str>) -> ModFp {
        ModFp {
            name: name.into(),
            version: version.map(str::to_string),
            nexus: None,
            file: None,
            mtime: 1,
            size: 1,
        }
    }

    fn st(modlist: &str, mods: &[(&str, Option<&str>)]) -> State {
        let mut m: Vec<ModFp> = mods.iter().map(|(n, v)| fp(n, *v)).collect();
        m.sort_by_key(|x| fold(&x.name));
        State {
            profile: "Default".into(),
            files: vec![("modlist.txt".into(), modlist.as_bytes().to_vec())],
            mods: Some(m),
            partial: false,
        }
    }

    fn rename(from: &str, to: &str, ms: i64) -> RenameRec {
        RenameRec { from: from.into(), to: to.into(), ms }
    }

    fn mv(name: &str, from: &str, to: &str, ms: i64) -> MoveRec {
        MoveRec { name: name.into(), from: from.into(), to: to.into(), ms }
    }

    #[test]
    fn plugin_moves_are_put_back_from_where_the_last_one_left_them() {
        let e = ListEdits {
            moves: vec![
                mv("Patch Mod", "Patch.esp", r"optional\Patch.esp", 10),
                mv("Patch Mod", r"optional\Patch.esp", "Patch.esp", 20),
                mv("Patch Mod", "Patch.esp", r"optional\Patch.esp", 30),
                mv("Other", r"optional\Old.esp", "Old.esp", 40),
                mv("Other", "Gone.esp", r"optional\Gone.esp", 5),
            ],
            renames: vec![rename("Patch Mod", "Патч", 35), rename("Other", "Other 2", 1)],
            ..ListEdits::default()
        };
        let patch = MoveBack { name: "Патч".into(), now: r"optional\Patch.esp".into(), then: "Patch.esp".into() };
        let old = MoveBack { name: "Other".into(), now: "Old.esp".into(), then: r"optional\Old.esp".into() };
        // Since 9: three moves of Patch.esp (it ends in `optional`; its mod renamed after them);
        // Old.esp back from `optional`; Gone.esp, moved before the snapshot, is left as it is.
        assert_eq!(plugin_moves_since(&e, 9), [patch.clone(), old.clone()]);
        // Since 15 Patch.esp went back to the root and out again: it is where it was.
        assert_eq!(plugin_moves_since(&e, 15), std::slice::from_ref(&old));
        assert_eq!(plugin_moves_since(&e, 25), [patch, old]);
        // Out and back since the snapshot: nothing to put back.
        let e2 = ListEdits { moves: e.moves[..2].to_vec(), ..ListEdits::default() };
        assert!(plugin_moves_since(&e2, 0).is_empty());
        // A move at the very time of the snapshot's event is in that snapshot already.
        assert!(plugin_moves_since(&e, 40).is_empty());
        // The records in the file (serde names); an older file without them still reads.
        let json = serde_json::to_value(&e).unwrap();
        assert_eq!(json["moves"][0], serde_json::json!({"mod": "Patch Mod", "from": "Patch.esp", "to": r"optional\Patch.esp", "ms": 10}));
        let older: ListEdits = serde_json::from_str(r#"{"format":"x","version":1,"renames":[]}"#).unwrap();
        assert!(older.moves.is_empty());
    }

    #[test]
    fn profile_renames_chain_in_their_order() {
        let e = ListEdits { profiles: vec![rename("B", "C", 2), rename("A", "b", 1)], ..ListEdits::default() };
        assert!(profile_became(&e, "A", "C"));
        assert!(profile_became(&e, "a", "c"));
        assert!(profile_became(&e, "B", "C"));
        assert!(profile_became(&e, "X", "x"), "the same profile");
        assert!(!profile_became(&e, "C", "A"), "not backwards");
        assert!(!profile_became(&e, "X", "C"));
        // Old files without the key read; an empty list is not written.
        let old: ListEdits = serde_json::from_str(r#"{"format":"x","version":1,"renames":[]}"#).unwrap();
        assert!(old.profiles.is_empty());
        assert!(!serde_json::to_string(&old).unwrap().contains("profiles"));
    }

    #[test]
    fn a_renamed_mod_is_a_rename_both_ways_and_chained() {
        let old = st("# h\r\n+A\r\n-Sec_separator\r\n+Other\r\n", &[("A", Some("1")), ("Sec_separator", None), ("Other", None)]);
        let new = st("# h\r\n+C\r\n-Part_separator\r\n+Other\r\n", &[("C", Some("1")), ("Part_separator", None), ("Other", None)]);
        let e = ListEdits {
            renames: vec![rename("A", "B", 1), rename("b", "C", 2), rename("Sec_separator", "Part_separator", 3)],
            ..ListEdits::default()
        };
        let plain = diff::diff(&old, &new, "a", "b");
        assert_eq!((plain.mods_added.clone(), plain.mods_removed.clone()), (vec!["C".to_string()], vec!["A".to_string()]));
        let d = diff_edited(&old, &new, "a", "b", &e);
        assert!(d.mods_added.is_empty() && d.mods_removed.is_empty() && d.mods_moved == 0, "{d:?}");
        assert_eq!(d.mods_renamed, [ModRename { from: "A".into(), to: "C".into() }]);
        assert!(!d.identical);
        assert_eq!(diff::detail(&d).as_deref(), Some("переименован «A» → «C»"));
        // Backwards: the newer name back to the older one.
        let back = diff_edited(&new, &old, "b", "a", &e);
        assert_eq!(back.mods_renamed, [ModRename { from: "C".into(), to: "A".into() }]);
        // The aligned modlist keeps every other byte.
        let (aligned, pairs) = align(&old, &new, &e);
        assert_eq!(aligned.file("modlist.txt").unwrap(), b"# h\r\n+C\r\n-Part_separator\r\n+Other\r\n");
        assert_eq!(pairs.len(), 2);
        // Without records nothing is aligned.
        assert_eq!(align(&old, &new, &ListEdits::default()).0, old);
    }

    #[test]
    fn a_state_change_with_a_rename_shows_both() {
        let old = st("+A\r\n+Other\r\n", &[("A", None), ("Other", None)]);
        let new = st("-B\r\n+Other\r\n", &[("B", None), ("Other", None)]);
        let e = ListEdits { renames: vec![rename("A", "B", 1)], ..ListEdits::default() };
        let d = diff_edited(&old, &new, "a", "b", &e);
        assert_eq!(d.mods_disabled, ["B"]);
        assert_eq!(d.mods_renamed.len(), 1);
    }

    #[test]
    fn hand_set_versions_are_no_update_but_a_real_one_is() {
        let old = st("+A\r\n", &[("A", Some("1.0"))]);
        let edited = st("+A\r\n", &[("A", Some("1.1"))]);
        let e = ListEdits {
            versions: vec![VersionRec { name: "A".into(), from: Some("1.0".into()), to: Some("1.1".into()), ms: 1 }],
            ..ListEdits::default()
        };
        assert!(diff_edited(&old, &edited, "a", "b", &e).identical);
        assert!(diff_edited(&edited, &old, "b", "a", &e).identical);
        let updated = st("+A\r\n", &[("A", Some("2.0"))]);
        let d = diff_edited(&old, &updated, "a", "b", &e);
        assert_eq!(d.mods_updated.len(), 1);
        // Versions follow a rename.
        let renamed = st("+B\r\n", &[("B", Some("1.1"))]);
        let e2 = ListEdits { renames: vec![rename("A", "B", 2)], ..e };
        let d = diff_edited(&old, &renamed, "a", "b", &e2);
        assert!(d.mods_updated.is_empty() && d.mods_renamed.len() == 1, "{d:?}");
        // From nothing to a version and on.
        let none = st("+A\r\n", &[("A", None)]);
        let e3 = ListEdits {
            versions: vec![
                VersionRec { name: "A".into(), from: None, to: Some("1.0".into()), ms: 1 },
                VersionRec { name: "a".into(), from: Some("1.0".into()), to: Some("1.1".into()), ms: 2 },
            ],
            ..ListEdits::default()
        };
        assert!(diff_edited(&none, &edited, "a", "b", &e3).identical);
    }

    #[test]
    fn rename_lines_keeps_prefixes_and_line_ends() {
        let map: HashMap<String, String> = [("a".to_string(), "Б".to_string())].into();
        assert_eq!(rename_lines(b"# x\r\n-A\r\n+b\n*A\r\nA", &map), "# x\r\n-Б\r\n+b\n*A\r\n+Б".as_bytes());
    }
}
