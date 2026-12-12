//! «Рецепты», stage C «Проверка перед публикацией» (`docs\notes\recipes-design.md` §5 C): the Nexus
//! pages a recipe links to and the files of each, on a click. Official API v2 only; nothing is
//! downloaded. Which file a mod means is the app's question (the files come back as they are).
//!
//! One run ([`run`]) over page ids, in batches:
//! 1. **The pages** of a batch, one request ([`pages`]): name, status, adult flag. A page missing
//!    from the answer is gone (hidden, removed, not shown to this account); when Nexus counts more
//!    pages than it lists, the missing ones are asked once more by themselves before that is said.
//!    A page with another status than «published» has no files read.
//! 2. **The files** of the published ones ([`files`]: archived files are in the answer), as many
//!    pages per request as the cost model fits ([`files_per_request`]).
//!
//! A batch takes as many pages as fill its file requests ([`batch`]); one is only started when its
//! requests fit the budget. Requests go through the translation search's gate
//! ([`crate::translations`]): the budget, a stop, a 429 and its pause, low rate limits. Nothing else
//! is asked twice, with two exceptions, both bounded: a request refused as too complex is halved
//! (and so are the next ones), and the pages of a request that lost its data to an error of some of
//! its aliases are asked once more without those.
//!
//! Every answered page is reported at once ([`CheckEvent::Page`]), so a run that stops loses only
//! what it was asking. A page whose answer is not whole (an error inside it, no list, no adult
//! flag) is [`CheckEvent::Failed`]: never half an answer, never «gone» by mistake.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::GAME_ID;
use crate::NexusError;
use crate::translations::answer::{int_of, opt_text, text};
use crate::translations::gql::{self, Alias, PAGE_MAX};
use crate::translations::{Ctx, GraphQlSource, SearchEvent, Sent, Stop, TOO_COMPLEX};

/// API v2 requests of one press (the user: «До 40 на нажатие»).
pub const RUN_REQUESTS: u32 = 40;
/// The status of a page anyone can open.
pub const PUBLISHED: &str = "published";
/// Requests of one run that may lose all their data to an error of one alias.
const MAX_NO_DATA: u32 = 5;
/// The fields of a page.
const PAGE_FIELDS: &str = "modId name status adultContent";
/// The fields of a file.
const FILE_FIELDS: &str = "fileId name version categoryId date uri sqid sizeInBytes";
/// The reason of an answer that is not whole.
const PARTIAL: &str = "ответ неполный";

/// Where a file stands on its page (`modFiles[].categoryId`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Main,
    Update,
    Optional,
    Old,
    Misc,
    Removed,
    Archived,
    /// A category this DXMod does not know.
    #[serde(other)]
    Other,
}

impl FileKind {
    pub fn of(category_id: Option<i64>) -> FileKind {
        match category_id {
            Some(1) => FileKind::Main,
            Some(2) => FileKind::Update,
            Some(3) => FileKind::Optional,
            Some(4) => FileKind::Old,
            Some(5) => FileKind::Misc,
            Some(6) => FileKind::Removed,
            Some(7) => FileKind::Archived,
            _ => FileKind::Other,
        }
    }

    /// `RecipeFileOption.category`.
    pub fn name(self) -> &'static str {
        match self {
            FileKind::Main => "main",
            FileKind::Update => "update",
            FileKind::Optional => "optional",
            FileKind::Old => "old",
            FileKind::Misc => "misc",
            FileKind::Removed => "removed",
            FileKind::Archived => "archived",
            FileKind::Other => "other",
        }
    }

    /// Archived or removed: not on the page any more.
    pub fn is_gone(self) -> bool {
        matches!(self, FileKind::Archived | FileKind::Removed)
    }
}

/// One file of a page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageFile {
    pub file_id: i64,
    /// Its title on the page.
    pub name: String,
    pub version: Option<String>,
    pub kind: FileKind,
    /// The upload, Unix seconds.
    pub date: Option<i64>,
    /// As Nexus gives it: the archive's name, or for newer uploads a storage path
    /// (`c4/5f/44/c45f44dc-…`); [`PageFile::archive_name`] tells them apart.
    pub uri: String,
    /// The last word of the Nexus app's names of it.
    pub sqid: Option<String>,
    pub bytes: Option<u64>,
}

impl PageFile {
    /// The archive's name, when `uri` is one (not empty, not a storage path).
    pub fn archive_name(&self) -> Option<&str> {
        let u = self.uri.trim();
        (!u.is_empty() && !u.contains(['/', '\\'])).then_some(u)
    }
}

/// A page Nexus returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageInfo {
    pub name: String,
    pub status: Option<String>,
    pub adult: bool,
}

impl PageInfo {
    /// Anyone can open it (a status that was not sent counts as published).
    pub fn is_published(&self) -> bool {
        self.status.as_deref().is_none_or(|s| s.eq_ignore_ascii_case(PUBLISHED))
    }
}

/// The answer about one page (kept by the app as it is).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageAnswer {
    /// `None`: Nexus does not return it.
    pub page: Option<PageInfo>,
    /// Every file, archived ones included (none of a page that is gone or not published).
    pub files: Vec<PageFile>,
}

/// What a run reports while it goes.
#[derive(Debug, Clone, PartialEq)]
pub enum CheckEvent {
    /// A request is about to leave (`requests`: this run's count, it included).
    Request { requests: u32 },
    /// One page is answered.
    Page { mod_id: i64, answer: PageAnswer },
    /// One page has no usable answer (the reason); the others go on.
    Failed { mod_id: i64, error: String },
    /// A batch is finished (a good moment to save).
    Batch,
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckEnd {
    /// API v2 requests sent (refused ones included).
    pub requests: u32,
    /// Pages answered.
    pub done: usize,
    /// Pages without a usable answer.
    pub failed: usize,
    pub stopped: Option<Stop>,
}

// ------------------------------------------------------------------------------ queries

/// The pages of up to 80 ids (alias `p`).
pub fn pages(ids: &[i64]) -> Alias {
    let n = ids.len().clamp(1, PAGE_MAX);
    Alias::new(
        "p".into(),
        format!(
            "mods(filter: {{ {}, {} }}, count: {n}) {{ totalCount nodes {{ {PAGE_FIELDS} }} }}",
            gql::game_filter(),
            gql::uid_or(ids)
        ),
    )
}

/// The files of one page (alias `f<id>`).
pub fn files(mod_id: i64) -> Alias {
    Alias::new(
        format!("f{mod_id}"),
        format!(
            "modFiles(modId: {}, gameId: {}) {{ {FILE_FIELDS} }}",
            gql::string(&mod_id.to_string()),
            gql::string(&GAME_ID.to_string())
        ),
    )
}

/// Pages per file request by the cost model.
pub fn files_per_request() -> usize {
    gql::per_request(files(1).cost)
}

/// How many of `left` pages the next batch takes so that its requests (the pages, then `per` pages
/// of files per request) fit `requests`; 0: none fits. Past one request of pages it takes as many
/// as fill the file requests.
pub fn batch(left: usize, requests: u32, per_pages: usize, per: usize) -> usize {
    let per = per.max(1);
    let fits = (requests.saturating_sub(1) as usize).saturating_mul(per);
    let full = if left <= per_pages { left } else { (per_pages / per).max(1) * per };
    full.min(per_pages).min(fits)
}

/// The requests `pages` pages need (all of them published).
pub fn requests_needed(pages: usize) -> u32 {
    let per = files_per_request();
    let (mut left, mut out) = (pages, 0u32);
    while left > 0 {
        let n = batch(left, u32::MAX, PAGE_MAX, per).max(1);
        out += 1 + n.div_ceil(per) as u32;
        left -= n;
    }
    out
}

// ------------------------------------------------------------------------------ answers

/// The asked pages a `mods` answer lists.
#[derive(Default)]
struct Listed {
    /// By id; a page without a readable adult flag: its reason.
    pages: HashMap<i64, Result<PageInfo, String>>,
    /// Nexus counts more of them than it lists.
    counts_more: bool,
    /// The error inside the list.
    error: Option<String>,
}

fn listed(v: &Value, ids: &[i64]) -> Result<Listed, String> {
    let nodes = v["nodes"].as_array().ok_or(PARTIAL)?;
    let mut out = HashMap::new();
    for n in nodes {
        let Some(id) = int_of(&n["modId"]).filter(|i| ids.contains(i)) else {
            continue;
        };
        let page = match n["adultContent"].as_bool() {
            Some(adult) => Ok(PageInfo {
                name: text(&n["name"]),
                status: opt_text(&n["status"]),
                adult,
            }),
            None => Err(format!("{PARTIAL}: нет отметки 18+")),
        };
        out.insert(id, page);
    }
    Ok(Listed {
        counts_more: v["totalCount"].as_u64().is_some_and(|t| t > out.len() as u64),
        pages: out,
        error: None,
    })
}

/// The files of a `modFiles` answer.
fn files_of(v: &Value) -> Result<Vec<PageFile>, String> {
    Ok(v.as_array()
        .ok_or(PARTIAL)?
        .iter()
        .filter_map(|f| {
            Some(PageFile {
                file_id: int_of(&f["fileId"]).filter(|&i| i > 0)?,
                name: text(&f["name"]),
                version: opt_text(&f["version"]),
                kind: FileKind::of(int_of(&f["categoryId"])),
                date: int_of(&f["date"]).filter(|&d| d > 0),
                uri: text(&f["uri"]),
                sqid: opt_text(&f["sqid"]),
                bytes: int_of(&f["sizeInBytes"]).and_then(|b| u64::try_from(b).ok()),
            })
        })
        .collect())
}

// ------------------------------------------------------------------------------ the run

struct Run<'a> {
    ctx: Ctx<'a>,
    emit: &'a dyn Fn(CheckEvent),
    /// Pages per request, files' pages per request: lowered by a refusal as too complex.
    per_pages: usize,
    per_files: usize,
    no_data: u32,
    done: usize,
    failed: usize,
}

impl Run<'_> {
    fn page(&mut self, mod_id: i64, answer: PageAnswer) {
        self.done += 1;
        (self.emit)(CheckEvent::Page { mod_id, answer });
    }

    fn fail(&mut self, mod_id: i64, error: &str) {
        self.failed += 1;
        (self.emit)(CheckEvent::Failed {
            mod_id,
            error: error.to_string(),
        });
    }

    /// One request of pages; `None`: too complex. Without its list it says nothing: the run ends.
    fn look(&mut self, ids: &[i64]) -> Result<Option<Listed>, Stop> {
        match self.ctx.once("DxmodRecipePages", &[pages(ids)])? {
            Sent::Answer(a) => {
                let list = a.get("p").and_then(|v| listed(v, ids)).map_err(bad)?;
                Ok(Some(Listed {
                    error: a.nested.get("p").cloned(),
                    ..list
                }))
            }
            Sent::TooComplex => Ok(None),
            Sent::NoData { message, .. } => Err(bad(message)),
        }
    }

    /// One batch of `ids`; returns how many of them are settled (all, or none when its request of
    /// pages was too complex: the next batch is smaller).
    fn batch(&mut self, ids: &[i64]) -> Result<usize, Stop> {
        let Some(mut found) = self.look(ids)? else {
            if ids.len() > 1 {
                self.per_pages = ids.len().div_ceil(2);
                return Ok(0);
            }
            self.fail(ids[0], TOO_COMPLEX);
            return Ok(1);
        };
        // Counted but not listed: a list cut short, or pages not shown to this account. A look at
        // the missing ones alone tells: it lists some of them, or none.
        let mut why = found.error.take();
        let missing: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|id| !found.pages.contains_key(id))
            .collect();
        if why.is_none() && found.counts_more && !missing.is_empty() {
            let second = self.look(&missing)?.unwrap_or_else(|| Listed {
                error: Some(TOO_COMPLEX.into()),
                ..Listed::default()
            });
            let cut = second.counts_more && !second.pages.is_empty();
            why = second.error.or_else(|| cut.then(|| PARTIAL.into()));
            found.pages.extend(second.pages);
        }
        let mut info: HashMap<i64, PageInfo> = HashMap::new();
        let mut queue: VecDeque<i64> = VecDeque::new();
        for &id in ids {
            match found.pages.remove(&id) {
                Some(Ok(p)) if p.is_published() => {
                    queue.push_back(id);
                    info.insert(id, p);
                }
                Some(Ok(p)) => self.page(
                    id,
                    PageAnswer {
                        page: Some(p),
                        files: Vec::new(),
                    },
                ),
                Some(Err(e)) => self.fail(id, &e),
                None => match &why {
                    Some(e) => self.fail(id, e),
                    None => self.page(
                        id,
                        PageAnswer {
                            page: None,
                            files: Vec::new(),
                        },
                    ),
                },
            }
        }
        while !queue.is_empty() {
            let part: Vec<i64> = queue.iter().take(self.per_files).copied().collect();
            let aliases: Vec<Alias> = part.iter().map(|&id| files(id)).collect();
            let answered = match self.ctx.once("DxmodRecipeFiles", &aliases)? {
                Sent::Answer(a) => a,
                Sent::TooComplex if part.len() > 1 => {
                    self.per_files = part.len().div_ceil(2);
                    continue;
                }
                Sent::TooComplex => {
                    queue.pop_front();
                    self.fail(part[0], TOO_COMPLEX);
                    continue;
                }
                Sent::NoData { aliases, message } => {
                    self.no_data += 1;
                    let named: Vec<(i64, &str)> = part
                        .iter()
                        .filter_map(|&id| {
                            let key = format!("f{id}");
                            let (_, m) = aliases.iter().find(|(a, _)| *a == key)?;
                            Some((id, m.as_str()))
                        })
                        .collect();
                    if named.is_empty() || self.no_data > MAX_NO_DATA {
                        return Err(bad(message));
                    }
                    queue.retain(|id| !named.iter().any(|(n, _)| n == id));
                    for (id, m) in named {
                        self.fail(id, m);
                    }
                    continue;
                }
            };
            for id in part {
                queue.pop_front();
                let key = format!("f{id}");
                let list = match answered.nested.get(&key) {
                    Some(e) => Err(e.clone()),
                    None => answered.get(&key).and_then(files_of),
                };
                match list {
                    Ok(files) => self.page(
                        id,
                        PageAnswer {
                            page: info.remove(&id),
                            files,
                        },
                    ),
                    Err(e) => self.fail(id, &e),
                }
            }
        }
        Ok(ids.len())
    }
}

/// An unreadable answer ends a run.
fn bad(message: String) -> Stop {
    Stop::Error(NexusError::BadResponse(message))
}

/// Asks about `ids` (each once, in this order) within `max_requests`; every answer goes to `on` as
/// soon as it is there.
pub fn run(
    src: &dyn GraphQlSource,
    ids: &[i64],
    max_requests: u32,
    cancel: &AtomicBool,
    on: &mut dyn FnMut(CheckEvent),
) -> CheckEnd {
    let mut seen = HashSet::new();
    let ids: Vec<i64> = ids.iter().copied().filter(|&i| i > 0 && seen.insert(i)).collect();
    let on = RefCell::new(on);
    let emit = |e: CheckEvent| (on.borrow_mut())(e);
    let mut forward = |e: SearchEvent| {
        if let SearchEvent::Request { requests } = e {
            emit(CheckEvent::Request { requests });
        }
    };
    let mut r = Run {
        ctx: Ctx {
            src,
            cancel,
            max: max_requests,
            requests: 0,
            on: &mut forward,
            what: "список файлов",
        },
        emit: &emit,
        per_pages: PAGE_MAX,
        per_files: files_per_request(),
        no_data: 0,
        done: 0,
        failed: 0,
    };
    let mut stopped = None;
    let mut at = 0;
    while at < ids.len() {
        let n = batch(ids.len() - at, r.ctx.left(), r.per_pages, r.per_files);
        if n == 0 {
            stopped = Some(if cancel.load(Ordering::SeqCst) {
                Stop::Cancelled
            } else {
                Stop::Budget
            });
            break;
        }
        match r.batch(&ids[at..at + n]) {
            Ok(settled) => at += settled,
            Err(s) => {
                stopped = Some(s);
                break;
            }
        }
        emit(CheckEvent::Batch);
    }
    CheckEnd {
        requests: r.ctx.requests,
        done: r.done,
        failed: r.failed,
        stopped,
    }
}

#[cfg(test)]
mod tests;
