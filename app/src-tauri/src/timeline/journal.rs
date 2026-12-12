//! The restore journal (`<instance>\dxmod\timeline\restore-journal.json`) and the recovery
//! after a power cut in the middle of a restore.
//!
//! A restore writes the journal before its first change and rewrites it (temp file, flush,
//! write-through rename) at every step; it is removed only at the very end, after the
//! `restore` event is recorded. It names:
//! - the target snapshot and the phase: `staging` (mods reinstalled from their archives are
//!   being built in the restore's staging folder), `moving` (folder moves), `files` (the profile
//!   files are being replaced), `committed` (every profile file is the target's);
//! - every profile file with the blob of its old and of its new content, both kept in the
//!   timeline store before anything changes, and the names of its temp file and its copy;
//! - every folder move (a newer folder aside into `dxmod\replaced`, a folder brought back from
//!   there, a reinstalled folder renamed in from staging, a recreated separator, a plugin put back
//!   inside its mod folder), in order, with `done` set after each.
//!
//! **Recovery** ([`recover`], when the instance is opened and a journal is there):
//! - **before `committed` it rolls back.** Up to that point the profile still describes the
//!   old state (completely, or file by file being replaced), the folder moves may be half done,
//!   and the old state is always fully known: the old file contents are in the store and each
//!   move can be undone by checking where the folder is now. Finishing instead would need every
//!   staged reinstall and every move to be redone without the user watching;
//! - **from `committed` on it finishes forward**: every move was done before the files phase
//!   and every profile file is the target's, so only the cleanup and the event are left.
//!
//! Either way every profile file of the journal ends byte-identical to its old (or new)
//! content, written from the store (with the restore's own copy or temp file as a fallback),
//! a file whose content is neither is first kept in `dxmod\replaced\restore-recovery-<time>\`,
//! folders are put where the chosen state wants them (a folder that cannot go back is left
//! where it is and named in the log), and the restore's temp files and copies are removed.
//!
//! Recovery is idempotent: a power cut during it, or a second run after a step failed (the
//! journal is then kept), finds every folder by where it is and moves only what still has to
//! move. A reinstall rolled back goes back into the restore's staging folder (its source), and
//! it is taken out of the mods folder only while the user's folder it replaced is still aside,
//! so the user's folder is never mistaken for it. The staging folder is removed only after the
//! journal ([`finish`]).
//!
//! What cannot be repaired automatically (an unreadable journal, a step that keeps failing) is
//! reported in the timeline; restoring any snapshot then sets the build to a known state and
//! keeps the old journal in `dxmod\replaced`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::store::{Store, durable_rename, durable_rename_dir, write_durable};
use crate::launch::find_file_ci;

/// File name inside the timeline folder.
pub const JOURNAL: &str = "restore-journal.json";
/// Marker in the names of the restore's temp files and copies in the profile folder.
pub const TEMP_MARK: &str = ".dxmod-restore.";

/// Where a restore is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    Staging,
    Moving,
    Files,
    Committed,
}

/// A profile file of the restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JFile {
    /// Name as the restore writes it (the existing spelling is kept on disk).
    pub name: String,
    /// Blob of the content before the restore; `None` = the file did not exist.
    pub old: Option<String>,
    /// Blob of the content the restore writes; `None` = the restore removes it.
    pub new: Option<String>,
    /// The restore's temp file (new content) and copy (old content) in the profile folder.
    pub tmp: PathBuf,
    pub copy: PathBuf,
}

/// What a folder move is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MoveKind {
    /// A newer folder of the mod moved into `dxmod\replaced`.
    Aside,
    /// A kept folder brought back from `dxmod\replaced`.
    Bring,
    /// A mod reinstalled from its archive, renamed in from the staging folder.
    Place,
    /// A missing separator folder created (`from` is empty).
    Separator,
    /// A plugin put back inside its mod folder (`setPluginOptional` undone, MO2 parity part 3
    /// stage 2): a file, from where it is now to where it was.
    Plugin,
}

/// One folder move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JMove {
    pub kind: MoveKind,
    pub from: PathBuf,
    pub to: PathBuf,
    pub done: bool,
}

/// The journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreJournal {
    pub v: u32,
    pub started_ms: i64,
    /// Target snapshot and the time of its newest event (for the title).
    pub snapshot: String,
    #[serde(default)]
    pub snapshot_ms: Option<i64>,
    pub profile: String,
    pub profile_dir: PathBuf,
    /// `<instance>\dxmod\replaced`: where anything unclear is kept.
    pub replaced_dir: PathBuf,
    /// The restore's staging folder (reinstalls are built there).
    pub staging: PathBuf,
    pub phase: Phase,
    #[serde(default)]
    pub files: Vec<JFile>,
    #[serde(default)]
    pub moves: Vec<JMove>,
}

impl RestoreJournal {
    /// Writes the journal crash-safely (temp file, flush, write-through rename).
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let data = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        write_durable(path, &data)
    }

    /// The journal at `path`, if any. A journal that cannot be read is an error (it is never
    /// silently ignored: the restore it describes may be half done).
    pub fn load(path: &Path) -> io::Result<Option<RestoreJournal>> {
        match fs::read(path) {
            Ok(d) => serde_json::from_slice(&d)
                .map(Some)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// The temp file and the copy of profile file `name` (also used by the restore itself).
pub fn temp_names(dir: &Path, name: &str) -> (PathBuf, PathBuf) {
    let pid = std::process::id();
    (
        dir.join(format!(".{name}{TEMP_MARK}{pid}.tmp")),
        dir.join(format!(".{name}{TEMP_MARK}{pid}.old")),
    )
}

/// What a recovery did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovered {
    /// Finished forward (else rolled back).
    pub forward: bool,
    /// The phase the restore was interrupted in.
    pub phase: Phase,
    /// Steps that could not be done (the journal is then kept for another try).
    pub problems: usize,
    pub snapshot: String,
    pub snapshot_ms: Option<i64>,
    pub started_ms: i64,
    pub profile: String,
    /// Russian notes for the event detail and the log.
    pub notes: Vec<String>,
}

/// `<dir>\<name>-<stamp>` that does not exist yet.
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
    let mut p = dir.join(format!("{name}-{stamp}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{name}-{stamp}_{n}"));
        n += 1;
    }
    p
}

/// Brings the instance to the old state (before `committed`) or the target state (from
/// `committed` on) and cleans up; the caller removes the journal afterwards. See the module
/// docs.
pub fn recover(store: &Store, j: &RestoreJournal) -> Recovered {
    let forward = j.phase == Phase::Committed;
    let mut notes: Vec<String> = Vec::new();
    let mut problems = 0usize;
    let fail = |problems: &mut usize, notes: &mut Vec<String>, text: String| {
        *problems += 1;
        notes.push(text);
    };
    let mut unclear: Option<PathBuf> = None;
    // Content that is neither the old nor the new one is kept before it is replaced; `false`
    // when it could not be kept (the file is then left alone).
    let mut keep_unclear = |name: &str, data: &[u8], notes: &mut Vec<String>| -> bool {
        let dir = unclear
            .get_or_insert_with(|| free_path(&j.replaced_dir, "restore-recovery"))
            .clone();
        let saved = fs::create_dir_all(&dir).and_then(|()| write_durable(&dir.join(name), data));
        match saved {
            Ok(()) => {
                notes.push(format!(
                    "{name}: прежнее содержимое сохранено в {}",
                    dir.display()
                ));
                true
            }
            Err(e) => {
                notes.push(format!(
                    "{name}: прежнее содержимое не сохранено ({e}), файл не тронут"
                ));
                false
            }
        }
    };

    // 1. Folders: undone newest first (rollback), or finished in order (forward).
    if forward {
        // Every move the restore kept is `done` (it saved the journal after each one, and a
        // move it undid is `done: false` again): only those are checked.
        for m in j.moves.iter().filter(|m| m.done) {
            if m.kind == MoveKind::Separator {
                if !m.to.exists() && fs::create_dir_all(&m.to).is_err() {
                    fail(
                        &mut problems,
                        &mut notes,
                        format!("раздел не создан: {}", m.to.display()),
                    );
                }
            } else if m.from.exists()
                && !m.to.exists()
                && let Err(e) = durable_rename_dir(&m.from, &m.to)
            {
                fail(
                    &mut problems,
                    &mut notes,
                    format!("{} не перенесён: {e}", m.from.display()),
                );
            }
        }
    } else {
        for m in j.moves.iter().rev() {
            match m.kind {
                MoveKind::Separator => {
                    // Created by the restore: removed only while still empty.
                    if m.to.is_dir() && fs::read_dir(&m.to).is_ok_and(|mut d| d.next().is_none()) {
                        let _ = fs::remove_dir(&m.to);
                    }
                }
                MoveKind::Place => {
                    // The reinstalled folder goes back where it came from (staging), so a
                    // second run sees its source again and leaves the mods folder alone. It is
                    // the reinstall only while the folder it replaced is still aside: once
                    // that Aside is undone, `to` is the user's folder again.
                    let replaced_back = j.moves.iter().any(|a| {
                        a.kind == MoveKind::Aside && same_path(&a.from, &m.to) && !a.to.exists()
                    });
                    if m.to.is_dir() && !m.from.exists() && !replaced_back {
                        let name =
                            m.to.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                        if let Some(dir) = m.from.parent() {
                            let _ = fs::create_dir_all(dir);
                        }
                        match durable_rename_dir(&m.to, &m.from) {
                            Ok(()) => notes.push(format!(
                                "заново установленный «{name}» убран из папки модов"
                            )),
                            Err(e) => {
                                fail(&mut problems, &mut notes, format!("«{name}» не убран: {e}"))
                            }
                        }
                    }
                }
                MoveKind::Aside | MoveKind::Bring | MoveKind::Plugin => {
                    // Undone only when the folder is at `to` and `from` is free (a move never
                    // done, or already undone, leaves both where they are). A brought folder
                    // is at `to` only while the folder it replaced is still aside: once that
                    // Aside is undone (or never happened), `to` is the user's folder.
                    let replaced_back = m.kind == MoveKind::Bring
                        && j.moves.iter().any(|a| {
                            a.kind == MoveKind::Aside && same_path(&a.from, &m.to) && !a.to.exists()
                        });
                    // A plugin inside a folder the restore brings back: only while that folder
                    // is in place (before, the folder there is the user's own one).
                    let folder_not_back = m.kind == MoveKind::Plugin
                        && j.moves.iter().any(|b| {
                            b.kind == MoveKind::Bring && m.to.starts_with(&b.to) && b.from.exists()
                        });
                    if !replaced_back
                        && !folder_not_back
                        && m.to.exists()
                        && !m.from.exists()
                        && let Err(e) = durable_rename_dir(&m.to, &m.from)
                    {
                        fail(
                            &mut problems,
                            &mut notes,
                            format!("{} не возвращён на место: {e}", m.to.display()),
                        );
                    }
                }
            }
        }
    }

    // 2. Profile files: byte-identical to the chosen state.
    for f in &j.files {
        let target =
            find_file_ci(&j.profile_dir, &f.name).unwrap_or_else(|| j.profile_dir.join(&f.name));
        let blob = |r: &Option<String>| -> Option<io::Result<Vec<u8>>> {
            r.as_ref().map(|r| store.get_blob(r))
        };
        let (want_ref, fallback) = if forward {
            (&f.new, &f.tmp)
        } else {
            (&f.old, &f.copy)
        };
        let want: Option<Vec<u8>> = match blob(want_ref) {
            None => None,
            Some(Ok(d)) => Some(d),
            // The store copy is damaged: the restore's own temp file / copy has the bytes.
            Some(Err(e)) => match fs::read(fallback) {
                Ok(d) => Some(d),
                Err(_) => {
                    fail(
                        &mut problems,
                        &mut notes,
                        format!(
                            "{}: содержимое не найдено ({e}), файл оставлен как есть",
                            f.name
                        ),
                    );
                    continue;
                }
            },
        };
        let known = |d: &[u8]| {
            [&f.old, &f.new]
                .into_iter()
                .filter_map(|r| r.as_ref().and_then(|r| store.get_blob(r).ok()))
                .any(|b| b == d)
        };
        let current = fs::read(&target).ok();
        match (&want, &current) {
            (Some(w), Some(c)) if w == c => {}
            (Some(w), cur) => {
                if let Some(c) = cur
                    && !known(c)
                    && !keep_unclear(&f.name, c, &mut notes)
                {
                    problems += 1;
                    continue;
                }
                if let Err(e) = write_durable(&target, w) {
                    fail(
                        &mut problems,
                        &mut notes,
                        format!("{} не записан: {e}", f.name),
                    );
                }
            }
            (None, Some(c)) => {
                if !known(c) && !keep_unclear(&f.name, c, &mut notes) {
                    problems += 1;
                    continue;
                }
                if let Err(e) = fs::remove_file(&target) {
                    fail(
                        &mut problems,
                        &mut notes,
                        format!("{} не удалён: {e}", f.name),
                    );
                }
            }
            (None, None) => {}
        }
    }

    // 3. The restore's temp files and copies (listed, and any other of an interrupted restore).
    //    Kept while anything failed: the next try may need them.
    if problems > 0 {
        return Recovered {
            forward,
            phase: j.phase,
            problems,
            snapshot: j.snapshot.clone(),
            snapshot_ms: j.snapshot_ms,
            started_ms: j.started_ms,
            profile: j.profile.clone(),
            notes,
        };
    }
    for f in &j.files {
        for p in [&f.tmp, &f.copy] {
            let _ = fs::remove_file(p);
        }
    }
    if let Ok(rd) = fs::read_dir(&j.profile_dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with('.') && n.contains(TEMP_MARK) && e.path().is_file() {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    // The staging folder is removed by [`finish`], after the journal: until the journal is gone
    // a reinstall rolled back into staging must stay there (it tells a second run that the
    // folder in the mods folder is not the reinstall).
    Recovered {
        forward,
        phase: j.phase,
        problems,
        snapshot: j.snapshot.clone(),
        snapshot_ms: j.snapshot_ms,
        started_ms: j.started_ms,
        profile: j.profile.clone(),
        notes,
    }
}

/// Ends a repaired restore: the journal first, then the staging folder (DXMod's own extraction
/// of archives; a power cut in between leaves only that folder, swept by [`sweep_staging`]).
pub fn finish(path: &Path, j: &RestoreJournal) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    if j.staging.exists() {
        let _ = fs::remove_dir_all(&j.staging);
    }
    Ok(())
}

/// Removes `restore-*` folders left in `<dxmod>\staging` by a restore whose journal is gone.
pub fn sweep_staging(staging_root: &Path) {
    if let Ok(rd) = fs::read_dir(staging_root) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with("restore-") && e.path().is_dir() {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
}

/// Two paths of the same folder (case-insensitive, as Windows compares them).
fn same_path(a: &Path, b: &Path) -> bool {
    doryx_core::text::eq_fold(&a.to_string_lossy(), &b.to_string_lossy())
}

/// Moves the restore's profile file temp into place (used by the restore: write-through).
pub fn commit_file(tmp: &Path, target: &Path) -> io::Result<()> {
    durable_rename(tmp, target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("dxmod-tl-journal-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A journal of a restore that changes two files, removes one, and moves folders.
    fn setup(d: &Path, phase: Phase) -> (Store, RestoreJournal) {
        let store = Store::new(d.join("timeline"));
        let profile = d.join("profile");
        let mods = d.join("mods");
        let replaced = d.join("replaced");
        for p in [&profile, &mods, &replaced] {
            fs::create_dir_all(p).unwrap();
        }
        let blob = |s: &str| store.put_blob(s.as_bytes()).unwrap().0;
        let file = |name: &str, old: Option<&str>, new: Option<&str>| {
            let (tmp, copy) = temp_names(&profile, name);
            JFile {
                name: name.into(),
                old: old.map(blob),
                new: new.map(blob),
                tmp,
                copy,
            }
        };
        let j = RestoreJournal {
            v: 1,
            started_ms: 1,
            snapshot: "ab".repeat(16),
            snapshot_ms: None,
            profile: "Default".into(),
            profile_dir: profile.clone(),
            replaced_dir: replaced.clone(),
            staging: d.join(r"staging\restore-1"),
            phase,
            files: vec![
                file("modlist.txt", Some("old modlist"), Some("new modlist")),
                file("plugins.txt", Some("old plugins"), Some("new plugins")),
                file("lockedorder.txt", Some("old locks"), None),
                file("Skyrim.ini", None, Some("new ini")),
            ],
            moves: vec![
                JMove {
                    kind: MoveKind::Aside,
                    from: mods.join("A"),
                    to: replaced.join("A-1"),
                    done: false,
                },
                JMove {
                    kind: MoveKind::Bring,
                    from: replaced.join("A-0"),
                    to: mods.join("A"),
                    done: false,
                },
                JMove {
                    kind: MoveKind::Place,
                    from: d.join(r"staging\restore-1\mods\B"),
                    to: mods.join("B"),
                    done: false,
                },
                JMove {
                    kind: MoveKind::Separator,
                    from: PathBuf::new(),
                    to: mods.join("S_separator"),
                    done: false,
                },
            ],
        };
        (store, j)
    }

    fn files(dir: &Path) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| {
                (
                    e.file_name().to_string_lossy().into_owned(),
                    fs::read_to_string(e.path()).unwrap_or_default(),
                )
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn rollback_before_commit_and_forward_after() {
        // Rolled back: half of the files replaced, a temp left, all moves done.
        let d = scratch("back");
        let (store, j) = setup(&d, Phase::Files);
        let p = &j.profile_dir;
        fs::write(p.join("modlist.txt"), "new modlist").unwrap(); // already renamed
        fs::write(p.join("PLUGINS.txt"), "old plugins").unwrap(); // not yet
        fs::write(p.join("lockedorder.txt"), "old locks").unwrap();
        fs::write(&j.files[1].tmp, "new plugins").unwrap();
        fs::write(&j.files[0].copy, "old modlist").unwrap();
        fs::write(p.join("Skyrim.ini"), "a hand edit nobody knows").unwrap();
        let mods = d.join("mods");
        fs::create_dir_all(d.join(r"replaced\A-1")).unwrap(); // A aside (done)
        fs::write(d.join(r"replaced\A-1\new.txt"), "A newer").unwrap();
        fs::create_dir_all(mods.join("A")).unwrap(); // A-0 brought back (done)
        fs::write(mods.join(r"A\old.txt"), "A older").unwrap();
        fs::create_dir_all(mods.join("B")).unwrap(); // B placed (done)
        fs::create_dir_all(mods.join("S_separator")).unwrap();
        let r = recover(&store, &j);
        assert!(!r.forward);
        assert_eq!(
            files(p),
            [
                ("PLUGINS.txt".into(), "old plugins".into()),
                ("lockedorder.txt".into(), "old locks".into()),
                ("modlist.txt".into(), "old modlist".into()),
            ],
            "old bytes everywhere, the existing spelling kept, no temp files, the new INI removed"
        );
        assert!(
            r.notes
                .iter()
                .any(|n| n.starts_with("Skyrim.ini: прежнее содержимое сохранено")),
            "{:?}",
            r.notes
        );
        assert_eq!(
            fs::read_to_string(mods.join(r"A\new.txt")).unwrap(),
            "A newer",
            "the newer A is back"
        );
        assert_eq!(
            fs::read_to_string(d.join(r"replaced\A-0\old.txt")).unwrap(),
            "A older"
        );
        assert!(!mods.join("B").exists() && !mods.join("S_separator").exists());
        assert!(
            d.join(r"staging\restore-1\mods\B").is_dir(),
            "the reinstalled B is back in staging"
        );
        let kept: Vec<String> = fs::read_dir(d.join("replaced"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            kept.iter().any(|k| k.starts_with("restore-recovery-")),
            "{kept:?}"
        );
        // Idempotent: a second run (a power cut during recovery) changes nothing.
        let again = recover(&store, &j);
        assert!(again.notes.is_empty(), "{:?}", again.notes);
        assert_eq!(files(p).len(), 3);
        let _ = fs::remove_dir_all(&d);

        // Finished forward: committed, the moves done but one not journaled yet.
        let d = scratch("fwd");
        let (store, mut j) = setup(&d, Phase::Committed);
        j.moves.truncate(2);
        j.moves[0].done = true;
        j.moves[1].done = true;
        let p = &j.profile_dir;
        fs::write(p.join("modlist.txt"), "new modlist").unwrap();
        fs::write(p.join("plugins.txt"), "new plugins").unwrap();
        fs::write(p.join("Skyrim.ini"), "new ini").unwrap();
        fs::write(&j.files[2].copy, "old locks").unwrap();
        fs::create_dir_all(d.join(r"replaced\A-1")).unwrap();
        fs::create_dir_all(d.join(r"replaced\A-0")).unwrap(); // the bring-back not done yet
        fs::create_dir_all(d.join(r"staging\restore-1\mods\B")).unwrap();
        let r = recover(&store, &j);
        assert!(r.forward);
        assert_eq!(
            files(p),
            [
                ("Skyrim.ini".into(), "new ini".into()),
                ("modlist.txt".into(), "new modlist".into()),
                ("plugins.txt".into(), "new plugins".into()),
            ]
        );
        assert!(d.join(r"mods\A").is_dir(), "the move is finished");
        // The journal goes first, then the staging folder.
        let path = d.join(JOURNAL);
        j.save(&path).unwrap();
        finish(&path, &j).unwrap();
        assert!(!path.exists());
        assert!(
            !d.join("staging").join("restore-1").exists(),
            "staging removed"
        );
        let _ = fs::remove_dir_all(&d);
    }

    /// A newer «X» of the user moved aside and an older «X» reinstalled from its archive in its
    /// place, both done: rolling back twice (or after a failed first run, or after the staging
    /// folder is gone) always leaves the user's folder in the mods folder.
    #[test]
    fn rolling_back_an_aside_and_a_place_of_one_folder_is_idempotent() {
        let setup_x = |name: &str| {
            let d = scratch(name);
            let (store, mut j) = setup(&d, Phase::Files);
            let mods = d.join("mods");
            let staged = d.join(r"staging\restore-1\mods\X");
            j.moves = vec![
                JMove {
                    kind: MoveKind::Aside,
                    from: mods.join("X"),
                    to: d.join(r"replaced\X-1"),
                    done: true,
                },
                JMove {
                    kind: MoveKind::Place,
                    from: staged.clone(),
                    to: mods.join("X"),
                    done: true,
                },
            ];
            // Both moves done: the user's X aside, the reinstall in its place.
            fs::create_dir_all(d.join(r"replaced\X-1")).unwrap();
            fs::write(d.join(r"replaced\X-1\user.txt"), "the user's newer X").unwrap();
            fs::create_dir_all(mods.join("X")).unwrap();
            fs::write(mods.join(r"X\re.txt"), "the reinstall").unwrap();
            for f in &j.files {
                if let Some(r) = &f.old {
                    fs::write(j.profile_dir.join(&f.name), store.get_blob(r).unwrap()).unwrap();
                }
            }
            (d, store, j)
        };
        let users = |d: &Path| fs::read_to_string(d.join(r"mods\X\user.txt")).ok();

        // Twice in a row.
        let (d, store, j) = setup_x("x-twice");
        let r1 = recover(&store, &j);
        assert_eq!(r1.problems, 0, "{:?}", r1.notes);
        assert_eq!(users(&d).as_deref(), Some("the user's newer X"));
        assert!(
            d.join(r"staging\restore-1\mods\X\re.txt").is_file(),
            "the reinstall back in staging"
        );
        let r2 = recover(&store, &j);
        assert_eq!(
            users(&d).as_deref(),
            Some("the user's newer X"),
            "second run"
        );
        assert!(
            !r2.notes.iter().any(|n| n.contains("убран")),
            "{:?}",
            r2.notes
        );
        // A run after the staging folder is gone but the journal is not (a power cut between).
        fs::remove_dir_all(d.join("staging")).unwrap();
        let r3 = recover(&store, &j);
        assert_eq!(
            users(&d).as_deref(),
            Some("the user's newer X"),
            "after staging cleanup"
        );
        assert!(r3.notes.is_empty(), "{:?}", r3.notes);
        assert!(
            !d.join("replaced")
                .read_dir()
                .unwrap()
                .flatten()
                .any(|e| e.path().join("user.txt").exists())
        );
        let _ = fs::remove_dir_all(&d);

        // The first run has a problem (a profile file cannot be written): the journal is kept,
        // the second run finishes, and the user's folder stays.
        let (d, store, j) = setup_x("x-problem");
        let blocked = j.profile_dir.join("modlist.txt");
        fs::remove_file(&blocked).unwrap();
        fs::create_dir_all(blocked.join("in the way")).unwrap();
        let r1 = recover(&store, &j);
        assert!(r1.problems > 0, "{:?}", r1.notes);
        assert_eq!(users(&d).as_deref(), Some("the user's newer X"));
        fs::remove_dir_all(&blocked).unwrap();
        let r2 = recover(&store, &j);
        assert_eq!(r2.problems, 0, "{:?}", r2.notes);
        assert_eq!(users(&d).as_deref(), Some("the user's newer X"));
        assert_eq!(fs::read_to_string(&blocked).unwrap(), "old modlist");
        let _ = fs::remove_dir_all(&d);
    }

    /// A newer «X» of the user moved aside and a kept older «X» brought back in its place, both
    /// done: after the first rollback the kept folder disappears (deleted by the user); a second
    /// run leaves the user's folder in the mods folder.
    #[test]
    fn rolling_back_an_aside_and_a_bring_twice_keeps_the_users_folder() {
        let d = scratch("x-bring");
        let (store, mut j) = setup(&d, Phase::Files);
        let mods = d.join("mods");
        let kept = d.join(r"replaced\X-0");
        j.moves = vec![
            JMove {
                kind: MoveKind::Aside,
                from: mods.join("X"),
                to: d.join(r"replaced\X-1"),
                done: true,
            },
            JMove {
                kind: MoveKind::Bring,
                from: kept.clone(),
                to: mods.join("X"),
                done: true,
            },
        ];
        fs::create_dir_all(d.join(r"replaced\X-1")).unwrap();
        fs::write(d.join(r"replaced\X-1\user.txt"), "the user's newer X").unwrap();
        fs::create_dir_all(mods.join("X")).unwrap();
        fs::write(mods.join(r"X\old.txt"), "the kept older X").unwrap();
        let users = || fs::read_to_string(mods.join(r"X\user.txt")).ok();

        let r1 = recover(&store, &j);
        assert_eq!(r1.problems, 0, "{:?}", r1.notes);
        assert_eq!(users().as_deref(), Some("the user's newer X"));
        assert!(
            kept.join("old.txt").is_file(),
            "the kept folder back in its place"
        );
        fs::remove_dir_all(&kept).unwrap();
        let r2 = recover(&store, &j);
        assert_eq!(r2.problems, 0, "{:?}", r2.notes);
        assert_eq!(
            users().as_deref(),
            Some("the user's newer X"),
            "the second run keeps the user's folder"
        );
        assert!(!kept.exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_damaged_blob_without_a_copy_is_a_problem() {
        let d = scratch("blob");
        let (store, j) = setup(&d, Phase::Moving);
        // The old modlist's blob is damaged and the restore's copy is gone.
        let r = j.files[0].old.clone().unwrap();
        let obj = store.root().join("objects").join(&r[..2]).join(&r[2..]);
        fs::write(&obj, b"rubbish").unwrap();
        fs::write(j.profile_dir.join("modlist.txt"), "new modlist").unwrap();
        let rec = recover(&store, &j);
        assert!(rec.problems > 0, "{:?}", rec.notes);
        assert_eq!(
            fs::read_to_string(j.profile_dir.join("modlist.txt")).unwrap(),
            "new modlist",
            "left as it is"
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn journal_round_trip() {
        let d = scratch("rt");
        let (_, j) = setup(&d, Phase::Moving);
        let path = d.join(JOURNAL);
        assert_eq!(RestoreJournal::load(&path).unwrap(), None);
        j.save(&path).unwrap();
        assert_eq!(RestoreJournal::load(&path).unwrap(), Some(j.clone()));
        fs::write(&path, b"{ broken").unwrap();
        assert!(
            RestoreJournal::load(&path).is_err(),
            "never silently ignored"
        );
        let _ = fs::remove_dir_all(&d);
    }
}
