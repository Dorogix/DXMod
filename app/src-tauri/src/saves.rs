//! «Доктор сейвов» and the «Сейвы» tab: `listSaveInfos`, `diagnoseSave`, `planSaveClean`,
//! `cleanSave`, `restoreSaveBackup`, `trashSave` and the `saves` event.
//!
//! * **Reading** is DXMod's own (`doryx_insight::ess`, a port of ReSaver's format):
//!   `listSaveInfos` reads headers and screenshots only (cached by file, size and time) and
//!   returns at once; a background scan parses each save's Papyrus section into
//!   [`SaveFacts`] (cached in memory and in `<data>\cache\saves`), judges them against the
//!   current build ([`doctor`], [`sources`]) and sends the whole list as `saves` as it goes.
//! * **Cleaning** is ReSaver's, byte for byte (`doryx_insight::ess::clean`; the Save35 oracle
//!   and ReSaver-library oracles are in that crate's tests). It refuses while the game, MO2, a
//!   launch or a restore runs. The cleaned file is parsed again and checked before anything on
//!   disk changes. Then, with a journal in `<instance>\dxmod\saves-backup\journal.json`:
//!   1. the original `.ess` and `.skse` are copied to `dxmod\saves-backup\<profile>\`, flushed
//!      and checked by SHA-256 (a save cleaned again keeps its first original; the earlier
//!      cleaned file is kept as `<name>.cleaned-<time>.ess` with its `.skse`);
//!   2. the cleaned file is written next to the save as a temp file, flushed and checked;
//!   3. the journal says «commit», the temp file is renamed over the save (write-through);
//!   4. a record `<name>.dxmod.json` next to the original keeps the SHA-256 (and size and time)
//!      of the file DXMod put in place, so «Вернуть оригинал» only ever applies to that very
//!      file. A backup set that does not belong to the file in place (another save that later
//!      got the same name, or a file changed after the clean) is put aside as `.stale-<time>`.
//!
//!   A power cut before 3 leaves the original in place and the journal rolls the copies back;
//!   after it, the next open finishes the rename (it checks SHA-256 of what is there). A file
//!   the repair cannot read (in use) means «try again later»: the journal stays and every write
//!   is refused with a message naming it until the repair is done.
//! * `restoreSaveBackup` puts the original back the same way, its `.skse` too whenever it
//!   differs, and keeps the cleaned file and the replaced `.skse` as
//!   `<name>.cleaned-<time>.ess/.skse`. `trashSave` moves `.ess` + `.skse` (and a level-up
//!   save's record) to `dxmod\replaced\saves`, each only while its SHA-256 is the one in the
//!   journal, never over an existing file. Nothing is deleted except DXMod's own temp files,
//!   backup copies proven identical (SHA-256) to what is in place and level-up records whose
//!   save is gone. Each completed action (also one completed by a
//!   repair) records a «Машина времени» note; an action that did not complete records none.

pub mod doctor;
mod levelup;
pub mod sources;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use chrono::{DateTime, Local, SecondsFormat};
use doryx_insight::ess::{self, CleanSpec, Ess, SaveFacts};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::{
    SaveCleanFix, SaveCleanPlan, SaveCleanResult, SaveDiagnosis, SaveFix, SaveHealth, SaveInfo,
};
use crate::error::{AppError, AppResult};
use crate::ru;
use crate::state::Core;
use crate::timeline::store::{durable_rename, write_durable};

use sources::ScriptSources;

/// Event: the whole `SaveInfo[]` list.
pub const EV_SAVES: &str = "saves";
/// `<instance>\dxmod\saves-backup`.
pub const BACKUP_DIR: &str = "saves-backup";
/// The journal of an unfinished clean / restore / trash.
const JOURNAL: &str = "journal.json";
/// Thumbnail width.
const THUMB_W: u32 = 256;
/// The scan sends the list at most this often (and once at the end).
const EMIT_EVERY: Duration = Duration::from_millis(700);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn io_err(what: &str, e: impl std::fmt::Display) -> AppError {
    AppError::new(format!("Сейвы: {what}: {e}"))
}

/// Header facts and the thumbnail of a save.
#[derive(Debug, Clone)]
struct Head {
    header: Option<ess::Header>,
    screenshot: Option<String>,
}

type Stamp = (u64, SystemTime);

/// A row of the list being built: file, its stamp, header and thumbnail, cached facts.
type Row = (PathBuf, Stamp, Arc<Head>, Option<Arc<SaveFacts>>);

/// Saves state of the core.
#[derive(Default)]
pub struct SavesRuntime {
    heads: Mutex<HashMap<PathBuf, (Stamp, Arc<Head>)>>,
    facts: Mutex<HashMap<PathBuf, (Stamp, Arc<SaveFacts>)>>,
    /// Script sources for `(session id, generation)`, only when the index was there.
    sources: Mutex<Option<(u64, u64, Arc<ScriptSources>)>>,
    scan_running: AtomicBool,
    scan_again: AtomicBool,
    /// One write (clean / restore / trash / level-up / journal repair) at a time.
    op: Mutex<()>,
    /// «Машина времени» notes of level-ups already matched to their saves in this run.
    migrated: Mutex<HashSet<String>>,
    /// Saves folders whose level-up notes were looked at in this run.
    migration_dirs: Mutex<HashSet<PathBuf>>,
}

/// Where the active profile's saves are.
#[derive(Clone)]
struct Loc {
    dir: PathBuf,
    dxmod: PathBuf,
    backup: PathBuf,
    replaced: PathBuf,
    inst: Arc<doryx_core::Instance>,
    profile: String,
}

/// A folder name from a profile name.
pub(crate) fn folder_name(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let t = t.trim().trim_end_matches('.').to_string();
    if t.is_empty() { "_".into() } else { t }
}

pub(crate) fn stamp_of(p: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(p).ok().filter(|m| m.is_file())?;
    Some((m.len(), m.modified().ok()?))
}

fn ms_of(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn hex(data: &[u8]) -> String {
    let d = Sha256::digest(data);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// `.ess` files of a folder.
pub(crate) fn ess_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ess")) && p.is_file()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn skse_of(p: &Path) -> PathBuf {
    p.with_extension("skse")
}

/// RGB to a PNG data URL.
fn png_url(rgb: &[u8], w: u32, h: u32) -> Option<String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().ok()?;
        wr.write_image_data(rgb).ok()?;
        wr.finish().ok()?;
    }
    Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(out)
    ))
}

fn read_head(p: &Path) -> Head {
    match ess::read_header_and_shot(p) {
        Ok((h, shot)) => {
            let screenshot = ess::thumbnail(&h, &shot, THUMB_W).and_then(|(rgb, w, ht)| png_url(&rgb, w, ht));
            Head {
                header: Some(h),
                screenshot,
            }
        }
        Err(_) => {
            // A header whose screenshot is cut short still names the character.
            use std::io::Read;
            let mut buf = Vec::new();
            if let Ok(f) = std::fs::File::open(p) {
                let _ = f.take(64 * 1024).read_to_end(&mut buf);
            }
            Head {
                header: ess::parse_header(&buf).ok(),
                screenshot: None,
            }
        }
    }
}

/// Facts of a save file (parses it).
pub fn facts_of_file(p: &Path) -> SaveFacts {
    let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    match std::fs::read(p) {
        Ok(data) => {
            let header = ess::parse_header(&data).ok();
            match Ess::parse(data) {
                Ok(e) => SaveFacts::of(&e),
                Err(e) => SaveFacts::unreadable(header.as_ref(), size, e.to_string()),
            }
        }
        Err(e) => SaveFacts::unreadable(None, size, format!("файл не читается: {e}")),
    }
}

#[derive(Serialize, Deserialize)]
struct CachedFacts {
    path: String,
    len: u64,
    mtime_ms: i64,
    facts: SaveFacts,
}

fn facts_cache_file(data_dir: &Path, p: &Path) -> PathBuf {
    let key = hex(p.to_string_lossy().to_lowercase().as_bytes());
    data_dir
        .join("cache")
        .join("saves")
        .join(format!("{}.json", &key[..24]))
}

/// The pre-cleaning original of a save in the backup folder.
fn original_backup(backup: &Path, save: &Path) -> PathBuf {
    backup.join(save.file_name().unwrap_or_default())
}

fn now_tag() -> String {
    Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()
}

/// `<dir>\<stem>.<tag>.ess`, not taken yet.
fn free_path(dir: &Path, stem: &str, tag: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.{tag}.{ext}"));
    let mut k = 2;
    while p.exists() || p.with_extension("skse").exists() {
        p = dir.join(format!("{stem}.{tag}_{k}.{ext}"));
        k += 1;
    }
    p
}

/// Copies `src` to `dst` crash-safely (temp + flush + write-through rename).
fn copy_durable(src: &Path, dst: &Path) -> std::io::Result<()> {
    let data = std::fs::read(src)?;
    write_durable(dst, &data)
}

/// What reading a file found.
#[derive(Debug, Clone, PartialEq, Eq)]
enum HashState {
    Missing,
    /// In use or not readable (`retry later`).
    Unreadable(String),
    Is(String),
}

impl HashState {
    fn is(&self, h: &str) -> bool {
        matches!(self, HashState::Is(x) if x == h)
    }
}

fn hash_state(p: &Path) -> HashState {
    match std::fs::read(p) {
        Ok(d) => HashState::Is(hex(&d)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashState::Missing,
        Err(e) => HashState::Unreadable(format!("{}: {}", p.display(), why(&e))),
    }
}

/// Why a file operation failed, in Russian, with what to do about it when the cause is known
/// (Windows codes: 32/33 sharing or lock violation, 112/39 disk full, 5 access denied).
fn why(e: &std::io::Error) -> String {
    let hint = match e.raw_os_error() {
        Some(32) | Some(33) => {
            "файл занят другой программой (например, OneDrive или антивирусом) — закройте её"
        }
        Some(112) | Some(39) => "на диске не хватает места — освободите место",
        Some(5) => {
            "нет доступа к файлу (только для чтения или нет прав) — проверьте свойства файла и папки"
        }
        _ if e.kind() == std::io::ErrorKind::StorageFull => {
            "на диске не хватает места — освободите место"
        }
        _ => "",
    };
    if hint.is_empty() {
        e.to_string()
    } else {
        format!("{hint} ({e})")
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    doryx_core::text::eq_fold(&a.to_string_lossy(), &b.to_string_lossy())
}

/// The record of a DXMod clean, next to the original backup.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sidecar {
    /// The save that was cleaned.
    save: PathBuf,
    original_hash: String,
    original_skse_hash: Option<String>,
    /// SHA-256, size and time of the file DXMod put in place.
    cleaned_hash: String,
    cleaned_len: u64,
    cleaned_mtime_ms: i64,
}

/// `<backup>\<name>.dxmod.json`.
fn sidecar_path(original: &Path) -> PathBuf {
    original.with_extension("dxmod.json")
}

fn read_sidecar(original: &Path) -> Option<Sidecar> {
    serde_json::from_slice(&std::fs::read(sidecar_path(original)).ok()?).ok()
}

/// `hasBackup`: an original exists and the save in place is the very file DXMod cleaned (by
/// size and time from the record; restoring checks SHA-256).
fn has_backup(backup: &Path, save: &Path) -> bool {
    let original = original_backup(backup, save);
    if !original.is_file() {
        return false;
    }
    let (Some(sc), Some(st)) = (read_sidecar(&original), stamp_of(save)) else {
        return false;
    };
    same_path(&sc.save, save) && sc.cleaned_len == st.0 && sc.cleaned_mtime_ms == ms_of(st.1)
}

/// Renames without ever replacing an existing file: `MoveFileExW` with `WRITE_THROUGH` and
/// without `REPLACE_EXISTING` (or `COPY_ALLOWED`), and no fallback. If `dst` appears at any
/// moment before the call, the call fails and nothing is replaced; another volume fails too
/// (the caller then copies).
#[cfg(windows)]
fn rename_no_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<u16>>()
    };
    let (a, b) = (wide(src), wide(dst));
    // SAFETY: both strings are NUL-terminated UTF-16 buffers that outlive the call.
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), MOVEFILE_WRITE_THROUGH) } != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn rename_no_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::hard_link(src, dst)?;
    std::fs::remove_file(src)
}

/// Moves `src`, whose SHA-256 must be `hash`, to `dst` (or, if `dst` holds something else, to
/// a free name next to it): a rename on the same volume, else a flushed copy whose SHA-256 is
/// checked before the source goes. Never replaces a file. Returns where it went.
fn move_checked(src: &Path, dst: &Path, hash: &str) -> Result<PathBuf, String> {
    match hash_state(src) {
        HashState::Is(h) if h == hash => {}
        HashState::Is(_) => return Err(format!("{} изменился", src.display())),
        HashState::Missing => return Err(format!("{} не найден", src.display())),
        HashState::Unreadable(e) => return Err(format!("{} не читается ({e})", src.display())),
    }
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let dst = if dst.exists() {
        if hash_state(dst).is(hash) {
            // An earlier attempt already copied it.
            std::fs::remove_file(src).map_err(|e| e.to_string())?;
            return Ok(dst.to_path_buf());
        }
        let stem = dst.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let ext = dst.extension().unwrap_or_default().to_string_lossy().into_owned();
        free_path(dst.parent().unwrap_or(Path::new(".")), &stem, &format!("moved-{}", now_tag()), &ext)
    } else {
        dst.to_path_buf()
    };
    test_hooks::before_rename(&dst);
    if rename_no_replace(src, &dst).is_ok() {
        return Ok(dst);
    }
    // Another volume: a flushed copy, checked, then the source goes.
    let data = std::fs::read(src).map_err(|e| why(&e))?;
    if hex(&data) != hash {
        return Err(format!("{} изменился", src.display()));
    }
    let tmp = dst.with_file_name(format!(
        ".{}.dxmod-move.tmp",
        dst.file_name().unwrap_or_default().to_string_lossy()
    ));
    write_durable_tmp(&tmp, &data).map_err(|e| e.0)?;
    if let Err(e) = rename_no_replace(&tmp, &dst) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{} не создан: {}", dst.display(), why(&e)));
    }
    if !hash_state(&dst).is(hash) {
        return Err(format!("копия {} не совпала — исходный файл оставлен", dst.display()));
    }
    std::fs::remove_file(src).map_err(|e| e.to_string())?;
    Ok(dst)
}

/// What an unfinished write was doing (see the module docs).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Journal {
    /// `clean` | `restore` | `trash`.
    op: String,
    /// `prepare` (the save is untouched) | `commit` (the new content is ready).
    stage: String,
    save: PathBuf,
    profile: String,
    /// The temp file next to the save with the new content.
    tmp: Option<PathBuf>,
    /// A restore: the temp file next to the `.skse` with the original's `.skse`.
    skse_tmp: Option<PathBuf>,
    /// A clean: SHA-256 of the `.skse` in place; a restore: of the `.skse` to put back.
    skse_hash: Option<String>,
    /// The clean record next to the original.
    sidecar: Option<PathBuf>,
    /// A level-up: the temp file with the record of the new save, and its SHA-256.
    record_tmp: Option<PathBuf>,
    record_hash: Option<String>,
    /// Copies this operation made (deleted again if it is rolled back): the backup of a clean,
    /// the kept cleaned file of a restore.
    made: Vec<PathBuf>,
    /// A restore's original in the backup folder (removed once it is back in place).
    original: Option<PathBuf>,
    /// SHA-256 of the save before and after.
    old_hash: String,
    new_hash: String,
    /// A trash: `(from, to)` and SHA-256 of each `from`.
    moves: Vec<(PathBuf, PathBuf)>,
    move_hashes: Vec<String>,
    /// Why it could not be finished yet (Russian, with what to do), shown while it waits.
    reason: Option<String>,
    /// The «Машина времени» note recorded when it completes.
    title: String,
    detail: Option<String>,
}

impl Core {
    fn saves_loc(&self) -> AppResult<Option<Loc>> {
        self.with_session(|s| {
            let Some(dir) = crate::crashes::saves_dir(s, self.user_dirs.as_ref()) else {
                return Ok(None);
            };
            let dxmod = crate::recovery::instance_data_dir(&s.instance);
            let tag = if s.profile.settings.local_saves == Some(true) {
                folder_name(&s.profile.name)
            } else {
                "My Games".to_string()
            };
            Ok(Some(Loc {
                dir,
                backup: dxmod.join(BACKUP_DIR).join(tag),
                replaced: dxmod.join(crate::install::REPLACED_DIR).join("saves"),
                dxmod,
                inst: s.instance.clone(),
                profile: s.profile.name.clone(),
            }))
        })
    }

    /// The save `file` of the active profile (refuses anything else).
    fn saves_target(&self, file: &str) -> AppResult<(Loc, PathBuf)> {
        let loc = self
            .saves_loc()?
            .ok_or_else(|| AppError::new("Папка сейвов профиля не найдена."))?;
        let p = PathBuf::from(file);
        let in_dir = p.parent().is_some_and(|d| {
            doryx_core::text::eq_fold(&d.to_string_lossy(), &loc.dir.to_string_lossy())
        });
        if !in_dir || !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ess")) {
            return Err(AppError::new(format!(
                "«{file}» — не сейв активного профиля."
            )));
        }
        if !p.is_file() {
            return Err(AppError::new(format!(
                "Сейв «{}» не найден — возможно, его уже убрали.",
                p.file_stem().unwrap_or_default().to_string_lossy()
            )));
        }
        Ok((loc, p))
    }

    fn saves_head(&self, p: &Path, st: Stamp) -> Arc<Head> {
        if let Some((s, h)) = lock(&self.saves.heads).get(p)
            && *s == st
        {
            return h.clone();
        }
        let h = Arc::new(read_head(p));
        lock(&self.saves.heads).insert(p.to_path_buf(), (st, h.clone()));
        h
    }

    /// Cached facts (memory, then disk) of a save, if fresh.
    pub(crate) fn saves_cached_facts(&self, p: &Path, st: Stamp) -> Option<Arc<SaveFacts>> {
        if let Some((s, f)) = lock(&self.saves.facts).get(p)
            && *s == st
        {
            return Some(f.clone());
        }
        let file = facts_cache_file(&self.paths.data_dir, p);
        let c: CachedFacts = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        if c.len != st.0
            || c.mtime_ms != ms_of(st.1)
            || c.facts.facts_version != ess::FACTS_VERSION
            || !doryx_core::text::eq_fold(&c.path, &p.to_string_lossy())
        {
            return None;
        }
        let f = Arc::new(c.facts);
        lock(&self.saves.facts).insert(p.to_path_buf(), (st, f.clone()));
        Some(f)
    }

    /// Facts of a save: cached or parsed now.
    pub(crate) fn saves_facts(&self, p: &Path) -> Option<Arc<SaveFacts>> {
        let st = stamp_of(p)?;
        if let Some(f) = self.saves_cached_facts(p, st) {
            return Some(f);
        }
        let facts = facts_of_file(p);
        // The file changed while it was read: try again next time.
        if stamp_of(p) != Some(st) {
            return Some(Arc::new(facts));
        }
        let f = Arc::new(facts);
        lock(&self.saves.facts).insert(p.to_path_buf(), (st, f.clone()));
        let c = CachedFacts {
            path: p.to_string_lossy().into_owned(),
            len: st.0,
            mtime_ms: ms_of(st.1),
            facts: (*f).clone(),
        };
        let file = facts_cache_file(&self.paths.data_dir, p);
        if let Some(d) = file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(d) = serde_json::to_vec(&c) {
            let _ = doryx_core::fsutil::atomic_write(&file, &d);
        }
        Some(f)
    }

    /// The build's scripts and plugins. Waits up to `wait` for the conflict index of the
    /// current list; without it the result knows the plugins only (and is not cached).
    pub(crate) fn saves_sources(&self, wait: Duration) -> Arc<ScriptSources> {
        let start = Instant::now();
        loop {
            let got = self.with_session(|s| {
                let fresh = s.index.is_some() && s.index_generation == s.generation;
                if let Some((id, generation, src)) = lock(&self.saves.sources).as_ref()
                    && *id == s.id
                    && *generation == s.generation
                {
                    return Ok(Some(Err(src.clone())));
                }
                if !fresh && start.elapsed() < wait {
                    return Ok(None);
                }
                let active: Vec<String> = s
                    .plugins
                    .plugins
                    .iter()
                    .filter(|p| p.active || p.force_loaded)
                    .map(|p| p.name.clone())
                    .collect();
                Ok(Some(Ok((
                    s.id,
                    s.generation,
                    if fresh { s.index.clone() } else { None },
                    s.instance.game.data_dir.clone(),
                    active,
                ))))
            });
            match got {
                Err(_) => return Arc::new(ScriptSources::unknown()),
                Ok(Some(Err(src))) => return src,
                Ok(Some(Ok((id, generation, index, data, active)))) => {
                    let has_index = index.is_some();
                    let cache = self
                        .paths
                        .data_dir
                        .join("cache")
                        .join("saves")
                        .join("bsa-scripts.json");
                    let src = Arc::new(sources::build(index, &data, Some(active), &cache));
                    if has_index {
                        *lock(&self.saves.sources) = Some((id, generation, src.clone()));
                    }
                    return src;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    /// Sources if already built for the current list (never waits).
    pub(crate) fn saves_sources_now(&self) -> Option<Arc<ScriptSources>> {
        let c = lock(&self.saves.sources).clone()?;
        self.with_session(|s| Ok(c.0 == s.id && c.1 == s.generation))
            .ok()
            .filter(|ok| *ok)
            .map(|_| c.2)
    }

    /// The `SaveInfo` list (newest first by the save's own time). Health only for saves whose
    /// facts are known and when the build's scripts are known (else `unknown`).
    fn saves_infos(&self, loc: &Loc) -> Vec<SaveInfo> {
        let src = self.saves_sources_now();
        let mut rows: Vec<Row> = ess_files(&loc.dir)
            .into_iter()
            .filter_map(|p| {
                let st = stamp_of(&p)?;
                let head = self.saves_head(&p, st);
                let facts = self.saves_cached_facts(&p, st);
                Some((p, st, head, facts))
            })
            .collect();
        let saved = |h: &Head, st: &Stamp| -> i64 {
            h.header
                .as_ref()
                .and_then(|h| h.saved_ms())
                .unwrap_or_else(|| ms_of(st.1))
        };
        rows.sort_by(|a, b| {
            saved(&b.2, &b.1)
                .cmp(&saved(&a.2, &a.1))
                .then_with(|| b.0.cmp(&a.0))
        });
        // Level-up records next to the saves (their names), and every save's header number for
        // the source of an old `_DXModLv<T>` name.
        let records: HashSet<String> = std::fs::read_dir(&loc.dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().to_lowercase())
                    .filter(|n| n.ends_with(".dxmod.json"))
                    .collect()
            })
            .unwrap_or_default();
        let numbers: Vec<(PathBuf, Option<u32>)> = rows
            .iter()
            .map(|r| (r.0.clone(), r.2.header.as_ref().map(|h| h.save_number)))
            .collect();
        // Previous save of the same character: the next older row with that name.
        let mut out = Vec::with_capacity(rows.len());
        for (i, (p, st, head, facts)) in rows.iter().enumerate() {
            let h = head.header.as_ref();
            let character = h.map(|h| h.character.clone()).filter(|c| !c.is_empty());
            let prev = rows[i + 1..].iter().find(|r| {
                r.2.header.as_ref().map(|h| &h.character) == h.map(|h| &h.character)
            });
            let (health, note) = match (facts, &src) {
                (Some(f), Some(src)) => {
                    let pf = prev.and_then(|r| r.3.as_ref());
                    let pname = prev.map(|r| r.0.to_string_lossy().into_owned()).unwrap_or_default();
                    let d = doctor::diagnose(
                        &p.to_string_lossy(),
                        f,
                        pf.map(|f| (pname.as_str(), f.as_ref())),
                        src.as_ref(),
                    );
                    doctor::health(&d)
                }
                (Some(f), None) if f.error.is_some() => {
                    let d = doctor::diagnose(&p.to_string_lossy(), f, None, &doctor::NoBuild);
                    doctor::health(&d)
                }
                _ => (SaveHealth::Unknown, None),
            };
            out.push(SaveInfo {
                file: p.to_string_lossy().into_owned(),
                name: p
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                time: DateTime::<Local>::from(st.1).to_rfc3339_opts(SecondsFormat::Secs, false),
                size_bytes: st.0,
                character,
                level: h.map(|h| h.level),
                location: h.map(|h| h.location.clone()).filter(|l| !l.is_empty()),
                number: h.map(|h| h.save_number),
                race: h.map(|h| h.race.clone()).filter(|r| !r.is_empty()),
                game_date: h.map(|h| h.game_date.clone()).filter(|d| !d.is_empty()),
                screenshot: head.screenshot.clone(),
                co_save_bytes: std::fs::metadata(skse_of(p)).ok().map(|m| m.len()),
                plugins: facts
                    .as_ref()
                    .filter(|f| f.error.is_none())
                    .map(|f| (f.plugins.len() + f.light_plugins.len()) as u32),
                health,
                health_note: note,
                has_backup: has_backup(&loc.backup, p),
                level_up: levelup::level_up_of(p, &records, h.map(|h| h.save_number), &numbers),
            });
        }
        out
    }

    fn saves_emit(&self, list: &[SaveInfo]) {
        self.events.emit(
            EV_SAVES,
            serde_json::to_value(list).unwrap_or(serde_json::Value::Null),
        );
    }

    /// Sends the current list (after a write); a save without health yet goes to the scan.
    fn saves_emit_now(self: &Arc<Self>) {
        if let Ok(Some(loc)) = self.saves_loc() {
            let list = self.saves_infos(&loc);
            self.saves_emit(&list);
            if list.iter().any(|s| s.health == SaveHealth::Unknown) {
                self.saves_scan_start();
            }
        }
    }

    /// Puts facts of a file just written into the caches (memory and disk).
    fn saves_store_facts(&self, p: &Path, facts: SaveFacts) {
        let Some(st) = stamp_of(p) else { return };
        let c = CachedFacts {
            path: p.to_string_lossy().into_owned(),
            len: st.0,
            mtime_ms: ms_of(st.1),
            facts,
        };
        let file = facts_cache_file(&self.paths.data_dir, p);
        if let Some(d) = file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(d) = serde_json::to_vec(&c) {
            let _ = doryx_core::fsutil::atomic_write(&file, &d);
        }
        lock(&self.saves.facts).insert(p.to_path_buf(), (st, Arc::new(c.facts)));
    }

    /// `listSaveInfos`: headers and thumbnails now; health from the cache, the rest from the
    /// background scan (`saves` events).
    pub fn list_save_infos(self: &Arc<Self>) -> AppResult<Vec<SaveInfo>> {
        self.wait_ready();
        let Ok(Some(loc)) = self.saves_loc() else {
            return Ok(Vec::new());
        };
        self.saves_repair(&loc);
        self.levelup_tidy(&loc);
        let list = self.saves_infos(&loc);
        // The scan also gives level-up saves made before their record existed their record.
        let migrate = !lock(&self.saves.migration_dirs).contains(&loc.dir);
        if migrate || list.iter().any(|s| s.health == SaveHealth::Unknown) {
            self.saves_scan_start();
        }
        Ok(list)
    }

    /// Starts the background scan (or asks a running one to go again).
    pub(crate) fn saves_scan_start(self: &Arc<Self>) {
        if self.saves.scan_running.swap(true, Ordering::SeqCst) {
            self.saves.scan_again.store(true, Ordering::SeqCst);
            return;
        }
        let core = self.clone();
        std::thread::spawn(move || {
            loop {
                core.saves.scan_again.store(false, Ordering::SeqCst);
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    core.saves_scan_once()
                }));
                if r.is_err() {
                    core.log("saves: background scan panicked");
                }
                if !core.saves.scan_again.swap(false, Ordering::SeqCst) {
                    break;
                }
            }
            core.saves.scan_running.store(false, Ordering::SeqCst);
        });
    }

    fn saves_scan_once(&self) {
        let Ok(Some(loc)) = self.saves_loc() else {
            return;
        };
        self.levelup_tmp_tidy(&loc);
        if !lock(&self.saves.migration_dirs).contains(&loc.dir) {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.levelup_migrate(&loc)))
                .unwrap_or_else(|_| {
                    self.log("saves: the level-up record migration panicked");
                    true
                });
            if done {
                lock(&self.saves.migration_dirs).insert(loc.dir.clone());
            }
        }
        self.saves_sources(Duration::from_secs(60));
        let mut files: Vec<(PathBuf, SystemTime)> = ess_files(&loc.dir)
            .into_iter()
            .filter_map(|p| stamp_of(&p).map(|s| (p, s.1)))
            .collect();
        files.sort_by_key(|f| std::cmp::Reverse(f.1));
        let mut last = Instant::now();
        for (p, _) in files {
            let Some(st) = stamp_of(&p) else { continue };
            if self.saves_cached_facts(&p, st).is_some() {
                continue;
            }
            let _ = self.saves_facts(&p);
            if last.elapsed() >= EMIT_EVERY {
                let list = self.saves_infos(&loc);
                self.saves_emit(&list);
                last = Instant::now();
            }
        }
        let list = self.saves_infos(&loc);
        self.saves_emit(&list);
    }

    /// `diagnoseSave`.
    pub fn diagnose_save(&self, file: &str) -> AppResult<SaveDiagnosis> {
        self.wait_ready();
        let (loc, p) = self.saves_target(file)?;
        self.saves_repair(&loc);
        let f = self
            .saves_facts(&p)
            .ok_or_else(|| AppError::new("Сейв не читается."))?;
        let src = self.saves_sources(Duration::from_secs(10));
        let prev = self.saves_previous(&loc, &p, &f);
        Ok(doctor::diagnose(
            &p.to_string_lossy(),
            &f,
            prev.as_ref()
                .map(|(pp, pf)| (pp.as_str(), pf.as_ref())),
            src.as_ref(),
        ))
    }

    /// The previous save of the same character (by the save's own time) with its facts.
    fn saves_previous(&self, loc: &Loc, p: &Path, f: &SaveFacts) -> Option<(String, Arc<SaveFacts>)> {
        let me = f.saved_ms.unwrap_or(i64::MAX);
        let mut best: Option<(i64, PathBuf)> = None;
        for q in ess_files(&loc.dir) {
            if q == p {
                continue;
            }
            let Some(st) = stamp_of(&q) else { continue };
            let head = self.saves_head(&q, st);
            let Some(h) = head.header.as_ref() else { continue };
            if h.character != f.character {
                continue;
            }
            let t = h.saved_ms().unwrap_or_else(|| ms_of(st.1));
            if t < me && best.as_ref().is_none_or(|b| t > b.0) {
                best = Some((t, q));
            }
        }
        let (_, q) = best?;
        let pf = self.saves_facts(&q)?;
        Some((q.to_string_lossy().into_owned(), pf))
    }

    /// Why a save cannot be written now (Russian), or `None`.
    fn saves_refusal(&self, loc: &Loc) -> Option<String> {
        if let Err(e) = self.ensure_not_busy() {
            return Some(e.0);
        }
        if let Ok(Some(pid)) = loc.inst.mo2_process() {
            return Some(format!(
                "Mod Organizer 2 запущен (процесс {pid}). Закройте MO2 и игру — сейвы меняются \
                 только когда они закрыты."
            ));
        }
        for name in crate::launch::GAME_PROCESSES {
            if !self.procs.pids_by_name(name).is_empty() {
                return Some(format!(
                    "Игра запущена ({name}). Закройте её — сейвы меняются только когда игра \
                     закрыта."
                ));
            }
        }
        None
    }

    fn saves_spec(fixes: &[SaveFix], thread_scripts: &[String]) -> CleanSpec {
        CleanSpec {
            zero_scripts: if fixes.contains(&SaveFix::ZeroThreads) {
                thread_scripts.to_vec()
            } else {
                Vec::new()
            },
            remove_unattached: fixes.contains(&SaveFix::RemoveUnattached),
            remove_undefined: fixes.contains(&SaveFix::RemoveUndefined),
        }
    }

    /// `planSaveClean`.
    pub fn plan_save_clean(
        &self,
        file: &str,
        fixes: &[SaveFix],
        thread_scripts: &[String],
    ) -> AppResult<SaveCleanPlan> {
        self.wait_ready();
        let (loc, p) = self.saves_target(file)?;
        self.saves_repair(&loc);
        let mut plan = SaveCleanPlan {
            file: p.to_string_lossy().into_owned(),
            fixes: Vec::new(),
            thread_scripts: thread_scripts.to_vec(),
            warnings: Vec::new(),
            blocked: None,
        };
        let ess = match Ess::read(&p) {
            Ok(e) => e,
            Err(e) => {
                plan.blocked = Some(format!("Сейв не читается: {e}."));
                return Ok(plan);
            }
        };
        let spec = Self::saves_spec(fixes, thread_scripts);
        let sel = match ess::select(&ess, &spec) {
            Ok(s) => s,
            Err(e) => {
                plan.blocked = Some(format!("{e}."));
                return Ok(plan);
            }
        };
        plan_details(&ess, fixes, thread_scripts, &sel, &mut plan);
        if plan.blocked.is_none() {
            plan.blocked = self
                .saves_refusal(&loc)
                .or_else(|| self.saves_pending(&loc));
        }
        Ok(plan)
    }

    /// Refusals, then the repair of an interrupted write, then: nothing may still be pending.
    /// Every write (clean / restore / trash) goes through this with the op lock held.
    fn saves_writable_locked(&self, loc: &Loc) -> AppResult<()> {
        if let Some(r) = self.saves_refusal(loc) {
            return Err(AppError::new(r));
        }
        self.saves_repair_locked(loc);
        match self.saves_pending(loc) {
            Some(text) => Err(AppError::new(text)),
            None => Ok(()),
        }
    }

    /// The Russian refusal while a journal is still there (a repair that must wait), or `None`.
    fn saves_pending(&self, loc: &Loc) -> Option<String> {
        let path = Self::saves_journal_path(loc);
        if !path.is_file() {
            return None;
        }
        let j = std::fs::read(&path)
            .ok()
            .and_then(|d| serde_json::from_slice::<Journal>(&d).ok());
        let save = j
            .as_ref()
            .map(|j| {
                j.save
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_default();
        let reason = j
            .and_then(|j| j.reason)
            .unwrap_or_else(|| "причина не записана".into());
        Some(format!(
            "Прошлая операция с сейвом {save} не доведена до конца: {reason}. Когда причина \
             устранена, DXMod доведёт её сам при следующем обращении к сейвам; до этого сейвы не \
             меняются. Журнал: {}",
            path.display()
        ))
    }

    /// Puts a backup set that does not belong to the file in place aside (never deletes it):
    /// `.skse`, record, then `.ess`, so an interrupted call is simply repeated.
    fn saves_set_aside(&self, original: &Path) -> AppResult<()> {
        let dir = original.parent().unwrap_or(Path::new("."));
        let stem = original.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let tag = format!("stale-{}", now_tag());
        for (p, ext) in [
            (skse_of(original), "skse"),
            (sidecar_path(original), "dxmod.json"),
            (original.to_path_buf(), "ess"),
        ] {
            if p.exists() {
                let mut to = dir.join(format!("{stem}.{tag}.{ext}"));
                let mut k = 2;
                while to.exists() {
                    to = dir.join(format!("{stem}.{tag}_{k}.{ext}"));
                    k += 1;
                }
                rename_no_replace(&p, &to)
                    .map_err(|e| io_err("старая резервная копия не убрана в сторону", e))?;
                self.log(&format!("saves: {} put aside as {}", p.display(), to.display()));
            }
        }
        Ok(())
    }

    /// `cleanSave`.
    pub fn clean_save(
        self: &Arc<Self>,
        file: &str,
        fixes: &[SaveFix],
        thread_scripts: &[String],
    ) -> AppResult<SaveCleanResult> {
        self.wait_ready();
        let (loc, p) = self.saves_target(file)?;
        let _op = lock(&self.saves.op);
        self.saves_writable_locked(&loc)?;
        let data = std::fs::read(&p).map_err(|e| {
            io_err("сейв не читается (занят другой программой?) — повторите позже", e)
        })?;
        let old_hash = hex(&data);
        let ess = Ess::parse(data).map_err(|e| AppError::new(format!("Сейв не читается: {e}.")))?;
        let before_facts = SaveFacts::of(&ess);
        let spec = Self::saves_spec(fixes, thread_scripts);
        let cleaned = ess::clean(&ess, &spec).map_err(|e| AppError::new(format!("{e}.")))?;
        let sel = cleaned.selection.clone();
        let running_drop = {
            let p = ess.papyrus.as_ref().map_err(|e| AppError::new(e.to_string()))?;
            let mut ids: Vec<usize> = sel
                .zero_threads
                .iter()
                .chain(&sel.undefined_threads)
                .copied()
                .collect();
            ids.sort_unstable();
            ids.dedup();
            ids.iter().filter(|&&i| p.threads[i].running()).count() as u32
        };
        if sel.is_empty() {
            return Err(AppError::new(
                "Выбранные исправления ничего не меняют в этом сейве — он не тронут.",
            ));
        }
        let mut plan = SaveCleanPlan {
            file: file.to_string(),
            fixes: Vec::new(),
            thread_scripts: thread_scripts.to_vec(),
            warnings: Vec::new(),
            blocked: None,
        };
        plan_details(&ess, fixes, thread_scripts, &sel, &mut plan);
        drop(ess);
        // Verify before anything on disk changes: the cleaned file parses and says what it must.
        let after = Ess::parse(cleaned.bytes.clone())
            .map_err(|e| AppError::new(format!("Очищенный сейв не прошёл проверку ({e}) — сейв не тронут.")))?;
        let after_facts = SaveFacts::of(&after);
        verify(&before_facts, &after_facts, &sel, &after, running_drop)
            .map_err(|e| AppError::new(format!("Очищенный сейв не прошёл проверку: {e} — сейв не тронут.")))?;
        drop(after);
        let new_hash = hex(&cleaned.bytes);
        // The co-save is never changed by a clean; it is backed up with the save.
        let skse = skse_of(&p);
        let skse_hash = match hash_state(&skse) {
            HashState::Is(h) => Some(h),
            HashState::Missing => None,
            HashState::Unreadable(e) => {
                return Err(io_err(".skse не читается (занят другой программой?) — повторите позже", e));
            }
        };

        // Backups: the first original of this very file, or (cleaned again) the earlier cleaned
        // file next to it. A set that is not about this file is put aside first.
        std::fs::create_dir_all(&loc.backup).map_err(|e| io_err("папка saves-backup", e))?;
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let original = original_backup(&loc.backup, &p);
        let ours = original.is_file()
            && read_sidecar(&original).is_some_and(|s| same_path(&s.save, &p) && s.cleaned_hash == old_hash);
        if !ours
            && (original.exists() || skse_of(&original).exists() || sidecar_path(&original).exists())
        {
            self.saves_set_aside(&original)?;
        }
        let backup = if ours {
            free_path(&loc.backup, &stem, &format!("cleaned-{}", now_tag()), "ess")
        } else {
            original.clone()
        };
        let tmp = p.with_file_name(format!(".{name}.dxmod-clean.tmp"));
        let fix_text = plan
            .fixes
            .iter()
            .map(|f| f.detail.clone())
            .collect::<Vec<_>>()
            .join("; ");
        let rel = |f: &Path| {
            format!(
                "dxmod\\{BACKUP_DIR}\\{}\\{}",
                loc.backup.file_name().unwrap_or_default().to_string_lossy(),
                f.file_name().unwrap_or_default().to_string_lossy()
            )
        };
        let original_rel = rel(&original);
        let mut j = Journal {
            op: "clean".into(),
            stage: "prepare".into(),
            save: p.clone(),
            profile: loc.profile.clone(),
            tmp: Some(tmp.clone()),
            made: vec![backup.clone(), skse_of(&backup)],
            old_hash: old_hash.clone(),
            new_hash: new_hash.clone(),
            skse_hash: skse_hash.clone(),
            sidecar: Some(sidecar_path(&original)),
            title: format!("Сейв очищен: {stem}"),
            detail: Some(format!("{fix_text}. Оригинал — {original_rel}")),
            ..Journal::default()
        };
        self.saves_journal_write(&loc, &j)?;
        test_hooks::power_cut("clean:prepared")?;
        let r = (|| -> AppResult<()> {
            copy_durable(&p, &backup).map_err(|e| io_err("копия оригинала не записана", e))?;
            test_hooks::power_cut("clean:backup")?;
            if !hash_state(&backup).is(&old_hash) {
                return Err(AppError::new("Копия оригинала не совпала с сейвом."));
            }
            if let Some(sh) = &skse_hash {
                copy_durable(&skse, &skse_of(&backup)).map_err(|e| io_err("копия .skse не записана", e))?;
                if !hash_state(&skse_of(&backup)).is(sh) {
                    return Err(AppError::new("Копия .skse не совпала с файлом сейва."));
                }
            }
            write_durable_tmp(&tmp, &cleaned.bytes)?;
            test_hooks::power_cut("clean:tmp")?;
            if !hash_state(&tmp).is(&new_hash) {
                return Err(AppError::new("Очищенный файл записался с ошибкой — сейв не тронут."));
            }
            if !hash_state(&p).is(&old_hash) {
                return Err(AppError::new("Сейв изменился во время очистки — он не тронут."));
            }
            Ok(())
        })();
        if let Err(e) = r {
            if !test_hooks::is_power_cut(&e) {
                self.saves_rollback(&loc, &j);
            }
            return Err(e);
        }
        j.stage = "commit".into();
        self.saves_journal_write(&loc, &j)?;
        test_hooks::power_cut("clean:commit")?;
        if let Err(e) = durable_rename(&tmp, &p) {
            // The journal stays: the next open (or the next call) finishes or explains it.
            let r = why(&e);
            self.saves_journal_reason(&loc, &mut j, format!("очищенный файл не встал на место: {r}"));
            return Err(io_err("очищенный сейв не встал на место (повторится при следующем открытии)", r));
        }
        test_hooks::power_cut("clean:renamed")?;
        self.saves_finish(&loc, &j);
        self.saves_store_facts(&p, after_facts.clone());
        let before = doctor::counts(&before_facts, before_facts.undefined_instances);
        let after = doctor::counts(&after_facts, after_facts.undefined_instances);
        let msg = format!(
            "Готово: {fix_text}. Оригинал сохранён в {original_rel} — его можно вернуть кнопкой \
             «Вернуть оригинал». Загрузите очищенный сейв, подождите минуту и сохраните в новый \
             слот."
        );
        self.saves_emit_now();
        Ok(SaveCleanResult {
            file: p.to_string_lossy().into_owned(),
            backup: original.to_string_lossy().into_owned(),
            before,
            after,
            message: msg,
        })
    }

    /// `restoreSaveBackup`: only onto the very file DXMod cleaned (its SHA-256 is in the
    /// record next to the original). The `.skse` of the original comes back too whenever it
    /// differs; the cleaned file and the replaced `.skse` are kept.
    pub fn restore_save_backup(self: &Arc<Self>, file: &str) -> AppResult<()> {
        self.wait_ready();
        let (loc, p) = self.saves_target(file)?;
        let _op = lock(&self.saves.op);
        self.saves_writable_locked(&loc)?;
        let original = original_backup(&loc.backup, &p);
        let rel = |f: &Path| {
            format!(
                "dxmod\\{BACKUP_DIR}\\{}\\{}",
                loc.backup.file_name().unwrap_or_default().to_string_lossy(),
                f.file_name().unwrap_or_default().to_string_lossy()
            )
        };
        let original_rel = rel(&original);
        if !original.is_file() {
            return Err(AppError::new(
                "Оригинала этого сейва в dxmod\\saves-backup нет — возвращать нечего.",
            ));
        }
        let Some(sc) = read_sidecar(&original).filter(|s| same_path(&s.save, &p)) else {
            return Err(AppError::new(format!(
                "У копии {original_rel} нет записи DXMod о том, какой файл она заменила (её \
                 сделала старая версия DXMod или кто-то вручную), поэтому DXMod не возвращает её \
                 сам. Если вы уверены, что это оригинал этого сейва, скопируйте её в папку \
                 сейвов вручную."
            )));
        };
        let data = std::fs::read(&original).map_err(|e| {
            io_err("копия оригинала не читается (занята другой программой?) — повторите позже", e)
        })?;
        let new_hash = hex(&data);
        if new_hash != sc.original_hash {
            return Err(AppError::new(format!(
                "Копия {original_rel} изменилась после очистки — DXMod её не возвращает."
            )));
        }
        let old_hash = match hash_state(&p) {
            HashState::Is(h) => h,
            HashState::Missing => return Err(AppError::new("Сейв не найден.")),
            HashState::Unreadable(e) => {
                return Err(io_err("сейв не читается (занят другой программой?) — повторите позже", e));
            }
        };
        let skse = skse_of(&p);
        let backup_skse = skse_of(&original);
        let readable = |s: HashState, what: &str| -> AppResult<Option<String>> {
            match s {
                HashState::Is(h) => Ok(Some(h)),
                HashState::Missing => Ok(None),
                HashState::Unreadable(e) => Err(io_err(
                    &format!("{what} не читается (занят другой программой?) — повторите позже"),
                    e,
                )),
            }
        };
        let live_skse = readable(hash_state(&skse), ".skse сейва")?;
        let orig_skse = readable(hash_state(&backup_skse), ".skse оригинала")?;
        // The original's .skse must be the one recorded at the clean (or absent, as recorded);
        // otherwise nothing is restored (a partial restore would pair the save with a foreign
        // co-save).
        if orig_skse != sc.original_skse_hash {
            return Err(AppError::new(format!(
                "Файл .skse в копии {} не тот, что был при очистке (его изменили, заменили или \
                 удалили), поэтому DXMod не возвращает этот оригинал: сейв без своего .skse \
                 может потерять данные модов SKSE. Сейв и копии остаются как есть.",
                rel(&backup_skse)
            )));
        }
        let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();

        if old_hash == new_hash {
            // The original is already in place: its identical copy goes; a different .skse copy
            // is put aside, never deleted.
            let _ = std::fs::remove_file(&original);
            let mut detail = format!("одинаковая копия {original_rel} убрана");
            if orig_skse.is_some() {
                if orig_skse == live_skse {
                    let _ = std::fs::remove_file(&backup_skse);
                } else {
                    let _ = self.saves_set_aside(&original);
                    detail.push_str("; её .skse отличается от файла сейва и отложена рядом");
                }
            }
            let _ = std::fs::remove_file(sidecar_path(&original));
            self.timeline_note_event(
                &loc.inst,
                &loc.profile,
                &format!("Оригинал сейва уже на месте: {stem}"),
                Some(detail),
            );
            lock(&self.saves.heads).remove(&p);
            self.saves_emit_now();
            return Ok(());
        }
        if old_hash != sc.cleaned_hash {
            return Err(AppError::new(format!(
                "Сейв {stem} изменился после очистки DXMod (или это другой сейв с тем же \
                 именем): оригинал {original_rel} к нему не относится, и DXMod его не вернёт. \
                 Копия остаётся на месте."
            )));
        }
        let kept = free_path(&loc.backup, &stem, &format!("cleaned-{}", now_tag()), "ess");
        let tmp = p.with_file_name(format!(".{name}.dxmod-restore.tmp"));
        let skse_tmp = match &orig_skse {
            Some(h) if Some(h) != live_skse.as_ref() => Some(skse.with_file_name(format!(
                ".{}.dxmod-restore.tmp",
                skse.file_name().unwrap_or_default().to_string_lossy()
            ))),
            _ => None,
        };
        let mut j = Journal {
            op: "restore".into(),
            stage: "prepare".into(),
            save: p.clone(),
            profile: loc.profile.clone(),
            tmp: Some(tmp.clone()),
            skse_tmp: skse_tmp.clone(),
            skse_hash: orig_skse.clone(),
            made: vec![kept.clone(), skse_of(&kept)],
            original: Some(original.clone()),
            old_hash: old_hash.clone(),
            new_hash: new_hash.clone(),
            sidecar: Some(sidecar_path(&original)),
            title: format!("Сейв возвращён к оригиналу: {stem}"),
            detail: Some(format!(
                "очищенный файл сохранён как {}{}",
                rel(&kept),
                if skse_tmp.is_some() {
                    "; .skse оригинала тоже возвращён, заменённый лежит рядом с очищенным"
                } else {
                    ""
                }
            )),
            ..Journal::default()
        };
        self.saves_journal_write(&loc, &j)?;
        test_hooks::power_cut("restore:prepared")?;
        let r = (|| -> AppResult<()> {
            copy_durable(&p, &kept).map_err(|e| io_err("копия очищенного сейва не записана", e))?;
            test_hooks::power_cut("restore:kept")?;
            if !hash_state(&kept).is(&old_hash) {
                return Err(AppError::new("Копия очищенного сейва не совпала."));
            }
            if let Some(sh) = &live_skse {
                copy_durable(&skse, &skse_of(&kept)).map_err(|e| io_err("копия .skse не записана", e))?;
                if !hash_state(&skse_of(&kept)).is(sh) {
                    return Err(AppError::new("Копия .skse не совпала."));
                }
            }
            write_durable_tmp(&tmp, &data)?;
            test_hooks::power_cut("restore:tmp")?;
            if !hash_state(&tmp).is(&new_hash) {
                return Err(AppError::new("Оригинал записался с ошибкой — сейв не тронут."));
            }
            if let (Some(t), Some(h)) = (&skse_tmp, &orig_skse) {
                let d = std::fs::read(&backup_skse).map_err(|e| io_err(".skse оригинала не читается", e))?;
                write_durable_tmp(t, &d)?;
                if !hash_state(t).is(h) {
                    return Err(AppError::new(".skse оригинала записался с ошибкой — сейв не тронут."));
                }
            }
            if !hash_state(&p).is(&old_hash) {
                return Err(AppError::new("Сейв изменился во время возврата — он не тронут."));
            }
            Ok(())
        })();
        if let Err(e) = r {
            if !test_hooks::is_power_cut(&e) {
                self.saves_rollback(&loc, &j);
            }
            return Err(e);
        }
        j.stage = "commit".into();
        self.saves_journal_write(&loc, &j)?;
        test_hooks::power_cut("restore:commit")?;
        if let Err(e) = durable_rename(&tmp, &p) {
            let r = why(&e);
            self.saves_journal_reason(&loc, &mut j, format!("оригинал не встал на место: {r}"));
            return Err(io_err("оригинал не встал на место (повторится при следующем открытии)", r));
        }
        test_hooks::power_cut("restore:renamed")?;
        if let Some(t) = &skse_tmp
            && let Err(e) = durable_rename(t, &skse)
        {
            let r = why(&e);
            self.saves_journal_reason(&loc, &mut j, format!(".skse оригинала не встал на место: {r}"));
            return Err(io_err(".skse оригинала не встал на место (повторится при следующем открытии)", r));
        }
        self.saves_finish(&loc, &j);
        let _ = self.saves_facts(&p);
        self.saves_emit_now();
        Ok(())
    }

    /// `trashSave`: `.ess` + `.skse` → `dxmod\replaced\saves`. Each file moves only while its
    /// SHA-256 is the one recorded in the journal, and nothing there is ever replaced.
    pub fn trash_save(self: &Arc<Self>, file: &str) -> AppResult<()> {
        self.wait_ready();
        let (loc, p) = self.saves_target(file)?;
        let _op = lock(&self.saves.op);
        self.saves_writable_locked(&loc)?;
        let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let ess_hash = match hash_state(&p) {
            HashState::Is(h) => h,
            HashState::Missing => return Err(AppError::new("Сейв не найден.")),
            HashState::Unreadable(e) => {
                return Err(io_err("сейв не читается (занят другой программой?) — повторите позже", e));
            }
        };
        let skse = skse_of(&p);
        let skse_hash = match hash_state(&skse) {
            HashState::Is(h) => Some(h),
            HashState::Missing => None,
            HashState::Unreadable(e) => {
                return Err(io_err(".skse не читается (занят другой программой?) — повторите позже", e));
            }
        };
        let mut to = loc.replaced.join(p.file_name().unwrap_or_default());
        if to.exists() || skse_of(&to).exists() {
            to = free_path(&loc.replaced, &stem, &now_tag(), "ess");
        }
        let mut moves = vec![(p.clone(), to.clone())];
        let mut move_hashes = vec![ess_hash];
        if let Some(h) = skse_hash {
            moves.push((skse, skse_of(&to)));
            move_hashes.push(h);
        }
        // A level-up save's record goes with it (last: until then it still has its save).
        let record = levelup::record_path(&p);
        match hash_state(&record) {
            HashState::Is(h) => {
                moves.push((record, levelup::record_path(&to)));
                move_hashes.push(h);
            }
            HashState::Missing => {}
            HashState::Unreadable(e) => {
                return Err(io_err("запись DXMod о сейве не читается (занята другой программой?) — повторите позже", e));
            }
        }
        let mut j = Journal {
            op: "trash".into(),
            stage: "commit".into(),
            save: p.clone(),
            profile: loc.profile.clone(),
            moves,
            move_hashes,
            title: format!("Сейв убран: {stem}"),
            detail: Some(format!(
                "перенесён в dxmod\\{}\\saves\\{}",
                crate::install::REPLACED_DIR,
                to.file_name().unwrap_or_default().to_string_lossy()
            )),
            ..Journal::default()
        };
        std::fs::create_dir_all(&loc.replaced).map_err(|e| io_err("папка replaced\\saves", e))?;
        self.saves_journal_write(&loc, &j)?;
        test_hooks::power_cut("trash:journal")?;
        for (k, (from, to)) in j.moves.clone().iter().enumerate() {
            if let Err(e) = move_checked(from, to, &j.move_hashes[k]) {
                self.saves_journal_reason(&loc, &mut j, format!("файл не перенесён: {e}"));
                return Err(AppError::new(format!(
                    "Сейв не перенесён: {e} (повторится при следующем обращении к сейвам)."
                )));
            }
            test_hooks::power_cut("trash:moved")?;
        }
        self.saves_finish(&loc, &j);
        lock(&self.saves.heads).remove(&p);
        lock(&self.saves.facts).remove(&p);
        self.saves_emit_now();
        Ok(())
    }

    fn saves_journal_path(loc: &Loc) -> PathBuf {
        loc.dxmod.join(BACKUP_DIR).join(JOURNAL)
    }

    fn saves_journal_write(&self, loc: &Loc, j: &Journal) -> AppResult<()> {
        let path = Self::saves_journal_path(loc);
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| io_err("папка saves-backup", e))?;
        }
        let data = serde_json::to_vec_pretty(j).map_err(|e| io_err("журнал", e))?;
        write_durable(&path, &data).map_err(|e| io_err("журнал не записан", e))
    }

    /// Records why the journal's operation waits (shown by every refused write).
    fn saves_journal_reason(&self, loc: &Loc, j: &mut Journal, reason: String) {
        self.log(&format!("saves: {} of {} waits: {reason}", j.op, j.save.display()));
        if j.reason.as_deref() != Some(reason.as_str()) {
            j.reason = Some(reason);
            let _ = self.saves_journal_write(loc, j);
        }
    }

    /// Undoes a `prepare` stage: the save is untouched; the temp files and DXMod's own fresh
    /// copies (always at names that were free) go.
    fn saves_rollback(&self, loc: &Loc, j: &Journal) {
        for t in j.tmp.iter().chain(&j.skse_tmp).chain(&j.record_tmp) {
            let _ = std::fs::remove_file(t);
        }
        for m in &j.made {
            if m.is_file() {
                let _ = std::fs::remove_file(m);
            }
        }
        let _ = std::fs::remove_file(Self::saves_journal_path(loc));
    }

    /// The operation is complete: tidy up (only copies proven identical to what is in place),
    /// write the clean record, record the «Машина времени» note, drop the journal.
    fn saves_finish(&self, loc: &Loc, j: &Journal) {
        for t in j.tmp.iter().chain(&j.skse_tmp).chain(&j.record_tmp) {
            let _ = std::fs::remove_file(t);
        }
        if j.op == "clean"
            && let Some(sp) = &j.sidecar
        {
            let prev = std::fs::read(sp)
                .ok()
                .and_then(|d| serde_json::from_slice::<Sidecar>(&d).ok())
                .filter(|s| same_path(&s.save, &j.save) && s.cleaned_hash == j.old_hash);
            let st = stamp_of(&j.save);
            let sc = Sidecar {
                save: j.save.clone(),
                original_hash: prev
                    .as_ref()
                    .map(|s| s.original_hash.clone())
                    .unwrap_or_else(|| j.old_hash.clone()),
                original_skse_hash: match &prev {
                    Some(s) => s.original_skse_hash.clone(),
                    None => j.skse_hash.clone(),
                },
                cleaned_hash: j.new_hash.clone(),
                cleaned_len: st.map(|s| s.0).unwrap_or(0),
                cleaned_mtime_ms: st.map(|s| ms_of(s.1)).unwrap_or(0),
            };
            if let Ok(d) = serde_json::to_vec_pretty(&sc)
                && let Err(e) = write_durable(sp, &d)
            {
                self.log(&format!("saves: clean record {} not written: {e}", sp.display()));
            }
        }
        if j.op == "restore"
            && let Some(o) = &j.original
            && hash_state(o).is(&j.new_hash)
            && hash_state(&j.save).is(&j.new_hash)
        {
            // The original is back in place; its copy is identical. Its .skse copy goes only
            // when it is identical to the .skse in place too, else it is put aside.
            let _ = std::fs::remove_file(o);
            let bs = skse_of(o);
            match (hash_state(&bs), hash_state(&skse_of(&j.save))) {
                (HashState::Is(a), HashState::Is(b)) if a == b => {
                    let _ = std::fs::remove_file(&bs);
                }
                (HashState::Missing, _) => {}
                _ => {
                    let _ = self.saves_set_aside(o);
                }
            }
            let _ = std::fs::remove_file(sidecar_path(o));
        }
        self.timeline_note_event(&loc.inst, &j.profile, &j.title, j.detail.clone());
        let _ = std::fs::remove_file(Self::saves_journal_path(loc));
        lock(&self.saves.heads).remove(&j.save);
        lock(&self.saves.facts).remove(&j.save);
    }

    /// Repairs an operation a power cut (or a crash) interrupted: called before every saves
    /// command. Not while the game, MO2, a launch or a restore runs (the next call does it).
    fn saves_repair(&self, loc: &Loc) {
        if !Self::saves_journal_path(loc).is_file() || self.saves_refusal(loc).is_some() {
            return;
        }
        let _op = lock(&self.saves.op);
        self.saves_repair_locked(loc);
    }

    /// The repair itself. A file it cannot read (in use, e.g. by OneDrive) means «try again
    /// later»: the journal stays, and every write is refused until it is done.
    fn saves_repair_locked(&self, loc: &Loc) {
        let path = Self::saves_journal_path(loc);
        let Ok(data) = std::fs::read(&path) else {
            return;
        };
        let Ok(mut j) = serde_json::from_slice::<Journal>(&data) else {
            self.log(&format!("saves: unreadable journal {} kept aside", path.display()));
            let _ = std::fs::rename(&path, path.with_extension(format!("broken-{}", now_tag())));
            return;
        };
        match (j.op.as_str(), j.stage.as_str()) {
            (levelup::OP, _) => self.levelup_repair(loc, j),
            ("trash", _) => {
                let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let (mut moved, mut left, mut gone) = (Vec::new(), Vec::new(), Vec::new());
                for (i, (from, to)) in j.moves.clone().iter().enumerate() {
                    let Some(h) = j.move_hashes.get(i).cloned() else {
                        self.log(&format!(
                            "saves: trash journal without hashes; {} left in place",
                            from.display()
                        ));
                        left.push(name(from));
                        continue;
                    };
                    match hash_state(from) {
                        HashState::Missing => {
                            // Moved before the cut, or removed by someone else.
                            if hash_state(to).is(&h) {
                                moved.push(name(to));
                            } else {
                                gone.push(name(from));
                            }
                        }
                        HashState::Unreadable(e) => {
                            self.saves_journal_reason(loc, &mut j, e);
                            return;
                        }
                        HashState::Is(x) if x != h => {
                            self.log(&format!(
                                "saves: {} changed since the trash began; left in place",
                                from.display()
                            ));
                            left.push(name(from));
                        }
                        HashState::Is(_) => match move_checked(from, to, &h) {
                            Ok(at) => moved.push(name(&at)),
                            Err(e) => {
                                self.saves_journal_reason(loc, &mut j, format!("файл не перенесён: {e}"));
                                return;
                            }
                        },
                    }
                }
                let stem = j
                    .save
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let mut detail: Vec<String> = Vec::new();
                if !moved.is_empty() {
                    detail.push(format!(
                        "перенесено в dxmod\\{}\\saves: {}",
                        crate::install::REPLACED_DIR,
                        moved.join(", ")
                    ));
                }
                if !left.is_empty() {
                    detail.push(format!(
                        "оставлено на месте, потому что файл изменился после начала: {}",
                        left.join(", ")
                    ));
                }
                if !gone.is_empty() {
                    detail.push(format!("уже не было на месте: {}", gone.join(", ")));
                }
                j.title = if left.is_empty() {
                    format!("{} (доведено после сбоя)", j.title)
                } else if moved.is_empty() {
                    format!("Сейв не убран: {stem}")
                } else {
                    format!("Сейв убран не полностью: {stem}")
                };
                j.detail = (!detail.is_empty()).then(|| detail.join("; "));
                self.saves_finish(loc, &j);
            }
            (_, "prepare") => {
                self.saves_rollback(loc, &j);
                self.log(&format!("saves: interrupted {} of {} rolled back", j.op, j.save.display()));
            }
            (_, "commit") => {
                match hash_state(&j.save) {
                    HashState::Unreadable(e) => {
                        self.saves_journal_reason(loc, &mut j, e);
                        return;
                    }
                    HashState::Missing => {
                        self.log(&format!(
                            "saves: {} is gone; interrupted {} dropped (backups stay)",
                            j.save.display(),
                            j.op
                        ));
                        for t in j.tmp.iter().chain(&j.skse_tmp) {
                            let _ = std::fs::remove_file(t);
                        }
                        let _ = std::fs::remove_file(&path);
                        return;
                    }
                    HashState::Is(now) if now == j.old_hash => match j.tmp.as_ref().map(|t| (t, hash_state(t))) {
                        Some((t, HashState::Is(h))) if h == j.new_hash => {
                            if let Err(e) = durable_rename(t, &j.save) {
                                let r = format!("{} не встал на место: {}", j.save.display(), why(&e));
                                self.saves_journal_reason(loc, &mut j, r);
                                return;
                            }
                        }
                        Some((_, HashState::Unreadable(e))) => {
                            self.saves_journal_reason(loc, &mut j, e);
                            return;
                        }
                        _ => {
                            // The new content is gone: nothing changed, undo the copies.
                            self.saves_rollback(loc, &j);
                            return;
                        }
                    },
                    HashState::Is(now) if now == j.new_hash => {}
                    HashState::Is(_) => {
                        // Someone else changed the save since: leave everything, drop the journal.
                        self.log(&format!(
                            "saves: {} changed outside DXMod during a repair; journal dropped",
                            j.save.display()
                        ));
                        for t in j.tmp.iter().chain(&j.skse_tmp) {
                            let _ = std::fs::remove_file(t);
                        }
                        let _ = std::fs::remove_file(&path);
                        return;
                    }
                }
                // A restore's .skse.
                if let (Some(t), Some(h)) = (&j.skse_tmp, &j.skse_hash) {
                    let live = skse_of(&j.save);
                    match hash_state(t) {
                        HashState::Is(x) if &x == h => {
                            if let Err(e) = durable_rename(t, &live) {
                                let r = format!("{} не встал на место: {}", live.display(), why(&e));
                                self.saves_journal_reason(loc, &mut j, r);
                                return;
                            }
                        }
                        HashState::Unreadable(e) => {
                            self.saves_journal_reason(loc, &mut j, e);
                            return;
                        }
                        _ => {
                            let _ = std::fs::remove_file(t);
                        }
                    }
                }
                j.title.push_str(" (доведено после сбоя)");
                self.saves_finish(loc, &j);
            }
            _ => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    /// The session changed (another instance or profile): cached sources are stale, and a
    /// write a power cut interrupted in this instance is repaired now.
    pub(crate) fn saves_session_changed(&self) {
        *lock(&self.saves.sources) = None;
        if let Ok(Some(loc)) = self.saves_loc() {
            self.saves_repair(&loc);
            self.levelup_tidy(&loc);
        }
    }
}

/// Writes the new content next to the save (flushed), not yet in place.
fn write_durable_tmp(tmp: &Path, data: &[u8]) -> AppResult<()> {
    use std::io::Write;
    let r = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(tmp)?;
        f.write_all(data)?;
        f.sync_all()
    })();
    r.map_err(|e| {
        let _ = std::fs::remove_file(tmp);
        io_err("временный файл не записан", why(&e))
    })
}

/// The cleaned save says what it must: same header and threads, the zeroed threads stopped,
/// exactly the selected elements gone.
fn verify(
    before: &SaveFacts,
    after: &SaveFacts,
    sel: &ess::Selection,
    cleaned: &Ess,
    running_drop: u32,
) -> Result<(), String> {
    if after.error.is_some() || after.papyrus_error.is_some() {
        return Err("раздел Papyrus не читается".into());
    }
    if (after.save_number, &after.character, &after.plugins, &after.light_plugins)
        != (before.save_number, &before.character, &before.plugins, &before.light_plugins)
    {
        return Err("заголовок или список плагинов изменился".into());
    }
    if after.threads != before.threads || after.suspended_stacks != before.suspended_stacks {
        return Err("изменилось число потоков".into());
    }
    let mut removed: Vec<usize> = sel
        .unattached
        .iter()
        .chain(&sel.undefined_instances)
        .copied()
        .collect();
    removed.sort_unstable();
    removed.dedup();
    if after.instances as usize != before.instances as usize - removed.len() {
        return Err("число экземпляров не сходится".into());
    }
    if after.scripts.len() != before.scripts.len() - sel.undefined_scripts.len()
        || after.references as usize != before.references as usize - sel.undefined_references.len()
    {
        return Err("число скриптов или ссылок не сходится".into());
    }
    // Threads are never removed, so the indices still point at the same threads: every
    // opcode of every frame of a zeroed thread is NOP now.
    let p = cleaned.papyrus.as_ref().map_err(|e| e.to_string())?;
    for &i in sel.zero_threads.iter().chain(&sel.undefined_threads) {
        let t = p.threads.get(i).ok_or("поток пропал")?;
        for f in &t.frames {
            let code = &cleaned.body[f.code.0 as usize..f.code.1 as usize];
            if code.len() != f.ops as usize || code.iter().any(|&b| b != 0) {
                return Err("поток не остановлен".into());
            }
        }
    }
    if after.running + running_drop != before.running {
        return Err("остановлено не столько потоков, сколько выбрано".into());
    }
    Ok(())
}

/// The plan's fixes, details and warnings (Russian).
fn plan_details(
    ess: &Ess,
    fixes: &[SaveFix],
    thread_scripts: &[String],
    sel: &ess::Selection,
    plan: &mut SaveCleanPlan,
) {
    let Ok(p) = ess.papyrus.as_ref() else {
        return;
    };
    let b = &ess.body;
    let name = |t: &ess::Thread| {
        let f = &t.frames[0];
        format!("{}.{}", p.string(b, f.script), p.string(b, f.event))
    };
    let grouped = |idx: &[usize]| -> String {
        let mut m: Vec<(String, u32)> = Vec::new();
        for &i in idx {
            let n = name(&p.threads[i]);
            match m.iter_mut().find(|x| x.0 == n) {
                Some(x) => x.1 += 1,
                None => m.push((n, 1)),
            }
        }
        m.iter()
            .map(|(n, k)| if *k > 1 { format!("{n} ×{k}") } else { n.clone() })
            .collect::<Vec<_>>()
            .join(", ")
    };
    for fix in fixes {
        match fix {
            SaveFix::ZeroThreads => {
                let k = sel.zero_threads.len();
                plan.fixes.push(SaveCleanFix {
                    fix: *fix,
                    count: k as u32,
                    detail: if k == 0 {
                        "работающих потоков выбранных скриптов нет".into()
                    } else {
                        format!(
                            "остановить {} ({})",
                            ru::count(k, ["работающий поток", "работающих потока", "работающих потоков"]),
                            grouped(&sel.zero_threads)
                        )
                    },
                });
                if thread_scripts.is_empty() {
                    plan.warnings.push(
                        "Не выбраны скрипты: отметьте в таблице потоков те, чьи работающие потоки \
                         нужно остановить."
                            .into(),
                    );
                }
                for s in thread_scripts {
                    let key = s.to_lowercase();
                    let entry = |t: &ess::Thread| -> Option<String> {
                        if let Some(f) = t.frames.first() {
                            return Some(p.string(b, f.script).to_lowercase());
                        }
                        p.stacks1
                            .iter()
                            .chain(&p.stacks2)
                            .find(|st| st.id == t.id)
                            .and_then(|st| st.msg)
                            .map(|m| p.string(b, m.script).to_lowercase())
                    };
                    let running = p
                        .threads
                        .iter()
                        .filter(|t| t.running() && entry(t).as_deref() == Some(key.as_str()))
                        .count();
                    let suspended = p
                        .threads
                        .iter()
                        .filter(|t| {
                            t.suspended
                                && t.frames.is_empty()
                                && entry(t).as_deref() == Some(key.as_str())
                        })
                        .count();
                    if running == 0 {
                        plan.warnings.push(format!(
                            "У {s} нет работающих потоков — останавливать нечего."
                        ));
                    }
                    if suspended > 0 {
                        plan.warnings.push(format!(
                            "{} {s} не трогаются — они отработают после загрузки, когда \
                             работающие потоки остановлены.",
                            ru::count(suspended, ["приостановленный поток", "приостановленных потока", "приостановленных потоков"])
                        ));
                    }
                }
                for &i in &sel.zero_threads {
                    let t = &p.threads[i];
                    if t.has_message
                        && let Some(m) = p.messages.iter().find(|m| m.id == Some(t.id)).and_then(|m| m.msg)
                    {
                        plan.warnings.push(format!(
                            "Поток {} сейчас ждёт нативную функцию {}.{}. ReSaver предупреждает, \
                             что остановка такого потока может дать непредсказуемый результат. \
                             Оригинал сейва DXMod сохранит — его можно вернуть.",
                            name(t),
                            p.string(b, m.script),
                            p.string(b, m.event)
                        ));
                    }
                }
            }
            SaveFix::RemoveUnattached => {
                let k = sel.unattached.len();
                plan.fixes.push(SaveCleanFix {
                    fix: *fix,
                    count: k as u32,
                    detail: if k == 0 {
                        "экземпляров без привязки нет".into()
                    } else {
                        format!(
                            "убрать {} без привязки к объекту",
                            ru::count(k, ["экземпляр скрипта", "экземпляра скриптов", "экземпляров скриптов"])
                        )
                    },
                });
            }
            SaveFix::RemoveUndefined => {
                let k = sel.undefined_scripts.len()
                    + sel.undefined_instances.len()
                    + sel.undefined_references.len()
                    + sel.undefined_threads.len();
                let names: Vec<String> = sel
                    .undefined_scripts
                    .iter()
                    .take(5)
                    .map(|&i| p.string(b, p.scripts[i].name).into_owned())
                    .collect();
                plan.fixes.push(SaveCleanFix {
                    fix: *fix,
                    count: k as u32,
                    detail: if k == 0 {
                        "скриптов без определения нет".into()
                    } else {
                        format!(
                            "убрать {}, {}, {} и остановить {}{}",
                            ru::count(sel.undefined_scripts.len(), ["скрипт без определения", "скрипта без определения", "скриптов без определения"]),
                            ru::count(sel.undefined_instances.len(), ["экземпляр", "экземпляра", "экземпляров"]),
                            ru::count(sel.undefined_references.len(), ["ссылку", "ссылки", "ссылок"]),
                            ru::count(sel.undefined_threads.len(), ["поток", "потока", "потоков"]),
                            if names.is_empty() {
                                String::new()
                            } else {
                                format!(" ({})", names.join(", "))
                            }
                        )
                    },
                });
                if sel.undefined_suspended > 0 {
                    plan.warnings.push(format!(
                        "{} скриптов без определения ждут в очереди: ReSaver их не трогает, \
                         DXMod тоже.",
                        ru::count(sel.undefined_suspended, ["приостановленный поток", "приостановленных потока", "приостановленных потоков"])
                    ));
                }
            }
        }
    }
    if ess.header.compression != ess::Compression::None {
        plan.warnings.push(
            "Сейв сжат. DXMod сожмёт его заново своим упаковщиком: содержимое то же, что \
             записал бы ReSaver, но байты сжатого файла другие."
                .into(),
        );
    }
    if fixes.is_empty() {
        plan.blocked = Some("Не выбрано ни одного исправления.".into());
    } else if sel.is_empty() {
        plan.blocked = Some("Выбранные исправления ничего не меняют в этом сейве.".into());
    }
}

/// Power-cut injection for the crash-safety tests: at a named step the operation stops dead
/// (no rollback, no tidy-up), as if the machine lost power there. No-op outside tests.
pub(crate) mod test_hooks {
    use crate::error::{AppError, AppResult};

    const MARK: &str = "[тест: отключение питания]";

    #[cfg(test)]
    thread_local! {
        static CUT_AT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    }

    /// `Err` at the chosen step.
    pub fn power_cut(step: &str) -> AppResult<()> {
        #[cfg(test)]
        if CUT_AT.with(|c| c.borrow().as_deref() == Some(step)) {
            return Err(AppError::new(format!("{MARK} {step}")));
        }
        let _ = step;
        Ok(())
    }

    pub fn is_power_cut(e: &AppError) -> bool {
        e.0.starts_with(MARK)
    }

    /// Cut the power at `step` on this thread (`None` = never).
    #[cfg(test)]
    pub fn cut_at(step: Option<&str>) {
        CUT_AT.with(|c| *c.borrow_mut() = step.map(str::to_string));
    }

    #[cfg(test)]
    type RenameHook = Box<dyn Fn(&std::path::Path)>;

    #[cfg(test)]
    thread_local! {
        static BEFORE_RENAME: std::cell::RefCell<Option<RenameHook>> = const { std::cell::RefCell::new(None) };
    }

    /// Runs the test's hook with the target just before a no-replace rename (a file that
    /// appears between the check and the rename).
    pub fn before_rename(dst: &std::path::Path) {
        #[cfg(test)]
        BEFORE_RENAME.with(|h| {
            if let Some(f) = h.borrow().as_ref() {
                f(dst);
            }
        });
        let _ = dst;
    }

    #[cfg(test)]
    pub fn set_before_rename(f: Option<RenameHook>) {
        BEFORE_RENAME.with(|h| *h.borrow_mut() = f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_never_replaces_and_reasons_say_what_to_do() {
        let dir = std::env::temp_dir().join(format!("dxmod-saves-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.ess"), dir.join("b.ess"));
        std::fs::write(&a, "mine").unwrap();
        std::fs::write(&b, "someone else's").unwrap();
        assert!(rename_no_replace(&a, &b).is_err());
        assert_eq!(std::fs::read(&b).unwrap(), b"someone else's");
        assert_eq!(std::fs::read(&a).unwrap(), b"mine");
        let c = dir.join("c.ess");
        rename_no_replace(&a, &c).unwrap();
        assert!(!a.exists() && std::fs::read(&c).unwrap() == b"mine");
        let _ = std::fs::remove_dir_all(&dir);

        let full = why(&std::io::Error::from_raw_os_error(112));
        assert!(full.starts_with("на диске не хватает места"), "{full}");
        let busy = why(&std::io::Error::from_raw_os_error(32));
        assert!(busy.contains("занят другой программой"), "{busy}");
        assert!(why(&std::io::Error::from_raw_os_error(5)).contains("нет доступа"));
    }
}
