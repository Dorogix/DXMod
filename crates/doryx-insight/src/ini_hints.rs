//! The INI tab's hint dataset `data/ini-hints.json` (design note §5): per game key its file,
//! type, default, range, tags, a Russian title and text with sources, and the fact check.
//!
//! The loader only (the data is written and fact-checked separately):
//! - the file may be absent (built without it, see `build.rs`): no hints, nothing fails;
//! - it is read leniently, entry by entry: an entry that does not read is skipped and named in
//!   [`HintSet::rejected`];
//! - **an entry with a `text` and `checked` = `null` (or missing, or without a date) is
//!   rejected** — ignored as a
//!   whole and named in [`HintSet::rejected`] (the app logs it): a hint is shown only when it was
//!   checked;
//! - an entry without a `text` keeps its facts (file, type, and the default only when checked)
//!   and shows no hint — also a `"dropped": true` one (the fact check removed its text, its
//!   name, type and verified default stay);
//! - unknown fields (the top-level `factCheck`, anything new) are ignored; a source of a game
//!   file has an empty `url` and is kept with its title.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::Value;

use crate::ini_keys::ValueType;

include!(concat!(env!("OUT_DIR"), "/ini_hints_data.rs"));

/// Tags the contract knows (`IniHint.tags`); others are dropped.
pub const TAGS: [&str; 6] = ["performance", "graphics", "gameplay", "interface", "audio", "stability"];

/// One source of a hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub title: String,
    pub url: String,
}

/// One entry of the dataset.
#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    pub section: String,
    pub key: String,
    /// `Skyrim.ini` | `SkyrimPrefs.ini` | `SkyrimCustom.ini` (as written in the data).
    pub file: Option<String>,
    pub value_type: Option<ValueType>,
    /// Only from a checked entry.
    pub default: Option<String>,
    pub range: Option<(f64, f64)>,
    pub values: Vec<(String, String)>,
    pub tags: Vec<String>,
    pub title: Option<String>,
    /// Russian, checked; `None` for a row without a description.
    pub text: Option<String>,
    pub caution: Option<String>,
    pub sources: Vec<Source>,
    /// ISO date of the fact check.
    pub checked_on: Option<String>,
    /// The fact check removed the text (`"dropped": true`).
    pub dropped: bool,
}

impl Hint {
    /// Shown as a hint: it has a text and was checked.
    pub fn shown(&self) -> bool {
        self.text.as_deref().is_some_and(|t| !t.trim().is_empty()) && self.checked_on.is_some()
    }
}

/// The loaded dataset.
#[derive(Debug, Clone, Default)]
pub struct HintSet {
    pub version: Option<u64>,
    pub game: Option<String>,
    /// Keyed by (lower-case section, lower-case key).
    pub keys: HashMap<(String, String), Hint>,
    /// Entries that were not taken, with why (English, for the log).
    pub rejected: Vec<String>,
    /// Of them: entries with a text that was not checked yet.
    pub unchecked: usize,
    /// The file did not read at all (English, for the log).
    pub error: Option<String>,
}

impl HintSet {
    /// The entry of `[section] key`.
    pub fn get(&self, section: &str, key: &str) -> Option<&Hint> {
        self.keys.get(&(section.to_lowercase(), key.to_lowercase()))
    }

    /// How many entries show a hint.
    pub fn shown(&self) -> usize {
        self.keys.values().filter(|h| h.shown()).count()
    }

    /// How many entries the fact check dropped the text of.
    pub fn dropped(&self) -> usize {
        self.keys.values().filter(|h| h.dropped).count()
    }
}

/// Why an entry is not taken.
enum Reject {
    /// A text that was not checked.
    Unchecked(String),
    Broken(String),
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "1".into() } else { "0".into() }),
        _ => None,
    }
}

fn num(v: Option<&Value>) -> Option<f64> {
    let n: Option<f64> = match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    n.filter(|f| f.is_finite())
}

/// The check date of `checked` (an object with `on` or `date`, or a date string); `None` when
/// absent, `null`, empty, or an object without a date (`{"by": "x"}` says who, not that and when
/// it was checked: such an entry counts as unchecked).
fn checked_on(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Object(o) => text(o.get("on")).or_else(|| text(o.get("date"))),
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        _ => None,
    }
}

fn entry(v: &Value) -> Result<Hint, Reject> {
    let o = v.as_object().ok_or(Reject::Broken("not an object".into()))?;
    let section = text(o.get("section")).ok_or(Reject::Broken("no section".into()))?;
    let key = text(o.get("key")).ok_or(Reject::Broken("no key".into()))?;
    let dropped = o.get("dropped").and_then(Value::as_bool).unwrap_or(false);
    // A dropped entry's text (if any were left) is never shown.
    let body = if dropped { None } else { text(o.get("text")) };
    let checked = checked_on(o.get("checked"));
    if body.is_some() && checked.is_none() {
        return Err(Reject::Unchecked(format!("[{section}] {key}: has a text but was not checked")));
    }
    let range = o.get("range").and_then(|r| {
        let (min, max) = match r {
            Value::Object(m) => (num(m.get("min")), num(m.get("max"))),
            Value::Array(a) => (num(a.first()), num(a.get(1))),
            _ => (None, None),
        };
        Some((min?, max?)).filter(|(a, b)| a <= b)
    });
    let values = o
        .get("values")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| Some((text(x.get("value"))?, text(x.get("label")).unwrap_or_default())))
                .collect()
        })
        .unwrap_or_default();
    let tags = o
        .get("tags")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|t| t.as_str())
                .filter(|t| TAGS.contains(t))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let sources = o
        .get("sources")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| {
                    // A game file as the source: no URL, the title names the file.
                    let url = text(s.get("url")).unwrap_or_default();
                    let title = text(s.get("title")).or_else(|| (!url.is_empty()).then(|| url.clone()))?;
                    Some(Source { title, url })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Hint {
        value_type: text(o.get("type")).and_then(|t| ValueType::from_name(&t)).or_else(|| ValueType::of_key(&key)),
        default: if checked.is_some() { text(o.get("default")) } else { None },
        file: text(o.get("file")),
        range,
        values,
        tags,
        title: if dropped { None } else { text(o.get("title")) },
        caution: if dropped { None } else { text(o.get("caution")) },
        text: body,
        sources,
        checked_on: checked,
        dropped,
        section,
        key,
    })
}

/// Reads a dataset (lenient, see the module docs).
pub fn parse(raw: &str) -> HintSet {
    let mut set = HintSet::default();
    let root: Value = match serde_json::from_str(raw.trim_start_matches('\u{feff}')) {
        Ok(v) => v,
        Err(e) => {
            set.error = Some(format!("ini-hints.json does not read: {e}"));
            return set;
        }
    };
    set.version = root.get("version").and_then(Value::as_u64);
    set.game = text(root.get("game"));
    let Some(list) = root.get("keys").and_then(Value::as_array) else {
        set.error = Some("ini-hints.json has no \"keys\" list".into());
        return set;
    };
    for (i, v) in list.iter().enumerate() {
        match entry(v) {
            Ok(h) => {
                let twice = format!("[{}] {}: listed twice, the first entry is kept", h.section, h.key);
                match set.keys.entry((h.section.to_lowercase(), h.key.to_lowercase())) {
                    std::collections::hash_map::Entry::Occupied(_) => set.rejected.push(twice),
                    std::collections::hash_map::Entry::Vacant(v) => {
                        v.insert(h);
                    }
                }
            }
            Err(Reject::Unchecked(e)) => {
                set.unchecked += 1;
                set.rejected.push(format!("entry {i}: {e}"));
            }
            Err(Reject::Broken(e)) => set.rejected.push(format!("entry {i}: {e}")),
        }
    }
    set
}

/// The embedded dataset, read once (empty without the file).
pub fn hints() -> &'static HintSet {
    static DATA: OnceLock<HintSet> = OnceLock::new();
    DATA.get_or_init(|| EMBEDDED.map(parse).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{ "version": 1, "game": "1.6.1170",
      "keys": [
        { "section": "Display", "key": "fDefaultWorldFOV", "file": "Skyrim.ini", "type": "float",
          "default": 70, "range": { "min": 30, "max": 120 }, "tags": ["interface", "nonsense"],
          "title": "Угол обзора", "text": "Тестовая подсказка.", "caution": null,
          "sources": [ { "title": "STEP", "url": "https://example.invalid/fov" } ],
          "checked": { "by": "independent-accuracy", "on": "2026-11-18" } },
        { "section": "Papyrus", "key": "bEnableLogging", "text": "Не проверено.", "checked": null },
        { "section": "Papyrus", "key": "bEnableTrace", "text": "Тоже не проверено." },
        { "section": "Grass", "key": "iMinGrassSize", "default": 20, "checked": null },
        { "section": "Grass", "key": "bAllowCreateGrass", "type": "bool", "default": "1",
          "checked": { "by": "x", "on": "2026-11-18" } },
        { "key": "noSection" },
        "garbage",
        { "section": "display", "key": "FDEFAULTWORLDFOV", "text": "дубль", "checked": { "on": "2026-11-18" } },
        { "section": "MAIN", "key": "bSaveOnPause", "type": "bool", "default": "0", "title": null, "text": null,
          "caution": null, "dropped": true, "futureField": [1, 2],
          "sources": [ { "title": "Skyrim\\SkyrimPrefs.ini игры", "url": "" }, { "url": "" } ],
          "checked": { "by": "independent-accuracy", "on": "2026-11-18" } }
      ],
      "factCheck": { "round1": "2026-11-18", "note": "x" } }"#;

    #[test]
    fn the_loader_rejects_unchecked_texts_and_keeps_the_rest() {
        let set = parse(FIXTURE);
        assert_eq!(set.error, None);
        assert_eq!((set.version, set.game.as_deref()), (Some(1), Some("1.6.1170")));
        let fov = set.get("display", "fdefaultworldfov").unwrap();
        assert!(fov.shown());
        assert_eq!(fov.default.as_deref(), Some("70"));
        assert_eq!(fov.range, Some((30.0, 120.0)));
        assert_eq!(fov.tags, ["interface"]);
        assert_eq!(fov.value_type, Some(ValueType::Float));
        assert_eq!(fov.checked_on.as_deref(), Some("2026-11-18"));
        assert_eq!(fov.sources[0].url, "https://example.invalid/fov");
        // A text without a check: rejected as a whole (null and missing alike).
        assert!(set.get("Papyrus", "bEnableLogging").is_none());
        assert!(set.get("Papyrus", "bEnableTrace").is_none());
        assert!(set.rejected.iter().any(|r| r.contains("bEnableLogging") && r.contains("not checked")));
        assert!(set.rejected.iter().any(|r| r.contains("bEnableTrace")));
        // No text: kept for its facts, no hint, and an unchecked default is not taken.
        let grass = set.get("Grass", "iMinGrassSize").unwrap();
        assert!(!grass.shown() && grass.default.is_none());
        assert_eq!(grass.value_type, Some(ValueType::Int));
        assert_eq!(set.get("Grass", "bAllowCreateGrass").unwrap().default.as_deref(), Some("1"));
        // A dropped entry: name, type and verified default stay, no hint; a game file as a
        // source keeps its title with an empty URL; unknown fields are ignored.
        let d = set.get("main", "bsaveonpause").unwrap();
        assert!(d.dropped && !d.shown() && d.text.is_none() && d.title.is_none());
        assert_eq!((d.value_type, d.default.as_deref()), (Some(ValueType::Bool), Some("0")));
        assert_eq!(d.sources.len(), 1);
        assert_eq!((d.sources[0].title.as_str(), d.sources[0].url.as_str()), (r"Skyrim\SkyrimPrefs.ini игры", ""));
        // Broken entries and a duplicate are named.
        assert_eq!(set.rejected.len(), 5, "{:?}", set.rejected);
        assert_eq!((set.shown(), set.dropped(), set.unchecked), (1, 1, 2));
        // Not JSON, or no list: empty, with the reason.
        assert!(parse("{").error.is_some());
        assert!(parse("{}").error.is_some());
    }

    /// A `checked` object without a date (`on` / `date`) is not a check: a text with it is
    /// rejected like an unchecked one, a row without a text keeps no default, and nothing shows
    /// «?» as its check date.
    #[test]
    fn a_check_without_a_date_is_no_check() {
        let set = parse(
            r#"{ "keys": [
              { "section": "Display", "key": "fGamma", "text": "Текст.", "checked": { "by": "someone" } },
              { "section": "Display", "key": "iSize", "default": 5, "checked": { "by": "someone", "on": "" } },
              { "section": "Display", "key": "bOk", "text": "Проверено.", "checked": { "date": "2026-11-18" } }
            ] }"#,
        );
        assert!(set.get("Display", "fGamma").is_none(), "rejected as unchecked");
        assert!(set.rejected.iter().any(|r| r.contains("fGamma") && r.contains("not checked")), "{:?}", set.rejected);
        let size = set.get("Display", "iSize").unwrap();
        assert!(size.checked_on.is_none() && size.default.is_none() && !size.shown());
        let ok = set.get("Display", "bOk").unwrap();
        assert_eq!((ok.shown(), ok.checked_on.as_deref()), (true, Some("2026-11-18")));
        assert_eq!((set.shown(), set.unchecked), (1, 1));
        assert!(set.keys.values().all(|h| h.checked_on.as_deref() != Some("?")));
    }

    /// The real `data/ini-hints.json` (written and fact-checked separately): it parses, and no
    /// entry with a text that was not checked is ever shown. Counts are printed.
    #[test]
    fn the_real_dataset_parses_and_shows_only_checked_texts() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data").join("ini-hints.json");
        let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let set = parse(&raw);
        assert!(set.error.is_none(), "{:?}", set.error);
        // Count the file independently of the loader.
        let root: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap();
        let list = root["keys"].as_array().unwrap();
        let has_text = |k: &Value| k["text"].as_str().is_some_and(|t| !t.trim().is_empty());
        // Checked = a check with a date (an object with `on` / `date`, or a date string).
        let dated = |v: Option<&Value>| v.and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty());
        let checked = |k: &Value| match &k["checked"] {
            Value::Object(o) => dated(o.get("on")) || dated(o.get("date")),
            v @ Value::String(_) => dated(Some(v)),
            _ => false,
        };
        let dropped = |k: &Value| k["dropped"].as_bool() == Some(true);
        let with_text = list.iter().filter(|k| has_text(k) && checked(k) && !dropped(k)).count();
        let n_dropped = list.iter().filter(|k| dropped(k)).count();
        let unchecked = list.iter().filter(|k| !checked(k)).count();
        let unchecked_text = list.iter().filter(|k| has_text(k) && !checked(k)).count();
        println!(
            "ini-hints.json: {} entries — checked with text {with_text}, dropped {n_dropped}, unchecked {unchecked} \
             (with text {unchecked_text}); loader: {} kept, {} shown, {} dropped, {} rejected ({} unchecked texts)",
            list.len(),
            set.keys.len(),
            set.shown(),
            set.dropped(),
            set.rejected.len(),
            set.unchecked
        );
        assert_eq!(set.shown(), with_text, "every checked text is shown");
        assert_eq!(set.dropped(), n_dropped);
        assert_eq!(set.unchecked, unchecked_text, "every unchecked text is rejected");
        for h in set.keys.values() {
            assert!(!h.shown() || h.checked_on.is_some(), "[{}] {} shown unchecked", h.section, h.key);
            assert!(!(h.dropped && h.shown()), "[{}] {} dropped but shown", h.section, h.key);
            assert!(h.text.is_none() || h.checked_on.is_some(), "[{}] {} kept a text unchecked", h.section, h.key);
        }
        for k in list.iter().filter(|k| has_text(k) && !checked(k)) {
            let (s, key) = (k["section"].as_str().unwrap_or(""), k["key"].as_str().unwrap_or(""));
            assert!(set.get(s, key).is_none_or(|h| !h.shown()), "[{s}] {key}: unchecked text shown");
        }
        // The embedded copy (the build's) reads the same way when the file was there at build time.
        if let Some(e) = EMBEDDED {
            assert!(parse(e).error.is_none());
            assert_eq!(hints().error, None);
        }
    }
}
