//! «Карта мира конфликтов» (`docs\notes\conflict-map-design.md` §2.2, §2.5; the owner's decisions
//! §6): `listWorlds`, `getWorldMap`, `getWorldCell`.
//!
//! * The core is [`doryx_insight::worldmap`]: a streaming walk of every active plugin's `WRLD`
//!   groups, cached per plugin file in `<dxmod-data>\cache\worldmap` (path, size, time, format
//!   version), the merge per load order, the subrecord compare, classes, seams and the cell panel.
//! * The first `listWorlds` scans (task «world-map», «Читаю плагины N / M…», ≈ 2.5 s on 3 700
//!   plugins without a cache). Later calls answer from memory while the key is unchanged: the
//!   instance, the profile and every active plugin in load order (name, winning copy, size,
//!   time, base flag). Otherwise only the changed plugins are walked again and everything is
//!   merged anew (≈ 0.6 s). `refresh` walks every plugin again. One scan at a time; a second
//!   caller waits for it.
//! * World names: `FULL`, through the game language's strings table for localized plugins (the
//!   winning loose copy, else the INI's interface / patch archives or the plugin's own `.bsa`);
//!   a mod's plain-text copy of a localized name (an English «Skyrim» over Skyrim.esm's) gives
//!   way to the localized one.
//! * Names and pictures have their own key: the mod list generation, the game language and the
//!   stamps of the files they came from (strings tables / archives, the paper map's `.btr` and
//!   `.dds`). When it changes they are found again from the kept scan, without walking plugins.
//! * Pictures (stage B): the owner's paper map when a flat-map mod is installed (the winning loose
//!   `meshes\terrain\<world>\<world>.32.*.btr`, see [`doryx_insight::worldmap::picture`]),
//!   served as a ≤ 4096 px preview of its DDS through the preview cache; else a relief drawn from
//!   the winning landscape (≤ 4096 px, cached as a PNG in `<dxmod-data>\cache\worldmap\relief`
//!   by its winners); else a grid. Both come through `dxpreview` as `/w/<token>.png`; a token
//!   belongs to one scan.
//! * Stage C: the loss pairs of the map and the panel carry the mods behind both plugins, their
//!   Nexus pages (Skyrim SE, [`crate::nexus::installed_page_id`]; a pair names the original's page:
//!   the lowest-priority mod with an id that provides the plugin file) and, for a generator winner,
//!   the «Автоперегенерация» tool whose output provides it ([`Core::regen_output_tools`]); the
//!   preflight's Info issue `world-map` shows the last scan of this session while it matches the
//!   current lists (it never starts a scan) and is sent again when a scan finishes.
//! * Read-only: plugins, meshes, textures and archives are only read, MO2 may run, no «Машина
//!   времени» event. One log line per scan.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Instant;

use doryx_core::text::fold_case;
use doryx_core::{ConflictIndex, Instance, PluginList};
use doryx_insight::worldmap::model::{Picture, WorldCellDetail, WorldImage, WorldList, WorldMap};
use doryx_insight::worldmap::picture::{self, FitCache, LooseFiles, PaperMap};
use doryx_insight::worldmap::{Links, PluginInput, Scan, WalkStore};

use crate::api::TaskOutcome;
use crate::error::{AppError, AppResult};
use crate::preflight::{Check, Fnv, category, ids, item};
use crate::regen::model::RegenTool;
use crate::state::{Core, lock};
use crate::vdata::preview::{self, ProtoResponse, Source, TextureJob, TokenKind, Tokens};

/// Task id of a scan (shown in `tasks`).
pub const TASK_WORLD_MAP: &str = "world-map";
/// Without an open build.
pub const NOTE_NO_INSTANCE: &str = "Сборка не открыта — откройте её, и карта построится.";
/// An unknown world key.
pub const NO_WORLD: &str = "Такого мира в сборке нет — обновите карту.";
/// Relief PNGs kept (bytes, oldest removed).
pub const RELIEF_CACHE_CAP: u64 = 256 << 20;
/// `image.source` of a relief.
pub const RELIEF_SOURCE: &str = "Рельеф по ландшафту сборки";

/// The last scan and the one running.
#[derive(Default)]
pub(crate) struct WorldMapRuntime {
    st: Mutex<St>,
    done: Condvar,
    /// Per-plugin walks of the last scan (memory) over the disk cache.
    store: Mutex<Option<WalkStore>>,
    /// Picture tokens of `dxpreview` (`/w/<token>.png`), per scan generation.
    tokens: Mutex<Tokens>,
    /// Flat-map fits of the `.btr` files read (a mesh is parsed once per change).
    fits: FitCache,
}

#[derive(Default)]
struct St {
    running: bool,
    last: Option<Arc<Built>>,
    /// Scans made by this core (tests: the memory answer is reused).
    scans: u64,
}

/// One finished scan.
pub(crate) struct Built {
    key: u64,
    /// The session and the lists (without file stamps) it was made for: the preflight line.
    session: u64,
    list_key: u64,
    pub(crate) scan: Arc<Scan>,
    /// The list without its worlds (made per call with the current names and pictures).
    meta: WorldList,
    /// Names and pictures, with their own key.
    extras: Mutex<Arc<Extras>>,
}

/// What the names and pictures of a scan are, and what they came from.
#[derive(Default)]
pub(crate) struct Extras {
    key: u64,
    /// What each world's map draws under the cells.
    pub(crate) pictures: HashMap<String, Picture>,
    /// The accepted paper maps.
    papers: HashMap<String, PaperMap>,
    /// The strings tables / archives and paper-map files used.
    sources: Vec<PathBuf>,
}

/// What one scan reads, taken from the session.
struct Job {
    key: u64,
    session: u64,
    list_key: u64,
    instance: Arc<Instance>,
    profile: String,
    plugins: Vec<PluginInput>,
    index: Option<Arc<ConflictIndex>>,
    ini_dir: Option<PathBuf>,
    active: Vec<String>,
    /// Loose file origins (name, folder), lowest priority first.
    origins: Vec<(String, PathBuf)>,
    /// The session's mod list generation and the game language (names and pictures).
    generation: u64,
    language: String,
}

/// Clears `running` and wakes the waiters even when the scan panics.
struct Running<'a>(&'a WorldMapRuntime);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        lock(&self.0.st).running = false;
        self.0.done.notify_all();
    }
}

fn stamp(h: &mut Fnv, p: &std::path::Path) {
    let (len, t) = std::fs::metadata(p)
        .map(|m| {
            let t = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            (m.len(), t)
        })
        .unwrap_or((0, 0));
    h.write(&len.to_le_bytes());
    h.write(&t.to_le_bytes());
}

/// The active plugins of a list in load order.
pub(crate) fn plugin_inputs(list: &PluginList) -> Vec<PluginInput> {
    let mut lo: Vec<_> = list.plugins.iter().filter(|p| p.active).collect();
    lo.sort_by_key(|p| p.load_order.unwrap_or(u32::MAX));
    lo.iter()
        .map(|p| PluginInput {
            name: p.name.clone(),
            path: p.path.clone(),
            is_base: p.primary,
            generator: doryx_sort::generated::is_generator_output(&p.name),
            index: p.index.clone().unwrap_or_default(),
            mod_name: (p.origin_name != "Data").then(|| p.origin_name.clone()),
        })
        .collect()
}

fn empty_list(notes: Vec<String>) -> WorldList {
    WorldList {
        worlds: Vec::new(),
        scanned_at: None,
        ms: 0,
        plugins: 0,
        plugins_with_world: 0,
        unreadable: Vec::new(),
        notes,
    }
}

/// The lists a scan belongs to, without file stamps: the instance, the profile and every
/// active plugin in load order (name, base flag, winning copy, index, mod).
fn world_list_key(s: &crate::state::Session, plugins: &[PluginInput]) -> u64 {
    let mut h = Fnv::new();
    h.write(fold_case(&s.instance.dir.to_string_lossy()).as_bytes());
    h.write(&[0]);
    h.write(fold_case(&s.profile.name).as_bytes());
    for p in plugins {
        h.write(&[0]);
        h.write(fold_case(&p.name).as_bytes());
        h.write(&[0, u8::from(p.is_base)]);
        h.write(fold_case(&p.path.to_string_lossy()).as_bytes());
        h.write(p.index.as_bytes());
        h.write(p.mod_name.as_deref().unwrap_or("").as_bytes());
    }
    h.finish()
}

/// `1 811` (thousands split by a no-break space).
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(c);
    }
    out
}

/// «1 811 ячеек».
fn cells_text(n: usize) -> String {
    format!(
        "{} {}",
        grouped(n),
        crate::ru::plural(n, ["ячейка", "ячейки", "ячеек"])
    )
}

/// The app's knowledge of the mods behind plugins (by folded mod name), for [`Links`].
struct LinkData {
    /// Skyrim SE Nexus pages ([`crate::nexus::installed_page_id`]).
    nexus: HashMap<String, i64>,
    tools: HashMap<String, RegenTool>,
    /// The file index of the session (every mod that provides a plugin file), when built.
    index: Option<Arc<ConflictIndex>>,
}

impl LinkData {
    fn mod_of(p: &PluginInput) -> Option<String> {
        p.mod_name.as_deref().map(|m| fold_case(m).into_owned())
    }

    fn nexus(&self, p: &PluginInput) -> Option<i64> {
        Self::mod_of(p).and_then(|m| self.nexus.get(&m).copied())
    }

    /// The (mod, page) a pair names for plugin `p`: the lowest-priority mod with an id among those
    /// that provide the plugin file (USSEP's own mod and page under a Russian translation that
    /// overrides its plugin), else the winning mod and its page — name and id of one mod.
    fn pair_nexus(&self, p: &PluginInput) -> (Option<String>, Option<i64>) {
        let from_index = self.index.as_ref().and_then(|index| {
            let f = index.find_file(&p.name)?;
            index.file_providers(f).iter().find_map(|o| {
                let origin = index.origins().get(*o as usize)?;
                let id = self.nexus.get(fold_case(&origin.name).as_ref()).copied()?;
                Some((Some(origin.name.clone()), Some(id)))
            })
        });
        from_index.unwrap_or_else(|| (p.mod_name.clone(), self.nexus(p)))
    }

    fn tool(&self, p: &PluginInput) -> Option<String> {
        Self::mod_of(p)
            .and_then(|m| self.tools.get(&m))
            .map(|t| t.id().to_owned())
    }
}

impl Core {
    fn world_cache_dir(&self) -> PathBuf {
        self.paths.data_dir.join("cache").join("worldmap")
    }

    /// A snapshot of the session for a scan (stats every active plugin for the key); `None`
    /// without an open instance.
    fn world_job(&self) -> Option<Job> {
        self.with_session(|s| {
            let plugins = plugin_inputs(&s.plugins);
            let list_key = world_list_key(s, &plugins);
            let mut h = Fnv::new();
            h.write(&list_key.to_le_bytes());
            for p in &plugins {
                stamp(&mut h, &p.path);
            }
            let ini_dir = if s.profile.settings.local_settings == Some(true) {
                Some(s.profile.dir.clone())
            } else {
                s.user_dirs(self.user_dirs.as_ref())
                    .ok()
                    .map(|u| u.my_games)
            };
            Ok(Job {
                key: h.finish(),
                session: s.id,
                list_key,
                instance: s.instance.clone(),
                profile: s.profile.name.clone(),
                active: plugins.iter().map(|p| p.name.clone()).collect(),
                plugins,
                index: s
                    .index
                    .clone()
                    .filter(|_| s.index_generation == s.generation),
                origins: doryx_core::vfs::profile_origins(&s.instance, &s.profile)
                    .into_iter()
                    .map(|o| (o.name, o.path))
                    .collect(),
                generation: s.generation,
                language: crate::ru_radar::collect::read_language(ini_dir.as_deref())
                    .to_lowercase(),
                ini_dir,
            })
        })
        .ok()
    }

    /// The scan of `job`'s list: the kept one when its key matches (unless `refresh`), else a new
    /// one (or the one running).
    fn world_built(&self, job: &Job, refresh: bool) -> Arc<Built> {
        let rt = &self.world_map;
        let mut st = lock(&rt.st);
        let mut waited = false;
        loop {
            if (!refresh || waited)
                && let Some(b) = st.last.as_ref().filter(|b| b.key == job.key)
            {
                return b.clone();
            }
            if !st.running {
                break;
            }
            st = rt.done.wait(st).unwrap_or_else(PoisonError::into_inner);
            waited = true;
        }
        st.running = true;
        let changed = st.last.as_ref().is_some_and(|b| b.key != job.key);
        drop(st);
        let running = Running(rt);
        let built = Arc::new(self.world_scan(job, refresh, changed));
        {
            let mut st = lock(&rt.st);
            st.last = Some(built.clone());
            st.scans += 1;
        }
        drop(running);
        // The preflight's `world-map` line follows the new scan.
        if let Some(core) = self.me.upgrade() {
            core.emit_preflight();
        }
        built
    }

    /// One scan (task «world-map»).
    fn world_scan(&self, job: &Job, refresh: bool, changed: bool) -> Built {
        let task = self
            .events
            .task_with_outcome(TASK_WORLD_MAP, "Карта мира", TaskOutcome::Failed);
        let t = Instant::now();
        let paths: Vec<PathBuf> = job.plugins.iter().map(|p| p.path.clone()).collect();
        let total = paths.len();
        let shown = std::sync::atomic::AtomicUsize::new(0);
        let progress = |done: usize, total: usize| {
            // Every 64 plugins (and the last): the events are throttled anyway.
            if done == total
                || done.saturating_sub(shown.load(std::sync::atomic::Ordering::Relaxed)) >= 64
            {
                shown.store(done, std::sync::atomic::Ordering::Relaxed);
                task.progress(
                    Some(0.85 * done as f64 / total.max(1) as f64),
                    Some(format!("Читаю плагины {done} / {total}…")),
                );
            }
        };
        task.notice(format!("Читаю плагины 0 / {total}…"));
        let generation = {
            let st = lock(&self.world_map.st);
            st.scans + 1
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (walks, stats) = {
                let mut store = lock(&self.world_map.store);
                let store =
                    store.get_or_insert_with(|| WalkStore::new(Some(self.world_cache_dir())));
                store.load(&paths, refresh, &progress)
            };
            let walk_ms = t.elapsed().as_millis();
            task.progress(Some(0.9), Some("Сравниваю правки…".to_owned()));
            let scan = Scan::build(job.plugins.clone(), walks, generation);
            (scan, stats, walk_ms)
        }));
        let (scan, stats, walk_ms) = match result {
            Ok(r) => r,
            Err(_) => {
                self.log("world map: scan panicked");
                let list = empty_list(vec![
                    "Карта мира: внутренняя ошибка DXMod — нажмите «Обновить».".to_owned(),
                ]);
                return Built {
                    key: 0,
                    session: job.session,
                    list_key: 0,
                    scan: Arc::new(Scan::build(Vec::new(), Vec::new(), generation)),
                    meta: list,
                    extras: Mutex::new(Arc::default()),
                };
            }
        };
        task.progress(Some(0.95), Some("Ищу названия и карты миров…".to_owned()));
        let t_pic = Instant::now();
        let extras = self.world_extras_of(&scan, job);
        let pic_ms = t_pic.elapsed().as_millis();
        let ms = t.elapsed().as_millis() as u64;
        let mut notes = Vec::new();
        if changed && !refresh && stats.walked > 0 && stats.memory > 0 {
            notes.push(format!(
                "Плагины изменились — перечитано {}, остальные из кэша",
                crate::ru::count(stats.walked, ["плагин", "плагина", "плагинов"])
            ));
        } else if changed {
            notes.push("Список плагинов изменился — карта пересчитана".to_owned());
        }
        if !scan.unreadable.is_empty() {
            notes.push(format!(
                "Прочитаны не полностью: {} — их правки на карте могут быть неполными",
                crate::ru::count(scan.unreadable.len(), ["плагин", "плагина", "плагинов"])
            ));
        }
        let list = WorldList {
            worlds: Vec::new(),
            scanned_at: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
            ms,
            plugins: job.plugins.len() as u32,
            plugins_with_world: scan.plugins_with_world(),
            unreadable: scan.unreadable.clone(),
            notes,
        };
        task.set_outcome(Some(TaskOutcome::Done));
        task.set_final_detail(Some(format!(
            "{} за {:.1} с",
            crate::ru::count(scan.world_keys().len(), ["мир", "мира", "миров"]),
            ms as f64 / 1000.0
        )));
        let st = &scan.stats;
        self.log(&format!(
            "world map: profile «{}», {} plugins ({} with world data), {} worlds; walked {} ({} MiB), disk {}, memory {}; {ms} ms (walk {walk_ms}, merge {:.0}, compare {:.0} on {} versions, cells {:.0}, pictures {pic_ms}: {} paper, {} relief); unreadable {}",
            job.profile,
            st.plugins,
            st.with_world,
            scan.world_keys().len(),
            stats.walked,
            stats.bytes_walked >> 20,
            stats.disk,
            stats.memory,
            st.merge_ms + st.fates_ms,
            st.compare_ms,
            st.reread,
            st.cells_ms,
            extras.papers.len(),
            extras
                .pictures
                .values()
                .filter(|p| **p == Picture::Relief)
                .count(),
            scan.unreadable.len()
        ));
        Built {
            key: job.key,
            session: job.session,
            list_key: job.list_key,
            scan: Arc::new(scan),
            meta: list,
            extras: Mutex::new(Arc::new(extras)),
        }
    }

    /// The key of names and pictures: the mod list generation, the game language, whether the
    /// VFS index was ready (without it only the game's own `Data` is searched: right after the
    /// start the owner's Russian strings in mods were missed and the names stayed English until
    /// «Обновить», live check 23.11.2026) and the stamps of the files they came from.
    fn world_extras_key(job: &Job, sources: &[PathBuf]) -> u64 {
        let mut h = Fnv::new();
        h.write(&job.generation.to_le_bytes());
        h.write(job.language.as_bytes());
        h.write(&[u8::from(job.index.is_some())]);
        for s in sources {
            h.write(&[0]);
            h.write(fold_case(&s.to_string_lossy()).as_bytes());
            stamp(&mut h, s);
        }
        h.finish().max(1)
    }

    /// Finds the names and pictures of `scan` (the names are set on it).
    fn world_extras_of(&self, scan: &Scan, job: &Job) -> Extras {
        let mut sources = self.world_names(scan, job);
        let (pictures, papers) = self.world_pictures(scan, job);
        for p in papers.values() {
            sources.push(p.btr.clone());
            sources.push(p.texture.clone());
        }
        sources.sort();
        sources.dedup();
        Extras {
            key: Self::world_extras_key(job, &sources),
            pictures,
            papers,
            sources,
        }
    }

    /// The names and pictures of a kept scan: found again when their key changed.
    fn world_extras(&self, built: &Built, job: &Job) -> Arc<Extras> {
        let mut ex = lock(&built.extras);
        if ex.key != 0 && ex.key == Self::world_extras_key(job, &ex.sources) {
            return ex.clone();
        }
        let t = Instant::now();
        let new = Arc::new(self.world_extras_of(&built.scan, job));
        self.log(&format!(
            "world map: names and pictures found again in {} ms ({} paper maps)",
            t.elapsed().as_millis(),
            new.papers.len()
        ));
        *ex = new.clone();
        new
    }

    /// What each world draws: its paper map, else a relief when it has landscape, else a grid
    /// (worlds in parallel; meshes through the kept fits).
    fn world_pictures(
        &self,
        scan: &Scan,
        job: &Job,
    ) -> (HashMap<String, Picture>, HashMap<String, PaperMap>) {
        use rayon::prelude::*;
        let files = LooseFiles::new(job.origins.clone());
        let found: Vec<(String, Picture, Option<PaperMap>)> = scan
            .world_keys()
            .into_par_iter()
            .map(|(key, edid)| {
                let paper = picture::find_paper(
                    &files,
                    &edid,
                    &scan.touched_cells(&key),
                    &self.world_map.fits,
                );
                let pic = match &paper {
                    Some(_) => Picture::Paper,
                    None if scan.has_land(&key) => Picture::Relief,
                    None => Picture::Grid,
                };
                (key, pic, paper)
            })
            .collect();
        let mut pictures = HashMap::new();
        let mut papers = HashMap::new();
        for (key, pic, paper) in found {
            if let Some(p) = paper {
                papers.insert(key.clone(), p);
            }
            pictures.insert(key, pic);
        }
        (pictures, papers)
    }

    /// Localized world names from the game language's strings tables (set on `scan`); returns
    /// the files they came from.
    fn world_names(&self, scan: &Scan, job: &Job) -> Vec<PathBuf> {
        let needed = scan.names_needed();
        let mut sources = Vec::new();
        let mut tables: HashMap<u16, Option<doryx_insight::ru_radar::strings::Table>> =
            HashMap::new();
        let mut archives: Option<Vec<crate::vdata::tree::ArchiveInfo>> = None;
        for (key, plugin, id) in needed {
            let table = tables.entry(plugin).or_insert_with(|| {
                let name = &scan.plugins[usize::from(plugin)].name;
                let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
                let file = format!("{stem}_{}.strings", job.language);
                self.world_strings(job, stem, &file, &mut archives)
                    .map(|(d, source)| {
                        sources.push(source);
                        doryx_insight::ru_radar::strings::parse_table(
                            &d,
                            doryx_insight::ru_radar::text::TableKind::Strings,
                        )
                    })
            });
            let name = table
                .as_ref()
                .and_then(|t| t.get(&id))
                .map(|s| s.to_string());
            scan.set_name(&key, name);
        }
        sources
    }

    /// The bytes of `strings\<file>` and where they came from: the winning loose copy, else the
    /// last loaded archive of the INI's interface / patch archives and `<stem>.bsa` that has it.
    fn world_strings(
        &self,
        job: &Job,
        stem: &str,
        file: &str,
        archives: &mut Option<Vec<crate::vdata::tree::ArchiveInfo>>,
    ) -> Option<(Vec<u8>, PathBuf)> {
        const MAX: u64 = doryx_insight::ru_radar::strings::MAX_TABLE_BYTES;
        let rel = format!("strings\\{file}");
        let read_small = |p: PathBuf| {
            std::fs::metadata(&p)
                .ok()
                .filter(|m| m.len() <= MAX)
                .and_then(|_| std::fs::read(&p).ok())
                .map(|d| (d, p))
        };
        let index = job.index.as_ref();
        if let Some(index) = index {
            if let Some(f) = index.find_file(&rel) {
                let origin = index
                    .file_providers(f)
                    .last()
                    .and_then(|o| index.origins().get(*o as usize))?;
                return read_small(origin.path.join(index.file_rel_path(f)));
            }
        } else if let Some(d) = read_small(job.instance.game.data_dir.join(&rel)) {
            return Some(d);
        }
        let index = index?;
        let list = archives.get_or_insert_with(|| {
            let names = crate::vdata::archives::ini_archive_names(job.ini_dir.as_deref());
            let mut plan = crate::vdata::archives::plan(index, &names, &job.active);
            // The INI's interface / patch archives and the plugins' own archives (not textures).
            plan.loaded.retain(|a| {
                let l = a.name.to_lowercase();
                match a.loaded_by {
                    None => l.contains("interface") || l.contains("patch"),
                    Some(_) => !l.ends_with(" - textures.bsa"),
                }
            });
            plan.loaded
        });
        let wanted = fold_case(file).into_owned();
        let own = fold_case(&format!("{stem}.bsa")).into_owned();
        let mut picked: Vec<&mut crate::vdata::tree::ArchiveInfo> = list
            .iter_mut()
            .filter(|a| a.loaded_by.is_none() || fold_case(&a.name) == own.as_str())
            .collect();
        let mut found = None;
        for a in picked.iter_mut().rev() {
            if a.dir.is_none() && a.error.is_none() {
                crate::vdata::archives::read_dirs(
                    std::slice::from_mut(&mut **a),
                    &self.vdata.bsa_cache,
                );
            }
            let Some(dir) = a.dir.clone() else { continue };
            if let Some(e) = dir.entries.iter().find(|e| {
                fold_case(dir.folder_of(e)).replace('/', "\\") == "strings"
                    && fold_case(dir.name(e)) == wanted.as_str()
            }) {
                found = doryx_insight::bsa::read_entry(&a.path, &dir, e, MAX)
                    .ok()
                    .map(|d| (d, a.path.clone()));
                break;
            }
        }
        found
    }

    /// The current scan and its names and pictures (scans when there is none or the list
    /// changed).
    fn world_current(&self) -> AppResult<(Arc<Built>, Arc<Extras>)> {
        let job = self
            .world_job()
            .ok_or_else(|| AppError::new(NOTE_NO_INSTANCE))?;
        let built = self.world_built(&job, false);
        let extras = self.world_extras(&built, &job);
        Ok((built, extras))
    }

    /// `listWorlds`: the kept scan of the current list, a new one when the list or a plugin
    /// changed or `refresh` is asked.
    pub fn list_worlds(&self, refresh: bool) -> AppResult<WorldList> {
        self.wait_ready();
        let Some(job) = self.world_job() else {
            return Ok(empty_list(vec![NOTE_NO_INSTANCE.to_owned()]));
        };
        let built = self.world_built(&job, refresh);
        let extras = self.world_extras(&built, &job);
        Ok(WorldList {
            worlds: built
                .scan
                .summaries(&|k| extras.pictures.get(k).copied().unwrap_or(Picture::Grid)),
            ..built.meta.clone()
        })
    }

    /// `getWorldMap`: the cells of one world; rejects an unknown key.
    pub fn get_world_map(&self, key: &str) -> AppResult<WorldMap> {
        self.wait_ready();
        let (built, extras) = self.world_current()?;
        let picture = extras.pictures.get(key).copied().unwrap_or(Picture::Grid);
        let image = self.world_image(&built, &extras, key, picture);
        let data = self.world_link_data();
        let (nexus, tool) = (
            |p: &PluginInput| data.nexus(p),
            |p: &PluginInput| data.tool(p),
        );
        let original = |p: &PluginInput| data.pair_nexus(p);
        let links = Links {
            nexus: &nexus,
            pair_nexus: &original,
            regen_tool: &tool,
        };
        built
            .scan
            .world_map(key, picture, image, &links)
            .ok_or_else(|| AppError::new(NO_WORLD))
    }

    /// `getWorldCell`: the panel of one cell; rejects an unknown key or a cell without mod data.
    pub fn get_world_cell(&self, key: &str, x: i32, y: i32) -> AppResult<WorldCellDetail> {
        self.wait_ready();
        let (built, _) = self.world_current()?;
        let data = self.world_link_data();
        let (nexus, tool) = (
            |p: &PluginInput| data.nexus(p),
            |p: &PluginInput| data.tool(p),
        );
        let original = |p: &PluginInput| data.pair_nexus(p);
        let links = Links {
            nexus: &nexus,
            pair_nexus: &original,
            regen_tool: &tool,
        };
        built
            .scan
            .cell_detail(key, x, y, &links)
            .map_err(AppError::new)
    }

    /// Nexus pages ([`crate::nexus::installed_page_id`]) and generator tools of the open
    /// profile's mods, by folded mod name, and the file index for the pairs' original pages.
    fn world_link_data(&self) -> LinkData {
        let (nexus, index) = self
            .with_session(|s| {
                let nexus = s
                    .profile
                    .mods
                    .iter()
                    .filter_map(|m| {
                        Some((
                            fold_case(&m.name).into_owned(),
                            crate::nexus::installed_page_id(m)?,
                        ))
                    })
                    .collect();
                Ok((
                    nexus,
                    s.index
                        .clone()
                        .filter(|_| s.index_generation == s.generation),
                ))
            })
            .unwrap_or_default();
        LinkData {
            nexus,
            tools: self.regen_output_tools(),
            index,
        }
    }

    /// The `world-map` preflight issue (Info): the lost cells of the last scan of this session,
    /// shown only while it matches the current lists. Never starts a scan.
    pub(crate) fn world_map_preflight(&self) -> Option<Check> {
        let built = lock(&self.world_map.st).last.clone()?;
        let (session, list_key) = self
            .with_session(|s| Ok((s.id, world_list_key(s, &plugin_inputs(&s.plugins)))))
            .ok()?;
        if built.key == 0 || built.session != session || built.list_key != list_key {
            return None;
        }
        let mut worlds: Vec<_> = built
            .scan
            .summaries(&|_| Picture::Grid)
            .into_iter()
            .filter(|w| w.lost_cells > 0)
            .collect();
        worlds.sort_by(|a, b| {
            b.lost_cells
                .cmp(&a.lost_cells)
                .then(a.editor_id.cmp(&b.editor_id))
        });
        let total: usize = worlds.iter().map(|w| w.lost_cells as usize).sum();
        if total == 0 {
            return None;
        }
        let items = worlds
            .iter()
            .map(|w| {
                let name = w.name.clone().unwrap_or_else(|| w.editor_id.clone());
                item(
                    format!("{name}: {}", cells_text(w.lost_cells as usize)),
                    None,
                    None,
                    None,
                )
            })
            .collect();
        Some(
            Check::new(
                ids::WORLD_MAP,
                category::PLUGINS,
                "info",
                format!(
                    "Карта мира: {} {}",
                    grouped(total),
                    crate::ru::plural(
                        total,
                        [
                            "ячейка с потерянными правками",
                            "ячейки с потерянными правками",
                            "ячеек с потерянными правками",
                        ]
                    )
                ),
                "Моды перезаписывают правки друг друга в мире игры. Откройте «Карту мира», чтобы \
                 увидеть, где и что потеряно.",
            )
            .items(items),
        )
    }

    /// Scans made by this core (tests).
    pub fn world_scans(&self) -> u64 {
        lock(&self.world_map.st).scans
    }

    /// The picture of one world's map: the paper map (falls back to the relief when its texture
    /// cannot be drawn), the relief, or none. Rendered once and kept in the caches.
    fn world_image(
        &self,
        built: &Built,
        extras: &Extras,
        key: &str,
        picture: Picture,
    ) -> Option<WorldImage> {
        let paper = (picture == Picture::Paper)
            .then(|| extras.papers.get(key))
            .flatten()
            .and_then(|p| self.world_paper_image(built, p));
        match paper {
            Some(img) => Some(img),
            None if matches!(picture, Picture::Paper | Picture::Relief) => {
                self.world_relief_image(built, key)
            }
            None => None,
        }
    }

    fn world_token(&self, built: &Built, png: PathBuf) -> String {
        let token = lock(&self.world_map.tokens).issue(
            built.scan.generation,
            TokenKind::File {
                path: png,
                mime: "image/png",
            },
        );
        preview::url('w', &token, "png")
    }

    /// The paper map's DDS at ≤ 4096 px (the «Конфликты наглядно» preview cache).
    fn world_paper_image(&self, built: &Built, p: &PaperMap) -> Option<WorldImage> {
        let m = std::fs::metadata(&p.texture).ok()?;
        let mtime_ms = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        let job = TextureJob {
            source: Source::Loose {
                path: p.texture.clone(),
                size: m.len(),
                mtime_ms,
            },
            size: picture::MAX_IMAGE,
            view: doryx_insight::dds::View::Rgb,
            face: None,
            exact: false,
        };
        let dir = self.cache_dir();
        match preview::render_texture(&dir, &job) {
            Ok((png, r, written)) => {
                self.cache_written(&dir, written);
                Some(WorldImage {
                    url: self.world_token(built, png),
                    width: r.width,
                    height: r.height,
                    transform: p.transform(r.width, r.height),
                    source: format!("Бумажная карта: {}", p.origin),
                })
            }
            Err(e) => {
                self.log(&format!(
                    "world map: paper map {} not drawn: {}",
                    p.texture.display(),
                    e.text()
                ));
                None
            }
        }
    }

    /// The relief of the winning landscape, cached as a PNG by its winners.
    fn world_relief_image(&self, built: &Built, key: &str) -> Option<WorldImage> {
        let job = built.scan.relief_job(key)?;
        let dir = self.world_cache_dir().join("relief");
        let png = dir.join(format!("{:016x}.png", job.stamp));
        if !png.is_file() {
            let t = Instant::now();
            let img = picture::render_relief(&job)?;
            let data = picture::encode_png(&img);
            if let Err(e) = preview::write_atomic(&png, &data) {
                self.log(&format!("world map: relief of {key} not saved: {e}"));
                return None;
            }
            preview::prune_cache(&dir, RELIEF_CACHE_CAP);
            self.log(&format!(
                "world map: relief of {key} {}×{} ({} px per cell) in {} ms, {} KiB",
                job.width(),
                job.height(),
                job.px,
                t.elapsed().as_millis(),
                data.len() >> 10
            ));
        }
        Some(WorldImage {
            url: self.world_token(built, png),
            width: job.width(),
            height: job.height(),
            transform: job.transform(),
            source: RELIEF_SOURCE.to_owned(),
        })
    }

    /// `dxpreview` `/w/<token>.png`: a picture of the current scan (410 for another one).
    pub fn world_map_serve(&self, method: &str, token: &str) -> ProtoResponse {
        let current = lock(&self.world_map.st)
            .last
            .as_ref()
            .map(|b| b.scan.generation);
        let entry = lock(&self.world_map.tokens).get(token).cloned();
        let Some((generation, TokenKind::File { path, mime })) = entry else {
            return ProtoResponse::text(410, "gone: ask again");
        };
        if Some(generation) != current {
            return ProtoResponse::text(410, "gone: the world map was scanned again");
        }
        match std::fs::read(&path) {
            Ok(_) if method.eq_ignore_ascii_case("HEAD") => ProtoResponse {
                status: 200,
                mime,
                body: Vec::new(),
            },
            Ok(body) => ProtoResponse {
                status: 200,
                mime,
                body,
            },
            Err(_) => ProtoResponse::text(410, "gone: cache entry removed"),
        }
    }
}
