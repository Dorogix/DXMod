//! In-place edits of a tool's JSON settings (Synthesis `PipelineSettings.json`, Pandora
//! `Settings.json`): the value at an exact path (`Profiles` → 2 → `DataPathOverride`) is
//! replaced in the text, so the file keeps its formatting, key order and line ends. Every edit is
//! checked afterwards: the new text must parse to exactly the old document with that one value
//! changed, otherwise nothing is written.

use serde_json::Value;

/// One step of a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step<'a> {
    Key(&'a str),
    Index(usize),
}

struct Scan<'a> {
    b: &'a [u8],
}

impl Scan<'_> {
    fn ws(&self, mut i: usize) -> usize {
        while i < self.b.len() && matches!(self.b[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        i
    }

    /// End of the string starting at `i` (`"`), past its closing quote.
    fn string_end(&self, i: usize) -> Option<usize> {
        if self.b.get(i) != Some(&b'"') {
            return None;
        }
        let mut j = i + 1;
        while j < self.b.len() {
            match self.b[j] {
                b'\\' => j += 2,
                b'"' => return Some(j + 1),
                _ => j += 1,
            }
        }
        None
    }

    /// End of the value starting at `i`.
    fn value_end(&self, i: usize) -> Option<usize> {
        let i = self.ws(i);
        match *self.b.get(i)? {
            b'"' => self.string_end(i),
            b'{' | b'[' => {
                let (open, close) = if self.b[i] == b'{' { (b'{', b'}') } else { (b'[', b']') };
                let mut depth = 0usize;
                let mut j = i;
                while j < self.b.len() {
                    match self.b[j] {
                        b'"' => {
                            j = self.string_end(j)?;
                            continue;
                        }
                        c if c == open => depth += 1,
                        c if c == close => {
                            depth -= 1;
                            if depth == 0 {
                                return Some(j + 1);
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                None
            }
            _ => {
                let mut j = i;
                while j < self.b.len() && !matches!(self.b[j], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
                    j += 1;
                }
                (j > i).then_some(j)
            }
        }
    }

    /// Span of the value at `path` inside the value starting at `i`.
    fn find(&self, i: usize, path: &[Step]) -> Option<(usize, usize)> {
        let i = self.ws(i);
        let Some((step, rest)) = path.split_first() else {
            return Some((i, self.value_end(i)?));
        };
        match (step, *self.b.get(i)?) {
            (Step::Key(want), b'{') => {
                let mut j = i + 1;
                loop {
                    j = self.ws(j);
                    match *self.b.get(j)? {
                        b'}' => return None,
                        b',' => {
                            j += 1;
                            continue;
                        }
                        b'"' => {}
                        _ => return None,
                    }
                    let kend = self.string_end(j)?;
                    let key: String = serde_json::from_slice(&self.b[j..kend]).ok()?;
                    let colon = self.ws(kend);
                    if self.b.get(colon) != Some(&b':') {
                        return None;
                    }
                    let vstart = self.ws(colon + 1);
                    if key == *want {
                        return self.find(vstart, rest);
                    }
                    j = self.value_end(vstart)?;
                }
            }
            (Step::Index(n), b'[') => {
                let mut j = i + 1;
                let mut k = 0usize;
                loop {
                    j = self.ws(j);
                    match *self.b.get(j)? {
                        b']' => return None,
                        b',' => {
                            j += 1;
                            continue;
                        }
                        _ => {}
                    }
                    if k == *n {
                        return self.find(j, rest);
                    }
                    j = self.value_end(j)?;
                    k += 1;
                }
            }
            _ => None,
        }
    }
}

/// Byte span of the value at `path` (`None` when the path does not exist).
pub fn value_span(text: &str, path: &[Step]) -> Option<(usize, usize)> {
    let start = text.len() - text.trim_start_matches('\u{feff}').len();
    Scan { b: text.as_bytes() }.find(start, path)
}

fn pointer_mut<'v>(v: &'v mut Value, path: &[Step]) -> Option<&'v mut Value> {
    let mut cur = v;
    for s in path {
        cur = match s {
            Step::Key(k) => cur.as_object_mut()?.get_mut(*k)?,
            Step::Index(n) => cur.as_array_mut()?.get_mut(*n)?,
        };
    }
    Some(cur)
}

fn parse(text: &str) -> Option<Value> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// The text with the values at `edits` replaced, written as compact JSON. `None` when a path
/// is missing or the result is not exactly the old document with these values changed.
pub fn edit_checked(text: &str, edits: &[(Vec<Step>, Value)]) -> Option<String> {
    let mut expected = parse(text)?;
    let mut spans: Vec<(usize, usize, String)> = Vec::new();
    for (path, value) in edits {
        let (a, b) = value_span(text, path)?;
        *pointer_mut(&mut expected, path)? = value.clone();
        spans.push((a, b, serde_json::to_string(value).ok()?));
    }
    spans.sort_by_key(|s| s.0);
    if spans.windows(2).any(|w| w[0].1 > w[1].0) {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 64);
    let mut at = 0;
    for (a, b, v) in &spans {
        out.push_str(&text[at..*a]);
        out.push_str(v);
        at = *b;
    }
    out.push_str(&text[at..]);
    (parse(&out)? == expected).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const T: &str = "\u{feff}{\r\n  \"a\": [1, {\"b\": \"x,]}\\\"\"}, null],\r\n  \"games\": {\r\n    \"Fallout4\": {\"outputPath\": \"F:\\\\o\"},\r\n    \"SkyrimSE\": { \"outputPath\" : \"D:\\\\x\", \"n\": 2 }\r\n  }\r\n}";

    #[test]
    fn spans_follow_the_exact_path() {
        let (a, b) = value_span(T, &[Step::Key("games"), Step::Key("SkyrimSE"), Step::Key("outputPath")]).unwrap();
        assert_eq!(&T[a..b], "\"D:\\\\x\"");
        let (a, b) = value_span(T, &[Step::Key("a"), Step::Index(1), Step::Key("b")]).unwrap();
        assert_eq!(&T[a..b], "\"x,]}\\\"\"");
        let (a, b) = value_span(T, &[Step::Key("a"), Step::Index(2)]).unwrap();
        assert_eq!(&T[a..b], "null");
        assert!(value_span(T, &[Step::Key("games"), Step::Key("Nope")]).is_none());
        assert!(value_span(T, &[Step::Key("a"), Step::Index(3)]).is_none());
    }

    #[test]
    fn checked_edits_change_only_the_named_values() {
        let p = vec![Step::Key("games"), Step::Key("SkyrimSE"), Step::Key("outputPath")];
        let out = edit_checked(T, &[(p.clone(), json!("E:\\new"))]).unwrap();
        assert!(out.contains("\"outputPath\" : \"E:\\\\new\", \"n\": 2"), "{out}");
        assert!(out.contains("{\"outputPath\": \"F:\\\\o\"}"), "the other game's value stays");
        assert!(out.starts_with('\u{feff}') && out.contains("\r\n"), "BOM and line ends kept");
        assert!(edit_checked(T, &[(vec![Step::Key("missing")], json!(1))]).is_none());
        assert!(edit_checked("not json", &[(p, json!(1))]).is_none());
    }
}
