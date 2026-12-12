//! The archive list of the active profile (design note §3.1, wording §8): every `.bsa` / `.ba2`
//! at the root of the game Data, of the enabled mods and Overwrite (every copy of a name, not
//! only the one that wins) and of the disabled mods, with the state the game sees — taken from
//! the archive plan of «Виртуальный Data» (`vdata::archives::plan`: the INI lists first, then
//! `<plugin>.bsa` / `<plugin> - Textures.bsa` of the active plugins in load order; the VFS
//! winner of a name is the copy that loads). Directories come from the shared directory cache;
//! only archives the plan does not load are read here (once per size and time).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use doryx_core::text::{cmp_fold, fold_case};
use doryx_core::{ConflictIndex, OriginKind};
use doryx_insight::bsa::{ArchiveKind, BsaDirectory, FLAG_COMPRESSED, archive_kind};
use rayon::prelude::*;

use super::model::*;
use crate::vdata::archives::DirCache;
use crate::vdata::tree::VTree;

/// Everything the list needs, taken from the session with the vdata job.
pub(crate) struct ListInput<'a> {
    pub index: &'a ConflictIndex,
    /// `ModRow.id` of each index origin.
    pub origin_mod: &'a [Option<u32>],
    /// Disabled mods of the profile: (folder name, path, `ModRow.id`).
    pub disabled: &'a [(String, PathBuf, Option<u32>)],
    /// Every plugin of the list: (file name, active).
    pub plugins: &'a [(String, bool)],
    /// Archive names of the INI lists, in order.
    pub ini_names: &'a [String],
    /// The tree with its archive layer (the archives the game loads, in load order).
    pub tree: &'a VTree,
    pub generation: u64,
}

/// Internal facts of one row.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub name: String,
    pub path: PathBuf,
    pub len: u64,
    pub mtime_ms: i64,
    pub dir: Option<Arc<BsaDirectory>>,
    /// Index into the tree's archives (the game loads it: also a v104 archive the plan names).
    pub tree_index: Option<u32>,
    /// The mod folder holding it (`None`: game Data or Overwrite).
    pub mod_name: Option<String>,
    pub kind: OriginKind,
}

/// Facts of one directory (cached with it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DirFacts {
    pub files: u32,
    pub folders: u32,
    pub shared: u32,
    pub scripts: u32,
}

/// Facts cache: path → (size, time, facts).
pub(crate) type FactsCache = std::sync::Mutex<HashMap<PathBuf, (u64, i64, DirFacts)>>;

pub(crate) fn facts_of(dir: &BsaDirectory) -> DirFacts {
    let mut blocks: Vec<(u32, u32)> = dir.entries.iter().filter(|e| e.size > 0).map(|e| (e.offset, e.size)).collect();
    blocks.sort_unstable();
    let mut shared = 0u32;
    let mut i = 0;
    while i < blocks.len() {
        let mut j = i + 1;
        while j < blocks.len() && blocks[j] == blocks[i] {
            j += 1;
        }
        if j - i > 1 {
            shared += (j - i) as u32;
        }
        i = j;
    }
    DirFacts {
        files: dir.entries.len() as u32,
        folders: dir.folders.len() as u32,
        shared,
        scripts: dir
            .entries
            .iter()
            .filter(|e| dir.name(e).to_ascii_lowercase().ends_with(".pex"))
            .count() as u32,
    }
}

fn is_archive(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".bsa") || l.ends_with(".ba2")
}

/// `Skyrim - Voices_en0.bsa` → `skyrim - voices` (a language suffix `_xx0` dropped), else the
/// folded stem.
fn without_language(name: &str) -> String {
    let l = fold_case(name).into_owned();
    let stem = l.rsplit_once('.').map_or(l.as_str(), |(s, _)| s);
    if let Some((base, suffix)) = stem.rsplit_once('_') {
        let letters = suffix.trim_end_matches(|c: char| c.is_ascii_digit());
        if letters.len() >= 2
            && letters.len() <= 3
            && letters.len() < suffix.len()
            && letters.chars().all(|c| c.is_ascii_alphabetic())
        {
            return base.to_string();
        }
    }
    stem.to_string()
}

/// Why the plan does not load an archive that wins its name (Russian, §8).
fn not_loaded_reason(name: &str, ini_names: &[String], plugins: &[(String, bool)]) -> String {
    let lang = without_language(name);
    let folded = fold_case(name).into_owned();
    let folded_stem = folded.rsplit_once('.').map_or(folded.as_str(), |(s, _)| s);
    if lang != folded_stem
        && let Some(n) = ini_names
            .iter()
            .find(|n| !n.eq_ignore_ascii_case(name) && without_language(n) == lang)
    {
        return format!("Не загружается: список архивов в INI называет «{n}» вместо него");
    }
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    // ASCII lower case keeps byte offsets, so the slice below stays on a char boundary.
    let lower = stem.to_ascii_lowercase();
    let base = match lower.strip_suffix(" - textures") {
        Some(b) => stem.get(..b.len()).unwrap_or(stem),
        None => stem,
    };
    let inactive = plugins.iter().find(|(p, active)| {
        !active && p.rsplit_once('.').is_some_and(|(s, _)| s.eq_ignore_ascii_case(base))
    });
    match inactive {
        Some((p, _)) => format!("Не загружается: плагин «{p}» выключен"),
        None => format!("Не загружается: нет включённого плагина «{base}.esp»"),
    }
}

/// A copy of an archive file found at a Data root.
struct Cand {
    name: String,
    path: PathBuf,
    len: u64,
    mtime_ms: i64,
    /// Index origin (enabled side), or `None` for a disabled mod.
    origin: Option<u32>,
    disabled: Option<(String, Option<u32>)>,
    /// The copy the VFS shows (the last provider of its name).
    winner: bool,
    /// The origin whose copy wins this name.
    winner_origin: Option<u32>,
}

fn mtime_ms(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// What a row's file is.
#[derive(Debug, Clone)]
enum Read {
    Bsa(Arc<BsaDirectory>),
    Ba2 { version: u32, files: u32 },
    Bad(String),
}

/// The directory of an archive through the cache, or what it is instead.
fn read_one(path: &Path, len: u64, mtime: i64, cache: &DirCache) -> Read {
    let hit = cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(path)
        .filter(|(l, t, _)| *l == len && *t == mtime)
        .map(|(_, _, d)| d.clone());
    if let Some(d) = hit {
        return Read::Bsa(d);
    }
    let mut head = [0u8; 24];
    let got = std::fs::File::open(path).and_then(|mut f| {
        use std::io::Read as _;
        let mut n = 0;
        while n < head.len() {
            let k = f.read(&mut head[n..])?;
            if k == 0 {
                break;
            }
            n += k;
        }
        Ok(n)
    });
    let n = match got {
        Ok(n) => n,
        Err(e) if matches!(e.raw_os_error(), Some(32) | Some(33)) => {
            return Read::Bad("Архив не прочитан: файл занят другой программой".into());
        }
        Err(e) => return Read::Bad(format!("Архив не прочитан: {e}")),
    };
    match archive_kind(&head[..n]) {
        ArchiveKind::Ba2 { version, files, .. } => Read::Ba2 { version, files },
        ArchiveKind::Bsa { .. } => match BsaDirectory::read(path) {
            Ok(d) => {
                let d = Arc::new(d);
                cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(path.to_path_buf(), (len, mtime, d.clone()));
                Read::Bsa(d)
            }
            Err(e) => Read::Bad(format!("Архив повреждён: {e}")),
        },
        ArchiveKind::Other => Read::Bad("Это не архив BSA или BA2 (файл повреждён или переименован)".into()),
    }
}

/// Builds the rows (see the module docs). `check_of(path, size, time)` gives a row its check
/// summary.
pub(crate) fn build(
    input: &ListInput,
    cache: &DirCache,
    facts_cache: &FactsCache,
    check_of: &dyn Fn(&Path, u64, i64) -> Option<ArchiveCheckSummary>,
) -> (Vec<ArchiveRow>, Vec<Item>) {
    let ix = input.index;
    let origins = ix.origins();
    // 1. Every copy at the Data roots of the enabled side.
    let mut cands: Vec<Cand> = Vec::new();
    for f in 0..ix.file_count() as u32 {
        if ix.file_parent(f) != 0 || !is_archive(ix.file_name(f)) {
            continue;
        }
        let name = ix.file_name(f).to_string();
        let providers = ix.file_providers(f);
        let metas = ix.file_metas(f);
        let winner = providers.last().copied();
        for (k, &o) in providers.iter().enumerate() {
            let Some(origin) = origins.get(o as usize) else { continue };
            let meta = metas.get(k).copied().unwrap_or_default();
            cands.push(Cand {
                name: name.clone(),
                path: origin.path.join(&name),
                len: meta.size,
                mtime_ms: meta.mtime_ms,
                origin: Some(o),
                disabled: None,
                winner: Some(o) == winner,
                winner_origin: winner,
            });
        }
    }
    // 2. The roots of the disabled mods.
    let disabled: Vec<Vec<Cand>> = input
        .disabled
        .par_iter()
        .map(|(mod_name, dir, id)| {
            let mut out = Vec::new();
            let Ok(rd) = std::fs::read_dir(dir) else { return out };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !is_archive(&name) || !e.file_type().is_ok_and(|t| t.is_file()) {
                    continue;
                }
                let Ok(m) = e.metadata() else { continue };
                out.push(Cand {
                    name,
                    path: e.path(),
                    len: m.len(),
                    mtime_ms: mtime_ms(&m),
                    origin: None,
                    disabled: Some((mod_name.clone(), *id)),
                    winner: false,
                    winner_origin: None,
                });
            }
            out
        })
        .collect();
    cands.extend(disabled.into_iter().flatten());

    // 3. The plan's archives (already read by the archive layer) and the rest.
    let tree = input.tree;
    let in_tree: HashMap<String, u32> = tree
        .archives
        .iter()
        .enumerate()
        .map(|(i, a)| (fold_case(&a.path.to_string_lossy()).into_owned(), i as u32))
        .collect();
    let reads: Vec<(Option<u32>, Read)> = cands
        .par_iter()
        .map(|c| {
            let ti = if c.winner {
                in_tree.get(fold_case(&c.path.to_string_lossy()).as_ref()).copied()
            } else {
                None
            };
            let from_tree = ti.and_then(|i| tree.archives.get(i as usize)).and_then(|a| a.dir.clone());
            let r = match from_tree {
                Some(d) => Read::Bsa(d),
                None => read_one(&c.path, c.len, c.mtime_ms, cache),
            };
            (ti, r)
        })
        .collect();

    // 4. Entries a loose file hides, per loaded archive.
    let mut hidden = vec![0u32; tree.archives.len()];
    for f in 0..tree.loose_files() as u32 {
        if tree.loose(f).0.is_empty() {
            continue;
        }
        for r in tree.arch(f) {
            if let Some(h) = hidden.get_mut(r.archive as usize) {
                *h += 1;
            }
        }
    }

    // 5. Rows.
    let origin_label = |o: u32| -> (String, Option<u32>, OriginKind, Option<String>) {
        match origins.get(o as usize) {
            Some(x) if x.kind == OriginKind::GameData => ("Файлы игры (Data)".into(), None, x.kind, None),
            Some(x) if x.kind == OriginKind::Overwrite => ("Overwrite".into(), None, x.kind, None),
            Some(x) => (
                x.name.clone(),
                input.origin_mod.get(o as usize).copied().flatten(),
                x.kind,
                Some(x.name.clone()),
            ),
            None => (String::new(), None, OriginKind::Mod, None),
        }
    };
    let mut rows: Vec<(ArchiveRow, Item)> = Vec::with_capacity(cands.len());
    for (c, (ti, read)) in cands.iter().zip(reads) {
        let (origin, mod_id, kind, mod_name) = match (&c.disabled, c.origin) {
            (Some((n, id)), _) => (n.clone(), *id, OriginKind::Mod, Some(n.clone())),
            (None, Some(o)) => origin_label(o),
            (None, None) => (String::new(), None, OriginKind::Mod, None),
        };
        let mut row = ArchiveRow {
            id: String::new(),
            name: c.name.clone(),
            mod_id,
            origin,
            state: ArchiveState::NotLoaded,
            loaded_by: None,
            load_order: None,
            shadowed_by: None,
            format: ArchiveFormat::Bsa,
            version: None,
            compressed: false,
            embed_names: false,
            files: 0,
            folders: 0,
            size_bytes: c.len,
            shared_entries: 0,
            scripts: 0,
            hidden_by_loose: None,
            problem: None,
            check: None,
        };
        let mut dir = None;
        let mut other_game: Option<String> = None;
        match read {
            Read::Bsa(d) => {
                row.version = Some(d.version);
                row.compressed = d.flags & FLAG_COMPRESSED != 0;
                row.embed_names = d.embeds_names();
                let facts = {
                    let mut fc = facts_cache.lock().unwrap_or_else(|e| e.into_inner());
                    match fc.get(&c.path).filter(|(l, t, _)| *l == c.len && *t == c.mtime_ms) {
                        Some((_, _, f)) => *f,
                        None => {
                            let f = facts_of(&d);
                            fc.insert(c.path.clone(), (c.len, c.mtime_ms, f));
                            f
                        }
                    }
                };
                row.files = facts.files;
                row.folders = facts.folders;
                row.shared_entries = facts.shared;
                row.scripts = facts.scripts;
                match d.version {
                    104 => other_game = Some("Архив Skyrim 2011 (версия 104): Skyrim SE может на нём вылететь. Его можно распаковать".into()),
                    103 => other_game = Some("Архив Oblivion (версия 103): Skyrim SE его не читает. Его можно распаковать".into()),
                    _ => {}
                }
                dir = Some(d);
            }
            Read::Ba2 { version, files } => {
                row.format = ArchiveFormat::Ba2;
                row.version = Some(version);
                row.files = files;
                other_game = Some("Архив Fallout 4/Starfield (BA2). Skyrim SE такие не загружает".into());
            }
            Read::Bad(why) => {
                if c.name.to_ascii_lowercase().ends_with(".ba2") {
                    row.format = ArchiveFormat::Ba2;
                }
                row.problem = Some(why);
            }
        }
        // State: the format first, then where the copy is.
        let loaded_by = ti.and_then(|i| tree.archives.get(i as usize)).map(|a| a.loaded_by.clone());
        if let Some(why) = other_game {
            row.state = ArchiveState::OtherGame;
            row.problem = Some(why);
        } else if c.disabled.is_some() {
            row.state = ArchiveState::DisabledMod;
        } else if !c.winner {
            row.state = ArchiveState::Shadowed;
            row.shadowed_by = c.winner_origin.map(|o| origin_label(o).0);
        } else if let Some(by) = loaded_by {
            // The game loads it (a broken one too: `problem` says why it will fail).
            row.state = ArchiveState::Loaded;
            row.loaded_by = by;
            row.hidden_by_loose = ti.filter(|_| dir.is_some()).and_then(|i| hidden.get(i as usize).copied());
        } else if row.problem.is_none() {
            row.state = ArchiveState::NotLoaded;
            row.problem = Some(not_loaded_reason(&c.name, input.ini_names, input.plugins));
        }
        row.check = (row.format == ArchiveFormat::Bsa)
            .then(|| check_of(&c.path, c.len, c.mtime_ms))
            .flatten();
        rows.push((
            row,
            Item {
                name: c.name.clone(),
                path: c.path.clone(),
                len: c.len,
                mtime_ms: c.mtime_ms,
                dir,
                tree_index: ti,
                mod_name,
                kind,
            },
        ));
    }
    // Loaded in load order, then the rest by name (then where it is).
    rows.sort_by(|(a, ai), (b, bi)| {
        let la = (a.state == ArchiveState::Loaded).then_some(ai.tree_index).flatten();
        let lb = (b.state == ArchiveState::Loaded).then_some(bi.tree_index).flatten();
        match (la, lb) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => cmp_fold(&a.name, &b.name).then_with(|| cmp_fold(&a.origin, &b.origin)),
        }
    });
    let mut order = 0u32;
    let (rows, items): (Vec<ArchiveRow>, Vec<Item>) = rows
        .into_iter()
        .enumerate()
        .map(|(n, (mut r, i))| {
            r.id = format!("{}.{n}", input.generation);
            if r.state == ArchiveState::Loaded {
                order += 1;
                r.load_order = Some(order);
            }
            (r, i)
        })
        .unzip();
    (rows, items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_suffixes_and_reasons() {
        assert_eq!(without_language("Skyrim - Voices_en0.bsa"), "skyrim - voices");
        assert_eq!(without_language("Skyrim - Voices_ru0.bsa"), "skyrim - voices");
        assert_eq!(without_language("UHDAP - en1.bsa"), "uhdap - en1");
        assert_eq!(without_language("my_mod.bsa"), "my_mod");
        let ini = vec!["Skyrim - Voices_ru0.bsa".to_string(), "Skyrim - Misc.bsa".to_string()];
        let plugins = vec![("Glorious.esp".to_string(), false), ("Other.esm".to_string(), true)];
        assert_eq!(
            not_loaded_reason("Skyrim - Voices_en0.bsa", &ini, &plugins),
            "Не загружается: список архивов в INI называет «Skyrim - Voices_ru0.bsa» вместо него"
        );
        assert_eq!(
            not_loaded_reason("Glorious - Textures.bsa", &ini, &plugins),
            "Не загружается: плагин «Glorious.esp» выключен"
        );
        assert_eq!(
            not_loaded_reason("MarketplaceTextures.bsa", &ini, &plugins),
            "Не загружается: нет включённого плагина «MarketplaceTextures.esp»"
        );
    }
}
