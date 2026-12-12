//! Layout of a non-FOMOD archive and its simple install plan.
//!
//! The archive is searched from its root for the folder that maps to `Data` (MO2's
//! `SkyrimSEModDataChecker`: a folder with `meshes`, `textures`, `skse`, `interface`... or with
//! plugins / BSAs / `.ini` files):
//! - an explicit `Data` folder (SKSE: `skse64_x/Data/Scripts` next to `skse64_loader.exe`): its
//!   content goes to the mod, the loose programs and libraries next to it go to `Root\`;
//! - the folder itself looks like Data: everything goes to the mod, except files that belong
//!   next to `SkyrimSE.exe` (`skse64_loader.exe`, `d3d11.dll`, ENB/ReShade files...), which go
//!   to `Root\` (Root Builder convention); a `Root` folder in the archive is kept as `Root\`;
//! - only game-folder files (an ENB binary): they go to `Root\`;
//! - one wrapper folder and only readmes/pictures next to it: the search goes one level down;
//! - nothing recognisable: the archive is installed as it is, with a warning.
//!
//! `fomod/ModuleConfig.xml` at the root or one folder deep makes the layout `fomod` (the
//! wizard plans the files; [`simple_plan`] then ignores the FOMOD and maps the archive as
//! above).

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use super::meta::DownloadMeta;
use crate::plan::{InstallPlan, PlannedFile};
use crate::source::{ModSource, SourceEntry, norm};

/// Destination paths shown in the preview.
pub const PREVIEW_MAX: usize = 300;

/// `InstallAnalysis.layout`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    Fomod,
    Data,
    Root,
    Mixed,
    Unknown,
    /// MO2 parity part 3 stage 2: BAIN packages ([`super::bain`]), see [`Analysis::bain`].
    Bain,
}

/// `InstallAnalysis.nexus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NexusInfo {
    pub mod_id: Option<i64>,
    pub file_id: Option<i64>,
    pub version: Option<String>,
}

/// The archive part of `InstallAnalysis` (the app adds `requirements` and `section`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub archive: String,
    pub suggested_name: String,
    pub existing_mod: Option<String>,
    /// Russian: why `existing_mod` is the same mod when it was not found by name («установлен
    /// из этого же архива», «тот же плагин X.esp и 158 тех же скриптов»); `None` for a name match.
    pub existing_reason: Option<String>,
    pub layout: Layout,
    /// Folder of the archive that maps to Data (`""` = archive root); `None` for fomod/unknown.
    pub data_root: Option<String>,
    pub root_files: usize,
    pub files: usize,
    pub size_bytes: u64,
    pub plugins: Vec<String>,
    pub preview: Vec<String>,
    pub nexus: Option<NexusInfo>,
    pub warnings: Vec<String>,
    /// MO2 parity part 3 stage 2: the packages of a BAIN archive (layout `bain`); `None` = not
    /// BAIN. `plugins`, `preview`, `files`, `size_bytes` and `root_files` are those of the
    /// checked packages.
    pub bain: Option<super::bain::BainInfo>,
    /// Folder of `fomod/ModuleConfig.xml` (`""` = root) for the fomod layout.
    #[serde(skip)]
    pub fomod_root: Option<String>,
    /// Nexus mod id guessed from the archive name (MO2 `interpretNexusFileName`).
    #[serde(skip)]
    pub guessed_mod_id: Option<i64>,
    /// «Помощник установки»: the evidence that the archive is an installed mod (also for a
    /// translation / replacer, which is never offered as an update).
    #[serde(skip)]
    pub same_mod: Option<SameMod>,
}

/// How [`analyze`] found the installed mod an archive updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameModRule {
    /// `meta.ini` `installationFile` names this archive.
    InstallationFile,
    /// The download's Nexus mod id (`.meta`, else the archive name).
    NexusId,
    /// The same root plugin, SKSE DLL or most of its scripts.
    Files,
}

/// Evidence of «the same mod» (design note §1.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameMod {
    pub mod_name: String,
    pub rule: SameModRule,
    /// Plugin file names both have (archive spelling).
    pub plugins: Vec<String>,
    /// `SKSE\Plugins` DLL file names both have.
    pub dlls: Vec<String>,
    /// Scripts of the archive the mod also has loose, of `archive_scripts`.
    pub scripts: usize,
    pub archive_scripts: usize,
    /// The archive looks like a translation / replacer of that mod (it ships the mod's plugin
    /// under another name): «ставьте ниже X», never «Заменить».
    pub replacer: bool,
    /// (the archive's Nexus id, the mod's Nexus id) when both are known and differ: a patch or
    /// replacer from another Nexus page, never an update.
    pub other_page: Option<(i64, i64)>,
}

/// A mod of the instance, for name, mod id and file («same mod») matches.
#[derive(Debug, Clone, Default)]
pub struct ExistingMod {
    pub name: String,
    pub mod_id: Option<i64>,
    pub game_name: Option<String>,
    /// `meta.ini` `installationFile` (`x.7z` or a full path): the archive it was installed from.
    pub installation_file: Option<String>,
    /// Enabled in the profile (file evidence prefers enabled mods).
    pub enabled: bool,
    /// Lower-case file names of the plugins at the mod root (empty = not indexed).
    pub plugins: Vec<String>,
    /// Lower-case file names of `SKSE\Plugins\*.dll`.
    pub dlls: Vec<String>,
    /// Lower-case names of the loose `Scripts\*.pex` (with the extension), sorted.
    pub scripts: Vec<String>,
}

/// Folder names MO2 accepts as Data content for Skyrim SE (plus a few common ones).
const DATA_DIRS: &[&str] = &[
    "fonts", "interface", "menus", "meshes", "music", "scripts", "shaders", "sound", "strings",
    "textures", "trees", "video", "facegen", "materials", "skse", "distantlod", "asi", "tools",
    "mcm", "distantland", "mits", "dllplugins", "calientetools", "netscriptframework",
    "shadersfx", "nemesis_engine", "platform", "grass", "lightplacer", "mainmenuwallpapers",
    "mainmenuvideo", "pbrmaterialobjects", "pbrnifpatcher", "pbrtexturesets", "pandora_engine",
    // not in MO2's list, but only ever found in Data
    "seq", "lodsettings", "dialogueviews", "source", "skyproc patchers",
];

/// File extensions that only appear in Data (MO2: esp esm esl bsa modgroups ini; + ba2).
const DATA_EXTS: &[&str] = &["esp", "esm", "esl", "bsa", "ba2", "modgroups"];

/// Libraries and programs that live next to `SkyrimSE.exe`.
const ROOT_FILES: &[&str] = &[
    "skse64_loader.exe", "skse64_steam_loader.dll", "d3d11.dll", "d3dcompiler_46e.dll",
    "d3dcompiler_47.dll", "dxgi.dll", "dinput8.dll", "d3dx9_42.dll", "tbb.dll", "tbbmalloc.dll",
    "winhttp.dll", "binkw64.dll", "enbseries.ini", "enblocal.ini", "enbhelperse.dll",
    "reshade.ini", "reshadepreset.ini", "enginefixes_preload.txt", "enginefixes_snct.toml",
];

/// Folders that live next to `SkyrimSE.exe`.
const ROOT_DIRS: &[&str] = &["enbseries", "enbcache", "reshade-shaders", "reshade-presets"];

fn ext(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `true` for files that belong next to `SkyrimSE.exe` (a file name, any case): the SKSE
/// loader and DLLs, ENB / ReShade binaries and presets, the Engine Fixes preloader
/// (`d3dx9_42.dll`, `tbb.dll`, `tbbmalloc.dll`)…
pub fn is_root_file(name: &str) -> bool {
    let l = name.to_lowercase();
    ROOT_FILES.contains(&l.as_str())
        || (l.starts_with("skse64_") && l.ends_with(".dll"))
        || (l.starts_with("enb") && (l.ends_with(".fx") || l.ends_with(".fx.ini") || l.ends_with(".bmp")))
}

/// Readmes, licences, pictures: never meaningful for the layout.
fn is_doc(name: &str) -> bool {
    matches!(
        ext(name).as_str(),
        "txt" | "md" | "pdf" | "htm" | "html" | "rtf" | "url" | "doc" | "docx" | "odt" | "nfo"
            | "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "lnk"
    )
}

/// Files that are never installed (archiver leftovers).
fn is_junk(path: &str) -> bool {
    let l = path.to_lowercase();
    let name = file_name(&l);
    l.split('/').any(|c| c == "__macosx")
        || name == ".ds_store"
        || name == "thumbs.db"
        || name == "desktop.ini"
        || name.starts_with("._")
}

/// Children of every folder of the archive (folded keys, original names).
pub(crate) struct Tree<'a> {
    /// folder (folded, "" = root) -> child folders (folded -> original name)
    dirs: HashMap<String, BTreeMap<String, String>>,
    /// folder (folded) -> files directly in it (original file names)
    files: HashMap<String, Vec<&'a str>>,
}

impl<'a> Tree<'a> {
    fn new(entries: &[&'a SourceEntry]) -> Tree<'a> {
        let mut dirs: HashMap<String, BTreeMap<String, String>> = HashMap::new();
        let mut files: HashMap<String, Vec<&str>> = HashMap::new();
        for e in entries {
            let parts: Vec<&str> = e.path.split('/').collect();
            let mut cur = String::new();
            for p in &parts[..parts.len() - 1] {
                let key = p.to_lowercase();
                dirs.entry(cur.clone()).or_default().entry(key.clone()).or_insert_with(|| p.to_string());
                if !cur.is_empty() {
                    cur.push('/');
                }
                cur.push_str(&key);
            }
            files.entry(cur).or_default().push(parts[parts.len() - 1]);
        }
        Tree { dirs, files }
    }

    pub(crate) fn child_dirs(&self, dir: &str) -> Vec<(&str, &str)> {
        self.dirs
            .get(dir)
            .map(|m| m.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect())
            .unwrap_or_default()
    }

    pub(crate) fn child_files(&self, dir: &str) -> &[&'a str] {
        self.files.get(dir).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The folder looks like Data (MO2's check, `.ini` included).
    pub(crate) fn data_like(&self, dir: &str) -> bool {
        self.child_dirs(dir)
            .iter()
            .any(|(k, _)| DATA_DIRS.contains(k) && !ROOT_DIRS.contains(k))
            || self.child_files(dir).iter().any(|f| {
                let e = ext(f);
                DATA_EXTS.contains(&e.as_str()) || (e == "ini" && !is_root_file(f))
            })
    }

    /// Strong Data evidence: a Data folder name or a plugin / BSA (no `.ini` alone).
    fn data_strong(&self, dir: &str) -> bool {
        self.child_dirs(dir).iter().any(|(k, _)| DATA_DIRS.contains(k))
            || self.child_files(dir).iter().any(|f| DATA_EXTS.contains(&ext(f).as_str()))
    }

    fn root_like(&self, dir: &str) -> bool {
        self.child_files(dir).iter().any(|f| is_root_file(f))
            || self.child_dirs(dir).iter().any(|(k, _)| ROOT_DIRS.contains(k))
    }
}

fn join(a: &str, b: &str) -> String {
    if a.is_empty() { b.to_string() } else { format!("{a}/{b}") }
}

/// How the archive maps to the mod folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Shape {
    /// `base/<data>` is Data; loose files of `base` go to Root.
    Explicit { base: String, data: String },
    /// `base` is Data.
    DataRoot { base: String },
    /// Only game-folder files in `base`.
    RootOnly { base: String },
    /// Nothing recognisable: the archive as it is.
    Unknown,
}

/// The original-case path of a folded folder path.
fn original(entries: &[&SourceEntry], folded: &str) -> String {
    if folded.is_empty() {
        return String::new();
    }
    let n = folded.split('/').count();
    entries
        .iter()
        .find(|e| norm(&e.path).starts_with(&format!("{folded}/")))
        .map(|e| e.path.split('/').take(n).collect::<Vec<_>>().join("/"))
        .unwrap_or_else(|| folded.to_string())
}

fn shape(tree: &Tree, entries: &[&SourceEntry]) -> Shape {
    let mut base = String::new();
    for _ in 0..16 {
        let dirs = tree.child_dirs(&base);
        if let Some((data_key, _)) = dirs.iter().find(|(k, _)| *k == "data")
            && tree.data_like(&join(&base, data_key))
        {
            return Shape::Explicit {
                base: original(entries, &base),
                data: original(entries, &join(&base, data_key)),
            };
        }
        if tree.data_like(&base) {
            return Shape::DataRoot { base: original(entries, &base) };
        }
        if tree.root_like(&base) {
            return Shape::RootOnly { base: original(entries, &base) };
        }
        let meaningful_files = tree.child_files(&base).iter().filter(|f| !is_doc(f)).count();
        if dirs.len() == 1 && meaningful_files == 0 {
            base = join(&base, dirs[0].0);
            continue;
        }
        break;
    }
    Shape::Unknown
}

/// Strips `prefix/` (case-insensitive, whole components) from `path`.
fn strip<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() {
        return Some(path);
    }
    let n = prefix.split('/').count();
    let comps: Vec<&str> = path.splitn(n + 1, '/').collect();
    if comps.len() != n + 1 || comps[n].is_empty() {
        return None;
    }
    (comps[..n].join("/").to_lowercase() == prefix.to_lowercase()).then_some(comps[n])
}

/// Result of mapping the files.
pub(crate) struct Mapped {
    pub(crate) plan: InstallPlan,
    /// Files left out (outside Data, readmes next to it...).
    pub(crate) skipped: Vec<String>,
}

pub(crate) fn map_files(entries: &[&SourceEntry], shape: &Shape) -> Mapped {
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    let mut add = |source: &str, dest: String| {
        files.push(PlannedFile { source: source.to_string(), dest, priority: 0 });
    };
    for e in entries {
        let p = e.path.as_str();
        match shape {
            Shape::Explicit { base, data } => {
                if let Some(rest) = strip(p, data) {
                    add(p, rest.to_string());
                } else if let Some(rest) = strip(p, base) {
                    let first = rest.split('/').next().unwrap_or(rest).to_lowercase();
                    if !rest.contains('/') {
                        if is_doc(rest) {
                            skipped.push(p.to_string());
                        } else {
                            add(p, format!("Root/{rest}"));
                        }
                    } else if first == "root" {
                        add(p, format!("Root/{}", &rest[5..]));
                    } else if ROOT_DIRS.contains(&first.as_str()) {
                        add(p, format!("Root/{rest}"));
                    } else {
                        skipped.push(p.to_string());
                    }
                } else {
                    skipped.push(p.to_string());
                }
            }
            Shape::DataRoot { base } => {
                let Some(rest) = strip(p, base) else {
                    skipped.push(p.to_string());
                    continue;
                };
                let first = rest.split('/').next().unwrap_or(rest).to_lowercase();
                if !rest.contains('/') && is_root_file(rest) {
                    add(p, format!("Root/{rest}"));
                } else if rest.contains('/') && first == "root" {
                    add(p, format!("Root/{}", &rest[5..]));
                } else if rest.contains('/') && ROOT_DIRS.contains(&first.as_str()) {
                    add(p, format!("Root/{rest}"));
                } else if rest.contains('/') && first == "fomod" {
                    skipped.push(p.to_string()); // installer metadata (info.xml)
                } else {
                    add(p, rest.to_string());
                }
            }
            Shape::RootOnly { base } => {
                let Some(rest) = strip(p, base) else {
                    skipped.push(p.to_string());
                    continue;
                };
                let first = rest.split('/').next().unwrap_or(rest).to_lowercase();
                let loose = !rest.contains('/') && !is_doc(rest);
                if loose || (rest.contains('/') && ROOT_DIRS.contains(&first.as_str())) {
                    add(p, format!("Root/{rest}"));
                } else {
                    skipped.push(p.to_string());
                }
            }
            Shape::Unknown => add(p, p.to_string()),
        }
    }
    Mapped { plan: InstallPlan { files }, skipped }
}

/// The non-FOMOD plan of `src` (the FOMOD folder, if any, is ignored). A BAIN archive: the plan
/// of its checked packages ([`bain_plan`]).
pub fn simple_plan(src: &dyn ModSource, analysis: &Analysis) -> InstallPlan {
    if analysis.layout == Layout::Bain
        && let Some(b) = &analysis.bain
    {
        return bain_plan(src, &b.checked());
    }
    let entries: Vec<&SourceEntry> = src.files().iter().filter(|e| !is_junk(&e.path)).collect();
    let tree = Tree::new(&entries);
    map_files(&entries, &shape(&tree, &entries)).plan
}

/// The plan of the BAIN packages `chosen` (top folder names, any case): merged into the mod root
/// in name order, a later package overriding an earlier one (see [`super::bain`]).
pub fn bain_plan(src: &dyn ModSource, chosen: &[String]) -> InstallPlan {
    let entries: Vec<&SourceEntry> = src.files().iter().filter(|e| !is_junk(&e.path)).collect();
    super::bain::plan(&entries, chosen)
}

/// The packages chosen at the last install of the mod a BAIN archive updates (`previous`, names
/// in any case): they become `previous` and the default choice (`checked`) when at least one of
/// them is in the archive; else the default stays (names starting with `00`). The plan facts of
/// the analysis (`plugins`, `preview`, `files`, `size_bytes`, `root_files`) follow the new choice.
/// Nothing happens for an archive that is not BAIN.
pub fn bain_choose(src: &dyn ModSource, analysis: &mut Analysis, previous: &[String]) {
    let Some(b) = analysis.bain.as_mut() else {
        return;
    };
    let was = |name: &str| previous.iter().any(|p| p.to_lowercase() == name.to_lowercase());
    let any = b.packages.iter().any(|p| was(&p.name));
    for p in &mut b.packages {
        p.previous = was(&p.name);
        p.checked = if any { p.previous } else { super::bain::default_checked(&p.name) };
    }
    let plan = bain_plan(src, &b.checked());
    fill_plan_facts(analysis, src, &plan);
}

/// `files`, `size_bytes`, `plugins`, `preview`, `root_files` and the Root warning of a non-FOMOD
/// analysis from its plan.
fn fill_plan_facts(a: &mut Analysis, src: &dyn ModSource, plan: &InstallPlan) {
    let sizes: HashMap<&str, u64> = src.files().iter().map(|e| (e.path.as_str(), e.size)).collect();
    let resolved = plan.resolved();
    let root_files = resolved.iter().filter(|f| f.dest.starts_with("Root/")).count();
    a.files = resolved.len();
    a.size_bytes = resolved.iter().map(|f| sizes.get(f.source.as_str()).copied().unwrap_or(0)).sum();
    a.plugins = plan.plugins();
    let mut preview: Vec<String> = resolved.iter().map(|f| f.dest.clone()).collect();
    preview.sort_by_key(|p| p.to_lowercase());
    preview.truncate(PREVIEW_MAX);
    a.preview = preview;
    a.root_files = root_files;
    a.warnings.retain(|w| !w.ends_with(ROOT_WARNING_TAIL));
    if let Some(w) = root_warning(&resolved) {
        a.warnings.push(w);
    }
}

/// The end of the Root files warning ([`root_warning`]).
const ROOT_WARNING_TAIL: &str = "на время игры (как Root Builder).";

/// «N файлов для папки игры (…) попадут в папку Root мода…», `None` without Root files.
fn root_warning(resolved: &[&PlannedFile]) -> Option<String> {
    let root_files = resolved.iter().filter(|f| f.dest.starts_with("Root/")).count();
    if root_files == 0 {
        return None;
    }
    let names: Vec<String> = resolved
        .iter()
        .filter(|f| f.dest.starts_with("Root/") && !f.dest[5..].contains('/'))
        .map(|f| f.dest[5..].to_string())
        .collect();
    Some(format!(
        "{} для папки игры{} попадут в папку Root мода: DXMod кладёт их рядом с SkyrimSE.exe \
         {ROOT_WARNING_TAIL}",
        plural(root_files, ["файл", "файла", "файлов"]),
        if names.is_empty() { String::new() } else { format!(" ({})", list_some(&names, 3)) }
    ))
}

/// `fomod/ModuleConfig.xml` at the root or one folder deep: the folder that holds `fomod`.
pub fn fomod_root(files: &[SourceEntry]) -> Option<String> {
    let mut best: Option<String> = None;
    for e in files {
        let n = norm(&e.path);
        let base = if n == "fomod/moduleconfig.xml" {
            Some(String::new())
        } else {
            n.strip_suffix("/fomod/moduleconfig.xml")
                .filter(|b| !b.contains('/'))
                .map(|_| e.path.split('/').next().unwrap_or_default().to_string())
        };
        if let Some(b) = base
            && best.as_ref().is_none_or(|cur| b.len() < cur.len())
        {
            best = Some(b);
        }
    }
    best
}

// ------------------------------------------------------------------------------- names

/// The Skyrim SE Nexus mod id of a page URL (`https://www.nexusmods.com/skyrimspecialedition/mods/<id>`);
/// `None` for another game's page or another site.
pub fn sse_page_id(url: &str) -> Option<i64> {
    const PAGE: &str = "nexusmods.com/skyrimspecialedition/mods/";
    let l = url.trim().to_ascii_lowercase();
    let rest = &l[l.find(PAGE)? + PAGE.len()..];
    rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok().filter(|&n: &i64| n > 0)
}

/// The Nexus page (mod id) of an installed mod from its `meta.ini`: `modid`, the archive it was
/// installed from (`installationFile`, read by [`parse_archive_name`]) and the page `url`.
/// - `modid` > 0 is kept, unless the archive gives another id that the URL's Skyrim SE id
///   confirms (MO2 read the date of the Nexus app's new archive names as the id: «Ivy's Riverwood
///   Overhaul 151441 1.6.4 2026-10-16T11-15Z …» got `modid=10`, its URL says 151441);
/// - without `modid`, the archive's id when the URL says the same, or, with no URL to contradict
///   it (an archive installed by hand), when the name is a Nexus download's own (see
///   [`nexus_download_name`]: «My Mod 2024 1.0.zip» is no page 2024); a URL of another page or
///   site: none;
/// - otherwise `modid`, or none.
///
/// The game is the caller's rule (`gameName`).
pub fn installed_nexus_id(mod_id: Option<i64>, installation_file: Option<&str>, url: Option<&str>) -> Option<i64> {
    let m = mod_id.filter(|&i| i > 0);
    let file = installation_file
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(|f| f.rsplit(['\\', '/']).next().unwrap_or(f));
    let archive = file.and_then(|f| parse_archive_name(f).1).filter(|&i| i > 0);
    let url = url.map(str::trim).filter(|u| !u.is_empty());
    let page = url.and_then(sse_page_id);
    match (m, archive) {
        (Some(m), Some(a)) if a != m && page == Some(a) => Some(a),
        (Some(m), _) => Some(m),
        (None, Some(a)) if page == Some(a) || (url.is_none() && file.is_some_and(nexus_download_name)) => Some(a),
        _ => None,
    }
}

/// An archive name as Nexus gives it to a download: the Nexus app's «<name> <modid> <version>
/// <time>Z <hash>» or the site's «<name>-<modid>-<version>-<9–11-digit timestamp>». A name
/// someone typed («FunnyBiz OStim v0.2.5.zip», «Mod-12-3.7z») may still parse to a number.
fn nexus_download_name(file: &str) -> bool {
    let stem = archive_stem(file);
    let tokens: Vec<&str> = stem.split(' ').collect();
    let app = tokens.len() >= 5 && is_time(tokens[tokens.len() - 2]);
    let site = stem
        .rsplit_once('-')
        .is_some_and(|(_, ts)| (9..=11).contains(&ts.len()) && ts.bytes().all(|b| b.is_ascii_digit()));
    app || site
}

/// An archive file name without its `.7z` / `.zip` / `.rar` (any case); another name whole.
fn archive_stem(file: &str) -> &str {
    match file.rsplit_once('.') {
        Some((s, e)) if matches!(e.to_lowercase().as_str(), "7z" | "zip" | "rar") => s,
        _ => file,
    }
}

/// The Nexus app's time token of an archive name: «2026-11-02T00-39Z».
fn is_time(t: &str) -> bool {
    t.len() >= 17 && t.as_bytes()[4] == b'-' && t.contains('T') && t.ends_with('Z')
}

/// Name, Nexus mod id and version read from an archive file name:
/// `Name-12345-1-2-1700000000.7z` (Nexus), `Name 12345 1.2 2026-11-02T00-39Z hash.zip`
/// (Nexus app), `123456789_Name.zip` (a numeric download prefix).
pub fn parse_archive_name(file: &str) -> (String, Option<i64>, Option<String>) {
    let stem = archive_stem(file);
    let tokens: Vec<&str> = stem.split(' ').collect();
    // New Nexus naming: "<name> <modid> <version>[ <time>Z <hash>]".
    let mut end = tokens.len();
    let timed = end >= 5 && is_time(tokens[end - 2]);
    if timed {
        end -= 2;
    }
    if end >= 3 {
        let (id, ver) = (tokens[end - 2], tokens[end - 1]);
        // A version may be «1.2» or «V1» / «v2.0»; with the Nexus app's time token any version text counts.
        let ver_like = ver.starts_with(|c: char| c.is_ascii_digit())
            || (ver.len() >= 2 && ver.starts_with(['v', 'V']) && ver[1..].starts_with(|c: char| c.is_ascii_digit()));
        if id.len() >= 3 && id.bytes().all(|b| b.is_ascii_digit()) && (ver_like || timed) {
            let name = tokens[..end - 2].join(" ");
            if !name.trim().is_empty() {
                // «V1» → «1», «v2.1» → «2.1» (as the version hint and the starter pack read them).
                let ver = ver.strip_prefix(['v', 'V']).filter(|r| r.starts_with(|c: char| c.is_ascii_digit())).unwrap_or(ver);
                return (name.trim().to_string(), id.parse().ok(), Some(ver.to_string()));
            }
        }
    }
    // A name of the Nexus app's form that did not parse above: its date «2026-08-30T15-53Z» is no
    // «-<modid>-» (it read as id 8 and matched an unrelated installed mod).
    if tokens.iter().any(|t| is_time(t)) {
        return (stem.to_string(), None, None);
    }
    // Classic Nexus naming: "<name>-<modid>-<version parts>-<timestamp>" or without timestamp.
    let parts: Vec<&str> = stem.split('-').collect();
    for i in 1..parts.len() {
        let id = parts[i];
        if id.len() < 2 || !id.bytes().all(|b| b.is_ascii_digit()) || parts[i - 1].ends_with(' ') {
            continue;
        }
        let mut tail: Vec<&str> = parts[i + 1..].to_vec();
        let has_ts = tail.last().is_some_and(|t| t.len() >= 9 && t.len() <= 11 && t.bytes().all(|b| b.is_ascii_digit()));
        if has_ts {
            tail.pop();
        }
        if tail.is_empty() && !has_ts {
            continue; // "Name-2024" is a name, not an id
        }
        let name = parts[..i].join("-");
        if name.trim().is_empty() {
            continue;
        }
        let version = (!tail.is_empty()).then(|| tail.join("."));
        return (name.trim().to_string(), id.parse().ok(), version);
    }
    // Numeric prefix "665525956_Name".
    if let Some((num, rest)) = stem.split_once('_')
        && num.len() >= 6
        && num.bytes().all(|b| b.is_ascii_digit())
        && !rest.is_empty()
    {
        return (rest.to_string(), None, None);
    }
    (stem.to_string(), None, None)
}

/// MO2 `fixDirectoryName`: whitespace collapsed, trailing dots dropped, `<>:"/\|?*` removed,
/// device names refused (`None`).
pub fn fix_directory_name(name: &str) -> Option<String> {
    let mut s: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    while s.ends_with('.') {
        s.pop();
    }
    s.retain(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && (c as u32) >= 0x20);
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let upper = s.to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || (upper.len() == 4 && (upper.starts_with("COM") || upper.starts_with("LPT")) && upper.as_bytes()[3].is_ascii_digit());
    (!s.is_empty() && !device).then_some(s)
}

/// `<Name>` of a FOMOD `info.xml` (UTF-16 with or without BOM, UTF-8, else CP1251).
pub fn fomod_info_name(bytes: &[u8]) -> Option<String> {
    let text: String = if bytes.starts_with(&[0xFF, 0xFE]) || (bytes.len() > 3 && bytes[1] == 0 && bytes[3] == 0) {
        let body = bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes);
        let units: Vec<u16> = body.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&units)
    } else if bytes.starts_with(&[0xFE, 0xFF]) || (bytes.len() > 2 && bytes[0] == 0 && bytes[2] == 0) {
        let body = bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes);
        let units: Vec<u16> = body.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
        String::from_utf16_lossy(&units)
    } else {
        let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        match std::str::from_utf8(body) {
            Ok(s) => s.to_string(),
            Err(_) => encoding_rs::WINDOWS_1251.decode_without_bom_handling(body).0.into_owned(),
        }
    };
    // ASCII case-insensitive search on the original bytes (offsets stay valid).
    let find_ci = |hay: &str, needle: &str| {
        hay.as_bytes()
            .windows(needle.len())
            .position(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
    };
    let start_tag = find_ci(&text, "<name>").or_else(|| find_ci(&text, "<name "))?;
    let open_end = text[start_tag..].find('>')? + start_tag + 1;
    let close = find_ci(&text[open_end..], "</name>")? + open_end;
    let raw = text[open_end..close].trim();
    let raw = raw
        .strip_prefix("<![CDATA[")
        .and_then(|r| r.strip_suffix("]]>"))
        .unwrap_or(raw);
    let name = raw
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// The proposed folder name (MO2 order: `.meta` modName, else the name in the file name,
/// else `.meta` name, else the archive name).
pub fn suggest_name(archive_file: &str, download: Option<&DownloadMeta>) -> String {
    let (parsed, _, _) = parse_archive_name(archive_file);
    let candidates = [
        download.and_then(|d| d.mod_name.clone()),
        Some(parsed),
        download.and_then(|d| d.name.clone()),
        Some(archive_file.to_string()),
    ];
    candidates
        .into_iter()
        .flatten()
        .find_map(|c| fix_directory_name(&c))
        .unwrap_or_else(|| "Новый мод".to_string())
}

// ----------------------------------------------------------------------------- analysis

/// Options of [`analyze`].
#[derive(Debug, Clone, Copy, Default)]
pub struct AnalyzeOptions {
    /// Reading single files is cheap (zip, non-solid 7z): plugin headers are checked for
    /// Skyrim LE, and a FOMOD's `info.xml` is read for the name (in a solid 7z it can sit at
    /// the end of a GB block: 3.9 s on a real 2.5 GB archive, so only small archives then).
    pub cheap_reads: bool,
}

fn plural(n: usize, forms: [&str; 3]) -> String {
    let (m10, m100) = (n % 10, n % 100);
    let f = if m10 == 1 && m100 != 11 {
        forms[0]
    } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
        forms[1]
    } else {
        forms[2]
    };
    format!("{n} {f}")
}

fn list_some(items: &[String], max: usize) -> String {
    let shown: Vec<&str> = items.iter().take(max).map(String::as_str).collect();
    let more = items.len().saturating_sub(max);
    if more > 0 {
        format!("{} и ещё {more}", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

/// Form version of a plugin header: 43 = Skyrim LE, 44 = Skyrim SE.
fn plugin_form_version(head: &[u8]) -> Option<u16> {
    (head.len() >= 24 && &head[..4] == b"TES4").then(|| u16::from_le_bytes([head[20], head[21]]))
}

/// Analyses `src` (the archive at `archive_path`) for the install dialog.
pub fn analyze(
    src: &dyn ModSource,
    archive_path: &std::path::Path,
    download: Option<&DownloadMeta>,
    mods: &[ExistingMod],
    opts: AnalyzeOptions,
) -> Analysis {
    let all = src.files();
    let entries: Vec<&SourceEntry> = all.iter().filter(|e| !is_junk(&e.path)).collect();
    let tree = Tree::new(&entries);
    let archive_file = archive_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (_, guessed_id, guessed_version) = parse_archive_name(&archive_file);
    let mut suggested = suggest_name(&archive_file, download);
    let fomod = fomod_root(all);
    // A FOMOD's `info.xml` name beats the file name (not a `.meta` modName).
    let small = all.iter().map(|e| e.size).sum::<u64>() <= 64 << 20;
    if let Some(base) = &fomod
        && (opts.cheap_reads || small)
        && download.and_then(|d| d.mod_name.as_ref()).is_none()
    {
        let info = if base.is_empty() { "fomod/info.xml".to_string() } else { format!("{base}/fomod/info.xml") };
        if all.iter().any(|e| norm(&e.path) == norm(&info))
            && let Some(Ok(bytes)) = src.read_many(&[info.as_str()]).pop()
            && let Some(name) = fomod_info_name(&bytes).and_then(|n| fix_directory_name(&n))
        {
            suggested = name;
        }
    }

    let shape = shape(&tree, &entries);
    // MO2 parity part 3 stage 2: top folders that are packages (no FOMOD, the root is no Data).
    let mut bain = if fomod.is_none() && shape == Shape::Unknown {
        super::bain::detect(&tree, &entries)
    } else {
        None
    };
    if let Some(b) = bain.as_mut()
        && let Some(file) = tree.child_files("").iter().find(|f| f.eq_ignore_ascii_case(super::bain::README))
        && let Some(e) = entries.iter().find(|e| e.path.as_str() == *file)
        && e.size <= super::bain::README_MAX
        && (opts.cheap_reads || small)
        && let Some(Ok(bytes)) = src.read_many(&[e.path.as_str()]).pop()
    {
        b.readme = super::bain::readme_text(&bytes);
    }
    let mapped = match &bain {
        Some(b) => Mapped { plan: super::bain::plan(&entries, &b.checked()), skipped: Vec::new() },
        None => map_files(&entries, &shape),
    };

    // The mod installed from this very archive (`installationFile`, what the downloads list
    // shows as «installed as») comes first: one Nexus page often has several mods (a main
    // file and its patches), and the id alone would offer to replace the wrong one.
    let mut existing: Option<String> = None;
    let mut existing_reason: Option<String> = None;
    let mut rule: Option<SameModRule> = None;
    let archive_key = archive_file.to_lowercase();
    if let Some(m) = mods.iter().find(|m| {
        m.installation_file
            .as_deref()
            .is_some_and(|f| f.rsplit(['/', '\\']).next().unwrap_or(f).to_lowercase() == archive_key)
    }) {
        suggested = m.name.clone();
        existing = Some(m.name.clone());
        existing_reason = Some("установлен из этого же архива".to_string());
        rule = Some(SameModRule::InstallationFile);
    }
    // MO2 `installDownload`: an existing mod with the download's Nexus id is preselected.
    let game = download.and_then(|d| d.game_name.clone());
    let by_id = |id: i64| {
        let found: Vec<&ExistingMod> = mods
            .iter()
            .filter(|m| {
                m.mod_id == Some(id)
                    && match (&m.game_name, &game) {
                        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                        _ => true,
                    }
            })
            .collect();
        found.first().map(|m| m.name.clone())
    };
    if let Some(id) = download.and_then(|d| d.mod_id).filter(|_| existing.is_none())
        && let Some(name) = by_id(id)
    {
        existing_reason = Some(format!("тот же мод Nexus (id {id})"));
        suggested = name.clone();
        existing = Some(name);
        rule = Some(SameModRule::NexusId);
    }
    // «Помощник установки»: the same plugin, SKSE DLL or most of the scripts (design note §1.6:
    // 88 of 97 archives found, full agreement with `installationFile` / Nexus id).
    let own = match &bain {
        // Every package counts (as every option of a FOMOD).
        Some(b) => {
            let all: Vec<String> = b.packages.iter().map(|p| p.name.clone()).collect();
            ArchiveIds::of(&entries, &Mapped { plan: super::bain::plan(&entries, &all), skipped: Vec::new() }, false)
        }
        None => ArchiveIds::of(&entries, &mapped, fomod.is_some()),
    };
    let label = download.and_then(|d| d.name.clone()).unwrap_or_default();
    let meta_id = download.and_then(|d| d.mod_id).filter(|&i| i > 0);
    let mut same = same_mod(&own, mods, &format!("{archive_file} {label}"), meta_id);
    if existing.is_none()
        && let Some(sm) = same.as_ref().filter(|sm| !sm.replacer)
    {
        existing_reason = Some(sm.reason());
        suggested = sm.mod_name.clone();
        existing = Some(sm.mod_name.clone());
        rule = Some(SameModRule::Files);
    }
    if existing.is_none() {
        existing = mods
            .iter()
            .find(|m| m.name.to_lowercase() == suggested.to_lowercase())
            .map(|m| m.name.clone());
    }
    // The Nexus id in the archive name (the downloads list already uses it), after the name.
    if existing.is_none()
        && download.and_then(|d| d.mod_id).is_none()
        && let Some(id) = guessed_id.filter(|&i| i > 0)
        && let Some(name) = by_id(id)
    {
        existing_reason = Some(format!("тот же мод Nexus (id {id}, из имени архива)"));
        suggested = name.clone();
        existing = Some(name);
        rule = Some(SameModRule::NexusId);
    }
    // The evidence is reported for the chosen mod (or as a replacer): another rule may have
    // chosen a different mod than the files point to.
    same = match (&existing, rule, same) {
        (Some(e), Some(r), Some(mut sm)) if sm.mod_name.eq_ignore_ascii_case(e) => {
            sm.rule = r;
            sm.replacer = false;
            Some(sm)
        }
        (Some(e), Some(r), _) => Some(SameMod {
            mod_name: e.clone(),
            rule: r,
            plugins: Vec::new(),
            dlls: Vec::new(),
            scripts: 0,
            archive_scripts: own.scripts.len(),
            replacer: false,
            other_page: None,
        }),
        (_, _, Some(sm)) if sm.replacer => Some(sm),
        _ => None,
    };
    let resolved = mapped.plan.resolved();
    let root_files = resolved.iter().filter(|f| f.dest.starts_with("Root/")).count();
    let data_files = resolved.len() - root_files;
    let mut warnings = Vec::new();

    let layout = if fomod.is_some() {
        Layout::Fomod
    } else if bain.is_some() {
        Layout::Bain
    } else {
        match &shape {
            Shape::Unknown => Layout::Unknown,
            _ if root_files > 0 && data_files > 0 => Layout::Mixed,
            _ if root_files > 0 => Layout::Root,
            _ => Layout::Data,
        }
    };
    let data_root = match (&shape, layout) {
        (_, Layout::Fomod | Layout::Unknown | Layout::Bain) => None,
        (Shape::Explicit { data, .. }, _) => Some(data.clone()),
        (Shape::DataRoot { base }, _) => Some(base.clone()),
        _ => None,
    };

    let sizes: HashMap<&str, u64> = all.iter().map(|e| (e.path.as_str(), e.size)).collect();
    let (files, size_bytes, plugins, mut preview) = if layout == Layout::Fomod {
        (entries.len(), entries.iter().map(|e| e.size).sum(), Vec::new(), Vec::new())
    } else {
        (
            resolved.len(),
            resolved.iter().map(|f| sizes.get(f.source.as_str()).copied().unwrap_or(0)).sum(),
            mapped.plan.plugins(),
            resolved.iter().map(|f| f.dest.clone()).collect::<Vec<_>>(),
        )
    };
    preview.sort_by_key(|p| p.to_lowercase());
    preview.truncate(PREVIEW_MAX);

    // Warnings.
    // Readmes and pictures only (text files inside Data folders, e.g. Interface\translations,
    // are content: the check applies when nothing looks like Data).
    let docs_only = matches!(shape, Shape::Unknown)
        && !entries.is_empty()
        && entries.iter().all(|e| is_doc(&e.path));
    if entries.is_empty() {
        warnings.push("Архив пуст: устанавливать нечего.".to_string());
    } else if docs_only && layout != Layout::Fomod {
        warnings.push(
            "В архиве только описание и картинки (readme): устанавливать нечего.".to_string(),
        );
    } else if layout == Layout::Unknown {
        let variants: Vec<String> = tree
            .child_dirs("")
            .iter()
            .filter(|(k, _)| tree.data_strong(k) || tree.child_dirs(k).iter().any(|(c, _)| tree.data_strong(&join(k, c))))
            .map(|(_, v)| format!("«{v}»"))
            .collect();
        if variants.len() >= 2 {
            warnings.push(format!(
                "В архиве несколько вариантов ({}): DXMod не знает, какой нужен, и установит всё \
                 как есть. Лучше выбрать вариант вручную.",
                list_some(&variants, 4)
            ));
        } else if let Some(exe) = tree.child_files("").iter().find(|f| ext(f) == "exe") {
            warnings.push(format!(
                "Похоже на программу ({exe}), а не на мод: такие программы обычно распаковывают в \
                 отдельную папку и добавляют в список программ. Установка «как есть» положит её в \
                 папку мода."
            ));
        } else {
            warnings.push(
                "Не найдено содержимое для папки Data (meshes, textures, SKSE, плагины…): архив \
                 будет установлен как есть. Проверьте файлы мода после установки."
                    .to_string(),
            );
        }
    }
    if layout != Layout::Fomod
        && let Some(w) = root_warning(&resolved)
    {
        warnings.push(w);
    }
    // Skipped readmes, pictures and FOMOD metadata are not worth a warning.
    let skipped: Vec<String> = mapped
        .skipped
        .iter()
        .filter(|p| !is_doc(p) && !p.to_lowercase().split('/').any(|c| c == "fomod"))
        .cloned()
        .collect();
    if !skipped.is_empty() && layout != Layout::Fomod {
        warnings.push(format!(
            "Файлы вне папки Data не устанавливаются ({}): {}.",
            plural(skipped.len(), ["файл", "файла", "файлов"]),
            list_some(&skipped, 3)
        ));
    }
    // Skyrim LE (Oldrim) content.
    let le_names: Vec<String> = entries
        .iter()
        .map(|e| file_name(&e.path))
        .filter(|n| {
            let l = n.to_lowercase();
            l == "skse_loader.exe" || l == "skse_steam_loader.dll" || (l.starts_with("skse_1_") && l.ends_with(".dll"))
        })
        .map(str::to_string)
        .collect();
    let mut le_plugins = Vec::new();
    if opts.cheap_reads {
        let small_plugins = entries
            .iter()
            .filter(|e| e.size <= 4 << 20 && matches!(ext(&e.path).as_str(), "esp" | "esm" | "esl"));
        for e in small_plugins.take(32) {
            if let Ok(head) = src.read(&e.path)
                && plugin_form_version(&head) == Some(43)
            {
                le_plugins.push(file_name(&e.path).to_string());
            }
        }
    }
    if !le_names.is_empty() || !le_plugins.is_empty() {
        let what: Vec<String> = le_names.into_iter().chain(le_plugins).collect();
        warnings.push(format!(
            "Похоже на мод для старого Skyrim LE ({}): в Skyrim SE/AE он может не работать или \
             вызывать вылеты. Нужна версия для SE.",
            list_some(&what, 3)
        ));
    }

    let nexus = {
        let mod_id = download.and_then(|d| d.mod_id).or(guessed_id);
        let file_id = download.and_then(|d| d.file_id);
        let version = download.and_then(|d| d.version.clone()).or(guessed_version);
        (mod_id.is_some() || file_id.is_some() || version.is_some()).then_some(NexusInfo {
            mod_id,
            file_id,
            version,
        })
    };

    Analysis {
        archive: archive_path.display().to_string(),
        suggested_name: suggested,
        existing_mod: existing,
        layout,
        data_root,
        root_files: if layout == Layout::Fomod { 0 } else { root_files },
        files,
        size_bytes,
        plugins,
        preview,
        nexus,
        warnings,
        bain,
        fomod_root: fomod,
        guessed_mod_id: guessed_id,
        existing_reason,
        same_mod: same,
    }
}

/// The plugins, SKSE DLLs and scripts an archive would install (lower-case file names). A FOMOD
/// counts every such file of every option.
struct ArchiveIds {
    /// (lower case, archive spelling).
    plugins: Vec<(String, String)>,
    dlls: Vec<String>,
    scripts: Vec<String>,
}

impl ArchiveIds {
    fn of(entries: &[&SourceEntry], mapped: &Mapped, fomod: bool) -> ArchiveIds {
        let mut ids = ArchiveIds { plugins: Vec::new(), dlls: Vec::new(), scripts: Vec::new() };
        let dests: Vec<String> = if fomod {
            entries.iter().map(|e| e.path.clone()).collect()
        } else {
            mapped.plan.resolved().iter().map(|f| f.dest.clone()).collect()
        };
        for d in dests {
            let l = d.to_lowercase();
            let parts: Vec<&str> = l.split('/').collect();
            let n = parts.len();
            let name = parts[n - 1];
            let original = d.rsplit('/').next().unwrap_or(&d).to_string();
            if matches!(ext(name).as_str(), "esp" | "esm" | "esl") && (fomod || n == 1) {
                ids.plugins.push((name.to_string(), original));
            } else if name.ends_with(".dll")
                && n >= 3
                && parts[n - 3] == "skse"
                && parts[n - 2] == "plugins"
                && (fomod || n == 3)
            {
                ids.dlls.push(name.to_string());
            } else if name.ends_with(".pex") && n >= 2 && parts[n - 2] == "scripts" && (fomod || n == 2) {
                ids.scripts.push(name.to_string());
            }
        }
        ids.dlls.sort();
        ids.dlls.dedup();
        ids.scripts.sort();
        ids.scripts.dedup();
        ids.plugins.sort();
        ids.plugins.dedup_by(|a, b| a.0 == b.0);
        ids
    }
}

/// DLLs many unrelated mods ship (runtime / debug helpers): never evidence.
const SHARED_DLLS: &[&str] = &["msdia140.dll", "tbb.dll", "tbbmalloc.dll", "vcruntime140.dll", "msvcp140.dll"];

/// A translation / replacer archive name (Cyrillic, or RUS / Russian / translation words).
pub fn is_translation_name(text: &str) -> bool {
    let l = text.to_lowercase();
    if l.chars().any(|c| ('а'..='я').contains(&c) || c == 'ё') {
        return true;
    }
    l.split(|c: char| !c.is_alphanumeric())
        .any(|w| matches!(w, "rus" | "ru" | "russian" | "translation" | "ukr" | "ua"))
}

fn name_words(name: &str) -> Vec<String> {
    let mut w: Vec<String> = name
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 1 && !w.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_string)
        .collect();
    w.sort();
    w.dedup();
    w
}

fn jaccard(a: &[String], b: &[String]) -> f64 {
    let inter = a.iter().filter(|x| b.contains(x)).count();
    let union = a.len() + b.len() - inter;
    if union == 0 { 0.0 } else { inter as f64 / union as f64 }
}

/// The installed mod whose plugin, SKSE DLL or scripts (≥ 2 and at least half of the archive's)
/// the archive ships: more evidence wins, then the closer name, then an enabled mod. `label`:
/// the archive name and its `.meta` title (translation check, name closeness); `nexus_id`: the
/// archive's Nexus mod id from its `.meta`.
///
/// One shared plugin or DLL is evidence of the same files, not of the same mod: when the
/// archive's `.meta` names another Nexus mod than the found mod's `meta.ini`, it is a patch, a
/// fix or a translation from another page (a replacer: «ставьте ниже», never «Заменить»); the
/// same id is an update even under a translation name. Without both ids a translation name
/// (Cyrillic, RU / RUS / translation) without a shared DLL is a replacer, anything else an
/// update.
fn same_mod(own: &ArchiveIds, mods: &[ExistingMod], label: &str, nexus_id: Option<i64>) -> Option<SameMod> {
    if own.plugins.is_empty() && own.dlls.is_empty() && own.scripts.len() < 2 {
        return None;
    }
    let label_words = name_words(label);
    type Score = (usize, usize, usize, u64, bool);
    let mut best: Option<(Score, SameMod)> = None;
    for m in mods {
        let plugins: Vec<String> = own
            .plugins
            .iter()
            .filter(|(l, _)| m.plugins.iter().any(|p| p == l))
            .map(|(_, o)| o.clone())
            .collect();
        let dlls: Vec<String> = own
            .dlls
            .iter()
            .filter(|d| !SHARED_DLLS.contains(&d.as_str()) && m.dlls.iter().any(|x| x == *d))
            .cloned()
            .collect();
        let scripts = if m.scripts.is_empty() {
            0
        } else {
            own.scripts.iter().filter(|s| m.scripts.binary_search(s).is_ok()).count()
        };
        let by_scripts = scripts >= 2 && scripts * 2 >= own.scripts.len();
        if plugins.is_empty() && dlls.is_empty() && !by_scripts {
            continue;
        }
        let close = (jaccard(&label_words, &name_words(&m.name)) * 1000.0) as u64;
        let score = (plugins.len() + dlls.len(), scripts, plugins.len(), close, m.enabled);
        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((
                score,
                SameMod {
                    mod_name: m.name.clone(),
                    rule: SameModRule::Files,
                    plugins,
                    dlls,
                    scripts,
                    archive_scripts: own.scripts.len(),
                    replacer: false,
                    other_page: None,
                },
            ));
        }
    }
    let (_, mut sm) = best?;
    let mod_id = mods.iter().find(|m| m.name == sm.mod_name).and_then(|m| m.mod_id).filter(|&i| i > 0);
    sm.replacer = match (nexus_id, mod_id) {
        // Another Nexus page ships the mod's plugin / DLL: a patch, fix or translation.
        (Some(a), Some(b)) if a != b => {
            sm.other_page = Some((a, b));
            true
        }
        (Some(_), Some(_)) => false,
        // A translation shipping another mod's plugin (Wine Duchess RUS → «Wine Duchess 3BA SMP
        // 4K»): it goes below that mod, it does not replace it.
        _ => is_translation_name(label) && !is_translation_name(&sm.mod_name) && sm.dlls.is_empty(),
    };
    Some(sm)
}

impl SameMod {
    /// Russian «why»: «тот же плагин X.esp и 158 тех же скриптов».
    pub fn reason(&self) -> String {
        let mut parts = Vec::new();
        match self.plugins.len() {
            0 => {}
            1 => parts.push(format!("тот же плагин {}", self.plugins[0])),
            n => parts.push(format!("те же плагины ({n}: {})", list_some(&self.plugins, 3))),
        }
        match self.dlls.len() {
            0 => {}
            1 => parts.push(format!("та же DLL SKSE {}", self.dlls[0])),
            n => parts.push(format!("те же DLL SKSE ({n})")),
        }
        if self.scripts > 0 {
            let (m10, m100) = (self.scripts % 10, self.scripts % 100);
            let w = if m10 == 1 && m100 != 11 {
                "тот же скрипт"
            } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
                "тех же скрипта"
            } else {
                "тех же скриптов"
            };
            parts.push(format!("{} {w}", self.scripts));
        }
        let base: String = match self.rule {
            SameModRule::InstallationFile if parts.is_empty() => "установлен из этого же архива".into(),
            SameModRule::NexusId if parts.is_empty() => "тот же мод Nexus".into(),
            _ => parts.join(" и "),
        };
        match self.other_page {
            Some((a, b)) => format!("{base}, но это другой мод Nexus (id {a}, у установленного — {b})"),
            None => base,
        }
    }
}

#[cfg(test)]
mod nexus_page_tests {
    use super::*;

    const SSE: &str = "https://www.nexusmods.com/skyrimspecialedition/mods/";

    #[test]
    fn the_page_of_an_installed_mod() {
        // MO2 read the date of a new-style archive name as the id; the URL confirms the archive.
        let ivy = "Ivy's Riverwood Overhaul 151441 1.6.4 2026-10-16T11-15Z 0a1b2c.7z";
        assert_eq!(installed_nexus_id(Some(10), Some(ivy), Some(&format!("{SSE}151441"))), Some(151441));
        // No modid: the archive and the URL agree.
        let aeth = r"C:\Downloads\Aetherius 26686 2.15.1 2026-07-07T10-00Z ff.zip";
        assert_eq!(installed_nexus_id(Some(0), Some(aeth), Some(&format!("{SSE}26686?tab=files"))), Some(26686));
        assert_eq!(installed_nexus_id(None, Some(aeth), Some(&format!("{SSE}26686"))), Some(26686));
        // modid = the archive: kept, whatever the URL says.
        let obodies = "OBodies-163386-2-0-3-1700000000.zip";
        assert_eq!(installed_nexus_id(Some(163386), Some(obodies), Some(&format!("{SSE}98757"))), Some(163386));
        // No modid, the archive (the Russian page) and the URL disagree: none.
        let adamant = "Adamant RU-119747-5-0-1700000000.7z";
        assert_eq!(installed_nexus_id(Some(0), Some(adamant), Some(&format!("{SSE}30191"))), None);
        // An archive installed by hand (no URL): its id; a URL of another site: none.
        assert_eq!(installed_nexus_id(Some(0), Some("Sky Widgets-1002-1-0-1700000000.7z"), None), Some(1002));
        assert_eq!(installed_nexus_id(None, Some("Sky Widgets-1002-1-0-1700000000.7z"), Some("https://www.loverslab.com/files/file/1002")), None);
        assert_eq!(installed_nexus_id(None, Some(r"D:\Downloads\Aetherius 26686 2.15.1 2026-07-07T10-00Z ff.zip"), None), Some(26686));
        // …but only a name Nexus gave: numbers in a name typed by hand are no page.
        assert_eq!(parse_archive_name("My Armor 2024 1.0.zip").1, Some(2024));
        assert_eq!(installed_nexus_id(None, Some("My Armor 2024 1.0.zip"), None), None);
        assert_eq!(installed_nexus_id(Some(0), Some("Sky Widgets-12-3.7z"), None), None);
        assert_eq!(installed_nexus_id(None, Some("FunnyBiz OStim v0.2.5.zip"), None), None);
        // …a URL that agrees is enough for any name.
        assert_eq!(installed_nexus_id(None, Some("My Armor 2024 1.0.zip"), Some(&format!("{SSE}2024"))), Some(2024));
        // A modid the URL does not contradict stays; without anything, none.
        assert_eq!(installed_nexus_id(Some(42), None, None), Some(42));
        assert_eq!(installed_nexus_id(Some(42), Some("Mod-777-1-0.7z"), Some(&format!("{SSE}888"))), Some(42));
        assert_eq!(installed_nexus_id(None, None, Some(&format!("{SSE}5"))), None);
        // Pages of other games and other sites have no Skyrim SE id.
        assert_eq!(sse_page_id("https://www.nexusmods.com/skyrim/mods/123"), None);
        assert_eq!(sse_page_id("https://www.loverslab.com/files/file/123"), None);
        assert_eq!(sse_page_id("HTTPS://WWW.NEXUSMODS.COM/SkyrimSpecialEdition/mods/266/"), Some(266));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::DirSource;

    /// A source from a list of paths (sizes = 1, contents empty).
    struct Fake(Vec<SourceEntry>);

    impl ModSource for Fake {
        fn files(&self) -> &[SourceEntry] {
            &self.0
        }
        fn read(&self, _: &str) -> Result<Vec<u8>, String> {
            Ok(Vec::new())
        }
    }

    fn fake(paths: &[&str]) -> Fake {
        Fake(paths.iter().map(|p| SourceEntry { path: p.to_string(), size: 1 }).collect())
    }

    fn run(paths: &[&str]) -> (Analysis, Vec<(String, String)>) {
        let src = fake(paths);
        let a = analyze(&src, std::path::Path::new("x.7z"), None, &[], AnalyzeOptions::default());
        let plan = simple_plan(&src, &a);
        let mut pairs: Vec<(String, String)> =
            plan.resolved().into_iter().map(|f| (f.source.clone(), f.dest.clone())).collect();
        pairs.sort_by(|a, b| a.1.cmp(&b.1));
        (a, pairs)
    }

    fn dests(pairs: &[(String, String)]) -> Vec<&str> {
        pairs.iter().map(|(_, d)| d.as_str()).collect()
    }

    #[test]
    fn data_at_root() {
        let (a, p) = run(&["meshes/a.nif", "Textures/b.dds", "Mod.esp", "readme.txt", "fomod/info.xml"]);
        assert_eq!(a.layout, Layout::Data);
        assert_eq!(a.data_root.as_deref(), Some(""));
        assert_eq!(a.plugins, ["Mod.esp"]);
        assert_eq!(dests(&p), ["Mod.esp", "Textures/b.dds", "meshes/a.nif", "readme.txt"]);
        assert_eq!(a.root_files, 0);
    }

    #[test]
    fn wrapper_folder_and_data_folder() {
        let (a, p) = run(&["My Mod v2/readme.txt", "My Mod v2/Inner/SKSE/Plugins/x.dll", "My Mod v2/Inner/x.ini"]);
        // Two wrappers deep ("My Mod v2" has a readme only next to its single folder).
        assert_eq!(a.layout, Layout::Data);
        assert_eq!(a.data_root.as_deref(), Some("My Mod v2/Inner"));
        assert_eq!(dests(&p), ["SKSE/Plugins/x.dll", "x.ini"]);
        let (a, p) = run(&["Wrap/Data/Scripts/a.pex", "Wrap/Data/B.esp", "Wrap/readme.md", "Wrap/src/x.cpp"]);
        assert_eq!(a.layout, Layout::Data);
        assert_eq!(a.data_root.as_deref(), Some("Wrap/Data"));
        assert_eq!(dests(&p), ["B.esp", "Scripts/a.pex"]);
        assert!(a.warnings.iter().any(|w| w.contains("src/x.cpp") && !w.contains("readme")), "{:?}", a.warnings);
        // Text files inside Data folders are content, not "only a readme".
        let (a, _) = run(&["Interface/translations/mod_russian.txt", "Interface/translations/mod_english.txt"]);
        assert_eq!(a.layout, Layout::Data);
        assert!(a.warnings.is_empty(), "{:?}", a.warnings);
        let (a, _) = run(&["Tool.exe", "README.md"]);
        assert_eq!(a.layout, Layout::Unknown);
        assert!(a.warnings[0].contains("Tool.exe"), "{:?}", a.warnings);
    }

    #[test]
    fn skse_like_root_files() {
        let (a, p) = run(&[
            "skse64_2_02_06/skse64_loader.exe",
            "skse64_2_02_06/skse64_1_6_1170.dll",
            "skse64_2_02_06/skse64_readme.txt",
            "skse64_2_02_06/Data/Scripts/Actor.pex",
            "skse64_2_02_06/Data/Scripts/Source/Actor.psc",
            "skse64_2_02_06/src/skse64/main.cpp",
        ]);
        assert_eq!(a.layout, Layout::Mixed);
        assert_eq!(a.root_files, 2);
        assert_eq!(
            dests(&p),
            ["Root/skse64_1_6_1170.dll", "Root/skse64_loader.exe", "Scripts/Actor.pex", "Scripts/Source/Actor.psc"]
        );
        assert!(a.warnings.iter().any(|w| w.contains("Root")));
        assert!(a.preview.contains(&"Root/skse64_loader.exe".to_string()));
    }

    #[test]
    fn enb_binaries_and_mixed_root_dirs() {
        let (a, p) = run(&["WrapperVersion/d3d11.dll", "WrapperVersion/d3dcompiler_46e.dll", "WrapperVersion/enblocal.ini", "WrapperVersion/license.txt"]);
        assert_eq!(a.layout, Layout::Root);
        assert_eq!(dests(&p), ["Root/d3d11.dll", "Root/d3dcompiler_46e.dll", "Root/enblocal.ini"]);
        let (a, p) = run(&["enbseries.ini", "enbseries/effect.fx", "textures/x.dds", "Root/dxgi.dll"]);
        assert_eq!(a.layout, Layout::Mixed);
        assert_eq!(dests(&p), ["Root/dxgi.dll", "Root/enbseries.ini", "Root/enbseries/effect.fx", "textures/x.dds"]);
    }

    /// Starter pack root files: the Engine Fixes preloader (v7: `d3dx9_42.dll`; the old Part 2
    /// also `tbb.dll` and `tbbmalloc.dll`) and SKSE builds of every runtime go to `Root/`.
    #[test]
    fn starter_pack_root_files() {
        for name in ["d3dx9_42.dll", "TBB.dll", "tbbmalloc.dll", "skse64_loader.exe", "skse64_1_6_1179.dll", "skse64_1_5_97.dll"] {
            assert!(is_root_file(name), "{name}");
        }
        for name in ["EngineFixes.dll", "po3_Tweaks.dll", "skse64.ini", "readme.txt"] {
            assert!(!is_root_file(name), "{name}");
        }
        // Preloader v7 alone, and the old Part 2 in a wrapper folder.
        let (a, p) = run(&["d3dx9_42.dll", "EngineFixes Preloader readme.txt"]);
        assert_eq!(a.layout, Layout::Root);
        assert_eq!(dests(&p), ["Root/d3dx9_42.dll"]);
        let (a, p) = run(&["Part 2/d3dx9_42.dll", "Part 2/tbb.dll", "Part 2/tbbmalloc.dll", "Part 2/license.txt"]);
        assert_eq!(a.layout, Layout::Root);
        assert_eq!(dests(&p), ["Root/d3dx9_42.dll", "Root/tbb.dll", "Root/tbbmalloc.dll"]);
        // An all-in-one archive: Data content plus the preloader next to it.
        let (a, p) = run(&["SKSE/Plugins/EngineFixes.dll", "SKSE/Plugins/EngineFixes_preload.txt", "d3dx9_42.dll", "tbb.dll"]);
        assert_eq!(a.layout, Layout::Mixed);
        assert_eq!(
            dests(&p),
            ["Root/d3dx9_42.dll", "Root/tbb.dll", "SKSE/Plugins/EngineFixes.dll", "SKSE/Plugins/EngineFixes_preload.txt"]
        );
        // SKSE GOG build.
        let (a, p) = run(&["skse64_2_02_06_gog/skse64_loader.exe", "skse64_2_02_06_gog/skse64_1_6_1179.dll", "skse64_2_02_06_gog/Data/Scripts/Game.pex"]);
        assert_eq!(a.layout, Layout::Mixed);
        assert_eq!(dests(&p), ["Root/skse64_1_6_1179.dll", "Root/skse64_loader.exe", "Scripts/Game.pex"]);
    }

    #[test]
    fn fomod_and_unknown() {
        let (a, _) = run(&["Pack/fomod/ModuleConfig.xml", "Pack/fomod/info.xml", "Pack/00 Core/meshes/a.nif"]);
        assert_eq!(a.layout, Layout::Fomod);
        assert_eq!(a.fomod_root.as_deref(), Some("Pack"));
        assert!(a.data_root.is_none());
        let (a, _) = run(&["fomod/ModuleConfig.xml", "a/meshes/x.nif"]);
        assert_eq!(a.fomod_root.as_deref(), Some(""));
        // Two levels deep is not a FOMOD of this archive.
        let (a, _) = run(&["x/y/fomod/ModuleConfig.xml", "x/y/meshes/a.nif"]);
        assert_ne!(a.layout, Layout::Fomod);
        // Variants one folder deeper are no BAIN packages: everything as it is, with a warning.
        let (a, p) = run(&["Option A/Wrap/meshes/a.nif", "Option B/Wrap/meshes/a.nif", "notes.txt"]);
        assert_eq!(a.layout, Layout::Unknown);
        assert!(a.bain.is_none());
        assert!(a.warnings[0].contains("несколько вариантов"), "{:?}", a.warnings);
        assert_eq!(p.len(), 3);
        let (a, _) = run(&["readme.txt", "pic.png"]);
        assert_eq!(a.layout, Layout::Unknown);
        assert!(a.warnings[0].contains("только описание"));
        let (a, _) = run(&["__MACOSX/._a", "SKSE/Plugins/skse_1_9_32.dll", "skse_loader.exe"]);
        assert!(a.warnings.iter().any(|w| w.contains("Skyrim LE")), "{:?}", a.warnings);
    }

    /// A source with contents (sizes = the lengths).
    struct Texts(Vec<SourceEntry>, Vec<Vec<u8>>);

    impl ModSource for Texts {
        fn files(&self) -> &[SourceEntry] {
            &self.0
        }
        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            let i = self.0.iter().position(|e| norm(&e.path) == norm(path)).ok_or("нет")?;
            Ok(self.1[i].clone())
        }
    }

    fn texts(files: &[(&str, &[u8])]) -> Texts {
        Texts(
            files.iter().map(|(p, d)| SourceEntry { path: p.to_string(), size: d.len() as u64 }).collect(),
            files.iter().map(|(_, d)| d.to_vec()).collect(),
        )
    }

    fn names(b: &super::super::bain::BainInfo) -> Vec<(&str, bool)> {
        b.packages.iter().map(|p| (p.name.as_str(), p.checked)).collect()
    }

    #[test]
    fn bain_packages_are_found() {
        let src = texts(&[
            ("20 Patch - Lux/Towers - Lux.esp", b"p"),
            ("00 Core/Towers.esp", b"core"),
            ("00 Core/meshes/tower.nif", b"nif0"),
            ("00 Core/readme.txt", b"r"),
            ("10 Фонари/textures/lamp.dds", b"lamp"),
            ("10 Фонари/SKSE/Plugins/lamp.dll", b"dll"),
            ("30 Options/Readme only.txt", b"x"),
            ("Docs/manual.pdf", b"pdf"),
            ("images/shot.png", b"png"),
            ("--Extras/x.esp", b"x"),
            ("Package.TXT", b"\xEF\xBB\xBFRuined Towers\r\n00 Core \xE2\x80\x94 main\r\n\r\n"),
            ("top.esp.bak", b"t"),
        ]);
        let a = analyze(&src, std::path::Path::new("Ruined Towers-1-1-4.7z"), None, &[], AnalyzeOptions::default());
        assert_eq!(a.layout, Layout::Bain);
        assert!(a.data_root.is_none());
        let b = a.bain.as_ref().unwrap();
        // Name order ignoring case; Cyrillic names kept; the default: «00…».
        assert_eq!(names(b), [("00 Core", true), ("10 Фонари", false), ("20 Patch - Lux", false)]);
        assert_eq!(b.packages[0].plugins, ["Towers.esp"]);
        assert_eq!((b.packages[0].files, b.packages[0].size_bytes), (3, 9));
        assert_eq!(b.packages[1].plugins, Vec::<String>::new());
        assert_eq!(b.ignored, ["--Extras", "Docs", "images"]);
        assert_eq!(b.unsure, ["30 Options"]);
        assert_eq!(b.readme.as_deref(), Some("Ruined Towers\n00 Core — main"));
        assert!(b.packages.iter().all(|p| !p.previous));
        // The analysis is that of the checked packages, paths inside the mod.
        assert_eq!(a.plugins, ["Towers.esp"]);
        assert_eq!(a.preview, ["meshes/tower.nif", "readme.txt", "Towers.esp"]);
        assert_eq!((a.files, a.size_bytes, a.root_files), (3, 9, 0));
        assert!(!a.warnings.iter().any(|w| w.contains("вне папки Data") || w.contains("вариантов")), "{:?}", a.warnings);
        // The default plan: only «00 Core», top-level files never.
        let plan = simple_plan(&src, &a);
        let mut d: Vec<&str> = plan.resolved().into_iter().map(|f| f.dest.as_str()).collect();
        d.sort();
        assert_eq!(d, ["Towers.esp", "meshes/tower.nif", "readme.txt"]);
    }

    #[test]
    fn bain_choice_order_and_the_last_choice() {
        let src = texts(&[
            ("00 Core/meshes/tower.nif", b"core"),
            ("00 Core/Towers.esp", b"esp"),
            ("10 Lanterns/meshes/tower.nif", b"lantern"),
            ("10 Lanterns/skse64_loader.exe", b"exe"),
            ("10 Lanterns/Root/enbseries.ini", b"ini"),
            ("20 Patch/towers.esp", b"patched"),
            ("package.txt", b"\xcf\xf0\xe8\xe2\xe5\xf2"),
        ]);
        let mut a = analyze(&src, std::path::Path::new("x.zip"), None, &[], AnalyzeOptions { cheap_reads: true });
        // CP1251 description.
        assert_eq!(a.bain.as_ref().unwrap().readme.as_deref(), Some("Привет"));
        // Chosen in any order: merged in name order, the later package wins.
        let plan = bain_plan(&src, &["20 PATCH".into(), "10 lanterns".into(), "00 Core".into()]);
        let mut pairs: Vec<(&str, &str)> = plan.resolved().into_iter().map(|f| (f.dest.as_str(), f.source.as_str())).collect();
        pairs.sort();
        assert_eq!(
            pairs,
            [
                ("Root/enbseries.ini", "10 Lanterns/Root/enbseries.ini"),
                ("Root/skse64_loader.exe", "10 Lanterns/skse64_loader.exe"),
                ("meshes/tower.nif", "10 Lanterns/meshes/tower.nif"),
                ("towers.esp", "20 Patch/towers.esp"),
            ]
        );
        assert!(plan.resolved().iter().all(|f| !f.dest.eq_ignore_ascii_case("package.txt")));
        // The last install chose «10» and «20»: they are the default now, the facts follow.
        bain_choose(&src, &mut a, &["10 LANTERNS".into(), "20 Patch".into(), "99 Gone".into()]);
        let b = a.bain.as_ref().unwrap();
        assert_eq!(names(b), [("00 Core", false), ("10 Lanterns", true), ("20 Patch", true)]);
        assert_eq!(b.packages.iter().map(|p| p.previous).collect::<Vec<_>>(), [false, true, true]);
        assert_eq!(a.plugins, ["towers.esp"]);
        assert_eq!(a.root_files, 2);
        assert_eq!(a.warnings.iter().filter(|w| w.contains("папку Root мода")).count(), 1, "{:?}", a.warnings);
        // A record that names no package of this archive: the default stays.
        bain_choose(&src, &mut a, &["Old Name".into()]);
        assert_eq!(names(a.bain.as_ref().unwrap()), [("00 Core", true), ("10 Lanterns", false), ("20 Patch", false)]);
        assert_eq!(a.root_files, 0);
        assert!(!a.warnings.iter().any(|w| w.contains("папку Root мода")), "{:?}", a.warnings);
    }

    #[test]
    fn bain_package_preview_is_its_own() {
        let src = texts(&[
            ("00 Core/Towers.esp", b"esp"),
            ("00 Core/Textures/Tower.dds", b"tex0"),
            ("10 Option/meshes/Lamp.nif", b"nif"),
            ("10 Option/skse64_loader.exe", b"exe"),
            ("10 Option/Root/enbseries.ini", b"ini"),
            ("10 Option/fomod/info.xml", b"x"),
            ("20 Override/textures/tower.dds", b"tex2"),
        ]);
        let a = analyze(&src, std::path::Path::new("x.7z"), None, &[], AnalyzeOptions::default());
        assert_eq!(a.layout, Layout::Bain);
        let b = a.bain.as_ref().unwrap();
        let pv = |i: usize| b.packages[i].preview.iter().map(String::as_str).collect::<Vec<_>>();
        // Each package: its own paths only, as InstallAnalysis.preview spells them, sorted ignoring case.
        assert_eq!(pv(0), ["Textures/Tower.dds", "Towers.esp"]);
        assert_eq!(pv(1), ["meshes/Lamp.nif", "Root/enbseries.ini", "Root/skse64_loader.exe"]);
        assert_eq!(pv(2), ["textures/tower.dds"]);
        // The analysis preview is still that of the default choice («00 Core»).
        assert_eq!(a.preview, ["Textures/Tower.dds", "Towers.esp"]);
        // `bain_choose` changes the ticks, never the package previews.
        let mut a2 = a.clone();
        bain_choose(&src, &mut a2, &["10 Option".into(), "20 Override".into()]);
        let previews = |b: &super::super::bain::BainInfo| b.packages.iter().map(|p| p.preview.clone()).collect::<Vec<_>>();
        assert_eq!(previews(a2.bain.as_ref().unwrap()), previews(b));
        assert_eq!(a2.preview, ["meshes/Lamp.nif", "Root/enbseries.ini", "Root/skse64_loader.exe", "textures/tower.dds"]);
    }

    #[test]
    fn what_is_no_bain() {
        // FOMOD wins.
        let (a, _) = run(&["fomod/ModuleConfig.xml", "00 Core/meshes/a.nif", "10 Opt/textures/b.dds"]);
        assert_eq!(a.layout, Layout::Fomod);
        assert!(a.bain.is_none());
        // One package is no BAIN.
        let (a, _) = run(&["00 Core/meshes/a.nif", "Extras/readme.txt"]);
        assert_ne!(a.layout, Layout::Bain);
        // A root that is Data itself (plain archive with Data folders) is no BAIN.
        let (a, _) = run(&["meshes/a.nif", "scripts/source/a.psc", "textures/x/b.dds", "Mod.esp"]);
        assert_eq!(a.layout, Layout::Data);
        // Packages need no number; no «00» = nothing checked by default.
        let (a, p) = run(&["1K/textures/a.dds", "2K/textures/a.dds"]);
        assert_eq!(a.layout, Layout::Bain);
        assert_eq!(names(a.bain.as_ref().unwrap()), [("1K", false), ("2K", false)]);
        assert!(p.is_empty() && a.plugins.is_empty() && a.files == 0);
    }

    #[test]
    fn archive_names() {
        let p = |s: &str| parse_archive_name(s);
        assert_eq!(p("Wine Duchess 4k-158632-1-3-1776607878.7z"), ("Wine Duchess 4k".into(), Some(158632), Some("1.3".into())));
        assert_eq!(p("AE patch-80089-1-2-1-1674826992.rar"), ("AE patch".into(), Some(80089), Some("1.2.1".into())));
        assert_eq!(p("Lifecast - Prisma UI-193940-1-6.7z"), ("Lifecast - Prisma UI".into(), Some(193940), Some("1.6".into())));
        assert_eq!(p("Fresh Loading Screens 3.0-167786-3-0-1766859773.rar").0, "Fresh Loading Screens 3.0");
        assert_eq!(
            p("Anatomica 197555 2 2026-11-02T00-39Z QRde37sbl.zip"),
            ("Anatomica".into(), Some(197555), Some("2".into()))
        );
        assert_eq!(
            p("DDF NSFW Pack Vol.1 - NPC Voices - Update 189519 1.5.0-1 2026-10-29T19-23Z vlGiB9veH.zip"),
            ("DDF NSFW Pack Vol.1 - NPC Voices - Update".into(), Some(189519), Some("1.5.0-1".into()))
        );
        assert_eq!(p("Cinematic - RaceMenu Portraits 194382 1.3.2.zip").0, "Cinematic - RaceMenu Portraits");
        assert_eq!(p("RaceMenu Portraits 1.3.1 194382 1.3.1 2026-10-22T21-09Z 4t2yDcdfd.zip").0, "RaceMenu Portraits 1.3.1");
        assert_eq!(p("665525956_GRIET2.3Texturesin2k(Brightearsver).zip").0, "GRIET2.3Texturesin2k(Brightearsver)");
        assert_eq!(p("CurseOfLife_V5.0.2.zip"), ("CurseOfLife_V5.0.2".into(), None, None));
        assert_eq!(p("PPA - Penetration Physics v0.0.39.zip").1, None);
        assert_eq!(p("skyrim-freeze-fix 160704 0.0.5.zip"), ("skyrim-freeze-fix".into(), Some(160704), Some("0.0.5".into())));
        // The Nexus app's form with a «V1» version (22.11: its date read as «-08-» = id 8 → an unrelated mod).
        assert_eq!(
            p("Improved Camera V2.0 DTM Preset 190155 V1 2026-08-30T15-53Z 9LMpgb2HW.zip"),
            ("Improved Camera V2.0 DTM Preset".into(), Some(190155), Some("1".into()))
        );
        assert_eq!(p("Some Mod 123456 Beta 2026-08-30T15-53Z abcdefghi.zip"), ("Some Mod".into(), Some(123456), Some("Beta".into())));
        assert_eq!(p("Mod v2 120000 v2.1.zip"), ("Mod v2".into(), Some(120000), Some("2.1".into())));
        // A date of that form is never a «-<modid>-».
        assert_eq!(p("Odd Name 2026-08-30T15-53Z abcdefghi.zip").1, None);
        assert_eq!(p("Odd-Name 2026-08-30T15-53Z abcdefghi.7z").1, None);
        assert_eq!(fix_directory_name("  a:b?  c. ").as_deref(), Some("ab c"));
        assert_eq!(fix_directory_name("NUL"), None);
        let meta = DownloadMeta { mod_name: Some("Wine Duchess (3BA SMP)".into()), ..Default::default() };
        assert_eq!(suggest_name("Wine Duchess 4k-158632-1-3-1776607878.7z", Some(&meta)), "Wine Duchess (3BA SMP)");
        assert_eq!(suggest_name("Wine Duchess 4k-158632-1-3-1776607878.7z", None), "Wine Duchess 4k");
    }

    #[test]
    fn fomod_info_names() {
        assert_eq!(fomod_info_name(b"<fomod><Name>Cool &amp; Mod</Name></fomod>").as_deref(), Some("Cool & Mod"));
        let utf16: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("<fomod>
 <name>Броня</name></fomod>".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(fomod_info_name(&utf16).as_deref(), Some("Броня"));
        assert_eq!(fomod_info_name(b"<fomod><Author>x</Author></fomod>"), None);
    }

    #[test]
    fn existing_mods_by_name_and_nexus_id() {
        let src = fake(&["meshes/a.nif"]);
        let mut mods = vec![
            ExistingMod { name: "wine duchess 4K".into(), ..Default::default() },
            ExistingMod { name: "Duchess Main".into(), mod_id: Some(158632), game_name: Some("SkyrimSE".into()), ..Default::default() },
        ];
        let a = analyze(&src, std::path::Path::new("Wine Duchess 4k-158632-1-3-1776607878.7z"), None, &mods, AnalyzeOptions::default());
        assert_eq!(a.existing_mod.as_deref(), Some("wine duchess 4K"));
        assert_eq!(a.nexus, Some(NexusInfo { mod_id: Some(158632), file_id: None, version: Some("1.3".into()) }));
        let meta = DownloadMeta { mod_id: Some(158632), game_name: Some("SkyrimSE".into()), ..Default::default() };
        let a = analyze(&src, std::path::Path::new("Wine Duchess 4k-158632-1-3-1776607878.7z"), Some(&meta), &mods, AnalyzeOptions::default());
        assert_eq!(a.suggested_name, "Duchess Main");
        assert_eq!(a.existing_mod.as_deref(), Some("Duchess Main"));
        // Another mod of the same Nexus page installed from THIS archive wins over the id match.
        mods.push(ExistingMod {
            name: "Duchess Patch".into(),
            mod_id: Some(158632),
            game_name: Some("SkyrimSE".into()),
            installation_file: Some("E:/Downloads/wine duchess 4k-158632-1-3-1776607878.7z".into()),
            ..Default::default()
        });
        let a = analyze(&src, std::path::Path::new("Wine Duchess 4k-158632-1-3-1776607878.7z"), Some(&meta), &mods, AnalyzeOptions::default());
        assert_eq!(a.suggested_name, "Duchess Patch");
        assert_eq!(a.existing_mod.as_deref(), Some("Duchess Patch"));
    }

    fn evidence_mod(name: &str, plugins: &[&str], dlls: &[&str], scripts: &[&str]) -> ExistingMod {
        let mut scripts: Vec<String> = scripts.iter().map(|s| s.to_lowercase()).collect();
        scripts.sort();
        ExistingMod {
            name: name.into(),
            enabled: true,
            plugins: plugins.iter().map(|s| s.to_lowercase()).collect(),
            dlls: dlls.iter().map(|s| s.to_lowercase()).collect(),
            scripts,
            ..Default::default()
        }
    }

    /// «Помощник установки»: the same mod under another name, by plugin, SKSE DLL or scripts; a
    /// translation shipping another mod's plugin is a replacer, never an update.
    #[test]
    fn same_mod_by_files() {
        let mods = vec![
            evidence_mod("GMPL - OSubmissivePet", &["osubmissivepet.esp"], &[], &["osubpetmq.pex", "osubpet_mcm.pex", "osubpet_a.pex"]),
            evidence_mod("SYS - Tool", &[], &["tool.dll", "msdia140.dll"], &[]),
            evidence_mod("Script Pack", &[], &[], &["a.pex", "b.pex", "c.pex"]),
            evidence_mod("Wine Duchess 3BA SMP 4K", &["(smolsaltlemon) wine duchess.esp"], &[], &[]),
        ];
        let run = |paths: &[&str], archive: &str| {
            let src = fake(paths);
            analyze(&src, std::path::Path::new(archive), None, &mods, AnalyzeOptions::default())
        };
        // Plugin + scripts: an update of the renamed mod.
        let a = run(&["OSubmissivePet.esp", "Scripts/OSubPetMQ.pex", "Scripts/OSubPet_MCM.pex", "Scripts/New.pex", "README.txt"], "OSubmissivePet-WIP-v0.2.8.zip");
        assert_eq!(a.existing_mod.as_deref(), Some("GMPL - OSubmissivePet"));
        assert_eq!(a.suggested_name, "GMPL - OSubmissivePet");
        assert_eq!(a.existing_reason.as_deref(), Some("тот же плагин OSubmissivePet.esp и 2 тех же скрипта"));
        let sm = a.same_mod.unwrap();
        assert_eq!((sm.rule, sm.scripts, sm.archive_scripts, sm.replacer), (SameModRule::Files, 2, 3, false));
        // A FOMOD: the plugin of an option counts.
        let a = run(&["fomod/ModuleConfig.xml", "00 Core/OSubmissivePet.esp"], "Pet Installer.7z");
        assert_eq!(a.existing_mod.as_deref(), Some("GMPL - OSubmissivePet"));
        // SKSE DLL (a shared helper DLL alone is no evidence).
        let a = run(&["SKSE/Plugins/Tool.dll"], "Tool 2.0.7z");
        assert_eq!(a.existing_mod.as_deref(), Some("SYS - Tool"));
        assert_eq!(a.existing_reason.as_deref(), Some("та же DLL SKSE tool.dll"));
        let a = run(&["SKSE/Plugins/msdia140.dll", "SKSE/Plugins/Other.dll"], "Other.7z");
        assert_eq!(a.existing_mod, None);
        assert_eq!(a.same_mod, None);
        // Scripts: at least 2 and half of the archive's.
        let a = run(&["Scripts/a.pex", "Scripts/b.pex", "Scripts/x.pex"], "Pack v2.zip");
        assert_eq!(a.existing_mod.as_deref(), Some("Script Pack"));
        let a = run(&["Scripts/a.pex", "Scripts/x.pex", "Scripts/y.pex", "Scripts/z.pex", "Scripts/w.pex"], "Other Pack.zip");
        assert_eq!(a.existing_mod, None);
        // A translation: same plugin, but «ставьте ниже», no replace.
        let a = run(&["(SmolSaltLemon) Wine Duchess.esp", "Interface/Translations/wd_russian.txt"], "Wine Duchess RUS.7z");
        assert_eq!(a.existing_mod, None);
        assert_eq!(a.existing_reason, None);
        let sm = a.same_mod.unwrap();
        assert!(sm.replacer);
        assert_eq!(sm.mod_name, "Wine Duchess 3BA SMP 4K");
        // The exact name is no «reason».
        let a = run(&["meshes/x.nif"], "Script Pack.7z");
        assert_eq!(a.existing_mod.as_deref(), Some("Script Pack"));
        assert_eq!(a.existing_reason, None);
        // The archive-name Nexus id (no .meta).
        let mut with_id = mods.clone();
        with_id.push(ExistingMod { name: "Duchess Main".into(), mod_id: Some(158632), ..Default::default() });
        let src = fake(&["meshes/a.nif"]);
        let a = analyze(&src, std::path::Path::new("Something Else-158632-1-4-1776607878.7z"), None, &with_id, AnalyzeOptions::default());
        assert_eq!(a.existing_mod.as_deref(), Some("Duchess Main"));
        assert_eq!(a.existing_reason.as_deref(), Some("тот же мод Nexus (id 158632, из имени архива)"));
        assert_eq!(a.same_mod.unwrap().rule, SameModRule::NexusId);
    }

    /// One shared plugin or DLL is not enough when the `.meta` names another Nexus mod: a patch,
    /// fix or translation from another page is a replacer («ставьте ниже»), never «Заменить»;
    /// the same Nexus id stays an update, also under a translation name.
    #[test]
    fn same_mod_from_another_nexus_page_is_a_replacer() {
        let mut mods = vec![
            evidence_mod("Wine Duchess 3BA SMP 4K", &["(smolsaltlemon) wine duchess.esp"], &[], &[]),
            evidence_mod("SYS - Tool", &[], &["tool.dll"], &[]),
        ];
        mods[0].mod_id = Some(151_000);
        mods[1].mod_id = Some(40_000);
        let meta = |id: i64| DownloadMeta { mod_id: Some(id), game_name: Some("SkyrimSE".into()), ..Default::default() };
        let run = |paths: &[&str], archive: &str, id: i64| {
            let src = fake(paths);
            analyze(&src, std::path::Path::new(archive), Some(&meta(id)), &mods, AnalyzeOptions::default())
        };
        // A fixed DLL by another author (another Nexus page): no «Заменить».
        let a = run(&["SKSE/Plugins/Tool.dll"], "Tool Fix.7z", 77_777);
        assert_eq!(a.existing_mod, None);
        let sm = a.same_mod.unwrap();
        assert!(sm.replacer);
        assert_eq!((sm.mod_name.as_str(), sm.other_page), ("SYS - Tool", Some((77_777, 40_000))));
        assert_eq!(sm.reason(), "та же DLL SKSE tool.dll, но это другой мод Nexus (id 77777, у установленного — 40000)");
        // A plugin replacer from another page without a translation name: the same.
        let a = run(&["(SmolSaltLemon) Wine Duchess.esp"], "Wine Duchess Tweaks.7z", 88_888);
        assert_eq!(a.existing_mod, None);
        assert!(a.same_mod.unwrap().replacer);
        // The same Nexus mod: an update, also when the name says RUS.
        let a = run(&["(SmolSaltLemon) Wine Duchess.esp"], "Wine Duchess RUS.7z", 151_000);
        assert_eq!(a.existing_mod.as_deref(), Some("Wine Duchess 3BA SMP 4K"));
        let sm = a.same_mod.unwrap();
        assert!(!sm.replacer && sm.other_page.is_none());
    }

    #[test]
    fn dir_source_round_trip() {
        let dir = crate::archive::tests::test_dir("layout");
        std::fs::create_dir_all(dir.join("w/meshes")).unwrap();
        std::fs::write(dir.join("w/meshes/a.nif"), b"x").unwrap();
        std::fs::write(dir.join("w/P.esp"), b"TES4").unwrap();
        let src = DirSource::open(&dir).unwrap();
        let a = analyze(&src, &dir.join("w.zip"), None, &[], AnalyzeOptions { cheap_reads: true });
        assert_eq!(a.data_root.as_deref(), Some("w"));
        assert_eq!(a.plugins, ["P.esp"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
