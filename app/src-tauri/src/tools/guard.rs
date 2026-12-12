//! The guard of a tool run: what the tool changed OUTSIDE its output.
//!
//! usvfs rewrites a file that already exists in another mod IN PLACE (a delete followed by a
//! create even goes back to the deleted file's mod: `usvfs_dll\maptracker.h`, `k32DeleteTracker`).
//! MO2 has the same behaviour and says nothing. DXMod:
//!
//! - before a known generator runs (Pandora), copies the files it may write that live in other
//!   mods into `<instance>\dxmod\backups\tools\<tool>-<time>\<mod>\<file>` (flushed, with a durable
//!   `backup.json`);
//! - right after any tool exits, walks the other enabled mods (in parallel, like the preflight
//!   scan) for files whose write or creation time falls inside the run, and reports them; a file of
//!   the backup that is gone is reported too.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use doryx_core::text::fold_case;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// A folder the guard watches: a mod (by its list name), the game's Data or overwrite.
#[derive(Debug, Clone)]
pub struct Watched {
    pub name: String,
    pub dir: PathBuf,
}

/// A file changed inside a watched folder (`rel`: relative to it, original case, `\`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hit {
    pub name: String,
    pub rel: String,
}

/// How much earlier than the moment DXMod starts the launch a time still counts: none. NTFS takes
/// file times from the system clock tick (at most ~16 ms behind the precise time DXMod reads),
/// and before the tool's first write DXMod still saves the profile, deploys Root and maps the
/// VFS (far longer than a tick), so every write of the run is stamped after it; a file written
/// before the launch never counts, even one of a run that ended a moment earlier. (FAT/exFAT
/// keep write times in 2 s steps: a change there can be missed; mod folders on such drives are
/// not expected.)
pub const SLACK: Duration = Duration::ZERO;

/// The newer of a file's write and creation times (a copied file keeps its source's write time
/// but gets a new creation time).
fn touched(m: &std::fs::Metadata) -> Option<SystemTime> {
    match (m.modified().ok(), m.created().ok()) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// Files of one folder written or created at `since` or later (the folder's own `meta.ini` is
/// MO2's / DXMod's, never a tool's output, and is skipped).
fn walk_one(w: &Watched, since: SystemTime) -> Vec<Hit> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(w.dir.clone(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}\\{name}") };
            if ft.is_dir() {
                stack.push((e.path(), rel));
                continue;
            }
            if !ft.is_file() || (prefix.is_empty() && name.eq_ignore_ascii_case("meta.ini")) {
                continue;
            }
            // On Windows the metadata of a directory entry comes with the listing (no extra call).
            if let Ok(m) = e.metadata()
                && touched(&m).is_some_and(|t| t >= since)
            {
                out.push(Hit { name: w.name.clone(), rel });
            }
        }
    }
    out
}

/// Every file of `watched` written or created at `since` or later, sorted by folder and path.
pub fn changed_since(watched: &[Watched], since: SystemTime) -> Vec<Hit> {
    let mut hits: Vec<Hit> = watched.par_iter().flat_map_iter(|w| walk_one(w, since)).collect();
    hits.sort();
    hits
}

/// One file of a pre-run backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupEntry {
    /// The mod (list name) or `overwrite` / `Data` the file belongs to.
    #[serde(rename = "mod")]
    pub mod_name: String,
    /// Relative to that folder (= relative to Data).
    pub file: String,
    pub size: u64,
}

/// `backup.json` of a pre-run backup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupManifest {
    pub tool: String,
    pub at: String,
    pub files: Vec<BackupEntry>,
}

pub const BACKUP_MANIFEST: &str = "backup.json";

/// A file to back up: (mod name, its folder, path relative to the folder).
pub type ToBackUp = (String, PathBuf, String);

/// Copies each file into `<dir>\<mod>\<rel>` (each copy flushed to disk, so a power cut never
/// leaves a copy with its size but without its data), then writes `backup.json` durably. Files
/// that vanished meanwhile are left out. Nothing is created when `files` is empty.
pub fn backup_files(dir: &Path, tool: &str, at: &str, files: &[ToBackUp]) -> io::Result<Option<BackupManifest>> {
    if files.is_empty() {
        return Ok(None);
    }
    let mut m = BackupManifest {
        tool: tool.to_string(),
        at: at.to_string(),
        files: Vec::with_capacity(files.len()),
    };
    let mut seen = HashSet::new();
    for (name, folder, rel) in files {
        if !seen.insert((fold_case(name).into_owned(), fold_case(rel).into_owned())) {
            continue;
        }
        let src = folder.join(rel);
        let dst = dir.join(name).join(rel);
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p)?;
        }
        match copy_synced(&src, &dst) {
            Ok(size) => m.files.push(BackupEntry {
                mod_name: name.clone(),
                file: rel.clone(),
                size,
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", src.display()))),
        }
    }
    if m.files.is_empty() {
        return Ok(None);
    }
    let data = serde_json::to_vec_pretty(&m).map_err(io::Error::other)?;
    crate::timeline::store::write_durable(&dir.join(BACKUP_MANIFEST), &data)?;
    Ok(Some(m))
}

/// Copies `from` to `to` and flushes the copy; returns its size.
fn copy_synced(from: &Path, to: &Path) -> io::Result<u64> {
    let mut src = std::fs::File::open(from)?;
    let mut dst = std::fs::File::create(to)?;
    let n = io::copy(&mut src, &mut dst)?;
    dst.sync_all()?;
    Ok(n)
}

/// Files of the backup that are gone from their folder now (`folders`: mod name → folder).
pub fn vanished(m: &BackupManifest, folder_of: impl Fn(&str) -> Option<PathBuf>) -> Vec<Hit> {
    let mut out: Vec<Hit> = m
        .files
        .iter()
        .filter(|e| folder_of(&e.mod_name).is_some_and(|d| !d.join(&e.file).exists()))
        .map(|e| Hit { name: e.mod_name.clone(), rel: e.file.clone() })
        .collect();
    out.sort();
    out
}

/// Keeps the newest `keep` backups of `tool` (`<tool>-<time>` folders) in `root`; older ones
/// are removed. Returns the folders removed.
pub fn prune_backups(root: &Path, tool: &str, keep: usize) -> Vec<PathBuf> {
    let prefix = format!("{tool}-");
    let Ok(rd) = std::fs::read_dir(root) else { return Vec::new() };
    let mut dirs: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let stamp = n.strip_prefix(&prefix)?;
            // `<tool>-YYYY-MM-DD_HH-MM-SS[ n]`: only DXMod's own folders.
            (stamp.len() >= 19 && stamp.as_bytes()[..4].iter().all(u8::is_ascii_digit)).then(|| (n.clone(), e.path()))
        })
        .filter(|(_, p)| p.join(BACKUP_MANIFEST).is_file())
        .collect();
    dirs.sort();
    let n = dirs.len().saturating_sub(keep);
    dirs.into_iter()
        .take(n)
        .filter(|(_, p)| std::fs::remove_dir_all(p).is_ok())
        .map(|(_, p)| p)
        .collect()
}

/// «Precision Creatures (2), Horsepower (2)» (most files first, at most five mods named).
fn per_mod(hits: &[Hit]) -> String {
    let mut per: Vec<(String, usize)> = Vec::new();
    for h in hits {
        match per.iter_mut().find(|(n, _)| *n == h.name) {
            Some((_, c)) => *c += 1,
            None => per.push((h.name.clone(), 1)),
        }
    }
    per.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let shown: Vec<String> = per.iter().take(5).map(|(n, c)| format!("{n} ({c})")).collect();
    let more = if per.len() > 5 {
        format!(" и ещё {}", crate::ru::count(per.len() - 5, ["мод", "мода", "модов"]))
    } else {
        String::new()
    };
    format!("{}{more}", shown.join(", "))
}

/// The Russian lines about other mods, e.g. «Внимание: за время работы Pandora изменились
/// 4 файла в других модах: Precision Creatures (2), Horsepower (2).»; `gone`: files of the
/// pre-run backup that disappeared. `None` when there is nothing.
pub fn other_mods_line(tool: &str, changed: &[Hit], gone: &[Hit]) -> Option<String> {
    let mut parts = Vec::new();
    if !changed.is_empty() {
        let verb = if crate::ru::plural(changed.len(), ["1", "2", "5"]) == "1" { "изменился" } else { "изменились" };
        parts.push(format!(
            "Внимание: за время работы {tool} {verb} {} в других модах: {}.",
            crate::ru::count(changed.len(), ["файл", "файла", "файлов"]),
            per_mod(changed)
        ));
    }
    if !gone.is_empty() {
        let verb = if crate::ru::plural(gone.len(), ["1", "2", "5"]) == "1" { "пропал" } else { "пропали" };
        parts.push(format!(
            "{}из других модов {verb} {}: {}.",
            if changed.is_empty() { format!("Внимание: за время работы {tool} ") } else { "Ещё ".into() },
            crate::ru::count(gone.len(), ["файл", "файла", "файлов"]),
            per_mod(gone)
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("dxmod-guard-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn w(p: &Path, t: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    }

    #[test]
    fn only_files_touched_inside_the_run_window_count() {
        let b = base("window");
        let (a, c) = (b.join("Horsepower"), b.join("Precision Creatures"));
        w(&a.join(r"meshes\actors\horse\behaviors\horsebehavior.hkx"), "old");
        w(&a.join("meta.ini"), "meta");
        w(&c.join(r"meshes\actors\vampirelord\characters\vampirelord.hkx"), "old");
        std::thread::sleep(Duration::from_millis(30));
        let since = SystemTime::now();
        std::thread::sleep(Duration::from_millis(30));
        // Written in place, a new file, a copy that keeps an old write time, meta.ini (skipped).
        w(&a.join(r"meshes\actors\horse\behaviors\horsebehavior.hkx"), "new");
        w(&c.join(r"meshes\actors\vampirelord\behaviors\vampirelord.hkx"), "new");
        let copied = c.join(r"textures\copied.dds");
        std::fs::create_dir_all(copied.parent().unwrap()).unwrap();
        std::fs::copy(a.join("meta.ini"), &copied).unwrap(); // CopyFileW keeps the write time
        w(&a.join("meta.ini"), "meta 2");
        let watched = [
            Watched { name: "Horsepower".into(), dir: a.clone() },
            Watched { name: "Precision Creatures".into(), dir: c.clone() },
            Watched { name: "Missing".into(), dir: b.join("missing") },
        ];
        let hits = changed_since(&watched, since);
        let got: Vec<(&str, &str)> = hits.iter().map(|h| (h.name.as_str(), h.rel.as_str())).collect();
        assert_eq!(
            got,
            [
                ("Horsepower", r"meshes\actors\horse\behaviors\horsebehavior.hkx"),
                ("Precision Creatures", r"meshes\actors\vampirelord\behaviors\vampirelord.hkx"),
                ("Precision Creatures", r"textures\copied.dds"),
            ]
        );
        assert!(changed_since(&watched, SystemTime::now() + Duration::from_secs(60)).is_empty());
        let line = other_mods_line("Pandora", &hits, &[]).unwrap();
        assert_eq!(
            line,
            "Внимание: за время работы Pandora изменились 3 файла в других модах: Precision Creatures (2), Horsepower (1)."
        );
        assert_eq!(
            other_mods_line("xEdit", &hits[..1], &hits[1..2]).unwrap(),
            "Внимание: за время работы xEdit изменился 1 файл в других модах: Horsepower (1). Ещё из других модов пропал 1 файл: Precision Creatures (1)."
        );
        assert_eq!(
            other_mods_line("Pandora", &[], &hits[..2]).unwrap(),
            "Внимание: за время работы Pandora из других модов пропали 2 файла: Horsepower (1), Precision Creatures (1)."
        );
        assert_eq!(other_mods_line("xEdit", &[], &[]), None);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn a_backup_keeps_mod_relative_paths_and_knows_what_vanished() {
        let b = base("backup");
        let m = b.join(r"mods\Horsepower");
        w(&m.join(r"meshes\actors\horse\characters\horse.hkx"), "original horse");
        w(&m.join(r"meshes\actors\horse\behaviors\horsebehavior.hkx"), "original behavior");
        let dir = b.join(r"backups\tools\pandora-2026-11-16_19-00-00");
        let files = vec![
            ("Horsepower".to_string(), m.clone(), r"meshes\actors\horse\characters\horse.hkx".to_string()),
            ("Horsepower".to_string(), m.clone(), r"meshes\actors\horse\behaviors\horsebehavior.hkx".to_string()),
            ("Horsepower".to_string(), m.clone(), r"MESHES\actors\horse\characters\horse.hkx".to_string()), // twice
            ("Horsepower".to_string(), m.clone(), r"meshes\gone.hkx".to_string()),
        ];
        assert!(backup_files(&dir, "pandora", "t", &[]).unwrap().is_none());
        assert!(!dir.exists(), "nothing to back up: no folder");
        let man = backup_files(&dir, "pandora", "t", &files).unwrap().unwrap();
        assert_eq!(man.files.len(), 2, "{man:?}");
        assert_eq!(
            std::fs::read_to_string(dir.join(r"Horsepower\meshes\actors\horse\characters\horse.hkx")).unwrap(),
            "original horse"
        );
        let stored: BackupManifest = serde_json::from_slice(&std::fs::read(dir.join(BACKUP_MANIFEST)).unwrap()).unwrap();
        assert_eq!(stored, man);
        assert!(std::fs::read_to_string(dir.join(BACKUP_MANIFEST)).unwrap().contains("\"mod\": \"Horsepower\""));
        std::fs::remove_file(m.join(r"meshes\actors\horse\characters\horse.hkx")).unwrap();
        let gone = vanished(&man, |n| (n == "Horsepower").then(|| m.clone()));
        assert_eq!(gone, [Hit { name: "Horsepower".into(), rel: r"meshes\actors\horse\characters\horse.hkx".into() }]);
        // Pruning keeps the newest backups of the tool only.
        let root = b.join(r"backups\tools");
        for t in ["2026-11-16_18-00-00", "2026-11-16_18-30-00"] {
            w(&root.join(format!("pandora-{t}")).join(BACKUP_MANIFEST), "{}");
        }
        w(&root.join(r"2026-11-16_17-00-00 pandora\Settings.json"), "settings backup");
        w(&root.join(r"bodyslide-2026-11-16_10-00-00").join(BACKUP_MANIFEST), "{}");
        let removed = prune_backups(&root, "pandora", 2);
        assert_eq!(removed, [root.join("pandora-2026-11-16_18-00-00")]);
        assert!(root.join("pandora-2026-11-16_18-30-00").is_dir() && dir.is_dir());
        assert!(root.join("2026-11-16_17-00-00 pandora").is_dir(), "settings backups are not touched");
        assert!(root.join("bodyslide-2026-11-16_10-00-00").is_dir(), "another tool's backups stay");
        let _ = std::fs::remove_dir_all(&b);
    }
}
