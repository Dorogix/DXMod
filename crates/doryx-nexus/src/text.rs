//! Small text helpers: BBCode / HTML to plain text, MO2's file name sanitising, percent
//! decoding, ISO times and version comparison.

use std::cmp::Ordering;

/// Decodes the HTML entities Nexus puts into names and summaries (`&amp;`, `&#39;`, `&#x27;`…).
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let Some(end) = tail[..tail.len().min(12)].find(';') else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ent = &tail[1..end];
        let decoded = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => ent
                .strip_prefix("#x")
                .or_else(|| ent.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse::<u32>().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// BBCode tags Nexus uses (anything else in brackets is text, e.g. `[SE]`).
const BBCODE: &[&str] = &[
    "b", "i", "u", "s", "url", "img", "center", "left", "right", "justify", "size", "color",
    "font", "quote", "code", "spoiler", "list", "*", "youtube", "line", "hr", "br", "table", "tr",
    "td", "th", "sup", "sub", "h1", "h2", "h3", "h4", "heading", "indent", "strike", "email",
    "ol", "ul", "li", "media", "nexus", "style",
];

/// Plain text of a Nexus description: BBCode tags (`[b]`, `[url=..]`, `[img]..[/img]`…) and HTML
/// tags removed (`<br />` and `[*]` become line breaks), entities decoded, blank runs collapsed.
pub fn strip_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut skip_until: Option<&'static str> = None;
    while i < chars.len() {
        let c = chars[i];
        if c == '[' || c == '<' {
            let close = if c == '[' { ']' } else { '>' };
            if let Some(len) = chars[i + 1..].iter().take(200).position(|&x| x == close) {
                let tag: String = chars[i + 1..i + 1 + len].iter().collect();
                let name = tag
                    .trim_start_matches('/')
                    .split(|ch: char| ch == '=' || ch.is_whitespace() || ch == '/')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let plausible = if c == '[' {
                    BBCODE.contains(&name.as_str())
                } else {
                    !name.is_empty()
                        && name.len() <= 12
                        && name.chars().all(|ch| ch.is_ascii_alphanumeric())
                };
                if plausible {
                    if let Some(end) = skip_until {
                        if tag.eq_ignore_ascii_case(end) {
                            skip_until = None;
                        }
                    } else if c == '[' && matches!(name.as_str(), "img" | "youtube") && !tag.starts_with('/') {
                        // Image / video ids are not text.
                        skip_until = Some(if name == "img" { "/img" } else { "/youtube" });
                    } else if matches!(name.as_str(), "br" | "p" | "*" | "li" | "line" | "hr") {
                        out.push('\n');
                    }
                    i += len + 2;
                    continue;
                }
            }
        }
        if skip_until.is_none() {
            out.push(c);
        }
        i += 1;
    }
    let decoded = decode_entities(&out);
    let mut lines: Vec<String> = Vec::new();
    for line in decoded.replace("\r\n", "\n").split('\n') {
        let l = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if l.is_empty() && lines.last().is_none_or(|p| p.is_empty()) {
            continue;
        }
        lines.push(l);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// MO2's `MOBase::sanitizeFileName`: characters Windows forbids (control characters,
/// `\ / : * ? " < > |`) removed, trailing dots and spaces removed, repeated until stable. DXMod
/// additionally refuses reserved device names (`CON`, `NUL`, …) by prefixing `_`.
pub fn sanitize_file_name(name: &str) -> String {
    let mut cur = name.to_string();
    loop {
        let next: String = cur
            .chars()
            .filter(|&c| !(c <= '\u{1f}' || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')))
            .collect();
        let next = next.trim_end_matches(['.', ' ']).to_string();
        if next == cur {
            break;
        }
        cur = next;
    }
    let stem = cur.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved { format!("_{cur}") } else { cur }
}

/// `%XX` decoding (`+` stays `+`); invalid sequences are kept as they are.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// `2026-11-14T08:37:00.000Z` of a Unix time in seconds.
pub fn iso_secs(secs: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}

/// Now as ISO (UTC, milliseconds).
pub fn iso_now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// Unix seconds of an ISO 8601 time (`2021-11-12T14:44:58Z`, offsets accepted).
pub fn parse_iso(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|d| d.timestamp())
}

#[derive(Debug, PartialEq, Eq)]
enum Part {
    Num(u64),
    Text(String),
}

fn parts(v: &str) -> Vec<Part> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut digits = false;
    let flush = |cur: &mut String, digits: bool, out: &mut Vec<Part>| {
        if cur.is_empty() {
            return;
        }
        if digits {
            out.push(Part::Num(cur.parse().unwrap_or(u64::MAX)));
        } else {
            out.push(Part::Text(cur.to_ascii_lowercase()));
        }
        cur.clear();
    };
    for c in v.chars() {
        if c.is_ascii_digit() {
            if !digits {
                flush(&mut cur, false, &mut out);
                digits = true;
            }
            cur.push(c);
        } else if c.is_alphanumeric() {
            if digits {
                flush(&mut cur, true, &mut out);
                digits = false;
            }
            cur.push(c);
        } else {
            flush(&mut cur, digits, &mut out);
            digits = false;
        }
    }
    flush(&mut cur, digits, &mut out);
    out
}

/// `v1.2` → `1.2`.
fn clean_version(v: &str) -> &str {
    let t = v.trim();
    t.strip_prefix(['v', 'V']).filter(|r| r.starts_with(|c: char| c.is_ascii_digit())).unwrap_or(t)
}

/// MO2's date versions for mods without Nexus data (`d2026.11.14`).
pub fn is_date_version(v: &str) -> bool {
    let t = v.trim();
    t.len() > 5 && t.starts_with('d') && t[1..5].chars().all(|c| c.is_ascii_digit()) && t[5..].starts_with('.')
}

/// Whether `latest` is a newer version than `installed`: numeric parts compared as numbers,
/// text parts as text, missing parts as zero. `false` when they cannot be compared (a date
/// version, an empty value, only one side numeric).
pub fn is_newer(latest: &str, installed: &str) -> bool {
    let (l, i) = (clean_version(latest), clean_version(installed));
    if l.is_empty() || i.is_empty() || is_date_version(i) || l.eq_ignore_ascii_case(i) {
        return false;
    }
    let (lp, ip) = (parts(l), parts(i));
    let has_num = |p: &[Part]| p.iter().any(|x| matches!(x, Part::Num(_)));
    match (has_num(&lp), has_num(&ip)) {
        (true, true) => {}
        (false, false) => return true,
        _ => return false,
    }
    let n = lp.len().max(ip.len());
    for k in 0..n {
        let ord = match (lp.get(k), ip.get(k)) {
            (Some(Part::Num(a)), Some(Part::Num(b))) => a.cmp(b),
            (Some(Part::Text(a)), Some(Part::Text(b))) => a.cmp(b),
            // A number beats text at the same place (1.1 > 1.beta).
            (Some(Part::Num(_)), Some(Part::Text(_))) => Ordering::Greater,
            (Some(Part::Text(_)), Some(Part::Num(_))) => Ordering::Less,
            (Some(Part::Num(a)), None) => a.cmp(&0),
            (None, Some(Part::Num(b))) => 0.cmp(b),
            // 1.0a > 1.0, but 1.0 > 1.0beta is not decidable: letters after equal numbers win.
            (Some(Part::Text(_)), None) => Ordering::Greater,
            (None, Some(Part::Text(_))) => Ordering::Less,
            (None, None) => Ordering::Equal,
        };
        if ord != Ordering::Equal {
            return ord == Ordering::Greater;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_and_entities() {
        assert_eq!(decode_entities("Tom&#39;s &amp; Jerry&#x27;s &lt;3"), "Tom's & Jerry's <3");
        assert_eq!(decode_entities("a & b &unknown; c"), "a & b &unknown; c");
        let d = "[center][b]Main[/b] file[/center]<br />Needs [url=https://x]SKSE[/url].\n[img]https://i/x.png[/img]\n\n\n[list][*]one[*]two[/list]";
        assert_eq!(strip_markup(d), "Main file\nNeeds SKSE.\n\none\ntwo");
        assert_eq!(strip_markup("x [SE] z"), "x [SE] z", "unknown bracket words are text");
        assert_eq!(strip_markup("1 < 2 and 3 > 2"), "1 < 2 and 3 > 2");
    }

    #[test]
    fn mo2_sanitize() {
        assert_eq!(sanitize_file_name("a:b*c?.7z"), "abc.7z");
        assert_eq!(sanitize_file_name("name. . "), "name");
        assert_eq!(sanitize_file_name("CON.7z"), "_CON.7z");
        assert_eq!(sanitize_file_name("Northern Roads-12345-1-0.7z"), "Northern Roads-12345-1-0.7z");
    }

    #[test]
    fn percent() {
        assert_eq!(percent_decode("a%20b%2Fc%zz%4"), "a b/c%zz%4");
        assert_eq!(percent_decode("%D0%A2"), "Т");
    }

    #[test]
    fn versions() {
        assert!(is_newer("2.2.8", "2.2.6"));
        assert!(!is_newer("2.2.6", "2.2.6"));
        assert!(is_newer("1.10", "1.9"));
        assert!(!is_newer("1.9", "1.10"));
        assert!(is_newer("v2", "1.5.3"));
        assert!(!is_newer("1.0", "1.0.0"));
        assert!(is_newer("1.0.1", "1.0"));
        assert!(is_newer("1.0a", "1.0"));
        assert!(!is_newer("2.0", "d2026.11.14"), "date versions are unknown");
        assert!(!is_newer("", "1.0"));
        assert!(is_newer("Gold", "Final"), "two text-only versions: different = newer");
        assert!(!is_newer("Beta", "1.0"));
        assert!(is_date_version("d2025.10.31.0"));
        assert!(!is_date_version("dev"));
    }

    #[test]
    fn times() {
        assert_eq!(iso_secs(0).as_deref(), Some("1970-01-01T00:00:00.000Z"));
        assert_eq!(parse_iso("2021-11-12T14:44:58Z"), Some(1636728298));
        assert_eq!(parse_iso("nope"), None);
    }
}
