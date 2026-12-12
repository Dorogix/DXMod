//! Versions for «Помощник установки» (design note §1.7): from a download's `.meta`, the Nexus
//! file name, a hand-written archive name (`-v0.2.7`, `_V5.0.2`, ` v0.4.1`, ` 1.2.0`), a FOMOD
//! `info.xml` `<Version>` and the first lines of a README. Dates are never versions (MO2 writes
//! `d2026.11.19` for a download without `.meta`). Priority: `.meta` > Nexus name > hand-written
//! name > FOMOD > README; a disagreement is reported, never silently resolved.

use std::cmp::Ordering;

/// Where a version was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VersionSource {
    Meta,
    NexusName,
    FileName,
    Fomod,
    Readme,
}

impl VersionSource {
    /// Russian, for the hint («из имени архива»).
    pub fn ru(self) -> &'static str {
        match self {
            VersionSource::Meta => "из сведений о загрузке (.meta)",
            VersionSource::NexusName => "из имени архива Nexus",
            VersionSource::FileName => "из имени архива",
            VersionSource::Fomod => "из установщика FOMOD",
            VersionSource::Readme => "из README",
        }
    }
}

/// One version found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionFound {
    pub version: String,
    pub source: VersionSource,
    /// Where exactly («OSubmissivePet-WIP-v0.2.7.zip», «README.txt:1»).
    pub evidence: String,
}

/// The chosen version and the sources that disagree with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionPick {
    pub chosen: VersionFound,
    /// Sources that say the same.
    pub agree: Vec<VersionFound>,
    pub disagree: Vec<VersionFound>,
}

/// `d2026.11.19`, `2026.11.19`, `2026-11-19`, `20261119`, `2026-11-02T00-39Z`.
pub fn is_date_version(v: &str) -> bool {
    let t = v.trim().trim_start_matches(['d', 'D']);
    let digits: String = t.chars().filter(char::is_ascii_digit).collect();
    let year = |s: &str| s.parse::<u32>().is_ok_and(|y| (1990..=2100).contains(&y));
    if t.len() == 8 && t.bytes().all(|b| b.is_ascii_digit()) {
        return year(&t[..4]) && t[4..6].parse::<u32>().is_ok_and(|m| (1..=12).contains(&m));
    }
    let parts: Vec<&str> = t.split(['.', '-', '/', 'T']).filter(|p| !p.is_empty()).collect();
    parts.len() >= 3
        && parts[0].len() == 4
        && year(parts[0])
        && parts[1].parse::<u32>().is_ok_and(|m| (1..=12).contains(&m))
        && parts[2].bytes().take_while(u8::is_ascii_digit).count() > 0
        && digits.len() >= 6
}

/// A cleaned version (`v0.2.7` → `0.2.7`); `None` for a date, an empty or a non-version text.
pub fn clean(v: &str) -> Option<String> {
    let t = v.trim().trim_matches(|c: char| c == '(' || c == ')' || c == '[' || c == ']');
    let t = t.strip_prefix(['v', 'V']).unwrap_or(t).trim();
    if t.is_empty() || t.len() > 32 || is_date_version(t) || !t.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    if !t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+')) {
        return None;
    }
    Some(t.to_string())
}

/// A version written by hand in an archive name: `Mod-WIP-v0.2.7.zip` → `0.2.7`,
/// `CurseOfLife_V5.0.2.zip` → `5.0.2`, `PPA - Penetration Physics v0.0.39` → `0.0.39`,
/// `Mod 1.2.0.7z` → `1.2.0`. A bare number needs at least one dot (`Mod 2` is a name);
/// `v2` is accepted.
pub fn from_file_name(file: &str) -> Option<String> {
    let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let stem = match base.rsplit_once('.') {
        Some((s, e)) if matches!(e.to_ascii_lowercase().as_str(), "7z" | "zip" | "rar") => s,
        _ => base,
    };
    let b = stem.as_bytes();
    let mut best: Option<String> = None;
    let mut i = 0;
    while i < b.len() {
        let sep_before = i == 0 || matches!(b[i - 1], b' ' | b'_' | b'-' | b'(' | b'[');
        if !sep_before {
            i += 1;
            continue;
        }
        let mut j = i;
        let v_prefix = matches!(b[j], b'v' | b'V');
        if v_prefix {
            j += 1;
        }
        let start = j;
        while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
            j += 1;
        }
        // An optional letter suffix (`1.2b`).
        if j < b.len() && b[j].is_ascii_alphabetic() && (j + 1 == b.len() || !b[j + 1].is_ascii_alphanumeric()) && j > start {
            j += 1;
        }
        let token = stem[start..j].trim_end_matches('.');
        let ends_ok = j == b.len() || matches!(b[j], b' ' | b'_' | b'-' | b')' | b']' | b'.');
        let has_dot = token.contains('.');
        // A timestamp-like token or a Nexus id (a long bare number) is not a version.
        let long_number = !has_dot && token.len() > 4;
        if !token.is_empty()
            && ends_ok
            && token.starts_with(|c: char| c.is_ascii_digit())
            && (has_dot || v_prefix)
            && !long_number
            && let Some(v) = clean(token)
        {
            best = Some(v);
        }
        i = j.max(i + 1);
    }
    best
}

/// The version in the first lines of a README (`OSubmissivePet  0.2.7`, `Version 1.4`,
/// `v0.8.0 WIP`): (version, 1-based line). Only lines 1–5 that are short count.
pub fn from_readme(text: &str) -> Option<(String, usize)> {
    for (n, line) in text.lines().take(8).enumerate() {
        let l = line.trim();
        if l.is_empty() || l.chars().count() > 80 || l.chars().all(|c| matches!(c, '=' | '-' | '*' | '#' | '_' | ' ')) {
            continue;
        }
        if n >= 5 {
            break;
        }
        for (k, w) in l.split_whitespace().enumerate() {
            let w = w.trim_matches(|c: char| matches!(c, ',' | ':' | ';' | '(' | ')' | '[' | ']'));
            let prev = l.split_whitespace().nth(k.wrapping_sub(1)).unwrap_or("").to_lowercase();
            let labelled = prev.starts_with("version") || prev.starts_with("версия") || prev == "ver" || prev == "ver.";
            let v_word = w.starts_with(['v', 'V']) && w[1..].starts_with(|c: char| c.is_ascii_digit());
            if (w.contains('.') || labelled || v_word)
                && let Some(v) = clean(w)
                && (v.contains('.') || labelled || v_word)
                && v.split('.').all(|p| !p.is_empty())
            {
                return Some((v, n + 1));
            }
        }
    }
    None
}

/// Numeric parts of a version: `1.2.3b` → [1, 2, 3, b as 1]; `None` when it has no number.
fn parts(v: &str) -> Option<Vec<(u64, String)>> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let mut out = Vec::new();
    for p in v.split(['.', '-', '_', '+']) {
        let digits: String = p.chars().take_while(char::is_ascii_digit).collect();
        let rest: String = p.chars().skip_while(char::is_ascii_digit).collect::<String>().to_lowercase();
        let n = digits.parse::<u64>().ok();
        match n {
            Some(n) => out.push((n, rest)),
            None if out.is_empty() => return None,
            None => break,
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Compares two versions numerically (`0.2.10` > `0.2.9`, `1.0` = `1.0.0`); `None` when either
/// has no number or is a date.
pub fn compare(a: &str, b: &str) -> Option<Ordering> {
    if is_date_version(a) || is_date_version(b) {
        return None;
    }
    let (mut x, mut y) = (parts(a)?, parts(b)?);
    let n = x.len().max(y.len());
    x.resize(n, (0, String::new()));
    y.resize(n, (0, String::new()));
    Some(x.cmp(&y))
}

/// `have` ≥ `min`; `None` when they cannot be compared.
pub fn at_least(have: &str, min: &str) -> Option<bool> {
    compare(have, min).map(|o| o != Ordering::Less)
}

/// Same version for the user (`v1.0` = `1.0.0`).
pub fn same(a: &str, b: &str) -> bool {
    compare(a, b) == Some(Ordering::Equal)
}

/// A version as a download's `.meta` or Nexus file name gives it: anything with a digit that is
/// not a date (Nexus also has `X.2`, `1.5.0-1`).
pub fn clean_nexus(v: &str) -> Option<String> {
    let t = v.trim();
    (!t.is_empty() && t.len() <= 32 && t.chars().any(|c| c.is_ascii_digit()) && !is_date_version(t) && !t.contains(char::is_whitespace))
        .then(|| t.trim_start_matches(['v', 'V']).to_string())
}

fn usable(f: &VersionFound) -> bool {
    match f.source {
        VersionSource::Meta | VersionSource::NexusName => clean_nexus(&f.version).is_some(),
        _ => clean(&f.version).is_some(),
    }
}

/// The version by priority; the sources that disagree are kept.
pub fn pick(found: &[VersionFound]) -> Option<VersionPick> {
    let mut sorted: Vec<&VersionFound> = found.iter().filter(|f| usable(f)).collect();
    sorted.sort_by_key(|f| f.source);
    let chosen = (*sorted.first()?).clone();
    let (agree, disagree): (Vec<&VersionFound>, Vec<&VersionFound>) =
        sorted[1..].iter().partition(|f| same(&f.version, &chosen.version) || f.version == chosen.version);
    Some(VersionPick {
        chosen,
        agree: agree.into_iter().cloned().collect(),
        disagree: disagree.into_iter().cloned().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_written_names() {
        let v = |s: &str| from_file_name(s);
        assert_eq!(v("OSubmissivePet-WIP-v0.2.7.zip").as_deref(), Some("0.2.7"));
        assert_eq!(v("CurseOfLife_V5.0.2.zip").as_deref(), Some("5.0.2"));
        assert_eq!(v("PPA - Penetration Physics v0.0.39.zip").as_deref(), Some("0.0.39"));
        assert_eq!(v("Some Mod 1.2.0.7z").as_deref(), Some("1.2.0"));
        assert_eq!(v("OMind-WIP-v0.8.0.zip").as_deref(), Some("0.8.0"));
        assert_eq!(v("Mod v2.zip").as_deref(), Some("2"));
        assert_eq!(v("Mod 2.zip"), None);
        assert_eq!(v("Mod 2024.zip"), None);
        assert_eq!(v("Mod 2026.11.19.zip"), None);
        assert_eq!(v("665525956_GRIET2.3Texturesin2k(Brightearsver).zip"), None);
        assert_eq!(v("Fresh Loading Screens 3.0-167786-3-0-1766859773.rar").as_deref(), Some("3.0"));
        assert_eq!(v("Mod (v1.4b).7z").as_deref(), Some("1.4b"));
        assert_eq!(v("plain.zip"), None);
    }

    #[test]
    fn dates_are_not_versions() {
        for d in ["d2026.11.19", "2026.11.19", "2026-11-19", "20261119", "2026-11-02T00-39Z", "D2025.1.3"] {
            assert!(is_date_version(d), "{d}");
            assert_eq!(clean(d), None, "{d}");
        }
        for v in ["0.2.7", "1.6.1170", "3.1.7.0", "8.0+", "2"] {
            assert!(!is_date_version(v), "{v}");
        }
        assert_eq!(clean("v0.2.7").as_deref(), Some("0.2.7"));
        assert_eq!(clean("8.0+ SE2023"), None);
        assert_eq!(clean("beta"), None);
    }

    #[test]
    fn readme_first_lines() {
        assert_eq!(from_readme("OSubmissivePet  0.2.7\n=====\n\nW.I.P.\n"), Some(("0.2.7".into(), 1)));
        assert_eq!(from_readme("\n\nMy Mod\nVersion 1.4\n"), Some(("1.4".into(), 4)));
        assert_eq!(from_readme("Cool Mod v2 WIP"), Some(("2".into(), 1)));
        assert_eq!(from_readme("A mod about 2 cats.\nIt has 3 dogs."), None);
        assert_eq!(from_readme("Updated 2026.11.19"), None);
        assert_eq!(from_readme("1\n2\n3\n4\n5\n6\nVersion 9.9"), None);
    }

    #[test]
    fn compare_pick_and_disagreement() {
        assert_eq!(compare("0.2.10", "0.2.9"), Some(Ordering::Greater));
        assert_eq!(compare("1.0", "1.0.0"), Some(Ordering::Equal));
        assert_eq!(compare("2.42", "2.4"), Some(Ordering::Greater));
        assert_eq!(compare("d2026.11.19", "1.0"), None);
        assert_eq!(at_least("7.3.1", "7.3"), Some(true));
        assert_eq!(at_least("8.0", "8.0+"), Some(true));
        assert_eq!(at_least("7.2", "7.3"), Some(false));
        let f = |v: &str, s: VersionSource| VersionFound { version: v.into(), source: s, evidence: String::new() };
        let p = pick(&[f("2.4", VersionSource::Fomod), f("2.42", VersionSource::NexusName), f("2.42", VersionSource::Readme)]).unwrap();
        assert_eq!(p.chosen.version, "2.42");
        assert_eq!(p.chosen.source, VersionSource::NexusName);
        assert_eq!(p.agree.len(), 1);
        assert_eq!(p.disagree[0].version, "2.4");
        assert!(pick(&[f("d2026.11.19", VersionSource::Meta)]).is_none());
        // Nexus versions may start with a letter.
        assert_eq!(pick(&[f("X.2", VersionSource::NexusName)]).unwrap().chosen.version, "X.2");
        assert!(pick(&[f("X.2", VersionSource::FileName)]).is_none());
        let p = pick(&[f("d2026.11.19", VersionSource::Meta), f("0.2.7", VersionSource::FileName)]).unwrap();
        assert_eq!(p.chosen.version, "0.2.7");
    }
}
