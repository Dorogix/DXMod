//! Browsing one archive: its flat directory (folder paths → files) as a folder tree with
//! totals, pages of one folder (folders first, sorted), the state of each file as the game sees
//! it (from the «Виртуальный Data» tree for the archives it loads), and the search over the
//! cached directories of every archive.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use doryx_core::text::fold_case;
use doryx_insight::bsa::{ArchiveFile, BsaDirectory, BsaEntry};

use super::model::*;
use crate::vdata::tree::{ArchRef, VTree, cmp_name, kind_of};
use crate::vdata::{Held, copies_of};

/// One folder of an archive.
#[derive(Debug, Clone, Default)]
pub(crate) struct Node {
    pub name: String,
    /// Full path (`""` = the archive root), `\` separators, as stored.
    pub path: String,
    pub parent: u32,
    pub subdirs: Vec<u32>,
    /// Entry indices directly in it.
    pub files: Vec<u32>,
    /// Below (all levels).
    pub total_files: u32,
    pub stored: u64,
    pub packed_below: bool,
}

/// The folder tree of one archive.
#[derive(Debug, Default)]
pub(crate) struct Tree {
    pub nodes: Vec<Node>,
    lookup: HashMap<String, u32>,
    /// Unpacked sizes read so far (compressed entries).
    sizes: Mutex<HashMap<u32, u64>>,
}

/// Stored bytes of an entry without its name prefix and size field.
pub(crate) fn stored_size(dir: &BsaDirectory, e: &BsaEntry) -> u64 {
    let mut s = u64::from(e.size);
    if dir.embeds_names() {
        s = s.saturating_sub(1 + dir.path(e).len() as u64);
    }
    if e.compressed {
        s = s.saturating_sub(4);
    }
    s
}

impl Tree {
    pub fn build(dir: &BsaDirectory) -> Tree {
        let mut t = Tree {
            nodes: vec![Node::default()],
            lookup: HashMap::new(),
            sizes: Mutex::new(HashMap::new()),
        };
        t.lookup.insert(String::new(), 0);
        let folder_ids: Vec<u32> = dir.folders.iter().map(|f| t.folder(f)).collect();
        for (i, e) in dir.entries.iter().enumerate() {
            let Some(&n) = folder_ids.get(e.folder as usize) else { continue };
            if let Some(node) = t.nodes.get_mut(n as usize) {
                node.files.push(i as u32);
            }
        }
        // Totals bottom-up: children always have larger ids than their parents.
        for n in (0..t.nodes.len()).rev() {
            let (files, stored, packed) = {
                let node = &t.nodes[n];
                let own_stored: u64 = node
                    .files
                    .iter()
                    .filter_map(|&i| dir.entries.get(i as usize))
                    .map(|e| stored_size(dir, e))
                    .sum();
                let own_packed = node
                    .files
                    .iter()
                    .filter_map(|&i| dir.entries.get(i as usize))
                    .any(|e| e.compressed);
                (node.files.len() as u32, own_stored, own_packed)
            };
            let node = &mut t.nodes[n];
            node.total_files += files;
            node.stored += stored;
            node.packed_below |= packed;
            if n > 0 {
                let (p, tf, st, pk) = (node.parent as usize, node.total_files, node.stored, node.packed_below);
                let parent = &mut t.nodes[p];
                parent.total_files += tf;
                parent.stored += st;
                parent.packed_below |= pk;
            }
        }
        for n in 0..t.nodes.len() {
            let mut subs = std::mem::take(&mut t.nodes[n].subdirs);
            subs.sort_by(|&a, &b| cmp_name(&t.nodes[a as usize].name, &t.nodes[b as usize].name));
            t.nodes[n].subdirs = subs;
        }
        t
    }

    /// The node of a folder path, created component by component.
    fn folder(&mut self, raw: &str) -> u32 {
        let norm = raw.trim_matches(['\\', '/', '.']).replace('/', "\\");
        if let Some(&id) = self.lookup.get(fold_case(&norm).as_ref()) {
            return id;
        }
        let mut cur = 0u32;
        let mut sofar = String::new();
        for comp in norm.split('\\').filter(|c| !c.is_empty()) {
            if !sofar.is_empty() {
                sofar.push('\\');
            }
            sofar.push_str(comp);
            let key = fold_case(&sofar).into_owned();
            if let Some(&id) = self.lookup.get(&key) {
                cur = id;
                continue;
            }
            let id = self.nodes.len() as u32;
            self.nodes.push(Node {
                name: comp.to_string(),
                path: sofar.clone(),
                parent: cur,
                ..Node::default()
            });
            if let Some(p) = self.nodes.get_mut(cur as usize) {
                p.subdirs.push(id);
            }
            self.lookup.insert(key, id);
            cur = id;
        }
        cur
    }

    /// The folder of a path (`""` = root).
    pub fn find(&self, path: &str) -> Option<u32> {
        let norm = path.trim().trim_matches(['\\', '/']).replace('/', "\\");
        self.lookup.get(fold_case(&norm).as_ref()).copied()
    }

    /// Every entry below a folder.
    pub fn entries_below(&self, n: u32, out: &mut Vec<u32>) {
        let mut stack = vec![n];
        while let Some(x) = stack.pop() {
            let Some(node) = self.nodes.get(x as usize) else { continue };
            out.extend_from_slice(&node.files);
            stack.extend_from_slice(&node.subdirs);
        }
    }

    pub fn cached_size(&self, e: u32) -> Option<u64> {
        self.sizes.lock().unwrap_or_else(|x| x.into_inner()).get(&e).copied()
    }

    pub fn remember_size(&self, e: u32, size: u64) {
        let mut s = self.sizes.lock().unwrap_or_else(|x| x.into_inner());
        if s.len() < 1 << 20 {
            s.insert(e, size);
        }
    }
}

/// The state of an archive entry and who wins instead (`tree_index`: the archive in the vdata
/// tree when the game loads it).
pub(crate) fn entry_state(
    vt: Option<&VTree>,
    tree_index: Option<u32>,
    path: &str,
    entry: u32,
) -> (ArchiveEntryState, Option<crate::vdata::model::VDataWinner>) {
    let Some(t) = vt else { return (ArchiveEntryState::Unused, None) };
    let Some(f) = t.find_file(path) else { return (ArchiveEntryState::Unused, None) };
    let winner = t.winner(f, 0);
    let Some(ai) = tree_index else { return (ArchiveEntryState::Unused, winner) };
    let copies = copies_of(t, f);
    match copies.first() {
        Some(Held::Arch(r)) if *r == (ArchRef { archive: ai, entry }) => (ArchiveEntryState::Used, None),
        Some(Held::Loose { .. }) => (ArchiveEntryState::HiddenByLoose, winner),
        Some(Held::Arch(_)) => (ArchiveEntryState::HiddenByArchive, winner),
        None => (ArchiveEntryState::Unused, None),
    }
}

/// A search query over archive paths: `*` / `?` wildcards over the name (over the whole path
/// when the query has a separator); otherwise a case-insensitive substring of the whole path.
pub(crate) struct ArchQuery {
    text: String,
    wild: bool,
    with_path: bool,
}

impl ArchQuery {
    pub fn new(q: &str) -> ArchQuery {
        let t = fold_case(q.trim().replace('/', "\\").trim_matches('\\')).into_owned();
        ArchQuery {
            wild: t.contains(['*', '?']),
            with_path: t.contains('\\'),
            text: t,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// A plain substring without a separator: a folder that matches matches all its files.
    pub fn simple(&self) -> bool {
        !self.wild && !self.with_path
    }

    /// The query text occurs in `s` (case-insensitive).
    pub fn occurs_in(&self, s: &str) -> bool {
        Self::contains(s, &self.text)
    }

    fn contains(hay: &str, needle: &str) -> bool {
        if hay.is_ascii() && needle.is_ascii() {
            let (h, n) = (hay.as_bytes(), needle.as_bytes());
            return h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
        }
        fold_case(hay).contains(needle)
    }

    /// Matches entry `name` in `folder` (folded folder given for speed).
    pub fn matches(&self, folder: &str, name: &str) -> bool {
        if self.wild {
            let subject = if self.with_path {
                if folder.is_empty() { name.to_string() } else { format!("{folder}\\{name}") }
            } else {
                name.to_string()
            };
            return crate::vdata::tree::wildcard(self.text.as_bytes(), fold_case(&subject).as_bytes());
        }
        if !self.with_path {
            return Self::contains(name, &self.text) || Self::contains(folder, &self.text);
        }
        let full = if folder.is_empty() { name.to_string() } else { format!("{folder}\\{name}") };
        Self::contains(&full, &self.text)
    }
}

/// Unpacked sizes of `entries` (compressed ones read with one handle, in offset order) within
/// `budget`; the rest stay unknown.
pub(crate) fn read_sizes(
    tree: &Tree,
    archive: &std::path::Path,
    dir: &BsaDirectory,
    entries: &[u32],
    budget: std::time::Duration,
) {
    let mut todo: Vec<u32> = entries
        .iter()
        .copied()
        .filter(|&i| dir.entries.get(i as usize).is_some_and(|e| e.compressed) && tree.cached_size(i).is_none())
        .collect();
    if todo.is_empty() {
        return;
    }
    todo.sort_by_key(|&i| dir.entries.get(i as usize).map_or(0, |e| e.offset));
    let Ok(file) = ArchiveFile::open(archive) else { return };
    let file = Arc::new(file);
    let start = std::time::Instant::now();
    for i in todo {
        if start.elapsed() > budget {
            break;
        }
        let Some(e) = dir.entries.get(i as usize) else { continue };
        if let Ok(n) = doryx_insight::bsa::unpacked_size(&file, dir, e) {
            tree.remember_size(i, n);
        }
    }
}

/// The kind of an entry by its name and top folder.
pub(crate) fn kind(path: &str) -> crate::vdata::model::VDataFileKind {
    let top = path.split('\\').next().filter(|_| path.contains('\\'));
    kind_of(path, top)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doryx_insight::bsa::{TestEntry, write_test_bsa};

    #[test]
    fn folder_tree_totals_and_queries() {
        let bytes = write_test_bsa(
            105,
            &[
                TestEntry { folder: r"textures\sky", name: "a.dds", data: b"aaaa", compressed: false },
                TestEntry { folder: r"textures\sky\night", name: "b.dds", data: b"bb", compressed: false },
                TestEntry { folder: "meshes", name: "c.nif", data: b"c", compressed: true },
                TestEntry { folder: "", name: "root.txt", data: b"r", compressed: false },
            ],
            false,
            false,
        );
        let dir = BsaDirectory::parse(&bytes).unwrap();
        let t = Tree::build(&dir);
        let root = &t.nodes[0];
        assert_eq!(root.total_files, 4);
        let names: Vec<&str> = root.subdirs.iter().map(|&s| t.nodes[s as usize].name.as_str()).collect();
        assert_eq!(names, ["meshes", "textures"]);
        assert_eq!(root.files.len(), 1, "root.txt");
        let sky = t.find(r"TEXTURES/sky").unwrap();
        assert_eq!(t.nodes[sky as usize].total_files, 2);
        assert_eq!(t.nodes[sky as usize].stored, 6);
        assert!(!t.nodes[sky as usize].packed_below);
        assert!(root.packed_below);
        let mut below = Vec::new();
        t.entries_below(t.find("textures").unwrap(), &mut below);
        assert_eq!(below.len(), 2);
        assert!(t.find("nope").is_none());
        let q = ArchQuery::new("SKY");
        assert!(q.matches(r"textures\sky", "a.dds") && !q.matches("meshes", "c.nif"));
        let q = ArchQuery::new("*.nif");
        assert!(q.matches("meshes", "c.nif") && !q.matches("meshes", "c.dds"));
        let q = ArchQuery::new(r"sky\night\b");
        assert!(q.matches(r"textures\sky\night", "b.dds") && !q.matches(r"textures\sky", "a.dds"));
        assert_eq!(kind(r"textures\sky\a.dds"), crate::vdata::model::VDataFileKind::Texture);
        assert_eq!(kind(r"interface\x.txt"), crate::vdata::model::VDataFileKind::Interface);
    }
}
