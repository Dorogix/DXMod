//! MO2 parity, part 2: Overwrite (contract «MO2 parity, part 2»: `getOverwrite`,
//! `createModFromOverwrite`, `moveOverwriteToMods`, `clearOverwrite`, `openOverwriteFolder`).
//!
//! **Overwrite** is the instance's `overwrite_directory` (`ModOrganizer.ini`, default
//! `<instance>\overwrite`): the files the game and the tools wrote through the VFS that no mod
//! owns. Its hidden entries (`*.mohidden`, files and folders: MO2's hidden files) are left out
//! everywhere.
//!
//! **Reading** (`getOverwrite`, works while MO2 runs): every file with its size, time, kind
//! ([`kind_of`]: the try-on's classification of Overwrite files plus «generated» for a
//! generator's output) and owner — the highest-priority enabled mod of the active profile that
//! ships the same path (the conflict index: the session's when it is up to date, else a fresh
//! one; separators never own a file); the top folders, biggest first, with the program that
//! likely wrote them ([`tool_of`]); the entries newest first, at most [`ENTRIES_MAX`].
//!
//! **Writes** are refused like every list edit (MO2, the game or a tool running, a launch, a
//! service profile, «Склад» / «Примерочная» work, an install…) and while «Охотник» searches (it
//! keeps a copy of Overwrite between its runs). `paths` name files of Overwrite as `getOverwrite`
//! lists them (a folder names every file below it; `null` = all); a path that leaves Overwrite is
//! refused, one that is not there is skipped. A file is MOVED (a write-through rename; across
//! volumes a flushed copy renamed into place, then the source removed), never written over: a
//! name that is taken is skipped and named, as is a file another program holds. The folders of
//! Overwrite the move left empty go, the Overwrite folder itself never. Nothing is deleted: what
//! leaves the build goes to `<instance>\dxmod\replaced`. Every write that moved a file is one
//! «Машина времени» event (`edit`, the state after it); the session follows (conflict index,
//! «Данные», plugins, sizes, `mods-changed`, the smart sort).
//!
//! - «Создать мод» (MO2 «Create Mod…»): a new mod (name rules and `meta.ini` as
//!   `createEmptyMod`), the files moved in keeping their folders, switched on, in front of the row
//!   with priority `at` (`null` = the end), active profile only (+ `outside.json`, as an install);
//! - «Вернуть в моды» (MO2 «Sync to Mods»): each file goes into its owner at the same path; the
//!   owner's copy first goes to `dxmod\replaced\overwrite-sync-<time>\<mod>\<path>`; files
//!   without an owner stay (named in `skipped`);
//! - «Убрать из Overwrite»: the files go to `dxmod\replaced\overwrite-<time>\<path>`.
//!
//! «Машина времени» does not track the files of Overwrite: going back to an earlier event puts
//! the lists and mod folders back, the moved files stay where the message says (they come back
//! by hand).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{ConflictIndex, MetaIni, ModEntry, ModKind, OriginKind};
use serde::Serialize;

use super::hidden::is_hidden_name;
use super::names::{self, Kind};
use super::{Failure, insert_index, meta};
use crate::api::TimelineEventKind;
use crate::backup::reason;
use crate::error::{AppError, AppResult};
use crate::install::REPLACED_DIR;
use crate::recovery::instance_data_dir;
use crate::state::{Core, Session, lock};
use crate::timeline::journal::free_path;
use crate::timeline::store::durable_rename_dir;

/// `OverwriteInfo.entries` at most.
pub const ENTRIES_MAX: usize = 2000;
/// `OverwriteResult.skipped` at most.
pub const SKIPPED_MAX: usize = 20;
/// Names a message lists per reason before «и ещё N».
const NAMES_IN_TEXT: usize = 5;
/// `tool` of the folders the game itself writes (its SKSE plugins, MCM, caches).
pub const GAME: &str = "Игра";
/// `ERROR_NOT_SAME_DEVICE`: the rename crosses volumes.
const NOT_SAME_DEVICE: i32 = 17;
/// `ERROR_ALREADY_EXISTS`, `ERROR_FILE_EXISTS`: the target appeared meanwhile.
const EXISTS: [i32; 2] = [183, 80];

/// Refusals.
pub const HUNT: &str = "Идёт поиск виновника вылета («Охотник»): между запусками он хранит копию \
     Overwrite и настроек модов — менять Overwrite и скрывать файлы модов можно после окончания поиска.";
pub const EMPTY: &str = "Overwrite пуст — переносить нечего.";
pub const NOTHING_SELECTED: &str = "Не выбран ни один файл.";

/// `OverwriteEntry.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum OverwriteKind {
    Settings,
    Cache,
    Log,
    Generated,
    SaveData,
    Other,
}

/// `OverwriteEntry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverwriteEntry {
    /// Relative to Overwrite, `\`.
    pub path: String,
    pub bytes: u64,
    /// ISO.
    pub modified: String,
    pub kind: OverwriteKind,
    /// Folder name of the highest-priority enabled mod that ships the same path.
    pub owner: Option<String>,
}

/// `OverwriteInfo.folders[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverwriteFolder {
    /// The top folder (a file at the root of Overwrite: its own name).
    pub folder: String,
    pub files: usize,
    pub bytes: u64,
    pub tool: Option<String>,
}

/// `OverwriteInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverwriteInfo {
    pub files: usize,
    pub bytes: u64,
    pub folders: Vec<OverwriteFolder>,
    pub entries: Vec<OverwriteEntry>,
    pub truncated: bool,
}

/// `OverwriteResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverwriteResult {
    pub moved: usize,
    pub skipped: Vec<String>,
    pub moved_to: Option<String>,
    pub mod_id: Option<u32>,
    pub message: String,
    pub timeline_event_id: Option<String>,
}

/// A file of Overwrite.
#[derive(Debug, Clone)]
pub(crate) struct OwFile {
    /// Relative, `\`, on-disk spelling.
    pub rel: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub mtime_ms: i64,
}

/// Every file below `root` except hidden ones (`*.mohidden`; a hidden folder is not entered).
pub(crate) fn list_files(root: &Path) -> Vec<OwFile> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if is_hidden_name(&name) {
                continue;
            }
            let rel = if prefix.is_empty() { name } else { format!("{prefix}\\{name}") };
            if ft.is_dir() {
                stack.push((e.path(), rel));
            } else if ft.is_file() || (ft.is_symlink() && e.path().is_file()) {
                let (bytes, mtime_ms) = e
                    .metadata()
                    .map(|m| {
                        let t = m
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map_or(0, |d| d.as_millis() as i64);
                        (m.len(), t)
                    })
                    .unwrap_or((0, 0));
                out.push(OwFile { rel, path: e.path(), bytes, mtime_ms });
            }
        }
    }
    out
}

/// A path the UI sends, relative to a root: `\` separators, no separator at either end; `None`
/// for an empty path, a drive, a stream or a forbidden character, an empty component, or a
/// component of dots and spaces only or ending with one (`.`, `..` — Windows strips trailing
/// dots and spaces, so `.. ` would be `..`): such a path could leave the root.
pub(crate) fn clean_rel(raw: &str) -> Option<String> {
    let s = raw.replace('/', "\\");
    let s = s.trim_matches('\\');
    if s.is_empty() {
        return None;
    }
    if s.chars().any(|c| c.is_control() || matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*')) {
        return None;
    }
    for c in s.split('\\') {
        if c.is_empty() || c.trim_end_matches(['.', ' ']).len() != c.len() {
            return None;
        }
    }
    Some(s.to_string())
}

/// The paths the UI chose, cleaned ([`clean_rel`]); `None` = all. Refused: an empty choice, a
/// path that could leave Overwrite.
fn clean_paths(paths: Option<&[String]>) -> AppResult<Option<Vec<String>>> {
    let Some(paths) = paths else {
        return Ok(None);
    };
    if paths.is_empty() {
        return Err(AppError::new(NOTHING_SELECTED));
    }
    paths
        .iter()
        .map(|p| {
            clean_rel(p).ok_or_else(|| {
                AppError::new(format!("Путь «{p}» указывает за пределы Overwrite — такой путь не принимается."))
            })
        })
        .collect::<AppResult<Vec<String>>>()
        .map(Some)
}

/// The files `paths` (cleaned) name (`None`: all of them; a folder names every file below it)
/// and the paths that name nothing.
fn select<'a>(all: &'a [OwFile], paths: Option<&[String]>) -> (Vec<&'a OwFile>, Vec<String>) {
    let Some(paths) = paths else {
        return (all.iter().collect(), Vec::new());
    };
    let folded: Vec<String> = all.iter().map(|f| fold_case(&f.rel).into_owned()).collect();
    let mut taken: HashSet<usize> = HashSet::new();
    let mut out = Vec::new();
    let mut missing = Vec::new();
    for rel in paths {
        let want = fold_case(rel).into_owned();
        let below = format!("{want}\\");
        let mut any = false;
        for (i, f) in folded.iter().enumerate() {
            if *f == want || f.starts_with(&below) {
                any = true;
                if taken.insert(i) {
                    out.push(&all[i]);
                }
            }
        }
        if !any {
            missing.push(rel.clone());
        }
    }
    (out, missing)
}

/// What the Overwrite root holds that tells Nemesis from Pandora.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Engines {
    nemesis: bool,
    pandora: bool,
}

impl Engines {
    fn of(files: &[OwFile]) -> Engines {
        let mut e = Engines::default();
        for f in files {
            let top = f.rel.split('\\').next().unwrap_or("");
            e.nemesis |= eq_fold(top, "Nemesis_Engine");
            e.pandora |= eq_fold(top, "Pandora_Engine");
        }
        e
    }

    fn behaviour(self) -> &'static str {
        match (self.nemesis, self.pandora) {
            (true, false) => "Nemesis",
            (false, true) => "Pandora",
            _ => "Nemesis / Pandora",
        }
    }
}

/// The program that likely wrote a file of Overwrite (`folded`: case-folded, `\`).
pub(crate) fn tool_of(folded: &str, e: Engines) -> Option<&'static str> {
    let parts: Vec<&str> = folded.split('\\').collect();
    let name = parts.last().copied().unwrap_or("");
    let ext = name.rsplit_once('.').map_or("", |(_, x)| x);
    if parts.len() == 1 {
        return match name {
            "synthesis.esp" => Some("Synthesis"),
            "dyndolod.esp" | "dyndolod.esm" | "occlusion.esp" => Some("DynDOLOD"),
            "engine.log" => Some("Pandora"),
            _ => None,
        };
    }
    let second = parts[1];
    match parts[0] {
        "nemesis_engine" => Some("Nemesis"),
        "pandora_engine" => Some("Pandora"),
        "calientetools" => Some("BodySlide"),
        "dyndolod_output" | "dyndolod" => Some("DynDOLOD"),
        "texgen_output" => Some("TexGen"),
        "xlodgen_output" => Some("xLODGen"),
        "tools" if second == "generatefnis_for_users" => Some("FNIS"),
        t if t.ends_with("edit cache") || t.ends_with("edit backups") => Some("xEdit"),
        "meshes" => match second {
            "lod" => Some("DynDOLOD"),
            "terrain" => Some("xLODGen"),
            _ if ext == "hkx" && name.starts_with("fnis_") => Some("FNIS"),
            _ if ext == "hkx" => Some(e.behaviour()),
            _ if ext == "nif" || ext == "tri" => Some("BodySlide"),
            _ => None,
        },
        "textures" => match second {
            "lod" => Some("DynDOLOD"),
            "terrain" => Some("xLODGen"),
            _ => None,
        },
        "scripts" if name.starts_with("fnis") => Some("FNIS"),
        "scripts" if name.starts_with("dyndolod") => Some("DynDOLOD"),
        "skse" if parts.contains(&"dyndolod_data") => Some("DynDOLOD"),
        "skse" | "mcm" | "shadercache" | "celloffsets" | "jcuser" | "netscriptframework" => Some(GAME),
        _ => None,
    }
}

/// What a file of Overwrite is (`rel`: as listed; `tool`: [`tool_of`]): the try-on's kinds
/// (settings the mods wrote, caches, logs, per-character data), then the caches and settings of
/// the generators, then their output («generated»).
pub(crate) fn kind_of(rel: &str, tool: Option<&str>) -> OverwriteKind {
    use crate::tryon::model::FileKind as F;
    match crate::tryon::overwrite::kind_of(rel, &HashSet::new()) {
        F::Settings => return OverwriteKind::Settings,
        F::Cache => return OverwriteKind::Cache,
        F::Log => return OverwriteKind::Log,
        F::SaveData => return OverwriteKind::SaveData,
        F::Other => {}
    }
    let folded = fold_case(rel).replace('/', "\\");
    let parts: Vec<&str> = folded.split('\\').collect();
    let name = parts.last().copied().unwrap_or("");
    let ext = name.rsplit_once('.').map_or("", |(_, x)| x);
    let top = if parts.len() > 1 { parts[0] } else { "" };
    if (matches!(top, "nemesis_engine" | "pandora_engine") && parts.contains(&"cache")) || top.ends_with("edit cache") {
        return OverwriteKind::Cache;
    }
    if top == "calientetools" {
        return match ext {
            "xml" => OverwriteKind::Settings,
            "txt" if name.starts_with("log") => OverwriteKind::Log,
            _ => OverwriteKind::Other,
        };
    }
    if top.ends_with("edit backups") {
        return OverwriteKind::Other;
    }
    match tool {
        Some(t) if t != GAME => OverwriteKind::Generated,
        _ => OverwriteKind::Other,
    }
}

/// The owner of `rel`: the highest-priority enabled mod of the index that ships it (never a
/// separator, the game's Data or Overwrite).
pub(crate) fn owner_of(index: &ConflictIndex, rel: &str) -> Option<String> {
    let origins = index.origins();
    index
        .providers(rel)?
        .iter()
        .rev()
        .map(|&o| &origins[o as usize])
        .find(|o| o.kind == OriginKind::Mod && ModKind::from_folder_name(&o.name) != ModKind::Separator)
        .map(|o| o.name.clone())
}

/// The top folders of `files`, biggest first, each with the program most of its files point to.
fn folders_of(files: &[OwFile], e: Engines) -> Vec<OverwriteFolder> {
    struct Acc {
        folder: String,
        files: usize,
        bytes: u64,
        tools: HashMap<&'static str, usize>,
    }
    let mut by: HashMap<String, Acc> = HashMap::new();
    for f in files {
        let top = f.rel.split('\\').next().unwrap_or("").to_string();
        let a = by.entry(fold_case(&top).into_owned()).or_insert_with(|| Acc {
            folder: top,
            files: 0,
            bytes: 0,
            tools: HashMap::new(),
        });
        a.files += 1;
        a.bytes += f.bytes;
        if let Some(t) = tool_of(&fold_case(&f.rel), e) {
            *a.tools.entry(t).or_default() += 1;
        }
    }
    let mut out: Vec<OverwriteFolder> = by
        .into_values()
        .map(|a| OverwriteFolder {
            tool: a
                .tools
                .iter()
                .max_by(|x, y| x.1.cmp(y.1).then_with(|| y.0.cmp(x.0)))
                .map(|(t, _)| (*t).to_string()),
            folder: a.folder,
            files: a.files,
            bytes: a.bytes,
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| fold_case(&a.folder).cmp(&fold_case(&b.folder))));
    out
}

/// Moves the file `from` to `to`, never over an existing entry: a write-through rename; across
/// volumes a flushed copy next to `to` renamed into place, then `from` removed (when that fails,
/// the copy goes again and the error is returned). The folders of `to` are made.
pub(crate) fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    if let Some(p) = to.parent() {
        fs::create_dir_all(p)?;
    }
    match durable_rename_dir(from, to) {
        Ok(()) => return Ok(()),
        Err(e) if e.raw_os_error().is_some_and(|c| EXISTS.contains(&c)) => {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, e));
        }
        Err(e) if e.raw_os_error() != Some(NOT_SAME_DEVICE) => return Err(e),
        Err(_) => {}
    }
    let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = to.with_file_name(format!(".{name}.dxmod-move.{}", std::process::id()));
    let copied = fs::copy(from, &tmp).and_then(|_| {
        if let Ok(f) = fs::OpenOptions::new().write(true).open(&tmp) {
            f.sync_all()?;
        }
        durable_rename_dir(&tmp, to)
    });
    if let Err(e) = copied {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::remove_file(from) {
        let _ = fs::remove_file(to);
        return Err(e);
    }
    Ok(())
}

/// Removes the folders below `root` on the way to `rels` that are empty now, deepest first;
/// never `root` itself, never a folder that still holds anything.
pub(crate) fn prune_empty(root: &Path, rels: &[&str]) {
    let mut dirs: HashSet<String> = HashSet::new();
    for r in rels {
        let mut cur = *r;
        while let Some((parent, _)) = cur.rsplit_once('\\') {
            dirs.insert(parent.to_string());
            cur = parent;
        }
    }
    let mut dirs: Vec<String> = dirs.into_iter().collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.matches('\\').count()));
    for d in dirs {
        // `remove_dir` removes only an empty folder.
        let _ = fs::remove_dir(root.join(&d));
    }
}

/// Why files stayed where they were.
#[derive(Default)]
struct Skips {
    /// The name is taken at the target.
    clash: Vec<String>,
    /// Not in Overwrite (any more).
    missing: Vec<String>,
    /// No enabled mod ships the path.
    ownerless: Vec<String>,
    /// The owner is no longer an enabled mod with a folder.
    owner_gone: Vec<String>,
    /// The move failed (held by another program…): path and error.
    failed: Vec<(String, String)>,
}

impl Skips {
    fn add_error(&mut self, rel: &str, e: &io::Error) {
        if e.kind() == io::ErrorKind::AlreadyExists {
            self.clash.push(rel.to_string());
        } else {
            self.failed.push((rel.to_string(), e.to_string()));
        }
    }

    /// `OverwriteResult.skipped`: at most [`SKIPPED_MAX`] paths.
    fn paths(&self) -> Vec<String> {
        self.clash
            .iter()
            .chain(self.failed.iter().map(|(p, _)| p))
            .chain(&self.owner_gone)
            .chain(&self.ownerless)
            .chain(&self.missing)
            .take(SKIPPED_MAX)
            .cloned()
            .collect()
    }

    fn is_empty(&self) -> bool {
        self.clash.is_empty()
            && self.missing.is_empty()
            && self.ownerless.is_empty()
            && self.owner_gone.is_empty()
            && self.failed.is_empty()
    }

    /// « Остались в Overwrite: …» (`clash_text`: where the taken names are).
    fn text(&self, clash_text: &str) -> String {
        if self.is_empty() {
            return String::new();
        }
        let mut parts = Vec::new();
        let mut add = |list: &[String], why: &str| {
            if !list.is_empty() {
                parts.push(format!("{} — {why} ({})", list.len(), names_text(list)));
            }
        };
        add(&self.ownerless, "их нет ни в одном включённом моде");
        add(&self.clash, clash_text);
        add(&self.owner_gone, "их мод выключен или без папки");
        add(&self.missing, "их уже нет в Overwrite");
        let failed: Vec<String> = self.failed.iter().map(|(p, e)| format!("{p}: {e}")).collect();
        add(&failed, "не удалось перенести, возможно, файл открыт другой программой");
        format!(" Остались на месте: {}.", parts.join("; "))
    }
}

/// «a, b, c и ещё N».
fn names_text(list: &[String]) -> String {
    let shown: Vec<&str> = list.iter().take(NAMES_IN_TEXT).map(String::as_str).collect();
    let mut s = shown.join(", ");
    if list.len() > NAMES_IN_TEXT {
        s.push_str(&format!(" и ещё {}", list.len() - NAMES_IN_TEXT));
    }
    s
}

fn files_text(n: usize) -> String {
    crate::ru::count(n, ["файл", "файла", "файлов"])
}

/// `dxmod\replaced\<name>` for a message.
fn replaced_text(dir: &Path) -> String {
    format!(
        "dxmod\\{REPLACED_DIR}\\{}",
        dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    )
}

/// What a locked write did.
struct Done {
    moved: usize,
    skips: Skips,
    moved_to: Option<PathBuf>,
    mod_id: Option<u32>,
    /// Mod folders that got files.
    touched: Vec<PathBuf>,
    /// For «Вернуть в моды»: files per mod.
    per_mod: Vec<(String, usize)>,
    inst: Option<Arc<doryx_core::Instance>>,
    profile: String,
}

impl Done {
    fn nothing(skips: Skips) -> Done {
        Done {
            moved: 0,
            skips,
            moved_to: None,
            mod_id: None,
            touched: Vec::new(),
            per_mod: Vec::new(),
            inst: None,
            profile: String::new(),
        }
    }
}

impl Core {
    /// The refusals of an Overwrite write or a hidden-file change before the session lock.
    pub(crate) fn ow_refusal(&self) -> AppResult<Arc<doryx_core::Instance>> {
        self.le_refusal()?;
        let inst = self.with_session(|s| Ok(s.instance.clone()))?;
        if self.le_hunt(&inst) {
            return Err(AppError::new(HUNT));
        }
        Ok(inst)
    }

    /// The same, again under the session lock.
    pub(crate) fn ow_refusal_in(&self, s: &Session) -> AppResult<()> {
        self.le_refusal_in(s)?;
        if self.le_hunt(&s.instance) {
            return Err(AppError::new(HUNT));
        }
        Ok(())
    }

    /// `getOverwrite`: see the module docs. Read-only (works while MO2 runs).
    pub fn get_overwrite(&self) -> AppResult<OverwriteInfo> {
        self.wait_ready();
        let root = self.with_session(|s| Ok(s.instance.paths.overwrite.clone()))?;
        let mut files = list_files(&root);
        let engines = Engines::of(&files);
        let bytes = files.iter().map(|f| f.bytes).sum();
        let folders = folders_of(&files, engines);
        let total = files.len();
        files.sort_by(|a, b| b.mtime_ms.cmp(&a.mtime_ms).then_with(|| fold_case(&a.rel).cmp(&fold_case(&b.rel))));
        files.truncate(ENTRIES_MAX);
        let index = if files.is_empty() { None } else { Some(self.providers_index()?) };
        let entries = files
            .into_iter()
            .map(|f| {
                let tool = tool_of(&fold_case(&f.rel), engines);
                OverwriteEntry {
                    kind: kind_of(&f.rel, tool),
                    owner: index.as_ref().and_then(|i| owner_of(i, &f.rel)),
                    modified: crate::tryon::iso(f.mtime_ms),
                    bytes: f.bytes,
                    path: f.rel,
                }
            })
            .collect();
        Ok(OverwriteInfo {
            files: total,
            bytes,
            folders,
            entries,
            truncated: total > ENTRIES_MAX,
        })
    }

    /// The Overwrite folder (made when it is missing, as MO2 does).
    pub fn overwrite_folder(&self) -> AppResult<PathBuf> {
        self.wait_ready();
        let dir = self.with_session(|s| Ok(s.instance.paths.overwrite.clone()))?;
        fs::create_dir_all(&dir)
            .map_err(|e| AppError::new(format!("Папка Overwrite {} не создана: {e}", dir.display())))?;
        Ok(dir)
    }

    /// `openOverwriteFolder`: Explorer on the Overwrite folder.
    pub fn open_overwrite_folder(&self) -> AppResult<()> {
        let dir = self.overwrite_folder()?;
        self.log(&format!("open overwrite folder: {}", dir.display()));
        crate::folders::open_in_explorer(&dir)
    }

    // ------------------------------------------------------------------ create a mod

    /// `createModFromOverwrite`: see the module docs.
    pub fn create_mod_from_overwrite(
        self: &Arc<Self>,
        raw: &str,
        paths: Option<&[String]>,
        at: Option<i64>,
    ) -> AppResult<OverwriteResult> {
        self.wait_ready();
        let clean = names::clean(raw, Kind::Mod).map_err(AppError::new)?;
        let paths = clean_paths(paths)?;
        self.with_session(|s| {
            if names::taken(&s.instance.paths.mods, s.profile.mods.iter().map(|m| m.name.as_str()), &clean, None) {
                return Err(AppError::new(names::taken_text(&clean, Kind::Mod)));
            }
            Ok(())
        })?;
        let mut op = self.timeline_op(TimelineEventKind::Edit);
        self.ow_refusal()?;
        let _install = self.le_install()?;
        let guard = self.begin_list_write()?;
        let r = self.with_session_mut(|s| Ok(self.ow_create_locked(s, &clean, paths.as_deref(), at)))?;
        let done = match r {
            Ok(d) => d,
            Err(f) => {
                if f.changed {
                    op.always();
                    drop(op);
                    drop(guard);
                    self.le_changed();
                } else {
                    op.discard();
                }
                return Err(f.error);
            }
        };
        if let Some(inst) = &done.inst {
            self.timeline_folders_outside(inst, std::slice::from_ref(&clean));
            // Placed by the owner: the auto sort does not place it again.
            self.sort_note_installed(&inst.dir, &done.profile, std::slice::from_ref(&clean), &[]);
        }
        let head = format!("Создан мод «{clean}» из Overwrite: {}", files_text(done.moved));
        let message = format!("{head}.{}", done.skips.text("такие файлы уже есть в новом моде"));
        op.fresh();
        op.set_title(head);
        op.set_detail(done.moved_to.as_ref().map(|d| format!("Папка мода: {}", d.display())));
        let event = op.finish();
        drop(guard);
        self.log(&format!("overwrite: mod «{clean}» created from {} files", done.moved));
        self.le_changed();
        Ok(OverwriteResult {
            moved: done.moved,
            skipped: done.skips.paths(),
            moved_to: done.moved_to.map(|d| d.display().to_string()),
            mod_id: done.mod_id,
            message,
            timeline_event_id: event.map(|e| e.id),
        })
    }

    fn ow_create_locked(
        &self,
        s: &mut Session,
        clean: &str,
        paths: Option<&[String]>,
        at: Option<i64>,
    ) -> Result<Done, Failure> {
        self.ow_refusal_in(s)?;
        let mods_dir = s.instance.paths.mods.clone();
        if names::taken(&mods_dir, s.profile.mods.iter().map(|m| m.name.as_str()), clean, None) {
            return Err(AppError::new(names::taken_text(clean, Kind::Mod)).into());
        }
        let root = s.instance.paths.overwrite.clone();
        let all = list_files(&root);
        if all.is_empty() {
            return Err(AppError::new(EMPTY).into());
        }
        let (chosen, missing) = select(&all, paths);
        if chosen.is_empty() {
            return Err(AppError::new(format!(
                "Выбранных файлов уже нет в Overwrite ({}) — обновите список.",
                names_text(&missing)
            ))
            .into());
        }
        self.backup_profile_strict(s, reason::LIST_EDIT)?;
        let dir = mods_dir.join(clean);
        fs::create_dir(&dir).map_err(|e| AppError::new(format!("Не удалось создать папку {}: {e}", dir.display())))?;
        let text = crate::tools::overwrites::empty_mod_meta_ini().as_bytes().to_vec();
        let undo_dir = |dir: &Path, moved: &[&str]| {
            prune_empty(dir, moved);
            let _ = fs::remove_file(dir.join("meta.ini"));
            let _ = fs::remove_dir(dir);
        };
        if let Err(e) = meta::write(&dir, &text) {
            undo_dir(&dir, &[]);
            return Err(AppError::new(e).into());
        }
        let mut skips = Skips { missing, ..Skips::default() };
        let mut moved: Vec<&OwFile> = Vec::new();
        let mut tried: Vec<&str> = Vec::new();
        for f in &chosen {
            tried.push(&f.rel);
            match move_file(&f.path, &dir.join(&f.rel)) {
                Ok(()) => moved.push(f),
                Err(e) => skips.add_error(&f.rel, &e),
            }
        }
        if moved.is_empty() {
            undo_dir(&dir, &tried);
            return Err(AppError::new(format!(
                "Ни один файл не перенесён, мод не создан.{}",
                skips.text("такие файлы уже есть в новом моде")
            ))
            .into());
        }
        let mut mods = s.profile.mods.clone();
        let pos = insert_index(&mods, at);
        mods.insert(
            pos,
            ModEntry {
                name: clean.to_string(),
                display_name: clean.to_string(),
                kind: ModKind::Regular,
                is_separator: false,
                priority: 0,
                enabled: true,
                path: Some(dir.clone()),
                reference_file: None,
                in_modlist: true,
                meta: Some(MetaIni::parse(&text)),
                meta_error: None,
            },
        );
        for (i, m) in mods.iter_mut().enumerate() {
            m.priority = i as u32;
        }
        if let Err(e) = s.instance.write_modlist(&s.profile.name, &mods) {
            // The files go back to Overwrite, the folder goes.
            let mut back = true;
            for f in &moved {
                back &= move_file(&dir.join(&f.rel), &f.path).is_ok();
            }
            if back {
                undo_dir(&dir, &tried);
            }
            return Err(Failure {
                error: AppError::new(format!(
                    "Не удалось записать список модов: {}. {}",
                    AppError::from(e),
                    if back {
                        "Файлы возвращены в Overwrite, ничего не изменено.".to_string()
                    } else {
                        format!("Часть файлов осталась в папке {} — верните их в Overwrite сами.", dir.display())
                    }
                )),
                changed: !back,
            });
        }
        let rels: Vec<&str> = moved.iter().map(|f| f.rel.as_str()).collect();
        prune_empty(&root, &rels);
        s.profile.mods = mods;
        s.generation += 1;
        s.sizes_done = false;
        s.rebuild_plugins();
        s.quick.insert(fold_case(clean).into_owned(), crate::install::quick_info(&dir));
        let id = s.ids.assign(clean);
        Ok(Done {
            moved: moved.len(),
            skips,
            moved_to: Some(dir.clone()),
            mod_id: Some(id),
            touched: vec![dir],
            per_mod: Vec::new(),
            inst: Some(s.instance.clone()),
            profile: s.profile.name.clone(),
        })
    }

    // -------------------------------------------------------------- back into mods

    /// `moveOverwriteToMods`: see the module docs.
    pub fn move_overwrite_to_mods(self: &Arc<Self>, paths: Option<&[String]>) -> AppResult<OverwriteResult> {
        self.wait_ready();
        let paths = clean_paths(paths)?;
        let mut op = self.timeline_op(TimelineEventKind::Edit);
        self.ow_refusal()?;
        let _install = self.le_install()?;
        let guard = self.begin_list_write()?;
        let index = self.providers_index()?;
        let done = match self.with_session_mut(|s| self.ow_sync_locked(s, &index, paths.as_deref())) {
            Ok(d) => d,
            Err(e) => {
                op.discard();
                return Err(e);
            }
        };
        let head = if done.moved == 0 {
            "Вернуть в моды нечего".to_string()
        } else {
            format!("Возвращено в моды: {}", files_text(done.moved))
        };
        let kept = done
            .moved_to
            .as_ref()
            .map(|d| format!(" Прежние копии этих файлов из модов — в {}.", replaced_text(d)))
            .unwrap_or_default();
        let message = format!("{head}.{kept}{}", done.skips.text("на их месте в моде папка"));
        let event = if done.moved > 0 {
            op.fresh();
            op.set_title(format!("Overwrite: возвращено в моды {}", files_text(done.moved)));
            let mut detail: Vec<String> = done.per_mod.iter().map(|(m, n)| format!("«{m}»: {n}")).collect();
            if let Some(d) = &done.moved_to {
                detail.push(format!("прежние копии — в {}", d.display()));
            }
            op.set_detail(Some(detail.join("; ")));
            op.finish()
        } else {
            op.discard();
            None
        };
        drop(guard);
        self.ow_followed(&done);
        Ok(OverwriteResult {
            moved: done.moved,
            skipped: done.skips.paths(),
            moved_to: done.moved_to.map(|d| d.display().to_string()),
            mod_id: None,
            message,
            timeline_event_id: event.map(|e| e.id),
        })
    }

    fn ow_sync_locked(&self, s: &mut Session, index: &ConflictIndex, paths: Option<&[String]>) -> AppResult<Done> {
        self.ow_refusal_in(s)?;
        let root = s.instance.paths.overwrite.clone();
        let all = list_files(&root);
        if all.is_empty() {
            return Ok(Done::nothing(Skips::default()));
        }
        let (chosen, missing) = select(&all, paths);
        let mut skips = Skips { missing, ..Skips::default() };
        // The owner of each file, and its folder in the open profile now.
        let mut todo: Vec<(&OwFile, String, PathBuf)> = Vec::new();
        for f in chosen {
            let Some(owner) = owner_of(index, &f.rel) else {
                skips.ownerless.push(f.rel.clone());
                continue;
            };
            let dir = s
                .profile
                .mods
                .iter()
                .find(|m| eq_fold(&m.name, &owner) && m.enabled && m.kind == ModKind::Regular)
                .and_then(|m| m.path.clone())
                .filter(|p| p.is_dir());
            match dir {
                Some(d) => todo.push((f, owner, d)),
                None => skips.owner_gone.push(f.rel.clone()),
            }
        }
        if todo.is_empty() {
            return Ok(Done::nothing(skips));
        }
        // The lists do not change: the operation notes it itself.
        self.timeline_note(s, reason::LIST_EDIT);
        let replaced = instance_data_dir(&s.instance).join(REPLACED_DIR);
        let mut kept_root: Option<PathBuf> = None;
        let mut moved: Vec<&str> = Vec::new();
        let mut per_mod: Vec<(String, usize)> = Vec::new();
        let mut touched: Vec<PathBuf> = Vec::new();
        for (f, owner, dir) in todo {
            let dest = dir.join(&f.rel);
            let meta = fs::symlink_metadata(&dest).ok();
            if meta.as_ref().is_some_and(|m| m.is_dir()) {
                skips.clash.push(f.rel.clone());
                continue;
            }
            // The mod's own copy goes aside first.
            let kept = if meta.is_some() {
                let base = kept_root.get_or_insert_with(|| free_path(&replaced, "overwrite-sync")).clone();
                let to = base.join(&owner).join(&f.rel);
                if let Err(e) = move_file(&dest, &to) {
                    skips.failed.push((f.rel.clone(), format!("копия мода «{owner}» не убрана: {e}")));
                    continue;
                }
                Some(to)
            } else {
                None
            };
            if let Err(e) = move_file(&f.path, &dest) {
                let back = kept.as_ref().is_none_or(|k| move_file(k, &dest).is_ok());
                let note = match (&kept, back) {
                    (Some(k), false) => format!("; прежняя копия мода осталась в {}", k.display()),
                    _ => String::new(),
                };
                skips.failed.push((f.rel.clone(), format!("{e}{note}")));
                continue;
            }
            moved.push(&f.rel);
            match per_mod.iter_mut().find(|(m, _)| eq_fold(m, &owner)) {
                Some((_, n)) => *n += 1,
                None => per_mod.push((owner.clone(), 1)),
            }
            if !touched.contains(&dir) {
                touched.push(dir);
            }
        }
        prune_empty(&root, &moved);
        // The folder of the mods' copies exists only when a copy went there.
        let kept_root = kept_root.filter(|k| k.is_dir());
        if !moved.is_empty() {
            self.ow_session_follows(s, &touched);
        }
        Ok(Done {
            moved: moved.len(),
            skips,
            moved_to: kept_root,
            mod_id: None,
            touched,
            per_mod,
            inst: Some(s.instance.clone()),
            profile: s.profile.name.clone(),
        })
    }

    // ------------------------------------------------------------------------ clear

    /// `clearOverwrite`: see the module docs.
    pub fn clear_overwrite(self: &Arc<Self>, paths: Option<&[String]>) -> AppResult<OverwriteResult> {
        self.wait_ready();
        let paths = clean_paths(paths)?;
        let mut op = self.timeline_op(TimelineEventKind::Edit);
        self.ow_refusal()?;
        let _install = self.le_install()?;
        let guard = self.begin_list_write()?;
        let done = match self.with_session_mut(|s| self.ow_clear_locked(s, paths.as_deref())) {
            Ok(d) => d,
            Err(e) => {
                op.discard();
                return Err(e);
            }
        };
        let place = done.moved_to.as_ref().map(|d| replaced_text(d)).unwrap_or_default();
        let head = if done.moved == 0 {
            "Убирать из Overwrite нечего".to_string()
        } else {
            format!("Из Overwrite убрано файлов: {} — они в {place}", done.moved)
        };
        let message = format!("{head}.{}", done.skips.text("такие файлы уже есть там"));
        let event = if done.moved > 0 {
            op.fresh();
            op.set_title(format!("Overwrite: убрано {}", files_text(done.moved)));
            op.set_detail(done.moved_to.as_ref().map(|d| format!("Файлы перенесены в {}", d.display())));
            op.finish()
        } else {
            op.discard();
            None
        };
        drop(guard);
        self.ow_followed(&done);
        Ok(OverwriteResult {
            moved: done.moved,
            skipped: done.skips.paths(),
            moved_to: done.moved_to.map(|d| d.display().to_string()),
            mod_id: None,
            message,
            timeline_event_id: event.map(|e| e.id),
        })
    }

    fn ow_clear_locked(&self, s: &mut Session, paths: Option<&[String]>) -> AppResult<Done> {
        self.ow_refusal_in(s)?;
        let root = s.instance.paths.overwrite.clone();
        let all = list_files(&root);
        if all.is_empty() {
            return Ok(Done::nothing(Skips::default()));
        }
        let (chosen, missing) = select(&all, paths);
        let mut skips = Skips { missing, ..Skips::default() };
        if chosen.is_empty() {
            return Ok(Done::nothing(skips));
        }
        // The lists do not change: the operation notes it itself.
        self.timeline_note(s, reason::LIST_EDIT);
        let target = free_path(&instance_data_dir(&s.instance).join(REPLACED_DIR), "overwrite");
        let mut moved: Vec<&str> = Vec::new();
        for f in chosen {
            match move_file(&f.path, &target.join(&f.rel)) {
                Ok(()) => moved.push(&f.rel),
                Err(e) => skips.add_error(&f.rel, &e),
            }
        }
        prune_empty(&root, &moved);
        if !moved.is_empty() {
            self.ow_session_follows(s, &[]);
        }
        Ok(Done {
            moved: moved.len(),
            skips,
            moved_to: (!moved.is_empty()).then_some(target),
            mod_id: None,
            touched: Vec::new(),
            per_mod: Vec::new(),
            inst: Some(s.instance.clone()),
            profile: s.profile.name.clone(),
        })
    }

    // -------------------------------------------------------------------- follow-up

    /// Under the session lock, after files moved: the virtual Data changed (conflict index,
    /// plugins of Overwrite's root), the sizes and facts of `touched` mods too.
    pub(crate) fn ow_session_follows(&self, s: &mut Session, touched: &[PathBuf]) {
        s.generation += 1;
        s.sizes_done = false;
        s.rebuild_plugins();
        for dir in touched {
            if let Some(m) = s.profile.mods.iter().find(|m| m.path.as_deref() == Some(dir.as_path())) {
                s.quick.insert(fold_case(&m.name).into_owned(), crate::install::quick_info(dir));
            }
        }
    }

    /// After the session lock: the size cache forgets the touched mods, the UI and the background
    /// work follow (only when a file moved).
    fn ow_followed(self: &Arc<Self>, done: &Done) {
        if done.moved == 0 {
            return;
        }
        {
            let mut sizes = lock(&self.size_cache);
            for d in &done.touched {
                sizes.remove(d);
            }
        }
        self.log(&format!(
            "overwrite: {} files moved{}",
            done.moved,
            done.moved_to.as_ref().map(|d| format!(" ({})", d.display())).unwrap_or_default()
        ));
        self.le_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_that_could_leave_the_root_are_refused() {
        assert_eq!(clean_rel("SKSE/Plugins\\a.ini").as_deref(), Some(r"SKSE\Plugins\a.ini"));
        assert_eq!(clean_rel(r"\meshes\").as_deref(), Some("meshes"));
        assert_eq!(clean_rel("Мой пресет.xml").as_deref(), Some("Мой пресет.xml"));
        for bad in [
            "", "\\", "..", r"a\..\b", r"a\.\b", r"a\.. \b", r"a\...", "C:\\x", "a:stream", r"a\\b", "a\u{1}b", "a*", "dir.\\x",
            "dir \\x",
        ] {
            assert_eq!(clean_rel(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn tools_and_kinds() {
        let e = Engines::default();
        let t = |p: &str| tool_of(&fold_case(p), e);
        assert_eq!(t(r"Nemesis_Engine\cache\animationdata.txt"), Some("Nemesis"));
        assert_eq!(t(r"Pandora_Engine\PreviousOutput.txt"), Some("Pandora"));
        assert_eq!(t(r"CalienteTools\BodySlide\SliderPresets\Мой.xml"), Some("BodySlide"));
        assert_eq!(t("Synthesis.esp"), Some("Synthesis"));
        assert_eq!(t("DynDOLOD.esp"), Some("DynDOLOD"));
        assert_eq!(t(r"SSEEdit Cache\Skyrim.esm.refcache"), Some("xEdit"));
        assert_eq!(t(r"meshes\lod\x.bto"), Some("DynDOLOD"));
        assert_eq!(t(r"textures\terrain\x.dds"), Some("xLODGen"));
        assert_eq!(t(r"meshes\armor\a\b.nif"), Some("BodySlide"));
        assert_eq!(t(r"meshes\actors\character\behaviors\0_master.hkx"), Some("Nemesis / Pandora"));
        let pandora = Engines { nemesis: false, pandora: true };
        assert_eq!(tool_of(r"meshes\actors\character\behaviors\0_master.hkx", pandora), Some("Pandora"));
        assert_eq!(t(r"meshes\actors\character\behaviors\FNIS_Mod_Behavior.hkx"), Some("FNIS"));
        assert_eq!(t(r"SKSE\Plugins\x.log"), Some(GAME));
        assert_eq!(t(r"SKSE\Plugins\DynDOLOD_Data\a.txt"), Some("DynDOLOD"));
        assert_eq!(t(r"interface\translations\a.txt"), None);
        assert_eq!(t("ccvsvsse003-necroarts.esl"), None);
        let k = |p: &str| kind_of(p, t(p));
        assert_eq!(k(r"SKSE\Plugins\ConsoleUtilSSE.log"), OverwriteKind::Log);
        assert_eq!(k(r"SKSE\Plugins\StorageUtilData\MCM.json"), OverwriteKind::SaveData);
        assert_eq!(k(r"MCM\Settings\SkyUI_SE.ini"), OverwriteKind::Settings);
        assert_eq!(k(r"meshes\actors\character\behaviors\0_master.hkx"), OverwriteKind::Generated);
        assert_eq!(k(r"Nemesis_Engine\cache\animationdata.txt"), OverwriteKind::Cache);
        assert_eq!(k(r"textures\actors\character\female\femalebody_1.dds"), OverwriteKind::Other);
        assert_eq!(k(r"CalienteTools\BodySlide\SliderPresets\Мой пресет.xml"), OverwriteKind::Settings);
        assert_eq!(k(r"CalienteTools\BodySlide\Log_BS.txt"), OverwriteKind::Log);
        assert_eq!(k(r"SKSE\Plugins\BSAMemoryMap_cache\x.decomp"), OverwriteKind::Cache);
        assert_eq!(k(r"CellOffsets\a.fco"), OverwriteKind::Cache);
        assert_eq!(k("Synthesis.esp"), OverwriteKind::Generated);
        assert_eq!(k(r"Scripts\Source\TestScript.psc"), OverwriteKind::Other);
        assert_eq!(k(r"SKSE\Plugins\wheeler\user\a.dat"), OverwriteKind::Other);
    }

    #[test]
    fn names_in_a_message() {
        let l: Vec<String> = (1..=7).map(|i| format!("f{i}")).collect();
        assert_eq!(names_text(&l[..2]), "f1, f2");
        assert_eq!(names_text(&l), "f1, f2, f3, f4, f5 и ещё 2");
        assert_eq!(files_text(1), "1 файл");
        assert_eq!(files_text(3), "3 файла");
        assert_eq!(files_text(11), "11 файлов");
    }
}
