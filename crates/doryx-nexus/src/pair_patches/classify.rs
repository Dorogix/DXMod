//! The contract's `PairPatchSearch` of a raw answer judged against the build (pure, no network):
//! which requirers the build already has, which are pair-patch candidates, what they still need,
//! whether their names look like a patch, the order and the Russian reasons. A common dependency
//! (a build mod with more than [`COMMON_REQUIRERS`] requirers on Nexus) pairs with a candidate
//! only when the candidate's name mentions it ([`mentions`]).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::{COMMON_REQUIRERS, PairRaw, RequirerPage, SKSE_PAGE};
use crate::text::parse_iso;
use crate::translations::names;
use crate::{GAME_ID, mod_page_url};

/// `PairPatchState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PairPatchState {
    Found,
    None,
    Framework,
    Error,
}

/// `PairPatchBuildMod`: a mod of the build by its Nexus id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairPatchBuildMod {
    pub nexus_mod_id: i64,
    /// The build's mod folder (the first one when several share the id).
    pub name: String,
    /// Any of its folders is enabled in the profile.
    pub enabled: bool,
}

/// `PairPatchCandidate.missing[]`: a requirement the build does not have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingMod {
    pub nexus_mod_id: i64,
    pub name: String,
}

/// `PairPatchCandidate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairPatchCandidate {
    pub nexus_mod_id: i64,
    pub title: String,
    pub author: String,
    pub version: Option<String>,
    pub updated_at: Option<String>,
    pub adult: bool,
    pub url: String,
    pub downloads: Option<i64>,
    pub partners: Vec<PairPatchBuildMod>,
    pub missing: Vec<MissingMod>,
    pub requirements_unread: u32,
    pub looks_like_patch: bool,
    pub why: Vec<String>,
}

/// `PairPatchSearch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairPatchSearch {
    pub nexus_mod_id: i64,
    pub state: PairPatchState,
    pub checked_at: String,
    pub title: Option<String>,
    pub requirers_total: u32,
    pub requirers_read: u32,
    pub candidates: Vec<PairPatchCandidate>,
    pub installed: Vec<PairPatchBuildMod>,
    pub requests: u32,
    pub from_cache: bool,
    pub note: Option<String>,
}

impl PairPatchSearch {
    /// An `error` answer with its Russian note.
    pub fn error(
        nexus_mod_id: i64,
        note: String,
        checked_at: String,
        requests: u32,
    ) -> PairPatchSearch {
        PairPatchSearch {
            nexus_mod_id,
            state: PairPatchState::Error,
            checked_at,
            title: None,
            requirers_total: 0,
            requirers_read: 0,
            candidates: Vec::new(),
            installed: Vec::new(),
            requests,
            from_cache: false,
            note: Some(note),
        }
    }
}

/// The build as the classification sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Build {
    /// Nexus id → the build's folders with it, in list order: (folder, enabled).
    pub mods: HashMap<i64, Vec<(String, bool)>>,
    /// `skse64_loader.exe` is in the game folder (or an enabled mod's `Root`).
    pub skse: bool,
}

impl Build {
    /// Whether the build has a mod of this Nexus id.
    pub fn has(&self, id: i64) -> bool {
        self.mods.get(&id).is_some_and(|f| !f.is_empty())
    }

    /// The build's mod of this id: its first folder, enabled when any folder is.
    pub fn build_mod(&self, id: i64) -> Option<PairPatchBuildMod> {
        let folders = self.mods.get(&id)?;
        let (name, _) = folders.first()?;
        Some(PairPatchBuildMod {
            nexus_mod_id: id,
            name: name.clone(),
            enabled: folders.iter().any(|(_, on)| *on),
        })
    }

    /// SKSE counts as present: the loader is there or a mod carries its page id.
    fn skse_present(&self) -> bool {
        self.skse || self.has(SKSE_PAGE)
    }
}

/// The word of a name that says «patch» (lower case, as written): patch / patches, compat…, fix
/// / fixes, conflict(s), патч…, совмест…; whole words only. «Bridge» is not one: in Skyrim it is
/// mostly a real bridge («Riverwood Bridge»), seen live on Northern Roads (23.11.2026).
pub fn patch_word(name: &str) -> Option<String> {
    let lower = crate::text::decode_entities(name).to_lowercase();
    lower
        .split(|c: char| !c.is_alphanumeric())
        .find(|w| {
            matches!(
                *w,
                "patch" | "patches" | "fix" | "fixes" | "conflict" | "conflicts"
            ) || w.starts_with("compat")
                || w.starts_with("патч")
                || w.starts_with("совмест")
        })
        .map(str::to_string)
}

/// The word of a name that says it is a translation (lower case, as written): translation…,
/// traduc…, traduz…, übersetz…, tłumacz…, перевод…, русиф…, русск…, or a language name (Russian,
/// French, German, …) among the words after the last dash («… Patch Collection - French»), so
/// «French Maid Outfit - USSEP Patch» stays a patch; whole words. A translated patch is not a pair
/// patch for this build (live on SkyUI, 23.11.2026: 41 of 476 requirers were translations).
pub fn translation_word(name: &str) -> Option<String> {
    const PREFIXES: [&str; 9] = [
        "translat",
        "traduc",
        "traduz",
        "übersetz",
        "ubersetz",
        "tłumacz",
        "перевод",
        "русиф",
        "русск",
    ];
    const LANGUAGES: [&str; 14] = [
        "russian",
        "french",
        "german",
        "spanish",
        "italian",
        "polish",
        "chinese",
        "japanese",
        "portuguese",
        "brazilian",
        "korean",
        "czech",
        "turkish",
        "ukrainian",
    ];
    let words = lower_words(name);
    let decoded = crate::text::decode_entities(name);
    // How many words follow the last dash («Heels Fix - Russian translation» → 2).
    let tail = [" - ", " – ", " — "]
        .iter()
        .filter_map(|s| {
            decoded
                .rfind(s)
                .map(|i| lower_words(&decoded[i + s.len()..]).len())
        })
        .min()
        .unwrap_or(0);
    let tail_from = words.len().saturating_sub(tail);
    words
        .iter()
        .enumerate()
        .find(|(i, w)| {
            PREFIXES.iter().any(|p| w.starts_with(p))
                || (tail > 0 && *i >= tail_from && LANGUAGES.contains(&w.as_str()))
        })
        .map(|(_, w)| w.clone())
}

/// The name keys of A and of a partner both in `title` (the keys found), else `None`.
fn both_names(
    a_title: &str,
    partners: &[(String, String)],
    title: &str,
) -> Option<(String, String)> {
    let a = names::name_keys(a_title, None)
        .into_iter()
        .find(|k| names::stem_matches(k, title))?;
    partners.iter().find_map(|(page_name, folder)| {
        let page = (!page_name.is_empty()).then_some(page_name.as_str());
        names::name_keys(page.unwrap_or(folder), Some(folder))
            .into_iter()
            .find(|k| names::stem_matches(k, title) && !names::stem_matches(k, &a))
            .map(|b| (a.clone(), b))
    })
}

/// The lower-case words of a text (letters and digits), entities decoded.
fn lower_words(s: &str) -> Vec<String> {
    crate::text::decode_entities(s)
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether `title` mentions a mod known by these names (its Nexus names, then its folder): its
/// full name, one of its name keys ([`names::name_keys`], every word of a key), or its acronym
/// (the first letters of its words or of a part of its name, at least 3: «USSEP» of «Unofficial
/// Skyrim Special Edition Patch»); case-insensitive, whole words.
pub fn mentions(title: &str, names_of: &[&str], folder: &str) -> bool {
    let words = lower_words(title);
    let has_run = |run: &[String]| !run.is_empty() && words.windows(run.len()).any(|w| w == run);
    names_of
        .iter()
        .copied()
        .chain(std::iter::once(folder))
        .filter(|n| !n.trim().is_empty())
        .any(|name| {
            if has_run(&lower_words(name)) {
                return true;
            }
            if names::name_keys(name, Some(folder))
                .iter()
                .any(|k| names::stem_matches(k, title))
            {
                return true;
            }
            std::iter::once(name.to_string())
                .chain(names::parts(name))
                .flat_map(|p| names::initials(&p))
                .any(|f| f.chars().count() >= 3 && words.contains(&f))
        })
}

/// «зависят 6 120 модов» / «зависит 4 521 мод».
fn requirers_phrase(n: u32) -> String {
    let (d, h) = (n % 10, n % 100);
    let (verb, noun) = if d == 1 && h != 11 {
        ("зависит", "мод")
    } else if (2..=4).contains(&d) && !(12..=14).contains(&h) {
        ("зависят", "мода")
    } else {
        ("зависят", "модов")
    };
    format!("{verb} {} {noun}", grouped(n))
}

/// `6 120` (a no-break space between thousands).
fn grouped(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3 * 2);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push('\u{A0}');
        }
        out.push(ch);
    }
    out
}

/// «Nexus показал 80 из 81 зависимого мода» / «… из 120 зависимых модов» (the genitive after «из
/// N»: singular for 1, 21, 101…, plural otherwise).
pub fn short_read_note(read: u32, total: u32) -> String {
    let one = total % 10 == 1 && total % 100 != 11;
    format!(
        "Nexus показал {} из {} {}",
        grouped(read),
        grouped(total),
        if one {
            "зависимого мода"
        } else {
            "зависимых модов"
        }
    )
}

/// The note of a framework: too many requirers to read in one click.
pub fn framework_note(total: u32) -> String {
    format!(
        "От этого мода {} на Nexus — за одно нажатие их не прочитать. Ищите патч с кнопки у второго \
         мода: его зависимые моды тоже проверяются на этот.",
        requirers_phrase(total)
    )
}

/// One candidate of a requirer page, `None` when no other mod of the build is among its
/// requirements.
fn candidate(raw: &PairRaw, page: &RequirerPage, build: &Build) -> Option<PairPatchCandidate> {
    let a = raw.nexus_mod_id;
    let skse = build.skse_present();
    let mut seen: HashSet<i64> = HashSet::new();
    let mut partners: Vec<PairPatchBuildMod> = Vec::new();
    let mut partner_names: Vec<(String, String)> = Vec::new();
    // Per partner: a common dependency the name mentions.
    let mut mentioned: Vec<bool> = Vec::new();
    let mut missing: Vec<MissingMod> = Vec::new();
    for r in &page.requirements {
        // A itself, another game's requirement, a repeat: nothing to judge.
        if r.mod_id == a || r.game_id.is_some_and(|g| g != GAME_ID) || !seen.insert(r.mod_id) {
            continue;
        }
        if r.mod_id == SKSE_PAGE {
            if !skse {
                missing.push(MissingMod {
                    nexus_mod_id: r.mod_id,
                    name: if r.name.is_empty() {
                        "SKSE64".into()
                    } else {
                        r.name.clone()
                    },
                });
            }
            continue;
        }
        match build.build_mod(r.mod_id) {
            Some(m) => {
                let common = raw
                    .requirement_counts
                    .get(&r.mod_id)
                    .filter(|c| c.requirers > COMMON_REQUIRERS);
                let named = match common {
                    Some(c) if mentions(&page.name, &[&r.name, &c.name], &m.name) => true,
                    // A common dependency the name does not mention: installed, no partner.
                    Some(_) => continue,
                    None => false,
                };
                partner_names.push((r.name.clone(), m.name.clone()));
                partners.push(m);
                mentioned.push(named);
            }
            None => missing.push(MissingMod {
                nexus_mod_id: r.mod_id,
                name: if r.name.is_empty() {
                    format!("мод {}", r.mod_id)
                } else {
                    r.name.clone()
                },
            }),
        }
    }
    if partners.is_empty() {
        return None;
    }
    let translation = translation_word(&page.name);
    let word = patch_word(&page.name).filter(|_| translation.is_none());
    let named = if word.is_none() && translation.is_none() {
        both_names(&raw.title, &partner_names, &page.name)
    } else {
        None
    };
    let mut why: Vec<String> = partners
        .iter()
        .zip(&mentioned)
        .map(|(p, &named)| {
            let notes: Vec<&str> = [(named, "упомянут в названии"), (!p.enabled, "выключен")]
                .into_iter()
                .filter_map(|(on, t)| on.then_some(t))
                .collect();
            if notes.is_empty() {
                format!("требует ваш мод «{}»", p.name)
            } else {
                format!("требует ваш мод «{}» ({})", p.name, notes.join(", "))
            }
        })
        .collect();
    match (&word, &named) {
        _ if translation.is_some() => why.push(format!(
            "похоже на перевод («{}») — не патч",
            translation.as_deref().unwrap_or_default()
        )),
        (Some(w), _) => why.push(format!("в названии: {w}")),
        (None, Some((ka, kb))) => why.push(format!("в названии оба мода: «{ka}» и «{kb}»")),
        (None, None) => {
            why.push("в названии нет слов «patch» / «патч» — может быть дополнением".into())
        }
    }
    why.extend(
        missing
            .iter()
            .map(|m| format!("нужен ещё мод «{}» — его нет в сборке", m.name)),
    );
    Some(PairPatchCandidate {
        nexus_mod_id: page.mod_id,
        title: page.name.clone(),
        author: page.author.clone(),
        version: page.version.clone(),
        updated_at: page.updated_at.clone(),
        adult: page.adult,
        url: mod_page_url(page.mod_id, false),
        downloads: page.downloads,
        partners,
        missing,
        requirements_unread: page
            .requirements_total
            .saturating_sub(page.requirements_read),
        looks_like_patch: word.is_some() || named.is_some(),
        why,
    })
}

/// The order of candidates: looks like a patch first; then nothing missing; then the newest; then
/// the most downloaded; then the id.
fn order(x: &PairPatchCandidate, y: &PairPatchCandidate) -> std::cmp::Ordering {
    let secs = |c: &PairPatchCandidate| c.updated_at.as_deref().and_then(parse_iso);
    y.looks_like_patch
        .cmp(&x.looks_like_patch)
        .then(y.missing.is_empty().cmp(&x.missing.is_empty()))
        .then(secs(y).cmp(&secs(x)))
        .then(y.downloads.cmp(&x.downloads))
        .then(x.nexus_mod_id.cmp(&y.nexus_mod_id))
}

/// The contract's answer of a raw Nexus answer judged against the CURRENT build: requirers in
/// the build → `installed`; the others that require another mod of the build → `candidates`
/// (A always counts as required: they are A's requirers even when A is past the requirements
/// read). `checked_at`, `requests` and `from_cache` are the caller's.
pub fn classify(
    raw: &PairRaw,
    build: &Build,
    checked_at: &str,
    requests: u32,
    from_cache: bool,
) -> PairPatchSearch {
    let mut out = PairPatchSearch {
        nexus_mod_id: raw.nexus_mod_id,
        state: PairPatchState::None,
        checked_at: checked_at.to_string(),
        title: Some(raw.title.clone()).filter(|t| !t.is_empty()),
        requirers_total: raw.requirers_total,
        requirers_read: raw.requirers_read,
        candidates: Vec::new(),
        installed: Vec::new(),
        requests,
        from_cache,
        note: None,
    };
    if raw.framework {
        out.state = PairPatchState::Framework;
        out.requirers_read = 0;
        out.note = Some(framework_note(raw.requirers_total));
        return out;
    }
    let requirers: HashSet<i64> = raw.requirers.iter().copied().collect();
    out.installed = raw
        .requirers
        .iter()
        .filter_map(|&id| build.build_mod(id))
        .collect();
    let mut seen: HashSet<i64> = HashSet::new();
    out.candidates = raw
        .pages
        .iter()
        .filter(|p| {
            p.mod_id != raw.nexus_mod_id
                && requirers.contains(&p.mod_id)
                && !build.has(p.mod_id)
                && seen.insert(p.mod_id)
        })
        .filter_map(|p| candidate(raw, p, build))
        .collect();
    out.candidates.sort_by(order);
    out.state = if out.candidates.is_empty() {
        PairPatchState::None
    } else {
        PairPatchState::Found
    };
    if raw.requirers_read < raw.requirers_total {
        out.note = Some(short_read_note(raw.requirers_read, raw.requirers_total));
    }
    out
}
