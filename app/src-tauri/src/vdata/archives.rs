//! Which archives the game loads, in its order: the INI lists `sResourceArchiveList` and
//! `sResourceArchiveList2` first (`Skyrim.ini`, then `SkyrimCustom.ini` overrides), then
//! `<plugin>.bsa` and `<plugin> - Textures.bsa` of every active plugin in load order. An archive
//! named both ways counts once, at its INI position. Archives at the Data root that neither rule
//! loads, and INI names without a file, are facts for the UI, not providers.
//!
//! Directories are read in parallel and cached in memory by (path, size, time), so a new
//! generation (a mod toggled, a profile switched) only reads archives that changed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use doryx_core::ConflictIndex;
use doryx_core::text::fold_case;
use doryx_insight::bsa::BsaDirectory;
use rayon::prelude::*;

use super::tree::ArchiveInfo;

/// Skyrim SE defaults (`Skyrim_Default.ini`) when no INI names the lists.
const DEFAULT_LIST: &str = "Skyrim - Misc.bsa, Skyrim - Shaders.bsa, Skyrim - Interface.bsa, \
     Skyrim - Animations.bsa, Skyrim - Meshes0.bsa, Skyrim - Meshes1.bsa, Skyrim - Sounds.bsa";
const DEFAULT_LIST2: &str = "Skyrim - Voices_en0.bsa, Skyrim - Textures0.bsa, Skyrim - Textures1.bsa, \
     Skyrim - Textures2.bsa, Skyrim - Textures3.bsa, Skyrim - Textures4.bsa, Skyrim - Textures5.bsa, \
     Skyrim - Textures6.bsa, Skyrim - Textures7.bsa, Skyrim - Textures8.bsa, Skyrim - Patch.bsa";

/// Directory cache: path → (size, time, directory).
pub type DirCache = Mutex<HashMap<PathBuf, (u64, i64, Arc<BsaDirectory>)>>;

/// The loaded archives (directories not read yet) and the facts.
#[derive(Debug, Clone, Default)]
pub struct ArchivePlan {
    pub loaded: Vec<ArchiveInfo>,
    pub not_loaded: Vec<String>,
    pub missing_in_ini: Vec<String>,
}

fn find_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

/// `[Archive] key` of an INI (last value wins; the shared INI model).
fn ini_value(data: &[u8], key: &str) -> Option<String> {
    doryx_insight::ini::IniDoc::parse(data).value("Archive", key)
}

/// Archive names of the INI lists, in order (`ini_dir` = the profile folder with local
/// settings, else `Documents\My Games\Skyrim Special Edition`).
pub fn ini_archive_names(ini_dir: Option<&Path>) -> Vec<String> {
    let mut list: Option<String> = None;
    let mut list2: Option<String> = None;
    if let Some(dir) = ini_dir {
        for n in ["Skyrim.ini", "SkyrimCustom.ini"] {
            let Some(p) = find_ci(dir, n) else { continue };
            let Ok(data) = std::fs::read(&p) else { continue };
            if let Some(v) = ini_value(&data, "sResourceArchiveList") {
                list = Some(v);
            }
            if let Some(v) = ini_value(&data, "sResourceArchiveList2") {
                list2 = Some(v);
            }
        }
    }
    let joined = format!(
        "{},{}",
        list.as_deref().unwrap_or(DEFAULT_LIST),
        list2.as_deref().unwrap_or(DEFAULT_LIST2)
    );
    let mut out: Vec<String> = Vec::new();
    for n in joined.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
            out.push(n.to_string());
        }
    }
    out
}

fn is_archive(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".bsa") || l.ends_with(".ba2")
}

/// The loaded archives in the game's order (`active` = active plugins in load order).
pub fn plan(index: &ConflictIndex, ini_names: &[String], active: &[String]) -> ArchivePlan {
    let roots: Vec<_> = index.root_files().into_iter().filter(|r| is_archive(&r.name)).collect();
    let by_name: HashMap<String, usize> = roots
        .iter()
        .enumerate()
        .map(|(i, r)| (fold_case(&r.name).into_owned(), i))
        .collect();
    let mut taken = vec![false; roots.len()];
    let mut out = ArchivePlan::default();
    let push = |out: &mut ArchivePlan, i: usize, by: Option<String>| {
        let r = &roots[i];
        let meta = index
            .find_file(&r.name)
            .and_then(|f| index.file_metas(f).last().copied())
            .unwrap_or_default();
        out.loaded.push(ArchiveInfo {
            name: r.name.clone(),
            path: r.path.clone(),
            origin: r.origin,
            loaded_by: by,
            len: meta.size,
            mtime_ms: meta.mtime_ms,
            dir: None,
            error: None,
        });
    };
    for n in ini_names {
        match by_name.get(fold_case(n).as_ref()) {
            Some(&i) if !taken[i] => {
                taken[i] = true;
                push(&mut out, i, None);
            }
            Some(_) => {}
            None => out.missing_in_ini.push(n.clone()),
        }
    }
    for p in active {
        let Some((stem, _)) = p.rsplit_once('.') else { continue };
        for cand in [format!("{stem}.bsa"), format!("{stem} - Textures.bsa")] {
            if let Some(&i) = by_name.get(fold_case(&cand).as_ref())
                && !taken[i]
            {
                taken[i] = true;
                push(&mut out, i, Some(p.clone()));
            }
        }
    }
    let mut rest: Vec<String> = roots
        .iter()
        .enumerate()
        .filter(|(i, _)| !taken[*i])
        .map(|(_, r)| r.name.clone())
        .collect();
    rest.sort_by(|a, b| doryx_core::text::cmp_fold(a, b));
    out.not_loaded = rest;
    out
}

/// Reads every directory (in parallel, through the cache). Unreadable archives keep `dir: None`
/// and a Russian `error`.
pub fn read_dirs(archives: &mut [ArchiveInfo], cache: &DirCache) {
    archives.par_iter_mut().for_each(|a| {
        if a.name.to_ascii_lowercase().ends_with(".ba2") {
            a.error = Some("BA2 — архив Fallout 4/Starfield; Skyrim SE его не читает".into());
            return;
        }
        let hit = {
            let c = cache.lock().unwrap_or_else(|e| e.into_inner());
            c.get(&a.path)
                .filter(|(len, t, _)| *len == a.len && *t == a.mtime_ms)
                .map(|(_, _, d)| d.clone())
        };
        if let Some(d) = hit {
            a.dir = Some(d);
            return;
        }
        match BsaDirectory::read(&a.path) {
            Ok(d) => {
                let d = Arc::new(d);
                cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(a.path.clone(), (a.len, a.mtime_ms, d.clone()));
                a.dir = Some(d);
            }
            Err(e) => a.error = Some(format!("Архив «{}» не прочитан: {e}", a.name)),
        }
    });
}
