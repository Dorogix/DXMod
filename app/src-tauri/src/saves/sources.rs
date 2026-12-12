//! Which scripts the current build has, and which mod provides each: loose
//! `Scripts\<name>.pex` through the conflict index (the VFS winner), then the archives — every
//! BSA in the game's Data folder (vanilla, Creation Club) and the `<plugin>.bsa` of every
//! active plugin (the VFS winner of that file; later plugins win). Texture archives are skipped.
//! The script list of each archive is cached in `<data>\cache\saves\bsa-scripts.json` by path,
//! size and time, so a rebuild after a mod change only reads new archives.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use doryx_core::{ConflictIndex, OriginKind};
use serde::{Deserialize, Serialize};

use super::doctor::{Build, DataUnknown};

/// The game's own files (loose in Data or in its archives).
pub const GAME: &str = "Skyrim";

/// Scripts of the build.
pub struct ScriptSources {
    /// Lower-case script name → provider (mod name, [`GAME`]), from the archives.
    bsa: HashMap<String, String>,
    /// For loose `.pex` lookups; `None` = the index is not built yet (Data is unknown).
    index: Option<Arc<ConflictIndex>>,
    /// Folded names of the active plugins; `None` = unknown.
    active: Option<HashSet<String>>,
}

impl ScriptSources {
    /// Nothing known.
    pub fn unknown() -> ScriptSources {
        ScriptSources {
            bsa: HashMap::new(),
            index: None,
            active: None,
        }
    }

    /// Whether loose files and archives were both checked.
    pub fn data_known(&self) -> bool {
        self.index.is_some()
    }

    /// Test helper: an index, archive scripts and active plugins given directly.
    #[cfg(test)]
    pub fn from_parts(
        index: Option<Arc<ConflictIndex>>,
        bsa: HashMap<String, String>,
        active: Option<HashSet<String>>,
    ) -> ScriptSources {
        ScriptSources { bsa, index, active }
    }
}

impl Build for ScriptSources {
    fn script_provider(&self, script: &str) -> Result<Option<String>, DataUnknown> {
        let Some(ix) = &self.index else {
            return Err(DataUnknown);
        };
        if let Some(id) = ix.winner(&format!("scripts\\{script}.pex")) {
            let o = &ix.origins()[id as usize];
            return Ok(Some(match o.kind {
                OriginKind::GameData => GAME.to_string(),
                OriginKind::Overwrite => "Overwrite".to_string(),
                OriginKind::Mod => o.name.clone(),
            }));
        }
        Ok(self.bsa.get(&script.to_lowercase()).cloned())
    }

    fn plugin_enabled(&self, name: &str) -> Option<bool> {
        self.active
            .as_ref()
            .map(|a| a.contains(doryx_core::text::fold_case(name).as_ref()))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CachedBsa {
    len: u64,
    mtime_ms: i64,
    scripts: Vec<String>,
}

fn mtime_ms(p: &Path) -> Option<(u64, i64)> {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64;
    Some((m.len(), t))
}

/// Script names (lower case, no extension) in `Scripts\` of an archive.
fn bsa_scripts(path: &Path) -> Vec<String> {
    doryx_insight::files::bsa_paths(path)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            let l = p.to_lowercase().replace('/', "\\");
            l.strip_prefix("scripts\\")
                .and_then(|s| s.strip_suffix(".pex"))
                .filter(|s| !s.contains('\\'))
                .map(str::to_string)
        })
        .collect()
}

fn is_texture_archive(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains(" - textures") || n.ends_with("textures.bsa")
}

/// Builds the sources: `game_data` = the game's Data folder, `active` = the active plugins in
/// load order, `cache` = the archive cache file.
pub fn build(
    index: Option<Arc<ConflictIndex>>,
    game_data: &Path,
    active: Option<Vec<String>>,
    cache: &Path,
) -> ScriptSources {
    let mut cached: HashMap<String, CachedBsa> = std::fs::read(cache)
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default();
    let mut used: HashSet<String> = HashSet::new();
    let mut dirty = false;
    let mut scripts_of = |p: &Path| -> Vec<String> {
        let key = p.to_string_lossy().to_lowercase();
        used.insert(key.clone());
        let Some((len, t)) = mtime_ms(p) else {
            return Vec::new();
        };
        if let Some(c) = cached.get(&key)
            && c.len == len
            && c.mtime_ms == t
        {
            return c.scripts.clone();
        }
        let s = bsa_scripts(p);
        cached.insert(
            key,
            CachedBsa {
                len,
                mtime_ms: t,
                scripts: s.clone(),
            },
        );
        dirty = true;
        s
    };
    let mut bsa: HashMap<String, String> = HashMap::new();
    let mut game_archives: Vec<PathBuf> = std::fs::read_dir(game_data)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase());
                    n.is_some_and(|n| n.ends_with(".bsa") && !is_texture_archive(&n))
                })
                .collect()
        })
        .unwrap_or_default();
    game_archives.sort();
    for p in &game_archives {
        for s in scripts_of(p) {
            bsa.insert(s, GAME.to_string());
        }
    }
    if let (Some(ix), Some(active)) = (&index, &active) {
        for plugin in active {
            let stem = match plugin.rfind('.') {
                Some(i) => &plugin[..i],
                None => plugin.as_str(),
            };
            let Some(fp) = ix.who_provides(&format!("{stem}.bsa")) else {
                continue;
            };
            let o = &ix.origins()[fp.winner as usize];
            if o.kind == OriginKind::GameData {
                continue; // already read with the game's archives
            }
            let provider = match o.kind {
                OriginKind::Overwrite => "Overwrite".to_string(),
                _ => o.name.clone(),
            };
            for s in scripts_of(&fp.physical_path) {
                bsa.insert(s, provider.clone());
            }
        }
    }
    if dirty || cached.len() != used.len() {
        cached.retain(|k, _| used.contains(k));
        if let Some(dir) = cache.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(d) = serde_json::to_vec(&cached) {
            let _ = doryx_core::fsutil::atomic_write(cache, &d);
        }
    }
    let active = active.map(|v| {
        v.iter()
            .map(|p| doryx_core::text::fold_case(p).into_owned())
            .collect()
    });
    ScriptSources { bsa, index, active }
}
