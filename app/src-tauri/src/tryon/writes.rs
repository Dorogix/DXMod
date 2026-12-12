//! `<instance>\dxmod\game-writes.json`: files of mods the game was SEEN rewriting in place
//! (design §3.2 item 6), shared by «Примерочная» and «Охотник».
//!
//! usvfs (as MO2) writes an existing mod file where it lies. The guards back up configuration
//! files of `SKSE\Plugins` and `MCM\Settings` before a test run; other files the game rewrites
//! (`Seasons\MainFormSwap_WIN.ini`, `SKSE\MMSF.bin`, `interface\…\list.json` on the owner's
//! build) are learned here after every DXMod game (normal, hunt or try-on: the files of the mapped
//! mods written during the run), so the next test run backs them up too. The list is seeded once
//! from the files whose write time is more than 5 s after their creation (written in place after
//! the install).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use doryx_core::text::fold_case;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// File name inside `<instance>\dxmod`.
pub const FILE: &str = "game-writes.json";
/// Seeding: a write this long after the creation is an in-place write.
const SEED_SLACK: Duration = Duration::from_secs(5);
/// Larger files are not learned (caches, archives): a guard does not back them up anyway.
const MAX_LEARNED: u64 = crate::hunt::guard::MAX_BACKUP_ALWAYS;

/// One learned file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Learned {
    /// The mod (folder name).
    #[serde(rename = "mod")]
    pub mod_name: String,
    /// Relative to the mod folder, `\`.
    pub rel: String,
    /// When it was first seen (ISO).
    pub first_seen: String,
    /// How it was found: `seed` | `run`.
    pub how: String,
}

/// The file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameWrites {
    pub version: u32,
    /// The one-time seed ran.
    #[serde(default)]
    pub seeded: bool,
    #[serde(default)]
    pub files: Vec<Learned>,
}

pub fn path(dxmod: &Path) -> PathBuf {
    dxmod.join(FILE)
}

/// The stored list (empty when there is none or it does not read).
pub fn load(dxmod: &Path) -> GameWrites {
    std::fs::read(path(dxmod))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

fn save(dxmod: &Path, g: &GameWrites) -> std::io::Result<()> {
    let data = serde_json::to_vec_pretty(g).map_err(std::io::Error::other)?;
    std::fs::create_dir_all(dxmod)?;
    crate::timeline::store::write_durable(&path(dxmod), &data)
}

fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// Adds `(mod, rel)` pairs not known yet (`how`: `seed` | `run`); returns how many were added.
pub fn add(dxmod: &Path, hits: &[(String, String)], how: &str, seeded: bool) -> usize {
    let mut g = load(dxmod);
    let mut known: HashSet<(String, String)> = g
        .files
        .iter()
        .map(|l| (fold_case(&l.mod_name).into_owned(), fold_case(&l.rel).into_owned()))
        .collect();
    let at = now_iso();
    let mut added = 0;
    for (m, rel) in hits {
        if rel.eq_ignore_ascii_case("meta.ini") {
            continue;
        }
        if known.insert((fold_case(m).into_owned(), fold_case(rel).into_owned())) {
            g.files.push(Learned { mod_name: m.clone(), rel: rel.clone(), first_seen: at.clone(), how: how.into() });
            added += 1;
        }
    }
    if added == 0 && (g.seeded || !seeded) {
        return 0;
    }
    g.version = 1;
    g.seeded |= seeded;
    if save(dxmod, &g).is_err() {
        return 0;
    }
    added
}

/// After a game: the files of `mods` ((name, folder)) written or created since `since` are
/// in-place writes of the game (new files go to Overwrite through the VFS) and are learned.
/// Returns how many were new. Never fails (best effort).
pub fn learn_since(dxmod: &Path, mods: &[(String, PathBuf)], since: SystemTime) -> usize {
    let watched: Vec<crate::tools::guard::Watched> = mods
        .iter()
        .map(|(name, dir)| crate::tools::guard::Watched { name: name.clone(), dir: dir.clone() })
        .collect();
    let hits: Vec<(String, String)> = crate::tools::guard::changed_since(&watched, since)
        .into_iter()
        .filter(|h| {
            mods.iter()
                .find(|(n, _)| n == &h.name)
                .and_then(|(_, d)| std::fs::metadata(d.join(&h.rel)).ok())
                .is_some_and(|m| m.len() <= MAX_LEARNED)
        })
        .map(|h| (h.name, h.rel))
        .collect();
    if hits.is_empty() {
        return 0;
    }
    add(dxmod, &hits, "run", false)
}

/// The one-time seed (no-op once `seeded`): files of `mods` whose write time is more than 5 s
/// after their creation time. Returns how many were added.
pub fn seed(dxmod: &Path, mods: &[(String, PathBuf)]) -> usize {
    if load(dxmod).seeded {
        return 0;
    }
    let hits: Vec<(String, String)> = mods
        .par_iter()
        .flat_map_iter(|(name, dir)| {
            let mut out = Vec::new();
            let mut stack: Vec<(PathBuf, String)> = vec![(dir.clone(), String::new())];
            while let Some((d, prefix)) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let Ok(ft) = e.file_type() else { continue };
                    let n = e.file_name().to_string_lossy().into_owned();
                    let rel = if prefix.is_empty() { n.clone() } else { format!("{prefix}\\{n}") };
                    if ft.is_dir() {
                        stack.push((e.path(), rel));
                        continue;
                    }
                    if !ft.is_file() || (prefix.is_empty() && n.eq_ignore_ascii_case("meta.ini")) {
                        continue;
                    }
                    let Ok(m) = e.metadata() else { continue };
                    let (Ok(w), Ok(c)) = (m.modified(), m.created()) else { continue };
                    if m.len() <= MAX_LEARNED && w > c + SEED_SLACK {
                        out.push((name.clone(), rel));
                    }
                }
            }
            out
        })
        .collect();
    add(dxmod, &hits, "seed", true)
}

/// The learned files of `mods` ((name, folder)) that exist now, as full paths.
pub fn watched_files(dxmod: &Path, mods: &[(String, PathBuf)]) -> Vec<PathBuf> {
    let g = load(dxmod);
    if g.files.is_empty() {
        return Vec::new();
    }
    let dirs: BTreeMap<String, &PathBuf> = mods.iter().map(|(n, d)| (fold_case(n).into_owned(), d)).collect();
    g.files
        .iter()
        .filter_map(|l| dirs.get(fold_case(&l.mod_name).as_ref()).map(|d| d.join(&l.rel)))
        .filter(|p| p.is_file())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learned_writes_are_kept_once_and_found_again() {
        let base = std::env::temp_dir().join(format!("dxmod-game-writes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dxmod = base.join("dxmod");
        let a = base.join(r"mods\Seasons");
        std::fs::create_dir_all(a.join("Seasons")).unwrap();
        std::fs::write(a.join(r"Seasons\MainFormSwap_WIN.ini"), "x").unwrap();
        std::fs::write(a.join("meta.ini"), "[General]").unwrap();
        let since = SystemTime::now() - Duration::from_secs(60);
        let mods = vec![("Seasons".to_string(), a.clone())];
        // A game wrote the INI (and MO2 the meta.ini, which never counts).
        assert_eq!(learn_since(&dxmod, &mods, since), 1);
        assert_eq!(learn_since(&dxmod, &mods, since), 0, "known already");
        let g = load(&dxmod);
        assert_eq!(g.files.len(), 1);
        assert_eq!((g.files[0].mod_name.as_str(), g.files[0].rel.as_str(), g.files[0].how.as_str()), ("Seasons", r"Seasons\MainFormSwap_WIN.ini", "run"));
        assert_eq!(watched_files(&dxmod, &mods), [a.join(r"Seasons\MainFormSwap_WIN.ini")]);
        // Another mod's list is not this one's.
        assert!(watched_files(&dxmod, &[("Other".into(), a.clone())]).is_empty());
        // The seed runs once: a freshly written file is not «written in place after the install».
        assert_eq!(seed(&dxmod, &mods), 0);
        assert!(load(&dxmod).seeded);
        let _ = std::fs::remove_dir_all(&base);
    }
}
