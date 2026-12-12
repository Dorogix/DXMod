//! «Умные патчи», stage B: pair patches on Nexus Mods for ONE mod A, on a click
//! (`docs\notes\smart-patches-design.md` §2, §5.2; the owner's decision «Только по кнопке»). A pair
//! patch for A is a Nexus mod that requires A and at least one other mod of the owner's build.
//! Official API v2 only; nothing is downloaded.
//!
//! One click ([`find`]) reads the raw Nexus data, with no knowledge of the build beyond the ids
//! not to forward-check:
//! 1. **A's page** ([`first_page`]): its name and the first 80 of its requirers with their
//!    `totalCount`; a `null` mod → [`PairStop::Unknown`].
//! 2. **The framework rule** ([`click_requests`]): the requests the whole click would need for
//!    `totalCount` requirers (the other pages, the forward checks of all of them and the counts of
//!    as many build mods as they can require, by the cost model); more than the budget → a
//!    [`PairRaw`] marked `framework`, nothing else is read.
//! 3. **The other requirer pages** ([`page`]), packed under the complexity target; only
//!    requirers of this game are kept.
//! 4. **Forward checks** ([`check`]): the page and the first [`REQUIREMENTS_READ`] requirements
//!    of every requirer not in the build, [`CHECK_IDS`] per alias, two aliases per request.
//! 5. **Common dependencies** ([`count`]): the requirer total of every distinct build mod the
//!    checked requirers require (normally one request): a mod with more than
//!    [`COMMON_REQUIRERS`] (Address Library, USSEP…) pairs only with a candidate that names it.
//!
//! Requests go through the translation search's gate ([`crate::translations`]: the budget, a 429
//! and its pause, low rate limits; a query refused as too complex is split in two). Any stop, a
//! failed alias, an error inside an alias's data (a nested field Nexus could not give) or a list
//! or total missing from an answer makes the whole click fail: a partial answer is never
//! returned (nor cached).
//!
//! [`classify`] (pure) turns the raw answer and the build into the contract's
//! `PairPatchSearch`; the app runs it on every call, also for a cached answer.

pub mod classify;

#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::GAME_ID;
use crate::translations::answer::{int_of, iso_of, opt_text, text};
use crate::translations::gql::{self, Alias, PAGE_MAX};
use crate::translations::{Answered, Ctx, GraphQlSource, SearchEvent, Stop};
pub use classify::{
    Build, MissingMod, PairPatchBuildMod, PairPatchCandidate, PairPatchSearch, PairPatchState,
    classify, mentions, patch_word, translation_word,
};

/// Requirements read of every requirer (more are counted as `requirementsUnread`).
pub const REQUIREMENTS_READ: usize = 10;
/// Requirers per forward-check alias: two aliases of 63 (3 969 each by the cost model) fill one
/// request (7 938 of [`gql::COMPLEXITY_TARGET`]), 126 requirers per request; 80 per alias would
/// fit only one alias (5 040) per request.
pub const CHECK_IDS: usize = 63;
/// The Nexus page of SKSE64 (a link to its own site): present when the game folder has
/// `skse64_loader.exe`, never a partner.
pub const SKSE_PAGE: i64 = 30379;
/// A build mod required by more Nexus mods than this is a common dependency (Address Library
/// for SKSE Plugins, USSEP, SkyUI…): it pairs with a candidate only when the candidate's name
/// mentions it, else every SKSE plugin requiring A would look like «A + Address Library».
pub const COMMON_REQUIRERS: u32 = 300;
/// Build mods per requirer-count alias (640 by the cost model, 12 per request: 960 mods).
pub const COUNT_IDS: usize = PAGE_MAX;

/// One requirement a requirer's page lists (`nexusRequirements` node).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Requirement {
    pub mod_id: i64,
    /// `modName` as the requirer's page writes it.
    pub name: String,
    /// The requirement's game (`None` when Nexus did not say).
    pub game_id: Option<i64>,
}

/// The page of a requirer not in the build, as the forward check reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequirerPage {
    pub mod_id: i64,
    pub name: String,
    pub version: Option<String>,
    pub author: String,
    pub adult: bool,
    pub updated_at: Option<String>,
    pub downloads: Option<i64>,
    /// Its Nexus requirements among the first [`REQUIREMENTS_READ`] (external ones dropped).
    pub requirements: Vec<Requirement>,
    /// How many requirements its page lists (`totalCount`, external ones included).
    pub requirements_total: u32,
    /// How many requirement nodes were read (external ones included).
    pub requirements_read: u32,
}

/// The requirer total of a build mod the candidates require.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequirementCount {
    /// `modsRequiringThisMod.totalCount` (0 when Nexus did not return the mod).
    pub requirers: u32,
    /// Its Nexus page name (empty when not returned).
    pub name: String,
}

/// The raw Nexus answer of one click (cached by the app as it is).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairRaw {
    pub nexus_mod_id: i64,
    /// A's page name.
    pub title: String,
    /// `modsRequiringThisMod.totalCount`.
    pub requirers_total: u32,
    /// Requirer nodes read, every game (0 for a framework).
    pub requirers_read: u32,
    /// The requirer ids of this game, A itself left out, each once, in Nexus order.
    pub requirers: Vec<i64>,
    /// The ids forward-checked (the requirers not in the build at the click).
    pub checked: Vec<i64>,
    /// The pages Nexus returned for them.
    pub pages: Vec<RequirerPage>,
    /// The requirer totals of the build mods those pages require ([`count_ids`]).
    pub requirement_counts: BTreeMap<i64, RequirementCount>,
    /// Too many requirers for one click: nothing past A's first page was read.
    pub framework: bool,
}

impl PairRaw {
    /// Whether this answer covers a build: every requirer is in it or was forward-checked (a
    /// requirer removed from the build since the click was never checked), and every build mod
    /// a candidate requires has its requirer total (one installed since may be common).
    pub fn covers(&self, in_build: &dyn Fn(i64) -> bool) -> bool {
        let checked: HashSet<i64> = self.checked.iter().copied().collect();
        self.requirers
            .iter()
            .all(|id| checked.contains(id) || in_build(*id))
            && count_ids(self.nexus_mod_id, &self.pages, in_build)
                .iter()
                .all(|id| self.requirement_counts.contains_key(id))
    }
}

/// The build mods (`in_build`) the pages of requirers not in the build require, A and SKSE left
/// out, requirements of another game ignored: whose requirer totals the classification needs.
pub fn count_ids(a: i64, pages: &[RequirerPage], in_build: &dyn Fn(i64) -> bool) -> BTreeSet<i64> {
    pages
        .iter()
        .filter(|p| p.mod_id != a && !in_build(p.mod_id))
        .flat_map(|p| p.requirements.iter())
        .filter(|r| {
            r.mod_id != a
                && r.mod_id != SKSE_PAGE
                && r.game_id.is_none_or(|g| g == GAME_ID)
                && in_build(r.mod_id)
        })
        .map(|r| r.mod_id)
        .collect()
}

/// Why a click has no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairStop {
    /// Nexus does not know the id (its `mod` is null).
    Unknown,
    /// A part of the answer is missing (a failed alias): the Russian reason.
    Failed(String),
    /// The requests stopped: the budget, a 429, low rate limits, no connection, a refused key.
    Stop(Stop),
}

/// How a click ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairEnd {
    /// API v2 requests sent (refused ones included).
    pub requests: u32,
    pub result: Result<PairRaw, PairStop>,
}

// ------------------------------------------------------------------------------ queries

fn id_arg(id: i64) -> String {
    format!(
        "modId: {}, gameId: {}",
        gql::string(&id.to_string()),
        gql::string(&GAME_ID.to_string())
    )
}

/// Request 1: A's name and the first page of its requirers with their total.
pub fn first_page(a: i64) -> Alias {
    Alias::new(
        "a".into(),
        format!(
            "mod({}) {{ name modRequirements {{ modsRequiringThisMod(count: {PAGE_MAX}, offset: 0) \
             {{ totalCount nodes {{ modId gameId }} }} }} }}",
            id_arg(a)
        ),
    )
}

/// A later page of A's requirers (`offset` > 0).
pub fn page(a: i64, offset: usize) -> Alias {
    Alias::new(
        format!("p{offset}"),
        format!(
            "mod({}) {{ modRequirements {{ modsRequiringThisMod(count: {PAGE_MAX}, offset: {offset}) \
             {{ nodes {{ modId gameId }} }} }} }}",
            id_arg(a)
        ),
    )
}

/// The forward check of up to 80 requirers: their pages and first requirements.
pub fn check(k: usize, ids: &[i64]) -> Alias {
    let n = ids.len().clamp(1, PAGE_MAX);
    Alias::new(
        format!("c{k}"),
        format!(
            "mods(filter: {{ {}, {} }}, count: {n}) {{ nodes {{ modId name version author adultContent \
             updatedAt downloads modRequirements {{ nexusRequirements(count: {REQUIREMENTS_READ}) \
             {{ totalCount nodes {{ modId modName gameId }} }} }} }} }}",
            gql::game_filter(),
            gql::uid_or(ids)
        ),
    )
}

/// The forward-check aliases of these ids ([`CHECK_IDS`] each).
pub fn checks(ids: &[i64]) -> Vec<Alias> {
    ids.chunks(CHECK_IDS)
        .enumerate()
        .map(|(k, c)| check(k, c))
        .collect()
}

/// The requirer totals of up to 80 build mods (the common-dependency test).
pub fn count(k: usize, ids: &[i64]) -> Alias {
    let n = ids.len().clamp(1, PAGE_MAX);
    Alias::new(
        format!("n{k}"),
        format!(
            "mods(filter: {{ {}, {} }}, count: {n}) {{ nodes {{ modId name modRequirements \
             {{ modsRequiringThisMod(count: 1) {{ totalCount }} }} }} }}",
            gql::game_filter(),
            gql::uid_or(ids)
        ),
    )
}

/// The requests a whole click needs for `total` requirers by the cost model, `installed` being
/// the build's Nexus ids: request 1, the other pages, the forward checks of all of them (none
/// assumed in the build) and the requirer counts of as many build mods as they can require
/// (`installed`, at most [`REQUIREMENTS_READ`] per requirer).
pub fn click_requests(total: u32, installed: usize) -> u32 {
    let total = total as usize;
    let pages = total.saturating_sub(PAGE_MAX).div_ceil(PAGE_MAX);
    let page_requests = pages.div_ceil(gql::per_request(page(1, PAGE_MAX).cost));
    let full = check(0, &[1; CHECK_IDS]).cost;
    let check_requests = total.div_ceil(CHECK_IDS).div_ceil(gql::per_request(full));
    let counted = installed.min(total * REQUIREMENTS_READ);
    let count_requests = counted
        .div_ceil(COUNT_IDS)
        .div_ceil(gql::per_request(count(0, &[1; COUNT_IDS]).cost));
    (1 + page_requests + check_requests + count_requests) as u32
}

/// The largest requirer total one click reads within `budget` requests for a build of
/// `installed` Nexus ids.
pub fn framework_threshold(budget: u32, installed: usize) -> u32 {
    let (mut lo, mut hi) = (0u32, 1_000_000u32);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if click_requests(mid, installed) <= budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

// ------------------------------------------------------------------------------ answers

/// The reason of an answer DXMod cannot trust (a list or a number it needs is missing).
const PARTIAL: &str = "ответ неполный";

/// Requirer (id, game) pairs, the list's `totalCount` when given, the nodes read.
type RequirerNodes = (Vec<(i64, Option<i64>)>, Option<u32>, usize);

/// The requirer nodes of a `modsRequiringThisMod` answer; `None` when the list is missing.
fn requirer_nodes(v: &Value) -> Option<RequirerNodes> {
    let list = &v["modRequirements"]["modsRequiringThisMod"];
    let nodes = list["nodes"].as_array()?;
    let ids = nodes
        .iter()
        .filter_map(|n| {
            Some((
                int_of(&n["modId"]).filter(|&i| i > 0)?,
                int_of(&n["gameId"]),
            ))
        })
        .collect();
    Some((
        ids,
        list["totalCount"].as_u64().map(|t| t as u32),
        nodes.len(),
    ))
}

/// The pages of a forward-check alias; an error when its list, or a page's list of requirements
/// with its total, is missing (a candidate would silently lose its partners).
fn pages_of(v: &Value) -> Result<Vec<RequirerPage>, String> {
    let list = v["nodes"].as_array().ok_or(PARTIAL)?;
    let mut out = Vec::new();
    for n in list {
        let Some(mod_id) = int_of(&n["modId"]).filter(|&i| i > 0) else {
            continue;
        };
        let reqs = &n["modRequirements"]["nexusRequirements"];
        let (Some(rn), Some(rtotal)) = (reqs["nodes"].as_array(), reqs["totalCount"].as_u64())
        else {
            return Err(format!("требования мода {mod_id}: {PARTIAL}"));
        };
        out.push(RequirerPage {
            mod_id,
            name: text(&n["name"]),
            version: opt_text(&n["version"]),
            author: text(&n["author"]),
            adult: n["adultContent"].as_bool().unwrap_or(false),
            updated_at: iso_of(&n["updatedAt"]),
            downloads: int_of(&n["downloads"]),
            requirements: rn
                .iter()
                .filter_map(|r| {
                    Some(Requirement {
                        mod_id: int_of(&r["modId"]).filter(|&i| i > 0)?,
                        name: text(&r["modName"]),
                        game_id: int_of(&r["gameId"]),
                    })
                })
                .collect(),
            requirements_total: rtotal as u32,
            requirements_read: rn.len() as u32,
        });
    }
    Ok(out)
}

/// Fills the requirer totals of a count alias; an error when its list, or the total of a mod it
/// returned, is missing (a common dependency would pass as a regular partner).
fn counts_of(v: &Value, counts: &mut BTreeMap<i64, RequirementCount>) -> Result<(), String> {
    for n in v["nodes"].as_array().ok_or(PARTIAL)? {
        let Some(id) = int_of(&n["modId"]) else {
            continue;
        };
        let Some(c) = counts.get_mut(&id) else {
            continue;
        };
        let total = n["modRequirements"]["modsRequiringThisMod"]["totalCount"]
            .as_u64()
            .ok_or_else(|| format!("мод {id}: {PARTIAL}"))?;
        c.requirers = total as u32;
        c.name = text(&n["name"]);
    }
    Ok(())
}

/// Whether an alias error says the mod does not exist.
fn not_found(msg: &str) -> bool {
    let m = msg.to_lowercase();
    [
        "not found",
        "couldn't find",
        "could not find",
        "does not exist",
        "no mod",
    ]
    .iter()
    .any(|w| m.contains(w))
}

// ------------------------------------------------------------------------------ the click

/// Reads the pair-patch data of `a` within `max_requests`; `installed` are the build's Nexus ids
/// (requirers among them are not forward-checked).
pub fn find(
    src: &dyn GraphQlSource,
    a: i64,
    installed: &HashSet<i64>,
    max_requests: u32,
) -> PairEnd {
    let cancel = AtomicBool::new(false);
    let mut on = |_: SearchEvent| {};
    let mut ctx = Ctx {
        src,
        cancel: &cancel,
        max: max_requests,
        requests: 0,
        on: &mut on,
        what: "поиск патчей",
    };
    let result = click(&mut ctx, a, installed);
    PairEnd {
        requests: ctx.requests,
        result,
    }
}

fn failed(a: i64, what: &str, e: &str) -> PairStop {
    PairStop::Failed(format!("Nexus не ответил по моду {a}: {what}: {e}"))
}

/// The data of an alias; a failed click when it failed or carries an error inside (a nested
/// field Nexus could not give).
fn answer_of<'v>(
    answered: &'v Answered,
    key: &str,
    a: i64,
    what: &str,
) -> Result<&'v Value, PairStop> {
    if let Some(e) = answered.nested.get(key) {
        return Err(failed(a, what, e));
    }
    answered.get(key).map_err(|e| failed(a, what, &e))
}

fn click(ctx: &mut Ctx, a: i64, installed: &HashSet<i64>) -> Result<PairRaw, PairStop> {
    // 1. A's page and its first requirers.
    let first = ctx
        .send("DxmodPairMod", vec![first_page(a)])
        .map_err(PairStop::Stop)?;
    if let Some(e) = first.nested.get("a") {
        return Err(failed(a, "страница мода", e));
    }
    let v = match first.get("a") {
        Ok(v) => v,
        Err(e) if first.errors.contains_key("a") && !not_found(&e) => {
            return Err(failed(a, "страница мода", &e));
        }
        Err(_) => return Err(PairStop::Unknown),
    };
    let title = text(&v["name"]);
    let Some((mut found, Some(total), mut read)) = requirer_nodes(v) else {
        return Err(failed(a, "зависимые моды", PARTIAL));
    };
    // 2. The framework rule.
    if click_requests(total, installed.len()) > ctx.max {
        return Ok(PairRaw {
            nexus_mod_id: a,
            title,
            requirers_total: total,
            requirers_read: 0,
            requirers: Vec::new(),
            checked: Vec::new(),
            pages: Vec::new(),
            requirement_counts: BTreeMap::new(),
            framework: true,
        });
    }
    // 3. The other pages.
    if (total as usize) > PAGE_MAX {
        let offsets: Vec<usize> = (PAGE_MAX..total as usize).step_by(PAGE_MAX).collect();
        let more = ctx
            .send_all(
                "DxmodPairRequirers",
                offsets.iter().map(|&o| page(a, o)).collect(),
            )
            .map_err(PairStop::Stop)?;
        for o in offsets {
            let v = answer_of(&more, &format!("p{o}"), a, "зависимые моды")?;
            let (n, _, count) =
                requirer_nodes(v).ok_or_else(|| failed(a, "зависимые моды", PARTIAL))?;
            found.extend(n);
            read += count;
        }
    }
    let mut seen: HashSet<i64> = HashSet::new();
    let requirers: Vec<i64> = found
        .into_iter()
        .filter(|(id, game)| *id != a && game.is_none_or(|g| g == GAME_ID))
        .map(|(id, _)| id)
        .filter(|id| seen.insert(*id))
        .collect();
    // 4. Forward checks of the requirers not in the build.
    let checked: Vec<i64> = requirers
        .iter()
        .copied()
        .filter(|id| !installed.contains(id))
        .collect();
    let mut pages = Vec::new();
    if !checked.is_empty() {
        let aliases = checks(&checked);
        let keys: Vec<String> = aliases.iter().map(|al| al.key.clone()).collect();
        let answered = ctx
            .send_all("DxmodPairCheck", aliases)
            .map_err(PairStop::Stop)?;
        for key in keys {
            let what = "страницы зависимых модов";
            let v = answer_of(&answered, &key, a, what)?;
            pages.extend(pages_of(v).map_err(|e| failed(a, what, &e))?);
        }
    }
    // 5. The requirer totals of the build mods they require (a mod Nexus does not return keeps
    //    0: not common).
    let wanted: Vec<i64> = count_ids(a, &pages, &|id| installed.contains(&id))
        .into_iter()
        .collect();
    let mut requirement_counts: BTreeMap<i64, RequirementCount> = wanted
        .iter()
        .map(|&id| {
            (
                id,
                RequirementCount {
                    requirers: 0,
                    name: String::new(),
                },
            )
        })
        .collect();
    if !wanted.is_empty() {
        let aliases: Vec<Alias> = wanted
            .chunks(COUNT_IDS)
            .enumerate()
            .map(|(k, c)| count(k, c))
            .collect();
        let keys: Vec<String> = aliases.iter().map(|al| al.key.clone()).collect();
        let answered = ctx
            .send_all("DxmodPairCounts", aliases)
            .map_err(PairStop::Stop)?;
        for key in keys {
            let what = "число зависимых у модов сборки";
            let v = answer_of(&answered, &key, a, what)?;
            counts_of(v, &mut requirement_counts).map_err(|e| failed(a, what, &e))?;
        }
    }
    Ok(PairRaw {
        nexus_mod_id: a,
        title,
        requirers_total: total,
        requirers_read: read as u32,
        requirers,
        checked,
        pages,
        requirement_counts,
        framework: false,
    })
}
