//! Smart sort wiring (`doryx-sort` engines → MO2 profile files).
//!
//! - **Preview** (`previewSort`): snapshot of the session (profile, plugin list, conflict index,
//!   DXMod mod locks, user rules), the mod engine and the plugin engine run off the session
//!   lock with progress in `tasks`; their outputs are merged into one `SortPreview` (mods
//!   first, then plugins). Engine errors and panics become warnings.
//! - **Apply** (`applySort`): refused while the game or MO2 runs or another sort write is
//!   busy; stale moves are refused (`doryx_sort::order::apply_moves`); ONE unthrottled profile
//!   backup, then `modlist.txt` and/or `plugins.txt` + `loadorder.txt` + `lockedorder.txt`
//!   through the doryx-core writers (atomic, MO2 formats, `lockedorder.txt` pins re-applied).
//!   `"all"` = the selected moves of a fresh preview with the last scope and ALWAYS the
//!   "fix" plugin style, so it never applies a full LOOT order the user did not review.
//! - **Undo** (`undoSort`): the undo record `<instance>\dxmod\sort-undo.json` (backup folder,
//!   hashes of the list files before and after, which files changed, whether
//!   `lockedorder.txt` was created, time) is written only by a sort write, so undo also works
//!   after a restart. Undo runs only while the list files still hash to what the sort wrote
//!   and the backup copies to what was there before. The record is removed after the undo
//!   and when it is found invalid (damaged, another instance, backup folder gone).
//! - **Rules**: `<instance>\dxmod\sort-rules.json` (`{ "version": 1, "rules": [...] }`),
//!   written only by `addSortRule` / `removeSortRule`.
//! - **Modes** (`sort-status` event): `manual` checks nothing by itself (`hints: null`);
//!   `suggest` recomputes the mod preview + the plugin "fix" preview in the background ~1.5 s
//!   after the list opens or changes (`busy: true`, `hints: null` from the moment the
//!   debounce starts) and reports the number of hints, or `error` when the check failed fully
//!   (`hints: null`) or in part (`hints` = what was checked); `auto` (`hints: null`) keeps a
//!   snapshot of the known mod and plugin names per instance + profile in
//!   `<dxmod-data>\sort-known\<hash>.json` and places only NEW names (`place_new` of both
//!   engines), applied like `applySort`.
//! - **Masterlist**: LOOT data in `<dxmod-data>\loot` (never inside the instance).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::vfs::{profile_origins, walk_options};
use doryx_core::{ConflictIndex, Instance, LoadedProfile, ModEntry, ModKind, PluginList};
use doryx_sort::mods::{self as sort_mods, ModsContext};
use doryx_sort::order;
use doryx_sort::plugins::{self as sort_plugins, PluginStyle, PluginsContext};
use doryx_sort::{
    EngineOutput, ItemKind, Relation, RuleSource, Severity, SortMove, SortRule, SortWarning,
    WarningKind,
};
use serde::{Deserialize, Serialize};

use crate::api::{
    MasterlistInfo, NewSortRule, SortApplyResult, SortAutoInfo, SortMode, SortPreview, SortScope,
    SortSelection, SortStats, SortStatus,
};
use crate::api::TaskOutcome;
use crate::backup::{LIST_FILES, backups_dir};
use crate::error::{AppError, AppResult};
use crate::launch::find_file_ci;
use crate::plugins::commit_plugins;
use crate::recovery::instance_data_dir;
use crate::ru;
use crate::settings::instance_key;
use crate::state::{Core, lock};

/// Delay between the last list change and the background sort job (suggest / auto).
pub const DEBOUNCE: Duration = Duration::from_millis(1500);
/// Task id of a running preview (shown in `tasks`).
pub const TASK_SORT: &str = "sort";
/// Task id of a masterlist download.
pub const TASK_MASTERLIST: &str = "masterlist";
/// User rules file inside `<instance>\dxmod`.
pub const RULES_FILE: &str = "sort-rules.json";
/// A profile's own rules file inside its folder (a Nexus collection's plugin rules).
pub const PROFILE_RULES_FILE: &str = "dxmod-sort-rules.json";
/// The id prefix of a profile's own rules.
pub const PROFILE_RULE_ID: &str = "coll-";
/// Folder of the auto-mode snapshots inside the DXMod data folder.
pub const KNOWN_DIR: &str = "sort-known";
/// Undo record of the last sort write inside `<instance>\dxmod`.
pub const UNDO_FILE: &str = "sort-undo.json";
/// Format version of [`UNDO_FILE`].
pub const UNDO_VERSION: u32 = 1;
/// List file that MO2's plugin writer creates when it was missing.
const LOCKED_ORDER: &str = "lockedorder.txt";

// ------------------------------------------------------------------------------- state

/// Hash of one profile list file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListHash {
    pub name: String,
    /// FNV-1a 64 as 16 hex digits; `None` = the file does not exist.
    pub hash: Option<String>,
}

/// Undo record of the last `applySort` (or auto placement) of an instance, kept in
/// `<instance>\dxmod\sort-undo.json` so that undo survives a restart. Written only by a sort
/// write; removed after the undo or when it is found invalid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SortUndo {
    /// [`UNDO_VERSION`].
    pub version: u32,
    /// When the sort wrote the lists (RFC 3339, UTC).
    pub time: String,
    pub instance: PathBuf,
    pub profile: String,
    /// Backup folder made right before the write (inside `<instance>\dxmod\backups`).
    pub backup: PathBuf,
    /// List files the sort changed or created: undo restores (or removes) only these.
    pub files: Vec<String>,
    /// `lockedorder.txt` did not exist before and the sort created it: undo removes it.
    pub created_locked_order: bool,
    /// Every list file before the write, i.e. the backup copies.
    pub before: Vec<ListHash>,
    /// Every list file as the sort left them: undo runs only while they still match.
    pub written: Vec<ListHash>,
}

#[derive(Default)]
struct SortInner {
    /// Session the status belongs to.
    session: u64,
    status: SortStatus,
    /// (session, scope) of the last `previewSort`, for `applySort("all")`.
    last_preview: Option<(u64, SortScope)>,
    /// Background job: when it is due, and whether its thread runs.
    due: Option<Instant>,
    running: bool,
}

/// Tests: failures the previews report as if the engines had failed.
#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub(crate) struct InjectedFailures {
    /// Every preview fails with this error (nothing is checked).
    pub(crate) preview: Option<String>,
    /// The plugin engine returns this error (only the mods are checked).
    pub(crate) plugins: Option<String>,
}

/// Smart sort runtime state of the core.
pub struct SortRuntime {
    inner: Mutex<SortInner>,
    wake: Condvar,
    /// Held while the sort writes the profile (apply, undo, auto placement).
    write: Mutex<()>,
    /// Serialises reads and writes of the rules file.
    rules: Mutex<()>,
    debounce_ms: AtomicU64,
    #[cfg(test)]
    inject: Mutex<InjectedFailures>,
    /// Tests: (scope, style) of every preview computed, oldest first.
    #[cfg(test)]
    computed: Mutex<Vec<(SortScope, PluginStyle)>>,
}

impl Default for SortRuntime {
    fn default() -> Self {
        SortRuntime {
            inner: Mutex::new(SortInner::default()),
            wake: Condvar::new(),
            write: Mutex::new(()),
            rules: Mutex::new(()),
            debounce_ms: AtomicU64::new(DEBOUNCE.as_millis() as u64),
            #[cfg(test)]
            inject: Mutex::new(InjectedFailures::default()),
            #[cfg(test)]
            computed: Mutex::new(Vec::new()),
        }
    }
}

/// A preview and what of it could not run.
struct PreviewRun {
    preview: SortPreview,
    /// Session the preview was computed for.
    session: u64,
    /// Russian lines for `SortStatus.error`: parts of the scope that failed (engine error
    /// or panic turned into a warning) and LOOT checks that did not run.
    failed: Vec<String>,
    /// Every part of the scope failed: the moves say nothing about the order.
    all_failed: bool,
}

impl PreviewRun {
    /// `(hints, error)` for the suggest status.
    fn outcome(&self) -> (Option<usize>, Option<String>) {
        let hints = (!self.all_failed).then_some(self.preview.moves.len());
        let error = (!self.failed.is_empty()).then(|| self.failed.join("\n"));
        (hints, error)
    }
}

/// Everything the engines read, copied out of the session so they run without its lock.
struct Snapshot {
    session: u64,
    generation: u64,
    instance: Arc<Instance>,
    profile: LoadedProfile,
    plugins: PluginList,
    index: Option<Arc<ConflictIndex>>,
    /// DXMod mod locks of this profile (folder names).
    locked: Vec<String>,
}

/// Result of a write of moves.
struct Applied {
    result: SortApplyResult,
    mods: usize,
    plugins: usize,
}

/// `{ "version": 1, "rules": [...] }`.
#[derive(Debug, Serialize, Deserialize)]
struct RulesFile {
    version: u32,
    rules: Vec<SortRule>,
}

/// Auto mode: names known for one instance + profile.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct KnownFile {
    version: u32,
    instance: String,
    profile: String,
    mods: Vec<String>,
    plugins: Vec<String>,
}

// ----------------------------------------------------------------------------- helpers

/// FNV-1a, 64 bit: stable across runs and Rust versions.
pub fn fnv1a(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// [`fnv1a`] as 16 hex digits.
fn hex_hash(data: &[u8]) -> String {
    format!("{:016x}", fnv1a(data))
}

/// Hashes of the list files in `dir` (a profile or a backup folder), in [`LIST_FILES`]
/// order (missing file = `None`).
pub fn hash_list_files(dir: &Path) -> Vec<ListHash> {
    LIST_FILES
        .iter()
        .map(|name| ListHash {
            name: (*name).to_string(),
            hash: find_file_ci(dir, name)
                .and_then(|p| fs::read(p).ok())
                .map(|d| hex_hash(&d)),
        })
        .collect()
}

/// Hash of `name` in a [`hash_list_files`] result (`None` = absent or not listed).
fn hash_of<'a>(hashes: &'a [ListHash], name: &str) -> Option<&'a str> {
    hashes
        .iter()
        .find(|h| eq_fold(&h.name, name))
        .and_then(|h| h.hash.as_deref())
}

/// `<instance>\dxmod\sort-rules.json`.
pub fn rules_path(inst: &Instance) -> PathBuf {
    instance_data_dir(inst).join(RULES_FILE)
}

/// `<instance>\dxmod\sort-undo.json`.
pub fn undo_path(inst: &Instance) -> PathBuf {
    instance_data_dir(inst).join(UNDO_FILE)
}

fn write_undo(inst: &Instance, record: &SortUndo) -> AppResult<()> {
    let dir = instance_data_dir(inst);
    fs::create_dir_all(&dir)
        .map_err(|e| AppError::new(format!("Не удалось создать папку {}: {e}", dir.display())))?;
    let json = serde_json::to_vec_pretty(record)
        .map_err(|e| AppError::new(format!("Не удалось сохранить запись отката: {e}")))?;
    doryx_core::fsutil::atomic_write(&undo_path(inst), &json).map_err(AppError::from)
}

/// Why an undo record of `inst` cannot be used at all (it is then removed). The hash guard
/// against later list changes is separate: such a record stays.
fn undo_invalid(record: &SortUndo, inst: &Instance) -> Option<String> {
    if record.version != UNDO_VERSION {
        return Some(format!("unknown version {}", record.version));
    }
    if instance_key(&record.instance) != instance_key(&inst.dir) {
        return Some(format!(
            "written for another instance ({})",
            record.instance.display()
        ));
    }
    let backups = format!("{}\\", instance_key(&backups_dir(inst)));
    if !instance_key(&record.backup).starts_with(&backups) {
        return Some(format!(
            "backup {} is not in the instance backups",
            record.backup.display()
        ));
    }
    if !record.backup.is_dir() {
        return Some(format!("backup folder {} is gone", record.backup.display()));
    }
    let listed = |v: &[ListHash]| {
        v.len() == LIST_FILES.len() && v.iter().zip(LIST_FILES).all(|(h, n)| h.name == n)
    };
    if !listed(&record.before) || !listed(&record.written) {
        return Some("list file hashes are incomplete".into());
    }
    if record.files.is_empty()
        || record
            .files
            .iter()
            .any(|f| !LIST_FILES.iter().any(|n| eq_fold(n, f)))
    {
        return Some(format!("bad file list {:?}", record.files));
    }
    let created = hash_of(&record.before, LOCKED_ORDER).is_none()
        && hash_of(&record.written, LOCKED_ORDER).is_some();
    if record.created_locked_order != created {
        return Some("createdLockedOrder does not match the hashes".into());
    }
    None
}

/// `<data>\sort-known\<hash of instance + profile>.json`.
pub fn known_path(data_dir: &Path, instance: &Path, profile: &str) -> PathBuf {
    let key = format!("{}\n{}", instance_key(instance), profile.to_lowercase());
    data_dir
        .join(KNOWN_DIR)
        .join(format!("{:016x}.json", fnv1a(key.as_bytes())))
}

fn read_known(path: &Path) -> Option<KnownFile> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_known(path: &Path, file: &KnownFile) -> AppResult<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(file)
        .map_err(|e| AppError::new(format!("Не удалось сохранить список известных модов: {e}")))?;
    doryx_core::fsutil::atomic_write(path, &json).map_err(AppError::from)
}

/// The user rules of an instance (missing file = none).
pub fn read_user_rules(inst: &Instance) -> AppResult<Vec<SortRule>> {
    let path = rules_path(inst);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(AppError::new(format!(
                "Не удалось прочитать правила сортировки {}: {e}",
                path.display()
            )));
        }
    };
    let file: RulesFile = serde_json::from_slice(&bytes).map_err(|e| {
        AppError::new(format!(
            "Файл правил сортировки {} повреждён ({e}). Исправьте или удалите его.",
            path.display()
        ))
    })?;
    Ok(file
        .rules
        .into_iter()
        .map(|mut r| {
            r.source = RuleSource::User;
            r
        })
        .collect())
}

/// The rules of one profile (`<profile>\dxmod-sort-rules.json`, the same format as
/// [`RULES_FILE`]; a missing file = none): a Nexus collection's plugin rules kept for the profile
/// the collection was installed into ([`crate::recipes::run`]). Only that profile's sort uses them.
pub fn read_profile_rules(inst: &Instance, profile: &str) -> AppResult<Vec<SortRule>> {
    let path = inst.profile_dir(profile).join(PROFILE_RULES_FILE);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(AppError::new(format!(
                "Не удалось прочитать правила сортировки профиля «{profile}» {}: {e}",
                path.display()
            )));
        }
    };
    let file: RulesFile = serde_json::from_slice(&bytes).map_err(|e| {
        AppError::new(format!(
            "Файл правил сортировки профиля «{profile}» {} повреждён ({e}). Исправьте или удалите его.",
            path.display()
        ))
    })?;
    Ok(file
        .rules
        .into_iter()
        .map(|mut r| {
            r.source = RuleSource::User;
            r
        })
        .collect())
}

/// The rules a sort of `profile` uses: the instance's user rules, then the profile's own
/// ([`read_profile_rules`]).
pub fn read_rules_for(inst: &Instance, profile: &str) -> AppResult<Vec<SortRule>> {
    let mut rules = read_user_rules(inst)?;
    rules.extend(read_profile_rules(inst, profile)?);
    Ok(rules)
}

/// The bytes of a rules file ([`RULES_FILE`] / [`PROFILE_RULES_FILE`]).
pub(crate) fn rules_file_bytes(rules: &[SortRule]) -> Vec<u8> {
    serde_json::to_vec_pretty(&RulesFile {
        version: 1,
        rules: rules.to_vec(),
    })
    .unwrap_or_default()
}

pub(crate) fn write_user_rules(inst: &Instance, rules: &[SortRule]) -> AppResult<()> {
    let path = rules_path(inst);
    let dir = instance_data_dir(inst);
    fs::create_dir_all(&dir)
        .map_err(|e| AppError::new(format!("Не удалось создать папку {}: {e}", dir.display())))?;
    let json = serde_json::to_vec_pretty(&RulesFile {
        version: 1,
        rules: rules.to_vec(),
    })
    .map_err(|e| AppError::new(format!("Не удалось сохранить правила сортировки: {e}")))?;
    doryx_core::fsutil::atomic_write(&path, &json).map_err(AppError::from)
}

/// Folded names of the mods the sort must not move: DXMod locks plus every mod of a
/// section whose separator is locked.
fn locked_mod_set(mods: &[ModEntry], locked: &[String]) -> HashSet<String> {
    let direct: HashSet<String> = locked.iter().map(|n| fold_case(n).into_owned()).collect();
    let mut out = direct.clone();
    let mut section_locked = false;
    for m in mods {
        let key = fold_case(&m.name);
        if m.is_separator {
            section_locked = direct.contains(key.as_ref());
        } else if section_locked {
            out.insert(key.into_owned());
        }
    }
    out
}

/// Text of a caught panic.
fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "неизвестная ошибка".into())
}

fn engine_warning(text: String) -> SortWarning {
    SortWarning {
        kind: WarningKind::Other,
        severity: Severity::Error,
        text,
        names: Vec::new(),
    }
}

/// «Авто-сортировка: 2 новых мода и 1 плагин поставлены на место».
pub fn auto_text(mods: usize, plugins: usize) -> String {
    let verb = |n: usize| {
        if ru::plural(n, ["1", "2", "5"]) == "1" {
            "поставлен"
        } else {
            "поставлены"
        }
    };
    let new_mods = |n: usize| ru::count(n, ["новый мод", "новых мода", "новых модов"]);
    match (mods, plugins) {
        (m, 0) => format!("Авто-сортировка: {} {} на место", new_mods(m), verb(m)),
        (0, p) => format!(
            "Авто-сортировка: {} {} на место",
            ru::count(p, ["новый плагин", "новых плагина", "новых плагинов"]),
            verb(p)
        ),
        (m, p) => format!(
            "Авто-сортировка: {} и {} поставлены на место",
            new_mods(m),
            ru::count(p, ["плагин", "плагина", "плагинов"])
        ),
    }
}

/// `items` in the order of `names` (exact names, each used once).
pub(crate) fn reorder_by_names<T: Clone>(
    items: &[T],
    name: impl Fn(&T) -> &str,
    names: &[String],
) -> Option<Vec<T>> {
    let mut by: HashMap<&str, &T> = items.iter().map(|t| (name(t), t)).collect();
    if by.len() != items.len() || names.len() != items.len() {
        return None;
    }
    names
        .iter()
        .map(|n| by.remove(n.as_str()).cloned())
        .collect()
}

/// Makes every move's `fromIndex` the index of its item in `names` (the rows the UI
/// shows). The engines already use those indices; this only guards against drift.
/// Moves whose item is not in the list are dropped.
fn align_indices(moves: &mut Vec<SortMove>, names: &[String], log: &mut Vec<String>) {
    let pos: HashMap<String, usize> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (fold_case(n).into_owned(), i))
        .collect();
    moves.retain_mut(|m| {
        if names.get(m.from_index).is_some_and(|n| *n == m.name) {
            return true;
        }
        match pos.get(fold_case(&m.name).as_ref()) {
            Some(&i) => {
                log.push(format!(
                    "{} {}: fromIndex {} -> {i}",
                    kind_word(m.kind),
                    m.name,
                    m.from_index
                ));
                m.from_index = i;
                m.name = names[i].clone();
                true
            }
            None => {
                log.push(format!(
                    "{} {}: not in the list, dropped",
                    kind_word(m.kind),
                    m.name
                ));
                false
            }
        }
    });
}

fn kind_word(k: ItemKind) -> &'static str {
    match k {
        ItemKind::Mod => "mod",
        ItemKind::Plugin => "plugin",
    }
}

/// Status right after a mode switch or a new session: nothing checked yet; in suggest mode
/// the first check is about to run.
fn fresh_status(mode: SortMode) -> SortStatus {
    SortStatus {
        mode,
        hints: None,
        busy: mode == SortMode::Suggest,
        last_auto: None,
        error: None,
    }
}

/// Current time, RFC 3339 UTC (`2026-11-14T10:00:00Z`).
fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn busy_writing() -> AppError {
    AppError::new(
        "DXMod уже записывает списки профиля (сортировка или откат). Дождитесь окончания и \
         повторите.",
    )
}

// -------------------------------------------------------------------------------- core

impl Core {
    /// DXMod data folder for LOOT (masterlist cache and scratch folders).
    pub fn loot_dir(&self) -> PathBuf {
        self.paths.data_dir.join("loot")
    }

    fn sort_debounce(&self) -> Duration {
        Duration::from_millis(self.sort.debounce_ms.load(Ordering::Relaxed))
    }

    /// Tests: shorter debounce of the background job.
    #[cfg(test)]
    pub(crate) fn set_sort_debounce(&self, d: Duration) {
        self.sort
            .debounce_ms
            .store(d.as_millis() as u64, Ordering::Relaxed);
    }

    fn profile_sort_mode(&self, dir: &Path, profile: &str) -> SortMode {
        self.settings.read(|st| {
            st.profile(dir, profile)
                .map(|p| p.sort_mode)
                .unwrap_or_default()
        })
    }

    fn write_guard(&self) -> AppResult<MutexGuard<'_, ()>> {
        match self.sort.write.try_lock() {
            Ok(g) => Ok(g),
            Err(TryLockError::Poisoned(e)) => Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) => Err(busy_writing()),
        }
    }

    /// A sort write (apply, undo, auto placement) or another list writer (an install) holds
    /// the lists right now.
    pub(crate) fn lists_busy(&self) -> bool {
        matches!(self.sort.write.try_lock(), Err(TryLockError::WouldBlock))
    }

    // ------------------------------------------------------------------ modes

    /// `getSortMode` (default `manual`; `manual` too when no instance is open).
    pub fn get_sort_mode(&self) -> AppResult<SortMode> {
        self.wait_ready();
        let key = self.with_session(|s| Ok((s.instance.dir.clone(), s.profile.name.clone())));
        Ok(match key {
            Ok((dir, profile)) => self.profile_sort_mode(&dir, &profile),
            Err(_) => SortMode::default(),
        })
    }

    /// `setSortMode`: stores the mode of the profile, announces the status at once and, for
    /// `suggest` / `auto`, starts the background job. Switching INTO `auto` forgets the
    /// known-names snapshot, so only mods and plugins that appear from now on are placed.
    pub fn set_sort_mode(self: &Arc<Self>, mode: SortMode) -> AppResult<()> {
        self.wait_ready();
        let (id, dir, profile) =
            self.with_session(|s| Ok((s.id, s.instance.dir.clone(), s.profile.name.clone())))?;
        let previous = self.profile_sort_mode(&dir, &profile);
        self.settings
            .update(|st| st.profile_mut(&dir, &profile).sort_mode = mode)?;
        if mode == SortMode::Auto && previous != SortMode::Auto {
            let _ = fs::remove_file(known_path(&self.paths.data_dir, &dir, &profile));
        }
        let status = {
            let mut g = lock(&self.sort.inner);
            g.session = id;
            g.status = fresh_status(mode);
            g.status.clone()
        };
        self.events.sort_status(&status);
        if mode != SortMode::Manual {
            self.sort_schedule(Duration::ZERO);
        }
        Ok(())
    }

    /// Current sort status (tests, diagnostics).
    pub fn sort_status(&self) -> SortStatus {
        lock(&self.sort.inner).status.clone()
    }

    /// Changes the status of `session` and announces it when it changed; ignored for an
    /// older session.
    fn emit_sort(&self, session: u64, f: impl FnOnce(&mut SortStatus)) {
        let status = {
            let mut g = lock(&self.sort.inner);
            if g.session != session {
                return;
            }
            let before = g.status.clone();
            f(&mut g.status);
            if g.status == before {
                return;
            }
            g.status.clone()
        };
        self.events.sort_status(&status);
    }

    /// Ends a background suggest check of `session` with `hints` / `error`. When another
    /// check is already due the status stays "checking"; outside suggest mode (the mode
    /// changed meanwhile) nothing is reported as checked.
    fn finish_suggest(&self, session: u64, hints: Option<usize>, error: Option<String>) {
        let mode = self
            .with_session(|s| Ok(self.profile_sort_mode(&s.instance.dir, &s.profile.name)))
            .unwrap_or_default();
        let status = {
            let mut g = lock(&self.sort.inner);
            if g.session != session {
                return;
            }
            let pending = g.due.is_some();
            let st = &mut g.status;
            st.mode = mode;
            match mode {
                SortMode::Suggest if pending => {
                    st.busy = true;
                    st.hints = None;
                    st.error = None;
                }
                SortMode::Suggest => {
                    st.busy = false;
                    st.hints = hints;
                    st.error = error;
                }
                SortMode::Auto | SortMode::Manual => {
                    st.busy = false;
                    st.hints = None;
                    st.error = None;
                }
            }
            st.clone()
        };
        self.events.sort_status(&status);
    }

    /// A session was opened or replaced: fresh status, background job for suggest / auto.
    pub(crate) fn sort_session_changed(self: &Arc<Self>) {
        self.preflight_list_changed();
        let Ok((id, dir, profile)) =
            self.with_session(|s| Ok((s.id, s.instance.dir.clone(), s.profile.name.clone())))
        else {
            return;
        };
        let mode = self.profile_sort_mode(&dir, &profile);
        let status = {
            let mut g = lock(&self.sort.inner);
            g.session = id;
            g.status = fresh_status(mode);
            g.status.clone()
        };
        self.events.sort_status(&status);
        if mode != SortMode::Manual {
            self.sort_schedule(self.sort_debounce());
        }
    }

    /// The mod or plugin list (or the locks / rules) changed: re-run the background job
    /// after the debounce in suggest / auto mode. In suggest mode the status says
    /// "checking" (`busy`, `hints: null`) from now on.
    pub(crate) fn sort_list_changed(self: &Arc<Self>) {
        self.preflight_list_changed();
        let Ok((id, dir, profile)) =
            self.with_session(|s| Ok((s.id, s.instance.dir.clone(), s.profile.name.clone())))
        else {
            return;
        };
        let mode = self.profile_sort_mode(&dir, &profile);
        if mode == SortMode::Suggest {
            self.emit_sort(id, |st| {
                st.busy = true;
                st.hints = None;
                st.error = None;
            });
        }
        if mode != SortMode::Manual {
            self.sort_schedule(self.sort_debounce());
        }
    }

    /// Runs the background job `delay` from now (a newer request replaces an older one).
    fn sort_schedule(self: &Arc<Self>, delay: Duration) {
        let mut g = lock(&self.sort.inner);
        g.due = Some(Instant::now() + delay);
        if g.running {
            self.sort.wake.notify_all();
            return;
        }
        g.running = true;
        drop(g);
        let core = self.clone();
        let spawned = std::thread::Builder::new()
            .name("dxmod-sort".into())
            .spawn(move || core.sort_loop());
        if spawned.is_err() {
            let mut g = lock(&self.sort.inner);
            g.running = false;
            g.due = None;
        }
    }

    fn sort_loop(self: Arc<Self>) {
        loop {
            {
                let mut g = lock(&self.sort.inner);
                loop {
                    let Some(due) = g.due else {
                        g.running = false;
                        return;
                    };
                    let now = Instant::now();
                    if now >= due {
                        g.due = None;
                        break;
                    }
                    g = match self.sort.wake.wait_timeout(g, due - now) {
                        Ok((g, _)) => g,
                        Err(e) => e.into_inner().0,
                    };
                }
            }
            if let Err(p) = catch_unwind(AssertUnwindSafe(|| self.sort_job())) {
                let text = panic_text(&*p);
                self.log(&format!("smart sort background job panicked: {text}"));
                let session = lock(&self.sort.inner).session;
                self.finish_suggest(
                    session,
                    None,
                    Some(format!("Проверка порядка не удалась: {text}")),
                );
            }
        }
    }

    /// Blocks until the background job is idle (tests).
    pub fn wait_sort_idle(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        loop {
            {
                let g = lock(&self.sort.inner);
                if !g.running && g.due.is_none() {
                    return true;
                }
            }
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn sort_job(self: &Arc<Self>) {
        let Ok((id, dir, profile)) =
            self.with_session(|s| Ok((s.id, s.instance.dir.clone(), s.profile.name.clone())))
        else {
            return;
        };
        match self.profile_sort_mode(&dir, &profile) {
            SortMode::Manual => {}
            SortMode::Suggest => self.suggest_job(id),
            SortMode::Auto => self.auto_job(id),
        }
    }

    /// Suggest mode: mods preview + plugins "fix" preview; `hints` = number of moves,
    /// `error` = what could not be checked.
    fn suggest_job(self: &Arc<Self>, session: u64) {
        self.emit_sort(session, |st| {
            st.busy = true;
            st.hints = None;
            st.error = None;
        });
        match self.compute_preview(SortScope::All, PluginStyle::Fix, &|_, _| {}) {
            Ok(run) => {
                let (hints, error) = run.outcome();
                if let Some(e) = &error {
                    self.log(&format!("smart sort hints: not everything checked: {e}"));
                }
                self.finish_suggest(run.session, hints, error);
            }
            Err(e) => {
                self.log(&format!("smart sort hints failed: {e}"));
                self.finish_suggest(
                    session,
                    None,
                    Some(format!("Проверка порядка не удалась: {e}")),
                );
            }
        }
    }

    /// Auto mode: places mods and plugins that are not in the known-names snapshot.
    fn auto_job(self: &Arc<Self>, session: u64) {
        let Ok(mut snap) = self.snapshot() else {
            return;
        };
        if snap.session != session {
            return; // a newer session has its own job
        }
        let path = known_path(&self.paths.data_dir, &snap.instance.dir, &snap.profile.name);
        let current = KnownFile {
            version: 1,
            instance: snap.instance.dir.display().to_string(),
            profile: snap.profile.name.clone(),
            mods: snap
                .profile
                .mods
                .iter()
                .filter(|m| m.kind != ModKind::Backup)
                .map(|m| m.name.clone())
                .collect(),
            plugins: snap
                .plugins
                .plugins
                .iter()
                .map(|p| p.name.clone())
                .collect(),
        };
        let Some(known) = read_known(&path) else {
            // First time for this profile: only remember what is there.
            if let Err(e) = write_known(&path, &current) {
                self.log(&format!("auto sort: cannot record {}: {e}", path.display()));
            }
            return;
        };
        let fold_set = |v: &[String]| -> HashSet<String> {
            v.iter().map(|n| fold_case(n).into_owned()).collect()
        };
        let (known_mods, known_plugins) = (fold_set(&known.mods), fold_set(&known.plugins));
        let new_mods: Vec<String> = current
            .mods
            .iter()
            .filter(|n| !known_mods.contains(fold_case(n).as_ref()))
            .cloned()
            .collect();
        let new_plugins: Vec<String> = current
            .plugins
            .iter()
            .filter(|n| !known_plugins.contains(fold_case(n).as_ref()))
            .cloned()
            .collect();
        if new_mods.is_empty() && new_plugins.is_empty() {
            // Only removals (or nothing): drop them from the snapshot.
            if known_mods != fold_set(&current.mods) || known_plugins != fold_set(&current.plugins)
            {
                let _ = write_known(&path, &current);
            }
            return;
        }
        // Busy: skip, the next change retries (the snapshot stays as it was).
        if self.events.game().is_busy() || snap.instance.mo2_running().unwrap_or(false) {
            self.log("auto sort: skipped (the game, a tool or MO2 is running)");
            return;
        }
        let Ok(guard) = self.write_guard() else {
            self.log("auto sort: skipped (another sort write is busy)");
            return;
        };
        self.emit_sort(session, |st| st.busy = true);
        let rules = read_rules_for(&snap.instance, &snap.profile.name).unwrap_or_default();
        let mut moves: Vec<SortMove> = Vec::new();
        if !new_mods.is_empty() {
            let index = self.ensure_index(&mut snap, &|_, _| {});
            let ctx = ModsContext {
                instance: &snap.instance,
                profile: &snap.profile,
                conflicts: &index,
                plugins: Some(&snap.plugins),
                locked: &snap.locked,
                rules: &rules,
            };
            match catch_unwind(AssertUnwindSafe(|| sort_mods::place_new(&ctx, &new_mods))) {
                Ok(out) => moves.extend(out.moves),
                Err(p) => self.log(&format!(
                    "auto sort: mod engine panicked: {}",
                    panic_text(&*p)
                )),
            }
        }
        if !new_plugins.is_empty() {
            let loot_dir = self.loot_dir();
            let ctx = PluginsContext {
                instance: &snap.instance,
                profile: &snap.profile,
                plugins: &snap.plugins,
                rules: &rules,
                loot_dir: &loot_dir,
            };
            match catch_unwind(AssertUnwindSafe(|| {
                sort_plugins::place_new(&ctx, &new_plugins, &|_, _| {})
            })) {
                Ok(Ok(out)) => moves.extend(out.moves),
                Ok(Err(e)) => self.log(&format!("auto sort: plugin engine: {e}")),
                Err(p) => self.log(&format!(
                    "auto sort: plugin engine panicked: {}",
                    panic_text(&*p)
                )),
            }
        }
        // One timeline event for the placement (recorded when `op` is dropped).
        let mut op = (!moves.is_empty()).then(|| {
            let mut op = self.timeline_op(crate::api::TimelineEventKind::Sort);
            op.set_title("Авто-сортировка");
            op
        });
        let applied = if moves.is_empty() {
            Ok(None)
        } else {
            self.apply_with_guard(&guard, &moves).map(Some)
        };
        drop(guard);
        if let (Some(op), Ok(Some(a))) = (op.as_mut(), &applied) {
            op.set_title(auto_text(a.mods, a.plugins));
        }
        match applied {
            Ok(done) => {
                if let Err(e) = write_known(&path, &current) {
                    self.log(&format!("auto sort: cannot update {}: {e}", path.display()));
                }
                let placed = done.filter(|a| a.mods + a.plugins > 0);
                if let Some(a) = &placed {
                    self.log(&format!(
                        "auto sort: placed {} mods and {} plugins (backup {:?})",
                        a.mods, a.plugins, a.result.backup
                    ));
                }
                self.emit_sort(session, |st| {
                    st.busy = false;
                    if let Some(a) = placed {
                        st.last_auto = Some(SortAutoInfo {
                            mods: a.mods,
                            plugins: a.plugins,
                            text: auto_text(a.mods, a.plugins),
                            time: now_rfc3339(),
                        });
                    }
                });
            }
            Err(e) => {
                self.log(&format!(
                    "auto sort: not applied ({e}); retried on the next change"
                ));
                self.emit_sort(session, |st| st.busy = false);
            }
        }
    }

    // ---------------------------------------------------------------- preview

    fn snapshot(&self) -> AppResult<Snapshot> {
        self.with_session(|s| {
            let locked = self.settings.read(|st| {
                st.profile(&s.instance.dir, &s.profile.name)
                    .map(|p| p.locked_mods.clone())
                    .unwrap_or_default()
            });
            Ok(Snapshot {
                session: s.id,
                generation: s.generation,
                instance: s.instance.clone(),
                profile: s.profile.clone(),
                plugins: s.plugins.clone(),
                index: s
                    .index
                    .clone()
                    .filter(|_| s.index_generation == s.generation),
                locked,
            })
        })
    }

    /// The conflict index for the snapshot: the session's when current, else built here
    /// (and handed to the session when it is still on that generation).
    fn ensure_index(&self, snap: &mut Snapshot, report: &dyn Fn(f32, &str)) -> Arc<ConflictIndex> {
        if let Some(i) = &snap.index {
            return i.clone();
        }
        report(0.02, "Карта конфликтов");
        let origins = profile_origins(&snap.instance, &snap.profile);
        let index = Arc::new(ConflictIndex::build(origins, &walk_options(&snap.instance)));
        self.install_index(snap.session, snap.generation, index.clone());
        snap.index = Some(index.clone());
        index
    }

    /// Runs the engines for `scope` / `style` on a snapshot of the session. Returns the
    /// preview, the session it was computed for and what could not be checked.
    fn compute_preview(
        &self,
        scope: SortScope,
        style: PluginStyle,
        report: &dyn Fn(f32, &str),
    ) -> AppResult<PreviewRun> {
        #[cfg(test)]
        lock(&self.sort.computed).push((scope, style));
        #[cfg(test)]
        let injected = lock(&self.sort.inject).clone();
        #[cfg(test)]
        if let Some(e) = &injected.preview {
            return Err(AppError::new(e.clone()));
        }
        let start = Instant::now();
        let mut snap = self.snapshot()?;
        let mut mods_failed: Option<String> = None;
        let mut plugins_failed: Option<String> = None;
        let (rules, mut warnings) = match read_rules_for(&snap.instance, &snap.profile.name) {
            Ok(r) => (r, Vec::new()),
            Err(e) => (
                Vec::new(),
                vec![SortWarning {
                    kind: WarningKind::Other,
                    severity: Severity::Warning,
                    text: format!("{e} Правила пользователя не учтены."),
                    names: Vec::new(),
                }],
            ),
        };
        let mut mod_out = EngineOutput::default();
        let mut plugin_out = EngineOutput::default();
        // Share of the progress bar for the mods (the plugins take the rest).
        let split: f32 = match (scope.mods(), scope.plugins()) {
            (true, true) => 0.3,
            (true, false) => 1.0,
            _ => 0.0,
        };
        if scope.mods() {
            let index = self.ensure_index(&mut snap, &|f, t| report(f * split, t));
            report(0.1 * split, "Порядок модов: правила и конфликты");
            let ctx = ModsContext {
                instance: &snap.instance,
                profile: &snap.profile,
                conflicts: &index,
                plugins: Some(&snap.plugins),
                locked: &snap.locked,
                rules: &rules,
            };
            match catch_unwind(AssertUnwindSafe(|| sort_mods::preview(&ctx))) {
                Ok(out) => mod_out = out,
                Err(p) => {
                    let text = panic_text(&*p);
                    warnings.push(engine_warning(format!(
                        "Сортировка модов завершилась с ошибкой: {text}"
                    )));
                    mods_failed = Some(text);
                }
            }
            report(split, "Порядок модов готов");
        }
        let loot_dir = self.loot_dir();
        if scope.plugins() {
            let ctx = PluginsContext {
                instance: &snap.instance,
                profile: &snap.profile,
                plugins: &snap.plugins,
                rules: &rules,
                loot_dir: &loot_dir,
            };
            let progress = |f: f32, t: &str| report(split + (1.0 - split) * f, t);
            let result = catch_unwind(AssertUnwindSafe(|| {
                sort_plugins::preview(&ctx, style, &progress)
            }));
            #[cfg(test)]
            let result = match &injected.plugins {
                Some(e) => Ok(Err(e.clone())),
                None => result,
            };
            match result {
                Ok(Ok(out)) => plugin_out = out,
                Ok(Err(e)) => {
                    warnings.push(SortWarning {
                        kind: WarningKind::Loot,
                        severity: Severity::Error,
                        text: e.clone(),
                        names: Vec::new(),
                    });
                    plugins_failed = Some(e);
                }
                Err(p) => {
                    let text = panic_text(&*p);
                    warnings.push(engine_warning(format!(
                        "Сортировка плагинов завершилась с ошибкой: {text}"
                    )));
                    plugins_failed = Some(text);
                }
            }
        }
        // What the status must not call "checked".
        let mut failed: Vec<String> = Vec::new();
        if let Some(e) = &mods_failed {
            failed.push(format!("Моды не проверены: {e}"));
        }
        if let Some(e) = &plugins_failed {
            failed.push(format!("Плагины не проверены: {e}"));
        }
        // The plugin engine ran, but LOOT itself did not (masterlist unreadable, libloot
        // failed): only masters, generators and user rules were checked.
        failed.extend(
            plugin_out
                .warnings
                .iter()
                .filter(|w| {
                    w.severity == Severity::Error
                        && matches!(w.kind, WarningKind::Loot | WarningKind::Masterlist)
                })
                .map(|w| w.text.clone()),
        );
        let all_failed = (!scope.mods() || mods_failed.is_some())
            && (!scope.plugins() || plugins_failed.is_some());
        let mod_names: Vec<String> = snap.profile.mods.iter().map(|m| m.name.clone()).collect();
        let plugin_names: Vec<String> = snap
            .plugins
            .plugins
            .iter()
            .map(|p| p.name.clone())
            .collect();
        let mut fixes = Vec::new();
        let mut mod_moves: Vec<SortMove> = mod_out
            .moves
            .into_iter()
            .filter(|m| m.kind == ItemKind::Mod)
            .collect();
        let mut plugin_moves: Vec<SortMove> = plugin_out
            .moves
            .into_iter()
            .filter(|m| m.kind == ItemKind::Plugin)
            .collect();
        align_indices(&mut mod_moves, &mod_names, &mut fixes);
        align_indices(&mut plugin_moves, &plugin_names, &mut fixes);
        if !fixes.is_empty() {
            self.log(&format!("smart sort: move indices corrected: {fixes:?}"));
        }
        mod_moves.sort_by_key(|m| m.to_index);
        plugin_moves.sort_by_key(|m| m.to_index);
        let mut moves = mod_moves;
        moves.append(&mut plugin_moves);
        warnings.extend(mod_out.warnings);
        warnings.extend(plugin_out.warnings);
        let preview = SortPreview {
            scope,
            plugin_style: style,
            moves,
            warnings,
            masterlist: sort_plugins::masterlist_info(&loot_dir),
            stats: SortStats {
                mods: if scope.mods() {
                    snap.profile.mods.iter().filter(|m| !m.is_separator).count()
                } else {
                    0
                },
                plugins: if scope.plugins() {
                    snap.plugins.plugins.len()
                } else {
                    0
                },
                rules: mod_out.rules_used + plugin_out.rules_used,
                duration_ms: start.elapsed().as_millis() as u64,
            },
        };
        Ok(PreviewRun {
            preview,
            session: snap.session,
            failed,
            all_failed,
        })
    }

    /// `previewSort`: long-running, shown as the `sort` task.
    pub fn preview_sort(
        self: &Arc<Self>,
        scope: SortScope,
        style: PluginStyle,
    ) -> AppResult<SortPreview> {
        self.wait_ready();
        let task = self.events.task_with_outcome(
            TASK_SORT,
            "Умная сортировка: предпросмотр",
            TaskOutcome::Failed,
        );
        let run = self.compute_preview(scope, style, &|f, t| {
            task.progress(Some(f64::from(f)), Some(t.to_string()))
        })?;
        task.set_outcome(Some(TaskOutcome::Done));
        drop(task);
        let session = run.session;
        let suggest = {
            let mut g = lock(&self.sort.inner);
            g.last_preview = Some((session, scope));
            g.status.mode == SortMode::Suggest
        };
        if suggest && scope == SortScope::All && style == PluginStyle::Fix {
            // Same check as the background one; while that one is pending it reports.
            let (hints, error) = run.outcome();
            self.emit_sort(session, |st| {
                if !st.busy {
                    st.hints = hints;
                    st.error = error;
                }
            });
        }
        let preview = run.preview;
        self.log(&format!(
            "smart sort preview ({scope:?}, {style:?}): {} moves, {} warnings, {} ms",
            preview.moves.len(),
            preview.warnings.len(),
            preview.stats.duration_ms
        ));
        Ok(preview)
    }

    // ------------------------------------------------------------------ apply

    /// Refuses writes while the game or a tool runs, MO2 runs on the instance or another
    /// sort write is busy. Returns the write guard.
    fn begin_sort_write(&self) -> AppResult<MutexGuard<'_, ()>> {
        self.ensure_not_busy()?;
        let guard = self.write_guard()?;
        self.with_session(|s| s.instance.ensure_mo2_not_running().map_err(AppError::from))?;
        Ok(guard)
    }

    /// For a restore: the sort write guard and the MO2 check, without the refusal of a repair
    /// that waits (a restore is the way out of it).
    pub(crate) fn begin_restore_write(&self) -> AppResult<MutexGuard<'_, ()>> {
        self.ensure_no_launch()?;
        let guard = self.write_guard()?;
        self.with_session(|s| s.instance.ensure_mo2_not_running().map_err(AppError::from))?;
        Ok(guard)
    }

    /// For other list writers (mod install): the same refusals as a sort write; the guard
    /// keeps sort writes (apply, undo, auto placement) out until it is dropped.
    pub(crate) fn begin_list_write(&self) -> AppResult<MutexGuard<'_, ()>> {
        self.begin_sort_write()
    }

    /// Mod install: the auto-mode snapshot of the profile learns the names an install placed
    /// itself, so auto mode does not place them again. Without a snapshot nothing is done
    /// (the first auto run records the whole list).
    pub(crate) fn sort_note_installed(
        &self,
        instance: &Path,
        profile: &str,
        mods: &[String],
        plugins: &[String],
    ) {
        let path = known_path(&self.paths.data_dir, instance, profile);
        let Some(mut known) = read_known(&path) else {
            return;
        };
        let mut changed = false;
        for (list, names) in [(&mut known.mods, mods), (&mut known.plugins, plugins)] {
            for n in names {
                if !list.iter().any(|k| eq_fold(k, n)) {
                    list.push(n.clone());
                    changed = true;
                }
            }
        }
        if changed && let Err(e) = write_known(&path, &known) {
            self.log(&format!("install: auto-sort snapshot not updated: {e}"));
        }
    }

    /// `applySort`.
    pub fn apply_sort(self: &Arc<Self>, selection: SortSelection) -> AppResult<SortApplyResult> {
        self.wait_ready();
        let mut op = self.timeline_op(crate::api::TimelineEventKind::Sort);
        op.set_title("Умная сортировка");
        let guard = self.begin_sort_write()?;
        // One task for the whole apply (the computation of "all" and the write): done only
        // when the lists are written.
        let task = self.events.task_with_outcome(
            TASK_SORT,
            "Умная сортировка: применение",
            TaskOutcome::Failed,
        );
        let moves: Vec<SortMove> = match selection {
            SortSelection::Moves(v) => v.into_iter().map(SortMove::from).collect(),
            SortSelection::All(s) if s == "all" => {
                // The last scope, but ALWAYS the "fix" style: "all" must never apply a full
                // LOOT order (possibly hundreds of moves) that the user did not review.
                let current = self.with_session(|s| Ok(s.id)).ok();
                let last = lock(&self.sort.inner).last_preview;
                let scope = match last {
                    Some((id, scope)) if Some(id) == current => scope,
                    _ => SortScope::All,
                };
                let run = self.compute_preview(scope, PluginStyle::Fix, &|f, t| {
                    task.progress(Some(f64::from(f)), Some(t.to_string()))
                })?;
                run.preview
                    .moves
                    .into_iter()
                    .filter(|m| m.selected)
                    .collect()
            }
            SortSelection::All(other) => {
                return Err(AppError::new(format!(
                    "Неверный выбор перемещений «{other}»: нужен список перемещений или \"all\""
                )));
            }
        };
        let applied = self.apply_with_guard(&guard, &moves)?;
        task.set_outcome(Some(TaskOutcome::Done));
        Ok(applied.result)
    }

    /// Writes `moves` (one preview, any subset) to the profile. The caller holds the sort
    /// write guard.
    fn apply_with_guard(
        self: &Arc<Self>,
        _guard: &MutexGuard<'_, ()>,
        moves: &[SortMove],
    ) -> AppResult<Applied> {
        self.ensure_not_busy()?;
        let locked = self.with_session(|s| {
            Ok(self.settings.read(|st| {
                st.profile(&s.instance.dir, &s.profile.name)
                    .map(|p| p.locked_mods.clone())
                    .unwrap_or_default()
            }))
        })?;
        let outcome = self.with_session_mut(|s| {
            s.instance.ensure_mo2_not_running()?;
            let locked_mods = locked_mod_set(&s.profile.mods, &locked);
            let mut skipped = 0usize;
            let mut mod_moves: Vec<SortMove> = Vec::new();
            let mut plugin_moves: Vec<SortMove> = Vec::new();
            for m in moves {
                match m.kind {
                    ItemKind::Mod => {
                        let entry = s.profile.mods.iter().find(|e| e.name == m.name);
                        let fixed = entry.is_some_and(|e| e.kind == ModKind::Backup)
                            || locked_mods.contains(fold_case(&m.name).as_ref());
                        if fixed {
                            skipped += 1;
                        } else {
                            mod_moves.push(m.clone());
                        }
                    }
                    ItemKind::Plugin => {
                        let entry = s.plugins.plugins.iter().find(|p| p.name == m.name);
                        let fixed = entry.is_some_and(|p| {
                            p.primary || p.force_loaded || p.locked_index.is_some()
                        });
                        if fixed {
                            skipped += 1;
                        } else {
                            plugin_moves.push(m.clone());
                        }
                    }
                }
            }
            // Stale checks first: nothing is written when either list changed.
            let mod_names: Vec<String> = s.profile.mods.iter().map(|m| m.name.clone()).collect();
            let plugin_names: Vec<String> =
                s.plugins.plugins.iter().map(|p| p.name.clone()).collect();
            let mods_new = if mod_moves.is_empty() {
                None
            } else {
                Some(order::apply_moves(&mod_names, &mod_moves).map_err(AppError::new)?)
            };
            let plugins_new = if plugin_moves.is_empty() {
                None
            } else {
                Some(order::apply_moves(&plugin_names, &plugin_moves).map_err(AppError::new)?)
            };
            skipped += mods_new.as_ref().map_or(0, |a| a.skipped)
                + plugins_new.as_ref().map_or(0, |a| a.skipped);
            let n_mods = mods_new.as_ref().map_or(0, |a| a.applied);
            let n_plugins = plugins_new.as_ref().map_or(0, |a| a.applied);
            let mods_order = mods_new.filter(|a| a.order != mod_names).map(|a| a.order);
            let plugins_order = plugins_new
                .filter(|a| a.order != plugin_names)
                .map(|a| a.order);
            if mods_order.is_none() && plugins_order.is_none() {
                return Ok((
                    Applied {
                        result: SortApplyResult {
                            applied: n_mods + n_plugins,
                            skipped,
                            backup: None,
                        },
                        mods: n_mods,
                        plugins: n_plugins,
                    },
                    false,
                    None,
                ));
            }
            let internal = || AppError::new("Внутренняя ошибка сортировки: список не совпал");
            let new_plugins = match &plugins_order {
                Some(order) => Some(
                    reorder_by_names(&s.plugins.plugins, |p| p.name.as_str(), order)
                        .ok_or_else(internal)?,
                ),
                None => None,
            };
            let new_mods = match &mods_order {
                Some(order) => {
                    let ordered = reorder_by_names(&s.profile.mods, |m| m.name.as_str(), order)
                        .ok_or_else(internal)?;
                    // Backups always stay last.
                    let (mut out, backups): (Vec<ModEntry>, Vec<ModEntry>) =
                        ordered.into_iter().partition(|m| m.kind != ModKind::Backup);
                    out.extend(backups);
                    for (i, m) in out.iter_mut().enumerate() {
                        m.priority = i as u32;
                    }
                    Some(out)
                }
                None => None,
            };

            let backup = self.backup_profile_strict(s, crate::backup::reason::SORT)?;
            // The backup copies = the list files before the write.
            let before = hash_list_files(&backup);
            let mut error: Option<AppError> = None;
            if let Some(ordered) = new_plugins {
                let mut list = s.plugins.clone();
                list.plugins = ordered;
                let moved = list.reapply_locks();
                if !moved.is_empty() {
                    self.log(&format!(
                        "sort: pinned plugins kept at their index: {moved:?}"
                    ));
                }
                if let Err(e) = commit_plugins(s, list) {
                    error = Some(e);
                }
            }
            let mut mods_written = false;
            if error.is_none()
                && let Some(mods) = new_mods
            {
                match s.instance.write_modlist(&s.profile.name, &mods) {
                    Ok(()) => {
                        s.profile.mods = mods;
                        s.generation += 1;
                        s.rebuild_plugins();
                        mods_written = true;
                    }
                    Err(e) => error = Some(e.into()),
                }
            }
            // Undo record (also after a partial failure: whatever was written can be undone).
            let written = hash_list_files(&s.profile.dir);
            let files: Vec<String> = written
                .iter()
                .zip(&before)
                .filter(|(w, b)| w.hash != b.hash)
                .map(|(w, _)| w.name.clone())
                .collect();
            if !files.is_empty() {
                let record = SortUndo {
                    version: UNDO_VERSION,
                    time: now_rfc3339(),
                    instance: s.instance.dir.clone(),
                    profile: s.profile.name.clone(),
                    backup: backup.clone(),
                    files,
                    created_locked_order: hash_of(&before, LOCKED_ORDER).is_none()
                        && hash_of(&written, LOCKED_ORDER).is_some(),
                    before,
                    written,
                };
                if let Err(e) = write_undo(&s.instance, &record) {
                    // An older record must not survive: it would undo the wrong sort.
                    let _ = fs::remove_file(undo_path(&s.instance));
                    self.log(&format!(
                        "smart sort: undo record not saved ({e}); backup {}",
                        backup.display()
                    ));
                }
            }
            Ok((
                Applied {
                    result: SortApplyResult {
                        applied: n_mods + n_plugins,
                        skipped,
                        backup: Some(backup.display().to_string()),
                    },
                    mods: n_mods,
                    plugins: n_plugins,
                },
                mods_written,
                error,
            ))
        });
        let (applied, mods_written, error) = outcome?;
        if applied.result.backup.is_some() {
            self.events.mods_changed();
            if mods_written {
                self.request_rebuild();
            }
            self.sort_list_changed();
            self.log(&format!(
                "smart sort applied: {} mods, {} plugins, {} skipped, backup {:?}",
                applied.mods, applied.plugins, applied.result.skipped, applied.result.backup
            ));
        }
        match error {
            Some(e) => Err(e),
            None => Ok(applied),
        }
    }

    // ------------------------------------------------------------------- undo

    /// The undo record of `inst` (`<instance>\dxmod\sort-undo.json`). A record that cannot
    /// be used at all (damaged, another instance, backup folder gone) is removed. The
    /// caller holds the session lock, which serialises this with the writes.
    fn load_undo(&self, inst: &Instance) -> Option<SortUndo> {
        let path = undo_path(inst);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => {
                self.log(&format!("sort undo record {}: {e}", path.display()));
                return None;
            }
        };
        let why = match serde_json::from_slice::<SortUndo>(&bytes) {
            Ok(record) => match undo_invalid(&record, inst) {
                None => return Some(record),
                Some(why) => why,
            },
            Err(e) => format!("damaged: {e}"),
        };
        self.log(&format!(
            "sort undo record {} removed: {why}",
            path.display()
        ));
        if let Err(e) = fs::remove_file(&path) {
            self.log(&format!("cannot remove {}: {e}", path.display()));
        }
        None
    }

    /// The undo record when it belongs to the open profile and the list files still are
    /// what the sort wrote.
    fn usable_undo(&self) -> AppResult<Option<SortUndo>> {
        self.with_session(|s| {
            Ok(self.load_undo(&s.instance).filter(|u| {
                s.profile.name == u.profile && hash_list_files(&s.profile.dir) == u.written
            }))
        })
    }

    /// `canUndoSort` (also after a restart: the record is on disk).
    pub fn can_undo_sort(&self) -> AppResult<bool> {
        self.wait_ready();
        Ok(self.usable_undo().ok().flatten().is_some())
    }

    /// `undoSort`: restores the list files the last sort changed from its backup (and
    /// removes the ones it created), then reloads the profile and drops the undo record.
    pub fn undo_sort(self: &Arc<Self>) -> AppResult<()> {
        self.wait_ready();
        let mut op = self.timeline_op(crate::api::TimelineEventKind::Sort);
        op.set_title("Отмена умной сортировки");
        let _guard = self.begin_sort_write()?;
        let undo = self.with_session_mut(|s| {
            let Some(undo) = self.load_undo(&s.instance) else {
                return Err(AppError::new("Нет сортировки, которую можно откатить."));
            };
            if s.profile.name != undo.profile {
                return Err(AppError::new(format!(
                    "Последняя сортировка относится к профилю «{}». Откройте его, чтобы откатить.",
                    undo.profile
                )));
            }
            if hash_list_files(&s.profile.dir) != undo.written {
                return Err(AppError::new(format!(
                    "Список изменился после сортировки — откат невозможен, резервная копия: {}",
                    undo.backup.display()
                )));
            }
            // Read (and check) everything first: nothing is written when the backup is not
            // exactly what was there before the sort.
            let mut saved: Vec<(&str, Option<Vec<u8>>)> = Vec::new();
            for name in LIST_FILES {
                if !undo.files.iter().any(|f| eq_fold(f, name)) {
                    continue;
                }
                let data = match hash_of(&undo.before, name) {
                    None => None, // the sort created it: removed again
                    Some(want) => {
                        let bytes = find_file_ci(&undo.backup, name).and_then(|p| fs::read(p).ok());
                        match bytes {
                            Some(b) if hex_hash(&b) == want => Some(b),
                            _ => {
                                return Err(AppError::new(format!(
                                    "Резервная копия сортировки неполная или изменена ({name}) — \
                                     откат невозможен, резервная копия: {}",
                                    undo.backup.display()
                                )));
                            }
                        }
                    }
                };
                saved.push((name, data));
            }
            s.instance.ensure_mo2_not_running()?;
            self.backup_profile(s, true, crate::backup::reason::SORT_UNDO);
            let restored: AppResult<()> = (|| {
                for (name, data) in saved {
                    match data {
                        Some(bytes) => s
                            .instance
                            .write_profile_file(&s.profile.name, name, &bytes)?,
                        None => {
                            if let Some(p) = find_file_ci(&s.profile.dir, name) {
                                fs::remove_file(&p).map_err(|e| {
                                    AppError::new(format!(
                                        "Не удалось удалить {}: {e}",
                                        p.display()
                                    ))
                                })?;
                            }
                        }
                    }
                }
                Ok(())
            })();
            if let Err(e) = restored {
                // Some files may already be restored: reload what is really on disk so the
                // lists shown match the files. The undo record stays (its hash guard now
                // refuses a second undo, the backup folder is named in the error).
                match self.build_session(s.instance.clone(), &s.profile.name) {
                    Ok(fresh) => *s = fresh,
                    Err(re) => self.log(&format!("reload after failed undo: {re}")),
                }
                self.events.mods_changed();
                return Err(e);
            }
            let path = undo_path(&s.instance);
            if let Err(e) = fs::remove_file(&path) {
                self.log(&format!("cannot remove {}: {e}", path.display()));
            }
            let fresh = self.build_session(s.instance.clone(), &s.profile.name)?;
            *s = fresh;
            Ok(undo)
        })?;
        self.log(&format!(
            "smart sort undone ({:?}) from {}",
            undo.files,
            undo.backup.display()
        ));
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_session_changed();
        Ok(())
    }

    // ------------------------------------------------------------------ rules

    fn session_instance(&self) -> AppResult<Arc<Instance>> {
        self.with_session(|s| Ok(s.instance.clone()))
    }

    /// `listSortRules`: user rules of the instance, then the builtin ones.
    pub fn list_sort_rules(&self) -> AppResult<Vec<SortRule>> {
        self.wait_ready();
        let mut out = match self.session_instance() {
            Ok(inst) => {
                let _g = lock(&self.sort.rules);
                read_user_rules(&inst)?
            }
            Err(_) => Vec::new(),
        };
        out.extend(sort_mods::builtin_rules());
        Ok(out)
    }

    /// `addSortRule`.
    pub fn add_sort_rule(self: &Arc<Self>, rule: NewSortRule) -> AppResult<SortRule> {
        self.wait_ready();
        let kind = match rule.kind.trim() {
            "mod" => ItemKind::Mod,
            "plugin" => ItemKind::Plugin,
            other => {
                return Err(AppError::new(format!(
                    "Неизвестный тип правила «{other}»: нужен мод (mod) или плагин (plugin)"
                )));
            }
        };
        let relation = match rule.relation.trim() {
            "below" => Relation::Below,
            "above" => Relation::Above,
            other => {
                return Err(AppError::new(format!(
                    "Неизвестное условие «{other}»: нужно ниже (below) или выше (above)"
                )));
            }
        };
        let subject = rule.subject.trim().to_string();
        let target = rule.target.trim().to_string();
        if subject.is_empty() || target.is_empty() {
            return Err(AppError::new(
                "Укажите, что ставить и относительно чего: оба имени обязательны.",
            ));
        }
        if eq_fold(&subject, &target) {
            return Err(AppError::new(
                "Правило должно связывать два разных элемента.",
            ));
        }
        let note = rule
            .note
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty());
        let inst = self.session_instance()?;
        let added = {
            let _g = lock(&self.sort.rules);
            let mut rules = read_user_rules(&inst)?;
            if let Some(same) = rules.iter().find(|r| {
                r.kind == kind
                    && r.relation == relation
                    && eq_fold(&r.subject, &subject)
                    && eq_fold(&r.target, &target)
            }) {
                return Ok(same.clone());
            }
            let millis = chrono::Utc::now().timestamp_millis().unsigned_abs();
            let mut id = format!("u{millis:x}");
            let mut n = 2;
            while rules.iter().any(|r| r.id == id) {
                id = format!("u{millis:x}-{n}");
                n += 1;
            }
            let added = SortRule {
                id,
                kind,
                subject,
                relation,
                target,
                source: RuleSource::User,
                note,
            };
            rules.push(added.clone());
            write_user_rules(&inst, &rules)?;
            added
        };
        self.sort_list_changed();
        Ok(added)
    }

    /// `removeSortRule`: user rules only.
    pub fn remove_sort_rule(self: &Arc<Self>, id: &str) -> AppResult<()> {
        self.wait_ready();
        let inst = self.session_instance()?;
        {
            let _g = lock(&self.sort.rules);
            let mut rules = read_user_rules(&inst)?;
            let before = rules.len();
            rules.retain(|r| r.id != id);
            if rules.len() == before {
                let profile = self.with_session(|s| Ok(s.profile.name.clone())).ok();
                let own = profile.as_deref().filter(|p| {
                    read_profile_rules(&inst, p).is_ok_and(|rs| rs.iter().any(|r| r.id == id))
                });
                return Err(if sort_mods::builtin_rules().iter().any(|r| r.id == id) {
                    AppError::new("Встроенные правила нельзя удалить.")
                } else if let Some(p) = own {
                    AppError::new(format!(
                        "Это правило коллекции, оно живёт в профиле «{p}» (файл {PROFILE_RULES_FILE}) и уходит вместе с профилем. Здесь его не удалить."
                    ))
                } else {
                    AppError::new("Правило не найдено (список правил устарел, обновите его).")
                });
            }
            write_user_rules(&inst, &rules)?;
        }
        self.sort_list_changed();
        Ok(())
    }

    // ------------------------------------------------------------- masterlist

    /// `getMasterlistInfo`.
    pub fn get_masterlist_info(&self) -> AppResult<MasterlistInfo> {
        Ok(sort_plugins::masterlist_info(&self.loot_dir()))
    }

    /// `updateMasterlist`: downloads the LOOT masterlist into `<dxmod-data>\loot`.
    pub fn update_masterlist(self: &Arc<Self>) -> AppResult<MasterlistInfo> {
        let task = self.events.task_with_outcome(
            TASK_MASTERLIST,
            "Обновление списка LOOT",
            TaskOutcome::Failed,
        );
        task.progress(None, Some("Загрузка с GitHub".into()));
        let info = sort_plugins::update_masterlist(&self.loot_dir()).map_err(AppError::new)?;
        task.set_outcome(Some(TaskOutcome::Done));
        drop(task);
        self.log(&format!("LOOT masterlist updated: {:?}", info.revision));
        self.sort_list_changed();
        Ok(info)
    }

    /// Undo record of the open instance as stored, read only (tests).
    #[cfg(test)]
    pub(crate) fn sort_undo(&self) -> Option<SortUndo> {
        let path = self.with_session(|s| Ok(undo_path(&s.instance))).ok()?;
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }

    /// Makes the previews fail as if the engines had (tests).
    #[cfg(test)]
    pub(crate) fn inject_sort_failures(&self, f: InjectedFailures) {
        *lock(&self.sort.inject) = f;
    }

    /// (scope, style) of the previews computed since the last call (tests).
    #[cfg(test)]
    pub(crate) fn take_sort_computed(&self) -> Vec<(SortScope, PluginStyle)> {
        std::mem::take(&mut *lock(&self.sort.computed))
    }

    /// Holds the sort write guard as a concurrent write would (tests).
    #[cfg(test)]
    pub(crate) fn hold_sort_write(&self) -> MutexGuard<'_, ()> {
        lock(&self.sort.write)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_texts() {
        assert_eq!(
            auto_text(2, 1),
            "Авто-сортировка: 2 новых мода и 1 плагин поставлены на место"
        );
        assert_eq!(
            auto_text(1, 0),
            "Авто-сортировка: 1 новый мод поставлен на место"
        );
        assert_eq!(
            auto_text(5, 0),
            "Авто-сортировка: 5 новых модов поставлены на место"
        );
        assert_eq!(
            auto_text(0, 3),
            "Авто-сортировка: 3 новых плагина поставлены на место"
        );
        assert_eq!(
            auto_text(21, 11),
            "Авто-сортировка: 21 новый мод и 11 плагинов поставлены на место"
        );
    }

    #[test]
    fn section_locks_and_hashes() {
        let mk = |name: &str| ModEntry {
            name: name.into(),
            display_name: name.into(),
            kind: if name.ends_with("_separator") {
                ModKind::Separator
            } else {
                ModKind::Regular
            },
            is_separator: name.ends_with("_separator"),
            priority: 0,
            enabled: true,
            path: None,
            reference_file: None,
            in_modlist: true,
            meta: None,
            meta_error: None,
        };
        let mods: Vec<ModEntry> = ["A", "S1_separator", "B", "C", "S2_separator", "D"]
            .iter()
            .map(|n| mk(n))
            .collect();
        let set = locked_mod_set(&mods, &["s1_SEPARATOR".into(), "D".into()]);
        let mut v: Vec<&str> = set.iter().map(String::as_str).collect();
        v.sort();
        assert_eq!(v, ["b", "c", "d", "s1_separator"]);
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_ne!(fnv1a(b"a"), fnv1a(b"b"));
        let p1 = known_path(Path::new(r"C:\d"), Path::new(r"D:\Inst\"), "Default");
        let p2 = known_path(Path::new(r"C:\d"), Path::new(r"d:\inst"), "default");
        assert_eq!(p1, p2);
        assert!(p1.starts_with(r"C:\d\sort-known"));
    }
}
