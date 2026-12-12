//! «Конфликты наглядно» / «Виртуальный Data» (design note
//! `docs\notes\visual-conflicts-design.md`): the final Data folder of the ACTIVE profile as the
//! game sees it, every file with the copy that wins and the copies it hides, texture and mesh
//! previews. Read-only towards the build: nothing here changes a file of the modlist.
//!
//! - [`tree`]: the folder tree built from the conflict index (no second walk) plus the archive
//!   layer; lists, totals, search;
//! - [`archives`]: which archives the game loads and in what order; their directories (cached);
//! - [`preview`]: the copy a preview reads, DDS → PNG, the disk cache, tokens;
//! - [`model`]: the contract types.
//!
//! The tree is rebuilt in the background after every conflict-index build (loose files first,
//! ~tens of ms; the archive layer after it); each build has its own generation. Previews are
//! served by the custom protocol `dxpreview` from opaque tokens of the current generation.
//!
//! Commands: `get_vdata_status`, `list_vdata`, `search_vdata`, `get_file_origins`,
//! `compare_origins`, `get_texture_preview`, `get_conflict_preview`, `get_mesh_preview`,
//! `reveal_vdata_file`; event [`EV_VDATA`] with `VDataStatus`.

pub mod archives;
pub mod model;
pub mod preview;
pub mod tree;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use doryx_core::{ConflictIndex, OriginKind};
use doryx_insight::dds::View;
use doryx_insight::nif;

use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};
use model::*;
use preview::{ProtoResponse, Source, SourceError, TextureJob, TokenKind};
use tree::{ArchRef, Child, Filter, VTree};

/// The `vdata` event (`VDataStatus`; must match `app/src/api/tauri.ts`).
pub const EV_VDATA: &str = "vdata";
/// Rows per page at most.
pub const MAX_PAGE: u32 = 500;
/// Search hits returned at most.
pub const MAX_SEARCH: u32 = 1000;

/// Opens Explorer with a file selected (`tauri_plugin_opener::reveal_item_in_dir` in the app,
/// a recorder in tests).
pub type Revealer = Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

/// A build request: everything the tree needs, taken from the session.
#[derive(Clone)]
struct Job {
    session: u64,
    index_generation: u64,
    index: Arc<ConflictIndex>,
    profile: String,
    origin_mod: Vec<Option<u32>>,
    ini_dir: Option<PathBuf>,
    active: Vec<String>,
    /// «BSA/BA2»: the disabled mods (folder, path, id) and every plugin (name, active).
    disabled: Vec<(String, PathBuf, Option<u32>)>,
    plugins: Vec<(String, bool)>,
}

/// State of the virtual Data in the core.
#[derive(Default)]
pub(crate) struct VDataRuntime {
    pub(crate) tree: Mutex<Option<Arc<VTree>>>,
    status: Mutex<Option<VDataStatus>>,
    pub(crate) generation: AtomicU64,
    job: Mutex<Option<Job>>,
    worker: Mutex<bool>,
    /// Archive directories by path (shared with the «BSA/BA2» list).
    pub(crate) bsa_cache: archives::DirCache,
    compare: Mutex<HashMap<String, bool>>,
    compare_epoch: AtomicU64,
    tokens: Mutex<preview::Tokens>,
    /// Bytes in the disk cache as far as this session knows (measured by the first prune, then
    /// every write added); over [`preview::CACHE_CAP`] the oldest files are removed.
    cache_bytes: AtomicU64,
    cache_measured: std::sync::OnceLock<()>,
    pub(crate) revealer: Mutex<Option<Revealer>>,
    /// Timings of the last build (ms): loose tree, archive plan + directories, archive merge.
    pub(crate) timings: Mutex<(f64, f64, f64)>,
}

fn building_error() -> AppError {
    AppError::new("Собираю карту файлов… Попробуйте через несколько секунд.")
}

fn stale_ref() -> AppError {
    AppError::new("Список файлов обновился — откройте файл заново.")
}

fn iso(ms: i64) -> Option<String> {
    (ms > 0).then(|| {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|d| {
                d.with_timezone(&chrono::Local)
                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
            })
            .unwrap_or_default()
    })
}

/// A copy of a file in a tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    Loose { origin: u32, pos: usize },
    Arch(ArchRef),
}

impl Core {
    // ---------------------------------------------------------------- building

    /// A conflict index was installed: build the tree for it in the background. Never call
    /// while holding the session lock.
    pub(crate) fn vdata_index_installed(&self) {
        let job = {
            let guard = lock(&self.session);
            let Some(s) = guard.as_ref() else { return };
            let Some(index) = s.index.clone() else { return };
            let origin_mod = index
                .origins()
                .iter()
                .map(|o| (o.kind == OriginKind::Mod).then(|| s.ids.get(&o.name)).flatten())
                .collect();
            let ini_dir = if s.profile.settings.local_settings == Some(true) {
                Some(s.profile.dir.clone())
            } else {
                s.user_dirs(self.user_dirs.as_ref()).ok().map(|u| u.my_games)
            };
            let mut plugins: Vec<_> = s.plugins.plugins.iter().filter(|p| p.active).collect();
            plugins.sort_by_key(|p| p.priority);
            let disabled = s
                .profile
                .mods
                .iter()
                .filter(|m| !m.enabled && m.kind == doryx_core::ModKind::Regular && !m.is_separator)
                .filter_map(|m| m.path.clone().map(|p| (m.name.clone(), p, s.ids.get(&m.name))))
                .collect();
            Job {
                session: s.id,
                index_generation: s.index_generation,
                index,
                profile: s.profile.name.clone(),
                origin_mod,
                ini_dir,
                active: plugins.iter().map(|p| p.name.clone()).collect(),
                disabled,
                plugins: s.plugins.plugins.iter().map(|p| (p.name.clone(), p.active)).collect(),
            }
        };
        *lock(&self.vdata.job) = Some(job);
        let mut running = lock(&self.vdata.worker);
        if *running {
            return;
        }
        let Some(core) = self.me.upgrade() else { return };
        *running = true;
        drop(running);
        let spawned = std::thread::Builder::new()
            .name("dxmod-vdata".into())
            .spawn(move || core.vdata_loop());
        if spawned.is_err() {
            *lock(&self.vdata.worker) = false;
        }
    }

    /// The session changed (instance opened, profile switched): the old tree is gone.
    pub(crate) fn vdata_session_changed(&self) {
        *lock(&self.vdata.tree) = None;
        lock(&self.vdata.tokens).clear();
        let profile = lock(&self.session).as_ref().map(|s| s.profile.name.clone()).unwrap_or_default();
        let st = VDataStatus::building(self.vdata.generation.load(Ordering::SeqCst), &profile);
        *lock(&self.vdata.status) = Some(st.clone());
        self.events.emit(EV_VDATA, serde_json::to_value(&st).unwrap_or_default());
        self.archives_session_changed();
    }

    /// Sets what reveals files in Explorer (tests).
    pub fn set_vdata_revealer(&self, r: Revealer) {
        *lock(&self.vdata.revealer) = Some(r);
    }

    /// Waits until no tree build runs (tests).
    pub fn wait_vdata(&self, timeout: std::time::Duration) -> bool {
        let start = Instant::now();
        while *lock(&self.vdata.worker) || lock(&self.vdata.job).is_some() {
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        true
    }

    fn job_current(&self, job: &Job) -> bool {
        lock(&self.vdata.job).is_none()
            && lock(&self.session)
                .as_ref()
                .is_some_and(|s| s.id == job.session && s.index_generation == job.index_generation)
    }

    fn vdata_loop(self: Arc<Self>) {
        loop {
            let job = {
                let mut running = lock(&self.vdata.worker);
                match lock(&self.vdata.job).take() {
                    Some(j) => j,
                    None => {
                        *running = false;
                        return;
                    }
                }
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.vdata_build(&job)));
            if result.is_err() {
                let mut st = VDataStatus::building(self.vdata.generation.load(Ordering::SeqCst), &job.profile);
                st.state = BuildState::Error;
                st.archive_layer = BuildState::Error;
                st.message = Some("Не удалось собрать карту файлов (внутренняя ошибка DXMod).".into());
                self.vdata_publish(&job, None, st);
            }
        }
    }

    /// Installs a tree and its status unless the session moved on (checked under the session
    /// lock, so a profile switch can never be overwritten by an older build). Lock order:
    /// session, then the tree.
    fn vdata_publish(&self, job: &Job, tree: Option<Arc<VTree>>, st: VDataStatus) {
        {
            let guard = lock(&self.session);
            let current = guard
                .as_ref()
                .is_some_and(|s| s.id == job.session && s.index_generation == job.index_generation);
            if !current {
                return;
            }
            if let Some(t) = tree {
                *lock(&self.vdata.tree) = Some(t);
            }
            *lock(&self.vdata.status) = Some(st.clone());
        }
        self.events.emit(EV_VDATA, serde_json::to_value(&st).unwrap_or_default());
    }

    fn vdata_build(&self, job: &Job) {
        let generation = self.vdata.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let start = Instant::now();
        let loose = Arc::new(VTree::build_loose(job.index.clone(), generation, &job.profile, job.origin_mod.clone()));
        let loose_ms = start.elapsed().as_secs_f64() * 1000.0;
        if !self.job_current(job) {
            return;
        }
        let st = status_of(&loose, BuildState::Building, loose_ms);
        self.vdata_publish(job, Some(loose.clone()), st);
        self.log(&format!(
            "vdata: generation {generation}, {} files, {} folders, tree {loose_ms:.0} ms",
            loose.files(),
            loose.dirs()
        ));

        let a0 = Instant::now();
        let names = archives::ini_archive_names(job.ini_dir.as_deref());
        let mut plan = archives::plan(&job.index, &names, &job.active);
        archives::read_dirs(&mut plan.loaded, &self.vdata.bsa_cache);
        let read_ms = a0.elapsed().as_secs_f64() * 1000.0;
        if !self.job_current(job) {
            return;
        }
        let m0 = Instant::now();
        let errors: Vec<String> = plan.loaded.iter().filter_map(|a| a.error.clone()).collect();
        let full = Arc::new(loose.with_archives(plan.loaded, plan.not_loaded, plan.missing_in_ini));
        let merge_ms = m0.elapsed().as_secs_f64() * 1000.0;
        *lock(&self.vdata.timings) = (loose_ms, read_ms, merge_ms);
        if !self.job_current(job) {
            return;
        }
        let mut st = status_of(&full, BuildState::Ready, loose_ms + read_ms + merge_ms);
        if !errors.is_empty() {
            st.message = Some(format!(
                "Не все архивы прочитаны ({}): {}",
                errors.len(),
                errors.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
            ));
        }
        self.log(&format!(
            "vdata: archives {} loaded, {} only-in-archive files, read {read_ms:.0} ms, merge {merge_ms:.0} ms",
            full.archives.len(),
            full.files() - full.loose_files()
        ));
        self.vdata_publish(job, Some(full.clone()), st);
        // «BSA/BA2»: the archive list of this generation.
        if self.job_current(job) {
            self.archives_rebuild(
                &crate::archives::ArchivesJob {
                    session: job.session,
                    index_generation: job.index_generation,
                    profile: job.profile.clone(),
                    index: job.index.clone(),
                    origin_mod: job.origin_mod.clone(),
                    disabled: job.disabled.clone(),
                    plugins: job.plugins.clone(),
                    ini_names: names,
                },
                &full,
            );
        }
        // «Карта клавиш»: the controlmap winner and the archived scripts of this generation.
        if self.job_current(job) {
            self.keymap_request_rebuild();
        }
    }

    fn vtree(&self) -> AppResult<Arc<VTree>> {
        self.with_session(|_| Ok(()))?;
        lock(&self.vdata.tree).clone().ok_or_else(building_error)
    }

    // ---------------------------------------------------------------- commands

    /// `getVDataStatus`.
    pub fn get_vdata_status(&self) -> AppResult<VDataStatus> {
        let profile = self.with_session(|s| Ok(s.profile.name.clone()))?;
        Ok(lock(&self.vdata.status)
            .clone()
            .filter(|s| s.profile == profile)
            .unwrap_or_else(|| VDataStatus::building(self.vdata.generation.load(Ordering::SeqCst), &profile)))
    }

    /// `listVData`: one page of one folder.
    pub fn list_vdata(&self, path: &str, opts: &VDataListOptions) -> AppResult<VDataPage> {
        self.with_session(|_| Ok(()))?;
        let Some(t) = lock(&self.vdata.tree).clone() else {
            return Ok(VDataPage {
                generation: self.vdata.generation.load(Ordering::SeqCst),
                folder: VDataFolder {
                    path: path.to_string(),
                    name: folder_name(path),
                    children: 0,
                    files: 0,
                    conflicts: 0,
                    bytes: 0,
                },
                total: 0,
                offset: 0,
                entries: Vec::new(),
                building: true,
            });
        };
        let flt = Filter::from(&opts.filters);
        let dir = t
            .find_dir(path)
            .ok_or_else(|| AppError::new(format!("Папки «{path}» нет в виртуальной Data (список мог обновиться).")))?;
        let trimmed = path.trim().trim_matches(['\\', '/']);
        if dir == 0 && !trimmed.is_empty() && trimmed != ROOT_PATH {
            return Err(AppError::new(format!("Папки «{path}» нет в виртуальной Data.")));
        }
        let children = t.list(dir, opts.sort.unwrap_or_default(), opts.desc.unwrap_or(false), &flt);
        let limit = opts.limit.clamp(1, MAX_PAGE) as usize;
        let offset = (opts.offset as usize).min(children.len());
        let entries = children[offset..(offset + limit).min(children.len())]
            .iter()
            .map(|c| self.vdata_entry(&t, *c, flt.mode))
            .collect();
        let tot = t.totals(dir).m[flt.mode];
        Ok(VDataPage {
            generation: t.generation,
            folder: VDataFolder {
                path: if dir == 0 { String::new() } else { t.dir_external(dir) },
                name: if dir == 0 {
                    "Data".into()
                } else if Some(dir) == t.root_dir {
                    "Корень игры (Root)".into()
                } else {
                    t.dir_name(dir).to_string()
                },
                children: t.child_count(dir),
                files: tot.files,
                conflicts: tot.conflicts,
                bytes: tot.bytes,
            },
            total: children.len() as u32,
            offset: offset as u32,
            entries,
            building: !t.archives_ready,
        })
    }

    /// `searchVData`.
    pub fn search_vdata(&self, query: &str, opts: &VDataSearchOptions) -> AppResult<VDataSearchResult> {
        let t = self.vtree()?;
        let flt = Filter::from(&opts.filters);
        // No `under`: everything (Root included); `""`: the Data folder without the pseudo-root.
        let under = match opts.under.as_deref().map(str::trim) {
            Some(u) => Some(t.find_dir(u).ok_or_else(|| AppError::new(format!("Папки «{u}» нет в виртуальной Data.")))?),
            None => None,
        };
        let limit = opts.limit.clamp(1, MAX_SEARCH) as usize;
        if tree::Query::new(query).is_empty() {
            return Ok(VDataSearchResult {
                generation: t.generation,
                total: 0,
                capped: false,
                entries: Vec::new(),
            });
        }
        let (dirs, files) = t.search(query, under, &flt);
        let total = dirs.len() + files.len();
        // The first `limit` hits in tree order (folders first, by name, as the lists show them),
        // so a capped result is a stable prefix, not an arbitrary sample.
        let kept = t.in_tree_order(under, &dirs, &files, limit);
        let entries = kept.into_iter().map(|c| self.vdata_entry(&t, c, flt.mode)).collect();
        Ok(VDataSearchResult {
            generation: t.generation,
            total: total as u32,
            capped: total > limit,
            entries,
        })
    }

    fn vdata_entry(&self, t: &VTree, c: Child, mode: usize) -> VDataEntry {
        match c {
            Child::Dir(d) => {
                let tot = t.totals(d).m[mode];
                VDataEntry {
                    name: if Some(d) == t.root_dir { "Корень игры (Root)".into() } else { t.dir_name(d).to_string() },
                    path: t.dir_external(d),
                    is_folder: true,
                    files: tot.files,
                    conflicts: tot.conflicts,
                    kind: None,
                    size_bytes: None,
                    winner: None,
                    providers: 0,
                    conflict: VDataConflict::None,
                    identical: None,
                }
            }
            Child::File(f) => {
                let (l, a) = t.counts(f, mode);
                VDataEntry {
                    name: t.file_name(f).to_string(),
                    path: t.file_external(f),
                    is_folder: false,
                    files: 1,
                    conflicts: u32::from(t.counted_conflict(f, mode)),
                    kind: Some(t.kind(f)),
                    size_bytes: t.winner_size(f, mode),
                    winner: t.winner(f, mode),
                    providers: (l + a) as u32,
                    conflict: t.conflict(f, mode),
                    identical: self.identical(t, f),
                }
            }
        }
    }

    /// Every overridden loose copy equals the winner (from earlier compares only).
    fn identical(&self, t: &VTree, f: u32) -> Option<bool> {
        let copies = copies_of(t, f);
        let (winner, rest) = copies.split_first()?;
        let losers: Vec<&Held> = rest.iter().filter(|c| matches!(c, Held::Loose { .. })).collect();
        if losers.is_empty() || !matches!(winner, Held::Loose { .. }) {
            return None;
        }
        let w = source_of(t, f, *winner)?;
        let cache = lock(&self.vdata.compare);
        let mut all = true;
        for c in losers {
            let s = source_of(t, f, *c)?;
            match cache.get(&compare_key(&w, &s)) {
                Some(false) => return Some(false),
                Some(true) => {}
                None => all = false,
            }
        }
        all.then_some(true)
    }

    fn origins_of(&self, t: &VTree, f: u32) -> Vec<VDataOrigin> {
        let copies = copies_of(t, f);
        let winner_src = copies.first().and_then(|c| source_of(t, f, *c));
        let cache = lock(&self.vdata.compare);
        copies
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let same = if i == 0 {
                    None
                } else {
                    winner_src
                        .as_ref()
                        .zip(source_of(t, f, *c))
                        .and_then(|(w, s)| cache.get(&compare_key(w, &s)).copied())
                };
                origin_view(t, f, *c, i == 0, same)
            })
            .collect()
    }

    /// `getFileOrigins`.
    pub fn get_file_origins(&self, path: &str) -> AppResult<FileOrigins> {
        let t = self.vtree()?;
        let f = find_file(&t, path)?;
        Ok(self.file_origins(&t, f))
    }

    fn file_origins(&self, t: &VTree, f: u32) -> FileOrigins {
        let origins = self.origins_of(t, f);
        let kind = t.kind(f);
        let lower = t.file_name(f).to_ascii_lowercase();
        let preview = if lower.ends_with(".dds") {
            Some(PreviewKind::Texture)
        } else if lower.ends_with(".nif") {
            Some(PreviewKind::Mesh)
        } else {
            None
        };
        // «Склад без дублей»: the winning copy is one file on disk with copies of other mods.
        let mut note = origins_note(t, f, &origins);
        if let Some(w) = origins.first().filter(|o| o.kind == VDataOriginKind::Mod) {
            let rel = t.file_external(f);
            let others = self.dedup_shared_with(&w.name, &rel);
            if !others.is_empty() {
                let list = others.iter().map(|m| format!("«{m}»")).collect::<Vec<_>>().join(", ");
                let text = format!("Это один и тот же файл на диске, что и в {list} (склад без дублей).");
                note = Some(match note {
                    Some(n) => format!("{n} {text}"),
                    None => text,
                });
            }
        }
        FileOrigins {
            generation: t.generation,
            path: t.file_external(f),
            kind,
            note,
            origins,
            preview,
        }
    }

    /// `compareOrigins`: byte-compares every overridden copy with the winner (a new call
    /// cancels the previous one).
    pub fn compare_origins(&self, path: &str) -> AppResult<FileOrigins> {
        let epoch = self.vdata.compare_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        let t = self.vtree()?;
        let f = find_file(&t, path)?;
        let copies = copies_of(&t, f);
        let Some((winner, rest)) = copies.split_first() else {
            return Ok(self.file_origins(&t, f));
        };
        let w = source_of(&t, f, *winner).ok_or_else(stale_ref)?;
        for c in rest {
            let Some(s) = source_of(&t, f, *c) else { continue };
            let key = compare_key(&w, &s);
            if lock(&self.vdata.compare).contains_key(&key) {
                continue;
            }
            match compare_sources(&w, &s, || self.vdata.compare_epoch.load(Ordering::SeqCst) != epoch) {
                Ok(same) => {
                    let mut cache = lock(&self.vdata.compare);
                    if cache.len() > 200_000 {
                        cache.clear();
                    }
                    cache.insert(key, same);
                }
                Err(CompareError::Cancelled) => {
                    return Err(AppError::new("Сравнение отменено: начато новое."));
                }
                Err(CompareError::Source(SourceError::Changed)) => {
                    self.vdata_changed_on_disk();
                    return Err(AppError::new(SourceError::Changed.text()));
                }
                Err(CompareError::Source(e)) => return Err(AppError::new(e.text())),
            }
        }
        Ok(self.file_origins(&t, f))
    }

    /// A file differs from the index: rebuild the index (and so the tree).
    fn vdata_changed_on_disk(&self) {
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

    pub(crate) fn cache_dir(&self) -> PathBuf {
        let dir = self.paths.data_dir.join("cache").join("previews");
        self.vdata.cache_measured.get_or_init(|| {
            // Previews of older renderer / reader versions are never served: remove them first.
            let removed = preview::drop_old_versions(&dir, preview::TEXTURE_PREVIEW_VERSION, preview::MESH_PREVIEW_VERSION);
            if removed > 0 {
                self.log(&format!("vdata: removed {removed} preview cache entries of older versions"));
            }
            let kept = preview::prune_cache(&dir, preview::CACHE_CAP);
            self.vdata.cache_bytes.store(kept, Ordering::SeqCst);
        });
        dir
    }

    /// Counts bytes written to the preview cache and prunes it once it is over the cap.
    pub(crate) fn cache_written(&self, dir: &Path, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let total = self.vdata.cache_bytes.fetch_add(bytes, Ordering::SeqCst) + bytes;
        if total > preview::CACHE_CAP {
            let kept = preview::prune_cache(dir, preview::CACHE_CAP);
            self.vdata.cache_bytes.store(kept, Ordering::SeqCst);
        }
    }

    fn resolve_ref(&self, t: &VTree, f: u32, r: &str) -> AppResult<Held> {
        let c = parse_ref(r, t.generation).ok_or_else(stale_ref)?;
        if copies_of(t, f).contains(&c) { Ok(c) } else { Err(stale_ref()) }
    }

    fn map_source_err(&self, e: SourceError) -> AppError {
        if e == SourceError::Changed {
            self.vdata_changed_on_disk();
        }
        AppError::new(e.text())
    }

    /// One texture preview (`exact`: scaled to exactly `size` on the longest side).
    #[allow(clippy::too_many_arguments)]
    fn texture_preview(
        &self,
        t: &VTree,
        f: u32,
        c: Held,
        size: u32,
        view: View,
        face: Option<u32>,
        exact: bool,
    ) -> Result<TexturePreview, SourceError> {
        let src = source_of(t, f, c).ok_or(SourceError::Changed)?;
        self.texture_preview_src(t.generation, src, t.file_name(f), size, view, face, exact)
    }

    /// A texture preview of any copy (`file_name` gives the role); the token belongs to
    /// `generation` (the tree's: the «BSA/BA2» list shares it).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn texture_preview_src(
        &self,
        generation: u64,
        src: Source,
        file_name: &str,
        size: u32,
        view: View,
        face: Option<u32>,
        exact: bool,
    ) -> Result<TexturePreview, SourceError> {
        if matches!(src, Source::Loose { size: 0, .. }) {
            return Err(SourceError::Other("Пустой файл (0 байт) — показывать нечего.".into()));
        }
        let (h, len) = preview::texture_header(&src)?;
        let role = doryx_insight::dds::role_by_name(file_name).to_string();
        let info = TextureInfo {
            width: h.width,
            height: h.height,
            format: h.format_name.clone(),
            format_label: if h.supported() { h.format.label().to_string() } else { "формат не поддерживается".into() },
            srgb: h.srgb,
            mips: h.mips,
            cubemap: h.cubemap,
            layers: h.layers,
            size_bytes: len,
            role: role.clone(),
            supported: h.supported(),
        };
        if !h.supported() {
            let note = if h.depth > 1 {
                "Объёмная (3D) текстура — DXMod её пока не показывает. Сведения о файле — ниже.".to_string()
            } else {
                format!("Формат {} DXMod пока не показывает. Сведения о файле — ниже.", h.format_name)
            };
            return Ok(TexturePreview {
                info,
                url: None,
                width: 0,
                height: 0,
                mip_shown: 0,
                view: view.name().into(),
                note: Some(note),
            });
        }
        let mut notes: Vec<String> = Vec::new();
        let view = if view == View::Relief && h.cubemap {
            notes.push("«Рельеф» для кубической карты не показывается — показан цвет.".into());
            View::Rgb
        } else {
            view
        };
        let size = size.clamp(64, doryx_insight::dds::MAX_SIZE);
        let job = TextureJob { source: src, size, view, face, exact };
        let dir = self.cache_dir();
        let (png, r, written) = preview::render_texture(&dir, &job)?;
        self.cache_written(&dir, written);
        let token = lock(&self.vdata.tokens).issue(
            generation,
            TokenKind::File {
                path: png,
                mime: "image/png",
            },
        );
        if r.mip > 0 {
            let (mw, mh) = h.mip_dims(r.mip);
            notes.push(format!(
                "Текстура {}×{} ({}). Для просмотра взят уровень {mw}×{mh} — так быстрее; для сравнения этого достаточно.",
                h.width,
                h.height,
                preview::size_text(len)
            ));
        }
        if r.coarse {
            notes.push("У текстуры нет уменьшенных копий, поэтому превью грубее обычного.".into());
        }
        if r.cross {
            notes.push("Кубическая карта: 6 граней развёрнуты крестом.".into());
        }
        if role.starts_with("normal") {
            if view == View::Alpha {
                notes.push("В карте нормалей альфа-канал задаёт силу блеска.".into());
            } else if view != View::Relief {
                notes.push("Карта нормалей: цвета здесь — направления рельефа, а не краска. «Рельеф» покажет её под светом.".into());
            }
        }
        Ok(TexturePreview {
            info,
            url: Some(preview::url('t', &token, "png")),
            width: r.width,
            height: r.height,
            mip_shown: r.mip,
            view: view.name().into(),
            note: (!notes.is_empty()).then(|| notes.join(" ")),
        })
    }

    /// `getTexturePreview`.
    pub fn get_texture_preview(
        &self,
        path: &str,
        origin: &str,
        size: u32,
        opts: &TexturePreviewOptions,
    ) -> AppResult<TexturePreview> {
        let t = self.vtree()?;
        let f = find_file(&t, path)?;
        let c = self.resolve_ref(&t, f, origin)?;
        let view = match opts.view.as_deref() {
            None => View::Rgb,
            Some(v) => View::parse(v).ok_or_else(|| AppError::new(format!("Неизвестный вид «{v}»")))?,
        };
        self.texture_preview(&t, f, c, size, view, opts.face, false)
            .map_err(|e| self.map_source_err(e))
    }

    /// `getConflictPreview`: two copies side by side (`None` = the winner / the copy below it).
    pub fn get_conflict_preview(&self, path: &str, a: Option<&str>, b: Option<&str>, size: u32) -> AppResult<ConflictPreview> {
        let t = self.vtree()?;
        let f = find_file(&t, path)?;
        let copies = copies_of(&t, f);
        if copies.len() < 2 {
            return Err(AppError::new("У файла одна копия — сравнивать не с чем."));
        }
        let ca = match a {
            Some(r) => self.resolve_ref(&t, f, r)?,
            None => copies[0],
        };
        let cb = match b {
            Some(r) => self.resolve_ref(&t, f, r)?,
            None => copies[1],
        };
        let origins = self.origins_of(&t, f);
        let view_of = |c: Held| {
            let i = copies.iter().position(|x| *x == c).unwrap_or(0);
            origins[i].clone()
        };
        let (oa, ob) = (view_of(ca), view_of(cb));
        let identical = match (source_of(&t, f, ca), source_of(&t, f, cb)) {
            (Some(x), Some(y)) => lock(&self.vdata.compare).get(&compare_key(&x, &y)).copied(),
            _ => None,
        };
        let lower = t.file_name(f).to_ascii_lowercase();
        let kind = if lower.ends_with(".dds") {
            "texture"
        } else if lower.ends_with(".nif") {
            "mesh"
        } else {
            "other"
        };
        let mut out = ConflictPreview {
            path: t.file_external(f),
            kind: kind.into(),
            identical,
            textures: None,
            sizes_differ: oa.size_bytes != ob.size_bytes,
            aspect_differs: false,
            formats_differ: false,
            summary: format!("{} против {}", preview::size_text(oa.size_bytes), preview::size_text(ob.size_bytes)),
            a: oa,
            b: ob,
        };
        if kind == "texture" {
            let size = size.clamp(64, doryx_insight::dds::MAX_SIZE);
            let one = |c: Held| -> TexturePreview {
                match self.texture_preview(&t, f, c, size, View::Rgb, None, true) {
                    Ok(p) => p,
                    Err(e) => {
                        if e == SourceError::Changed {
                            self.vdata_changed_on_disk();
                        }
                        broken_preview(e.text())
                    }
                }
            };
            let (pa, pb) = (one(ca), one(cb));
            let (ia, ib) = (&pa.info, &pb.info);
            if ia.cubemap != ib.cubemap && ia.width > 0 && ib.width > 0 {
                out.summary = "Кубическую карту нельзя сравнить с обычной текстурой шторкой: показаны обе по отдельности.".into();
            } else if ia.width > 0 && ib.width > 0 {
                out.summary = format!(
                    "{}×{} {} против {}×{} {}",
                    ia.width, ia.height, ia.format, ib.width, ib.height, ib.format
                );
            }
            out.sizes_differ = (ia.width, ia.height) != (ib.width, ib.height);
            out.aspect_differs = ia.width > 0
                && ib.width > 0
                && (ia.width as u64 * ib.height as u64) != (ib.width as u64 * ia.height as u64);
            out.formats_differ = ia.format != ib.format;
            out.textures = Some((pa, pb));
        }
        Ok(out)
    }

    /// `getMeshPreview`.
    pub fn get_mesh_preview(&self, path: &str, origin: &str) -> AppResult<MeshPreview> {
        let t = self.vtree()?;
        let f = find_file(&t, path)?;
        let c = self.resolve_ref(&t, f, origin)?;
        let src = source_of(&t, f, c).ok_or_else(stale_ref)?;
        self.mesh_preview_src(&t, &src)
    }

    /// A mesh preview of any copy; its textures resolve through the tree `t` (whose generation
    /// the tokens belong to).
    pub(crate) fn mesh_preview_src(&self, t: &VTree, src: &Source) -> AppResult<MeshPreview> {
        let cache_dir = self.cache_dir();
        let bytes = src.read_all(preview::MAX_NIF_BYTES).map_err(|e| self.map_source_err(e))?;
        if bytes.is_empty() {
            return Err(AppError::new("Пустой файл (0 байт) — показывать нечего."));
        }
        let mesh = nif::parse(&bytes).map_err(|e| AppError::new(format!("Файл повреждён или это не NIF: {e}.")))?;
        drop(bytes);
        let (buf, ranges) = nif::geometry_buffer(&mesh);
        let geometry_url = if mesh.parts.is_empty() {
            None
        } else {
            let bin = preview::mesh_cache_path(&cache_dir, src, preview::MESH_PREVIEW_VERSION);
            // The buffer was just built from the file: an entry that is missing or does not match
            // it in size (a cut write, another layout) is replaced.
            if std::fs::metadata(&bin).map(|m| m.len()).ok() != Some(buf.len() as u64) {
                preview::write_atomic(&bin, &buf).map_err(|e| AppError::new(format!("Не удалось записать кэш превью: {e}")))?;
                self.cache_written(&cache_dir, buf.len() as u64);
            }
            let token = lock(&self.vdata.tokens).issue(
                t.generation,
                TokenKind::File {
                    path: bin,
                    mime: "application/octet-stream",
                },
            );
            Some(preview::url('m', &token, "bin"))
        };
        let mut parts = Vec::with_capacity(mesh.parts.len());
        for (p, r) in mesh.parts.iter().zip(&ranges) {
            let tex = |slot: u32| -> Option<MeshTexture> {
                let ts = p.textures.iter().find(|x| x.slot == slot)?;
                Some(self.mesh_texture(t, slot, &ts.path))
            };
            parts.push(MeshPart {
                name: p.name.clone(),
                block: p.block.clone(),
                vertices: p.positions.len() as u32,
                triangles: (p.indices.len() / 3) as u32,
                skinned: p.skinned,
                positions: (r.positions.0 as u64, r.positions.1 as u64),
                normals: r.normals.map(|(a, b)| (a as u64, b as u64)),
                uvs: r.uvs.map(|(a, b)| (a as u64, b as u64)),
                indices: (r.indices.0 as u64, r.indices.1 as u64),
                diffuse: tex(0),
                normal_map: if p.effect_shader { None } else { tex(1) },
                alpha: match p.alpha {
                    nif::Alpha::Opaque => "opaque",
                    nif::Alpha::Test => "test",
                    nif::Alpha::Blend => "blend",
                }
                .into(),
                alpha_threshold: p.alpha_threshold.map(u32::from),
                double_sided: p.double_sided,
                effect_shader: p.effect_shader,
            });
        }
        let mut notes: Vec<String> = Vec::new();
        match mesh.format {
            nif::MeshFormat::Sse => {}
            nif::MeshFormat::Le => notes.push(
                "Меш сохранён в формате Skyrim LE. Просмотр работает; про совместимость с SE подробнее — в предполётной проверке.".into(),
            ),
            nif::MeshFormat::Other => notes.push(format!(
                "Это не меш Skyrim SE (версия формата {}) — игра его, скорее всего, не покажет.",
                mesh.bs_version
            )),
        }
        // The contract's note: LE format, other game, particles only, truncated. Skipped blocks,
        // the bind pose, missing textures and «no geometry» are structured data the UI words.
        if mesh.particles_only {
            notes.push("В этом меше только частицы (эффекты) — их DXMod не рисует.".into());
        }
        if mesh.truncated {
            notes.push(format!(
                "В меше больше {} треугольников — показаны только первые.",
                nif::MAX_TRIANGLES
            ));
        }
        let bounds = mesh.bounds().map(|(min, max)| MeshBounds { min, max });
        Ok(MeshPreview {
            info: MeshInfo {
                format: match mesh.format {
                    nif::MeshFormat::Sse => "sse",
                    nif::MeshFormat::Le => "le",
                    nif::MeshFormat::Other => "other",
                }
                .into(),
                bs_version: mesh.bs_version,
                blocks: mesh.blocks,
                parts: mesh.parts.len() as u32,
                vertices: mesh.vertices() as u32,
                triangles: mesh.triangles() as u32,
                bounds,
                skipped: mesh
                    .skipped
                    .iter()
                    .map(|s| MeshSkipped {
                        type_name: s.type_name.clone(),
                        count: s.count,
                        reason: s.reason.clone(),
                    })
                    .collect(),
                particles_only: mesh.particles_only,
                has_collision: mesh.has_collision,
            },
            geometry_url,
            parts,
            note: (!notes.is_empty()).then(|| notes.join(" ")),
        })
    }

    /// A texture of a mesh, resolved through the virtual Data; its preview is rendered when the
    /// 3D view asks for it.
    fn mesh_texture(&self, t: &VTree, slot: u32, raw: &str) -> MeshTexture {
        let norm = nif::normalize_texture_path(raw);
        let found = norm.as_deref().and_then(|p| t.find_file(p));
        let Some(tf) = found else {
            return MeshTexture {
                slot,
                path: raw.to_string(),
                resolved_path: None,
                origin: None,
                url: None,
            };
        };
        let copies = copies_of(t, tf);
        let url = copies.first().and_then(|c| source_of(t, tf, *c)).map(|src| {
            let token = lock(&self.vdata.tokens).issue(
                t.generation,
                TokenKind::Texture(Box::new(TextureJob {
                    source: src,
                    size: 1024,
                    view: View::Rgba,
                    face: None,
                    exact: false,
                })),
            );
            preview::url('t', &token, "png")
        });
        MeshTexture {
            slot,
            path: raw.to_string(),
            resolved_path: Some(t.file_external(tf)),
            origin: t.winner(tf, 0),
            url,
        }
    }

    /// `revealVDataFile`: Explorer with the copy selected (the `.bsa` for an archive copy).
    pub fn reveal_vdata_file(&self, path: &str, origin: &str) -> AppResult<()> {
        let t = self.vtree()?;
        let f = find_file(&t, path)?;
        let c = self.resolve_ref(&t, f, origin)?;
        let src = source_of(&t, f, c).ok_or_else(stale_ref)?;
        let target = src.disk_path().to_path_buf();
        if !target.exists() {
            self.vdata_changed_on_disk();
            return Err(AppError::new(SourceError::Changed.text()));
        }
        let custom = lock(&self.vdata.revealer).clone();
        let res = match custom {
            Some(r) => r(&target),
            None => tauri_plugin_opener::reveal_item_in_dir(&target).map_err(|e| e.to_string()),
        };
        res.map_err(|e| AppError::new(format!("Не удалось открыть Проводник: {e}")))
    }

    // ---------------------------------------------------------------- protocol

    /// Answers a `dxpreview` request: `GET /t/<token>.png` or `/m/<token>.bin`.
    pub fn vdata_serve(&self, method: &str, path: &str) -> ProtoResponse {
        if method.eq_ignore_ascii_case("OPTIONS") {
            return ProtoResponse::text(204, "");
        }
        if !method.eq_ignore_ascii_case("GET") && !method.eq_ignore_ascii_case("HEAD") {
            return ProtoResponse::text(405, "method not allowed");
        }
        let Some((kind, token)) = preview::parse_path(path) else {
            return ProtoResponse::text(404, "not found");
        };
        // «Карта мира»: its own tokens and generations.
        if kind == 'w' {
            return self.world_map_serve(method, token);
        }
        let current = lock(&self.vdata.tree).as_ref().map(|t| t.generation);
        let entry = lock(&self.vdata.tokens).get(token).cloned();
        let Some((generation, kind)) = entry else {
            return ProtoResponse::text(410, "gone: ask again");
        };
        if Some(generation) != current {
            return ProtoResponse::text(410, "gone: the file list changed");
        }
        let (file, mime) = match kind {
            TokenKind::File { path, mime } => (path, mime),
            TokenKind::Texture(job) => match preview::render_texture(&self.cache_dir(), &job) {
                Ok((png, _, written)) => {
                    self.cache_written(&self.cache_dir(), written);
                    lock(&self.vdata.tokens).resolve(
                        token,
                        TokenKind::File {
                            path: png.clone(),
                            mime: "image/png",
                        },
                    );
                    (png, "image/png")
                }
                Err(SourceError::Changed) => {
                    self.vdata_changed_on_disk();
                    return ProtoResponse::text(410, "gone: the file changed");
                }
                Err(SourceError::Other(m)) => return ProtoResponse::text(500, &m),
            },
        };
        match std::fs::read(&file) {
            // HEAD: the headers only.
            Ok(_) if method.eq_ignore_ascii_case("HEAD") => ProtoResponse { status: 200, mime, body: Vec::new() },
            Ok(body) => ProtoResponse { status: 200, mime, body },
            // The cache was pruned under the token: ask again.
            Err(_) => ProtoResponse::text(410, "gone: cache entry removed"),
        }
    }
}

fn folder_name(path: &str) -> String {
    let p = path.trim().trim_matches(['\\', '/']);
    if p.is_empty() {
        "Data".into()
    } else if p == ROOT_PATH {
        "Корень игры (Root)".into()
    } else {
        p.rsplit(['\\', '/']).next().unwrap_or(p).to_string()
    }
}

fn find_file(t: &VTree, path: &str) -> AppResult<u32> {
    t.find_file(path)
        .ok_or_else(|| AppError::new(format!("Файла «{path}» нет в виртуальной Data (список мог обновиться).")))
}

fn status_of(t: &VTree, archive_layer: BuildState, built_ms: f64) -> VDataStatus {
    let g = t.grand_totals();
    VDataStatus {
        generation: t.generation,
        profile: t.profile.clone(),
        state: BuildState::Ready,
        archive_layer,
        files: t.files() as u32,
        loose_files: t.loose_files() as u32,
        archive_files: (t.files() - t.loose_files()) as u32,
        folders: t.dirs() as u32,
        conflicts: g.m[0].conflicts,
        archives: VDataArchives {
            loaded: t.archives.iter().filter(|a| a.dir.is_some()).count() as u32,
            not_loaded: t.not_loaded.clone(),
            missing_in_ini: t.missing_in_ini.clone(),
        },
        built_ms: built_ms.round() as u64,
        message: None,
    }
}

/// Copies of a file: the winner first, then the other loose copies (highest priority first),
/// then archive copies (latest loaded first).
pub(crate) fn copies_of(t: &VTree, f: u32) -> Vec<Held> {
    let (l, _) = t.loose(f);
    let a = t.arch(f);
    let mut out: Vec<Held> = Vec::with_capacity(l.len() + a.len());
    for (pos, &o) in l.iter().enumerate().rev() {
        out.push(Held::Loose { origin: o, pos });
    }
    for r in a.iter().rev() {
        out.push(Held::Arch(*r));
    }
    out
}

pub(crate) fn source_of(t: &VTree, f: u32, c: Held) -> Option<Source> {
    match c {
        Held::Loose { origin, pos } => {
            let (_, metas) = t.loose(f);
            let m = metas.get(pos)?;
            let o = t.index.origins().get(origin as usize)?;
            Some(Source::Loose {
                path: o.path.join(t.file_path(f)),
                size: m.size,
                mtime_ms: m.mtime_ms,
            })
        }
        Held::Arch(r) => {
            let a = t.archives.get(r.archive as usize)?;
            Some(Source::Archive {
                archive: a.path.clone(),
                archive_len: a.len,
                archive_mtime: a.mtime_ms,
                dir: a.dir.clone()?,
                entry: r.entry,
            })
        }
    }
}

fn ref_of(t: &VTree, c: Held) -> String {
    match c {
        Held::Loose { origin, pos } => format!("{}.l{origin}.{pos}", t.generation),
        Held::Arch(r) => format!("{}.a{}.{}", t.generation, r.archive, r.entry),
    }
}

fn parse_ref(r: &str, generation: u64) -> Option<Held> {
    let mut it = r.split('.');
    let g: u64 = it.next()?.parse().ok()?;
    if g != generation {
        return None;
    }
    let head = it.next()?;
    let second: u32 = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    if let Some(o) = head.strip_prefix('l') {
        Some(Held::Loose {
            origin: o.parse().ok()?,
            pos: second as usize,
        })
    } else if let Some(a) = head.strip_prefix('a') {
        Some(Held::Arch(ArchRef {
            archive: a.parse().ok()?,
            entry: second,
        }))
    } else {
        None
    }
}

fn origin_view(t: &VTree, f: u32, c: Held, wins: bool, same: Option<bool>) -> VDataOrigin {
    match c {
        Held::Loose { origin, pos } => {
            let (kind, mod_id, name) = t.origin_label(origin);
            let m = t.loose(f).1.get(pos).copied().unwrap_or_default();
            VDataOrigin {
                kind,
                mod_id,
                name,
                archive: None,
                r#ref: ref_of(t, c),
                loaded_by: None,
                size_bytes: m.size,
                packed: false,
                modified: iso(m.mtime_ms),
                wins,
                same_as_winner: same,
            }
        }
        Held::Arch(r) => {
            let (mod_id, name) = t.archive_owner(r.archive);
            let a = &t.archives[r.archive as usize];
            let packed = a
                .dir
                .as_ref()
                .and_then(|d| d.entries.get(r.entry as usize))
                .is_some_and(|e| e.compressed);
            VDataOrigin {
                kind: VDataOriginKind::Archive,
                mod_id,
                name,
                archive: Some(a.name.clone()),
                r#ref: ref_of(t, c),
                loaded_by: a.loaded_by.clone(),
                size_bytes: t.arch_size(r),
                packed,
                modified: None,
                wins,
                same_as_winner: same,
            }
        }
    }
}

fn origins_note(t: &VTree, f: u32, origins: &[VDataOrigin]) -> Option<String> {
    let mut notes: Vec<String> = Vec::new();
    if t.under_root(t.file_parent(f)) {
        notes.push(
            "Файлы из папок Root модов. На время игры DXMod кладёт их рядом с SkyrimSE.exe — оттуда их и берёт игра."
                .into(),
        );
    }
    let w = origins.first()?;
    if w.kind == VDataOriginKind::Overwrite {
        notes.push("Overwrite — файлы, созданные игрой и программами. Он важнее всех модов.".into());
    }
    let archives: Vec<&VDataOrigin> = origins.iter().filter(|o| o.kind == VDataOriginKind::Archive).collect();
    match t.conflict(f, 0) {
        VDataConflict::OverArchive => {
            if let Some(a) = archives.first() {
                notes.push(format!(
                    "Перекрывает файл из архива «{}». Отдельные файлы всегда важнее архивов — так задумано игрой.",
                    a.archive.as_deref().unwrap_or("")
                ));
            }
        }
        VDataConflict::Archives => {
            let why = match &w.loaded_by {
                Some(_) => "его плагин загружается позже",
                None => "он загружается позже (список архивов в INI)",
            };
            notes.push(format!(
                "Есть в {} архивах — игра берёт из «{}»: {why}.",
                archives.len(),
                w.archive.as_deref().unwrap_or("")
            ));
        }
        VDataConflict::Loose => {
            if !archives.is_empty() {
                notes.push(format!(
                    "Ещё {} копий в архивах — отдельные файлы всегда важнее архивов.",
                    archives.len()
                ));
            }
        }
        VDataConflict::None => {
            if w.kind == VDataOriginKind::Archive {
                let owner = if w.mod_id.is_some() { format!("мод «{}»", w.name) } else { w.name.to_lowercase() };
                notes.push(format!("Из архива «{}» ({owner}).", w.archive.as_deref().unwrap_or("")));
            }
        }
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}

fn compare_key(a: &Source, b: &Source) -> String {
    format!("{}\n{}", a.key(), b.key())
}

enum CompareError {
    Cancelled,
    Source(SourceError),
}

/// Byte compare of two copies: a size difference answers at once; otherwise streamed in
/// 256 KiB chunks, checking `cancelled` between them.
fn compare_sources(a: &Source, b: &Source, cancelled: impl Fn() -> bool) -> Result<bool, CompareError> {
    use std::io::Read;
    // «Склад без дублей»: two names of one file on disk are the same bytes.
    if let (Source::Loose { path: pa, .. }, Source::Loose { path: pb, .. }) = (a, b)
        && let (Ok(x), Ok(y)) = (doryx_dedup::fsops::stat(pa), doryx_dedup::fsops::stat(pb))
        && x.id == y.id
    {
        return Ok(true);
    }
    let (mut ra, na) = a.reader().map_err(CompareError::Source)?;
    let (mut rb, nb) = b.reader().map_err(CompareError::Source)?;
    if na != nb {
        return Ok(false);
    }
    let mut ba = vec![0u8; 256 << 10];
    let mut bb = vec![0u8; 256 << 10];
    let mut left = na;
    let io = |e: std::io::Error| CompareError::Source(SourceError::Other(format!("Не удалось прочитать файл: {e}")));
    while left > 0 {
        if cancelled() {
            return Err(CompareError::Cancelled);
        }
        let n = left.min(ba.len() as u64) as usize;
        ra.read_exact(&mut ba[..n]).map_err(io)?;
        rb.read_exact(&mut bb[..n]).map_err(io)?;
        if ba[..n] != bb[..n] {
            return Ok(false);
        }
        left -= n as u64;
    }
    Ok(true)
}

fn broken_preview(msg: String) -> TexturePreview {
    TexturePreview {
        info: TextureInfo {
            width: 0,
            height: 0,
            format: "?".into(),
            format_label: "не прочитан".into(),
            srgb: false,
            mips: 0,
            cubemap: false,
            layers: 0,
            size_bytes: 0,
            role: "other".into(),
            supported: false,
        },
        url: None,
        width: 0,
        height: 0,
        mip_shown: 0,
        view: "rgb".into(),
        note: Some(msg),
    }
}

