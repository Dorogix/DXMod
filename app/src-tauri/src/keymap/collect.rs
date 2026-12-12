//! Building the key map (design note §4.2 «collect»): the game's controls, MCM Helper keymaps,
//! the schema's SKSE / JSON / TOML keys, the «возможно» candidates, the «невидимые» mods, then
//! conflicts, missing keys and the counts. Reads only; every file is read through a small cache
//! by (size, write time), so a warm build reads nothing.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{ConflictIndex, OriginKind};
use doryx_insight::ini::{IniDoc, same_value};
use doryx_insight::keymap::{self as engine, EBinding, Reliability};
use doryx_insight::keymap_schema::{
    ContextsBy, EnabledBy, Format, ModRole, Schema, SchemaBinding, SchemaFile, Setting, Trigger, TriggerBy,
};
use doryx_insight::keys::{self, Chord, CodeSystem, Device, Parsed, ValueOpts};
use doryx_insight::mcm_helper;
use serde_json::Value;

use super::model::*;
use super::store::Store;
use crate::ini::Ctx;
use crate::ini::files;
use crate::ini::model::IniScope;
use crate::state::{Core, lock};
use crate::vdata::tree::VTree;

/// The game's controls file (VFS path).
pub const CONTROLMAP: &str = r"Interface\Controls\PC\controlmap.txt";
/// The file the game's own Controls menu writes (My Games), used instead when present.
pub const CONTROLMAP_CUSTOM: &str = "ControlMap_Custom.txt";
/// Biggest key file read (JSON / TOML / INI configs).
const MAX_CONFIG: usize = 4 << 20;
/// Bindings at most.
const MAX_BINDINGS: usize = 10_000;

/// Russian texts.
pub const GAME_READ_ONLY: &str = "Меняется в игре: Настройки → Управление. DXMod клавиши самой игры показывает, но не меняет.";
pub const FORMAT_READ_ONLY: &str = "DXMod показывает эту клавишу, но не меняет: мод хранит её в файле JSON/TOML. Переназначьте её в настройках мода.";
/// MCM Helper writes `MCM\Settings\<mod>.ini` only when a value of the menu changes
/// (`SettingStore::CommitModSetting`, called by `SetModSettingInt` / `…Bool` / `…Float` /
/// `…String` when the new value differs, and by «reset to default»; opening the menu reads
/// only — github.com/Exit-9B/MCM-Helper, `src/SettingStore.cpp`).
pub const NO_MCM_FILE: &str = "Файла настроек MCM Helper для этого мода ещё нет: MCM Helper создаёт его, только когда в меню мода меняют настройку. \
     Поменяйте любую настройку в MCM мода один раз (потом её можно вернуть) — тогда DXMod сможет менять эту клавишу.";
/// The MCM Helper plugin (its mod also ships SkyUI's menu config).
const MCM_HELPER_DLL: &str = r"SKSE\Plugins\MCMHelper.dll";
pub const KEYBINDS_READ_ONLY: &str =
    "Горячие клавиши MCM Helper (keybinds.json) DXMod показывает, но не меняет — переназначьте их в MCM мода.";
pub const POSSIBLE_READ_ONLY: &str =
    "DXMod не уверен, что это клавиша. Отметьте «Это клавиша» — тогда её можно будет переназначить.";
pub const COPY_TEXT: &str = "Это копия настроек (по умолчанию или экспорт), игра берёт значение не отсюда.";

/// A file read: its bytes and SHA-256.
#[derive(Debug)]
pub(crate) struct FileRead {
    pub bytes: Vec<u8>,
    pub sha: String,
}

/// Files by path: (size, write time ms, read).
pub(crate) type ReadCache = Mutex<HashMap<PathBuf, (u64, i64, Arc<FileRead>)>>;

fn stamp_of(m: &std::fs::Metadata) -> (u64, i64) {
    let t = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    (m.len(), t)
}

/// (size, time) of a file, `None` when it is not there.
pub(crate) fn file_stamp(path: &Path) -> Option<(u64, i64)> {
    std::fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| stamp_of(&m))
}

/// Reads a file (≤ `max` bytes) through the cache.
pub(crate) fn read_file(cache: &ReadCache, path: &Path, max: usize) -> Option<(Arc<FileRead>, (u64, i64))> {
    let m = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let st = stamp_of(&m);
    if st.0 > max as u64 {
        return None;
    }
    if let Some((s, t, r)) = lock(cache).get(path)
        && (*s, *t) == st
    {
        return Some((r.clone(), st));
    }
    let bytes = std::fs::read(path).ok().filter(|b| b.len() <= max)?;
    let r = Arc::new(FileRead { sha: crate::ini::sha256_hex(&bytes), bytes });
    let mut c = lock(cache);
    if c.len() > 4096 {
        c.clear();
    }
    c.insert(path.to_path_buf(), (st.0, st.1, r.clone()));
    Some((r, st))
}

/// One value of a binding as written in its file.
#[derive(Debug, Clone)]
pub(crate) struct Slot {
    pub setting: Setting,
    pub raw: String,
    pub line: Option<u32>,
    /// The setting is in the file (not a default).
    pub present: bool,
}

/// A modifier field of a binding: (role, modifier, its value when the file has it).
pub(crate) type ModSlot = (ModRole, Option<u8>, Option<Slot>);
/// The value, the other settings of the action, the modifiers, the gamepad value.
type SlotSet = (Slot, Vec<Slot>, Vec<ModSlot>, Option<Slot>);

/// What a rebind of an INI-held binding writes.
#[derive(Debug, Clone)]
pub(crate) struct WriteSpec {
    /// The INI tab's file id.
    pub file_id: String,
    pub file_name: String,
    pub value: Slot,
    pub also: Vec<Slot>,
    pub modifiers: Vec<ModSlot>,
    pub gamepad: Option<Slot>,
    /// «No key» values (the first is written by «Снять»); empty: unbinding is refused.
    pub unbound: Vec<String>,
    /// An MCM Helper user file (the plan's «when it takes effect» differs).
    pub mcm: bool,
    pub scope: IniScope,
}

/// Folded INI file id → (folded section, folded key) → binding id.
pub(crate) type ByFile = HashMap<String, HashMap<(String, String), String>>;
/// Files read, with their stamps then.
pub(crate) type Stamps = Vec<(PathBuf, Option<(u64, i64)>)>;

/// What a map was built from besides its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Inputs {
    /// `keymap.json`.
    pub store: Option<(u64, i64)>,
    /// Preflight script flags (bumped after each scan).
    pub flags_epoch: u64,
    /// The archive layer of «Виртуальный Data» was used.
    pub tree: bool,
    /// The schema (an override in tests).
    pub schema: usize,
}

/// The built map and what writes and the INI tab need.
#[derive(Debug, Clone)]
pub(crate) struct Built {
    pub session: u64,
    pub index_generation: u64,
    pub inputs: Inputs,
    /// Every file read, with its stamp then.
    pub stamps: Stamps,
    pub map: KeyMap,
    pub specs: HashMap<String, WriteSpec>,
    /// The conflict engine's input (game + mod bindings, no copies or unconfirmed guesses).
    pub engine: Vec<EBinding>,
    pub by_file: ByFile,
    /// The preflight script flags were there (the «невидимые» list is complete).
    pub flags_known: bool,
    /// The game's file: (contexts, events) as parsed.
    pub game_parse: (usize, usize),
    /// Milliseconds per phase (diagnostics).
    pub timings: Vec<(&'static str, f64)>,
}

/// What [`Builder::finish`] hands back.
struct Parts {
    map: KeyMap,
    specs: HashMap<String, WriteSpec>,
    engine: Vec<EBinding>,
    by_file: ByFile,
    stamps: Stamps,
}

impl Built {
    /// A binding (also a «возможно» candidate) by id.
    pub fn binding(&self, id: &str) -> Option<&KeyBinding> {
        self.map.bindings.iter().chain(&self.map.possible).find(|b| b.id == id)
    }
}

/// Where a file comes from in the VFS.
#[derive(Debug, Clone)]
struct Prov {
    rel: String,
    path: PathBuf,
    /// Owner label: the mod, «Overwrite», «Файлы игры (Data)».
    label: String,
    mod_name: Option<String>,
    scope: IniScope,
    losers: Vec<String>,
}

fn origin_info(o: &doryx_core::vfs::Origin) -> (IniScope, Option<String>, String) {
    match o.kind {
        OriginKind::Mod => (IniScope::Mod, Some(o.name.clone()), o.name.clone()),
        OriginKind::Overwrite => (IniScope::Overwrite, None, "Overwrite".into()),
        OriginKind::GameData => (IniScope::GameData, None, "Файлы игры (Data)".into()),
    }
}

fn provided(ix: &ConflictIndex, rel: &str) -> Option<Prov> {
    let w = ix.who_provides(rel)?;
    let o = ix.origins().get(w.winner as usize)?;
    let (scope, mod_name, label) = origin_info(o);
    let losers = w.losers.iter().rev().filter_map(|l| ix.origins().get(*l as usize)).map(|o| origin_info(o).2).collect();
    Some(Prov { rel: w.path, path: w.physical_path, label, mod_name, scope, losers })
}

fn owner_tag(p: &Prov) -> String {
    match p.scope {
        IniScope::Mod => p.mod_name.clone().unwrap_or_default(),
        IniScope::Overwrite => "Overwrite".into(),
        _ => "Data".into(),
    }
}

/// Values of a key file: (folded section or `""`, folded key) → (value, 1-based line).
type KeyValues = HashMap<(String, String), (String, u32)>;

fn ini_values(bytes: &[u8]) -> KeyValues {
    let doc = IniDoc::parse(bytes);
    let mut m = KeyValues::new();
    for e in doc.entries() {
        let s = fold_case(e.section.as_deref().unwrap_or("")).into_owned();
        m.insert((s, fold_case(&e.key).into_owned()), (e.value, e.line as u32 + 1));
    }
    m
}

/// `[table]` + `key = value` lines (comments, quotes and a BOM handled; arrays and inline
/// tables kept as text).
fn toml_values(bytes: &[u8]) -> KeyValues {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let mut m = KeyValues::new();
    let mut table = String::new();
    for (i, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if t.starts_with('[') {
            table = fold_case(t.trim_matches(['[', ']']).trim().trim_matches('"')).into_owned();
            continue;
        }
        let Some((k, v)) = t.split_once('=') else { continue };
        let k = k.trim().trim_matches('"');
        let v = v.trim();
        let v = if let Some(rest) = v.strip_prefix('"') {
            rest.split('"').next().unwrap_or("").to_string()
        } else {
            v.split('#').next().unwrap_or("").trim().to_string()
        };
        m.insert((table.clone(), fold_case(k).into_owned()), (v, i as u32 + 1));
    }
    m
}

/// The value at a JSON path (`config.swapKey`, `General[0].iKey`, `int.defkey`).
fn json_at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for part in path.split('.') {
        let (name, rest) = match part.find('[') {
            Some(i) => (part.get(..i).unwrap_or(""), part.get(i..).unwrap_or("")),
            None => (part, ""),
        };
        if !name.is_empty() {
            let o = cur.as_object()?;
            cur = o.get(name).or_else(|| o.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, x)| x))?;
        }
        for idx in rest.split('[').filter(|x| !x.is_empty()) {
            let n: usize = idx.trim_end_matches(']').trim().parse().ok()?;
            cur = cur.as_array()?.get(n)?;
        }
    }
    Some(cur)
}

/// A key file's values.
enum Doc {
    /// INI layers: the first that has a key wins (MCM Helper: user file, then the config's
    /// `settings.ini`).
    Ini(Vec<KeyValues>),
    Toml(KeyValues),
    Json(Value),
}

impl Doc {
    /// (value, line, from the first layer).
    fn get(&self, section: Option<&str>, key: &str) -> Option<(String, Option<u32>, bool)> {
        let k = (fold_case(section.unwrap_or("")).into_owned(), fold_case(key).into_owned());
        match self {
            Doc::Ini(layers) => layers
                .iter()
                .enumerate()
                .find_map(|(i, l)| l.get(&k).map(|(v, line)| (v.clone(), Some(*line), i == 0))),
            Doc::Toml(m) => m.get(&k).map(|(v, line)| (v.clone(), Some(*line), true)),
            Doc::Json(v) => {
                let x = json_at(v, key)?;
                let s = match x {
                    Value::Number(n) => n.to_string(),
                    Value::String(s) => s.clone(),
                    Value::Bool(b) => b.to_string(),
                    other => other.to_string(),
                };
                Some((s, None, true))
            }
        }
    }

    /// A setting's value (a fixed key is its own value).
    fn setting(&self, s: &Setting) -> Option<(String, Option<u32>, bool)> {
        if let Some(f) = &s.fixed {
            return Some((f.clone(), None, false));
        }
        self.get(s.section.as_deref(), s.key.as_deref()?)
    }
}

/// Two raw values mean the same (case, numbers, 1/true).
fn same_raw(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim().trim_matches('"'), b.trim().trim_matches('"'));
    if a.eq_ignore_ascii_case(b) || same_value(a, b) {
        return true;
    }
    let flag = |s: &str| match s.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    };
    matches!((flag(a), flag(b)), (Some(x), Some(y)) if x == y)
}

fn opts<'a>(s: &'a Setting, unbound: &'a [String], device: Option<Device>) -> ValueOpts<'a> {
    ValueOpts { unbound, names: &s.names, table: &s.table, device, items: s.items, numeric_vk: s.numeric_vk() }
}

/// The device hint of a setting by its name (`ToggleKeyGamePad`).
fn device_hint(s: &Setting) -> Option<Device> {
    let k = s.key.as_deref().unwrap_or("").to_ascii_lowercase();
    (k.contains("gamepad") || k.contains("controller")).then_some(Device::Gamepad)
}

/// The game's context of a `controlmap.txt` context name.
pub fn game_context(name: &str) -> &'static str {
    match name.trim().to_ascii_lowercase().as_str() {
        "main gameplay" => "gameplay",
        // Every menu (moving the cursor, accept / cancel).
        "menu mode" | "cursor" => "menu",
        // MCM pages are a tab of the Journal menu.
        "journal" => "mcm",
        "console" => "console",
        "item menus" | "inventory" => "inventory",
        "favorites menu" | "favorites" => "favorites",
        "map menu" => "map",
        _ => "other",
    }
}

fn dedup_chords(v: &mut Vec<Chord>) {
    let mut seen = HashSet::new();
    v.retain(|c| seen.insert(*c));
}

fn key_chords(chords: &[Chord]) -> Vec<KeyChord> {
    chords.iter().filter_map(|c| KeyChord::of(*c)).collect()
}

/// What evaluating a binding against its file gives.
struct Eval {
    raw: String,
    line: Option<u32>,
    present: bool,
    chords: Vec<Chord>,
    held: Option<u32>,
    /// The game event whose key the value means.
    follows: Option<String>,
    trigger: Trigger,
    contexts: Vec<String>,
    active: bool,
    inactive: Option<String>,
    /// Russian notes; `readable` = false when the value is missing or does not read.
    notes: Vec<String>,
    readable: bool,
    slots: Option<SlotSet>,
}

/// The input of one build.
pub(crate) struct Input<'a> {
    pub core: &'a Core,
    pub ctx: &'a Ctx,
    pub schema: &'a Schema,
    pub store: &'a Store,
    pub flags: Option<&'a HashMap<String, Vec<(String, u8)>>>,
    /// The «Виртуальный Data» tree with its archive layer, for this index.
    pub tree: Option<&'a VTree>,
    pub cache: &'a ReadCache,
}

struct Builder<'a> {
    i: &'a Input<'a>,
    stamps: Stamps,
    bindings: Vec<KeyBinding>,
    possible: Vec<KeyBinding>,
    copies: Vec<(Option<String>, KeyBinding)>,
    invisible: Vec<KeyInvisibleMod>,
    specs: HashMap<String, WriteSpec>,
    held: HashMap<String, u32>,
    /// Binding id → the game event it follows by design.
    follows: HashMap<String, String>,
    by_file: ByFile,
    game: KeyGameSource,
    /// Folded event name → (context, chords), Main Gameplay first.
    game_events: Vec<(String, String, Vec<Chord>)>,
    /// Contexts of the game's file.
    game_contexts: usize,
    /// MO2 mods that have an MCM Helper menu with keys / a schema file.
    mcm_mods: HashSet<String>,
    schema_mods: HashSet<String>,
    ids: HashSet<String>,
}

impl<'a> Builder<'a> {
    fn read(&mut self, path: &Path, max: usize) -> Option<Arc<FileRead>> {
        match read_file(self.i.cache, path, max) {
            Some((r, st)) => {
                self.stamps.push((path.to_path_buf(), Some(st)));
                Some(r)
            }
            None => {
                self.stamps.push((path.to_path_buf(), file_stamp(path)));
                None
            }
        }
    }

    fn unique_id(&mut self, id: String, extra: &str) -> String {
        if self.ids.insert(id.clone()) {
            return id;
        }
        let alt = format!("{id}#{extra}");
        self.ids.insert(alt.clone());
        alt
    }

    fn game_chords(&self, event: &str) -> Vec<Chord> {
        self.game_events
            .iter()
            .find(|(e, c, _)| e.eq_ignore_ascii_case(event) && c == "gameplay")
            .or_else(|| self.game_events.iter().find(|(e, _, _)| e.eq_ignore_ascii_case(event)))
            .map(|(_, _, c)| c.clone())
            .unwrap_or_default()
    }

    // ------------------------------------------------------------------ the game

    fn controls(&mut self) {
        let ctx = self.i.ctx;
        let custom = (!ctx.my_games.as_os_str().is_empty())
            .then(|| crate::launch::find_file_ci(&ctx.my_games, CONTROLMAP_CUSTOM))
            .flatten();
        // Watched even while absent: the game's own Controls menu creates it.
        if custom.is_none() && !ctx.my_games.as_os_str().is_empty() {
            self.stamps.push((ctx.my_games.join(CONTROLMAP_CUSTOM), None));
        }
        let mut found: Option<(String, PathBuf, String, Arc<FileRead>, bool)> = None;
        if let Some(p) = custom
            && let Some(r) = self.read(&p, keys::controlmap::MAX_BYTES)
        {
            found = Some((CONTROLMAP_CUSTOM.into(), p, CONTROLMAP_CUSTOM.into(), r, true));
        }
        if found.is_none()
            && let Some(ix) = ctx.index.clone()
        {
            if let Some(p) = provided(&ix, CONTROLMAP) {
                if let Some(r) = self.read(&p.path, keys::controlmap::MAX_BYTES) {
                    found = Some((p.label.clone(), p.path.clone(), p.rel.clone(), r, false));
                }
            } else if let Some((name, path, bytes)) = self.controlmap_in_archives(&ix) {
                let r = Arc::new(FileRead { sha: crate::ini::sha256_hex(&bytes), bytes });
                found = Some((name, path, CONTROLMAP.into(), r, false));
            }
        }
        let Some((source, path, rel, read, custom)) = found else {
            self.game = KeyGameSource { source: String::new(), custom: false };
            return;
        };
        self.game = KeyGameSource { source, custom };
        let text = String::from_utf8_lossy(&read.bytes);
        let parsed = keys::controlmap::parse(&text);
        self.game_contexts = parsed.len();
        for c in parsed {
            let context = game_context(&c.name);
            for e in c.events {
                let mut chords: Vec<Chord> = e.keyboard.clone();
                chords.extend(e.mouse.iter().map(|m| Chord::key(*m)));
                chords.extend(e.pad.iter().map(|p| Chord::key(*p)));
                dedup_chords(&mut chords);
                self.game_events.push((e.name.clone(), context.to_string(), chords.clone()));
                if chords.is_empty() || self.bindings.len() >= MAX_BINDINGS {
                    continue;
                }
                let id = self.unique_id(format!("g|{}|{}", c.name, e.name), &e.line.to_string());
                self.bindings.push(KeyBinding {
                    id,
                    owner: "Игра".into(),
                    mod_id: None,
                    action: engine::game_event_ru(&e.name),
                    setting: e.name.clone(),
                    source: KeySource::Game,
                    reliability: KeyReliability::Exact,
                    file: Some(KeyFileRef {
                        id: None,
                        path: path.display().to_string(),
                        rel_path: rel.clone(),
                        line: Some(e.line as u32 + 1),
                        sha256: read.sha.clone(),
                    }),
                    raw: e.raw.join(" · "),
                    code_system: KeyCodeSystem::Game,
                    chords: key_chords(&chords),
                    trigger: KeyTrigger::Press,
                    contexts: vec![context.to_string()],
                    active: true,
                    inactive_reason: None,
                    editable: false,
                    read_only_reason: Some(GAME_READ_ONLY.into()),
                    rewritten_by_game: false,
                    overridden_copies: Vec::new(),
                    ignores_conflicts: false,
                    note: custom.then(|| "Используется ваша раскладка из игры (ControlMap_Custom.txt).".to_string()),
                });
            }
        }
    }

    /// The winning `controlmap.txt` inside a loaded archive (the last loaded one that has it —
    /// archive order is the INI lists, then plugin order): (archive name, path, bytes).
    fn controlmap_in_archives(&mut self, ix: &ConflictIndex) -> Option<(String, PathBuf, Vec<u8>)> {
        let ctx = self.i.ctx;
        // The «Виртуальный Data» tree of this index already knows (and read) the archives.
        if let Some(t) = self.i.tree
            && let Some(f) = t.find_file(CONTROLMAP)
            && let Some(r) = t.arch(f).last()
            && let Some(a) = t.archives.get(r.archive as usize)
            && let Some(dir) = a.dir.as_ref()
            && let Some(e) = dir.entries.get(r.entry as usize)
        {
            self.stamps.push((a.path.clone(), file_stamp(&a.path)));
            let bytes = doryx_insight::bsa::read_entry(&a.path, dir, e, keys::controlmap::MAX_BYTES as u64).ok()?;
            return Some((a.name.clone(), a.path.clone(), bytes));
        }
        let ini_dir = if ctx.local_settings {
            Some(ctx.profile_dir.clone())
        } else {
            (!ctx.my_games.as_os_str().is_empty()).then(|| ctx.my_games.clone())
        };
        let names = crate::vdata::archives::ini_archive_names(ini_dir.as_deref());
        let mut plan = crate::vdata::archives::plan(ix, &names, &ctx.plugins);
        crate::vdata::archives::read_dirs(&mut plan.loaded, &self.i.core.vdata.bsa_cache);
        let want_dir = r"interface\controls\pc";
        for a in plan.loaded.iter().rev() {
            let Some(dir) = a.dir.as_ref() else { continue };
            let Some(fi) = dir.folders.iter().position(|f| f.eq_ignore_ascii_case(want_dir)) else { continue };
            let Some(e) = dir
                .entries
                .iter()
                .find(|e| e.folder as usize == fi && dir.name(e).eq_ignore_ascii_case("controlmap.txt"))
            else {
                continue;
            };
            self.stamps.push((a.path.clone(), file_stamp(&a.path)));
            let bytes = doryx_insight::bsa::read_entry(&a.path, dir, e, keys::controlmap::MAX_BYTES as u64).ok()?;
            return Some((a.name.clone(), a.path.clone(), bytes));
        }
        None
    }

    // -------------------------------------------------------- evaluating a binding

    fn eval(&self, b: &SchemaBinding, doc: &Doc, copy: bool, mcm: bool) -> Eval {
        let mut notes: Vec<String> = Vec::new();
        let device = device_hint(&b.value);
        let value = doc.setting(&b.value);
        let (raw, line, present, from_default) = match &value {
            // A line only for the file the binding names (not the defaults layer).
            Some((v, l, first)) => (v.clone(), if *first { *l } else { None }, *first && b.value.fixed.is_none(), !first && !mcm),
            None => match &b.value.default {
                Some(d) => (d.clone(), None, false, true),
                None => (String::new(), None, false, false),
            },
        };
        // MCM Helper: a value only in the config's settings.ini is the mod's default.
        let mcm_default = mcm && matches!(&value, Some((_, _, false)));
        let mut readable = value.is_some() || b.value.default.is_some();
        let mut chords: Vec<Chord> = Vec::new();
        let mut main: Option<Chord> = None;
        let mut follows: Option<String> = None;
        if !readable {
            notes.push(if mcm {
                "Значения нет ни в файле MCM Helper, ни в стандартных настройках мода.".into()
            } else {
                "Настройки нет в файле — мод использует своё значение по умолчанию.".into()
            });
        } else {
            if from_default && value.is_none() {
                notes.push(format!("Настройки нет в файле — мод использует значение по умолчанию ({raw})."));
            }
            if mcm_default {
                notes.push(format!("Своего значения нет — действует стандартное значение мода ({raw})."));
            }
            if b.value.fixed.is_some() {
                notes.push("Клавиша задана в самом моде и не меняется.".into());
            }
            let follows_game = b.follows_game.as_ref().filter(|f| same_raw(&f.value, &raw));
            if let Some(f) = follows_game {
                chords.extend(self.game_chords(&f.event));
                follows = Some(f.event.clone());
                notes.push(format!("{raw} — та же клавиша, что у «{}» в игре.", engine::game_event_ru(&f.event)));
            } else {
                match keys::parse_value(&raw, b.value.codes, &opts(&b.value, &b.unbound, device)) {
                    Parsed::Unbound => {}
                    Parsed::Chord(c) if c.code != 0 => main = Some(c),
                    Parsed::Chord(_) => {}
                    Parsed::GameEvent(ev) => {
                        chords.extend(self.game_chords(&ev));
                        notes.push(format!("Значение {raw} — клавиша «{}» самой игры.", engine::game_event_ru(&ev)));
                        follows = Some(ev);
                    }
                    Parsed::Bad => {
                        let t = raw.trim().trim_matches('"').trim();
                        if t.is_empty() || keys::parse_int(t) == Some(0) {
                            // No key code is 0 or empty: «no key», though the mod does not say so
                            // (so DXMod does not write it back to unbind).
                            notes.push(format!("Значение «{raw}» — клавиша не назначена."));
                        } else {
                            readable = false;
                            notes.push("DXMod не понял это значение — показано как записано.".into());
                        }
                    }
                }
            }
        }
        // Modifiers.
        let mut mods = 0u8;
        let mut held: Option<u32> = None;
        let mut mod_slots = Vec::new();
        for m in &b.modifiers {
            match m.role {
                ModRole::Fixed => {
                    mods |= m.bit.unwrap_or(0);
                    mod_slots.push((m.role, m.bit, None));
                }
                ModRole::Flag => {
                    let Some(s) = &m.setting else { continue };
                    let v = doc.setting(s);
                    let on = match (&v, s.codes) {
                        (Some((r, _, _)), CodeSystem::Flag) => keys::parse_flag(r).unwrap_or(false),
                        (Some((r, _, _)), _) => {
                            matches!(keys::parse_value(r, s.codes, &opts(s, &s.unbound, None)), Parsed::Chord(c) if keys::modifier_bit(c.code) != 0 || c.mods != 0)
                        }
                        (None, _) => false,
                    };
                    if on {
                        mods |= m.bit.unwrap_or(0);
                    }
                    mod_slots.push((m.role, m.bit, v.map(|(r, l, p)| Slot { setting: s.clone(), raw: r, line: l, present: p })));
                }
                ModRole::Key | ModRole::Combo => {
                    let Some(s) = &m.setting else { continue };
                    let v = doc.setting(s);
                    if let Some((r, _, _)) = &v
                        && let Parsed::Chord(c) = keys::parse_value(r, s.codes, &opts(s, &s.unbound, None))
                    {
                        let bit = keys::modifier_bit(c.code) | c.mods;
                        if bit != 0 {
                            mods |= bit;
                        } else if c.code != 0 {
                            held = Some(c.code);
                            notes.push(format!("Вместе с удержанием {}.", keys::label(c.code)));
                        }
                    }
                    mod_slots.push((m.role, None, v.map(|(r, l, p)| Slot { setting: s.clone(), raw: r, line: l, present: p })));
                }
            }
        }
        if let Some(c) = main {
            chords.insert(0, Chord { code: c.code, mods: c.mods | mods });
        }
        let mut also_slots = Vec::new();
        for s in &b.also {
            let v = doc.setting(s);
            if let Some((r, l, p)) = &v {
                if let Parsed::Chord(c) = keys::parse_value(r, s.codes, &opts(s, &b.unbound, device_hint(s)))
                    && c.code != 0
                {
                    chords.push(Chord { code: c.code, mods: c.mods | mods });
                }
                also_slots.push(Slot { setting: s.clone(), raw: r.clone(), line: *l, present: *p });
            }
        }
        let mut pad_slot = None;
        if let Some(g) = &b.gamepad {
            let v = doc.setting(g);
            if let Some((r, l, p)) = &v {
                if let Parsed::Chord(c) = keys::parse_value(r, g.codes, &opts(g, &b.unbound, Some(Device::Gamepad)))
                    && c.code != 0
                {
                    chords.push(c);
                }
                pad_slot = Some(Slot { setting: g.clone(), raw: r.clone(), line: *l, present: *p });
            }
        }
        dedup_chords(&mut chords);
        // Trigger, contexts, enabled.
        let mut active = !copy;
        let mut inactive = copy.then(|| COPY_TEXT.to_string());
        let mut trigger = b.trigger;
        let shown = |section: &Option<String>, key: &str, v: Option<&str>| {
            let s = section.as_deref().map(|s| format!("[{s}] ")).unwrap_or_default();
            match v {
                Some(v) => format!("{s}{key} = {v}"),
                None => format!("{s}{key} нет в файле"),
            }
        };
        if let Some(TriggerBy { section, key, table }) = &b.trigger_by
            && let Some((v, _, _)) = doc.get(section.as_deref(), key)
            && let Some((_, t)) = table.iter().find(|(k, _)| same_raw(k, &v))
        {
            match t {
                Some(t) => trigger = *t,
                None if !copy => {
                    active = false;
                    inactive = Some(format!("Клавиша выключена в настройках мода: {}.", shown(section, key, Some(&v))));
                }
                None => {}
            }
        }
        let mut contexts = b.contexts.clone();
        if let Some(ContextsBy { section, key, equals, then, otherwise }) = &b.contexts_by {
            let v = doc.get(section.as_deref(), key).map(|x| x.0);
            contexts = if v.as_deref().is_some_and(|v| same_raw(v, equals)) { then.clone() } else { otherwise.clone() };
        }
        if contexts.is_empty() {
            contexts.push("unknown".into());
        }
        if let Some(EnabledBy { section, key, equals }) = &b.enabled_by {
            let v = doc.get(section.as_deref(), key).map(|x| x.0);
            if active && !v.as_deref().is_some_and(|v| same_raw(v, equals)) {
                active = false;
                inactive = Some(format!("Клавиша выключена в настройках мода: {}.", shown(section, key, v.as_deref())));
            }
        }
        let slots = readable.then(|| {
            (
                Slot { setting: b.value.clone(), raw: raw.clone(), line, present },
                also_slots,
                mod_slots,
                pad_slot,
            )
        });
        Eval { raw, line, present, chords, held, follows, trigger, contexts, active, inactive, notes, readable, slots }
    }

    // ---------------------------------------------------------------- schema files

    /// The VFS paths a schema path names (`*` only in the file name).
    fn expand(&self, ix: &ConflictIndex, path: &str) -> Vec<String> {
        if !path.contains('*') {
            return vec![path.to_string()];
        }
        let (dir, pat) = path.rsplit_once('\\').unwrap_or(("", path));
        if dir.contains('*') {
            return Vec::new();
        }
        let Some(d) = (if dir.is_empty() { Some(0) } else { ix.find_dir(dir) }) else { return Vec::new() };
        let pat = pat.to_lowercase();
        let mut out = Vec::new();
        for f in 0..ix.file_count() as u32 {
            if ix.file_parent(f) == d && doryx_insight::files::glob(&pat, &ix.file_name(f).to_lowercase()) {
                out.push(ix.file_rel_path(f));
            }
        }
        out.sort();
        out
    }

    fn schema_files(&mut self) {
        let Some(ix) = self.i.ctx.index.clone() else { return };
        let schema: &'a Schema = self.i.schema;
        for f in schema.files.iter().filter(|f| f.format != Format::McmHelper) {
            for rel in self.expand(&ix, &f.path) {
                if let Some(p) = provided(&ix, &rel) {
                    self.schema_file(f, &p, false, &ix);
                }
            }
            for c in &f.copies {
                for rel in self.expand(&ix, c) {
                    if let Some(p) = provided(&ix, &rel) {
                        self.schema_file(f, &p, true, &ix);
                    }
                }
            }
        }
    }

    fn doc_of(&mut self, format: Format, path: &Path) -> Option<(Doc, Arc<FileRead>)> {
        let r = self.read(path, MAX_CONFIG)?;
        let doc = match format {
            Format::Ini | Format::McmHelper => Doc::Ini(vec![ini_values(&r.bytes)]),
            Format::Toml => Doc::Toml(toml_values(&r.bytes)),
            Format::Json => Doc::Json(mcm_helper::lenient_json(&r.bytes)?),
        };
        Some((doc, r))
    }

    fn schema_file(&mut self, f: &SchemaFile, p: &Prov, copy: bool, ix: &ConflictIndex) {
        let Some((doc, read)) = self.doc_of(f.format, &p.path) else { return };
        if !copy && let Some(m) = &p.mod_name {
            self.schema_mods.insert(fold_case(m).into_owned());
        }
        let dll_missing = f.dll.as_deref().filter(|d| ix.find_file(d).is_none());
        for b in &f.bindings {
            if self.bindings.len() >= MAX_BINDINGS {
                return;
            }
            let mut e = self.eval(b, &doc, copy, false);
            if let Some(d) = dll_missing
                && e.active
            {
                e.active = false;
                e.inactive = Some(format!("Плагина {d} нет в сборке — клавиша не работает."));
            }
            self.push_file_binding(f.mod_name.clone(), f.format, b, p, &read, e, copy, false);
        }
    }

    /// One binding of a key file (schema or MCM Helper).
    #[allow(clippy::too_many_arguments)]
    fn push_file_binding(&mut self, owner: String, format: Format, b: &SchemaBinding, p: &Prov, read: &FileRead, e: Eval, copy: bool, mcm: bool) {
        let ctx = self.i.ctx;
        let tag = owner_tag(p);
        let ini = matches!(format, Format::Ini | Format::McmHelper);
        let setting_label = b.value.label();
        let base_id = match (&b.value.key, ini) {
            (None, _) => format!("m|{tag}|{}|fixed|{}", p.rel, b.id),
            (Some(k), true) => format!("m|{tag}|{}|{}|{k}", p.rel, b.value.section.as_deref().unwrap_or("")),
            (Some(k), false) => format!("j|{tag}|{}|{k}", p.rel),
        };
        let base_id = if copy { format!("c{}", base_id.get(1..).unwrap_or("")) } else { base_id };
        let id = self.unique_id(base_id, &b.id);
        let file_id = files::id_of(p.scope, p.mod_name.as_deref(), &p.rel);
        // Editable: an INI value DXMod read, of a file the INI writer edits.
        let refusal: Option<String> = if copy {
            Some(COPY_TEXT.into())
        } else if !ini {
            Some(FORMAT_READ_ONLY.into())
        } else if b.value.fixed.is_some() {
            Some("Клавиша задана в самом моде — её не переназначить.".into())
        } else if !e.readable {
            Some(e.notes.last().cloned().unwrap_or_else(|| "DXMod не прочитал эту клавишу.".into()))
        } else {
            let t = files::Target {
                id: file_id.clone(),
                scope: p.scope,
                kind: files::kind_of(&p.rel, &ctx.active_stems),
                mod_name: p.mod_name.clone(),
                rel: p.rel.clone(),
                path: p.path.clone(),
            };
            files::kind_refusal(&t, None, ctx).or_else(|| {
                match files::facts(&self.i.core.ini.facts, &p.path, None) {
                    Some(f) => files::content_refusal(&f),
                    None => Some("Файл не читается.".into()),
                }
            })
        };
        if ini
            && !copy
            && let Some((value, also, modifiers, gamepad)) = e.slots.clone()
        {
            let unbound = b.unbound.clone();
            self.specs.insert(
                id.clone(),
                WriteSpec {
                    file_id: file_id.clone(),
                    file_name: Path::new(&p.rel).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    value,
                    also,
                    modifiers,
                    gamepad,
                    unbound,
                    mcm,
                    scope: p.scope,
                },
            );
            let ix_map = self.by_file.entry(fold_case(&file_id).into_owned()).or_default();
            let mut put = |s: &Setting| {
                if let Some(k) = &s.key {
                    ix_map.insert((fold_case(s.section.as_deref().unwrap_or("")).into_owned(), fold_case(k).into_owned()), id.clone());
                }
            };
            put(&b.value);
            b.also.iter().for_each(&mut put);
            if let Some(g) = &b.gamepad {
                put(g);
            }
            for m in &b.modifiers {
                if let Some(s) = &m.setting {
                    put(s);
                }
            }
        }
        if let Some(h) = e.held {
            self.held.insert(id.clone(), h);
        }
        if let Some(f) = &e.follows {
            self.follows.insert(id.clone(), f.clone());
        }
        let mut notes = e.notes.clone();
        if let Some(n) = &b.note {
            notes.insert(0, n.clone());
        }
        if p.scope == IniScope::Overwrite {
            notes.push(format!("Файл лежит в Overwrite (мод «{owner}»)."));
        }
        let rewritten = p.scope == IniScope::Mod
            && p.mod_name.as_ref().is_some_and(|m| {
                ctx.game_writes.contains(&(fold_case(m).into_owned(), fold_case(&p.rel).replace('/', "\\")))
            });
        let source = match (copy, mcm, format) {
            (true, _, _) => KeySource::Copy,
            (_, true, _) => KeySource::McmHelper,
            (_, _, Format::Json) => KeySource::Json,
            (_, _, Format::Toml) => KeySource::Toml,
            _ => KeySource::SkseIni,
        };
        let kb = KeyBinding {
            id,
            owner,
            mod_id: p.mod_name.as_deref().and_then(|m| ctx.ids.get(m)),
            action: b.title.clone().unwrap_or_else(|| setting_label.clone()),
            setting: if mcm {
                format!("{}:{}", b.value.key.clone().unwrap_or_default(), b.value.section.clone().unwrap_or_default())
            } else {
                setting_label
            },
            source,
            reliability: if mcm { KeyReliability::Exact } else { KeyReliability::Schema },
            file: Some(KeyFileRef {
                id: ini.then_some(file_id),
                path: p.path.display().to_string(),
                rel_path: p.rel.clone(),
                line: e.line,
                sha256: read.sha.clone(),
            }),
            raw: e.raw.clone(),
            code_system: b.value.codes.into(),
            chords: key_chords(&e.chords),
            trigger: e.trigger.into(),
            contexts: e.contexts.clone(),
            active: e.active,
            inactive_reason: e.inactive.clone(),
            editable: refusal.is_none(),
            read_only_reason: refusal,
            rewritten_by_game: rewritten,
            overridden_copies: p.losers.clone(),
            ignores_conflicts: false,
            note: (!notes.is_empty()).then(|| notes.join(" ")),
        };
        let _ = e.present;
        if copy {
            self.copies.push((p.mod_name.clone(), kb));
        } else {
            self.bindings.push(kb);
        }
    }

    // ---------------------------------------------------------------- MCM Helper

    fn mcm_helper(&mut self) {
        let Some(ix) = self.i.ctx.index.clone() else { return };
        // The global user hotkeys.
        let mut user_keys: Vec<(mcm_helper::Keybind, bool)> = Vec::new();
        let keybinds = provided(&ix, r"MCM\Settings\keybinds.json");
        let keybinds_read = keybinds.as_ref().and_then(|p| self.read(&p.path, MAX_CONFIG));
        if let Some(r) = &keybinds_read
            && let Some(v) = mcm_helper::lenient_json(&r.bytes)
        {
            user_keys = mcm_helper::keybinds(&v).1.into_iter().map(|k| (k, false)).collect();
        }
        let Some(config_dir) = ix.find_dir(r"MCM\Config") else {
            self.keybinds_left(&user_keys, keybinds.as_ref(), keybinds_read.as_deref());
            return;
        };
        let mut folders: Vec<String> = (0..ix.dir_count() as u32)
            .filter(|d| *d != config_dir && ix.dir_parent(*d) == config_dir)
            .map(|d| ix.dir_name(d).to_string())
            .collect();
        folders.sort_by(|a, b| doryx_core::text::cmp_fold(a, b));
        // The mod of MCM Helper itself: a menu config it ships (SkyUI's) belongs to another mod.
        let helper_mod = provided(&ix, MCM_HELPER_DLL).and_then(|p| p.mod_name);
        for folder in folders {
            let cfg_rel = format!(r"MCM\Config\{folder}\config.json");
            let Some(cfg) = provided(&ix, &cfg_rel) else { continue };
            let Some(cfg_read) = self.read(&cfg.path, mcm_helper::MAX_BYTES) else { continue };
            let Some(v) = mcm_helper::lenient_json(&cfg_read.bytes) else { continue };
            let controls = mcm_helper::keymaps(&v);
            if controls.is_empty() {
                continue;
            }
            if let Some(m) = &cfg.mod_name {
                self.mcm_mods.insert(fold_case(m).into_owned());
            }
            let config_name = mcm_helper::config_mod_name(&v);
            let mod_name = config_name.clone().unwrap_or_else(|| folder.clone());
            let schema: &'a Schema = self.i.schema;
            let refine = schema.mcm_file(&cfg_rel);
            // The menu's texts (`$TOKEN`s) through the mod's translation files.
            let tr = if controls.iter().any(|k| k.text.as_deref().is_some_and(|t| t.trim_start().starts_with('$'))) {
                self.translations(&ix, &[mod_name.as_str(), folder.as_str()])
            } else {
                HashMap::new()
            };
            let title_of = |k: &mcm_helper::Keymap| mcm_helper::menu_text(k.text.as_deref(), &tr);
            let settings_rel = refine.and_then(|f| f.settings.clone()).unwrap_or_else(|| format!(r"MCM\Settings\{folder}.ini"));
            let user = provided(&ix, &settings_rel).or_else(|| provided(&ix, &format!(r"MCM\Settings\{mod_name}.ini")));
            let user_read = user.as_ref().and_then(|u| self.read(&u.path, MAX_CONFIG));
            let defaults = provided(&ix, &format!(r"MCM\Config\{folder}\settings.ini"));
            let defaults_read = defaults.as_ref().and_then(|d| self.read(&d.path, MAX_CONFIG));
            let mut layers = vec![user_read.as_ref().map(|r| ini_values(&r.bytes)).unwrap_or_default()];
            layers.push(defaults_read.as_ref().map(|r| ini_values(&r.bytes)).unwrap_or_default());
            let doc = Doc::Ini(layers);
            // Whose menu: the folder's mod, but a config shipped inside MCM Helper's own mod
            // (SkyUI's) names the menu's mod — the schema's refinement, else the config's
            // `modName`.
            let via_helper = matches!((&cfg.mod_name, &helper_mod), (Some(m), Some(h)) if eq_fold(m, h));
            let owner = if via_helper {
                let menu = refine.map(|f| f.mod_name.clone()).or_else(|| config_name.clone()).unwrap_or_else(|| folder.clone());
                format!("{menu} (меню через MCM Helper)")
            } else {
                cfg.label.clone()
            };
            let mut saved: Vec<KeyBinding> = Vec::new();
            for k in controls {
                if k.is_hotkey() {
                    let hit = user_keys.iter_mut().find(|(u, _)| {
                        eq_fold(&u.id, &k.id) && u.mod_name.as_deref().is_some_and(|m| eq_fold(m, &mod_name) || eq_fold(m, &folder))
                    });
                    let keycode = hit.map(|(u, used)| {
                        *used = true;
                        u.keycode
                    });
                    let action = title_of(&k).unwrap_or_else(|| k.id.clone());
                    self.push_hotkey(&owner, cfg.mod_name.as_deref(), &mod_name, &k.id, &action, keycode.flatten(), keybinds.as_ref(), keybinds_read.as_deref(), k.ignore_conflicts);
                    continue;
                }
                if !k.in_settings_ini() {
                    // A script property / global variable: the value lives in the save.
                    let mut b = self.saved_default(&owner, cfg.mod_name.as_deref(), &k, title_of(&k));
                    b.note = Some(format!("Источник «{}» — значение хранится в сохранении.", k.source_type.clone().unwrap_or_default()));
                    saved.push(b);
                    continue;
                }
                let Some(section) = k.section.clone() else { continue };
                let sb = refine
                    .and_then(|f| {
                        f.bindings.iter().find(|b| {
                            b.value.key.as_deref().is_some_and(|x| eq_fold(x, &k.key))
                                && b.value.section.as_deref().is_some_and(|x| eq_fold(x, &section))
                        })
                    })
                    .cloned()
                    .unwrap_or_else(|| SchemaBinding {
                        id: k.id.clone(),
                        title: title_of(&k),
                        value: Setting {
                            section: Some(section.clone()),
                            key: Some(k.key.clone()),
                            codes: CodeSystem::Dik,
                            items: None,
                            names: Vec::new(),
                            table: Vec::new(),
                            accepts: Vec::new(),
                            default: k.default_value.map(|d| d.to_string()),
                            fixed: None,
                            unbound: Vec::new(),
                            // A keymap control of MCM Helper is SkyUI's key option: it takes a
                            // key, a mouse button or a gamepad button (SKSE's numbering).
                            devices: vec![Device::Keyboard, Device::Mouse, Device::Gamepad],
                        },
                        also: Vec::new(),
                        modifiers: Vec::new(),
                        gamepad: None,
                        // MCM Helper's own «no key».
                        unbound: vec!["-1".into()],
                        trigger: Trigger::Press,
                        trigger_by: None,
                        // Where a control acts is the mod's business: unknown until a checked
                        // schema entry says (a wrong red key is worse than an amber one).
                        contexts: vec!["unknown".into()],
                        contexts_by: None,
                        enabled_by: None,
                        follows_game: None,
                        sources: Vec::new(),
                        checked_on: String::new(),
                        note: None,
                    });
                let mut sb = sb;
                if sb.title.is_none() {
                    sb.title = title_of(&k).or_else(|| Some(k.key.clone()));
                }
                if sb.value.default.is_none() {
                    sb.value.default = k.default_value.map(|d| d.to_string());
                }
                let e = self.eval(&sb, &doc, false, true);
                match (&user, &user_read) {
                    (Some(u), Some(r)) => {
                        let (u, r) = (u.clone(), r.clone());
                        self.push_file_binding(owner.clone(), Format::McmHelper, &sb, &u, &r, e, false, true);
                        if let Some(last) = self.bindings.last_mut() {
                            last.ignores_conflicts = k.ignore_conflicts;
                        }
                    }
                    _ => {
                        // No user file anywhere: the default, read-only (creating it is stage B).
                        let place = defaults.clone().unwrap_or_else(|| cfg.clone());
                        let read = defaults_read.clone().unwrap_or_else(|| cfg_read.clone());
                        let place = Prov { rel: settings_rel.clone(), ..place };
                        self.push_file_binding(owner.clone(), Format::McmHelper, &sb, &place, &read, e, false, true);
                        if let Some(last) = self.bindings.last_mut() {
                            last.editable = false;
                            last.read_only_reason = Some(NO_MCM_FILE.into());
                            last.ignores_conflicts = k.ignore_conflicts;
                            if let Some(f) = last.file.as_mut() {
                                f.id = None;
                                f.path = place.path.display().to_string();
                            }
                            let id = last.id.clone();
                            self.specs.remove(&id);
                        }
                    }
                }
            }
            if !saved.is_empty() {
                self.invisible.push(KeyInvisibleMod {
                    mod_name: owner.clone(),
                    mod_id: cfg.mod_name.as_deref().and_then(|m| self.i.ctx.ids.get(m)),
                    kind: KeyInvisibleKind::SaveGlobal,
                    text: format!(
                        "Часть клавиш меню MCM Helper этого мода хранится в сохранении (свойство скрипта или глобальная переменная). DXMod их не видит — поменять можно только в игре: MCM → {owner}."
                    ),
                    defaults: saved,
                });
            }
        }
        self.keybinds_left(&user_keys, keybinds.as_ref(), keybinds_read.as_deref());
    }

    /// The menu translations of an MCM Helper mod: `Interface\Translations\<name>_RUSSIAN.txt`,
    /// else `…_ENGLISH.txt`, the VFS winner of the first name that has one (the config's
    /// `modName`, then its folder). Empty when there is none.
    fn translations(&mut self, ix: &ConflictIndex, names: &[&str]) -> HashMap<String, String> {
        for lang in ["RUSSIAN", "ENGLISH"] {
            for name in names {
                let rel = format!(r"Interface\Translations\{name}_{lang}.txt");
                if let Some(p) = provided(ix, &rel)
                    && let Some(r) = self.read(&p.path, mcm_helper::MAX_TRANSLATION_BYTES)
                {
                    return mcm_helper::translations(&r.bytes);
                }
            }
        }
        HashMap::new()
    }

    /// A save-held MCM Helper control as a «save-default» binding (`title`: the menu's text).
    fn saved_default(&mut self, owner: &str, mod_name: Option<&str>, k: &mcm_helper::Keymap, title: Option<String>) -> KeyBinding {
        let chords: Vec<Chord> = k
            .default_value
            .and_then(|d| u32::try_from(d).ok())
            .filter(|c| Device::of(*c).is_some())
            .map(Chord::key)
            .into_iter()
            .collect();
        let id = self.unique_id(format!("s|{owner}|{}", k.id), "save");
        KeyBinding {
            id,
            owner: owner.to_string(),
            mod_id: mod_name.and_then(|m| self.i.ctx.ids.get(m)),
            action: title.unwrap_or_else(|| k.id.clone()),
            setting: k.id.clone(),
            source: KeySource::McmHelper,
            reliability: KeyReliability::SaveDefault,
            file: None,
            raw: k.default_value.map(|d| d.to_string()).unwrap_or_default(),
            code_system: KeyCodeSystem::Dik,
            chords: key_chords(&chords),
            trigger: KeyTrigger::Press,
            contexts: vec!["gameplay".into()],
            active: false,
            inactive_reason: Some("Значение хранится в сохранении; показано значение по умолчанию.".into()),
            editable: false,
            read_only_reason: Some("Клавиша хранится в сохранении — поменять её можно только в игре, в MCM мода.".into()),
            rewritten_by_game: false,
            overridden_copies: Vec::new(),
            ignores_conflicts: k.ignore_conflicts,
            note: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_hotkey(
        &mut self,
        owner: &str,
        mod_folder: Option<&str>,
        mcm_name: &str,
        id: &str,
        action: &str,
        keycode: Option<i64>,
        file: Option<&Prov>,
        read: Option<&FileRead>,
        ignore: bool,
    ) {
        let chords: Vec<Chord> =
            keycode.and_then(|c| u32::try_from(c).ok()).filter(|c| Device::of(*c).is_some()).map(Chord::key).into_iter().collect();
        let shipped = file.and_then(|p| p.mod_name.clone());
        let mut notes = vec![
            "Горячие клавиши MCM Helper всех модов хранятся в одном файле MCM\\Settings\\keybinds.json.".to_string(),
        ];
        if let Some(m) = &shipped {
            notes.push(format!("Его копию привёз мод «{m}». Обновление этого мода сбросит ваши горячие клавиши MCM Helper."));
        }
        if keycode.is_none() {
            notes.push("Клавиша не назначена.".into());
        }
        let bid = self.unique_id(format!("k|{mcm_name}|{id}"), "dup");
        self.bindings.push(KeyBinding {
            id: bid,
            owner: owner.to_string(),
            mod_id: mod_folder.and_then(|m| self.i.ctx.ids.get(m)),
            action: action.to_string(),
            setting: id.to_string(),
            source: KeySource::McmKeybind,
            reliability: KeyReliability::Exact,
            file: file.zip(read).map(|(p, r)| KeyFileRef {
                id: None,
                path: p.path.display().to_string(),
                rel_path: p.rel.clone(),
                line: None,
                sha256: r.sha.clone(),
            }),
            raw: keycode.map(|c| c.to_string()).unwrap_or_default(),
            code_system: KeyCodeSystem::Dik,
            chords: key_chords(&chords),
            trigger: KeyTrigger::Press,
            contexts: vec!["gameplay".into()],
            active: true,
            inactive_reason: None,
            editable: false,
            read_only_reason: Some(KEYBINDS_READ_ONLY.into()),
            rewritten_by_game: false,
            overridden_copies: file.map(|p| p.losers.clone()).unwrap_or_default(),
            ignores_conflicts: ignore,
            note: Some(notes.join(" ")),
        });
    }

    /// User hotkeys of `keybinds.json` no config describes.
    fn keybinds_left(&mut self, user: &[(mcm_helper::Keybind, bool)], file: Option<&Prov>, read: Option<&FileRead>) {
        for (k, used) in user {
            if *used {
                continue;
            }
            let m = k.mod_name.clone().unwrap_or_else(|| "MCM Helper".into());
            self.push_hotkey(&m, None, &m, &k.id, &k.id, k.keycode, file, read, false);
        }
    }

    // ------------------------------------------------------------ «возможно»

    fn possible(&mut self) {
        let ctx = self.i.ctx;
        let Some(ix) = ctx.index.clone() else { return };
        let mut covered: HashSet<String> = HashSet::new();
        let schema: &'a Schema = self.i.schema;
        for f in &schema.files {
            covered.insert(fold_case(&f.path).into_owned());
            covered.extend(f.copies.iter().map(|c| fold_case(c).into_owned()));
        }
        let listed: Vec<files::Listed> = files::data_inis(ctx, &ix)
            .into_iter()
            .filter(|l| {
                l.overridden_by.is_none()
                    && l.target.kind == crate::ini::model::IniFileKind::Skse
                    && !covered.contains(fold_case(&l.target.rel).as_ref())
                    && !engine::is_defaults_copy(&l.target.rel)
            })
            .collect();
        let facts = files::facts_many(&self.i.core.ini.facts, &listed);
        for (l, f) in listed.iter().zip(&facts) {
            let Some(f) = f else { continue };
            let hits: Vec<&(String, String, String)> =
                f.entries.iter().filter(|(s, k, v)| engine::looks_like_key(s, k, v)).collect();
            if hits.is_empty() {
                continue;
            }
            let Some(read) = self.read(&l.target.path, MAX_CONFIG) else { continue };
            let values = ini_values(&read.bytes);
            let tag = l.target.mod_name.clone().unwrap_or_else(|| if l.target.scope == IniScope::Overwrite { "Overwrite".into() } else { "Data".into() });
            let owner = match l.target.scope {
                IniScope::Mod => tag.clone(),
                IniScope::Overwrite => "Overwrite".into(),
                _ => "Файлы игры (Data)".into(),
            };
            for (s, k, v) in hits {
                if self.possible.len() + self.bindings.len() >= MAX_BINDINGS {
                    return;
                }
                let id = self.unique_id(format!("m|{tag}|{}|{s}|{k}", l.target.rel), "p");
                let confirmed = self.i.store.confirmed.get(&id).cloned();
                let system = match &confirmed {
                    Some(None) => continue,
                    Some(Some(sys)) if sys.eq_ignore_ascii_case("vk") => Some(CodeSystem::Vk),
                    Some(Some(_)) => Some(CodeSystem::Dik),
                    None => None,
                };
                let line = values.get(&(fold_case(s).into_owned(), fold_case(k).into_owned())).map(|x| x.1);
                let un = ["0".to_string(), "-1".to_string(), String::new()];
                let sys = system.unwrap_or(CodeSystem::Dik);
                let setting = Setting {
                    section: (!s.is_empty()).then(|| s.clone()),
                    key: Some(k.clone()),
                    codes: sys,
                    items: None,
                    names: Vec::new(),
                    table: Vec::new(),
                    accepts: Vec::new(),
                    default: None,
                    fixed: None,
                    unbound: Vec::new(),
                    // The owner said DIK or VK: keyboard codes.
                    devices: vec![Device::Keyboard],
                };
                let parsed = keys::parse_value(v, sys, &opts(&setting, &un, None));
                let (chords, readable) = match &parsed {
                    Parsed::Chord(c) if c.code != 0 => (vec![*c], true),
                    Parsed::Unbound => (Vec::new(), true),
                    // A key name or combo the DIK reader does not take.
                    _ => match keys::parse_value(v, CodeSystem::Name, &opts(&setting, &un, None)) {
                        Parsed::Chord(c) if system.is_none() => (vec![c], false),
                        _ => match keys::parse_value(v, CodeSystem::Combo, &opts(&setting, &un, None)) {
                            Parsed::Chord(c) if system.is_none() => (vec![c], false),
                            _ => (Vec::new(), false),
                        },
                    },
                };
                let file_id = l.target.id.clone();
                let label = if s.is_empty() { k.clone() } else { format!("[{s}] {k}") };
                let mut b = KeyBinding {
                    id: id.clone(),
                    owner: owner.clone(),
                    mod_id: l.target.mod_name.as_deref().and_then(|m| ctx.ids.get(m)),
                    action: k.clone(),
                    setting: label.clone(),
                    source: KeySource::Possible,
                    reliability: KeyReliability::Possible,
                    file: Some(KeyFileRef {
                        id: Some(file_id.clone()),
                        path: l.target.path.display().to_string(),
                        rel_path: l.target.rel.clone(),
                        line,
                        sha256: read.sha.clone(),
                    }),
                    raw: v.clone(),
                    code_system: sys.into(),
                    chords: key_chords(&chords),
                    trigger: KeyTrigger::Press,
                    contexts: vec!["unknown".into()],
                    active: true,
                    inactive_reason: None,
                    editable: false,
                    read_only_reason: Some(POSSIBLE_READ_ONLY.into()),
                    rewritten_by_game: files::row(&l.target, None, None, ctx, 0).rewritten_by_game,
                    overridden_copies: Vec::new(),
                    ignores_conflicts: false,
                    note: Some(format!(
                        "Похоже на клавишу, но DXMod не уверен: {label} = {v}. Отметьте, если это клавиша, — DXMod покажет её на клавиатуре."
                    )),
                };
                if system.is_none() {
                    self.possible.push(b);
                    continue;
                }
                // The owner's word: on the keyboard, editable through the INI writer (never
                // unbound — the «no key» value is not known).
                b.source = KeySource::SkseIni;
                b.note = Some(format!(
                    "Вы отметили это как клавишу ({}). DXMod не проверял это по описанию мода.",
                    if sys == CodeSystem::Vk { "код Windows VK" } else { "код DirectInput" }
                ));
                let refusal = if !readable {
                    Some("DXMod не понял это значение — показано как записано.".to_string())
                } else {
                    files::kind_refusal(&l.target, None, ctx).or_else(|| files::content_refusal(f))
                };
                if readable {
                    self.specs.insert(
                        id.clone(),
                        WriteSpec {
                            file_id: file_id.clone(),
                            file_name: l.target.name(),
                            value: Slot { setting, raw: v.clone(), line, present: true },
                            also: Vec::new(),
                            modifiers: Vec::new(),
                            gamepad: None,
                            unbound: Vec::new(),
                            mcm: false,
                            scope: l.target.scope,
                        },
                    );
                    self.by_file
                        .entry(fold_case(&file_id).into_owned())
                        .or_default()
                        .insert((fold_case(s).into_owned(), fold_case(k).into_owned()), id.clone());
                }
                b.editable = refusal.is_none();
                b.read_only_reason = refusal;
                self.bindings.push(b);
            }
        }
    }

    // ------------------------------------------------------------- «невидимые»

    /// Whether `mod_name`'s copy of a script is the one the game uses.
    fn script_wins(&self, ix: &ConflictIndex, rel: &str, mod_name: &str) -> bool {
        if let Some(t) = self.i.tree {
            return t.find_file(rel).and_then(|f| t.winner(f, 0)).is_some_and(|w| eq_fold(&w.name, mod_name));
        }
        match ix.who_provides(rel) {
            Some(w) => eq_fold(&w.winner_name, mod_name),
            // Only in archives and no archive layer yet: assume the mod's own copy.
            None => true,
        }
    }

    fn invisible_mods(&mut self) {
        let ctx = self.i.ctx;
        let (Some(flags), Some(ix)) = (self.i.flags, ctx.index.clone()) else { return };
        for (name, path) in &ctx.enabled {
            let key = fold_case(&path.display().to_string()).into_owned();
            let Some(list) = flags.get(&key) else { continue };
            let wins = |me: &Self, f: u8| {
                list.iter().any(|(rel, fl)| fl & f != 0 && me.script_wins(&ix, rel, name))
            };
            let classic = wins(self, engine::SCRIPT_CLASSIC_KEYMAP);
            let folded = fold_case(name).into_owned();
            let papyrus = !classic
                && !self.mcm_mods.contains(&folded)
                && !self.schema_mods.contains(&folded)
                && wins(self, engine::SCRIPT_REGISTER_FOR_KEY);
            if !classic && !papyrus {
                continue;
            }
            let defaults: Vec<KeyBinding> = self
                .copies
                .iter()
                .filter(|(m, _)| m.as_deref().is_some_and(|m| eq_fold(m, name)))
                .map(|(_, b)| {
                    let mut b = b.clone();
                    b.reliability = KeyReliability::SaveDefault;
                    b
                })
                .collect();
            let tail = if defaults.is_empty() { "" } else { " Ниже — значения по умолчанию." };
            let (kind, text) = if classic {
                (
                    KeyInvisibleKind::ClassicMcm,
                    format!("Мод хранит клавиши в сохранении. DXMod их не видит — поменять можно только в игре: MCM → {name}.{tail}"),
                )
            } else {
                (
                    KeyInvisibleKind::Papyrus,
                    format!(
                        "Мод назначает клавиши из своих скриптов (RegisterForKey). DXMod их не видит — смотрите меню мода в игре или его описание.{tail}"
                    ),
                )
            };
            self.invisible.push(KeyInvisibleMod { mod_name: name.clone(), mod_id: ctx.ids.get(name), kind, text, defaults });
        }
    }

    // ------------------------------------------------------------------ finish

    fn finish(mut self, generation: u64) -> Parts {
        let ctx = self.i.ctx;
        // Copies of mods that are not «невидимые» stay on the map (dashed, never in conflicts).
        let copies: Vec<KeyBinding> = std::mem::take(&mut self.copies).into_iter().map(|(_, b)| b).collect();
        self.bindings.extend(copies);
        let engine_in: Vec<EBinding> = self
            .bindings
            .iter()
            .filter(|b| b.source != KeySource::Copy && !b.chords.is_empty())
            .map(|b| EBinding {
                id: b.id.clone(),
                owner: b.owner.clone(),
                action: b.action.clone(),
                game: b.source == KeySource::Game,
                chords: b.chords.iter().filter_map(KeyChord::to_chord).collect(),
                trigger: match b.trigger {
                    KeyTrigger::Press => Trigger::Press,
                    KeyTrigger::Hold => Trigger::Hold,
                    KeyTrigger::Double => Trigger::Double,
                    KeyTrigger::Modifier => Trigger::Modifier,
                },
                contexts: b.contexts.clone(),
                active: b.active,
                inactive_reason: b.inactive_reason.clone(),
                reliability: match b.reliability {
                    KeyReliability::Exact => Reliability::Exact,
                    KeyReliability::Schema => Reliability::Schema,
                    KeyReliability::Possible => Reliability::Possible,
                    KeyReliability::SaveDefault => Reliability::SaveDefault,
                },
                event: (b.source == KeySource::Game).then(|| b.setting.clone()),
                held: self.held.get(&b.id).copied(),
                follows: self.follows.get(&b.id).cloned(),
            })
            .collect();
        let conflicts = conflicts_of(&engine_in, self.i.store);
        // Keys a standard keyboard does not have.
        let mut missing: Vec<KeyMissing> = Vec::new();
        for b in self.bindings.iter().filter(|b| b.source != KeySource::Copy && b.source != KeySource::Game) {
            for c in &b.chords {
                if c.device == KeyDevice::Keyboard && !keys::on_keyboard(c.code) {
                    match missing.iter_mut().find(|m| m.chord == *c) {
                        Some(m) => m.bindings.push(b.id.clone()),
                        None => missing.push(KeyMissing {
                            chord: c.clone(),
                            label: c.to_chord().map(|x| x.label()).unwrap_or_default(),
                            bindings: vec![b.id.clone()],
                        }),
                    }
                }
            }
        }
        let mods_of: Vec<&KeyBinding> =
            self.bindings.iter().filter(|b| b.source != KeySource::Game && b.source != KeySource::Copy && !b.chords.is_empty()).collect();
        let owners: BTreeSet<String> = mods_of.iter().map(|b| b.owner.to_lowercase()).collect();
        let stats = KeyStats {
            bindings: mods_of.len() as u32,
            mods: owners.len() as u32,
            conflicts: conflicts.iter().filter(|c| c.severity == KeyConflictSeverity::Conflict && !c.ignored).count() as u32,
            overlaps: conflicts.iter().filter(|c| c.severity == KeyConflictSeverity::Overlap && !c.ignored).count() as u32,
            invisible_mods: self.invisible.len() as u32,
            numpad: mods_of
                .iter()
                .filter(|b| b.active && b.chords.iter().any(|c| c.device == KeyDevice::Keyboard && keys::is_numpad(c.code)))
                .count() as u32,
        };
        let map = KeyMap {
            generation,
            profile: ctx.profile.clone(),
            game: self.game.clone(),
            bindings: self.bindings,
            possible: self.possible,
            conflicts,
            invisible: self.invisible,
            missing_keys: missing,
            stats,
            building: false,
        };
        Parts { map, specs: self.specs, engine: engine_in, by_file: self.by_file, stamps: self.stamps }
    }
}

/// The contract conflicts of an engine input (ignored ones flagged).
pub(crate) fn conflicts_of(engine_in: &[EBinding], store: &Store) -> Vec<KeyConflict> {
    engine::resolve(engine_in)
        .into_iter()
        .filter_map(|c| {
            Some(KeyConflict {
                ignored: store.ignored.contains(&c.id),
                id: c.id,
                chord: KeyChord::of(c.chord)?,
                contexts: c.contexts,
                severity: match c.severity {
                    engine::Severity::Conflict => KeyConflictSeverity::Conflict,
                    engine::Severity::Overlap => KeyConflictSeverity::Overlap,
                    engine::Severity::Info => KeyConflictSeverity::Info,
                },
                bindings: c.bindings,
                text: c.text,
            })
        })
        .collect()
}

/// Builds the map.
pub(crate) fn build(i: &Input<'_>, session: u64, generation: u64, flags_epoch: u64) -> Built {
    let mut b = Builder {
        i,
        stamps: Vec::new(),
        bindings: Vec::new(),
        possible: Vec::new(),
        copies: Vec::new(),
        invisible: Vec::new(),
        specs: HashMap::new(),
        held: HashMap::new(),
        follows: HashMap::new(),
        by_file: HashMap::new(),
        game: KeyGameSource { source: String::new(), custom: false },
        game_events: Vec::new(),
        game_contexts: 0,
        mcm_mods: HashSet::new(),
        schema_mods: HashSet::new(),
        ids: HashSet::new(),
    };
    let mut timings = Vec::new();
    let mut t = std::time::Instant::now();
    let mut lap = |name: &'static str, t: &mut std::time::Instant| {
        timings.push((name, t.elapsed().as_secs_f64() * 1000.0));
        *t = std::time::Instant::now();
    };
    b.controls();
    lap("game", &mut t);
    b.mcm_helper();
    lap("mcm-helper", &mut t);
    b.schema_files();
    lap("schema", &mut t);
    b.possible();
    lap("possible", &mut t);
    b.invisible_mods();
    lap("invisible", &mut t);
    let game_parse = (b.game_contexts, b.game_events.len());
    let p = b.finish(generation);
    lap("conflicts", &mut t);
    Built {
        session,
        index_generation: i.ctx.generation,
        inputs: inputs_of(i, flags_epoch),
        stamps: p.stamps,
        map: p.map,
        specs: p.specs,
        engine: p.engine,
        by_file: p.by_file,
        flags_known: i.flags.is_some(),
        game_parse,
        timings,
    }
}

/// The inputs of a build (compared before a cached map is reused).
pub(crate) fn inputs_of(i: &Input<'_>, flags_epoch: u64) -> Inputs {
    Inputs {
        store: super::store::stamp(&i.ctx.dxmod),
        flags_epoch,
        tree: i.tree.is_some(),
        schema: i.schema as *const Schema as usize,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_json_and_contexts() {
        let t = toml_values("\u{feff}# c\n[Hotkeys]\nPause = 0x3C # F2\nName = \"a # b\"\n[[Arr]]\nx=1\n".as_bytes());
        assert_eq!(t.get(&("hotkeys".into(), "pause".into())).map(|x| x.0.as_str()), Some("0x3C"));
        assert_eq!(t.get(&("hotkeys".into(), "name".into())).map(|x| (x.0.as_str(), x.1)), Some(("a # b", 4)));
        assert_eq!(t.get(&("arr".into(), "x".into())).map(|x| x.0.as_str()), Some("1"));
        let j: Value = serde_json::from_str(r#"{"config": {"swapKey": 47}, "General": [{"iKey": "0x10"}], "int": {"defkey": 82}}"#).unwrap();
        assert_eq!(json_at(&j, "config.swapKey"), Some(&Value::from(47)));
        assert_eq!(json_at(&j, "General[0].iKey").and_then(Value::as_str), Some("0x10"));
        assert_eq!(json_at(&j, "int.defkey"), Some(&Value::from(82)));
        assert_eq!(json_at(&j, "nope.x"), None);
        assert_eq!(json_at(&j, "General[5]"), None);
        assert_eq!(game_context("Main Gameplay"), "gameplay");
        assert_eq!(game_context("Item Menus"), "inventory");
        assert_eq!(game_context("TFC mode"), "other");
        assert!(same_raw("TRUE", "1") && same_raw(" 0x10 ", "16") && !same_raw("1", "2"));
    }
}
