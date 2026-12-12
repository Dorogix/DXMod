//! «Карта клавиш»: the checked key schema `data/keymap-schema.json` (design note §5 and the
//! file's own `fields` block): which file of which mod holds a hotkey, in which code system,
//! with which modifiers, «not bound» values, trigger, contexts and «enabled by» condition.
//! Without it a key setting cannot be told from a number (§1.2).
//!
//! The loader only (the data is written and fact-checked separately):
//! - the file may be absent (built without it, see `build.rs`): no schema, nothing fails;
//! - a UTF-8 BOM is dropped, unknown fields are ignored, entries are read one by one;
//! - every binding is read in full first; then **a binding whose `checked` is `null`, missing
//!   (and missing on its file), or has no date is ignored** and named in [`Schema::rejected`]
//!   (counted in [`Schema::unchecked`]) — the hints rule; a binding that does not read (an
//!   unknown code system / context / trigger / modifier, no setting, a duplicate id) is named
//!   too and counted in [`Schema::broken`];
//! - fields: `value` = `{section, key, codes}` (+ `items`, `table`, `accepts`, `default`,
//!   `fixed`, `unbound`, `devices` — the devices the mod reads from that setting: `keyboard`,
//!   `mouse`, `gamepad`; absent = keyboard only); `section: null` = an INI key before any section, and for JSON the
//!   `key` is the JSON path; `modifiers` = `ctrl` / `shift` / `alt` (a flag setting or
//!   `{fixed: true}`), `key` (a setting holding any held key), `combo` (an enum setting whose
//!   table gives the modifier key); `triggerBy`, `contextsBy`, `followsGame`, `note`;
//!   `format: "mcm-helper"` = refinements of MCM Helper keymap controls (`match.path` = the
//!   config, `match.settings` = the user file).

use std::sync::OnceLock;

use serde_json::{Map, Value};

use crate::keys::{self, CodeSystem, Device, EnumEntry};

include!(concat!(env!("OUT_DIR"), "/keymap_schema_data.rs"));

/// Contexts the contract knows (`KeyContext`).
pub const CONTEXTS: [&str; 16] = [
    "gameplay", "global", "menu", "inventory", "favorites", "magic", "map", "console", "mcm", "dialogue", "wheel", "photo",
    "scene", "furniture", "other", "unknown",
];

/// How a file is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Ini,
    Json,
    Toml,
    /// Refinements of MCM Helper keymap controls (values in the MCM Helper user INI).
    McmHelper,
}

impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Format::Ini => "ini",
            Format::Json => "json",
            Format::Toml => "toml",
            Format::McmHelper => "mcm-helper",
        }
    }
}

/// When the action fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Trigger {
    #[default]
    Press,
    Hold,
    Double,
    /// A held modifier of something else (never a conflict on its own).
    Modifier,
}

impl Trigger {
    pub fn parse(s: &str) -> Option<Trigger> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "press" => Trigger::Press,
            "hold" => Trigger::Hold,
            "double" => Trigger::Double,
            "modifier" => Trigger::Modifier,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Trigger::Press => "press",
            Trigger::Hold => "hold",
            Trigger::Double => "double",
            Trigger::Modifier => "modifier",
        }
    }
}

/// Where one value lives and how it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    /// INI / TOML section (`None`: an INI key before any section; always `None` for JSON).
    pub section: Option<String>,
    /// INI / TOML key or the JSON path (`config.swapKey`, `General[0].iKey`); `None` only for
    /// a [`Setting::fixed`] key.
    pub key: Option<String>,
    pub codes: CodeSystem,
    /// Code system of each element of a `list` / `combo`.
    pub items: Option<CodeSystem>,
    /// A name table (`name`): name → code.
    pub names: Vec<(String, u32)>,
    /// `table`: raw value → code / game event (`enum`, `mouse-index`).
    pub table: Vec<EnumEntry>,
    /// The documented forms of a `name` value.
    pub accepts: Vec<String>,
    /// The value the mod uses when the setting is absent from the file.
    pub default: Option<String>,
    /// A key the mod hard-codes (no setting).
    pub fixed: Option<String>,
    /// «No key» values of this setting itself (a modifier, an `also` or `gamepad` setting).
    pub unbound: Vec<String>,
    /// The devices whose codes the mod reads from this setting (`devices`; absent = keyboard
    /// only, so a mouse button or a pad button is never written where the mod does not say it
    /// reads one).
    pub devices: Vec<Device>,
}

impl Setting {
    /// The mod reads codes of `d` from this setting.
    pub fn accepts(&self, d: Device) -> bool {
        self.devices.contains(&d)
    }

    /// A `name` value may be a VK number (`accepts` says «VK»).
    pub fn numeric_vk(&self) -> bool {
        self.accepts.iter().any(|a| a.to_ascii_uppercase().contains("VK"))
    }

    /// `[Section] key`, `key` (before any section / a JSON path), «задана в моде».
    pub fn label(&self) -> String {
        match (&self.section, &self.key) {
            (Some(s), Some(k)) => format!("[{s}] {k}"),
            (None, Some(k)) => k.clone(),
            (_, None) => "задана в моде".into(),
        }
    }
}

/// What a modifier entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModRole {
    /// `ctrl` / `shift` / `alt`: a setting (usually a flag) switches that modifier on.
    Flag,
    /// `ctrl` / `shift` / `alt` with `{fixed: true}`: the mod always requires it.
    Fixed,
    /// `key`: a setting holding any key held as a modifier (Wheeler, PhotoMode…).
    Key,
    /// `combo`: an enum setting whose table gives the modifier key.
    Combo,
}

/// One modifier entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModifierField {
    pub role: ModRole,
    /// The modifier of `ctrl` / `shift` / `alt`.
    pub bit: Option<u8>,
    pub setting: Option<Setting>,
    /// With `fixed`: the settings that define which physical keys count (informative).
    pub keys: Vec<Setting>,
}

/// `{ section, key, equals }`: the binding works only when that setting has that value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnabledBy {
    pub section: Option<String>,
    pub key: String,
    pub equals: String,
}

/// `triggerBy`: a setting chooses the trigger (`None` in the table = «off»).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerBy {
    pub section: Option<String>,
    pub key: String,
    pub table: Vec<(String, Option<Trigger>)>,
}

/// `contextsBy`: a setting chooses the contexts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextsBy {
    pub section: Option<String>,
    pub key: String,
    pub equals: String,
    pub then: Vec<String>,
    pub otherwise: Vec<String>,
}

/// `followsGame`: that raw value means «the game's own key for this controlmap event».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowsGame {
    pub value: String,
    pub event: String,
}

/// One checked binding.
#[derive(Debug, Clone, PartialEq)]
pub struct SchemaBinding {
    pub id: String,
    /// Russian title.
    pub title: Option<String>,
    pub value: Setting,
    /// More settings of the same action (dMenu's `key_toggle_dmenu` and `…_mkb`).
    pub also: Vec<Setting>,
    pub modifiers: Vec<ModifierField>,
    pub gamepad: Option<Setting>,
    /// Raw values the mod documents as «no key»; empty = not documented (never unbound then).
    pub unbound: Vec<String>,
    pub trigger: Trigger,
    pub trigger_by: Option<TriggerBy>,
    pub contexts: Vec<String>,
    pub contexts_by: Option<ContextsBy>,
    pub enabled_by: Option<EnabledBy>,
    pub follows_game: Option<FollowsGame>,
    pub sources: Vec<(String, Option<String>)>,
    pub checked_on: String,
    /// Russian.
    pub note: Option<String>,
}

/// One file of the schema.
#[derive(Debug, Clone, PartialEq)]
pub struct SchemaFile {
    /// The mod's display name.
    pub mod_name: String,
    /// Data-relative, `\` separators (may hold `*` in its file name).
    pub path: String,
    /// The plugin that must be present.
    pub dll: Option<String>,
    /// `mcm-helper`: the MCM Helper user file (`MCM\Settings\<mod>.ini`).
    pub settings: Option<String>,
    pub format: Format,
    /// Defaults / factory copies (read for «по умолчанию», never in conflicts).
    pub copies: Vec<String>,
    pub bindings: Vec<SchemaBinding>,
}

/// The loaded schema.
#[derive(Debug, Clone, Default)]
pub struct Schema {
    pub version: Option<u64>,
    /// Files with at least one checked binding.
    pub files: Vec<SchemaFile>,
    /// Bindings in the file (read or not).
    pub total: usize,
    /// Entries not taken, with why (English, for the log).
    pub rejected: Vec<String>,
    /// Of them: bindings that read but were not checked.
    pub unchecked: usize,
    /// Of them: entries that do not read.
    pub broken: usize,
    /// The file did not read at all (English, for the log).
    pub error: Option<String>,
}

impl Schema {
    /// Checked bindings.
    pub fn bindings(&self) -> usize {
        self.files.iter().map(|f| f.bindings.len()).sum()
    }

    /// The `mcm-helper` entry of an MCM Helper config (`MCM\Config\<mod>\config.json`).
    pub fn mcm_file(&self, config_rel: &str) -> Option<&SchemaFile> {
        let want = path_norm(config_rel);
        self.files.iter().find(|f| f.format == Format::McmHelper && f.path.eq_ignore_ascii_case(&want))
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// The date of a `checked` (object with `on` / `date`, or a date string); it must start with a
/// digit.
fn checked_on(v: Option<&Value>) -> Option<String> {
    let d = match v? {
        Value::Object(o) => text(o.get("on")).or_else(|| text(o.get("date"))),
        Value::String(s) => Some(s.trim().to_string()),
        _ => None,
    }?;
    d.chars().next().is_some_and(|c| c.is_ascii_digit()).then_some(d)
}

fn path_norm(s: &str) -> String {
    s.trim().replace('/', "\\").trim_start_matches(['\\', '.']).to_string()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| match x {
                Value::String(s) => Some(s.trim().to_string()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        Some(Value::String(s)) => vec![s.trim().to_string()],
        Some(Value::Number(n)) => vec![n.to_string()],
        _ => Vec::new(),
    }
}

/// What a table value means: a code, a modifier, a game event or nothing.
fn meaning(m: &Value) -> (Option<u32>, u8, Option<String>) {
    match m {
        Value::Number(n) => (n.as_u64().and_then(|x| u32::try_from(x).ok()).filter(|c| *c > 0), 0, None),
        Value::String(s) => {
            let t = s.trim().to_ascii_lowercase();
            match t.as_str() {
                "" | "none" | "null" | "-" => (None, 0, None),
                "ctrl" | "control" => (None, keys::CTRL, None),
                "shift" => (None, keys::SHIFT, None),
                "alt" => (None, keys::ALT, None),
                _ => (keys::parse_name(s, None).or_else(|| keys::parse_int(s).and_then(|n| u32::try_from(n).ok())), 0, None),
            }
        }
        Value::Object(o) => {
            let ev = text(o.get("gameEvent"));
            let code = o.get("code").and_then(|c| match c {
                Value::Number(n) => n.as_u64().and_then(|x| u32::try_from(x).ok()).filter(|c| *c > 0),
                Value::String(s) => keys::parse_int(s).and_then(|n| u32::try_from(n).ok()).or_else(|| keys::parse_name(s, None)),
                _ => None,
            });
            match (ev, code) {
                (Some(ev), _) => (None, 0, Some(ev)),
                (None, Some(c)) => (Some(c), 0, None),
                (None, None) => o.get("key").map_or((None, 0, None), meaning),
            }
        }
        _ => (None, 0, None),
    }
}

/// A table: `{"1": {"code": 257, "name": …}}`, `{"0": {"gameEvent": "Jump"}}`, `{"1": "LShift"}`,
/// `{"1": 42}`, `[{"value": "1", "key": "shift"}]`.
fn table(v: Option<&Value>) -> Vec<EnumEntry> {
    let entry = |value: String, m: &Value| {
        let (code, mods, game_event) = meaning(m);
        EnumEntry { value, code, mods, game_event }
    };
    match v {
        Some(Value::Object(o)) => o.iter().map(|(k, m)| entry(k.trim().to_string(), m)).collect(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|e| {
                let o = e.as_object()?;
                let value = text(o.get("value"))?;
                Some(entry(value, e))
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn name_table(v: Option<&Value>) -> Vec<(String, u32)> {
    match v {
        Some(Value::Object(o)) => o
            .iter()
            .filter_map(|(k, c)| {
                let code = match c {
                    Value::Number(n) => n.as_u64().and_then(|x| u32::try_from(x).ok()),
                    Value::String(s) => keys::parse_int(s).and_then(|n| u32::try_from(n).ok()).or_else(|| keys::parse_name(s, None)),
                    _ => None,
                }?;
                Some((k.trim().to_string(), code))
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn codes(v: Option<&Value>, what: &str) -> Result<CodeSystem, String> {
    let raw = text(v).unwrap_or_else(|| "dik".into());
    match CodeSystem::parse(&raw) {
        Some(CodeSystem::Game) => Err(format!("{what}: code system \"game\" is the game's own file")),
        Some(c) => Ok(c),
        None => Err(format!("{what}: unknown code system \"{raw}\"")),
    }
}

/// A setting object; `Err` names what is wrong.
fn setting(v: &Value, format: Format, what: &str) -> Result<Setting, String> {
    let o = v.as_object().ok_or_else(|| format!("{what} is not an object"))?;
    let codes = codes(o.get("codes"), what)?;
    let items = match o.get("items") {
        None | Some(Value::Null) => None,
        Some(i) => Some(self::codes(Some(i), &format!("{what}.items"))?),
    };
    let fixed = text(o.get("fixed"));
    let (section, key) = match format {
        // JSON: `key` is the path (`path` accepted too).
        Format::Json => (None, text(o.get("key")).or_else(|| text(o.get("path")))),
        _ => {
            let key = text(o.get("key"));
            let section = text(o.get("section"));
            match (key, text(o.get("path"))) {
                (Some(k), _) => (section, Some(k)),
                // TOML `table.key`.
                (None, Some(p)) => match p.rsplit_once('.') {
                    Some((t, k)) => (Some(t.to_string()), Some(k.to_string())),
                    None => (None, Some(p)),
                },
                (None, None) => (None, None),
            }
        }
    };
    if key.is_none() && fixed.is_none() {
        return Err(format!("{what}: no key"));
    }
    let tbl = table(o.get("table").or_else(|| o.get("enum")).or_else(|| o.get("values")));
    if codes == CodeSystem::Enum && tbl.is_empty() && fixed.is_none() {
        return Err(format!("{what}: an enum without its table"));
    }
    let devices = match o.get("devices") {
        None | Some(Value::Null) => vec![Device::Keyboard],
        Some(d) => {
            let mut out = Vec::new();
            for name in strings(Some(d)) {
                let dev = match name.to_ascii_lowercase().as_str() {
                    "keyboard" => Device::Keyboard,
                    "mouse" => Device::Mouse,
                    "gamepad" => Device::Gamepad,
                    _ => return Err(format!("{what}: unknown device \"{name}\"")),
                };
                if !out.contains(&dev) {
                    out.push(dev);
                }
            }
            if out.is_empty() {
                return Err(format!("{what}: an empty devices list"));
            }
            out
        }
    };
    Ok(Setting {
        section,
        key,
        codes,
        items,
        names: name_table(o.get("names")),
        table: tbl,
        accepts: strings(o.get("accepts")),
        default: text(o.get("default")),
        fixed,
        unbound: strings(o.get("unbound")),
        devices,
    })
}

fn contexts(v: Option<&Value>, what: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for c in strings(v) {
        let l = c.to_ascii_lowercase();
        if !CONTEXTS.contains(&l.as_str()) {
            return Err(format!("{what}: unknown context \"{c}\""));
        }
        if !out.contains(&l) {
            out.push(l);
        }
    }
    Ok(out)
}

fn modifiers(v: Option<&Value>, format: Format) -> Result<Vec<ModifierField>, String> {
    let Some(Value::Object(m)) = v else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for (name, x) in m {
        if x.is_null() {
            continue;
        }
        let what = format!("modifiers.{name}");
        let lower = name.to_ascii_lowercase();
        let bit = match lower.as_str() {
            "ctrl" | "control" => Some(keys::CTRL),
            "shift" => Some(keys::SHIFT),
            "alt" => Some(keys::ALT),
            "key" | "combo" => None,
            _ => return Err(format!("{what}: unknown modifier")),
        };
        let fixed = x.get("fixed").and_then(Value::as_bool) == Some(true);
        let role = match (lower.as_str(), fixed) {
            ("key", _) => ModRole::Key,
            ("combo", _) => ModRole::Combo,
            (_, true) => ModRole::Fixed,
            _ => ModRole::Flag,
        };
        let setting = if role == ModRole::Fixed { None } else { Some(setting(x, format, &what)?) };
        let keys = match x.get("keys") {
            Some(Value::Array(a)) => a.iter().filter_map(|k| self::setting(k, format, &what).ok()).collect(),
            _ => Vec::new(),
        };
        out.push(ModifierField { role, bit, setting, keys });
    }
    Ok(out)
}

/// Reads one binding (everything but the check).
fn binding(o: &Map<String, Value>, id: &str, format: Format) -> Result<SchemaBinding, String> {
    let value_v = o.get("value").ok_or("no value")?;
    let value = setting(value_v, format, "value")?;
    let mut also = Vec::new();
    if let Some(Value::Array(a)) = o.get("also") {
        for (i, x) in a.iter().enumerate() {
            also.push(setting(x, format, &format!("also[{i}]"))?);
        }
    }
    let gamepad = match o.get("gamepad") {
        Some(Value::Null) | None => None,
        Some(x) => Some(setting(x, format, "gamepad")?),
    };
    let trigger = match text(o.get("trigger")) {
        Some(t) => Trigger::parse(&t).ok_or_else(|| format!("unknown trigger \"{t}\""))?,
        None => Trigger::Press,
    };
    let trigger_by = match o.get("triggerBy") {
        Some(Value::Object(t)) => {
            let mut table = Vec::new();
            if let Some(Value::Object(m)) = t.get("table") {
                for (k, v) in m {
                    let s = text(Some(v)).unwrap_or_default();
                    let tr = if s.eq_ignore_ascii_case("off") {
                        None
                    } else {
                        Some(Trigger::parse(&s).ok_or_else(|| format!("triggerBy: unknown trigger \"{s}\""))?)
                    };
                    table.push((k.trim().to_string(), tr));
                }
            }
            Some(TriggerBy { section: text(t.get("section")), key: text(t.get("key")).ok_or("triggerBy without a key")?, table })
        }
        _ => None,
    };
    let contexts_by = match o.get("contextsBy") {
        Some(Value::Object(c)) => Some(ContextsBy {
            section: text(c.get("section")),
            key: text(c.get("key")).ok_or("contextsBy without a key")?,
            equals: text(c.get("equals")).unwrap_or_else(|| "1".into()),
            then: contexts(c.get("then"), "contextsBy.then")?,
            otherwise: contexts(c.get("else"), "contextsBy.else")?,
        }),
        _ => None,
    };
    let enabled_by = match o.get("enabledBy") {
        Some(Value::Object(e)) => Some(EnabledBy {
            section: text(e.get("section")),
            key: text(e.get("key")).ok_or("enabledBy without a key")?,
            equals: text(e.get("equals")).unwrap_or_else(|| "1".into()),
        }),
        _ => None,
    };
    let follows_game = match o.get("followsGame") {
        Some(Value::Object(f)) => Some(FollowsGame {
            value: text(f.get("value")).ok_or("followsGame without a value")?,
            event: text(f.get("event")).ok_or("followsGame without an event")?,
        }),
        _ => None,
    };
    let sources = match o.get("sources") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|s| {
                let so = s.as_object()?;
                let url = text(so.get("url"));
                let title = text(so.get("title")).or_else(|| url.clone())?;
                Some((title, url))
            })
            .collect(),
        _ => Vec::new(),
    };
    Ok(SchemaBinding {
        id: id.to_string(),
        title: text(o.get("title")),
        value,
        also,
        modifiers: modifiers(o.get("modifiers"), format)?,
        gamepad,
        unbound: strings(o.get("unbound")),
        trigger,
        trigger_by,
        contexts: contexts(o.get("contexts"), "contexts")?,
        contexts_by,
        enabled_by,
        follows_game,
        sources,
        checked_on: String::new(),
        note: text(o.get("note")),
    })
}

fn file_entry(o: &Map<String, Value>, i: usize, out: &mut Schema) {
    let mod_name = text(o.get("mod")).unwrap_or_default();
    let file_check = checked_on(o.get("checked"));
    let list = o.get("bindings").and_then(Value::as_array).cloned().unwrap_or_default();
    out.total += list.len();
    let format = match text(o.get("format")).unwrap_or_else(|| "ini".into()).to_ascii_lowercase().as_str() {
        "ini" => Format::Ini,
        "json" => Format::Json,
        "toml" => Format::Toml,
        "mcm-helper" | "mcm" => Format::McmHelper,
        f => {
            out.broken += list.len().max(1);
            out.rejected.push(format!("file {i} ({mod_name}): unknown format \"{f}\""));
            return;
        }
    };
    let m = o.get("match").and_then(Value::as_object);
    let Some(path) = m.and_then(|m| text(m.get("path"))).or_else(|| text(o.get("path"))) else {
        out.broken += list.len().max(1);
        out.rejected.push(format!("file {i} ({mod_name}): no match.path"));
        return;
    };
    let mut f = SchemaFile {
        mod_name: if mod_name.is_empty() { path_norm(&path) } else { mod_name.clone() },
        path: path_norm(&path),
        dll: m.and_then(|m| text(m.get("dll"))).map(|d| path_norm(&d)),
        settings: m.and_then(|m| text(m.get("settings"))).map(|d| path_norm(&d)),
        format,
        copies: strings(o.get("copies")).iter().map(|c| path_norm(c)).filter(|c| !c.is_empty()).collect(),
        bindings: Vec::new(),
    };
    let mut seen: Vec<String> = Vec::new();
    for b in &list {
        let Some(bo) = b.as_object() else {
            out.broken += 1;
            out.rejected.push(format!("file {i} ({}): a binding is not an object", f.mod_name));
            continue;
        };
        let Some(id) = text(bo.get("id")) else {
            out.broken += 1;
            out.rejected.push(format!("file {i} ({}): a binding without an id", f.mod_name));
            continue;
        };
        let tag = |e: &str| format!("file {i} ({}): {id}: {e}", f.mod_name);
        if seen.iter().any(|s| s.eq_ignore_ascii_case(&id)) {
            out.broken += 1;
            out.rejected.push(tag("duplicate id, the first is kept"));
            continue;
        }
        seen.push(id.clone());
        if bo.get("dropped").and_then(Value::as_bool) == Some(true) {
            out.rejected.push(tag("dropped by the fact check"));
            continue;
        }
        let parsed = match binding(bo, &id, format) {
            Ok(p) => p,
            Err(e) => {
                out.broken += 1;
                out.rejected.push(tag(&format!("does not read: {e}")));
                continue;
            }
        };
        // An explicit `"checked": null` is unchecked even when the file was checked.
        let checked = match bo.get("checked") {
            Some(c) => checked_on(Some(c)),
            None => file_check.clone(),
        };
        match checked {
            Some(on) => f.bindings.push(SchemaBinding { checked_on: on, ..parsed }),
            None => {
                out.unchecked += 1;
                out.rejected.push(tag("not checked (checked is null or has no date)"));
            }
        }
    }
    if f.bindings.is_empty() {
        return;
    }
    // The same path twice: the bindings join the first entry.
    match out.files.iter_mut().find(|x| x.path.eq_ignore_ascii_case(&f.path) && x.format == f.format) {
        Some(x) => {
            for b in f.bindings {
                if x.bindings.iter().any(|y| y.id.eq_ignore_ascii_case(&b.id)) {
                    out.broken += 1;
                    out.rejected.push(format!("file {i} ({}): {}: duplicate id, the first is kept", x.mod_name, b.id));
                } else {
                    x.bindings.push(b);
                }
            }
        }
        None => out.files.push(f),
    }
}

/// Reads a schema (lenient, see the module docs).
pub fn parse(raw: &str) -> Schema {
    let mut out = Schema::default();
    let root: Value = match serde_json::from_str(raw.trim_start_matches('\u{feff}')) {
        Ok(v) => v,
        Err(e) => {
            out.error = Some(format!("keymap-schema.json does not read: {e}"));
            return out;
        }
    };
    out.version = root.get("version").and_then(Value::as_u64);
    let Some(files) = root.get("files").and_then(Value::as_array) else {
        out.error = Some("keymap-schema.json has no \"files\" list".into());
        return out;
    };
    for (i, f) in files.iter().enumerate() {
        match f.as_object() {
            Some(o) => file_entry(o, i, &mut out),
            None => {
                out.broken += 1;
                out.rejected.push(format!("file {i}: not an object"));
            }
        }
    }
    out
}

/// The embedded schema, read once (empty without the file).
pub fn schema() -> &'static Schema {
    static DATA: OnceLock<Schema> = OnceLock::new();
    DATA.get_or_init(|| EMBEDDED.map(parse).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "\u{feff}{ \"version\": 1, \"fields\": { \"_about\": \"x\" }, \"futureField\": true,
      \"files\": [
        { \"mod\": \"Risa's All In One Menu\",
          \"match\": { \"path\": \"SKSE/Plugins/Risa/Risa.ini\", \"dll\": \"SKSE\\\\Plugins\\\\Risa.dll\" },
          \"format\": \"ini\", \"copies\": [\"SKSE\\\\Plugins\\\\Risa\\\\Defaults\\\\Risa.ini\"],
          \"bindings\": [
            { \"id\": \"open\", \"title\": \"Открыть меню\",
              \"value\": { \"section\": \"General\", \"key\": \"HotkeyDIK\", \"codes\": \"dik\", \"devices\": [\"keyboard\", \"Mouse\", \"keyboard\"] },
              \"modifiers\": { \"ctrl\": { \"section\": \"General\", \"key\": \"HotkeyCtrl\", \"codes\": \"flag\" }, \"alt\": null },
              \"gamepad\": { \"section\": \"General\", \"key\": \"Pad\", \"codes\": \"skse\" },
              \"unbound\": [\"0\"], \"trigger\": \"press\", \"contexts\": [\"gameplay\", \"Menu\"],
              \"enabledBy\": { \"section\": \"General\", \"key\": \"bEnabled\", \"equals\": \"true\" },
              \"triggerBy\": { \"section\": \"General\", \"key\": \"Mode\", \"table\": { \"HOLD\": \"hold\", \"OFF\": \"off\" } },
              \"sources\": [ { \"title\": \"комментарии в файле мода\", \"url\": null } ],
              \"checked\": { \"by\": \"independent-accuracy\", \"on\": \"2026-11-19\" } },
            { \"id\": \"unchecked\", \"value\": { \"section\": \"General\", \"key\": \"X\" }, \"checked\": null },
            { \"id\": \"nodate\", \"value\": { \"section\": \"General\", \"key\": \"X\" }, \"checked\": { \"by\": \"someone\" } },
            { \"id\": \"missing\", \"value\": { \"section\": \"General\", \"key\": \"X\" } },
            { \"id\": \"badcodes\", \"value\": { \"section\": \"General\", \"key\": \"X\", \"codes\": \"morse\" }, \"checked\": \"2026-11-19\" },
            { \"id\": \"OPEN\", \"value\": { \"section\": \"General\", \"key\": \"Y\" }, \"checked\": \"2026-11-19\" },
            { \"id\": \"dropped\", \"dropped\": true, \"value\": { \"section\": \"General\", \"key\": \"Z\" }, \"checked\": \"2026-11-19\" },
            { \"id\": \"ctx\", \"value\": { \"section\": \"General\", \"key\": \"Z\" }, \"contexts\": [\"moon\"], \"checked\": \"2026-11-19\" },
            { \"id\": \"fixed\", \"value\": { \"section\": null, \"key\": null, \"codes\": \"dik\", \"fixed\": \"26\" }, \"checked\": \"2026-11-19\" },
            { \"id\": \"nokey\", \"value\": { \"section\": null, \"key\": null, \"codes\": \"dik\" }, \"checked\": \"2026-11-19\" },
            { \"id\": \"baddev\", \"value\": { \"section\": \"General\", \"key\": \"W\", \"devices\": [\"joystick\"] }, \"checked\": \"2026-11-19\" },
            { \"id\": \"nodev\", \"value\": { \"section\": \"General\", \"key\": \"W\", \"devices\": [] }, \"checked\": \"2026-11-19\" }
          ] },
        { \"mod\": \"Sectionless\", \"format\": \"ini\", \"checked\": { \"on\": \"2026-11-19\" },
          \"match\": { \"path\": \"SKSE\\\\Plugins\\\\Corpses.ini\" },
          \"bindings\": [ { \"id\": \"toggle\", \"value\": { \"section\": null, \"key\": \"iToggleKey\", \"default\": 68 }, \"unbound\": [0],
                          \"followsGame\": { \"value\": \"-1\", \"event\": \"Wait\" } } ] },
        { \"mod\": \"Cam\", \"format\": \"json\", \"match\": { \"path\": \"SKSE\\\\Plugins\\\\Cam.json\" },
          \"bindings\": [ { \"id\": \"swap\", \"value\": { \"section\": null, \"key\": \"config.swapKey\", \"codes\": \"skse\" }, \"unbound\": [\"-1\"],
                          \"checked\": { \"on\": \"2026-11-19\" } } ] },
        { \"mod\": \"Tweaks\", \"format\": \"ini\", \"match\": { \"path\": \"SKSE\\\\Plugins\\\\Tweaks.ini\" },
          \"bindings\": [ { \"id\": \"osd\", \"value\": { \"section\": \"OSD\", \"key\": \"ToggleKey\", \"codes\": \"dik\" },
                          \"modifiers\": { \"combo\": { \"section\": \"OSD\", \"key\": \"ComboKey\", \"codes\": \"enum\",
                                                      \"table\": { \"1\": { \"code\": 42, \"name\": \"Left Shift\" }, \"7\": { \"code\": 219 } } },
                                         \"shift\": { \"fixed\": true, \"keys\": [ { \"section\": \"H\", \"key\": \"LShift\", \"codes\": \"dik\" } ] },
                                         \"key\": { \"section\": \"OSD\", \"key\": \"Held\", \"codes\": \"skse\", \"unbound\": [\"0\"] } },
                          \"contextsBy\": { \"section\": \"OSD\", \"key\": \"ConsoleOnly\", \"equals\": \"true\", \"then\": [\"console\"], \"else\": [\"unknown\"] },
                          \"checked\": \"2026-11-19\" },
                        { \"id\": \"parkour\", \"value\": { \"section\": \"MCM\", \"key\": \"iPreset\", \"codes\": \"enum\",
                          \"table\": { \"0\": { \"gameEvent\": \"Jump\", \"name\": \"Jump Key\" } } }, \"checked\": \"2026-11-19\" },
                        { \"id\": \"combo-items\", \"value\": { \"section\": \"GUI\", \"key\": \"ToggleKeys\", \"codes\": \"combo\", \"items\": \"dik\" },
                          \"checked\": \"2026-11-19\" } ] },
        { \"mod\": \"Weird\", \"format\": \"yaml\", \"match\": { \"path\": \"x.yaml\" }, \"bindings\": [] },
        { \"mod\": \"PhotoMode\", \"format\": \"mcm-helper\",
          \"match\": { \"path\": \"MCM\\\\Config\\\\PhotoMode\\\\config.json\", \"dll\": null, \"settings\": \"MCM\\\\Settings\\\\PhotoMode.ini\" },
          \"bindings\": [ { \"id\": \"next\", \"value\": { \"section\": \"Controls\", \"key\": \"iNextTabKey\", \"codes\": \"skse\" },
                          \"contexts\": [\"photo\"], \"checked\": \"2026-11-19\" } ] },
        \"garbage\"
      ] }";

    #[test]
    fn the_loader_takes_only_checked_bindings() {
        let s = parse(FIXTURE);
        assert_eq!(s.error, None);
        assert_eq!(s.version, Some(1));
        assert_eq!(s.files.len(), 5, "{:#?}", s.rejected);
        let risa = &s.files[0];
        assert_eq!(risa.path, r"SKSE\Plugins\Risa\Risa.ini");
        assert_eq!(risa.dll.as_deref(), Some(r"SKSE\Plugins\Risa.dll"));
        assert_eq!(risa.copies, vec![r"SKSE\Plugins\Risa\Defaults\Risa.ini".to_string()]);
        assert_eq!(risa.bindings.len(), 2);
        let b = &risa.bindings[0];
        assert_eq!((b.id.as_str(), b.title.as_deref(), b.checked_on.as_str()), ("open", Some("Открыть меню"), "2026-11-19"));
        assert_eq!((b.value.section.as_deref(), b.value.key.as_deref(), b.value.codes), (Some("General"), Some("HotkeyDIK"), CodeSystem::Dik));
        assert_eq!((b.modifiers.len(), b.modifiers[0].role, b.modifiers[0].bit), (1, ModRole::Flag, Some(keys::CTRL)));
        assert_eq!(b.gamepad.as_ref().map(|g| g.codes), Some(CodeSystem::Dik), "skse = dik");
        // Devices: as listed (case-insensitive, deduplicated); absent = keyboard only.
        assert_eq!(b.value.devices, vec![Device::Keyboard, Device::Mouse]);
        assert!(b.value.accepts(Device::Mouse) && !b.value.accepts(Device::Gamepad));
        assert_eq!(b.gamepad.as_ref().map(|g| g.devices.clone()), Some(vec![Device::Keyboard]));
        assert_eq!(b.contexts, vec!["gameplay".to_string(), "menu".to_string()]);
        assert_eq!(b.enabled_by.as_ref().map(|e| e.equals.as_str()), Some("true"));
        let tb = b.trigger_by.as_ref().unwrap();
        assert!(tb.table.contains(&("HOLD".to_string(), Some(Trigger::Hold))) && tb.table.contains(&("OFF".to_string(), None)));
        assert_eq!(b.sources, vec![("комментарии в файле мода".to_string(), None)]);
        let fixed = &risa.bindings[1];
        assert_eq!((fixed.value.key.as_deref(), fixed.value.fixed.as_deref()), (None, Some("26")));
        // A file-level check covers its bindings; a sectionless key with a default; followsGame.
        let c = &s.files[1].bindings[0];
        assert_eq!((c.value.section.as_deref(), c.value.default.as_deref(), c.unbound.clone()), (None, Some("68"), vec!["0".to_string()]));
        assert_eq!(c.follows_game.as_ref().map(|f| (f.value.as_str(), f.event.as_str())), Some(("-1", "Wait")));
        assert_eq!((s.files[2].format, s.files[2].bindings[0].value.key.as_deref()), (Format::Json, Some("config.swapKey")));
        let osd = &s.files[3].bindings[0];
        let roles: Vec<ModRole> = osd.modifiers.iter().map(|m| m.role).collect();
        assert!(roles.contains(&ModRole::Combo) && roles.contains(&ModRole::Fixed) && roles.contains(&ModRole::Key), "{roles:?}");
        let combo = osd.modifiers.iter().find(|m| m.role == ModRole::Combo).unwrap();
        assert_eq!(combo.setting.as_ref().unwrap().table.iter().find(|e| e.value == "1").and_then(|e| e.code), Some(42));
        let held = osd.modifiers.iter().find(|m| m.role == ModRole::Key).unwrap();
        assert_eq!(held.setting.as_ref().unwrap().unbound, vec!["0".to_string()]);
        assert_eq!(osd.modifiers.iter().find(|m| m.role == ModRole::Fixed).unwrap().keys.len(), 1);
        assert_eq!(osd.contexts_by.as_ref().map(|c| (c.then.clone(), c.otherwise.clone())), Some((vec!["console".into()], vec!["unknown".into()])));
        let parkour = &s.files[3].bindings[1];
        assert_eq!(parkour.value.table[0].game_event.as_deref(), Some("Jump"));
        assert_eq!(s.files[3].bindings[2].value.items, Some(CodeSystem::Dik));
        // MCM Helper refinements by their config.
        let pm = s.mcm_file("MCM/Config/PhotoMode/config.json").unwrap();
        assert_eq!((pm.settings.as_deref(), pm.bindings[0].contexts.clone()), (Some(r"MCM\Settings\PhotoMode.ini"), vec!["photo".to_string()]));
        // Rejected, each named: unchecked (null, no date, missing), unknown codes, a duplicate id,
        // dropped, unknown context, no key, unknown format, a broken file entry.
        for want in [
            "unchecked: not checked",
            "nodate: not checked",
            "missing: not checked",
            "unknown code system",
            "OPEN: duplicate id",
            "dropped by the fact check",
            "unknown context",
            "nokey: does not read: value: no key",
            "unknown format",
            "file 6: not an object",
            "baddev: does not read: value: unknown device \"joystick\"",
            "nodev: does not read: value: an empty devices list",
        ] {
            assert!(s.rejected.iter().any(|r| r.contains(want)), "{want}: {:#?}", s.rejected);
        }
        assert_eq!((s.unchecked, s.total), (3, 18));
        assert_eq!(s.bindings(), 8);
        // Not JSON, or no list.
        assert!(parse("{").error.is_some());
        assert!(parse("{}").error.is_some());
    }

    /// The REAL `data/keymap-schema.json` (written and fact-checked separately): every entry
    /// reads, and exactly the checked bindings are kept — with `checked: null` all are ignored.
    /// Counts are printed.
    #[test]
    fn the_real_schema_reads_and_keeps_only_checked_bindings() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data").join("keymap-schema.json");
        let Ok(raw) = std::fs::read_to_string(&path) else {
            println!("{} is not there: nothing to check", path.display());
            return;
        };
        let s = parse(&raw);
        assert!(s.error.is_none(), "{:?}", s.error);
        // Count the file independently of the loader.
        let root: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap();
        let files = root["files"].as_array().unwrap();
        let all: Vec<&Value> = files.iter().flat_map(|f| f["bindings"].as_array().into_iter().flatten()).collect();
        let dated = |v: &Value| v.as_str().is_some_and(|s| s.chars().next().is_some_and(|c| c.is_ascii_digit()));
        let checked = |b: &Value| match &b["checked"] {
            Value::Object(o) => o.get("on").is_some_and(dated) || o.get("date").is_some_and(dated),
            v @ Value::String(_) => dated(v),
            _ => false,
        };
        let n_checked = all.iter().filter(|b| checked(b)).count();
        println!(
            "keymap-schema.json: {} files, {} bindings; checked {n_checked}, unchecked {}; loader: kept {} in {} files, \
             ignored as unchecked {}, broken {}",
            files.len(),
            all.len(),
            all.len() - n_checked,
            s.bindings(),
            s.files.len(),
            s.unchecked,
            s.broken
        );
        assert_eq!(s.total, all.len());
        assert_eq!(s.broken, 0, "every entry reads: {:#?}", s.rejected.iter().filter(|r| !r.contains("not checked")).collect::<Vec<_>>());
        assert_eq!(s.bindings(), n_checked, "exactly the checked bindings are kept");
        assert_eq!(s.unchecked, all.len() - n_checked, "every unchecked binding is ignored");
        assert!(s.rejected.iter().filter(|r| r.contains("not checked")).count() == s.unchecked);
        if n_checked == 0 {
            assert!(s.files.is_empty(), "with checked: null everything is ignored");
        }
        // Devices follow the checked code systems: every key setting names them; `skse` (SKSE's
        // numbering) = keyboard + mouse + gamepad, a DIK / VK / list / combo setting the keyboard.
        for b in &all {
            let mut fields: Vec<&Value> = vec![&b["value"], &b["gamepad"]];
            fields.extend(b["also"].as_array().into_iter().flatten());
            for f in fields.into_iter().filter(|f| f.is_object()) {
                let codes = f["codes"].as_str().unwrap_or("dik");
                let devs: Vec<&str> = f["devices"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let want: &[&str] = match codes {
                    "enum" => continue,
                    "skse" => &["keyboard", "mouse", "gamepad"],
                    "dik" | "vk" | "list" | "combo" => &["keyboard"],
                    "mouse-index" => &["mouse"],
                    _ => {
                        assert!(!devs.is_empty(), "{}: devices", b["id"]);
                        continue;
                    }
                };
                assert_eq!(devs, want, "{} {}", b["id"], f["key"]);
            }
        }
        for f in &s.files {
            for b in &f.bindings {
                if b.value.codes != CodeSystem::Enum {
                    assert!(!b.value.devices.is_empty());
                }
            }
        }
        // The embedded copy (the build's) reads the same way when the file was there at build time.
        if let Some(e) = EMBEDDED {
            assert!(parse(e).error.is_none());
        }
    }
}
