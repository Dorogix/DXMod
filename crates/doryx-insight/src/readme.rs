//! README reader of «Помощник установки» (design note §4): finds the documents of an archive or
//! a mod folder, decodes them (BOM, UTF-16, UTF-8, CP1251 / CP1252; txt / md / html / rtf /
//! bbcode / docx; pdf is listed with `text: null`), splits them into sections by their headings
//! (EN + RU keywords), takes the items of the requirement / optional / conflict sections
//! (alternatives, version floors) and the sentences that matter wherever they are (before
//! uninstalling, rebuild Pandora / BodySlide, load order, coming from an old version, a new
//! game). Rule-based: no translation, no AI; the original lines are kept.
//!
//! Untrusted input: every document is capped (2 MiB read, 64 KiB of text kept, 200 lines per
//! section) and nothing panics on malformed bytes.

use serde::Serialize;

use crate::names::{ItemMatch, MatchHow, Matcher, alternatives, item_core, min_version, split_together};
use crate::types::ReqStatus;

/// Largest document read.
pub const MAX_DOC_BYTES: u64 = 2 << 20;
/// Text kept per document.
pub const MAX_TEXT: usize = 64 << 10;
/// Documents per archive.
pub const MAX_DOCS: usize = 16;
/// Lines kept per section.
const MAX_SECTION_LINES: usize = 200;

/// `ReadmeDoc.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DocKind {
    Readme,
    Licence,
    Changelog,
    FomodInfo,
}

/// `ReadmeDoc.format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DocFormat {
    Txt,
    Md,
    Html,
    Rtf,
    Docx,
    Pdf,
    Bbcode,
}

/// `ReadmeSection.category`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    Requirements,
    Optional,
    Conflicts,
    Install,
    Start,
    Uninstall,
    Update,
    LoadOrder,
    Rebuild,
    Faq,
    Other,
}

/// `ReadmeItem.match`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MatchView {
    #[serde(rename = "mod")]
    pub mod_name: Option<String>,
    pub status: ReqStatus,
    pub how: Option<&'static str>,
}

/// `ReadmeItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub text: String,
    pub alternatives: Vec<String>,
    pub min_version: Option<String>,
    #[serde(rename = "match")]
    pub matched: MatchView,
    /// The matched mod's version is below `min_version` (not part of the contract).
    #[serde(skip)]
    pub too_old: Option<String>,
    /// Satisfied through a shim mod (not part of the contract).
    #[serde(skip)]
    pub shim: bool,
    /// The matched framework of the table (not part of the contract).
    #[serde(skip)]
    pub framework: Option<String>,
    /// The Nexus page of the known mod it matched (not part of the contract).
    #[serde(skip)]
    pub nexus_id: Option<i64>,
}

impl Item {
    /// An unmatched item of `text`.
    pub fn new(text: String) -> Item {
        Item {
            alternatives: alternatives(&text),
            min_version: min_version(&text),
            text,
            matched: MatchView { mod_name: None, status: ReqStatus::Unknown, how: None },
            too_old: None,
            shim: false,
            framework: None,
            nexus_id: None,
        }
    }

    fn set_match(&mut self, r: ItemMatch, m: &Matcher) {
        self.too_old = match (&self.min_version, &r.mod_name) {
            (Some(min), Some(name)) => m.version_of(name).filter(|v| crate::versions::at_least(v, min) == Some(false)).map(str::to_string),
            _ => None,
        };
        self.shim = r.shim;
        self.framework = r.framework.clone();
        self.nexus_id = r.nexus_id;
        self.matched = MatchView { mod_name: r.mod_name, status: r.status, how: r.how.map(|h| h.as_str()) };
    }
}

/// `ReadmeSection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub category: Category,
    pub heading: Option<String>,
    /// 1-based line of the heading (or of the sentence).
    pub line: usize,
    pub lines: Vec<String>,
    pub items: Vec<Item>,
    /// A sentence found outside a section of its category (not part of the contract).
    #[serde(skip)]
    pub inline: bool,
    /// A changelog section (shown as `other`; not part of the contract).
    #[serde(skip)]
    pub changelog: bool,
}

/// `ReadmeDoc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Doc {
    pub path: String,
    pub kind: DocKind,
    pub format: DocFormat,
    pub encoding: String,
    pub text: Option<String>,
    pub sections: Vec<Section>,
}

impl Doc {
    /// Sections of a category (heading sections first).
    pub fn of(&self, c: Category) -> impl Iterator<Item = &Section> {
        self.sections.iter().filter(move |s| s.category == c)
    }

    /// Fills the matches of every item. Requirement and optional lines: a name no sure way finds
    /// is `unknown` ([`Matcher::match_readme`]), and a line naming several mods
    /// (`SKSE64 and Address Library`) becomes one item per mod when each of them is known for
    /// sure (a framework, a known mod, a plugin, a Nexus link) or the whole line matched nothing
    /// («Sounds and Moans for OStim» found by its name stays one item). Conflict lines keep «not
    /// found» as `missing` (nothing to warn about).
    pub fn match_items(&mut self, m: &Matcher) {
        let sure = |r: &ItemMatch| matches!(r.how, Some(MatchHow::Framework | MatchHow::Plugin | MatchHow::Nexus));
        for s in &mut self.sections {
            if !matches!(s.category, Category::Requirements | Category::Optional) {
                for it in &mut s.items {
                    it.set_match(m.match_item(&it.text), m);
                }
                continue;
            }
            let mut out: Vec<Item> = Vec::with_capacity(s.items.len());
            for mut it in std::mem::take(&mut s.items) {
                let whole = m.match_readme(&it.text);
                let parts: Vec<(Item, ItemMatch)> = split_together(&it.text)
                    .into_iter()
                    .map(|p| {
                        let r = m.match_readme(&p);
                        (Item::new(p), r)
                    })
                    .collect();
                if parts.is_empty() || !(whole.how.is_none() || parts.iter().all(|(_, r)| sure(r))) {
                    it.set_match(whole, m);
                    out.push(it);
                    continue;
                }
                for (mut part, r) in parts {
                    if out.iter().any(|o| o.text.eq_ignore_ascii_case(&part.text)) {
                        continue;
                    }
                    part.set_match(r, m);
                    out.push(part);
                }
            }
            s.items = out;
        }
    }
}

// ------------------------------------------------------------------------------- finding

/// A document found by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub kind: DocKind,
    pub format: DocFormat,
    /// A `.txt` without a README word: kept only when its text reads as prose ([`is_prose`]).
    pub prose_check: bool,
}

const README_WORDS: &[&str] = &[
    "readme", "read me", "read_me", "read-me", "liesmich", "прочти", "прочитай", "описание", "инструкция", "changelog",
    "install", "faq", "guide", "manual", "requirements", "установка", "changes",
];

/// Folders whose `.txt` files are content, not documents (MO2's Data folders and a few more).
const DATA_DIRS: &[&str] = &[
    "fonts", "interface", "menus", "meshes", "music", "scripts", "shaders", "sound", "strings", "textures", "trees",
    "video", "facegen", "materials", "skse", "distantlod", "asi", "tools", "mcm", "distantland", "mits", "dllplugins",
    "calientetools", "netscriptframework", "shadersfx", "nemesis_engine", "platform", "grass", "lightplacer",
    "mainmenuwallpapers", "mainmenuvideo", "pbrmaterialobjects", "pbrnifpatcher", "pbrtexturesets", "pandora_engine",
    "seq", "lodsettings", "dialogueviews", "source", "root", "prismaui", "bashtags", "sam", "views", "fomod",
];

/// Whether an archive / mod path is a document, and which.
pub fn find(path: &str, size: u64) -> Option<Found> {
    if size > MAX_DOC_BYTES {
        return None;
    }
    let l = path.replace('\\', "/").to_lowercase();
    let name = l.rsplit('/').next().unwrap_or(&l);
    let (stem, ext) = name.rsplit_once('.')?;
    let format = match ext {
        "txt" | "nfo" => DocFormat::Txt,
        "md" | "markdown" => DocFormat::Md,
        "html" | "htm" => DocFormat::Html,
        "rtf" => DocFormat::Rtf,
        "docx" => DocFormat::Docx,
        "pdf" => DocFormat::Pdf,
        _ => return None,
    };
    // Translation files (`mod_english.txt`) are content.
    const LANGS: &[&str] = &["english", "russian", "french", "german", "italian", "spanish", "polish", "czech", "japanese", "chinese"];
    if LANGS.iter().any(|g| stem.ends_with(&format!("_{g}"))) {
        return None;
    }
    let dirs: Vec<&str> = l.split('/').collect();
    let in_data = dirs[..dirs.len() - 1].iter().any(|d| DATA_DIRS.contains(d));
    let readme_word = README_WORDS.iter().any(|w| stem.contains(w));
    let kind = if ["license", "licence", "copying", "notice", "exceptions", "third-party", "third_party", "thirdparty"]
        .iter()
        .any(|w| stem.contains(w))
        || stem == "credits"
    {
        DocKind::Licence
    } else if stem.contains("change") || stem.contains("history") {
        DocKind::Changelog
    } else {
        DocKind::Readme
    };
    if readme_word || kind != DocKind::Readme {
        return Some(Found { kind, format, prose_check: false });
    }
    if in_data {
        return None;
    }
    Some(Found { kind, format, prose_check: format == DocFormat::Txt })
}

/// At least 30 % of the non-empty lines are sentences of five words or more (rules out config
/// lists that slipped through: `ControlMap_Custom.txt`, `seasons.txt`).
pub fn is_prose(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() {
        return false;
    }
    let sentences = lines
        .iter()
        .filter(|l| {
            let words = l.split_whitespace().filter(|w| w.chars().any(char::is_alphabetic)).count();
            words >= 5 && !l.contains('=') && !l.starts_with(['#', ';', '{', '['])
        })
        .count();
    sentences * 10 >= lines.len() * 3
}

// ------------------------------------------------------------------------------ decoding

/// Decodes text bytes: BOM (UTF-8, UTF-16 LE / BE), UTF-16 without BOM (zero bytes), strict
/// UTF-8, else CP1251 when more than 5 % of the bytes are ≥ 0xC0, else CP1252.
pub fn decode(bytes: &[u8]) -> (String, &'static str) {
    let utf16 = |body: &[u8], le: bool| -> String {
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| if le { u16::from_le_bytes(*c) } else { u16::from_be_bytes(*c) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(b) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        return (String::from_utf8_lossy(b).into_owned(), "utf-8");
    }
    if let Some(b) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return (utf16(b, true), "utf-16le");
    }
    if let Some(b) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return (utf16(b, false), "utf-16be");
    }
    let sample = &bytes[..bytes.len().min(4096)];
    if sample.len() >= 4 {
        let zeros_odd = sample.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
        let zeros_even = sample.iter().step_by(2).filter(|&&b| b == 0).count();
        let half = sample.len() / 2;
        if zeros_odd * 3 >= half && zeros_even * 10 < half {
            return (utf16(bytes, true), "utf-16le");
        }
        if zeros_even * 3 >= half && zeros_odd * 10 < half {
            return (utf16(bytes, false), "utf-16be");
        }
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_string(), "utf-8");
    }
    let high = bytes.iter().filter(|&&b| b >= 0xC0).count();
    if high * 20 > bytes.len() {
        (cp1251(bytes), "windows-1251")
    } else {
        (cp1252(bytes), "windows-1252")
    }
}

fn cp1251(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0..=0x7F => b as char,
            0xC0..=0xFF => char::from_u32(0x0410 + (b as u32 - 0xC0)).unwrap_or('?'),
            0xA8 => 'Ё',
            0xB8 => 'ё',
            0x96 => '–',
            0x97 => '—',
            0x93 | 0x94 => '"',
            0x91 | 0x92 => '\'',
            0x85 => '…',
            0xAB => '«',
            0xBB => '»',
            0xB9 => '№',
            0xA0 => ' ',
            _ => '?',
        })
        .collect()
}

fn cp1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0x80 => '€',
            0x85 => '…',
            0x91 | 0x92 => '\'',
            0x93 | 0x94 => '"',
            0x96 => '–',
            0x97 => '—',
            0x99 => '™',
            // The other C1 bytes have no (or no useful) CP1252 character.
            b if (0x80..=0x9F).contains(&b) => '?',
            _ => b as char,
        })
        .collect()
}

/// A line of a converted document: its text and a heading level from the markup (`None` =
/// plain text, headings found by the text rules).
#[derive(Debug, Clone)]
struct Raw {
    text: String,
    heading: Option<u8>,
}

fn plain(text: &str) -> Vec<Raw> {
    text.lines().map(|l| Raw { text: l.trim_end().to_string(), heading: None }).collect()
}

fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.char_indices().take(12).find(|(_, c)| *c == ';').map(|(i, _)| i);
        let Some(end) = end else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "laquo" => Some('«'),
            "raquo" => Some('»'),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Markdown: `#` headings, `**Title**` alone; the rest is text.
fn markdown(text: &str) -> Vec<Raw> {
    text.lines()
        .map(|l| {
            let t = l.trim_end();
            let s = t.trim_start();
            let hashes = s.bytes().take_while(|&b| b == b'#').count();
            if (1..=6).contains(&hashes) && s[hashes..].starts_with(' ') {
                let title = s[hashes..].trim().trim_end_matches('#').trim();
                return Raw { text: title.to_string(), heading: Some(hashes as u8) };
            }
            let bold = |p: &str| s.strip_prefix(p).and_then(|r| r.strip_suffix(p)).filter(|r| !r.contains(p) && !r.trim().is_empty());
            if let Some(b) = bold("**").or_else(|| bold("__"))
                && b.chars().count() <= 80
            {
                return Raw { text: b.trim().trim_end_matches(':').to_string(), heading: Some(3) };
            }
            Raw { text: t.replace("**", "").replace("__", ""), heading: None }
        })
        .collect()
}

/// HTML: `h1–h6` headings, `li` items, `br` / `p` / `div` / `tr` breaks, scripts and styles
/// dropped, entities decoded.
fn html(text: &str) -> Vec<Raw> {
    let mut out: Vec<Raw> = Vec::new();
    let mut cur = String::new();
    let mut heading: Option<u8> = None;
    let mut skip_until: Option<&'static str> = None;
    let mut rest = text;
    let flush = |cur: &mut String, heading: Option<u8>, out: &mut Vec<Raw>| {
        for line in cur.split('\n') {
            let t = entities(line.split_whitespace().collect::<Vec<_>>().join(" ").as_str());
            out.push(Raw { text: t, heading: if line.trim().is_empty() { None } else { heading } });
        }
        cur.clear();
    };
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            if skip_until.is_none() {
                cur.push_str(rest);
            }
            break;
        };
        if skip_until.is_none() {
            cur.push_str(&rest[..lt]);
        }
        rest = &rest[lt..];
        let Some(gt) = rest.find('>') else {
            if skip_until.is_none() {
                cur.push_str(&rest[1..]);
            }
            break;
        };
        let tag = rest[1..gt].trim().to_lowercase();
        rest = &rest[gt + 1..];
        let close = tag.starts_with('/');
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        if let Some(end) = skip_until {
            if close && name == end {
                skip_until = None;
            }
            continue;
        }
        match name.as_str() {
            "script" | "style" if !close => skip_until = Some(if name == "script" { "script" } else { "style" }),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                flush(&mut cur, heading, &mut out);
                heading = if close { None } else { name[1..].parse().ok() };
            }
            "br" | "p" | "div" | "tr" | "ul" | "ol" | "table" | "hr" => cur.push('\n'),
            "li" if !close => cur.push_str("\n- "),
            _ => {}
        }
    }
    flush(&mut cur, heading, &mut out);
    out
}

/// RTF: `\par` / `\line` breaks, `\'hh` bytes (the document's code page), `\uN` characters,
/// destination groups (`{\*…}`, font and colour tables) and control words dropped.
fn rtf(bytes: &[u8]) -> Vec<Raw> {
    let s = String::from_utf8_lossy(bytes);
    let cp1251_doc = s.contains("\\ansicpg1251");
    let mut out = String::new();
    let mut pending: Vec<u8> = Vec::new();
    let flush_bytes = |pending: &mut Vec<u8>, out: &mut String| {
        if !pending.is_empty() {
            out.push_str(&if cp1251_doc { cp1251(pending) } else { cp1252(pending) });
            pending.clear();
        }
    };
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    // Depth of groups to skip (destinations); 0 = keep text.
    let mut depth = 0usize;
    let mut skip_from: Option<usize> = None;
    let mut skip_next_char = 0usize;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '{' => {
                depth += 1;
                let next: String = chars[i + 1..chars.len().min(i + 12)].iter().collect();
                if skip_from.is_none()
                    && (next.starts_with("\\*")
                        || ["\\fonttbl", "\\colortbl", "\\stylesheet", "\\info", "\\pict", "\\header", "\\footer"].iter().any(|d| next.starts_with(d)))
                {
                    skip_from = Some(depth);
                }
                i += 1;
            }
            '}' => {
                if skip_from == Some(depth) {
                    skip_from = None;
                }
                depth = depth.saturating_sub(1);
                i += 1;
            }
            '\\' => {
                let n = chars.get(i + 1).copied().unwrap_or(' ');
                if n == '\'' {
                    let hex: String = chars[(i + 2).min(chars.len())..(i + 4).min(chars.len())].iter().collect();
                    if skip_from.is_none()
                        && let Ok(b) = u8::from_str_radix(&hex, 16)
                    {
                        if skip_next_char > 0 {
                            skip_next_char -= 1;
                        } else {
                            pending.push(b);
                        }
                    }
                    i += 4;
                    continue;
                }
                if n == '\\' || n == '{' || n == '}' {
                    if skip_from.is_none() {
                        flush_bytes(&mut pending, &mut out);
                        out.push(n);
                    }
                    i += 2;
                    continue;
                }
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_ascii_alphabetic() {
                    j += 1;
                }
                let word: String = chars[i + 1..j].iter().collect();
                let mut k = j;
                if k < chars.len() && (chars[k] == '-' || chars[k].is_ascii_digit()) {
                    k += 1;
                    while k < chars.len() && chars[k].is_ascii_digit() {
                        k += 1;
                    }
                }
                let num: String = chars[j..k].iter().collect();
                if k < chars.len() && chars[k] == ' ' {
                    k += 1;
                }
                if skip_from.is_none() {
                    match word.as_str() {
                        "par" | "line" | "row" | "page" => {
                            flush_bytes(&mut pending, &mut out);
                            out.push('\n');
                        }
                        "tab" => out.push('\t'),
                        "u" => {
                            flush_bytes(&mut pending, &mut out);
                            if let Ok(v) = num.parse::<i32>() {
                                let v = if v < 0 { v + 65536 } else { v };
                                out.push(char::from_u32(v as u32).unwrap_or('?'));
                                skip_next_char = 1;
                            }
                        }
                        _ => {}
                    }
                }
                i = k.max(i + 1);
            }
            '\r' | '\n' => i += 1,
            _ => {
                if skip_from.is_none() {
                    if skip_next_char > 0 {
                        skip_next_char -= 1;
                    } else {
                        flush_bytes(&mut pending, &mut out);
                        out.push(c);
                    }
                }
                i += 1;
            }
        }
    }
    flush_bytes(&mut pending, &mut out);
    plain(&out)
}

/// BBCode (Nexus descriptions): `[size][b]…[/b][/size]` / `[b]…[/b]` alone on a line are
/// headings, `[*]` items, `[url=x]text[/url]` → `text (x)`, `<br />` breaks.
fn bbcode(text: &str) -> Vec<Raw> {
    let t = text.replace("<br />", "\n").replace("<br/>", "\n").replace("<br>", "\n").replace("[*]", "\n- ");
    t.lines()
        .map(|l| {
            let trimmed = l.trim();
            let lower = trimmed.to_lowercase();
            let wrapped = (lower.starts_with("[size") || lower.starts_with("[b]") || lower.starts_with("[u]") || lower.starts_with("[heading"))
                && (lower.ends_with("[/size]") || lower.ends_with("[/b]") || lower.ends_with("[/u]") || lower.ends_with("[/heading]"));
            let mut out = String::new();
            let mut rest = trimmed;
            while let Some(i) = rest.find('[') {
                out.push_str(&rest[..i]);
                rest = &rest[i..];
                let Some(close) = rest.find(']') else {
                    out.push_str(rest);
                    rest = "";
                    break;
                };
                let tag = rest[1..close].to_lowercase();
                if let Some(url) = tag.strip_prefix("url=") {
                    // Text, then the link.
                    let after = &rest[close + 1..];
                    let end = after.find("[/url]").or_else(|| after.find("[/URL]")).unwrap_or(after.len());
                    out.push_str(&after[..end]);
                    out.push_str(&format!(" ({})", url.trim_matches('"')));
                    rest = &after[(end + 6).min(after.len())..];
                    continue;
                }
                rest = &rest[close + 1..];
            }
            out.push_str(rest);
            let text = entities(out.trim());
            let heading = (wrapped && !text.is_empty() && text.chars().count() <= 80).then_some(3);
            Raw { text, heading }
        })
        .collect()
}

/// DOCX: `word/document.xml` paragraphs; `Heading*` / `Title` styles are headings, numbered
/// paragraphs list items.
fn docx(bytes: &[u8]) -> Option<Vec<Raw>> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let mut xml = String::new();
    z.by_name("word/document.xml").ok()?.take(8 << 20).read_to_string(&mut xml).ok()?;
    let mut out = Vec::new();
    for para in xml.split("</w:p>") {
        let Some(start) = para.rfind("<w:p ").or_else(|| para.rfind("<w:p>")) else { continue };
        let p = &para[start..];
        let style = p.find("w:pStyle w:val=\"").map(|i| {
            let r = &p[i + 16..];
            r[..r.find('"').unwrap_or(0)].to_lowercase()
        });
        let level = style.as_deref().and_then(|s| {
            if s == "title" {
                Some(1)
            } else {
                s.strip_prefix("heading").and_then(|n| n.parse::<u8>().ok()).or(s.starts_with("heading").then_some(2))
            }
        });
        let list = p.contains("<w:numPr>");
        let mut text = String::new();
        let mut rest = p;
        while let Some(i) = rest.find('<') {
            let tag_end = rest[i..].find('>').map_or(rest.len(), |e| i + e + 1);
            let tag = &rest[i..tag_end];
            if tag.starts_with("<w:t>") || tag.starts_with("<w:t ") {
                let body = &rest[tag_end..];
                let end = body.find("</w:t>").unwrap_or(body.len());
                text.push_str(&entities(&body[..end]));
                rest = &body[end..];
                continue;
            }
            if tag.starts_with("<w:tab") {
                text.push('\t');
            } else if tag.starts_with("<w:br") {
                text.push('\n');
            }
            rest = &rest[tag_end..];
        }
        for (k, line) in text.split('\n').enumerate() {
            let line = if list && k == 0 { format!("- {line}") } else { line.to_string() };
            out.push(Raw { text: line, heading: level.filter(|_| k == 0) });
        }
        out.push(Raw { text: String::new(), heading: None });
    }
    Some(out)
}

// ------------------------------------------------------------------------------ sections

fn is_rule(t: &str) -> bool {
    let t = t.trim();
    t.chars().count() >= 3 && t.chars().all(|c| matches!(c, '=' | '-' | '*' | '_' | '#' | '~' | '+' | '─' | '═'))
}

fn indent_of(t: &str) -> usize {
    t.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

fn is_bullet(t: &str) -> bool {
    let s = t.trim_start();
    if s.starts_with(['-', '*', '•', '+', '·', '–', '>']) && s.chars().nth(1).is_some_and(|c| c == ' ' || c == '\t') {
        return !is_rule(s);
    }
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    (1..=2).contains(&digits) && matches!(s.as_bytes().get(digits), Some(b'.') | Some(b')')) && s.as_bytes().get(digits + 1) == Some(&b' ')
}

/// `=== Title ===`, `*** Title ***`, `-- Title --`.
fn framed(t: &str) -> Option<String> {
    let s = t.trim();
    for c in ['=', '*', '-', '#', '~'] {
        let lead = s.chars().take_while(|&x| x == c).count();
        let tail = s.chars().rev().take_while(|&x| x == c).count();
        if lead >= 2 && tail >= 2 && s.chars().count() > lead + tail {
            let inner: String = s.chars().skip(lead).take(s.chars().count() - lead - tail).collect();
            let inner = inner.trim();
            if !inner.is_empty() && !inner.chars().all(|x| x == c) {
                return Some(inner.to_string());
            }
        }
    }
    None
}

fn letters(t: &str) -> (usize, usize) {
    let mut up = 0;
    let mut all = 0;
    for c in t.chars().filter(|c| c.is_alphabetic()) {
        all += 1;
        if c.is_uppercase() {
            up += 1;
        }
    }
    (up, all)
}

fn contains_version(t: &str) -> bool {
    t.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .any(|w| {
            let w = w.trim_start_matches(['v', 'V']).trim_end_matches('.');
            w.contains('.') && w.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Keyword text of a heading: dots are separators too («Требования. Установка.»).
fn keyword_text(t: &str) -> String {
    norm_words(&t.replace('.', " "))
}

fn norm_words(t: &str) -> String {
    let l: String = t
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' || c == '.' { c } else { ' ' })
        .collect();
    format!(" {} ", l.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Category keywords of headings (EN + RU, on [`norm_words`] text: spaces around words).
const KEYWORDS: &[(Category, &[&str])] = &[
    (Category::Requirements, &[
        " requirement", " required", " requires", " dependencies", " dependency", " prerequisite", " you need", " you will need",
        " what you need", " hard dependenc", " требования", " требуется", " зависимост", " необходимо", " что нужно", " нужны ",
        " needed",
    ]),
    (Category::Optional, &[
        " optional", " soft dependenc", " supported mods", " integration", " recommend", " опционально", " необязательн",
        " поддерживаемые", " рекоменд", " интеграц",
    ]),
    (Category::Conflicts, &[
        " conflict", " incompatib", " compatibility", " not compatible", " do not use with", " don't use with", " несовместим",
        " конфликт", " совместимость",
    ]),
    (Category::Uninstall, &[" uninstall", " removal", " removing", " удаление", " удалить", " деинсталл"]),
    (Category::Update, &[" updating", " upgrade", " upgrading", " coming from", " обновление ", " обновить", " при обновлении"]),
    (Category::Install, &[" install ", " installation", " installing", " setup", " set up", " установка", " установить", " установке"]),
    (Category::Start, &[
        " how to start", " how to use", " how to play", " getting started", " get started", " quick start",
        " как начать", " как пользоваться", " как играть", " использование", " начало игры", " how it works",
    ]),
    (Category::LoadOrder, &[" load order", " порядок загрузки"]),
    (Category::Faq, &[
        " known issues", " known bugs", " limitations", " troubleshoot", " faq ", " q&a", " questions", " issues ",
        " известные проблемы", " проблемы", " вопросы",
    ]),
];

const CHANGELOG: &[&str] = &[
    " changelog", " change log", " changes", " what's new", " whats new", " new in ", " history", " release notes",
    " patch notes", " что нового", " список изменений", " история", " изменения",
];

/// Categories of a heading (a combined heading names several) and whether it is a changelog.
fn heading_categories(title: &str) -> (Vec<Category>, bool) {
    let n = keyword_text(title);
    if CHANGELOG.iter().any(|k| n.contains(k)) {
        return (vec![Category::Other], true);
    }
    let first = norm_words(title).split_whitespace().next().unwrap_or("").to_string();
    let versioned = contains_version(title);
    if (first == "update" || first == "обновление" || first.starts_with('v') || first.starts_with(|c: char| c.is_ascii_digit())) && versioned {
        return (vec![Category::Other], true);
    }
    if matches!(n.trim(), "use" | "usage" | "how to" | "how it works") {
        return (vec![Category::Start], false);
    }
    let mut cats: Vec<Category> = Vec::new();
    for (c, words) in KEYWORDS {
        // «Uninstall» is not «install»; «обновление 2.13» is a changelog (above).
        if words.iter().any(|k| n.contains(k)) && !cats.contains(c) {
            cats.push(*c);
        }
    }
    if cats.contains(&Category::Uninstall) && cats.contains(&Category::Install) && !n.contains(" install ") && !n.contains(" installation") {
        cats.retain(|c| *c != Category::Install);
    }
    if cats.is_empty() {
        // «PREVENTIVE IN 0.2.3»: a version with «in» is a changelog heading; a title with a
        // version («OSubmissivePet 0.2.7») is not.
        return (vec![Category::Other], versioned && n.contains(" in "));
    }
    (cats, false)
}

/// A heading made only of category names: «Требования. Установка. Обновление.».
fn all_parts_known(t: &str) -> bool {
    let parts: Vec<&str> = t
        .split(['.', ',', '/', ';', '&'])
        .flat_map(|p| p.split(" and "))
        .flat_map(|p| p.split(" и "))
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    parts.len() >= 2 && parts.iter().all(|p| known_category(p))
}

/// A heading candidate as written: (title text, inline text after `Title:`).
struct Heading {
    title: String,
    after: Option<String>,
}

fn known_category(title: &str) -> bool {
    let (c, log) = heading_categories(title);
    !log && c.iter().any(|c| *c != Category::Other)
}

/// One paragraph or list item.
#[derive(Debug, Clone)]
struct Block {
    line: usize,
    text: String,
    bullet: bool,
    short: bool,
}

/// Text rules for headings (§4.3) over plain lines; markup headings are kept.
fn headings(lines: &[Raw]) -> Vec<(usize, Heading)> {
    let mut out: Vec<(usize, Heading)> = Vec::new();
    let next_non_empty = |i: usize| (i + 1..lines.len()).find(|&j| !lines[j].text.trim().is_empty());
    let prev_non_empty = |i: usize| (0..i).rev().find(|&j| !lines[j].text.trim().is_empty());
    let first = (0..lines.len()).find(|&j| !lines[j].text.trim().is_empty());
    for (i, l) in lines.iter().enumerate() {
        let t = l.text.trim();
        if t.is_empty() || is_rule(t) {
            continue;
        }
        if l.heading.is_some() {
            out.push((i, Heading { title: t.to_string(), after: None }));
            continue;
        }
        let indented = indent_of(&l.text) >= 2;
        let blank_before = i == 0 || lines[i - 1].text.trim().is_empty() || is_rule(&lines[i - 1].text);
        let chars = t.chars().count();
        let underlined = lines.get(i + 1).is_some_and(|n| {
            let n = n.text.trim();
            n.chars().count() >= 3 && (n.chars().all(|c| c == '=') || n.chars().all(|c| c == '-'))
        });
        if !indented && chars <= 80 && underlined {
            out.push((i, Heading { title: t.to_string(), after: None }));
            continue;
        }
        if let Some(inner) = framed(t).filter(|_| chars <= 80) {
            out.push((i, Heading { title: inner, after: None }));
            continue;
        }
        if indented {
            continue;
        }
        let rule_around = prev_non_empty(i).is_some_and(|p| is_rule(&lines[p].text) && p + 2 >= i)
            && next_non_empty(i).is_some_and(|n| is_rule(&lines[n].text) && n <= i + 2);
        if rule_around && chars <= 60 {
            out.push((i, Heading { title: t.trim_end_matches(':').to_string(), after: None }));
            continue;
        }
        let (up, all) = letters(t);
        if blank_before && chars <= 60 && all >= 3 && up * 10 >= all * 8 && !t.ends_with('.') && !is_bullet(t) {
            out.push((i, Heading { title: t.trim_end_matches(':').trim().to_string(), after: None }));
            continue;
        }
        if let Some((title, after)) = t.split_once(':')
            && title.chars().count() <= 40
            && !title.contains("http")
            && known_category(title)
        {
            let after = after.trim();
            out.push((i, Heading { title: title.trim().to_string(), after: (!after.is_empty()).then(|| after.to_string()) }));
            continue;
        }
        let words = t.split_whitespace().count();
        let next_is_list = next_non_empty(i).is_some_and(|n| is_bullet(&lines[n].text) || (indent_of(&lines[n].text) >= 2 && n == i + 1));
        if blank_before && chars <= 32 && words <= 4 && !t.ends_with(['.', '!', '?', ',', ';']) && next_is_list && !is_bullet(t) {
            out.push((i, Heading { title: t.trim_end_matches(':').to_string(), after: None }));
            continue;
        }
        if blank_before && chars <= 60 && next_is_list && all_parts_known(t) {
            out.push((i, Heading { title: t.to_string(), after: None }));
            continue;
        }
        // The first line is the title (when more text follows).
        if Some(i) == first && chars <= 80 && next_non_empty(i).is_some() {
            out.push((i, Heading { title: t.to_string(), after: None }));
        }
    }
    out
}

/// Blocks of lines `from..to` (paragraphs and list items; wrapped lines joined).
fn blocks(lines: &[Raw], from: usize, to: usize, skip: &[usize]) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut cur: Option<(Block, usize)> = None;
    for (i, l) in lines.iter().enumerate().take(to).skip(from) {
        let t = l.text.trim();
        let ind = indent_of(&l.text);
        if t.is_empty() || is_rule(t) || skip.contains(&i) {
            if let Some((b, _)) = cur.take() {
                out.push(b);
            }
            continue;
        }
        let bullet = is_bullet(t);
        // A list item takes its deeper-indented lines; a paragraph takes a wrapped line (it
        // starts in lower case or with a bracket / quote), not the next short name of a list.
        let wrapped = t.starts_with(|c: char| c.is_lowercase() || matches!(c, '(' | '"' | '\'' | '«' | '—'));
        let continues = cur.as_ref().is_some_and(|(b, bind)| !bullet && if b.bullet { ind > *bind } else { wrapped });
        if continues && let Some((b, _)) = cur.as_mut() {
            b.text.push(' ');
            b.text.push_str(t);
            b.short = false;
            continue;
        }
        if let Some((b, _)) = cur.take() {
            out.push(b);
        }
        let short = t.chars().count() <= 80 && !t.ends_with('.') && !t.contains(". ");
        cur = Some((Block { line: i + 1, text: t.to_string(), bullet, short }, ind));
    }
    if let Some((b, _)) = cur.take() {
        out.push(b);
    }
    out
}

/// Items of a list-shaped section: bullets, numbered lines or short lines; one-liners
/// `Optional: A, B, C.`; conflict sentences («any version of X», «together with X»).
fn items_of(blocks: &[Block], after: Option<&str>, category: Category) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let push = |out: &mut Vec<String>, s: String| {
        let s = s.trim().trim_end_matches(['.', ',', ';']).trim().to_string();
        if !s.is_empty() && s.chars().count() <= 120 && !is_game_item(&s) && !out.iter().any(|o| o.eq_ignore_ascii_case(&s)) {
            out.push(s);
        }
    };
    if let Some(a) = after {
        let first = a.split(". ").next().unwrap_or(a);
        for part in split_list(first) {
            push(&mut out, part);
        }
    }
    // A section with a list takes its list items; one without takes its short lines.
    let has_bullets = blocks.iter().any(|b| b.bullet);
    for b in blocks {
        if b.bullet || (!has_bullets && b.short) {
            push(&mut out, crate::names::strip_marks(&b.text).to_string());
        } else if category == Category::Conflicts {
            for name in conflict_names(&b.text) {
                push(&mut out, name);
            }
        }
    }
    if category == Category::Conflicts && out.is_empty() {
        for b in blocks {
            for name in conflict_names(&b.text) {
                push(&mut out, name);
            }
        }
    }
    out
}

fn split_list(t: &str) -> Vec<String> {
    let t = t.trim().trim_end_matches('.');
    let mut out = Vec::new();
    for p in t.split([',', ';']) {
        for q in p.split(" and ").flat_map(|x| x.split(" и ")) {
            let q = q.trim();
            if !q.is_empty() {
                out.push(q.to_string());
            }
        }
    }
    out
}

/// Game items («Skyrim Special Edition / AE», «1.6.1170») go to the versions hint, not the
/// mod items.
fn is_game_item(s: &str) -> bool {
    let n = norm_words(s);
    let game = [" skyrim special edition", " skyrim se", " skyrim ae", " anniversary edition", " skyrim anniversary", " skyrim le "];
    game.iter().any(|g| n.starts_with(g)) || (s.chars().filter(char::is_ascii_digit).count() >= 4 && s.starts_with("1.") && !s.contains(' '))
}

/// Capitalised names after «any version of», «together with», «use with», «incompatible with»,
/// «conflicts with», «вместе с», «несовместим с».
fn conflict_names(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = text.to_lowercase();
    for key in ["any version of ", "together with ", "use with ", "incompatible with ", "conflicts with ", "compatible with ", "вместе с ", "несовместим с ", "совместно с "] {
        let mut from = 0;
        while let Some(i) = lower[from..].find(key) {
            let start = from + i + key.len();
            from = start;
            if !text.is_char_boundary(start) {
                continue;
            }
            let mut words: Vec<&str> = Vec::new();
            for w in text[start..].split_whitespace() {
                let clean = w.trim_end_matches(['.', ',', ';', ':', '!', ')']);
                let starts_upper = clean.chars().next().is_some_and(|c| c.is_uppercase() || c.is_ascii_digit());
                if !starts_upper {
                    break;
                }
                words.push(clean);
                if clean.len() != w.len() {
                    break;
                }
            }
            if !words.is_empty() {
                out.push(words.join(" "));
            }
        }
    }
    out
}

/// Sentences that matter wherever they are.
fn inline_category(text: &str, in_cat: Option<Category>) -> Option<Category> {
    let n = norm_words(text);
    let has = |ks: &[&str]| ks.iter().any(|k| n.contains(k));
    if has(&[" before uninstall", " before you uninstall", " prior to uninstall", " before removing", " перед удалением", " прежде чем удалить"]) {
        return Some(Category::Uninstall);
    }
    let tools = [" nemesis", " pandora", " fnis", " bodyslide", " body slide", " dyndolod", " xlodgen", " texgen", " synthesis"];
    let verbs = [" run ", " rerun", " re-run", " rebuild", " regenerate", " generate", " build ", " batch build", " запусти", " запуст", " пересобери", " пересобрать"];
    if (has(&verbs) && has(&tools)) || has(&[" behavior patch", " behaviour patch", " патч поведения"]) {
        return Some(Category::Rebuild);
    }
    if has(&[" load order:", " load after", " load before", " load it after", " load it below", " must win", " should win", " must overwrite", " ниже в списке", " выше в списке", " не перезаписывал", " должен перезаписывать"]) {
        return Some(Category::LoadOrder);
    }
    // «Coming from X 0.1:» opens a sentence (not «thoughts start coming from how you feel»).
    let coming_from = n.starts_with(" coming from") || n.contains(". coming from") || n.contains(" if you are coming from") || n.contains(" if you're coming from");
    if coming_from
        || has(&[" remove the old version", " uninstall the old version", " if you are updating", " when updating", " if updating", " при обновлении", " удалите старую версию"])
    {
        return Some(Category::Update);
    }
    if is_new_game(text) && matches!(in_cat, Some(Category::Install) | Some(Category::Update) | Some(Category::Faq)) {
        return Some(Category::Update);
    }
    None
}

/// «Start a new game» style advice.
pub fn is_new_game(text: &str) -> bool {
    let n = norm_words(text);
    [" new game", " new save", " clean save", " новую игру", " новой игры", " новая игра", " середине прохождения", " mid-playthrough", " mid playthrough", " existing save"]
        .iter()
        .any(|k| n.contains(k))
}

/// Builds the sections of converted lines.
fn sections_of(lines: &[Raw]) -> Vec<Section> {
    let heads = headings(lines);
    let underlines: Vec<usize> = heads
        .iter()
        .filter_map(|(i, _)| {
            lines.get(i + 1).filter(|n| {
                let n = n.text.trim();
                n.chars().count() >= 3 && (n.chars().all(|c| c == '=') || n.chars().all(|c| c == '-'))
            })?;
            Some(i + 1)
        })
        .collect();
    let mut out: Vec<Section> = Vec::new();
    // Text before the first heading: an untitled block (category other, inline units only).
    let first = heads.first().map_or(lines.len(), |(i, _)| *i);
    let mut parts: Vec<(Option<&Heading>, usize, usize, usize)> = Vec::new();
    if first > 0 {
        parts.push((None, 0, 0, first));
    }
    for (k, (i, h)) in heads.iter().enumerate() {
        let end = heads.get(k + 1).map_or(lines.len(), |(j, _)| *j);
        parts.push((Some(h), *i, *i + 1, end));
    }
    let skip: Vec<usize> = underlines;
    for (h, head_line, from, to) in parts {
        let bl = blocks(lines, from, to, &skip);
        let (cats, changelog) = match h {
            Some(h) => heading_categories(&h.title),
            None => (vec![Category::Other], false),
        };
        let mut text_lines: Vec<String> = Vec::new();
        // A one-liner heading («Optional: A, B.», «Coming from X 0.1: …») keeps its whole line.
        if let Some(h) = h
            && let Some(a) = h.after.as_deref()
        {
            text_lines.push(format!("{}: {a}", h.title));
        }
        text_lines.extend(bl.iter().map(|b| b.text.clone()));
        text_lines.truncate(MAX_SECTION_LINES);
        if let Some(h) = h {
            for c in &cats {
                let items = if matches!(c, Category::Requirements | Category::Optional | Category::Conflicts) {
                    items_of(&bl, h.after.as_deref(), *c).into_iter().map(Item::new).collect()
                } else {
                    Vec::new()
                };
                out.push(Section {
                    category: *c,
                    heading: Some(h.title.clone()),
                    line: head_line + 1,
                    lines: text_lines.clone(),
                    items,
                    inline: false,
                    changelog,
                });
            }
        }
        // Inline units of this part.
        let in_cat = cats.first().copied().filter(|_| h.is_some() && !changelog);
        for b in &bl {
            if let Some(c) = inline_category(&b.text, in_cat)
                && !cats.contains(&c)
            {
                out.push(Section {
                    category: c,
                    heading: None,
                    line: b.line,
                    lines: vec![b.text.trim_start_matches(['-', '*', '•', ' ']).to_string()],
                    items: Vec::new(),
                    inline: true,
                    changelog: false,
                });
            }
        }
    }
    // Item text as written (the name part); empty item sections stay (the heading matters).
    for s in &mut out {
        for it in &mut s.items {
            it.text = it.text.trim().to_string();
            if it.alternatives.is_empty() && item_core(&it.text).is_empty() {
                it.text.clear();
            }
        }
        s.items.retain(|i| !i.text.is_empty());
    }
    out
}

/// Reads a document's bytes (`path` as shown, `found` from [`find`]). A `.txt` that needs the
/// prose check and fails it gives `None`.
pub fn read(path: &str, bytes: &[u8], found: Found) -> Option<Doc> {
    let bytes = &bytes[..bytes.len().min(MAX_DOC_BYTES as usize)];
    if found.format == DocFormat::Pdf {
        return Some(Doc {
            path: path.to_string(),
            kind: found.kind,
            format: DocFormat::Pdf,
            encoding: "binary".into(),
            text: None,
            sections: Vec::new(),
        });
    }
    let (raw, encoding): (Vec<Raw>, &str) = match found.format {
        DocFormat::Docx => (docx(bytes)?, "utf-8"),
        DocFormat::Rtf => (rtf(bytes), "rtf"),
        f => {
            let (text, enc) = decode(bytes);
            let text: String = text.chars().take(MAX_TEXT * 2).collect();
            if found.prose_check && !is_prose(&text) {
                return None;
            }
            let lines = match f {
                DocFormat::Md => markdown(&text),
                DocFormat::Html => html(&text),
                DocFormat::Bbcode => bbcode(&text),
                _ => plain(&text),
            };
            (lines, enc)
        }
    };
    Some(from_lines(path, found.kind, found.format, encoding, raw))
}

/// A document from text that is not a file: a FOMOD `<Description>`, a `.meta` file
/// description (BBCode / HTML).
pub fn from_text(path: &str, kind: DocKind, format: DocFormat, text: &str) -> Doc {
    let text: String = text.chars().take(MAX_TEXT * 2).collect();
    let lines = match format {
        DocFormat::Bbcode => bbcode(&text),
        DocFormat::Html => html(&text),
        DocFormat::Md => markdown(&text),
        _ => plain(&text),
    };
    from_lines(path, kind, format, "utf-8", lines)
}

fn from_lines(path: &str, kind: DocKind, format: DocFormat, encoding: &str, mut raw: Vec<Raw>) -> Doc {
    // Keep at most 64 KiB of text.
    let mut size = 0usize;
    let mut keep = raw.len();
    for (i, l) in raw.iter().enumerate() {
        size += l.text.len() + 1;
        if size > MAX_TEXT {
            keep = i;
            break;
        }
    }
    raw.truncate(keep);
    let text: String = raw.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    // Licences and changelogs are listed, never parsed for hints.
    let sections = if kind == DocKind::Readme || kind == DocKind::FomodInfo { sections_of(&raw) } else { Vec::new() };
    Doc { path: path.to_string(), kind, format, encoding: encoding.to_string(), text: Some(text), sections }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUBPET: &str = "OSubmissivePet  0.2.7\n=====================\n\nW.I.P.\n\nYou pick an owner, they give you rules.\n\n\
NEW IN 0.2.7 - SkyrimNet\n------------------------\n\n  - With OStimNet, every scene is handed over.\n\n\
WHAT'S NEW IN 0.2\n-----------------\n\n  - \"End the arrangement now\" in MCM > Maintenance, for leaving without the\n    conversation. Use it before uninstalling.\n\n\
Coming from OSubmissive Lola Reforged 0.1: this is the same mod under its new\nname. Uninstall it, then install this one.\n\n\n\
REQUIREMENTS\n------------\n\n  Skyrim Special Edition / AE\n  SKSE64\n  Address Library for SKSE Plugins\n  PapyrusUtil SE\n  SkyUI\n  OStim Standalone 7.3+          plus an animation pack (OpenAnimations RE)\n  OSL Aroused   (or SexLab Aroused NG)\n  ZaZ Animation Pack 8.0+\n\n\
Optional: OMind, OSexLife, OStim Sexual Fame, SkyrimNet, OStimNet.\n\n\
Recommended: Fuz Ro D-oh. The dialogue is unvoiced; without it each line\nflashes past before you can read it.\n\n\n\
CONFLICTS\n---------\n\nDon't use it together with any version of Submissive Lola. This mod is built\non it.\n\n\n\
HOW TO START\n------------\n\n1. Read the book \"Submissive Pet\". There is a copy in Haelga's Bunkhouse in\n   Riften.\n2. Talk to your current follower.\n\nTo leave: ask your owner. They decide. (Or MCM > Maintenance.)\n\n\
CREDITS\n-------\n\nAlexvkj - the original Submissive Lola\n";

    fn doc(text: &str) -> Doc {
        read("README.txt", text.as_bytes(), find("README.txt", text.len() as u64).unwrap()).unwrap()
    }

    fn items(d: &Doc, c: Category) -> Vec<String> {
        d.of(c).flat_map(|s| s.items.iter().map(|i| i.text.clone())).collect()
    }

    #[test]
    fn osubmissivepet_readme() {
        let d = doc(SUBPET);
        assert_eq!(d.encoding, "utf-8");
        assert_eq!(
            items(&d, Category::Requirements),
            ["SKSE64", "Address Library for SKSE Plugins", "PapyrusUtil SE", "SkyUI", "OStim Standalone 7.3+          plus an animation pack (OpenAnimations RE)", "OSL Aroused   (or SexLab Aroused NG)", "ZaZ Animation Pack 8.0+"]
        );
        let req: Vec<&Item> = d.of(Category::Requirements).flat_map(|s| &s.items).collect();
        assert_eq!(req[4].min_version.as_deref(), Some("7.3"));
        assert_eq!(req[5].alternatives, ["OSL Aroused", "SexLab Aroused NG"]);
        assert_eq!(req[6].min_version.as_deref(), Some("8.0"));
        assert_eq!(items(&d, Category::Optional), ["OMind", "OSexLife", "OStim Sexual Fame", "SkyrimNet", "OStimNet", "Fuz Ro D-oh"]);
        assert_eq!(items(&d, Category::Conflicts), ["Submissive Lola"]);
        let start = d.of(Category::Start).next().unwrap();
        assert_eq!(start.heading.as_deref(), Some("HOW TO START"));
        assert!(start.lines[0].starts_with("1. Read the book \"Submissive Pet\". There is a copy in Haelga's Bunkhouse in Riften."), "{:?}", start.lines);
        assert!(start.lines.iter().any(|l| l.starts_with("To leave")));
        // The uninstall advice inside the changelog, the update advice after it.
        let un = d.of(Category::Uninstall).next().unwrap();
        assert!(un.inline && un.lines[0].ends_with("Use it before uninstalling."), "{un:?}");
        let up = d.of(Category::Update).next().unwrap();
        assert!(up.lines[0].starts_with("Coming from OSubmissive Lola Reforged 0.1"), "{up:?}");
        // Changelog headings are «other», not update.
        assert!(d.sections.iter().any(|s| s.changelog && s.heading.as_deref() == Some("NEW IN 0.2.7 - SkyrimNet")));
        assert!(!d.sections.iter().any(|s| s.category == Category::Install));
        let lines: Vec<&str> = d.text.as_deref().unwrap().lines().collect();
        let req_line = d.of(Category::Requirements).next().unwrap().line;
        assert_eq!(lines[req_line - 1], "REQUIREMENTS");
    }

    #[test]
    fn heading_forms_and_categories() {
        let t = "My Mod\n\n=== Требования ===\n- SkyUI\n\n*** Installation ***\nUse a mod manager.\n\n*****\n2. Uninstall\n*****\nJust remove it.\n\nKNOWN ISSUES\nNone so far.\n\nLoad order:\n- after Foo.esp\n\nОбновление 2.13:\n- fixed\n\nОбновление:\nУдалите старую версию.\n\nТребования. Установка. Обновление.\n- PapyrusUtil\n";
        let d = doc(t);
        let cats: Vec<(Option<String>, Category)> = d.sections.iter().filter(|s| !s.inline).map(|s| (s.heading.clone(), s.category)).collect();
        let has = |h: &str, c: Category| cats.iter().any(|(x, y)| x.as_deref() == Some(h) && *y == c);
        assert!(has("Требования", Category::Requirements), "{cats:?}");
        assert!(has("Installation", Category::Install), "{cats:?}");
        assert!(has("2. Uninstall", Category::Uninstall), "{cats:?}");
        assert!(has("KNOWN ISSUES", Category::Faq), "{cats:?}");
        assert!(has("Load order", Category::LoadOrder), "{cats:?}");
        assert!(d.sections.iter().any(|s| s.heading.as_deref() == Some("Обновление 2.13") && s.changelog), "{cats:?}");
        assert!(has("Обновление", Category::Update), "{cats:?}");
        for c in [Category::Requirements, Category::Install, Category::Update] {
            assert!(has("Требования. Установка. Обновление.", c), "{c:?} {cats:?}");
        }
        assert_eq!(items(&d, Category::Requirements), ["SkyUI", "PapyrusUtil"]);
    }

    #[test]
    fn inline_units() {
        let d = doc("Mod\n\nSome text. Be sure to run Nemesis or Pandora after installing!\n\nLoad it after Foo.esp so it must win.\n\nINSTALLATION\nStart a new game or use a save without this mod.\n\nNOTES\nA new game is not needed.\n");
        assert_eq!(d.of(Category::Rebuild).count(), 1);
        assert_eq!(d.of(Category::LoadOrder).count(), 1);
        let up: Vec<&Section> = d.of(Category::Update).collect();
        assert_eq!(up.len(), 1, "new game only inside install / update / FAQ: {up:?}");
        assert!(is_new_game(&up[0].lines[0]));
        // A .meta description: BBCode / plain.
        let m = from_text(".meta", DocKind::Readme, DocFormat::Bbcode, "Regenerate the behavior patch for this update");
        assert_eq!(m.of(Category::Rebuild).count(), 1);
        // «coming from» only opens a sentence.
        let c = doc("Mod\n\n- Half of your thoughts start coming from how you feel.\n\nComing from Old Mod 0.1: uninstall it first.\n");
        let up: Vec<&Section> = c.of(Category::Update).collect();
        assert_eq!(up.len(), 1, "{up:?}");
        assert!(up[0].lines[0].starts_with("Coming from Old Mod"));
    }

    #[test]
    fn formats_and_encodings() {
        // UTF-16 LE with BOM, CP1251 without.
        let s = "Требования\n- SkyUI\n";
        let mut u16le = vec![0xFF, 0xFE];
        u16le.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode(&u16le), (s.to_string(), "utf-16le"));
        let mut nobom = Vec::new();
        nobom.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode(&nobom).1, "utf-16le");
        let be: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert_eq!(decode(&be).1, "utf-16be");
        let cp: Vec<u8> = vec![0xD2, 0xF0, 0xE5, 0xE1, 0xEE, 0xE2, 0xE0, 0xED, 0xE8, 0xFF, b'\n'];
        assert_eq!(decode(&cp), ("Требования\n".to_string(), "windows-1251"));
        assert_eq!(decode(b"Le caf\xE9 est tr\xE8s bon, merci beaucoup pour tout le \x93travail\x94.").1, "windows-1252");
        assert_eq!(decode(b"\xEF\xBB\xBFhi").0, "hi");
        // Markdown, HTML, RTF, BBCode.
        let md = read("README.md", b"# Mod\n\n## Requirements\n- **SkyUI**\n\n**Conflicts**\n- Other Mod\n", find("README.md", 10).unwrap()).unwrap();
        assert_eq!(items(&md, Category::Requirements), ["SkyUI"]);
        assert_eq!(items(&md, Category::Conflicts), ["Other Mod"]);
        let h = read("readme.html", b"<html><style>p{}</style><h2>Requirements</h2><ul><li>SkyUI &amp; MCM</li><li>JContainers</li></ul><p>Text</p></html>", find("readme.html", 10).unwrap()).unwrap();
        assert_eq!(items(&h, Category::Requirements), ["SkyUI & MCM", "JContainers"]);
        let r = read("readme.rtf", b"{\\rtf1\\ansi\\ansicpg1251{\\fonttbl{\\f0 Arial;}}\\pard \\'d2\\'f0\\'e5\\'e1\\'ee\\'e2\\'e0\\'ed\\'e8\\'ff\\par - SkyUI\\par}", find("readme.rtf", 10).unwrap()).unwrap();
        assert_eq!(items(&r, Category::Requirements), ["SkyUI"]);
        assert!(!r.text.as_deref().unwrap().contains("Arial"));
        let b = from_text("Nexus", DocKind::Readme, DocFormat::Bbcode, "[size=4][b]Requirements[/b][/size]<br />[list][*]SkyUI[*][url=https://x.y/1]PapyrusUtil[/url][/list]");
        assert_eq!(items(&b, Category::Requirements), ["SkyUI", "PapyrusUtil (https://x.y/1)"]);
        // PDF: listed without text.
        let p = read("Manual.pdf", b"%PDF-1.4", find("Manual.pdf", 8).unwrap()).unwrap();
        assert!(p.text.is_none() && p.sections.is_empty());
    }

    #[test]
    fn docx_paragraphs() {
        use std::io::Write;
        let xml = r#"<w:document><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Requirements</w:t></w:r></w:p><w:p><w:pPr><w:numPr/></w:pPr><w:r><w:t xml:space="preserve">SkyUI</w:t></w:r></w:p><w:p><w:r><w:t>Before uninstalling, stop the quest.</w:t></w:r></w:p></w:body></w:document>"#;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            w.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(xml.as_bytes()).unwrap();
            w.finish().unwrap();
        }
        let d = read("Guide.docx", buf.get_ref(), find("Guide.docx", 10).unwrap()).unwrap();
        assert_eq!(d.format, DocFormat::Docx);
        assert!(d.of(Category::Requirements).next().is_some(), "{:?}", d.sections);
        assert_eq!(d.of(Category::Uninstall).count(), 1);
    }

    #[test]
    fn finder() {
        let f = |p: &str| find(p, 100).map(|f| (f.kind, f.prose_check));
        assert_eq!(f("README.txt"), Some((DocKind::Readme, false)));
        assert_eq!(f("Docs/Read Me First.txt"), Some((DocKind::Readme, false)));
        assert_eq!(f("SKSE/Plugins/OStim/README.md"), Some((DocKind::Readme, false)));
        assert_eq!(f("LICENSE.txt"), Some((DocKind::Licence, false)));
        assert_eq!(f("Changelog.md"), Some((DocKind::Changelog, false)));
        assert_eq!(f("notes.txt"), Some((DocKind::Readme, true)));
        assert_eq!(f("Interface/Translations/mod_english.txt"), None);
        assert_eq!(f("SKSE/Plugins/seasons.txt"), None);
        assert_eq!(f("meshes/x.nif"), None);
        assert_eq!(find("README.txt", MAX_DOC_BYTES + 1), None);
        assert!(is_prose("This mod adds a new quest to the game.\nIt starts in Riften after you read a book.\n"));
        assert!(!is_prose("key1 = 5\nkey2 = 6\nfoo\nbar\n"));
        let n = read("notes.txt", b"a=1\nb=2\n", find("notes.txt", 8).unwrap());
        assert!(n.is_none());
        // Licences are listed, never parsed.
        let l = read("LICENSE.txt", b"REQUIREMENTS\n- none\n", find("LICENSE.txt", 8).unwrap()).unwrap();
        assert!(l.sections.is_empty());
    }

    #[test]
    fn caps() {
        let big = "Requirements\n".to_string() + &"- SkyUI and a long line of text that repeats\n".repeat(5000);
        let d = doc(&big);
        assert!(d.text.as_deref().unwrap().len() <= MAX_TEXT);
        assert!(d.sections.iter().all(|s| s.lines.len() <= MAX_SECTION_LINES));
    }
}
