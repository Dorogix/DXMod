//! Starter pack («Основа Skyrim», `data\starter-pack.json`, schema 2).
//!
//! - `listStarterPack`: the manifest with an "installed" flag per entry (a mod whose
//!   Nexus page, [`crate::nexus::meta_page_id`], is the entry's Nexus mod id); schema 1 and 2 are
//!   read leniently.
//! - **Runtime** ([`detect_runtime`], the manifest's `runtimeDetection`): the file version of
//!   `SkyrimSE.exe` plus the store (Steam, GOG by `Galaxy64.dll`; Epic, Microsoft Store by the
//!   `.xbld` PE section and UPX-packed exes are refused) give `1.7.104`, `1.6.1170`, `1.5.97` or
//!   `gog-1.6.1179`; anything else is `unknown`, with a Russian note.
//! - `planStarterPack` ([`Core::plan_starter_pack`]): per item the file of the runtime
//!   (`fileIds`); with a connected Nexus account its name, version and size (one files list
//!   per mod, cached for a day in `<data>\nexus\starter-files.json`); and a state:
//!   `installed` (a mod with that Nexus id, or SKSE / Address Library by their files),
//!   `update` (the installed version is older than the pack file), `unavailable` (no file for
//!   this runtime or not needed on it), `unverified` (`verified: false`), else `install`.
//!   Selected by default: required and recommended items to install, unless a mod they
//!   conflict with is in the build. Items come in `installOrder`, moved only where a
//!   dependency would otherwise follow what requires it ([`dependency_order`]).
//! - **Pack mods and updates** ([`pack_latest`]): the version of the pack's file for the
//!   detected runtime (the plan's file) and whether the item is [`runtime_specific`]. The
//!   update check applies `doryx_nexus::updates`' pack rules (older than the pack's file → that
//!   file; a newer Nexus version of a runtime-specific item → only when its files are not
//!   clearly for another game, and then with a warning; other pack items → like any mod). An
//!   install of a runtime-specific pack mod writes the pack's version as `newestVersion`, and
//!   the mods list's badge of such a mod follows it — never Nexus's newest version for another
//!   game version (SKSE 2.3.1 is 1.7.104 only).
//! - `runStarterPack`, `cancelStarterPack`, `getStarterProgress`: see [`run`].
//!
//! Lookup order of the manifest: `<exe dir>\data\starter-pack.json`, `<exe dir>\starter-pack.json`,
//! the repository copy (debug builds), then the copy embedded at build time.

mod fomod_auto;
mod run;

/// The Nexus page of one file (also «Рецепты» E3's pages to press «Slow download» on).
pub(crate) use run::file_page_url;

pub use fomod_auto::{GameRt, StepChoice, auto_select, option_score};
pub use run::{MANUAL_CHOICE, RUN_STOPPED, TASK_STARTER, TASK_STARTER_DONE};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use doryx_core::{GameVariant, ModKind};
use doryx_nexus::updates::PackPin;
use doryx_nexus::{NexusClient, NexusError};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::StarterModRow;
use crate::error::AppResult;
use crate::state::{Core, lock};

const EMBEDDED: &str = include_str!("../../../data/starter-pack.json");
const MAX_DESCRIPTION: usize = 220;

/// The runtimes of the manifest (`runtimes`).
pub const RUNTIMES: [&str; 4] = ["1.7.104", "1.6.1170", "1.5.97", "gog-1.6.1179"];
/// `StarterRuntime` when the game is none of [`RUNTIMES`].
pub const UNKNOWN_RUNTIME: &str = "unknown";
/// Nexus file info of the pack, inside `<data>\nexus`.
pub const FILES_CACHE: &str = "starter-files.json";
/// A mod's files list is asked again after this long.
pub const FILES_TTL_SECS: i64 = 24 * 3600;
/// Parallel files-list requests of one plan.
const FETCH_WORKERS: usize = 4;

/// One manifest entry.
#[derive(Debug, Clone, PartialEq)]
pub struct PackEntry {
    pub id: String,
    pub name: String,
    pub tier: &'static str,
    pub description: String,
    pub nexus_mod_id: Option<i64>,
}

fn manifest_text() -> String {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
    {
        candidates.push(dir.join("data").join("starter-pack.json"));
        candidates.push(dir.join("starter-pack.json"));
    }
    if cfg!(debug_assertions) {
        candidates.push(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("data")
                .join("starter-pack.json"),
        );
    }
    candidates
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_else(|| EMBEDDED.to_string())
}

fn root_value(text: &str) -> Option<Value> {
    serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok()
}

fn mod_list(root: &Value) -> Option<&Vec<Value>> {
    root.get("mods")
        .or_else(|| root.get("entries"))
        .and_then(Value::as_array)
        .or_else(|| root.as_array())
}

/// Parses the manifest (schema 1 or 2; unknown fields ignored).
pub fn parse_manifest(text: &str) -> Vec<PackEntry> {
    let Some(root) = root_value(text) else {
        return Vec::new();
    };
    let Some(list) = mod_list(&root) else {
        return Vec::new();
    };
    list.iter().filter_map(parse_entry).collect()
}

fn text_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn number_of(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn parse_entry(m: &Value) -> Option<PackEntry> {
    let name = text_of(m.get("name")).or_else(|| text_of(m.get("title")));
    let id = text_of(m.get("id")).or_else(|| name.clone())?;
    let tier = match text_of(m.get("tier"))
        .or_else(|| text_of(m.get("priority")))
        .unwrap_or_default()
        .to_lowercase()
        .as_str()
    {
        "required" | "essential" | "обязательно" | "обязательный" => {
            "required"
        }
        "recommended" | "рекомендуется" | "рекомендуемый" => {
            "recommended"
        }
        _ if m.get("required").and_then(Value::as_bool) == Some(true) => "required",
        _ => "optional",
    };
    let source = m.get("source");
    let nexus_mod_id = number_of(source.and_then(|s| s.get("modId")))
        .or_else(|| number_of(m.get("modId")))
        .or_else(|| number_of(m.get("nexusId")))
        .or_else(|| number_of(m.get("nexusModId")))
        .or_else(|| number_of(m.get("nexus").and_then(|n| n.get("modId"))))
        .filter(|&n| n > 0);
    let description = ["description", "summary", "why", "notes"]
        .iter()
        .find_map(|k| text_of(m.get(*k)))
        .map(|d| shorten(&d))
        .unwrap_or_default();
    Some(PackEntry {
        name: name.unwrap_or_else(|| id.clone()),
        id,
        tier,
        description,
        nexus_mod_id,
    })
}

/// First sentence(s) up to [`MAX_DESCRIPTION`] characters.
fn shorten(text: &str) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX_DESCRIPTION {
        return flat;
    }
    let cut: String = flat.chars().take(MAX_DESCRIPTION).collect();
    match cut.rfind(". ") {
        Some(p) if p > 40 => cut[..=p].to_string(),
        _ => format!("{}…", cut.trim_end()),
    }
}

// ------------------------------------------------------------------------ schema 2 manifest

/// A pack mod with what the plan and the run need (schema 2 fields).
#[derive(Debug, Clone, PartialEq)]
pub struct PackMod {
    pub entry: PackEntry,
    /// `appliesTo` (None = every runtime).
    pub applies_to: Option<Vec<String>>,
    /// `fileIds` per runtime (one or several archives; empty = no file).
    pub file_ids: HashMap<String, Vec<i64>>,
    /// `pickFile` per runtime (a human hint: file name and version on Nexus).
    pub pick_file: HashMap<String, String>,
    /// `availability` per runtime.
    pub availability: HashMap<String, String>,
    pub requires: Vec<String>,
    pub conflicts: Vec<String>,
    /// File names of `rootFiles` (`skse64_loader.exe`, `skse64_<runtime>.dll`, `d3dx9_42.dll`).
    pub root_files: Vec<String>,
    pub verified: bool,
    pub condition: Option<String>,
    /// Files that show the mod is in the build (`/`-separated, relative to the mod folder or
    /// Data, any case): see [`SIGNATURES`].
    pub signatures: Vec<String>,
    /// `toolSetup`: (executable, output mod) of a generator that must be run after installing.
    pub tool_setup: Option<(String, String)>,
}

/// Files that show a pack mod is in the build when its `meta.ini` has no (or a wrong) Nexus id
/// (names read in the owner's build; MO2 leaves `modid=0` for archives installed from disk).
/// The manifest's `plugins` and the DLL / plugin / BSA entries of `dataFiles` count as well.
pub const SIGNATURES: &[(&str, &str)] = &[
    ("crash-logger", "SKSE/Plugins/CrashLogger.dll"),
    ("papyrus-tweaks-ng", "SKSE/Plugins/PapyrusTweaks.dll"),
    ("bug-fixes-sse", "SKSE/Plugins/BugFixesSSE.dll"),
    ("scrambled-bugs", "SKSE/Plugins/ScrambledBugs.dll"),
    ("display-tweaks", "SKSE/Plugins/SSEDisplayTweaks.dll"),
    ("po3-tweaks", "SKSE/Plugins/po3_Tweaks.dll"),
    (
        "po3-papyrus-extender",
        "SKSE/Plugins/po3_PapyrusExtender.dll",
    ),
    ("papyrusutil", "SKSE/Plugins/PapyrusUtil.dll"),
    ("jcontainers", "SKSE/Plugins/JContainers64.dll"),
    ("consoleutil-ng", "SKSE/Plugins/ConsoleUtilSSE.dll"),
    ("spid", "SKSE/Plugins/po3_SpellPerkItemDistributor.dll"),
    ("kid", "SKSE/Plugins/po3_KeywordItemDistributor.dll"),
    ("bos", "SKSE/Plugins/po3_BaseObjectSwapper.dll"),
    ("i4", "SKSE/Plugins/InventoryInjector.dll"),
    ("mcm-helper", "SKSE/Plugins/MCMHelper.dll"),
    ("animation-queue-fix", "SKSE/Plugins/AnimationQueueFix.dll"),
    (
        "paired-animation-improvements",
        "SKSE/Plugins/PairedAnimationImprovements.dll",
    ),
    ("oar", "SKSE/Plugins/OpenAnimationReplacer.dll"),
    ("pandora", "Pandora Behaviour Engine+.exe"),
];

fn signatures_of(id: &str, m: &Value) -> Vec<String> {
    let telling = |f: &String| {
        let l = f.to_lowercase();
        [".dll", ".esp", ".esm", ".esl", ".bsa", ".exe"]
            .iter()
            .any(|e| l.ends_with(e))
    };
    let mut out: Vec<String> = SIGNATURES
        .iter()
        .filter(|(i, _)| *i == id)
        .map(|(_, f)| f.to_string())
        .chain(strings(m.get("plugins")))
        .chain(strings(m.get("dataFiles")).into_iter().filter(telling))
        .map(|f| f.replace('\\', "/"))
        .collect();
    out.sort_by_key(|f| f.to_lowercase());
    out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    out
}

/// The manifest as the plan reads it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Manifest {
    pub mods: Vec<PackMod>,
    pub install_order: Vec<String>,
    pub runtime_notes: HashMap<String, String>,
    /// `excluded` entries: id -> (Nexus mod id, name), for `conflicts`.
    pub excluded: HashMap<String, (Option<i64>, String)>,
}

fn file_ids_of(v: &Value) -> Vec<i64> {
    match v {
        Value::Array(a) => a
            .iter()
            .filter_map(|x| number_of(Some(x)))
            .filter(|&n| n > 0)
            .collect(),
        other => number_of(Some(other))
            .filter(|&n| n > 0)
            .into_iter()
            .collect(),
    }
}

fn string_map(v: Option<&Value>) -> HashMap<String, String> {
    v.and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| text_of(Some(v)).map(|t| (k.clone(), t)))
                .collect()
        })
        .unwrap_or_default()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| text_of(Some(x))).collect())
        .unwrap_or_default()
}

impl Manifest {
    /// Parses the manifest leniently (a schema 1 file gives mods without files).
    pub fn parse(text: &str) -> Manifest {
        let Some(root) = root_value(text) else {
            return Manifest::default();
        };
        let mods = mod_list(&root)
            .map(|list| {
                list.iter()
                    .filter_map(|m| {
                        let entry = parse_entry(m)?;
                        let file_ids = m
                            .get("fileIds")
                            .and_then(Value::as_object)
                            .map(|o| o.iter().map(|(k, v)| (k.clone(), file_ids_of(v))).collect())
                            .unwrap_or_default();
                        let root_files = strings(m.get("rootFiles"))
                            .iter()
                            .filter_map(|r| r.split_whitespace().next().map(str::to_string))
                            .collect();
                        Some(PackMod {
                            signatures: signatures_of(&entry.id, m),
                            entry,
                            applies_to: m
                                .get("appliesTo")
                                .and_then(Value::as_array)
                                .map(|_| strings(m.get("appliesTo"))),
                            file_ids,
                            pick_file: string_map(m.get("pickFile")),
                            availability: string_map(m.get("availability")),
                            requires: strings(m.get("requires")),
                            conflicts: strings(m.get("conflicts")),
                            root_files,
                            verified: m.get("verified").and_then(Value::as_bool).unwrap_or(true),
                            condition: text_of(m.get("condition")),
                            tool_setup: m.get("toolSetup").and_then(|t| {
                                let exe = text_of(t.get("executable"))?;
                                let out = text_of(t.get("outputMod")).unwrap_or_default();
                                Some((exe, out))
                            }),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let excluded = root
            .get("excluded")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|e| {
                        let id = text_of(e.get("id"))?;
                        let name = text_of(e.get("name")).unwrap_or_else(|| id.clone());
                        Some((id, (number_of(e.get("modId")).filter(|&n| n > 0), name)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Manifest {
            mods,
            install_order: strings(root.get("installOrder")),
            runtime_notes: string_map(root.get("runtimeNotes")),
            excluded,
        }
    }

    /// The manifest DXMod uses (see the module docs for the lookup order).
    pub fn load() -> Manifest {
        Manifest::parse(&manifest_text())
    }
}

impl Core {
    /// `listStarterPack`.
    pub fn list_starter_pack(&self) -> AppResult<Vec<StarterModRow>> {
        self.wait_ready();
        let entries = parse_manifest(&manifest_text());
        let installed: HashSet<i64> = {
            let guard = lock(&self.session);
            guard
                .as_ref()
                .map(|s| {
                    s.profile
                        .mods
                        .iter()
                        .filter_map(|m| crate::nexus::meta_page_id(m.meta.as_ref()?))
                        .collect()
                })
                .unwrap_or_default()
        };
        Ok(entries
            .into_iter()
            .map(|e| StarterModRow {
                installed: e.nexus_mod_id.is_some_and(|id| installed.contains(&id)),
                id: e.id,
                name: e.name,
                tier: e.tier,
                description: e.description,
            })
            .collect())
    }
}

// --------------------------------------------------------------------------------- runtime

/// What the PE headers of `SkyrimSE.exe` say about the store (`runtimeDetection.storeDetection`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeStore {
    /// Not readable as a PE file (a test stand-in, a damaged file): no veto.
    Unknown,
    /// A normal executable (`.bind` is Steam's DRM section; not required).
    Normal,
    /// `.xbld` section: Microsoft Store / Game Pass (SKSE does not support it).
    MsStore,
    /// `UPX0` section: a packed exe (SKSE does not support it).
    Packed,
}

/// Section names of a PE image (from its first bytes).
pub fn pe_sections(bytes: &[u8]) -> Option<Vec<String>> {
    let u16_at = |o: usize| {
        bytes
            .get(o..o + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32_at = |o: usize| {
        bytes
            .get(o..o + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if bytes.get(0..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(0x3c)? as usize;
    if bytes.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let count = u16_at(pe + 6)? as usize;
    let optional = u16_at(pe + 20)? as usize;
    let table = pe + 24 + optional;
    let mut out = Vec::with_capacity(count);
    for i in 0..count.min(96) {
        let raw = bytes.get(table + i * 40..table + i * 40 + 8)?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(8);
        out.push(String::from_utf8_lossy(&raw[..end]).into_owned());
    }
    Some(out)
}

/// The store marks of PE bytes.
pub fn pe_store_of(bytes: &[u8]) -> PeStore {
    match pe_sections(bytes) {
        None => PeStore::Unknown,
        Some(s) if s.iter().any(|n| n.eq_ignore_ascii_case(".xbld")) => PeStore::MsStore,
        Some(s) if s.iter().any(|n| n.eq_ignore_ascii_case("UPX0")) => PeStore::Packed,
        Some(_) => PeStore::Normal,
    }
}

/// [`pe_store_of`] of the first 64 KiB of `exe`.
pub fn pe_store(exe: &Path) -> PeStore {
    let mut buf = Vec::new();
    match std::fs::File::open(exe).map(|f| f.take(64 * 1024).read_to_end(&mut buf)) {
        Ok(Ok(_)) => pe_store_of(&buf),
        _ => PeStore::Unknown,
    }
}

/// The detected runtime of a build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedRuntime {
    /// One of [`RUNTIMES`] or [`UNKNOWN_RUNTIME`].
    pub key: &'static str,
    /// `SkyrimSE.exe` file version, e.g. `1.6.1170.0`.
    pub game_version: Option<String>,
    /// Russian note when the runtime is unknown.
    pub note: Option<String>,
}

/// The first three numbers of a version (`1.6.1170.0` -> `[1, 6, 1170]`).
pub fn version_triplet(v: &str) -> Option<[u64; 3]> {
    let mut parts = v.trim().split('.').map(|p| p.trim().parse::<u64>().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

/// Runtime of a build: `SkyrimSE.exe` present, its file version, the store variant and its PE
/// marks (see the module docs).
pub fn detect_runtime(
    exe_exists: bool,
    version: Option<&str>,
    variant: GameVariant,
    store: PeStore,
) -> DetectedRuntime {
    let game_version = version
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let unknown = |note: String| DetectedRuntime {
        key: UNKNOWN_RUNTIME,
        game_version: game_version.clone(),
        note: Some(note),
    };
    const NO_DLL: &str = "DLL-моды набора не ставятся.";
    if !exe_exists {
        return unknown(format!(
            "В папке игры нет SkyrimSE.exe: версию игры определить нельзя. {NO_DLL}"
        ));
    }
    match store {
        PeStore::MsStore => {
            return unknown(format!(
                "SkyrimSE.exe из Microsoft Store / Game Pass: SKSE эту версию не поддерживает. {NO_DLL}"
            ));
        }
        PeStore::Packed => {
            return unknown(format!(
                "SkyrimSE.exe упакован (UPX): SKSE с таким exe не работает. {NO_DLL}"
            ));
        }
        PeStore::Unknown | PeStore::Normal => {}
    }
    if variant == GameVariant::Epic {
        return unknown(format!(
            "Игра из Epic Games Store: SKSE её не поддерживает. {NO_DLL}"
        ));
    }
    let Some(v) = game_version.as_deref() else {
        return unknown(format!(
            "Не удалось прочитать версию SkyrimSE.exe: набор ставит DLL-моды только под известную \
             версию игры. {NO_DLL}"
        ));
    };
    let key = match (variant, version_triplet(v)) {
        (GameVariant::Steam, Some([1, 7, 104])) => Some("1.7.104"),
        (GameVariant::Steam, Some([1, 6, 1170])) => Some("1.6.1170"),
        (GameVariant::Steam, Some([1, 5, 97])) => Some("1.5.97"),
        (GameVariant::Gog, Some([1, 6, 1179])) => Some("gog-1.6.1179"),
        _ => None,
    };
    match key {
        Some(key) => DetectedRuntime {
            key,
            game_version,
            note: None,
        },
        None => {
            let store = if variant == GameVariant::Gog {
                "GOG"
            } else {
                "Steam"
            };
            unknown(format!(
                "SkyrimSE.exe версии {v} ({store}): под неё в наборе нет файлов. Набор знает Steam \
                 1.7.104, 1.6.1170, 1.5.97 и GOG 1.6.1179. {NO_DLL}"
            ))
        }
    }
}

/// `1.6.1170`, `GOG 1.6.1179` for texts.
pub fn runtime_label(key: &str) -> String {
    match key.strip_prefix("gog-") {
        Some(v) => format!("GOG {v}"),
        None if key == UNKNOWN_RUNTIME => "неизвестной версии игры".to_string(),
        None => key.to_string(),
    }
}

/// Game version and store of a runtime key (for FOMOD option names).
pub fn game_rt(key: &str) -> Option<GameRt> {
    let (gog, v) = match key.strip_prefix("gog-") {
        Some(v) => (true, v),
        None => (false, key),
    };
    RUNTIMES
        .contains(&key)
        .then(|| version_triplet(v))
        .flatten()
        .map(|v| GameRt { v, gog })
}

// ------------------------------------------------------------------------- contract types

/// `StarterPlanItem.file`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StarterFile {
    pub mod_id: i64,
    pub file_id: i64,
    pub name: String,
    pub version: Option<String>,
    pub size_bytes: Option<u64>,
}

/// `StarterPlanItem`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StarterPlanItem {
    pub id: String,
    pub name: String,
    pub tier: &'static str,
    /// `install | installed | update | unavailable | unverified`.
    pub state: &'static str,
    pub installed_as: Option<String>,
    pub reason: String,
    pub file: Option<StarterFile>,
    pub fomod: bool,
    pub root_files: bool,
    pub requires: Vec<String>,
    pub selected: bool,
    /// The build has it only in a disabled mod (`installed` / `update`): it does not work yet.
    pub disabled: bool,
}

/// `StarterPlan`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StarterPlan {
    pub runtime: &'static str,
    pub game_version: Option<String>,
    pub premium: bool,
    pub connected: bool,
    pub items: Vec<StarterPlanItem>,
    pub total_bytes: u64,
    pub notes: Vec<String>,
}

/// One row of `StarterProgress.items`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StarterProgressItem {
    pub id: String,
    pub name: String,
    /// `waiting | needs-link | downloading | installing | done | skipped | failed`.
    pub state: &'static str,
    pub progress: Option<f64>,
    pub message: Option<String>,
    pub mod_name: Option<String>,
    /// The Nexus file page DXMod opened for this item (free accounts; `needs-link`).
    pub url: Option<String>,
}

/// `StarterProgress`.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StarterProgress {
    pub running: bool,
    pub items: Vec<StarterProgressItem>,
    pub done: usize,
    pub total: usize,
    /// The run ended early: by `cancelStarterPack` («Остановить») or by a stop after an error
    /// (then `error` says why); the items it did not reach are `skipped`. False while running
    /// and after a run that went through every item; reset by a new run.
    pub cancelled: bool,
    pub error: Option<String>,
}

/// What the run needs about a plan item beyond the contract fields.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ItemInfo {
    pub mod_id: Option<i64>,
    /// Archives of this runtime, installed in this order into one mod folder.
    pub file_ids: Vec<i64>,
    pub root_files: Vec<String>,
    /// Per archive of [`ItemInfo::file_ids`]: it lives in the archive section of the Nexus
    /// files tab (the Nexus file category of the files cache when known, else the pack's
    /// `availability`). See [`ItemInfo::is_archived`].
    pub archived: Vec<bool>,
    /// Sizes of [`ItemInfo::file_ids`] when all are known (download progress over all archives).
    pub sizes: Option<Vec<u64>>,
    /// What to do after installing (a generator tool such as Pandora), see [`tool_note`].
    pub tool_note: Option<String>,
}

impl ItemInfo {
    /// Nexus file `file_id` of this item is in the archive section of the files tab.
    pub fn is_archived(&self, file_id: i64) -> bool {
        self.file_ids
            .iter()
            .position(|&f| f == file_id)
            .and_then(|k| self.archived.get(k).copied())
            .unwrap_or(false)
    }
}

/// Whether Nexus file `file_id` of `mod_id` is archived: the file category in the files cache
/// when Nexus told it (a file the author archived after the pack was checked), else the pack's
/// `availability` of the runtime (`pack_archived`).
pub(crate) fn file_archived(cache: &FilesCache, mod_id: Option<i64>, file_id: i64, pack_archived: bool) -> bool {
    match mod_id.and_then(|m| cache.file(m, file_id)).map(|c| c.category.as_str()) {
        Some(c @ ("main" | "update" | "optional" | "old" | "misc" | "archived")) => c == "archived",
        _ => pack_archived,
    }
}

// -------------------------------------------------------------------------- runtime state

/// Opens a URL in the user's browser (the app: `tauri-plugin-opener`; tests: a recorder).
pub type UrlOpener = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Starter pack state of the core.
pub struct StarterRuntime {
    pub(crate) progress: Mutex<StarterProgress>,
    pub(crate) running: AtomicBool,
    pub(crate) cancel: AtomicBool,
    /// Held while the files cache is read or written.
    cache: Mutex<()>,
    opener: Mutex<Option<UrlOpener>>,
    /// How long a free account's item waits for its nxm link.
    pub(crate) link_timeout: Mutex<Duration>,
    pub(crate) last_emit: Mutex<Option<Instant>>,
    /// The pack mods' latest versions as `listMods` last computed them.
    list_latest: Mutex<Option<ListLatest>>,
}

/// [`Core::pack_latest_for_list`]'s cache: what it was computed from and the result.
struct ListLatest {
    session: u64,
    game_version: Option<String>,
    /// Size and time of the files cache file.
    stamp: Option<(u64, std::time::SystemTime)>,
    latest: Arc<BTreeMap<i64, PackPin>>,
}

impl Default for StarterRuntime {
    fn default() -> StarterRuntime {
        StarterRuntime {
            progress: Mutex::new(StarterProgress::default()),
            running: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            cache: Mutex::new(()),
            opener: Mutex::new(None),
            link_timeout: Mutex::new(Duration::from_secs(10 * 60)),
            last_emit: Mutex::new(None),
            list_latest: Mutex::new(None),
        }
    }
}

impl StarterRuntime {
    /// Opens `url` with the registered opener.
    pub(crate) fn open_url(&self, url: &str) -> Result<(), String> {
        let opener = lock(&self.opener).clone();
        match opener {
            Some(open) => open(url),
            None => Err("браузер недоступен".to_string()),
        }
    }
}

// ------------------------------------------------------------------------- Nexus file info

/// One file of a mod's Nexus files list (public data).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct CachedFile {
    pub file_id: i64,
    pub name: String,
    pub version: Option<String>,
    pub size_bytes: Option<u64>,
    pub category: String,
}

/// A mod's files list and when it was read.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct CachedMod {
    pub at: i64,
    pub files: Vec<CachedFile>,
    /// File ids Nexus did not know (not asked again until the list is read again).
    pub missing: Vec<i64>,
}

/// `<data>\nexus\starter-files.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct FilesCache {
    pub mods: BTreeMap<i64, CachedMod>,
}

impl FilesCache {
    pub(crate) fn read(path: &Path) -> FilesCache {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub(crate) fn file(&self, mod_id: i64, file_id: i64) -> Option<&CachedFile> {
        self.mods
            .get(&mod_id)?
            .files
            .iter()
            .find(|f| f.file_id == file_id)
    }

    fn fresh(&self, mod_id: i64, now: i64) -> bool {
        self.mods
            .get(&mod_id)
            .is_some_and(|m| (0..FILES_TTL_SECS).contains(&(now - m.at)))
    }
}

fn cached_file(f: &doryx_nexus::client::RawFile) -> CachedFile {
    let n = doryx_nexus::client::nexus_file(f);
    CachedFile {
        file_id: n.file_id,
        name: n.name,
        version: n.version,
        size_bytes: n.size_bytes,
        category: n.category,
    }
}

/// The request stops the whole fetch (no point asking further).
fn stops_fetch(e: &NexusError) -> bool {
    e.is_auth() || e.is_network() || matches!(e, NexusError::RateLimited(_))
}

/// Reads the files lists of `wanted` mods (mod id, file ids) that are not fresh in `cache`
/// (one request per mod, a few in parallel), then single files a list did not contain.
/// Stops early on rate limits, auth or network errors; failures are logged and skipped.
fn fetch_files(
    client: &NexusClient,
    cache: &mut FilesCache,
    wanted: &[(i64, Vec<i64>)],
    now: i64,
    log: &(dyn Fn(&str) + Sync),
) -> bool {
    let stale: Vec<i64> = wanted
        .iter()
        .map(|(m, _)| *m)
        .filter(|m| !cache.fresh(*m, now))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let stop = AtomicBool::new(false);
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(i64, Vec<CachedFile>)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..FETCH_WORKERS.min(stale.len()) {
            scope.spawn(|| {
                loop {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&mod_id) = stale.get(i) else {
                        return;
                    };
                    if client.rate_limits().is_low() {
                        log("starter: Nexus rate limit is low, files lists not read further");
                        stop.store(true, Ordering::Relaxed);
                        return;
                    }
                    match client.files_raw(mod_id) {
                        Ok(files) => {
                            lock(&results).push((mod_id, files.iter().map(cached_file).collect()));
                        }
                        // A mod Nexus hides or does not know: remembered as empty for a day.
                        Err(e @ (NexusError::NotFound(_) | NexusError::Forbidden(_))) => {
                            log(&format!("starter: files of mod {mod_id} not read: {e}"));
                            lock(&results).push((mod_id, Vec::new()));
                        }
                        Err(e) => {
                            log(&format!("starter: files of mod {mod_id} not read: {e}"));
                            if stops_fetch(&e) {
                                stop.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                }
            });
        }
    });
    let mut changed = false;
    for (mod_id, files) in results.into_inner().unwrap_or_else(|e| e.into_inner()) {
        cache.mods.insert(
            mod_id,
            CachedMod {
                at: now,
                files,
                missing: Vec::new(),
            },
        );
        changed = true;
    }
    // Files a fresh list does not contain (e.g. archived ones): asked one by one, once a day.
    for (mod_id, file_ids) in wanted {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // No list (not read) or an empty one (the mod is unknown): nothing to ask per file.
        let Some(entry) = cache.mods.get(mod_id).filter(|m| !m.files.is_empty()) else {
            continue;
        };
        let todo: Vec<i64> = file_ids
            .iter()
            .copied()
            .filter(|f| !entry.missing.contains(f) && !entry.files.iter().any(|x| x.file_id == *f))
            .collect();
        for fid in todo {
            let got = client.file_raw(*mod_id, fid);
            let entry = cache.mods.entry(*mod_id).or_default();
            match got {
                Ok(f) => entry.files.push(cached_file(&f)),
                Err(e) => {
                    log(&format!(
                        "starter: file {fid} of mod {mod_id} not read: {e}"
                    ));
                    if stops_fetch(&e) {
                        stop.store(true, Ordering::Relaxed);
                        break;
                    }
                    entry.missing.push(fid);
                }
            }
            changed = true;
        }
    }
    changed
}

// --------------------------------------------------------------------------------- the plan

/// A mod of the build as the plan sees it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ModSnap {
    pub name: String,
    pub enabled: bool,
    pub path: Option<PathBuf>,
    /// The mod's Nexus page ([`crate::nexus::meta_page_id`]).
    pub mod_id: Option<i64>,
    /// Installed version (`meta.ini` `version`; for MO2's date versions the version in the
    /// archive name of `installationFile`).
    pub version: Option<String>,
    /// `meta.ini` `gameName` is Skyrim SE (or empty).
    pub game_ok: bool,
    pub has_root: bool,
}

/// The build as the plan sees it.
#[derive(Debug, Clone)]
pub(crate) struct BuildSnap {
    /// Regular mods in priority order (lowest first).
    pub mods: Vec<ModSnap>,
    pub game_dir: PathBuf,
    pub data_dir: PathBuf,
    pub overwrite: PathBuf,
    pub runtime: DetectedRuntime,
}

/// The account as the plan sees it.
#[derive(Debug, Clone, Default)]
pub(crate) struct AccountView {
    pub connected: bool,
    pub premium: bool,
    pub error: Option<String>,
}

impl AccountView {
    /// Downloads are possible.
    pub fn usable(&self) -> bool {
        self.connected && self.error.is_none()
    }
}

fn is_date_version(v: &str) -> bool {
    let mut c = v.trim().chars();
    matches!(c.next(), Some('d' | 'D')) && c.next().is_some_and(|x| x.is_ascii_digit())
}

/// The version of a Nexus app archive name whose version starts with `v`
/// (`Pandora Behaviour Engine v4.4.0-beta 133232 v4.4.0-beta 2026-08-11T18-15Z UK35Xn22h.zip`),
/// which `parse_archive_name` does not read: the token after the mod id, without the `v`.
fn v_version_of(file: &str) -> Option<String> {
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    let tokens: Vec<&str> = stem.split(' ').collect();
    tokens.windows(2).find_map(|w| {
        let rest = w[1].strip_prefix(['v', 'V'])?;
        let id = w[0].len() >= 3 && w[0].bytes().all(|b| b.is_ascii_digit());
        (id && rest.starts_with(|c: char| c.is_ascii_digit())).then(|| rest.to_string())
    })
}

/// The installed version of a `meta.ini` (see [`ModSnap::version`]).
pub(crate) fn installed_version(meta: &doryx_core::metaini::MetaIni) -> Option<String> {
    let v = meta
        .version
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    match v {
        Some(v) if !is_date_version(v) => Some(v.to_string()),
        _ => meta.installation_file.as_deref().and_then(|f| {
            let file = f.rsplit(['/', '\\']).next().unwrap_or(f);
            // First: `parse_archive_name` reads such a name as a classic one (a wrong version).
            v_version_of(file)
                .or_else(|| doryx_install::archive::layout::parse_archive_name(file).2)
        }),
    }
}

/// Shared words (3+ letters) of two names.
fn likeness(a: &str, b: &str) -> usize {
    let words = |s: &str| -> HashSet<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= 3)
            .map(str::to_lowercase)
            .collect()
    };
    words(a).intersection(&words(b)).count()
}

/// How an item is already in the build.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    folder: Option<String>,
    version: Option<String>,
    reason: String,
    /// The providing mod is enabled (files in the game folder or overwrite count as enabled).
    enabled: bool,
}

/// The reason of an item whose mod is installed but disabled (`detail` follows the name).
fn disabled_reason(name: &str, detail: &str) -> String {
    format!("установлен, но выключен: «{name}»{detail} — включите его в списке модов")
}

/// `skse64_1_6_1170.dll` of a game version.
fn skse_dll(game_version: Option<&str>) -> Option<String> {
    let [a, b, c] = version_triplet(game_version?)?;
    Some(format!("skse64_{a}_{b}_{c}.dll"))
}

/// The Address Library file of the build's game version (`version-1-5-97-0.bin` on SE,
/// `versionlib-<a>-<b>-<c>-<d>.bin` on AE and GOG).
pub fn address_library_bin(game_version: Option<&str>, runtime: &str) -> Option<String> {
    let from_key = || -> Option<String> {
        let v = runtime.strip_prefix("gog-").unwrap_or(runtime);
        version_triplet(v).map(|[a, b, c]| format!("{a}.{b}.{c}.0"))
    };
    let v = game_version.map(str::to_string).or_else(from_key)?;
    let mut parts: Vec<u64> = v.split('.').filter_map(|p| p.trim().parse().ok()).collect();
    parts.resize(4, 0);
    let dashed = parts
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join("-");
    Some(if parts[0] == 1 && parts[1] < 6 {
        format!("version-{dashed}.bin")
    } else {
        format!("versionlib-{dashed}.bin")
    })
}

fn find_by_files(id: &str, snap: &BuildSnap) -> Option<Found> {
    // Enabled mods first (highest priority first), then disabled ones.
    let by_state = || {
        let on = snap.mods.iter().rev().filter(|m| m.enabled);
        on.chain(snap.mods.iter().rev().filter(|m| !m.enabled))
    };
    let in_mod = |m: &ModSnap, detail: String| Found {
        folder: Some(m.name.clone()),
        version: m.version.clone(),
        reason: if m.enabled {
            format!("уже есть: «{}» ({detail})", m.name)
        } else {
            disabled_reason(&m.name, &format!(" ({detail})"))
        },
        enabled: m.enabled,
    };
    let loose = |reason: String| Found {
        folder: None,
        version: None,
        reason,
        enabled: true,
    };
    match id {
        "skse64" => {
            const LOADER: &str = "skse64_loader.exe";
            let dll = skse_dll(snap.runtime.game_version.as_deref());
            let missing_dll = |dir: &Path| -> String {
                match &dll {
                    Some(d) if !dir.join(d).is_file() => {
                        format!(", но рядом нет {d} для этой версии игры")
                    }
                    _ => String::new(),
                }
            };
            let found = by_state().filter(|m| m.has_root).find_map(|m| {
                let root = m.path.as_ref()?.join("Root");
                root.join(LOADER)
                    .is_file()
                    .then(|| in_mod(m, format!("{LOADER} в Root{}", missing_dll(&root))))
            });
            // An enabled mod or the game folder wins over a disabled mod.
            if let Some(f) = found.as_ref().filter(|f| f.enabled) {
                return Some(f.clone());
            }
            if snap.game_dir.join(LOADER).is_file() {
                return Some(loose(format!(
                    "SKSE уже в папке игры ({LOADER}{})",
                    missing_dll(&snap.game_dir)
                )));
            }
            let ow = snap.overwrite.join("Root");
            if ow.join(LOADER).is_file() {
                return Some(loose(format!(
                    "SKSE уже в overwrite\\Root ({LOADER}{})",
                    missing_dll(&ow)
                )));
            }
            found
        }
        "address-library" => {
            let bin = address_library_bin(snap.runtime.game_version.as_deref(), snap.runtime.key)?;
            let rel = Path::new("SKSE").join("Plugins").join(&bin);
            let found = by_state()
                .find(|m| m.path.as_ref().is_some_and(|p| p.join(&rel).is_file()))
                .map(|m| in_mod(m, bin.clone()));
            if let Some(f) = found.as_ref().filter(|f| f.enabled) {
                return Some(f.clone());
            }
            if snap.data_dir.join(&rel).is_file() {
                return Some(loose(format!("Address Library уже в папке игры ({bin})")));
            }
            if snap.overwrite.join(&rel).is_file() {
                return Some(loose(format!("Address Library уже в overwrite ({bin})")));
            }
            found
        }
        _ => None,
    }
}

fn find_installed(pm: &PackMod, snap: &BuildSnap) -> Option<Found> {
    if let Some(id) = pm.entry.nexus_mod_id {
        let best = snap
            .mods
            .iter()
            .enumerate()
            .filter(|(_, m)| m.mod_id == Some(id) && m.game_ok)
            .max_by_key(|(i, m)| (m.enabled, likeness(&pm.entry.name, &m.name), *i))
            .map(|(_, m)| m);
        if let Some(m) = best {
            let version = m
                .version
                .as_deref()
                .map(|v| format!(", версия {v}"))
                .unwrap_or_default();
            return Some(Found {
                folder: Some(m.name.clone()),
                version: m.version.clone(),
                reason: if m.enabled {
                    format!("уже есть: «{}»{version}", m.name)
                } else {
                    disabled_reason(&m.name, &version)
                },
                enabled: m.enabled,
            });
        }
    }
    find_by_files(&pm.entry.id, snap)
}

/// Items found by their [`PackMod::signatures`]: one listing of every mod folder and of its
/// `SKSE\Plugins`, then the game's Data and overwrite. The best mod per item: enabled first,
/// then the highest priority. The version of the found mod (its `meta.ini`, MO2 date versions
/// through the archive name) is used only when the mod has no Nexus page ([`ModSnap::mod_id`],
/// else the version may be another mod's) and its folder provides no other item of the pack
/// (a collection of several pack mods has a version of its own).
fn find_by_signatures(items: &[&PackMod], snap: &BuildSnap) -> Vec<Option<Found>> {
    let mut at_root: HashMap<String, Vec<usize>> = HashMap::new();
    let mut in_plugins: HashMap<String, Vec<usize>> = HashMap::new();
    for (k, pm) in items.iter().enumerate() {
        for sig in &pm.signatures {
            let lower = sig.to_lowercase();
            match lower.strip_prefix("skse/plugins/") {
                Some(n) if !n.contains('/') => in_plugins.entry(n.to_string()).or_default().push(k),
                None if !lower.contains('/') => at_root.entry(lower).or_default().push(k),
                _ => {}
            }
        }
    }
    let mut best: Vec<Option<(bool, usize, &ModSnap, String)>> = vec![None; items.len()];
    let names = |dir: &Path| -> Vec<(String, String)> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                (n.to_lowercase(), n)
            })
            .collect()
    };
    // Mods (priority index) whose folder provides more than one item.
    let mut shared: HashSet<usize> = HashSet::new();
    if !at_root.is_empty() || !in_plugins.is_empty() {
        for (prio, m) in snap.mods.iter().enumerate() {
            let Some(path) = &m.path else { continue };
            let mut hits: Vec<(usize, String)> = Vec::new();
            if !at_root.is_empty() {
                for (lower, name) in names(path) {
                    for &k in at_root.get(&lower).into_iter().flatten() {
                        hits.push((k, name.clone()));
                    }
                }
            }
            if !in_plugins.is_empty() {
                for (lower, name) in names(&path.join("SKSE").join("Plugins")) {
                    for &k in in_plugins.get(&lower).into_iter().flatten() {
                        hits.push((k, name.clone()));
                    }
                }
            }
            if hits.iter().any(|(k, _)| *k != hits[0].0) {
                shared.insert(prio);
            }
            for (k, file) in hits {
                if best[k]
                    .as_ref()
                    .is_none_or(|b| (m.enabled, prio) > (b.0, b.1))
                {
                    best[k] = Some((m.enabled, prio, m, file));
                }
            }
        }
    }
    items
        .iter()
        .enumerate()
        .map(|(k, pm)| {
            if let Some((enabled, prio, m, file)) = &best[k] {
                let own_version = m.mod_id.is_none() && !shared.contains(prio);
                return Some(Found {
                    folder: Some(m.name.clone()),
                    version: m.version.clone().filter(|_| own_version),
                    reason: if *enabled {
                        format!("уже есть: «{}» ({file})", m.name)
                    } else {
                        disabled_reason(&m.name, &format!(" ({file})"))
                    },
                    enabled: *enabled,
                });
            }
            pm.signatures.iter().find_map(|sig| {
                let place = if snap.data_dir.join(sig).is_file() {
                    "в папке игры"
                } else if snap.overwrite.join(sig).is_file() {
                    "в overwrite"
                } else {
                    return None;
                };
                let file = sig.rsplit('/').next().unwrap_or(sig);
                Some(Found {
                    folder: None,
                    version: None,
                    reason: format!("уже есть {place} ({file})"),
                    enabled: true,
                })
            })
        })
        .collect()
}

/// A mod the item conflicts with that is enabled in the build (its name).
fn conflict_in_build(pm: &PackMod, m: &Manifest, snap: &BuildSnap) -> Option<String> {
    for c in &pm.conflicts {
        let (mod_id, name) = match m.excluded.get(c) {
            Some((id, name)) => (*id, name.clone()),
            None => match m.mods.iter().find(|x| &x.entry.id == c) {
                Some(x) => (x.entry.nexus_mod_id, x.entry.name.clone()),
                None => continue,
            },
        };
        let Some(mod_id) = mod_id else { continue };
        if let Some(found) = snap
            .mods
            .iter()
            .find(|x| x.enabled && x.game_ok && x.mod_id == Some(mod_id))
        {
            return Some(format!("{name} («{}»)", found.name));
        }
    }
    None
}

/// Microsoft Visual C++ 2015–2022 x64 present (its DLLs in System32); `None` when unknown.
fn vcredist_x64_present() -> Option<bool> {
    let windir = std::env::var_os("WINDIR")?;
    let sys = Path::new(&windir).join("System32");
    sys.is_dir().then(|| {
        ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"]
            .iter()
            .all(|f| sys.join(f).is_file())
    })
}

/// What the user must do after installing a generator tool (`toolSetup`, Pandora): DXMod does
/// not run it yet.
pub(crate) fn tool_note(pm: &PackMod) -> Option<String> {
    let (exe, out) = pm.tool_setup.as_ref()?;
    let output = if out.is_empty() {
        String::new()
    } else {
        format!(" в отдельный мод «{out}» (последним в списке)")
    };
    // «Автоперегенерация» rebuilds stale output by a button; Pandora also by itself when the setting is on.
    let auto = if exe.to_lowercase().contains("pandora") {
        " — или сам, если в Настройках включено «Пересобирать Pandora автоматически»"
    } else {
        ""
    };
    Some(format!(
        "после установки запустите «{exe}» через DXMod («Инструменты»), чтобы создать вывод{output}; \
         когда вывод устареет после смены анимаций, DXMod напомнит и пересоберёт его по кнопке{auto}"
    ))
}

/// `order` (indices into `mods`, sorted by the manifest's `installOrder`) changed as little as
/// possible so that every item comes after the pack items it `requires`: a stable topological
/// sort where the next item is always the first one of `order` whose dependencies are all
/// placed. A dependency cycle is broken at its first item of `order`; ids that are not in the
/// pack are ignored.
pub(crate) fn dependency_order(mods: &[PackMod], order: Vec<usize>) -> Vec<usize> {
    let index: HashMap<&str, usize> = mods
        .iter()
        .enumerate()
        .map(|(i, m)| (m.entry.id.as_str(), i))
        .collect();
    let mut placed = vec![false; mods.len()];
    let mut rest = order;
    let mut out = Vec::with_capacity(rest.len());
    while !rest.is_empty() {
        let ready = |i: usize| {
            mods[i].requires.iter().all(|r| {
                index
                    .get(r.as_str())
                    .is_none_or(|&j| j == i || placed[j] || !rest.contains(&j))
            })
        };
        let k = rest.iter().position(|&i| ready(i)).unwrap_or(0);
        let i = rest.remove(k);
        placed[i] = true;
        out.push(i);
    }
    out
}

/// Inputs of [`compute_plan`] besides the manifest and the build.
pub(crate) struct PlanEnv<'a> {
    pub account: &'a AccountView,
    pub cache: &'a FilesCache,
    /// DXMod receives nxm links (free accounts only; `None` = not read).
    pub nxm_registered: Option<bool>,
    pub vcredist: Option<bool>,
}

/// The plan of `manifest` for `snap` (pure apart from file existence checks).
pub(crate) fn compute_plan(
    manifest: &Manifest,
    snap: &BuildSnap,
    env: &PlanEnv<'_>,
) -> (StarterPlan, Vec<ItemInfo>) {
    let rt = snap.runtime.key;
    let known = rt != UNKNOWN_RUNTIME;
    let label = runtime_label(rt);
    let ids: HashSet<&str> = manifest.mods.iter().map(|m| m.entry.id.as_str()).collect();
    let rank = |id: &str| {
        manifest
            .install_order
            .iter()
            .position(|x| x == id)
            .unwrap_or(usize::MAX)
    };
    let mut order: Vec<usize> = (0..manifest.mods.len()).collect();
    order.sort_by_key(|&i| (rank(&manifest.mods[i].entry.id), i));
    // A dependency always comes before what requires it (the run skips dependants of an item
    // that failed only when that item came first): the manifest puts Pandora after Dyn FNIS AA.
    let order = dependency_order(&manifest.mods, order);

    // In the build: by Nexus id or the SKSE / Address Library files, then (one scan of the
    // mod folders for all the rest) by signature files.
    let mut founds: Vec<Option<Found>> = order
        .iter()
        .map(|&i| find_installed(&manifest.mods[i], snap))
        .collect();
    let missing: Vec<usize> = (0..founds.len()).filter(|&k| founds[k].is_none()).collect();
    let rest: Vec<&PackMod> = missing.iter().map(|&k| &manifest.mods[order[k]]).collect();
    for (k, f) in missing.iter().zip(find_by_signatures(&rest, snap)) {
        founds[*k] = f;
    }

    let mut items = Vec::new();
    let mut infos = Vec::new();
    for (pos, &i) in order.iter().enumerate() {
        let pm = &manifest.mods[i];
        let file_ids: Vec<i64> = if known {
            pm.file_ids.get(rt).cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        let availability = pm
            .availability
            .get(rt)
            .map(String::as_str)
            .unwrap_or("available");
        let applies = pm
            .applies_to
            .as_ref()
            .is_none_or(|a| a.iter().any(|x| x == rt));
        let mod_id = pm.entry.nexus_mod_id;
        let cached = |fid: i64| mod_id.and_then(|m| env.cache.file(m, fid));
        let hint = pm.pick_file.get(rt).cloned();
        // Sizes of every archive of this runtime, when all are known.
        let sizes: Option<Vec<u64>> = file_ids
            .iter()
            .map(|&f| cached(f)?.size_bytes)
            .collect::<Option<Vec<u64>>>()
            .filter(|s| !s.is_empty());
        let file = match (mod_id, file_ids.first()) {
            (Some(m), Some(&first)) => {
                let names: Option<Vec<String>> = file_ids
                    .iter()
                    .map(|&f| cached(f).map(|c| c.name.clone()).filter(|n| !n.is_empty()))
                    .collect();
                Some(StarterFile {
                    mod_id: m,
                    file_id: first,
                    name: names
                        .map(|n| n.join(" + "))
                        .or_else(|| hint.clone())
                        .unwrap_or_else(|| format!("Файл {first}")),
                    version: cached(first).and_then(|c| c.version.clone()),
                    size_bytes: sizes.as_ref().map(|s| s.iter().sum()),
                })
            }
            _ => None,
        };
        let archived: Vec<bool> = file_ids
            .iter()
            .map(|&f| file_archived(env.cache, mod_id, f, availability == "archived"))
            .collect();
        let found = founds[pos].take();
        let conflict = conflict_in_build(pm, manifest, snap);
        let (state, reason) = if let Some(f) = &found {
            let newer = match (
                file.as_ref().and_then(|x| x.version.as_deref()),
                f.version.as_deref(),
            ) {
                (Some(pack), Some(have)) if f.folder.is_some() => {
                    doryx_nexus::text::is_newer(pack, have)
                        .then(|| (have.to_string(), pack.to_string()))
                }
                _ => None,
            };
            match newer {
                Some((have, pack)) => {
                    let mut r = format!(
                        "установлена версия {have}, в наборе {pack}: обновится «{}»",
                        f.folder.as_deref().unwrap_or_default()
                    );
                    if !f.enabled {
                        r.push_str(
                            "; установлен, но выключен — после обновления останется выключенным",
                        );
                    }
                    ("update", r)
                }
                None => ("installed", f.reason.clone()),
            }
        } else if !known {
            (
                "unavailable",
                "версия игры не определена — файл для неё не выбрать".to_string(),
            )
        } else if availability == "not-needed" {
            ("unavailable", format!("на {label} не нужен"))
        } else if availability == "unavailable" || !applies || (file_ids.is_empty() && pm.verified)
        {
            ("unavailable", format!("для {label} нет подходящего файла"))
        } else if !pm.verified {
            (
                "unverified",
                "страница мода не проверена (Nexus скрывает её фильтром 18+): номер файла не \
                 известен, выберите файл сами на странице мода"
                    .to_string(),
            )
        } else {
            let mut r = String::from("будет установлен");
            if archived.iter().any(|&a| a) {
                r.push_str("; файл из архива файлов Nexus");
            }
            if availability == "unverified" {
                r.push_str(&format!("; автор прямо не называет {label}"));
            }
            if !pm.root_files.is_empty() {
                r.push_str("; часть файлов — рядом с SkyrimSE.exe (папка Root)");
            }
            if let Some(c) = &pm.condition {
                r.push_str(&format!("; условие: {c}"));
            }
            if let Some(c) = &conflict {
                r.push_str(&format!(
                    "; в сборке есть {c} — они конфликтуют, поэтому не отмечен"
                ));
            }
            ("install", r)
        };
        let mut reason = reason;
        if let (Some(note), "install" | "update") = (tool_note(pm), state) {
            reason.push_str("; ");
            reason.push_str(&note);
        }
        let selected = state == "install"
            && matches!(pm.entry.tier, "required" | "recommended")
            && conflict.is_none();
        let fomod = file.is_some()
            && hint
                .as_deref()
                .is_some_and(|h| h.to_lowercase().contains("fomod"));
        items.push(StarterPlanItem {
            id: pm.entry.id.clone(),
            name: pm.entry.name.clone(),
            tier: pm.entry.tier,
            state,
            installed_as: found.as_ref().and_then(|f| f.folder.clone()),
            disabled: found.as_ref().is_some_and(|f| !f.enabled),
            reason,
            file,
            fomod,
            root_files: !pm.root_files.is_empty(),
            requires: pm
                .requires
                .iter()
                .filter(|r| ids.contains(r.as_str()))
                .cloned()
                .collect(),
            selected,
        });
        infos.push(ItemInfo {
            mod_id,
            file_ids,
            root_files: pm.root_files.clone(),
            archived,
            sizes,
            tool_note: tool_note(pm),
        });
    }
    let total_bytes = items
        .iter()
        .filter(|i| i.selected)
        .filter_map(|i| i.file.as_ref()?.size_bytes)
        .sum();

    let mut notes = Vec::new();
    match (&snap.runtime.note, manifest.runtime_notes.get(rt)) {
        (Some(n), _) => notes.push(n.clone()),
        (None, Some(n)) => notes.push(format!("{label}: {n}")),
        _ => {}
    }
    let acc = env.account;
    if !acc.connected {
        notes.push(
            "Nexus Mods не подключён: подключите аккаунт в «Настройках», чтобы DXMod скачал файлы \
             набора. Архивы, которые уже лежат в загрузках, ставятся и без него."
                .to_string(),
        );
    } else if let Some(e) = &acc.error {
        notes.push(format!("Nexus Mods сейчас недоступен: {e}"));
    } else if acc.premium {
        notes.push("Nexus Premium: DXMod сам скачает файлы набора, один за другим.".to_string());
    } else {
        let mut n = String::from(
            "Бесплатный аккаунт Nexus: DXMod откроет страницу каждого файла — нажмите там «Mod \
             Manager Download», и DXMod поставит файл сам. Ссылку должен принять DXMod: включите \
             обработчик nxm-ссылок в «Настройках», иначе её откроет другой менеджер модов.",
        );
        if env.nxm_registered == Some(false) {
            n.push_str(" Сейчас nxm-ссылки открывает другая программа.");
        }
        notes.push(n);
    }
    if env.vcredist == Some(false) {
        notes.push(
            "Не найден Microsoft Visual C++ 2015–2022 x64: он нужен многим SKSE-плагинам набора. \
             Установите его: https://aka.ms/vs/17/release/vc_redist.x64.exe"
                .to_string(),
        );
    }
    if items.iter().any(|i| i.state == "install") {
        notes.push(
            "После установки запустите сортировку плагинов (LOOT): USSEP, SkyUI и MCM Helper \
             встанут на свои места."
                .to_string(),
        );
    }
    (
        StarterPlan {
            runtime: rt,
            game_version: snap.runtime.game_version.clone(),
            premium: acc.usable() && acc.premium,
            connected: acc.connected,
            items,
            total_bytes,
            notes,
        },
        infos,
    )
}

/// The runtime of a session's build (`SkyrimSE.exe` version, store, PE marks).
pub(crate) fn session_runtime(s: &crate::state::Session) -> DetectedRuntime {
    let g = &s.instance.game;
    let store = if g.exe_exists {
        pe_store(&g.path.join("SkyrimSE.exe"))
    } else {
        PeStore::Unknown
    };
    detect_runtime(g.exe_exists, s.game_version.as_deref(), g.variant, store)
}

/// (Nexus mod id, file ids) of every pack mod the plan can install on runtime `rt`: a
/// verified entry for this runtime (`appliesTo`) with file ids and an availability other than
/// `unavailable` / `not-needed`.
pub(crate) fn pack_files(manifest: &Manifest, rt: &str) -> Vec<(i64, Vec<i64>)> {
    if rt == UNKNOWN_RUNTIME {
        return Vec::new();
    }
    manifest
        .mods
        .iter()
        .filter(|m| m.verified)
        .filter(|m| m.applies_to.as_ref().is_none_or(|a| a.iter().any(|x| x == rt)))
        .filter(|m| {
            !matches!(
                m.availability.get(rt).map(String::as_str),
                Some("unavailable" | "not-needed")
            )
        })
        .filter_map(|m| {
            let ids = m.file_ids.get(rt).filter(|v| !v.is_empty())?;
            Some((m.entry.nexus_mod_id?, ids.clone()))
        })
        .collect()
}

/// The framework of `data/frameworks.json` (the requirements check) a pack item is: the same
/// id, or a known alias; `None` for items the check does not know (po3's Tweaks, USSEP…).
fn framework_of(pack_id: &str) -> Option<&'static str> {
    let id = match pack_id {
        "skse64" => "skse",
        "po3-papyrus-extender" => "papyrus-extender",
        "consoleutil-ng" => "consoleutil",
        other => other,
    };
    doryx_insight::data::framework(id).map(|f| f.id.as_str())
}

/// What the starter pack says a Nexus mod requires, as declared needs for the requirements
/// check (framework id, Russian reason): SkyUI needs SKSE64 although its scripts are packed in
/// its BSA, which the check does not read yet. Empty for mods outside the pack.
pub(crate) fn pack_requires(manifest: &Manifest, mod_id: i64) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for pm in manifest.mods.iter().filter(|m| m.entry.nexus_mod_id == Some(mod_id)) {
        for r in &pm.requires {
            let Some(fw) = framework_of(r) else { continue };
            if out.iter().any(|(id, _)| id == fw) {
                continue;
            }
            out.push((
                fw.to_string(),
                format!("стартовый набор DXMod: «{}» без него не работает", pm.entry.name),
            ));
        }
    }
    out
}

/// The pack picks a different file (or none) for this item per game version (`fileIds` differ
/// between the runtimes): SKSE, USSEP, Engine Fixes, PapyrusUtil… A newer Nexus file of such a
/// mod may well be for another game. Items with the same file everywhere (SPID, SkyUI,
/// Address Library's all-in-one file) are not.
pub(crate) fn runtime_specific(pm: &PackMod) -> bool {
    let files = |rt: &str| pm.file_ids.get(rt).cloned().unwrap_or_default();
    let first = files(RUNTIMES[0]);
    RUNTIMES.iter().any(|rt| files(rt) != first)
}

/// The starter-pack mods among `mod_ids` on runtime `rt` (see `doryx_nexus::updates`): the
/// version (files cache) of the pack's first file for `rt` — the file the plan installs —,
/// whether the item is [`runtime_specific`], and whether that file is archived on Nexus (the
/// files cache when it knows the category, else the pack's `availability`, see
/// [`file_archived`]). Mods outside the pack, or without a file for `rt`, are absent;
/// `version: None` = the pack has a file whose version is not known yet.
pub(crate) fn pack_latest(
    manifest: &Manifest,
    rt: &str,
    cache: &FilesCache,
    mod_ids: &HashSet<i64>,
) -> BTreeMap<i64, PackPin> {
    // (runtime-specific, the pack calls this runtime's file archived) per Nexus mod id.
    let info: HashMap<i64, (bool, bool)> = manifest
        .mods
        .iter()
        .filter_map(|m| {
            let pack_archived = m.availability.get(rt).is_some_and(|a| a == "archived");
            Some((m.entry.nexus_mod_id?, (runtime_specific(m), pack_archived)))
        })
        .collect();
    pack_files(manifest, rt)
        .into_iter()
        .filter(|(m, _)| mod_ids.contains(m))
        .map(|(m, fids)| {
            let version = cache
                .file(m, fids[0])
                .and_then(|f| f.version.as_deref())
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string);
            let (runtime_specific, pack_archived) = info.get(&m).copied().unwrap_or((true, false));
            let archived = file_archived(cache, Some(m), fids[0], pack_archived);
            (m, PackPin { version, runtime_specific, archived })
        })
        .collect()
}

impl Core {
    /// Sets how DXMod opens web pages (the app: the default browser).
    pub fn set_url_opener(&self, opener: UrlOpener) {
        *lock(&self.starter.opener) = Some(opener);
    }

    /// The detected runtime of the open build.
    pub(crate) fn detected_runtime(&self) -> AppResult<DetectedRuntime> {
        self.with_session(|s| Ok(session_runtime(s)))
    }

    /// The starter-pack mods among `mod_ids` for the runtime `rt` (see [`pack_latest`]);
    /// `fetch`: files lists the cache lacks are read from Nexus first.
    pub(crate) fn pack_latest_versions(
        &self,
        rt: &str,
        mod_ids: &HashSet<i64>,
        fetch: bool,
    ) -> BTreeMap<i64, PackPin> {
        if rt == UNKNOWN_RUNTIME || mod_ids.is_empty() {
            return BTreeMap::new();
        }
        let manifest = Manifest::load();
        let wanted: Vec<(i64, Vec<i64>)> = pack_files(&manifest, rt)
            .into_iter()
            .filter(|(m, _)| mod_ids.contains(m))
            .collect();
        let cache = self.starter_files(fetch && !wanted.is_empty(), &wanted);
        pack_latest(&manifest, rt, &cache, mod_ids)
    }

    /// Every starter-pack mod for the runtime of session `s`, for the mods list's update badge:
    /// [`pack_latest`] over the files cache as it is on disk (no network, never waiting for a
    /// running fetch). Recomputed only when the session, its game version or the files cache
    /// file changes; empty for an unknown runtime.
    pub(crate) fn pack_latest_for_list(
        &self,
        s: &crate::state::Session,
    ) -> Arc<BTreeMap<i64, PackPin>> {
        let path = self.files_cache_path();
        let stamp = std::fs::metadata(&path)
            .ok()
            .map(|m| (m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH)));
        let mut slot = lock(&self.starter.list_latest);
        if let Some(c) = slot.as_ref().filter(|c| {
            c.session == s.id && c.game_version == s.game_version && c.stamp == stamp
        }) {
            return c.latest.clone();
        }
        let rt = session_runtime(s);
        let latest = if rt.key == UNKNOWN_RUNTIME {
            BTreeMap::new()
        } else {
            let manifest = Manifest::load();
            let ids: HashSet<i64> = pack_files(&manifest, rt.key).iter().map(|(m, _)| *m).collect();
            pack_latest(&manifest, rt.key, &FilesCache::read(&path), &ids)
        };
        let latest = Arc::new(latest);
        *slot = Some(ListLatest {
            session: s.id,
            game_version: s.game_version.clone(),
            stamp,
            latest: latest.clone(),
        });
        latest
    }

    /// `newestVersion` for the `meta.ini` of a new install of Nexus mod `mod_id` (installed
    /// `version`): for a [`runtime_specific`] starter-pack mod with a file for the build's
    /// runtime the version of that file (from the files cache, no network), or the installed
    /// version when the cache does not know it yet — Nexus' newest may be for another game
    /// (SKSE 2.3.1). `None` for any other mod, other pack mods included (the download's
    /// `newestVersion`, Nexus' version, stays, as for any mod).
    pub(crate) fn pack_newest_version(&self, mod_id: i64, version: &str) -> Option<String> {
        if mod_id <= 0 {
            return None;
        }
        let rt = self.detected_runtime().ok()?;
        let latest = self.pack_latest_versions(rt.key, &HashSet::from([mod_id]), false);
        let pin = latest.get(&mod_id).filter(|p| p.runtime_specific)?;
        match &pin.version {
            Some(v) => Some(v.clone()),
            None => {
                let v = version.trim();
                Some(if is_date_version(v) { String::new() } else { v.to_string() })
            }
        }
    }

    /// The build as the plan sees it.
    pub(crate) fn starter_snap(&self) -> AppResult<BuildSnap> {
        self.with_session(|s| {
            let g = &s.instance.game;
            let runtime = session_runtime(s);
            let mods = s
                .profile
                .mods
                .iter()
                .filter(|m| m.kind == ModKind::Regular && !m.is_separator)
                .map(|m| ModSnap {
                    name: m.name.clone(),
                    enabled: m.enabled,
                    path: m.path.clone(),
                    mod_id: m.meta.as_ref().and_then(crate::nexus::meta_page_id),
                    version: m.meta.as_ref().and_then(installed_version),
                    game_ok: crate::nexus::is_skyrim_se(
                        m.meta.as_ref().and_then(|x| x.game_name.as_deref()),
                    ),
                    has_root: s.quick(&m.name).has_root,
                })
                .collect();
            Ok(BuildSnap {
                mods,
                game_dir: g.path.clone(),
                data_dir: g.data_dir.clone(),
                overwrite: s.instance.paths.overwrite.clone(),
                runtime,
            })
        })
    }

    /// The account as the plan sees it (no network without a stored key).
    pub(crate) fn starter_account(&self) -> AccountView {
        match self.get_nexus_account() {
            Ok(a) => AccountView {
                connected: a.connected,
                premium: a.is_premium,
                error: a.error,
            },
            Err(e) => AccountView {
                connected: false,
                premium: false,
                error: Some(e.0),
            },
        }
    }

    pub(crate) fn files_cache_path(&self) -> PathBuf {
        self.nexus_dir().join(FILES_CACHE)
    }

    /// The files cache, refreshed from Nexus first when `fetch` (stale or missing mods only).
    fn starter_files(&self, fetch: bool, wanted: &[(i64, Vec<i64>)]) -> FilesCache {
        let _one = lock(&self.starter.cache);
        let path = self.files_cache_path();
        let mut cache = FilesCache::read(&path);
        if !fetch || wanted.is_empty() {
            return cache;
        }
        let client = match self.nexus_client() {
            Ok(c) => c,
            Err(e) => {
                self.log(&format!("starter: no Nexus client: {e}"));
                return cache;
            }
        };
        let log = |m: &str| self.log(m);
        if fetch_files(&client, &mut cache, wanted, doryx_nexus::now_secs(), &log) {
            let saved = serde_json::to_vec_pretty(&cache)
                .map_err(|e| e.to_string())
                .and_then(|b| {
                    if let Some(dir) = path.parent() {
                        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                    }
                    doryx_core::fsutil::atomic_write(&path, &b).map_err(|e| e.to_string())
                });
            if let Err(e) = saved {
                self.log(&format!("starter: {} not saved: {e}", path.display()));
            }
        }
        cache
    }

    /// `planStarterPack`.
    pub fn plan_starter_pack(&self) -> AppResult<StarterPlan> {
        self.wait_ready();
        Ok(self.starter_plan(true)?.0)
    }

    /// The plan plus the run's item details; `fetch`: Nexus file info may be read (else the
    /// cache only).
    pub(crate) fn starter_plan(&self, fetch: bool) -> AppResult<(StarterPlan, Vec<ItemInfo>)> {
        let manifest = Manifest::load();
        let snap = self.starter_snap()?;
        let account = self.starter_account();
        let rt = snap.runtime.key;
        let wanted: Vec<(i64, Vec<i64>)> = if rt == UNKNOWN_RUNTIME {
            Vec::new()
        } else {
            manifest
                .mods
                .iter()
                .filter_map(|m| {
                    let ids = m.file_ids.get(rt).filter(|v| !v.is_empty())?;
                    Some((m.entry.nexus_mod_id?, ids.clone()))
                })
                .collect()
        };
        let cache = self.starter_files(fetch && account.usable(), &wanted);
        let nxm_registered = (account.usable() && !account.premium)
            .then(|| self.get_nxm_handler().ok().map(|h| h.registered))
            .flatten();
        Ok(compute_plan(
            &manifest,
            &snap,
            &PlanEnv {
                account: &account,
                cache: &cache,
                nxm_registered,
                vcredist: vcredist_x64_present(),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_manifest_parses() {
        let entries = parse_manifest(EMBEDDED);
        assert!(entries.len() >= 10, "{}", entries.len());
        let skse = entries.iter().find(|e| e.id == "skse64").unwrap();
        assert_eq!(skse.tier, "required");
        assert_eq!(skse.nexus_mod_id, Some(30379));
        assert!(!skse.description.is_empty());
        assert!(skse.description.chars().count() <= MAX_DESCRIPTION + 1);
    }

    #[test]
    fn schema_1_is_lenient() {
        let text = r#"[{"id":"a","name":"A","tier":"Recommended","nexusId":"12"},
                      {"name":"B","required":true,"description":"Короткое описание."},
                      {"tier":"optional"}]"#;
        let e = parse_manifest(text);
        assert_eq!(e.len(), 2);
        assert_eq!((e[0].tier, e[0].nexus_mod_id), ("recommended", Some(12)));
        assert_eq!((e[1].id.as_str(), e[1].tier), ("B", "required"));
        assert_eq!(e[1].description, "Короткое описание.");
        assert!(parse_manifest("{oops").is_empty());
        let m = Manifest::parse(text);
        assert_eq!(m.mods.len(), 2);
        assert!(m.mods[0].file_ids.is_empty() && m.mods[0].verified);
    }

    #[test]
    fn schema_2_fields() {
        let m = Manifest::parse(EMBEDDED);
        assert_eq!(m.mods.len(), 30);
        let get = |id: &str| m.mods.iter().find(|x| x.entry.id == id).unwrap();
        let ef = get("engine-fixes");
        assert_eq!(ef.file_ids["1.6.1170"], [725753, 725261]);
        assert!(ef.file_ids["1.7.104"].is_empty());
        assert_eq!(ef.availability["1.7.104"], "unavailable");
        assert_eq!(ef.root_files, ["d3dx9_42.dll"]);
        assert_eq!(
            get("skse64").root_files,
            ["skse64_loader.exe", "skse64_<runtime>.dll"]
        );
        assert_eq!(
            get("bees").applies_to.as_deref(),
            Some(&["1.5.97".to_string()][..])
        );
        assert_eq!(get("bees").file_ids["1.5.97"], [795184, 795185]);
        assert!(!get("xpmsse").verified);
        assert_eq!(
            get("oar").requires,
            [
                "skse64",
                "address-library",
                "animation-queue-fix",
                "paired-animation-improvements"
            ]
        );
        assert_eq!(get("pandora").conflicts, ["nemesis"]);
        assert_eq!(m.excluded["nemesis"].0, Some(60033));
        // Signature files: the table, the manifest's plugins and telling dataFiles.
        assert_eq!(
            get("racemenu").signatures,
            [
                "RaceMenu.bsa",
                "RaceMenu.esp",
                "RaceMenuPlugin.esp",
                "SKSE/Plugins/skee64.dll"
            ]
        );
        assert_eq!(
            get("engine-fixes").signatures,
            ["SKSE/Plugins/EngineFixes.dll"]
        );
        assert_eq!(get("pandora").signatures, ["Pandora Behaviour Engine+.exe"]);
        assert!(get("skse64").signatures.is_empty());
        assert_eq!(m.install_order.first().map(String::as_str), Some("skse64"));
        assert!(m.install_order.last().unwrap().starts_with("@generated:"));
        assert!(m.runtime_notes["1.6.1170"].contains("733846"));
        // Every runtime key of every mod is a known runtime.
        for pm in &m.mods {
            for k in pm.file_ids.keys().chain(pm.availability.keys()) {
                assert!(RUNTIMES.contains(&k.as_str()), "{} {k}", pm.entry.id);
            }
        }
    }

    fn pe_with(sections: &[&str]) -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        b[0..2].copy_from_slice(b"MZ");
        b[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        b[0x86..0x88].copy_from_slice(&(sections.len() as u16).to_le_bytes());
        b[0x94..0x96].copy_from_slice(&0xF0u16.to_le_bytes());
        let table = 0x80 + 24 + 0xF0;
        for (i, s) in sections.iter().enumerate() {
            let o = table + i * 40;
            b[o..o + s.len()].copy_from_slice(s.as_bytes());
        }
        b
    }

    #[test]
    fn pe_store_marks() {
        assert_eq!(
            pe_sections(&pe_with(&[".text", ".bind"])).unwrap(),
            [".text", ".bind"]
        );
        assert_eq!(
            pe_store_of(&pe_with(&[".text", ".bind", ".rsrc"])),
            PeStore::Normal
        );
        assert_eq!(pe_store_of(&pe_with(&[".text", ".xbld"])), PeStore::MsStore);
        assert_eq!(pe_store_of(&pe_with(&["UPX0", "UPX1"])), PeStore::Packed);
        assert_eq!(pe_store_of(b"vanilla exe"), PeStore::Unknown);
        assert_eq!(pe_store_of(&[]), PeStore::Unknown);
        let windir = std::env::var_os("WINDIR").unwrap();
        assert_eq!(
            pe_store(&Path::new(&windir).join(r"System32\notepad.exe")),
            PeStore::Normal
        );
        assert_eq!(pe_store(Path::new(r"C:\no\such.exe")), PeStore::Unknown);
    }

    #[test]
    fn runtime_keys_from_fake_exe_versions() {
        use GameVariant::{Epic, Gog, Steam};
        let key = |v: Option<&str>, var| detect_runtime(true, v, var, PeStore::Normal);
        assert_eq!(key(Some("1.6.1170.0"), Steam).key, "1.6.1170");
        assert_eq!(key(Some("1.6.1170.0"), Steam).note, None);
        assert_eq!(
            key(Some("1.6.1170.0"), Steam).game_version.as_deref(),
            Some("1.6.1170.0")
        );
        assert_eq!(key(Some("1.7.104.0"), Steam).key, "1.7.104");
        assert_eq!(key(Some("1.5.97.0"), Steam).key, "1.5.97");
        assert_eq!(key(Some(" 1.6.1179.0 "), Gog).key, "gog-1.6.1179");
        // Store and version must both match.
        for (v, var) in [
            ("1.6.1179.0", Steam),
            ("1.6.1170.0", Gog),
            ("1.6.640.0", Steam),
            ("1.7.99.0", Steam),
            ("10.0.26100.1", Steam),
        ] {
            let r = key(Some(v), var);
            assert_eq!(r.key, UNKNOWN_RUNTIME, "{v}");
            let note = r.note.unwrap();
            assert!(
                note.contains(v) && note.contains("DLL-моды набора не ставятся"),
                "{note}"
            );
        }
        let r = key(None, Steam);
        assert!(
            r.note
                .unwrap()
                .starts_with("Не удалось прочитать версию SkyrimSE.exe")
        );
        let r = key(Some("1.6.1170.0"), Epic);
        assert!(r.note.unwrap().contains("Epic Games Store"));
        let r = detect_runtime(true, Some("1.6.1170.0"), Steam, PeStore::MsStore);
        assert!(r.note.unwrap().contains("Microsoft Store"));
        let r = detect_runtime(true, Some("1.6.1170.0"), Steam, PeStore::Packed);
        assert!(r.note.unwrap().contains("UPX"));
        let r = detect_runtime(false, None, Steam, PeStore::Unknown);
        assert!(r.note.unwrap().starts_with("В папке игры нет SkyrimSE.exe"));
        assert_eq!(runtime_label("gog-1.6.1179"), "GOG 1.6.1179");
        assert_eq!(
            game_rt("gog-1.6.1179"),
            Some(GameRt {
                v: [1, 6, 1179],
                gog: true
            })
        );
        assert_eq!(
            game_rt("1.5.97"),
            Some(GameRt {
                v: [1, 5, 97],
                gog: false
            })
        );
        assert_eq!(game_rt(UNKNOWN_RUNTIME), None);
    }

    #[test]
    fn address_library_and_skse_file_names() {
        assert_eq!(
            address_library_bin(Some("1.6.1170.0"), "1.6.1170").unwrap(),
            "versionlib-1-6-1170-0.bin"
        );
        assert_eq!(
            address_library_bin(None, "gog-1.6.1179").unwrap(),
            "versionlib-1-6-1179-0.bin"
        );
        assert_eq!(
            address_library_bin(Some("1.5.97.0"), "1.5.97").unwrap(),
            "version-1-5-97-0.bin"
        );
        assert_eq!(address_library_bin(None, UNKNOWN_RUNTIME), None);
        assert_eq!(skse_dll(Some("1.6.1170.0")).unwrap(), "skse64_1_6_1170.dll");
    }

    #[test]
    fn installed_versions_and_likeness() {
        let meta = |v: Option<&str>, file: Option<&str>| doryx_core::metaini::MetaIni {
            version: v.map(str::to_string),
            installation_file: file.map(str::to_string),
            ..Default::default()
        };
        assert_eq!(
            installed_version(&meta(Some("4.6"), None)).as_deref(),
            Some("4.6")
        );
        assert_eq!(
            installed_version(&meta(
                Some("d2025.11.19"),
                Some("D:/Downloads/PapyrusUtil AE SE - Scripting Utility Functions-13048-4-6-1705639805.zip")
            ))
            .as_deref(),
            Some("4.6")
        );
        assert_eq!(installed_version(&meta(Some("d2025.11.19"), None)), None);
        // A Nexus app archive name with a `v` version (the owner's Pandora).
        assert_eq!(
            installed_version(&meta(
                Some("d2026.9.4"),
                Some(
                    "D:/Downloads/Pandora Behaviour Engine v4.4.0-beta 133232 v4.4.0-beta \
                     2026-08-11T18-15Z UK35Xn22h.zip"
                )
            ))
            .as_deref(),
            Some("4.4.0-beta")
        );
        assert_eq!(v_version_of("Some Mod v2 notes.zip"), None);
        assert_eq!(
            installed_version(&meta(
                None,
                Some("Spell Perk Item Distributor 36869 7.3.3 2026-08-26T21-53Z rvwm2B1Z2.7z")
            ))
            .as_deref(),
            Some("7.3.3")
        );
        assert!(
            likeness("Scrambled Bugs", "Scrambled Bugs - Anniversary Edition")
                > likeness("Scrambled Bugs", "Vendor Respawn Fix")
        );
    }

    /// An empty build on runtime `rt` (no folders on disk).
    fn empty_snap(rt: &'static str) -> BuildSnap {
        let v = rt.strip_prefix("gog-").unwrap_or(rt);
        let none = PathBuf::from(r"C:\dxmod-no-such-folder");
        BuildSnap {
            mods: Vec::new(),
            game_dir: none.join("game"),
            data_dir: none.join("game").join("Data"),
            overwrite: none.join("overwrite"),
            runtime: DetectedRuntime {
                key: rt,
                game_version: Some(format!("{v}.0")),
                note: None,
            },
        }
    }

    fn plan_with(m: &Manifest, rt: &'static str, cache: &FilesCache) -> (StarterPlan, Vec<ItemInfo>) {
        let acc = AccountView::default();
        compute_plan(
            m,
            &empty_snap(rt),
            &PlanEnv {
                account: &acc,
                cache,
                nxm_registered: None,
                vcredist: None,
            },
        )
    }

    #[test]
    fn the_plan_puts_every_dependency_first() {
        let m = Manifest::parse(EMBEDDED);
        // The manifest's own installOrder has Pandora after Dyn FNIS AA, which requires it.
        let at = |id: &str| m.install_order.iter().position(|x| x == id).unwrap();
        assert!(at("pandora") > at("dyn-fnis-aa"));
        for rt in RUNTIMES {
            let (plan, infos) = plan_with(&m, rt, &FilesCache::default());
            assert_eq!(plan.items.len(), m.mods.len());
            assert_eq!(infos.len(), plan.items.len());
            let pos: HashMap<&str, usize> = plan
                .items
                .iter()
                .enumerate()
                .map(|(i, it)| (it.id.as_str(), i))
                .collect();
            for (i, it) in plan.items.iter().enumerate() {
                for r in &it.requires {
                    assert!(pos[r.as_str()] < i, "{rt}: {} before its dependency {r}", it.id);
                }
            }
            // Otherwise the manifest's order: only Pandora moved, right before Dyn FNIS AA.
            let ids: Vec<&str> = plan.items.iter().map(|i| i.id.as_str()).collect();
            let mut expected: Vec<&str> = m
                .install_order
                .iter()
                .map(String::as_str)
                .filter(|id| pos.contains_key(id) && *id != "pandora")
                .collect();
            let d = expected.iter().position(|x| *x == "dyn-fnis-aa").unwrap();
            expected.insert(d, "pandora");
            assert_eq!(ids, expected, "{rt}");
        }
        // Chains, a dependency listed later, a cycle (broken at its first item), unknown ids.
        let text = r#"{"mods":[
            {"id":"b","name":"B","requires":["a","nope"]},
            {"id":"a","name":"A","requires":["c"]},
            {"id":"c","name":"C"},
            {"id":"x","name":"X","requires":["y"]},
            {"id":"y","name":"Y","requires":["x"]},
            {"id":"z","name":"Z","requires":["z"]}],
            "installOrder":["b","a","c","x","y","z"]}"#;
        let m = Manifest::parse(text);
        let order: Vec<&str> = dependency_order(&m.mods, vec![0, 1, 2, 3, 4, 5])
            .into_iter()
            .map(|i| m.mods[i].entry.id.as_str())
            .collect();
        // `z` (requires only itself) is ready before the x/y cycle, which then goes in order.
        assert_eq!(order, ["c", "a", "b", "z", "x", "y"]);
        // An order that already fits is kept as it is.
        assert_eq!(dependency_order(&m.mods, vec![2, 1, 0, 5]), [2, 1, 0, 5]);
    }

    fn cached(mod_id: i64, files: &[(i64, &str, &str)]) -> (i64, CachedMod) {
        (
            mod_id,
            CachedMod {
                at: 0,
                files: files
                    .iter()
                    .map(|&(file_id, version, category)| CachedFile {
                        file_id,
                        name: format!("File {file_id}"),
                        version: Some(version.into()),
                        size_bytes: Some(1),
                        category: category.into(),
                    })
                    .collect(),
                missing: Vec::new(),
            },
        )
    }

    #[test]
    fn archived_is_decided_per_file_from_nexus() {
        let m = Manifest::parse(EMBEDDED);
        let item = |plan: &StarterPlan, infos: &[ItemInfo], id: &str| -> (String, ItemInfo) {
            let k = plan.items.iter().position(|i| i.id == id).unwrap();
            (plan.items[k].reason.clone(), infos[k].clone())
        };
        // Without Nexus data: the pack's availability (USSEP 4.3.8a is archived on 1.6.1170).
        let (plan, infos) = plan_with(&m, "1.6.1170", &FilesCache::default());
        let (reason, ussep) = item(&plan, &infos, "ussep");
        assert!(ussep.is_archived(733846) && reason.contains("архива файлов Nexus"), "{reason}");
        let (reason, skyui) = item(&plan, &infos, "skyui");
        assert!(!skyui.is_archived(749043) && !reason.contains("архива"), "{reason}");
        // Nexus says otherwise: SkyUI's file was archived after the pack was checked, USSEP's
        // is a current file again.
        let cache = FilesCache {
            mods: BTreeMap::from([
                cached(266, &[(733846, "4.3.8a", "main")]),
                cached(12604, &[(749043, "5.2SE", "archived")]),
            ]),
        };
        let (plan, infos) = plan_with(&m, "1.6.1170", &cache);
        let (reason, ussep) = item(&plan, &infos, "ussep");
        assert!(!ussep.is_archived(733846) && !reason.contains("архива"), "{reason}");
        let (reason, skyui) = item(&plan, &infos, "skyui");
        assert!(skyui.is_archived(749043) && reason.contains("архива файлов Nexus"), "{reason}");
        assert_eq!(
            crate::starter::run::file_page_url(12604, 749043, skyui.is_archived(749043)),
            "https://www.nexusmods.com/skyrimspecialedition/mods/12604?tab=files&file_id=749043&category=archived"
        );
        // Per file: Engine Fixes has two archives; only the one Nexus archived says so.
        let cache = FilesCache {
            mods: BTreeMap::from([cached(17230, &[(725753, "7.0.20", "main"), (725261, "7", "archived")])]),
        };
        let (plan, infos) = plan_with(&m, "1.6.1170", &cache);
        let (_, ef) = item(&plan, &infos, "engine-fixes");
        assert_eq!(ef.archived, [false, true]);
        assert!(!ef.is_archived(725753) && ef.is_archived(725261) && !ef.is_archived(1));
        // An unknown category keeps the pack's value.
        let other = FilesCache {
            mods: BTreeMap::from([cached(266, &[(733846, "4.3.8a", "other")])]),
        };
        assert!(file_archived(&other, Some(266), 733846, true));
        assert!(!file_archived(&other, Some(266), 733846, false));
        assert!(file_archived(&FilesCache::default(), None, 1, true));
    }

    #[test]
    fn pack_mods_latest_version_is_the_file_of_the_game_version() {
        let m = Manifest::parse(EMBEDDED);
        let cache = FilesCache {
            mods: BTreeMap::from([
                // SKSE: the 1.6.1170 file of the pack and Nexus' newest (1.7.104 only).
                cached(30379, &[(792256, "2.2.8", "old"), (795992, "2.3.1", "main")]),
                cached(266, &[(733846, "4.3.8a", "archived"), (800977, "4.3.9c", "main")]),
            ]),
        };
        let ids = HashSet::from([30379, 266, 13048, 17230, 106441, 36869, 424242]);
        let got = pack_latest(&m, "1.6.1170", &cache, &ids);
        let pin = |v: Option<&str>, runtime_specific: bool, archived: bool| PackPin {
            version: v.map(str::to_string),
            runtime_specific,
            archived,
        };
        assert_eq!(
            got,
            BTreeMap::from([
                // USSEP 4.3.8a: archived on Nexus (and in the pack's data).
                (266, pin(Some("4.3.8a"), true, true)),
                (13048, pin(None, true, false)), // PapyrusUtil: version not known yet
                (17230, pin(None, true, false)), // Engine Fixes: no file for 1.7.104
                (30379, pin(Some("2.2.8"), true, false)), // SKSE's 792256 is "old", not archived
                (36869, pin(None, false, false)), // SPID: one file for every game version
            ]),
            "BEES (not needed on 1.6.1170) and mods outside the pack are absent"
        );
        // 1.7.104: the newest files are the pack's files; Engine Fixes has none for 1.7.104.
        let got = pack_latest(&m, "1.7.104", &cache, &ids);
        assert_eq!(got.get(&30379), Some(&pin(Some("2.3.1"), true, false)));
        assert_eq!(got.get(&266), Some(&pin(Some("4.3.9c"), true, false)));
        // Without Nexus data the pack's own word decides: USSEP's 1.6.1170 file is archived.
        let none = pack_latest(&m, "1.6.1170", &FilesCache::default(), &ids);
        assert!(none[&266].archived && !none[&30379].archived);
        assert!(!got.contains_key(&17230));
        assert!(pack_latest(&m, UNKNOWN_RUNTIME, &cache, &ids).is_empty());
        // XPMSSE (unverified, no files) is never in it.
        assert!(pack_files(&m, "1.6.1170").iter().all(|(id, _)| *id != 1988));
        // Which pack items are runtime-specific (their files differ by game version).
        let specific: Vec<&str> = m
            .mods
            .iter()
            .filter(|x| runtime_specific(x))
            .map(|x| x.entry.id.as_str())
            .collect();
        for id in ["skse64", "ussep", "engine-fixes", "papyrusutil", "bees", "racemenu"] {
            assert!(specific.contains(&id), "{id}: {specific:?}");
        }
        for id in ["spid", "kid", "bos", "skyui", "po3-tweaks", "address-library", "pandora"] {
            assert!(!specific.contains(&id), "{id}: {specific:?}");
        }
    }
}
