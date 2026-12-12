//! «BSA/BA2» tab, stage A (design note `docs\notes\bsa-ini-design.md` §3.1–3.4, §3.7, §6–9):
//! every archive of the active profile with its real state, browsing and search inside, previews
//! through the `dxpreview` pipeline of «Виртуальный Data», the integrity check, and extraction
//! into a NEW disabled mod or a folder OUTSIDE the build. Nothing here writes an archive;
//! extraction never overwrites a file and never writes into an existing mod or Overwrite.
//!
//! - [`list`]: the rows, rebuilt on the vdata worker after each tree build (same generation, so
//!   ids `"<gen>.<n>"` and entry refs `"<gen>.x<n>.<entry>"` die with the tree they belong to);
//! - [`browse`]: the folder tree of one archive, entry states, search;
//! - [`check`]: the background task `archive-check`, results cached in
//!   `<data>\cache\archives\checks.json` by (path, size, time);
//! - [`extract`]: plan and the task `archive-extract` with its journal
//!   (`<instance>\dxmod\staging\extract-<id>\extract.json`) and the recovery at open;
//! - [`model`]: the contract types.
//!
//! Commands: `list_archives`, `list_archive`, `search_archives`, `preview_archive_entry`,
//! `check_archive`, `plan_extract`, `extract_archive`, `cancel_archive_task`,
//! `pick_extract_folder`, `reveal_archive`; event [`EV_ARCHIVES`] with `ArchiveList`.

pub mod browse;
pub mod check;
pub mod extract;
pub mod list;
pub mod model;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use doryx_core::ConflictIndex;
use doryx_insight::bsa::BsaDirectory;
use doryx_insight::dds::View;
use rayon::prelude::*;

use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};
use crate::vdata::model::TexturePreviewOptions;
use crate::vdata::preview::{Source, SourceError};
use crate::vdata::tree::{VTree, cmp_name};
use model::*;

/// The `archives` event (`ArchiveList`; must match `app/src/api/tauri.ts`).
pub const EV_ARCHIVES: &str = "archives";
/// Task ids (`tasks` event).
pub const TASK_CHECK: &str = "archive-check";
pub const TASK_EXTRACT: &str = "archive-extract";
/// Rows per page at most.
pub const MAX_PAGE: u32 = 500;
/// Search hits at most.
pub const MAX_SEARCH: u32 = 1000;
/// Text previews read at most this much.
pub const MAX_TEXT: u64 = 256 << 10;
/// Folder trees kept (the archives opened last).
const TREES_KEPT: usize = 8;
/// The busy mark of an extraction into a new mod (see [`Core::archives_writes_allowed`]).
pub(crate) const BUSY_NEW_MOD: &str = "new-mod";

/// One built list with its internal facts.
pub(crate) struct ListState {
    pub generation: u64,
    pub session: u64,
    pub index_generation: u64,
    pub profile: String,
    pub rows: Vec<ArchiveRow>,
    pub items: Vec<list::Item>,
    pub missing_in_ini: Vec<String>,
    /// The vdata tree of this generation (entry states, loose copies).
    pub tree: Arc<VTree>,
}

impl ListState {
    fn api(&self) -> ArchiveList {
        ArchiveList {
            generation: self.generation,
            profile: self.profile.clone(),
            archives: self.rows.clone(),
            missing_in_ini: self.missing_in_ini.clone(),
            building: false,
        }
    }
}

/// What the list needs besides the tree (taken with the vdata job).
pub(crate) struct ArchivesJob {
    pub session: u64,
    pub index_generation: u64,
    pub profile: String,
    pub index: Arc<ConflictIndex>,
    pub origin_mod: Vec<Option<u32>>,
    pub disabled: Vec<(String, PathBuf, Option<u32>)>,
    pub plugins: Vec<(String, bool)>,
    pub ini_names: Vec<String>,
}

/// Folder trees of the archives opened last: (path, size, time, tree).
type TreeCache = Mutex<Vec<(PathBuf, u64, i64, Arc<browse::Tree>)>>;

/// State of the tab in the core.
#[derive(Default)]
pub(crate) struct ArchivesRuntime {
    pub(crate) list: Mutex<Option<Arc<ListState>>>,
    facts: list::FactsCache,
    trees: TreeCache,
    checks: Mutex<Option<check::CheckCache>>,
    /// The running task: `"check"`, `"extract"` (a folder outside the build) or
    /// [`BUSY_NEW_MOD`]. A leaf lock: never held while another lock is taken.
    busy: Mutex<Option<&'static str>>,
    pub(crate) cancel: AtomicBool,
    /// Tests: the free space a plan sees.
    pub(crate) free_space: Mutex<Option<u64>>,
    /// Tests: hooks of the extraction (progress, a simulated power cut).
    pub(crate) hooks: Mutex<extract::Hooks>,
}

/// Clears the busy mark when the task ends (also on errors).
pub(crate) struct Busy<'a>(&'a ArchivesRuntime);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        *lock(&self.0.busy) = None;
    }
}

fn stale_list() -> AppError {
    AppError::new("Список архивов обновился — выберите архив заново.")
}

fn building() -> AppError {
    AppError::new("Собираю список архивов… Попробуйте через несколько секунд.")
}

/// `"<gen>.<n>"`.
fn parse_id(id: &str) -> Option<(u64, usize)> {
    let (g, n) = id.split_once('.')?;
    Some((g.parse().ok()?, n.parse().ok()?))
}

/// `"<gen>.x<n>.<entry>"`.
fn parse_ref(r: &str) -> Option<(u64, usize, u32)> {
    let mut it = r.split('.');
    let g = it.next()?.parse().ok()?;
    let n = it.next()?.strip_prefix('x')?.parse().ok()?;
    let e = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((g, n, e))
}

/// Text of a preview: UTF-8 (BOM dropped), UTF-16 with a BOM, else the ANSI code page.
fn decode_text(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        return String::from_utf16_lossy(&units);
    }
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        // Cut in the middle of a character at the 256 KiB limit.
        Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned(),
        Err(_) => doryx_core::platform::decode_code_page(doryx_core::platform::ansi_code_page(), b),
    }
}

/// Russian size: «1,5 ГБ», «340 МБ», «12 КБ», «7 Б».
pub(crate) fn size_ru(b: u64) -> String {
    let f = b as f64;
    let (v, u) = if b >= 1 << 30 {
        (f / (1u64 << 30) as f64, "ГБ")
    } else if b >= 1 << 20 {
        (f / (1u64 << 20) as f64, "МБ")
    } else if b >= 1 << 10 {
        (f / 1024.0, "КБ")
    } else {
        return format!("{b} Б");
    };
    let s = if v >= 100.0 { format!("{v:.0}") } else { format!("{v:.1}") };
    format!("{} {u}", s.replace('.', ","))
}

impl Core {
    // ------------------------------------------------------------------ the list

    /// The session changed (instance opened, profile switched): the old list is gone.
    pub(crate) fn archives_session_changed(&self) {
        *lock(&self.archives.list) = None;
        lock(&self.archives.trees).clear();
        let profile = lock(&self.session).as_ref().map(|s| s.profile.name.clone()).unwrap_or_default();
        let list = ArchiveList {
            generation: self.vdata.generation.load(Ordering::SeqCst),
            profile,
            archives: Vec::new(),
            missing_in_ini: Vec::new(),
            building: true,
        };
        self.events.emit(EV_ARCHIVES, serde_json::to_value(&list).unwrap_or_default());
    }

    fn check_cache<R>(&self, f: impl FnOnce(&mut check::CheckCache) -> R) -> R {
        let mut g = lock(&self.archives.checks);
        let c = g.get_or_insert_with(|| check::CheckCache::load(&self.paths.data_dir));
        f(c)
    }

    /// Builds the list for a finished tree (the vdata worker) and announces it, unless the
    /// session moved on.
    pub(crate) fn archives_rebuild(&self, job: &ArchivesJob, tree: &Arc<VTree>) {
        let t0 = Instant::now();
        let input = list::ListInput {
            index: &job.index,
            origin_mod: &job.origin_mod,
            disabled: &job.disabled,
            plugins: &job.plugins,
            ini_names: &job.ini_names,
            tree,
            generation: tree.generation,
        };
        let (rows, items) = self.check_cache(|c| {
            list::build(&input, &self.vdata.bsa_cache, &self.archives.facts, &|p, len, t| c.summary(p, len, t))
        });
        let st = Arc::new(ListState {
            generation: tree.generation,
            session: job.session,
            index_generation: job.index_generation,
            profile: job.profile.clone(),
            rows,
            items,
            missing_in_ini: tree.missing_in_ini.clone(),
            tree: tree.clone(),
        });
        let ms = t0.elapsed().as_millis();
        if self.archives_publish(st.clone()) {
            self.log(&format!(
                "archives: generation {}, {} rows ({} loaded), list {ms} ms",
                st.generation,
                st.rows.len(),
                st.rows.iter().filter(|r| r.state == ArchiveState::Loaded).count()
            ));
        }
    }

    /// Installs a list unless the session moved on, and announces it.
    fn archives_publish(&self, st: Arc<ListState>) -> bool {
        {
            let guard = lock(&self.session);
            let current = guard
                .as_ref()
                .is_some_and(|s| s.id == st.session && s.index_generation == st.index_generation);
            if !current {
                return false;
            }
            *lock(&self.archives.list) = Some(st.clone());
        }
        self.events.emit(EV_ARCHIVES, serde_json::to_value(st.api()).unwrap_or_default());
        true
    }

    /// The current list (an error while it builds).
    pub(crate) fn archives_state(&self) -> AppResult<Arc<ListState>> {
        let sid = self.with_session(|s| Ok(s.id))?;
        lock(&self.archives.list)
            .clone()
            .filter(|l| l.session == sid)
            .ok_or_else(building)
    }

    fn resolve_archive(&self, id: &str) -> AppResult<(Arc<ListState>, usize)> {
        let st = self.archives_state()?;
        let (g, n) = parse_id(id).ok_or_else(stale_list)?;
        if g != st.generation || n >= st.rows.len() {
            return Err(stale_list());
        }
        Ok((st, n))
    }

    /// Waits until the list of the current tree is built (tests).
    pub fn wait_archives(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        loop {
            let ready = self.wait_vdata(Duration::from_millis(1))
                && lock(&self.vdata.tree)
                    .as_ref()
                    .is_some_and(|t| t.archives_ready && lock(&self.archives.list).as_ref().is_some_and(|l| l.generation == t.generation));
            if ready {
                return true;
            }
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// `listArchives`.
    pub fn list_archives(&self) -> AppResult<ArchiveList> {
        let profile = self.with_session(|s| Ok(s.profile.name.clone()))?;
        match self.archives_state() {
            Ok(st) => Ok(st.api()),
            Err(_) => Ok(ArchiveList {
                generation: self.vdata.generation.load(Ordering::SeqCst),
                profile,
                archives: Vec::new(),
                missing_in_ini: Vec::new(),
                building: true,
            }),
        }
    }

    fn archive_dir(&self, st: &ListState, n: usize) -> AppResult<Arc<BsaDirectory>> {
        let item = &st.items[n];
        let row = &st.rows[n];
        item.dir.clone().ok_or_else(|| {
            AppError::new(match (row.format, &row.problem) {
                (ArchiveFormat::Ba2, _) => "Это архив Fallout 4/Starfield (BA2) — DXMod его не открывает.".to_string(),
                (_, Some(p)) => format!("{p}."),
                _ => "Архив не прочитан.".to_string(),
            })
        })
    }

    /// The folder tree of an archive (kept for the archives opened last).
    fn archive_tree(&self, item: &list::Item, dir: &BsaDirectory) -> Arc<browse::Tree> {
        {
            let mut trees = lock(&self.archives.trees);
            if let Some(i) = trees
                .iter()
                .position(|(p, l, t, _)| *p == item.path && *l == item.len && *t == item.mtime_ms)
            {
                let hit = trees.remove(i);
                let t = hit.3.clone();
                trees.push(hit);
                return t;
            }
        }
        let t = Arc::new(browse::Tree::build(dir));
        let mut trees = lock(&self.archives.trees);
        trees.push((item.path.clone(), item.len, item.mtime_ms, t.clone()));
        while trees.len() > TREES_KEPT {
            trees.remove(0);
        }
        t
    }

    /// The archive file is still the listed one (else the list is rebuilt).
    fn archive_unchanged(&self, item: &list::Item) -> AppResult<()> {
        let src = Source::Loose {
            path: item.path.clone(),
            size: item.len,
            mtime_ms: item.mtime_ms,
        };
        match src.check() {
            Ok(()) => Ok(()),
            Err(SourceError::Changed) => {
                self.archives_changed_on_disk();
                Err(AppError::new("Архив изменился — обновляю список."))
            }
            Err(e) => Err(AppError::new(e.text())),
        }
    }

    /// An archive differs from the list: rebuild the index (and so the tree and the list).
    fn archives_changed_on_disk(&self) {
        let bumped = {
            let mut g = lock(&self.session);
            match g.as_mut() {
                Some(s) if s.index_generation == s.generation => {
                    s.generation += 1;
                    true
                }
                _ => false,
            }
        };
        if bumped && let Some(core) = self.me.upgrade() {
            core.request_rebuild();
        }
    }

    // ------------------------------------------------------------------ browse

    /// `listArchive`: one page of one folder of one archive.
    pub fn list_archive(&self, archive_id: &str, folder: &str, opts: &ArchivePageOptions) -> AppResult<ArchivePage> {
        let (st, n) = self.resolve_archive(archive_id)?;
        let dir = self.archive_dir(&st, n)?;
        let item = &st.items[n];
        self.archive_unchanged(item)?;
        let tree = self.archive_tree(item, &dir);
        let node_id = tree
            .find(folder)
            .ok_or_else(|| AppError::new(format!("Папки «{folder}» нет в архиве (список мог обновиться).")))?;
        let node = &tree.nodes[node_id as usize];
        let vt = Some(st.tree.as_ref());
        let state_of = |e: u32| -> (ArchiveEntryState, Option<crate::vdata::model::VDataWinner>) {
            match dir.entries.get(e as usize) {
                Some(en) => browse::entry_state(vt, item.tree_index, &dir.path(en), e),
                None => (ArchiveEntryState::Unused, None),
            }
        };
        let sort = opts.sort.unwrap_or_default();
        let desc = opts.desc.unwrap_or(false);
        let mut subs: Vec<u32> = node.subdirs.clone();
        let mut files: Vec<u32> = node.files.clone();
        let name_of = |e: u32| dir.entries.get(e as usize).map_or("", |x| dir.name(x));
        let size_of = |e: u32| dir.entries.get(e as usize).map_or(0, |x| browse::stored_size(&dir, x));
        let mut states: std::collections::HashMap<u32, (ArchiveEntryState, Option<crate::vdata::model::VDataWinner>)> =
            std::collections::HashMap::new();
        match sort {
            ArchiveSort::Name => {
                files.sort_by(|&a, &b| cmp_name(name_of(a), name_of(b)));
            }
            ArchiveSort::Size => {
                subs.sort_by(|&a, &b| {
                    tree.nodes[a as usize]
                        .stored
                        .cmp(&tree.nodes[b as usize].stored)
                        .then_with(|| cmp_name(&tree.nodes[a as usize].name, &tree.nodes[b as usize].name))
                });
                files.sort_by(|&a, &b| size_of(a).cmp(&size_of(b)).then_with(|| cmp_name(name_of(a), name_of(b))));
            }
            ArchiveSort::State => {
                for &f in &files {
                    states.insert(f, state_of(f));
                }
                files.sort_by(|&a, &b| {
                    states[&a].0.cmp(&states[&b].0).then_with(|| cmp_name(name_of(a), name_of(b)))
                });
            }
        }
        if desc {
            subs.reverse();
            files.reverse();
        }
        let total = subs.len() + files.len();
        let limit = opts.limit.clamp(1, MAX_PAGE) as usize;
        let offset = (opts.offset as usize).min(total);
        let end = (offset + limit).min(total);
        let page_files: Vec<u32> = (offset..end)
            .filter(|&i| i >= subs.len())
            .map(|i| files[i - subs.len()])
            .collect();
        browse::read_sizes(&tree, &item.path, &dir, &page_files, Duration::from_millis(15));
        let mut entries = Vec::with_capacity(end - offset);
        for i in offset..end {
            if let Some(&s) = subs.get(i) {
                let d = &tree.nodes[s as usize];
                entries.push(ArchiveEntry {
                    name: d.name.clone(),
                    path: d.path.clone(),
                    is_folder: true,
                    files: d.total_files,
                    stored_bytes: d.stored,
                    unpacked_bytes: (!d.packed_below).then_some(d.stored),
                    packed: d.packed_below,
                    kind: None,
                    state: None,
                    winner: None,
                    r#ref: None,
                });
                continue;
            }
            let f = files[i - subs.len()];
            let Some(e) = dir.entries.get(f as usize) else { continue };
            let path = dir.path(e);
            let (state, winner) = states.remove(&f).unwrap_or_else(|| state_of(f));
            let stored = browse::stored_size(&dir, e);
            entries.push(ArchiveEntry {
                name: dir.name(e).to_string(),
                kind: Some(browse::kind(&path)),
                path,
                is_folder: false,
                files: 1,
                stored_bytes: stored,
                unpacked_bytes: if e.compressed { tree.cached_size(f) } else { Some(stored) },
                packed: e.compressed,
                state: Some(state),
                winner,
                r#ref: Some(format!("{}.x{n}.{f}", st.generation)),
            });
        }
        Ok(ArchivePage {
            generation: st.generation,
            archive_id: archive_id.to_string(),
            folder: node.path.clone(),
            total: total as u32,
            offset: offset as u32,
            entries,
        })
    }

    /// `searchArchives`: substring or `*` / `?` over the paths of every archive (or one).
    pub fn search_archives(&self, query: &str, opts: &ArchiveSearchOptions) -> AppResult<ArchiveSearchResult> {
        let st = self.archives_state()?;
        let q = browse::ArchQuery::new(query);
        let limit = opts.limit.clamp(1, MAX_SEARCH) as usize;
        if q.is_empty() {
            return Ok(ArchiveSearchResult { generation: st.generation, total: 0, capped: false, hits: Vec::new() });
        }
        let rows: Vec<usize> = match opts.archive_id.as_deref().filter(|s| !s.is_empty()) {
            Some(id) => {
                let (s2, n) = self.resolve_archive(id)?;
                if s2.generation != st.generation {
                    return Err(stale_list());
                }
                vec![n]
            }
            None => (0..st.rows.len()).collect(),
        };
        let per_row: Vec<(usize, Vec<u32>, usize)> = rows
            .par_iter()
            .filter_map(|&n| {
                let dir = st.items[n].dir.as_ref()?;
                let mut hits = Vec::new();
                let mut count = 0usize;
                if q.simple() {
                    let folder_hit: Vec<bool> = dir.folders.iter().map(|f| q.occurs_in(f)).collect();
                    for (i, e) in dir.entries.iter().enumerate() {
                        if folder_hit.get(e.folder as usize).copied().unwrap_or(false) || q.occurs_in(dir.name(e)) {
                            count += 1;
                            if hits.len() < limit {
                                hits.push(i as u32);
                            }
                        }
                    }
                } else {
                    for (i, e) in dir.entries.iter().enumerate() {
                        let folder = dir.folder_of(e).trim_matches(['\\', '.']);
                        if q.matches(folder, dir.name(e)) {
                            count += 1;
                            if hits.len() < limit {
                                hits.push(i as u32);
                            }
                        }
                    }
                }
                (count > 0).then_some((n, hits, count))
            })
            .collect();
        let total: usize = per_row.iter().map(|(_, _, c)| c).sum();
        let mut hits = Vec::with_capacity(limit.min(total));
        'rows: for (n, list, _) in &per_row {
            let Some(dir) = st.items[*n].dir.as_ref() else { continue };
            for &i in list {
                if hits.len() >= limit {
                    break 'rows;
                }
                let Some(e) = dir.entries.get(i as usize) else { continue };
                hits.push(ArchiveSearchHit {
                    archive_id: st.rows[*n].id.clone(),
                    archive: st.rows[*n].name.clone(),
                    path: dir.path(e),
                    stored_bytes: browse::stored_size(dir, e),
                    packed: e.compressed,
                    r#ref: format!("{}.x{n}.{i}", st.generation),
                });
            }
        }
        Ok(ArchiveSearchResult {
            generation: st.generation,
            total: total as u32,
            capped: total > limit,
            hits,
        })
    }

    // ------------------------------------------------------------------ preview

    /// `previewArchiveEntry`: a texture or a mesh through the «Данные» pipeline, the first
    /// 256 KiB of a text file, or a note.
    pub fn preview_archive_entry(&self, r: &str, size: u32, opts: &TexturePreviewOptions) -> AppResult<ArchivePreview> {
        let st = self.archives_state()?;
        let (g, n, ei) = parse_ref(r).ok_or_else(stale_list)?;
        if g != st.generation || n >= st.items.len() {
            return Err(stale_list());
        }
        let dir = self.archive_dir(&st, n)?;
        let item = &st.items[n];
        let e = dir.entries.get(ei as usize).ok_or_else(stale_list)?;
        self.archive_unchanged(item)?;
        let name = dir.name(e).to_string();
        let lower = name.to_ascii_lowercase();
        let src = Source::Archive {
            archive: item.path.clone(),
            archive_len: item.len,
            archive_mtime: item.mtime_ms,
            dir: dir.clone(),
            entry: ei,
        };
        let empty = ArchivePreview { texture: None, mesh: None, text: None, note: None };
        let map = |e: SourceError| -> AppError {
            if e == SourceError::Changed {
                self.archives_changed_on_disk();
            }
            AppError::new(e.text())
        };
        if lower.ends_with(".dds") {
            let view = match opts.view.as_deref() {
                None => View::Rgb,
                Some(v) => View::parse(v).ok_or_else(|| AppError::new(format!("Неизвестный вид «{v}»")))?,
            };
            let t = self.texture_preview_src(st.generation, src, &name, size, view, opts.face, false).map_err(map)?;
            return Ok(ArchivePreview { texture: Some(t), ..empty });
        }
        if lower.ends_with(".nif") {
            let m = self.mesh_preview_src(&st.tree, &src)?;
            return Ok(ArchivePreview { mesh: Some(m), ..empty });
        }
        if [".ini", ".txt", ".json", ".psc", ".xml"].iter().any(|x| lower.ends_with(x)) {
            use std::io::Read;
            let (r, total) = src.reader().map_err(map)?;
            let mut buf = Vec::with_capacity(total.min(MAX_TEXT) as usize);
            r.take(MAX_TEXT)
                .read_to_end(&mut buf)
                .map_err(|e| AppError::new(format!("Файл не распаковывается: {e}")))?;
            let note = (total > MAX_TEXT).then(|| format!("Показаны первые 256 КБ из {}.", size_ru(total)));
            return Ok(ArchivePreview { text: Some(decode_text(&buf)), note, ..empty });
        }
        Ok(ArchivePreview {
            note: Some("Для файлов этого типа просмотра нет — файл можно распаковать.".into()),
            ..empty
        })
    }

    // ------------------------------------------------------------------ misc

    /// Marks an archive task running (one at a time).
    pub(crate) fn archives_begin(&self, what: &'static str) -> AppResult<Busy<'_>> {
        let mut b = lock(&self.archives.busy);
        if let Some(cur) = *b {
            return Err(AppError::new(match cur {
                "check" => "Уже идёт проверка архивов. Дождитесь её или остановите.",
                _ => "Уже идёт распаковка архива. Дождитесь её или остановите.",
            }));
        }
        *b = Some(what);
        self.archives.cancel.store(false, Ordering::SeqCst);
        Ok(Busy(&self.archives))
    }

    /// Refuses while an extraction into a new mod runs: it renames its folder into `mods\` and
    /// writes the list at its end, so launches, restores, «Склад», installs, hunts, try-ons and
    /// profile switches wait for it (plain list edits do not: the extraction reads the list
    /// when it writes it). The extraction itself re-checks them before its move.
    pub(crate) fn archives_writes_allowed(&self) -> AppResult<()> {
        if *lock(&self.archives.busy) == Some(BUSY_NEW_MOD) {
            return Err(AppError::new(
                "Идёт распаковка архива в новый мод. Дождитесь её окончания или остановите её во вкладке «BSA/BA2».",
            ));
        }
        Ok(())
    }

    /// `cancelArchiveTask`: stops the running check or extraction (returns at once).
    pub fn cancel_archive_task(&self) {
        if lock(&self.archives.busy).is_some() {
            self.archives.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// `revealArchive`: Explorer with the archive file selected.
    pub fn reveal_archive(&self, archive_id: &str) -> AppResult<()> {
        let (st, n) = self.resolve_archive(archive_id)?;
        let target = st.items[n].path.clone();
        if !target.exists() {
            self.archives_changed_on_disk();
            return Err(AppError::new("Архива больше нет на этом месте — обновляю список."));
        }
        reveal(self, &target)
    }
}

/// Explorer with `target` selected (the vdata revealer in tests).
pub(crate) fn reveal(core: &Core, target: &Path) -> AppResult<()> {
    let custom = lock(&core.vdata.revealer).clone();
    let res = match custom {
        Some(r) => r(target),
        None => tauri_plugin_opener::reveal_item_in_dir(target).map_err(|e| e.to_string()),
    };
    res.map_err(|e| AppError::new(format!("Не удалось открыть Проводник: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_refs_texts_and_sizes() {
        assert_eq!(parse_id("12.3"), Some((12, 3)));
        assert_eq!(parse_id("x.3"), None);
        assert_eq!(parse_ref("12.x3.40"), Some((12, 3, 40)));
        assert_eq!(parse_ref("12.a3.40"), None);
        assert_eq!(parse_ref("12.x3.40.1"), None);
        assert_eq!(decode_text(b"\xEF\xBB\xBFkey=1"), "key=1");
        assert_eq!(decode_text(&[0xFF, 0xFE, b'a', 0, b'b', 0]), "ab");
        assert_eq!(decode_text("Ящик".as_bytes()), "Ящик");
        let cut = "Ящик".as_bytes();
        assert_eq!(decode_text(&cut[..3]), "Я", "a character cut at the limit is dropped");
        assert_eq!(size_ru(1536), "1,5 КБ");
        assert_eq!(size_ru(3 << 30), "3,0 ГБ");
        assert_eq!(size_ru(500), "500 Б");
        assert_eq!(size_ru(250 << 20), "250 МБ");
    }

    /// The JSON shapes of the contract's unions and options.
    #[test]
    fn contract_shapes() {
        let all: ExtractSelection = serde_json::from_str("\"all\"").unwrap();
        assert_eq!(all, ExtractSelection::All(AllWord::All));
        assert_eq!(serde_json::to_string(&all).unwrap(), "\"all\"");
        let some: ExtractSelection = serde_json::from_str(r#"{"paths":["textures\\a.dds","meshes"]}"#).unwrap();
        assert_eq!(some, ExtractSelection::Paths { paths: vec![r"textures\a.dds".into(), "meshes".into()] });
        assert!(serde_json::from_str::<ExtractSelection>("\"some\"").is_err());
        let t: ExtractTarget = serde_json::from_str(r#"{"kind":"new-mod","name":"X (распаковано)"}"#).unwrap();
        assert_eq!(t, ExtractTarget::NewMod { name: "X (распаковано)".into() });
        let t: ExtractTarget = serde_json::from_str(r#"{"kind":"folder","path":"E:\\Out"}"#).unwrap();
        assert_eq!(serde_json::to_value(&t).unwrap(), serde_json::json!({"kind": "folder", "path": r"E:\Out"}));
        let o: ArchivePageOptions = serde_json::from_str(r#"{"offset":5,"limit":50,"sort":"state","desc":true}"#).unwrap();
        assert_eq!((o.offset, o.limit, o.sort, o.desc), (5, 50, Some(ArchiveSort::State), Some(true)));
        let s: ArchiveSearchOptions = serde_json::from_str(r#"{"archiveId":null,"limit":10}"#).unwrap();
        assert_eq!((s.archive_id, s.limit), (None, 10));
        let e = ArchiveEntry {
            name: "a.dds".into(),
            path: r"t\a.dds".into(),
            is_folder: false,
            files: 1,
            stored_bytes: 3,
            unpacked_bytes: None,
            packed: true,
            kind: Some(crate::vdata::model::VDataFileKind::Texture),
            state: Some(ArchiveEntryState::HiddenByLoose),
            winner: None,
            r#ref: Some("1.x2.3".into()),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["ref"], "1.x2.3");
        assert_eq!(v["state"], "hidden-by-loose");
        assert_eq!(v["unpackedBytes"], serde_json::Value::Null);
        assert_eq!(v["isFolder"], false);
        assert_eq!(serde_json::to_value(ArchiveState::DisabledMod).unwrap(), "disabled-mod");
        assert_eq!(serde_json::to_value(ArchiveFormat::Ba2).unwrap(), "ba2");
    }

    /// The command args as the JS side sends them: Tauri hands each one to serde as a
    /// `serde_json::Value` (not as text), which an untagged / internally tagged enum must accept.
    #[test]
    fn command_args_from_json_values() {
        use serde_json::json;
        let sel: ExtractSelection = serde_json::from_value(json!("all")).unwrap();
        assert_eq!(sel, ExtractSelection::All(AllWord::All));
        let sel: ExtractSelection = serde_json::from_value(json!({ "paths": ["textures\\sky.dds", "meshes"] })).unwrap();
        assert_eq!(sel, ExtractSelection::Paths { paths: vec![r"textures\sky.dds".into(), "meshes".into()] });
        let sel: ExtractSelection = serde_json::from_value(json!({ "paths": [] })).unwrap();
        assert_eq!(sel, ExtractSelection::Paths { paths: Vec::new() });
        for bad in [json!("All"), json!("some"), json!(null), json!({ "path": ["a"] }), json!(["a"])] {
            assert!(serde_json::from_value::<ExtractSelection>(bad.clone()).is_err(), "{bad}");
        }
        let t: ExtractTarget = serde_json::from_value(json!({ "kind": "new-mod", "name": "Sky (распаковано)" })).unwrap();
        assert_eq!(t, ExtractTarget::NewMod { name: "Sky (распаковано)".into() });
        let t: ExtractTarget = serde_json::from_value(json!({ "kind": "new-mod", "name": "" })).unwrap();
        assert_eq!(t, ExtractTarget::NewMod { name: String::new() });
        let t: ExtractTarget = serde_json::from_value(json!({ "kind": "folder", "path": "E:\\Out" })).unwrap();
        assert_eq!(t, ExtractTarget::Folder { path: r"E:\Out".into() });
        for bad in [
            json!({ "kind": "newMod", "name": "x" }),
            json!({ "kind": "overwrite" }),
            json!({ "kind": "folder" }),
            json!({ "name": "x" }),
            json!("new-mod"),
        ] {
            assert!(serde_json::from_value::<ExtractTarget>(bad.clone()).is_err(), "{bad}");
        }
        // And back: what the plan echoes.
        assert_eq!(
            serde_json::to_value(ExtractTarget::NewMod { name: "x".into() }).unwrap(),
            json!({ "kind": "new-mod", "name": "x" })
        );
    }

    /// `ArchiveProblem.kind` / `severity` are enums with the contract's strings.
    #[test]
    fn problem_kinds_and_severities() {
        use doryx_insight::bsa::check::{ProblemKind as K, Severity as S};
        for k in [K::Header, K::Bounds, K::Overlap, K::Hash, K::Order, K::Unpack, K::Size, K::Checksum, K::Prefix, K::Shared, K::Name] {
            let api: ArchiveProblemKind = k.into();
            assert_eq!(serde_json::to_value(api).unwrap(), k.as_str(), "{k:?}");
            assert_eq!(serde_json::from_value::<ArchiveProblemKind>(serde_json::json!(k.as_str())).unwrap(), api);
        }
        for s in [S::Error, S::Warning, S::Info] {
            let api: ArchiveProblemSeverity = s.into();
            assert_eq!(serde_json::to_value(api).unwrap(), s.as_str(), "{s:?}");
        }
        let p = ArchiveProblem {
            kind: ArchiveProblemKind::Checksum,
            severity: ArchiveProblemSeverity::Error,
            path: Some(r"t\a.dds".into()),
            text: "x".into(),
        };
        assert_eq!(
            serde_json::to_value(&p).unwrap(),
            serde_json::json!({ "kind": "checksum", "severity": "error", "path": r"t\a.dds", "text": "x" })
        );
        assert!(serde_json::from_value::<ArchiveProblemKind>(serde_json::json!("Header")).is_err());
    }
}
