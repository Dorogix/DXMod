//! The plan (design note §5.3): groups of the last scan with the open profile's view (enabled,
//! winner, keeper), what linking frees, the skips the plan already knows, risk notes, totals.
//! No file is read here.

use std::collections::{BTreeMap, HashMap, HashSet};

use doryx_core::text::fold_case;
use doryx_dedup::fsops::{ATTR_IGNORED, FileId};
use doryx_dedup::hash::Digest;
use doryx_dedup::links::LinksFile;
use doryx_dedup::ops::CHUNK;
use doryx_dedup::policy::{self, Kind, Reason};
use doryx_dedup::scan::ScanResult;

use super::model::{DedupGroup, DedupMember, DedupSkipped, PlanOptions};

/// A mod of the open profile.
#[derive(Debug, Clone, Copy)]
pub struct ModFacts {
    pub id: Option<u32>,
    pub enabled: bool,
    pub priority: u32,
}

/// What the plan needs from the session.
pub struct View<'a> {
    /// Folded mod folder name → facts.
    pub mods: &'a HashMap<String, ModFacts>,
    /// Folded relative path → folded name of the mod that wins it in the open profile.
    pub winner: &'a dyn Fn(&str) -> Option<String>,
}

/// One name of a group.
#[derive(Debug, Clone)]
pub struct BName {
    pub path: String,
    pub mod_name: String,
    pub rel: String,
    pub mod_id: Option<u32>,
    pub enabled: bool,
    pub priority: u32,
    pub wins: bool,
    pub linked: bool,
    pub id: FileId,
    pub size: u64,
    pub mtime: u64,
    pub ctime: u64,
    pub attrs: u32,
}

/// A group as the plan sees it.
#[derive(Debug, Clone)]
pub struct Built {
    pub id: String,
    pub size: u64,
    pub full: Digest,
    pub kind: Kind,
    pub names: Vec<BName>,
    pub keeper: usize,
    /// Names the plan already leaves out (index, reason).
    pub skipped: Vec<(usize, Reason)>,
    pub saving: u64,
    /// Distinct files among the names that would be linked.
    pub physical: usize,
    pub same_path_bytes: u64,
    pub inside_one_mod_bytes: u64,
    pub state: &'static str,
    pub note: Option<String>,
    pub has_sets: bool,
    /// Files of DXMod's sets of this group (their names are linked already).
    pub set_ids: Vec<FileId>,
}

impl Built {
    /// Names that would be linked (not skipped).
    pub fn eligible(&self) -> impl Iterator<Item = (usize, &BName)> {
        self.names.iter().enumerate().filter(|(i, _)| !self.skipped.iter().any(|(s, _)| s == i))
    }

    pub fn same_path(&self) -> bool {
        let first = fold_case(&self.names[0].rel).into_owned();
        self.names.iter().all(|n| fold_case(&n.rel) == first)
    }

    pub fn inside_one_mod(&self) -> bool {
        let first = fold_case(&self.names[0].mod_name).into_owned();
        self.names.iter().all(|n| fold_case(&n.mod_name) == first)
    }

    pub fn touches(&self, mods: &[u32]) -> bool {
        self.names.iter().any(|n| n.mod_id.is_some_and(|id| mods.contains(&id)))
    }

    /// `DedupGroup` (members capped at `cap`).
    pub fn to_api(&self, cap: usize) -> DedupGroup {
        let skipped_idx: HashSet<usize> = self.skipped.iter().map(|(i, _)| *i).collect();
        let mut order: Vec<usize> = (0..self.names.len()).filter(|i| !skipped_idx.contains(i)).collect();
        // Keeper first, then winners, then by path.
        order.sort_by(|a, b| {
            (*b == self.keeper)
                .cmp(&(*a == self.keeper))
                .then(self.names[*b].wins.cmp(&self.names[*a].wins))
                .then(self.names[*a].path.cmp(&self.names[*b].path))
        });
        let members: Vec<DedupMember> = order
            .iter()
            .take(cap)
            .map(|&i| {
                let n = &self.names[i];
                DedupMember {
                    mod_id: n.mod_id,
                    mod_name: n.mod_name.clone(),
                    path: n.rel.clone(),
                    enabled: n.enabled,
                    wins: n.wins,
                    keeper: i == self.keeper,
                    linked: n.linked,
                }
            })
            .collect();
        DedupGroup {
            id: self.id.clone(),
            size_bytes: self.size,
            copies: self.names.len() as u32,
            saving_bytes: self.saving,
            kind: self.kind,
            same_path: self.same_path(),
            inside_one_mod: self.inside_one_mod(),
            state: self.state,
            members,
            members_total: order.len() as u32,
            skipped: self
                .skipped
                .iter()
                .map(|(i, r)| DedupSkipped { mod_name: self.names[*i].mod_name.clone(), path: self.names[*i].rel.clone(), reason: *r })
                .collect(),
            note: self.note.clone(),
        }
    }
}

fn split_path(p: &str) -> (String, String) {
    let (m, r) = p.split_once('\\').unwrap_or((p, ""));
    (m.to_string(), r.to_string())
}

/// Every group of the scan, plus the linked groups `links.json` knows that the scan saw as one
/// file (fully linked). `include_disabled`: names in disabled mods count.
pub fn build(res: &ScanResult, links: &LinksFile, view: &View, include_disabled: bool) -> Vec<Built> {
    let mut out: Vec<Built> = Vec::with_capacity(res.groups.len());
    let mut seen: HashSet<String> = HashSet::new();
    let facts = |m: &str| view.mods.get(fold_case(m).as_ref()).copied();
    let mk_name = |path: &str, id: FileId, size: u64, mtime: u64, ctime: u64, attrs: u32| -> Option<BName> {
        let (m, rel) = split_path(path);
        let f = facts(&m);
        let enabled = f.is_some_and(|f| f.enabled);
        if !include_disabled && !enabled {
            return None;
        }
        let folded_rel = fold_case(&rel).into_owned();
        let wins = enabled && (view.winner)(&folded_rel).is_some_and(|w| w == fold_case(&m));
        Some(BName {
            path: path.to_string(),
            mod_name: m,
            rel,
            mod_id: f.and_then(|f| f.id),
            enabled,
            priority: f.map_or(0, |f| f.priority),
            wins,
            linked: false,
            id,
            size,
            mtime,
            ctime,
            attrs,
        })
    };
    for g in &res.groups {
        let id = g.id();
        seen.insert(id.clone());
        let names: Vec<BName> = g
            .recs
            .iter()
            .filter_map(|&i| {
                let r = &res.recs[i as usize];
                mk_name(&r.path, r.id, r.size, r.mtime, r.ctime, r.attrs)
            })
            .collect();
        if let Some(b) = finish(id, g.size, g.full, names, links) {
            out.push(b);
        }
    }
    // Fully linked groups (one file on disk): from the records of their sets.
    let mut by_group: BTreeMap<&str, Vec<&doryx_dedup::links::LinkSet>> = BTreeMap::new();
    for s in &links.sets {
        if !seen.contains(&s.group) {
            by_group.entry(s.group.as_str()).or_default().push(s);
        }
    }
    for (gid, sets) in by_group {
        let s0 = sets[0];
        let names: Vec<BName> = sets
            .iter()
            .flat_map(|s| s.names.iter().map(move |n| (s, n)))
            .filter_map(|(s, n)| mk_name(&n.path, s.id, s.size, s.mtime, n.orig.ctime, n.orig.attrs))
            .collect();
        let full = doryx_dedup::hash::from_hex(&s0.hash).unwrap_or_default();
        if let Some(b) = finish(gid.to_string(), s0.size, full, names, links) {
            out.push(b);
        }
    }
    out
}

fn finish(id: String, size: u64, full: Digest, mut names: Vec<BName>, links: &LinksFile) -> Option<Built> {
    if names.is_empty() {
        return None;
    }
    names.sort_by(|a, b| a.path.cmp(&b.path));
    let mut count: HashMap<FileId, usize> = HashMap::new();
    for n in &names {
        *count.entry(n.id).or_default() += 1;
    }
    for n in &mut names {
        n.linked = count[&n.id] >= 2;
    }
    let sets: Vec<&doryx_dedup::links::LinkSet> = links.of_group(&id).collect();
    // The keeper: the shared file of DXMod's biggest set; else the highest-priority enabled copy
    // (the file the game reads keeps its own times), then the oldest.
    let keeper = sets
        .iter()
        .max_by_key(|s| s.names.len())
        .and_then(|s| {
            let kp = s.keeper().map(|k| k.path.clone());
            names.iter().position(|n| Some(&n.path) == kp.as_ref()).or_else(|| names.iter().position(|n| n.id == s.id))
        })
        .unwrap_or_else(|| {
            let mut idx: Vec<usize> = (0..names.len()).collect();
            idx.sort_by(|a, b| {
                let (x, y) = (&names[*a], &names[*b]);
                y.enabled.cmp(&x.enabled).then(y.priority.cmp(&x.priority)).then(x.ctime.cmp(&y.ctime)).then(x.path.cmp(&y.path))
            });
            idx[0]
        });
    let k = &names[keeper];
    // Own attributes: a name of a DXMod set has its attributes from before the read-only flag.
    let orig_attrs: HashMap<&str, u32> = sets
        .iter()
        .flat_map(|s| s.names.iter().map(|n| (n.path.as_str(), n.orig.attrs)))
        .collect();
    let own = |n: &BName| orig_attrs.get(n.path.as_str()).copied().unwrap_or(n.attrs) & !ATTR_IGNORED;
    let kattrs = own(k);
    let set_ids: Vec<FileId> = sets.iter().map(|s| s.id).collect();
    let mut skipped: Vec<(usize, Reason)> = Vec::new();
    for (i, n) in names.iter().enumerate() {
        if i == keeper || n.id == k.id || set_ids.contains(&n.id) {
            continue;
        }
        if n.id.vol != k.id.vol {
            skipped.push((i, Reason::OtherVolume));
        } else if own(n) != kattrs {
            skipped.push((i, Reason::Attributes));
        }
    }
    let skip_idx: HashSet<usize> = skipped.iter().map(|(i, _)| *i).collect();
    let live: Vec<&BName> = names.iter().enumerate().filter(|(i, _)| !skip_idx.contains(i)).map(|(_, n)| n).collect();
    let mut reps: HashMap<FileId, &BName> = HashMap::new();
    for n in &live {
        reps.entry(n.id).or_insert(n);
    }
    let physical = reps.len();
    let after = live.len().div_ceil(CHUNK).max(1);
    let saving = (physical.saturating_sub(after)) as u64 * size;
    // Same relative path / inside one mod (one name per file).
    let mut by_rel: HashMap<String, u64> = HashMap::new();
    let mut by_mod: HashMap<String, u64> = HashMap::new();
    for n in reps.values() {
        *by_rel.entry(fold_case(&n.rel).into_owned()).or_default() += 1;
        *by_mod.entry(fold_case(&n.mod_name).into_owned()).or_default() += 1;
    }
    let same_path_bytes = (by_rel.values().map(|c| c - 1).sum::<u64>() * size).min(saving);
    let inside_one_mod_bytes = (by_mod.values().map(|c| c - 1).sum::<u64>() * size).min(saving);
    let has_sets = !sets.is_empty();
    let state = if sets.iter().any(|s| s.changed) {
        "changed"
    } else if has_sets && saving == 0 && skipped.is_empty() && sets.len() == 1 {
        "linked"
    } else if has_sets {
        "partial"
    } else if links.split.contains(&id) {
        "split"
    } else {
        "candidate"
    };
    let kind = policy::kind_of_path(&fold_case(&names[0].rel)).unwrap_or(Kind::Textures);
    let note = risk_note(&names, kind);
    Some(Built {
        id,
        size,
        full,
        kind,
        names,
        keeper,
        skipped,
        saving,
        physical,
        same_path_bytes,
        inside_one_mod_bytes,
        state,
        note,
        has_sets,
        set_ids,
    })
}

/// Russian risk notes (§5.3): notes, not blockers.
fn risk_note(names: &[BName], kind: Kind) -> Option<String> {
    let mut notes: Vec<&str> = Vec::new();
    let folded: Vec<String> = names.iter().map(|n| fold_case(&n.rel).into_owned()).collect();
    if folded.iter().any(|r| r.contains("facegendata\\")) {
        notes.push("Лица (facegen): экспорт лиц в Creation Kit переписывает такие файлы «на месте».");
    }
    if folded.iter().any(|r| r.contains("\\openanimationreplacer\\") || r.contains("\\dynamicanimationreplacer\\")) {
        notes.push("Анимации OAR: копии для разных условий; если правите их, разделите связи этого мода.");
    }
    let body = |m: &str| {
        let m = m.to_lowercase();
        ["bodyslide", "3ba", "cbbe", "bhunp", "uunp", "himbo", "outfit", "armor", "armour", "clothing", "clothes", "одежд", "брон"]
            .iter()
            .any(|w| m.contains(w))
    };
    if kind == Kind::Meshes && names.iter().any(|n| body(&n.mod_name)) {
        notes.push("Похоже на набор тела или брони для BodySlide: Outfit Studio сохраняет такие файлы «на месте».");
    }
    if names.iter().any(|n| !n.enabled) {
        notes.push("Есть копии в выключенных модах.");
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}

/// The plan's options with defaults (`settings` gives the threshold and kinds).
pub fn options(o: &super::model::DedupPlanOptions, settings: &super::model::DedupSettings) -> PlanOptions {
    let mut kinds: Vec<Kind> = o.kinds.clone().unwrap_or_else(|| settings.kinds.clone());
    kinds.sort();
    kinds.dedup();
    PlanOptions {
        min_size_bytes: o.min_size_bytes.unwrap_or(settings.min_size_bytes).clamp(policy::MIN_FLOOR, policy::MAX_MIN),
        kinds,
        mods: o.mods.clone(),
        include_disabled_mods: o.include_disabled_mods.unwrap_or(true),
    }
}

/// The groups the options select.
pub fn select<'a>(all: &'a [Built], o: &PlanOptions) -> Vec<&'a Built> {
    all.iter()
        .filter(|g| g.size >= o.min_size_bytes && o.kinds.contains(&g.kind))
        .filter(|g| o.mods.as_ref().is_none_or(|m| g.touches(m)))
        .collect()
}
