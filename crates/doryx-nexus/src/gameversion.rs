//! Which Skyrim game versions a Nexus file names, for the update check's warning «2.3.1, похоже,
//! только для Skyrim 1.7 — у вас 1.6.1170» ([`other_runtime_warning`]).
//!
//! Conservative on purpose (a wrong warning would hide a good update):
//! - only numbers count, never edition words (`SE`, `AE`, `Special Edition` name the whole game
//!   line in countless mod names);
//! - a number counts as a game version when it looks like a game build (`1.5.97`, `1.6.1170`,
//!   `1.7.104`, VR `1.4.15`; a third part of at least 16 / 317 / 99 / exactly 15), has a
//!   wildcard (`1.6.x`), or follows `Skyrim`, `SE`, `SSE`, `AE`, `VR`, `GOG`, `Steam`,
//!   `runtime` or `game` (`Skyrim 1.7`); `v1.6` and the file's own version are mod versions;
//! - the file name and archive name are read first; the description only when they name no game
//!   version, and then only lines that state a requirement (`requires`, `only`, `runtime`…) and
//!   do not talk about older files;
//! - a version of the same minor line as the game (`1.7.99` on 1.7.104, `1.6.640` on 1.6.1170)
//!   is not a mismatch; explicit bounds are (`1.7.99+` on 1.6.1170, `1.5.39 - 1.5.97`,
//!   `pre-1.6.629`, `1.6.353 and earlier`);
//! - the warning needs EVERY file of the newest version to name only other game versions: one
//!   file for the game (or one that names none) and there is no warning.

use serde::{Deserialize, Serialize};

/// The build's game for the warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameRuntime {
    /// `[1, 6, 1170]`.
    pub version: [u64; 3],
    /// How the warning names it: `1.6.1170`, `GOG 1.6.1179`.
    pub label: String,
}

/// A Nexus file as the update check keeps it (public data, plain text).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct FileText {
    pub version: Option<String>,
    /// File title.
    pub name: String,
    /// Archive name on the CDN.
    pub file_name: String,
    /// Description without markup, at most [`DESCRIPTION_MAX`] characters.
    pub description: String,
}

/// Characters of a description kept for the check.
pub const DESCRIPTION_MAX: usize = 1200;

type Version = [u64; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bound {
    /// `1.7.99` (a build of a minor line).
    Exact(Version),
    /// `1.6.x`, `Skyrim 1.7` (a minor line).
    Line(u64, u64),
    /// `1.7.99+`, `1.6.629 and later`.
    AtLeast(Version),
    /// `1.6.353 and earlier`, `up to 1.6.353`.
    AtMost(Version),
    /// `pre-1.6.629`, `before 1.6.1130`.
    Below(Version),
    /// `1.5.39 - 1.5.97`.
    Range(Version, Version),
}

const AT_LEAST: [&str; 12] = [
    "and later", "or later", "and newer", "or newer", "and higher", "or higher", "and up",
    "and above", "or above", "or greater", "and greater", "onwards",
];
const AT_MOST: [&str; 8] = [
    "and earlier", "or earlier", "and older", "or older", "and below", "or below", "and lower",
    "or lower",
];
const CONTEXT: [&str; 10] = [
    "skyrim", "se", "sse", "ae", "vr", "gog", "steam", "runtime", "game", "edition",
];

/// Digits and dots at `b[i..]`: the numbers, whether a `.x` / `.xx` / `.*` wildcard follows,
/// and the end index.
fn read_version(b: &[u8], mut i: usize) -> (Vec<u64>, bool, usize) {
    let mut parts = Vec::new();
    loop {
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let digits = std::str::from_utf8(&b[start..i]).unwrap_or("");
        parts.push(digits.parse::<u64>().unwrap_or(u64::MAX));
        if i + 1 < b.len() && b[i] == b'.' && b[i + 1].is_ascii_digit() {
            i += 1;
            continue;
        }
        if i + 1 < b.len() && b[i] == b'.' && matches!(b[i + 1], b'x' | b'*') {
            let mut j = i + 1;
            while j < b.len() && matches!(b[j], b'x' | b'*') {
                j += 1;
            }
            // `1.6.xxx` but not `1.6.xbox`
            if j >= b.len() || !b[j].is_ascii_alphanumeric() {
                return (parts, true, j);
            }
        }
        return (parts, false, i);
    }
}

/// A game build number: VR 1.4.15, SE 1.5.16+, AE 1.6.317+, 1.7.99+.
fn build_like(p: &[u64]) -> bool {
    p.len() >= 3
        && p[0] == 1
        && match p[1] {
            4 => p[2] == 15,
            5 => (16..1000).contains(&p[2]),
            6 => (317..10_000).contains(&p[2]),
            7 => (99..10_000).contains(&p[2]),
            _ => false,
        }
}

fn game_line(p: &[u64]) -> bool {
    p.len() >= 2 && p[0] == 1 && (4..=7).contains(&p[1])
}

fn pad(p: &[u64], fill: u64) -> Version {
    [
        p.first().copied().unwrap_or(fill),
        p.get(1).copied().unwrap_or(fill),
        p.get(2).copied().unwrap_or(fill),
    ]
}

/// The last `n` words before byte `i` of `lower`.
fn words_before(lower: &str, i: usize, n: usize) -> Vec<&str> {
    let mut w: Vec<&str> = lower[..i]
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    let keep = w.len().saturating_sub(n);
    w.drain(..keep);
    w
}

/// Game versions named in `text`; `own` = the file's own version (never a game version).
fn bounds(text: &str, own: Option<&str>) -> Vec<Bound> {
    let lower = text.to_lowercase();
    let b = lower.as_bytes();
    let own = own.map(|v| v.trim().trim_start_matches(['v', 'V']).to_lowercase());
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit() || (i > 0 && (b[i - 1].is_ascii_digit() || b[i - 1] == b'.')) {
            i += 1;
            continue;
        }
        let (parts, wildcard, end) = read_version(b, i);
        let next = end.max(i + 1);
        if !game_line(&parts) || parts.len() > 4 {
            i = next;
            continue;
        }
        let v_prefixed = i > 0 && b[i - 1] == b'v' && (i < 2 || !b[i - 2].is_ascii_alphanumeric());
        let token = &lower[i..end];
        let is_own = own.as_deref().is_some_and(|o| o == token);
        let context = words_before(&lower, i - usize::from(v_prefixed), 1)
            .iter()
            .any(|w| CONTEXT.contains(w));
        let accepted = !is_own && (wildcard || build_like(&parts) || (context && !v_prefixed));
        if !accepted {
            i = next;
            continue;
        }
        let rest = lower[end..].trim_start();
        let before = lower[..i - usize::from(v_prefixed)].trim_end();
        let lo = pad(&parts, 0);
        let line = wildcard || parts.len() == 2;
        let mut consumed = end;
        let bound = if let Some(r) = rest.strip_prefix('+') {
            consumed = lower.len() - r.len();
            Bound::AtLeast(lo)
        } else if AT_LEAST.iter().any(|p| rest.starts_with(p)) {
            Bound::AtLeast(lo)
        } else if AT_MOST.iter().any(|p| rest.starts_with(p)) {
            Bound::AtMost(pad(&parts, u64::MAX))
        } else if ["pre-", "pre ", "before", "below", "prior to", "older than"]
            .iter()
            .any(|p| before.ends_with(p.trim_end()))
        {
            Bound::Below(lo)
        } else if ["up to", "until", "upto"].iter().any(|p| before.ends_with(p)) {
            Bound::AtMost(pad(&parts, u64::MAX))
        } else {
            // A range: `1.5.39 - 1.5.97`, `1.6.318–1.7.104`, `1.6.629 to 1.6.640`.
            let range = ["-", "–", "—", "~", "to "].iter().find_map(|sep| {
                let r = rest.strip_prefix(sep)?.trim_start();
                let r = r.strip_prefix('v').unwrap_or(r);
                let at = lower.len() - r.len();
                if !r.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                    return None;
                }
                let (hi, hi_wild, hi_end) = read_version(b, at);
                (game_line(&hi) && (hi_wild || build_like(&hi)))
                    .then(|| (pad(&hi, u64::MAX), hi_end))
            });
            match range {
                Some((hi, hi_end)) => {
                    consumed = hi_end;
                    Bound::Range(lo, hi)
                }
                None if line => Bound::Line(parts[0], parts[1]),
                None => Bound::Exact(lo),
            }
        };
        out.push(bound);
        i = consumed.max(next);
    }
    out
}

/// The game is not covered by `b` (see the module docs for the same-line rule).
fn outside(b: Bound, rt: Version) -> bool {
    let line = |v: Version| (v[0], v[1]) != (rt[0], rt[1]);
    match b {
        Bound::Exact(v) => line(v),
        Bound::Line(a, m) => (a, m) != (rt[0], rt[1]),
        Bound::AtLeast(lo) => rt < lo,
        Bound::AtMost(hi) => rt > hi,
        Bound::Below(lo) => rt >= lo,
        Bound::Range(lo, hi) => rt < lo || rt > hi,
    }
}

fn show(v: Version) -> String {
    v.iter()
        .take_while(|&&p| p != u64::MAX)
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

fn describe(b: Bound) -> String {
    let line = |a: u64, m: u64| if (a, m) == (1, 4) { "VR".to_string() } else { format!("{a}.{m}") };
    match b {
        Bound::Exact(v) => line(v[0], v[1]),
        Bound::Line(a, m) => line(a, m),
        Bound::AtLeast(lo) => format!("{}+", show(lo)),
        Bound::AtMost(hi) => format!("до {} включительно", show(hi)),
        Bound::Below(lo) => format!("до {}", show(lo)),
        Bound::Range(lo, hi) => format!("{}–{}", show(lo), show(hi)),
    }
}

/// Description lines that state a requirement (and are not about older files).
fn requirement_lines(description: &str) -> String {
    const SAYS: [&str; 9] = [
        "require", "needs", "need ", "only", "runtime", "game version", "supports", "compatible with",
        "works with",
    ];
    const OLDER: [&str; 6] = ["older", "old file", "previous", "legacy", "if you", "use the"];
    // Sentences: lines, `; ` and `. ` (a bare `.` is inside version numbers).
    description
        .lines()
        .flat_map(|l| l.split("; "))
        .flat_map(|l| l.split(". "))
        .filter(|l| {
            let l = l.to_lowercase();
            SAYS.iter().any(|s| l.contains(s)) && !OLDER.iter().any(|s| l.contains(s))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The game versions a file names: its title and archive name, else the requirement lines of
/// its description.
fn file_bounds(f: &FileText) -> Vec<Bound> {
    let own = f.version.as_deref();
    let found = bounds(&format!("{}\n{}", f.name, f.file_name), own);
    if found.is_empty() {
        bounds(&requirement_lines(&f.description), own)
    } else {
        found
    }
}

/// What one file says about the game: `None` = names no game version or fits `rt`; else the
/// versions it names (all other than `rt`).
fn targets_other(f: &FileText, rt: Version) -> Option<Vec<Bound>> {
    let found = file_bounds(f);
    (!found.is_empty() && found.iter().all(|&b| outside(b, rt))).then_some(found)
}

/// `b` names `rt` itself: the exact build, its minor line (`1.6.x`), a lower bound of the same
/// line (`1.6.1130+`, `1.7.99+` on 1.7.104) or a range that holds it. An older line's lower
/// bound (`1.6.640+` on 1.7.104) does not count: written before that game existed.
fn names(b: Bound, rt: Version) -> bool {
    let same_line = |v: Version| (v[0], v[1]) == (rt[0], rt[1]);
    match b {
        Bound::Exact(v) => v == rt,
        Bound::Line(a, m) => (a, m) == (rt[0], rt[1]),
        Bound::AtLeast(lo) => same_line(lo) && lo <= rt,
        Bound::AtMost(hi) => same_line(hi) && rt <= hi,
        Bound::Range(lo, hi) => lo <= rt && rt <= hi,
        Bound::Below(_) => false,
    }
}

/// Whether one of `files` positively names the game `rt` (see [`names`]): for a mod built per
/// game version, its newest version is then a plain update for this game.
pub fn names_runtime(files: &[FileText], rt: &GameRuntime) -> bool {
    files
        .iter()
        .any(|f| file_bounds(f).into_iter().any(|b| names(b, rt.version)))
}

/// The warning for an update to `latest` whose newest files are `files`, on `rt`: Russian,
/// `None` unless every file clearly names only other game versions (see the module docs).
pub fn other_runtime_warning(latest: &str, files: &[FileText], rt: &GameRuntime) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let mut seen: Vec<String> = Vec::new();
    for f in files {
        for b in targets_other(f, rt.version)? {
            let d = describe(b);
            if !seen.contains(&d) {
                seen.push(d);
            }
        }
    }
    seen.truncate(3);
    Some(format!(
        "{}, похоже, только для Skyrim {} — у вас {}",
        latest.trim(),
        seen.join(", "),
        rt.label
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(v: Version) -> GameRuntime {
        GameRuntime {
            version: v,
            label: if v == [1, 6, 1179] { "GOG 1.6.1179".into() } else { show(v) },
        }
    }

    fn file(name: &str, version: &str, description: &str) -> FileText {
        FileText {
            version: Some(version.into()),
            name: name.into(),
            file_name: format!("{name}-1-{version}.7z"),
            description: description.into(),
        }
    }

    const AE1170: Version = [1, 6, 1170];
    const AE17: Version = [1, 7, 104];
    const SE: Version = [1, 5, 97];

    #[test]
    fn newest_files_for_another_game_version() {
        // Engine Fixes 7.0.21 (real file name) on 1.6.1170: a 1.7 build.
        let ef = [file("Engine Fixes 7.0.21 beta for Skyrim AE 1.7.99", "7.0.21", "")];
        assert_eq!(
            other_runtime_warning("7.0.21", &ef, &rt(AE1170)).as_deref(),
            Some("7.0.21, похоже, только для Skyrim 1.7 — у вас 1.6.1170")
        );
        // The same file on 1.7.104: same minor line, no warning.
        assert_eq!(other_runtime_warning("7.0.21", &ef, &rt(AE17)), None);
        // SKSE 2.3.1: the name says nothing, the description states the runtime.
        let skse = [file(
            "Skyrim Script Extender (SKSE64) Steam",
            "2.3.1",
            "Current Anniversary Edition build 2.3.1 for runtime 1.7.104.",
        )];
        assert_eq!(
            other_runtime_warning("2.3.1", &skse, &rt(AE1170)).as_deref(),
            Some("2.3.1, похоже, только для Skyrim 1.7 — у вас 1.6.1170")
        );
        assert_eq!(other_runtime_warning("2.3.1", &skse, &rt(AE17)), None);
        // A minimum: «requires 1.7.99 or later».
        let ussep = [file(
            "Unofficial Skyrim Special Edition Patch",
            "4.3.9c",
            // As kept: markup stripped.
            "Requires Skyrim 1.7.99 or later. Does not work on older game versions.",
        )];
        assert_eq!(
            other_runtime_warning("4.3.9c", &ussep, &rt(AE1170)).as_deref(),
            Some("4.3.9c, похоже, только для Skyrim 1.7.99+ — у вас 1.6.1170")
        );
        assert_eq!(other_runtime_warning("4.3.9c", &ussep, &rt(AE17)), None);
        // An SE-only range on 1.6.1170 and on GOG; VR only.
        let se = [file("(Part 1) SSE Engine Fixes for 1.5.39 - 1.5.97", "5.9.1", "")];
        assert_eq!(
            other_runtime_warning("5.9.1", &se, &rt([1, 6, 1179])).as_deref(),
            Some("5.9.1, похоже, только для Skyrim 1.5.39–1.5.97 — у вас GOG 1.6.1179")
        );
        assert_eq!(other_runtime_warning("5.9.1", &se, &rt(SE)), None);
        let vr = [file("Papyrus Extender VR 1.4.15", "4.3", "")];
        assert_eq!(
            other_runtime_warning("4.3", &vr, &rt(AE1170)).as_deref(),
            Some("4.3, похоже, только для Skyrim VR — у вас 1.6.1170")
        );
        // Explicit upper bounds.
        let pre = [file("Mod for pre-1.6.629 (SE)", "2.0", "")];
        assert!(other_runtime_warning("2.0", &pre, &rt(AE1170)).unwrap().contains("до 1.6.629"));
        assert_eq!(other_runtime_warning("2.0", &pre, &rt(SE)), None);
        let range = [file("Engine Fixes for 1.6.629-1.6.640", "6.1.1", "")];
        assert!(other_runtime_warning("6.1.1", &range, &rt(AE1170)).is_some());
    }

    #[test]
    fn no_warning_unless_every_file_names_only_other_versions() {
        // One file per game version of the newest release: there is one for this game.
        let both = [
            file("Mod 2.0 - 1.7.104", "2.0", ""),
            file("Mod 2.0 - 1.6.1170", "2.0", ""),
        ];
        assert_eq!(other_runtime_warning("2.0", &both, &rt(AE1170)), None);
        // One file names no game version at all: it may well fit.
        let neutral = [file("Mod 2.0 - 1.7.104", "2.0", ""), file("Mod 2.0", "2.0", "")];
        assert_eq!(other_runtime_warning("2.0", &neutral, &rt(AE1170)), None);
        // A file naming this game too.
        let multi = [file("Mod for 1.5.97, 1.6.1170 and 1.7.104", "3.1", "")];
        assert_eq!(other_runtime_warning("3.1", &multi, &rt(AE1170)), None);
        assert_eq!(other_runtime_warning("3.1", &[], &rt(AE1170)), None);
        // «1.6.640+» covers 1.7.104 (not proof, but no clear mismatch); `1.6.x` on 1.6.1170.
        let plus = [file("SKSE plugin (AE 1.6.640+)", "1.2.0", "")];
        assert_eq!(other_runtime_warning("1.2.0", &plus, &rt(AE17)), None);
        let line = [file("Engine Fixes for 1.6.xx", "6.0.1", "")];
        assert_eq!(other_runtime_warning("6.0.1", &line, &rt(AE1170)), None);
        assert!(other_runtime_warning("6.0.1", &line, &rt(SE)).is_some());
    }

    #[test]
    fn mod_versions_and_edition_words_are_not_game_versions() {
        for (name, version) in [
            ("Papyrus Extender - SSE 1.5.62 - v1.6", "1.6"),      // only on 1.5 → but v1.6 is the mod
            ("PapyrusUtil AE SE - Scripting Utility Functions", "4.6"),
            ("powerofthree's Tweaks SE", "1.5.1"),
            ("Better Jumping 1.7.1", "1.7.1"),
            ("Mod 1.5", "1.5"),
            ("Mod version 1.6.2", "1.6.2"),
            ("Anniversary Edition only", "2.0"),
            ("Special Edition", "2.0"),
        ] {
            let f = [file(name, version, "")];
            let w = other_runtime_warning(version, &f, &rt(AE17));
            if name.starts_with("Papyrus Extender - SSE 1.5.62") {
                // 1.5.62 is a game build: only the `v1.6` part is a mod version.
                assert_eq!(w.as_deref(), Some("1.6, похоже, только для Skyrim 1.5 — у вас 1.7.104"));
            } else {
                assert_eq!(w, None, "{name}");
            }
        }
        // Description lines about older files, or without a requirement, say nothing.
        let d = [file(
            "Mod",
            "3.0",
            "For 1.5.97 use the old file 2.1 in Old Files.\nChangelog: tested on 1.5.97.",
        )];
        assert_eq!(other_runtime_warning("3.0", &d, &rt(AE1170)), None);
        // `Skyrim 1.7` (two parts after a game word) counts.
        let w = [file("Mod for Skyrim 1.7", "1.0", "")];
        assert!(other_runtime_warning("1.0", &w, &rt(AE1170)).is_some());
    }
}
