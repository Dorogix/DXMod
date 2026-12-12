//! «Рецепты», stage D1 «План установки»: a `.dxrecipe` ([`super::read`]) laid against THIS build —
//! its mods folder, its Downloads, its profiles. OFFLINE and read-only: nothing is written (the
//! read recipe and the bundle comparisons are kept in memory by file path, size and time).
//!
//! What a line does (`RecipeInstallAction`, the contract's comment):
//! - **Nexus**: «have» when a folder of the name has a `meta.ini` naming the same file —
//!   `[installedFiles]` (the page's or a page-less entry) has the file id, or `installationFile` is
//!   the recipe's archive name. A folder of another Nexus page, or whose file id / archive name can
//!   be compared and differs, holds another file: the recipe's mod goes next to it as
//!   «<name> (рецепт)» (« (рецепт 2)» …, never a name of another line or of an existing entry). With
//!   nothing to compare (neither side has an id, nor both an archive name) the folder counts, with a
//!   note. A name held by another file: the existing «<name> (рецепт …)» folders are looked at first,
//!   in order — one that holds the recipe's file is the mod («have» there; never a folder of another
//!   line of the recipe). Not «have»: «install» when Downloads has the archive (its `.meta` names the page and the
//!   file; else the same archive name, and the same size when the recipe knows it); «choose» without
//!   a file id and an archive name; else «download».
//! - **manual**: «have» when the folder's `installationFile` is the recipe's archive name (nothing to
//!   compare: the folder counts, with a note); «install» when Downloads has that archive (name and
//!   size); else «manual» with the recipe's link.
//! - **bundle**: «have» when the folder holds the same files (paths and sizes, then CRC-32 against
//!   the zip's), else «bundled» (next to the folder when there is one).
//! - **base**: «have» when the folder is there, else «missing». **generated** → «generate»,
//!   **game** → «game», **dxmod** → «dxmod»; separators → «separator».
//! - A source this DXMod does not know → «manual» without a link (a folder of the name: «have»).
//! - A line with a collection's binary patches («Коллекции Nexus» E4) is never «have»: the patches
//!   would change a folder other profiles use, so its mod is always installed into its own folder
//!   (a taken name: «<name> (рецепт)», no folder beside is reused).
//!
//! The rest: counts per action, the downloads (each file once) and the free account's presses,
//! the space against the drive of the mods folder, the game version against the recipe's, the new
//! profile's name, Russian warnings.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use doryx_core::metaini::MetaIni;
use doryx_core::text::{eq_fold, fold_case};
use rayon::prelude::*;

use super::check::FREE_SPEED;
use super::read::{self, BundleFile, Line, RecipeFile, Source};
use super::scan::{archive_name, runtime_of, web_link};
use crate::api::{
    RecipeCheckState, RecipeIniTweak, RecipeInstallAction as Act, RecipeInstallCollection, RecipePlanNewer, RecipePlanPatches,
    RecipeInstallCount, RecipeInstallDownload, RecipeInstallGame, RecipeInstallInfo,
    RecipeInstallNexus, RecipeInstallOptions, RecipeInstallPlan, RecipeInstallPlugins,
    RecipeInstallProfile, RecipeInstallRow, RecipeInstallSpace, RecipeScope, TaskOutcome,
};
use crate::error::{AppError, AppResult};
use crate::ru;
use crate::state::{Core, lock};

/// Task of `planRecipeInstall`.
pub const TASK_OPEN: &str = "recipe-open";
/// The mark of a recipe's mod put next to a folder of the same name.
pub const RENAMED: &str = "рецепт";
/// Longest name of the new profile.
pub const PROFILE_MAX: usize = 80;
pub const NEED_FULL_PATH: &str = "Укажите полный путь к файлу рецепта.";
pub const LINK_ONLY_WEB: &str = "Открываются только ссылки http и https.";
pub const PROFILE_EMPTY: &str = "Укажите имя нового профиля.";
pub const PROFILE_TAKEN: &str = "Профиль с таким именем уже есть: рецепт ставится только в новый профиль.";
pub const PROFILE_CHARS: &str = "В имени профиля нельзя использовать символы < > : \" / \\ | ? *.";
pub const PROFILE_LONG: &str = "Имя профиля длиннее 80 символов.";
pub const PROFILE_END: &str = "Имя профиля не может кончаться точкой.";
pub const PROFILE_DEVICE: &str = "Такое имя Windows не даёт папкам: CON, PRN, AUX, NUL, COM1–COM9, LPT1–LPT9.";
pub const NOTE_NO_COMPARE: &str = "Сверить файл не с чем: папка с этим именем считается тем же модом.";
pub const NOTE_SAME_FILES: &str = "Такие же файлы уже стоят: папка берётся как есть.";
pub const NOTE_CHOOSE: &str = "Рецепт не называет файл: выберите нужный на странице мода при скачивании.";
pub const NOTE_BY_NAME: &str = "Рецепт называет только архив: DXMod найдёт файл на странице по его имени.";
pub const NOTE_MANUAL: &str = "Файла нет на Nexus: скачайте его по ссылке сами, DXMod подхватит архив из «Загрузок».";
pub const NOTE_LINKLESS: &str = "Автор не оставил ссылку: спросите у автора рецепта, где взять файл.";
pub const NOTE_NO_SOURCE: &str = "В рецепте у этого мода нет источника: спросите у автора рецепта, где взять файл.";
pub const NOTE_BROKEN_SOURCE: &str = "Источник этого мода в рецепте испорчен: спросите у автора рецепта, где взять файл.";
pub const NOTE_NO_FILES: &str = "Файлов этого мода в рецепте нет: спросите у автора рецепта.";
pub const NOTE_ARCHIVE_NO_SIZE: &str = "Архив найден в «Загрузках» по имени: размера в рецепте нет.";
pub const NOTE_ARCHIVE_OTHER_SIZE: &str = "В «Загрузках» есть архив с этим именем, но другого размера: он не подходит.";
pub const NOTE_ARCHIVED: &str = "Автор отметил файл как «в архиве»: на бесплатном аккаунте его, скорее всего, не скачать.";
pub const NOTE_OLD: &str = "Файл среди старых версий на странице мода: скачать его ещё можно.";
pub const NOTE_GONE: &str = "Автор рецепта не нашёл этот файл на Nexus: его, возможно, уже не скачать.";
/// Largest `.meta` of a download read (real ones are a few KB).
const MAX_META: u64 = 1 << 20;

// ------------------------------------------------------------------------ runtime state

/// Which file a read recipe is of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileKey {
    pub(super) path: String,
    pub(super) len: u64,
    pub(super) modified: Option<SystemTime>,
}

impl FileKey {
    pub(super) fn of(path: &Path) -> Option<FileKey> {
        let m = std::fs::metadata(path).ok()?;
        Some(FileKey {
            path: fold_case(&doryx_core::paths::absolute(path).to_string_lossy()).into_owned(),
            len: m.len(),
            modified: m.modified().ok(),
        })
    }

    pub(super) fn id(&self) -> u64 {
        let mut h = std::hash::DefaultHasher::new();
        self.hash(&mut h);
        h.finish()
    }
}

/// Folded folder path + recipe → (stamp of the folder's files, the same files).
#[derive(Default)]
pub struct BundleCache(Mutex<HashMap<(u64, String), (u64, bool)>>);

/// «Рецепты» D: the last recipe read, the bundle comparisons, the recipe file of each plan.
#[derive(Default)]
pub struct InstallRuntime {
    file: Mutex<Option<(FileKey, Arc<RecipeFile>)>>,
    bundles: BundleCache,
    /// The file each plan was made of (D2 installs only a recipe unchanged since): folded path →
    /// its key then.
    planned: Mutex<HashMap<String, FileKey>>,
}

/// A plan with what it was made of.
pub(super) struct Planned {
    /// The file as it was when read (`None`: it changed while it was read).
    pub file_key: Option<FileKey>,
    pub file: Arc<RecipeFile>,
    pub build: Build,
    pub plan: RecipeInstallPlan,
}

// ------------------------------------------------------------------------ this build

/// What the plan needs of this build.
#[derive(Debug, Clone)]
pub struct Build {
    pub mods_dir: PathBuf,
    pub downloads_dir: PathBuf,
    /// The profiles (folder names).
    pub profiles: Vec<String>,
    /// The game's version as a recipe states it (`1.6.1170`).
    pub runtime: Option<String>,
    /// What the last account check of the session said.
    pub premium: Option<bool>,
    pub free_bytes: Option<u64>,
    /// `D:` of the mods folder.
    pub drive: String,
    /// `D:` of Downloads.
    pub downloads_drive: String,
}

/// An entry of the mods folder of a line's name.
#[derive(Debug, Clone)]
enum Found {
    /// No entry of that name.
    Absent,
    /// A file, not a folder.
    File,
    /// A folder; its `meta.ini` (when one was read).
    Folder(Option<Box<MetaIni>>),
    /// A folder of a bundled line: whether it holds the same files.
    Files(bool),
}

/// Downloads: archives by folded name, and by the Nexus file their `.meta` names.
#[derive(Debug, Default)]
pub(super) struct Downloads {
    files: HashMap<String, (String, u64)>,
    by_id: HashMap<(i64, i64), String>,
}

fn unfinished(name: &str) -> bool {
    name.to_lowercase().ends_with(doryx_nexus::manager::UNFINISHED)
}

fn skyrim_se(game: Option<&str>) -> bool {
    crate::nexus::is_skyrim_se(game)
        || game.is_some_and(|g| g.trim().eq_ignore_ascii_case("Skyrim Special Edition"))
}

/// The archive file name of `<archive>.meta` (`None` for another file).
fn meta_archive(name: &str) -> Option<&str> {
    let cut = name.len().checked_sub(5)?;
    (name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".meta") && cut > 0).then(|| &name[..cut])
}

pub(super) fn downloads(dir: &Path) -> Downloads {
    let mut out = Downloads::default();
    let mut metas: Vec<(PathBuf, String)> = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else { continue };
        if !m.is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(archive) = meta_archive(&name) {
            if m.len() <= MAX_META {
                metas.push((e.path(), archive.to_string()));
            }
            continue;
        }
        if unfinished(&name) {
            continue;
        }
        out.files.insert(fold_case(&name).into_owned(), (name, m.len()));
    }
    let ids: Vec<((i64, i64), String)> = metas
        .into_par_iter()
        .filter_map(|(meta, archive)| {
            let (real, _) = out.files.get(fold_case(&archive).as_ref())?;
            let d = doryx_install::archive::DownloadMeta::parse(&std::fs::read(&meta).ok()?);
            skyrim_se(d.game_name.as_deref()).then_some(())?;
            Some(((d.mod_id?, d.file_id?), real.clone()))
        })
        .collect();
    out.by_id.extend(ids);
    out
}

impl Downloads {
    /// The archive of a Nexus file: by its `.meta`, else by name (and size when known).
    pub(super) fn find(
        &self,
        ids: Option<(i64, i64)>,
        name: Option<&str>,
        size: Option<u64>,
        notes: &mut Vec<String>,
    ) -> Option<String> {
        if let Some(a) = ids.and_then(|k| self.by_id.get(&k)) {
            return Some(a.clone());
        }
        let (real, len) = self.files.get(fold_case(name?).as_ref())?;
        match size {
            Some(s) if s == *len => Some(real.clone()),
            Some(_) => {
                notes.push(NOTE_ARCHIVE_OTHER_SIZE.into());
                None
            }
            None => {
                notes.push(NOTE_ARCHIVE_NO_SIZE.into());
                Some(real.clone())
            }
        }
    }
}

/// The mods folder: folded name → (the name, is a folder).
type Entries = HashMap<String, (String, bool)>;

fn mod_entries(dir: &Path) -> Entries {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let dir = e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && e.path().is_dir()));
            let name = e.file_name().to_string_lossy().into_owned();
            (fold_case(&name).into_owned(), (name, dir))
        })
        .collect()
}

/// The folders «<name> (рецепт)», «<name> (рецепт N)» of the mods folder: folded `<name>` → (N, the
/// folder), in the order of N.
fn beside_folders(entries: &Entries) -> HashMap<String, Vec<(usize, String)>> {
    let mark = format!(" ({RENAMED}");
    let mut out: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    for (folded, (name, dir)) in entries {
        let Some((base, rest)) = folded.strip_suffix(')').and_then(|s| s.rsplit_once(mark.as_str())) else {
            continue;
        };
        let n = match rest {
            "" => 1,
            r => match r.strip_prefix(' ').and_then(|d| d.parse::<usize>().ok()) {
                Some(n) if n >= 2 => n,
                _ => continue,
            },
        };
        if *dir {
            out.entry(base.to_string()).or_default().push((n, name.clone()));
        }
    }
    for v in out.values_mut() {
        v.sort();
    }
    out
}

fn read_meta(dir: &Path) -> Option<MetaIni> {
    std::fs::read(dir.join("meta.ini")).ok().map(|d| MetaIni::parse(&d))
}

// ------------------------------------------------------------------------ comparisons

/// Whether a folder holds the same file as a recipe line.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Same {
    Yes,
    /// Nothing to compare: the folder counts.
    Unknown,
    /// Another file (its version, when known).
    No(Option<String>),
}

fn version_of(meta: Option<&MetaIni>) -> Option<String> {
    meta.and_then(|m| m.version.clone()).filter(|v| !v.trim().is_empty())
}

/// A Nexus line against a folder's `meta.ini`.
fn same_nexus(meta: Option<&MetaIni>, mod_id: i64, file_id: Option<i64>, file_name: Option<&str>) -> Same {
    let other = || Same::No(version_of(meta));
    let Some(m) = meta else {
        return Same::Unknown;
    };
    let ids: Vec<i64> = m
        .installed_files
        .iter()
        .filter(|f| f.file_id > 0 && (f.mod_id == mod_id || f.mod_id <= 0))
        .map(|f| f.file_id)
        .collect();
    let archive = archive_name(m.installation_file.as_deref());
    let mut compared = false;
    if let Some(id) = file_id
        && !ids.is_empty()
    {
        if ids.contains(&id) {
            return Same::Yes;
        }
        compared = true;
    }
    if let (Some(want), Some(have)) = (file_name, archive.as_deref()) {
        if eq_fold(want, have) {
            return Same::Yes;
        }
        compared = true;
    }
    if compared || crate::nexus::sse_meta_page_id(m).is_some_and(|p| p != mod_id) {
        other()
    } else {
        Same::Unknown
    }
}

/// A manual line against a folder's `meta.ini`: the archive's name.
fn same_manual(meta: Option<&MetaIni>, file_name: Option<&str>) -> Same {
    let have = archive_name(meta.and_then(|m| m.installation_file.as_deref()));
    match (file_name, have.as_deref()) {
        (Some(want), Some(have)) if eq_fold(want, have) => Same::Yes,
        (Some(_), Some(_)) => Same::No(version_of(meta)),
        _ => Same::Unknown,
    }
}

fn crc_of(path: &Path) -> Option<u32> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut crc = flate2::Crc::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            return Some(crc.sum());
        }
        crc.update(&buf[..n]);
    }
}

/// The folder holds the bundle's files: the same paths (case-insensitive) and sizes, then the same
/// CRC-32. Kept in `cache` while the folder's files keep their sizes and times.
fn same_bundle(dir: &Path, files: &[BundleFile], recipe: u64, cache: &BundleCache) -> bool {
    let Ok(tree) = super::export::tree_files(dir, true) else {
        return false;
    };
    let mut h = std::hash::DefaultHasher::new();
    for (rel, abs, size) in &tree {
        fold_case(rel).hash(&mut h);
        size.hash(&mut h);
        std::fs::metadata(abs).and_then(|m| m.modified()).ok().hash(&mut h);
    }
    let stamp = h.finish();
    let key = (recipe, fold_case(&dir.to_string_lossy()).into_owned());
    if let Some((s, same)) = lock(&cache.0).get(&key)
        && *s == stamp
    {
        return *same;
    }
    let same = tree.len() == files.len() && {
        let disk: HashMap<String, (&PathBuf, u64)> = tree
            .iter()
            .map(|(rel, abs, size)| (fold_case(rel).into_owned(), (abs, *size)))
            .collect();
        let pairs: Option<Vec<(&PathBuf, &BundleFile)>> = files
            .iter()
            .map(|f| {
                let (abs, size) = disk.get(fold_case(&f.rel).as_ref())?;
                (*size == f.size).then_some((*abs, f))
            })
            .collect();
        pairs.is_some_and(|p| p.par_iter().all(|(abs, f)| crc_of(abs) == Some(f.crc32)))
    };
    lock(&cache.0).insert(key, (stamp, same));
    same
}

// ------------------------------------------------------------------------ texts

/// The name of a generator for texts.
pub fn tool_label(tool: &str) -> &str {
    match tool {
        "dyndolod" => "DynDOLOD",
        "xlodgen" => "xLODGen",
        "texgen" => "TexGen",
        "grass-cache" => "Grass Cache",
        "bodyslide" => "BodySlide",
        "pandora" => "Pandora",
        "nemesis" => "Nemesis",
        "fnis" => "FNIS",
        "synthesis" => "Synthesis",
        "pgpatcher" => "PGPatcher",
        "eslifier" => "ESLifier",
        "collision-constable" => "Collision Constable",
        "wrye-bash" => "Wrye Bash",
        "mator-smash" => "Mator Smash",
        _ => "генератор",
    }
}

fn generate_note(tool: &str) -> String {
    format!("Пересоберётся после установки: {}.", tool_label(tool))
}

fn game_note(needs: &str) -> String {
    if needs == "base-game" {
        "Часть игры: есть в любой Skyrim Special Edition.".into()
    } else {
        "Часть игры: нужен Skyrim Special Edition с Anniversary Edition.".into()
    }
}

fn dxmod_note(feature: &str) -> String {
    match feature {
        "ru-names" => "DXMod сделает этот мод сам: «Русификатор», русские названия.".into(),
        "mcm-english" => "DXMod сделает этот мод сам: «Русификатор», MCM на английском.".into(),
        _ => "DXMod сделает этот мод сам.".into(),
    }
}

fn unknown_note(kind: Option<&str>) -> String {
    match kind {
        Some(k) => format!("Источник «{k}» этому DXMod незнаком: обновите DXMod."),
        None => "Источник мода этому DXMod незнаком: обновите DXMod.".into(),
    }
}

fn missing_note(base: Option<&str>) -> String {
    match base {
        Some(b) => format!("Мода основной сборки нет в этой сборке: поставьте основу «{b}» или добавьте мод сами."),
        None => "Мода основной сборки нет в этой сборке: поставьте основную сборку или добавьте мод сами.".into(),
    }
}

fn state_note(state: Option<RecipeCheckState>) -> Option<&'static str> {
    match state? {
        RecipeCheckState::Archived => Some(NOTE_ARCHIVED),
        RecipeCheckState::Old => Some(NOTE_OLD),
        RecipeCheckState::Removed | RecipeCheckState::PageGone | RecipeCheckState::NotFound => Some(NOTE_GONE),
        _ => None,
    }
}

/// «около 1 ч 20 мин», «около 7 мин», «меньше минуты».
pub fn duration_text(secs: u64) -> String {
    if secs < 60 {
        return "меньше минуты".into();
    }
    format!("около {}", minutes_text(secs))
}

/// «7 мин», «1 ч», «1 ч 20 мин» (minutes rounded up).
pub fn minutes_text(secs: u64) -> String {
    let min = secs.div_ceil(60).max(1);
    match (min / 60, min % 60) {
        (0, m) => format!("{m} мин"),
        (h, 0) => format!("{h} ч"),
        (h, m) => format!("{h} ч {m} мин"),
    }
}

/// `D:` (or `\\server\share`) of a path.
pub fn drive_of(path: &Path) -> String {
    match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(l) | Prefix::VerbatimDisk(l) => format!("{}:", (l as char).to_ascii_uppercase()),
            Prefix::UNC(s, h) | Prefix::VerbatimUNC(s, h) => {
                format!(r"\\{}\{}", s.to_string_lossy(), h.to_string_lossy())
            }
            _ => p.as_os_str().to_string_lossy().into_owned(),
        },
        _ => String::new(),
    }
}

/// The first three numbers of a version (missing ones are 0).
fn version_parts(v: &str) -> Option<[u64; 3]> {
    let mut out = [0u64; 3];
    let mut any = false;
    for (i, p) in v.trim().split(['.', '-', '+']).take(3).enumerate() {
        out[i] = p.trim().parse().ok()?;
        any = true;
    }
    any.then_some(out)
}

/// The recipe was made by a newer DXMod than this one.
pub fn newer_dxmod(theirs: &str) -> bool {
    match (version_parts(theirs), version_parts(env!("CARGO_PKG_VERSION"))) {
        (Some(t), Some(o)) => t > o,
        _ => false,
    }
}

/// This build's game version against the recipe's.
pub fn game_check(this: Option<&str>, recipe: Option<&str>) -> RecipeInstallGame {
    let this = this.map(str::trim).filter(|s| !s.is_empty());
    let recipe = recipe.map(str::trim).filter(|s| !s.is_empty());
    let (same, note) = match (this, recipe) {
        (Some(t), Some(r)) => {
            let same = match (crate::starter::version_triplet(t), crate::starter::version_triplet(r)) {
                (Some(a), Some(b)) => a == b,
                _ => eq_fold(t, r),
            };
            let note = (!same).then(|| {
                format!("Рецепт сделан на игре {r}, у вас {t}: DLL-моды (SKSE) могут не заработать.")
            });
            (Some(same), note)
        }
        (None, Some(r)) => (None, Some(format!("Версия вашей игры не определена: сверить с рецептом ({r}) нельзя."))),
        (Some(_), None) => (None, Some("Рецепт не говорит, на какой версии игры он сделан.".into())),
        (None, None) => (None, Some("Версия игры неизвестна: сверить с рецептом нельзя.".into())),
    };
    RecipeInstallGame {
        runtime: this.map(str::to_string),
        same,
        note,
    }
}

/// A profile name of the recipe's name: characters Windows forbids become «_», at most
/// [`PROFILE_MAX`] characters, no trailing dot or space, never a device name.
pub fn default_profile_name(recipe_name: &str) -> String {
    let mapped: String = recipe_name
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .take(PROFILE_MAX)
        .collect();
    let mut name = mapped.trim_end_matches(['.', ' ']).to_string();
    if !name.is_empty() && super::export::device_name(&name) {
        name.insert(0, '_');
    }
    name
}

/// The new profile: its name (`wanted` trimmed, else [`default_profile_name`] of the recipe's),
/// taken or not, and why it cannot be used.
pub fn profile_check(wanted: &str, recipe_name: &str, profiles: &[String]) -> RecipeInstallProfile {
    let mut name = wanted.trim().to_string();
    if name.is_empty() {
        name = default_profile_name(recipe_name);
    }
    let taken = !name.is_empty() && profiles.iter().any(|p| eq_fold(p, &name));
    let problem = if name.is_empty() {
        Some(PROFILE_EMPTY)
    } else if taken {
        Some(PROFILE_TAKEN)
    } else if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
    {
        Some(PROFILE_CHARS)
    } else if name.chars().count() > PROFILE_MAX {
        Some(PROFILE_LONG)
    } else if name.ends_with('.') {
        Some(PROFILE_END)
    } else if super::export::device_name(&name) {
        Some(PROFILE_DEVICE)
    } else {
        None
    };
    RecipeInstallProfile {
        name,
        taken,
        problem: problem.map(str::to_string),
    }
}

/// A separator's name without `_separator`.
fn section_name(folder: &str) -> String {
    const SUFFIX: &str = "_separator";
    let cut = folder.len().saturating_sub(SUFFIX.len());
    if folder.len() > SUFFIX.len() && folder.is_char_boundary(cut) && folder[cut..].eq_ignore_ascii_case(SUFFIX) {
        folder[..cut].to_string()
    } else {
        folder.to_string()
    }
}

/// «<name> (рецепт)», « (рецепт 2)» …: the first that is no entry of the mods folder and no name of
/// the recipe (or one given out already); taken then.
fn free_name(name: &str, taken: &mut HashSet<String>) -> String {
    for k in 1usize.. {
        let cand = if k == 1 {
            format!("{name} ({RENAMED})")
        } else {
            format!("{name} ({RENAMED} {k})")
        };
        if taken.insert(fold_case(&cand).into_owned()) {
            return cand;
        }
    }
    unreachable!("a free name is always found")
}

/// A line with the collection's binary patches whose name is taken (E4).
fn patched_note(name: &str, folder: &str) -> String {
    format!(
        "В сборке уже есть «{name}»: у мода есть бинарные патчи коллекции, поэтому он встанет отдельно как «{folder}», ваш останется как был."
    )
}

fn beside_note(name: &str, folder: &str) -> String {
    format!("Уже стоит в папке «{folder}»: в «{name}» другой файл, он останется как был.")
}

/// A line whose name holds another file is the mod in `folder` beside it.
fn put_beside(r: &mut RecipeInstallRow, folder: String, unsure: bool) {
    r.notes.push(beside_note(&r.name, &folder));
    if unsure {
        r.notes.push(NOTE_NO_COMPARE.into());
    }
    r.action = Act::Have;
    r.folder = folder;
    r.renamed = true;
}

fn renamed_note(name: &str, folder: &str, found: &Found, version: Option<&str>) -> String {
    match found {
        Found::File => format!("В папке модов уже есть файл «{name}»: мод рецепта встанет рядом как «{folder}»."),
        Found::Files(_) => format!(
            "В сборке уже есть «{name}» с другими файлами: мод рецепта встанет рядом как «{folder}», ваш останется как был."
        ),
        _ => format!(
            "В сборке уже есть «{name}» с другим файлом{}: мод рецепта встанет рядом как «{folder}», ваш останется как был.",
            version.map(|v| format!(" (версия {v})")).unwrap_or_default()
        ),
    }
}

// ------------------------------------------------------------------------ the plan

/// The order the counts list the actions.
const ACTIONS: [Act; 11] = [
    Act::Have,
    Act::Install,
    Act::Download,
    Act::Choose,
    Act::Manual,
    Act::Bundled,
    Act::Generate,
    Act::Game,
    Act::Dxmod,
    Act::Missing,
    Act::Separator,
];

/// What a row adds to the counts: to download for «download» / «manual», else installed.
fn count_bytes(r: &RecipeInstallRow) -> u64 {
    match r.action {
        Act::Download | Act::Manual => r.bytes,
        _ => r.installed_bytes,
    }
    .unwrap_or(0)
}

/// Sizes summed without an overflow (a recipe is not trusted).
fn sum(it: impl Iterator<Item = u64>) -> u64 {
    it.fold(0, u64::saturating_add)
}

/// What the line's folder in this build is (read in parallel).
fn found_all(
    lines: &[Line],
    build: &Build,
    entries: &Entries,
    recipe: u64,
    cache: &BundleCache,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Vec<Found> {
    let total = lines.len();
    let done = AtomicUsize::new(0);
    lines
        .par_iter()
        .map(|l| {
            let f = if l.separator {
                Found::Absent
            } else {
                match entries.get(fold_case(&l.name).as_ref()) {
                    None => Found::Absent,
                    Some((_, false)) => Found::File,
                    Some((_, true)) => {
                        let dir = build.mods_dir.join(&l.name);
                        match &l.source {
                            Source::Bundle { files, .. } => Found::Files(same_bundle(&dir, files, recipe, cache)),
                            Source::Base | Source::Generated { .. } | Source::Game { .. } | Source::Dxmod { .. } => {
                                Found::Folder(None)
                            }
                            _ => Found::Folder(read_meta(&dir).map(Box::new)),
                        }
                    }
                }
            };
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(256) || n == total {
                progress(n, total);
            }
            f
        })
        .collect()
}

/// Lays `file` against `build` (see the module).
pub fn plan(
    file: &RecipeFile,
    recipe_key: u64,
    path: &str,
    build: &Build,
    opts: &RecipeInstallOptions,
    cache: &BundleCache,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> RecipeInstallPlan {
    let json = &file.json;
    let base_name = json
        .base
        .as_ref()
        .and_then(|b| b.name.as_deref())
        .map(str::trim)
        .filter(|n| !n.is_empty());
    let entries = mod_entries(&build.mods_dir);
    let dl = downloads(&build.downloads_dir);
    let found = found_all(&file.lines, build, &entries, recipe_key, cache, progress);

    // Every name the recipe or the mods folder has is out for a renamed folder.
    let line_names: HashSet<String> = file.lines.iter().map(|l| fold_case(&l.name).into_owned()).collect();
    let mut taken: HashSet<String> = entries.keys().cloned().collect();
    taken.extend(line_names.iter().cloned());
    // A name held by another file: the «(рецепт …)» folders beside it, the first that holds the
    // recipe's file (never a folder of another line, nor one a line took already).
    let beside = beside_folders(&entries);
    let mut used: HashSet<String> = HashSet::new();
    let mut beside_of = |name: &str, fits: &dyn Fn(&Path) -> Option<bool>| -> Option<(String, bool)> {
        for (_, folder) in beside.get(fold_case(name).as_ref())? {
            let key = fold_case(folder).into_owned();
            if line_names.contains(&key) || used.contains(&key) {
                continue;
            }
            if let Some(unsure) = fits(&build.mods_dir.join(folder)) {
                used.insert(key);
                return Some((folder.clone(), unsure));
            }
        }
        None
    };
    let mut section: Option<String> = None;
    let mut rows: Vec<RecipeInstallRow> = Vec::with_capacity(file.lines.len());
    let mut unknown_sources = 0usize;
    for (l, f) in file.lines.iter().zip(&found) {
        if l.separator {
            let name = section_name(&l.name);
            section = Some(name.clone());
            rows.push(RecipeInstallRow {
                name,
                folder: l.name.clone(),
                renamed: false,
                section: None,
                enabled: l.enabled,
                action: Act::Separator,
                nexus: None,
                url: None,
                instructions: None,
                archive: None,
                bytes: None,
                installed_bytes: None,
                fomod: false,
                notes: Vec::new(),
            });
            continue;
        }
        let mut r = RecipeInstallRow {
            name: l.name.clone(),
            folder: l.name.clone(),
            renamed: false,
            section: section.clone(),
            enabled: l.enabled,
            action: Act::Have,
            nexus: None,
            url: None,
            instructions: None,
            archive: None,
            bytes: None,
            installed_bytes: l.print_bytes,
            // «Как у автора» (E4) runs no installer.
            fomod: l.fomod.is_some() && l.hashes.is_empty(),
            notes: Vec::new(),
        };
        // E4: a mod the collection patches never takes a folder of the build.
        let own = !l.patches.is_empty();
        // The folder of the name holds another file: the recipe's mod goes next to it.
        let mut rename = |r: &mut RecipeInstallRow, version: Option<&str>| {
            r.folder = free_name(&l.name, &mut taken);
            r.renamed = true;
            r.notes.push(if own { patched_note(&l.name, &r.folder) } else { renamed_note(&l.name, &r.folder, f, version) });
        };
        match &l.source {
            Source::Nexus {
                mod_id,
                file_id,
                file_name,
                version,
                size,
                state,
                page_name,
                ..
            } => {
                r.nexus = Some(RecipeInstallNexus {
                    mod_id: *mod_id,
                    file_id: *file_id,
                    file_name: file_name.clone(),
                    version: version.clone(),
                    page_name: page_name.clone(),
                    state: *state,
                });
                let same = match f {
                    Found::Absent => None,
                    Found::File | Found::Files(_) => Some(Same::No(None)),
                    Found::Folder(m) => Some(same_nexus(m.as_deref(), *mod_id, *file_id, file_name.as_deref())),
                };
                let same = if own { same.map(|_| Same::No(None)) } else { same };
                match same {
                    Some(Same::Yes) => {}
                    Some(Same::Unknown) => r.notes.push(NOTE_NO_COMPARE.into()),
                    other => 'line: {
                        if let Some(Same::No(v)) = &other {
                            let fits = |dir: &Path| {
                                let m = read_meta(dir);
                                match same_nexus(m.as_ref(), *mod_id, *file_id, file_name.as_deref()) {
                                    Same::Yes => Some(false),
                                    // Nothing to compare, but the same page: the recipe's own folder.
                                    Same::Unknown
                                        if m.as_ref().and_then(crate::nexus::sse_meta_page_id) == Some(*mod_id) =>
                                    {
                                        Some(true)
                                    }
                                    _ => None,
                                }
                            };
                            if !own && let Some((folder, unsure)) = beside_of(&l.name, &fits) {
                                put_beside(&mut r, folder, unsure);
                                break 'line;
                            }
                            rename(&mut r, v.as_deref());
                        }
                        let ids = file_id.map(|id| (*mod_id, id));
                        if let Some(a) = dl.find(ids, file_name.as_deref(), *size, &mut r.notes) {
                            r.action = Act::Install;
                            r.archive = Some(a);
                        } else if file_id.is_none() && file_name.is_none() {
                            r.action = Act::Choose;
                            r.notes.push(NOTE_CHOOSE.into());
                            r.notes.extend(state_note(*state).map(str::to_string));
                        } else {
                            r.action = Act::Download;
                            r.bytes = *size;
                            if file_id.is_none() {
                                r.notes.push(NOTE_BY_NAME.into());
                            }
                            r.notes.extend(state_note(*state).map(str::to_string));
                        }
                    }
                }
            }
            Source::Manual { url, file_name, size, instructions } => {
                let same = match f {
                    Found::Absent => None,
                    Found::File | Found::Files(_) => Some(Same::No(None)),
                    Found::Folder(m) => Some(same_manual(m.as_deref(), file_name.as_deref())),
                };
                let same = if own { same.map(|_| Same::No(None)) } else { same };
                match same {
                    Some(Same::Yes) => {}
                    Some(Same::Unknown) => r.notes.push(NOTE_NO_COMPARE.into()),
                    other => 'line: {
                        if let Some(Same::No(v)) = &other {
                            let fits = |dir: &Path| {
                                (same_manual(read_meta(dir).as_ref(), file_name.as_deref()) == Same::Yes).then_some(false)
                            };
                            if !own && let Some((folder, unsure)) = beside_of(&l.name, &fits) {
                                put_beside(&mut r, folder, unsure);
                                break 'line;
                            }
                            rename(&mut r, v.as_deref());
                        }
                        let found = file_name
                            .as_deref()
                            .and_then(|n| dl.find(None, Some(n), *size, &mut r.notes));
                        if let Some(a) = found {
                            r.action = Act::Install;
                            r.archive = Some(a);
                        } else {
                            r.action = Act::Manual;
                            r.url = url.clone();
                            r.instructions = instructions.clone();
                            r.bytes = *size;
                            r.notes.push(if url.is_some() { NOTE_MANUAL } else { NOTE_LINKLESS }.into());
                            if let Some(n) = file_name {
                                r.notes.push(format!("Нужен архив «{n}»."));
                            }
                        }
                    }
                }
            }
            Source::Bundle { files, bytes, .. } => {
                r.installed_bytes = Some(*bytes);
                match f {
                    Found::Files(true) if !own => r.notes.push(NOTE_SAME_FILES.into()),
                    Found::Absent => r.action = Act::Bundled,
                    _ => {
                        let fits = |dir: &Path| same_bundle(dir, files, recipe_key, cache).then_some(false);
                        if !own && let Some((folder, _)) = beside_of(&l.name, &fits) {
                            put_beside(&mut r, folder, false);
                        } else {
                            rename(&mut r, None);
                            r.action = Act::Bundled;
                        }
                    }
                }
                if files.is_empty() {
                    r.notes.push(NOTE_NO_FILES.into());
                }
            }
            Source::Base => {
                if !matches!(f, Found::Folder(_)) {
                    r.action = Act::Missing;
                    r.notes.push(missing_note(base_name));
                }
            }
            Source::Generated { tool } => {
                r.action = Act::Generate;
                r.notes.push(generate_note(tool));
            }
            Source::Game { needs } => {
                r.action = Act::Game;
                r.notes.push(game_note(needs));
            }
            Source::Dxmod { feature } => {
                r.action = Act::Dxmod;
                r.notes.push(dxmod_note(feature));
            }
            Source::Unknown(_) | Source::Broken | Source::None => {
                let note = match &l.source {
                    Source::Unknown(kind) => {
                        unknown_sources += 1;
                        unknown_note(kind.as_deref())
                    }
                    Source::Broken => NOTE_BROKEN_SOURCE.to_string(),
                    _ => NOTE_NO_SOURCE.to_string(),
                };
                if matches!(f, Found::Folder(_)) {
                    r.notes.push(NOTE_NO_COMPARE.into());
                } else {
                    if matches!(f, Found::File) {
                        rename(&mut r, None);
                    }
                    r.action = Act::Manual;
                }
                r.notes.push(note);
            }
        }
        rows.push(r);
    }

    // Counts, downloads (each file once), space.
    let counts: Vec<RecipeInstallCount> = ACTIONS
        .iter()
        .filter_map(|a| {
            let of: Vec<&RecipeInstallRow> = rows.iter().filter(|r| r.action == *a).collect();
            (!of.is_empty()).then(|| RecipeInstallCount {
                action: *a,
                mods: of.len(),
                bytes: sum(of.iter().map(|r| count_bytes(r))),
            })
        })
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let (mut files, mut download_bytes, mut download_unknown) = (0usize, 0u64, 0usize);
    for (i, r) in rows.iter().enumerate() {
        if !matches!(r.action, Act::Download | Act::Choose) {
            continue;
        }
        let key = match r.nexus.as_ref() {
            Some(n) => match (n.file_id, n.file_name.as_deref()) {
                (Some(id), _) => format!("{}:{id}", n.mod_id),
                (None, Some(f)) => format!("{}:{}", n.mod_id, fold_case(f)),
                (None, None) => format!("row:{i}"),
            },
            None => format!("row:{i}"),
        };
        if seen.insert(key) {
            files += 1;
            match r.bytes {
                Some(b) => download_bytes = download_bytes.saturating_add(b),
                None => download_unknown += 1,
            }
        }
    }
    let manual_bytes = sum(rows.iter().filter(|r| r.action == Act::Manual).filter_map(|r| r.bytes));
    let counted: Vec<&RecipeInstallRow> = rows
        .iter()
        .filter(|r| matches!(r.action, Act::Install | Act::Download | Act::Choose | Act::Manual | Act::Bundled))
        .collect();
    let installed = sum(counted.iter().filter_map(|r| r.installed_bytes));
    let space_unknown = counted
        .iter()
        .filter(|r| {
            r.installed_bytes.is_none() || (matches!(r.action, Act::Download | Act::Choose | Act::Manual) && r.bytes.is_none())
        })
        .count();
    let need_bytes = download_bytes.saturating_add(manual_bytes).saturating_add(installed);
    let space = RecipeInstallSpace {
        need_bytes,
        unknown: space_unknown,
        free_bytes: build.free_bytes,
        drive: build.drive.clone(),
        enough: build.free_bytes.map(|f| f >= need_bytes),
    };
    let download = RecipeInstallDownload {
        files,
        bytes: download_bytes,
        unknown: download_unknown,
        free_seconds: download_bytes.saturating_add(FREE_SPEED / 2) / FREE_SPEED,
        premium: build.premium,
    };
    let game = game_check(build.runtime.as_deref(), json.game.runtime.as_deref());
    let profile = profile_check(&opts.profile_name, &json.name, &build.profiles);
    let base_mods = file
        .lines
        .iter()
        .filter(|l| l.source == Source::Base)
        .count();
    let recipe = RecipeInstallInfo {
        name: json.name.trim().to_string(),
        version: json.version.trim().to_string(),
        author: json.author.trim().to_string(),
        created: json.created.clone(),
        dxmod: json.dxmod.clone(),
        scope: if json.base.is_some() { RecipeScope::Addon } else { RecipeScope::Full },
        base_name: base_name.map(str::to_string),
        base_mods,
        adult: json.adult,
        runtime: json.game.runtime.clone().filter(|r| !r.trim().is_empty()),
        readme: file.readme.clone(),
    };
    let plugins = RecipeInstallPlugins {
        total: json.plugins.loadorder.len().max(json.plugins.active.len()),
        active: json.plugins.active.len(),
        locked: json.plugins.locked.len(),
    };

    // Warnings.
    let n_of = |a: Act| rows.iter().filter(|r| r.action == a).count();
    let mut warnings: Vec<String> = Vec::new();
    if !rows.iter().any(|r| r.action != Act::Separator) {
        warnings.push("В рецепте нет модов.".into());
    }
    let missing = n_of(Act::Missing);
    if missing > 0 {
        warnings.push(format!(
            "Нет модов основной сборки: {missing} — поставьте {}, иначе часть модов дополнения не заработает.",
            base_name.map(|b| format!("основу «{b}»")).unwrap_or_else(|| "основную сборку".into())
        ));
    }
    if files > 0 {
        let size = crate::nexus::size_text(download_bytes);
        let size = match (download_bytes, download_unknown) {
            (0, 0) => String::new(),
            (_, 0) => format!(" ({size})"),
            (0, u) if u == files => " (размер неизвестен)".into(),
            (0, u) => format!(" (без размера — {u})"),
            (_, u) => format!(" (не меньше {size}, без размера — {u})"),
        };
        let secs = download.free_seconds;
        let time = match (download_bytes, download_unknown) {
            (0, _) => String::new(),
            (_, 0) => format!(", загрузка — {}", duration_text(secs)),
            _ if secs >= 60 => format!(", загрузка — не меньше {}", minutes_text(secs)),
            _ => String::new(),
        };
        warnings.push(if build.premium == Some(true) {
            format!("Скачать с Nexus: {}{size} — на Premium без нажатий.", ru::count(files, FILES))
        } else {
            format!(
                "Скачать с Nexus: {}{size} — на бесплатном аккаунте {}{time}.",
                ru::count(files, FILES),
                ru::count(files, PRESSES)
            )
        });
    }
    let choose = n_of(Act::Choose);
    if choose > 0 {
        warnings.push(format!(
            "Файл не назван: {choose} — выберите {} на странице мода при скачивании.",
            if choose == 1 { "его" } else { "их" }
        ));
    }
    let manual = n_of(Act::Manual);
    if manual > 0 {
        let linkless = rows.iter().filter(|r| r.action == Act::Manual && r.url.is_none()).count();
        warnings.push(format!(
            "Вручную: {manual} — {} нужно скачать самим{}.",
            if manual == 1 { "его" } else { "их" },
            if linkless > 0 { format!(", без ссылки — {linkless}") } else { String::new() }
        ));
    }
    let patched = |i: usize| file.lines.get(i).is_some_and(|l| !l.patches.is_empty());
    let renamed = rows.iter().enumerate().filter(|(i, r)| r.renamed && r.action != Act::Have && !patched(*i)).count();
    let own = rows.iter().enumerate().filter(|(i, r)| r.renamed && r.action != Act::Have && patched(*i)).count();
    if own > 0 {
        warnings.push(format!(
            "Моды с бинарными патчами коллекции ставятся отдельной папкой: {} — готовые папки сборки патчи не тронут.",
            ru::count(own, MODS_NOM)
        ));
    }
    if renamed == 1 {
        warnings.push(format!(
            "Одна папка уже занята другим файлом: мод рецепта встанет рядом под именем «… ({RENAMED})», ваш останется как был."
        ));
    } else if renamed > 1 {
        warnings.push(format!(
            "Папки заняты другими файлами: {renamed} — моды рецепта встанут рядом под именем «… ({RENAMED})», ваши останутся как были."
        ));
    }
    let checked = |states: &[RecipeCheckState]| {
        rows.iter()
            .filter(|r| matches!(r.action, Act::Download | Act::Choose))
            .filter(|r| r.nexus.as_ref().and_then(|n| n.state).is_some_and(|s| states.contains(&s)))
            .count()
    };
    let archived = checked(&[RecipeCheckState::Archived]);
    if archived > 0 {
        warnings.push(format!(
            "В архиве у автора рецепта: {archived} — на бесплатном аккаунте {}, скорее всего, не скачать.",
            if archived == 1 { "его" } else { "их" }
        ));
    }
    let gone = checked(&[RecipeCheckState::Removed, RecipeCheckState::PageGone, RecipeCheckState::NotFound]);
    if gone > 0 {
        warnings.push(format!("Автор рецепта не нашёл на Nexus: {gone} — эти файлы, возможно, уже не скачать."));
    }
    // The game's note is the window's own line (`game.note`), not repeated here.
    let at_least = if space_unknown > 0 { "не меньше " } else { "" };
    if space.enough == Some(false) {
        warnings.push(format!(
            "Не хватает места на диске {} — нужно {at_least}{}, свободно {}.",
            space.drive,
            crate::nexus::size_text(need_bytes),
            crate::nexus::size_text(space.free_bytes.unwrap_or(0))
        ));
    }
    if space_unknown > 0 {
        warnings.push(format!(
            "Место: у {} размер неизвестен — нужно не меньше {}.",
            ru::count(space_unknown, MODS_GEN),
            crate::nexus::size_text(need_bytes)
        ));
    }
    if (files > 0 || manual > 0)
        && !build.downloads_drive.is_empty()
        && !eq_fold(&build.downloads_drive, &build.drive)
    {
        warnings.push(format!(
            "Загрузки на другом диске ({}): место под архивы там не проверено.",
            build.downloads_drive
        ));
    }
    if json.adult == Some(true) {
        warnings.push("В рецепте есть моды 18+.".into());
    }
    if unknown_sources > 0 {
        warnings.push(format!(
            "Часть рецепта этому DXMod незнакома: {unknown_sources} — обновите DXMod."
        ));
    } else if newer_dxmod(&json.dxmod) {
        warnings.push(format!(
            "Рецепт сделан в более новой версии DXMod ({}): если что-то не сойдётся, обновите DXMod.",
            json.dxmod.trim()
        ));
    }
    let collection = json.collection.as_ref().map(|c| {
        let groups = c.groups();
        if groups > 0 {
            warnings.push(group_note(groups));
        }
        collection_plan(c, file, &rows, &build.mods_dir)
    });
    RecipeInstallPlan {
        path: path.to_string(),
        recipe,
        game,
        profile,
        rows,
        counts,
        download,
        space,
        plugins,
        ini: file.inis.clone(),
        overwrite: file.overwrite_files > 0,
        collection,
        warnings,
        ms: 0,
    }
}

/// «Группы LOOT коллекции не перенесены: …» (Russian).
pub(super) fn group_note(groups: usize) -> String {
    format!(
        "Группы LOOT коллекции не перенесены: {groups} — порядок плагинов задаёт список автора, остальные расставит «Умная сортировка»."
    )
}

/// `RecipeInstallPlan.collection` of a recipe made from a collection.
fn collection_plan(c: &read::CollectionIn, file: &RecipeFile, rows: &[RecipeInstallRow], mods_dir: &Path) -> RecipeInstallCollection {
    let listed: HashSet<String> = file
        .json
        .plugins
        .loadorder
        .iter()
        .chain(&file.json.plugins.active)
        .map(|n| fold_case(n).into_owned())
        .collect();
    // The plugins of the mods the profile will enable: the folders this build has, the bundled
    // files (an archive to install is not looked into).
    let mut outside: HashSet<String> = HashSet::new();
    for (r, l) in rows.iter().zip(&file.lines) {
        if !r.enabled {
            continue;
        }
        let names: Vec<String> = match (r.action, &l.source) {
            (Act::Have, _) => std::fs::read_dir(mods_dir.join(&r.folder))
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect(),
            (Act::Bundled, Source::Bundle { files, .. }) => {
                files.iter().filter(|f| !f.rel.contains(['/', '\\'])).map(|f| f.rel.clone()).collect()
            }
            _ => Vec::new(),
        };
        outside.extend(
            names
                .iter()
                .filter(|n| super::scan::is_plugin(n))
                .map(|n| fold_case(n).into_owned())
                .filter(|n| !listed.contains(n)),
        );
    }
    // As the install sets them (`collection_profile`): on unless the recipe says off.
    let local_settings = file.json.profile.settings.local_settings.unwrap_or(true);
    let local_saves = file.json.profile.settings.local_saves.unwrap_or(true);
    // E4: what the install makes (now or once downloaded).
    let made = |a: Act| matches!(a, Act::Install | Act::Download | Act::Choose | Act::Bundled);
    let patched: Vec<(&RecipeInstallRow, &Line)> = rows
        .iter()
        .zip(&file.lines)
        .filter(|(r, l)| made(r.action) && !l.patches.is_empty())
        .collect();
    let patches = (!patched.is_empty()).then(|| RecipePlanPatches {
        mods: patched.iter().map(|(r, _)| r.folder.clone()).collect(),
        files: patched.iter().map(|(_, l)| l.patches.len()).sum(),
    });
    let listed: Vec<String> = rows
        .iter()
        .zip(&file.lines)
        .filter(|(r, l)| matches!(r.action, Act::Install | Act::Download | Act::Choose) && !l.hashes.is_empty())
        .map(|(r, _)| r.folder.clone())
        .collect();
    // Only a file to download can be a newer one (an archive in Downloads is taken as it is).
    let of_policy = |p: read::Policy| -> Vec<String> {
        rows.iter()
            .zip(&file.lines)
            .filter(|(r, l)| r.action == Act::Download && matches!(&l.source, Source::Nexus { policy, .. } if *policy == p))
            .map(|(r, _)| r.folder.clone())
            .collect()
    };
    let (latest, prefer) = (of_policy(read::Policy::Latest), of_policy(read::Policy::Prefer));
    RecipeInstallCollection {
        name: c.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| file.json.name.clone()),
        revision: c.revision.unwrap_or(0),
        ini_tweaks: c
            .ini_tweaks
            .iter()
            .map(|t| {
                let target = read::tweak_target(&t.name);
                RecipeIniTweak {
                    name: t.name.clone(),
                    applies: !t.optional && target.is_ok() && local_settings,
                    target: target.map_or_else(|named| named, str::to_string),
                    optional: t.optional,
                }
            })
            .collect(),
        local_settings,
        local_saves,
        plugin_rules: c.after_rules().len(),
        plugins_outside: outside.len(),
        patches,
        replicate: (!listed.is_empty()).then_some(listed),
        newer: (!latest.is_empty() || !prefer.is_empty()).then_some(RecipePlanNewer { latest, prefer }),
    }
}

const FILES: [&str; 3] = ["файл", "файла", "файлов"];
const MODS_NOM: [&str; 3] = ["мод", "мода", "модов"];
/// «у 1 мода», «у 3 модов».
const MODS_GEN: [&str; 3] = ["мода", "модов", "модов"];
const PRESSES: [&str; 3] = ["нажатие", "нажатия", "нажатий"];

// ------------------------------------------------------------------------ the core

/// The recipe's path: given and absolute.
pub(super) fn check_path(given: &str) -> AppResult<PathBuf> {
    let given = given.trim();
    if given.is_empty() {
        return Err(AppError::new(read::NO_PATH));
    }
    let path = PathBuf::from(given);
    if !path.is_absolute() {
        return Err(AppError::new(NEED_FULL_PATH));
    }
    Ok(path)
}

impl Core {
    /// The recipe at `path`: the one read last while the file keeps its size and time, else read
    /// now (progress on `report`). Returns the read recipe's id and the file's key (`None`: it
    /// changed while it was read).
    pub(super) fn recipe_file(
        &self,
        path: &Path,
        report: &(dyn Fn(f64, String) + Sync),
    ) -> AppResult<(u64, Option<FileKey>, Arc<RecipeFile>)> {
        let key = FileKey::of(path);
        let mut st = lock(&self.recipes.install.file);
        if let (Some(k), Some((kept, f))) = (&key, st.as_ref())
            && k == kept
        {
            return Ok((k.id(), key.clone(), f.clone()));
        }
        // Another recipe: the comparisons of the last one go.
        lock(&self.recipes.install.bundles.0).clear();
        let progress = |done: usize, total: usize| {
            report(
                0.05 + 0.35 * done as f64 / total.max(1) as f64,
                format!("Отпечатки модов: {done} из {total}"),
            );
        };
        let file = Arc::new(read::read(path, &progress).map_err(AppError::new)?);
        // Kept only when the file did not change while it was read.
        match (key, FileKey::of(path)) {
            (Some(k), Some(after)) if k == after => {
                *st = Some((k.clone(), file.clone()));
                Ok((k.id(), Some(k), file))
            }
            (_, after) => {
                *st = None;
                Ok((after.map_or(0, |a| a.id()), None, file))
            }
        }
    }

    /// The file key of the recipe at `path` when its last plan was made (`None`: never planned).
    pub(super) fn planned_recipe(&self, path: &Path) -> Option<FileKey> {
        let folded = fold_case(&doryx_core::paths::absolute(path).to_string_lossy()).into_owned();
        lock(&self.recipes.install.planned).get(&folded).cloned()
    }

    /// `planRecipeInstall`: reads the recipe and lays it against this build (task «recipe-open»).
    /// Rejects (Russian) a file that is not a recipe, a newer schema, another game.
    pub fn plan_recipe_install(&self, opts: &RecipeInstallOptions) -> AppResult<RecipeInstallPlan> {
        self.wait_ready();
        let t = Instant::now();
        // A path that is no path is refused before the task starts.
        check_path(&opts.path)?;
        let task = self
            .events
            .task_with_outcome(TASK_OPEN, "Чтение рецепта", TaskOutcome::Failed);
        task.progress(Some(0.0), Some("Чтение файла".into()));
        let p = self.recipe_plan_with(opts, &|f, d| task.progress(Some(f), Some(d)))?;
        let mut out = p.plan;
        if let Some(k) = p.file_key {
            lock(&self.recipes.install.planned).insert(k.path.clone(), k);
        }
        out.ms = t.elapsed().as_millis() as u64;
        task.set_outcome(Some(TaskOutcome::Done));
        self.log(&format!(
            "recipes: planned the install of «{}» ({} lines) in {} ms",
            out.recipe.name,
            out.rows.len(),
            out.ms
        ));
        Ok(out)
    }

    /// The plan of `opts` now (the recipe read or taken from memory; progress on `report`).
    pub(super) fn recipe_plan_with(
        &self,
        opts: &RecipeInstallOptions,
        report: &(dyn Fn(f64, String) + Sync),
    ) -> AppResult<Planned> {
        let given = opts.path.trim();
        let path = check_path(given)?;
        let (key, file_key, file) = self.recipe_file(&path, report)?;
        let premium = self.nexus_premium_known();
        let build = self.with_session(|s| {
            let inst = &s.instance;
            let profiles = inst
                .profile_names()
                .map_err(|e| AppError::new(format!("Профили сборки не прочитаны: {e}")))?;
            Ok(Build {
                mods_dir: inst.paths.mods.clone(),
                downloads_dir: inst.paths.downloads.clone(),
                profiles,
                runtime: runtime_of(crate::starter::session_runtime(s).game_version.as_deref()),
                premium,
                free_bytes: crate::preflight::checks::free_space(&inst.paths.mods),
                drive: drive_of(&inst.paths.mods),
                downloads_drive: drive_of(&inst.paths.downloads),
            })
        })?;
        report(0.4, "Сверка со сборкой".into());
        let progress = |done: usize, total: usize| {
            report(
                0.4 + 0.6 * done as f64 / total.max(1) as f64,
                format!("Сверка со сборкой: {done} из {total}"),
            );
        };
        let plan = plan(&file, key, given, &build, opts, &self.recipes.install.bundles, &progress);
        Ok(Planned {
            file_key,
            file,
            build,
            plan,
        })
    }

    /// `openRecipeLink`: a «manual» line's link in the browser; `http(s)://` only.
    pub fn open_recipe_link(&self, url: &str) -> AppResult<()> {
        let Some(url) = web_link(Some(url)) else {
            return Err(AppError::new(LINK_ONLY_WEB));
        };
        self.starter
            .open_url(&url)
            .map_err(|e| AppError::new(format!("Не удалось открыть браузер: {e}")))
    }

    /// Where the «open recipe» dialog starts: `<instance>\dxmod\recipes` when it is there (never
    /// created: opening a recipe writes nothing).
    pub fn recipe_open_dir(&self) -> Option<PathBuf> {
        let dir = self
            .with_session(|s| Ok(crate::recovery::instance_data_dir(&s.instance).join(super::SAVE_DIR)))
            .ok()?;
        dir.is_dir().then_some(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_versions_and_texts() {
        let profiles = vec!["Default".to_string(), "Моя сборка".to_string()];
        let p = |w: &str| profile_check(w, "Рецепт", &profiles);
        assert_eq!((p("").name.as_str(), p("").problem), ("Рецепт", None));
        assert_eq!(p("  Новый  ").name, "Новый");
        assert!(p("моя СБОРКА").taken);
        assert_eq!(p("моя СБОРКА").problem.as_deref(), Some(PROFILE_TAKEN));
        assert_eq!(profile_check("", "  ", &profiles).problem.as_deref(), Some(PROFILE_EMPTY));
        // The recipe's name is made usable; the user's own name is only judged.
        assert_eq!(profile_check("", "Сборка: дополнение / 2.", &profiles).name, "Сборка_ дополнение _ 2");
        assert_eq!(profile_check("", "CON", &profiles).name, "_CON");
        assert_eq!(profile_check("", &"я".repeat(90), &profiles).name.chars().count(), PROFILE_MAX);
        assert_eq!(profile_check("", "...", &profiles).problem.as_deref(), Some(PROFILE_EMPTY));
        for bad in ["a<b", "a:b", "a/b", r"a\b", "a|b", "a?b", "a*b", "a\"b", "a\tb"] {
            assert_eq!(p(bad).problem.as_deref(), Some(PROFILE_CHARS), "{bad}");
        }
        assert_eq!(p(&"я".repeat(81)).problem.as_deref(), Some(PROFILE_LONG));
        assert_eq!(p(&"я".repeat(80)).problem, None);
        assert_eq!(p("Сборка.").problem.as_deref(), Some(PROFILE_END));
        assert_eq!(p("CON").problem.as_deref(), Some(PROFILE_DEVICE));
        assert_eq!(p("lpt1.x").problem.as_deref(), Some(PROFILE_DEVICE));

        let mut taken: HashSet<String> = ["mod (рецепт)".to_string(), "mod (рецепт 2)".to_string()].into();
        assert_eq!(free_name("Mod", &mut taken), "Mod (рецепт 3)");
        assert_eq!(free_name("Mod", &mut taken), "Mod (рецепт 4)");
        assert_eq!(free_name("Other", &mut taken), "Other (рецепт)");
        assert_eq!(section_name("ОСНОВА_separator"), "ОСНОВА");
        assert_eq!(section_name("_separator"), "_separator");
        assert_eq!(meta_archive("A.7z.meta"), Some("A.7z"));
        assert_eq!(meta_archive(".meta"), None);
        assert_eq!(meta_archive("A.7z"), None);

        assert_eq!(duration_text(0), "меньше минуты");
        assert_eq!(duration_text(59), "меньше минуты");
        assert_eq!(duration_text(61), "около 2 мин");
        assert_eq!(duration_text(3600), "около 1 ч");
        assert_eq!(duration_text(4800), "около 1 ч 20 мин");
        assert_eq!(minutes_text(61), "2 мин");
        let entries: Entries = [
            ("A (рецепт)", true),
            ("a (рецепт 3)", true),
            ("A (рецепт 1)", true),
            ("A (рецепт x)", true),
            ("A (рецепт 2)", false),
            ("A", true),
            ("B (Рецепт 2)", true),
        ]
        .into_iter()
        .map(|(n, d)| (fold_case(n).into_owned(), (n.to_string(), d)))
        .collect();
        let beside = beside_folders(&entries);
        assert_eq!(beside["a"], [(1, "A (рецепт)".to_string()), (3, "a (рецепт 3)".to_string())]);
        assert_eq!(beside["b"], [(2, "B (Рецепт 2)".to_string())]);
        assert_eq!(beside.len(), 2);
        assert_eq!(drive_of(Path::new(r"d:\Mods")), "D:");
        assert_eq!(drive_of(Path::new(r"\\srv\share\Mods")), r"\\srv\share");
        assert!(newer_dxmod("999.0.0") && !newer_dxmod("0.0.1") && !newer_dxmod("") && !newer_dxmod("x"));
        assert!(!newer_dxmod(env!("CARGO_PKG_VERSION")));

        let g = game_check(Some("1.6.1170"), Some("1.6.1170.0"));
        assert_eq!((g.same, g.note), (Some(true), None));
        let g = game_check(Some("1.7.104"), Some("1.6.1170"));
        assert_eq!(g.same, Some(false));
        assert_eq!(g.note.as_deref(), Some("Рецепт сделан на игре 1.6.1170, у вас 1.7.104: DLL-моды (SKSE) могут не заработать."));
        assert_eq!(game_check(None, Some("1.6.1170")).same, None);
        assert!(game_check(Some("1.6.1170"), None).note.is_some());
        assert_eq!(tool_label("bodyslide"), "BodySlide");
        assert_eq!(tool_label("new-tool"), "генератор");
    }

    #[test]
    fn same_file_rules() {
        let meta = |s: &str| MetaIni::parse(s.as_bytes());
        let m = meta("[General]\r\nmodid=100\r\nversion=2.0\r\ninstallationFile=D:/dl/A-100-2-0.7z\r\n[installedFiles]\r\n1\\modid=100\r\n1\\fileid=5\r\nsize=1\r\n");
        assert_eq!(same_nexus(Some(&m), 100, Some(5), None), Same::Yes);
        assert_eq!(same_nexus(Some(&m), 100, Some(6), Some("a-100-2-0.7z")), Same::Yes, "the archive's name is enough");
        assert_eq!(same_nexus(Some(&m), 100, Some(6), None), Same::No(Some("2.0".into())));
        assert_eq!(same_nexus(Some(&m), 100, None, Some("B.7z")), Same::No(Some("2.0".into())));
        assert_eq!(same_nexus(Some(&m), 100, None, None), Same::Unknown);
        assert_eq!(same_nexus(Some(&m), 200, None, None), Same::No(Some("2.0".into())), "another page");
        assert_eq!(same_nexus(None, 100, Some(5), Some("A.7z")), Same::Unknown);
        let bare = meta("[General]\r\nversion=1\r\n");
        assert_eq!(same_nexus(Some(&bare), 100, Some(5), Some("A.7z")), Same::Unknown);
        assert_eq!(same_manual(Some(&m), Some("A-100-2-0.7z")), Same::Yes);
        assert_eq!(same_manual(Some(&m), Some("Other.zip")), Same::No(Some("2.0".into())));
        assert_eq!(same_manual(Some(&bare), Some("Other.zip")), Same::Unknown);
        assert_eq!(same_manual(Some(&m), None), Same::Unknown);
    }
}
