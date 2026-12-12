//! The embedded rule data `data/mod-rules.json`: generator outputs, patch words,
//! exclusions, name noise, aliases and builtin rules.
//!
//! The file is read with a tiny JSON reader of its own (strings, arrays, objects): the
//! crate then needs no JSON dependency of the mods engine, which keeps the two engines'
//! `Cargo.toml` sections independent.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use super::names::{pattern_words, words};
use crate::{ItemKind, Relation, RuleSource, SortRule};

const RAW: &str = include_str!("../../data/mod-rules.json");

/// A generator whose output mod must win over normal mods.
pub(crate) struct Generator {
    /// Short id (`pandora`, `bodyslide`, ...), for diagnostics and tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub id: String,
    /// Tool name for messages (`Pandora`); empty for the generic «output» pattern.
    pub title: String,
    /// Word globs over the mod name.
    pub names: Vec<Vec<String>>,
    /// Data-relative files only this generator's output contains.
    pub files: Vec<String>,
    /// Name globs of mods that may overwrite this output on purpose (maps and LOD patches
    /// over LOD outputs).
    pub allow_after: Vec<Vec<String>>,
}

/// Compiled rule data.
pub(crate) struct Data {
    pub generators: Vec<Generator>,
    pub not_outputs: Vec<Vec<String>>,
    /// Name globs of mods that may overwrite any output on purpose (fixes, patches).
    pub output_overrides: Vec<Vec<String>>,
    pub patch_words: HashSet<String>,
    pub connector_words: HashSet<String>,
    pub author_words: HashSet<String>,
    pub not_patches: Vec<Vec<String>>,
    pub noise_words: HashSet<String>,
    pub stop_targets: HashSet<String>,
    /// Alias word -> key words of the mod it names (`ussep` -> `unofficial skyrim ...`).
    pub aliases: HashMap<String, String>,
    pub builtin_rules: Vec<SortRule>,
}

/// The embedded data, parsed once. The file is part of the crate and covered by tests,
/// so a parse error is a build defect.
pub(crate) fn data() -> &'static Data {
    static DATA: OnceLock<Data> = OnceLock::new();
    DATA.get_or_init(|| parse(RAW).expect("embedded data/mod-rules.json is valid"))
}

fn parse(text: &str) -> Result<Data, String> {
    let root = Json::parse(text)?;
    let strings = |v: &Json, what: &str| -> Result<Vec<String>, String> {
        v.array(what)?.iter().map(|s| s.string(what).map(str::to_owned)).collect()
    };
    let list = |key: &str| -> Result<Vec<String>, String> {
        match root.get(key) {
            Some(v) => strings(v, key),
            None => Ok(Vec::new()),
        }
    };
    let globs = |key: &str| -> Result<Vec<Vec<String>>, String> {
        Ok(list(key)?.iter().map(|p| pattern_words(p)).collect())
    };
    let word_set = |key: &str| -> Result<HashSet<String>, String> {
        Ok(list(key)?.iter().flat_map(|w| words(w)).collect())
    };

    let mut generators = Vec::new();
    for g in root.req("generators")?.array("generators")? {
        generators.push(Generator {
            id: g.req("id")?.string("id")?.to_owned(),
            title: g.req("title")?.string("title")?.to_owned(),
            names: strings(g.req("names")?, "names")?.iter().map(|p| pattern_words(p)).collect(),
            files: match g.get("files") {
                Some(f) => strings(f, "files")?,
                None => Vec::new(),
            },
            allow_after: match g.get("allowAfter") {
                Some(f) => strings(f, "allowAfter")?.iter().map(|p| pattern_words(p)).collect(),
                None => Vec::new(),
            },
        });
    }
    // Alias targets are stored as name keys: noise words dropped like in mod names.
    let noise_words = word_set("noiseWords")?;
    let mut aliases = HashMap::new();
    if let Some(a) = root.get("aliases") {
        for (k, v) in a.object("aliases")? {
            let key: Vec<String> =
                words(v.string("alias")?).into_iter().filter(|w| !noise_words.contains(w)).collect();
            aliases.insert(words(k).join(""), key.join(" "));
        }
    }
    let mut builtin_rules = Vec::new();
    if let Some(rs) = root.get("builtinRules") {
        for r in rs.array("builtinRules")? {
            let relation = match r.req("relation")?.string("relation")? {
                "below" => Relation::Below,
                "above" => Relation::Above,
                other => return Err(format!("unknown relation {other}")),
            };
            builtin_rules.push(SortRule {
                id: r.req("id")?.string("id")?.to_owned(),
                kind: ItemKind::Mod,
                subject: r.req("subject")?.string("subject")?.to_owned(),
                relation,
                target: r.req("target")?.string("target")?.to_owned(),
                source: RuleSource::Builtin,
                note: r.get("note").map(|n| n.string("note").map(str::to_owned)).transpose()?,
            });
        }
    }
    Ok(Data {
        generators,
        not_outputs: globs("notOutputs")?,
        output_overrides: globs("outputOverrides")?,
        patch_words: word_set("patchWords")?,
        connector_words: word_set("connectorWords")?,
        author_words: word_set("authorWords")?,
        not_patches: globs("notPatches")?,
        noise_words,
        stop_targets: word_set("stopTargets")?,
        aliases,
        builtin_rules,
    })
}

/// Minimal JSON value (numbers are kept as text; the data file does not use them).
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn parse(text: &str) -> Result<Json, String> {
        let mut p = Reader { s: text.as_bytes(), i: 0 };
        let v = p.value()?;
        p.ws();
        if p.i != p.s.len() {
            return Err(format!("trailing data at byte {}", p.i));
        }
        Ok(v)
    }
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn req(&self, key: &str) -> Result<&Json, String> {
        self.get(key).ok_or_else(|| format!("missing key {key}"))
    }
    fn string(&self, what: &str) -> Result<&str, String> {
        match self {
            Json::Str(s) => Ok(s),
            _ => Err(format!("{what}: expected a string")),
        }
    }
    fn array(&self, what: &str) -> Result<&[Json], String> {
        match self {
            Json::Arr(a) => Ok(a),
            _ => Err(format!("{what}: expected an array")),
        }
    }
    fn object(&self, what: &str) -> Result<&[(String, Json)], String> {
        match self {
            Json::Obj(o) => Ok(o),
            _ => Err(format!("{what}: expected an object")),
        }
    }
}

struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\r' | b'\n') {
            self.i += 1;
        }
    }
    fn err<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("JSON: {what} at byte {}", self.i))
    }
    fn eat(&mut self, b: u8) -> Result<(), String> {
        self.ws();
        if self.s.get(self.i) == Some(&b) {
            self.i += 1;
            Ok(())
        } else {
            self.err(&format!("expected '{}'", b as char))
        }
    }
    fn value(&mut self) -> Result<Json, String> {
        self.ws();
        match self.s.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                let mut kv = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(Json::Obj(kv));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    self.eat(b':')?;
                    let v = self.value()?;
                    kv.push((k, v));
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(Json::Obj(kv));
                        }
                        _ => return self.err("expected ',' or '}'"),
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut a = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(Json::Arr(a));
                }
                loop {
                    a.push(self.value()?);
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Json::Arr(a));
                        }
                        _ => return self.err("expected ',' or ']'"),
                    }
                }
            }
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b't') if self.s[self.i..].starts_with(b"true") => {
                self.i += 4;
                Ok(Json::Bool(true))
            }
            Some(b'f') if self.s[self.i..].starts_with(b"false") => {
                self.i += 5;
                Ok(Json::Bool(false))
            }
            Some(b'n') if self.s[self.i..].starts_with(b"null") => {
                self.i += 4;
                Ok(Json::Null)
            }
            Some(c) if c.is_ascii_digit() || *c == b'-' => {
                let start = self.i;
                while self.i < self.s.len()
                    && matches!(self.s[self.i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                {
                    self.i += 1;
                }
                Ok(Json::Num(String::from_utf8_lossy(&self.s[start..self.i]).into_owned()))
            }
            _ => self.err("unexpected character"),
        }
    }
    fn string(&mut self) -> Result<String, String> {
        if self.s.get(self.i) != Some(&b'"') {
            return self.err("expected a string");
        }
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(&c) = self.s.get(self.i) else {
                return self.err("unterminated string");
            };
            self.i += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let Some(&e) = self.s.get(self.i) else {
                        return self.err("bad escape");
                    };
                    self.i += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let mut code = self.hex4()?;
                            if (0xD800..0xDC00).contains(&code) && self.s[self.i..].starts_with(b"\\u") {
                                self.i += 2;
                                let low = self.hex4()?;
                                code = 0x10000 + ((code - 0xD800) << 10) + (low.wrapping_sub(0xDC00) & 0x3FF);
                            }
                            char::from_u32(code).unwrap_or('\u{FFFD}')
                        }
                        _ => return self.err("bad escape"),
                    };
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                _ => out.push(c),
            }
        }
        String::from_utf8(out).map_err(|_| format!("JSON: invalid UTF-8 before byte {}", self.i))
    }
    fn hex4(&mut self) -> Result<u32, String> {
        let h = self.s.get(self.i..self.i + 4).ok_or("JSON: short \\u escape")?;
        let s = std::str::from_utf8(h).map_err(|_| "JSON: bad \\u escape")?;
        self.i += 4;
        u32::from_str_radix(s, 16).map_err(|_| "JSON: bad \\u escape".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_data_parses() {
        let d = data();
        assert!(d.generators.len() >= 10);
        assert!(d.generators.iter().all(|g| !g.names.is_empty() && !g.id.is_empty()));
        assert!(d.patch_words.contains("patch") && d.patch_words.contains("патч"));
        assert_eq!(
            d.aliases.get("ussep").map(String::as_str),
            Some("unofficial skyrim special patch")
        );
        assert!(d.builtin_rules.iter().all(|r| r.id.starts_with("builtin:") && r.source == RuleSource::Builtin));
    }

    #[test]
    fn json_reader() {
        let v = Json::parse(r#" { "a": [1, -2.5e3, true, false, null], "b": "x\"\\\u00e9\n\ud83d\ude00", "c": {} } "#)
            .unwrap();
        assert_eq!(v.get("b").unwrap().string("b").unwrap(), "x\"\\é\n😀");
        assert_eq!(v.get("a").unwrap().array("a").unwrap().len(), 5);
        assert_eq!(v.get("c"), Some(&Json::Obj(vec![])));
        assert!(Json::parse("[1,").is_err());
        assert!(Json::parse("{\"a\":1} x").is_err());
        assert!(parse("{}").is_err(), "generators are required");
    }
}
