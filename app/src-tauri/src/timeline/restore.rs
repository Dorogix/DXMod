//! `planRestore` and `restoreSnapshot`.
//!
//! A restore, in order (every step that changes the instance is in the restore journal, see
//! [`super::journal`]; a power cut at any point is repaired when the instance is opened next):
//! 1. the plan again (it must not be `blocked`: MO2, the game or a tool running, DXMod busy
//!    with an install, a sort write, a starter run or a tool install, another profile, an
//!    unfinished earlier restore);
//! 2. with the lists locked for the whole restore (no install, sort write or auto placement):
//!    a profile backup ([`crate::backup::reason::RESTORE`]) and the journal (phase `staging`);
//! 3. mods reinstalled from their archive (`meta.ini` `installationFile` in the downloads
//!    folder; simple layouts only, a FOMOD needs the user's choices) are built in the restore's
//!    staging folder under their exact list name — never in the mods folder;
//! 4. under the session lock, the game and MO2 checked again, the old and new profile files
//!    stored as blobs, the folder moves planned (journal phase `moving`) and done one by one,
//!    each recorded: a newer folder of the same name aside into `dxmod\replaced` (never
//!    deleted), a kept folder brought back from `dxmod\replaced` (or `<mods>\.dxmod-replaced`),
//!    a staged reinstall renamed in, missing separators recreated;
//! 5. the profile files (phase `files`) all or nothing ([`apply_files`]): new files to temp
//!    files, flushed, the old ones copied aside, then each renamed into place (write-through);
//!    when anything fails, the old state comes back (files and folder moves, by the journal);
//! 6. phase `committed`, the session reloaded, the `restore` event recorded, the journal and the
//!    staging folder removed.
//!
//! Plugins moved inside a mod folder since the snapshot (`setPluginOptional`, kept in
//! [`super::edits`]) go back where they were, as journaled moves after the folder moves (a mod
//! reinstalled from its archive is left to that; a folder brought back from `dxmod\replaced` that
//! still holds the moved plugin — one «Вернуть из копии» put aside after the move — gets it back
//! inside, once it is in place; a plugin whose old place is taken or that is no longer where it
//! was moved stays, with a warning). List files the snapshot did not have are removed
//!    (`lockedorder.txt`; never `modlist.txt`), INIs it did not have are kept.
//!
//! `modlist.txt` ([`restored_modlist`]) is the snapshot's. A line of the current file that the
//! snapshot does not have (a mod installed since, a new section) is kept, disabled, when its
//! folder is in the mods folder (separators are folders too) — never deleted — and keeps its
//! place: it goes right before the nearest line below it in the current file that the restore
//! writes too, else right after the nearest such line above it, else on top. So a mod added
//! next to its source stays next to it. A line without a folder is dropped, as MO2 drops it;
//! unmanaged (`*`) lines the snapshot does not have are dropped as before. Kept lines are
//! inserted into the snapshot's bytes, so every other byte is the snapshot's; with no kept
//! line the file is the snapshot's byte for byte — a line of the snapshot without a folder
//! now included (the plan says so, [`stale_lines`]). A snapshot without `modlist.txt` keeps
//! the current one (removing it would empty the mod list).
//!
//! The plan's diff and `identical` compare the current state with the state the restore writes
//! (the snapshot's lists with the kept lines, plus every mod folder that exists now: none is
//! deleted), not with the bare snapshot: a kept mod is not «removed», a kept enabled one shows
//! as disabled. A restore that would change the bytes of `modlist.txt` (a stale line without a
//! folder, a comment, line ends) is never `identical`, and the plan always says why: when the
//! diff is empty and no other warning is about `modlist.txt`, a fallback warning names the
//! service lines.
//!
//! The restore is undone by restoring the snapshot of the event before it (the UI records a
//! «До отката» snapshot right before calling this).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use chrono::{NaiveDateTime, TimeZone, Timelike};
use doryx_core::modlist::{ModListPrefix, parse_modlist};
use doryx_core::{MetaIni, ModKind};
use doryx_core::text::{eq_fold, fold_case};
use doryx_install::archive::Layout;

use super::capture::{ModFp, State, read_profile_files};
use super::diff;
use super::journal::{
    self, JFile, JMove, MoveKind, Phase, RestoreJournal, commit_file, free_path, temp_names,
};
use super::store::{self, Store, durable_rename, durable_rename_dir};
use super::timeline_dir;
use crate::api::{BringBack, BringBackFrom, RestorePlan, TimelineEvent, TimelineEventKind};
use crate::backup::{LIST_FILES, reason};
use crate::error::{AppError, AppResult};
use crate::install::{REPLACED_DIR, STAGING_DIR};
use crate::launch::{GAME_PROCESSES, find_file_ci};
use crate::recovery::instance_data_dir;
use crate::state::{Core, Session, lock};

/// Where a mod comes back from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Replaced(PathBuf),
    Archive(PathBuf),
    /// Built from its archive in the restore's staging folder (during a restore).
    Staged(PathBuf),
    Missing,
}

/// A mod to bring back.
#[derive(Debug, Clone)]
pub struct Action {
    pub name: String,
    /// A folder of that name exists now (a newer version): moved aside first.
    pub exists_now: bool,
    pub source: Source,
}

/// A full plan: the contract part plus what the restore needs.
#[derive(Debug, Clone)]
pub struct Planned {
    pub plan: RestorePlan,
    pub target: Arc<State>,
    pub current: State,
    pub actions: Vec<Action>,
    /// Separators of the snapshot whose folder is gone (recreated empty).
    pub separators: Vec<String>,
    /// The `modlist.txt` the restore writes.
    pub modlist: RestoredModlist,
    /// Plugins put back inside their mod folders (MO2 parity part 3 stage 2).
    pub plugin_moves: Vec<PluginBack>,
    /// Fixed warnings (the per-mod ones are made by [`Planned::refresh`]).
    base_warnings: Vec<String>,
}

/// A plugin a restore puts back inside its mod folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginBack {
    /// The mod folder name.
    pub name: String,
    /// The plugin's file name.
    pub file: String,
    /// Where it is now and where it goes (full paths).
    pub from: PathBuf,
    pub to: PathBuf,
    /// The same, relative to the mod folder (`\`).
    pub now: String,
    pub then: String,
    /// The plugin is inside a folder the restore brings back from `dxmod\replaced` (checked
    /// there; moved once that folder is in place, never when it could not be brought back).
    pub with_folder: bool,
}

/// The warning of a plan that changes nothing in the lists.
const IDENTICAL: &str = "Сборка уже в этом состоянии: откат ничего не поменяет в списках.";

/// The `modlist.txt` a restore writes ([`restored_modlist`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoredModlist {
    /// The bytes; `None` when the snapshot has no `modlist.txt` (the current one is kept).
    pub bytes: Option<Vec<u8>>,
    /// Lines of the current file that the snapshot does not have and whose folder exists:
    /// kept, disabled, at their place. (name, enabled now), in current file order.
    pub kept: Vec<(String, bool)>,
    /// Lines of the current file that the snapshot does not have and whose folder is gone:
    /// dropped.
    pub dropped: Vec<String>,
}

/// The `modlist.txt` a restore of `target` over `current` writes (see the module docs).
pub fn restored_modlist(target: &State, current: &State) -> RestoredModlist {
    let Some(data) = target.file("modlist.txt") else {
        return RestoredModlist::default();
    };
    let known: HashSet<String> = parse_modlist(data)
        .iter()
        .map(|l| fold_case(&l.name).into_owned())
        .collect();
    // Without a mod set (never for a captured state) every line counts as having a folder.
    let has_folder = |name: &str| current.mods.is_none() || current.find_mod(name).is_some();
    let mut out = RestoredModlist::default();
    let mut seen: HashSet<String> = HashSet::new();
    // Kept lines in a row go right before the next line (current file order) the result has.
    let mut before: HashMap<String, Vec<String>> = HashMap::new();
    let mut pending: Vec<String> = Vec::new();
    let mut last_known: Option<String> = None;
    for l in current
        .file("modlist.txt")
        .map(parse_modlist)
        .unwrap_or_default()
    {
        let key = fold_case(&l.name).into_owned();
        if known.contains(&key) {
            if !pending.is_empty() {
                before.entry(key.clone()).or_default().append(&mut pending);
            }
            last_known = Some(key);
            continue;
        }
        if l.prefix == ModListPrefix::Foreign || !seen.insert(key) {
            continue;
        }
        if has_folder(&l.name) {
            out.kept.push((l.name.clone(), l.prefix.enabled()));
            pending.push(l.name);
        } else {
            out.dropped.push(l.name);
        }
    }
    if out.kept.is_empty() {
        out.bytes = Some(data.to_vec());
        return out;
    }
    // The last ones: right after the nearest line above them, else on top.
    let (mut after, top) = match last_known {
        Some(k) if !pending.is_empty() => (Some((k, pending)), Vec::new()),
        _ => (None, pending),
    };
    // The file's own line end (MO2 writes CRLF).
    let eol: &[u8] = if !data.contains(&b'\n') || data.windows(2).any(|w| w == b"\r\n") {
        b"\r\n"
    } else {
        b"\n"
    };
    let extra: usize = out.kept.iter().map(|(n, _)| n.len() + 3).sum();
    let mut bytes: Vec<u8> = Vec::with_capacity(data.len() + extra);
    // Names come from lines split at '\n', so they hold no line feed.
    let push = |bytes: &mut Vec<u8>, names: &[String]| {
        for n in names {
            if !bytes.is_empty() && !bytes.ends_with(b"\n") {
                bytes.extend_from_slice(eol);
            }
            bytes.push(b'-');
            bytes.extend_from_slice(n.as_bytes());
            bytes.extend_from_slice(eol);
        }
    };
    let mut top_done = false;
    let mut anchored: HashSet<String> = HashSet::new();
    for raw in data.split_inclusive(|&c| c == b'\n') {
        let Some(line) = parse_modlist(raw).into_iter().next() else {
            bytes.extend_from_slice(raw);
            continue;
        };
        if !top_done {
            top_done = true;
            push(&mut bytes, &top);
        }
        let key = fold_case(&line.name).into_owned();
        let first = anchored.insert(key.clone());
        if first && let Some(names) = before.remove(&key) {
            push(&mut bytes, &names);
        }
        bytes.extend_from_slice(raw);
        if first && after.as_ref().is_some_and(|(k, _)| *k == key) {
            let names = after.take().map(|(_, n)| n).unwrap_or_default();
            push(&mut bytes, &names);
        }
    }
    if !top_done {
        push(&mut bytes, &top);
    }
    // Every anchor is a line of the snapshot, so nothing is left; never lose a line anyway.
    let mut left: Vec<(String, Vec<String>)> = before.into_iter().collect();
    left.extend(after);
    left.sort();
    for (_, names) in left {
        push(&mut bytes, &names);
    }
    out.bytes = Some(bytes);
    out
}

/// The state a restore writes: the snapshot's files with the restored `modlist.txt` (the
/// current one when the snapshot has none: it is kept), and its mod set plus every folder that
/// exists now (a restore never deletes one).
fn restored_state(target: &State, current: &State, modlist: &RestoredModlist) -> State {
    let mut st = target.clone();
    if let Some(bytes) = &modlist.bytes
        && let Some(f) = st.files.iter_mut().find(|(n, _)| eq_fold(n, "modlist.txt"))
    {
        f.1 = bytes.clone();
    }
    if target.file("modlist.txt").is_none()
        && let Some(f) = current
            .files
            .iter()
            .find(|(n, _)| eq_fold(n, "modlist.txt"))
    {
        st.files.push(f.clone());
    }
    if let (Some(mods), Some(now)) = (st.mods.as_mut(), current.mods.as_ref()) {
        let before = mods.len();
        mods.extend(
            now.iter()
                .filter(|m| target.find_mod(&m.name).is_none())
                .cloned(),
        );
        if mods.len() != before {
            mods.sort_by(|a, b| fold_case(&a.name).cmp(&fold_case(&b.name)));
        }
    }
    st
}

/// «A», «B», … — at most ten names, then «и ещё N».
fn quoted_list(names: &[String]) -> String {
    const MAX: usize = 10;
    let mut s = names
        .iter()
        .take(MAX)
        .map(|n| format!("«{n}»"))
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > MAX {
        s.push_str(&format!(" и ещё {}", names.len() - MAX));
    }
    s
}

/// Warnings about the lines of mods, backups and sections from after the snapshot: kept or
/// dropped.
fn modlist_warnings(m: &RestoredModlist) -> Vec<String> {
    let mut w = Vec::new();
    let kept_of = |kind: ModKind| -> Vec<String> {
        m.kept
            .iter()
            .filter(|(n, _)| ModKind::from_folder_name(n) == kind)
            .map(|(n, _)| n.clone())
            .collect()
    };
    let mods = kept_of(ModKind::Regular);
    let backups = kept_of(ModKind::Backup);
    // Backups are counted after the mods («и 2 резервные копии»), named when alone.
    let tail = match (backups.len(), mods.len()) {
        (0, _) => String::new(),
        (n, named) => format!(
            "{} {}",
            if named > 10 { ", а также" } else { " и" },
            crate::ru::count(n, ["резервная копия", "резервные копии", "резервных копий"])
        ),
    };
    match (mods.len(), backups.len()) {
        (0, 0) => {}
        (0, 1) => w.push(format!(
            "Резервная копия мода, сделанная после снимка, остаётся в списке выключенной на своём \
             месте: {}.",
            quoted_list(&backups)
        )),
        (0, _) => w.push(format!(
            "Резервные копии модов, сделанные после снимка, остаются в списке выключенными на \
             своих местах: {}.",
            quoted_list(&backups)
        )),
        (1, _) => w.push(format!(
            "Мод, поставленный после снимка, остаётся в списке выключенным на своём месте: {}{tail}.",
            quoted_list(&mods)
        )),
        _ => w.push(format!(
            "Моды, поставленные после снимка, остаются в списке выключенными на своих местах: \
             {}{tail}.",
            quoted_list(&mods)
        )),
    }
    let sections: Vec<String> = m
        .kept
        .iter()
        .filter_map(|(n, _)| n.strip_suffix("_separator").map(str::to_string))
        .collect();
    match sections.len() {
        0 => {}
        1 => w.push(format!(
            "Раздел, созданный после снимка, остаётся на своём месте: {}.",
            quoted_list(&sections)
        )),
        _ => w.push(format!(
            "Разделы, созданные после снимка, остаются на своих местах: {}.",
            quoted_list(&sections)
        )),
    }
    match m.dropped.len() {
        0 => {}
        1 => w.push(format!(
            "В modlist.txt есть строка без папки мода — откат её уберёт, как убирает MO2: {}.",
            quoted_list(&m.dropped)
        )),
        _ => w.push(format!(
            "В modlist.txt есть строки без папки мода — откат их уберёт, как убирает MO2: {}.",
            quoted_list(&m.dropped)
        )),
    }
    w
}

/// Lines of the snapshot's `modlist.txt` (not unmanaged) whose folder is gone now, that the
/// current file does not have and that the restore does not bring back (`actions`, recreated
/// `separators`): the restore writes them back with the snapshot's bytes, and neither MO2 nor
/// DXMod shows them. In snapshot order, each name once.
fn stale_lines(
    target: &State,
    current: &State,
    actions: &[Action],
    separators: &[String],
) -> Vec<String> {
    let Some(data) = target.file("modlist.txt") else {
        return Vec::new();
    };
    // Without a mod set (never for a captured state) every line counts as having a folder.
    if current.mods.is_none() {
        return Vec::new();
    }
    let mut skip: HashSet<String> = current
        .file("modlist.txt")
        .map(parse_modlist)
        .unwrap_or_default()
        .into_iter()
        .filter(|l| l.prefix != ModListPrefix::Foreign)
        .map(|l| fold_case(&l.name).into_owned())
        .chain(actions.iter().map(|a| fold_case(&a.name).into_owned()))
        .chain(separators.iter().map(|s| fold_case(s).into_owned()))
        .collect();
    parse_modlist(data)
        .into_iter()
        .filter(|l| l.prefix != ModListPrefix::Foreign && current.find_mod(&l.name).is_none())
        .filter(|l| skip.insert(fold_case(&l.name).into_owned()))
        .map(|l| l.name)
        .collect()
}

/// The warning about [`stale_lines`].
fn stale_warning(names: &[String]) -> Option<String> {
    match names.len() {
        0 => None,
        1 => Some(format!(
            "В снимке есть строка без папки мода — откат вернёт её в modlist.txt как в снимке; \
             MO2 и DXMod её не покажут: {}.",
            quoted_list(names)
        )),
        n => Some(format!(
            "В снимке есть {} без папок модов — откат вернёт их в modlist.txt как в снимке; \
             MO2 и DXMod их не покажут: {}.",
            crate::ru::count(n, ["строка", "строки", "строк"]),
            quoted_list(names)
        )),
    }
}

/// The fallback warning: `modlist.txt` changes, the diff is empty and nothing else says why.
const MODLIST_SERVICE_ONLY: &str = "modlist.txt снимка отличается от текущего только служебными \
     строками (строки без папок, комментарии, концы строк) — откат запишет файл снимка байт в байт.";

impl Planned {
    /// `modsToBringBack` and `warnings` from the actions.
    pub fn refresh(&mut self) {
        self.plan.mods_to_bring_back = self
            .actions
            .iter()
            .map(|a| BringBack {
                name: a.name.clone(),
                from: match a.source {
                    Source::Replaced(_) => BringBackFrom::Replaced,
                    Source::Archive(_) | Source::Staged(_) => BringBackFrom::Archive,
                    Source::Missing => BringBackFrom::Missing,
                },
            })
            .collect();
        let mut w = self.base_warnings.clone();
        let count = |f: BringBackFrom| {
            self.plan
                .mods_to_bring_back
                .iter()
                .filter(|b| b.from == f)
                .count()
        };
        let missing = count(BringBackFrom::Missing);
        if missing > 0 {
            w.push(format!(
                "Не вернуть: {} — их старых папок нет в dxmod\\replaced, а архивов нет в загрузках. \
                 В списке модов их не будет.",
                crate::ru::count(missing, ["мод", "мода", "модов"])
            ));
        }
        let archives = count(BringBackFrom::Archive);
        if archives > 0 {
            w.push(format!(
                "Из архивов в «Загрузках» будет заново установлено: {}.",
                crate::ru::count(archives, ["мод", "мода", "модов"])
            ));
        }
        self.plan.warnings = w;
    }
}

/// `<instance>\dxmod\replaced` and `<mods>\.dxmod-replaced`.
pub fn replaced_dirs(s: &Session) -> [PathBuf; 2] {
    [
        instance_data_dir(&s.instance).join(REPLACED_DIR),
        s.instance
            .paths
            .mods
            .join(doryx_install::archive::install::REPLACED_FALLBACK),
    ]
}

/// The time of a kept folder of mod `name` and its number among the folders kept in the same
/// second (1: the first), from its exact name:
/// - `<name>-<stamp>` or `<name>-<stamp>_<n>` (the installer, «Удалить мод», a restore);
/// - `<name> <stamp>` (the tools), or that or `<name> <stamp> (<n>)` as
///   [`crate::tools::install::free_dir`] makes it («Автоперегенерация», «Русификатор»:
///   [`crate::ru_radar::write::aside_dir`]);
///
/// with n ≥ 2 and `<stamp>` = `YYYY-MM-DD_HH-MM-SS`; after a space also the older
/// `YYYY-MM-DD HH-MM-SS` («Русификатор» folders put aside by earlier builds; for a mod whose own
/// name ends in a date, «X 2026-11-14», such an old folder of it may also read as one of «X» —
/// [`pick_replaced`] then still needs its fingerprint or version). Anything else is
/// not that mod's folder: «X 2-…» or «SkyUI 5.2 SE-…» is never taken for «X» or «SkyUI», nor is
/// a folder without the stamp right after the name (`X regen-failed <stamp>`, `X undo <stamp>`,
/// `X regen-interrupted <stamp>`, `X failed <stamp>`, `X output <stamp> …`), nor a `_<n>` tail
/// after a space or a ` (<n>)` tail after a `-`.
pub fn kept_stamp(folder: &str, name: &str) -> Option<(NaiveDateTime, u32)> {
    let f = fold_case(folder);
    let n = fold_case(name);
    let rest = f.strip_prefix(n.as_ref())?;
    let sep = rest.chars().next()?;
    if sep != '-' && sep != ' ' {
        return None;
    }
    let rest = &rest[1..];
    let (stamp, tail) = (rest.get(..19)?, rest.get(19..)?);
    let t = parse_stamp(stamp, sep == ' ')?;
    let k = match (sep, tail) {
        (_, "") => 1,
        ('-', t) => copy_number(t.strip_prefix('_')?)?,
        (_, t) => copy_number(t.strip_prefix(" (")?.strip_suffix(')')?)?,
    };
    Some((t, k))
}

/// `YYYY-MM-DD_HH-MM-SS` (`spaced`: also `YYYY-MM-DD HH-MM-SS`), every digit in its place.
fn parse_stamp(stamp: &str, spaced: bool) -> Option<NaiveDateTime> {
    let b = stamp.as_bytes();
    let shaped = b.len() == 19
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 | 13 | 16 => *c == b'-',
            10 => *c == b'_' || (spaced && *c == b' '),
            _ => c.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    // ASCII only here: the separator is one byte.
    let date = format!("{}_{}", &stamp[..10], &stamp[11..]);
    NaiveDateTime::parse_from_str(&date, "%Y-%m-%d_%H-%M-%S").ok()
}

/// The `<n>` of a folder kept after another in the same second: digits only, n ≥ 2.
fn copy_number(n: &str) -> Option<u32> {
    if n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    n.parse::<u32>().ok().filter(|k| *k >= 2)
}

/// A kept folder: its time, version, mtime and top-level size.
struct Candidate {
    path: PathBuf,
    at: (NaiveDateTime, u32),
    version: Option<String>,
    has_meta: bool,
    mtime: u64,
    size: u64,
}

/// The kept folders of mod `name` in `dirs` (the names [`kept_stamp`] takes), newest first.
fn candidates(dirs: &[PathBuf], name: &str) -> Vec<Candidate> {
    let mut out = Vec::new();
    for d in dirs {
        let Ok(rd) = fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let Some(at) = kept_stamp(&n, name) else {
                continue;
            };
            if !e.path().is_dir() {
                continue;
            }
            let meta = fs::read(e.path().join("meta.ini")).ok();
            let mtime = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64);
            let size = fs::read_dir(e.path())
                .map(|rd| {
                    rd.flatten()
                        .filter_map(|f| f.metadata().ok())
                        .filter(|m| m.is_file())
                        .map(|m| m.len())
                        .sum()
                })
                .unwrap_or(0);
            out.push(Candidate {
                path: e.path(),
                at,
                version: meta
                    .as_deref()
                    .and_then(|m| MetaIni::parse(m).version)
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty()),
                has_meta: meta.is_some(),
                mtime,
                size,
            });
        }
    }
    // Newest first, by the time in the name.
    out.sort_by_key(|c| std::cmp::Reverse(c.at));
    out
}

/// What [`pick_replaced`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Found(PathBuf),
    /// A snapshot without versions and several whole folders: which one is unclear.
    Ambiguous(usize),
    None,
}

/// The kept folder that is the snapshot's version of a mod: the same folder (its mtime and
/// size, kept by a rename), else the newest with the same `meta.ini` version and top-level size
/// (a merge keeps only some files: no match). For a snapshot without versions (an old backup)
/// only a single whole folder (with `meta.ini`) is taken; with several, nothing is guessed.
pub fn pick_replaced(dirs: &[PathBuf], name: &str, want: Option<&ModFp>) -> Pick {
    let c = candidates(dirs, name);
    let found = match want {
        Some(fp) => c
            .iter()
            .find(|x| fp.mtime != 0 && x.mtime == fp.mtime && x.size == fp.size)
            .or_else(|| {
                c.iter().find(|x| {
                    fp.version.is_some()
                        && x.version == fp.version
                        && (fp.size == 0 || x.size == fp.size)
                })
            })
            .map(|x| x.path.clone()),
        None => {
            let whole: Vec<&Candidate> = c.iter().filter(|x| x.has_meta).collect();
            match whole.as_slice() {
                [] => None,
                [one] => Some(one.path.clone()),
                many => return Pick::Ambiguous(many.len()),
            }
        }
    };
    found.map_or(Pick::None, Pick::Found)
}

/// The kept folder of `name` that is exactly the snapshot's folder: the same time and top-level
/// size (a move keeps both). Only folders DXMod moved aside whole match.
fn pick_exact(dirs: &[PathBuf], name: &str, want: &ModFp) -> Option<PathBuf> {
    if want.mtime == 0 {
        return None;
    }
    candidates(dirs, name)
        .into_iter()
        .find(|c| c.mtime == want.mtime && c.size == want.size)
        .map(|c| c.path)
}

/// The archive a mod was installed from, when it is still there.
fn archive_of(fp: &ModFp, downloads: &Path) -> Option<PathBuf> {
    let file = fp.file.as_deref()?;
    let p = Path::new(file);
    if p.is_absolute() && p.is_file() {
        return Some(p.to_path_buf());
    }
    let local = downloads.join(p.file_name()?);
    local.is_file().then_some(local)
}

/// The plan for restoring `target` over `current` (no side effects; archives are checked by
/// the caller).
pub fn plan(
    id: &str,
    target: Arc<State>,
    current: State,
    replaced: &[PathBuf],
    downloads: &Path,
) -> Planned {
    plan_with(id, target, current, replaced, downloads, &super::edits::ListEdits::default(), None)
}

/// [`plan`] that also knows DXMod's list edits (`edits`, [`super::edits`]) and the time of the
/// snapshot (`since`, Unix ms of its newest event):
/// - a mod whose folder «Вернуть из копии» replaced (a swap record) and that has the snapshot's
///   version still comes back: the very folder of the snapshot from `dxmod\replaced` (same time
///   and size), else — the snapshot's fingerprint may be older than a later `meta.ini` edit —
///   the folder the first swap after the snapshot put aside;
/// - a separator of the snapshot whose folder is gone comes back from `dxmod\replaced` the same
///   way (its colour and notes with it: the very folder, else the first one put aside after the
///   snapshot), else it is recreated empty.
pub fn plan_with(
    id: &str,
    target: Arc<State>,
    current: State,
    replaced: &[PathBuf],
    downloads: &Path,
    edits: &super::edits::ListEdits,
    since: Option<i64>,
) -> Planned {
    let swapped = super::edits::swapped(edits);
    // The first folder of a swap after the snapshot.
    let swap_after = |name: &str| -> Option<PathBuf> {
        let since = since?;
        edits
            .swaps
            .iter()
            .filter(|s| eq_fold(&s.name, name) && s.ms >= since)
            .min_by_key(|s| s.ms)
            .map(|s| PathBuf::from(&s.kept))
            .filter(|p| p.is_dir())
    };
    // The first folder of `name` put aside after the snapshot (by the time in its name).
    let aside_after = |name: &str| -> Option<PathBuf> {
        let since = chrono::Local
            .timestamp_millis_opt(since?)
            .single()?
            .naive_local()
            .with_nanosecond(0)?;
        candidates(replaced, name)
            .into_iter()
            .filter(|c| c.has_meta && c.at.0 >= since)
            .min_by_key(|c| c.at)
            .map(|c| c.path)
    };
    // Against what the restore writes (the kept lines of mods from after the snapshot too).
    let modlist = restored_modlist(&target, &current);
    let mut d = diff::diff(
        &current,
        &restored_state(&target, &current, &modlist),
        "current",
        id,
    );
    // A snapshot without `modlist.txt` keeps the current one (see `restore_files`).
    let modlist_changes =
        modlist.bytes.is_some() && modlist.bytes.as_deref() != current.file("modlist.txt");
    if modlist_changes {
        d.identical = false;
    }
    let use_set = target.mods.is_some() && current.mods.is_some();
    let now = diff::present(&current, true);
    let then = diff::present(&target, use_set);
    // Enabled now, not in the snapshot, folder there: disabled at its place (never deleted).
    let mods_to_disable: Vec<String> = modlist
        .kept
        .iter()
        .filter(|(n, on)| *on && diff::is_mod_name(n))
        .map(|(n, _)| n.clone())
        .collect();
    let mut actions = Vec::new();
    let mut base_warnings: Vec<String> = Vec::new();
    for (key, name) in &then {
        let want = target.find_mod(name);
        let exists_now = now.contains_key(key);
        let replaced_since = exists_now
            && want.is_some_and(|w| {
                current
                    .find_mod(name)
                    .is_some_and(|c| c.version != w.version)
            });
        // Replaced by a copy with the same version: only that exact folder comes back.
        let swapped_back = (exists_now && !replaced_since && swapped.contains(key))
            .then(|| {
                let w = want?;
                let c = current.find_mod(name)?;
                ((c.mtime, c.size) != (w.mtime, w.size))
                    .then(|| pick_exact(replaced, name, w).or_else(|| swap_after(name)))
                    .flatten()
            })
            .flatten();
        if let Some(p) = swapped_back {
            actions.push(Action {
                name: name.clone(),
                exists_now: true,
                source: Source::Replaced(p),
            });
            continue;
        }
        if exists_now && !replaced_since {
            continue;
        }
        let source = match pick_replaced(replaced, name, want) {
            Pick::Found(p) => Source::Replaced(p),
            Pick::Ambiguous(n) => {
                base_warnings.push(format!(
                    "«{name}»: в dxmod\\replaced несколько старых копий ({n}), а версии в снимке нет — \
                     какую вернуть, не ясно. Верните нужную сами."
                ));
                Source::Missing
            }
            Pick::None => match want.and_then(|w| archive_of(w, downloads)) {
                Some(a) => Source::Archive(a),
                None => Source::Missing,
            },
        };
        // A newer version stays when its old one cannot come back.
        if exists_now && source == Source::Missing {
            base_warnings.push(kept_newer_text(name, &current, want));
            continue;
        }
        actions.push(Action {
            name: name.clone(),
            exists_now,
            source,
        });
    }
    let mut separators: Vec<String> = Vec::new();
    for n in diff::modlist_entries(&target)
        .into_iter()
        .map(|(n, _)| n)
        .filter(|n| n.ends_with("_separator") && current.find_mod(n).is_none())
    {
        if actions.iter().any(|a| eq_fold(&a.name, &n)) || separators.iter().any(|s| eq_fold(s, &n)) {
            continue;
        }
        let found = target
            .find_mod(&n)
            .and_then(|w| pick_exact(replaced, &n, w))
            .or_else(|| aside_after(&n));
        match found {
            Some(p) => actions.push(Action {
                name: n,
                exists_now: false,
                source: Source::Replaced(p),
            }),
            None => separators.push(n),
        }
    }
    // The `modlist.txt` warnings first: kept and dropped lines, the snapshot's own lines without
    // a folder, else (bytes change, nothing in the diff) the fallback.
    let mut modlist_notes = modlist_warnings(&modlist);
    modlist_notes.extend(stale_warning(&stale_lines(
        &target,
        &current,
        &actions,
        &separators,
    )));
    if modlist_changes && modlist_notes.is_empty() && diff::is_empty(&d) {
        modlist_notes.push(MODLIST_SERVICE_ONLY.to_string());
    }
    modlist_notes.append(&mut base_warnings);
    base_warnings = modlist_notes;
    if target.partial {
        base_warnings.push(
            "Снимок сделан из старой резервной копии: версий модов в нём нет. Вернутся списки, \
             порядок и INI, а пропавшие моды — только если их старые папки есть в dxmod\\replaced."
                .to_string(),
        );
    }
    for (name, _) in &current.files {
        if target.file(name).is_some() {
            continue;
        }
        if eq_fold(name, "modlist.txt") {
            base_warnings.push(format!(
                "Файла {name} в снимке нет — текущий список модов останется как есть."
            ));
        } else if !LIST_FILES.iter().any(|l| eq_fold(l, name)) {
            base_warnings.push(format!(
                "Файла {name} в снимке нет — он останется как есть."
            ));
        }
    }
    if d.identical {
        base_warnings.push(IDENTICAL.into());
    }
    let mut p = Planned {
        plan: RestorePlan {
            snapshot_id: id.to_string(),
            diff: d,
            mods_to_disable,
            mods_to_bring_back: Vec::new(),
            warnings: Vec::new(),
            blocked: None,
        },
        target,
        current,
        actions,
        separators,
        modlist,
        plugin_moves: Vec::new(),
        base_warnings,
    };
    p.refresh();
    p
}

/// The plugins moved since `since` (see [`super::edits::plugin_moves_since`]) that the restore of
/// `p` puts back in `mods_dir`, and the warnings of those it cannot: a mod reinstalled from its
/// archive or that is gone is skipped silently. A mod brought back from `dxmod\replaced` is looked
/// at in that folder: one that still holds the plugin where it was moved to (the folder of the
/// snapshot that «Вернуть из копии» put aside after the move) gets it back inside, once in place.
fn plugin_moves(p: &Planned, edits: &super::edits::ListEdits, since: i64, mods_dir: &Path) -> (Vec<PluginBack>, Vec<String>) {
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    for b in super::edits::plugin_moves_since(edits, since) {
        let file = b.then.rsplit('\\').next().unwrap_or(&b.then).to_string();
        if let Some(a) = p.actions.iter().find(|a| eq_fold(&a.name, &b.name)) {
            if let Source::Replaced(src) = &a.source
                && src.join(&b.now).is_file()
                && fs::symlink_metadata(src.join(&b.then)).is_err()
            {
                let dir = mods_dir.join(&a.name);
                let (from, to) = (dir.join(&b.now), dir.join(&b.then));
                out.push(PluginBack { name: a.name.clone(), file, from, to, now: b.now, then: b.then, with_folder: true });
            }
            continue;
        }
        let dir = mods_dir.join(&b.name);
        if !dir.is_dir() {
            continue;
        }
        let (from, to) = (dir.join(&b.now), dir.join(&b.then));
        if !from.is_file() {
            warnings.push(format!(
                "«{file}» («{}»): плагина уже нет в «{}» — вернуть его на место нечего.",
                b.name, b.now
            ));
        } else if fs::symlink_metadata(&to).is_ok() {
            warnings.push(format!(
                "«{file}» («{}»): на прежнем месте «{}» уже есть файл — плагин останется в «{}».",
                b.name, b.then, b.now
            ));
        } else {
            out.push(PluginBack { name: b.name, file, from, to, now: b.now, then: b.then, with_folder: false });
        }
    }
    (out, warnings)
}

/// The profile files of the restore: (name, new bytes, or `None` = remove). `modlist.txt` is
/// [`Planned::modlist`] (the snapshot's with the kept lines); a list file the snapshot does not
/// have is removed, except `modlist.txt`: it is kept (removing it would empty the mod list).
pub fn restore_files(p: &Planned) -> Vec<(String, Option<Vec<u8>>)> {
    let mut out: Vec<(String, Option<Vec<u8>>)> = Vec::new();
    for (name, data) in &p.target.files {
        let data = match &p.modlist.bytes {
            Some(bytes) if eq_fold(name, "modlist.txt") => bytes.clone(),
            _ => data.clone(),
        };
        out.push((name.clone(), Some(data)));
    }
    for l in LIST_FILES {
        if !eq_fold(l, "modlist.txt")
            && p.target.file(l).is_none()
            && let Some((name, _)) = p.current.files.iter().find(|(n, _)| eq_fold(n, l))
        {
            out.push((name.clone(), None));
        }
    }
    out
}

/// A step of [`apply_files`], for the tests' simulated power cuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyStep {
    /// Every temp file and copy is written.
    Prepared,
    /// The n-th file was replaced.
    Replaced(usize),
}

/// Writes `files` into `dir` all or nothing (see the module docs). `fail_at` makes the n-th
/// replacement fail (tests); `step` is told each step (tests).
///
/// Every new file is written to a temp file and flushed first; every file that will be
/// replaced or removed is copied aside first (a copy keeps its bytes and modification time).
/// Only then are the files replaced, each with one write-through rename, so a file of the
/// profile is always complete. On a failure the copies are renamed back over what was already
/// replaced, and a file that did not exist before is removed again. The temp file and copy
/// names are [`temp_names`] (the restore journal names them too).
pub fn apply_files(
    dir: &Path,
    files: &[(String, Option<Vec<u8>>)],
    fail_at: Option<usize>,
    step: &dyn Fn(ApplyStep),
) -> io::Result<()> {
    struct Step {
        target: PathBuf,
        tmp: Option<PathBuf>,
        /// Copy of the existing file (`None`: there was none).
        aside: Option<PathBuf>,
    }
    let mut steps: Vec<Step> = Vec::new();
    let cleanup = |steps: &[Step]| {
        for s in steps {
            for p in s.tmp.iter().chain(s.aside.iter()) {
                let _ = fs::remove_file(p);
            }
        }
    };
    for (name, data) in files {
        let target = find_file_ci(dir, name).unwrap_or_else(|| dir.join(name));
        let (tmp, copy) = temp_names(dir, name);
        let mut s = Step {
            target,
            tmp: None,
            aside: None,
        };
        let prepared = (|| -> io::Result<()> {
            if s.target.is_file() {
                fs::copy(&s.target, &copy)?;
                // Flushing needs write access to the file.
                fs::OpenOptions::new().write(true).open(&copy)?.sync_all()?;
                s.aside = Some(copy);
            }
            if let Some(d) = data {
                s.tmp = Some(tmp.clone());
                let mut f = fs::File::create(&tmp)?;
                io::Write::write_all(&mut f, d)?;
                f.sync_all()?;
            }
            Ok(())
        })();
        steps.push(s);
        if let Err(e) = prepared {
            cleanup(&steps);
            return Err(e);
        }
    }
    step(ApplyStep::Prepared);
    let mut done = 0usize;
    let mut failure: Option<io::Error> = None;
    for (i, s) in steps.iter().enumerate() {
        let r = if fail_at == Some(i) {
            Err(io::Error::other("тестовый сбой записи"))
        } else {
            match (&s.tmp, &s.aside) {
                (Some(t), _) => commit_file(t, &s.target),
                (None, Some(_)) => fs::remove_file(&s.target),
                (None, None) => Ok(()),
            }
        };
        if let Err(e) = r {
            failure = Some(e);
            break;
        }
        done = i + 1;
        step(ApplyStep::Replaced(i));
    }
    let Some(e) = failure else {
        cleanup(&steps);
        return Ok(());
    };
    // Roll back what was replaced, newest first.
    let mut lost = Vec::new();
    for s in steps[..done].iter().rev() {
        let back = match &s.aside {
            Some(a) => durable_rename(a, &s.target),
            None if s.target.exists() => fs::remove_file(&s.target),
            None => Ok(()),
        };
        if back.is_err() {
            lost.push(s.target.display().to_string());
        }
    }
    cleanup(&steps);
    if lost.is_empty() {
        Err(e)
    } else {
        Err(io::Error::other(format!(
            "{e}; не удалось вернуть: {}",
            lost.join(", ")
        )))
    }
}

/// The existing mod folder named `name` (any case).
fn existing_folder(mods: &Path, name: &str) -> Option<PathBuf> {
    fs::read_dir(mods).ok()?.flatten().find_map(|e| {
        (eq_fold(&e.file_name().to_string_lossy(), name) && e.path().is_dir()).then(|| e.path())
    })
}

/// Warning: a newer version stays because the snapshot's one cannot come back.
fn kept_newer_text(name: &str, current: &State, want: Option<&ModFp>) -> String {
    let v = |x: Option<&String>| x.map_or("без номера".to_string(), |v| v.clone());
    format!(
        "«{name}» останется в версии {}: версии {} нет ни в dxmod\\replaced, ни в загрузках.",
        v(current.find_mod(name).and_then(|m| m.version.as_ref())),
        v(want.and_then(|m| m.version.as_ref()))
    )
}

/// Where a test makes the next restore stop as if the power went out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashAt {
    /// Reinstalls built in staging, nothing moved (phase `staging`).
    Staged,
    /// Moves planned (phase `moving`), none done.
    Planned,
    /// The first folder move done and journaled.
    FirstMove,
    /// The first folder move done, the journal not updated yet.
    FirstMoveUnjournaled,
    /// Profile temp files and copies written (phase `files`).
    FilesPrepared,
    /// One profile file replaced.
    FirstFileReplaced,
    /// Phase `committed`, before the session reload and the event.
    Committed,
    /// The `restore` event recorded, the journal not removed yet.
    EventRecorded,
    /// A failure after the first change, before the in-process rollback (a hook point only).
    BeforeRollback,
}

/// Removes the journal and the staging folder when the restore ends — unless it ends by a
/// panic (as a power cut would: the next open repairs it) or a rollback was incomplete.
struct JournalGuard {
    path: PathBuf,
    staging: PathBuf,
    keep: bool,
}

impl Drop for JournalGuard {
    fn drop(&mut self) {
        if self.keep || std::thread::panicking() {
            return;
        }
        let _ = fs::remove_file(&self.path);
        if self.staging.exists() {
            let _ = fs::remove_dir_all(&self.staging);
        }
    }
}

/// A journal write failed before the first change of the build.
fn jerr(e: io::Error) -> AppError {
    AppError::new(format!(
        "Журнал отката не записан: {e}. Ничего не изменено."
    ))
}

/// A journal write failed after the build began to change (the caller rolls back).
fn save_err(e: io::Error) -> AppError {
    AppError::new(format!("журнал отката не записан ({e})"))
}

/// Where a test makes a journal write of the next restore fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalFault {
    /// The write after the first folder move.
    FirstMoveSave,
    /// The `committed` write (every retry); removing the journal instead still works.
    CommitSave,
    /// The `committed` write and the removal that would replace it.
    CommitSaveAndRemove,
}

impl Core {
    /// Stops here when a test asked for a simulated power cut at `at`.
    fn restore_crash_point(&self, at: CrashAt) {
        #[cfg(test)]
        {
            let (hit, hook) = {
                let inner = self.tl();
                (inner.crash_at == Some(at), inner.restore_hook.clone())
            };
            if let Some(h) = hook {
                h(at);
            }
            if hit {
                std::panic::panic_any(format!("simulated power cut at {at:?}"));
            }
        }
        #[cfg(not(test))]
        let _ = at;
    }

    /// Why a restore is impossible right now (MO2, the game or a tool running, DXMod busy,
    /// another profile, an unfinished restore), as Russian text.
    fn restore_blocked(&self, s: &Session, target: &State) -> Option<String> {
        if self.timeline.restoring() {
            return Some("Откат уже идёт.".into());
        }
        let jpath = timeline_dir(&s.instance).join(journal::JOURNAL);
        if jpath.exists() && self.journal_trouble(&jpath).is_none() {
            // Not repaired yet: MO2 or the game ran when the build was opened (it will be once
            // they exit), or the build was not opened since.
            return Some(match self.timeline_hold() {
                Some(h) => h.text().to_string(),
                None => "Прерванный откат ещё не восстановлен. Откройте сборку заново — DXMod \
                         восстановит её сам."
                    .to_string(),
            });
        }
        if self.events.game().is_busy() {
            return Some(
                "Сейчас через DXMod запущены игра или инструмент. Дождитесь их завершения.".into(),
            );
        }
        if s.instance.mo2_running().unwrap_or(true) {
            return Some("Mod Organizer 2 запущен для этой сборки. Закройте его: иначе он перезапишет откат.".into());
        }
        if let Some(b) = game_running(&self.procs) {
            return Some(b);
        }
        if self.starter.running.load(Ordering::SeqCst) {
            return Some("Идёт установка стартового набора. Дождитесь её окончания.".into());
        }
        if matches!(
            self.install.busy.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ) {
            return Some("Идёт установка мода. Дождитесь её окончания.".into());
        }
        if self.lists_busy() {
            return Some("Сейчас DXMod меняет списки (сортировка). Повторите через минуту.".into());
        }
        if !lock(&self.tools.installing).is_empty() {
            return Some("Устанавливается инструмент. Дождитесь окончания установки.".into());
        }
        if let Err(e) = self.archives_writes_allowed() {
            return Some(e.0);
        }
        if target.profile != s.profile.name {
            return Some(format!(
                "Этот снимок относится к профилю «{}». Откройте этот профиль, чтобы откатить.",
                target.profile
            ));
        }
        None
    }

    /// The full plan for `id` (archives checked).
    fn tl_plan(&self, id: &str) -> AppResult<Planned> {
        if !store::is_hash(id) {
            return Err(AppError::new("Неверный номер снимка."));
        }
        // When the snapshot was the state (its newest event): taken before the session lock.
        let since = self.timeline_snapshot_time(id);
        let mut p = self.with_session(|s| {
            let (target, current) = {
                let mut inner = self.tl();
                self.tl_load(&mut inner, &s.instance)?;
                let target = self.tl_state(&mut inner, id)?;
                (target, self.tl_capture(s, &inner)?)
            };
            // DXMod's renames and hand-set versions since the snapshot are kept (see `edits`).
            let edits = super::edits::load(&s.instance);
            let mut target = super::edits::align(&target, &current, &edits).0;
            // A snapshot of this profile taken before DXMod renamed it.
            if target.profile != current.profile && super::edits::profile_became(&edits, &target.profile, &current.profile) {
                target.profile = current.profile.clone();
            }
            let target = Arc::new(target);
            let mut p = plan_with(
                id,
                target,
                current,
                &replaced_dirs(s),
                &s.instance.paths.downloads,
                &edits,
                since,
            );
            // MO2 parity part 3 stage 2: plugins moved inside their mods since the snapshot.
            if let Some(since) = since {
                let (moves, warnings) = plugin_moves(&p, &edits, since, &s.instance.paths.mods);
                if !moves.is_empty() {
                    let list: Vec<String> = moves.iter().map(|m| format!("«{}» («{}»)", m.file, m.name)).collect();
                    p.base_warnings.retain(|w| w != IDENTICAL);
                    p.plan.diff.identical = false;
                    p.base_warnings.push(format!("Плагины вернутся на прежнее место в папках модов: {}.", list.join(", ")));
                }
                p.base_warnings.extend(warnings);
                p.plugin_moves = moves;
            }
            p.plan.blocked = self.restore_blocked(s, &p.target);
            Ok(p)
        })?;
        // Archives are opened outside the session lock (the analysis takes it).
        let mut extra = Vec::new();
        for a in &mut p.actions {
            let Source::Archive(path) = &a.source else {
                continue;
            };
            match self.analyze_archive(&path.display().to_string()) {
                Ok(an) if !matches!(an.analysis.layout, Layout::Fomod | Layout::Unknown | Layout::Bain) => {}
                Ok(an) => {
                    // A BAIN archive needs the user's packages too (MO2 parity part 3 stage 2).
                    let what = if an.analysis.layout == Layout::Bain {
                        "пакет BAIN с выбором частей"
                    } else {
                        "установщик с выбором вариантов (FOMOD)"
                    };
                    extra.push(format!(
                        "«{}»: архив {} — {what}, установите его через «Загрузки» сами.",
                        a.name, an.analysis.archive
                    ));
                    a.source = Source::Missing;
                }
                Err(e) => {
                    extra.push(format!("«{}»: архив не открывается ({e}).", a.name));
                    a.source = Source::Missing;
                }
            }
        }
        for a in p
            .actions
            .iter()
            .filter(|a| a.exists_now && a.source == Source::Missing)
        {
            extra.push(kept_newer_text(
                &a.name,
                &p.current,
                p.target.find_mod(&a.name),
            ));
        }
        p.actions
            .retain(|a| !(a.exists_now && a.source == Source::Missing));
        p.base_warnings.extend(extra);
        let trouble = self
            .with_session(|s| {
                Ok(self.journal_trouble(&timeline_dir(&s.instance).join(journal::JOURNAL)))
            })
            .ok()
            .flatten();
        if let Some(why) = trouble {
            p.base_warnings.push(format!(
                "Прошлый прерванный откат довести не удалось ({why}). Этот откат вернёт сборку в \
                 известное состояние, а журнал прошлого будет сохранён в dxmod\\replaced."
            ));
        }
        p.refresh();
        Ok(p)
    }

    /// `planRestore`.
    pub fn plan_restore(&self, id: &str) -> AppResult<RestorePlan> {
        self.wait_ready();
        Ok(self.tl_plan(id)?.plan)
    }

    /// `restoreSnapshot`: applies the plan and records a `restore` event (returned).
    pub fn restore_snapshot(self: &Arc<Self>, id: &str) -> AppResult<TimelineEvent> {
        self.wait_ready();
        // A failed restore that changed nothing is not an event.
        let mut op = self.timeline_op(TimelineEventKind::Restore);
        op.set_title("Откат не выполнен");
        let mut p = self.tl_plan(id)?;
        if let Some(b) = &p.plan.blocked {
            return Err(AppError::new(b.clone()));
        }
        if self.timeline.restoring.swap(true, Ordering::SeqCst) {
            return Err(AppError::new("Откат уже идёт."));
        }
        struct Flag<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for Flag<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _flag = Flag(&self.timeline.restoring);
        let when = self.timeline_snapshot_time(id);
        let mut notes: Vec<String> = Vec::new();
        // Plugins put back inside their mods: (mod, from, to), relative («Склад» follows them).
        let mut plugins_back: Vec<(String, String, String)> = Vec::new();

        // 1. The lists locked for the whole restore: no install, sort write or auto placement.
        let _busy = match self.install.busy.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                return Err(AppError::new(
                    "Идёт установка мода. Дождитесь её окончания и повторите откат.",
                ));
            }
        };
        // Not `begin_list_write`: a repair that cannot finish refuses ordinary writes, and a
        // restore is the way out of it.
        let _guard = self.begin_restore_write()?;

        // 2. Backup and the journal (phase `staging`).
        let mut j = self.with_session(|s| {
            if s.profile.name != p.target.profile {
                return Err(AppError::new("Профиль сменился. Откат отменён."));
            }
            s.instance.ensure_mo2_not_running()?;
            if let Some(b) = game_running(&self.procs) {
                return Err(AppError::new(b));
            }
            self.backup_profile_strict(s, reason::RESTORE)?;
            // A journal recovery could not finish: kept in dxmod\replaced, then this restore
            // sets the build to a known state.
            let old_journal = timeline_dir(&s.instance).join(journal::JOURNAL);
            if old_journal.exists() {
                if self.journal_trouble(&old_journal).is_none() {
                    return Err(AppError::new(match self.timeline_hold() {
                        Some(h) => h.text(),
                        None => "Прерванный откат ещё не восстановлен. Откройте сборку заново.",
                    }));
                }
                let dir = instance_data_dir(&s.instance).join(REPLACED_DIR);
                let _ = fs::create_dir_all(&dir);
                let to = free_path(&dir, "restore-journal");
                fs::rename(&old_journal, &to).map_err(|e| {
                    AppError::new(format!(
                        "Журнал прерванного отката не перенесён в {}: {e}. Ничего не изменено.",
                        to.display()
                    ))
                })?;
                self.log(&format!(
                    "restore: the old restore journal is kept as {}",
                    to.display()
                ));
                self.clear_journal_trouble();
            }
            let started_ms = super::now_ms();
            let j = RestoreJournal {
                v: 1,
                started_ms,
                snapshot: id.to_string(),
                snapshot_ms: when,
                profile: s.profile.name.clone(),
                profile_dir: s.profile.dir.clone(),
                replaced_dir: instance_data_dir(&s.instance).join(REPLACED_DIR),
                staging: instance_data_dir(&s.instance)
                    .join(STAGING_DIR)
                    .join(format!("restore-{started_ms:x}")),
                phase: Phase::Staging,
                files: Vec::new(),
                moves: Vec::new(),
            };
            j.save(&timeline_dir(&s.instance).join(journal::JOURNAL))
                .map_err(jerr)?;
            Ok(j)
        })?;
        let jpath = self.with_session(|s| Ok(timeline_dir(&s.instance).join(journal::JOURNAL)))?;
        let mut guard = JournalGuard {
            path: jpath.clone(),
            staging: j.staging.clone(),
            keep: false,
        };

        // 3. Reinstalls built in staging under their exact list name (never in the mods folder).
        let staged_mods = j.staging.join("mods");
        for a in &mut p.actions {
            let Source::Archive(archive) = a.source.clone() else {
                continue;
            };
            match self.stage_archive_mod(&archive, &a.name, &staged_mods) {
                Ok(dir)
                    if dir
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy() == a.name) =>
                {
                    a.source = Source::Staged(dir);
                }
                Ok(dir) => {
                    notes.push(format!(
                        "«{}» не установлен из архива: имя папки не совпало ({})",
                        a.name,
                        dir.display()
                    ));
                    a.source = Source::Missing;
                }
                Err(e) => {
                    self.log(&format!("restore: reinstall of {} failed: {e}", a.name));
                    notes.push(format!("«{}» не установлен из архива: {e}", a.name));
                    a.source = Source::Missing;
                }
            }
        }
        self.restore_crash_point(CrashAt::Staged);

        // 4-6. Under the session lock: checks, blobs, folder moves, profile files.
        #[cfg(test)]
        let fail_at = self.tl().fail_restore_at;
        #[cfg(not(test))]
        let fail_at: Option<usize> = None;
        let applied = self.with_session_mut(|s| {
            if s.profile.name != p.target.profile {
                return Err(AppError::new("Профиль сменился. Откат отменён."));
            }
            s.instance.ensure_mo2_not_running()?;
            if let Some(b) = game_running(&self.procs) {
                return Err(AppError::new(b));
            }
            let files = restore_files(&p);
            let store = Store::new(timeline_dir(&s.instance));
            let old = read_profile_files(&s.profile.dir)
                .map_err(|e| AppError::new(format!("Файлы профиля не прочитаны: {e}")))?;
            let blob = |d: &[u8]| store.put_blob(d).map(|(r, _)| r).map_err(jerr);
            let mut jfiles = Vec::new();
            for (name, data) in &files {
                let (tmp, copy) = temp_names(&s.profile.dir, name);
                let before = old.iter().find(|(n, _)| eq_fold(n, name)).map(|(_, d)| d);
                jfiles.push(JFile {
                    name: name.clone(),
                    old: before.map(|d| blob(d)).transpose()?,
                    new: data.as_deref().map(blob).transpose()?,
                    tmp,
                    copy,
                });
            }
            // The folder moves, in order.
            let mods_dir = s.instance.paths.mods.clone();
            let [replaced, fallback] = replaced_dirs(s);
            let mut moves: Vec<JMove> = Vec::new();
            let mut groups: Vec<(usize, Option<usize>, usize)> = Vec::new(); // (action, aside, main)
            for (i, a) in p.actions.iter().enumerate() {
                let (from, kind) = match &a.source {
                    Source::Replaced(src) => (src.clone(), MoveKind::Bring),
                    Source::Staged(dir) => (dir.clone(), MoveKind::Place),
                    _ => continue,
                };
                let aside = existing_folder(&mods_dir, &a.name).map(|cur| {
                    let _ = fs::create_dir_all(&replaced);
                    moves.push(JMove {
                        kind: MoveKind::Aside,
                        to: free_path(&replaced, &a.name),
                        from: cur,
                        done: false,
                    });
                    moves.len() - 1
                });
                moves.push(JMove {
                    kind,
                    from,
                    to: mods_dir.join(&a.name),
                    done: false,
                });
                groups.push((i, aside, moves.len() - 1));
            }
            for sep in &p.separators {
                let dir = mods_dir.join(sep);
                if !dir.exists() {
                    moves.push(JMove {
                        kind: MoveKind::Separator,
                        from: PathBuf::new(),
                        to: dir,
                        done: false,
                    });
                }
            }
            // Plugins back to their places inside their mod folders (after the folders; one
            // inside a folder brought back was checked in that folder).
            for pm in &p.plugin_moves {
                if pm.with_folder || (pm.from.is_file() && fs::symlink_metadata(&pm.to).is_err()) {
                    moves.push(JMove {
                        kind: MoveKind::Plugin,
                        from: pm.from.clone(),
                        to: pm.to.clone(),
                        done: false,
                    });
                }
            }
            j.files = jfiles;
            j.moves = moves;
            j.phase = Phase::Moving;
            j.save(&jpath).map_err(jerr)?;
            self.restore_crash_point(CrashAt::Planned);
            #[cfg(test)]
            let fault = self.tl().journal_fault;
            #[cfg(not(test))]
            let fault: Option<JournalFault> = None;

            // From here on the build changes: every failure goes back through the journal.
            let profile_dir = s.profile.dir.clone();
            let mut brought = 0usize;
            let changed = (|| -> AppResult<()> {
                let mut first = true;
                let mut mark = |j: &mut RestoreJournal, k: usize, done: bool| -> AppResult<()> {
                    j.moves[k].done = done;
                    if done && first {
                        first = false;
                        self.restore_crash_point(CrashAt::FirstMoveUnjournaled);
                        if fault == Some(JournalFault::FirstMoveSave) {
                            return Err(save_err(io::Error::other("тестовый сбой журнала")));
                        }
                        j.save(&jpath).map_err(save_err)?;
                        self.restore_crash_point(CrashAt::FirstMove);
                        return Ok(());
                    }
                    j.save(&jpath).map_err(save_err)
                };
                for &(i, aside, main) in &groups {
                    if let Some(k) = aside {
                        let (from, to) = (j.moves[k].from.clone(), j.moves[k].to.clone());
                        let moved = match durable_rename_dir(&from, &to) {
                            Ok(()) => Ok(()),
                            Err(_) => {
                                // dxmod\replaced on another volume: the hidden folder on the
                                // mods volume, journaled before the folder goes there.
                                let _ = fs::create_dir_all(&fallback);
                                j.moves[k].to = free_path(&fallback, &p.actions[i].name);
                                j.save(&jpath).map_err(save_err)?;
                                durable_rename_dir(&from, &j.moves[k].to)
                            }
                        };
                        if let Err(e) = moved {
                            notes.push(format!(
                                "«{}» не возвращён: текущую папку не убрать ({e})",
                                p.actions[i].name
                            ));
                            p.actions[i].source = Source::Missing;
                            continue;
                        }
                        mark(&mut j, k, true)?;
                    }
                    let (from, to) = (j.moves[main].from.clone(), j.moves[main].to.clone());
                    match durable_rename_dir(&from, &to) {
                        Ok(()) => {
                            mark(&mut j, main, true)?;
                            if j.moves[main].kind == MoveKind::Bring {
                                brought += 1;
                            } else {
                                notes.push(format!("«{}» установлен из архива", p.actions[i].name));
                            }
                        }
                        Err(e) => {
                            let name = p.actions[i].name.clone();
                            notes.push(format!("«{name}» не возвращён из {} ({e})", from.display()));
                            if let Some(k) = aside {
                                // The newer folder back to its place; where it stays when it cannot.
                                let (cur, kept) = (j.moves[k].from.clone(), j.moves[k].to.clone());
                                match durable_rename_dir(&kept, &cur) {
                                    Ok(()) => mark(&mut j, k, false)?,
                                    Err(e2) => {
                                        let text = format!(
                                            "новая версия «{name}» осталась в {}: вернуть её в {} не \
                                             удалось ({e2})",
                                            kept.display(),
                                            cur.display()
                                        );
                                        self.log(&format!("restore: {text}"));
                                        notes.push(text);
                                    }
                                }
                            }
                            p.actions[i].source = Source::Missing;
                        }
                    }
                }
                for k in 0..j.moves.len() {
                    if j.moves[k].kind == MoveKind::Separator
                        && !j.moves[k].done
                        && fs::create_dir(&j.moves[k].to).is_ok()
                    {
                        mark(&mut j, k, true)?;
                    }
                }
                for k in 0..j.moves.len() {
                    if j.moves[k].kind != MoveKind::Plugin || j.moves[k].done {
                        continue;
                    }
                    let (from, to) = (j.moves[k].from.clone(), j.moves[k].to.clone());
                    // Inside a folder that could not be brought back: the folder there now is
                    // another one, left as it is.
                    let pm = p.plugin_moves.iter().find(|pm| pm.from == from);
                    if let Some(pm) = pm.filter(|pm| pm.with_folder)
                        && !p
                            .actions
                            .iter()
                            .any(|a| eq_fold(&a.name, &pm.name) && matches!(a.source, Source::Replaced(_)))
                    {
                        continue;
                    }
                    if let Some(dir) = to.parent() {
                        let _ = fs::create_dir_all(dir);
                    }
                    match crate::listedit::hidden::rename_entry(&from, &to) {
                        Ok(()) => {
                            mark(&mut j, k, true)?;
                            if let Some(pm) = p.plugin_moves.iter().find(|pm| pm.from == from) {
                                plugins_back.push((pm.name.clone(), pm.now.clone(), pm.then.clone()));
                            }
                        }
                        Err(e) => notes.push(format!(
                            "плагин {} не возвращён на место ({e})",
                            from.display()
                        )),
                    }
                }

                // The profile files.
                j.phase = Phase::Files;
                j.save(&jpath).map_err(save_err)?;
                apply_files(&profile_dir, &files, fail_at, &|st| match st {
                    ApplyStep::Prepared => self.restore_crash_point(CrashAt::FilesPrepared),
                    ApplyStep::Replaced(0) => self.restore_crash_point(CrashAt::FirstFileReplaced),
                    ApplyStep::Replaced(_) => {}
                })
                .map_err(|e| AppError::new(format!("файлы профиля не записаны ({e})")))?;

                // Commit: the `committed` journal, or, when it cannot be written, no journal at
                // all (nothing would roll the finished restore back); else roll back now.
                let mut committed = j.clone();
                committed.phase = Phase::Committed;
                let mut saved = false;
                for _ in 0..3 {
                    let r = match fault {
                        Some(JournalFault::CommitSave | JournalFault::CommitSaveAndRemove) => {
                            Err(io::Error::other("тестовый сбой журнала"))
                        }
                        _ => committed.save(&jpath),
                    };
                    match r {
                        Ok(()) => {
                            saved = true;
                            break;
                        }
                        Err(e) => self.log(&format!("restore: committed journal not written: {e}")),
                    }
                }
                if !saved {
                    let removed = match fault {
                        Some(JournalFault::CommitSaveAndRemove) => {
                            Err(io::Error::other("тестовый сбой журнала"))
                        }
                        _ => fs::remove_file(&jpath),
                    };
                    removed.map_err(save_err)?;
                    self.log("restore: committed by removing the journal");
                }
                j.phase = Phase::Committed;
                Ok(())
            })();

            if let Err(e) = changed {
                // Back to the old state by the journal (files from the store, folders by where
                // they are); the journal stays for the next open when that is incomplete.
                j.phase = Phase::Files;
                self.restore_crash_point(CrashAt::BeforeRollback);
                let r = journal::recover(&store, &j);
                for n in &r.notes {
                    self.log(&format!("restore rollback: {n}"));
                }
                match self.build_session(s.instance.clone(), &s.profile.name) {
                    Ok(fresh) => *s = fresh,
                    Err(re) => self.log(&format!("reload after a failed restore: {re}")),
                }
                self.log(&format!("restore failed after the build began to change: {e}"));
                if r.problems > 0 {
                    // The journal stays; writes and launches wait until the worker (every few
                    // seconds) or a new restore has put the build into a known state.
                    guard.keep = true;
                    let why = r.notes.iter().take(3).cloned().collect::<Vec<_>>();
                    self.timeline_hold_incomplete(
                        &s.instance.dir,
                        &jpath,
                        j.started_ms,
                        format!("не удалось: {}", why.join("; ")),
                    );
                    return Err(AppError::new(format!(
                        "Откат прерван: {e}. Вернуть сборку сразу удалось не полностью: часть \
                         папок или файлов занята другой программой. DXMod повторяет \
                         восстановление сам; до этого изменения сборки и запуск недоступны. \
                         Подробности в dxmod.log."
                    )));
                }
                return Err(AppError::new(format!(
                    "Откат не выполнен: {e}. Сборка возвращена в состояние до отката."
                )));
            }
            self.restore_crash_point(CrashAt::Committed);
            // The files are written: a failed reload does not undo the restore (the event is
            // still recorded; the next open reads the lists again).
            match self.build_session(s.instance.clone(), &s.profile.name) {
                Ok(fresh) => *s = fresh,
                Err(e) => {
                    self.log(&format!("restore: reload after the restore failed: {e}"));
                    notes.push(format!(
                        "список модов не перечитан ({e}) — откройте сборку заново"
                    ));
                }
            }
            Ok(brought)
        });
        drop(_guard);
        drop(_busy);
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_session_changed();
        self.preflight_list_changed();
        let brought = applied?;
        // A plugin put back keeps its hard link of «Склад без дублей»: its records follow it.
        if !plugins_back.is_empty()
            && let Ok(inst) = self.with_session(|s| Ok(s.instance.clone()))
        {
            for (name, from, to) in &plugins_back {
                if let Err(e) = self.dedup_follow_move(&inst, name, from, to) {
                    self.log(&format!("restore: «Склад» records of {name}\\{from} not renamed: {e}"));
                }
            }
        }
        // «Безопасное обновление» part 3: a batch of updates made after this snapshot is closed.
        self.update_batch_restored(id);
        self.log(&format!(
            "restore of snapshot {id}: {brought} folders brought back, notes {notes:?}"
        ));
        op.always();
        op.set_title(restore_title(when));
        let disabled = p.plan.mods_to_disable.len();
        let mut detail: Vec<String> = Vec::new();
        if disabled > 0 {
            detail.push(format!(
                "выключено новых: {}",
                crate::ru::count(disabled, ["мод", "мода", "модов"])
            ));
        }
        if brought > 0 {
            detail.push(format!("возвращено из dxmod\\replaced: {brought}"));
        }
        detail.extend(notes);
        op.set_detail((!detail.is_empty()).then(|| detail.join("; ")));
        let ev = op.finish();
        self.restore_crash_point(CrashAt::EventRecorded);
        drop(guard);
        ev.ok_or_else(|| {
            AppError::new("Откат выполнен, но событие в ленте не записано (см. dxmod.log).")
        })
    }

    /// Time of the newest event with snapshot `id`.
    fn timeline_snapshot_time(&self, id: &str) -> Option<i64> {
        self.with_session(|s| {
            let mut inner = self.tl();
            let loaded = self.tl_load(&mut inner, &s.instance)?;
            Ok(loaded
                .events
                .iter()
                .filter(|e| e.snapshot.as_deref() == Some(id))
                .map(|e| e.ms)
                .max())
        })
        .ok()
        .flatten()
    }

    /// Makes the n-th profile file replacement of the next restore fail (tests).
    #[cfg(test)]
    pub(crate) fn timeline_fail_restore_at(&self, n: Option<usize>) {
        self.tl().fail_restore_at = n;
    }

    /// A hook told every restore step (tests).
    #[cfg(test)]
    pub(crate) fn timeline_restore_hook(&self, hook: Option<Arc<dyn Fn(CrashAt) + Send + Sync>>) {
        self.tl().restore_hook = hook;
    }

    /// Makes a journal write of the next restore fail (tests).
    #[cfg(test)]
    pub(crate) fn timeline_fail_journal(&self, fault: Option<JournalFault>) {
        self.tl().journal_fault = fault;
    }

    /// Makes the next restore stop at `at` as if the power went out (tests).
    #[cfg(test)]
    pub(crate) fn timeline_crash_restore_at(&self, at: Option<CrashAt>) {
        self.tl().crash_at = at;
    }
}

/// «Откат к снимку от 14.11 21:40».
pub fn restore_title(snapshot_ms: Option<i64>) -> String {
    match snapshot_ms {
        Some(ms) => format!("Откат к снимку от {}", super::short_time(ms)),
        None => "Откат к снимку".to_string(),
    }
}

/// The game runs (also when started outside DXMod): the Russian reason.
fn game_running(procs: &crate::procs::Procs) -> Option<String> {
    GAME_PROCESSES.iter().find_map(|name| {
        (!procs.pids_by_name(name).is_empty())
            .then(|| format!("Игра запущена ({name}). Закройте её перед откатом."))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_files_are_all_or_nothing() {
        let d = std::env::temp_dir().join(format!("dxmod-tl-apply-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("modlist.txt"), "old modlist").unwrap();
        fs::write(d.join("plugins.txt"), "old plugins").unwrap();
        fs::write(d.join("lockedorder.txt"), "old locks").unwrap();
        let files = vec![
            ("modlist.txt".to_string(), Some(b"new modlist".to_vec())),
            ("loadorder.txt".to_string(), Some(b"new loadorder".to_vec())),
            ("lockedorder.txt".to_string(), None),
            ("PLUGINS.txt".to_string(), Some(b"new plugins".to_vec())),
        ];
        let snapshot = |d: &Path| {
            let mut v: Vec<(String, Vec<u8>)> = fs::read_dir(d)
                .unwrap()
                .flatten()
                .map(|e| {
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        fs::read(e.path()).unwrap(),
                    )
                })
                .collect();
            v.sort();
            v
        };
        let before = snapshot(&d);
        for n in 0..4 {
            let err = apply_files(&d, &files, Some(n), &|_| {}).unwrap_err();
            assert!(err.to_string().contains("тестовый сбой"), "{err}");
            assert_eq!(
                snapshot(&d),
                before,
                "failure at step {n}: everything as before, no temp files left"
            );
        }
        apply_files(&d, &files, None, &|_| {}).unwrap();
        let after = snapshot(&d);
        assert_eq!(
            after,
            vec![
                ("loadorder.txt".to_string(), b"new loadorder".to_vec()),
                ("modlist.txt".to_string(), b"new modlist".to_vec()),
                ("plugins.txt".to_string(), b"new plugins".to_vec()),
            ],
            "the existing spelling of plugins.txt is kept, lockedorder.txt removed"
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn kept_folders_are_matched_by_their_exact_name() {
        let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d_%H-%M-%S").unwrap();
        assert_eq!(
            kept_stamp("X-2026-11-14_10-00-00", "X"),
            Some((t("2026-11-14_10-00-00"), 1))
        );
        assert_eq!(
            kept_stamp("x-2026-11-14_10-00-00_3", "X"),
            Some((t("2026-11-14_10-00-00"), 3))
        );
        assert_eq!(
            kept_stamp("X 2026-11-14_10-00-00", "X"),
            Some((t("2026-11-14_10-00-00"), 1)),
            "tools"
        );
        assert_eq!(
            kept_stamp("X 2-2026-11-14_10-00-00", "X"),
            None,
            "another mod «X 2»"
        );
        assert_eq!(
            kept_stamp("X 2-2026-11-14_10-00-00", "X 2").map(|k| k.1),
            Some(1)
        );
        assert_eq!(
            kept_stamp("SkyUI 5.2 SE-2026-11-14_10-00-00", "SkyUI"),
            None
        );
        assert_eq!(kept_stamp("X-2026-11-14_10-00-00_1", "X"), None);
        assert_eq!(kept_stamp("X 2026-11-14_10-00-00_2", "X"), None);
        assert_eq!(kept_stamp("X-2026-11-14_10-00-00 failed", "X"), None);
        assert_eq!(kept_stamp("Xy-2026-11-14_10-00-00", "X"), None);
        assert_eq!(
            kept_stamp("Мод-2026-11-14_10-00-00", "мод").map(|k| k.1),
            Some(1)
        );
        // `free_dir` after a space (the tools, «Русификатор»): ` (n)`, n ≥ 2.
        assert_eq!(
            kept_stamp("X 2026-11-14_10-00-00 (2)", "X"),
            Some((t("2026-11-14_10-00-00"), 2))
        );
        assert_eq!(
            kept_stamp("x 2026-11-14_10-00-00 (12)", "X"),
            Some((t("2026-11-14_10-00-00"), 12))
        );
        // «Русификатор» folders put aside by earlier builds: a space inside the stamp.
        assert_eq!(
            kept_stamp("Sword Mod - RU 2026-11-14 10-00-00", "Sword Mod - RU"),
            Some((t("2026-11-14_10-00-00"), 1))
        );
        assert_eq!(
            kept_stamp("X 2026-11-14 10-00-00 (3)", "X"),
            Some((t("2026-11-14_10-00-00"), 3))
        );
        for (folder, why) in [
            ("X 2026-11-14_10-00-00 (1)", "n ≥ 2"),
            ("X 2026-11-14_10-00-00 (+2)", "digits only"),
            ("X 2026-11-14_10-00-00 ()", "a number"),
            ("X 2026-11-14_10-00-00 (2", "closed"),
            ("X 2026-11-14_10-00-00(2)", "a space before it"),
            ("X 2026-11-14_10-00-00 (2) x", "nothing after it"),
            ("X-2026-11-14_10-00-00 (2)", "not after a `-`"),
            ("X-2026-11-14 10-00-00", "the spaced stamp only after a space"),
            ("X 2026-11-14 10-00-00_2", "no `_n` after a space"),
            ("X-2026-11-14_10-00-00_+2", "digits only"),
            ("X 2026-1-14_10-00-00 (2)", "every digit"),
            ("X 2026-11-14_10-00-0x", "every digit"),
            ("X 2026-11-14_10-00-00x", "nothing after it"),
            ("X 2026-13-14_10-00-00", "a real date"),
            ("X regen-failed 2026-11-14_10-00-00", "regen"),
            ("X undo 2026-11-14_10-00-00", "regen undo"),
            ("X regen-interrupted 2026-11-14_10-00-00", "regen"),
            ("X regen-interrupted 2026-11-14_10-00-00 (2)", "regen"),
            ("X failed 2026-11-14_10-00-00", "a failed tool run"),
            ("X output 2026-11-14_10-00-00 staging", "a tool's staging"),
            ("X 2 2026-11-14_10-00-00", "another mod «X 2»"),
            ("X 2-2026-11-14 10-00-00", "another mod «X 2»"),
        ] {
            assert_eq!(kept_stamp(folder, "X"), None, "{folder}: {why}");
        }
        assert_eq!(
            kept_stamp("X 2 2026-11-14 10-00-00 (2)", "X 2").map(|k| k.1),
            Some(2)
        );

        // «X» and «X 2» kept side by side; times sorted as times (not text).
        let d = std::env::temp_dir().join(format!("dxmod-tl-pick-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let mk = |name: &str, version: Option<&str>| {
            let p = d.join(name);
            fs::create_dir_all(&p).unwrap();
            if let Some(v) = version {
                fs::write(p.join("meta.ini"), format!("[General]\r\nversion={v}\r\n")).unwrap();
            }
            p
        };
        mk("X 2-2026-11-15_09-00-00", Some("9.0"));
        let x_old = mk("X-2026-11-14_10-00-00", Some("1.0"));
        let x_new = mk("X-2026-11-14_10-00-00_10", Some("1.1"));
        mk("X-2026-11-14_10-00-00_2", Some("1.0"));
        let dirs = [d.clone()];
        let fp = |v: &str| ModFp {
            name: "X".into(),
            version: Some(v.into()),
            nexus: None,
            file: None,
            mtime: 1,
            size: 0,
        };
        assert_eq!(
            pick_replaced(&dirs, "X", Some(&fp("1.1"))),
            Pick::Found(x_new.clone())
        );
        assert_eq!(
            pick_replaced(&dirs, "X", Some(&fp("9.0"))),
            Pick::None,
            "«X 2» is never taken for «X»"
        );
        let newest_10 = pick_replaced(&dirs, "X", Some(&fp("1.0")));
        assert_eq!(
            newest_10,
            Pick::Found(d.join("X-2026-11-14_10-00-00_2")),
            "_2 is newer than the plain one"
        );
        assert_ne!(newest_10, Pick::Found(x_old));
        // A snapshot without versions: several whole folders → nothing guessed; one → taken.
        assert_eq!(pick_replaced(&dirs, "X", None), Pick::Ambiguous(3));
        assert_eq!(
            pick_replaced(&dirs, "X 2", None),
            Pick::Found(d.join("X 2-2026-11-15_09-00-00"))
        );
        // Files a tool put aside (the newest, «Русификатор»'s MCM copies: no `meta.ini`, nothing
        // at the top level) are a candidate by name but never the mod's folder.
        let part = d.join("X 2026-11-16_10-00-00 (2)").join(r"Interface\Translations");
        fs::create_dir_all(&part).unwrap();
        fs::write(part.join("x_russian.txt"), "перевод").unwrap();
        assert_eq!(candidates(&dirs, "X").len(), 4);
        assert_eq!(pick_replaced(&dirs, "X", None), Pick::Ambiguous(3));
        assert_eq!(pick_replaced(&dirs, "X", Some(&fp("1.1"))), Pick::Found(x_new.clone()));
        let bare = ModFp { version: None, ..fp("1.1") };
        assert_eq!(pick_replaced(&dirs, "X", Some(&bare)), Pick::None);
        let _ = fs::remove_dir_all(&d);
    }

    /// A state with `modlist` and the mod folders `folders`.
    fn st(modlist: &str, folders: &[&str]) -> State {
        let mut mods: Vec<ModFp> = folders
            .iter()
            .map(|n| ModFp {
                name: n.to_string(),
                version: None,
                nexus: None,
                file: None,
                mtime: 1,
                size: 1,
            })
            .collect();
        mods.sort_by(|a, b| fold_case(&a.name).cmp(&fold_case(&b.name)));
        State {
            profile: "Default".into(),
            files: vec![("modlist.txt".into(), modlist.as_bytes().to_vec())],
            mods: Some(mods),
            partial: false,
        }
    }

    fn text(m: &RestoredModlist) -> String {
        String::from_utf8(m.bytes.clone().unwrap()).unwrap()
    }

    #[test]
    fn newer_lines_keep_their_place_and_lines_without_a_folder_go() {
        const H: &str = "# This file was automatically generated by Mod Organizer.\r\n";
        let all = ["A", "B", "C", "D", "N1", "N2", "Top", "Last_separator"];
        let target = st(
            &format!("{H}+A\r\n+B\r\n-C\r\n*DLC: Dawnguard\r\n+D\r\n"),
            &["A", "B", "C", "D"],
        );
        // Nothing new (another order, a mod gone): the snapshot's bytes.
        let same = restored_modlist(&target, &st(&format!("{H}+B\r\n+a\r\n"), &all));
        assert_eq!(same.bytes.as_deref(), target.file("modlist.txt"));
        assert!(same.kept.is_empty() && same.dropped.is_empty());

        // New lines in a row go before the next line the result has (a stale line and an
        // unmanaged one are skipped over); the last ones after the line above them; enabled
        // ones disabled; a line without a folder and a new unmanaged line dropped.
        let cur = st(
            &format!(
                "{H}+A\r\n+N1\r\n-N2\r\n-Gone\r\n*Unmanaged: X\r\n+B\r\n-C\r\n+D\r\n-n1\r\n+Last_separator\r\n"
            ),
            &all,
        );
        let m = restored_modlist(&target, &cur);
        assert_eq!(
            text(&m),
            format!(
                "{H}+A\r\n-N1\r\n-N2\r\n+B\r\n-C\r\n*DLC: Dawnguard\r\n+D\r\n-Last_separator\r\n"
            )
        );
        assert_eq!(
            m.kept,
            [
                ("N1".to_string(), true),
                ("N2".to_string(), false),
                ("Last_separator".to_string(), true)
            ]
        );
        assert_eq!(m.dropped, ["Gone"]);
        assert_eq!(
            modlist_warnings(&m),
            [
                "Моды, поставленные после снимка, остаются в списке выключенными на своих местах: \
                 «N1», «N2».",
                "Раздел, созданный после снимка, остаётся на своём месте: «Last».",
                "В modlist.txt есть строка без папки мода — откат её уберёт, как убирает MO2: «Gone»."
            ]
        );

        // No line of the snapshot in the current file: on top, under the header.
        let m = restored_modlist(&target, &st(&format!("{H}+Top\r\n"), &all));
        assert_eq!(
            text(&m),
            format!("{H}-Top\r\n+A\r\n+B\r\n-C\r\n*DLC: Dawnguard\r\n+D\r\n")
        );
        // A snapshot without lines: after its header.
        let m = restored_modlist(&st(H, &[]), &st(&format!("{H}-Top\r\n"), &all));
        assert_eq!(text(&m), format!("{H}-Top\r\n"));
        // The file's own line ends; a last line without one.
        let m = restored_modlist(&st("+A\n+B", &["A", "B"]), &st("+A\n+B\n+N1\n", &all));
        assert_eq!(text(&m), "+A\n+B\n-N1\n");
        // The only new line, its folder gone: the snapshot's bytes, the line dropped.
        let m = restored_modlist(&target, &st(&format!("{H}+A\r\n-Gone\r\n+B\r\n"), &all));
        assert_eq!(m.bytes.as_deref(), target.file("modlist.txt"));
        assert_eq!(m.dropped, ["Gone"]);
        // No modlist.txt in the snapshot: nothing written.
        let mut none = target.clone();
        none.files.clear();
        assert_eq!(restored_modlist(&none, &cur), RestoredModlist::default());
        // Ten names, then a count.
        let many: Vec<String> = (1..=12).map(|i| format!("M{i}")).collect();
        assert_eq!(
            quoted_list(&many),
            "«M1», «M2», «M3», «M4», «M5», «M6», «M7», «M8», «M9», «M10» и ещё 2"
        );
    }

    #[test]
    fn the_plan_compares_with_what_the_restore_writes() {
        const H: &str = "# This file was automatically generated by Mod Organizer.\r\n";
        let target = Arc::new(st(&format!("{H}+A\r\n+B\r\n"), &["A", "B"]));
        let dl = Path::new("Z:\\no downloads");
        // A new disabled mod and a new enabled one: kept, the enabled one disabled; neither
        // «removed».
        let cur = st(
            &format!("{H}-New Off\r\n+A\r\n+New On\r\n+B\r\n"),
            &["A", "B", "New Off", "New On"],
        );
        let p = plan("id", target.clone(), cur, &[], dl);
        assert!(p.plan.diff.mods_removed.is_empty(), "{:?}", p.plan.diff);
        assert_eq!(p.plan.diff.mods_disabled, ["New On"]);
        assert_eq!(p.plan.mods_to_disable, ["New On"]);
        assert!(!p.plan.diff.identical);
        assert_eq!(
            p.modlist.bytes.as_deref(),
            Some(format!("{H}-New Off\r\n+A\r\n-New On\r\n+B\r\n").as_bytes())
        );
        assert_eq!(
            restore_files(&p),
            [(
                "modlist.txt".to_string(),
                Some(format!("{H}-New Off\r\n+A\r\n-New On\r\n+B\r\n").into_bytes())
            )]
        );
        // What that restore writes is already there: identical.
        let cur = st(
            &format!("{H}-New Off\r\n+A\r\n-New On\r\n+B\r\n"),
            &["A", "B", "New Off", "New On"],
        );
        let p = plan("id", target.clone(), cur, &[], dl);
        assert!(p.plan.diff.identical, "{:?}", p.plan.diff);
        assert!(p.plan.mods_to_disable.is_empty());
        assert!(
            p.plan
                .warnings
                .iter()
                .any(|w| w.starts_with("Сборка уже в этом состоянии")),
            "{:?}",
            p.plan.warnings
        );
        // A stale line (folder gone): same meaning, other bytes — not identical, said so.
        let cur = st(&format!("{H}+A\r\n-Gone\r\n+B\r\n"), &["A", "B"]);
        let p = plan("id", target.clone(), cur, &[], dl);
        assert!(!p.plan.diff.identical, "{:?}", p.plan.diff);
        assert!(p.plan.mods_to_disable.is_empty());
        assert!(
            p.plan
                .warnings
                .iter()
                .any(|w| w.contains("без папки мода") && w.contains("«Gone»")),
            "{:?}",
            p.plan.warnings
        );
        assert!(
            !p.plan
                .warnings
                .iter()
                .any(|w| w.starts_with("Сборка уже в этом состоянии")),
            "{:?}",
            p.plan.warnings
        );

        // The live case: the snapshot itself has a line without a folder, the current file no
        // longer has it. The restore writes it back (the snapshot's bytes) and the plan says so.
        let stale_target = Arc::new(st(&format!("{H}+A\r\n+Gone\r\n+B\r\n"), &["A", "B"]));
        let cur = st(&format!("{H}+A\r\n+B\r\n"), &["A", "B"]);
        let p = plan("id", stale_target.clone(), cur, &[], dl);
        assert!(!p.plan.diff.identical, "{:?}", p.plan.diff);
        assert!(diff::is_empty(&p.plan.diff), "{:?}", p.plan.diff);
        assert!(p.actions.is_empty() && p.plan.mods_to_disable.is_empty());
        assert_eq!(
            p.plan.warnings,
            [
                "В снимке есть строка без папки мода — откат вернёт её в modlist.txt как в \
                 снимке; MO2 и DXMod её не покажут: «Gone»."
            ]
        );
        assert_eq!(
            restore_files(&p),
            [(
                "modlist.txt".to_string(),
                Some(format!("{H}+A\r\n+Gone\r\n+B\r\n").into_bytes())
            )],
            "byte for byte"
        );
        // Several such lines (case-insensitive, once each); unmanaged lines are not counted.
        let many = Arc::new(st(
            &format!("{H}+A\r\n+Gone\r\n-Gone 2\r\n+gone\r\n*DLC: Dawnguard\r\n+B\r\n"),
            &["A", "B"],
        ));
        let p = plan("id", many, st(&format!("{H}+A\r\n+B\r\n"), &["A", "B"]), &[], dl);
        assert_eq!(
            p.plan.warnings,
            [
                "В снимке есть 2 строки без папок модов — откат вернёт их в modlist.txt как в \
                 снимке; MO2 и DXMod их не покажут: «Gone», «Gone 2»."
            ]
        );
        // The current file has the same stale line: nothing changes, nothing to say about it.
        let cur = st(&format!("{H}+A\r\n+Gone\r\n+B\r\n"), &["A", "B"]);
        let p = plan("id", stale_target, cur, &[], dl);
        assert!(p.plan.diff.identical, "{:?}", p.plan.diff);
        assert_eq!(
            p.plan.warnings,
            ["Сборка уже в этом состоянии: откат ничего не поменяет в списках."]
        );
        // A mod of the snapshot's folder set that cannot come back: said by «Не вернуть», not
        // as a stale line.
        let lost = Arc::new(st(
            &format!("{H}+A\r\n+Gone\r\n+B\r\n"),
            &["A", "B", "Gone"],
        ));
        let p = plan("id", lost, st(&format!("{H}+A\r\n+B\r\n"), &["A", "B"]), &[], dl);
        assert_eq!(p.actions.len(), 1);
        assert!(
            p.plan.warnings.iter().any(|w| w.starts_with("Не вернуть: 1 мод"))
                && !p.plan.warnings.iter().any(|w| w.starts_with("В снимке есть")),
            "{:?}",
            p.plan.warnings
        );
    }

    #[test]
    fn a_modlist_change_the_diff_does_not_show_is_always_explained() {
        const H: &str = "# This file was automatically generated by Mod Organizer.\r\n";
        let dl = Path::new("Z:\\no downloads");
        let target = Arc::new(st(&format!("{H}+A\r\n+B\r\n"), &["A", "B"]));
        // Only a comment differs; only line ends differ.
        for cur in ["+A\r\n+B\r\n".to_string(), format!("{H}+A\n+B\n")] {
            let p = plan("id", target.clone(), st(&cur, &["A", "B"]), &[], dl);
            assert!(!p.plan.diff.identical, "{cur:?}: {:?}", p.plan.diff);
            assert!(diff::is_empty(&p.plan.diff), "{cur:?}: {:?}", p.plan.diff);
            assert_eq!(p.plan.warnings, [MODLIST_SERVICE_ONLY], "{cur:?}");
            assert_eq!(
                restore_files(&p),
                [("modlist.txt".to_string(), Some(format!("{H}+A\r\n+B\r\n").into_bytes()))]
            );
        }
        assert_eq!(
            MODLIST_SERVICE_ONLY,
            "modlist.txt снимка отличается от текущего только служебными строками (строки без \
             папок, комментарии, концы строк) — откат запишет файл снимка байт в байт."
        );
        // A change the diff shows: no fallback.
        let p = plan(
            "id",
            target.clone(),
            st(&format!("{H}+A\r\n-B\r\n"), &["A", "B"]),
            &[],
            dl,
        );
        assert_eq!(p.plan.diff.mods_enabled, ["B"]);
        assert!(!p.plan.warnings.contains(&MODLIST_SERVICE_ONLY.to_string()));
    }

    #[test]
    fn a_snapshot_without_modlist_keeps_the_current_one() {
        const H: &str = "# This file was automatically generated by Mod Organizer.\r\n";
        let dl = Path::new("Z:\\no downloads");
        let mut target = st("", &["A", "B"]);
        target.files.clear();
        let mut cur = st(&format!("{H}+A\r\n-B\r\n"), &["A", "B"]);
        cur.files
            .push(("lockedorder.txt".into(), b"Patch.esp|5\r\n".to_vec()));
        let p = plan("id", Arc::new(target), cur, &[], dl);
        assert_eq!(p.modlist, RestoredModlist::default());
        assert_eq!(
            restore_files(&p),
            [("lockedorder.txt".to_string(), None)],
            "modlist.txt is never removed; another list file the snapshot lacks still is"
        );
        assert!(
            p.plan.warnings.contains(
                &"Файла modlist.txt в снимке нет — текущий список модов останется как есть."
                    .to_string()
            ),
            "{:?}",
            p.plan.warnings
        );
        // The diff compares with the kept file: no mod change, only lockedorder.txt.
        assert!(
            p.plan.diff.mods_enabled.is_empty()
                && p.plan.diff.mods_disabled.is_empty()
                && p.plan.diff.mods_moved == 0
                && p.plan.diff.ini_changed == ["lockedorder.txt"],
            "{:?}",
            p.plan.diff
        );
        assert!(!p.plan.warnings.contains(&MODLIST_SERVICE_ONLY.to_string()));
    }

    #[test]
    fn kept_backups_are_counted_with_the_newer_mods() {
        let m = |kept: &[&str]| RestoredModlist {
            bytes: None,
            kept: kept.iter().map(|n| (n.to_string(), false)).collect(),
            dropped: Vec::new(),
        };
        assert_eq!(
            modlist_warnings(&m(&["N1", "N1_backup", "N2_backup2"])),
            ["Мод, поставленный после снимка, остаётся в списке выключенным на своём месте: \
              «N1» и 2 резервные копии."]
        );
        assert_eq!(
            modlist_warnings(&m(&["N1", "N2", "N1_backup"])),
            ["Моды, поставленные после снимка, остаются в списке выключенными на своих местах: \
              «N1», «N2» и 1 резервная копия."]
        );
        assert_eq!(
            modlist_warnings(&m(&["N1_backup"])),
            ["Резервная копия мода, сделанная после снимка, остаётся в списке выключенной на \
              своём месте: «N1_backup»."]
        );
        assert_eq!(
            modlist_warnings(&m(&["N1_backup", "N2_backup"])),
            ["Резервные копии модов, сделанные после снимка, остаются в списке выключенными на \
              своих местах: «N1_backup», «N2_backup»."]
        );
        let mut names: Vec<String> = (1..=11).map(|i| format!("M{i}")).collect();
        names.extend((1..=5).map(|i| format!("M{i}_backup")));
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        assert!(
            modlist_warnings(&m(&refs))[0].ends_with("«M10» и ещё 1, а также 5 резервных копий."),
            "{:?}",
            modlist_warnings(&m(&refs))
        );
    }
}
