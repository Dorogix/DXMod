//! Mod names for «Помощник установки» (design note §1.4, §1.8): matching a name written in a
//! README to an installed mod, alternatives (`A (or B)`), version floors (`7.3+`), the owner's
//! `XXX - ` prefixes, the clean name of an archive and the learned section / prefix rules.
//!
//! Matching order (§1.4): a Nexus link in the line → `meta.ini` `modid`; a plugin file name →
//! the plugin list; `data/frameworks.json` names and aliases → the requirement engine's
//! presence check; then the words of the mod name (owner prefixes stripped, versions and
//! `SE / AE / NG` dropped, `D'oh` = `D-oh`), Jaccard ≥ 0.6, enabled mods first.

use std::collections::{BTreeMap, HashMap};

use crate::buildview::{BuildView, Presence};
use crate::data::Framework;
use crate::requirements::framework_status_of;
use crate::types::ReqStatus;

/// Words that never identify a mod.
const NOISE: &[&str] = &[
    "se", "ae", "sse", "le", "ng", "vr", "wip", "mod", "the", "a", "an", "of", "for", "and", "or", "by", "skyrim",
    "special", "edition", "anniversary", "version", "ver", "beta", "alpha", "standalone", "plus", "pack",
];

/// Names README authors use for frameworks of the table that are not in their names.
const ALIASES: &[(&str, &[&str])] = &[
    ("skse", &["SKSE", "SKSE64", "Skyrim Script Extender"]),
    ("address-library", &["Address Library", "Address Library for SKSE", "Address Library for SKSE Plugins"]),
    ("papyrusutil", &["PapyrusUtil", "PapyrusUtil SE", "Papyrus Util"]),
    ("skyui", &["SkyUI", "SkyUI SE"]),
    ("ostim", &["OStim", "OStim Standalone", "OStim SA", "OStim NG"]),
    ("jcontainers", &["JContainers", "JContainers SE"]),
    ("papyrus-extender", &["powerofthree's Papyrus Extender", "Papyrus Extender", "PO3 Papyrus Extender"]),
    ("mcm-helper", &["MCM Helper"]),
    ("racemenu", &["RaceMenu"]),
    ("uiextensions", &["UIExtensions", "UI Extensions"]),
    ("consoleutil", &["ConsoleUtil", "ConsoleUtilSSE", "ConsoleUtilSSE NG"]),
    ("sexlab", &["SexLab", "SexLab Framework"]),
    ("oar", &["Open Animation Replacer", "OAR"]),
    ("dar", &["Dynamic Animation Replacer", "DAR"]),
    ("pandora", &["Pandora", "Pandora Behaviour Engine", "Pandora Behavior Engine"]),
    ("nemesis", &["Nemesis", "Nemesis Unlimited Behavior Engine"]),
    ("bodyslide", &["BodySlide", "BodySlide and Outfit Studio"]),
    ("smp", &["FSMP", "HDT-SMP", "Faster HDT-SMP"]),
    ("cbpc", &["CBPC"]),
    ("spid", &["SPID", "Spell Perk Item Distributor"]),
    ("kid", &["KID", "Keyword Item Distributor"]),
    ("mfgfix", &["MfgFix", "Mfg Fix", "MFG Fix NG"]),
];

/// The owner's prefix of a mod name: `GMPL - OSubmissivePet` → `GMPL` (2–6 upper-case Latin
/// letters, then ` - `).
pub fn owner_prefix(name: &str) -> Option<&str> {
    let (p, rest) = name.split_once(" - ")?;
    let ok = (2..=6).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_uppercase()) && !rest.trim().is_empty();
    ok.then_some(p)
}

/// The name without the owner's prefix.
pub fn strip_prefix(name: &str) -> &str {
    match owner_prefix(name) {
        Some(p) => name[p.len() + 3..].trim(),
        None => name.trim(),
    }
}

fn is_version_word(w: &str) -> bool {
    let t = w.trim_start_matches('v');
    !t.is_empty() && t.starts_with(|c: char| c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '+')
}

/// Lower-case words of a mod name for matching: prefix stripped, versions, noise words and
/// punctuation dropped, `D'oh` = `D-oh` = `Doh`.
pub fn words(name: &str) -> Vec<String> {
    let base = strip_prefix(name).to_lowercase().replace(['\'', '’', '`'], "").replace("d-oh", "doh");
    let mut out: Vec<String> = Vec::new();
    for raw in base.split(|c: char| !(c.is_alphanumeric() || c == '.' || c == '+')) {
        let w = raw.trim_matches(|c: char| c == '.' || c == '+');
        if w.is_empty() || is_version_word(raw) || NOISE.contains(&w) {
            continue;
        }
        for part in w.split('.').filter(|p| !p.is_empty()) {
            if !out.iter().any(|o| o == part) {
                out.push(part.to_string());
            }
        }
    }
    out
}

/// Jaccard similarity of the word sets.
pub fn similarity(a: &[String], b: &[String]) -> f64 {
    let inter = a.iter().filter(|x| b.contains(x)).count();
    let union = a.len() + b.len() - inter;
    if union == 0 { 0.0 } else { inter as f64 / union as f64 }
}

/// Alternatives of a requirement line: `OSL Aroused (or SexLab Aroused NG)`, `A or B`, `A / B`
/// → both names; one name → empty.
pub fn alternatives(text: &str) -> Vec<String> {
    let t = strip_marks(text);
    let mut out: Vec<String> = Vec::new();
    let open = find_ci(t, "(or ").map(|i| (i, 4)).or_else(|| find_ci(t, "(или ").map(|i| (i, "(или ".len())));
    if let Some((open, skip)) = open {
        let close = t[open..].find(')').map_or(t.len(), |c| open + c);
        out.push(item_core(&t[..open]));
        out.push(item_core(&t[open + skip..close]));
    } else {
        let core = item_core(t);
        let parts: Vec<&str> = split_words(&core, &[" or ", " или ", " / "]);
        if parts.len() > 1 {
            out = parts.iter().map(|p| item_core(p)).collect();
        }
    }
    out.retain(|s| !s.is_empty());
    out
}

/// Case-insensitive search of a short pattern; a byte offset of `text` (always a boundary).
fn find_ci(text: &str, pat: &str) -> Option<usize> {
    let pat = pat.to_lowercase();
    text.char_indices().map(|(i, _)| i).find(|&i| {
        let mut a = text[i..].chars().flat_map(char::to_lowercase);
        pat.chars().all(|p| a.next() == Some(p))
    })
}

/// A line without its list mark / numbering.
pub fn strip_marks(text: &str) -> &str {
    let mut t = text.trim();
    t = t.trim_start_matches(['-', '*', '•', '+', '·', '–', '—', '>']).trim_start();
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && digits <= 2 && matches!(t.as_bytes().get(digits), Some(b'.') | Some(b')')) {
        t = t[digits + 1..].trim_start();
    }
    t
}

fn split_words<'a>(text: &'a str, seps: &[&str]) -> Vec<&'a str> {
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    for sep in seps {
        let mut from = 0;
        while from < text.len() {
            let Some(i) = find_ci(&text[from..], sep) else { break };
            cuts.push((from + i, sep.len()));
            from += i + sep.len();
            while from < text.len() && !text.is_char_boundary(from) {
                from += 1;
            }
        }
    }
    cuts.sort();
    let mut out = Vec::new();
    let mut at = 0;
    for (i, len) in cuts {
        if i >= at && text.is_char_boundary(i) && text.is_char_boundary(i + len) {
            out.push(&text[at..i]);
            at = i + len;
        }
    }
    out.push(&text[at..]);
    out
}

/// The version floor of a line: `ZaZ Animation Pack 8.0+` → `8.0`, `OStim 7.3 or newer`,
/// `v7.3 or later`, `>= 1.2`.
pub fn min_version(text: &str) -> Option<String> {
    let t = text.to_lowercase();
    let toks: Vec<&str> = t.split_whitespace().collect();
    for (i, w) in toks.iter().enumerate() {
        let w = w.trim_matches(|c: char| matches!(c, ',' | ';' | ':' | '(' | ')'));
        if let Some(v) = w.strip_suffix('+')
            && let Some(v) = crate::versions::clean(v)
        {
            return Some(v);
        }
        let next = toks.get(i + 1).copied().unwrap_or("");
        let next2 = toks.get(i + 2).copied().unwrap_or("");
        let later = next == "or" && (next2.starts_with("newer") || next2.starts_with("later") || next2.starts_with("higher") || next2.starts_with("above"));
        let ru_later = next == "и" && (next2.starts_with("выше") || next2.starts_with("новее"));
        if (later || ru_later) && let Some(v) = crate::versions::clean(w) {
            return Some(v);
        }
        if (w == ">=" || w == "≥") && let Some(v) = crate::versions::clean(next) {
            return Some(v);
        }
    }
    None
}

fn strip_floor(s: &str) -> String {
    let mut words: Vec<&str> = s.split_whitespace().collect();
    while let Some(last) = words.last() {
        let l = last.trim_matches(|c: char| c == ',' || c == ';');
        if l.ends_with('+') && crate::versions::clean(l.trim_end_matches('+')).is_some() {
            words.pop();
        } else {
            break;
        }
    }
    words.join(" ")
}

/// The name part of a README line: list marks, a trailing note after two spaces / ` - ` /
/// `:`, notes in brackets (`RaceMenu (for the body changes)`; an alternative `(or B)` stays), a
/// version floor and a trailing period removed (`OStim Standalone 7.3+   plus an animation
/// pack` → `OStim Standalone`).
pub fn item_core(text: &str) -> String {
    let t = strip_marks(text);
    let mut cut = t.len();
    for sep in ["   ", "  ", " - ", " – ", " — ", ": ", " (http", " http", " https"] {
        if let Some(i) = t.find(sep)
            && i > 0
        {
            cut = cut.min(i);
        }
    }
    let core = strip_notes(&t[..cut]);
    strip_floor(core.trim().trim_end_matches(['.', ',', ';']).trim())
}

/// `text` without its notes in brackets (`SkyUI (for the MCM)` → `SkyUI`); an alternative
/// `(or B)` / `(или B)` is kept, an unclosed bracket cuts the rest.
fn strip_notes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('(') {
        let inner = &rest[open + 1..];
        let alt = ["or ", "или "].iter().any(|p| inner.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)));
        let close = inner.find(')').map(|c| open + 1 + c);
        if alt {
            let end = close.map_or(rest.len(), |c| c + 1);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        out.push_str(rest[..open].trim_end());
        match close {
            Some(c) => rest = &rest[c + 1..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// A README line that names several requirements at once: `SKSE64 and Address Library`,
/// `SKSE + Address Library`, `A & B` → the names (notes in brackets dropped first). One name
/// (or a line with an alternative `(or B)`) → empty.
pub fn split_together(text: &str) -> Vec<String> {
    let t = strip_marks(text);
    if find_ci(t, "(or ").is_some() || find_ci(t, "(или ").is_some() {
        return Vec::new();
    }
    let core = item_core(t);
    let parts: Vec<String> = split_words(&core, &[" and ", " & ", " + ", " и "]).iter().map(|p| p.trim().to_string()).collect();
    if parts.len() < 2 || parts.iter().any(|p| words(p).is_empty()) {
        return Vec::new();
    }
    parts
}

/// `An XPMSE-style skeleton` → (`An XPMSE`, true): «something like X» — X or anything that does
/// its job, so the build may satisfy it with another mod and «missing» is never certain.
fn like_core(core: &str) -> (&str, bool) {
    match find_ci(core, "-style") {
        Some(i) if i > 0 => (&core[..i], true),
        _ => (core, false),
    }
}

/// How an item was matched (contract `ReadmeItem.match.how`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchHow {
    Nexus,
    Plugin,
    Framework,
    Name,
}

impl MatchHow {
    pub fn as_str(self) -> &'static str {
        match self {
            MatchHow::Nexus => "nexus",
            MatchHow::Plugin => "plugin",
            MatchHow::Framework => "framework",
            MatchHow::Name => "name",
        }
    }
}

/// The match of a README item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemMatch {
    /// Installed mod folder that satisfies it.
    pub mod_name: Option<String>,
    pub status: ReqStatus,
    pub how: Option<MatchHow>,
    /// The framework of the table it is (when matched by framework).
    pub framework: Option<String>,
    /// The mod satisfies it through a shim (another mod answering its API).
    pub shim: bool,
    /// The Nexus page of the known mod it is ([`KnownMod`], e.g. a starter-pack mod).
    pub nexus_id: Option<i64>,
}

impl ItemMatch {
    fn missing() -> ItemMatch {
        ItemMatch { mod_name: None, status: ReqStatus::Missing, how: None, framework: None, shim: false, nexus_id: None }
    }
}

/// A mod DXMod knows besides the frameworks table (the app fills it from the starter pack):
/// its names (`XPMSE`, `XP32 Maximum Skeleton Special Extended`), the Data files that show it is
/// in the build (plugins, DLLs, BSAs) and its Nexus page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnownMod {
    pub names: Vec<String>,
    pub files: Vec<String>,
    pub nexus_id: Option<i64>,
}

fn rank(s: ReqStatus) -> u8 {
    match s {
        ReqStatus::Ok => 3,
        ReqStatus::Disabled => 2,
        ReqStatus::Unknown => 1,
        ReqStatus::Missing => 0,
    }
}

/// An installed mod for matching.
#[derive(Debug, Clone, Default)]
pub struct ModRef {
    pub name: String,
    pub enabled: bool,
    pub mod_id: Option<i64>,
    /// `meta.ini` version (dates included; floors skip them).
    pub version: Option<String>,
}

/// What the matcher looks at.
pub struct Matcher<'a> {
    pub mods: &'a [ModRef],
    pub build: &'a BuildView,
    pub frameworks: &'a [Framework],
    /// Mods DXMod knows besides the frameworks table ([`Matcher::with_known`]).
    pub known: &'a [KnownMod],
    words: Vec<Vec<String>>,
}

impl<'a> Matcher<'a> {
    pub fn new(mods: &'a [ModRef], build: &'a BuildView, frameworks: &'a [Framework]) -> Matcher<'a> {
        let words = mods.iter().map(|m| words(&m.name)).collect();
        Matcher { mods, build, frameworks, known: &[], words }
    }

    /// The matcher that also knows `known` (looked at after the frameworks table, before the
    /// installed mods' names).
    pub fn with_known(mut self, known: &'a [KnownMod]) -> Matcher<'a> {
        self.known = known;
        self
    }

    fn by_mod_id(&self, id: i64) -> Option<&ModRef> {
        let found: Vec<&ModRef> = self.mods.iter().filter(|m| m.mod_id == Some(id)).collect();
        found.iter().find(|m| m.enabled).or(found.first()).copied()
    }

    /// The installed mod whose name's words are closest to `item_words` (Jaccard ≥ 0.6, an
    /// enabled one first): (index, enabled).
    fn by_words(&self, item_words: &[String]) -> Option<(usize, bool)> {
        let mut best: Option<(f64, bool, usize)> = None;
        for (i, w) in self.words.iter().enumerate() {
            let s = similarity(w, item_words);
            if s < 0.6 {
                continue;
            }
            let key = (s, self.mods[i].enabled, i);
            if best.is_none_or(|b| (key.1, key.0) > (b.1, b.0)) {
                best = Some(key);
            }
        }
        best.map(|(_, enabled, i)| (i, enabled))
    }

    /// Matches one name (no alternatives). «An X-style thing» is matched as X and is never
    /// certainly missing (another mod may do X's job).
    pub fn match_name(&self, line: &str) -> ItemMatch {
        let core = item_core(line);
        let (name, like) = like_core(&core);
        let mut m = self.match_core(line, &core, name);
        if like && m.status == ReqStatus::Missing {
            m.status = ReqStatus::Unknown;
        }
        m
    }

    fn match_core(&self, line: &str, core: &str, name: &str) -> ItemMatch {
        // 1. A Nexus link.
        let lower = line.to_lowercase();
        if let Some(i) = lower.find("nexusmods.com/skyrimspecialedition/mods/") {
            let rest = &lower[i + "nexusmods.com/skyrimspecialedition/mods/".len()..];
            let id: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(id) = id.parse::<i64>()
                && let Some(m) = self.by_mod_id(id)
            {
                return ItemMatch {
                    mod_name: Some(m.name.clone()),
                    status: if m.enabled { ReqStatus::Ok } else { ReqStatus::Disabled },
                    how: Some(MatchHow::Nexus),
                    ..ItemMatch::missing()
                };
            }
        }
        // 2. A plugin file name.
        for w in core.split_whitespace().chain(line.split_whitespace()) {
            let w = w.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';' | '"' | '\'' | '«' | '»'));
            if crate::plugin::is_plugin_name(w) {
                let (status, provider) = match self.build.plugin(w) {
                    Presence::Enabled(m) => (ReqStatus::Ok, m),
                    Presence::Disabled(m) => (ReqStatus::Disabled, m),
                    Presence::Missing => (ReqStatus::Missing, None),
                    Presence::Unknown => (ReqStatus::Unknown, None),
                };
                return ItemMatch { mod_name: provider, status, how: Some(MatchHow::Plugin), ..ItemMatch::missing() };
            }
        }
        let item_words = words(name);
        if item_words.is_empty() {
            return ItemMatch { status: ReqStatus::Unknown, ..ItemMatch::missing() };
        }
        // 3. Frameworks (names and aliases).
        if let Some(fw) = framework_by_words(&item_words, self.frameworks) {
            let (status, provider) = framework_status_of(fw, self.build);
            let shim = crate::requirements::shim_provider(fw, self.build);
            return ItemMatch {
                mod_name: shim.clone().or(provider),
                status,
                how: Some(MatchHow::Framework),
                framework: Some(fw.id.clone()),
                shim: shim.is_some(),
                nexus_id: None,
            };
        }
        // 3b. Mods DXMod knows (the starter pack).
        if let Some(k) = known_by_words(&item_words, self.known) {
            return self.known_state(k);
        }
        // 4. Words of the mod names (enabled first, then the closest).
        match self.by_words(&item_words) {
            Some((i, enabled)) => ItemMatch {
                mod_name: Some(self.mods[i].name.clone()),
                status: if enabled { ReqStatus::Ok } else { ReqStatus::Disabled },
                how: Some(MatchHow::Name),
                ..ItemMatch::missing()
            },
            None => ItemMatch::missing(),
        }
    }

    /// A known mod in the build: its files, else its Nexus id in `meta.ini`, else its names.
    /// Missing only when it has files and none is in the build; without files, unknown.
    fn known_state(&self, k: &KnownMod) -> ItemMatch {
        let mut best = Presence::Unknown;
        for f in &k.files {
            best = best.best(self.build.data_file(f));
            if matches!(best, Presence::Enabled(_)) {
                break;
            }
        }
        if !matches!(best, Presence::Enabled(_))
            && let Some(m) = k.nexus_id.and_then(|id| self.by_mod_id(id))
        {
            best = best.best(if m.enabled { Presence::Enabled(Some(m.name.clone())) } else { Presence::Disabled(Some(m.name.clone())) });
        }
        if !matches!(best, Presence::Enabled(_)) {
            for (i, enabled) in k.names.iter().filter_map(|n| self.by_words(&words(n))) {
                let name = Some(self.mods[i].name.clone());
                best = best.best(if enabled { Presence::Enabled(name) } else { Presence::Disabled(name) });
            }
        }
        let (status, mod_name) = match best {
            Presence::Enabled(m) => (ReqStatus::Ok, m),
            Presence::Disabled(m) => (ReqStatus::Disabled, m),
            Presence::Missing => (ReqStatus::Missing, None),
            Presence::Unknown => (ReqStatus::Unknown, None),
        };
        ItemMatch { mod_name, status, how: Some(MatchHow::Framework), framework: None, shim: false, nexus_id: k.nexus_id }
    }

    /// Matches a README line with its alternatives: the best state wins (one satisfied = ok).
    pub fn match_item(&self, line: &str) -> ItemMatch {
        let alts = alternatives(line);
        if alts.is_empty() {
            return self.match_name(line);
        }
        alts.iter().map(|a| self.match_name(a)).max_by_key(|m| rank(m.status)).unwrap_or_else(ItemMatch::missing)
    }

    /// A README requirement line: [`Matcher::match_item`], but a name none of the sure ways
    /// found (a Nexus link, the plugin list, the frameworks table, the known mods, an installed
    /// mod's name) is `unknown`, not `missing`: README authors name mods their own way
    /// («BakaFactory animations converted for OStim» may be installed as «ANIM - …»).
    pub fn match_readme(&self, line: &str) -> ItemMatch {
        let sure = |mut m: ItemMatch| {
            if m.status == ReqStatus::Missing && m.how.is_none() {
                m.status = ReqStatus::Unknown;
            }
            m
        };
        let alts = alternatives(line);
        if alts.is_empty() {
            return sure(self.match_name(line));
        }
        alts.iter().map(|a| sure(self.match_name(a))).max_by_key(|m| rank(m.status)).unwrap_or_else(ItemMatch::missing)
    }

    /// The `meta.ini` version of a matched mod (not a date).
    pub fn version_of(&self, mod_name: &str) -> Option<&str> {
        self.mods
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(mod_name))
            .and_then(|m| m.version.as_deref())
            .filter(|v| !crate::versions::is_date_version(v))
    }
}

/// The same name: equal word sets.
fn same_words(a: &[String], b: &[String]) -> bool {
    !a.is_empty() && (a == b || similarity(a, b) >= 0.99)
}

/// The known mod `item_words` names (one of its names, word for word).
fn known_by_words<'k>(item_words: &[String], known: &'k [KnownMod]) -> Option<&'k KnownMod> {
    known.iter().find(|k| k.names.iter().any(|n| same_words(&words(n), item_words)))
}

/// The framework of `frameworks` a requirement's name means (its name, its aliases in the table
/// or here; the words must match), e.g. «PapyrusUtil SE 4.6+» → `papyrusutil`.
pub fn framework_named<'f>(name: &str, frameworks: &'f [Framework]) -> Option<&'f Framework> {
    framework_by_words(&words(&item_core(name)), frameworks)
}

fn framework_by_words<'f>(item_words: &[String], frameworks: &'f [Framework]) -> Option<&'f Framework> {
    if item_words.is_empty() {
        return None;
    }
    frameworks.iter().find(|fw| {
        let mut names: Vec<&str> = vec![fw.name.as_str()];
        names.extend(fw.aliases.iter().map(String::as_str));
        if let Some((_, a)) = ALIASES.iter().find(|(id, _)| *id == fw.id) {
            names.extend(a.iter());
        }
        // `Spell Perk Item Distributor (SPID)` also as written without its brackets.
        names.iter().any(|n| same_words(&words(n), item_words) || (n.contains('(') && same_words(&words(&strip_notes(n)), item_words)))
    })
}

/// Clean name of an archive (rule c of §1.8): version, `WIP`, Nexus id / timestamp dropped,
/// `_` → space: `OSubmissivePet-WIP-v0.2.7` → `OSubmissivePet`.
pub fn clean_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let stem = match base.rsplit_once('.') {
        Some((s, e)) if matches!(e.to_ascii_lowercase().as_str(), "7z" | "zip" | "rar") => s,
        _ => base,
    };
    let spaced = stem.replace('_', " ");
    let mut kept: Vec<&str> = Vec::new();
    for part in spaced.split(['-', ' ']) {
        let p = part.trim();
        let l = p.to_lowercase();
        if p.is_empty() || l == "wip" || l == "w.i.p." || is_version_word(&l) || (p.len() >= 4 && p.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        kept.push(p);
    }
    let out = kept.join(" ");
    if out.trim().is_empty() { stem.trim().to_string() } else { out }
}

/// A mod of the list for the learned rules.
#[derive(Debug, Clone)]
pub struct ListMod {
    pub name: String,
    /// Display name of the section it sits in.
    pub section: Option<String>,
    /// Framework ids it needs (masters of its plugins, scripts).
    pub needs: Vec<String>,
}

/// Rule (a) of §1.8: the section most mods needing framework `fw` sit in (≥ 70 % and ≥ 5 of
/// them): (section, mods there, mods needing it).
pub fn section_by_dependency(mods: &[ListMod], fw: &str) -> Option<(String, usize, usize)> {
    let needing: Vec<&ListMod> = mods.iter().filter(|m| m.needs.iter().any(|n| n == fw)).collect();
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for m in &needing {
        if let Some(s) = &m.section {
            *by.entry(s.as_str()).or_default() += 1;
        }
    }
    let (s, n) = by.into_iter().max_by_key(|(s, n)| (*n, std::cmp::Reverse(*s)))?;
    (n >= 5 && n * 10 >= needing.len() * 7).then(|| (s.to_string(), n, needing.len()))
}

/// Owner prefixes of a section: (mods, prefixed mods, count by prefix, most used first).
pub fn section_prefixes(mods: &[ListMod], section: &str) -> (usize, usize, Vec<(String, usize)>) {
    let mut total = 0;
    let mut by: HashMap<String, usize> = HashMap::new();
    for m in mods.iter().filter(|m| m.section.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(section))) {
        total += 1;
        if let Some(p) = owner_prefix(&m.name) {
            *by.entry(p.to_string()).or_default() += 1;
        }
    }
    let prefixed = by.values().sum();
    let mut v: Vec<(String, usize)> = by.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    (total, prefixed, v)
}

/// The owner's prefix for a DXMod category (quests / gameplay → GMPL, animations → ANIM,
/// frameworks → BASE, audio → SOUND, patches → PATCH, settings / fixes → SYS).
fn prefix_for_category(category: &str) -> Option<&'static str> {
    Some(match category {
        "quests" | "gameplay" | "characters-npc" | "cities-locations" => "GMPL",
        "animations" => "ANIM",
        "frameworks" => "BASE",
        "audio" => "SOUND",
        "patches" => "PATCH",
        "fixes" | "ui" => "SYS",
        _ => return None,
    })
}

/// Rule (b) of §1.8: when ≥ 80 % of `section`'s mods carry an owner prefix, the prefix for a
/// mod of `category`: the conventional one when the section uses it, else the section's most
/// used. `None` when the section does not prefix its mods.
pub fn learned_prefix(mods: &[ListMod], section: &str, category: &str) -> Option<String> {
    let (total, prefixed, by) = section_prefixes(mods, section);
    if total == 0 || prefixed * 10 < total * 8 {
        return None;
    }
    if let Some(p) = prefix_for_category(category)
        && by.iter().any(|(x, _)| x == p)
    {
        return Some(p.to_string());
    }
    by.first().map(|(p, _)| p.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::frameworks_including_pending;

    #[test]
    fn prefixes_words_and_clean_names() {
        assert_eq!(owner_prefix("GMPL - OSubmissivePet"), Some("GMPL"));
        assert_eq!(owner_prefix("SOUND - Moans"), Some("SOUND"));
        assert_eq!(owner_prefix("Wine Duchess - 4K"), None);
        assert_eq!(owner_prefix("FUZZBEED - "), None);
        assert_eq!(strip_prefix("BASE - OStim Standalone"), "OStim Standalone");
        assert_eq!(words("BASE - ZaZ Animation Pack 8.0+ SE"), ["zaz", "animation"]);
        assert_eq!(words("Fuz Ro D'oh"), ["fuz", "ro", "doh"]);
        assert_eq!(words("Fuz Ro D-oh"), ["fuz", "ro", "doh"]);
        assert_eq!(clean_name("OSubmissivePet-WIP-v0.2.7.zip"), "OSubmissivePet");
        assert_eq!(clean_name("CurseOfLife_V5.0.2.zip"), "CurseOfLife");
        assert_eq!(clean_name("Wine Duchess 4k-158632-1-3-1776607878.7z"), "Wine Duchess 4k");
        assert_eq!(clean_name("1.2.zip"), "1.2");
    }

    #[test]
    fn items_alternatives_and_floors() {
        assert_eq!(item_core("  OStim Standalone 7.3+          plus an animation pack (OpenAnimations RE)"), "OStim Standalone");
        assert_eq!(item_core("- SkyUI"), "SkyUI");
        assert_eq!(item_core("2) PapyrusUtil SE - for storage"), "PapyrusUtil SE");
        assert_eq!(alternatives("OSL Aroused   (or SexLab Aroused NG)"), ["OSL Aroused", "SexLab Aroused NG"]);
        assert_eq!(alternatives("Nemesis or Pandora"), ["Nemesis", "Pandora"]);
        assert_eq!(alternatives("CBBE / 3BA"), ["CBBE", "3BA"]);
        assert!(alternatives("Address Library for SKSE Plugins").is_empty());
        assert_eq!(min_version("ZaZ Animation Pack 8.0+").as_deref(), Some("8.0"));
        assert_eq!(min_version("OStim Standalone 7.3+   plus").as_deref(), Some("7.3"));
        assert_eq!(min_version("SKSE 2.2.3 or newer").as_deref(), Some("2.2.3"));
        assert_eq!(min_version("PapyrusUtil >= 4.4").as_deref(), Some("4.4"));
        assert_eq!(min_version("SkyUI"), None);
        // Notes in brackets go, an alternative stays.
        assert_eq!(item_core("- RaceMenu (for the body changes)"), "RaceMenu");
        assert_eq!(item_core("SkyUI (for the MCM)."), "SkyUI");
        assert_eq!(item_core("An XPMSE-style skeleton (belly, breast and butt bones)"), "An XPMSE-style skeleton");
        assert_eq!(item_core("OSL Aroused (or SexLab Aroused NG)"), "OSL Aroused (or SexLab Aroused NG)");
        assert_eq!(item_core("Foo (unclosed note"), "Foo");
        // Several mods on one line.
        assert_eq!(split_together("- SKSE64 and Address Library"), ["SKSE64", "Address Library"]);
        assert_eq!(split_together("SKSE + Address Library"), ["SKSE", "Address Library"]);
        assert_eq!(split_together("RaceMenu & SkyUI (for the MCM)"), ["RaceMenu", "SkyUI"]);
        assert!(split_together("Estrus - OStim Edition 0.2.2 or newer (the tentacle, machine and creature scenes)").is_empty());
        assert!(split_together("Pandora (or Nemesis) and FNIS").is_empty());
        assert!(split_together("PapyrusUtil SE").is_empty());
        assert_eq!(like_core("An XPMSE-style skeleton"), ("An XPMSE", true));
        assert_eq!(like_core("XPMSE"), ("XPMSE", false));
    }

    #[test]
    fn readme_names_never_falsely_missing_and_known_mods() {
        let ms = mods();
        let build = BuildView::unknown();
        let fw = frameworks_including_pending().to_vec();
        let known = vec![KnownMod {
            names: vec!["XP32 Maximum Skeleton Special Extended - XPMSSE".into(), "XPMSSE".into(), "XPMSE".into()],
            files: vec!["XPMSE.esp".into()],
            nexus_id: Some(1988),
        }];
        let m = Matcher::new(&ms, &build, &fw).with_known(&known);
        // Brackets: the framework, not a miss.
        assert_eq!(m.match_readme("RaceMenu (for the body changes)").framework.as_deref(), Some("racemenu"));
        assert_eq!(m.match_readme("SkyUI (for the MCM)").framework.as_deref(), Some("skyui"));
        // «X-style»: the known mod X (no build here: unknown), its Nexus page kept.
        let r = m.match_readme("An XPMSE-style skeleton (belly, breast and butt bones)");
        assert_eq!((r.status, r.how, r.nexus_id), (ReqStatus::Unknown, Some(MatchHow::Framework), Some(1988)));
        // A name nobody knows: unknown for a README line, missing for a plain look-up.
        assert_eq!(m.match_readme("BakaFactory animations converted for OStim").status, ReqStatus::Unknown);
        assert_eq!(m.match_readme("Submissive Lola").status, ReqStatus::Unknown);
        assert_eq!(m.match_item("Submissive Lola").status, ReqStatus::Missing);
        // A known mod with its files absent is missing (with a build), never with «-style».
        let ms2: Vec<ModRef> = Vec::new();
        let none_known = BuildView { known: true, ..BuildView::default() };
        let m2 = Matcher::new(&ms2, &none_known, &fw).with_known(&known);
        assert_eq!(m2.match_readme("XPMSE").status, ReqStatus::Missing);
        assert_eq!(m2.match_readme("An XPMSE-style skeleton").status, ReqStatus::Unknown);
        // An installed mod by the known mod's long name.
        let ms3 = vec![ModRef { name: "BASE - XP32 Maximum Skeleton Special Extended".into(), enabled: true, ..ModRef::default() }];
        let m3 = Matcher::new(&ms3, &none_known, &fw).with_known(&known);
        let r = m3.match_readme("XPMSE");
        assert_eq!((r.status, r.mod_name.as_deref()), (ReqStatus::Ok, Some("BASE - XP32 Maximum Skeleton Special Extended")));
    }

    fn mods() -> Vec<ModRef> {
        let m = |n: &str, e: bool, id: Option<i64>, v: Option<&str>| ModRef { name: n.into(), enabled: e, mod_id: id, version: v.map(str::to_string) };
        vec![
            m("BASE - ZaZ Animation Pack 8.0+ SE", true, None, Some("8.0+ SE2023")),
            m("GMPL - SLO Aroused NG", true, Some(151502), Some("3.1.7.0")),
            m("SkyrimNet Conf", false, None, None),
            m("SkyrimNet Beta 28", false, None, None),
            m("BASE - OMind", true, None, Some("0.8.0")),
            m("XPMSSE - Nemesis - Script Fix", true, None, None),
        ]
    }

    #[test]
    fn matching_by_nexus_name_and_status() {
        let ms = mods();
        let build = BuildView::unknown();
        let fw: Vec<Framework> = Vec::new();
        let m = Matcher::new(&ms, &build, &fw);
        let r = m.match_item("SLO Aroused NG https://www.nexusmods.com/skyrimspecialedition/mods/151502");
        assert_eq!((r.mod_name.as_deref(), r.status, r.how), (Some("GMPL - SLO Aroused NG"), ReqStatus::Ok, Some(MatchHow::Nexus)));
        let r = m.match_item("ZaZ Animation Pack 8.0+");
        assert_eq!((r.mod_name.as_deref(), r.how), (Some("BASE - ZaZ Animation Pack 8.0+ SE"), Some(MatchHow::Name)));
        let r = m.match_item("OMind");
        assert_eq!(r.mod_name.as_deref(), Some("BASE - OMind"));
        let r = m.match_item("SkyrimNet");
        assert_eq!((r.status, r.how), (ReqStatus::Disabled, Some(MatchHow::Name)));
        let r = m.match_item("Submissive Lola");
        assert_eq!((r.mod_name, r.status), (None, ReqStatus::Missing));
        // A plugin name is looked up in the plugin list (no build: unknown).
        let r = m.match_item("Requires OStim.esp");
        assert_eq!((r.status, r.how), (ReqStatus::Unknown, Some(MatchHow::Plugin)));
        // «Nemesis» alone does not match «XPMSSE - Nemesis - Script Fix» (§1.4: the one wrong
        // match of the research).
        assert_eq!(m.match_item("Nemesis").mod_name, None);
        assert_eq!(m.version_of("BASE - OMind"), Some("0.8.0"));
    }

    #[test]
    fn matching_through_frameworks_and_aliases() {
        let ms = mods();
        let build = BuildView::unknown();
        let fw = frameworks_including_pending().to_vec();
        let m = Matcher::new(&ms, &build, &fw);
        for (line, id) in [
            ("SKSE64", "skse"),
            ("Address Library for SKSE Plugins", "address-library"),
            ("PapyrusUtil SE", "papyrusutil"),
            ("SkyUI", "skyui"),
            ("OStim Standalone 7.3+", "ostim"),
            ("Fuz Ro D-oh.", "fuz-ro-doh"),
            ("OSL Aroused", "osl-aroused"),
        ] {
            let r = m.match_item(line);
            assert_eq!((r.how, r.framework.as_deref()), (Some(MatchHow::Framework), Some(id)), "{line}");
        }
        let r = m.match_item("OSL Aroused   (or SexLab Aroused NG)");
        assert_eq!(r.how, Some(MatchHow::Framework));
    }

    #[test]
    fn learned_section_and_prefix() {
        let lm = |n: &str, s: &str, needs: &[&str]| ListMod { name: n.into(), section: Some(s.into()), needs: needs.iter().map(|x| x.to_string()).collect() };
        let mut list: Vec<ListMod> = (0..6).map(|i| lm(&format!("GMPL - Quest {i}"), "OSTIM", &["ostim"])).collect();
        list.push(lm("ANIM - Pack", "OSTIM", &["ostim"]));
        list.push(lm("BASE - OStim Standalone", "OSTIM", &[]));
        list.push(lm("Other OStim user", "ДОПОЛНИТЕЛЬНЫЕ МОДЫ", &["ostim"]));
        list.push(lm("Unprefixed", "СЮЖЕТЫ", &[]));
        assert_eq!(section_by_dependency(&list, "ostim"), Some(("OSTIM".to_string(), 7, 8)));
        assert_eq!(section_by_dependency(&list, "sexlab"), None);
        assert_eq!(learned_prefix(&list, "OSTIM", "quests").as_deref(), Some("GMPL"));
        assert_eq!(learned_prefix(&list, "OSTIM", "animations").as_deref(), Some("ANIM"));
        assert_eq!(learned_prefix(&list, "OSTIM", "textures").as_deref(), Some("GMPL"));
        assert_eq!(learned_prefix(&list, "СЮЖЕТЫ", "quests"), None);
        // Fewer than 5 mods: no rule.
        assert_eq!(section_by_dependency(&list[..3], "ostim"), None);
    }
}
