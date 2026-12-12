//! The GraphQL text of the translation search: the query builders (aliases), a tiny parser of
//! DXMod's own queries and the complexity estimate it feeds (the test mock reads the queries
//! back with the same parser).
//!
//! **Forms** (verified in `docs\notes\ru-radar-nexus.md`): several values of one filter list are
//! AND-ed, so every OR goes through a nested `filter: [{ op: OR, … }]`; `modId` needs `gameId`
//! in the same filter object (the `id` UID filter does not; DXMod sends `gameId` anyway); a page
//! holds at most 80 nodes.
//!
//! **Cost model** (calibrated on the note's observed figures, each reproduced exactly): a node of
//! a top-level list (`mods`, `modFiles`) costs 4, of `modsRequiringThisMod` 3, of
//! `nexusRequirements` 2, plus 1 per scalar field and the cost of its nested objects; a nested
//! object costs 1 plus its fields; a list costs `count` × node (`count` as asked, 20 when not
//! given, [`FILES_ASSUMED`] for `modFiles`, which has no `count`) plus its other fields
//! (`totalCount` 1). Observed: a `mods` node with one field 5, a `modsRequiringThisMod` node with
//! one field 4, a `mods` node with six fields and `nexusRequirements(count: 6) { totalCount nodes
//! { modId } }` 30. Requests are packed under [`COMPLEXITY_TARGET`] (Nexus refuses above
//! [`COMPLEXITY_LIMIT`]).

use serde_json::{Map, Value};

use crate::GAME_ID;

/// Nexus refuses a request above this (`QUERY_TOO_COMPLEX`).
pub const COMPLEXITY_LIMIT: u32 = 10_000;
/// DXMod's own ceiling per request (a margin below the limit).
pub const COMPLEXITY_TARGET: u32 = 8_000;
/// Nexus returns at most this many nodes per page, whatever `count` says.
pub const PAGE_MAX: usize = 80;
/// Files a `modFiles` list is assumed to hold for the estimate (it has no `count`).
pub const FILES_ASSUMED: u32 = 25;
/// The uploader-chosen language of a Russian mod.
pub const RUSSIAN: &str = "Russian";
/// Hits per name-search alias.
pub const NAME_COUNT: usize = 20;
/// Requirement nodes read per hit.
pub const HIT_REQUIREMENTS: usize = 6;
/// Requirer UIDs per Russian-filter alias (more than 80 Russian ones among them are paged).
pub const UIDS_PER_ALIAS: usize = 300;
/// Requirements read of an owner's id that is itself a Russian mod (to find its original).
pub const ORIGINAL_REQUIREMENTS: usize = 6;

/// The fields of a Russian mod the classification reads (name search and requirement search).
pub fn hit_fields() -> String {
    format!(
        "modId name version createdAt updatedAt adultContent author downloads \
         modRequirements {{ nexusRequirements(count: {HIT_REQUIREMENTS}) {{ totalCount nodes {{ modId notes }} }} }}"
    )
}

/// The fields of a file.
pub const FILE_FIELDS: &str = "fileId name version categoryId date size sizeInBytes description";

/// The Nexus UID of a Skyrim SE mod: `gameId << 32 | modId` (1704 / 129696 → 7318624402080).
pub fn uid(mod_id: i64) -> i64 {
    (GAME_ID << 32) | mod_id
}

/// The mod id of a UID of this game, else `None`.
pub fn mod_of_uid(uid: i64) -> Option<i64> {
    (uid >> 32 == GAME_ID).then_some(uid & 0xFFFF_FFFF)
}

/// A GraphQL string literal (JSON escapes are valid GraphQL escapes).
pub fn string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn values(items: impl IntoIterator<Item = String>) -> String {
    items
        .into_iter()
        .map(|v| format!("{{value: {}}}", string(&v)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `gameId: [{value: "1704"}]`.
pub fn game_filter() -> String {
    format!("gameId: [{{value: {}}}]", string(&GAME_ID.to_string()))
}

fn russian_filter() -> String {
    format!("languageName: [{{value: {}}}]", string(RUSSIAN))
}

/// `filter: [{ op: OR, id: [{value: "<uid>"}, …] }]`.
pub fn uid_or(ids: &[i64]) -> String {
    format!(
        "filter: [{{ op: OR, id: [{}] }}]",
        values(ids.iter().map(|&i| uid(i).to_string()))
    )
}

/// `filter: [{ op: OR, nameStemmed: [{value: "<key>", op: MATCHES}, …] }]`.
pub fn names_or(keys: &[String]) -> String {
    let list = keys
        .iter()
        .map(|k| format!("{{value: {}, op: MATCHES}}", string(k)))
        .collect::<Vec<_>>()
        .join(", ");
    format!("filter: [{{ op: OR, nameStemmed: [{list}] }}]")
}

/// One alias of a request: its key, its text and its estimated cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alias {
    pub key: String,
    pub text: String,
    pub cost: u32,
}

impl Alias {
    /// `key: <body>`, costed by parsing it back.
    pub fn new(key: String, body: String) -> Alias {
        let text = format!("{key}: {body}");
        let cost = parse(&format!("{{ {text} }}"))
            .map(|f| estimate(&f))
            .unwrap_or(COMPLEXITY_LIMIT);
        Alias { key, text, cost }
    }
}

/// The originals check of up to 80 ids: `o` — every id's page (name, version, author, adult,
/// update time, how many mods require it); `ru` — the ids that are themselves Russian mods,
/// with their first requirement (the original they translate).
pub fn originals(ids: &[i64]) -> Vec<Alias> {
    let n = ids.len().clamp(1, PAGE_MAX);
    let or = uid_or(ids);
    vec![
        Alias::new(
            "o".into(),
            format!(
                "mods(filter: {{ {}, {or} }}, count: {n}) {{ totalCount nodes {{ modId name version author adultContent updatedAt \
                 modRequirements {{ modsRequiringThisMod(count: 1) {{ totalCount }} }} }} }}",
                game_filter()
            ),
        ),
        Alias::new(
            "ru".into(),
            format!(
                "mods(filter: {{ {}, {}, {or} }}, count: {n}) {{ totalCount nodes {{ modId \
                 modRequirements {{ nexusRequirements(count: {ORIGINAL_REQUIREMENTS}) {{ nodes {{ modId modName }} }} }} }} }}",
                game_filter(),
                russian_filter()
            ),
        ),
    ]
}

/// Name search for one original: Russian Skyrim SE mods whose stemmed name matches any key.
pub fn names(original: i64, keys: &[String]) -> Alias {
    Alias::new(
        format!("n{original}"),
        format!(
            "mods(filter: {{ {}, {}, {} }}, count: {NAME_COUNT}) {{ totalCount nodes {{ {} }} }}",
            game_filter(),
            russian_filter(),
            names_or(keys),
            hit_fields()
        ),
    )
}

/// The first page (80) of the mods that require `original`.
pub fn requirers(original: i64) -> Alias {
    Alias::new(
        format!("r{original}"),
        format!(
            "mod(modId: {}, gameId: {}) {{ modRequirements {{ modsRequiringThisMod(count: {PAGE_MAX}, offset: 0) {{ totalCount nodes {{ modId }} }} }} }}",
            string(&original.to_string()),
            string(&GAME_ID.to_string())
        ),
    )
}

/// The Russian mods among these ids (requirers of originals), one page of 80.
pub fn russian_among(k: usize, ids: &[i64]) -> Alias {
    russian_page(format!("q{k}"), ids, 0)
}

/// A page of the Russian mods among these ids from `offset` (more than 80 of them).
pub fn russian_page(key: String, ids: &[i64], offset: usize) -> Alias {
    let offset = if offset == 0 {
        String::new()
    } else {
        format!(", offset: {offset}")
    };
    Alias::new(
        key,
        format!(
            "mods(filter: {{ {}, {}, {} }}, count: {PAGE_MAX}{offset}) {{ totalCount nodes {{ {} }} }}",
            game_filter(),
            russian_filter(),
            uid_or(ids),
            hit_fields()
        ),
    )
}

/// The files of a mod.
pub fn files(mod_id: i64) -> Alias {
    Alias::new(
        format!("f{mod_id}"),
        format!(
            "modFiles(modId: {}, gameId: {}) {{ {FILE_FIELDS} }}",
            string(&mod_id.to_string()),
            string(&GAME_ID.to_string())
        ),
    )
}

/// Groups aliases into requests in order, each under [`COMPLEXITY_TARGET`] (an alias above it
/// alone gets a request of its own).
pub fn pack(aliases: Vec<Alias>) -> Vec<Vec<Alias>> {
    let mut out: Vec<Vec<Alias>> = Vec::new();
    let mut cost = 0u32;
    for a in aliases {
        match out.last_mut() {
            Some(cur) if !cur.is_empty() && cost + a.cost <= COMPLEXITY_TARGET => {
                cost += a.cost;
                cur.push(a);
            }
            _ => {
                cost = a.cost;
                out.push(vec![a]);
            }
        }
    }
    out
}

/// `query <name> { <aliases> }`.
pub fn request(name: &str, aliases: &[Alias]) -> String {
    let body = aliases
        .iter()
        .map(|a| a.text.as_str())
        .collect::<Vec<_>>()
        .join("\n  ");
    format!("query {name} {{\n  {body}\n}}")
}

/// How many aliases of `cost` fit one request.
pub fn per_request(cost: u32) -> usize {
    (COMPLEXITY_TARGET / cost.max(1)).max(1) as usize
}

// ------------------------------------------------------------------------------ parser

/// A field of a parsed query.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub alias: Option<String>,
    pub name: String,
    /// Arguments as JSON: enums and variables become strings, `true` / `false` / `null` as such.
    pub args: Map<String, Value>,
    pub selection: Vec<Field>,
}

impl Field {
    /// The answer key (alias, else name).
    pub fn key(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.name)
    }

    /// A child field by name.
    pub fn child(&self, name: &str) -> Option<&Field> {
        self.selection.iter().find(|f| f.name == name)
    }

    /// An integer argument (number or numeric string).
    pub fn int_arg(&self, name: &str) -> Option<i64> {
        let v = self.args.get(name)?;
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
    }
}

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Name(String),
    Str(String),
    Num(String),
    Punct(u8),
    Var(String),
    End,
}

impl Lexer<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len() {
            match self.s[self.i] {
                b' ' | b'\t' | b'\r' | b'\n' | b',' => self.i += 1,
                b'#' => {
                    while self.i < self.s.len() && self.s[self.i] != b'\n' {
                        self.i += 1;
                    }
                }
                0xEF if self.s[self.i..].starts_with(&[0xEF, 0xBB, 0xBF]) => self.i += 3,
                _ => break,
            }
        }
    }

    fn next(&mut self) -> Result<Tok, String> {
        self.skip();
        let Some(&c) = self.s.get(self.i) else {
            return Ok(Tok::End);
        };
        if c == b'"' {
            // The JSON string grammar is the GraphQL one for single-line strings.
            let start = self.i;
            self.i += 1;
            while self.i < self.s.len() {
                match self.s[self.i] {
                    b'\\' => self.i += 2,
                    b'"' => {
                        self.i += 1;
                        let raw = std::str::from_utf8(&self.s[start..self.i])
                            .map_err(|e| e.to_string())?;
                        return serde_json::from_str::<String>(raw)
                            .map(Tok::Str)
                            .map_err(|e| format!("bad string: {e}"));
                    }
                    _ => self.i += 1,
                }
            }
            return Err("unterminated string".into());
        }
        if c == b'$' {
            self.i += 1;
            return match self.next()? {
                Tok::Name(n) => Ok(Tok::Var(n)),
                t => Err(format!("bad variable: {t:?}")),
            };
        }
        if c == b'-' || c.is_ascii_digit() {
            let start = self.i;
            self.i += 1;
            while self.i < self.s.len()
                && (self.s[self.i].is_ascii_digit()
                    || matches!(self.s[self.i], b'.' | b'e' | b'E' | b'+' | b'-'))
            {
                self.i += 1;
            }
            return Ok(Tok::Num(
                String::from_utf8_lossy(&self.s[start..self.i]).into_owned(),
            ));
        }
        if c == b'_' || c.is_ascii_alphabetic() {
            let start = self.i;
            while self.i < self.s.len()
                && (self.s[self.i] == b'_' || self.s[self.i].is_ascii_alphanumeric())
            {
                self.i += 1;
            }
            return Ok(Tok::Name(
                String::from_utf8_lossy(&self.s[start..self.i]).into_owned(),
            ));
        }
        if c == b'.' && self.s[self.i..].starts_with(b"...") {
            return Err("fragments are not supported".into());
        }
        self.i += 1;
        Ok(Tok::Punct(c))
    }

    fn peek(&mut self) -> Result<Tok, String> {
        let at = self.i;
        let t = self.next();
        self.i = at;
        t
    }

    fn expect(&mut self, p: u8) -> Result<(), String> {
        match self.next()? {
            Tok::Punct(c) if c == p => Ok(()),
            t => Err(format!("expected '{}', got {t:?}", p as char)),
        }
    }
}

fn value(lx: &mut Lexer) -> Result<Value, String> {
    Ok(match lx.next()? {
        Tok::Str(s) => Value::String(s),
        Tok::Num(n) => n
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| n.parse::<f64>().map(Value::from))
            .map_err(|e| e.to_string())?,
        Tok::Var(v) => Value::String(format!("${v}")),
        Tok::Name(n) => match n.as_str() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            "null" => Value::Null,
            _ => Value::String(n),
        },
        Tok::Punct(b'[') => {
            let mut list = Vec::new();
            while lx.peek()? != Tok::Punct(b']') {
                list.push(value(lx)?);
            }
            lx.expect(b']')?;
            Value::Array(list)
        }
        Tok::Punct(b'{') => Value::Object(object(lx, b'}')?),
        t => return Err(format!("unexpected {t:?}")),
    })
}

/// `name: value` pairs up to `close`.
fn object(lx: &mut Lexer, close: u8) -> Result<Map<String, Value>, String> {
    let mut m = Map::new();
    loop {
        match lx.next()? {
            Tok::Punct(c) if c == close => return Ok(m),
            Tok::Name(k) => {
                lx.expect(b':')?;
                m.insert(k, value(lx)?);
            }
            t => return Err(format!("expected a name, got {t:?}")),
        }
    }
}

fn selection(lx: &mut Lexer) -> Result<Vec<Field>, String> {
    lx.expect(b'{')?;
    let mut out = Vec::new();
    loop {
        match lx.next()? {
            Tok::Punct(b'}') => return Ok(out),
            Tok::Name(first) => {
                let (alias, name) = if lx.peek()? == Tok::Punct(b':') {
                    lx.next()?;
                    match lx.next()? {
                        Tok::Name(n) => (Some(first), n),
                        t => return Err(format!("expected a field name, got {t:?}")),
                    }
                } else {
                    (None, first)
                };
                let args = if lx.peek()? == Tok::Punct(b'(') {
                    lx.next()?;
                    object(lx, b')')?
                } else {
                    Map::new()
                };
                let sel = if lx.peek()? == Tok::Punct(b'{') {
                    selection(lx)?
                } else {
                    Vec::new()
                };
                out.push(Field {
                    alias,
                    name,
                    args,
                    selection: sel,
                });
            }
            t => return Err(format!("expected a field, got {t:?}")),
        }
    }
}

/// The top-level fields of a query document (`query Name(...) { … }` or `{ … }`).
pub fn parse(query: &str) -> Result<Vec<Field>, String> {
    let mut lx = Lexer {
        s: query.as_bytes(),
        i: 0,
    };
    if let Tok::Name(kw) = lx.peek()? {
        if kw != "query" {
            return Err(format!("only queries are supported, got {kw}"));
        }
        lx.next()?;
        if let Tok::Name(_) = lx.peek()? {
            lx.next()?;
        }
        if lx.peek()? == Tok::Punct(b'(') {
            // Variable definitions: skipped up to the matching ')'.
            let mut depth = 0;
            loop {
                match lx.next()? {
                    Tok::Punct(b'(') => depth += 1,
                    Tok::Punct(b')') => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    Tok::End => return Err("unterminated variables".into()),
                    _ => {}
                }
            }
        }
    }
    let fields = selection(&mut lx)?;
    match lx.next()? {
        Tok::End => Ok(fields),
        t => Err(format!("trailing {t:?}")),
    }
}

// ------------------------------------------------------------------------------ cost

fn is_list(name: &str) -> bool {
    matches!(
        name,
        "mods" | "modFiles" | "modsRequiringThisMod" | "nexusRequirements"
    )
}

fn node_base(name: &str) -> u32 {
    match name {
        "mods" | "modFiles" => 4,
        "modsRequiringThisMod" => 3,
        "nexusRequirements" => 2,
        _ => 4,
    }
}

fn cost(f: &Field) -> u32 {
    if f.selection.is_empty() {
        return 1;
    }
    if is_list(&f.name) {
        let count = if f.name == "modFiles" {
            FILES_ASSUMED
        } else {
            f.int_arg("count").map(|c| c.max(0) as u32).unwrap_or(20)
        };
        let (nodes, others): (Vec<&Field>, Vec<&Field>) = if f.name == "modFiles" {
            (f.selection.iter().collect(), Vec::new())
        } else {
            let nodes = f
                .child("nodes")
                .map(|n| n.selection.iter().collect())
                .unwrap_or_default();
            (
                nodes,
                f.selection.iter().filter(|c| c.name != "nodes").collect(),
            )
        };
        let per = if nodes.is_empty() {
            0
        } else {
            node_base(&f.name) + nodes.iter().map(|c| cost(c)).sum::<u32>()
        };
        return count
            .saturating_mul(per)
            .saturating_add(others.iter().map(|c| cost(c)).sum());
    }
    1 + f.selection.iter().map(cost).sum::<u32>()
}

/// The estimated complexity of parsed top-level fields (see the module docs).
pub fn estimate(fields: &[Field]) -> u32 {
    fields.iter().map(cost).fold(0u32, u32::saturating_add)
}

/// The estimated complexity of a query text (`None` when it does not parse).
pub fn estimate_text(query: &str) -> Option<u32> {
    parse(query).ok().map(|f| estimate(&f))
}
