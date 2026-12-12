//! «Докачать недостающее» (design: `docs\notes\install-helper-autofetch.md`; the owner's
//! request 19.11.2026): `planFetchMissing` says what this archive (with the current FOMOD choice)
//! needs that the build lacks, where the right file is and how it can be fetched. It is
//! read-only: the UI runs the chain itself (enable → download → install each requirement, then
//! the mod) with the existing calls.
//!
//! - **Items:** missing or disabled hard requirements of the analysis (masters, SKSE, Address
//!   Library, frameworks from scripts / content), README requirement lines that are surely
//!   missing (a framework, a starter-pack mod, a plugin; a name DXMod cannot place is not) or
//!   disabled, and the requirements of the archive's own Nexus page (API v2, archives with a
//!   `.meta` only, the «nexusLookups» setting). Optional ones (README «Optional», optional
//!   integrations, plugins the scripts test at run time, Nexus requirements the author calls
//!   optional) are listed unticked and only when they can be downloaded from Nexus.
//! - **Disabled** with a known disabled provider mod → `enable` (its `ModRow.id`).
//! - **Where the file comes from**, most reliable first: the starter pack's file id for the
//!   detected runtime (exact), the `frameworks.json` Nexus page, the Nexus page's own
//!   requirement, a nexusmods.com link in the README line. For the last three the mod's files
//!   list is read (one request per mod, cached): main files narrowed to the runtime by their
//!   names (an explicit game version decides; AE / 1.6.x / SE / VR / GOG); exactly one →
//!   `download-install`, several or only near ones → `choose-file` (DXMod never guesses).
//! - **Manual:** no Nexus source (a master without a known provider, a mod outside Nexus), no
//!   connected account for a files list, or Nexus did not answer: `url` is the official page
//!   outside Nexus from the table's sources (LoversLab for OSL Aroused; a pending entry of the
//!   table may give a page, never a download), the Nexus page, or null. A README-only line
//!   without a Nexus page gives no item (the README hint asks the owner to check it).
//! - **`blocked`:** the install guards' own texts (game / tool running, MO2, try-on, a hunt, a
//!   restore, «Склад», an extraction), or «no connection» when a download item needs Nexus.
//! - **Nexus look-ups** (shared with the `nexus` hint): API v2 requirements cached 4 hours,
//!   files lists 30 minutes, «not found» answers 10 minutes; nothing when the rate limit is
//!   low. The key never leaves `doryx-nexus`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use doryx_core::text::fold_case;
use doryx_insight::ReqStatus;
use doryx_insight::data::{self, Framework};
use doryx_insight::names::{self, Matcher};
use doryx_insight::readme::{Category, Doc};
use doryx_nexus::{ModRequirement, NexusError, NexusFile};
use serde::Serialize;

use super::hints::{self, Contents, Input};
use super::Prepared;
use crate::error::AppResult;
use crate::nexus::AccountCheck;
use crate::starter::{Manifest, PackMod, UNKNOWN_RUNTIME};
use crate::state::{Core, lock};

/// API v2 requirements of a mod page are kept this long (Vortex: 4 hours).
const REQS_TTL: Duration = Duration::from_secs(4 * 3600);
/// A mod's files list is kept this long.
const FILES_TTL: Duration = Duration::from_secs(30 * 60);
/// «Not found» / «refused» answers are not asked again for this long.
const MISS_TTL: Duration = Duration::from_secs(10 * 60);

/// A cached answer: when, for how long, what.
type Cached<T> = (Instant, Duration, T);
/// A files list, or why Nexus refused it.
type FilesAnswer = Result<Arc<Vec<NexusFile>>, NexusError>;

/// Nexus answers in memory (public data only).
#[derive(Default)]
pub(crate) struct NexusCache {
    pub(crate) reqs: Mutex<HashMap<i64, Cached<Arc<Vec<ModRequirement>>>>>,
    pub(crate) files: Mutex<HashMap<i64, Cached<FilesAnswer>>>,
}

// ------------------------------------------------------------------------- contract types

/// `FetchAction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FetchAction {
    DownloadInstall,
    Enable,
    ChooseFile,
    Manual,
}

/// `FetchSource`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FetchSource {
    StarterPack,
    Frameworks,
    NexusRequirements,
    ReadmeLink,
}

/// `FetchPlanItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchPlanItem {
    pub requirement_id: String,
    pub name: String,
    pub action: FetchAction,
    pub source: Option<FetchSource>,
    pub optional: bool,
    pub selected: bool,
    pub mod_id: Option<i64>,
    pub mod_name: Option<String>,
    pub file: Option<NexusFile>,
    pub files: Vec<NexusFile>,
    pub enable_mod_id: Option<u32>,
    pub reason: String,
    pub url: Option<String>,
}

/// `FetchPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchPlan {
    pub archive: String,
    pub session: Option<String>,
    pub items: Vec<FetchPlanItem>,
    /// `premium` / `free` / `none` (no key, a key Nexus refuses, or Nexus unreachable before
    /// the account was ever known; unreachable after that keeps the last known account).
    pub account: &'static str,
    pub total_bytes: u64,
    pub blocked: Option<String>,
}

// ----------------------------------------------------------------------------- the needs

/// Something the archive needs that the build lacks, before its source is looked up.
#[derive(Debug, Clone, Default)]
pub(crate) struct Need {
    /// `FetchPlanItem.requirementId`: `Requirement.id`, `readme:<name>`, `nexus:<id>`,
    /// `soft:<plugin>`.
    pub id: String,
    pub name: String,
    pub optional: bool,
    /// Missing or disabled.
    pub status: Option<ReqStatus>,
    /// The mod folder that has it (disabled).
    pub provider: Option<String>,
    /// The checked framework of the table it is.
    pub framework: Option<String>,
    /// A plugin it is (a master, a plugin the scripts test).
    pub plugin: Option<String>,
    /// A Nexus mod id from the archive's Nexus page or a README link.
    pub nexus_id: Option<i64>,
    pub nexus_name: Option<String>,
    pub nexus_from: Option<FetchSource>,
    /// The page of an external Nexus requirement.
    pub external_url: Option<String>,
    /// Names to look up in the table (a README line's alternatives).
    pub names: Vec<String>,
}

/// The Nexus mod id of a `nexusmods.com/skyrimspecialedition/mods/<id>` link in `text`.
fn nexus_link(text: &str) -> Option<i64> {
    let l = text.to_lowercase();
    let i = l.find("nexusmods.com/skyrimspecialedition/mods/")?;
    let rest = &l[i + "nexusmods.com/skyrimspecialedition/mods/".len()..];
    rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok().filter(|&n| n > 0)
}

/// The needs of an archive: hard requirements of the analysis, README lines, plugins its scripts
/// test (optional) and the archive's Nexus page.
pub(crate) fn gather_needs(input: &Input, docs: &[Doc], contents: Option<&Contents>, nexus: Option<&[ModRequirement]>, matcher: &Matcher) -> Vec<Need> {
    let mut out: Vec<Need> = Vec::new();
    // 1. The analysis (with the FOMOD choices so far).
    for r in &input.requirements {
        let status = match r.status {
            ReqStatus::Missing | ReqStatus::Disabled => r.status,
            _ => continue,
        };
        out.push(Need {
            id: r.id.clone(),
            name: r.name.clone(),
            optional: r.severity == doryx_insight::Severity::Optional,
            status: Some(status),
            provider: r.provider.clone(),
            framework: data::framework(&r.id).map(|f| f.id.clone()),
            plugin: r.id.strip_prefix("master:").map(str::to_string),
            names: vec![r.name.clone()],
            ..Need::default()
        });
    }
    let known = |out: &[Need], fw: Option<&str>, name: &str| {
        let core = names::item_core(name).to_lowercase();
        out.iter().any(|n| {
            fw.is_some_and(|f| n.framework.as_deref() == Some(f) || n.id == f)
                || names::item_core(&n.name).to_lowercase() == core
                || n.names.iter().any(|x| names::item_core(x).to_lowercase() == core)
        })
    };
    // 2. README requirement lines (hard) and optional lines.
    for d in docs {
        for (cat, optional) in [(Category::Requirements, false), (Category::Optional, true)] {
            for s in d.of(cat) {
                for i in &s.items {
                    let status = match i.matched.status {
                        ReqStatus::Missing => ReqStatus::Missing,
                        ReqStatus::Disabled if !optional => ReqStatus::Disabled,
                        _ => continue,
                    };
                    let core = names::item_core(&i.text);
                    if core.trim().is_empty() || known(&out, i.framework.as_deref(), &core) {
                        continue;
                    }
                    // Its page: a nexusmods.com link in the line, else the known (starter-pack) mod
                    // it matched.
                    let page = nexus_link(&i.text).map(|id| (id, FetchSource::ReadmeLink)).or_else(|| i.nexus_id.map(|id| (id, FetchSource::StarterPack)));
                    out.push(Need {
                        id: format!("readme:{}", core.to_lowercase()),
                        name: core.clone(),
                        optional,
                        status: Some(status),
                        provider: i.matched.mod_name.clone().filter(|_| status == ReqStatus::Disabled),
                        framework: i.framework.clone(),
                        nexus_id: page.map(|p| p.0),
                        nexus_from: page.map(|p| p.1),
                        names: if i.alternatives.is_empty() { vec![core] } else { i.alternatives.clone() },
                        ..Need::default()
                    });
                }
            }
        }
    }
    // 3. Plugins the scripts test at run time (`Game.GetModByName`): optional integrations.
    if let Some(c) = contents {
        let own: HashSet<String> = input
            .plan
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .filter(|p| !p.dest.contains(['/', '\\']))
            .map(|p| p.dest.to_lowercase())
            .collect();
        let mut seen = HashSet::new();
        for l in c.scripts.iter().flat_map(|s| s.literals.iter()) {
            let t = l.trim();
            let low = t.to_lowercase();
            if !doryx_insight::plugin::is_plugin_name(t) || t.contains(['/', '\\']) || t.len() > 80 || own.contains(&low) {
                continue;
            }
            if doryx_insight::plugin::BASE_MASTERS.contains(&low.as_str()) || !seen.insert(low.clone()) {
                continue;
            }
            if !matches!(matcher.build.plugin(t), doryx_insight::buildview::Presence::Missing) {
                continue;
            }
            let fw = data::frameworks().iter().find(|f| f.provided_by.data.iter().any(|d| d.eq_ignore_ascii_case(t)));
            if known(&out, fw.map(|f| f.id.as_str()), t) {
                continue;
            }
            out.push(Need {
                id: format!("soft:{low}"),
                name: fw.map_or_else(|| t.to_string(), |f| f.name.clone()),
                optional: true,
                status: Some(ReqStatus::Missing),
                framework: fw.map(|f| f.id.clone()),
                plugin: Some(t.to_string()),
                names: vec![t.to_string()],
                ..Need::default()
            });
        }
    }
    // 4. The archive's Nexus page.
    for r in nexus.unwrap_or(&[]) {
        let Some(m) = hints::nexus_requirement_state(r, matcher) else { continue };
        let status = match m.status {
            ReqStatus::Missing | ReqStatus::Disabled => m.status,
            _ => continue,
        };
        let id = r.mod_id.filter(|_| !r.external);
        // The same mod already planned (its framework's page, a README link): only the page id is
        // added where it was unknown.
        let fw_of = |n: &Need| n.framework.as_deref().and_then(data::framework).and_then(Framework::nexus_mod_id);
        if let Some(n) = out.iter_mut().find(|n| {
            id.is_some_and(|i| n.nexus_id == Some(i) || fw_of(n) == Some(i))
                || (!r.mod_name.is_empty() && names::item_core(&n.name).eq_ignore_ascii_case(&names::item_core(&r.mod_name)))
        }) {
            if n.nexus_id.is_none() && fw_of(n).is_none() && id.is_some() {
                n.nexus_id = id;
                n.nexus_from = Some(FetchSource::NexusRequirements);
                n.nexus_name = Some(r.mod_name.clone()).filter(|s| !s.is_empty());
            }
            continue;
        }
        let name = if r.mod_name.trim().is_empty() { format!("мод {}", r.mod_id.unwrap_or(0)) } else { r.mod_name.clone() };
        out.push(Need {
            id: match id {
                Some(i) => format!("nexus:{i}"),
                None => format!("nexus:{}", names::item_core(&name).to_lowercase()),
            },
            name: name.clone(),
            optional: hints::nexus_optional(r),
            status: Some(status),
            provider: m.mod_name.clone().filter(|_| status == ReqStatus::Disabled),
            framework: m.framework.clone(),
            nexus_id: id,
            nexus_name: Some(name.clone()),
            nexus_from: id.map(|_| FetchSource::NexusRequirements),
            external_url: r.url.clone().filter(|_| r.external),
            names: vec![name],
            ..Need::default()
        });
    }
    out
}

// ------------------------------------------------------------------------ choosing a file

/// How a file's words speak of the game runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// Names only another runtime (another version line, VR, another store).
    Against,
    /// Names something near this runtime but not it for sure (another build of the same line,
    /// `1.6.640+`, AE together with a 1.5 number): never chosen without the owner.
    Unsure,
    /// Names no runtime.
    Neutral,
    /// Names this runtime (its exact version, or its line — AE / `1.6.x` on 1.6+, SE on 1.5.97,
    /// GOG on GOG) and nothing else.
    Names,
}

/// A game version in a file name: `1.6.1170` → (6, Some(1170), false), `1.6.x` / `1.6` →
/// (6, None, false), `1.6.640+` → (6, Some(640), true) («and later»). Only Skyrim's 1.5 / 1.6 /
/// 1.7 lines and build numbers Skyrim had (1.5.3–1.5.97, 1.6.317 and later), so a mod's own
/// `1.5.2` or `1.6.3` is not taken for the game.
fn game_version(token: &str) -> Option<(u64, Option<u64>, bool)> {
    let plus = token.ends_with('+');
    let mut parts = token.trim_end_matches('+').split('.');
    if parts.next()? != "1" {
        return None;
    }
    let minor: u64 = parts.next()?.parse().ok()?;
    let patch: Option<u64> = match parts.next() {
        None | Some("x" | "*") => None,
        Some(p) => Some(p.parse().ok()?),
    };
    // `1.6.1170.0` is still the game; anything longer is not.
    if parts.next().is_some_and(|p| p != "0") || parts.next().is_some() {
        return None;
    }
    let plausible = match (minor, patch) {
        (5, Some(p)) => (3..=97).contains(&p),
        (6, Some(p)) => p >= 317,
        _ => true,
    };
    ((5..=7).contains(&minor) && plausible).then_some((minor, patch, plus))
}

/// What one mark of a file name says about the runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Claim {
    /// This exact version.
    Exact,
    /// This version line (AE on 1.6+, `1.6.x` on 1.6.1170, SE on 1.5.97, GOG on GOG).
    Line,
    /// Near this runtime, not it for sure.
    Close,
    /// Another runtime.
    Other,
}

/// How `text` (a file's name) fits runtime `rt` (a starter-pack runtime key). An explicit
/// version decides: another line (`1.6.1170` on 1.7.104, `1.5.97` on 1.6.1170 and back) is
/// against, another build of the same line is unsure. «AE» / «Anniversary» speak of 1.6 and
/// later only when no 1.6+ number says which; «SE» speaks of 1.5.97 only without any number
/// or AE word.
fn runtime_fit(text: &str, rt: &str) -> Fit {
    let l = text.to_lowercase();
    let tokens: Vec<&str> = l.split(|c: char| !(c.is_alphanumeric() || c == '.' || c == '+' || c == '*')).map(|t| t.trim_matches('.')).filter(|t| !t.is_empty()).collect();
    let has = |w: &str| tokens.contains(&w);
    if has("vr") {
        return Fit::Against;
    }
    let gog_rt = rt.starts_with("gog-");
    let Some([_, minor, patch]) = crate::starter::version_triplet(rt.trim_start_matches("gog-")) else { return Fit::Neutral };
    if has("gog") && !gog_rt {
        return Fit::Against;
    }
    let versions: Vec<(u64, Option<u64>, bool)> = tokens.iter().filter_map(|t| game_version(t)).collect();
    let mut claims: Vec<Claim> = versions
        .iter()
        .map(|&(m, p, plus)| match p {
            Some(p) if m == minor && p == patch => Claim::Exact,
            None if m == minor => Claim::Line,
            // «1.6.640+», «1.6+» on a later game: it may cover this one, it may not.
            _ if plus && (m, p.unwrap_or(0)) <= (minor, patch) => Claim::Close,
            Some(_) if m == minor => Claim::Close,
            _ => Claim::Other,
        })
        .collect();
    let ae = has("ae") || has("anniversary");
    if ae && !versions.iter().any(|v| v.0 >= 6) {
        claims.push(if minor >= 6 { Claim::Line } else { Claim::Other });
    }
    if minor == 5 && has("se") && !ae && versions.is_empty() {
        claims.push(Claim::Line);
    }
    if gog_rt && has("gog") {
        claims.push(Claim::Line);
    }
    if claims.contains(&Claim::Exact) {
        return Fit::Names;
    }
    let (line, close, other) = (claims.contains(&Claim::Line), claims.contains(&Claim::Close), claims.contains(&Claim::Other));
    match (line, close, other) {
        (_, true, _) | (true, false, true) => Fit::Unsure,
        (true, false, false) => Fit::Names,
        (false, false, true) => Fit::Against,
        (false, false, false) => Fit::Neutral,
    }
}

/// The file of a mod for the runtime, or the candidates to choose from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Choice {
    One(NexusFile, String),
    Several(Vec<NexusFile>, String),
    Nothing(String),
}

/// Main files narrowed to the runtime by their names (then their descriptions, where a mention
/// of another version is never a clear mark): exactly one naming the runtime → that file; one
/// with no mark when every other main file is clearly for another runtime → that file, said so;
/// otherwise the owner chooses among the files that may fit (all main files when none does).
pub(crate) fn choose_file(files: &[NexusFile], rt: &str) -> Choice {
    let label = crate::starter::runtime_label(rt);
    let mut mains: Vec<&NexusFile> = files.iter().filter(|f| f.category == "main").collect();
    if mains.is_empty() {
        mains = files.iter().filter(|f| matches!(f.category.as_str(), "update" | "optional" | "misc" | "other")).collect();
    }
    let all = |v: &[&NexusFile]| v.iter().map(|f| (*f).clone()).collect::<Vec<NexusFile>>();
    let mains_count = |n: usize| crate::ru::count(n, ["основной файл", "основных файла", "основных файлов"]);
    match mains.as_slice() {
        [] => return Choice::Nothing("На Nexus у этого мода нет файлов для скачивания (только старые или в архиве).".into()),
        [one] if rt == UNKNOWN_RUNTIME => return Choice::One((*one).clone(), format!("Единственный основной файл мода на Nexus: «{}».", one.name)),
        many if rt == UNKNOWN_RUNTIME => {
            return Choice::Several(all(many), format!("На Nexus {} — выберите нужный для {label} (DXMod не угадывает).", mains_count(many.len())));
        }
        _ => {}
    }
    let by_name: Vec<Fit> = mains.iter().map(|f| runtime_fit(&format!("{} {}", f.name, f.file_name), rt)).collect();
    let fits: Vec<Fit> = if by_name.iter().all(|f| *f == Fit::Neutral) {
        mains
            .iter()
            .map(|f| match runtime_fit(&f.description, rt) {
                Fit::Against => Fit::Unsure,
                x => x,
            })
            .collect()
    } else {
        by_name
    };
    let of = |want: &[Fit]| -> Vec<&NexusFile> { mains.iter().zip(&fits).filter(|(_, f)| want.contains(f)).map(|(m, _)| *m).collect() };
    match of(&[Fit::Names]).as_slice() {
        [] => {}
        [one] => return Choice::One((*one).clone(), format!("Основной файл на Nexus для вашей игры {label}: «{}».", one.name)),
        many => {
            return Choice::Several(all(many), format!("На Nexus для {label} подписаны {} — выберите нужный (DXMod не угадывает).", mains_count(many.len())));
        }
    }
    let (neutral, unsure) = (of(&[Fit::Neutral]), of(&[Fit::Unsure]));
    let fitting = of(&[Fit::Neutral, Fit::Unsure]);
    // Clearly for another runtime: another version line, VR, another store (by their names).
    let others = mains.len() - fitting.len();
    if fitting.is_empty() {
        return Choice::Several(all(&mains), format!("Ни один основной файл на Nexus не подписан для вашей игры {label} — выберите файл сами."));
    }
    if let ([one], []) = (neutral.as_slice(), unsure.as_slice()) {
        return Choice::One(
            (*one).clone(),
            if others == 0 {
                format!("Единственный основной файл мода на Nexus: «{}».", one.name)
            } else {
                format!("Единственный основной файл без пометки другой версии игры: «{}». Остальные основные файлы на Nexus — для других версий, не для {label}.", one.name)
            },
        );
    }
    let hidden = if others > 0 { " Файлы для других версий игры не показаны." } else { "" };
    let why = if unsure.is_empty() {
        format!("На Nexus подходят {} — выберите нужный для {label} (DXMod не угадывает).{hidden}", mains_count(fitting.len()))
    } else {
        format!(
            "Ни один основной файл на Nexus не подписан точно для вашей игры {label}: {} — проверьте, для какой версии каждый, и выберите сами (DXMod не угадывает).{hidden}",
            mains_count(fitting.len())
        )
    };
    Choice::Several(all(&fitting), why)
}

// ------------------------------------------------------------------------- resolving needs

/// What DXMod can ask Nexus now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Access {
    /// A key that works: files lists can be asked.
    Usable,
    /// No key stored: «Nexus не подключён».
    NoKey,
    /// Nexus could not be reached (no connection, no answer in time, a server error).
    Offline,
    /// Nexus answered the key check with an error (a refused key, a limit; its text).
    Refused(String),
}

/// What resolving needs looks at.
pub(crate) struct ResolveEnv<'a> {
    /// Starter-pack runtime key of the build (`1.6.1170`, `unknown`).
    pub rt: &'a str,
    pub manifest: &'a Manifest,
    /// Whether files lists can be asked, and why not.
    pub access: Access,
    /// A mod's files list (cached, or one request).
    pub files: &'a dyn Fn(i64) -> Result<Arc<Vec<NexusFile>>, NexusError>,
    /// The pack's file already known (memory or the starter files cache): no request.
    pub known_file: &'a dyn Fn(i64, i64) -> Option<NexusFile>,
    /// A mod folder → (its `ModRow.id`, enabled).
    pub mod_row: &'a dyn Fn(&str) -> Option<(u32, bool)>,
}

/// The pack entry of a Nexus mod usable on `rt`, with its file ids there.
fn pack_entry<'m>(m: &'m Manifest, rt: &str, mod_id: i64) -> Option<(&'m PackMod, Vec<i64>)> {
    if rt == UNKNOWN_RUNTIME {
        return None;
    }
    m.mods.iter().find_map(|pm| {
        if pm.entry.nexus_mod_id != Some(mod_id) || !pm.verified || pm.applies_to.as_ref().is_some_and(|a| !a.iter().any(|x| x == rt)) {
            return None;
        }
        if matches!(pm.availability.get(rt).map(String::as_str), Some("unavailable" | "not-needed")) {
            return None;
        }
        let ids = pm.file_ids.get(rt).filter(|v| !v.is_empty())?;
        Some((pm, ids.clone()))
    })
}

/// The checked framework of a need: its own, a master / tested plugin's provider, or by name.
fn need_framework(n: &Need) -> Option<&'static Framework> {
    if let Some(f) = n.framework.as_deref().and_then(data::framework) {
        return Some(f);
    }
    if let Some(p) = &n.plugin
        && let Some(f) = data::frameworks().iter().find(|f| f.provided_by.data.iter().any(|d| d.eq_ignore_ascii_case(p)))
    {
        return Some(f);
    }
    n.names.iter().chain(std::iter::once(&n.name)).find_map(|x| names::framework_named(x, data::frameworks()))
}

/// The official page outside Nexus for a need (pending entries of the table count: a page to
/// open, never a download).
fn official_page(n: &Need) -> Option<String> {
    let all = data::frameworks_including_pending();
    let by_id = n.framework.as_deref().and_then(|id| all.iter().find(|f| f.id == id));
    by_id
        .or_else(|| n.names.iter().chain(std::iter::once(&n.name)).find_map(|x| names::framework_named(x, all)))
        .and_then(Framework::official_page)
        .map(str::to_string)
}

fn item(n: &Need, action: FetchAction, reason: String) -> FetchPlanItem {
    FetchPlanItem {
        requirement_id: n.id.clone(),
        name: n.name.clone(),
        action,
        source: None,
        optional: n.optional,
        selected: !n.optional,
        mod_id: None,
        mod_name: None,
        file: None,
        files: Vec::new(),
        enable_mod_id: None,
        reason,
        url: None,
    }
}

/// One need → one plan item (`None`: an optional need DXMod cannot download). `offline` is set
/// when Nexus could not be reached.
pub(crate) fn resolve_need(n: &Need, env: &ResolveEnv, offline: &mut bool) -> Option<FetchPlanItem> {
    let label = crate::starter::runtime_label(env.rt);
    // Disabled: enable the mod that has it.
    if n.status == Some(ReqStatus::Disabled) {
        if n.optional {
            return None;
        }
        return Some(match n.provider.as_deref().and_then(|p| (env.mod_row)(p).map(|r| (p, r))) {
            Some((p, (id, false))) => {
                let mut it = item(n, FetchAction::Enable, format!("«{}» уже есть в сборке (мод «{p}»), но выключен — DXMod его включит.", n.name));
                it.enable_mod_id = Some(id);
                it.mod_name = Some(p.to_string());
                it
            }
            Some((p, (_, true))) => item(
                n,
                FetchAction::Manual,
                format!("Мод «{p}» включён, но нужный плагин не отмечен в списке плагинов — отметьте его во вкладке «Плагины»."),
            ),
            None => item(n, FetchAction::Manual, format!("«{}» есть в сборке, но выключен; DXMod не нашёл, какой мод его даёт — включите его сами.", n.name)),
        });
    }
    let fw = need_framework(n);
    let fw_id = fw.and_then(Framework::nexus_mod_id);
    // 1. The starter pack's exact file for this runtime.
    for mod_id in fw_id.into_iter().chain(n.nexus_id) {
        let Some((pm, ids)) = pack_entry(env.manifest, env.rt, mod_id) else { continue };
        let fid = ids[0];
        // `pickFile`: the file's name and version on Nexus, then the pack's notes in brackets.
        let hint = pm
            .pick_file
            .get(env.rt)
            .map(|p| p.split(" (").next().unwrap_or(p).trim().to_string())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| pm.entry.name.clone());
        let file = (env.known_file)(mod_id, fid)
            .or_else(|| {
                (env.access == Access::Usable)
                    .then(|| match (env.files)(mod_id) {
                        Ok(list) => list.iter().find(|f| f.file_id == fid).cloned(),
                        Err(e) => {
                            *offline |= e.is_network();
                            None
                        }
                    })
                    .flatten()
            })
            .unwrap_or_else(|| NexusFile {
                file_id: fid,
                name: hint.clone(),
                version: None,
                category: "main".into(),
                size_bytes: None,
                uploaded_at: None,
                description: hint.clone(),
                file_name: String::new(),
                is_primary: false,
            });
        let more = if ids.len() > 1 {
            format!(
                " Набор ставит ещё {} этого мода — {} можно взять на его странице Nexus.",
                crate::ru::count(ids.len() - 1, ["файл", "файла", "файлов"]),
                if ids.len() == 2 { "его" } else { "их" }
            )
        } else {
            String::new()
        };
        let mut it = item(n, FetchAction::DownloadInstall, format!("Файл из стартового набора DXMod для вашей игры {label}: «{hint}».{more}"));
        it.source = Some(FetchSource::StarterPack);
        it.mod_id = Some(mod_id);
        it.mod_name = Some(pm.entry.name.clone());
        it.file = Some(file);
        it.url = Some(doryx_nexus::mod_page_url(mod_id, true));
        return Some(it);
    }
    // 2-4. A Nexus page: the table, the archive's Nexus page, a README link.
    let page = match (fw_id, n.nexus_id) {
        (Some(id), _) => Some((id, FetchSource::Frameworks, fw.map(|f| f.name.clone()))),
        (None, Some(id)) => Some((id, n.nexus_from.unwrap_or(FetchSource::NexusRequirements), n.nexus_name.clone())),
        _ => None,
    };
    let Some((mod_id, source, mod_name)) = page else {
        // Only README lines say it, and DXMod knows no Nexus page for it: the README hint already
        // asks to check it, a «find it yourself» here could be wrong (another name in the build).
        if n.optional || n.id.starts_with("readme:") {
            return None;
        }
        let url = official_page(n).or_else(|| n.external_url.clone());
        let what = match (&n.plugin, n.id.starts_with("master:")) {
            (Some(p), true) => format!("Мастер-плагин «{p}» не принадлежит ни одному известному DXMod моду с Nexus"),
            _ => format!("DXMod не знает, где взять «{}» на Nexus", n.name),
        };
        let tail = match &url {
            Some(u) if u.contains("loverslab.com") => " Откройте официальную страницу (LoversLab), скачайте и установите его сами.",
            Some(_) => " Откройте официальную страницу, скачайте и установите его сами.",
            None => " Найдите и установите его сами.",
        };
        let mut it = item(n, FetchAction::Manual, format!("{what}.{tail}"));
        it.url = url;
        return Some(it);
    };
    let nexus_page = doryx_nexus::mod_page_url(mod_id, true);
    let manual = |reason: String| {
        let mut it = item(n, FetchAction::Manual, reason);
        it.mod_id = Some(mod_id);
        it.mod_name = mod_name.clone();
        it.url = Some(nexus_page.clone());
        it
    };
    let why_not = match &env.access {
        Access::Usable => None,
        Access::NoKey => Some(format!(
            "Мод есть на Nexus (id {mod_id}), но Nexus не подключён: DXMod не может выбрать файл. Подключите Nexus в Настройках или скачайте файл для {label} со страницы мода сами."
        )),
        Access::Offline => {
            *offline = true;
            Some(format!(
                "{} Мод есть на Nexus (id {mod_id}): без связи DXMod не может выбрать файл — повторите позже или скачайте файл для {label} со страницы мода сами.",
                NexusError::Offline
            ))
        }
        Access::Refused(e) => Some(format!("Мод есть на Nexus (id {mod_id}), но Nexus сейчас не даёт список файлов: {e} Скачайте файл для {label} со страницы мода сами.")),
    };
    if let Some(why) = why_not {
        if n.optional {
            return None;
        }
        return Some(manual(why));
    }
    let list = match (env.files)(mod_id) {
        Ok(l) => l,
        Err(e) => {
            *offline |= e.is_network();
            if n.optional {
                return None;
            }
            return Some(manual(format!("Список файлов Nexus не получен: {e} Откройте страницу мода и скачайте файл сами.")));
        }
    };
    let pick = |mut it: FetchPlanItem| {
        it.source = Some(source);
        it.mod_id = Some(mod_id);
        it.mod_name = mod_name.clone();
        it.url = Some(nexus_page.clone());
        it
    };
    Some(match choose_file(&list, env.rt) {
        Choice::One(f, why) => {
            let mut it = item(n, FetchAction::DownloadInstall, why);
            it.file = Some(f);
            pick(it)
        }
        Choice::Several(files, why) => {
            let mut it = item(n, FetchAction::ChooseFile, why);
            it.files = files;
            pick(it)
        }
        Choice::Nothing(why) => {
            if n.optional {
                return None;
            }
            manual(why)
        }
    })
}


/// The plan of `needs`: required before optional; enabling first, then downloads in the
/// starter pack's install order (SKSE, Address Library…), then the rest; «manual» last.
pub(crate) fn resolve_needs(needs: &[Need], env: &ResolveEnv) -> (Vec<FetchPlanItem>, bool) {
    let mut offline = false;
    let mut items: Vec<FetchPlanItem> = needs.iter().filter_map(|n| resolve_need(n, env, &mut offline)).collect();
    let order: HashMap<i64, usize> = env
        .manifest
        .install_order
        .iter()
        .enumerate()
        .filter_map(|(i, id)| env.manifest.mods.iter().find(|m| &m.entry.id == id).and_then(|m| m.entry.nexus_mod_id).map(|n| (n, i)))
        .collect();
    let rank = |a: FetchAction| match a {
        FetchAction::Enable => 0,
        FetchAction::DownloadInstall | FetchAction::ChooseFile => 1,
        FetchAction::Manual => 2,
    };
    items.sort_by_key(|i| (i.optional, rank(i.action), i.mod_id.and_then(|m| order.get(&m).copied()).unwrap_or(usize::MAX)));
    (items, offline)
}

// ------------------------------------------------------------------------------ the core

impl Core {
    /// The archive's Nexus mod id when its page may be asked for requirements: the
    /// «nexusLookups» setting, a `.meta` naming a Skyrim SE mod, a stored key.
    pub(crate) fn nexus_lookup_id(&self, input: &Input) -> Option<i64> {
        if !self.get_install_helper_settings().nexus_lookups {
            return None;
        }
        let d = input.download.as_ref()?;
        let id = d.mod_id.filter(|&i| i > 0)?;
        if !crate::nexus::is_skyrim_se(d.game_name.as_deref()) {
            return None;
        }
        self.nexus_key_stored().then_some(id)
    }

    /// The cached requirements of a Nexus mod page (fresh only).
    pub(crate) fn cached_nexus_requirements(&self, mod_id: i64) -> Option<Arc<Vec<ModRequirement>>> {
        lock(&self.helper.nexus.reqs).get(&mod_id).filter(|(at, ttl, _)| at.elapsed() < *ttl).map(|(_, _, r)| r.clone())
    }

    /// The requirements of a Nexus mod page: cached, else one API v2 request. «Not found» is
    /// remembered as none for a while; network and key errors are not cached.
    pub(crate) fn nexus_requirements(&self, mod_id: i64) -> Result<Arc<Vec<ModRequirement>>, NexusError> {
        if let Some(r) = self.cached_nexus_requirements(mod_id) {
            return Ok(r);
        }
        let client = self.nexus_client_raw()?;
        if client.rate_limits().is_low() {
            return Err(NexusError::RateLimited(None));
        }
        let (got, ttl) = match client.mod_requirements(mod_id) {
            Ok(r) => (Arc::new(r), REQS_TTL),
            Err(NexusError::NotFound(_) | NexusError::Forbidden(_)) => (Arc::new(Vec::new()), MISS_TTL),
            Err(e) => return Err(e),
        };
        self.log(&format!("nexus: requirements of mod {mod_id}: {}", got.len()));
        lock(&self.helper.nexus.reqs).insert(mod_id, (Instant::now(), ttl, got.clone()));
        Ok(got)
    }

    /// The files of a Nexus mod: cached, else one request.
    pub(crate) fn nexus_files(&self, mod_id: i64) -> Result<Arc<Vec<NexusFile>>, NexusError> {
        if let Some((_, _, r)) = lock(&self.helper.nexus.files).get(&mod_id).filter(|(at, ttl, _)| at.elapsed() < *ttl) {
            return r.clone();
        }
        let client = self.nexus_client_raw()?;
        if client.rate_limits().is_low() {
            return Err(NexusError::RateLimited(None));
        }
        let (got, ttl) = match client.files_raw(mod_id) {
            Ok(files) => (Ok(Arc::new(files.iter().map(doryx_nexus::client::nexus_file).collect::<Vec<_>>())), FILES_TTL),
            Err(e @ (NexusError::NotFound(_) | NexusError::Forbidden(_))) => (Err(e), MISS_TTL),
            Err(e) => return Err(e),
        };
        lock(&self.helper.nexus.files).insert(mod_id, (Instant::now(), ttl, got.clone()));
        got
    }

    /// A pack file already known without a request: the files lists in memory, else the
    /// starter pack's files cache (`<data>\nexus\starter-files.json`).
    fn known_pack_file(&self, mod_id: i64, file_id: i64, disk: &crate::starter::FilesCache) -> Option<NexusFile> {
        if let Some((_, _, Ok(list))) = lock(&self.helper.nexus.files).get(&mod_id)
            && let Some(f) = list.iter().find(|f| f.file_id == file_id)
        {
            return Some(f.clone());
        }
        disk.file(mod_id, file_id).map(|c| NexusFile {
            file_id: c.file_id,
            name: c.name.clone(),
            version: c.version.clone(),
            category: c.category.clone(),
            size_bytes: c.size_bytes,
            uploaded_at: None,
            description: String::new(),
            file_name: String::new(),
            is_primary: false,
        })
    }

    /// Why nothing can be fetched now: the install guards' own texts.
    fn fetch_blocked(&self) -> Option<String> {
        self.ensure_not_busy()
            .and_then(|_| self.archives_writes_allowed())
            .and_then(|_| self.with_session(|s| Ok(s.instance.ensure_mo2_not_running()?)))
            .err()
            .map(|e| e.0)
    }

    /// `planFetchMissing`: what `archive` (with the FOMOD session's choices) needs that the build
    /// lacks and how to fetch it. Read-only.
    pub fn plan_fetch_missing(&self, archive: &str, fomod_session: Option<&str>) -> AppResult<FetchPlan> {
        self.wait_ready();
        let t0 = Instant::now();
        let facts = self.helper_facts()?;
        let runtime = self.helper_runtime();
        let Prepared { input, src, read_ok } = self.helper_input(archive, fomod_session, &facts)?;
        #[cfg(test)]
        let input = {
            let mut input = input;
            let pretend = lock(&self.helper.hooks).pretend_missing.clone();
            for r in input.requirements.iter_mut().filter(|r| pretend.contains(&r.id)) {
                r.status = ReqStatus::Missing;
                r.provider = None;
            }
            input
        };
        // README documents and scripts: read when cheap, else the last hints' documents.
        let contents = read_ok.then(|| hints::read_contents(src.get(), &input, runtime, &AtomicBool::new(false)));
        let docs: Vec<Doc> = match &contents {
            Some(c) => c.docs.clone(),
            None => match lock(&self.helper.last_docs).as_ref() {
                Some((a, d)) if *a == fold_case(&input.archive.display().to_string()) => d.clone(),
                _ => Vec::new(),
            },
        };
        // The account: a network or server error while checking the key is «no connection» (the
        // last known account kept), «not connected» only without a key.
        let (account, check) = self.nexus_account_check();
        let access = match check {
            AccountCheck::NoKey => Access::NoKey,
            AccountCheck::Usable => Access::Usable,
            AccountCheck::Offline { .. } => Access::Offline,
            AccountCheck::Refused => Access::Refused(account.error.clone().unwrap_or_default()),
        };
        let usable = access == Access::Usable;
        // The archive's Nexus page (cached, else one request).
        let nexus = match self.nexus_lookup_id(&input).filter(|_| usable) {
            Some(id) => match self.nexus_requirements(id) {
                Ok(r) => Some(r),
                Err(e) => {
                    self.log(&format!("fetch plan: Nexus requirements of mod {id} not read: {e}"));
                    None
                }
            },
            None => None,
        };
        let ctx = self.helper_ctx(facts.clone())?;
        let matcher = Matcher::new(&ctx.facts.refs, &ctx.build, &ctx.frameworks).with_known(hints::known_mods());
        let mut docs = docs;
        for d in &mut docs {
            d.match_items(&matcher);
        }
        let needs = gather_needs(&input, &docs, contents.as_ref(), nexus.as_deref().map(Vec::as_slice), &matcher);
        let manifest = Manifest::load();
        let rt = self.detected_runtime().map(|r| r.key).unwrap_or(UNKNOWN_RUNTIME);
        let disk = crate::starter::FilesCache::read(&self.files_cache_path());
        let rows: HashMap<String, (u32, bool)> = self
            .with_session(|s| {
                Ok(s.profile.mods.iter().filter_map(|m| s.ids.get(&m.name).map(|id| (fold_case(&m.name).into_owned(), (id, m.enabled)))).collect())
            })
            .unwrap_or_default();
        let files = |id: i64| self.nexus_files(id);
        let known = |m: i64, f: i64| self.known_pack_file(m, f, &disk);
        let row = |name: &str| rows.get(fold_case(name).as_ref()).copied();
        let env = ResolveEnv { rt, manifest: &manifest, access, files: &files, known_file: &known, mod_row: &row };
        let (items, offline) = resolve_needs(&needs, &env);
        let downloads = items.iter().any(|i| i.selected && matches!(i.action, FetchAction::DownloadInstall | FetchAction::ChooseFile));
        let blocked = self.fetch_blocked().or_else(|| ((offline || matches!(check, AccountCheck::Offline { .. })) && downloads).then(|| NexusError::Offline.to_string()));
        let total_bytes = items
            .iter()
            .filter(|i| i.selected && i.action == FetchAction::DownloadInstall)
            .filter_map(|i| i.file.as_ref().and_then(|f| f.size_bytes))
            .sum();
        let plan = FetchPlan {
            archive: input.archive.display().to_string(),
            session: input.session.clone(),
            items,
            account: match check {
                AccountCheck::NoKey | AccountCheck::Refused | AccountCheck::Offline { known: false } => "none",
                AccountCheck::Usable | AccountCheck::Offline { known: true } if account.is_premium => "premium",
                AccountCheck::Usable | AccountCheck::Offline { known: true } => "free",
            },
            total_bytes,
            blocked,
        };
        self.log(&format!(
            "fetch plan: {} in {:.0} ms: {} items ({} needs), account {}, runtime {rt}, blocked {}",
            plan.archive,
            t0.elapsed().as_secs_f64() * 1000.0,
            plan.items.len(),
            needs.len(),
            plan.account,
            plan.blocked.is_some()
        ));
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: i64, name: &str, category: &str) -> NexusFile {
        NexusFile {
            file_id: id,
            name: name.into(),
            version: Some("1.0".into()),
            category: category.into(),
            size_bytes: Some(1000),
            uploaded_at: None,
            description: String::new(),
            file_name: format!("{name}.7z"),
            is_primary: false,
        }
    }

    #[test]
    fn runtime_words_of_file_names() {
        let rt = "1.6.1170";
        assert_eq!(runtime_fit("PapyrusUtil AE SE - Scripting Utility Functions 4.6", rt), Fit::Names);
        assert_eq!(runtime_fit("SKSE64 2.2.6 for 1.6.1170", rt), Fit::Names);
        assert_eq!(runtime_fit("Foo SE 1.5.97", rt), Fit::Against);
        assert_eq!(runtime_fit("Foo VR", rt), Fit::Against);
        assert_eq!(runtime_fit("Foo GOG", rt), Fit::Against);
        assert_eq!(runtime_fit("Foo Main File", rt), Fit::Neutral);
        assert_eq!(runtime_fit("Foo SE", "1.5.97"), Fit::Names);
        assert_eq!(runtime_fit("Foo AE", "1.5.97"), Fit::Against);
        assert_eq!(runtime_fit("Foo GOG 1.6.1179", "gog-1.6.1179"), Fit::Names);
    }

    /// An explicit game version decides (review fixes 2): another version line is against,
    /// another build of the same line or «and later» is unsure, «AE» alone means 1.6 and later.
    #[test]
    fn explicit_versions_decide_on_every_runtime() {
        let cases: &[(&str, &[(&str, Fit)])] = &[
            (
                "1.7.104",
                &[
                    ("Foo AE 1.6.1170", Fit::Against),
                    ("Foo SE 1.5.97", Fit::Against),
                    ("Foo 1.6.x", Fit::Against),
                    ("Foo for 1.5.97 and 1.6.1170", Fit::Against),
                    ("Foo AE", Fit::Names),
                    ("Foo Anniversary Edition", Fit::Names),
                    ("Foo 1.7.104", Fit::Names),
                    ("Foo 1.7.x", Fit::Names),
                    ("Foo 1.6.640+", Fit::Unsure),
                    ("Foo AE 1.6+", Fit::Unsure),
                    // A mod's own version is not the game's.
                    ("Foo 1.6.3", Fit::Neutral),
                ],
            ),
            (
                "1.6.1170",
                &[
                    ("Foo AE 1.6.1170", Fit::Names),
                    ("Foo AE", Fit::Names),
                    ("Foo 1.6.x", Fit::Names),
                    ("Foo AE 1.6.640", Fit::Unsure),
                    ("Foo 1.6.640", Fit::Unsure),
                    ("Foo 1.6.640+", Fit::Unsure),
                    ("Foo AE SE 1.5.97", Fit::Unsure),
                    ("Foo 1.7.104", Fit::Against),
                    ("Foo AE 1.7+", Fit::Against),
                    ("Foo SE", Fit::Neutral),
                    ("Foo 1.5.2", Fit::Neutral),
                ],
            ),
            (
                "1.5.97",
                &[
                    ("Foo SE 1.5.97", Fit::Names),
                    ("Foo 1.5.97", Fit::Names),
                    ("Foo SE", Fit::Names),
                    ("Foo SE 1.5.39", Fit::Unsure),
                    ("Foo SE 1.6.1170", Fit::Against),
                    ("Foo AE 1.6.1170", Fit::Against),
                    ("Foo 1.6.640", Fit::Against),
                    ("PapyrusUtil AE SE", Fit::Against),
                ],
            ),
            (
                "gog-1.6.1179",
                &[
                    ("Foo GOG 1.6.1179", Fit::Names),
                    ("Foo GOG", Fit::Names),
                    ("Foo AE", Fit::Names),
                    ("Foo AE 1.6.1170", Fit::Unsure),
                    ("Foo GOG 1.6.659", Fit::Unsure),
                    ("Foo SE 1.5.97", Fit::Against),
                    ("Foo 1.7.104", Fit::Against),
                ],
            ),
        ];
        for (rt, files) in cases {
            for (name, want) in *files {
                assert_eq!(runtime_fit(name, rt), *want, "{name} on {rt}");
            }
        }
        // The supervisor's case: an AE 1.6.1170 file and an SE file on 1.7.104 — a choice of
        // both, never the 1.6 file «for your game».
        let files = vec![file(1, "Foo AE 1.6.1170", "main"), file(2, "Foo SE 1.5.97", "main")];
        match choose_file(&files, "1.7.104") {
            Choice::Several(v, why) => assert!(v.len() == 2 && why.contains("Ни один"), "{why}"),
            other => panic!("{other:?}"),
        }
        // GOG 1.6.1179: the Steam 1.6.1170 build is only near — the owner checks it.
        match choose_file(&files, "gog-1.6.1179") {
            Choice::Several(v, why) => assert!(v.len() == 1 && v[0].file_id == 1 && why.contains("не подписан точно"), "{why}"),
            other => panic!("{other:?}"),
        }
        // 1.6.1170 and 1.5.97: each its own file.
        assert!(matches!(choose_file(&files, "1.6.1170"), Choice::One(f, _) if f.file_id == 1));
        assert!(matches!(choose_file(&files, "1.5.97"), Choice::One(f, _) if f.file_id == 2));
    }

    #[test]
    fn one_file_or_a_choice_never_a_guess() {
        let rt = "1.6.1170";
        // AE and SE mains: the AE one.
        let files = vec![file(1, "Foo AE", "main"), file(2, "Foo SE 1.5.97", "main"), file(3, "Old", "old")];
        match choose_file(&files, rt) {
            Choice::One(f, why) => assert!(f.file_id == 1 && why.contains("1.6.1170"), "{why}"),
            other => panic!("{other:?}"),
        }
        // Two mains naming no runtime: the owner chooses.
        let files = vec![file(1, "Foo CBBE", "main"), file(2, "Foo 3BA", "main")];
        assert!(matches!(choose_file(&files, rt), Choice::Several(v, _) if v.len() == 2));
        // One main naming no runtime: that file.
        assert!(matches!(choose_file(&[file(7, "Foo", "main"), file(8, "Patch", "optional")], rt), Choice::One(f, _) if f.file_id == 7));
        // Only another runtime: choose, never a guess.
        assert!(matches!(choose_file(&[file(9, "Foo SE 1.5.97", "main")], rt), Choice::Several(v, w) if v.len() == 1 && w.contains("Ни один")));
        // An unknown runtime: no narrowing.
        assert!(matches!(choose_file(&[file(1, "Foo AE", "main"), file(2, "Foo SE", "main")], UNKNOWN_RUNTIME), Choice::Several(v, _) if v.len() == 2));
        // Nothing to download.
        assert!(matches!(choose_file(&[file(1, "Old", "old")], rt), Choice::Nothing(_)));
    }

    /// «Единственный основной файл» only when it is (review fixes 2): another main file clearly
    /// for another runtime is named in the reason; a near one or a description makes it a choice.
    #[test]
    fn the_only_main_file_is_said_honestly() {
        let rt = "1.6.1170";
        for other in ["Foo VR", "Foo SE 1.5.97", "Foo GOG"] {
            match choose_file(&[file(1, "Foo", "main"), file(2, other, "main")], rt) {
                Choice::One(f, why) => {
                    assert_eq!(f.file_id, 1);
                    assert!(why.contains("без пометки другой версии") && why.contains("для других версий") && !why.contains("Единственный основной файл мода"), "{why}");
                }
                x => panic!("{other}: {x:?}"),
            }
        }
        // Really the only main file.
        assert!(matches!(choose_file(&[file(1, "Foo", "main")], rt), Choice::One(_, w) if w.contains("Единственный основной файл мода")));
        // A file for another build of the line is a doubt: a choice of the files that may fit.
        match choose_file(&[file(1, "Foo", "main"), file(2, "Foo 1.6.640", "main"), file(3, "Foo VR", "main")], rt) {
            Choice::Several(v, why) => assert!(v.iter().map(|f| f.file_id).eq([1, 2]) && why.contains("не показаны"), "{why}"),
            x => panic!("{x:?}"),
        }
        // One main file near the runtime: chosen by the owner, never automatically.
        assert!(matches!(choose_file(&[file(5, "Foo AE 1.6.640", "main")], rt), Choice::Several(v, _) if v.len() == 1));
        // Descriptions: a mention of another version is not a clear mark.
        let mut a = file(1, "Foo", "main");
        a.description = "Built for SE 1.5.97.".into();
        let b = file(2, "Foo Extra", "main");
        assert!(matches!(choose_file(&[a, b], rt), Choice::Several(v, _) if v.len() == 2));
    }
}
