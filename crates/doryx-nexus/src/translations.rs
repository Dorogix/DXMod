//! «Русификатор-радар», stage B: Russian translations of installed mods on Nexus Mods, through the
//! official API v2 only (`docs\notes\ru-radar-nexus.md`; decision «Nexus, вкл. 18+»). Nexus keeps
//! no "translation of" link in its API, so a translation is recognised by the page language
//! («Russian»), the stemmed name search and the requirement links. Nothing is downloaded here.
//!
//! One run over a list of the owner's Nexus ids ([`run`]):
//! 1. **Originals check** (one request per 80 ids, [`gql::originals`]): each id's page, and which
//!    ids are themselves Russian mods (the owner's meta.ini sometimes carries the translation's
//!    id) → `not-original`; ids Nexus does not return → `error` «Nexus не знает мод N».
//! 2. **Name search** per original ([`gql::names`], ≤ 4 keys of [`names::name_keys`]) and the
//!    first page of its requirers when it has 1..=80 ([`gql::requirers`]; a framework with more
//!    has hundreds of unrelated ones).
//! 3. **Requirement search**: the Russian mods among those requirers ([`gql::russian_among`]),
//!    the few translations name search misses.
//! 4. **Classification** ([`names::classify`]) and the **files** ([`gql::files`]) of every
//!    "translation" and of the first [`MAYBE_FILES`] "maybe" candidates of a mod.
//!
//! Requests are packed under the complexity target ([`gql::pack`]); one refused as too complex
//! is split in two. A run stops at its request budget, on a 429 (the client then pauses), when
//! the rate limits are low, on a stop request or on an error; what was finished before stays.

pub mod answer;
pub mod gql;
pub mod names;

#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{GraphQlAnswer, NexusClient, RateLimits};
use crate::text::{iso_now, parse_iso};
use crate::{NexusError, Result, mod_page_url};
use answer::{Hit, OriginalInfo};
use gql::Alias;
pub use names::{Confidence, VersionMatch, version_match};

/// API v2 requests of one run.
pub const RUN_REQUESTS: u32 = 40;
/// Originals per batch (name search, requirers, files).
pub const BATCH_MAX: usize = 30;
/// Files are fetched for every "translation" and for this many "maybe" candidates of a mod.
pub const MAYBE_FILES: usize = 3;
/// More requirers than this: a framework (its requirers are not searched).
pub const FRAMEWORK_REQUIRERS: u32 = gql::PAGE_MAX as u32;

// ------------------------------------------------------------------------------ results

/// `RuSearchState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SearchState {
    Found,
    Maybe,
    None,
    NotOriginal,
    Error,
}

/// `RuFileCategory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileCategory {
    Main,
    Update,
    Optional,
    Old,
    Misc,
    Archived,
}

impl FileCategory {
    /// Main, update, optional, misc first; old and archived last.
    pub fn rank(self) -> u8 {
        match self {
            FileCategory::Main => 0,
            FileCategory::Update => 1,
            FileCategory::Optional => 2,
            FileCategory::Misc => 3,
            FileCategory::Old => 4,
            FileCategory::Archived => 5,
        }
    }
}

/// `RuCandidateFile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateFile {
    pub file_id: i64,
    pub name: String,
    pub version: Option<String>,
    pub category: FileCategory,
    pub uploaded_at: Option<String>,
    pub size_bytes: Option<u64>,
    pub description: String,
}

/// `RuSearchResult.original`: the original's page as Nexus sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginalPage {
    pub title: String,
    pub version: Option<String>,
    pub adult: bool,
}

/// A candidate as Nexus gives it: `RuCandidate` without what depends on the build
/// (`installedAs`, `enabled`, `versionMatch`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub nexus_mod_id: i64,
    pub title: String,
    pub author: String,
    pub version: Option<String>,
    pub updated_at: Option<String>,
    pub adult: bool,
    pub url: String,
    pub confidence: Confidence,
    pub why: Vec<String>,
    pub requires_original: bool,
    pub for_version: Option<String>,
    pub files: Option<Vec<CandidateFile>>,
    pub downloads: Option<i64>,
}

/// The search result of one original (`RuSearchResult` with raw candidates).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModSearch {
    pub state: SearchState,
    pub checked_at: String,
    pub original: Option<OriginalPage>,
    pub candidates: Vec<Candidate>,
    pub note: Option<String>,
}

impl ModSearch {
    /// An `error` result with its Russian note.
    pub fn error(note: String) -> ModSearch {
        ModSearch {
            state: SearchState::Error,
            checked_at: iso_now(),
            original: None,
            candidates: Vec::new(),
            note: Some(note),
        }
    }
}

/// What decides the order of candidates: "translation" first; then installed; then a
/// translation of the installed version; then the newest; then the most downloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrderKey {
    pub translation: bool,
    pub installed: bool,
    pub same_version: bool,
    pub updated_secs: Option<i64>,
    pub downloads: Option<i64>,
}

/// The order of two candidates by their keys.
pub fn order(a: &OrderKey, b: &OrderKey) -> std::cmp::Ordering {
    b.translation
        .cmp(&a.translation)
        .then(b.installed.cmp(&a.installed))
        .then(b.same_version.cmp(&a.same_version))
        .then(b.updated_secs.cmp(&a.updated_secs))
        .then(b.downloads.cmp(&a.downloads))
}

/// The order key of a candidate (`installed`, `same_version` from the build).
pub fn order_key(c: &Candidate, installed: bool, same_version: bool) -> OrderKey {
    OrderKey {
        translation: c.confidence == Confidence::Translation,
        installed,
        same_version,
        updated_secs: c.updated_at.as_deref().and_then(parse_iso),
        downloads: c.downloads,
    }
}

/// The original's version a translation is for: a version in the notes of its requirement on
/// the original (`7.5c`), else a version in its title («… 3.2.0 - Russian Translation»: a
/// translation's own files often carry its own numbering), else the newest main file's version,
/// else its page version — each only when meaningful (not empty, not a bare `1`).
pub fn for_version(
    original: i64,
    requirements: &[(i64, String)],
    files: Option<&[CandidateFile]>,
    title: &str,
    page_version: Option<&str>,
) -> Option<String> {
    if let Some(v) = requirements
        .iter()
        .filter(|(id, _)| *id == original)
        .find_map(|(_, notes)| names::version_in(notes))
        .filter(|v| names::meaningful(v))
    {
        return Some(v);
    }
    if let Some(v) = names::version_in(title).filter(|v| names::meaningful(v)) {
        return Some(v);
    }
    let main = files.and_then(|f| {
        f.iter()
            .filter(|x| x.category == FileCategory::Main)
            .max_by_key(|x| (x.uploaded_at.as_deref().and_then(parse_iso), x.file_id))
            .and_then(|x| x.version.clone())
    });
    if let Some(v) = main.filter(|v| names::meaningful(v)) {
        return Some(v.trim().trim_start_matches(['v', 'V']).to_string());
    }
    page_version
        .map(str::trim)
        .filter(|v| names::meaningful(v))
        .map(|v| v.trim_start_matches(['v', 'V']).to_string())
}

// ------------------------------------------------------------------------------ the run

/// What the run needs from Nexus (the client; a fake in tests).
pub trait GraphQlSource {
    fn graphql(&self, query: &str, what: &str) -> Result<GraphQlAnswer>;
    fn rate_limits(&self) -> RateLimits;
    /// Seconds left of the pause after a 429.
    fn paused_for(&self, now: i64) -> Option<u64>;
}

impl GraphQlSource for NexusClient {
    fn graphql(&self, query: &str, what: &str) -> Result<GraphQlAnswer> {
        NexusClient::graphql(self, query, what)
    }
    fn rate_limits(&self) -> RateLimits {
        NexusClient::rate_limits(self)
    }
    fn paused_for(&self, now: i64) -> Option<u64> {
        NexusClient::paused_for(self, now)
    }
}

/// One installed original to search for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMod {
    pub nexus_id: i64,
    /// Its installed folder names (the first one's core is a name key).
    pub folders: Vec<String>,
}

/// Why a run ended before every mod was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// The run's request budget is used up.
    Budget,
    /// Nexus answered 429 (now or within the pause after it); seconds to wait when known.
    RateLimit(Option<u64>),
    /// Nexus reports few requests left; seconds until its quota resets when known.
    LowRate(Option<u64>),
    /// «Остановить».
    Cancelled,
    /// No connection, a refused key, a server error, an unreadable answer.
    Error(NexusError),
}

/// What a run reports while it goes.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchEvent {
    /// A request is about to leave (`requests`: this run's count, it included).
    Request { requests: u32 },
    /// One mod is checked.
    Result { nexus_id: i64, result: ModSearch },
    /// A batch is finished (a good moment to save).
    Batch,
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEnd {
    pub requests: u32,
    /// Mods checked (results sent).
    pub done: usize,
    pub stopped: Option<Stop>,
}

/// Answers of several requests, by alias (shared with [`crate::pair_patches`] and
/// [`crate::recipe_check`]).
#[derive(Debug, Default)]
pub(crate) struct Answered {
    pub(crate) data: HashMap<String, Value>,
    /// Aliases that came back without data, with their error.
    pub(crate) errors: HashMap<String, String>,
    /// Aliases that came back with data but also an error inside them (a nested field null):
    /// the translation search reads them as they are; the pair-patch search fails on them.
    pub(crate) nested: HashMap<String, String>,
}

impl Answered {
    pub(crate) fn merge(&mut self, other: Answered) {
        self.data.extend(other.data);
        self.errors.extend(other.errors);
        self.nested.extend(other.nested);
    }

    /// The alias's value, or its error message.
    pub(crate) fn get(&self, key: &str) -> std::result::Result<&Value, String> {
        if let Some(e) = self.errors.get(key) {
            return Err(e.clone());
        }
        match self.data.get(key) {
            Some(v) if !v.is_null() => Ok(v),
            _ => Err("пустой ответ".into()),
        }
    }
}

/// How one request was answered.
#[derive(Debug)]
pub(crate) enum Sent {
    Answer(Answered),
    /// Refused as too complex.
    TooComplex,
    /// No data at all: the aliases its errors name (with their messages) and the first message.
    NoData {
        aliases: Vec<(String, String)>,
        message: String,
    },
}

/// The error of an alias too complex by itself.
pub(crate) const TOO_COMPLEX: &str = "Nexus: запрос слишком сложный";

/// The requests of one run: the source, the budget and its count, the gate before every request
/// (shared with [`crate::pair_patches`] and [`crate::recipe_check`]).
pub(crate) struct Ctx<'a> {
    pub(crate) src: &'a dyn GraphQlSource,
    pub(crate) cancel: &'a AtomicBool,
    pub(crate) max: u32,
    pub(crate) requests: u32,
    pub(crate) on: &'a mut dyn FnMut(SearchEvent),
    /// What a request is, for the client's log («поиск переводов»).
    pub(crate) what: &'static str,
}

impl Ctx<'_> {
    pub(crate) fn left(&self) -> u32 {
        self.max.saturating_sub(self.requests)
    }

    /// Whether a request may leave now.
    pub(crate) fn gate(&self) -> std::result::Result<(), Stop> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(Stop::Cancelled);
        }
        if self.requests >= self.max {
            return Err(Stop::Budget);
        }
        let now = crate::now_secs();
        if let Some(wait) = self.src.paused_for(now) {
            return Err(Stop::RateLimit(Some(wait)));
        }
        let r = self.src.rate_limits();
        if r.is_low() {
            return Err(Stop::LowRate(r.wait_secs(now)));
        }
        Ok(())
    }

    /// One request of these aliases, as it was answered (the retry of a refused one is the
    /// caller's).
    pub(crate) fn once(
        &mut self,
        name: &str,
        aliases: &[Alias],
    ) -> std::result::Result<Sent, Stop> {
        self.gate()?;
        self.requests += 1;
        (self.on)(SearchEvent::Request {
            requests: self.requests,
        });
        let text = gql::request(name, aliases);
        let a = match self.src.graphql(&text, self.what) {
            Ok(a) => a,
            Err(NexusError::RateLimited(w)) => return Err(Stop::RateLimit(w)),
            Err(e) => return Err(Stop::Error(e)),
        };
        if a.data.is_null() {
            if a.too_complex() {
                return Ok(Sent::TooComplex);
            }
            return Ok(Sent::NoData {
                aliases: a
                    .errors
                    .iter()
                    .filter_map(|e| Some((e.alias.clone()?, e.message.clone())))
                    .collect(),
                message: a
                    .errors
                    .first()
                    .map(|e| e.message.clone())
                    .unwrap_or_default(),
            });
        }
        let mut out = Answered::default();
        for al in aliases {
            let v = a.data.get(&al.key).cloned().unwrap_or(Value::Null);
            if let Some(e) = a.error_of(&al.key) {
                if v.is_null() {
                    out.errors.insert(al.key.clone(), e.message.clone());
                } else {
                    out.nested.insert(al.key.clone(), e.message.clone());
                }
            }
            out.data.insert(al.key.clone(), v);
        }
        Ok(Sent::Answer(out))
    }

    /// One request of these aliases; a refusal as too complex splits it in two (an alias alone
    /// too complex fails by itself).
    pub(crate) fn send(
        &mut self,
        name: &str,
        aliases: Vec<Alias>,
    ) -> std::result::Result<Answered, Stop> {
        match self.once(name, &aliases)? {
            Sent::Answer(out) => Ok(out),
            Sent::NoData { message, .. } => Err(Stop::Error(NexusError::BadResponse(message))),
            Sent::TooComplex if aliases.len() > 1 => {
                let mut second = aliases;
                let first: Vec<Alias> = second.drain(..second.len() / 2).collect();
                let mut out = self.send(name, first)?;
                out.merge(self.send(name, second)?);
                Ok(out)
            }
            Sent::TooComplex => {
                let mut out = Answered::default();
                for al in &aliases {
                    out.errors.insert(al.key.clone(), TOO_COMPLEX.into());
                }
                Ok(out)
            }
        }
    }

    /// The aliases packed into requests, all answered (or the stop).
    pub(crate) fn send_all(
        &mut self,
        name: &str,
        aliases: Vec<Alias>,
    ) -> std::result::Result<Answered, Stop> {
        let mut out = Answered::default();
        for pack in gql::pack(aliases) {
            out.merge(self.send(name, pack)?);
        }
        Ok(out)
    }
}

/// Checks the translations of `mods` (deduplicated by Nexus id) within `max_requests`; every
/// result goes to `on` as soon as its mod is finished.
pub fn run(
    src: &dyn GraphQlSource,
    mods: &[SearchMod],
    max_requests: u32,
    cancel: &AtomicBool,
    on: &mut dyn FnMut(SearchEvent),
) -> RunEnd {
    let mut ids: Vec<i64> = Vec::new();
    let mut folders: HashMap<i64, Vec<String>> = HashMap::new();
    for m in mods.iter().filter(|m| m.nexus_id > 0) {
        if !folders.contains_key(&m.nexus_id) {
            ids.push(m.nexus_id);
        }
        folders
            .entry(m.nexus_id)
            .or_default()
            .extend(m.folders.iter().cloned());
    }
    let mut ctx = Ctx {
        src,
        cancel,
        max: max_requests,
        requests: 0,
        on,
        what: "поиск переводов",
    };
    let mut done = 0usize;
    let mut stopped = None;
    'chunks: for chunk in ids.chunks(gql::PAGE_MAX) {
        // The originals check is only worth its request when a batch can follow.
        if ctx.left() < 3 {
            stopped = Some(if ctx.cancel.load(Ordering::SeqCst) {
                Stop::Cancelled
            } else {
                Stop::Budget
            });
            break;
        }
        let (originals, finals) = match originals_check(&mut ctx, chunk) {
            Ok(r) => r,
            Err(s) => {
                stopped = Some(s);
                break;
            }
        };
        for (id, r) in finals {
            done += 1;
            (ctx.on)(SearchEvent::Result {
                nexus_id: id,
                result: r,
            });
        }
        (ctx.on)(SearchEvent::Batch);
        let mut at = 0;
        while at < originals.len() {
            let n = plan_batch(&ctx, &originals[at..], &folders);
            if n == 0 {
                stopped = Some(if ctx.cancel.load(Ordering::SeqCst) {
                    Stop::Cancelled
                } else {
                    Stop::Budget
                });
                break 'chunks;
            }
            let (results, stop) = batch(&mut ctx, &originals[at..at + n], &folders);
            for (id, r) in results {
                done += 1;
                (ctx.on)(SearchEvent::Result {
                    nexus_id: id,
                    result: r,
                });
            }
            (ctx.on)(SearchEvent::Batch);
            if let Some(s) = stop {
                stopped = Some(s);
                break 'chunks;
            }
            at += n;
        }
    }
    RunEnd {
        requests: ctx.requests,
        done,
        stopped,
    }
}

/// The note of an owner's id Nexus does not return.
pub fn unknown_note(id: i64) -> String {
    format!("Nexus не знает мод {id} — проверьте номер в meta.ini: у Skyrim SE такого мода нет")
}

/// The originals of a chunk (in its order) and the final results of the other ids.
type Checked = (Vec<OriginalInfo>, Vec<(i64, ModSearch)>);

/// The originals check of up to 80 ids: the originals in `ids` order, and the final results of
/// the others (not originals, unknown). Without the language answer (`ru`) nothing can be told
/// apart: the run stops.
fn originals_check(ctx: &mut Ctx, ids: &[i64]) -> std::result::Result<Checked, Stop> {
    let a = ctx.send("DxmodRuOriginals", gql::originals(ids))?;
    let pages: HashMap<i64, OriginalInfo> = match a.get("o") {
        Ok(v) => answer::originals(v)
            .into_iter()
            .map(|o| (o.mod_id, o))
            .collect(),
        Err(e) => return Err(Stop::Error(NexusError::BadResponse(e))),
    };
    let russian: HashMap<i64, answer::RussianSelf> = match a.get("ru") {
        Ok(v) => answer::russian_selves(v)
            .into_iter()
            .map(|r| (r.mod_id, r))
            .collect(),
        Err(e) => {
            return Err(Stop::Error(NexusError::BadResponse(format!(
                "язык модов не получен: {e}"
            ))));
        }
    };
    let mut originals = Vec::new();
    let mut finals = Vec::new();
    for &id in ids {
        match (pages.get(&id), russian.get(&id)) {
            (None, None) => finals.push((id, ModSearch::error(unknown_note(id)))),
            (page, Some(ru)) => {
                let title = page.map(|p| p.name.clone()).unwrap_or_default();
                let of = if ru.requirements.is_empty() {
                    "оригинал на его странице не указан".to_string()
                } else {
                    match names::pick_original(&title, &ru.requirements) {
                        Some((oid, oname)) if !oname.is_empty() => {
                            format!("оригинал — мод {oid} «{oname}»")
                        }
                        Some((oid, _)) => format!("оригинал — мод {oid}"),
                        None => "оригинал не определён".to_string(),
                    }
                };
                finals.push((
                    id,
                    ModSearch {
                        state: SearchState::NotOriginal,
                        checked_at: iso_now(),
                        original: page.map(|p| OriginalPage {
                            title: p.name.clone(),
                            version: p.version.clone(),
                            adult: p.adult,
                        }),
                        candidates: Vec::new(),
                        note: Some(format!("В meta.ini id перевода «{title}» (Russian); {of}")),
                    },
                ));
            }
            (Some(p), None) => originals.push(p.clone()),
        }
    }
    Ok((originals, finals))
}

fn keys_of(o: &OriginalInfo, folders: &HashMap<i64, Vec<String>>) -> Vec<String> {
    names::name_keys(
        &o.name,
        folders
            .get(&o.mod_id)
            .and_then(|f| f.first())
            .map(String::as_str),
    )
}

fn searches_requirers(o: &OriginalInfo) -> bool {
    o.requirers
        .is_some_and(|r| (1..=FRAMEWORK_REQUIRERS).contains(&r))
}

/// How many of `rest` the next batch takes so that its requests fit the budget (0: none fits).
fn plan_batch(ctx: &Ctx, rest: &[OriginalInfo], folders: &HashMap<i64, Vec<String>>) -> usize {
    let left = ctx.left() as usize;
    let max = rest.len().min(BATCH_MAX);
    let first: Vec<Alias> = rest[..max]
        .iter()
        .flat_map(|o| {
            let keys = keys_of(o, folders);
            let n = (!keys.is_empty()).then(|| gql::names(o.mod_id, &keys));
            n.into_iter()
                .chain(searches_requirers(o).then(|| gql::requirers(o.mod_id)))
        })
        .collect();
    let files_per = gql::per_request(gql::files(1).cost);
    let russian_per = gql::per_request(gql::russian_among(0, &[1]).cost);
    for n in (1..=max).rev() {
        let take: HashSet<String> = rest[..n]
            .iter()
            .flat_map(|o| [format!("n{}", o.mod_id), format!("r{}", o.mod_id)])
            .collect();
        let step1 = gql::pack(
            first
                .iter()
                .filter(|a| take.contains(&a.key))
                .cloned()
                .collect(),
        )
        .len();
        let requirers: usize = rest[..n]
            .iter()
            .filter(|o| searches_requirers(o))
            .map(|o| o.requirers.unwrap_or(0) as usize)
            .sum();
        let step2 = requirers
            .div_ceil(gql::UIDS_PER_ALIAS)
            .div_ceil(russian_per);
        let step3 = (2 * n).div_ceil(files_per).max(1);
        if step1 + step2 + step3 <= left {
            return n;
        }
    }
    0
}

/// A candidate before its files: the hit, the verdict, the requirement facts.
struct Pending {
    hit: Hit,
    confidence: Confidence,
    why: Vec<String>,
    requires_original: bool,
}

/// One batch: name search + requirer pages, the Russian requirers (paged past 80), the
/// classification, the files. Returns the finished mods and the stop, when one came. A mod
/// with any failed alias (its names, its requirers, the Russian filter over them, a file list
/// it needs) is an `error` (never cached), so a partial answer is never kept for 7 days.
fn batch(
    ctx: &mut Ctx,
    origs: &[OriginalInfo],
    folders: &HashMap<i64, Vec<String>>,
) -> (Vec<(i64, ModSearch)>, Option<Stop>) {
    // 1. Names and requirer pages.
    let mut first: Vec<Alias> = Vec::new();
    let mut keyless: HashSet<i64> = HashSet::new();
    for o in origs {
        let keys = keys_of(o, folders);
        if keys.is_empty() {
            keyless.insert(o.mod_id);
        } else {
            first.push(gql::names(o.mod_id, &keys));
        }
        if searches_requirers(o) {
            first.push(gql::requirers(o.mod_id));
        }
    }
    let a1 = match ctx.send_all("DxmodRuNames", first) {
        Ok(a) => a,
        Err(s) => return (Vec::new(), Some(s)),
    };
    let mut by_name: HashMap<i64, (Vec<Hit>, u32)> = HashMap::new();
    let mut failed: HashMap<i64, String> = HashMap::new();
    let mut requirers: HashMap<i64, BTreeSet<i64>> = HashMap::new();
    for o in origs {
        if !keyless.contains(&o.mod_id) {
            match a1.get(&format!("n{}", o.mod_id)) {
                Ok(v) => {
                    by_name.insert(o.mod_id, answer::hits(v));
                }
                Err(e) => {
                    failed.insert(o.mod_id, format!("поиск по названию: {e}"));
                }
            }
        }
        if searches_requirers(o) {
            match a1.get(&format!("r{}", o.mod_id)) {
                Ok(v) => {
                    requirers.insert(
                        o.mod_id,
                        answer::requirers(v)
                            .0
                            .into_iter()
                            .filter(|&r| r != o.mod_id)
                            .collect(),
                    );
                }
                Err(e) => {
                    failed
                        .entry(o.mod_id)
                        .or_insert_with(|| format!("список зависимых модов: {e}"));
                }
            }
        }
    }
    // 2. The Russian mods among the requirers (those not already found by name), every page.
    let known: HashSet<i64> = by_name
        .values()
        .flat_map(|(h, _)| h.iter().map(|x| x.mod_id))
        .collect();
    let need: Vec<i64> = requirers
        .values()
        .flatten()
        .copied()
        .filter(|r| !known.contains(r))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let chunks: Vec<Vec<i64>> = need
        .chunks(gql::UIDS_PER_ALIAS)
        .map(<[i64]>::to_vec)
        .collect();
    let mut by_req: HashMap<i64, Hit> = HashMap::new();
    // (chunk, offset) still to ask; chunks whose later pages were not read.
    let mut todo: Vec<(usize, usize)> = (0..chunks.len()).map(|k| (k, 0)).collect();
    let mut cut: HashSet<usize> = HashSet::new();
    // Requests the files are expected to need after this step (as `plan_batch` counts them).
    let files_reserve = (2 * origs.len())
        .div_ceil(gql::per_request(gql::files(1).cost))
        .max(1);
    while !todo.is_empty() {
        let follow_up = todo.iter().all(|&(_, off)| off > 0);
        let aliases: Vec<Alias> = todo
            .iter()
            .map(|&(k, off)| gql::russian_page(format!("q{k}_{off}"), &chunks[k], off))
            .collect();
        // Later pages only while the files still fit the budget: a short budget ends the
        // paging with a note instead of losing the whole batch.
        if follow_up && (ctx.left() as usize) < gql::pack(aliases.clone()).len() + files_reserve {
            cut.extend(todo.iter().map(|&(k, _)| k));
            break;
        }
        let a2 = match ctx.send_all("DxmodRuRequirers", aliases) {
            Ok(a) => a,
            // `offset` on `mods` was not checked live: a refused later page ends the paging.
            Err(Stop::Error(_)) if follow_up => {
                cut.extend(todo.iter().map(|&(k, _)| k));
                break;
            }
            Err(s) => return (Vec::new(), Some(s)),
        };
        let mut next = Vec::new();
        for (k, off) in todo {
            match a2.get(&format!("q{k}_{off}")) {
                Ok(v) => {
                    let (hits, total) = answer::hits(v);
                    let got = hits.len();
                    for h in hits {
                        by_req.insert(h.mod_id, h);
                    }
                    if got > 0 && off + got < total as usize {
                        next.push((k, off + got));
                    }
                }
                Err(_) if off > 0 => {
                    cut.insert(k);
                }
                Err(e) => {
                    // Every original whose requirers were in this list misses some.
                    for (o, reqs) in &requirers {
                        if chunks[k].iter().any(|id| reqs.contains(id)) {
                            failed
                                .entry(*o)
                                .or_insert_with(|| format!("русские среди зависимых модов: {e}"));
                        }
                    }
                }
            }
        }
        todo = next;
    }
    // Originals whose Russian requirers were not all read.
    let partly: HashSet<i64> = requirers
        .iter()
        .filter(|(_, reqs)| {
            cut.iter()
                .any(|&k| chunks[k].iter().any(|id| reqs.contains(id)))
        })
        .map(|(o, _)| *o)
        .collect();
    // 3. Classification.
    let mut pending: HashMap<i64, Vec<Pending>> = HashMap::new();
    for o in origs.iter().filter(|o| !failed.contains_key(&o.mod_id)) {
        let framework = o.requirers.is_some_and(|r| r > FRAMEWORK_REQUIRERS);
        let names = names::OriginalNames::new(o.mod_id, &o.name, framework);
        let reqs = requirers.get(&o.mod_id).cloned().unwrap_or_default();
        let named: Vec<Hit> = by_name
            .get(&o.mod_id)
            .map(|(h, _)| h.clone())
            .unwrap_or_default();
        let named_ids: HashSet<i64> = named.iter().map(|h| h.mod_id).collect();
        let mut all: Vec<(Hit, bool)> = named.into_iter().map(|h| (h, true)).collect();
        for r in &reqs {
            if !named_ids.contains(r) {
                // A requirer found by name for another original of the batch counts too.
                let hit = by_req.get(r).cloned().or_else(|| {
                    by_name
                        .values()
                        .flat_map(|(h, _)| h.iter())
                        .find(|h| h.mod_id == *r)
                        .cloned()
                });
                if let Some(h) = hit {
                    all.push((h, false));
                }
            }
        }
        let mut list: Vec<Pending> = Vec::new();
        let mut seen: HashSet<i64> = HashSet::new();
        for (hit, by_name) in all {
            if hit.mod_id == o.mod_id || !seen.insert(hit.mod_id) {
                continue;
            }
            let listed = hit.requirements.iter().any(|(id, _)| *id == o.mod_id);
            let requires_original = listed || reqs.contains(&hit.mod_id);
            let only = requires_original
                && hit.requirements_total <= 1
                && hit.requirements.iter().all(|(id, _)| *id == o.mod_id);
            let facts = names::HitFacts {
                name: &hit.name,
                requires_original,
                requires_only_original: only,
                by_name,
            };
            if let Some(v) = names::classify(&names, &facts) {
                list.push(Pending {
                    confidence: v.confidence,
                    why: v.why,
                    requires_original,
                    hit,
                });
            }
        }
        list.sort_by(|a, b| {
            let key = |p: &Pending| OrderKey {
                translation: p.confidence == Confidence::Translation,
                installed: false,
                same_version: false,
                updated_secs: p.hit.updated_at.as_deref().and_then(parse_iso),
                downloads: p.hit.downloads,
            };
            order(&key(a), &key(b))
        });
        pending.insert(o.mod_id, list);
    }
    // 4. Files of every translation and of the first «maybe» candidates.
    let mut wanted: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut file_ids: Vec<i64> = Vec::new();
    for o in origs {
        let Some(list) = pending.get(&o.mod_id) else {
            continue;
        };
        let mut maybes = 0;
        let ids: Vec<i64> = list
            .iter()
            .filter(|p| {
                if p.confidence == Confidence::Translation {
                    return true;
                }
                maybes += 1;
                maybes <= MAYBE_FILES
            })
            .map(|p| p.hit.mod_id)
            .collect();
        for &id in &ids {
            if !file_ids.contains(&id) {
                file_ids.push(id);
            }
        }
        wanted.insert(o.mod_id, ids);
    }
    // A file list: fetched, or the error of its alias.
    let mut fetched: HashMap<i64, std::result::Result<Vec<CandidateFile>, String>> = HashMap::new();
    let mut stop = None;
    for pack in gql::pack(file_ids.iter().map(|&id| gql::files(id)).collect()) {
        let keys: Vec<(String, i64)> = pack
            .iter()
            .map(|a| (a.key.clone(), a.key[1..].parse::<i64>().unwrap_or(0)))
            .collect();
        match ctx.send("DxmodRuFiles", pack) {
            Ok(a) => {
                for (key, id) in keys {
                    fetched.insert(id, a.get(&key).map(answer::files));
                }
            }
            Err(s) => {
                stop = Some(s);
                break;
            }
        }
    }
    // 5. The finished mods.
    let mut out = Vec::new();
    for o in origs {
        let want = wanted.get(&o.mod_id).cloned().unwrap_or_default();
        let file_error = want.iter().find_map(|id| match fetched.get(id) {
            Some(Err(e)) => Some(format!("файлы мода {id}: {e}")),
            _ => None,
        });
        if let Some(e) = failed.get(&o.mod_id).cloned().or(file_error) {
            out.push((
                o.mod_id,
                ModSearch::error(format!("Nexus не ответил по моду {}: {e}", o.mod_id)),
            ));
            continue;
        }
        if !want.iter().all(|id| fetched.contains_key(id)) {
            continue;
        }
        let list = pending.remove(&o.mod_id).unwrap_or_default();
        let candidates: Vec<Candidate> = list
            .into_iter()
            .map(|p| {
                let files = if want.contains(&p.hit.mod_id) {
                    fetched.get(&p.hit.mod_id).and_then(|f| f.clone().ok())
                } else {
                    None
                };
                Candidate {
                    nexus_mod_id: p.hit.mod_id,
                    url: mod_page_url(p.hit.mod_id, false),
                    for_version: for_version(
                        o.mod_id,
                        &p.hit.requirements,
                        files.as_deref(),
                        &p.hit.name,
                        p.hit.version.as_deref(),
                    ),
                    title: p.hit.name,
                    author: p.hit.author,
                    version: p.hit.version,
                    updated_at: p.hit.updated_at,
                    adult: p.hit.adult,
                    confidence: p.confidence,
                    why: p.why,
                    requires_original: p.requires_original,
                    files,
                    downloads: p.hit.downloads,
                }
            })
            .collect();
        let state = if candidates
            .iter()
            .any(|c| c.confidence == Confidence::Translation)
        {
            SearchState::Found
        } else if candidates.is_empty() {
            SearchState::None
        } else {
            SearchState::Maybe
        };
        let mut notes: Vec<String> = Vec::new();
        if let Some((h, total)) = by_name.get(&o.mod_id)
            && *total as usize > h.len()
        {
            notes.push(format!(
                "Русских модов с похожим названием на Nexus: {total} — проверены первые {}",
                h.len()
            ));
        }
        if partly.contains(&o.mod_id) {
            notes.push(
                "Русских модов среди зависимых больше, чем удалось прочитать, — часть не проверена"
                    .to_string(),
            );
        }
        let note = (!notes.is_empty()).then(|| notes.join(". "));
        out.push((
            o.mod_id,
            ModSearch {
                state,
                checked_at: iso_now(),
                original: Some(OriginalPage {
                    title: o.name.clone(),
                    version: o.version.clone(),
                    adult: o.adult,
                }),
                candidates,
                note,
            },
        ));
    }
    (out, stop)
}
