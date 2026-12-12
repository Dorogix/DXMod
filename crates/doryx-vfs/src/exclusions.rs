//! Root Builder exclusion matching (`rootbuilder_paths.py:59-89`).
//!
//! An entry is either a Python `glob` pattern relative to a Root folder (recursive, `**` allowed,
//! case-insensitive on Windows) or `r:<regex>` matched with `re.match` against the relative path
//! (backslash separators, anchored at the start only). A glob that matches a folder excludes
//! every file below it. Like Python's `glob`, wildcards never match names starting with `.`.

use std::path::{Component, Path};

use regex::Regex;

#[derive(Debug, Clone)]
enum Tok {
    Lit(char),
    Star,
    One,
    Class {
        negate: bool,
        ranges: Vec<(char, char)>,
    },
}

#[derive(Debug, Clone)]
enum Comp {
    /// `**`: zero or more non-hidden folders.
    Recursive,
    /// A component without wildcards (compared case-insensitively).
    Literal(String),
    /// A component with `*`, `?` or `[...]`.
    Pattern { toks: Vec<Tok>, dot_ok: bool },
}

/// Compiled exclusion list.
#[derive(Debug, Clone, Default)]
pub struct Exclusions {
    globs: Vec<Vec<Comp>>,
    regexes: Vec<Regex>,
    /// Entries that could not be compiled.
    pub warnings: Vec<String>,
}

impl Exclusions {
    /// Compiles entries; empty entries are ignored, invalid regexes produce a warning.
    pub fn new<S: AsRef<str>>(entries: &[S]) -> Self {
        let mut ex = Exclusions::default();
        for e in entries {
            let e = e.as_ref().trim();
            if e.is_empty() {
                continue;
            }
            if let Some(re) = e.strip_prefix("r:") {
                match Regex::new(&format!("^(?:{re})")) {
                    Ok(r) => ex.regexes.push(r),
                    Err(err) => ex.warnings.push(format!("exclusion {e:?} ignored: {err}")),
                }
            } else {
                let comps: Vec<Comp> = e
                    .split(['/', '\\'])
                    .filter(|c| !c.is_empty() && *c != ".")
                    .map(compile_comp)
                    .collect();
                if !comps.is_empty() {
                    ex.globs.push(comps);
                }
            }
        }
        ex
    }

    /// True when a folder (relative path) is excluded by a glob; everything below it is too.
    pub fn dir_excluded(&self, rel: &Path) -> bool {
        let comps = names(rel);
        (1..=comps.len()).any(|k| self.globs.iter().any(|g| matches(g, &comps[..k])))
    }

    /// True when a file (relative path) is excluded by a glob on it or a parent, or by a regex.
    pub fn file_excluded(&self, rel: &Path) -> bool {
        if self.dir_excluded(rel) {
            return true;
        }
        if self.regexes.is_empty() {
            return false;
        }
        let s = names(rel).join("\\");
        self.regexes.iter().any(|r| r.is_match(&s))
    }
}

fn names(rel: &Path) -> Vec<String> {
    rel.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

fn compile_comp(c: &str) -> Comp {
    if c == "**" {
        return Comp::Recursive;
    }
    if !c.contains(['*', '?', '[']) {
        return Comp::Literal(c.to_lowercase());
    }
    let chars: Vec<char> = c.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                if !matches!(toks.last(), Some(Tok::Star)) {
                    toks.push(Tok::Star);
                }
            }
            '?' => toks.push(Tok::One),
            '[' => {
                // fnmatch: `[!...]` negates, a leading `]` is literal, no closing `]` = literal `[`.
                let mut j = i + 1;
                let negate = chars.get(j) == Some(&'!');
                if negate {
                    j += 1;
                }
                let start = j;
                if chars.get(j) == Some(&']') {
                    j += 1;
                }
                while j < chars.len() && chars[j] != ']' {
                    j += 1;
                }
                if j >= chars.len() {
                    toks.push(Tok::Lit('['));
                } else {
                    let body: Vec<char> = chars[start..j]
                        .iter()
                        .flat_map(|c| c.to_lowercase())
                        .collect();
                    let mut ranges = Vec::new();
                    let mut k = 0;
                    while k < body.len() {
                        if k + 2 < body.len() && body[k + 1] == '-' {
                            ranges.push((body[k], body[k + 2]));
                            k += 3;
                        } else {
                            ranges.push((body[k], body[k]));
                            k += 1;
                        }
                    }
                    toks.push(Tok::Class { negate, ranges });
                    i = j;
                }
            }
            ch => toks.extend(ch.to_lowercase().map(Tok::Lit)),
        }
        i += 1;
    }
    Comp::Pattern {
        toks,
        dot_ok: c.starts_with('.'),
    }
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

fn matches(pat: &[Comp], path: &[String]) -> bool {
    match pat.first() {
        None => path.is_empty(),
        Some(Comp::Recursive) => {
            for k in 0..=path.len() {
                if k > 0 && is_hidden(&path[k - 1]) {
                    break;
                }
                if matches(&pat[1..], &path[k..]) {
                    return true;
                }
            }
            false
        }
        Some(Comp::Literal(l)) => {
            !path.is_empty() && path[0].to_lowercase() == *l && matches(&pat[1..], &path[1..])
        }
        Some(Comp::Pattern { toks, dot_ok }) => {
            !path.is_empty()
                && (*dot_ok || !is_hidden(&path[0]))
                && name_match(toks, &path[0].to_lowercase().chars().collect::<Vec<_>>())
                && matches(&pat[1..], &path[1..])
        }
    }
}

fn name_match(toks: &[Tok], s: &[char]) -> bool {
    match toks.first() {
        None => s.is_empty(),
        Some(Tok::Star) => (0..=s.len()).any(|k| name_match(&toks[1..], &s[k..])),
        Some(Tok::One) => !s.is_empty() && name_match(&toks[1..], &s[1..]),
        Some(Tok::Lit(c)) => s.first() == Some(c) && name_match(&toks[1..], &s[1..]),
        Some(Tok::Class { negate, ranges }) => {
            let Some(&c) = s.first() else { return false };
            let inside = ranges.iter().any(|&(a, b)| a <= c && c <= b);
            inside != *negate && name_match(&toks[1..], &s[1..])
        }
    }
}

/// True for names Python's `glob` skips during enumeration (`files()` uses `**/*`).
pub(crate) fn hidden_name(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(list: &[&str]) -> Exclusions {
        Exclusions::new(list)
    }

    #[test]
    fn trueae_defaults() {
        let e = ex(&[
            "Saves",
            "Morrowind.ini",
            "Data",
            "Data Files",
            "Data",
            "Data Files",
            "PrecacheGrass.txt",
        ]);
        assert!(e.file_excluded(Path::new(r"data\Skyrim.esm")));
        assert!(e.file_excluded(Path::new(r"DATA\SKSE\Plugins\x.dll")));
        assert!(e.file_excluded(Path::new("precachegrass.txt")));
        assert!(!e.file_excluded(Path::new("skse64_loader.exe")));
        assert!(!e.file_excluded(Path::new(r"enbseries\Data.fx")));
        assert!(e.dir_excluded(Path::new("Saves")));
    }

    #[test]
    fn globs_and_regex() {
        let e = ex(&[
            "**/*.log",
            "enbcache",
            "r:reshade-shaders\\\\Textures\\\\.*",
            "r:([bad",
        ]);
        assert_eq!(e.warnings.len(), 1);
        assert!(e.file_excluded(Path::new("enblocal.log")));
        assert!(e.file_excluded(Path::new(r"a\b\c.LOG")));
        assert!(
            !e.file_excluded(Path::new(r"a\.hidden\c.log")),
            "** does not descend into hidden folders"
        );
        assert!(e.file_excluded(Path::new(r"enbcache\x.bin")));
        assert!(e.file_excluded(Path::new(r"reshade-shaders\Textures\a.png")));
        assert!(!e.file_excluded(Path::new(r"reshade-shaders\Shaders\a.fx")));
        let all = ex(&["**"]);
        assert!(all.file_excluded(Path::new("x.dll")));
        let cls = ex(&["d3d1[0-1].dll", "*.[!t]xt"]);
        assert!(cls.file_excluded(Path::new("D3D11.dll")));
        assert!(!cls.file_excluded(Path::new("d3d12.dll")));
        assert!(cls.file_excluded(Path::new("a.ext")));
        assert!(!cls.file_excluded(Path::new("a.txt")));
        assert!(!ex(&["*"]).file_excluded(Path::new(".gitignore")));
    }
}
