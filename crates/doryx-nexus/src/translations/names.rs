//! Names and versions of the translation search: the name keys sent to Nexus, the token
//! heuristic that tells a translation from a patch translation or another mod, and the version
//! a translation is for.
//!
//! The research (`docs\notes\ru-radar-nexus.md` §2) reached 97 % precision / 90 % recall for
//! "a name core ≥ 75 % shared with the original, the requirement as a tie-breaker"; DXMod adds the
//! acronym (`USSEP`), the main part of a long name (`TrueHUD` of «TrueHUD - HUD Additions»), patch
//! markers, sibling markers («… Lite») and a check against long Latin tails, and keeps everything
//! weaker but plausible as «maybe». After the first live run (21.11.2026): generic words
//! («Settings Loader», «HDT SMP», «Patch Hub») never count, the original's name counts only at the
//! start of a title or as a whole part of it, mods of the same family («… - Eola» vs «… - Valerica»)
//! stay «maybe», a patch's main part names its parent, and the original of an owner's Russian id
//! is the requirement that fits its title.

use std::collections::BTreeSet;

use crate::text::{decode_entities, is_date_version, is_newer};

/// Name keys per original.
pub const MAX_KEYS: usize = 4;

/// Tokens that say nothing about which mod a name belongs to (language, edition, filler).
const STOP: &[&str] = &[
    "ru",
    "rus",
    "russian",
    "russia",
    "rusificator",
    "русский",
    "русская",
    "русское",
    "русские",
    "русском",
    "русификатор",
    "русификация",
    "русик",
    "перевод",
    "переводом",
    "перевода",
    "переведено",
    "translation",
    "translations",
    "translated",
    "translate",
    "optional",
    "version",
    "versions",
    "версия",
    "версии",
    "ver",
    "se",
    "ae",
    "sse",
    "special",
    "edition",
    "anniversary",
    "mod",
    "мод",
    "мода",
    "моду",
    "the",
    "of",
    "and",
    "for",
    "для",
    "и",
    "a",
    "an",
    "by",
    "в",
    "на",
    "от",
    "из",
    "с",
    "to",
    "in",
    "with",
    "from",
    "или",
    "or",
    "mcm",
    "esp",
    "esl",
    "esm",
    "plugin",
    "плагин",
    "only",
    "только",
    "v",
    "rc",
    "beta",
    "alpha",
    "final",
    "fixed",
    "update",
    "updated",
    "обновление",
    "official",
];

/// Edition words dropped from name keys (a translation often names another edition).
const EDITION: &[&str] = &[
    "se",
    "ae",
    "sse",
    "le",
    "vr",
    "special",
    "anniversary",
    "legendary",
    "edition",
];

/// Words of a name key that alone would match thousands of Russian mods.
const GENERIC: &[&str] = &[
    "patch",
    "fix",
    "mod",
    "overhaul",
    "armor",
    "armour",
    "weapon",
    "skyrim",
    "ui",
    "hud",
    "menu",
    "sound",
    "music",
    "texture",
    "retexture",
    "collection",
    "pack",
    "tweak",
    "addon",
    "plugin",
    "framework",
    "spell",
    "magic",
    "quest",
    "follower",
    "voice",
    "animation",
    "npc",
    "npcs",
    "clothe",
    "clothing",
    "hair",
    "body",
    "female",
    "male",
    "perk",
    "effect",
    "lighting",
    "light",
    "mesh",
    "update",
    "extended",
    "expanded",
    "ultimate",
    "complete",
    "dlc",
    "creation",
    "club",
    "compatibility",
    "dialogue",
    "dialog",
    "new",
    "more",
    "better",
    "immersive",
    "enhanced",
    "simple",
    "realistic",
    "standalone",
    "lite",
    "redux",
    "remastered",
    "series",
    "replacer",
    "resource",
    "addition",
    "item",
    "loot",
    "cc",
];

/// Markers of a patch or add-on (canonical forms): a candidate with one its original lacks is
/// a patch translation.
const PATCH: &[&str] = &["patch", "compatibility", "addon", "hub"];

/// Markers of another variant of the same mod («… Lite» vs «…»).
const VARIANT: &[&str] = &[
    "lite",
    "light",
    "lightweight",
    "mini",
    "slim",
    "legacy",
    "classic",
    "redux",
    "remastered",
    "remake",
    "reborn",
    "extended",
    "expanded",
    "ultimate",
    "standalone",
];

/// Words generic across Skyrim mod names (canonical forms): they never count for the share of
/// a name, and a part made only of them is no search key («Settings Loader», «HDT SMP», «Patch
/// Hub»). Patch markers among them still mark a patch translation.
const GENERIC_SHARE: &[&str] = &[
    "setting",
    "loader",
    "mcm",
    "helper",
    "patch",
    "collection",
    "hub",
    "esl",
    "esp",
    "esm",
    "lite",
    "smp",
    "hdt",
    "physic",
    "oar",
    "dar",
    "main",
    "latest",
    "version",
    "resource",
    "framework",
    "compatibility",
    "fix",
    "addon",
    "plugin",
    "overlay",
    "conversion",
    "replacer",
    "skse",
    "cbbe",
    "unp",
    "uunp",
    "bhunp",
    "ube",
    "ng",
];

fn generic_share(t: &str) -> bool {
    GENERIC_SHARE.contains(&t)
}

/// Words that say what a translation is, not which mod (kept out of «other words»).
const TRANSLATION_WORDS: &[&str] = &[
    "full",
    "voiceover",
    "localization",
    "localisation",
    "rusification",
    "озвучка",
    "озвучкой",
    "локализация",
];

/// All-caps tokens that are no mod's acronym.
const NOT_ACRONYM: &[&str] = &[
    "SSE", "SKSE", "ESP", "ESM", "ESL", "BSA", "BA2", "MCM", "NPC", "NPCS", "HUD", "DLC", "CBBE",
    "UNP", "UUNP", "HDT", "SMP", "BHUNP", "3BA", "SPID", "KID", "OAR", "DAR", "BOS", "SKSE64",
    "RUS", "ENG", "FPS", "AI", "UI", "VR", "AE", "SE", "LE", "RU", "HD", "FX", "NG", "CC", "PO3",
    "SWAP", "FOMOD", "NIF", "DDS", "INI", "JSON", "MOD", "THE", "AND", "FOR", "ALL", "NEW", "AIO",
    "OBSE", "TES", "NSFW", "SFW", "XXL", "BETA", "FIX", "RTX", "ENB",
];

fn is_roman(t: &str) -> bool {
    !t.is_empty()
        && t.chars()
            .all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M'))
}

/// Canonical form of a word: lowercase, apostrophes gone, synonyms (патч → patch), a simple
/// English plural stripped (`armors` → `armor`, `patches` → `patch`).
fn canon(word: &str) -> String {
    let w: String = word
        .chars()
        .filter(|c| !matches!(c, '\'' | '’' | '`'))
        .flat_map(char::to_lowercase)
        .collect();
    let w = match w.as_str() {
        "патч" | "патчи" | "патча" | "патчем" | "патчей" => {
            "patch".to_string()
        }
        "аддон" | "аддоны" | "дополнение" => "addon".to_string(),
        "совместимость" | "совместимости" | "compat" | "compatibility" => {
            "compatibility".to_string()
        }
        _ => w,
    };
    if w.is_ascii() && w.len() > 4 && !w.ends_with("ss") && !w.ends_with("us") && !w.ends_with("is")
    {
        for (suffix, cut) in [("ches", 2), ("shes", 2), ("xes", 2), ("s", 1)] {
            if w.ends_with(suffix) {
                return w[..w.len() - cut].to_string();
            }
        }
    }
    w
}

/// `Add-On`, `add on` → `AddOn` (before splitting; case kept).
fn join_compounds(s: &str) -> String {
    // ASCII lowercasing keeps every byte offset, so offsets found in `lower` are valid in `s`.
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut prev: Option<char> = None;
    while i < s.len() {
        let rest = &lower[i..];
        // After six ASCII bytes `i + 6` is a character boundary.
        let compound = (rest.starts_with("add-on") || rest.starts_with("add on"))
            && prev.is_none_or(|c| !c.is_alphanumeric())
            && lower[i + 6..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric() || c == 's');
        if compound {
            out.push_str(&s[i..i + 3]);
            out.push_str(&s[i + 4..i + 6]);
            prev = Some('n');
            i += 6;
            continue;
        }
        let Some(ch) = s[i..].chars().next() else {
            break;
        };
        out.push(ch);
        prev = Some(ch);
        i += ch.len_utf8();
    }
    out
}

/// A version-like token: `v1.2`, `1.2.3`, `4.3.9c`, `2.0-rc1`, a bare number.
pub fn is_version_token(t: &str) -> bool {
    let t = t.trim_start_matches(['v', 'V']);
    let Some(first) = t.chars().next() else {
        return false;
    };
    if !first.is_ascii_digit() {
        return false;
    }
    let digits = t.chars().filter(|c| c.is_ascii_digit()).count();
    let letters = t.chars().filter(|c| c.is_alphabetic()).count();
    digits > 0
        && letters <= 2
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Words of a name for the classification: entities decoded, compounds joined, split as
/// [`split_words`].
fn words(name: &str) -> Vec<String> {
    split_words(&join_compounds(&decode_entities(name)))
}

/// Dotted acronyms joined: `B.O.O.B.I.E.S` → `BOOBIES` (a dot between two single letters).
fn undot(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let single = |i: usize| {
        chars.get(i).is_some_and(|c| c.is_alphabetic())
            && (i == 0 || !chars[i - 1].is_alphanumeric())
            && chars.get(i + 1).is_none_or(|c| !c.is_alphanumeric())
    };
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        // A dot after a lone letter and before a lone letter: `B.O`, not `Mr. Smith`.
        let lone_before = i >= 1
            && chars[i - 1].is_alphabetic()
            && (i < 2 || !chars[i - 2].is_alphanumeric() || chars[i - 2] == '.');
        if c == '.' && lone_before && i + 1 < chars.len() && single(i + 1) {
            continue;
        }
        out.push(c);
    }
    out
}

/// Words as written: split at anything but letters, digits, dots between digits and
/// apostrophes; dotted acronyms joined first.
fn split_words(s: &str) -> Vec<String> {
    let s = undot(s);
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let dot_in_number = c == '.'
            && cur.chars().last().is_some_and(|p| p.is_ascii_digit())
            && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
        if c.is_alphanumeric() || matches!(c, '\'' | '’') || dot_in_number {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The content tokens of a name: canonical words without stop words, versions and numbers, in
/// order, each once.
pub fn tokens(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in words(name) {
        if is_version_token(&w) {
            continue;
        }
        let c = canon(&w);
        // One-letter tokens say nothing («A», «S» of an undotted name).
        if c.chars().count() < 2
            || STOP.contains(&c.as_str())
            || TRANSLATION_WORDS.contains(&c.as_str())
            || out.contains(&c)
        {
            continue;
        }
        out.push(c);
    }
    out
}

/// The content tokens without the generic ones ([`GENERIC_SHARE`]), in order.
fn distinct(name: &str) -> Vec<String> {
    tokens(name)
        .into_iter()
        .filter(|t| !generic_share(t))
        .collect()
}

/// The acronyms that name the mod: those of its main part, and those that form a part of their
/// own («… Patch - USSEP», «… (DDF)»); an acronym inside another part names something else.
pub fn name_acronyms(name: &str) -> Vec<String> {
    let ps = parts(name);
    let all = acronyms(name);
    let head_initials = ps.first().map(|p| initials(p)).unwrap_or_default();
    all.into_iter()
        .filter(|a| {
            ps.iter().enumerate().any(|(i, p)| {
                let ws = split_words(&decode_entities(p));
                // In the main part, or a part of its own that spells the main part's initials
                // («… Patch - USSEP»); «GMPL - … (DDF)» has no alias «DDF».
                (i == 0 && ws.iter().any(|w| w == a))
                    || (i > 0
                        && ws.len() == 1
                        && ws[0] == *a
                        && head_initials.contains(&a.to_lowercase()))
            })
        })
        .collect()
}

/// The initials of a part, lower case, in the forms an acronym takes: every word («USSEP» of
/// «Unofficial Skyrim Special Edition Patch», «MOTY» of «Mod of the Year»), without the small
/// words («LDB» of «Legacy of the Dragonborn»), and with the numbers too.
pub fn initials(part: &str) -> Vec<String> {
    let ws: Vec<String> = split_words(&decode_entities(part));
    let small = |w: &String| {
        matches!(
            canon(w).as_str(),
            "of" | "the" | "and" | "a" | "an" | "for" | "to" | "in" | "with" | "by"
        )
    };
    let first = |w: &String| {
        w.chars()
            .next()
            .map(|c| c.to_lowercase().collect::<String>())
    };
    let letters: Vec<&String> = ws
        .iter()
        .filter(|w| w.starts_with(char::is_alphabetic))
        .collect();
    let mut out: Vec<String> = Vec::new();
    for v in [
        letters.iter().filter_map(|w| first(w)).collect::<String>(),
        letters
            .iter()
            .filter(|w| !small(w))
            .filter_map(|w| first(w))
            .collect::<String>(),
        ws.iter()
            .filter(|w| !is_version_token(w) || w.chars().all(|c| c.is_ascii_digit()))
            .filter_map(first)
            .collect::<String>(),
    ] {
        if v.chars().count() >= 2 && !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

/// The original's main part names another mod it patches: a later part has a patch / hub /
/// compatibility / add-on marker («Gore - Apothecary and Gourmet Patch», «Lux (patch hub)»).
pub fn patches_a_parent(name: &str) -> bool {
    let ps = parts(name);
    ps.len() > 1
        && ps[1..]
            .iter()
            .any(|p| tokens(p).iter().any(|t| PATCH.contains(&t.as_str())))
}

/// Acronym-like tokens of a name as written: all caps, 3–8 letters or digits, at least two
/// letters, not a technical word (`SKSE`, `MCM`…), not a roman numeral («USSEP» of
/// «… Patch - USSEP»).
pub fn acronyms(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in split_words(&decode_entities(name)) {
        let letters = w.chars().filter(|c| c.is_ascii_uppercase()).count();
        let ok = (3..=8).contains(&w.chars().count())
            && w.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && letters >= 2
            && !NOT_ACRONYM.contains(&w.as_str())
            && !is_roman(&w)
            && !is_version_token(&w);
        if ok && !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// The parts of a name split at « - », «:», «|», « – » and brackets (trimmed, non-empty).
pub fn parts(name: &str) -> Vec<String> {
    let s = decode_entities(name);
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let spaced_dash = matches!(c, '-' | '–' | '—')
            && i > 0
            && chars[i - 1] == ' '
            && chars.get(i + 1).is_some_and(|n| *n == ' ');
        if matches!(c, ':' | '|' | '(' | ')' | '[' | ']' | '{' | '}') || spaced_dash {
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_string());
            }
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// A name key of a part: its words without versions, edition words and language words (kept
/// when nothing else remains), `None` when it has no content token or is one generic word.
fn key_of(part: &str) -> Option<String> {
    let all: Vec<String> = split_words(&decode_entities(part))
        .into_iter()
        .filter(|w| !is_version_token(w))
        .collect();
    let lang = |w: &String| {
        matches!(
            canon(w).as_str(),
            "ru" | "rus" | "russian" | "translation" | "перевод" | "русификатор"
        )
    };
    let trimmed: Vec<String> = all
        .iter()
        .filter(|w| !lang(w) && !EDITION.contains(&canon(w).as_str()))
        .cloned()
        .collect();
    let pick = |ws: &[String]| -> Option<String> {
        let content: Vec<String> = ws
            .iter()
            .map(|w| canon(w))
            .filter(|c| !STOP.contains(&c.as_str()) && c.chars().count() > 1)
            .collect();
        if content.is_empty()
            || content.iter().all(|c| generic_share(c))
            || (content.len() == 1 && GENERIC.contains(&content[0].as_str()))
        {
            return None;
        }
        let key = ws.join(" ");
        (key.chars().count() >= 3).then_some(key)
    };
    pick(&trimmed).or_else(|| pick(&all.iter().filter(|w| !lang(w)).cloned().collect::<Vec<_>>()))
}

fn key_words(key: &str) -> BTreeSet<String> {
    words(key).iter().map(|w| canon(w)).collect()
}

/// Adds `key` unless a more general key (a subset of its words) is there; a more general new
/// key replaces the narrower ones.
fn add_key(keys: &mut Vec<String>, key: String) {
    let w = key_words(&key);
    if keys.iter().any(|k| key_words(k).is_subset(&w)) {
        return;
    }
    keys.retain(|k| !w.is_subset(&key_words(k)));
    keys.push(key);
}

/// The installed folder name's core: brackets and versions dropped, the part before « - ».
fn folder_core(folder: &str) -> Option<String> {
    let mut s = String::new();
    let mut depth = 0i32;
    for c in decode_entities(folder).chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => s.push(c),
            _ => {}
        }
    }
    parts(&s).into_iter().find_map(|p| key_of(&p))
}

/// The name keys of an original (≤ [`MAX_KEYS`]): the main part of its Nexus page name (the
/// whole name when it has no « - » / «:» / «|» / brackets), its acronyms, the other parts with
/// at least two content words of which one is not generic, and the installed folder's core when
/// it differs. A key whose words include all words of another key adds nothing (stemmed search
/// matches all words of a key) and is dropped.
pub fn name_keys(page_name: &str, folder: Option<&str>) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    let ps = parts(page_name);
    // A patch of another mod: its main part names that mod, so the whole name is the key.
    let head = if patches_a_parent(page_name) {
        key_of(page_name)
    } else {
        ps.first().and_then(|p| key_of(p))
    };
    match head {
        Some(h) => add_key(&mut keys, h),
        None => {
            if let Some(k) = key_of(page_name) {
                add_key(&mut keys, k);
            }
        }
    }
    for a in name_acronyms(page_name).into_iter().take(2) {
        add_key(&mut keys, a);
    }
    for p in ps.iter().skip(1) {
        let content: Vec<String> = tokens(p);
        if content.len() >= 2
            && content
                .iter()
                .any(|t| !GENERIC.contains(&t.as_str()) && !generic_share(t))
            && let Some(k) = key_of(p)
        {
            add_key(&mut keys, k);
        }
    }
    if let Some(core) = folder.and_then(folder_core) {
        add_key(&mut keys, core);
    }
    if keys.is_empty() {
        // A name of generic words only: its words as they are.
        let all = split_words(&decode_entities(page_name))
            .into_iter()
            .filter(|w| !is_version_token(w))
            .collect::<Vec<_>>()
            .join(" ");
        if all.chars().count() >= 3 {
            keys.push(all);
        }
    }
    keys.truncate(MAX_KEYS);
    keys
}

/// Whether every word of `key` is in `name` (the mock's stand-in for Nexus's stemmed match).
pub fn stem_matches(key: &str, name: &str) -> bool {
    let n: BTreeSet<String> = words(name).iter().map(|w| canon(w)).collect();
    let k = key_words(key);
    !k.is_empty() && k.is_subset(&n)
}

// ------------------------------------------------------------------------------ classification

/// How sure DXMod is that a Russian mod is a translation of the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Confidence {
    Translation,
    Maybe,
}

/// What the classification knows of an original.
#[derive(Debug, Clone, PartialEq)]
pub struct OriginalNames {
    pub mod_id: i64,
    /// Its distinctive tokens (no generic words) without the acronyms that form a part of
    /// their own; all its tokens when nothing else is left.
    pub core: Vec<String>,
    /// The main part's distinctive tokens, in order, when the name has more than that.
    pub head: Vec<String>,
    /// The acronyms that name it ([`name_acronyms`]), canonical (lowercase).
    pub acronyms: Vec<String>,
    /// The same as written (for the why line).
    pub acronyms_shown: Vec<String>,
    /// The initials of its main part (3 letters or more): a candidate may name it that way.
    pub initials: Vec<String>,
    /// Every token of the name, generic ones included.
    pub all: BTreeSet<String>,
    /// Its name as distinctive tokens in order: the whole name, and the whole name without an
    /// acronym that forms a part of its own («Unofficial Skyrim Patch» of «… Patch - USSEP»).
    pub name_seqs: Vec<Vec<String>>,
    /// Later parts made only of generic words («Settings Loader», «HDT SMP»): a candidate
    /// without any of their words names the parent mod.
    pub generic_parts: Vec<Vec<String>>,
    /// The main part names another mod it patches ([`patches_a_parent`]).
    pub patch_of_parent: bool,
    /// That parent's words (the main part's distinctive tokens) when it does.
    pub parent: Vec<String>,
    /// More than 80 mods require it: a framework, whose requirers prove nothing.
    pub framework: bool,
    /// The name as written (to show a marker in its case).
    pub name: String,
}

impl OriginalNames {
    pub fn new(mod_id: i64, page_name: &str, framework: bool) -> OriginalNames {
        let acr_shown = name_acronyms(page_name);
        let acr: Vec<String> = acr_shown.iter().map(|a| canon(a)).collect();
        let all_tokens = tokens(page_name);
        let ps = parts(page_name);
        // Acronyms that form a part of their own are an alias of the rest of the name.
        let alias: Vec<String> = acr_shown
            .iter()
            .filter(|a| {
                ps.iter()
                    .skip(1)
                    .any(|p| split_words(&decode_entities(p)) == [a.to_string()])
            })
            .map(|a| canon(a))
            .collect();
        let full = distinct(page_name);
        let without_alias: Vec<String> = full
            .iter()
            .filter(|t| !alias.contains(t))
            .cloned()
            .collect();
        let core = if !without_alias.is_empty() {
            without_alias.clone()
        } else if !full.is_empty() {
            full.clone()
        } else {
            all_tokens.clone()
        };
        let mut name_seqs: Vec<Vec<String>> = Vec::new();
        for s in [full.clone(), without_alias, core.clone()] {
            if !s.is_empty() && !name_seqs.contains(&s) {
                name_seqs.push(s);
            }
        }
        let head = if ps.len() > 1 {
            let h = distinct(&ps[0]);
            if h == full { Vec::new() } else { h }
        } else {
            Vec::new()
        };
        let generic_parts = ps
            .iter()
            .skip(1)
            .map(|p| tokens(p))
            .filter(|t| !t.is_empty() && t.iter().all(|x| generic_share(x)))
            .collect();
        OriginalNames {
            mod_id,
            all: all_tokens.iter().cloned().collect(),
            core,
            head,
            acronyms: acr,
            acronyms_shown: acr_shown,
            initials: ps
                .first()
                .map(|p| initials(p))
                .unwrap_or_default()
                .into_iter()
                .filter(|i| i.chars().count() >= 3)
                .collect(),
            name_seqs,
            generic_parts,
            patch_of_parent: patches_a_parent(page_name),
            parent: if patches_a_parent(page_name) {
                ps.first().map(|p| distinct(p)).unwrap_or_default()
            } else {
                Vec::new()
            },
            framework,
            name: page_name.to_string(),
        }
    }
}

/// What is known of one Russian hit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitFacts<'a> {
    pub name: &'a str,
    /// Its page lists the original as a requirement (or it is among the original's requirers).
    pub requires_original: bool,
    /// The original is its only requirement.
    pub requires_only_original: bool,
    /// Found by the name search.
    pub by_name: bool,
}

/// The verdict on one hit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub confidence: Confidence,
    /// Russian lines.
    pub why: Vec<String>,
}

/// A token as one of these names writes it («Lite», «NG»), else capitalised.
fn shown(names: &[&str], token: &str) -> String {
    for n in names {
        if let Some(w) = words(n).into_iter().find(|w| canon(w) == token) {
            return w;
        }
    }
    let mut c = token.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Whether `seq` starts `cand`, or (two words or more) is the whole of one of its parts.
fn names_in(seq: &[String], cand: &[String], cand_parts: &[Vec<String>]) -> bool {
    !seq.is_empty()
        && (cand.starts_with(seq) || (seq.len() >= 2 && cand_parts.iter().any(|p| p == seq)))
}

/// The verdict on a Russian mod as a translation of `o` (`None`: not even a «maybe»). Generic
/// words ([`GENERIC_SHARE`]) never count for the share.
/// - **patch markers** the original lacks → a patch translation, at most «maybe»;
/// - **sibling markers** («Lite», «Legacy»…) on one side only → another variant, at most «maybe»;
/// - **another mod of the family** («похоже на перевод соседнего мода»), at most «maybe» unless
///   its requirement on the original is proof: it lacks a distinctive word of the original and
///   has one of its own («… Expansion - Eola» vs «… Expansion - Valerica»), its part with the
///   original's words has another word («Atlas Map Markers» vs «Atlas Map Markers Overhaul»), or
///   it has none of the words of a generic part of the original («Missives - Settings Loader» vs
///   «Missives RU»);
/// - **the original's name** counts only as the start of the candidate or a whole « - » part of
///   it (one word only at the start); with three other Latin words and no requirement it is
///   another mod and dropped;
/// - **the main part** counts only when the original is not a patch of the mod it names, again
///   only as the start or a whole part;
/// - **translation**: the original's name with at least 60 % of the Latin words from it; the
///   acronym with no other Latin word; or ≥ 50 % shared / the main part with the requirement as
///   proof (for a framework only when the original is its only requirement);
/// - **maybe**: the name, the main part, the acronym, the requirement, or ≥ 2 shared words
///   (≥ 50 %) without other Latin words; anything weaker is dropped.
pub fn classify(o: &OriginalNames, h: &HitFacts) -> Option<Verdict> {
    let cand_all = tokens(h.name);
    let any: BTreeSet<&str> = cand_all.iter().map(String::as_str).collect();
    let cand: Vec<String> = cand_all
        .iter()
        .filter(|t| !generic_share(t))
        .cloned()
        .collect();
    let cand_parts: Vec<Vec<String>> = parts(h.name).iter().map(|p| distinct(p)).collect();
    let shared = o.core.iter().filter(|t| any.contains(t.as_str())).count();
    let share = if o.core.is_empty() {
        0.0
    } else {
        shared as f64 / o.core.len() as f64
    };
    let known = |t: &String| o.all.contains(t.as_str()) || o.initials.contains(t);
    let latin_all: Vec<&String> = cand_all.iter().filter(|t| t.is_ascii()).collect();
    let cand_share = if latin_all.is_empty() {
        1.0
    } else {
        latin_all.iter().filter(|t| known(t)).count() as f64 / latin_all.len() as f64
    };
    let extras: Vec<&String> = cand.iter().filter(|t| t.is_ascii() && !known(t)).collect();
    let acronym = o.acronyms.iter().position(|a| any.contains(a.as_str()));
    // The original's initials written as a word («BTPS RU» of «Better Third Person Selection»).
    let by_initials = o
        .initials
        .iter()
        .find(|i| any.contains(i.as_str()))
        .map(|i| i.to_uppercase());
    let acronym_only = (acronym.is_some() || by_initials.is_some()) && extras.is_empty();
    let name_in = o.name_seqs.iter().any(|s| names_in(s, &cand, &cand_parts));
    let head_hit = !o.patch_of_parent && names_in(&o.head, &cand, &cand_parts);
    let missing = o
        .core
        .iter()
        .filter(|t| !GENERIC.contains(&t.as_str()) && !any.contains(t.as_str()))
        .count();
    let own = |t: &String| o.core.contains(t) || o.acronyms.contains(t);
    let same_part_extra = cand_parts
        .iter()
        .any(|p| p.iter().any(own) && p.iter().any(|t| t.is_ascii() && !known(t)));
    // None of the words of the original's generic parts («Settings Loader», «HDT SMP»).
    let generic_part_missing = !o.generic_parts.is_empty()
        && !o
            .generic_parts
            .iter()
            .flatten()
            .any(|t| any.contains(t.as_str()));
    let patch = cand_all
        .iter()
        .find(|t| PATCH.contains(&t.as_str()) && !o.all.contains(t.as_str()));
    let variant_orig = o
        .all
        .iter()
        .find(|t| VARIANT.contains(&t.as_str()) && !any.contains(t.as_str()));
    let variant_cand = cand_all
        .iter()
        .find(|t| VARIANT.contains(&t.as_str()) && !o.all.contains(t.as_str()));
    let req = h.requires_original;
    let req_proof = req && (!o.framework || h.requires_only_original);
    let contains_name = name_in && share >= 0.75;
    // Shared words, not only those of the parent a patch is named after.
    let beyond_parent = o
        .core
        .iter()
        .any(|t| any.contains(t.as_str()) && !o.parent.contains(t));
    let partial = share >= 0.5 && shared >= 2 && extras.is_empty() && beyond_parent;
    if !(contains_name || head_hit || acronym.is_some() || by_initials.is_some() || req || partial)
    {
        return None;
    }
    // The original's name among many words of another mod («… Gear - Vanilla - CBBE - 3BA»).
    if contains_name && !req && extras.len() >= 3 {
        return None;
    }
    // Without the requirement as proof, any distinctive word of its own makes it another mod
    // of the family («… Expansion - Vela RU» vs «… Expansion»).
    let sibling = !req_proof
        && ((missing > 0 && !extras.is_empty() && shared > 0)
            || same_part_extra
            || (contains_name && !extras.is_empty())
            || (generic_part_missing && (contains_name || head_hit)));
    let acronym_shown = || {
        acronym
            .and_then(|i| o.acronyms_shown.get(i))
            .cloned()
            .or_else(|| by_initials.clone())
            .unwrap_or_default()
    };
    let named_short = acronym.is_some() || by_initials.is_some();
    let names = [o.name.as_str(), h.name];
    let blocker = if let Some(p) = patch {
        Some(if p == "compatibility" {
            "похоже на перевод патча совместимости".to_string()
        } else {
            "похоже на перевод патча".to_string()
        })
    } else if let Some(v) = variant_orig {
        Some(format!(
            "у оригинала в названии «{}», у этого мода — нет",
            shown(&names, v)
        ))
    } else if let Some(v) = variant_cand {
        Some(format!(
            "в названии «{}», которого нет у оригинала",
            shown(&names[1..], v)
        ))
    } else if sibling {
        Some("похоже на перевод соседнего мода".to_string())
    } else {
        None
    };
    let full = contains_name && cand_share >= 0.6 && !same_part_extra && extras.is_empty();
    let name_line = if blocker.is_some() {
        // Never «как у оригинала» next to «перевод патча» / «другой мод».
        if head_hit && share < 0.75 {
            Some("название совпадает с основной частью названия оригинала".to_string())
        } else if share > 0.0 {
            Some("название совпадает частично".to_string())
        } else {
            named_short.then(|| format!("в названии есть «{}»", acronym_shown()))
        }
    } else if full {
        Some("название как у оригинала".to_string())
    } else if acronym_only {
        Some(format!(
            "название — сокращение оригинала («{}»)",
            acronym_shown()
        ))
    } else if contains_name {
        Some("в названии есть название оригинала и другие слова".to_string())
    } else if head_hit {
        Some("название совпадает с основной частью названия оригинала".to_string())
    } else if share > 0.0 {
        Some("название совпадает частично".to_string())
    } else if named_short {
        Some(format!("в названии есть «{}»", acronym_shown()))
    } else {
        None
    };
    let confidence = if blocker.is_none()
        && (full || acronym_only || (req_proof && (share >= 0.5 || head_hit)))
    {
        Confidence::Translation
    } else {
        Confidence::Maybe
    };
    let mut why: Vec<String> = blocker.into_iter().chain(name_line).collect();
    if req {
        why.push("требует оригинал".into());
    }
    if !h.by_name {
        why.push("найден по связи «требует»".into());
    }
    Some(Verdict { confidence, why })
}

/// The original a Russian page (an owner's meta.ini id) translates: the requirement whose name
/// fits its title best (the title without its language words); `None` when none fits — a
/// shared non-generic word covering half of either name, or the title's acronym being the
/// requirement's initials («TDM» of «True Directional Movement»).
pub fn pick_original(title: &str, requirements: &[(i64, String)]) -> Option<(i64, String)> {
    let plain = |n: &str| -> BTreeSet<String> {
        tokens(n)
            .into_iter()
            .filter(|t| !GENERIC.contains(&t.as_str()) && !generic_share(t))
            .collect()
    };
    let t = plain(title);
    let title_acr: BTreeSet<String> = acronyms(title).iter().map(|a| a.to_lowercase()).collect();
    // ((by acronym, shared words, share of the requirement's words), the requirement).
    type Scored = ((bool, usize, u32), (i64, String));
    let mut best: Option<Scored> = None;
    for (id, name) in requirements.iter().filter(|(id, _)| *id > 0) {
        let r = plain(name);
        let shared = t.intersection(&r).count();
        let by_acr = parts(name)
            .first()
            .is_some_and(|head| initials(head).iter().any(|i| title_acr.contains(i)));
        let ratio = |n: usize| {
            if n == 0 {
                0.0
            } else {
                shared as f64 / n as f64
            }
        };
        let fits = by_acr || (shared >= 1 && (ratio(t.len()) >= 0.5 || ratio(r.len()) >= 0.5));
        if !fits {
            continue;
        }
        let score = (by_acr, shared, (ratio(r.len()) * 1000.0) as u32);
        if best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, (*id, name.clone())));
        }
    }
    best.map(|(_, x)| x)
}

// ------------------------------------------------------------------------------ versions

/// The first version-like token of a text that has a dot or a `v` (`7.5c`, `v2.8.6b`, `4.3.9`);
/// bare numbers are not versions here («Требуется 2 файла»).
pub fn version_in(text: &str) -> Option<String> {
    for w in words(text) {
        let t = w.trim_end_matches('.');
        let vee = t.starts_with(['v', 'V']) && t[1..].starts_with(|c: char| c.is_ascii_digit());
        if is_version_token(t) && (t.contains('.') || vee) {
            return Some(t.trim_start_matches(['v', 'V']).to_string());
        }
    }
    None
}

/// A version that says something: a digit in it, not `0` / `1` alone, not an MO2 date.
pub fn meaningful(v: &str) -> bool {
    let t = v.trim().trim_start_matches(['v', 'V']);
    !t.is_empty()
        && t.chars().any(|c| c.is_ascii_digit())
        && t != "0"
        && t != "1"
        && !is_date_version(v.trim())
}

/// `v2.8.6.0b` → `2.8.6b`: no `v`, lower case, trailing `.0` groups of MO2's four-part form
/// dropped before a letter suffix or the end (`2.0.4.0` → `2.0.4`, `1.0` stays `1.0`... as `1`).
pub fn normalize_version(v: &str) -> String {
    let t = v.trim().trim_start_matches(['v', 'V']).to_lowercase();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (nums, rest) = t.split_at(split);
    let mut groups: Vec<&str> = nums.trim_end_matches('.').split('.').collect();
    while groups.len() > 1
        && groups
            .last()
            .is_some_and(|g| g.chars().all(|c| c == '0') && !g.is_empty())
    {
        groups.pop();
    }
    format!("{}{}", groups.join("."), rest)
}

/// `RuCandidate.versionMatch`: the version a translation is for vs the installed original's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VersionMatch {
    Same,
    /// The translation is for an older version than the installed one.
    Older,
    /// The translation is for a newer version than the installed one.
    Newer,
    Unknown,
}

/// Compares `for_version` with `installed` (meta.ini): unknown when either is missing or
/// meaningless, or the installed one is an MO2 date (`d2025.11.19`).
pub fn version_match(for_version: Option<&str>, installed: Option<&str>) -> VersionMatch {
    let (Some(f), Some(i)) = (for_version.map(str::trim), installed.map(str::trim)) else {
        return VersionMatch::Unknown;
    };
    if is_date_version(i) || !meaningful_or_one(f) || !meaningful_or_one(i) {
        return VersionMatch::Unknown;
    }
    let (f, i) = (normalize_version(f), normalize_version(i));
    if is_newer(&f, &i) {
        VersionMatch::Newer
    } else if is_newer(&i, &f) {
        VersionMatch::Older
    } else {
        VersionMatch::Same
    }
}

/// A version with a digit (a bare `1` is a real installed version here: `1` vs `1.0`).
fn meaningful_or_one(v: &str) -> bool {
    v.chars().any(|c| c.is_ascii_digit())
}
