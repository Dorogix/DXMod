//! The guard (design note §5.7): every linked set is stamped by name through a handle (never
//! from a listing: NTFS updates the directory entries of the other names lazily).
//!
//! - a name with another file id was replaced (delete + create, rename): it is independent now
//!   and leaves the set; the other names are unaffected;
//! - a missing name left the set (mod removed or moved);
//! - a size or write time of the shared file that differs from the record means a write «in
//!   place»: every name has the new content and the old one is gone — a change to resolve.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

use crate::fsops::{self, FileStat};
use crate::hash;
use crate::links::{ChangeRec, LinkSet, LinksFile, Name};
use crate::ops::{self, OpReport};
use crate::scan::now_ms;

#[derive(Debug, Clone, Copy, Default)]
pub struct CheckOptions {
    /// Re-hash every shared file (finds a rewrite that kept size and time).
    pub content: bool,
    /// Attributes may be written now (no game, MO2 or tool): a name left alone gets its own
    /// attributes back and its set is removed. Otherwise such a set waits for a later check.
    pub writes: bool,
}

/// Why a name left its set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dropped {
    /// Another program replaced it (another file id).
    Replaced,
    Missing,
}

#[derive(Debug, Clone, Default)]
pub struct CheckReport {
    pub sets: usize,
    pub names: usize,
    pub dropped: Vec<(String, String, Dropped)>,
    /// New in-place rewrites.
    pub changes: Vec<ChangeRec>,
    /// Sets that ended (one name or none left).
    pub dissolved: Vec<String>,
    pub notes: Vec<String>,
    pub duration_ms: u64,
}

/// What was seen of one set: the state of each name, the content check, each name's directory
/// entry (size, write time).
type SetLook = (Vec<NameState>, Option<bool>, Vec<Option<(u64, u64)>>);

enum NameState {
    Linked(FileStat),
    Dropped(Dropped),
    Unknown,
}

/// Checks every set of `links` (updated in place). `tool`: the program DXMod ran just before.
pub fn check(mods_dir: &Path, links: &mut LinksFile, known: &[ChangeRec], opts: CheckOptions, tool: Option<&str>, stop: &AtomicBool) -> CheckReport {
    let t0 = std::time::Instant::now();
    let now = now_ms();
    let results: Vec<SetLook> = links
        .sets
        .par_iter()
        .map(|s| {
            // Directory entries first: opening a name refreshes its entry, and only the name a
            // write went through has a fresh one.
            let entries: Vec<Option<(u64, u64)>> = s
                .names
                .iter()
                .map(|n| fsops::dir_entry(&mods_dir.join(&n.path)).ok().map(|(sz, mt, _)| (sz, mt)))
                .collect();
            let states: Vec<NameState> = s
                .names
                .iter()
                .map(|n| match fsops::stat(&mods_dir.join(&n.path)) {
                    Ok(st) if st.id == s.id => NameState::Linked(st),
                    Ok(_) => NameState::Dropped(Dropped::Replaced),
                    Err(e) if fsops::is_not_found(&e) => NameState::Dropped(Dropped::Missing),
                    Err(_) => NameState::Unknown,
                })
                .collect();
            let content = if opts.content && !stop.load(Ordering::Relaxed) {
                states.iter().zip(&s.names).find_map(|(st, n)| match st {
                    NameState::Linked(x) if x.size == s.size && x.mtime == s.mtime => Some(n),
                    _ => None,
                })
                .and_then(|n| hash::full(&mods_dir.join(&n.path), s.size, &|| stop.load(Ordering::Relaxed)).ok().flatten())
                .map(|d| hash::hex(&d) == s.hash)
            } else {
                None
            };
            (states, content, entries)
        })
        .collect();
    let mut rep = CheckReport::default();
    let mut keep: Vec<LinkSet> = Vec::with_capacity(links.sets.len());
    for (mut s, (states, content, entries)) in std::mem::take(&mut links.sets).into_iter().zip(results) {
        rep.sets += 1;
        rep.names += s.names.len();
        let shared = states.iter().find_map(|x| match x {
            NameState::Linked(st) => Some(*st),
            _ => None,
        });
        let mut names: Vec<Name> = Vec::new();
        let mut name_entries: Vec<Option<(u64, u64)>> = Vec::new();
        for ((n, st), e) in s.names.iter().zip(&states).zip(&entries) {
            match st {
                NameState::Dropped(d) => rep.dropped.push((s.set.clone(), n.path.clone(), *d)),
                _ => {
                    names.push(n.clone());
                    name_entries.push(*e);
                }
            }
        }
        // An in-place write: the shared file's stamps differ from the record (or its bytes).
        if let Some(sh) = shared {
            let stamps = sh.size != s.size || sh.mtime != s.mtime;
            let bytes = content == Some(false);
            let seen = known.iter().any(|c| c.set == s.set && c.mtime_after == sh.mtime && c.size_after == sh.size);
            if (stamps || bytes) && !seen {
                let fresh: Vec<String> = names
                    .iter()
                    .zip(&name_entries)
                    .filter(|(_, e)| **e == Some((sh.size, sh.mtime)))
                    .map(|(n, _)| n.path.clone())
                    .collect();
                let via = match fresh.as_slice() {
                    [one] if names.len() > 1 => Some((one.clone(), crate::links::Via::DirectoryEntry)),
                    _ => None,
                };
                rep.changes.push(ChangeRec {
                    group: s.group.clone(),
                    set: s.set.clone(),
                    detected_ms: now,
                    size_before: s.size,
                    size_after: sh.size,
                    mtime_after: sh.mtime,
                    via,
                    fresh,
                    tool: tool.map(str::to_owned),
                });
                s.changed = true;
            }
        }
        s.names = names;
        s.checked_ms = Some(now);
        let linked = states.iter().filter(|x| matches!(x, NameState::Linked(_))).count();
        if linked <= 1 && s.names.len() <= 1 {
            if opts.writes {
                if let Some(last) = s.names.first() {
                    let mut r = OpReport::default();
                    ops::restore_alone(mods_dir, last, !s.changed && last.orig.id != s.id, &mut r);
                    rep.notes.extend(r.notes);
                }
                rep.dissolved.push(s.set.clone());
                continue;
            }
            if s.names.is_empty() {
                rep.dissolved.push(s.set.clone());
                continue;
            }
        }
        keep.push(s);
    }
    links.sets = keep;
    rep.duration_ms = t0.elapsed().as_millis() as u64;
    rep
}
