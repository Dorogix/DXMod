//! Name helpers: words of a mod name, word globs, matching keys, Russian plurals and
//! separator display names.

/// Lower-case words of `name`: runs of letters and digits; apostrophes are dropped
/// (`Nether's` -> `nethers`), every other character separates words.
pub(crate) fn words(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in name.chars() {
        if matches!(ch, '\'' | '’' | '`' | '´') {
            continue;
        }
        if ch.is_alphanumeric() {
            cur.extend(ch.to_lowercase());
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Word glob: `*` matches any number of words, `abc*` matches one word starting with
/// `abc`, any other pattern word must equal the word.
pub(crate) fn glob_words(pattern: &[String], words: &[String]) -> bool {
    // Classic two-pointer wildcard matching with backtracking on the last `*`.
    let (mut p, mut w) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while w < words.len() {
        if p < pattern.len() && pattern[p] != "*" && word_matches(&pattern[p], &words[w]) {
            p += 1;
            w += 1;
        } else if p < pattern.len() && pattern[p] == "*" {
            star = Some((p, w));
            p += 1;
        } else if let Some((sp, sw)) = star {
            p = sp + 1;
            w = sw + 1;
            star = Some((sp, sw + 1));
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == "*" {
        p += 1;
    }
    p == pattern.len()
}

fn word_matches(pattern: &str, word: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => word.starts_with(prefix),
        None => pattern == word,
    }
}

/// Splits a pattern string into glob words (`*` stays a word of its own).
pub(crate) fn pattern_words(pattern: &str) -> Vec<String> {
    pattern
        .split_whitespace()
        .map(|w| {
            if w == "*" {
                "*".to_owned()
            } else {
                let star = w.ends_with('*');
                let mut s: String = words(w.trim_end_matches('*')).join("");
                if star {
                    s.push('*');
                }
                s
            }
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// Removes a Nexus download suffix: `Name-12345-1-2-1600000000` -> `Name`.
pub(crate) fn strip_nexus_suffix(name: &str) -> &str {
    let parts: Vec<&str> = name.split('-').collect();
    if parts.len() < 3 {
        return name;
    }
    let last = parts[parts.len() - 1].trim();
    let is_stamp = (9..=10).contains(&last.len()) && last.bytes().all(|b| b.is_ascii_digit());
    if !is_stamp {
        return name;
    }
    // Walk back over numeric-ish groups (mod id and version parts).
    let mut k = parts.len() - 1;
    while k > 1 {
        let g = parts[k - 1].trim();
        if !g.is_empty() && g.bytes().any(|b| b.is_ascii_digit()) && g.len() <= 12 && !g.contains(' ')
        {
            k -= 1;
        } else {
            break;
        }
    }
    if k == parts.len() - 1 {
        return name;
    }
    let cut: usize = parts[..k].iter().map(|p| p.len() + 1).sum::<usize>() - 1;
    name[..cut].trim_end()
}

/// `v1.2.3`, `1.0`, `v4.4.0-beta`, `v2`: a version token (before punctuation split).
pub(crate) fn is_version_token(tok: &str) -> bool {
    let t = tok.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | ','));
    let (t, had_v) = match t.strip_prefix(['v', 'V']) {
        Some(rest) => (rest, true),
        None => (t, false),
    };
    let (num, suffix) = match t.find(['-', '_']) {
        Some(i) => (&t[..i], &t[i + 1..]),
        None => (t, ""),
    };
    let numeric =
        !num.is_empty() && num.split('.').all(|g| !g.is_empty() && g.bytes().all(|b| b.is_ascii_digit()));
    let suffix_ok = suffix.chars().all(|c| c.is_ascii_alphanumeric());
    numeric && suffix_ok && (num.contains('.') || had_v)
}

/// `4k`, `2K`, `8k`: texture resolution tokens.
pub(crate) fn is_resolution_word(w: &str) -> bool {
    w.len() >= 2
        && w.ends_with('k')
        && w[..w.len() - 1].bytes().all(|b| b.is_ascii_digit())
}

/// Correct Russian plural form for `n`.
pub(crate) fn plural<'a>(n: usize, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    let v = n % 100;
    if (11..=14).contains(&v) {
        return many;
    }
    match v % 10 {
        1 => one,
        2..=4 => few,
        _ => many,
    }
}

/// «1 файл», «3 файла», «14 файлов».
pub(crate) fn files_count(n: usize) -> String {
    format!("{n} {}", plural(n, "файл", "файла", "файлов"))
}

/// Display name of a separator as the UI shows it: without `_separator` and without
/// decorative runs of `-_=~*.` and spaces at both ends.
pub(crate) fn section_display(name: &str) -> String {
    let deco = |c: char| matches!(c, '-' | '_' | '=' | '~' | '*' | '.') || c.is_whitespace();
    let mut base = name;
    // `_separator` followed by optional decoration, case-insensitive (ASCII).
    const SUFFIX: &str = "_separator";
    for (pos, _) in name.match_indices('_').collect::<Vec<_>>().into_iter().rev() {
        let rest = &name[pos..];
        if rest.len() >= SUFFIX.len()
            && rest.is_char_boundary(SUFFIX.len())
            && rest[..SUFFIX.len()].eq_ignore_ascii_case(SUFFIX)
            && rest[SUFFIX.len()..].chars().all(deco)
        {
            base = &name[..pos];
            break;
        }
    }
    let s = base.trim_matches(deco);
    if s.is_empty() { "Раздел".to_owned() } else { s.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<String> {
        words(s)
    }

    #[test]
    fn words_and_globs() {
        assert_eq!(w("Pandora_Output OSTIM"), ["pandora", "output", "ostim"]);
        assert_eq!(w("Nether's Follower Framework"), ["nethers", "follower", "framework"]);
        assert_eq!(w("ПАТЧ для Брони"), ["патч", "для", "брони"]);
        let p = pattern_words("* pandora output *");
        assert!(glob_words(&p, &w("Pandora_Output OSTIM")));
        assert!(glob_words(&p, &w("My Pandora Output")));
        assert!(!glob_words(&p, &w("Pandora Behaviour Engine")));
        let p = pattern_words("* grass cache");
        assert!(glob_words(&p, &w("Seasonal Grass Cache")));
        assert!(!glob_words(&p, &w("Grass Cache Helper NG")));
        let p = pattern_words("unofficial * patch*");
        assert!(glob_words(&p, &w("Unofficial Skyrim Special Edition Patch")));
        assert!(glob_words(&p, &w("Unofficial Skyrim Creation Club Content Patches")));
        assert!(!glob_words(&p, &w("Some Unofficial Patch")));
    }

    #[test]
    fn versions_and_suffixes() {
        assert!(is_version_token("v1.6.1"));
        assert!(is_version_token("2.0"));
        assert!(is_version_token("v4.4.0-beta"));
        assert!(is_version_token("(1.6.14)"));
        assert!(is_version_token("v2"));
        assert!(!is_version_token("2"));
        assert!(!is_version_token("3BA"));
        assert!(!is_version_token("202X"));
        assert!(is_resolution_word("4k") && !is_resolution_word("k"));
        assert_eq!(strip_nexus_suffix("SkyUI_5_2_SE-12604-5-2SE-1573681327"), "SkyUI_5_2_SE");
        assert_eq!(strip_nexus_suffix("Open World Loot - CC Patch"), "Open World Loot - CC Patch");
        assert_eq!(strip_nexus_suffix("A-B-C"), "A-B-C");
    }

    #[test]
    fn plurals_and_sections() {
        assert_eq!(files_count(1), "1 файл");
        assert_eq!(files_count(3), "3 файла");
        assert_eq!(files_count(14), "14 файлов");
        assert_eq!(files_count(21), "21 файл");
        assert_eq!(files_count(112), "112 файлов");
        assert_eq!(section_display("--------------------- СИСТЕМНОЕ ---------------------_separator"), "СИСТЕМНОЕ");
        assert_eq!(section_display("ГРАФИКА_separator"), "ГРАФИКА");
        assert_eq!(section_display("==_separator"), "Раздел");
        assert_eq!(section_display("- ПОДДЕРЖКА_separator"), "ПОДДЕРЖКА");
        assert_eq!(section_display("Броня_SEPARATOR__"), "Броня");
        assert_eq!(section_display("Not a separator"), "Not a separator");
    }
}
