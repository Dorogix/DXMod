//! `links.json`: every link set DXMod made — one shared file with the names linked to it and
//! the original stamps of every name (for split and the checks) — and `changes.json`, the
//! in-place rewrites found and not resolved yet.

use serde::{Deserialize, Serialize};

use crate::fsops::FileId;
use crate::store::{self, Store};

pub const LINKS_VERSION: u32 = 1;

/// Stamps of a name before DXMod linked it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Orig {
    pub mtime: u64,
    pub ctime: u64,
    pub atime: u64,
    pub attrs: u32,
    pub id: FileId,
}

/// One name of a shared file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Name {
    /// `<mod folder>\<relative path>`, on-disk spelling.
    pub path: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keeper: bool,
    pub orig: Orig,
}

impl Name {
    pub fn mod_name(&self) -> &str {
        self.path.split_once('\\').map_or(self.path.as_str(), |(m, _)| m)
    }
    pub fn rel(&self) -> &str {
        self.path.split_once('\\').map_or("", |(_, r)| r)
    }
}

/// One shared file and its names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkSet {
    /// `<group id>#<chunk>`.
    pub set: String,
    /// `<16 hex of BLAKE3>-<size>`.
    pub group: String,
    /// BLAKE3 (hex) of the content when linked (or when a new content was accepted).
    pub hash: String,
    pub size: u64,
    /// The shared file.
    pub id: FileId,
    /// Its last write time as recorded (a different one later = an in-place write).
    pub mtime: u64,
    /// DXMod set the read-only attribute on it.
    pub protect: bool,
    pub names: Vec<Name>,
    pub linked_ms: i64,
    #[serde(default)]
    pub checked_ms: Option<i64>,
    /// The shared file was rewritten in place (see `changes.json`).
    #[serde(default)]
    pub changed: bool,
}

impl LinkSet {
    pub fn keeper(&self) -> Option<&Name> {
        self.names.iter().find(|n| n.keeper).or(self.names.first())
    }
    /// Bytes this set saves now (names − 1 copies).
    pub fn saved(&self) -> u64 {
        self.size * (self.names.len() as u64).saturating_sub(1)
    }
    pub fn chunk(&self) -> u32 {
        self.set.rsplit_once('#').and_then(|(_, n)| n.parse().ok()).unwrap_or(0)
    }
}

/// `links.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinksFile {
    pub version: u32,
    pub sets: Vec<LinkSet>,
    /// Groups the owner split back (shown as «split» until linked again).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub split: Vec<String>,
}

impl LinksFile {
    pub fn load(st: &Store) -> LinksFile {
        st.read_json(store::LINKS).unwrap_or(LinksFile { version: LINKS_VERSION, sets: Vec::new(), split: Vec::new() })
    }

    pub fn save(&self, st: &Store) -> std::io::Result<()> {
        let mut f = self.clone();
        f.version = LINKS_VERSION;
        f.sets.sort_by(|a, b| a.set.cmp(&b.set));
        st.write_json(store::LINKS, &f)
    }

    pub fn get(&self, set: &str) -> Option<&LinkSet> {
        self.sets.iter().find(|s| s.set == set)
    }

    /// Puts `s` in place of the set with its key (`None` removes it).
    pub fn put(&mut self, key: &str, s: Option<LinkSet>) {
        self.sets.retain(|x| x.set != key);
        if let Some(s) = s
            && s.names.len() >= 2
        {
            self.sets.push(s);
        }
    }

    pub fn of_group<'a>(&'a self, group: &'a str) -> impl Iterator<Item = &'a LinkSet> + 'a {
        self.sets.iter().filter(move |s| s.group == group)
    }

    /// The next free chunk number of a group.
    pub fn next_chunk(&self, group: &str) -> u32 {
        self.of_group(group).map(|s| s.chunk() + 1).max().unwrap_or(0)
    }

    pub fn saved(&self) -> u64 {
        self.sets.iter().map(LinkSet::saved).sum()
    }
    pub fn linked_files(&self) -> u64 {
        self.sets.iter().map(|s| s.names.len() as u64).sum()
    }
    pub fn groups(&self) -> u64 {
        let g: std::collections::HashSet<&str> = self.sets.iter().map(|s| s.group.as_str()).collect();
        g.len() as u64
    }
}

/// How a rewrite was attributed to one copy (`DedupChange.writtenVia.how`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Via {
    VfsWinner,
    DirectoryEntry,
    Tool,
}

/// One in-place rewrite of a shared file (`changes.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRec {
    pub group: String,
    pub set: String,
    pub detected_ms: i64,
    pub size_before: u64,
    pub size_after: u64,
    /// FILETIME of the new last write.
    pub mtime_after: u64,
    /// The copy it was written through (`<mod>\<rel>`) and how that was found.
    #[serde(default)]
    pub via: Option<(String, Via)>,
    /// Names whose directory entry shows the new stamps (the name written through, unless
    /// something opened the others since).
    #[serde(default)]
    pub fresh: Vec<String>,
    /// The program DXMod had started when the check ran after it.
    #[serde(default)]
    pub tool: Option<String>,
}

/// `changes.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesFile {
    pub changes: Vec<ChangeRec>,
}

impl ChangesFile {
    pub fn load(st: &Store) -> ChangesFile {
        st.read_json(store::CHANGES).unwrap_or_default()
    }
    pub fn save(&self, st: &Store) -> std::io::Result<()> {
        st.write_json(store::CHANGES, self)
    }
}
