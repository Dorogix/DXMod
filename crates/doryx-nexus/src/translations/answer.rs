//! Reading the answers of the translation search (shapes as in `docs\notes\ru-radar-nexus.md`:
//! ids may come as numbers or strings, dates as ISO or Unix seconds, sizes as strings).

use serde_json::Value;

use super::{CandidateFile, FileCategory};
use crate::text::{decode_entities, iso_secs, parse_iso, strip_markup};

/// Longest file description kept (characters, ellipsis included).
pub const DESCRIPTION_MAX: usize = 240;

/// An integer GraphQL may send as a number or a string (`ID`, `BigInt`).
pub fn int_of(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// A trimmed string with HTML entities decoded (empty when not a string).
pub fn text(v: &Value) -> String {
    v.as_str()
        .map(|s| decode_entities(s.trim()))
        .unwrap_or_default()
}

/// [`text`], `None` when empty.
pub fn opt_text(v: &Value) -> Option<String> {
    Some(text(v)).filter(|s| !s.is_empty())
}

/// A time as ISO: an ISO string as it is (normalised to UTC milliseconds when it parses), Unix
/// seconds converted.
pub fn iso_of(v: &Value) -> Option<String> {
    if let Some(secs) = v.as_i64() {
        return iso_secs(secs);
    }
    let s = v.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(secs) = s.parse::<i64>() {
        return iso_secs(secs);
    }
    Some(
        parse_iso(s)
            .and_then(iso_secs)
            .unwrap_or_else(|| s.to_string()),
    )
}

/// The `nodes` of a list answer and its `totalCount`.
pub fn nodes(v: &Value) -> (&[Value], u32) {
    let list = v["nodes"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let total = v["totalCount"]
        .as_u64()
        .map(|t| t as u32)
        .unwrap_or(list.len() as u32);
    (list, total)
}

/// An original's page (alias `o` of the originals check).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OriginalInfo {
    pub mod_id: i64,
    pub name: String,
    pub version: Option<String>,
    pub author: String,
    pub adult: bool,
    pub updated_at: Option<String>,
    /// `modsRequiringThisMod.totalCount`.
    pub requirers: Option<u32>,
}

/// The pages of the originals check.
pub fn originals(v: &Value) -> Vec<OriginalInfo> {
    nodes(v)
        .0
        .iter()
        .filter_map(|n| {
            Some(OriginalInfo {
                mod_id: int_of(&n["modId"]).filter(|&i| i > 0)?,
                name: text(&n["name"]),
                version: opt_text(&n["version"]),
                author: text(&n["author"]),
                adult: n["adultContent"].as_bool().unwrap_or(false),
                updated_at: iso_of(&n["updatedAt"]),
                requirers: n["modRequirements"]["modsRequiringThisMod"]["totalCount"]
                    .as_u64()
                    .map(|t| t as u32),
            })
        })
        .collect()
}

/// An owner's id that is itself a Russian mod (alias `ru`), with its requirements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RussianSelf {
    pub mod_id: i64,
    /// The Nexus mods its page requires: (id, name), first
    /// [`super::gql::ORIGINAL_REQUIREMENTS`].
    pub requirements: Vec<(i64, String)>,
}

/// The Russian ones among the owner's ids.
pub fn russian_selves(v: &Value) -> Vec<RussianSelf> {
    nodes(v)
        .0
        .iter()
        .filter_map(|n| {
            let reqs = n["modRequirements"]["nexusRequirements"]["nodes"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            Some(RussianSelf {
                mod_id: int_of(&n["modId"]).filter(|&i| i > 0)?,
                requirements: reqs
                    .iter()
                    .filter_map(|r| {
                        Some((int_of(&r["modId"]).filter(|&i| i > 0)?, text(&r["modName"])))
                    })
                    .collect(),
            })
        })
        .collect()
}

/// A Russian mod found by name or by requirement.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hit {
    pub mod_id: i64,
    pub name: String,
    pub version: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub adult: bool,
    pub author: String,
    pub downloads: Option<i64>,
    /// The Nexus mods its page requires: (id, notes as plain text), first [`super::gql::HIT_REQUIREMENTS`].
    pub requirements: Vec<(i64, String)>,
    /// How many requirements its page lists.
    pub requirements_total: u32,
}

/// The hits of a name / requirement alias, and how many Nexus has in all.
pub fn hits(v: &Value) -> (Vec<Hit>, u32) {
    let (list, total) = nodes(v);
    let out = list
        .iter()
        .filter_map(|n| {
            let reqs = &n["modRequirements"]["nexusRequirements"];
            let (rn, rtotal) = nodes(reqs);
            Some(Hit {
                mod_id: int_of(&n["modId"]).filter(|&i| i > 0)?,
                name: text(&n["name"]),
                version: opt_text(&n["version"]),
                created_at: iso_of(&n["createdAt"]),
                updated_at: iso_of(&n["updatedAt"]),
                adult: n["adultContent"].as_bool().unwrap_or(false),
                author: text(&n["author"]),
                downloads: int_of(&n["downloads"]),
                requirements: rn
                    .iter()
                    .filter_map(|r| {
                        Some((
                            int_of(&r["modId"]).filter(|&i| i > 0)?,
                            strip_markup(&text(&r["notes"])),
                        ))
                    })
                    .collect(),
                requirements_total: rtotal,
            })
        })
        .collect();
    (out, total)
}

/// The requirer ids of a `mod { modRequirements { modsRequiringThisMod } }` alias and their total.
pub fn requirers(v: &Value) -> (Vec<i64>, u32) {
    let (list, total) = nodes(&v["modRequirements"]["modsRequiringThisMod"]);
    (
        list.iter()
            .filter_map(|n| int_of(&n["modId"]).filter(|&i| i > 0))
            .collect(),
        total,
    )
}

/// `modFiles[].categoryId` → the contract's category (6 REMOVED and unknown ones → `None`).
pub fn file_category(id: i64) -> Option<FileCategory> {
    Some(match id {
        1 => FileCategory::Main,
        2 => FileCategory::Update,
        3 => FileCategory::Optional,
        4 => FileCategory::Old,
        5 => FileCategory::Misc,
        7 => FileCategory::Archived,
        _ => return None,
    })
}

/// Plain text on one line, at most [`DESCRIPTION_MAX`] characters.
pub fn short_description(raw: &str) -> String {
    let plain = strip_markup(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if plain.chars().count() <= DESCRIPTION_MAX {
        return plain;
    }
    let cut: String = plain.chars().take(DESCRIPTION_MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The files of a `modFiles` alias: removed ones dropped; main, update, optional, misc first,
/// then old and archived; newest first inside a category.
pub fn files(v: &Value) -> Vec<CandidateFile> {
    let mut out: Vec<CandidateFile> = v
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter_map(|f| {
            let category = file_category(int_of(&f["categoryId"])?)?;
            let size = int_of(&f["sizeInBytes"])
                .filter(|&b| b >= 0)
                .map(|b| b as u64)
                .or_else(|| {
                    int_of(&f["size"])
                        .filter(|&k| k >= 0)
                        .map(|k| k as u64 * 1024)
                });
            Some(CandidateFile {
                file_id: int_of(&f["fileId"]).filter(|&i| i > 0)?,
                name: text(&f["name"]),
                version: opt_text(&f["version"]),
                category,
                uploaded_at: iso_of(&f["date"]),
                size_bytes: size,
                description: short_description(f["description"].as_str().unwrap_or("")),
            })
        })
        .collect();
    out.sort_by(|a, b| {
        a.category
            .rank()
            .cmp(&b.category.rank())
            .then_with(|| {
                b.uploaded_at
                    .as_deref()
                    .and_then(parse_iso)
                    .cmp(&a.uploaded_at.as_deref().and_then(parse_iso))
            })
            .then(a.file_id.cmp(&b.file_id))
    });
    out
}
