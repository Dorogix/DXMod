//! «Рецепты», stage D1: reading a `.dxrecipe` (the zip [`super::export`] writes). Read-only.
//!
//! - `recipe.json` first by its head: `format` must be `dxmod-recipe`, `schema` at most
//!   [`super::export::SCHEMA`] (newer: «обновите DXMod»), `game.id` `skyrimse`; then as a whole,
//!   through owned mirrors of the writer's types that ignore unknown fields. A source of a type this
//!   DXMod does not know stays a line ([`Source::Unknown`]), it does not break the recipe.
//! - Every entry name is checked: no absolute path, no `..`. Every mod name must be a plain folder
//!   name (no `\ / : * ? " < > |`, no device name, no trailing dot or space), each once.
//! - Sizes are capped while reading (a zip bomb ends at the cap): `recipe.json`, each print, all
//!   prints together, `README.txt` (kept up to [`README_CAP`]).
//! - Prints (`prints/<mod>.tsv`, `path\tsize`) are summed: the size of a mod once installed. A
//!   bundled mod's files (`files/mods/<mod>/…`) are listed with size and CRC-32 from the central
//!   directory (nothing is unpacked).
//! - A collection's line («Коллекции Nexus» E4) may carry its binary patches (`patches`: the file,
//!   the CRC-32 the author patched, the `.diff` entry — kept only when the zip has it), its author's
//!   file list (`hashes`, Replicate: the policy is then always «exact») and a Nexus source's
//!   `policy` (`exact` / `latest` / `prefer`; anything else is «exact»).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufReader, Read};
use std::path::Path;

use doryx_core::text::{eq_fold, fold_case};
use serde::{Deserialize, Serialize};

use super::export::{FORMAT, SCHEMA};
use super::scan::{PROFILE_INIS, web_link};
use crate::api::RecipeCheckState;

pub const NOT_RECIPE: &str = "Это не рецепт DXMod: нужен файл .dxrecipe.";
pub const NEWER: &str = "Рецепт сделан более новой версией DXMod: обновите DXMod.";
pub const OTHER_GAME: &str = "Рецепт сделан для другой игры: DXMod ставит рецепты только для Skyrim Special Edition.";
pub const NO_PATH: &str = "Выберите файл рецепта.";
/// The game a recipe is for.
pub const GAME_ID: &str = "skyrimse";
/// Most entries a recipe may hold.
pub const MAX_ENTRIES: usize = 1_000_000;
/// Most bytes of `recipe.json`.
pub const MAX_JSON: u64 = 64 << 20;
/// Most bytes of one print.
pub const MAX_PRINT: u64 = 64 << 20;
/// Most bytes of all prints together.
pub const MAX_PRINTS: u64 = 1 << 30;
/// `README.txt` kept up to this many bytes.
pub const README_CAP: usize = 20 * 1024;
pub const BUNDLE_PREFIX: &str = "files/mods/";
pub const OVERWRITE_PREFIX: &str = "files/overwrite/";

/// The source types schema 1 knows.
const KNOWN_SOURCES: [&str; 7] = ["nexus", "manual", "bundle", "generated", "game", "dxmod", "base"];

/// «Рецепт повреждён: …».
pub fn damaged(what: &str) -> String {
    format!("Рецепт повреждён: {what}.")
}

// ---------------------------------------------------------------- mirrors of `recipe.json`

/// Only what tells a recipe from another file.
#[derive(Deserialize)]
struct Head {
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    schema: Option<serde_json::Value>,
    #[serde(default)]
    game: Option<HeadGame>,
}

#[derive(Deserialize)]
struct HeadGame {
    #[serde(default)]
    id: Option<String>,
}

fn yes() -> bool {
    true
}

/// `recipe.json` (schema 1; unknown fields ignored).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeIn {
    pub format: String,
    pub schema: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub dxmod: String,
    pub game: GameIn,
    #[serde(default)]
    pub adult: Option<bool>,
    #[serde(default)]
    pub base: Option<BaseIn>,
    #[serde(default)]
    pub profile: ProfileIn,
    #[serde(default)]
    pub mod_order: Option<String>,
    #[serde(default)]
    pub mods: Vec<LineIn>,
    #[serde(default)]
    pub plugins: PluginsIn,
    #[serde(default)]
    pub overwrite: Option<String>,
    /// «Коллекции Nexus»: what a recipe made from a collection carries beyond schema 1 (absent in
    /// other recipes).
    #[serde(default)]
    pub collection: Option<CollectionIn>,
}

/// `recipe.json` → `collection` (stage E1 writes it; only what the install uses is read).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionIn {
    /// The collection's name (recipes of E1 before E2 lack it: the recipe's name then).
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub revision: Option<u32>,
    /// Vortex's `pluginRules`: `{ plugins: [{ name, group?, after? }], groups: [...] }`; kept as it
    /// came (an `after` entry is a name or `{ name, … }`).
    #[serde(default)]
    pub plugin_rules: Option<serde_json::Value>,
    #[serde(default)]
    pub ini_tweaks: Vec<IniTweakIn>,
}

/// One of a collection's «INI Tweaks».
#[derive(Debug, Clone, Default, Deserialize)]
pub struct IniTweakIn {
    /// The file name (as in the collection's `INI Tweaks` folder).
    #[serde(default)]
    pub name: String,
    /// The entry inside the recipe.
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub optional: bool,
}

/// A plugin rule of a collection: `plugin` loads after `after`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfterRule {
    pub plugin: String,
    pub after: String,
}

fn rule_name(v: &serde_json::Value) -> Option<String> {
    v.as_str()
        .or_else(|| v.get("name").and_then(serde_json::Value::as_str))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl CollectionIn {
    /// The `after` rules of the collection's plugins (each pair once, case-insensitively; a
    /// plugin after itself dropped).
    pub fn after_rules(&self) -> Vec<AfterRule> {
        let mut out: Vec<AfterRule> = Vec::new();
        let mut seen: HashSet<(String, String)> = HashSet::new();
        let plugins = self.plugin_rules.as_ref().and_then(|r| r.get("plugins")).and_then(|p| p.as_array());
        for p in plugins.into_iter().flatten() {
            let Some(plugin) = rule_name(p) else { continue };
            for a in p.get("after").and_then(|a| a.as_array()).into_iter().flatten() {
                let Some(after) = rule_name(a) else { continue };
                if eq_fold(&plugin, &after)
                    || !seen.insert((fold_case(&plugin).into_owned(), fold_case(&after).into_owned()))
                {
                    continue;
                }
                out.push(AfterRule { plugin: plugin.clone(), after });
            }
        }
        out
    }

    /// LOOT groups the collection uses (its group rules and the plugins put in a group): not
    /// carried over.
    pub fn groups(&self) -> usize {
        let Some(r) = self.plugin_rules.as_ref() else { return 0 };
        let defined = r.get("groups").and_then(|g| g.as_array()).map_or(0, Vec::len);
        let assigned = r
            .get("plugins")
            .and_then(|p| p.as_array())
            .into_iter()
            .flatten()
            .filter(|p| p.get("group").and_then(serde_json::Value::as_str).is_some_and(|g| !g.trim().is_empty()))
            .count();
        defined + assigned
    }
}

/// The profile INI an INI tweak changes, as [`PROFILE_INIS`] spells it: `<имя> [Skyrim].ini` →
/// `Skyrim.ini`. `Err`: what its name names (`Что-то.ini`, or empty without brackets).
pub fn tweak_target(name: &str) -> Result<&'static str, String> {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = file
        .len()
        .checked_sub(4)
        .filter(|&at| file.is_char_boundary(at) && file[at..].eq_ignore_ascii_case(".ini"))
        .map_or(file, |at| &file[..at])
        .trim_end();
    let named = stem
        .strip_suffix(']')
        .and_then(|s| s.rfind('[').map(|at| s[at + 1..].trim()))
        .filter(|s| !s.is_empty())
        .map(|s| format!("{s}.ini"));
    match named {
        Some(n) => PROFILE_INIS.iter().find(|k| eq_fold(k, &n)).copied().ok_or(n),
        None => Err(String::new()),
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct GameIn {
    pub id: String,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub needs: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BaseIn {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub day: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub mods: usize,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSettingsIn {
    #[serde(default)]
    pub local_saves: Option<bool>,
    #[serde(default)]
    pub local_settings: Option<bool>,
    #[serde(default)]
    pub automatic_archive_invalidation: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ProfileIn {
    #[serde(default)]
    pub name: String,
    /// INI name → path inside the zip.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub settings: ProfileSettingsIn,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LineIn {
    pub name: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Read on its own: a type this DXMod does not know is kept as such.
    #[serde(default)]
    pub source: Option<serde_json::Value>,
    #[serde(default)]
    pub fomod: Option<FomodIn>,
    #[serde(default)]
    pub print: Option<String>,
    /// «Коллекции Nexus» E4: binary patches of the mod's files.
    #[serde(default)]
    pub patches: Vec<PatchIn>,
    /// E4 «как у автора» (Replicate): the author's file list.
    #[serde(default)]
    pub hashes: Vec<HashIn>,
}

/// A collection's binary patch of one file of a mod.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct PatchIn {
    /// The file inside the mod (`\` or `/`), as the collection names it.
    #[serde(default)]
    pub path: String,
    /// The CRC-32 of the file the author patched (8 hex digits).
    #[serde(default)]
    pub crc32: String,
    /// The `.diff` entry of the recipe; `None`: the recipe does not have it.
    #[serde(default)]
    pub diff: Option<String>,
}

/// One file of the author's list: its place in the mod and its hash.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct HashIn {
    #[serde(default)]
    pub path: String,
    /// Hex, any case.
    #[serde(default)]
    pub md5: Option<String>,
    /// XXH64 (seed 0), 8 bytes big-endian in base64.
    #[serde(default)]
    pub xxh64: Option<String>,
}

/// A Nexus source's update policy (a collection's `updatePolicy`, stage E4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    /// The file named.
    #[default]
    Exact,
    /// The newest of the file's update chain on Nexus.
    Latest,
    /// The file named, unless it is archived on Nexus or does not download.
    Prefer,
}

impl Policy {
    fn of(s: Option<&str>) -> Policy {
        match s.map(|p| p.trim().to_ascii_lowercase()).as_deref() {
            Some("latest") => Policy::Latest,
            Some("prefer") => Policy::Prefer,
            _ => Policy::Exact,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct FomodStepIn {
    #[serde(default)]
    pub step: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FomodIn {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub archive: String,
    #[serde(default)]
    pub steps: Vec<FomodStepIn>,
    /// Per step, the options' positions in their group (`-1`: not known), as a collection records
    /// them; absent in DXMod's own records.
    #[serde(rename = "optionIdx", default)]
    pub option_idx: Option<Vec<Vec<i64>>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LockedIn {
    pub name: String,
    #[serde(default)]
    pub index: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PluginsIn {
    #[serde(default)]
    pub loadorder: Vec<String>,
    #[serde(default)]
    pub active: Vec<String>,
    #[serde(default)]
    pub locked: Vec<LockedIn>,
}

/// `source` of a line, as the writer's `SourceJson` writes it.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum SourceIn {
    #[serde(rename_all = "camelCase")]
    Nexus {
        mod_id: i64,
        #[serde(default)]
        file_id: Option<i64>,
        #[serde(default)]
        file_name: Option<String>,
        #[serde(default)]
        version: Option<String>,
        #[serde(default)]
        size: Option<u64>,
        #[serde(default)]
        md5: Option<String>,
        #[serde(default)]
        policy: Option<String>,
        #[serde(default)]
        state: Option<String>,
        #[serde(default)]
        page_name: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Manual {
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        file_name: Option<String>,
        #[serde(default)]
        size: Option<u64>,
        /// The author's instructions (absent in recipes written before collections).
        #[serde(default)]
        instructions: Option<String>,
    },
    Bundle {
        path: String,
        #[serde(default)]
        bytes: u64,
    },
    Generated {
        #[serde(default)]
        tool: String,
    },
    Game {
        #[serde(default)]
        needs: String,
    },
    Dxmod {
        #[serde(default)]
        feature: String,
    },
    Base,
}

// ------------------------------------------------------------------------ the read recipe

/// A file of a bundled mod, as the zip's central directory lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleFile {
    /// Path inside the mod, `/` separators.
    pub rel: String,
    pub size: u64,
    pub crc32: u32,
}

/// Where a line's mod comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Nexus {
        mod_id: i64,
        file_id: Option<i64>,
        file_name: Option<String>,
        version: Option<String>,
        /// The archive's size.
        size: Option<u64>,
        md5: Option<String>,
        /// The author's check (stage C); `None`: not checked (or a state this DXMod does not know).
        state: Option<RecipeCheckState>,
        page_name: Option<String>,
        /// A collection's policy (E4); DXMod's own recipes: «exact».
        policy: Policy,
    },
    Manual {
        /// A web address only (`http(s)://`); anything else is dropped.
        url: Option<String>,
        file_name: Option<String>,
        size: Option<u64>,
        /// The author's instructions for getting the file; `None`: none.
        instructions: Option<String>,
    },
    Bundle {
        /// The files in the zip under the source's path.
        files: Vec<BundleFile>,
        bytes: u64,
        /// Their folder in the zip as spelled there (`files/mods/<name>/`; empty without files):
        /// an entry's name is this plus [`BundleFile::rel`].
        dir: String,
    },
    Generated {
        tool: String,
    },
    Game {
        needs: String,
    },
    Dxmod {
        feature: String,
    },
    Base,
    /// A source of a type this DXMod does not know (a newer one): its `type`, if any.
    Unknown(Option<String>),
    /// A source of a known type that cannot be read (a field missing or of another kind).
    Broken,
    /// No source at all (a separator, or a broken line).
    None,
}

/// One line of the recipe, in its order (lowest priority first).
#[derive(Debug, Clone)]
pub struct Line {
    /// The folder name in the author's build.
    pub name: String,
    pub separator: bool,
    pub enabled: bool,
    pub source: Source,
    pub fomod: Option<FomodIn>,
    /// The sum of the sizes in the line's print, and its files.
    pub print_bytes: Option<u64>,
    pub print_files: Option<u64>,
    /// E4: the collection's binary patches of the mod's files (a `.diff` the zip lacks: `None`).
    pub patches: Vec<PatchIn>,
    /// E4 «как у автора»: the author's file list (non-empty: no installer, the policy «exact»).
    pub hashes: Vec<HashIn>,
}

/// A `.dxrecipe`, read.
#[derive(Debug, Clone)]
pub struct RecipeFile {
    pub json: RecipeIn,
    pub lines: Vec<Line>,
    /// `README.txt` (capped at [`README_CAP`], «…» added when cut).
    pub readme: Option<String>,
    /// The profile INIs the zip carries (known names only, in [`PROFILE_INIS`] order).
    pub inis: Vec<String>,
    /// Files under `files/overwrite/` (when `overwrite` names it).
    pub overwrite_files: usize,
    /// Their sizes as the zip's central directory states them (summed without an overflow).
    pub overwrite_bytes: u64,
}

/// A plain folder or file name Windows keeps as it is.
pub fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 255
        && name != "."
        && name != ".."
        && !name.ends_with(['.', ' '])
        && !name.starts_with(' ')
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        && !super::export::device_name(name)
}

/// An entry name that stays inside the zip: relative, no `..`, no drive.
pub fn safe_entry(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['/', '\\'])
        && !name.contains(['\0', ':'])
        && name.split(['/', '\\']).all(|c| c != "..")
}

pub(super) type Zip = zip::ZipArchive<BufReader<std::fs::File>>;

/// Reads entry `index` up to `cap` bytes; more is an error.
pub(super) fn read_capped(z: &mut Zip, index: usize, cap: u64, what: &str) -> Result<Vec<u8>, String> {
    let e = z
        .by_index(index)
        .map_err(|e| damaged(&format!("{what} не читается ({e})")))?;
    if e.size() > cap {
        return Err(damaged(&format!("{what} слишком большой")));
    }
    let mut data = Vec::with_capacity(e.size().min(cap) as usize);
    e.take(cap + 1)
        .read_to_end(&mut data)
        .map_err(|err| damaged(&format!("{what} не читается ({err})")))?;
    if data.len() as u64 > cap {
        return Err(damaged(&format!("{what} слишком большой")));
    }
    Ok(data)
}

/// The sum of the sizes in a print and its files (malformed lines are skipped).
pub fn print_sum(data: &[u8]) -> (u64, u64) {
    let text = String::from_utf8_lossy(data);
    let mut bytes = 0u64;
    let mut files = 0u64;
    for line in text.lines() {
        if let Some((_, size)) = line.rsplit_once('\t')
            && let Ok(n) = size.trim().parse::<u64>()
        {
            bytes = bytes.saturating_add(n);
            files += 1;
        }
    }
    (bytes, files)
}

/// `README.txt` cut to [`README_CAP`] bytes at a character boundary.
pub fn cap_readme(data: &[u8]) -> String {
    let text = String::from_utf8_lossy(data);
    let text = text.trim_start_matches('\u{feff}');
    if text.len() <= README_CAP {
        return text.to_string();
    }
    let mut end = README_CAP;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\r\n…", text[..end].trim_end())
}

fn state_of(s: Option<&str>) -> Option<RecipeCheckState> {
    serde_json::from_value(serde_json::Value::String(s?.to_string())).ok()
}

fn nonempty(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The bundled files by folded folder: (the folder as the zip spells it, its files).
type Bundles = HashMap<String, (String, Vec<BundleFile>)>;

/// The source of a line from its JSON.
fn source_of(v: Option<&serde_json::Value>, bundles: &Bundles) -> Source {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Source::None;
    };
    let kind = v.get("type").and_then(|t| t.as_str()).map(str::to_string);
    let Ok(s) = serde_json::from_value::<SourceIn>(v.clone()) else {
        return if kind.as_deref().is_some_and(|k| KNOWN_SOURCES.contains(&k)) {
            Source::Broken
        } else {
            Source::Unknown(kind)
        };
    };
    match s {
        SourceIn::Nexus {
            mod_id,
            file_id,
            file_name,
            version,
            size,
            md5,
            policy,
            state,
            page_name,
        } => {
            if mod_id <= 0 {
                return Source::Broken;
            }
            Source::Nexus {
                mod_id,
                file_id: file_id.filter(|&f| f > 0),
                file_name: nonempty(file_name),
                version: nonempty(version),
                size,
                md5: nonempty(md5),
                state: state_of(state.as_deref()),
                page_name: nonempty(page_name),
                policy: Policy::of(policy.as_deref()),
            }
        }
        SourceIn::Manual { url, file_name, size, instructions } => Source::Manual {
            url: web_link(url.as_deref()),
            file_name: nonempty(file_name),
            size,
            instructions: nonempty(instructions),
        },
        SourceIn::Bundle { path, bytes } => {
            let key = path
                .strip_prefix(BUNDLE_PREFIX)
                .map(|p| fold_case(p.trim_end_matches('/')).into_owned());
            let (dir, files) = key.and_then(|k| bundles.get(&k).cloned()).unwrap_or_default();
            let sum = files.iter().map(|f| f.size).fold(0, u64::saturating_add);
            Source::Bundle {
                bytes: if files.is_empty() { bytes } else { sum },
                files,
                dir,
            }
        }
        SourceIn::Generated { tool } => Source::Generated { tool },
        SourceIn::Game { needs } => Source::Game { needs },
        SourceIn::Dxmod { feature } => Source::Dxmod { feature },
        SourceIn::Base => Source::Base,
    }
}

/// Reads the recipe at `path`; `progress(done, total)` while the prints are read.
pub fn read(path: &Path, progress: &dyn Fn(usize, usize)) -> Result<RecipeFile, String> {
    if path.as_os_str().is_empty() {
        return Err(NO_PATH.into());
    }
    if path.is_dir() {
        return Err(format!("Это папка, а не файл рецепта: {}", path.display()));
    }
    let file = std::fs::File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("Файл рецепта не найден: {}", path.display())
        } else {
            format!("Файл рецепта не открылся: {} — {e}", path.display())
        }
    })?;
    let mut z: Zip = zip::ZipArchive::new(BufReader::with_capacity(1 << 16, file))
        .map_err(|_| NOT_RECIPE.to_string())?;
    if z.len() > MAX_ENTRIES {
        return Err(damaged("в нём слишком много файлов"));
    }

    // The entries: names checked, the bundled files and Overwrite listed.
    let mut names: HashMap<String, usize> = HashMap::new();
    let mut bundles: Bundles = HashMap::new();
    let mut overwrite_files = 0usize;
    let mut overwrite_bytes = 0u64;
    for i in 0..z.len() {
        let e = z
            .by_index_data(i)
            .map_err(|e| damaged(&format!("список файлов не читается ({e})")))?;
        let name = e
            .name()
            .map_err(|_| damaged("имя файла внутри не читается"))?
            .into_owned();
        if !safe_entry(&name) {
            return Err(damaged(&format!("путь «{name}» ведёт за пределы рецепта")));
        }
        if e.is_dir() {
            continue;
        }
        if let Some(rest) = name.strip_prefix(BUNDLE_PREFIX)
            && let Some((m, rel)) = rest.split_once('/')
            && !rel.is_empty()
        {
            bundles
                .entry(fold_case(m).into_owned())
                .or_insert_with(|| (format!("{BUNDLE_PREFIX}{m}/"), Vec::new()))
                .1
                .push(BundleFile {
                    rel: rel.to_string(),
                    size: e.size(),
                    crc32: e.crc32(),
                });
        } else if name.starts_with(OVERWRITE_PREFIX) {
            overwrite_files += 1;
            overwrite_bytes = overwrite_bytes.saturating_add(e.size());
        }
        names.insert(name, i);
    }

    // `recipe.json`: its head first, then as a whole.
    let Some(&json_at) = names.get("recipe.json") else {
        return Err(NOT_RECIPE.into());
    };
    let data = read_capped(&mut z, json_at, MAX_JSON, "recipe.json")?;
    let head: Head = serde_json::from_slice(&data).map_err(|_| NOT_RECIPE.to_string())?;
    if head.format.as_deref() != Some(FORMAT) {
        return Err(NOT_RECIPE.into());
    }
    match head.schema.as_ref().and_then(serde_json::Value::as_u64) {
        Some(s) if s > u64::from(SCHEMA) => return Err(NEWER.into()),
        Some(s) if s >= 1 => {}
        _ => return Err(damaged("не указана версия рецепта")),
    }
    match head.game.and_then(|g| g.id) {
        Some(id) if eq_fold(&id, GAME_ID) => {}
        Some(_) => return Err(OTHER_GAME.into()),
        None => return Err(damaged("не указана игра")),
    }
    let json: RecipeIn = serde_json::from_slice(&data)
        .map_err(|e| damaged(&format!("recipe.json не читается ({e})")))?;
    drop(data);
    if json
        .mod_order
        .as_deref()
        .is_some_and(|o| o != "priority-ascending")
    {
        return Err(NEWER.into());
    }

    // The lines: plain folder names, each once.
    let mut seen: HashSet<String> = HashSet::new();
    for m in &json.mods {
        if !plain_name(&m.name) {
            return Err(damaged(&format!("недопустимое имя мода «{}»", m.name)));
        }
        if !seen.insert(fold_case(&m.name).into_owned()) {
            return Err(damaged(&format!("мод «{}» в нём дважды", m.name)));
        }
    }
    for (ini, at) in &json.profile.files {
        if !plain_name(ini) || !safe_entry(at) {
            return Err(damaged(&format!("недопустимый файл профиля «{ini}»")));
        }
    }

    // Prints: summed (each and all together capped).
    let total = json.mods.iter().filter(|m| m.print.is_some()).count();
    let mut read_bytes = 0u64;
    let mut done = 0usize;
    let mut lines = Vec::with_capacity(json.mods.len());
    for m in &json.mods {
        let separator = m.kind.as_deref() == Some("separator");
        let (mut print_bytes, mut print_files) = (None, None);
        if let Some(p) = m.print.as_deref().filter(|_| !separator) {
            if let Some(&at) = names.get(p) {
                let data = read_capped(&mut z, at, MAX_PRINT, &format!("отпечаток «{p}»"))?;
                read_bytes += data.len() as u64;
                if read_bytes > MAX_PRINTS {
                    return Err(damaged("отпечатки модов слишком большие"));
                }
                let (b, f) = print_sum(&data);
                print_bytes = Some(b);
                print_files = Some(f);
            }
            done += 1;
            if done.is_multiple_of(64) || done == total {
                progress(done, total);
            }
        }
        let hashes: Vec<HashIn> = if separator { Vec::new() } else { m.hashes.clone() };
        let mut source = if separator { Source::None } else { source_of(m.source.as_ref(), &bundles) };
        if let Source::Nexus { policy, .. } = &mut source
            && !hashes.is_empty()
        {
            // The author's list is of the exact file.
            *policy = Policy::Exact;
        }
        let patches = if separator {
            Vec::new()
        } else {
            m.patches
                .iter()
                .map(|p| PatchIn {
                    diff: p.diff.clone().filter(|d| names.contains_key(d.as_str())),
                    ..p.clone()
                })
                .collect()
        };
        lines.push(Line {
            name: m.name.clone(),
            separator,
            enabled: m.enabled,
            source,
            fomod: m.fomod.clone().filter(|_| !separator),
            print_bytes,
            print_files,
            patches,
            hashes,
        });
    }

    let readme = match names.get("README.txt") {
        Some(&at) => {
            let e = z
                .by_index(at)
                .map_err(|e| damaged(&format!("README.txt не читается ({e})")))?;
            let mut data = Vec::new();
            e.take(README_CAP as u64 + 4)
                .read_to_end(&mut data)
                .map_err(|e| damaged(&format!("README.txt не читается ({e})")))?;
            Some(cap_readme(&data)).filter(|s| !s.trim().is_empty())
        }
        None => None,
    };
    let carried: Vec<&String> = json
        .profile
        .files
        .iter()
        .filter(|(_, at)| names.contains_key(at.as_str()))
        .map(|(ini, _)| ini)
        .collect();
    let inis = PROFILE_INIS
        .iter()
        .filter_map(|known| carried.iter().find(|n| eq_fold(n, known)).map(|n| n.to_string()))
        .collect();
    Ok(RecipeFile {
        overwrite_files: if json.overwrite.is_some() { overwrite_files } else { 0 },
        overwrite_bytes: if json.overwrite.is_some() { overwrite_bytes } else { 0 },
        json,
        lines,
        readme,
        inis,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_entries_prints_and_readme() {
        assert!(plain_name("SkyUI") && plain_name("Мои настройки MCM") && plain_name("A.B"));
        for bad in ["", ".", "..", "a/b", r"a\b", "C:x", "x.", "x ", " x", "CON", "nul.txt", "a*b", "a\u{1}"] {
            assert!(!plain_name(bad), "{bad:?}");
        }
        assert!(safe_entry("files/mods/A/b.esp") && safe_entry("prints/x.tsv"));
        for bad in ["", "/x", r"\x", "../x", "files/../../x", r"files\..\x", "C:/x", "a\0b"] {
            assert!(!safe_entry(bad), "{bad:?}");
        }
        assert_eq!(print_sum(b"a.esp\t10\nb/c.dds\t5\nbroken\nx\tnope\n"), (15, 2));
        assert_eq!(cap_readme("\u{feff}Привет".as_bytes()), "Привет");
        let long = "я".repeat(README_CAP);
        let cut = cap_readme(long.as_bytes());
        assert!(cut.ends_with('…') && cut.len() <= README_CAP + 8, "{}", cut.len());
        assert_eq!(state_of(Some("archived")), Some(RecipeCheckState::Archived));
        assert_eq!(state_of(Some("someday")), None);
    }

    #[test]
    fn a_collections_tweak_targets_rules_and_groups() {
        assert_eq!(tweak_target("Северная классика [Skyrim].ini"), Ok("Skyrim.ini"));
        assert_eq!(tweak_target("(optional).Тени [skyrimprefs].INI"), Ok("SkyrimPrefs.ini"));
        assert_eq!(tweak_target("sub/X [SkyrimCustom].ini"), Ok("SkyrimCustom.ini"));
        assert_eq!(tweak_target("Чужое [Fallout4].ini"), Err("Fallout4.ini".to_string()));
        assert_eq!(tweak_target("Без цели.ini"), Err(String::new()));
        assert_eq!(tweak_target("Пусто [].ini"), Err(String::new()));
        assert_eq!(tweak_target("я"), Err(String::new()));
        let c: CollectionIn = serde_json::from_value(serde_json::json!({
            "revision": 4,
            "pluginRules": {
                "plugins": [
                    {"name": "A.esp", "after": ["B.esp", {"name": "C.esp", "display": "C"}, "a.esp", "b.ESP", 5, ""]},
                    {"name": "D.esp", "group": "Late"},
                    {"after": ["X.esp"]}
                ],
                "groups": [{"name": "Late", "after": ["default"]}]
            },
            "iniTweaks": [{"name": "X [Skyrim].ini", "path": "files/ini-tweaks/X [Skyrim].ini", "optional": false}]
        }))
        .unwrap();
        let rules = c.after_rules();
        assert_eq!(rules.iter().map(|r| (r.plugin.as_str(), r.after.as_str())).collect::<Vec<_>>(), [("A.esp", "B.esp"), ("A.esp", "C.esp")]);
        assert_eq!((c.groups(), c.revision, c.ini_tweaks.len()), (2, Some(4), 1));
        let none = CollectionIn { plugin_rules: Some(serde_json::Value::Null), ..Default::default() };
        assert_eq!((none.after_rules(), none.groups()), (Vec::new(), 0));
    }
}
