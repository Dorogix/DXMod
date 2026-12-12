//! Apply (§5.4), split (§5.5), putting an older content back (§5.7) and the recovery after a
//! power cut. Every operation holds the store lock and writes a journal whose `begin` record is
//! on disk before any file of its set is touched.
//!
//! The only destructive step is the atomic rename that replaces a name whose bytes were just
//! proven equal to the keeper's, both held open against writers. A split copy is written to a
//! new file and renamed over the name. The recovery decides by the file ids on disk, never by
//! what the journal claims happened, so it can be repeated any number of times.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::fsops::{self, ATTR_IGNORED, ATTR_READONLY, FileId, FileStat};
use crate::hash::{self, Digest};
use crate::journal::{self, Op, Record, Writer};
use crate::links::{LinkSet, LinksFile, Name, Orig};
use crate::policy::Reason;
use crate::scan::now_ms;
use crate::store::{self, Store};

/// Names per shared file DXMod makes (NTFS allows 1024; the rest is headroom).
pub const CHUNK: usize = 1000;
/// Free space kept when splitting.
pub const SPLIT_HEADROOM: u64 = 512 << 20;

/// A name as the scan saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    /// `<mod folder>\<relative path>`, on-disk spelling.
    pub path: String,
    pub size: u64,
    pub mtime: u64,
    pub id: FileId,
}

/// One group to link: the keeper and the copies that become names of it.
#[derive(Debug, Clone)]
pub struct ApplyGroup {
    pub group: String,
    pub hash: Digest,
    pub size: u64,
    pub keeper: Want,
    pub members: Vec<Want>,
}

#[derive(Debug, Clone, Copy)]
pub struct ApplyOptions {
    /// Set the read-only attribute on linked files.
    pub protect: bool,
    /// Names per shared file (≤ [`CHUNK`]; tests use small values).
    pub chunk: usize,
}

impl Default for ApplyOptions {
    fn default() -> Self {
        ApplyOptions { protect: true, chunk: CHUNK }
    }
}

/// A copy left as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skip {
    pub group: String,
    pub path: String,
    pub reason: Reason,
    pub detail: String,
}

/// What an operation did.
#[derive(Debug, Clone, Default)]
pub struct OpReport {
    /// Groups with at least one name linked / split.
    pub groups: u64,
    /// Names linked / split.
    pub files: u64,
    /// Bytes freed / used again.
    pub bytes: u64,
    pub skipped: Vec<Skip>,
    /// Cancelled; what is done stays done.
    pub interrupted: bool,
    /// Sets whose names changed.
    pub sets: Vec<String>,
    /// Problems that did not stop the run (Russian).
    pub notes: Vec<String>,
    /// [`restore_content`]: the copy that kept the new content (`None`: only `kept` has it).
    pub writer: Option<String>,
}

/// Points where the tests cut the power.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Begin,
    Held,
    LinkMade,
    Renamed,
    Recorded,
    ReadOnly,
    End,
    LinksSaved,
    SplitCopied,
    SplitTimes,
    SplitRenamed,
    SplitRestored,
    RestoreKept,
    RestoreBase,
}

/// How the caller steers an operation.
pub struct OpControl<'a> {
    pub cancel: &'a AtomicBool,
    /// `(fraction, current group)`.
    pub progress: &'a (dyn Fn(f64, &str) + Sync),
    /// Tests: `true` = the power goes out at this step (the operation stops dead).
    pub crash: Option<&'a (dyn Fn(Step) -> bool + Sync)>,
}

impl OpControl<'_> {
    fn at(&self, s: Step) -> Result<(), OpError> {
        match self.crash {
            Some(c) if c(s) => Err(OpError::Crashed),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpError {
    /// Another DXMod holds the store.
    Busy,
    /// An interrupted operation must be recovered first.
    JournalPending,
    /// Not enough free space to split.
    NoSpace { need: u64, free: u64 },
    /// `links.json` exists but cannot be read: nothing is changed.
    LinksUnreadable,
    Io(String),
    /// Tests only: the simulated power cut.
    Crashed,
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpError::Busy => write!(f, "Склад сейчас занят другой копией DXMod. Дождитесь её окончания."),
            OpError::JournalPending => write!(f, "Прошлая работа со складом прервалась и ещё не доведена до конца."),
            OpError::NoSpace { need, free } => write!(
                f,
                "Чтобы разделить, нужно {} свободного места, а есть {}.",
                gb(*need),
                gb(*free)
            ),
            OpError::LinksUnreadable => write!(
                f,
                "Файл записей склада (links.json) повреждён: DXMod ничего не меняет, пока он не прочитан."
            ),
            OpError::Io(m) => write!(f, "{m}"),
            OpError::Crashed => write!(f, "(тест) отключение света"),
        }
    }
}

impl From<io::Error> for OpError {
    fn from(e: io::Error) -> Self {
        OpError::Io(format!("Ошибка диска: {e}"))
    }
}

/// «20,2 ГБ» (GiB with a comma), «512 МБ» below 1 GiB.
pub fn gb(bytes: u64) -> String {
    let g = bytes as f64 / (1u64 << 30) as f64;
    if g >= 1.0 {
        format!("{:.1} ГБ", g).replace('.', ",")
    } else {
        format!("{} МБ", (bytes as f64 / (1u64 << 20) as f64).round() as u64)
    }
}

fn orig_of(s: &FileStat) -> Orig {
    Orig { mtime: s.mtime, ctime: s.ctime, atime: s.atime, attrs: s.attrs, id: s.id }
}

fn begin_op(st: &Store, op: Op) -> Result<(store::StoreLock, LinksFile, Writer), OpError> {
    let lock = st.lock().map_err(|_| OpError::Busy)?;
    if journal::pending(st) {
        return Err(OpError::JournalPending);
    }
    if st.unreadable(store::LINKS) {
        return Err(OpError::LinksUnreadable);
    }
    let links = LinksFile::load(st);
    let j = Writer::create(st, op)?;
    Ok((lock, links, j))
}

fn finish_op(st: &Store, links: &LinksFile, ctl: &OpControl) -> Result<(), OpError> {
    links.save(st)?;
    ctl.at(Step::LinksSaved)?;
    journal::remove(st)?;
    Ok(())
}

fn skip(rep: &mut OpReport, group: &str, path: &str, reason: Reason, extra: Option<String>) {
    let mut detail = reason.text().to_string();
    if let Some(x) = extra {
        detail.push(' ');
        detail.push_str(&x);
    }
    rep.skipped.push(Skip { group: group.into(), path: path.into(), reason, detail });
}

fn io_reason(e: &io::Error) -> Reason {
    if fsops::is_in_use(e) { Reason::InUse } else { Reason::Changed }
}

// ------------------------------------------------------------------------------------ apply

/// Links the copies of `groups`. Stops between groups when cancelled.
pub fn apply(st: &Store, mods_dir: &Path, groups: &[ApplyGroup], opts: &ApplyOptions, ctl: &OpControl) -> Result<OpReport, OpError> {
    let (_lock, mut links, mut j) = begin_op(st, Op::Apply)?;
    let mut rep = OpReport::default();
    let chunk = opts.chunk.clamp(2, CHUNK);
    for (i, g) in groups.iter().enumerate() {
        if ctl.cancel.load(Ordering::Relaxed) {
            rep.interrupted = true;
            break;
        }
        (ctl.progress)(i as f64 / groups.len().max(1) as f64, &g.group);
        apply_group(mods_dir, g, opts.protect, chunk, &mut links, &mut j, &mut rep, ctl)?;
    }
    (ctl.progress)(1.0, "");
    finish_op(st, &links, ctl)?;
    Ok(rep)
}

#[allow(clippy::too_many_arguments)]
fn apply_group(
    mods_dir: &Path,
    g: &ApplyGroup,
    protect: bool,
    chunk: usize,
    links: &mut LinksFile,
    j: &mut Writer,
    rep: &mut OpReport,
    ctl: &OpControl,
) -> Result<(), OpError> {
    let abs = |p: &str| mods_dir.join(p);
    let skip_all = |rep: &mut OpReport, reason: Reason, extra: Option<String>| {
        for m in &g.members {
            skip(rep, &g.group, &m.path, reason, extra.clone());
        }
    };
    let ks = match fsops::stat(&abs(&g.keeper.path)) {
        Ok(s) => s,
        Err(e) => {
            skip_all(rep, io_reason(&e), Some(format!("Файл-хранитель {}: {e}", g.keeper.path)));
            return Ok(());
        }
    };
    if ks.size != g.size || ks.mtime != g.keeper.mtime || ks.id != g.keeper.id {
        skip_all(rep, Reason::Changed, Some(format!("Изменился файл-хранитель {}.", g.keeper.path)));
        return Ok(());
    }
    // The set this keeper already belongs to (its attributes before DXMod's read-only flag).
    let existing = links.sets.iter().find(|s| s.id == ks.id && s.group == g.group).cloned();
    let keeper_attrs = existing
        .as_ref()
        .and_then(|s| s.names.iter().find(|n| n.orig.id == ks.id || n.keeper).map(|n| n.orig.attrs))
        .unwrap_or(ks.attrs);
    let ksd = match fsops::security_descriptor(&abs(&g.keeper.path)) {
        Ok(d) => d,
        Err(e) => {
            skip_all(rep, Reason::Security, Some(format!("Права файла-хранителя не прочитаны: {e}")));
            return Ok(());
        }
    };
    let mut todo: Vec<(&Want, FileStat)> = Vec::new();
    for m in &g.members {
        let s = match fsops::stat(&abs(&m.path)) {
            Ok(s) => s,
            Err(e) => {
                skip(rep, &g.group, &m.path, io_reason(&e), Some(e.to_string()));
                continue;
            }
        };
        if s.id == ks.id {
            continue; // already a name of the keeper
        }
        if s.size != m.size || s.mtime != m.mtime || s.id != m.id {
            skip(rep, &g.group, &m.path, Reason::Changed, None);
        } else if s.id.vol != ks.id.vol {
            skip(rep, &g.group, &m.path, Reason::OtherVolume, None);
        } else if s.attrs & !ATTR_IGNORED != keeper_attrs & !ATTR_IGNORED {
            skip(rep, &g.group, &m.path, Reason::Attributes, None);
        } else if fsops::security_descriptor(&abs(&m.path)).ok().as_deref() != Some(ksd.as_slice()) {
            skip(rep, &g.group, &m.path, Reason::Security, None);
        } else {
            todo.push((m, s));
        }
    }
    if todo.is_empty() {
        return Ok(());
    }
    let mut linked_any = false;
    // First set: the keeper's (existing or new), then new sets of `chunk` names each.
    let mut rest = todo.into_iter();
    let first_room = chunk.saturating_sub(existing.as_ref().map_or(1, |s| s.names.len()));
    let first: Vec<(&Want, FileStat)> = rest.by_ref().take(first_room).collect();
    if !first.is_empty() {
        let key = existing.as_ref().map(|s| s.set.clone()).unwrap_or_else(|| format!("{}#{}", g.group, links.next_chunk(&g.group)));
        linked_any |= link_set(mods_dir, g, &key, (&g.keeper.path, ks), existing, first, protect, links, j, rep, ctl)?;
    }
    let left: Vec<(&Want, FileStat)> = rest.collect();
    for part in left.chunks(chunk) {
        if part.len() < 2 {
            for (m, _) in part {
                skip(rep, &g.group, &m.path, Reason::LinkLimit, None);
            }
            continue;
        }
        let (k, kst) = part[0];
        let key = format!("{}#{}", g.group, links.next_chunk(&g.group));
        let kw = Want { path: k.path.clone(), size: k.size, mtime: k.mtime, id: k.id };
        let sub = ApplyGroup { group: g.group.clone(), hash: g.hash, size: g.size, keeper: kw, members: Vec::new() };
        linked_any |= link_set(mods_dir, &sub, &key, (&k.path, kst), None, part[1..].to_vec(), protect, links, j, rep, ctl)?;
    }
    if linked_any {
        rep.groups += 1;
    }
    Ok(())
}

/// Links `members` to the keeper as set `key`. Returns whether a name was linked.
#[allow(clippy::too_many_arguments)]
fn link_set(
    mods_dir: &Path,
    g: &ApplyGroup,
    key: &str,
    keeper: (&str, FileStat),
    before: Option<LinkSet>,
    members: Vec<(&Want, FileStat)>,
    protect: bool,
    links: &mut LinksFile,
    j: &mut Writer,
    rep: &mut OpReport,
    ctl: &OpControl,
) -> Result<bool, OpError> {
    let abs = |p: &str| mods_dir.join(p);
    let (kpath, ks) = keeper;
    let mut set = before.clone().unwrap_or_else(|| LinkSet {
        set: key.to_string(),
        group: g.group.clone(),
        hash: hash::hex(&g.hash),
        size: g.size,
        id: ks.id,
        mtime: ks.mtime,
        protect,
        names: vec![Name { path: kpath.to_string(), keeper: true, orig: orig_of(&ks) }],
        linked_ms: now_ms(),
        checked_ms: None,
        changed: false,
    });
    set.protect |= protect;
    for (m, s) in &members {
        set.names.push(Name { path: m.path.clone(), keeper: false, orig: orig_of(s) });
    }
    let new: Vec<String> = members.iter().map(|(m, _)| m.path.clone()).collect();
    j.put(&Record::Begin { set: set.clone(), new: new.clone(), before: before.clone(), protect: set.protect }, true)?;
    ctl.at(Step::Begin)?;
    let end_unchanged = |j: &mut Writer, links: &mut LinksFile| -> Result<bool, OpError> {
        j.put(&Record::End { key: key.to_string(), set: before.clone() }, false)?;
        links.put(key, before.clone());
        Ok(false)
    };
    let kp = abs(kpath);
    let mut kf = match fsops::open_hold(&kp) {
        Ok(f) => f,
        Err(e) => {
            for m in &new {
                skip(rep, &g.group, m, io_reason(&e), Some(format!("Файл-хранитель: {e}")));
            }
            return end_unchanged(j, links);
        }
    };
    let kst = fsops::stat_handle(&kf)?;
    if kst.id != ks.id || kst.size != g.size || kst.mtime != ks.mtime {
        for m in &new {
            skip(rep, &g.group, m, Reason::Changed, Some("Изменился файл-хранитель.".into()));
        }
        return end_unchanged(j, links);
    }
    ctl.at(Step::Held)?;
    let mut linked: Vec<String> = Vec::new();
    for (m, s) in &members {
        let mp = abs(&m.path);
        let mut mf = match fsops::open_hold(&mp) {
            Ok(f) => f,
            Err(e) => {
                skip(rep, &g.group, &m.path, io_reason(&e), Some(e.to_string()));
                continue;
            }
        };
        let ms = fsops::stat_handle(&mf)?;
        if ms.id != s.id || ms.size != s.size || ms.mtime != s.mtime {
            skip(rep, &g.group, &m.path, Reason::Changed, None);
            continue;
        }
        kf.seek(SeekFrom::Start(0))?;
        match fsops::same_bytes(&mut kf, &mut mf, g.size, &|| false) {
            Ok(Some(true)) => {}
            Ok(_) => {
                skip(rep, &g.group, &m.path, Reason::Changed, Some("Побайтное сравнение: содержимое отличается.".into()));
                continue;
            }
            Err(e) => {
                skip(rep, &g.group, &m.path, io_reason(&e), Some(e.to_string()));
                continue;
            }
        }
        let tmp = fsops::sibling(&mp, "dxmod-link");
        if let Ok(t) = fsops::stat(&tmp) {
            if t.id == kst.id {
                fsops::remove_temp(&tmp)?;
            } else {
                skip(rep, &g.group, &m.path, Reason::Changed, Some(format!("Мешает чужой файл {}.", tmp.display())));
                continue;
            }
        }
        if let Err(e) = fsops::create_hard_link(&tmp, &kp) {
            let reason = if e.raw_os_error() == Some(fsops::ERROR_TOO_MANY_LINKS) {
                Reason::LinkLimit
            } else if e.raw_os_error() == Some(fsops::ERROR_NOT_SAME_DEVICE) {
                Reason::OtherVolume
            } else {
                io_reason(&e)
            };
            skip(rep, &g.group, &m.path, reason, Some(e.to_string()));
            continue;
        }
        ctl.at(Step::LinkMade)?;
        if fsops::stat(&tmp).map(|t| t.id).ok() != Some(kst.id) {
            fsops::remove_temp(&tmp)?;
            skip(rep, &g.group, &m.path, Reason::Changed, None);
            continue;
        }
        // The member is held against writers, not against a rename: it must still be the file
        // that was compared.
        if fsops::stat(&mp).map(|x| x.id).ok() != Some(s.id) {
            fsops::remove_temp(&tmp)?;
            skip(rep, &g.group, &m.path, Reason::Changed, None);
            continue;
        }
        if let Err(e) = fsops::rename_replace(&tmp, &mp, true) {
            fsops::remove_temp(&tmp)?;
            skip(rep, &g.group, &m.path, io_reason(&e), Some(e.to_string()));
            continue;
        }
        ctl.at(Step::Renamed)?;
        drop(mf);
        j.put(&Record::Linked { set: key.to_string(), path: m.path.clone() }, false)?;
        ctl.at(Step::Recorded)?;
        linked.push(m.path.clone());
        rep.files += 1;
        rep.bytes += g.size;
    }
    drop(kf);
    let mut fin = set.clone();
    fin.names.retain(|n| n.keeper || before.as_ref().is_some_and(|b| b.names.iter().any(|x| x.path == n.path)) || linked.contains(&n.path));
    if fin.names.len() >= 2 && fin.protect && kst.attrs & ATTR_READONLY == 0 {
        if let Err(e) = fsops::set_attributes(&kp, kst.attrs | ATTR_READONLY) {
            rep.notes.push(format!("Не удалось поставить «только чтение» на {kpath}: {e}"));
        }
        ctl.at(Step::ReadOnly)?;
    }
    let fin = (fin.names.len() >= 2).then_some(fin);
    j.put(&Record::End { key: key.to_string(), set: fin.clone() }, false)?;
    ctl.at(Step::End)?;
    links.put(key, fin);
    if !linked.is_empty() {
        rep.sets.push(key.to_string());
    }
    Ok(!linked.is_empty())
}

// ------------------------------------------------------------------------------------ split

/// Names of a set to make independent again.
#[derive(Debug, Clone)]
pub struct SplitTarget {
    pub set: String,
    /// Names (`<mod>\<rel>`) to split; all names of the set = the whole set.
    pub paths: Vec<String>,
    /// The copies keep the shared file's current times (a rewrite that is kept) instead of
    /// their original ones.
    pub current_times: bool,
}

/// Bytes a split of `t` writes.
pub fn split_need(links: &LinksFile, t: &SplitTarget) -> u64 {
    let Some(s) = links.get(&t.set) else { return 0 };
    let n = s.names.iter().filter(|n| t.paths.contains(&n.path)).count();
    let copies = if n >= s.names.len() { s.names.len().saturating_sub(1) } else { n };
    s.size * copies as u64
}

/// Makes names independent files again (a copy each, with its original times and attributes),
/// after checking the free space.
pub fn split(st: &Store, mods_dir: &Path, targets: &[SplitTarget], ctl: &OpControl) -> Result<OpReport, OpError> {
    {
        let links = LinksFile::load(st);
        let need: u64 = targets.iter().map(|t| split_need(&links, t)).sum();
        let free = fsops::free_space(mods_dir)?;
        if need > 0 && need.saturating_add(SPLIT_HEADROOM) > free {
            return Err(OpError::NoSpace { need, free });
        }
    }
    let (_lock, mut links, mut j) = begin_op(st, Op::Split)?;
    let mut rep = OpReport::default();
    for (i, t) in targets.iter().enumerate() {
        if ctl.cancel.load(Ordering::Relaxed) {
            rep.interrupted = true;
            break;
        }
        (ctl.progress)(i as f64 / targets.len().max(1) as f64, &t.set);
        split_set(mods_dir, t, &mut links, &mut j, &mut rep, ctl)?;
    }
    (ctl.progress)(1.0, "");
    finish_op(st, &links, ctl)?;
    Ok(rep)
}

fn split_set(mods_dir: &Path, t: &SplitTarget, links: &mut LinksFile, j: &mut Writer, rep: &mut OpReport, ctl: &OpControl) -> Result<(), OpError> {
    let abs = |p: &str| mods_dir.join(p);
    let Some(set) = links.get(&t.set).cloned() else { return Ok(()) };
    let wanted: Vec<&Name> = set.names.iter().filter(|n| t.paths.contains(&n.path)).collect();
    if wanted.is_empty() {
        return Ok(());
    }
    // Splitting every name: one keeps the shared file (the keeper when it can).
    let to_copy: Vec<Name> = if wanted.len() >= set.names.len() {
        let stay = set.keeper().map(|k| k.path.clone()).unwrap_or_default();
        set.names.iter().filter(|n| n.path != stay).cloned().collect()
    } else {
        wanted.into_iter().cloned().collect()
    };
    j.put(
        &Record::SplitBegin { set: set.clone(), paths: to_copy.iter().map(|n| n.path.clone()).collect(), current_times: t.current_times },
        true,
    )?;
    ctl.at(Step::Begin)?;
    let mut done = 0u64;
    for n in &to_copy {
        let p = abs(&n.path);
        match split_one(&p, n, &set, t.current_times, ctl) {
            Ok(true) => {
                j.put(&Record::Split { set: set.set.clone(), path: n.path.clone() }, false)?;
                done += 1;
                rep.files += 1;
                rep.bytes += set.size;
            }
            Ok(false) => {}
            Err(SplitFail::Crash) => return Err(OpError::Crashed),
            Err(SplitFail::Io(e)) => skip(rep, &set.group, &n.path, io_reason(&e), Some(e.to_string())),
            Err(SplitFail::Foreign(t)) => {
                skip(rep, &set.group, &n.path, Reason::Changed, Some(format!("Мешает чужой файл {}: DXMod его не трогает.", t.display())))
            }
        }
    }
    let fin = settle_set(mods_dir, &set, t.current_times, rep);
    ctl.at(Step::SplitRestored)?;
    j.put(&Record::End { key: set.set.clone(), set: fin.clone() }, false)?;
    ctl.at(Step::End)?;
    links.put(&set.set, fin);
    if done > 0 {
        rep.groups += 1;
        rep.sets.push(set.set.clone());
    }
    Ok(())
}

/// Why one name was not split.
enum SplitFail {
    Crash,
    Io(io::Error),
    /// `<name>.dxmod-split` exists and is not ours to delete.
    Foreign(PathBuf),
}

/// Copies the shared data of name `p` into a new file and renames it over `p`. `Ok(false)`: the
/// name is not linked to the set any more (nothing to do).
fn split_one(p: &Path, n: &Name, set: &LinkSet, current_times: bool, ctl: &OpControl) -> Result<bool, SplitFail> {
    let mut src = match fsops::open_hold(p) {
        Ok(f) => f,
        Err(e) if fsops::is_not_found(&e) => return Ok(false),
        Err(e) => return Err(SplitFail::Io(e)),
    };
    let s = fsops::stat_handle(&src).map_err(SplitFail::Io)?;
    if s.id != set.id {
        return Ok(false);
    }
    let tmp = fsops::sibling(p, "dxmod-split");
    if tmp.exists() {
        // A leftover of ours is removed by the recovery; anything else is not DXMod's to delete.
        return Err(SplitFail::Foreign(tmp));
    }
    let crash = |s: Step| if ctl.at(s).is_err() { Err(SplitFail::Crash) } else { Ok(()) };
    let r = (|| -> Result<(), SplitFail> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(SplitFail::Io)?;
        copy_stream(&mut src, &mut out, s.size).map_err(SplitFail::Io)?;
        out.sync_all().map_err(SplitFail::Io)?;
        drop(out);
        crash(Step::SplitCopied)?;
        let (c, a, m) = if current_times { (n.orig.ctime, s.atime, s.mtime) } else { (n.orig.ctime, n.orig.atime, n.orig.mtime) };
        fsops::set_times(&tmp, Some(c), Some(a), Some(m)).map_err(SplitFail::Io)?;
        fsops::set_attributes(&tmp, n.orig.attrs).map_err(SplitFail::Io)?;
        crash(Step::SplitTimes)?;
        // The name must still be this set's (it is held against writers, not against a rename).
        if fsops::stat(p).map(|x| x.id).ok() != Some(set.id) {
            return Err(SplitFail::Io(io::Error::other("связь уже снята: у копии свой файл")));
        }
        fsops::rename_replace(&tmp, p, true).map_err(SplitFail::Io)?;
        Ok(())
    })();
    match r {
        Ok(()) => {}
        Err(SplitFail::Crash) => return Err(SplitFail::Crash),
        Err(e) => {
            let _ = fsops::remove_temp(&tmp);
            return Err(e);
        }
    }
    crash(Step::SplitRenamed)?;
    Ok(true)
}

fn copy_stream(src: &mut File, out: &mut File, size: u64) -> io::Result<()> {
    src.seek(SeekFrom::Start(0))?;
    let mut buf = vec![0u8; 1 << 20];
    let mut left = size;
    while left > 0 {
        let n = src.read(&mut buf)?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "файл стал короче во время копирования"));
        }
        out.write_all(&buf[..n])?;
        left = left.saturating_sub(n as u64);
    }
    Ok(())
}

/// The set after names left it: the names still linked; when one is left alone it gets its own
/// attributes back (and its own times, unless a kept rewrite set them).
fn settle_set(mods_dir: &Path, set: &LinkSet, current_times: bool, rep: &mut OpReport) -> Option<LinkSet> {
    let mut fin = set.clone();
    fin.names.retain(|n| fsops::stat(&mods_dir.join(&n.path)).map(|s| s.id == set.id).unwrap_or(false));
    if fin.names.len() >= 2 {
        if !fin.names.iter().any(|n| n.keeper)
            && let Some(first) = fin.names.first_mut()
        {
            first.keeper = true;
        }
        return Some(fin);
    }
    if let Some(last) = fin.names.first() {
        // The original keeper (its file before linking IS the shared file) has its own times
        // already; any other name (also one promoted to keeper after the original left) gets its
        // own times back.
        restore_alone(mods_dir, last, !current_times && !set.changed && last.orig.id != set.id, rep);
    }
    None
}

/// A name that no longer shares its file gets its original attributes (and times) back.
pub fn restore_alone(mods_dir: &Path, n: &Name, times: bool, rep: &mut OpReport) {
    let p = mods_dir.join(&n.path);
    if times && let Err(e) = fsops::set_times(&p, Some(n.orig.ctime), Some(n.orig.atime), Some(n.orig.mtime)) {
        rep.notes.push(format!("Не удалось вернуть даты {}: {e}", n.path));
    }
    if let Err(e) = fsops::set_attributes(&p, n.orig.attrs) {
        rep.notes.push(format!("Не удалось вернуть атрибуты {}: {e}", n.path));
    }
}

// --------------------------------------------------------------------- an older content back

/// BLAKE3 of an open file from its start (`None`: it is not `size` bytes).
fn digest_of(f: &mut File, size: u64) -> io::Result<Option<Digest>> {
    f.seek(SeekFrom::Start(0))?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        total += n as u64;
    }
    Ok((total == size).then(|| *h.finalize().as_bytes()))
}

/// Copies the shared file (held against writers through name `from`) to `kept`: a temporary
/// file flushed to disk, its size and BLAKE3 checked against the shared file, then renamed into
/// place.
fn write_kept(from: &Path, id: FileId, kept: &Path) -> Result<Digest, OpError> {
    let bad = |m: &str| OpError::Io(format!("Копия нового файла не сделана ({m}): ничего не изменено."));
    if let Some(parent) = kept.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut src = fsops::open_hold(from)?;
    let s = fsops::stat_handle(&src)?;
    if s.id != id {
        return Err(bad("связь уже снята"));
    }
    let tmp = fsops::sibling(kept, "dxmod-tmp");
    fsops::remove_temp(&tmp)?;
    let r = (|| -> Result<Digest, OpError> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        copy_stream(&mut src, &mut out, s.size)?;
        out.sync_all()?;
        drop(out);
        let theirs = digest_of(&mut src, s.size)?.ok_or_else(|| bad("файл изменился"))?;
        let mut t = File::open(&tmp)?;
        let ours = digest_of(&mut t, s.size)?.ok_or_else(|| bad("размер копии другой"))?;
        drop(t);
        if ours != theirs {
            return Err(bad("копия не совпала по хэшу"));
        }
        fsops::rename_replace(&tmp, kept, false)?;
        Ok(ours)
    })();
    if r.is_err() {
        let _ = fsops::remove_temp(&tmp);
    }
    r
}

/// Puts an older content (`source`: a file with that content, BLAKE3 = the set's hash) back for
/// the names of a rewritten set, except `writer` (the copy it was written through), which keeps
/// the new content. Before anything changes the new content is copied to `kept` (flushed and
/// checked), so it is never lost. Only names that still share the set's file are touched: one
/// replaced since the last check (a mod update) has its own file and is left alone; a writer that
/// is not such a name any more does not count. The old names become one new set.
#[allow(clippy::too_many_arguments)]
pub fn restore_content(
    st: &Store,
    mods_dir: &Path,
    set_key: &str,
    source: &Path,
    writer: Option<&str>,
    kept: &Path,
    protect: bool,
    ctl: &OpControl,
) -> Result<OpReport, OpError> {
    let (_lock, mut links, mut j) = begin_op(st, Op::Split)?;
    let mut rep = OpReport::default();
    let Some(set) = links.get(set_key).cloned() else {
        finish_op(st, &links, ctl)?;
        return Ok(rep);
    };
    let abs = |p: &str| mods_dir.join(p);
    let gone = "Связь уже снята: у копии свой файл, она не тронута.";
    let shares = |p: &str| fsops::stat(&abs(p)).map(|s| s.id == set.id).unwrap_or(false);
    let mut linked: Vec<Name> = Vec::new();
    for n in &set.names {
        if shares(&n.path) {
            linked.push(n.clone());
        } else {
            skip(&mut rep, &set.group, &n.path, Reason::Changed, Some(gone.into()));
        }
    }
    let writer = writer.filter(|w| linked.iter().any(|n| n.path == *w)).map(str::to_owned);
    let old_names: Vec<Name> = linked.iter().filter(|n| Some(&n.path) != writer.as_ref()).cloned().collect();
    let Some(base) = old_names.iter().find(|n| n.keeper).or(old_names.first()).cloned() else {
        finish_op(st, &links, ctl)?;
        return Ok(rep);
    };
    // 1. the new content is kept, flushed and checked, before anything changes
    write_kept(&abs(&base.path), set.id, kept)?;
    ctl.at(Step::RestoreKept)?;
    rep.writer = writer.clone();
    // 2. the base name gets the old content as a new file (a split with the old bytes)
    j.put(
        &Record::SplitBegin { set: set.clone(), paths: old_names.iter().map(|n| n.path.clone()).collect(), current_times: false },
        true,
    )?;
    ctl.at(Step::Begin)?;
    let bp = abs(&base.path);
    let tmp = fsops::sibling(&bp, "dxmod-split");
    let unchanged = |j: &mut Writer, links: &LinksFile, m: String| -> Result<OpReport, OpError> {
        j.put(&Record::End { key: set.set.clone(), set: Some(set.clone()) }, false)?;
        finish_op(st, links, ctl)?;
        Err(OpError::Io(m))
    };
    if tmp.exists() {
        return unchanged(&mut j, &links, format!("Мешает чужой файл {}: ничего не изменено.", tmp.display()));
    }
    {
        let mut src = fsops::open_hold(source)?;
        let size = fsops::stat_handle(&src)?.size;
        let mut out = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        copy_stream(&mut src, &mut out, size)?;
        out.sync_all()?;
    }
    let full = hash::full(&tmp, set.size, &|| false)?;
    if full.map(|d| hash::hex(&d)) != Some(set.hash.clone()) {
        fsops::remove_temp(&tmp)?;
        return unchanged(&mut j, &links, "Файл из архива не совпал с прежним содержимым по хэшу: ничего не изменено.".into());
    }
    fsops::set_times(&tmp, Some(base.orig.ctime), Some(base.orig.atime), Some(base.orig.mtime))?;
    fsops::set_attributes(&tmp, base.orig.attrs)?;
    {
        // Held against writers, and still a name of the set right before the rename.
        let held = match fsops::open_hold(&bp) {
            Ok(h) => h,
            Err(e) => {
                fsops::remove_temp(&tmp)?;
                let why = io_reason(&e).text();
                return unchanged(&mut j, &links, format!("{} ({}: {e}) Ничего не изменено.", why, base.path));
            }
        };
        let ok = fsops::stat_handle(&held).is_ok_and(|s| s.id == set.id) && fsops::stat(&bp).is_ok_and(|s| s.id == set.id);
        if !ok {
            fsops::remove_temp(&tmp)?;
            return unchanged(&mut j, &links, format!("{} ({}) Ничего не изменено.", gone, base.path));
        }
        fsops::rename_replace(&tmp, &bp, true)?;
    }
    ctl.at(Step::RestoreBase)?;
    j.put(&Record::Split { set: set.set.clone(), path: base.path.clone() }, false)?;
    rep.files += 1;
    // 3. the other old names become names of the base: their bytes are the new content until
    // then (that is the point, and the new content is in `kept`), so no byte compare here.
    let mut old_set = set.clone();
    old_set.names.retain(|n| n.path != base.path);
    let bs = fsops::stat(&bp)?;
    let mut fresh = LinkSet {
        set: format!("{}#{}", set.group, links.next_chunk(&set.group)),
        group: set.group.clone(),
        hash: set.hash.clone(),
        size: set.size,
        id: bs.id,
        mtime: bs.mtime,
        protect,
        names: vec![Name { path: base.path.clone(), keeper: true, orig: base.orig }],
        linked_ms: now_ms(),
        checked_ms: None,
        changed: false,
    };
    let others: Vec<Name> = old_names.iter().filter(|n| n.path != base.path).cloned().collect();
    fresh.names.extend(others.iter().map(|n| Name { path: n.path.clone(), keeper: false, orig: n.orig }));
    j.put(&Record::End { key: set.set.clone(), set: None }, false)?;
    j.put(
        &Record::Begin { set: fresh.clone(), new: others.iter().map(|n| n.path.clone()).collect(), before: None, protect },
        true,
    )?;
    for n in &others {
        let p = abs(&n.path);
        let held = match fsops::open_hold(&p) {
            Ok(h) => h,
            Err(e) => {
                skip(&mut rep, &set.group, &n.path, io_reason(&e), Some(e.to_string()));
                continue;
            }
        };
        if fsops::stat_handle(&held).map(|s| s.id).ok() != Some(set.id) {
            skip(&mut rep, &set.group, &n.path, Reason::Changed, Some(gone.into()));
            continue;
        }
        let t2 = fsops::sibling(&p, "dxmod-link");
        if let Ok(t) = fsops::stat(&t2) {
            if t.id == bs.id {
                fsops::remove_temp(&t2)?;
            } else {
                skip(&mut rep, &set.group, &n.path, Reason::Changed, Some(format!("Мешает чужой файл {}.", t2.display())));
                continue;
            }
        }
        let r = fsops::create_hard_link(&t2, &bp).and_then(|()| {
            if fsops::stat(&p).map(|s| s.id).ok() != Some(set.id) {
                return Err(io::Error::other(gone));
            }
            fsops::rename_replace(&t2, &p, true)
        });
        drop(held);
        match r {
            Ok(()) => {
                j.put(&Record::Linked { set: fresh.set.clone(), path: n.path.clone() }, false)?;
                ctl.at(Step::Recorded)?;
                rep.files += 1;
            }
            Err(e) => {
                let _ = fsops::remove_temp(&t2);
                skip(&mut rep, &set.group, &n.path, io_reason(&e), Some(e.to_string()));
            }
        }
    }
    let fin_old = settle_set(mods_dir, &old_set, true, &mut rep);
    links.put(&set.set, fin_old);
    let fin_new = settle_set(mods_dir, &fresh, false, &mut rep);
    if fin_new.is_some() && protect && bs.attrs & ATTR_READONLY == 0 {
        fsops::set_attributes(&bp, bs.attrs | ATTR_READONLY)?;
    }
    j.put(&Record::End { key: fresh.set.clone(), set: fin_new.clone() }, false)?;
    ctl.at(Step::End)?;
    links.put(&fresh.set, fin_new);
    rep.groups = 1;
    rep.sets.push(fresh.set.clone());
    finish_op(st, &links, ctl)?;
    Ok(rep)
}

// --------------------------------------------------------------------------------- recovery

/// What a recovery did.
#[derive(Debug, Clone, Default)]
pub struct Recovered {
    pub op: Option<Op>,
    /// Sets finished or rolled back.
    pub sets: usize,
    /// Names found linked / back on their own file.
    pub linked: usize,
    pub split: usize,
    /// Temporary names removed.
    pub temps: usize,
    pub notes: Vec<String>,
}

/// Finishes or rolls back an interrupted apply or split (nothing to do without a journal).
/// Safe to repeat: every decision comes from the file ids on disk.
pub fn recover(st: &Store, mods_dir: &Path) -> Result<Option<Recovered>, OpError> {
    let _lock = st.lock().map_err(|_| OpError::Busy)?;
    let Some(recs) = journal::read(st)? else { return Ok(None) };
    if st.unreadable(store::LINKS) {
        return Err(OpError::LinksUnreadable);
    }
    let mut links = LinksFile::load(st);
    let mut out = Recovered::default();
    let abs = |p: &str| mods_dir.join(p);
    let id_of = |p: &str| fsops::stat(&abs(p)).map(|s| s.id).ok();
    for r in &recs {
        match r {
            Record::Run { op, .. } => out.op = Some(*op),
            Record::Begin { set, new, protect, .. } => {
                out.sets += 1;
                for n in new {
                    let tmp = fsops::sibling(&abs(n), "dxmod-link");
                    if let Ok(t) = fsops::stat(&tmp) {
                        if t.id == set.id {
                            fsops::remove_temp(&tmp)?;
                            out.temps += 1;
                        } else {
                            out.notes.push(format!("Не тронут посторонний файл {}.", tmp.display()));
                        }
                    }
                }
                out.linked += new.iter().filter(|p| id_of(p) == Some(set.id)).count();
                let mut rep = OpReport::default();
                let fin = settle_set(mods_dir, set, false, &mut rep);
                out.notes.extend(rep.notes);
                if let Some(f) = &fin
                    && *protect
                    && let Some(n) = f.names.first()
                    && let Ok(s) = fsops::stat(&abs(&n.path))
                    && s.attrs & ATTR_READONLY == 0
                {
                    fsops::set_attributes(&abs(&n.path), s.attrs | ATTR_READONLY)?;
                }
                links.put(&set.set, fin);
            }
            Record::SplitBegin { set, paths, current_times } => {
                out.sets += 1;
                for p in paths {
                    // Ours: named in this `begin`, with the set's size (a copy that was not renamed
                    // yet; the name still has its data). Anything else is left with a note.
                    let tmp = fsops::sibling(&abs(p), "dxmod-split");
                    match fsops::stat(&tmp) {
                        Ok(t) if t.size == set.size && t.nlink == 1 => {
                            fsops::remove_temp(&tmp)?;
                            out.temps += 1;
                        }
                        Ok(_) => out.notes.push(format!("Не тронут посторонний файл {}.", tmp.display())),
                        Err(_) => {}
                    }
                }
                out.split += paths.iter().filter(|p| id_of(p) != Some(set.id)).count();
                let mut rep = OpReport::default();
                let fin = settle_set(mods_dir, set, *current_times, &mut rep);
                out.notes.extend(rep.notes);
                links.put(&set.set, fin);
            }
            _ => {}
        }
    }
    links.save(st)?;
    journal::remove(st)?;
    Ok(Some(out))
}

/// The journal of an interrupted operation (for the status: what is pending).
pub fn pending(st: &Store) -> bool {
    journal::pending(st)
}

/// Where kept new contents go: `<store>\kept\<group>-<ms>\<file name>`.
pub fn kept_path(st: &Store, group: &str, file_name: &str) -> PathBuf {
    st.path(store::KEPT).join(format!("{group}-{}", now_ms())).join(file_name)
}
