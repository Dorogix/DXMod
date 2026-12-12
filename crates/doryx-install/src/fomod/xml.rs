//! Encoding detection and a tolerant XML tree built on `quick-xml`.
//!
//! FOMOD files in the wild are often slightly broken: wrong `encoding=` declarations (UTF-8
//! bytes declared as UTF-16, cp1251 declared as UTF-8), bare `&` in descriptions, HTML entities
//! such as `&nbsp;`, stray or mismatched end tags. NMM/MO2 accept most of these, so we do too:
//! the bytes are decoded first (BOM -> UTF-16 sniffing -> declaration -> UTF-8 -> legacy
//! code page guess) and the markup is read into a small element tree that closes unbalanced
//! elements the way an HTML parser would. Only real syntax damage (an unterminated tag, a
//! truncated file) is an error.

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1251, WINDOWS_1252};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

/// Decodes the raw bytes of an XML file to text.
pub(crate) fn decode(bytes: &[u8]) -> String {
    let text = decode_raw(bytes);
    // A second BOM (or a BOM kept by a lossy conversion) must not reach the parser.
    match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_owned(),
        None => text,
    }
}

fn decode_raw(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return utf8_or_legacy(rest);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return UTF_16LE.decode_without_bom_handling(rest).0.into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return UTF_16BE.decode_without_bom_handling(rest).0.into_owned();
    }
    // UTF-16 without a BOM: the first character is '<' (or whitespace) with a zero byte next to it.
    if bytes.len() >= 4 {
        if bytes[0] != 0 && bytes[1] == 0 && bytes[2] != 0 && bytes[3] == 0 {
            return UTF_16LE.decode_without_bom_handling(bytes).0.into_owned();
        }
        if bytes[0] == 0 && bytes[1] != 0 && bytes[2] == 0 && bytes[3] != 0 {
            return UTF_16BE.decode_without_bom_handling(bytes).0.into_owned();
        }
    }
    // ASCII-compatible bytes: honour a declared legacy code page (windows-1251/1252, latin1...),
    // unless the bytes are valid UTF-8 with non-ASCII characters (saved as UTF-8, declared wrong).
    let declared = declared_encoding(bytes).and_then(|label| Encoding::for_label(label.as_bytes()));
    match declared {
        Some(enc) if enc != UTF_8 && enc != UTF_16LE && enc != UTF_16BE => {
            match std::str::from_utf8(bytes) {
                Ok(s) if !s.is_ascii() => s.to_owned(),
                _ => enc.decode_without_bom_handling(bytes).0.into_owned(),
            }
        }
        // UTF-8, a UTF-16 declaration on 8-bit bytes (a classic FOMOD bug), or nothing declared.
        _ => utf8_or_legacy(bytes),
    }
}

/// Strict UTF-8, otherwise a guess between the Cyrillic and the Western code page.
fn utf8_or_legacy(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => legacy_code_page(bytes).decode_without_bom_handling(bytes).0.into_owned(),
    }
}

/// Russian text in windows-1251 is made of runs of bytes 0xC0..=0xFF (plus Ё/ё = 0xA8/0xB8);
/// Western text in windows-1252 has isolated accented letters between ASCII letters.
fn legacy_code_page(bytes: &[u8]) -> &'static Encoding {
    let is_cyr = |b: u8| b >= 0xC0 || b == 0xA8 || b == 0xB8;
    let (mut runs, mut run) = (0usize, 0usize);
    for &b in bytes {
        if is_cyr(b) {
            run += 1;
            if run == 3 {
                runs += 1;
            }
        } else {
            run = 0;
        }
    }
    if runs >= 2 { WINDOWS_1251 } else { WINDOWS_1252 }
}

/// The `encoding="..."` value of an `<?xml ...?>` declaration at the start of the bytes.
fn declared_encoding(bytes: &[u8]) -> Option<String> {
    let head = &bytes[..bytes.len().min(512)];
    let head: String = head.iter().map(|&b| if b.is_ascii() { b as char } else { ' ' }).collect();
    let decl_start = head.find("<?xml")?;
    let decl_end = head[decl_start..].find("?>")? + decl_start;
    let decl = &head[decl_start..decl_end];
    let pos = decl.to_ascii_lowercase().find("encoding")?;
    let rest = decl[pos + "encoding".len()..].trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let value = &rest[1..];
    let end = value.find(quote)?;
    Some(value[..end].trim().to_owned())
}

/// One XML element: local name, attributes (local names, unescaped values), child elements and
/// its own text (direct text + CDATA, entities resolved, not trimmed).
#[derive(Debug, Clone, Default)]
pub(crate) struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    pub text: String,
}

impl Element {
    /// Case-insensitive name check (authors are not always careful with case).
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    /// Attribute value by local name, case-insensitive.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// First child element with that name.
    #[cfg(test)]
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.is(name))
    }

    /// All child elements with that name, in document order.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.is(name))
    }

    /// Text of this element and all descendants, concatenated.
    pub fn deep_text(&self) -> String {
        let mut out = self.text.clone();
        for c in &self.children {
            out.push_str(&c.deep_text());
        }
        out
    }
}

/// Parses XML text into its root element (tolerant, see the module docs).
pub(crate) fn parse(text: &str) -> Result<Element, String> {
    let mut reader = Reader::from_str(text);
    {
        let cfg = reader.config_mut();
        cfg.check_end_names = false;
        cfg.allow_unmatched_ends = true;
        cfg.allow_dangling_amp = true;
        cfg.trim_text(false);
    }
    // stack[0] is the document node.
    let mut stack: Vec<Element> = vec![Element::default()];
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => stack.push(element_from(&e)),
            Ok(Event::Empty(e)) => {
                let el = element_from(&e);
                push_child(&mut stack, el);
            }
            Ok(Event::End(e)) => {
                let local = e.local_name();
                let name: &str = local.as_ref();
                // Close up to the nearest open element with that name; a stray end tag is ignored.
                if let Some(pos) = (1..stack.len()).rev().find(|&i| stack[i].name.eq_ignore_ascii_case(name)) {
                    while stack.len() > pos {
                        let el = stack.pop().unwrap_or_default();
                        push_child(&mut stack, el);
                    }
                }
            }
            Ok(Event::Text(t)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&unescape(&t.xml10_content()));
                }
            }
            Ok(Event::CData(c)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&c.xml10_content());
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if let Some(top) = stack.last_mut() {
                    let name: &str = r.as_ref();
                    match resolve_entity(name) {
                        Some(s) => top.text.push_str(&s),
                        None => {
                            top.text.push('&');
                            top.text.push_str(name);
                            top.text.push(';');
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {} // declaration, comments, processing instructions, DOCTYPE
            Err(e) => {
                // Garbage after a complete root element is tolerated; damage inside it is not.
                let complete = stack.len() == 1 && stack[0].children.iter().any(|c| !c.name.is_empty());
                if complete {
                    break;
                }
                let pos = (reader.error_position() as usize).min(text.len());
                let line = text.as_bytes()[..pos].iter().filter(|&&b| b == b'\n').count() + 1;
                return Err(format!("ошибка XML в строке {line}: {e}"));
            }
        }
    }
    while stack.len() > 1 {
        let el = stack.pop().unwrap_or_default();
        push_child(&mut stack, el);
    }
    let doc = stack.pop().unwrap_or_default();
    doc.children.into_iter().next().ok_or_else(|| "в файле нет ни одного XML-элемента".to_owned())
}

fn push_child(stack: &mut [Element], el: Element) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(el);
    }
}

fn element_from(e: &BytesStart<'_>) -> Element {
    let local = e.local_name();
    let name: &str = local.as_ref();
    let mut attrs = Vec::new();
    // HTML-style attribute parsing also accepts unquoted values and duplicate names.
    for a in e.html_attributes().with_checks(false).flatten() {
        let lname = a.key.local_name();
        let key: &str = lname.as_ref();
        if key.is_empty() {
            continue;
        }
        let value = unescape(&a.value);
        attrs.push((key.to_owned(), normalize_attr_ws(&value)));
    }
    Element { name: name.to_owned(), attrs, children: Vec::new(), text: String::new() }
}

/// XML attribute-value normalisation: tabs and line breaks become spaces.
fn normalize_attr_ws(v: &str) -> String {
    v.replace("\r\n", " ").replace(['\r', '\n', '\t'], " ")
}

/// Lenient entity resolution: the XML entities, numeric references and the common HTML ones.
/// Anything unknown or malformed is kept literally (a bare `&` stays `&`).
pub(crate) fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let end = after.find(';').filter(|&i| i <= 32);
        match end.and_then(|i| resolve_entity(&after[..i]).map(|r| (i, r))) {
            Some((i, r)) => {
                out.push_str(&r);
                rest = &after[i + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn resolve_entity(name: &str) -> Option<String> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse::<u32>().ok()?,
        };
        return char::from_u32(code).map(String::from);
    }
    let s = match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => "\u{a0}",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "laquo" => "«",
        "raquo" => "»",
        "bull" => "•",
        "middot" => "·",
        "deg" => "°",
        "times" => "×",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        _ => return None,
    };
    Some(s.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings_are_detected() {
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-16\"?><a>Привет é</a>";
        // UTF-16 LE with BOM
        let mut le = vec![0xFF, 0xFE];
        le.extend(xml.encode_utf16().flat_map(|u| u.to_le_bytes()));
        assert_eq!(decode(&le), xml);
        // UTF-16 BE with BOM
        let mut be = vec![0xFE, 0xFF];
        be.extend(xml.encode_utf16().flat_map(|u| u.to_be_bytes()));
        assert_eq!(decode(&be), xml);
        // UTF-16 LE without BOM
        let le_nobom: Vec<u8> = xml.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(decode(&le_nobom), xml);
        // UTF-8 with BOM, and UTF-8 declared as UTF-16 (common bug)
        let mut u8bom = vec![0xEF, 0xBB, 0xBF];
        u8bom.extend(xml.as_bytes());
        assert_eq!(decode(&u8bom), xml);
        assert_eq!(decode(xml.as_bytes()), xml);
    }

    #[test]
    fn legacy_code_pages() {
        let ru = "<?xml version=\"1.0\" encoding=\"windows-1251\"?><a>Броня и оружие</a>";
        let (bytes, _, _) = WINDOWS_1251.encode(ru);
        assert_eq!(decode(&bytes), ru);
        // cp1251 without a declaration (invalid UTF-8): guessed as Cyrillic
        let ru2 = "<a>Броня и оружие</a>";
        let (bytes, _, _) = WINDOWS_1251.encode(ru2);
        assert_eq!(decode(&bytes), ru2);
        // cp1252 without a declaration: Western
        let fr = "<a>Armure élégante</a>";
        let (bytes, _, _) = WINDOWS_1252.encode(fr);
        assert_eq!(decode(&bytes), fr);
        // declared windows-1252 but really UTF-8
        let lie = "<?xml version=\"1.0\" encoding=\"windows-1252\"?><a>Броня</a>";
        assert_eq!(decode(lie.as_bytes()), lie);
    }

    #[test]
    fn tolerant_markup() {
        let x = parse(
            "<?xml version=\"1.0\"?><!-- c --><Config a='1' B=\"x &amp; y\">\
             <name>Tom &amp; Jerry & co &nbsp;&#65;&unknown;</name>\
             <x><y></x><z/><![CDATA[<raw & stuff>]]></b></Config>trailing",
        )
        .unwrap();
        assert!(x.is("config"));
        assert_eq!(x.attr("b"), Some("x & y"));
        assert_eq!(x.child("NAME").unwrap().text, "Tom & Jerry & co \u{a0}A&unknown;");
        let xel = x.child("x").unwrap();
        assert_eq!(xel.children.len(), 1); // <y> closed by </x>
        assert!(x.child("z").is_some());
        assert_eq!(x.text, "<raw & stuff>");
    }

    #[test]
    fn broken_xml_is_an_error() {
        assert!(parse("<config><a name=\"x\"").is_err());
        assert!(parse("just text").is_err());
    }
}
