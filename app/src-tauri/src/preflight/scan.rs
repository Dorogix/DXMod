//! The heavy preflight scan (background task `preflight-scan`).
//!
//! 1. **Walk** every origin of the virtual Data folder (game Data, enabled mods, overwrite) in
//!    parallel with `read_dir` (sizes and times come with the listing), collecting the files the
//!    checks read and, per mod, a fingerprint of all its files.
//! 2. **Winners**: a collected file counts only if it wins in the conflict index of the list.
//! 3. **Read** what is not in the cache (`<data>\cache\preflight\<instance>.json`, keyed by the
//!    physical path, valid while size and mtime match): `.pex` natives, SKSE plugin DLL exports /
//!    version data / class names, `.hkx` / `.nif` headers, SPID / KID / BOS INIs, Pandora's
//!    `ActiveMods.json`, BodySlide projects; per mod the frameworks it needs (doryx-insight,
//!    keyed by the mod's fingerprint), also from the scripts inside the `.bsa` archives at the
//!    mod root (the fingerprint has each archive's size and time, so a warm scan reads none);
//!    a need found only in archives the profile does not load is dropped at the check.
//! 4. **Checks** turn the facts into issues (see each `check_*`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Instant, SystemTime};

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::walk::WalkOptions;
use doryx_core::{ConflictIndex, Instance, Origin, OriginKind, PluginList};
use doryx_insight::assets::{self, HkxKind, NifKind};
use doryx_insight::distr::{self, Kind as DistrKind, Level};
use doryx_insight::skse::{self as skse_pe, PeInfo, Runtime};
use doryx_insight::{BuildView, ReqStatus, Severity, files};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::{Check, FixPlan, Fnv, category, examples, fnv1a, ids, item, risk};

mod regen_stage;
use crate::api::PreflightItem;
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};

/// Bump when the cached facts change meaning (5: needs from the scripts inside root BSAs; 6:
/// the key flags of every script of a mod for «Карта клавиш»; 7: key flags only for call
/// sites, not for scripts that declare `RegisterForKey` / define `AddKeyMapOption`; 8: also a
/// member function that calls its own mod's `Global` helper calling `RegisterForKey`).
const CACHE_VERSION: u32 = 8;
/// Largest DLL read (bigger ones are not judged).
const MAX_DLL: u64 = 512 << 20;
/// Largest INI / JSON / project read.
const MAX_TEXT: u64 = 16 << 20;
/// A generator input installed this long after the output counts as newer.
pub(crate) const NEWER_MARGIN_NS: u64 = 10 * 60 * 1_000_000_000;

/// Timings and counts of a scan (logged; printed by the real-build test).
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanStats {
    pub total_ms: u64,
    pub walk_ms: u64,
    pub read_ms: u64,
    pub checks_ms: u64,
    pub origins: usize,
    pub files_walked: usize,
    pub pex: usize,
    pub dlls: usize,
    pub hkx: usize,
    pub nif: usize,
    pub inis: usize,
    pub mods_needs: usize,
    pub needs_computed: usize,
    pub cache_hits: usize,
    pub cache_misses: usize,
    pub bytes_read: u64,
    pub archives_opened: usize,
    /// Diagnostics for the real-build report: SKSE scripts overridden by another mod, of them
    /// byte-identical; LE actor meshes, of them with `NiTriStrips` / skinning.
    pub skse_scripts_overridden: usize,
    pub skse_scripts_identical: usize,
    pub le_actor_nifs: usize,
    pub le_actor_nifs_strips: usize,
    pub le_actor_nifs_skinned: usize,
    /// Native classes without a DLL that look like a DLL's API / that do not.
    pub natives_api_missing: usize,
    pub natives_other_missing: usize,
    /// BodySlide: bodies of the built projects (`3ba:120`), projects skipped as another body.
    pub bodyslide_built_bodies: Vec<String>,
    pub bodyslide_other_body: usize,
    /// «Автоперегенерация»: the stage (units and hashes), the plugin record facts, units.
    pub regen_ms: u64,
    pub regen_world_ms: u64,
    pub regen_units: usize,
    /// «BSA/BA2»: scripts read from inside mod archives in this scan (0 when warm), and needs
    /// dropped because only an archive the profile does not load brings them.
    pub archive_scripts_read: usize,
    pub archive_needs_dropped: usize,
    /// The archive plan the filter and the MaxStdio count use (INI lists + plan), ms.
    pub archive_plan_ms: u64,
}

/// One need of a mod: framework id, name, Russian reason, optional, and the root archives of
/// the mod it comes from when only their scripts bring it (empty otherwise).
pub(crate) type Need = (String, String, String, bool, Vec<String>);

/// A script object with native functions (cached form of doryx-insight's `NativeObject`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct NativeRow {
    name: String,
    natives: usize,
    global: usize,
    functions: usize,
    names: Vec<String>,
}

impl NativeRow {
    fn is_dll_api(&self) -> bool {
        self.global > 0 && self.global * 2 >= self.functions.max(1)
    }
}

// ------------------------------------------------------------------------------ cache

/// One cached file: size, mtime (ns since 1970) and what was read from it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    s: u64,
    t: u64,
    f: Facts,
}

/// Facts of a file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "camelCase")]
pub(crate) enum Facts {
    Pex {
        ok: bool,
        natives: Vec<NativeRow>,
        /// Script types it refers to (lower case).
        #[serde(default)]
        types: Vec<String>,
        compiled: u64,
        hash: u64,
    },
    Dll {
        ok: bool,
        x64: bool,
        load: bool,
        query: bool,
        version: bool,
        preload: bool,
        /// `SKSEPluginVersionData` fields: data version, name, independence ex, independence,
        /// compatible runtimes, SKSE required.
        vd: Option<(u32, String, u32, u32, Vec<u32>, u32)>,
        /// Looks for the Address Library database (doryx-insight `dll::scan`).
        al: bool,
        /// Wanted class names found, for the class set `ck`.
        classes: Vec<String>,
        ck: u64,
    },
    Hkx {
        kind: u8,
    },
    Nif {
        kind: u8,
        #[serde(default)]
        strips: bool,
        #[serde(default)]
        skinned: bool,
    },
    Distr {
        problems: Vec<(usize, bool, String)>,
        plugins: Vec<(usize, String)>,
    },
    /// BodySlide project: per slider set (name, `meshes\...\file` folded without `_0/_1.nif`,
    /// GenWeights, the `ShapeData` folders it reads).
    Osp {
        sets: Vec<(String, Option<String>, bool, Vec<String>)>,
    },
    /// An FNIS list: its animations and the alternate-animation prefix.
    FnisList {
        animations: usize,
        aa: Option<String>,
    },
    /// A behaviour patch's `info.ini` / `info.xml`: its `name`.
    Info {
        name: Option<String>,
    },
    /// `SliderPresets\*.xml`: (preset, body set, groups).
    BsPresets {
        presets: Vec<(String, Option<String>, Vec<String>)>,
    },
    /// `SliderGroups\*.xml`: (group, members).
    BsGroups {
        groups: Vec<(String, Vec<String>)>,
    },
    /// A plugin's top groups and its `WRLD` group (exterior references, landscape, cells).
    World {
        ok: bool,
        top: Vec<String>,
        wrld: bool,
        refr: u32,
        land: u32,
        cell: u32,
        worlds: u32,
    },
    Archive {
        fomod: bool,
        /// DLL entries: (path in the archive, path inside the mod).
        dlls: Vec<(String, String)>,
    },
    Text {
        text: String,
    },
}

/// What one mod needs (doryx-insight requirements against no build), by fingerprint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct NeedsEntry {
    fp: u64,
    needs: Vec<Need>,
    /// «Карта клавиш»: its scripts (loose or in its root archives) with key flags
    /// (`doryx_insight::keymap::script_key_flags`): (Data-relative path, folded, `\`; flags).
    #[serde(default)]
    keys: Vec<(String, u8)>,
}

/// «Помощник установки»: the framework ids every mod of the last scan needs (not optional), by
/// folded mod folder path (the scan kept in memory, else the disk cache; `None` when no scan
/// ever ran). Only reads.
pub(crate) fn cached_framework_needs(core: &Core, data_dir: &Path, instance: &Path) -> Option<HashMap<String, Vec<String>>> {
    let from = |c: &DiskCache| -> HashMap<String, Vec<String>> {
        c.mods
            .iter()
            .map(|(k, n)| (k.clone(), n.needs.iter().filter(|need| !need.3).map(|need| need.0.clone()).collect()))
            .collect()
    };
    if let Some(c) = lock(&core.preflight.cache).as_ref()
        && eq_fold(&c.instance, &instance.display().to_string())
    {
        return Some(from(c));
    }
    let c = DiskCache::load(data_dir, instance);
    (!c.mods.is_empty()).then(|| from(&c))
}

/// «Карта клавиш»: the key flags of the scripts of every mod of the last scan, by folded mod
/// folder (from the scan kept in memory, else the disk cache; `None` when no scan ever ran).
pub(crate) fn keymap_script_flags(core: &Core, data_dir: &Path, instance: &Path) -> Option<HashMap<String, Vec<(String, u8)>>> {
    let from = |c: &DiskCache| -> HashMap<String, Vec<(String, u8)>> {
        c.mods.iter().map(|(k, n)| (k.clone(), n.keys.clone())).collect()
    };
    if let Some(c) = lock(&core.preflight.cache).as_ref()
        && eq_fold(&c.instance, &instance.display().to_string())
    {
        return Some(from(c));
    }
    let c = DiskCache::load(data_dir, instance);
    (!c.mods.is_empty()).then(|| from(&c))
}

/// The cache of one instance.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct DiskCache {
    v: u32,
    instance: String,
    files: HashMap<String, Entry>,
    mods: HashMap<String, NeedsEntry>,
}

fn cache_path(data_dir: &Path, instance: &Path) -> PathBuf {
    let key = fnv1a(fold_case(&instance.display().to_string()).as_bytes());
    data_dir
        .join("cache")
        .join("preflight")
        .join(format!("{key:016x}.json"))
}

impl DiskCache {
    fn load(data_dir: &Path, instance: &Path) -> DiskCache {
        let fresh = || DiskCache {
            v: CACHE_VERSION,
            instance: instance.display().to_string(),
            ..DiskCache::default()
        };
        let Ok(data) = std::fs::read(cache_path(data_dir, instance)) else {
            return fresh();
        };
        match serde_json::from_slice::<DiskCache>(&data) {
            Ok(c)
                if c.v == CACHE_VERSION
                    && eq_fold(&c.instance, &instance.display().to_string()) =>
            {
                c
            }
            _ => fresh(),
        }
    }

    fn save(&self, data_dir: &Path, instance: &Path) -> std::io::Result<()> {
        let p = cache_path(data_dir, instance);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let data = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        doryx_core::fsutil::atomic_write(&p, &data)
            .map_err(|e| std::io::Error::other(e.to_string()))
    }
}

fn nanos(t: std::io::Result<SystemTime>) -> u64 {
    t.ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

/// `14.11 15:02`.
fn when(ns: u64) -> String {
    let secs = (ns / 1_000_000_000) as i64;
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%d.%m.%Y %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "?".into())
}

// ------------------------------------------------------------------------------ input

/// A mod of the profile.
#[derive(Debug, Clone)]
pub(crate) struct ModInput {
    name: String,
    path: Option<PathBuf>,
    installation_file: Option<String>,
    nexus_id: Option<i64>,
}

/// Everything the scan needs, copied from the session.
pub(crate) struct ScanInput {
    pub session: u64,
    pub generation: u64,
    instance: Arc<Instance>,
    index: Arc<ConflictIndex>,
    mods: Vec<ModInput>,
    plugins: PluginList,
    build: BuildView,
    game_version: Option<String>,
    my_games: Option<PathBuf>,
    data_dir: PathBuf,
    walk: WalkOptions,
    /// Root folders of enabled mods (mod name, `<mod>\Root`).
    roots: Vec<(String, PathBuf)>,
    /// The active profile.
    profile_name: String,
    /// «Склад без дублей»: original stamps of linked names (a link gives a name the keeper's
    /// times; the bytes are the same, so caches and regen inputs keep their own times).
    dedup: Arc<crate::dedup::StampFix>,
    /// Where the profile's game INIs are (the profile with local settings, else My Games): the
    /// archive lists for the archive plan.
    ini_dir: Option<PathBuf>,
}

impl ScanInput {
    /// Copies the session; uses its conflict index when it is for the current list, else
    /// builds one (outside the lock).
    pub fn snapshot(core: &Arc<Core>) -> AppResult<ScanInput> {
        let (mut input, need_index) = core.with_session(|s| {
            let fresh = s.index.is_some() && s.index_generation == s.generation;
            let mods = s
                .profile
                .mods
                .iter()
                .map(|m| ModInput {
                    name: m.name.clone(),
                    path: m.path.clone(),
                    installation_file: m
                        .meta
                        .as_ref()
                        .and_then(|x| x.installation_file.clone())
                        .filter(|f| !f.trim().is_empty()),
                    nexus_id: m.meta.as_ref().and_then(crate::nexus::sse_meta_page_id),
                })
                .collect();
            let roots = s
                .profile
                .enabled_mod_folders()
                .filter(|m| s.quick(&m.name).has_root)
                .filter_map(|m| m.path.as_ref().map(|p| (m.name.clone(), p.join("Root"))))
                .collect();
            let index = if fresh { s.index.clone() } else { None };
            let my_games = s.user_dirs(core.user_dirs.as_ref()).ok().map(|u| u.my_games);
            let ini_dir = if s.profile.settings.local_settings == Some(true) {
                Some(s.profile.dir.clone())
            } else {
                my_games.clone()
            };
            Ok((
                ScanInput {
                    session: s.id,
                    generation: s.generation,
                    instance: s.instance.clone(),
                    index: index.clone().unwrap_or_else(|| {
                        Arc::new(ConflictIndex::build(Vec::new(), &WalkOptions::default()))
                    }),
                    mods,
                    plugins: s.plugins.clone(),
                    build: BuildView::from_profile(
                        &s.instance,
                        &s.profile,
                        &s.plugins,
                        index,
                        s.game_version.as_deref(),
                    ),
                    game_version: s.game_version.clone(),
                    my_games,
                    data_dir: core.paths.data_dir.clone(),
                    walk: doryx_core::vfs::walk_options(&s.instance),
                    roots,
                    profile_name: s.profile.name.clone(),
                    dedup: Arc::default(),
                    ini_dir,
                },
                (!fresh).then(|| doryx_core::vfs::profile_origins(&s.instance, &s.profile)),
            ))
        })?;
        input.dedup = core.dedup_stamp_fix();
        if let Some(origins) = need_index {
            let ix = Arc::new(ConflictIndex::build(origins, &input.walk));
            input.build = core.with_session(|s| {
                Ok(BuildView::from_profile(
                    &s.instance,
                    &s.profile,
                    &s.plugins,
                    Some(ix.clone()),
                    s.game_version.as_deref(),
                ))
            })?;
            input.index = ix;
        }
        Ok(input)
    }
}

// ------------------------------------------------------------------------------- walk

/// What a collected file is for (also «Безопасное обновление»: which generators read a file).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// `Scripts\*.pex`.
    Pex,
    /// `SKSE\Plugins\*.dll` (SKSE loads these).
    PluginDll,
    /// Other DLLs that may register natives (`SKSE\Plugins\**`, `NetScriptFramework\Plugins`).
    OtherDll,
    /// `SKSE\Plugins\*.pdb`, `DLLPlugins\*.pdb`: debug symbols of a DLL.
    Pdb,
    /// `DLLPlugins\*.dll` (SKSE Preloader).
    PreloadDll,
    /// `*_DISTR.ini`, `*_KID.ini`, `*_SWAP.ini` at the Data root.
    Distr(DistrKind),
    Hkx,
    /// `.nif` under `meshes\actors|armor|clothes`.
    ActorNif,
    /// Other files of `SKSE\Plugins` (configs) and `DLLPlugins`.
    PluginConfig,
    /// `Pandora_Engine\ActiveMods.json`.
    PandoraActive,
    /// A behaviour patch (`Nemesis_Engine\mod\<code>\...`, `Pandora_Engine\mod\<code>\...`).
    Patch,
    /// `FNIS_*_List.txt` under `meshes\actors`.
    FnisList,
    /// A behaviour file (`meshes\actors\**\behaviors\*.hkx`).
    Behavior,
    /// `CalienteTools\BodySlide\SliderSets\*.osp`.
    Osp,
    /// `DynDOLOD.esp` / `DynDOLOD.esm` at the Data root.
    DynDolod,
    /// `SKSE\Plugins\EngineFixes.toml`.
    EngineFixesToml,
    /// A `.bsa` at the Data root.
    Bsa,
    /// A file of Pandora's own engine data (`Pandora_Engine\Skyrim\...`): the tool itself.
    PandoraEngine,
    /// `Engine.log` at the root of a Pandora output.
    PandoraLog,
    /// `Pandora_Engine\PreviousOutput.txt` of a Pandora output.
    PandoraPrevious,
    /// The graph an FNIS list needs: `meshes\actors\…\behaviors*\FNIS_*_Behavior.hkx`.
    FnisGraph,
    /// `CalienteTools\BodySlide\ShapeData\**`.
    BsShape,
    /// `CalienteTools\BodySlide\SliderGroups\*.xml`.
    BsGroup,
    /// `CalienteTools\BodySlide\SliderPresets\*.xml`.
    BsPreset,
    /// `CalienteTools\BodySlide\{BuildSelection.xml, Config.xml, BodySlide.xml, Log_BS.txt}`.
    BsMeta,
    /// A plugin at the Data root.
    Plugin,
    /// A LOD model or texture (`meshes\lod\**`, `textures\lod\**`): TexGen's input.
    LodAsset,
}

#[derive(Debug, Clone)]
struct Cand {
    origin: u32,
    /// Relative path, original case, `\`.
    rel: String,
    folded: String,
    size: u64,
    mtime: u64,
    ctime: u64,
    kind: Kind,
}

/// The kinds of a folded relative path (`\` separators).
pub(crate) fn kinds_of(folded: &str) -> Vec<Kind> {
    let parts: Vec<&str> = folded.split('\\').collect();
    let name = parts.last().copied().unwrap_or("");
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    let depth = parts.len() - 1;
    let mut out = Vec::new();
    match (parts.first().copied().unwrap_or(""), depth) {
        ("scripts", 1) if ext == "pex" => out.push(Kind::Pex),
        ("meshes" | "textures", d) if d >= 2 && parts.get(1) == Some(&"lod") => out.push(Kind::LodAsset),
        ("skse", _) if parts.get(1) == Some(&"plugins") && depth >= 2 => {
            if ext == "dll" {
                out.push(if depth == 2 {
                    Kind::PluginDll
                } else {
                    Kind::OtherDll
                });
            } else if ext == "pdb" && depth == 2 {
                out.push(Kind::Pdb);
            } else if depth == 2 && name == "enginefixes.toml" {
                out.push(Kind::EngineFixesToml);
                out.push(Kind::PluginConfig);
            } else if depth >= 2 {
                out.push(Kind::PluginConfig);
            }
        }
        ("dllplugins", 1) => match ext {
            "dll" => out.push(Kind::PreloadDll),
            "pdb" => out.push(Kind::Pdb),
            _ => out.push(Kind::PluginConfig),
        },
        ("netscriptframework", _) if parts.get(1) == Some(&"plugins") && ext == "dll" => {
            out.push(Kind::OtherDll)
        }
        ("meshes", _) => {
            if ext == "hkx" {
                out.push(Kind::Hkx);
                if parts.get(1) == Some(&"actors") && parts.contains(&"behaviors") {
                    out.push(Kind::Behavior);
                }
                if parts.get(1) == Some(&"actors")
                    && depth >= 3
                    && parts[depth - 1].starts_with("behaviors")
                    && name.starts_with("fnis_")
                    && name.ends_with("_behavior.hkx")
                {
                    out.push(Kind::FnisGraph);
                }
            } else if ext == "nif"
                && matches!(parts.get(1).copied(), Some("actors" | "armor" | "clothes"))
            {
                out.push(Kind::ActorNif);
            } else if ext == "txt"
                && parts.get(1) == Some(&"actors")
                && name.starts_with("fnis_")
                && name.ends_with("_list.txt")
            {
                out.push(Kind::FnisList);
            }
        }
        ("pandora_engine", 1) if name == "activemods.json" => out.push(Kind::PandoraActive),
        ("pandora_engine", 1) if name == "previousoutput.txt" => out.push(Kind::PandoraPrevious),
        ("pandora_engine", d) if d >= 2 && parts.get(1) == Some(&"skyrim") => {
            out.push(Kind::PandoraEngine)
        }
        ("nemesis_engine" | "pandora_engine", d) if d >= 3 && parts.get(1) == Some(&"mod") => {
            out.push(Kind::Patch)
        }
        ("calientetools", 3)
            if parts.get(1) == Some(&"bodyslide")
                && parts.get(2) == Some(&"slidersets")
                && ext == "osp" =>
        {
            out.push(Kind::Osp)
        }
        ("calientetools", 3)
            if parts.get(1) == Some(&"bodyslide")
                && parts.get(2) == Some(&"slidergroups")
                && ext == "xml" =>
        {
            out.push(Kind::BsGroup)
        }
        ("calientetools", 3)
            if parts.get(1) == Some(&"bodyslide")
                && parts.get(2) == Some(&"sliderpresets")
                && ext == "xml" =>
        {
            out.push(Kind::BsPreset)
        }
        ("calientetools", 2)
            if parts.get(1) == Some(&"bodyslide")
                && matches!(name, "buildselection.xml" | "config.xml" | "bodyslide.xml" | "log_bs.txt") =>
        {
            out.push(Kind::BsMeta)
        }
        ("calientetools", d)
            if d >= 4 && parts.get(1) == Some(&"bodyslide") && parts.get(2) == Some(&"shapedata") =>
        {
            out.push(Kind::BsShape)
        }
        (_, 0) => {
            if ext == "ini"
                && let Some(k) = DistrKind::of(name)
            {
                out.push(Kind::Distr(k));
            } else if name == "engine.log" {
                out.push(Kind::PandoraLog);
            } else if name == "dyndolod.esp" || name == "dyndolod.esm" {
                out.push(Kind::DynDolod);
            } else if ext == "bsa" {
                out.push(Kind::Bsa);
            }
            if matches!(ext, "esp" | "esm" | "esl") {
                out.push(Kind::Plugin);
            }
        }
        _ => {}
    }
    out
}

/// What the walk of one origin found.
#[derive(Default)]
struct WalkOut {
    cands: Vec<Cand>,
    files: usize,
    /// Total size of its files.
    bytes: u64,
    /// Newest `max(mtime, ctime)` of its files.
    newest: u64,
    /// Creation time of the origin folder.
    created: u64,
    /// For mods: the requirement needs (from the cache or computed now).
    needs: Option<Vec<Need>>,
    needs_entry: Option<(String, NeedsEntry)>,
    computed: bool,
}

struct WalkCtx<'a> {
    opts: &'a WalkOptions,
    cache: &'a DiskCache,
    manifest: &'a crate::starter::Manifest,
    dedup: &'a crate::dedup::StampFix,
    /// Scripts read from inside mod archives.
    archive_reads: &'a AtomicUsize,
}

fn walk_origin(o: &Origin, oid: u32, nexus: Option<i64>, ctx: &WalkCtx) -> WalkOut {
    let mut out = WalkOut {
        created: std::fs::metadata(&o.path)
            .map(|m| nanos(m.created()))
            .unwrap_or(0),
        ..WalkOut::default()
    };
    let is_mod = o.kind == OriginKind::Mod;
    let linked = if is_mod { ctx.dedup.for_origin(&o.path) } else { None };
    let mut list: Vec<(String, u64)> = Vec::new();
    let mut fp = Fnv::new();
    let mut sum: u64 = 0;
    let mut stack: Vec<(PathBuf, String)> = vec![(o.path.clone(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let folded_name = fold_case(&name).into_owned();
            let at_root = prefix.is_empty();
            if ft.is_dir() {
                if ctx.opts.skip_directories.contains(&folded_name)
                    || (at_root && folded_name == "fomod" && !is_mod)
                {
                    continue;
                }
                let rel = if at_root {
                    name
                } else {
                    format!("{prefix}\\{name}")
                };
                stack.push((e.path(), rel));
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            let size = meta.len();
            let mtime = nanos(meta.modified());
            let ctime = nanos(meta.created());
            let (mtime, ctime) = match linked {
                Some(_) => {
                    let rel = if at_root { name.clone() } else { format!("{prefix}\\{name}") };
                    crate::dedup::StampFix::fix(linked, &fold_case(&rel), size, mtime, ctime)
                }
                None => (mtime, ctime),
            };
            out.files += 1;
            out.bytes += size;
            out.newest = out.newest.max(mtime.max(ctime));
            let rel = if at_root {
                name.clone()
            } else {
                format!("{prefix}\\{name}")
            };
            if is_mod && !(at_root && folded_name == "meta.ini") {
                let mut h = Fnv::new();
                h.write(fold_case(&rel).as_bytes());
                h.write(&size.to_le_bytes());
                h.write(&mtime.to_le_bytes());
                sum = sum.wrapping_add(h.finish());
                list.push((rel.replace('\\', "/"), size));
            }
            if ctx
                .opts
                .skip_file_suffixes
                .iter()
                .any(|s| folded_name.ends_with(s.as_str()))
                || (at_root && (folded_name == "meta.ini" || folded_name == "readme.txt"))
            {
                continue;
            }
            let folded = fold_case(&rel).into_owned();
            for kind in kinds_of(&folded) {
                out.cands.push(Cand {
                    origin: oid,
                    rel: rel.clone(),
                    folded: folded.clone(),
                    size,
                    mtime,
                    ctime,
                    kind,
                });
            }
        }
    }
    if is_mod {
        fp.write(&sum.to_le_bytes());
        fp.write(&(list.len() as u64).to_le_bytes());
        fp.write(&nexus.unwrap_or(0).to_le_bytes());
        let fp = fp.finish();
        let key = fold_case(&o.path.display().to_string()).into_owned();
        match ctx.cache.mods.get(&key).filter(|n| n.fp == fp) {
            Some(n) => {
                out.needs = Some(n.needs.clone());
                out.needs_entry = Some((key, n.clone()));
            }
            None => {
                let (needs, keys) = mod_needs(&o.path, &o.name, &list, nexus, ctx.manifest, ctx.archive_reads);
                out.needs = Some(needs.clone());
                out.needs_entry = Some((key, NeedsEntry { fp, needs, keys }));
                out.computed = true;
            }
        }
    }
    out
}

/// Hard framework needs of `mods` (name, folder, Nexus id) for the crash hunter's dependency
/// closure: folded mod name → framework ids. Taken from the scan cache when the mod is in it
/// (written by the last background scan), else computed from the mod's files. Optional needs
/// and needs by scripts only (the mod still loads, its calls fail) are left out, as are SKSE
/// and Address Library (never disabled by the hunter).
pub(crate) fn hard_needs(
    data_dir: &Path,
    instance: &Path,
    mods: &[(String, PathBuf, Option<i64>)],
) -> HashMap<String, Vec<String>> {
    let cache = DiskCache::load(data_dir, instance);
    let manifest = crate::starter::Manifest::load();
    let reads = AtomicUsize::new(0);
    mods.par_iter()
        .map(|(name, dir, nexus)| {
            let key = fold_case(&dir.display().to_string()).into_owned();
            let needs = match cache.mods.get(&key) {
                Some(n) => n.needs.clone(),
                None => {
                    let list = files::list_mod_files(dir);
                    mod_needs(dir, name, &list, *nexus, &manifest, &reads).0
                }
            };
            let hard: Vec<String> = needs
                .into_iter()
                .filter(|(_, _, reason, optional, _)| {
                    !optional && !(reason.starts_with("скрипты используют") && !reason.contains("; "))
                })
                .map(|(id, ..)| id)
                .collect();
            (fold_case(name).into_owned(), hard)
        })
        .filter(|(_, h)| !h.is_empty())
        .collect()
}

/// Tests: needs from loose files only (measures what reading archived scripts costs).
#[cfg(test)]
pub(crate) static LOOSE_ONLY_NEEDS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
fn loose_only_needs() -> bool {
    LOOSE_ONLY_NEEDS.load(Ordering::Relaxed)
}

#[cfg(not(test))]
fn loose_only_needs() -> bool {
    false
}

/// What a mod needs by its own files (doryx-insight), without masters (the plugin checks
/// cover them), SKSE and Address Library (own checks). The scripts inside the `.bsa` archives
/// at the mod root count too (every root archive: the cache does not know the load order; the
/// check drops needs of archives the profile does not load). Also the key flags of the scripts
/// read on the way («Карта клавиш»: classic MCM key options, `RegisterForKey`).
fn mod_needs(
    dir: &Path,
    name: &str,
    list: &[(String, u64)],
    nexus: Option<i64>,
    manifest: &crate::starter::Manifest,
    archive_reads: &AtomicUsize,
) -> (Vec<Need>, Vec<(String, u8)>) {
    let read = |rel: &str| {
        let n = rel.to_ascii_lowercase();
        if n.ends_with(".esp") || n.ends_with(".esm") || n.ends_with(".esl") {
            return None;
        }
        files::read_mod_file(dir, rel)
    };
    let declared = nexus
        .map(|id| crate::starter::pack_requires(manifest, id))
        .unwrap_or_default();
    // Mods without a root archive: the loose files only (no copy of the list).
    let has_bsa = list
        .iter()
        .any(|(p, _)| !p.contains(['/', '\\']) && p.to_ascii_lowercase().ends_with(".bsa"));
    let has_bsa = has_bsa && !loose_only_needs();
    let mf = if has_bsa {
        files::ModFiles::open(dir, list.to_vec())
    } else {
        files::ModFiles::loose_only(dir, Vec::new())
    };
    // Key flags per script, and the paths for a second pass over the callers of the mod's own
    // `Global` helpers that call `RegisterForKey` (only for a mod that has one).
    let keys: std::sync::Mutex<(doryx_insight::keymap::ModScriptKeys, Vec<String>)> = std::sync::Mutex::default();
    let on_script = |path: &str, data: &[u8]| {
        let mut k = lock(&keys);
        k.0.add(path, data);
        k.1.push(path.to_string());
    };
    let reqs = doryx_insight::requirements_observed(
        list,
        has_bsa.then_some(&mf),
        &read,
        &BuildView::unknown(),
        Some(name),
        &declared,
        &on_script,
    );
    let needs = reqs
        .into_iter()
        .filter(|r| !r.id.starts_with("master:") && r.id != "skse" && r.id != "address-library")
        .map(|r| {
            let optional = r.severity == Severity::Optional;
            (r.id, r.name, r.reason, optional, r.archives)
        })
        .collect();
    let (mut keys, paths) = keys.into_inner().unwrap_or_else(|p| p.into_inner());
    if keys.needs_callers() {
        for path in &paths {
            if let Some(data) = mf.read(path) {
                keys.add_caller(path, &data);
            }
        }
    }
    archive_reads.fetch_add(mf.archive_reads(), Ordering::Relaxed);
    let mut keys: Vec<(String, u8)> = keys.into_flags().into_iter().map(|(p, f)| (fold_case(&p).replace('/', "\\"), f)).collect();
    keys.sort();
    keys.dedup();
    (needs, keys)
}

// ------------------------------------------------------------------------------ reads

fn read_capped(path: &Path, max: u64) -> Option<Vec<u8>> {
    let len = std::fs::metadata(path).ok()?.len();
    if len > max {
        return None;
    }
    std::fs::read(path).ok()
}

fn pex_facts(data: &[u8]) -> Facts {
    let hash = fnv1a(data);
    match doryx_insight::pex::parse(data) {
        Ok(info) => Facts::Pex {
            ok: true,
            natives: info
                .natives
                .into_iter()
                .map(|n| NativeRow {
                    name: n.name,
                    natives: n.natives,
                    global: n.global_natives,
                    functions: n.functions,
                    names: n.names,
                })
                .collect(),
            types: info.types.iter().map(|t| t.to_ascii_lowercase()).collect(),
            compiled: info.compiled,
            hash,
        },
        Err(_) => Facts::Pex {
            ok: false,
            natives: Vec::new(),
            types: Vec::new(),
            compiled: 0,
            hash,
        },
    }
}

fn dll_facts(data: &[u8], wanted: &HashSet<Vec<u8>>, ck: u64) -> Facts {
    let classes = skse_pe::identifiers(data, wanted);
    let al = doryx_insight::dll::scan(data).address_library;
    match skse_pe::parse_pe(data) {
        Ok(pe) => Facts::Dll {
            ok: true,
            x64: pe.x64,
            load: pe.has_load,
            query: pe.has_query,
            version: pe.has_version,
            preload: pe.has_preload,
            vd: pe.version.map(|v| {
                (
                    v.data_version,
                    v.name,
                    v.independence_ex,
                    v.independence,
                    v.compatible,
                    v.se_required,
                )
            }),
            al,
            classes,
            ck,
        },
        Err(_) => Facts::Dll {
            ok: false,
            x64: true,
            load: false,
            query: false,
            version: false,
            preload: false,
            vd: None,
            al,
            classes,
            ck,
        },
    }
}

fn pe_of(f: &Facts) -> Option<(PeInfo, bool)> {
    let Facts::Dll {
        ok: true,
        x64,
        load,
        query,
        version,
        preload,
        vd,
        al,
        ..
    } = f
    else {
        return None;
    };
    Some((
        PeInfo {
            x64: *x64,
            timestamp: 0,
            has_load: *load,
            has_query: *query,
            has_version: *version,
            has_preload: *preload,
            version: vd
                .as_ref()
                .map(|(dv, name, ex, ind, compat, se)| skse_pe::VersionData {
                    data_version: *dv,
                    plugin_version: 0,
                    name: name.clone(),
                    author: String::new(),
                    independence_ex: *ex,
                    independence: *ind,
                    compatible: compat.clone(),
                    se_required: *se,
                }),
        },
        *al,
    ))
}

/// The body a BodySlide project is made for, from words in its names: `unp` (BHUNP, UUNP,
/// UNP), `3ba` (CBBE 3BA / 3BBB), `cbbe` (plain CBBE), `himbo`, `male` (SOS, TNG). `None` when
/// the names do not say.
pub(crate) fn body_family(text: &str) -> Option<&'static str> {
    let l = text.to_lowercase();
    let words: Vec<&str> = l.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    let has = |w: &str| words.contains(&w);
    if has("bhunp") || has("uunp") || has("unp") || has("unpb") {
        Some("unp")
    } else if has("3ba") || has("3bbb") {
        Some("3ba")
    } else if has("cbbe") {
        Some("cbbe")
    } else if has("himbo") {
        Some("himbo")
    } else if has("sos") || has("tng") || has("samson") {
        Some("male")
    } else {
        None
    }
}

/// The DLL entries of a mod archive mapped to paths inside the mod, and whether it is a
/// FOMOD installer.
fn archive_facts(path: &Path) -> Option<Facts> {
    use doryx_install::archive::ArchiveSource;
    use doryx_install::source::{ModSource, norm};
    let src = ArchiveSource::open(path).ok()?;
    let mut fomod = false;
    let mut dlls = Vec::new();
    for e in src.files() {
        let n = norm(&e.path);
        if n == "fomod/moduleconfig.xml" || n.ends_with("/fomod/moduleconfig.xml") {
            fomod = true;
        }
        if !n.ends_with(".dll") {
            continue;
        }
        for anchor in ["skse/plugins/", "dllplugins/"] {
            let hit = if n.starts_with(anchor) {
                Some(0)
            } else {
                n.find(&format!("/{anchor}")).map(|i| i + 1)
            };
            if let Some(i) = hit {
                let rel = &e.path.replace('\\', "/")[i..];
                // Only files directly in the plugin folder.
                if rel[anchor.len()..].contains('/') {
                    continue;
                }
                dlls.push((e.path.clone(), rel.to_string()));
                break;
            }
        }
    }
    Some(Facts::Archive { fomod, dlls })
}

// ------------------------------------------------------------------------------- scan

/// Runs the scan. `progress(0..1, detail)`.
pub(crate) fn run(
    core: &Arc<Core>,
    input: &ScanInput,
    progress: &(dyn Fn(f64, &str) + Sync),
) -> AppResult<(Vec<Check>, ScanStats)> {
    let t0 = Instant::now();
    let mut stats = ScanStats::default();
    let inst_dir = input.instance.dir.clone();
    let cache: DiskCache = {
        let mut g = lock(&core.preflight.cache);
        match g.take() {
            Some(c) if eq_fold(&c.instance, &inst_dir.display().to_string()) => c,
            _ => DiskCache::load(&input.data_dir, &inst_dir),
        }
    };
    let manifest = crate::starter::Manifest::load();
    let origins: Vec<Origin> = input.index.origins().to_vec();
    stats.origins = origins.len();
    let nexus_of: HashMap<String, Option<i64>> = input
        .mods
        .iter()
        .map(|m| (fold_case(&m.name).into_owned(), m.nexus_id))
        .collect();

    // 1. Walk.
    progress(0.0, "Обзор файлов модов");
    let done = AtomicUsize::new(0);
    let total = origins.len().max(1);
    let archive_reads = AtomicUsize::new(0);
    let ctx = WalkCtx {
        opts: &input.walk,
        cache: &cache,
        manifest: &manifest,
        dedup: &input.dedup,
        archive_reads: &archive_reads,
    };
    let walked: Vec<WalkOut> = origins
        .par_iter()
        .enumerate()
        .map(|(i, o)| {
            let nexus = nexus_of.get(fold_case(&o.name).as_ref()).copied().flatten();
            let w = walk_origin(o, i as u32, nexus, &ctx);
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(64) {
                progress(
                    0.4 * n as f64 / total as f64,
                    &format!("Обзор модов: {n} из {total}"),
                );
            }
            w
        })
        .collect();
    stats.walk_ms = t0.elapsed().as_millis() as u64;
    stats.files_walked = walked.iter().map(|w| w.files).sum();
    stats.mods_needs = walked.iter().filter(|w| w.needs.is_some()).count();
    stats.needs_computed = walked.iter().filter(|w| w.computed).count();
    stats.archive_scripts_read = archive_reads.load(Ordering::Relaxed);

    // 2. Winners.
    let ix = &input.index;
    let all: Vec<&Cand> = walked.iter().flat_map(|w| w.cands.iter()).collect();
    let wins = |c: &Cand| ix.winner(&c.folded) == Some(c.origin);
    let winners: Vec<&Cand> = all.iter().copied().filter(|c| wins(c)).collect();

    // The SKSE origin: the last enabled Root with skse64_loader.exe, else the game Data.
    let skse_origin: Option<u32> = input
        .roots
        .iter()
        .rev()
        .find(|(_, r)| r.join("skse64_loader.exe").is_file())
        .and_then(|(name, _)| ix.origin_id(name))
        .or_else(|| {
            input
                .instance
                .game
                .path
                .join("skse64_loader.exe")
                .is_file()
                .then_some(0)
        });

    // 3. Reads (pex first: their natives decide the DLL class set).
    let t_read = Instant::now();
    let new_files: std::sync::Mutex<HashMap<String, Entry>> = std::sync::Mutex::new(HashMap::new());
    let hits = AtomicUsize::new(0);
    let misses = AtomicUsize::new(0);
    let bytes = AtomicU64::new(0);
    let physical = |c: &Cand| origins[c.origin as usize].path.join(&c.rel);
    let key_of = |p: &Path| fold_case(&p.display().to_string()).into_owned();
    let facts = |c: &Cand,
                 make: &dyn Fn(&Path) -> Option<Facts>,
                 valid: &dyn Fn(&Facts) -> bool|
     -> Option<Facts> {
        let p = physical(c);
        let key = key_of(&p);
        if let Some(e) = cache.files.get(&key)
            && e.s == c.size
            && e.t == c.mtime
            && valid(&e.f)
        {
            hits.fetch_add(1, Ordering::Relaxed);
            lock(&new_files).insert(key, e.clone());
            return Some(e.f.clone());
        }
        misses.fetch_add(1, Ordering::Relaxed);
        let read = match c.kind {
            Kind::Hkx => assets::HEAD_BYTES as u64,
            Kind::ActorNif => assets::NIF_HEAD_BYTES as u64,
            _ => c.size,
        };
        bytes.fetch_add(read.min(c.size), Ordering::Relaxed);
        let f = make(&p)?;
        lock(&new_files).insert(
            key,
            Entry {
                s: c.size,
                t: c.mtime,
                f: f.clone(),
            },
        );
        Some(f)
    };
    let any = |_: &Facts| true;

    // Pex: winners, plus every copy of an SKSE script above SKSE (check 4).
    let skse_scripts: HashSet<&str> = all
        .iter()
        .filter(|c| c.kind == Kind::Pex && Some(c.origin) == skse_origin)
        .map(|c| c.folded.as_str())
        .collect();
    let pex_cands: Vec<&Cand> = all
        .iter()
        .copied()
        .filter(|c| c.kind == Kind::Pex)
        .filter(|c| {
            wins(c)
                || (skse_scripts.contains(c.folded.as_str())
                    && skse_origin.is_some_and(|s| c.origin >= s))
        })
        .collect();
    stats.pex = pex_cands.len();
    progress(0.4, "Скрипты Papyrus");
    let pex: HashMap<(u32, &str), Facts> = pex_cands
        .par_iter()
        .filter_map(|c| {
            let f = facts(
                c,
                &|p| read_capped(p, MAX_TEXT).map(|d| pex_facts(&d)),
                &any,
            )?;
            Some(((c.origin, c.folded.as_str()), f))
        })
        .collect();

    // Native classes the scripts need, minus the game's and SKSE's own scripts.
    let known = known_scripts(input, &all, skse_origin);
    let mut wanted_classes: HashMap<String, Vec<(&Cand, NativeRow)>> = HashMap::new();
    for c in pex_cands.iter().filter(|c| wins(c)) {
        if let Some(Facts::Pex {
            ok: true, natives, ..
        }) = pex.get(&(c.origin, c.folded.as_str()))
        {
            for n in natives {
                let l = n.name.to_ascii_lowercase();
                if !known.contains(&l) {
                    wanted_classes.entry(l).or_default().push((c, n.clone()));
                }
            }
        }
    }
    let mut wanted_sorted: Vec<&String> = wanted_classes.keys().collect();
    wanted_sorted.sort();
    let ck = fnv1a(
        wanted_sorted
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
            .as_bytes(),
    );
    let wanted: HashSet<Vec<u8>> = wanted_classes
        .keys()
        .map(|k| k.as_bytes().to_vec())
        .collect();

    // DLLs (a small pool: some are big).
    let dll_cands: Vec<&Cand> = winners
        .iter()
        .copied()
        .filter(|c| matches!(c.kind, Kind::PluginDll | Kind::OtherDll | Kind::PreloadDll))
        .collect();
    stats.dlls = dll_cands.len();
    progress(0.55, "DLL плагинов SKSE");
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .map_err(|e| AppError::new(format!("Не удалось запустить проверку: {e}")))?;
    let dlls: HashMap<(u32, &str), Facts> = pool.install(|| {
        dll_cands
            .par_iter()
            .filter_map(|c| {
                let valid = |f: &Facts| matches!(f, Facts::Dll { ck: k, .. } if *k == ck);
                let f = facts(
                    c,
                    &|p| read_capped(p, MAX_DLL).map(|d| dll_facts(&d, &wanted, ck)),
                    &valid,
                )?;
                Some(((c.origin, c.folded.as_str()), f))
            })
            .collect()
    });

    // Headers and small files.
    progress(0.7, "Анимации, меши и INI");
    let small: Vec<&Cand> = winners
        .iter()
        .copied()
        .filter(|c| {
            matches!(
                c.kind,
                Kind::Hkx
                    | Kind::ActorNif
                    | Kind::Distr(_)
                    | Kind::Osp
                    | Kind::EngineFixesToml
                    | Kind::FnisList
                    | Kind::BsGroup
                    | Kind::BsPreset
            ) || (c.kind == Kind::Patch && regen_stage::is_info_file(&c.folded))
        })
        .collect();
    stats.hkx = small.iter().filter(|c| c.kind == Kind::Hkx).count();
    stats.nif = small.iter().filter(|c| c.kind == Kind::ActorNif).count();
    stats.inis = small
        .iter()
        .filter(|c| matches!(c.kind, Kind::Distr(_)))
        .count();
    let small_done = AtomicUsize::new(0);
    let small_total = small.len().max(1);
    let small_facts: HashMap<(u32, &str, Kind), Facts> = small
        .par_iter()
        .filter_map(|c| {
            let make = |p: &Path| -> Option<Facts> {
                match c.kind {
                    Kind::Hkx => {
                        let head = assets::read_head(p).ok()?;
                        Some(Facts::Hkx {
                            kind: match assets::hkx_kind(&head, c.size) {
                                HkxKind::Se => 0,
                                HkxKind::Le => 1,
                                HkxKind::Xml => 2,
                                HkxKind::Empty => 3,
                                HkxKind::Other => 4,
                            },
                        })
                    }
                    Kind::ActorNif => {
                        let head = assets::read_prefix(p, assets::NIF_HEAD_BYTES).ok()?;
                        let info = assets::nif_info(&head);
                        Some(Facts::Nif {
                            kind: match info.kind {
                                NifKind::Se => 0,
                                NifKind::Le => 1,
                                NifKind::Other => 2,
                            },
                            strips: info.strips,
                            skinned: info.skinned,
                        })
                    }
                    Kind::Distr(k) => {
                        let d = read_capped(p, MAX_TEXT)?;
                        let r = distr::check(k, &d);
                        Some(Facts::Distr {
                            problems: r
                                .problems
                                .into_iter()
                                .map(|x| (x.line, x.level == Level::Error, x.reason))
                                .collect(),
                            plugins: r.plugins,
                        })
                    }
                    Kind::Osp => {
                        let d = read_capped(p, MAX_TEXT)?;
                        Some(regen_stage::osp_facts(&d))
                    }
                    Kind::FnisList | Kind::BsGroup | Kind::BsPreset | Kind::Patch => {
                        let d = read_capped(p, MAX_TEXT)?;
                        Some(regen_stage::text_facts(c.kind, &d))
                    }
                    Kind::EngineFixesToml => Some(Facts::Text {
                        text: String::from_utf8_lossy(&read_capped(p, MAX_TEXT)?).into_owned(),
                    }),
                    _ => None,
                }
            };
            let valid = |f: &Facts| {
                matches!(
                    (c.kind, f),
                    (Kind::Hkx, Facts::Hkx { .. })
                        | (Kind::ActorNif, Facts::Nif { .. })
                        | (Kind::Distr(_), Facts::Distr { .. })
                        | (Kind::Osp, Facts::Osp { .. })
                        | (Kind::EngineFixesToml, Facts::Text { .. })
                        | (Kind::FnisList, Facts::FnisList { .. })
                        | (Kind::Patch, Facts::Info { .. })
                        | (Kind::BsGroup, Facts::BsGroups { .. })
                        | (Kind::BsPreset, Facts::BsPresets { .. })
                )
            };
            let f = facts(c, &make, &valid)?;
            let n = small_done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(2048) {
                progress(
                    0.7 + 0.2 * n as f64 / small_total as f64,
                    &format!("Анимации, меши и INI: {n} из {small_total}"),
                );
            }
            Some(((c.origin, c.folded.as_str(), c.kind), f))
        })
        .collect();
    // «Автоперегенерация»: record facts of the active plugins (top groups, the WRLD group), for
    // the LOD tools and Synthesis; cached by stamp like every fact.
    let t_world = Instant::now();
    let active_plugins: HashSet<String> = input
        .plugins
        .plugins
        .iter()
        .filter(|p| p.active || p.force_loaded)
        .map(|p| fold_case(&p.name).into_owned())
        .collect();
    let primary: HashSet<String> = input
        .plugins
        .plugins
        .iter()
        .filter(|p| p.primary)
        .map(|p| fold_case(&p.name).into_owned())
        .collect();
    let plugin_cands: Vec<&Cand> = winners
        .iter()
        .copied()
        .filter(|c| c.kind == Kind::Plugin && active_plugins.contains(&c.folded))
        .collect();
    let world: HashMap<(u32, &str), Facts> = pool.install(|| {
        plugin_cands
            .par_iter()
            .filter_map(|c| {
                let walk = !primary.contains(&c.folded);
                let valid = |f: &Facts| matches!(f, Facts::World { .. });
                let f = facts(c, &|p| Some(regen_stage::world_facts(p, walk)), &valid)?;
                Some(((c.origin, c.folded.as_str()), f))
            })
            .collect()
    });
    stats.regen_world_ms = t_world.elapsed().as_millis() as u64;
    stats.read_ms = t_read.elapsed().as_millis() as u64;

    // 4. Checks.
    progress(0.9, "Сводка");
    let t_checks = Instant::now();
    let t_plan = Instant::now();
    let loaded_archives = loaded_archives(input);
    stats.archive_plan_ms = t_plan.elapsed().as_millis() as u64;
    let ctx = CheckCtx {
        input,
        origins: &origins,
        walked: &walked,
        all: &all,
        winners: &winners,
        pex: &pex,
        dlls: &dlls,
        small: &small_facts,
        skse_origin,
        loaded_archives: &loaded_archives,
    };
    let mut out = Vec::new();
    let mut archive_cache: Vec<(String, Entry)> = Vec::new();
    check_natives(
        &ctx,
        &wanted_classes,
        &cache,
        &mut archive_cache,
        &mut stats,
        &mut out,
    );
    check_runtime(&ctx, &mut out);
    check_address_library(&ctx, &mut out);
    check_skse_scripts(&ctx, &mut stats, &mut out);
    stats.archive_needs_dropped = check_requirements(&ctx, &mut out);
    check_distributions(&ctx, &mut out);
    check_assets(&ctx, &mut stats, &mut out);
    // «Автоперегенерация» (replaces the old check 10): the generators' inputs for the
    // evaluation; the issues `regen:<tool>` come from `crate::regen`.
    let t_regen = Instant::now();
    let snap = regen_stage::build(&ctx, &world, input);
    stats.regen_units = snap.pandora.patches.len() + snap.pandora.fnis.len() + snap.bodyslide.sets.len() + snap.plugins.len();
    stats.regen_ms = t_regen.elapsed().as_millis() as u64;
    if stats.regen_ms > regen_stage::BUDGET_MS {
        core.log(&format!(
            "regen: the stage took {} ms (budget {} ms){}",
            stats.regen_ms,
            regen_stage::BUDGET_MS,
            if snap.bodyslide.light { "; BodySlide sets hashed by their projects only" } else { "" }
        ));
    }
    core.regen_store_snapshot(snap);
    check_engine_fixes(&ctx, &mut out);
    check_long_paths(&ctx, &mut out);
    stats.checks_ms = t_checks.elapsed().as_millis() as u64;

    // Keep the cache: entries used now, the needs of the walked mods.
    let mut next = DiskCache {
        v: CACHE_VERSION,
        instance: inst_dir.display().to_string(),
        files: new_files.into_inner().unwrap_or_else(|p| p.into_inner()),
        mods: cache.mods.clone(),
    };
    for (k, e) in archive_cache {
        next.files.insert(k, e);
    }
    for w in &walked {
        if let Some((k, n)) = &w.needs_entry {
            next.mods.insert(k.clone(), n.clone());
        }
    }
    stats.cache_hits = hits.load(Ordering::Relaxed);
    stats.cache_misses = misses.load(Ordering::Relaxed);
    stats.bytes_read = bytes.load(Ordering::Relaxed);
    if (stats.cache_misses > 0 || stats.needs_computed > 0 || stats.archives_opened > 0)
        && let Err(e) = next.save(&input.data_dir, &inst_dir)
    {
        core.log(&format!("preflight cache not saved: {e}"));
    }
    *lock(&core.preflight.cache) = Some(next);
    stats.total_ms = t0.elapsed().as_millis() as u64;
    progress(1.0, "Готово");
    Ok((out, stats))
}

/// The game's own scripts (names of `scripts\*.pex` in the game's BSAs and loose in its Data)
/// and SKSE's, lower-case object names.
fn known_scripts(input: &ScanInput, all: &[&Cand], skse_origin: Option<u32>) -> HashSet<String> {
    let mut known = HashSet::new();
    if let Ok(rd) = std::fs::read_dir(&input.instance.game.data_dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if !n.ends_with(".bsa") {
                continue;
            }
            for p in files::bsa_paths(&e.path()).unwrap_or_default() {
                let l = p.to_lowercase().replace('/', "\\");
                if let Some(stem) = l
                    .strip_prefix("scripts\\")
                    .and_then(|s| s.strip_suffix(".pex"))
                    .filter(|s| !s.contains('\\'))
                {
                    known.insert(stem.to_string());
                }
            }
        }
    }
    for c in all.iter().filter(|c| c.kind == Kind::Pex) {
        if (c.origin == 0 || Some(c.origin) == skse_origin)
            && let Some(stem) = c
                .folded
                .strip_prefix("scripts\\")
                .and_then(|s| s.strip_suffix(".pex"))
        {
            known.insert(stem.to_string());
        }
    }
    known
}

/// The archives the game loads (the plan of «Виртуальный Data»: INI lists, then the archives of
/// the active plugins; the VFS winner of a name): `(index origin, folded name)`, BA2 left out.
fn loaded_archives(input: &ScanInput) -> HashSet<(u32, String)> {
    let names = crate::vdata::archives::ini_archive_names(input.ini_dir.as_deref());
    let mut active: Vec<&doryx_core::PluginEntry> = input.plugins.plugins.iter().filter(|p| p.active).collect();
    active.sort_by_key(|p| p.priority);
    let active: Vec<String> = active.iter().map(|p| p.name.clone()).collect();
    crate::vdata::archives::plan(&input.index, &names, &active)
        .loaded
        .into_iter()
        .filter(|a| !a.name.to_ascii_lowercase().ends_with(".ba2"))
        .map(|a| (a.origin, fold_case(&a.name).into_owned()))
        .collect()
}

struct CheckCtx<'a> {
    input: &'a ScanInput,
    origins: &'a [Origin],
    walked: &'a [WalkOut],
    all: &'a [&'a Cand],
    winners: &'a [&'a Cand],
    pex: &'a HashMap<(u32, &'a str), Facts>,
    dlls: &'a HashMap<(u32, &'a str), Facts>,
    small: &'a HashMap<(u32, &'a str, Kind), Facts>,
    skse_origin: Option<u32>,
    /// The archives the game loads: `(index origin, folded name)`.
    loaded_archives: &'a HashSet<(u32, String)>,
}

impl CheckCtx<'_> {
    fn origin_name(&self, oid: u32) -> &str {
        &self.origins[oid as usize].name
    }

    /// The mod name for items (`None` for the game's Data).
    fn mod_of(&self, oid: u32) -> Option<&str> {
        let o = &self.origins[oid as usize];
        (o.kind != OriginKind::GameData).then_some(o.name.as_str())
    }

    fn physical(&self, c: &Cand) -> PathBuf {
        self.origins[c.origin as usize].path.join(&c.rel)
    }

    fn mod_input(&self, name: &str) -> Option<&ModInput> {
        self.input.mods.iter().find(|m| eq_fold(&m.name, name))
    }

    fn runtime(&self) -> Option<Runtime> {
        let game = skse_pe::pack_text(self.input.game_version.as_deref()?)?;
        let al_file =
            doryx_insight::buildview::address_library_file(self.input.game_version.as_deref()?)?;
        let address_library = self
            .input
            .index
            .winner(&format!("skse\\plugins\\{al_file}"))
            .is_some();
        Some(Runtime {
            game,
            skse: self.skse_version(),
            address_library,
        })
    }

    /// The installed SKSE version (packed): the file version of `skse64_<runtime>.dll`, else
    /// what the newest `skse64.log` says for this runtime.
    fn skse_version(&self) -> Option<u32> {
        let dll = super::skse_dll_for(self.input.game_version.as_deref()?)?;
        let mut dirs: Vec<PathBuf> = self
            .input
            .roots
            .iter()
            .rev()
            .map(|(_, r)| r.clone())
            .collect();
        dirs.push(self.input.instance.game.path.clone());
        for d in dirs {
            let p = d.join(&dll);
            if p.is_file()
                && let Some(v) =
                    crate::runtime::file_version(&p).and_then(|v| skse_pe::pack_text(&v))
                && v >> 24 >= 2
            {
                return Some(v);
            }
        }
        let (log, _) = self.skse_log()?;
        let game = skse_pe::pack_text(self.input.game_version.as_deref()?)?;
        (log.runtime == Some(game))
            .then(|| log.skse_version.as_deref().and_then(skse_pe::pack_text))
            .flatten()
    }

    /// The newest `skse64.log` and its modification time.
    fn skse_log(&self) -> Option<(doryx_insight::skselog::SkseLog, u64)> {
        let p = self
            .input
            .my_games
            .as_ref()?
            .join("SKSE")
            .join("skse64.log");
        let meta = std::fs::metadata(&p).ok()?;
        let text = std::fs::read(&p).ok()?;
        Some((
            doryx_insight::skselog::parse(&String::from_utf8_lossy(&text)),
            nanos(meta.modified()),
        ))
    }
}

/// A skeleton, behaviour or character file (`skeleton*.hkx`, `behaviors*\`, `characters*\`,
/// `character assets*\`): the engine needs its contents, an empty one breaks the actor.
fn is_core_hkx(folded: &str) -> bool {
    let parts: Vec<&str> = folded.split('\\').collect();
    let name = parts.last().copied().unwrap_or("");
    name.starts_with("skeleton")
        || parts[..parts.len().saturating_sub(1)].iter().any(|p| {
            p.starts_with("behaviors")
                || p.starts_with("characters")
                || p.starts_with("character assets")
        })
}

/// File name of a relative path.
fn file_name(rel: &str) -> &str {
    rel.rsplit('\\').next().unwrap_or(rel)
}

/// Resolves `meta.ini` `installationFile` against the downloads folder.
fn archive_path(inst: &Instance, file: &str) -> PathBuf {
    let f = file.replace('/', "\\");
    let p = Path::new(&f);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        inst.paths.downloads.join(p)
    }
}

/// Check 1: the Papyrus side of a DLL without the DLL.
///
/// * Scripts whose object looks like a DLL's API (at least half of its functions are global
///   natives, see `NativeRow::is_dll_api`) and is not a game or SKSE script, while no DLL of the
///   build carries the object's name (CommonLib registers natives under it).
/// * Debug symbols (`X.pdb`) of a DLL left in a folder with no DLL at all (S.L.A.C.K.: only the
///   `.pdb` and `.ini` stayed).
/// * DLLs the mod's own archive (downloads, `meta.ini` `installationFile`) puts into
///   `SKSE\Plugins` / `DLLPlugins` that its folder lacks.
///
/// Error when the mod has no DLL at all and something needs one (other scripts call the
/// object, or files of the DLL stayed); a mod whose own DLL lacks the object (scripts and DLL of
/// different versions) or whose API nobody calls is a warning.
fn check_natives(
    ctx: &CheckCtx,
    wanted: &HashMap<String, Vec<(&Cand, NativeRow)>>,
    cache: &DiskCache,
    archive_cache: &mut Vec<(String, Entry)>,
    stats: &mut ScanStats,
    out: &mut Vec<Check>,
) {
    // Class names some DLL provides.
    let mut provided: HashSet<&str> = HashSet::new();
    for f in ctx.dlls.values() {
        if let Facts::Dll { classes, .. } = f {
            provided.extend(classes.iter().map(String::as_str));
        }
    }
    // Who refers to a class (winning scripts other than the class itself).
    let mut users: HashMap<&str, usize> = HashMap::new();
    for ((oid, folded), f) in ctx.pex.iter() {
        let Facts::Pex { types, .. } = f else {
            continue;
        };
        if ctx.input.index.winner(folded) != Some(*oid) {
            continue;
        }
        let own = folded
            .strip_prefix("scripts\\")
            .and_then(|s| s.strip_suffix(".pex"))
            .unwrap_or("");
        for t in types {
            if t != own && wanted.contains_key(t.as_str()) {
                *users.entry(t.as_str()).or_default() += 1;
            }
        }
    }
    // Folders (origin, dir) with a DLL, and the mods that have any SKSE / preloader DLL.
    let dll_dirs: HashSet<(u32, String)> = ctx
        .all
        .iter()
        .filter(|c| matches!(c.kind, Kind::PluginDll | Kind::PreloadDll))
        .map(|c| (c.origin, parent_dir(&c.folded)))
        .collect();
    let has_dll: HashSet<u32> = dll_dirs.iter().map(|(o, _)| *o).collect();

    struct ModFinding {
        items: Vec<PreflightItem>,
        classes: Vec<String>,
        /// Something certainly needs the missing DLL.
        hard: bool,
        /// The mod ships its own DLL (that lacks the classes).
        own_dll: bool,
    }
    let mut per_mod: HashMap<String, ModFinding> = HashMap::new();
    let mut names: Vec<&String> = wanted.keys().collect();
    names.sort();
    for class in names {
        if provided.contains(class.as_str()) {
            continue;
        }
        for (c, n) in &wanted[class] {
            if !n.is_dll_api() {
                stats.natives_other_missing += 1;
                continue;
            }
            stats.natives_api_missing += 1;
            let Some(m) = ctx.mod_of(c.origin) else {
                continue;
            };
            let used = users.get(class.as_str()).copied().unwrap_or(0);
            let own_dll = has_dll.contains(&c.origin);
            let e = per_mod.entry(m.to_string()).or_insert_with(|| ModFinding {
                items: Vec::new(),
                classes: Vec::new(),
                hard: false,
                own_dll,
            });
            let mut note = format!(
                "скрипт ждёт {} из DLL мода, но ни одна DLL их не даёт",
                crate::ru::count(n.natives, ["функцию", "функции", "функций"]),
            );
            if used > 0 {
                note.push_str(&format!(
                    "; его вызывают другие скрипты ({used}), и эти вызовы не сработают"
                ));
            }
            note.push_str(&format!(
                " ({}: {})",
                n.name,
                n.names
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            e.items.push(item(
                c.rel.clone(),
                Some(m),
                Some(&ctx.physical(c)),
                Some(note),
            ));
            e.classes.push(n.name.clone());
            e.hard |= used > 0 && !own_dll;
        }
    }
    // Debug symbols left without their DLL.
    for c in ctx.all.iter().filter(|c| c.kind == Kind::Pdb) {
        let Some(m) = ctx.mod_of(c.origin) else {
            continue;
        };
        if ctx.origins[c.origin as usize].kind != OriginKind::Mod
            || dll_dirs.contains(&(c.origin, parent_dir(&c.folded)))
        {
            continue;
        }
        let dll = format!("{}.dll", c.folded.trim_end_matches(".pdb"));
        if ctx.input.index.winner(&dll).is_some() {
            continue;
        }
        let shown = format!("{}.dll", &c.rel[..c.rel.len() - 4]);
        let e = per_mod.entry(m.to_string()).or_insert_with(|| ModFinding {
            items: Vec::new(),
            classes: Vec::new(),
            hard: false,
            own_dll: false,
        });
        e.items.push(item(
            shown,
            Some(m),
            None,
            Some(format!(
                "в папке мода остался файл отладки {} от этой DLL, а самой DLL нет",
                file_name(&c.rel)
            )),
        ));
        e.hard = true;
    }
    // Mods with plugin configs but no DLL: candidates for the archive comparison.
    let mut config_only: HashSet<String> = HashSet::new();
    for c in ctx.all.iter().filter(|c| c.kind == Kind::PluginConfig) {
        if ctx.origins[c.origin as usize].kind == OriginKind::Mod
            && !dll_dirs.contains(&(c.origin, parent_dir(&c.folded)))
        {
            config_only.insert(ctx.origin_name(c.origin).to_string());
        }
    }
    // The mod's own archive: which DLLs should be there.
    let mut candidates: Vec<String> = per_mod.keys().cloned().collect();
    candidates.extend(config_only.iter().cloned());
    candidates.sort();
    candidates.dedup();
    let mut fixes: HashMap<String, FixPlan> = HashMap::new();
    let mut archive_notes: HashMap<String, String> = HashMap::new();
    for m in &candidates {
        let Some(mi) = ctx.mod_input(m) else { continue };
        let (Some(dir), Some(file)) = (&mi.path, &mi.installation_file) else {
            continue;
        };
        let arch = archive_path(&ctx.input.instance, file);
        let Ok(meta) = std::fs::metadata(&arch) else {
            if per_mod.contains_key(m) {
                archive_notes.insert(
                    m.clone(),
                    format!(
                        " Архива мода ({}) в папке загрузок нет.",
                        arch.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ),
                );
            }
            continue;
        };
        let key = fold_case(&arch.display().to_string()).into_owned();
        let (size, mtime) = (meta.len(), nanos(meta.modified()));
        let f = match cache
            .files
            .get(&key)
            .filter(|e| e.s == size && e.t == mtime && matches!(e.f, Facts::Archive { .. }))
        {
            Some(e) => Some(e.f.clone()),
            None => {
                stats.archives_opened += 1;
                archive_facts(&arch)
            }
        };
        let Some(Facts::Archive { fomod, dlls }) = f else {
            continue;
        };
        archive_cache.push((
            key,
            Entry {
                s: size,
                t: mtime,
                f: Facts::Archive {
                    fomod,
                    dlls: dlls.clone(),
                },
            },
        ));
        if dlls.is_empty() {
            continue;
        }
        // Several archive files for one place (variants): ambiguous, no fix.
        let mut by_rel: HashMap<String, Vec<&(String, String)>> = HashMap::new();
        for d in &dlls {
            by_rel.entry(d.1.to_lowercase()).or_default().push(d);
        }
        let missing: Vec<&(String, String)> = by_rel
            .values()
            .filter(|v| v.len() == 1)
            .map(|v| v[0])
            .filter(|(_, rel)| {
                let p = dir.join(rel.replace('/', "\\"));
                !p.exists() && !PathBuf::from(format!("{}.mohidden", p.display())).exists()
            })
            .collect();
        let has_any_dll = dlls
            .iter()
            .any(|(_, rel)| dir.join(rel.replace('/', "\\")).exists());
        if fomod {
            // Which options were chosen is unknown: only a mod with no DLL at all is evidence.
            if !has_any_dll && per_mod.contains_key(m) {
                archive_notes.insert(
                    m.clone(),
                    " В архиве мода (установщик FOMOD) есть DLL — переустановите мод.".into(),
                );
            }
            continue;
        }
        if missing.is_empty() {
            continue;
        }
        let e = per_mod.entry(m.clone()).or_insert_with(|| ModFinding {
            items: Vec::new(),
            classes: Vec::new(),
            hard: false,
            own_dll: false,
        });
        for (a, rel) in &missing {
            let shown = rel.replace('/', "\\");
            if !e.items.iter().any(|i| eq_fold(&i.label, &shown)) {
                e.items.push(item(
                    shown,
                    Some(m),
                    None,
                    Some(format!("есть в архиве мода ({a}), а в папке мода нет")),
                ));
            }
        }
        e.hard = true;
        fixes.insert(
            m.clone(),
            FixPlan::RestoreFromArchive {
                mod_name: m.clone(),
                mod_dir: dir.clone(),
                archive: arch.clone(),
                files: missing
                    .iter()
                    .map(|(a, r)| (a.clone(), r.clone()))
                    .collect(),
            },
        );
    }
    let mut mods: Vec<&String> = per_mod.keys().collect();
    mods.sort();
    for m in mods {
        let f = &per_mod[m];
        let mut classes = f.classes.clone();
        classes.sort();
        classes.dedup();
        let (title, mut detail) = if f.own_dll && !fixes.contains_key(m) {
            (
                format!("DLL мода «{m}» не подходит к его скриптам"),
                format!(
                    "Скрипты мода «{m}» ждут функций, которых его DLL не даёт: похоже, скрипты \
                     и DLL от разных версий мода. Эти функции не сработают, а в журнале Papyrus \
                     будут ошибки. Переустановите мод целиком одной версией (скрипты: {}).",
                    examples(&classes, ", ")
                ),
            )
        } else {
            let mut d = format!(
                "У мода «{m}» пропала его DLL (плагин SKSE): скрипты мода ждут от неё функций \
                 или в папке остались другие её файлы, а самой DLL нет. Мод не работает, его \
                 скрипты пишут ошибки в журнал Papyrus."
            );
            if !classes.is_empty() {
                d.push_str(&format!(
                    " Скрипты, которым не хватает DLL: {}.",
                    examples(&classes, ", ")
                ));
            }
            (format!("Нет DLL мода «{m}»"), d)
        };
        if let Some(n) = archive_notes.get(m) {
            detail.push_str(n);
        }
        let severity = if f.hard { "error" } else { "warning" };
        let mut check = Check::new(
            format!("{}:{m}", ids::SKSE_DLL_MISSING),
            category::SKSE,
            severity,
            title,
            String::new(),
        )
        .items(f.items.clone());
        if let Some(plan) = fixes.remove(m) {
            detail.push_str(" Исправление извлечёт недостающие файлы из архива мода в загрузках.");
            check = check.fix("Восстановить из архива", risk::CHANGES_FILES, plan);
        } else if !f.own_dll {
            detail.push_str(" Переустановите мод или выключите его.");
        }
        check.issue.detail = detail;
        out.push(check);
    }
}

fn parent_dir(folded: &str) -> String {
    folded.rsplit_once('\\').map_or("", |(d, _)| d).to_string()
}

/// Russian for an `skse64.log` status.
fn log_status_ru(status: &str) -> String {
    let s = status.to_ascii_lowercase();
    let what = if s.contains("no version data") {
        "DLL сделана для старой Skyrim 1.5.97"
    } else if s.contains("incompatible with current version of the game")
        || s.contains("incompatible with current runtime")
    {
        "DLL сделана для другой версии игры"
    } else if s.contains("address library needs to be updated") {
        "не нашлась Address Library для этой версии игры"
    } else if s.contains("requires newer script extender") {
        "нужен SKSE новее установленного"
    } else if s.contains("couldn't load plugin") {
        "Windows не смогла её загрузить — обычно не хватает другой DLL, без которой она не \
         работает"
    } else if s.contains("reported as incompatible") {
        "плагин сам отказался работать с этой версией игры"
    } else if s.contains("le plugin") {
        "это DLL для старой 32-битной Skyrim LE"
    } else if s.contains("must be recompiled") {
        "DLL сделана для старой Address Library"
    } else if s.contains("fatal error") {
        "плагин упал при загрузке"
    } else {
        "SKSE её не загрузил"
    };
    format!("при последнем запуске SKSE её не загрузил: {what} (skse64.log: «{status}»)")
}

/// Check 2: SKSE plugin DLLs that SKSE refuses on this game version.
fn check_runtime(ctx: &CheckCtx, out: &mut Vec<Check>) {
    let Some(rt) = ctx.runtime() else { return };
    let log = ctx.skse_log();
    let mut items = Vec::new();
    for c in ctx.winners.iter().filter(|c| c.kind == Kind::PluginDll) {
        let Some(f) = ctx.dlls.get(&(c.origin, c.folded.as_str())) else {
            continue;
        };
        let Some((pe, _)) = pe_of(f) else { continue };
        if !pe.is_skse_plugin() {
            continue;
        }
        let name = file_name(&c.rel);
        let fresh_log = log.as_ref().and_then(|(l, t)| {
            (*t > c.mtime.max(c.ctime))
                .then(|| l.status(name))
                .flatten()
        });
        // A missing Address Library is reported once, by check 3.
        let verdict = skse_pe::load_verdict(
            &pe,
            &Runtime {
                address_library: true,
                ..rt
            },
        );
        let note = match (verdict, fresh_log) {
            (Some(_), Some(st)) if !st.failed() => continue, // the log says it loaded
            (Some(r), Some(st)) => format!(
                "{}; журнал SKSE это подтверждает (skse64.log: «{}»)",
                r.text, st.status
            ),
            (Some(r), None) => r.text,
            (None, Some(st)) if st.failed() => log_status_ru(&st.status),
            (None, _) => continue,
        };
        items.push(item(
            name,
            ctx.mod_of(c.origin),
            Some(&ctx.physical(c)),
            Some(note),
        ));
    }
    if items.is_empty() {
        return;
    }
    let names: Vec<String> = items.iter().map(|i| i.label.clone()).collect();
    out.push(
        Check::new(
            ids::SKSE_DLL_RUNTIME,
            category::SKSE,
            "error",
            format!(
                "{} не для вашей версии игры",
                crate::ru::count(
                    items.len(),
                    ["плагин SKSE", "плагина SKSE", "плагинов SKSE"]
                )
            ),
            format!(
                "SKSE не загрузит эти DLL на вашей Skyrim {}: {}. Моды, которым они нужны, не \
                 работают. Обновите эти моды до версии для вашей игры или выключите их (старая \
                 копия для Skyrim 1.5.97 часто лежит в отдельном моде рядом с новой).",
                skse_pe::unpack(rt.game),
                examples(&names, ", ")
            ),
        )
        .items(items),
    );
}

/// Check 3: Address Library and Crash Logger.
fn check_address_library(ctx: &CheckCtx, out: &mut Vec<Check>) {
    let ix = &ctx.input.index;
    if let Some(version) = ctx.input.game_version.as_deref()
        && let Some(file) = doryx_insight::buildview::address_library_file(version)
        && ix.winner(&format!("skse\\plugins\\{file}")).is_none()
    {
        let mut items = Vec::new();
        for c in ctx.winners.iter().filter(|c| c.kind == Kind::PluginDll) {
            if let Some((pe, al)) = ctx.dlls.get(&(c.origin, c.folded.as_str())).and_then(pe_of) {
                let flag = pe
                    .version
                    .as_ref()
                    .is_some_and(|v| v.independence & skse_pe::INDEPENDENT_ADDRESS_LIBRARY != 0);
                if pe.is_skse_plugin() && (al || flag) {
                    items.push(item(file_name(&c.rel), ctx.mod_of(c.origin), None, None));
                }
            }
        }
        if !items.is_empty() {
            let names: Vec<String> = items.iter().map(|i| i.label.clone()).collect();
            out.push(
                Check::new(
                    ids::ADDRESS_LIBRARY,
                    category::GAME,
                    "error",
                    "Нет Address Library для этой версии игры",
                    format!(
                        "Плагинам SKSE ({}) нужна база адресов SKSE\\Plugins\\{file}, а её нет в \
                         сборке: SKSE их не загрузит. Установите «Address Library for SKSE \
                         Plugins» для игры {version} (стартовый пакет: \
                         https://www.nexusmods.com/skyrimspecialedition/mods/32444).",
                        examples(&names, ", ")
                    ),
                )
                .items(items),
            );
        }
    }
    let has_crash_logger = ix.winner("skse\\plugins\\crashlogger.dll").is_some();
    let has_skse = ctx.skse_origin.is_some();
    if has_skse && !has_crash_logger {
        out.push(Check::new(
            ids::CRASH_LOGGER,
            category::GAME,
            "info",
            "Не установлен Crash Logger",
            "Без Crash Logger SSE AE VR игра не пишет журналы вылетов (crash-*.log), и разбор \
             вылетов в DXMod не сможет назвать виновника. Его можно поставить из стартового пакета.",
        ));
    }
}

/// Check 4: SKSE's own scripts overridden by older copies in mods placed after SKSE.
fn check_skse_scripts(ctx: &CheckCtx, stats: &mut ScanStats, out: &mut Vec<Check>) {
    let Some(skse) = ctx.skse_origin else { return };
    let mut items = Vec::new();
    let mut hide: Vec<PathBuf> = Vec::new();
    let mut mods: Vec<String> = Vec::new();
    for c in ctx
        .all
        .iter()
        .filter(|c| c.kind == Kind::Pex && c.origin == skse)
    {
        let Some(Facts::Pex {
            ok: true,
            natives: sn,
            compiled: sc,
            hash: sh,
            ..
        }) = ctx.pex.get(&(skse, c.folded.as_str()))
        else {
            continue;
        };
        let Some(providers) = ctx.input.index.providers(&c.folded) else {
            continue;
        };
        let Some(&winner) = providers.last() else {
            continue;
        };
        if winner == skse {
            continue;
        }
        stats.skse_scripts_overridden += 1;
        let skse_natives: usize = sn.iter().map(|n| n.natives).sum();
        let copy = |oid: u32| ctx.pex.get(&(oid, c.folded.as_str()));
        let Some(Facts::Pex {
            ok: true,
            natives: wn,
            compiled: wc,
            hash: wh,
            ..
        }) = copy(winner)
        else {
            continue;
        };
        if wh == sh {
            stats.skse_scripts_identical += 1;
            continue;
        }
        let win_natives: usize = wn.iter().map(|n| n.natives).sum();
        let older = *wc < *sc;
        let fewer = win_natives < skse_natives;
        if !older && !fewer {
            continue;
        }
        let date = |t: u64| when(t.saturating_mul(1_000_000_000));
        let mut note = format!(
            "копия скомпилирована {} (у SKSE — {})",
            date(*wc),
            date(*sc)
        );
        if fewer {
            note.push_str(&format!(
                ", функций SKSE в ней {win_natives} из {skse_natives}"
            ));
        }
        let wm = ctx.origin_name(winner).to_string();
        items.push(item(c.rel.clone(), Some(&wm), None, Some(note)));
        if !mods.contains(&wm) {
            mods.push(wm);
        }
        // Hide every differing copy above SKSE in a mod (or overwrite).
        let pos = providers.iter().position(|&o| o == skse).unwrap_or(0);
        for &o in &providers[pos + 1..] {
            if ctx.origins[o as usize].kind == OriginKind::GameData {
                continue;
            }
            if let Some(Facts::Pex { hash, .. }) = copy(o)
                && hash != sh
            {
                hide.push(ctx.origins[o as usize].path.join(&c.rel));
            }
        }
    }
    if items.is_empty() {
        return;
    }
    hide.sort();
    hide.dedup();
    out.push(
        Check::new(
            ids::SKSE_SCRIPTS_OVERRIDDEN,
            category::SKSE,
            "warning",
            "Скрипты SKSE перекрыты старыми копиями",
            format!(
                "Моды ниже SKSE в списке ({}) несут свои старые копии скриптов SKSE и перекрывают \
                 их: функции SKSE в этих скриптах перестают работать, моды, которые их зовут, \
                 ломаются. Исправление скроет устаревшие копии так, как это делает MO2 (файлы \
                 переименуются в .mohidden, ничего не удаляется), и снова будут работать скрипты \
                 SKSE.",
                examples(&mods, ", ")
            ),
        )
        .items(items)
        .fix(
            "Скрыть устаревшие копии",
            risk::CHANGES_FILES,
            FixPlan::HideFiles(hide),
        ),
    );
}

/// Check 5: frameworks enabled mods need: missing, or only in a disabled mod.
/// Returns the needs dropped because only archives the profile does not load bring them.
fn check_requirements(ctx: &CheckCtx, out: &mut Vec<Check>) -> usize {
    let build = &ctx.input.build;
    let mut dropped = 0usize;
    let mut missing: Vec<PreflightItem> = Vec::new();
    let mut missing_fw: Vec<String> = Vec::new();
    let mut soft: Vec<PreflightItem> = Vec::new();
    let mut soft_fw: Vec<String> = Vec::new();
    let mut disabled: HashMap<String, (Vec<PreflightItem>, Vec<String>)> = HashMap::new();
    for (oid, w) in ctx.walked.iter().enumerate() {
        let o = &ctx.origins[oid];
        if o.kind != OriginKind::Mod {
            continue;
        }
        let Some(needs) = &w.needs else { continue };
        for (id, name, reason, optional, archives) in needs {
            if *optional {
                continue;
            }
            // Only scripts inside archives bring it: they count when the game loads one of them.
            if !archives.is_empty()
                && !archives
                    .iter()
                    .any(|a| ctx.loaded_archives.contains(&(oid as u32, fold_case(a).into_owned())))
            {
                dropped += 1;
                continue;
            }
            let Some((status, provider)) = doryx_insight::framework_status(id, build) else {
                continue;
            };
            match status {
                ReqStatus::Missing => {
                    // Only script references (doryx-insight's reason has one part, «скрипты
                    // используют ...»): the mod still loads, its calls to the framework fail.
                    let scripts_only =
                        reason.starts_with("скрипты используют") && !reason.contains("; ");
                    let (list, fws) = if scripts_only {
                        (&mut soft, &mut soft_fw)
                    } else {
                        (&mut missing, &mut missing_fw)
                    };
                    list.push(item(
                        name.clone(),
                        Some(&o.name),
                        None,
                        Some(format!("нужен моду «{}»: {reason}", o.name)),
                    ));
                    if !fws.contains(name) {
                        fws.push(name.clone());
                    }
                }
                ReqStatus::Disabled => {
                    let Some(p) = provider else { continue };
                    let e = disabled.entry(p.clone()).or_default();
                    e.0.push(item(
                        o.name.clone(),
                        Some(&o.name),
                        None,
                        Some(format!("нужен {name}: {reason}")),
                    ));
                    if !e.1.contains(name) {
                        e.1.push(name.clone());
                    }
                }
                _ => {}
            }
        }
    }
    if !missing.is_empty() {
        let urls: Vec<String> = missing_fw
            .iter()
            .filter_map(|n| {
                doryx_insight::data::frameworks()
                    .iter()
                    .find(|f| &f.name == n)
                    .and_then(|f| f.url.as_ref().map(|u| format!("{n}: {u}")))
            })
            .collect();
        let mut detail = format!(
            "Включённым модам нужны фреймворки, которых нет в сборке: {}. Без них эти моды не \
             работают или вызывают ошибки.",
            examples(&missing_fw, ", ")
        );
        if !urls.is_empty() {
            detail.push_str(&format!(" Где взять: {}.", urls.join("; ")));
        }
        out.push(
            Check::new(
                ids::REQUIREMENTS_MISSING,
                category::REQUIREMENTS,
                "error",
                format!("Не хватает фреймворков: {}", examples(&missing_fw, ", ")),
                detail,
            )
            .items(missing),
        );
    }
    if !soft.is_empty() {
        out.push(
            Check::new(
                ids::REQUIREMENTS_SCRIPTS,
                category::REQUIREMENTS,
                "warning",
                format!(
                    "Скрипты ссылаются на отсутствующие фреймворки: {}",
                    examples(&soft_fw, ", ")
                ),
                format!(
                    "Скрипты включённых модов используют {}, а их нет в сборке. Сам мод \
                     загрузится, но эти вызовы не сработают, а в журнале Papyrus будут ошибки \
                     («Cannot open store for class»). Часто это необязательная поддержка другого \
                     фреймворка — тогда ничего делать не нужно.",
                    examples(&soft_fw, ", ")
                ),
            )
            .items(soft),
        );
    }
    let mut providers: Vec<&String> = disabled.keys().collect();
    providers.sort();
    for p in providers {
        let (items, fws) = &disabled[p];
        out.push(
            Check::new(
                format!("{}:{p}", ids::REQUIREMENTS_DISABLED),
                category::REQUIREMENTS,
                "error",
                format!("{} есть только в выключенном моде «{p}»", fws.join(", ")),
                format!(
                    "Его используют включённые моды ({}). Исправление включит мод «{p}» (с \
                     резервной копией профиля).",
                    items.len()
                ),
            )
            .items(items.clone())
            .fix(
                format!("Включить мод «{p}»"),
                risk::SAFE,
                FixPlan::EnableMods(vec![p.clone()]),
            ),
        );
    }
    dropped
}

/// Check 7: SPID / KID / BOS INIs.
fn check_distributions(ctx: &CheckCtx, out: &mut Vec<Check>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut plugins = Vec::new();
    let mut error_files = Vec::new();
    let mut warn_files = Vec::new();
    let active = |name: &str| {
        ctx.input
            .plugins
            .find(name)
            .is_some_and(|p| p.active || p.force_loaded)
    };
    let mut cands: Vec<&&Cand> = ctx
        .winners
        .iter()
        .filter(|c| matches!(c.kind, Kind::Distr(_)))
        .collect();
    cands.sort_by(|a, b| a.folded.cmp(&b.folded));
    for c in cands {
        let Some(Facts::Distr {
            problems,
            plugins: refs,
        }) = ctx.small.get(&(c.origin, c.folded.as_str(), c.kind))
        else {
            continue;
        };
        let Kind::Distr(kind) = c.kind else { continue };
        let path = ctx.physical(c);
        for (line, is_error, reason) in problems {
            let it = item(
                c.rel.clone(),
                ctx.mod_of(c.origin),
                Some(&path),
                Some(format!("{}, строка {line}: {reason}", kind.name())),
            );
            if *is_error {
                errors.push(it);
                if !error_files.contains(&c.rel) {
                    error_files.push(c.rel.clone());
                }
            } else {
                warnings.push(it);
                if !warn_files.contains(&c.rel) {
                    warn_files.push(c.rel.clone());
                }
            }
        }
        let mut seen: HashSet<String> = HashSet::new();
        for (line, p) in refs {
            if active(p) || !seen.insert(p.to_lowercase()) {
                continue;
            }
            let state = if ctx.input.plugins.find(p).is_some() {
                "выключен"
            } else {
                "отсутствует"
            };
            plugins.push(item(
                p.clone(),
                ctx.mod_of(c.origin),
                Some(&path),
                Some(format!(
                    "{} ({}), строка {line}: плагин {state}",
                    c.rel,
                    kind.name()
                )),
            ));
        }
    }
    if !errors.is_empty() {
        out.push(
            Check::new(
                ids::DISTR_ERRORS,
                category::DISTRIBUTIONS,
                "error",
                format!(
                    "Ошибки в INI раздачи: {} в {}",
                    crate::ru::count(errors.len(), ["строка", "строки", "строк"]),
                    crate::ru::count(error_files.len(), ["файле", "файлах", "файлах"])
                ),
                format!(
                    "SPID / KID / BOS не могут разобрать эти строки и пропускают их целиком: то, \
                     что они раздают (одежда, заклинания, ключевые слова, замены), до NPC и \
                     предметов не дойдёт. Файлы: {}. Лучше всего вернуть оригинальный файл из \
                     архива мода; номер строки и причина — в списке.",
                    examples(&error_files, ", ")
                ),
            )
            .items(errors),
        );
    }
    if !warnings.is_empty() {
        out.push(
            Check::new(
                ids::DISTR_WARNINGS,
                category::DISTRIBUTIONS,
                "warning",
                format!(
                    "Подозрительные строки в INI раздачи: {}",
                    crate::ru::count(warnings.len(), ["строка", "строки", "строк"])
                ),
                format!(
                    "Эти строки читаются, но часть их не сработает (неизвестный признак, \
                     недопустимый символ в ID, строка без «=» или ниже раздела, который SPID не \
                     читает). Файлы: {}.",
                    examples(&warn_files, ", ")
                ),
            )
            .items(warnings),
        );
    }
    if !plugins.is_empty() {
        out.push(
            Check::new(
                ids::DISTR_PLUGINS,
                category::DISTRIBUTIONS,
                "info",
                "INI раздачи ссылаются на невключённые плагины",
                "Это не ошибка: строки для отсутствующих плагинов SPID / KID / BOS просто \
                 пропускают. Список — чтобы знать, какая часть раздачи не работает.",
            )
            .items(plugins),
        );
    }
}

/// Checks 8 and 9: LE / XML / empty animations; LE actor meshes that Skyrim SE cannot draw
/// (`NiTriStrips`). Other LE meshes are only counted: most of them load fine in SE.
fn check_assets(ctx: &CheckCtx, stats: &mut ScanStats, out: &mut Vec<Check>) {
    let mut le = Vec::new();
    let mut empty = Vec::new();
    let mut empty_core = Vec::new();
    let mut nif = Vec::new();
    let mut sorted: Vec<&&Cand> = ctx
        .winners
        .iter()
        .filter(|c| matches!(c.kind, Kind::Hkx | Kind::ActorNif))
        .collect();
    sorted.sort_by(|a, b| a.folded.cmp(&b.folded));
    for c in sorted {
        match ctx.small.get(&(c.origin, c.folded.as_str(), c.kind)) {
            Some(Facts::Hkx { kind: 1 }) => le.push(item(
                c.rel.clone(),
                ctx.mod_of(c.origin),
                Some(&ctx.physical(c)),
                Some("32-битный файл Havok из Skyrim LE".into()),
            )),
            Some(Facts::Hkx { kind: 2 }) => le.push(item(
                c.rel.clone(),
                ctx.mod_of(c.origin),
                Some(&ctx.physical(c)),
                Some("файл в формате XML, игра его не читает".into()),
            )),
            Some(Facts::Hkx { kind: 3 }) => {
                if is_core_hkx(&c.folded) {
                    empty_core.push(item(
                        c.rel.clone(),
                        ctx.mod_of(c.origin),
                        Some(&ctx.physical(c)),
                        Some(
                            "пустой файл (0 байт) на месте скелета или файла поведения: персонаж \
                             застынет или игра вылетит при его загрузке"
                                .into(),
                        ),
                    ))
                } else {
                    empty.push(item(
                        c.rel.clone(),
                        ctx.mod_of(c.origin),
                        Some(&ctx.physical(c)),
                        Some("пустой файл (0 байт) — заглушка анимации".into()),
                    ))
                }
            }
            Some(Facts::Nif {
                kind: 1,
                strips,
                skinned,
            }) => {
                stats.le_actor_nifs += 1;
                stats.le_actor_nifs_strips += usize::from(*strips);
                stats.le_actor_nifs_skinned += usize::from(*skinned);
                if *strips {
                    nif.push(item(
                        c.rel.clone(),
                        ctx.mod_of(c.origin),
                        Some(&ctx.physical(c)),
                        Some(
                            "модель из Skyrim LE, которую Skyrim SE не рисует — вещь будет \
                             невидимой (NiTriStrips)"
                                .into(),
                        ),
                    ));
                }
            }
            _ => {}
        }
    }
    let mods_of = |v: &[PreflightItem]| -> Vec<String> {
        let mut m: Vec<String> = v.iter().filter_map(|i| i.mod_name.clone()).collect();
        m.sort();
        m.dedup();
        m
    };
    if !le.is_empty() {
        out.push(
            Check::new(
                ids::ANIMATIONS_LE,
                category::ANIMATIONS,
                "warning",
                format!(
                    "{} в формате Skyrim LE или XML",
                    crate::ru::count(le.len(), ["анимация", "анимации", "анимаций"])
                ),
                format!(
                    "Skyrim SE читает только 64-битные файлы Havok. Эти анимации не проиграются \
                     (персонаж застынет в T-позе), а поведенческие файлы могут привести к вылету. \
                     Моды: {}. Конвертируйте их в SE (Cathedral Assets Optimizer или hkxcmd) или \
                     замените SE-версией мода.",
                    examples(&mods_of(&le), ", ")
                ),
            )
            .items(le),
        );
    }
    if !empty_core.is_empty() {
        out.push(
            Check::new(
                ids::ANIMATIONS_EMPTY_CORE,
                category::ANIMATIONS,
                "warning",
                format!(
                    "{} скелета или поведения",
                    crate::ru::count(
                        empty_core.len(),
                        ["Пустой файл", "Пустых файла", "Пустых файлов"]
                    )
                ),
                format!(
                    "Файлы скелета, поведения или персонажа (skeleton.hkx, папки behaviors, \
                     characters, character assets) пустые — 0 байт. Игре нужно их содержимое: \
                     существо или персонаж застынет в T-позе, а игра может вылететь, когда его \
                     загружает. Переустановите мод или скройте эти файлы. Моды: {}.",
                    examples(&mods_of(&empty_core), ", ")
                ),
            )
            .items(empty_core),
        );
    }
    if !empty.is_empty() {
        out.push(
            Check::new(
                ids::ANIMATIONS_EMPTY,
                category::ANIMATIONS,
                "info",
                format!(
                    "{} hkx",
                    crate::ru::count(
                        empty.len(),
                        ["пустой файл", "пустых файла", "пустых файлов"]
                    )
                ),
                format!(
                    "Пустые файлы анимаций (0 байт). Обычно это заглушки авторов — так они \
                     отключают какую-то анимацию, и игра их просто пропускает. Если нужная \
                     анимация не играет, проверьте мод. Моды: {}.",
                    examples(&mods_of(&empty), ", ")
                ),
            )
            .items(empty),
        );
    }
    if !nif.is_empty() {
        out.push(
            Check::new(
                ids::MESHES_LE,
                category::MESHES,
                "warning",
                format!(
                    "{} персонажей и брони из Skyrim LE не {} в SE",
                    crate::ru::count(nif.len(), ["модель", "модели", "моделей"]),
                    crate::ru::plural(nif.len(), ["видна", "видны", "видны"])
                ),
                format!(
                    "Эти модели остались от старой Skyrim LE в формате, который Skyrim SE не \
                     рисует: персонаж, броня или одежда будут невидимыми. Моды: {}. Поставьте \
                     SE-версию мода или переделайте модели (Cathedral Assets Optimizer, SSE NIF \
                     Optimizer; формат NiTriStrips).",
                    examples(&mods_of(&nif), ", ")
                ),
            )
            .items(nif),
        );
    }
}

/// Check 11 (Engine Fixes): the `MaxStdio` patch is off or below what the plugins and
/// archives need open at once.
fn check_engine_fixes(ctx: &CheckCtx, out: &mut Vec<Check>) {
    let ix = &ctx.input.index;
    if ix.winner("skse\\plugins\\enginefixes.dll").is_none() {
        return;
    }
    let Some(c) = ctx.winners.iter().find(|c| c.kind == Kind::EngineFixesToml) else {
        return;
    };
    let Some(Facts::Text { text }) = ctx.small.get(&(c.origin, c.folded.as_str(), c.kind)) else {
        return;
    };
    let mut value: Option<String> = None;
    for l in text.lines() {
        let t = l.split('#').next().unwrap_or("").trim();
        if let Some((k, v)) = t.split_once('=') {
            let k = k.trim().to_ascii_lowercase();
            if k == "bmaxstdio" || k == "maxstdio" || k == "imaxstdio" {
                value = Some(v.trim().trim_matches('"').to_string());
            }
        }
    }
    let Some(v) = value else { return };
    let limit: u64 = match v.to_ascii_lowercase().as_str() {
        "false" | "0" => 512,
        "true" => 8192,
        n => match n.parse::<u64>() {
            Ok(x) if x > 0 => x.min(8192),
            _ => return,
        },
    };
    let active: Vec<String> = ctx
        .input
        .plugins
        .plugins
        .iter()
        .filter(|p| p.active || p.force_loaded)
        .map(|p| {
            let n = p.name.to_lowercase();
            n.rsplit_once('.').map_or(n.clone(), |(s, _)| s.to_string())
        })
        .collect();
    // The archives the game loads (the archive plan, as «BSA/BA2» and «Данные» show them).
    let bsas = ctx.loaded_archives.len() as u64;
    let need = active.len() as u64 + bsas;
    if need <= limit {
        return;
    }
    out.push(
        Check::new(
            ids::INI_MAX_STDIO,
            category::INI,
            "warning",
            format!("Engine Fixes: лимит открытых файлов {limit} меньше нужного ({need})"),
            format!(
                "Игре нужно держать открытыми {need} файлов ({} плагинов и {bsas} архивов BSA), а \
                 Engine Fixes разрешает {limit} (настройка MaxStdio в {}). При нехватке игра \
                 вылетает при загрузке. Поставьте значение 8192.",
                active.len(),
                c.rel
            ),
        )
        .items(vec![item(
            c.rel.clone(),
            ctx.mod_of(c.origin),
            Some(&ctx.physical(c)),
            Some(format!("MaxStdio = {v}")),
        )]),
    );
}

/// Check 12: winning files whose path in the game's Data folder is longer than Windows allows
/// the game (259 characters).
fn check_long_paths(ctx: &CheckCtx, out: &mut Vec<Check>) {
    let data = ctx.input.instance.game.data_dir.display().to_string();
    let base = data.encode_utf16().count() + 1;
    if base >= 259 {
        return;
    }
    let mut long = ctx.input.index.long_paths(259 - base);
    if long.is_empty() {
        return;
    }
    long.sort();
    let items: Vec<PreflightItem> = long
        .iter()
        .map(|(rel, w)| {
            let len = base + rel.encode_utf16().count();
            item(
                rel.clone(),
                ctx.mod_of(*w),
                None,
                Some(format!("{len} символов вместе с {data}\\")),
            )
        })
        .collect();
    let mut mods: Vec<String> = items.iter().filter_map(|i| i.mod_name.clone()).collect();
    mods.sort();
    mods.dedup();
    out.push(
        Check::new(
            ids::LONG_PATHS,
            category::ENVIRONMENT,
            "warning",
            format!(
                "{} со слишком длинным путём",
                crate::ru::count(items.len(), ["файл", "файла", "файлов"])
            ),
            format!(
                "Путь к этим файлам в папке игры длиннее 259 символов: игра их не откроет \
                 (текстуры и модели пропадут, скрипты не загрузятся). Перенесите сборку в папку с \
                 коротким путём или переименуйте файлы. Моды: {}.",
                examples(&mods, ", ")
            ),
        )
        .items(items),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_kinds() {
        assert_eq!(kinds_of("scripts\\foo.pex"), [Kind::Pex]);
        assert!(kinds_of("scripts\\source\\foo.pex").is_empty());
        assert_eq!(kinds_of("skse\\plugins\\x.dll"), [Kind::PluginDll]);
        assert_eq!(kinds_of("skse\\plugins\\sub\\x.dll"), [Kind::OtherDll]);
        assert_eq!(kinds_of("skse\\plugins\\x.pdb"), [Kind::Pdb]);
        assert_eq!(kinds_of("skse\\plugins\\x.ini"), [Kind::PluginConfig]);
        assert_eq!(kinds_of("dllplugins\\x.dll"), [Kind::PreloadDll]);
        assert_eq!(kinds_of("dllplugins\\x.pdb"), [Kind::Pdb]);
        assert_eq!(kinds_of("foo_distr.ini"), [Kind::Distr(DistrKind::Spid)]);
        assert!(
            kinds_of("sub\\foo_distr.ini").is_empty(),
            "SPID reads the Data root only"
        );
        assert_eq!(
            kinds_of("meshes\\actors\\character\\animations\\a.hkx"),
            [Kind::Hkx]
        );
        assert_eq!(
            kinds_of("meshes\\actors\\character\\behaviors\\0_master.hkx"),
            [Kind::Hkx, Kind::Behavior]
        );
        assert_eq!(kinds_of("meshes\\armor\\x\\a.nif"), [Kind::ActorNif]);
        assert!(kinds_of("meshes\\architecture\\a.nif").is_empty());
        assert_eq!(
            kinds_of("meshes\\actors\\character\\animations\\x\\fnis_x_list.txt"),
            [Kind::FnisList]
        );
        assert_eq!(
            kinds_of("pandora_engine\\activemods.json"),
            [Kind::PandoraActive]
        );
        assert_eq!(
            kinds_of("nemesis_engine\\mod\\abc\\info.ini"),
            [Kind::Patch]
        );
        assert_eq!(
            kinds_of("calientetools\\bodyslide\\slidersets\\a.osp"),
            [Kind::Osp]
        );
        assert_eq!(kinds_of("dyndolod.esp"), [Kind::DynDolod, Kind::Plugin]);
        // «Автоперегенерация»: the inputs of the generators.
        assert_eq!(kinds_of("synthesis.esp"), [Kind::Plugin]);
        assert!(kinds_of("sub\\x.esp").is_empty(), "plugins load from the Data root only");
        assert_eq!(
            kinds_of("meshes\\actors\\canine\\behaviors wolf\\fnis_x_wolf_behavior.hkx"),
            [Kind::Hkx, Kind::FnisGraph]
        );
        assert_eq!(
            kinds_of("meshes\\actors\\character\\behaviors\\fnis_a_behavior.hkx"),
            [Kind::Hkx, Kind::Behavior, Kind::FnisGraph]
        );
        assert_eq!(kinds_of("pandora_engine\\previousoutput.txt"), [Kind::PandoraPrevious]);
        assert_eq!(kinds_of("calientetools\\bodyslide\\shapedata\\x\\a.nif"), [Kind::BsShape]);
        assert_eq!(kinds_of("calientetools\\bodyslide\\slidergroups\\g.xml"), [Kind::BsGroup]);
        assert_eq!(kinds_of("calientetools\\bodyslide\\sliderpresets\\p.xml"), [Kind::BsPreset]);
        assert_eq!(kinds_of("calientetools\\bodyslide\\buildselection.xml"), [Kind::BsMeta]);
        assert_eq!(kinds_of("meshes\\lod\\x\\a_lod_0.nif"), [Kind::LodAsset]);
        assert_eq!(kinds_of("textures\\lod\\a.dds"), [Kind::LodAsset]);
        assert_eq!(
            kinds_of("skse\\plugins\\animmod.log"),
            [Kind::PluginConfig],
            "game-written files are no generator input"
        );
        assert_eq!(kinds_of("x - textures.bsa"), [Kind::Bsa]);
        assert_eq!(
            kinds_of("skse\\plugins\\enginefixes.toml"),
            [Kind::EngineFixesToml, Kind::PluginConfig]
        );
    }

    #[test]
    fn body_families_and_core_hkx() {
        assert_eq!(
            body_family("BHUNP 3BBB CumMesh.osp BHUNP 3BBB CumLower SE"),
            Some("unp")
        );
        assert_eq!(
            body_family("CBBE 3BBB Babo Tribal Clothes.osp"),
            Some("3ba")
        );
        assert_eq!(body_family("(GR) Inari Tail 3BA.osp"), Some("3ba"));
        assert_eq!(body_family("CBBE SE CumMesh.osp"), Some("cbbe"));
        assert_eq!(body_family("Bodyslide 3BA HIMBO - Sentinel"), Some("3ba"));
        assert_eq!(body_family("Shibari.osp Shibari"), None);
        assert!(is_core_hkx(
            "meshes\\actors\\character\\character assets\\skeleton.hkx"
        ));
        assert!(is_core_hkx(
            "meshes\\actors\\horse\\behaviors\\horsebehavior.hkx"
        ));
        assert!(is_core_hkx(
            "meshes\\actors\\character\\characters female\\defaultfemale.hkx"
        ));
        assert!(is_core_hkx("meshes\\actors\\wolf\\skeleton_female.hkx"));
        assert!(!is_core_hkx(
            "meshes\\actors\\character\\animations\\openanimationreplacer\\x\\mt_jumpfall.hkx"
        ));
        assert!(!is_core_hkx(
            "meshes\\actors\\character\\animations\\staggercamera.hkx"
        ));
    }

    #[test]
    fn log_statuses_in_russian() {
        assert!(log_status_ru("no version data").contains("1.5.97"));
        assert!(log_status_ru("couldn't load plugin").contains("Windows"));
        assert!(log_status_ru("something else").contains("SKSE её не загрузил"));
    }
}
