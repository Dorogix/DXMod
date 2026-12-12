//! Condition view: makes LOOT's file conditions see the virtual Data folder without a VFS.
//!
//! libloot evaluates `file()`, `checksum()`, `many()`, `is_master()`, ... with
//! loot-condition-interpreter, which looks a path up in each "additional data path" in turn
//! and then in the game's `Data`. Passing the ~3500 enabled mod folders (overwrite first,
//! then by descending priority) would be exact for literal paths but slow (two `stat`s per
//! folder for every missing plugin), and regex conditions (`many()`, `file("dir/re.*")`)
//! would be wrong: the interpreter gives up as soon as one folder lacks the directory.
//!
//! Instead, before evaluating, we collect the paths the conditions mention, list only their
//! folders in every origin (game Data, enabled mods, overwrite; in parallel), resolve each
//! entry to its winning copy like MO2/usvfs, and mirror exactly those entries into one
//! scratch folder that becomes the first (usually the only) additional data path:
//! - existence checks (`file`, `readable`, regex matches): an empty placeholder (a folder
//!   for folders);
//! - plugins: a copy of the plugin's TES4 header record, so `is_master()`,
//!   `description_contains()` and `version()` (read from the loaded plugin data) are exact;
//! - content checks (`checksum` of a plugin that is not fully loaded, `file_size`,
//!   `product_version`, `version` of a DLL, `is_executable`): a copy when the file is at most
//!   8 MiB, otherwise the winning mod folder is appended after the scratch folder (it cannot
//!   be shadowed by a higher-priority copy, which by definition does not exist).
//!
//! Plugins named by `active()`/`many_active()` that are enabled also get a header copy there:
//! libloadorder then finds them in this one folder when it reads the scratch `plugins.txt`
//! (looking each of 3700 names up in 3400 mod folders took 12 s).
//!
//! Paths outside Data (`../SkyrimSE.exe`) fall through to the real game folder, unless
//! [`map_root`] mirrored them: builds that deploy SKSE, ENB or preloaders Root Builder style keep
//! those files in enabled mods' `Root\` folders, which the game folder only gets at launch.
//! libloot joins `../x` to every additional data path before the game's Data, so a copy of the
//! winning `Root\x` in the overlay's parent folder is what LOOT sees after the deployment.
//! Nothing in the instance is written; the scratch folder lives under the DXMod data folder.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use doryx_core::text::fold_case;
use doryx_core::vfs::{Origin, OriginKind};
use doryx_core::walk::WalkOptions;
use plugins_rayon::prelude::*;

use super::items::has_plugin_extension;

/// Files up to this size are copied into the view when their content matters.
const COPY_MAX: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Func {
    File,
    Readable,
    IsExecutable,
    Many,
    IsMaster,
    Checksum,
    Version,
    ProductVersion,
    FilenameVersion,
    DescriptionContains,
    FileSize,
    /// `active("x.esp")` or `active("regex")`: the active-plugin list, not files.
    Active,
    ManyActive,
}

impl Func {
    fn from_name(name: &str) -> Option<Func> {
        Some(match name {
            "file" => Func::File,
            "readable" => Func::Readable,
            "is_executable" => Func::IsExecutable,
            "many" => Func::Many,
            "is_master" => Func::IsMaster,
            "checksum" => Func::Checksum,
            "version" => Func::Version,
            "product_version" => Func::ProductVersion,
            "filename_version" => Func::FilenameVersion,
            "description_contains" => Func::DescriptionContains,
            "file_size" => Func::FileSize,
            "active" => Func::Active,
            "many_active" => Func::ManyActive,
            _ => return None,
        })
    }
}

/// A path argument of a condition function.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct PathRef {
    pub func: Func,
    pub path: String,
}

/// Collects the path (or plugin name) arguments of the functions in a LOOT condition string.
pub(crate) fn extract(condition: &str, out: &mut Vec<PathRef>) {
    let mut from = 0;
    while let Some(p) = condition[from..].find("(\"") {
        let open = from + p;
        let start = condition[..open]
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map_or(0, |k| k + 1);
        let arg_start = open + 2;
        let Some(len) = condition[arg_start..].find('"') else { break };
        if let Some(func) = Func::from_name(&condition[start..open]) {
            out.push(PathRef { func, path: condition[arg_start..arg_start + len].to_owned() });
        }
        from = arg_start + len + 1;
    }
}

/// LOOT treats a path as "folder + regex file name" when it contains one of these
/// (`loot-condition-interpreter`, `INVALID_NON_REGEX_PATH_CHARS`).
pub(crate) fn is_regex_path(func: Func, path: &str) -> bool {
    matches!(func, Func::Many | Func::FilenameVersion | Func::ManyActive)
        || path.contains([':', '*', '?', '<', '>', '|', '\\'])
}

/// Splits `a/b/c` into (`a/b` folded, `c`). `None` for paths that leave Data.
fn split(path: &str) -> Option<(String, &str)> {
    let path = path.trim_start_matches("./");
    if path.is_empty() || path.starts_with('/') {
        return None;
    }
    let (dir, name) = match path.rfind('/') {
        Some(k) => (&path[..k], &path[k + 1..]),
        None => ("", path),
    };
    if name.is_empty() || dir.split(['/', '\\']).any(|c| c == ".." || c == "." || c.contains(':')) {
        return None;
    }
    Some((fold_case(&dir.replace('\\', "/")).into_owned(), name))
}

/// Diagnostics of one view (printed by the real-build test).
#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub(crate) struct ViewStats {
    /// Distinct path arguments.
    pub refs: usize,
    /// Folders listed in every origin.
    pub dirs: usize,
    /// Origins scanned.
    pub origins: usize,
    /// Entries mirrored as placeholders / header copies.
    pub placeholders: usize,
    /// Small files copied for content checks.
    pub copies: usize,
    /// Mod folders appended for big content checks.
    pub real_dirs: usize,
    pub ms: f64,
}

pub(crate) struct View {
    /// Additional data paths for libloot, in lookup order.
    pub data_paths: Vec<PathBuf>,
    pub stats: ViewStats,
}

#[derive(Debug, Clone)]
struct Entry {
    origin: usize,
    name: String,
    is_dir: bool,
}

#[derive(Default)]
struct Need {
    content: bool,
}

/// Builds the view in `overlay` (recreated). `crc_cached` = folded names of fully loaded
/// plugins (libloot answers `checksum()` for them from its cache); `active` = enabled plugins
/// with the path of their winning copy.
pub(crate) fn build(
    origins: &[Origin],
    walk: &WalkOptions,
    refs: &[PathRef],
    crc_cached: &HashSet<String>,
    active: &[(String, PathBuf)],
    overlay: &Path,
) -> Result<View, String> {
    let start = Instant::now();
    let refs: Vec<&PathRef> = {
        let mut seen = HashSet::new();
        refs.iter().filter(|r| seen.insert(*r)).collect()
    };

    // 1. What to resolve: literal (dir, folded name) with their needs; regex (dir, regex).
    let mut dirs: Vec<String> = Vec::new();
    let mut dir_idx: HashMap<String, u32> = HashMap::new();
    let mut intern = |d: String, dirs: &mut Vec<String>| -> u32 {
        *dir_idx.entry(d.clone()).or_insert_with(|| {
            dirs.push(d);
            (dirs.len() - 1) as u32
        })
    };
    let mut literal: HashMap<(u32, String), Need> = HashMap::new();
    let mut regexes: Vec<(u32, plugins_regex::Regex)> = Vec::new();
    let mut active_refs: Vec<&PathRef> = Vec::new();
    for r in &refs {
        if matches!(r.func, Func::Active | Func::ManyActive) {
            active_refs.push(r);
            continue;
        }
        let Some((dir, name)) = split(&r.path) else { continue };
        let d = intern(dir, &mut dirs);
        if is_regex_path(r.func, &r.path) {
            let re = plugins_regex::RegexBuilder::new(&format!("^(?:{name})$"))
                .case_insensitive(true)
                .build();
            if let Ok(re) = re {
                regexes.push((d, re));
            }
            continue;
        }
        let folded = fold_case(name).into_owned();
        let plugin = has_plugin_extension(name);
        let content = match r.func {
            Func::Checksum => !(plugin && dirs[d as usize].is_empty() && crc_cached.contains(&folded)),
            Func::FileSize | Func::ProductVersion | Func::IsExecutable => true,
            Func::Version | Func::IsMaster | Func::DescriptionContains => !plugin,
            _ => false,
        };
        literal.entry((d, folded)).or_default().content |= content;
    }

    // 2. List those folders in every origin (parallel) and keep the winner per entry.
    let listings: Vec<Vec<(u32, String, bool)>> = origins
        .par_iter()
        .map(|o| {
            let mut out = Vec::new();
            for (di, d) in dirs.iter().enumerate() {
                let path = if d.is_empty() { o.path.clone() } else { o.path.join(d) };
                let Ok(rd) = fs::read_dir(&path) else { continue };
                for e in rd.flatten() {
                    let Ok(ft) = e.file_type() else { continue };
                    let name = e.file_name().to_string_lossy().into_owned();
                    let folded = fold_case(&name);
                    let is_dir = ft.is_dir() || (ft.is_symlink() && e.path().is_dir());
                    let skip = if is_dir {
                        walk.skip_directories.iter().any(|s| s == folded.as_ref())
                    } else {
                        walk.skip_file_suffixes.iter().any(|s| folded.ends_with(s.as_str()))
                    };
                    if !skip {
                        out.push((di as u32, name, is_dir));
                    }
                }
            }
            out
        })
        .collect();
    let mut merged: HashMap<(u32, String), Entry> = HashMap::new();
    for (origin, list) in listings.into_iter().enumerate() {
        for (d, name, is_dir) in list {
            merged.insert((d, fold_case(&name).into_owned()), Entry { origin, name, is_dir });
        }
    }

    // 3. Entries to mirror: referenced literals that exist + regex matches.
    let mut wanted: HashMap<(u32, String), bool> = HashMap::new(); // -> needs content
    for (key, need) in &literal {
        if merged.contains_key(key) {
            wanted.insert(key.clone(), need.content);
        }
    }
    for (key, e) in &merged {
        if regexes.iter().any(|(d, re)| *d == key.0 && re.is_match(&e.name)) {
            wanted.entry(key.clone()).or_insert(false);
        }
    }

    // 4. Write the scratch folder.
    match fs::remove_dir_all(overlay) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("не удалось очистить «{}»: {e}", overlay.display())),
    }
    fs::create_dir_all(overlay)
        .map_err(|e| format!("не удалось создать «{}»: {e}", overlay.display()))?;
    let mut stats = ViewStats {
        refs: refs.len(),
        dirs: dirs.len(),
        origins: origins.len(),
        ..ViewStats::default()
    };
    let mut real: Vec<usize> = Vec::new();
    // Root entries that must stay real (big content checks): no header copy over them.
    let mut keep_real: HashSet<String> = HashSet::new();
    for (key, content) in &wanted {
        let e = &merged[key];
        let dir = &dirs[key.0 as usize];
        let rel_dir = overlay.join(dir);
        let target = rel_dir.join(&e.name);
        let source = origins[e.origin].path.join(dir).join(&e.name);
        let io = |r: std::io::Result<()>| {
            r.map_err(|err| format!("не удалось подготовить «{}»: {err}", target.display()))
        };
        if e.is_dir {
            io(fs::create_dir_all(&target))?;
            stats.placeholders += 1;
            continue;
        }
        io(fs::create_dir_all(&rel_dir))?;
        if *content {
            let size = fs::metadata(&source).map(|m| m.len()).unwrap_or(u64::MAX);
            if size <= COPY_MAX {
                io(fs::copy(&source, &target).map(|_| ()))?;
                stats.copies += 1;
            } else {
                if dirs[key.0 as usize].is_empty() {
                    keep_real.insert(key.1.clone());
                }
                if origins[e.origin].kind != OriginKind::GameData {
                    real.push(e.origin);
                }
            }
            continue;
        }
        let data = if has_plugin_extension(&e.name) {
            header_record(&source).unwrap_or_default()
        } else {
            Vec::new()
        };
        io(fs::write(&target, data))?;
        stats.placeholders += 1;
    }
    // 5. Enabled plugins named by active()/many_active(): header copies for libloadorder.
    let mut active_regexes = Vec::new();
    let mut active_names: HashSet<String> = HashSet::new();
    for r in &active_refs {
        if is_regex_path(r.func, &r.path) {
            let re = plugins_regex::RegexBuilder::new(&format!("^(?:{})$", r.path))
                .case_insensitive(true)
                .build();
            active_regexes.extend(re.ok());
        } else {
            active_names.insert(fold_case(&r.path).into_owned());
        }
    }
    for (name, source) in active {
        let folded = fold_case(name);
        let named = active_names.contains(folded.as_ref())
            || active_regexes.iter().any(|re| re.is_match(name));
        if !named || keep_real.contains(folded.as_ref()) {
            continue;
        }
        let target = overlay.join(name);
        if target.exists() {
            continue;
        }
        let data = header_record(source).unwrap_or_default();
        fs::write(&target, data)
            .map_err(|err| format!("не удалось подготовить «{}»: {err}", target.display()))?;
        stats.placeholders += 1;
    }

    real.sort_unstable_by(|a, b| b.cmp(a));
    real.dedup();
    stats.real_dirs = real.len();
    let mut data_paths = vec![overlay.to_path_buf()];
    data_paths.extend(real.into_iter().map(|o| origins[o].path.clone()));
    stats.ms = start.elapsed().as_secs_f64() * 1000.0;
    Ok(View { data_paths, stats })
}

/// What [`map_root`] did.
#[derive(Debug, Clone, Default)]
pub(crate) struct RootStats {
    /// Distinct `../` paths (literal or regex) the conditions name.
    pub refs: usize,
    /// Mirrored entries: (`../` path as written in the overlay's parent, source file).
    pub mapped: Vec<(String, PathBuf)>,
    /// Content checks of files bigger than the copy limit: left to the real game folder.
    pub too_big: usize,
}

/// Session folders next to the overlay that a `../` path must never touch.
const RESERVED: [&str; 2] = ["view", "local"];

/// The part of a `../x` path below the game folder: `("dir/sub" folded, name)`. `None` for
/// paths that do not leave Data exactly one level, or that climb further.
fn split_parent(path: &str) -> Option<(String, &str)> {
    let rest = path.strip_prefix("../")?;
    let (dir, name) = match rest.rfind('/') {
        Some(k) => (&rest[..k], &rest[k + 1..]),
        None => ("", rest),
    };
    if name.is_empty() || rest.starts_with('/') {
        return None;
    }
    let comps: Vec<&str> = if dir.is_empty() { Vec::new() } else { dir.split('/').collect() };
    if comps.iter().any(|c| c.is_empty() || *c == ".." || *c == "." || c.contains(':')) {
        return None;
    }
    let first = comps.first().copied().unwrap_or(name);
    if RESERVED.iter().any(|r| fold_case(first) == *r) {
        return None;
    }
    Some((fold_case(dir).into_owned(), name))
}

/// Root Builder deployment for the conditions' `../` paths: the winning entry of `roots`
/// (`Root\` folders, highest priority first, e.g. `overwrite\Root` then enabled mods by
/// descending priority) is mirrored into `parent` (the folder holding the overlay), where
/// libloot looks before the real game folder. Existence checks get an empty placeholder (a
/// folder for folders); content checks (`checksum`, `version`, `file_size`, ...) a copy of at
/// most [`COPY_MAX`] bytes (bigger ones keep the game folder's answer). Regex names are matched
/// in every root folder. Paths no root has are left alone.
pub(crate) fn map_root(refs: &[PathRef], roots: &[PathBuf], parent: &Path) -> Result<RootStats, String> {
    let mut stats = RootStats::default();
    if roots.is_empty() {
        return Ok(stats);
    }
    // (dir, folded name) -> needs content; regexes per dir.
    let mut literal: Vec<((String, String), String, bool)> = Vec::new();
    let mut regexes: Vec<(String, plugins_regex::Regex)> = Vec::new();
    let mut seen = HashSet::new();
    for r in refs {
        if matches!(r.func, Func::Active | Func::ManyActive) || !seen.insert((r.func, r.path.as_str())) {
            continue;
        }
        let Some((dir, name)) = split_parent(&r.path) else { continue };
        if is_regex_path(r.func, &r.path) {
            let re = plugins_regex::RegexBuilder::new(&format!("^(?:{name})$")).case_insensitive(true).build();
            if let Ok(re) = re {
                regexes.push((dir, re));
            }
            continue;
        }
        let plugin = has_plugin_extension(name);
        let content = match r.func {
            Func::Checksum | Func::FileSize | Func::ProductVersion | Func::IsExecutable => true,
            Func::Version | Func::IsMaster | Func::DescriptionContains => !plugin,
            _ => false,
        };
        let key = (dir, fold_case(name).into_owned());
        match literal.iter_mut().find(|(k, _, _)| *k == key) {
            Some(e) => e.2 |= content,
            None => literal.push((key, name.to_owned(), content)),
        }
    }
    stats.refs = literal.len() + regexes.len();
    let io = |target: &Path, r: std::io::Result<()>| {
        r.map_err(|err| format!("не удалось подготовить «{}»: {err}", target.display()))
    };
    let mut done: HashSet<(String, String)> = HashSet::new();
    for ((dir, folded), name, content) in &literal {
        let rel = if dir.is_empty() { name.clone() } else { format!("{dir}/{name}") };
        let Some(source) = roots.iter().map(|r| r.join(&rel)).find(|p| p.exists()) else { continue };
        let target = parent.join(&rel);
        if source.is_dir() {
            io(&target, fs::create_dir_all(&target))?;
        } else {
            if let Some(d) = target.parent() {
                io(&target, fs::create_dir_all(d))?;
            }
            if *content {
                let size = fs::metadata(&source).map(|m| m.len()).unwrap_or(u64::MAX);
                if size > COPY_MAX {
                    stats.too_big += 1;
                    continue;
                }
                io(&target, fs::copy(&source, &target).map(|_| ()))?;
            } else {
                io(&target, fs::write(&target, b""))?;
            }
        }
        done.insert((dir.clone(), folded.clone()));
        stats.mapped.push((format!("../{rel}"), source));
    }
    for (dir, re) in &regexes {
        for root in roots {
            let Ok(rd) = fs::read_dir(if dir.is_empty() { root.clone() } else { root.join(dir) }) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !re.is_match(&name) || !done.insert((dir.clone(), fold_case(&name).into_owned())) {
                    continue;
                }
                let rel = if dir.is_empty() { name.clone() } else { format!("{dir}/{name}") };
                let target = parent.join(&rel);
                if e.path().is_dir() {
                    io(&target, fs::create_dir_all(&target))?;
                } else {
                    if let Some(d) = target.parent() {
                        io(&target, fs::create_dir_all(d))?;
                    }
                    if !target.exists() {
                        io(&target, fs::write(&target, b""))?;
                    }
                }
                stats.mapped.push((format!("../{rel}"), e.path()));
            }
        }
    }
    Ok(stats)
}

/// The TES4 header record of a plugin (a valid header-only plugin).
fn header_record(path: &Path) -> Option<Vec<u8>> {
    let mut f = fs::File::open(path).ok()?;
    let mut head = [0u8; 24];
    f.read_exact(&mut head).ok()?;
    if &head[..4] != b"TES4" {
        return None;
    }
    let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if size > 16 * 1024 * 1024 {
        return None;
    }
    let mut out = head.to_vec();
    out.resize(24 + size, 0);
    f.read_exact(&mut out[24..]).ok()?;
    Some(out)
}
