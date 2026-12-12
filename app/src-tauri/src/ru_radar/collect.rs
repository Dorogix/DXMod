//! The scan itself, without the core (so the real-build test can run it on a read-only build):
//! the files of the active profile from the conflict index (loose) and the archives the game loads
//! («Виртуальный Data»: the same plan and directory cache), the walks of every copy of every
//! active plugin (cached by path + size + mtime), the menus and MCM Helper configs, then
//! `doryx_insight::ru_radar::assemble`. Stage D: the other mods' DSD files go into the final-name
//! pass, DXMod's own «Русские названия» files into `report.names`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{ConflictIndex, LoadedProfile, OriginKind, PluginList};
use doryx_insight::bsa::BsaDirectory;
use doryx_insight::regen::Fnv;
use doryx_insight::ru_radar::cache::{self, CacheKey};
use doryx_insight::ru_radar::dsd::{self, DsdFileIn, DsdStats, OwnFile, OwnMod, RuNamesDsd};
use doryx_insight::ru_radar::names::RegressionRecord;
use doryx_insight::ru_radar::mcm::{self, MenuMap};
use doryx_insight::ru_radar::strings::{self, LocalTables};
use doryx_insight::ru_radar::text::TableKind;
use doryx_insight::ru_radar::{
    self as rr, ConfigIn, CopySource, FileSource, MenuFileIn, MenuIn, OriginInfo, PluginCopy, PluginIn, PluginText, RadarInput,
    RuNexus, RuRadarReport, StringsFound, WalkOptions,
};
use rayon::prelude::*;

use crate::state::ModIds;
use crate::vdata::archives::{self, DirCache};
use crate::vdata::tree::ArchiveInfo;

/// What a scan reads: one profile of one build, taken from the session (or built read-only).
#[derive(Clone)]
pub struct ScanJob {
    pub profile: String,
    /// `Skyrim.ini` / `SkyrimCustom.ini` folder: the profile with local settings, else My Games.
    pub ini_dir: Option<PathBuf>,
    pub index: Arc<ConflictIndex>,
    /// Active plugins in load order: (name, loads light).
    pub active: Vec<(String, bool)>,
    /// One per index origin.
    pub origins: Vec<OriginInfo>,
    /// The copy mod, when it is in the profile.
    pub copy_mod: Option<String>,
    /// The conflict index generation the job was taken at (set by the core).
    pub generation: u64,
    /// Stage D: «DXMod - Русские названия (DSD)» when the profile has its folder.
    pub names_mod: Option<NamesMod>,
    /// Stage D: the plugins the owner unticked and the last build (kept per profile; set by the
    /// core).
    pub names_excluded: Vec<String>,
    pub names_built_at: Option<String>,
    /// Stage D: Dynamic String Distributor in the winning loose Data.
    pub dsd: RuNamesDsd,
}

/// Stage D: DXMod's «Русские названия» mod as the profile has it.
#[derive(Debug, Clone)]
pub struct NamesMod {
    pub dir: PathBuf,
    /// In `modlist.txt`.
    pub listed: bool,
    pub enabled: bool,
}

/// Folded mod names → hidden.
pub type Hidden = HashSet<String>;

/// Display label of an index origin.
pub fn origin_label(o: &doryx_core::Origin) -> String {
    match o.kind {
        OriginKind::Mod => o.name.clone(),
        OriginKind::GameData => "Файлы игры (Data)".into(),
        OriginKind::Overwrite => "Overwrite".into(),
    }
}

impl ScanJob {
    /// The job of a loaded profile.
    pub fn of(profile: &LoadedProfile, plugins: &PluginList, index: Arc<ConflictIndex>, ids: &ModIds, ini_dir: Option<PathBuf>, hidden: &Hidden) -> ScanJob {
        let mods: HashMap<String, &doryx_core::ModEntry> = profile.mods.iter().map(|m| (fold_case(&m.name).into_owned(), m)).collect();
        let origins = index
            .origins()
            .iter()
            .map(|o| {
                let mut info = OriginInfo { label: origin_label(o), ..OriginInfo::default() };
                if o.kind == OriginKind::Mod {
                    let key = fold_case(&o.name).into_owned();
                    info.mod_id = ids.get(&o.name);
                    info.hidden = hidden.contains(&key);
                    if let Some(m) = mods.get(&key) {
                        info.has_meta = m.meta.is_some();
                        info.nexus = m.meta.as_ref().and_then(|meta| {
                            // The mod's Nexus page, not the raw `modid` (an archive's date).
                            let id = crate::nexus::meta_page_id(meta)?;
                            Some(RuNexus {
                                mod_id: id,
                                version: meta.version.clone().map(|v| v.trim().to_string()).filter(|v| !v.is_empty() && !doryx_insight::versions::is_date_version(v)),
                                file_id: meta.installed_files.iter().rev().find(|f| f.mod_id == id).or(meta.installed_files.last()).map(|f| f.file_id).filter(|f| *f > 0),
                            })
                        });
                    }
                }
                info
            })
            .collect();
        let mut active: Vec<&doryx_core::PluginEntry> = plugins.plugins.iter().filter(|p| p.active || p.force_loaded).collect();
        active.sort_by_key(|p| p.priority);
        let names_mod = profile.find_mod(dsd::NAMES_MOD).and_then(|m| {
            Some(NamesMod { dir: m.path.clone().filter(|d| d.is_dir())?, listed: m.in_modlist, enabled: m.in_modlist && m.enabled })
        });
        let dsd = dsd_info(&index, profile);
        ScanJob {
            profile: profile.name.clone(),
            ini_dir,
            index,
            active: active.iter().map(|p| (p.name.clone(), p.is_light)).collect(),
            origins,
            copy_mod: profile.find_mod(rr::COPY_MOD).filter(|m| m.in_modlist).map(|m| m.name.clone()),
            generation: 0,
            names_mod,
            names_excluded: Vec::new(),
            names_built_at: None,
            dsd,
        }
    }

    /// Full (non-light) active plugins.
    pub fn slots_full(&self) -> u32 {
        self.active.iter().filter(|(_, light)| !light).count() as u32
    }
}

/// Dynamic String Distributor: its DLL in the winning loose Data, the mod that ships it and that
/// mod's version (meta.ini; MO2's install date is none, then the archive name's version).
pub fn dsd_info(index: &ConflictIndex, profile: &LoadedProfile) -> RuNamesDsd {
    let Some(o) = index.find_file(dsd::DSD_DLL).and_then(|f| index.file_providers(f).last().copied()).and_then(|w| index.origins().get(w as usize)) else {
        return RuNamesDsd::default();
    };
    let version = if o.kind == OriginKind::Mod {
        profile.find_mod(&o.name).and_then(|m| m.meta.as_ref()).and_then(|meta| {
            meta.version
                .as_deref()
                .and_then(doryx_insight::versions::clean)
                .or_else(|| meta.installation_file.as_deref().and_then(doryx_insight::versions::from_file_name))
        })
    } else {
        None
    };
    RuNamesDsd { installed: true, mod_name: Some(origin_label(o)), version }
}

/// The DSD files the game reads besides DXMod's own: every winning loose
/// `SKSE\Plugins\DynamicStringDistributor\<folder>\*.json` (SKSE reads the real files, so
/// archives do not count), read and parsed. DXMod's own `DXMod - Русские названия.json` files are
/// left out (a rebuild must still see what they fix); other files in its mod count.
pub fn dsd_files(job: &ScanJob) -> Vec<DsdFileIn> {
    let index = &job.index;
    let Some(root) = index.find_dir(dsd::DSD_DIR) else { return Vec::new() };
    let folders: HashSet<u32> = (1..index.dir_count() as u32).filter(|&d| index.dir_parent(d) == root).collect();
    if folders.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(String, String, PathBuf)> = Vec::new();
    for f in 0..index.file_count() as u32 {
        let parent = index.file_parent(f);
        if !folders.contains(&parent) {
            continue;
        }
        let name = index.file_name(f);
        if !name.to_ascii_lowercase().ends_with(".json") {
            continue;
        }
        let Some(o) = index.file_providers(f).last().and_then(|w| index.origins().get(*w as usize)) else { continue };
        if o.kind == OriginKind::Mod && eq_fold(&o.name, dsd::NAMES_MOD) && eq_fold(name, dsd::NAMES_FILE) {
            continue;
        }
        found.push((index.dir_name(parent).to_string(), name.to_string(), o.path.join(index.file_rel_path(f))));
    }
    found
        .into_par_iter()
        .map(|(folder, name, path)| {
            let entries = std::fs::metadata(&path)
                .ok()
                .filter(|m| m.len() <= dsd::MAX_FILE_BYTES)
                .and_then(|_| std::fs::read(&path).ok())
                .and_then(|d| dsd::parse_file(&d));
            DsdFileIn { folder, name, entries }
        })
        .collect()
}

/// DXMod's own `<plugin>\DXMod - Русские названия.json` files in its mod's folder.
pub fn own_files(mod_dir: &Path) -> Vec<OwnFile> {
    let Some(tree) = find_rel_ci(mod_dir, dsd::DSD_DIR) else { return Vec::new() };
    let mut out = Vec::new();
    for e in std::fs::read_dir(&tree).into_iter().flatten().flatten() {
        if !e.path().is_dir() {
            continue;
        }
        let Some(file) = std::fs::read_dir(e.path())
            .into_iter()
            .flatten()
            .flatten()
            .find(|x| x.path().is_file() && eq_fold(&x.file_name().to_string_lossy(), dsd::NAMES_FILE))
        else {
            continue;
        };
        let entries = std::fs::read(file.path()).ok().and_then(|d| dsd::parse_file(&d));
        out.push(OwnFile { folder: e.file_name().to_string_lossy().into_owned(), entries });
    }
    out.sort_by(|a, b| fold_case(&a.folder).cmp(&fold_case(&b.folder)));
    out
}

/// `rel` (`\`-separated) under `root`, every part matched case-insensitively.
pub fn find_rel_ci(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut cur = root.to_path_buf();
    for part in rel.split('\\') {
        cur = find_dir_part(&cur, part)?;
    }
    Some(cur)
}

fn find_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(dir).ok()?.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name)).map(|e| e.path())
}

/// `[General] sLanguage` of `Skyrim.ini`, then `SkyrimCustom.ini` (the last value wins), upper
/// case; `ENGLISH` when no INI sets it (SKSE's default too).
pub fn read_language(ini_dir: Option<&Path>) -> String {
    let mut lang: Option<String> = None;
    if let Some(dir) = ini_dir {
        for n in ["Skyrim.ini", "SkyrimCustom.ini"] {
            let Some(p) = find_ci(dir, n) else { continue };
            let Ok(data) = std::fs::read(&p) else { continue };
            if let Some(v) = doryx_insight::ini::IniDoc::parse(&data).value("General", "sLanguage").map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) {
                lang = Some(v);
            }
        }
    }
    lang.unwrap_or_else(|| "ENGLISH".into()).to_uppercase()
}

// ------------------------------------------------------------------------------ the cache

/// Walk results by (path, size, mtime, tables stamp): in memory, and in
/// `<dxmod-data>\cache\ru-radar\plugins.bin` between runs.
#[derive(Default)]
pub struct WalkCache {
    pub file: Option<PathBuf>,
    loaded: bool,
    map: HashMap<CacheKey, Arc<PluginText>>,
    used: HashSet<CacheKey>,
    added: usize,
    pub hits: usize,
    pub misses: usize,
}

impl WalkCache {
    pub fn new(file: Option<PathBuf>) -> WalkCache {
        WalkCache { file, ..WalkCache::default() }
    }

    fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let Some(f) = &self.file else { return };
        let Ok(data) = std::fs::read(f) else { return };
        for (k, t) in cache::decode(&data) {
            self.map.entry(k).or_insert_with(|| Arc::new(t));
        }
    }

    fn get(&mut self, k: &CacheKey, names: bool) -> Option<Arc<PluginText>> {
        let t = self.map.get(k).filter(|t| !names || t.has_names).cloned()?;
        self.used.insert(k.clone());
        self.hits += 1;
        Some(t)
    }

    fn put(&mut self, k: CacheKey, t: Arc<PluginText>) {
        self.misses += 1;
        self.added += 1;
        self.used.insert(k.clone());
        self.map.insert(k, t);
    }

    /// Writes the entries of the last scan when something new was walked; forgets the others.
    pub fn save(&mut self) -> Option<std::io::Result<usize>> {
        let used = std::mem::take(&mut self.used);
        self.map.retain(|k, _| used.contains(k));
        if self.added == 0 {
            return None;
        }
        self.added = 0;
        let f = self.file.clone()?;
        let data = cache::encode(self.map.iter().map(|(k, t)| (k, &**t)));
        let r = f
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| doryx_core::fsutil::atomic_write(&f, &data).map_err(|e| std::io::Error::other(e.to_string())))
            .map(|_| data.len());
        Some(r)
    }
}

// ------------------------------------------------------------------------------ archives

/// Entries of the loaded archives that the radar reads, in load order.
#[derive(Default)]
pub struct ArchiveFiles {
    pub archives: Vec<ArchiveInfo>,
    /// Folded file name in `strings\` → (archive, entry), the last loaded wins.
    strings: HashMap<String, (usize, usize)>,
    /// Folded file name in `interface\translations\` → every (archive, entry), load order.
    menus: BTreeMap<String, Vec<(usize, usize)>>,
    /// Folded folder name in `mcm\config\` → every (archive, entry) of its `config.json`.
    configs: BTreeMap<String, Vec<(usize, usize)>>,
}

impl ArchiveFiles {
    /// The loaded archives of the job (directories through `cache`).
    pub fn read(job: &ScanJob, cache: &DirCache) -> ArchiveFiles {
        let names = archives::ini_archive_names(job.ini_dir.as_deref());
        let active: Vec<String> = job.active.iter().map(|(n, _)| n.clone()).collect();
        let mut plan = archives::plan(&job.index, &names, &active);
        archives::read_dirs(&mut plan.loaded, cache);
        let mut out = ArchiveFiles { archives: plan.loaded, ..ArchiveFiles::default() };
        for (ai, a) in out.archives.iter().enumerate() {
            let Some(dir) = a.dir.as_ref() else { continue };
            let mut want: HashMap<u32, (u8, String)> = HashMap::new();
            for (fi, f) in dir.folders.iter().enumerate() {
                let l = fold_case(f).replace('/', "\\");
                if l == "strings" {
                    want.insert(fi as u32, (0, String::new()));
                } else if l == r"interface\translations" {
                    want.insert(fi as u32, (1, String::new()));
                } else if let Some(rest) = l.strip_prefix(r"mcm\config\")
                    && !rest.is_empty()
                    && !rest.contains('\\')
                {
                    want.insert(fi as u32, (2, rest.to_string()));
                }
            }
            if want.is_empty() {
                continue;
            }
            for (ei, e) in dir.entries.iter().enumerate() {
                let Some((kind, folder)) = want.get(&e.folder) else { continue };
                let name = fold_case(dir.name(e)).into_owned();
                match kind {
                    0 => {
                        out.strings.insert(name, (ai, ei));
                    }
                    1 => out.menus.entry(name).or_default().push((ai, ei)),
                    _ if name == "config.json" => out.configs.entry(folder.clone()).or_default().push((ai, ei)),
                    _ => {}
                }
            }
        }
        out
    }

    fn dir(&self, a: usize) -> Option<&Arc<BsaDirectory>> {
        self.archives.get(a)?.dir.as_ref()
    }

    /// Reads one entry (≤ `max` bytes).
    pub fn read_entry(&self, a: usize, e: usize, max: u64) -> Result<Vec<u8>, String> {
        let info = self.archives.get(a).ok_or("нет архива")?;
        let dir = info.dir.as_ref().ok_or("оглавление архива не прочитано")?;
        let entry = dir.entries.get(e).ok_or("нет файла в архиве")?;
        doryx_insight::bsa::read_entry(&info.path, dir, entry, max)
    }

    /// `archive.bsa: folder\name` of an entry.
    pub fn entry_label(&self, a: usize, e: usize) -> String {
        match (self.archives.get(a), self.dir(a)) {
            (Some(info), Some(dir)) => dir.entries.get(e).map(|x| format!("{}: {}", info.name, dir.path(x))).unwrap_or_default(),
            _ => String::new(),
        }
    }
}

// ------------------------------------------------------------------------------ files

/// Where a winning copy is read from.
#[derive(Debug, Clone)]
pub enum Loc {
    Loose(PathBuf),
    Bsa(usize, usize),
}

/// One file of a menu (or a config), every copy and the winner.
#[derive(Debug, Clone)]
pub struct Found {
    /// The winner's name as written.
    pub name: String,
    pub source: FileSource,
    /// Providers, lowest first: archives (load order), then loose copies (priority).
    pub origins: Vec<u32>,
    pub loc: Loc,
    /// Bytes of the winning copy (size, mtime) for loose files.
    pub size: u64,
    /// Every copy with where it lies, in `origins` order (the last one wins).
    pub copies: Vec<(u32, Loc)>,
}

fn loose_found(index: &ConflictIndex, f: u32, bsa: &[(usize, usize)], arch: &ArchiveFiles) -> Found {
    let providers = index.file_providers(f);
    let metas = index.file_metas(f);
    let rel = index.file_rel_path(f);
    let winner = *providers.last().unwrap_or(&0);
    let path = index.origins().get(winner as usize).map(|o| o.path.join(&rel)).unwrap_or_default();
    let mut copies: Vec<(u32, Loc)> = bsa.iter().filter_map(|&(a, e)| arch.archives.get(a).map(|x| (x.origin, Loc::Bsa(a, e)))).collect();
    copies.extend(providers.iter().filter_map(|&o| index.origins().get(o as usize).map(|og| (o, Loc::Loose(og.path.join(&rel))))));
    let origins = copies.iter().map(|(o, _)| *o).collect();
    Found {
        name: index.file_name(f).to_string(),
        source: FileSource::Loose,
        origins,
        loc: Loc::Loose(path),
        size: metas.last().map_or(0, |m| m.size),
        copies,
    }
}

fn bsa_found(bsa: &[(usize, usize)], arch: &ArchiveFiles) -> Option<Found> {
    let &(a, e) = bsa.last()?;
    let dir = arch.dir(a)?;
    let entry = dir.entries.get(e)?;
    let copies: Vec<(u32, Loc)> = bsa.iter().filter_map(|&(a, e)| arch.archives.get(a).map(|x| (x.origin, Loc::Bsa(a, e)))).collect();
    Some(Found {
        name: dir.name(entry).to_string(),
        source: FileSource::Bsa,
        origins: copies.iter().map(|(o, _)| *o).collect(),
        loc: Loc::Bsa(a, e),
        size: 0,
        copies,
    })
}

/// Reads a winning copy (≤ `max` bytes; a bigger loose file is refused).
pub fn read_found(f: &Found, arch: &ArchiveFiles, max: u64) -> Result<Vec<u8>, String> {
    match &f.loc {
        Loc::Loose(p) => {
            let len = std::fs::metadata(p).map_err(|e| e.to_string())?.len();
            if len > max {
                return Err("файл слишком большой".into());
            }
            std::fs::read(p).map_err(|e| e.to_string())
        }
        Loc::Bsa(a, e) => {
            let data = arch.read_entry(*a, *e, max + 1)?;
            if data.len() as u64 > max {
                return Err("файл слишком большой".into());
            }
            Ok(data)
        }
    }
}

/// Every translation file of the build by (folded base, language).
pub type MenuFiles = BTreeMap<String, BTreeMap<String, Found>>;

/// Translation files: loose `Interface\Translations\*` and the loaded archives' entries (a loose
/// copy wins over any archive).
pub fn menu_files(index: &ConflictIndex, arch: &ArchiveFiles) -> MenuFiles {
    let mut out = MenuFiles::new();
    let mut loose_names: HashSet<String> = HashSet::new();
    if let Some(d) = index.find_dir(r"interface\translations") {
        for f in 0..index.file_count() as u32 {
            if index.file_parent(f) != d {
                continue;
            }
            let name = index.file_name(f);
            let Some((base, lang)) = mcm::menu_file(name) else { continue };
            let folded = fold_case(name).into_owned();
            let bsa = arch.menus.get(&folded).map(Vec::as_slice).unwrap_or(&[]);
            out.entry(base).or_default().insert(lang, loose_found(index, f, bsa, arch));
            loose_names.insert(folded);
        }
    }
    for (name, list) in &arch.menus {
        if loose_names.contains(name) {
            continue;
        }
        let Some((base, lang)) = mcm::menu_file(name) else { continue };
        if let Some(found) = bsa_found(list, arch) {
            out.entry(base).or_default().insert(lang, found);
        }
    }
    out
}

/// MCM Helper configs by folded folder name.
pub fn config_files(index: &ConflictIndex, arch: &ArchiveFiles) -> BTreeMap<String, Found> {
    let mut out = BTreeMap::new();
    if let Some(cfg) = index.find_dir(r"mcm\config") {
        for d in 0..index.dir_count() as u32 {
            if d == 0 || index.dir_parent(d) != cfg {
                continue;
            }
            let folded_dir = fold_case(&index.dir_rel_path(d)).into_owned();
            let Some(f) = index.find_in_dir(d, &folded_dir, "config.json") else { continue };
            let key = fold_case(index.dir_name(d)).into_owned();
            let bsa = arch.configs.get(&key).map(Vec::as_slice).unwrap_or(&[]);
            out.insert(key, loose_found(index, f, bsa, arch));
        }
    }
    for (name, list) in &arch.configs {
        if out.contains_key(name) {
            continue;
        }
        if let Some(found) = bsa_found(list, arch) {
            out.insert(name.clone(), found);
        }
    }
    out
}

/// Parses a winning translation file.
fn menu_map(f: &Found, arch: &ArchiveFiles) -> Option<Arc<MenuMap>> {
    read_found(f, arch, doryx_insight::mcm_helper::MAX_TRANSLATION_BYTES as u64).ok().map(|d| Arc::new(doryx_insight::mcm_helper::translations(&d)))
}

/// The best copy under DXMod's copy of a `_RUSSIAN` file the copy mod wins (the highest one of
/// another origin), parsed.
fn below_copy(f: &Found, arch: &ArchiveFiles, labels: &[OriginInfo], copy_mod: Option<&str>) -> Option<rr::BelowCopy> {
    let copy = copy_mod?;
    let is_copy = |o: u32| labels.get(o as usize).is_some_and(|l| l.label.eq_ignore_ascii_case(copy));
    if !f.origins.last().is_some_and(|&o| is_copy(o)) {
        return None;
    }
    let (origin, loc) = f.copies.iter().rev().find(|(o, _)| !is_copy(*o))?;
    let one = Found { loc: loc.clone(), source: if matches!(loc, Loc::Bsa(..)) { FileSource::Bsa } else { FileSource::Loose }, ..f.clone() };
    Some(rr::BelowCopy { origin: *origin, source: one.source, map: menu_map(&one, arch)? })
}

// ------------------------------------------------------------------------------ plugins

/// The tables of a localized plugin: (tables, found, source, stamp).
pub(crate) fn tables_of(stem: &str, index: &ConflictIndex, arch: &ArchiveFiles, read: bool) -> (Option<LocalTables>, StringsFound, u64) {
    let mut h = Fnv::new();
    let mut found = StringsFound::default();
    let mut tables = LocalTables::default();
    for kind in TableKind::ALL {
        let name = format!("{stem}_russian.{}", kind.ext());
        let rel = format!("strings\\{name}");
        let loc = if let Some(f) = index.find_file(&rel) {
            let p = index.file_providers(f);
            let m = index.file_metas(f).last().copied().unwrap_or_default();
            let path = p.last().and_then(|o| index.origins().get(*o as usize)).map(|o| o.path.join(index.file_rel_path(f))).unwrap_or_default();
            h.write(path.to_string_lossy().as_bytes());
            h.write_u64(m.size);
            h.write_u64(m.mtime_ms as u64);
            found.source.get_or_insert(FileSource::Loose);
            Some(Loc::Loose(path))
        } else if let Some(&(a, e)) = arch.strings.get(&fold_case(&name).into_owned()) {
            let info = &arch.archives[a];
            h.write(info.path.to_string_lossy().as_bytes());
            h.write_u64(info.len);
            h.write_u64(info.mtime_ms as u64);
            h.write(name.as_bytes());
            found.source.get_or_insert(FileSource::Bsa);
            Some(Loc::Bsa(a, e))
        } else {
            h.write(b"-");
            None
        };
        let Some(loc) = loc else { continue };
        found.found += 1;
        if read {
            let data = match &loc {
                Loc::Loose(p) => std::fs::read(p).ok(),
                Loc::Bsa(a, e) => arch.read_entry(*a, *e, strings::MAX_TABLE_BYTES).ok(),
            };
            if let Some(d) = data {
                tables.tables[kind.index()] = Some(strings::parse_table(&d, kind));
            }
        }
    }
    (read.then_some(tables), found, h.finish().max(1))
}

fn header_flags(path: &Path) -> Option<u32> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = [0u8; 12];
    f.read_exact(&mut h).ok()?;
    (&h[0..4] == b"TES4").then(|| u32::from_le_bytes([h[8], h[9], h[10], h[11]]))
}

struct PluginWork {
    name: String,
    light: bool,
    /// (origin, physical path, size, mtime) ascending.
    copies: Vec<(u32, PathBuf, u64, i64)>,
}

/// Timings and facts of a scan (logged; printed by the real-build test).
#[derive(Debug, Clone, Default)]
pub struct ScanStats {
    pub archives_ms: f64,
    pub walk_ms: f64,
    pub menus_ms: f64,
    pub names_ms: f64,
    pub total_ms: f64,
    pub plugins: usize,
    pub copies: usize,
    pub cache_hits: usize,
    pub cache_misses: usize,
    pub bytes_walked: u64,
    pub archives: usize,
    /// (localized, class) → plugins, by the copy the game loads.
    pub classes: BTreeMap<(bool, String), u32>,
    pub localized_strings: BTreeMap<String, u32>,
    pub menus: usize,
    pub menus_with_russian: usize,
    pub configs: usize,
    pub final_names: doryx_insight::ru_radar::names::FinalStats,
    pub incomplete: Vec<String>,
    /// Stage D: the other DSD files.
    pub dsd: DsdStats,
    /// Stage D: every regression record (exact names), for `planRussianNames` / `buildRussianNames`.
    pub records: Arc<Vec<RegressionRecord>>,
    /// The index generation of the job.
    pub generation: u64,
}

/// Runs a scan. `progress(done, total)` comes from worker threads.
pub fn run_scan(job: &ScanJob, dirs: &DirCache, wcache: &Mutex<WalkCache>, scanned_at: String, progress: &(dyn Fn(u32, u32) + Sync)) -> (RuRadarReport, ScanStats) {
    let t0 = Instant::now();
    let mut stats = ScanStats { generation: job.generation, ..ScanStats::default() };
    let language = read_language(job.ini_dir.as_deref());
    if rr::language_notice(&language).is_some() {
        let mut r = rr::empty_report(&job.profile, &language, None);
        r.scanned_at = Some(scanned_at);
        r.slots.full = job.slots_full();
        r.copy_mod = job.copy_mod.clone();
        // Nothing is compared in a game that is not Russian: the mod and DSD are only shown.
        let mut n = names_state(job, &mut r.regressions, &[]);
        (n.fixed, n.pending, n.extra, n.stale) = (0, 0, 0, false);
        r.names = Some(n);
        return (r, stats);
    }
    let index = &job.index;
    let arch = ArchiveFiles::read(job, dirs);
    stats.archives = arch.archives.len();
    stats.archives_ms = t0.elapsed().as_secs_f64() * 1000.0;

    // Plugins: every copy of every active plugin.
    let t1 = Instant::now();
    let work: Vec<PluginWork> = job
        .active
        .iter()
        .map(|(name, light)| {
            let copies = index
                .find_file(name)
                .map(|f| {
                    let rel = index.file_rel_path(f);
                    index
                        .file_providers(f)
                        .iter()
                        .zip(index.file_metas(f))
                        .filter_map(|(o, m)| index.origins().get(*o as usize).map(|og| (*o, og.path.join(&rel), m.size, m.mtime_ms)))
                        .collect()
                })
                .unwrap_or_default();
            PluginWork { name: name.clone(), light: *light, copies }
        })
        .collect();
    let total = work.len() as u32;
    let done = AtomicU32::new(0);
    progress(0, total);
    {
        let mut c = wcache.lock().unwrap_or_else(|e| e.into_inner());
        c.load();
        c.hits = 0;
        c.misses = 0;
    }
    let walked: Vec<(PluginIn, u64)> = work
        .par_iter()
        .map(|w| {
            let mut bytes = 0u64;
            let stem = w.name.rsplit_once('.').map_or(w.name.as_str(), |(s, _)| s);
            let localized = w.copies.last().and_then(|c| header_flags(&c.1)).is_some_and(|f| f & 0x80 != 0);
            let (mut tables, mut strings_found, mut stamp) = (None, None, 0u64);
            if localized {
                let (_, found, s) = tables_of(stem, index, &arch, false);
                strings_found = Some(found);
                stamp = s;
            }
            let last = w.copies.len().saturating_sub(1);
            let mut copies = Vec::with_capacity(w.copies.len());
            for (i, (origin, path, size, mtime)) in w.copies.iter().enumerate() {
                let names = i == last;
                let key = CacheKey { path: fold_case(&path.to_string_lossy()).into_owned(), size: *size, mtime_ms: *mtime, stamp };
                let cached = wcache.lock().unwrap_or_else(|e| e.into_inner()).get(&key, names);
                let text = match cached {
                    Some(t) => t,
                    None => {
                        if localized && tables.is_none() {
                            tables = tables_of(stem, index, &arch, true).0;
                        }
                        let t = doryx_insight::ru_radar::walk::walk_file(path, WalkOptions { tables: tables.as_ref(), names }).unwrap_or_default();
                        bytes += size;
                        let t = Arc::new(t);
                        wcache.lock().unwrap_or_else(|e| e.into_inner()).put(key, t.clone());
                        t
                    }
                };
                copies.push(PluginCopy { origin: *origin, text });
            }
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(n, total);
            (PluginIn { name: w.name.clone(), light: w.light, copies, strings: strings_found }, bytes)
        })
        .collect();
    let mut plugins = Vec::with_capacity(walked.len());
    for (p, b) in walked {
        stats.bytes_walked += b;
        stats.copies += p.copies.len();
        if let Some(c) = p.copies.last() {
            if !c.text.complete {
                stats.incomplete.push(p.name.clone());
            }
            let v = rr::plugin_verdict(&p, &job.origins);
            let class = serde_json::to_value(v.text).ok().and_then(|x| x.as_str().map(str::to_string)).unwrap_or_default();
            *stats.classes.entry((v.localized, class)).or_default() += 1;
            if let Some(s) = v.strings {
                let k = serde_json::to_value(s).ok().and_then(|x| x.as_str().map(str::to_string)).unwrap_or_default();
                *stats.localized_strings.entry(k).or_default() += 1;
            }
        }
        plugins.push(p);
    }
    stats.plugins = plugins.len();
    {
        let c = wcache.lock().unwrap_or_else(|e| e.into_inner());
        stats.cache_hits = c.hits;
        stats.cache_misses = c.misses;
    }
    stats.walk_ms = t1.elapsed().as_secs_f64() * 1000.0;

    // Menus and MCM Helper configs.
    let t2 = Instant::now();
    let files = menu_files(index, &arch);
    let menus: Vec<MenuIn> = files
        .par_iter()
        .map(|(base, langs)| MenuIn {
            base: base.clone(),
            files: langs
                .iter()
                .map(|(lang, f)| MenuFileIn {
                    lang: lang.clone(),
                    source: f.source,
                    origins: f.origins.clone(),
                    map: if lang == "russian" || lang == "english" { menu_map(f, &arch) } else { None },
                    below_copy: if lang == "russian" { below_copy(f, &arch, &job.origins, job.copy_mod.as_deref()) } else { None },
                })
                .collect(),
        })
        .collect();
    stats.menus = menus.len();
    stats.menus_with_russian = menus.iter().filter(|m| m.files.iter().any(|f| f.lang == "russian")).count();
    let configs: Vec<ConfigIn> = config_files(index, &arch)
        .into_par_iter()
        .filter_map(|(name, f)| {
            let data = read_found(&f, &arch, doryx_insight::mcm_helper::MAX_BYTES as u64).ok()?;
            let v = doryx_insight::mcm_helper::lenient_json(&data)?;
            let written = match &f.loc {
                Loc::Loose(p) => p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or(name),
                Loc::Bsa(..) => name,
            };
            Some(ConfigIn { name: written, source: f.source, origins: f.origins.clone(), text: mcm::config_text(&v) })
        })
        .collect();
    stats.configs = configs.len();
    stats.menus_ms = t2.elapsed().as_secs_f64() * 1000.0;

    // Final names, with the names the other DSD files change.
    let t3 = Instant::now();
    let labels = &job.origins;
    let overrides = dsd::merge(dsd_files(job), &job.active);
    stats.dsd = overrides.stats;
    let named: Vec<doryx_insight::ru_radar::names::NamedPlugin<'_>> = plugins
        .iter()
        .filter_map(|p| {
            let c = p.copies.last()?;
            Some(doryx_insight::ru_radar::names::NamedPlugin {
                name: &p.name,
                light: p.light,
                masters: &c.text.masters,
                names: &c.text.names,
                winner_mod: labels.get(c.origin as usize).map_or("", |l| l.label.as_str()),
            })
        })
        .collect();
    let finals = doryx_insight::ru_radar::names::final_names(&named, Some(&overrides));
    drop(named);
    stats.final_names = finals.stats;
    let regressions = finals.regressions;
    stats.records = Arc::new(finals.records);
    stats.names_ms = t3.elapsed().as_secs_f64() * 1000.0;

    let input = RadarInput {
        profile: job.profile.clone(),
        language,
        origins: job.origins.clone(),
        active_stems: rr::stems(job.active.iter().map(|(n, _)| n.as_str())),
        plugins,
        menus,
        configs,
        copy_mod: job.copy_mod.clone(),
        slots_full: job.slots_full(),
        regressions,
        scanned_at: Some(scanned_at),
    };
    let mut report = rr::assemble(&input);
    report.names = Some(names_state(job, &mut report.regressions, &stats.records));
    stats.total_ms = t0.elapsed().as_secs_f64() * 1000.0;
    (report, stats)
}

/// `report.names` of a scan: DXMod's own files against the regression records (§12.4).
pub fn names_state(job: &ScanJob, regressions: &mut [rr::RuRegression], records: &[RegressionRecord]) -> rr::RuNamesState {
    let own = match &job.names_mod {
        Some(m) if m.listed => OwnMod { listed: true, enabled: m.enabled, files: own_files(&m.dir) },
        _ => OwnMod::default(),
    };
    dsd::names_state(
        regressions,
        &dsd::StateIn {
            records,
            active: &job.active,
            own: &own,
            excluded: &job.names_excluded,
            built_at: job.names_built_at.clone(),
            dsd: job.dsd.clone(),
        },
    )
}

/// `<copy mod>\Interface\Translations\<base>_RUSSIAN.txt` as it is on disk (any case of the
/// folders and the name), whether or not the copy mod is listed or enabled.
pub fn copy_file_in(copy_dir: &Path, base: &str) -> Option<PathBuf> {
    let mut dir = copy_dir.to_path_buf();
    for part in ["Interface", "Translations"] {
        dir = find_dir_part(&dir, part)?;
    }
    std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.is_file() && p.file_name().and_then(|n| mcm::menu_file(&n.to_string_lossy())).is_some_and(|(b, l)| b == base && l == "russian")
    })
}

fn find_dir_part(dir: &Path, part: &str) -> Option<PathBuf> {
    let direct = dir.join(part);
    if direct.is_dir() {
        return Some(direct);
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(part)))
}

/// The sources `planRussianMenus` / `makeRussianMenus` work from: every menu with its verdict
/// and the winning English copy. `copy_dir`: the copy mod's folder, looked into even when the
/// mod is disabled or not listed (a hand-edited file there is never overwritten).
pub fn copy_sources(job: &ScanJob, arch: &ArchiveFiles, copy_dir: &Path) -> (Vec<CopySource>, HashMap<String, Found>) {
    let files = menu_files(&job.index, arch);
    let stems = rr::stems(job.active.iter().map(|(n, _)| n.as_str()));
    let mut english: HashMap<String, Found> = HashMap::new();
    let mut out = Vec::new();
    for (base, langs) in &files {
        let en = langs.get("english");
        let en_map = en.map(|f| read_found(f, arch, doryx_insight::mcm_helper::MAX_TRANSLATION_BYTES as u64));
        let ru_map = langs.get("russian").and_then(|f| menu_map(f, arch));
        let other = langs.keys().any(|l| l != "russian" && l != "english");
        let unreadable = match &en_map {
            Some(Err(e)) => Some(format!("английский файл не читается: {e}")),
            _ => None,
        };
        let en_parsed = match &en_map {
            Some(Ok(d)) => Some(doryx_insight::mcm_helper::translations(d)),
            _ => None,
        };
        let verdict = mcm::menu_verdict(ru_map.as_deref(), en_parsed.as_ref(), other);
        let (from, from_mod) = match en {
            Some(f) => (
                match &f.loc {
                    Loc::Loose(_) => format!("Interface\\Translations\\{}", f.name),
                    Loc::Bsa(a, e) => arch.entry_label(*a, *e),
                },
                f.origins.last().and_then(|o| job.origins.get(*o as usize)).map(|l| l.label.clone()).unwrap_or_default(),
            ),
            None => (String::new(), String::new()),
        };
        // The copy mod already holds a file for this menu that is not the copy DXMod would make.
        let copy_conflict = match (&en_map, copy_file_in(copy_dir, base)) {
            (Some(Ok(d)), Some(existing)) => std::fs::read(&existing).map_or(true, |old| old != mcm::russian_copy(d)),
            (_, Some(_)) => true,
            _ => false,
        };
        out.push(CopySource {
            base: base.clone(),
            english_name: en.map(|f| f.name.clone()),
            from,
            from_mod,
            keys: verdict.keys_total,
            verdict: Some(verdict),
            plugin_match: stems.contains(base),
            unreadable,
            copy_conflict,
        });
        if let Some(f) = en {
            english.insert(base.clone(), f.clone());
        }
    }
    (out, english)
}
