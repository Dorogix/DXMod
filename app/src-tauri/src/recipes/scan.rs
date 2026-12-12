//! «Рецепты», stage B: what the export knows about a profile before any option is applied — every
//! mod with its class, Nexus page and file, size, the day its folder appeared, the files edited
//! after that, the foreign copies inside it, its recorded FOMOD choices — plus the profile's
//! plugin lists. Read-only; built once per state of the build ([`key`]) and kept by the caller,
//! so a plan with other options answers from memory.
//!
//! - **Nexus**: the installed-mod page ([`crate::nexus::installed_page_id`]: the raw `modid` is
//!   sometimes wrong). File id: `meta.ini` `[installedFiles]` of that page (the newest when there
//!   are several), else the download's `.meta` in the downloads folder (when it names the same
//!   page), else none; archive name = `installationFile` (file name only); version = `version`.
//! - **DXMod-made**: «DXMod - …» folders.
//! - **Generated**: «Автоперегенерация» output mods of the open profile, the research probe's
//!   folder-name rules (output, LodGen, Grass Cache, BodySlide …; a tool's name alone only with
//!   «output») and generator plugins ([`doryx_sort::generated::is_generator_output`]).
//! - **Game**: only the game's own files at the mod's root — Creation Club / Anniversary Edition
//!   plugins and archives (`Skyrim.ccc`, `cc<xxx>sse<nnn>-…`), `_ResourcePack`, the official
//!   masters — and nothing in subfolders.
//! - **Other site / unknown**: no page; a web address in `meta.ini` `url`, or none.
//! - **Day**: the local day of the folder's creation time. **Edited**: files (not `meta.ini`)
//!   written more than an hour after the folder appeared (archives keep their files' times).
//! - **Foreign copies**: files of a mod that may be bundled byte-equal to a file of a mod with a
//!   Nexus page ([`super::copies`]).
//! - **FOMOD**: the recorded choices of the folder while `meta.ini` names the same archive.
//!
//! A mod folder's walk is reused while the times of the folder and of its `meta.ini` stay (a
//! change deep inside a folder that leaves its top level alone is seen at the next change of the
//! folder); an export walks every folder again.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{Instance, ModEntry, ModKind};
use rayon::prelude::*;

use super::fomod_choices::{self, FomodRecord};
use crate::api::{RecipeFileIdFrom, RecipeForeignCopies, RecipeModClass, RecipeNexus};
use crate::recovery::instance_data_dir;

/// FILETIME ticks in an hour.
const HOUR: u64 = 3600 * 10_000_000;
/// FILETIME of the Unix epoch.
const EPOCH_FILETIME: u64 = 116_444_736_000_000_000;
/// Edited files kept per mod (the count is exact).
const EDITED_KEEP: usize = 1000;
/// The profile files a plan depends on.
pub const PROFILE_FILES: [&str; 8] = [
    "modlist.txt",
    "plugins.txt",
    "loadorder.txt",
    "lockedorder.txt",
    "settings.ini",
    "Skyrim.ini",
    "SkyrimPrefs.ini",
    "SkyrimCustom.ini",
];
/// The profile INIs a recipe can carry.
pub const PROFILE_INIS: [&str; 3] = ["Skyrim.ini", "SkyrimPrefs.ini", "SkyrimCustom.ini"];
/// The Creation Club content every Skyrim SE has (no Anniversary Edition needed).
const FREE_CC: [&str; 4] = [
    "ccbgssse001-fish.esm",
    "ccqdrsse001-survivalmode.esl",
    "ccbgssse037-curios.esl",
    "ccbgssse025-advdsgs.esm",
];
/// DXMod-made mods and what makes them again.
const DXMOD_PREFIX: &str = "DXMod - ";

/// What the walk of one mod folder found.
#[derive(Debug, Clone, Default)]
pub struct ModFacts {
    pub bytes: u64,
    pub files: u64,
    /// Files directly in the folder (names).
    pub root_files: Vec<String>,
    /// Files in subfolders.
    pub nested_files: u64,
    /// Edited files (relative paths, `\`), sorted; at most [`EDITED_KEEP`].
    pub edited: Vec<String>,
    pub edited_count: u64,
    /// Creation time of the folder (FILETIME), 0 when unknown.
    pub created: u64,
}

/// One mod-list entry of the scan (separators included, the game's own entries and backups left
/// out), in priority order.
#[derive(Debug, Clone)]
pub struct ScanMod {
    pub name: String,
    pub separator: bool,
    pub priority: u32,
    /// The separator above it on the «Моды» screen (display name).
    pub section: Option<String>,
    pub enabled: bool,
    /// The class before the scope (never `Base`); `Unknown` for a separator.
    pub class: RecipeModClass,
    /// A generator output: the tool that makes it again.
    pub tool: Option<String>,
    /// … judged by the folder's name only (no «Автоперегенерация» output, no generator plugin).
    pub guessed: bool,
    /// A DXMod-made mod: the feature that makes it again.
    pub feature: Option<String>,
    /// The game's own content: what the player needs (`anniversary-edition` / `base-game`).
    pub needs: Option<&'static str>,
    pub nexus: Option<RecipeNexus>,
    /// File ids of the page in `[installedFiles]` (several: the newest is in `nexus`).
    pub page_files: usize,
    pub url: Option<String>,
    /// The archive's name (`installationFile`) and its size when it is in the downloads folder.
    pub archive: Option<String>,
    pub archive_size: Option<u64>,
    pub version: Option<String>,
    /// ISO (local) and the local day `YYYY-MM-DD` of the folder's creation.
    pub installed_at: Option<String>,
    pub day: Option<String>,
    pub facts: Arc<ModFacts>,
    pub fomod: Option<FomodRecord>,
    /// Copies of Nexus mods' files by the dedup index, and the paths it counted.
    pub foreign: Option<RecipeForeignCopies>,
    pub foreign_paths: HashSet<u64>,
    /// Plugins at the folder's root.
    pub plugins: Vec<String>,
}

impl ScanMod {
    pub fn is_mod(&self) -> bool {
        !self.separator
    }

    /// `bundle` is among its choices: another site's mod, an unknown one, a guessed generator output.
    pub fn may_be_bundled(&self) -> bool {
        self.is_mod()
            && (matches!(self.class, RecipeModClass::OtherSite | RecipeModClass::Unknown) || self.guessed)
    }
}

/// A profile as the export sees it.
#[derive(Debug)]
pub struct Scan {
    pub key: u64,
    pub profile: String,
    pub profile_dir: PathBuf,
    pub mods_dir: PathBuf,
    pub overwrite_dir: PathBuf,
    pub mods: Vec<ScanMod>,
    /// `plugins.txt` (name, active), `loadorder.txt`, `lockedorder.txt`.
    pub plugins_txt: Vec<(String, bool)>,
    pub loadorder: Option<Vec<String>>,
    pub locked: Vec<(String, u32)>,
    /// Plugins in the game's Data folder (folded).
    pub data_plugins: HashSet<String>,
    pub local_saves: Option<bool>,
    pub local_settings: Option<bool>,
    pub archive_invalidation: Option<bool>,
    pub runtime: Option<String>,
    pub needs_anniversary: bool,
    /// Mod folders per local day, the most first (ties: the earlier day).
    pub days: Vec<(String, usize)>,
    pub detected_base_day: Option<String>,
    pub overwrite_bytes: u64,
    pub overwrite_files: u64,
    /// The profile INIs that exist (as spelled in [`PROFILE_INIS`]).
    pub inis: Vec<String>,
    /// … of them, those with a path of a Windows user folder inside, and where: «[Section] key».
    pub personal_inis: Vec<(String, Vec<String>)>,
    /// The dedup index was read; the files it holds of the mods that matter for copies.
    pub dedup_index: bool,
    pub indexed: HashSet<u64>,
    /// The copies found by place so far ([`super::copies`]).
    pub place_cache: super::copies::PlaceCache,
}

/// What a scan needs from the session.
pub struct ScanInput {
    pub instance: Arc<Instance>,
    /// The profile as its folder spells it.
    pub profile: String,
    /// The game's version (`1.6.1170`).
    pub runtime: Option<String>,
    /// «Автоперегенерация» outputs of the open profile: folded mod name → tool id.
    pub regen: HashMap<String, &'static str>,
}

/// The times of one entry of the mods folder and the stamp of its `meta.ini` (size and write
/// time, zeros when there is none).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FolderStamp {
    pub created: u64,
    pub written: u64,
    pub meta_len: u64,
    pub meta_written: u64,
}

/// The per-folder walk cache: folded folder path → (its stamp, its facts).
pub type FactsCache = HashMap<String, (FolderStamp, Arc<ModFacts>)>;
/// The entries of the mods folder: folded name → stamp.
pub type FolderStamps = BTreeMap<String, FolderStamp>;

fn hash_file(h: &mut impl Hasher, p: &Path) {
    let (len, t) = std::fs::metadata(p).map_or((u64::MAX, 0), |m| (m.len(), m.last_write_time()));
    len.hash(h);
    t.hash(h);
}

/// The entries of the mods folder (folded name → stamp). Each folder is asked itself: the times
/// its parent lists for it may lag behind.
fn folder_stamps(mods: &Path) -> FolderStamps {
    let entries: Vec<(String, PathBuf)> = std::fs::read_dir(mods)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            (
                fold_case(&e.file_name().to_string_lossy()).into_owned(),
                e.path(),
            )
        })
        .collect();
    entries
        .into_par_iter()
        .filter_map(|(name, path)| {
            let m = std::fs::metadata(&path).ok()?;
            let (meta_len, meta_written) = std::fs::metadata(path.join("meta.ini"))
                .map_or((0, 0), |x| (x.len(), x.last_write_time()));
            Some((
                name,
                FolderStamp {
                    created: m.creation_time(),
                    written: m.last_write_time(),
                    meta_len,
                    meta_written,
                },
            ))
        })
        .collect()
}

/// The state a scan depends on, cheaply (stamps only): the profile files, every mod folder and
/// its `meta.ini`, Overwrite, the downloads folder, the dedup index, the recorded FOMOD choices,
/// the game's Data folder, the game version and the generator outputs. Returns the key and the
/// mods folder's stamps.
pub fn key(input: &ScanInput) -> (u64, FolderStamps) {
    let inst = &input.instance;
    let mut h = std::hash::DefaultHasher::new();
    fold_case(&inst.dir.to_string_lossy()).hash(&mut h);
    fold_case(&input.profile).hash(&mut h);
    let dir = inst.profile_dir(&input.profile);
    for f in PROFILE_FILES {
        hash_file(&mut h, &dir.join(f));
    }
    let stamps = folder_stamps(&inst.paths.mods);
    stamps.hash(&mut h);
    hash_file(&mut h, &inst.paths.overwrite);
    hash_file(&mut h, &inst.paths.downloads);
    hash_file(&mut h, &inst.game.data_dir);
    let dxmod = instance_data_dir(inst);
    hash_file(&mut h, &dxmod.join("dedup").join(doryx_dedup::store::INDEX));
    hash_file(&mut h, &fomod_choices::path(&dxmod));
    input.runtime.hash(&mut h);
    let mut regen: Vec<(&String, &&str)> = input.regen.iter().collect();
    regen.sort();
    regen.hash(&mut h);
    (h.finish(), stamps)
}

/// The local day `YYYY-MM-DD` and ISO time of a FILETIME.
pub fn local_day(ft: u64) -> Option<(String, String)> {
    let t = filetime_to_system(ft)?;
    let local = chrono::DateTime::<chrono::Local>::from(t);
    Some((
        local.format("%Y-%m-%d").to_string(),
        local.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
    ))
}

fn filetime_to_system(ft: u64) -> Option<SystemTime> {
    (ft > EPOCH_FILETIME).then(|| UNIX_EPOCH + Duration::from_nanos((ft - EPOCH_FILETIME) * 100))
}

/// A link to a folder (symbolic link, junction): never followed.
pub fn folder_link(e: &std::fs::DirEntry) -> bool {
    e.file_type().is_ok_and(|t| t.is_symlink()) && std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir())
}

/// A web address (`http://` / `https://`, no spaces): what a recipe may carry as a link. Anything
/// else (a local path, «file:») stays out of the recipe.
pub fn web_link(s: Option<&str>) -> Option<String> {
    let s = s?.trim();
    let l = s.to_ascii_lowercase();
    let rest = l.strip_prefix("https://").or_else(|| l.strip_prefix("http://"))?;
    (!rest.is_empty() && !s.contains(|c: char| c.is_whitespace() || c.is_control())).then(|| s.to_string())
}

/// Where an INI holds a path of a Windows user folder (`X:\Users\…`): «[Section] key», in file
/// order, each once; a comment line says so.
pub fn user_path_keys(data: &[u8]) -> Vec<String> {
    let text = match data {
        [0xff, 0xfe, rest @ ..] => String::from_utf16_lossy(
            &rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b))
                .collect::<Vec<u16>>(),
        ),
        _ => String::from_utf8_lossy(data).into_owned(),
    };
    let mut section = String::new();
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            section = format!("{line} ");
            continue;
        }
        let l = line.to_ascii_lowercase();
        // A doubled backslash (an escaped path) is the same path.
        if !l.replace("\\\\", "\\").contains(r":\users\") && !l.contains(":/users/") {
            continue;
        }
        let key = if line.starts_with([';', '#']) {
            "комментарий"
        } else {
            line.split_once('=').map_or("строка без ключа", |(k, _)| k.trim())
        };
        let at = format!("{section}{key}");
        if !out.contains(&at) {
            out.push(at);
        }
    }
    out
}

/// Walks one mod folder (links to folders are not followed).
pub fn walk_mod(dir: &Path) -> ModFacts {
    let created = std::fs::metadata(dir).map_or(0, |m| m.creation_time());
    let limit = if created == 0 { u64::MAX } else { created.saturating_add(HOUR) };
    let mut f = ModFacts {
        created,
        ..ModFacts::default()
    };
    let mut stack: Vec<(PathBuf, String)> = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, prefix)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}\\{name}") };
            if ft.is_dir() {
                stack.push((e.path(), rel));
                continue;
            }
            if folder_link(&e) {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            f.bytes += m.len();
            f.files += 1;
            if prefix.is_empty() {
                f.root_files.push(name.clone());
            } else {
                f.nested_files += 1;
            }
            if m.last_write_time() > limit && !name.eq_ignore_ascii_case("meta.ini") {
                f.edited_count += 1;
                if f.edited.len() < EDITED_KEEP {
                    f.edited.push(rel);
                }
            }
        }
    }
    f.root_files.sort_by(|a, b| doryx_core::text::cmp_fold(a, b));
    f.edited.sort_by(|a, b| doryx_core::text::cmp_fold(a, b));
    f
}

fn ext_of(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

fn stem_of(name: &str) -> String {
    let f = fold_case(name).into_owned();
    match f.rsplit_once('.') {
        Some((s, _)) => s.to_string(),
        None => f,
    }
}

pub fn is_plugin(name: &str) -> bool {
    matches!(ext_of(name).as_str(), "esp" | "esm" | "esl")
}

/// `cc<xxx>sse<nnn>-…` / `…_…`: a Creation Club file name (folded stem).
fn cc_pattern(stem: &str) -> bool {
    let b = stem.as_bytes();
    b.len() > 11
        && b.starts_with(b"cc")
        && b[2..5].iter().all(u8::is_ascii_alphabetic)
        && &b[5..8] == b"sse"
        && b[8..11].iter().all(u8::is_ascii_digit)
        && matches!(b[11], b'-' | b'_')
}

/// A plugin or archive of the game itself (folded stems of `Skyrim.ccc` in `cc`).
pub fn is_game_file(name: &str, cc: &HashSet<String>) -> bool {
    if !matches!(ext_of(name).as_str(), "esp" | "esm" | "esl" | "bsa") {
        return false;
    }
    let stem = stem_of(name);
    cc.contains(&stem)
        || cc_pattern(&stem)
        || matches!(
            stem.as_str(),
            "_resourcepack" | "marketplacetextures" | "skyrim" | "update" | "dawnguard" | "hearthfires" | "dragonborn"
        )
        || stem.starts_with("skyrim - ")
}

/// Only the game's own content: game files at the root and nothing else (`meta.ini` aside).
fn game_only(facts: &ModFacts, cc: &HashSet<String>) -> bool {
    let files: Vec<&String> = facts
        .root_files
        .iter()
        .filter(|n| !n.eq_ignore_ascii_case("meta.ini"))
        .collect();
    facts.nested_files == 0 && !files.is_empty() && files.iter().all(|n| is_game_file(n, cc))
}

/// The tool of a generator output by the folder's name or its plugins (the research probe's
/// rules, narrowed: a tool's name alone is no output — «DynDOLOD Resources», a «FNIS Fix» —
/// except for the tools whose every folder is one); `None` = not a generator output.
pub fn generator_tool(name: &str, plugins: &[String]) -> Option<&'static str> {
    let l = name.to_lowercase();
    // Outputs by their very name.
    const ALWAYS: [(&str, &str); 7] = [
        ("lodgen", "xlodgen"),
        ("grass cache", "grass-cache"),
        ("grasscache", "grass-cache"),
        ("bodyslide", "bodyslide"),
        ("bashed patch", "wrye-bash"),
        ("smashed patch", "mator-smash"),
        ("occlusion output", "dyndolod"),
    ];
    // «… Output» of a tool.
    const TOOLS: [(&str, &str); 10] = [
        ("dyndolod", "dyndolod"),
        ("texgen", "texgen"),
        ("pandora", "pandora"),
        ("nemesis", "nemesis"),
        ("fnis", "fnis"),
        ("synthesis", "synthesis"),
        ("parallaxgen", "pgpatcher"),
        ("pgpatcher", "pgpatcher"),
        ("eslifier", "eslifier"),
        ("collision constable", "collision-constable"),
    ];
    if let Some((_, tool)) = ALWAYS.iter().find(|(w, _)| l.contains(w)) {
        return Some(tool);
    }
    if l.contains("output") {
        return Some(
            TOOLS
                .iter()
                .find(|(w, _)| l.contains(w))
                .map(|(_, t)| *t)
                .or_else(|| plugins.iter().find_map(|p| plugin_tool(p)))
                .unwrap_or("other"),
        );
    }
    plugins.iter().find_map(|p| plugin_tool(p))
}

/// What a game-content mod needs: Anniversary Edition for paid Creation Club content, else the
/// base game (the DLC masters, the free Creation Club files).
fn game_needs(facts: &ModFacts, cc: &HashSet<String>) -> &'static str {
    let paid = facts.root_files.iter().any(|n| {
        let stem = stem_of(n);
        (cc.contains(&stem) || cc_pattern(&stem)) && !FREE_CC.iter().any(|f| stem_of(f) == stem)
    });
    if paid { "anniversary-edition" } else { "base-game" }
}

/// The tool that writes a generator plugin.
fn plugin_tool(plugin: &str) -> Option<&'static str> {
    if !doryx_sort::generated::is_generator_output(plugin) {
        return None;
    }
    let f = fold_case(plugin);
    Some(match f.as_ref() {
        "synthesis.esp" => "synthesis",
        "smashed patch.esp" => "mator-smash",
        "dyndolod.esp" | "dyndolod.esm" | "occlusion.esp" => "dyndolod",
        s if s.starts_with("bashed patch") => "wrye-bash",
        _ => "pgpatcher",
    })
}

/// The feature that makes a DXMod-made mod again.
fn dxmod_feature(name: &str) -> String {
    if eq_fold(name, doryx_insight::ru_radar::dsd::NAMES_MOD) {
        "ru-names".into()
    } else if eq_fold(name, doryx_insight::ru_radar::COPY_MOD) {
        "mcm-english".into()
    } else {
        "other".into()
    }
}

/// A DXMod-made folder («DXMod - …»).
pub fn is_dxmod_made(name: &str) -> bool {
    name.len() > DXMOD_PREFIX.len()
        && name.is_char_boundary(DXMOD_PREFIX.len())
        && eq_fold(&name[..DXMOD_PREFIX.len()], DXMOD_PREFIX)
}

/// The downloads folder: folded file name → (name, size).
fn downloads_index(dir: &Path) -> HashMap<String, u64> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file()
                .then(|| (fold_case(&e.file_name().to_string_lossy()).into_owned(), m.len()))
        })
        .collect()
}

fn nonempty(s: Option<&str>) -> Option<String> {
    s.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// The archive name of `installationFile` (file name only).
pub fn archive_name(file: Option<&str>) -> Option<String> {
    let f = file?.trim();
    let n = f.rsplit(['\\', '/']).next().unwrap_or(f).trim();
    (!n.is_empty()).then(|| n.to_string())
}

/// The Nexus side of a mod with page `page`.
fn nexus_of(m: &ModEntry, page: i64, downloads: &Path, dl: &HashMap<String, u64>) -> (RecipeNexus, usize) {
    let meta = m.meta.as_ref();
    let file_name = archive_name(meta.and_then(|x| x.installation_file.as_deref()));
    let ids: Vec<i64> = meta
        .map(|x| {
            x.installed_files
                .iter()
                .filter(|f| f.mod_id == page && f.file_id > 0)
                .map(|f| f.file_id)
                .collect()
        })
        .unwrap_or_default();
    let mut file = ids.iter().max().map(|&id| (id, RecipeFileIdFrom::InstalledFiles));
    if file.is_none()
        && let Some(n) = file_name.as_deref()
        && dl.contains_key(&format!("{}.meta", fold_case(n)))
        && let Some(d) = doryx_install::archive::DownloadMeta::read_for(&downloads.join(n))
        && let Some(id) = d.file_id.filter(|&i| i > 0)
        && d.mod_id.is_none_or(|mid| mid == page)
    {
        file = Some((id, RecipeFileIdFrom::DownloadMeta));
    }
    (
        RecipeNexus {
            mod_id: page,
            file_id: file.map(|f| f.0),
            file_id_from: file.map(|f| f.1),
            file_name,
            version: nonempty(meta.and_then(|x| x.version.as_deref())),
        },
        ids.len(),
    )
}

/// The game's version as a recipe states it (`1.6.1170.0` → `1.6.1170`).
pub fn runtime_of(version: Option<&str>) -> Option<String> {
    let v = version?.trim();
    let v = v.strip_suffix(".0").filter(|s| s.matches('.').count() >= 2).unwrap_or(v);
    (!v.is_empty()).then(|| v.to_string())
}

/// Size and file count of a folder tree.
pub fn tree_size(dir: &Path) -> (u64, u64) {
    let f = walk_mod(dir);
    (f.bytes, f.files)
}

/// How a scan walks the mod folders.
pub struct Walk<'a> {
    /// (done, total) of the folders walked.
    pub progress: &'a (dyn Fn(usize, usize) + Sync),
    /// Asked before every folder: the scan then ends with [`super::export::CANCELLED`].
    pub cancelled: &'a (dyn Fn() -> bool + Sync),
}

/// Scans the profile (see the module).
pub fn scan(
    input: &ScanInput,
    key: u64,
    stamps: &FolderStamps,
    cache: &mut FactsCache,
    walk: &Walk<'_>,
) -> Result<Scan, String> {
    let inst = &input.instance;
    let profile = inst
        .load_profile(Some(&input.profile))
        .map_err(|e| format!("Профиль «{}» не прочитан: {e}", input.profile))?;
    let dxmod = instance_data_dir(inst);

    // The walks: cached ones while the folder's times stay.
    let regular: Vec<&ModEntry> = profile
        .mods
        .iter()
        .filter(|m| m.kind == ModKind::Regular && m.path.is_some())
        .collect();
    let path_key = |m: &ModEntry| fold_case(&m.path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()).into_owned();
    let stamp_of = |m: &ModEntry| stamps.get(fold_case(&m.name).as_ref()).copied();
    let todo: Vec<&ModEntry> = regular
        .iter()
        .copied()
        .filter(|m| {
            !matches!((cache.get(&path_key(m)), stamp_of(m)), (Some((s, _)), Some(now)) if *s == now)
        })
        .collect();
    let total = todo.len();
    let done = AtomicUsize::new(0);
    let walked: Vec<(String, FolderStamp, Arc<ModFacts>)> = todo
        .par_iter()
        .filter_map(|m| {
            let dir = m.path.as_ref()?;
            if (walk.cancelled)() {
                return None;
            }
            let facts = walk_mod(dir);
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(64) || n == total {
                (walk.progress)(n, total);
            }
            // A folder without a stamp (gone meanwhile) is walked again next time.
            let stamp = stamp_of(m).unwrap_or(FolderStamp { created: 0, written: 0, meta_len: 0, meta_written: 0 });
            Some((path_key(m), stamp, Arc::new(facts)))
        })
        .collect();
    for (k, s, f) in walked {
        cache.insert(k, (s, f));
    }
    if (walk.cancelled)() {
        return Err(super::export::CANCELLED.into());
    }

    let cc: HashSet<String> = inst.game.cc_plugins.iter().map(|p| stem_of(p)).collect();
    let dl = downloads_index(&inst.paths.downloads);
    let records = fomod_choices::load(&dxmod);
    let mut mods: Vec<ScanMod> = Vec::new();
    let mut section: Option<String> = None;
    for m in &profile.mods {
        match m.kind {
            ModKind::Separator => {
                section = Some(m.display_name.clone());
                mods.push(ScanMod {
                    name: m.name.clone(),
                    separator: true,
                    priority: m.priority,
                    section: None,
                    enabled: m.enabled,
                    class: RecipeModClass::Unknown,
                    tool: None,
                    guessed: false,
                    feature: None,
                    needs: None,
                    nexus: None,
                    page_files: 0,
                    url: None,
                    archive: None,
                    archive_size: None,
                    version: None,
                    installed_at: None,
                    day: None,
                    facts: Arc::new(ModFacts::default()),
                    fomod: None,
                    foreign: None,
                    foreign_paths: HashSet::new(),
                    plugins: Vec::new(),
                });
                continue;
            }
            ModKind::Regular if m.path.is_some() => {}
            _ => continue,
        }
        let facts = cache
            .get(&path_key(m))
            .map(|(_, f)| f.clone())
            .unwrap_or_default();
        let meta = m.meta.as_ref();
        let plugins: Vec<String> = facts.root_files.iter().filter(|n| is_plugin(n)).cloned().collect();
        let page = crate::nexus::installed_page_id(m);
        let (mut class, mut tool, mut feature, mut needs) = (RecipeModClass::Unknown, None, None, None);
        let mut nexus = None;
        let mut page_files = 0;
        let mut guessed = false;
        let url = web_link(meta.and_then(|x| x.url.as_deref()));
        let regen = input.regen.get(fold_case(&m.name).as_ref()).copied();
        if let Some(page) = page {
            class = RecipeModClass::Nexus;
            let (n, count) = nexus_of(m, page, &inst.paths.downloads, &dl);
            nexus = Some(n);
            page_files = count;
        } else if is_dxmod_made(&m.name) {
            class = RecipeModClass::Dxmod;
            feature = Some(dxmod_feature(&m.name));
        } else if let Some(t) = regen.or_else(|| generator_tool(&m.name, &plugins)) {
            class = RecipeModClass::Generated;
            tool = Some(t.to_string());
            guessed = regen.is_none() && !plugins.iter().any(|p| plugin_tool(p).is_some());
        } else if game_only(&facts, &cc) {
            class = RecipeModClass::Game;
            needs = Some(game_needs(&facts, &cc));
        } else if url.is_some() {
            class = RecipeModClass::OtherSite;
        }
        let archive = archive_name(meta.and_then(|x| x.installation_file.as_deref()));
        let archive_size = archive
            .as_deref()
            .and_then(|a| dl.get(fold_case(a).as_ref()).copied());
        let (day, installed_at) = local_day(facts.created).unzip();
        // A record of another archive is of an earlier install of that folder name.
        let fomod = records
            .get(&m.name)
            .filter(|r| archive.as_deref().is_none_or(|a| r.is_of(a)))
            .cloned();
        mods.push(ScanMod {
            name: m.name.clone(),
            separator: false,
            priority: m.priority,
            section: section.clone(),
            enabled: m.enabled,
            class,
            tool,
            guessed,
            feature,
            needs,
            nexus,
            page_files,
            url,
            archive,
            archive_size,
            version: nonempty(meta.and_then(|x| x.version.as_deref())),
            installed_at,
            day,
            fomod,
            foreign: None,
            foreign_paths: HashSet::new(),
            plugins,
            facts,
        });
    }

    // Foreign copies by the dedup index.
    let index = doryx_dedup::index::load(&dxmod.join("dedup").join(doryx_dedup::store::INDEX));
    let mut indexed = HashSet::new();
    if let Some(index) = &index {
        let mut found = super::copies::by_index(index, &mods, &inst.paths.mods);
        for m in mods.iter_mut().filter(|m| m.is_mod()) {
            if let Some((copies, paths)) = found.copies.remove(fold_case(&m.name).as_ref()) {
                m.foreign = Some(copies);
                m.foreign_paths = paths;
            }
        }
        indexed = found.indexed;
    }

    // Days.
    let mut per_day: HashMap<&str, usize> = HashMap::new();
    for m in mods.iter().filter(|m| m.is_mod()) {
        if let Some(d) = m.day.as_deref() {
            *per_day.entry(d).or_default() += 1;
        }
    }
    let mut days: Vec<(String, usize)> = per_day.into_iter().map(|(d, n)| (d.to_string(), n)).collect();
    days.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let detected_base_day = days.first().map(|d| d.0.clone());

    // Plugins.
    let plugins_txt: Vec<(String, bool)> = profile
        .plugins_txt
        .as_ref()
        .map(|l| l.iter().map(|p| (p.name.clone(), p.active)).collect())
        .unwrap_or_default();
    let locked = profile
        .locked_order
        .as_ref()
        .map(|l| l.entries.iter().map(|e| (e.name.clone(), e.index)).collect())
        .unwrap_or_default();
    let data_plugins: HashSet<String> = std::fs::read_dir(&inst.game.data_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| is_plugin(n))
        .map(|n| fold_case(&n).into_owned())
        .collect();
    let free: HashSet<&str> = FREE_CC.into_iter().collect();
    let needs_anniversary = mods
        .iter()
        .any(|m| m.is_mod() && m.enabled && m.needs == Some("anniversary-edition"))
        || plugins_txt.iter().any(|(p, active)| {
            let f = fold_case(p);
            *active && !free.contains(f.as_ref()) && (cc.contains(&stem_of(p)) || cc_pattern(&stem_of(p)))
        });
    let (overwrite_bytes, overwrite_files) = tree_size(&inst.paths.overwrite);
    let inis: Vec<String> = PROFILE_INIS
        .iter()
        .filter(|n| profile.dir.join(n).is_file())
        .map(|n| n.to_string())
        .collect();
    let personal_inis = inis
        .iter()
        .filter_map(|n| {
            let keys = user_path_keys(&std::fs::read(profile.dir.join(n)).ok()?);
            (!keys.is_empty()).then(|| (n.clone(), keys))
        })
        .collect();
    Ok(Scan {
        key,
        profile: profile.name.clone(),
        profile_dir: profile.dir.clone(),
        mods_dir: inst.paths.mods.clone(),
        overwrite_dir: inst.paths.overwrite.clone(),
        mods,
        plugins_txt,
        loadorder: profile.loadorder.clone(),
        locked,
        data_plugins,
        local_saves: profile.settings.local_saves,
        local_settings: profile.settings.local_settings,
        archive_invalidation: profile.settings.automatic_archive_invalidation,
        runtime: input.runtime.clone(),
        needs_anniversary,
        days,
        detected_base_day,
        overwrite_bytes,
        overwrite_files,
        inis,
        personal_inis,
        dedup_index: index.is_some(),
        indexed,
        place_cache: Default::default(),
    })
}
