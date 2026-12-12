//! Small text helpers: case folding for Windows-style case-insensitive names and the
//! line readers MO2 uses for its list files.

use std::borrow::Cow;

/// Lower-cases `s` for case-insensitive comparison. ASCII strings (the vast majority
/// of mod and file names) take a fast path without Unicode tables.
pub fn fold_case(s: &str) -> Cow<'_, str> {
    if s.is_ascii() {
        if s.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(s.to_ascii_lowercase())
        } else {
            Cow::Borrowed(s)
        }
    } else {
        Cow::Owned(s.to_lowercase())
    }
}

/// Case-insensitive equality with the same folding as [`fold_case`].
pub fn eq_fold(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a.chars()
            .flat_map(char::to_lowercase)
            .eq(b.chars().flat_map(char::to_lowercase))
    }
}

/// Case-insensitive ordering (lower-cased code points), used where MO2 sorts with
/// `Qt::CaseInsensitive`.
pub fn cmp_fold(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

/// Trims ASCII whitespace from both ends of a byte slice (`QByteArray::trimmed`).
pub fn trim_bytes(s: &[u8]) -> &[u8] {
    let start = s
        .iter()
        .position(|c| !c.is_ascii_whitespace())
        .unwrap_or(s.len());
    let end = s
        .iter()
        .rposition(|c| !c.is_ascii_whitespace())
        .map_or(start, |e| e + 1);
    &s[start..end.max(start)]
}

/// Splits like MO2's `MOBase::forEachLineInFile`: any run of `\r`/`\n` separates
/// lines, leading/trailing whitespace is trimmed, empty lines and lines starting with
/// `#` (after trimming) are skipped. Lines are decoded as UTF-8 (lossy).
pub fn for_each_line(data: &[u8]) -> impl Iterator<Item = String> + '_ {
    data.split(|&c| c == b'\n' || c == b'\r').filter_map(|raw| {
        let line = trim_bytes(raw);
        if line.is_empty() || line[0] == b'#' {
            None
        } else {
            Some(String::from_utf8_lossy(line).into_owned())
        }
    })
}

/// Rejects names that would corrupt a one-name-per-line list file (empty names and
/// line breaks). Leading/trailing spaces are written as MO2 does, although MO2's own
/// reader trims them away again.
pub fn validate_list_name(name: &str) -> crate::Result<()> {
    let reason = if name.trim().is_empty() {
        "empty name"
    } else if name.contains(['\r', '\n']) {
        "contains a line break"
    } else {
        return Ok(());
    };
    Err(crate::Error::InvalidName {
        name: name.to_string(),
        reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding() {
        assert_eq!(fold_case("Textures\\Actor"), "textures\\actor");
        assert_eq!(fold_case("ДОКУМЕНТЫ"), "документы");
        assert!(eq_fold("Skyrim.ESM", "skyrim.esm"));
        assert!(eq_fold("Мод.esp", "мОД.ESP"));
        assert!(!eq_fold("a.esp", "b.esp"));
        assert_eq!(
            cmp_fold("[ELLE]", "[christine]"),
            std::cmp::Ordering::Greater
        );
    }

    #[test]
    fn mo2_line_reader() {
        let data = b"# header\r\n  Skyrim.esm \r\n\r\nUpdate.esm\n#comment\n\tlast.esp";
        let lines: Vec<String> = for_each_line(data).collect();
        assert_eq!(lines, ["Skyrim.esm", "Update.esm", "last.esp"]);
    }
}
