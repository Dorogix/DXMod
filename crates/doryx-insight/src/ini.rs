//! A lossless INI model (design note `docs\notes\bsa-ini-design.md` §4.1, the INI tab):
//! `parse(x).serialize() == x` for every input, and an edit changes only the bytes of the
//! values it sets (a key's spelling, the spacing around `=` and an inline comment stay), the
//! lines it adds or removes, and the line end of an unterminated last line a key is added after.
//!
//! - **Never fails.** Lines that are not a section, a key, a comment or blank are kept as
//!   `Other`. Every slice is taken through `get`; the release build aborts on a panic.
//! - **Encodings.** A UTF-8 BOM, ASCII, UTF-8 without a BOM, and ANSI (the system code page,
//!   cp1251 on the owner's PC) are edited; UTF-16 (with a BOM, or detected by its zero bytes) is
//!   decoded for reading and read-only. A value that does not fit the file's encoding is refused
//!   (an ASCII file takes only ASCII: DXMod does not know how the game or the plugin would read
//!   other bytes there).
//! - **Read-only** ([`ReadOnly`]): UTF-16, NUL bytes, more than [`MAX_EDIT`] bytes, a section
//!   header without `]` (the section bounds are ambiguous), mixed UTF-8 / ANSI lines, line ends
//!   made of a lone CR. Reading works for all of them, except a file of more than [`MAX_LINES`]
//!   lines: it is not split into lines at all (facts only, no keys), so the model's memory stays
//!   bounded by the line count, not only by the caller's byte cap.
//! - **Keys** are compared case-insensitively ([`doryx_core::text::eq_fold`]); a repeated section
//!   (`[NavMesh]` twice in the owner's `SkyrimPrefs.ini`) is one section with several blocks, and
//!   a set changes the key in every block (which occurrence the game reads is not known).
//! - **Inline comments**: a `;` after a space or a tab starts a comment (not inside a value that
//!   starts with `"` up to its closing quote). Values never include it.
//!
//! The caller enforces the size caps of the files it reads ([`MAX_READ`]).

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use doryx_core::text::{eq_fold, fold_case};

/// Larger files are read-only (the largest real INI of the build is 921,7 KiB).
pub const MAX_EDIT: usize = 8 << 20;
/// Larger files are not read at all (the caller's cap).
pub const MAX_READ: usize = 32 << 20;
/// Files with more lines are not split into lines at all: read-only, facts only (the cap of
/// [`MAX_READ`] alone would let 32 M empty lines become ~3 GB of [`Line`]s; the INI with the
/// most lines on the owner's build, an ENB shader's `enbeffectpostpass.fx.ini`, has 158 388).
pub const MAX_LINES: usize = 1 << 20;
const BOM_UTF8: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// The file's encoding (`IniFileRow.encoding`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Ascii,
    Utf8,
    Ansi,
    Utf16,
}

impl Encoding {
    /// The contract's name.
    pub fn as_str(self) -> &'static str {
        match self {
            Encoding::Ascii => "ascii",
            Encoding::Utf8 => "utf-8",
            Encoding::Ansi => "ansi",
            Encoding::Utf16 => "utf-16",
        }
    }
}

/// The end of one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eol {
    CrLf,
    Lf,
    /// The last line of a file without a final newline.
    None,
}

impl Eol {
    fn bytes(self) -> &'static [u8] {
        match self {
            Eol::CrLf => b"\r\n",
            Eol::Lf => b"\n",
            Eol::None => b"",
        }
    }
}

/// The line ends of a whole file (`IniFileRow.lineEnd`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnds {
    CrLf,
    Lf,
    Mixed,
    /// One line or empty.
    None,
}

impl LineEnds {
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnds::CrLf => "crlf",
            LineEnds::Lf => "lf",
            LineEnds::Mixed => "mixed",
            LineEnds::None => "none",
        }
    }
}

/// Why a file is shown read-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnly {
    Utf16,
    Nul,
    TooBig,
    OpenSection,
    MixedEncoding,
    LoneCr,
    /// More than [`MAX_LINES`] lines: not split into lines (no keys are shown).
    TooManyLines,
}

impl ReadOnly {
    /// Russian reason.
    pub fn text(self) -> &'static str {
        match self {
            ReadOnly::Utf16 => "Файл в кодировке UTF-16 — DXMod показывает его только для чтения.",
            ReadOnly::Nul => "В файле есть нулевые байты — DXMod показывает его только для чтения.",
            ReadOnly::TooBig => "Файл больше 8 МБ — DXMod показывает его только для чтения.",
            ReadOnly::OpenSection => {
                "В файле есть заголовок раздела без «]»: границы разделов неоднозначны, DXMod \
                 показывает его только для чтения."
            }
            ReadOnly::MixedEncoding => {
                "В файле смешаны кодировки (UTF-8 и ANSI) — DXMod показывает его только для чтения."
            }
            ReadOnly::LoneCr => {
                "Строки файла разделены одним символом CR (старый формат Mac) — DXMod показывает \
                 его только для чтения."
            }
            ReadOnly::TooManyLines => {
                "В файле больше миллиона строк — DXMod не разбирает его на ключи и не правит."
            }
        }
    }
}

/// What a line is. Ranges are byte ranges into [`Line::raw`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineKind {
    Blank,
    Comment,
    Section {
        name: Range<usize>,
    },
    Key {
        key: Range<usize>,
        /// Without the spacing around it and without the inline comment; an empty value is the
        /// empty range right after `=`.
        value: Range<usize>,
        comment: Option<Range<usize>>,
    },
    /// Anything else (kept as it is): a line without `=`, a section header without `]`.
    Other,
}

/// One line: its bytes without the line end, the line end and what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub raw: Vec<u8>,
    pub eol: Eol,
    pub kind: LineKind,
}

/// A parsed INI file.
#[derive(Debug, Clone)]
pub struct IniDoc {
    /// The BOM bytes (empty, the UTF-8 BOM or a UTF-16 one).
    pub bom: Vec<u8>,
    pub encoding: Encoding,
    pub lines: Vec<Line>,
    pub read_only: Option<ReadOnly>,
    /// The ANSI code page used to decode and encode an `Ansi` file.
    pub code_page: u32,
    /// UTF-16 files: the original bytes (`lines` are a UTF-8 copy for reading); also a file of
    /// more than [`MAX_LINES`] lines (`lines` empty).
    original: Option<Vec<u8>>,
    /// A file not split into lines ([`ReadOnly::TooManyLines`]): its (CRLF, LF) counts.
    eol_counts: Option<(usize, usize)>,
    /// Bytes of the input.
    pub len: usize,
}

/// One `key=value` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyLine {
    /// `None`: a key before any section header.
    pub section: Option<String>,
    pub key: String,
    pub value: String,
    pub comment: Option<String>,
    /// 0-based line index.
    pub line: usize,
}

/// One (section, key) of a file with all its occurrences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub section: Option<String>,
    /// As first written.
    pub key: String,
    /// The last occurrence's value (DXMod's readers have always taken the last one).
    pub value: String,
    /// Every occurrence's value, in file order.
    pub values: Vec<String>,
    /// 0-based line of the first occurrence.
    pub line: usize,
    pub inline_comment: Option<String>,
    /// Comment lines right above the first occurrence (the `;` / `#` dropped).
    pub author_comment: Option<String>,
}

impl Entry {
    pub fn occurrences(&self) -> usize {
        self.values.len()
    }
}

/// One section (all its blocks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionInfo {
    /// `None`: keys before any section header.
    pub name: Option<String>,
    /// 0-based header lines (the first key line for `None`).
    pub lines: Vec<usize>,
    /// Distinct keys.
    pub keys: usize,
}

/// One edit of [`IniDoc::apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// Every occurrence of the key in every block of the section; refused when there is none.
    Set { section: String, key: String, value: String },
    /// A key the file does not have, at the end of the section's last block (a new section at
    /// the end of the file when there is none); refused when the key exists.
    Add { section: String, key: String, value: String },
    /// `Set` when the key exists, else `Add`.
    Ensure { section: String, key: String, value: String },
    /// `Add` only when the key is missing; an existing value is never changed.
    AddIfMissing { section: String, key: String, value: String },
    /// Removes every occurrence of the key in the section.
    Remove { section: String, key: String },
    /// Every occurrence of a key written before any section header (mod INIs such as
    /// `UnsearchedCorpsesIndicator.ini`); refused when there is none — a key is never added
    /// before the first section.
    SetTop { key: String, value: String },
}

impl Edit {
    /// (section, key); the section is `None` for [`Edit::SetTop`].
    fn target(&self) -> (Option<&str>, &str) {
        match self {
            Edit::Set { section, key, .. }
            | Edit::Add { section, key, .. }
            | Edit::Ensure { section, key, .. }
            | Edit::AddIfMissing { section, key, .. }
            | Edit::Remove { section, key } => (Some(section), key),
            Edit::SetTop { key, .. } => (None, key),
        }
    }
}

/// Why an edit cannot be made (Russian through `Display`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IniEditError {
    ReadOnly(ReadOnly),
    BadSection(String),
    BadKey(String),
    BadValue { key: String, reason: String },
    NotEncodable { key: String, encoding: Encoding },
    KeyMissing { section: String, key: String },
    KeyExists { section: String, key: String },
    /// After the edit the file would read differently from what was asked.
    ReadBack { section: String, key: String, got: Vec<String> },
}

impl std::fmt::Display for IniEditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IniEditError::ReadOnly(r) => f.write_str(r.text()),
            IniEditError::BadSection(s) => write!(f, "Недопустимое имя раздела «{s}»."),
            IniEditError::BadKey(k) => write!(f, "Недопустимое имя ключа «{k}»."),
            IniEditError::BadValue { key, reason } => write!(f, "{key}: {reason}"),
            IniEditError::NotEncodable { key, encoding } => match encoding {
                Encoding::Ascii => write!(
                    f,
                    "{key}: файл записан только латиницей (ASCII), а в значении другие символы — \
                     DXMod не знает, как их прочитает игра или плагин."
                ),
                _ => write!(f, "{key}: значение нельзя записать в кодировке файла ({}).", encoding.as_str()),
            },
            IniEditError::KeyMissing { section, key } if section.is_empty() => {
                write!(f, "Ключа {key} нет вне разделов — DXMod не добавляет ключи перед первым разделом.")
            }
            IniEditError::KeyMissing { section, key } => write!(f, "В разделе [{section}] нет ключа {key}."),
            IniEditError::KeyExists { section, key } => write!(f, "В разделе [{section}] уже есть ключ {key}."),
            IniEditError::ReadBack { section, key, got } => write!(
                f,
                "[{section}] {key}: после записи файл читался бы иначе ({}). Значение не записано.",
                if got.is_empty() { "ключ пропал".to_string() } else { got.join(", ") }
            ),
        }
    }
}

impl std::error::Error for IniEditError {}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r')
}

fn trim_range(raw: &[u8], r: Range<usize>) -> Range<usize> {
    let mut s = r.start.min(raw.len());
    let mut e = r.end.min(raw.len()).max(s);
    while s < e && raw.get(s).copied().is_some_and(is_ws) {
        s += 1;
    }
    while e > s && raw.get(e - 1).copied().is_some_and(is_ws) {
        e -= 1;
    }
    s..e
}

/// What a line is (see [`LineKind`]). The second value: a `[` header without `]`.
fn classify(raw: &[u8]) -> (LineKind, bool) {
    let Some(s) = raw.iter().position(|b| !is_ws(*b)) else {
        return (LineKind::Blank, false);
    };
    match raw.get(s) {
        Some(b';') | Some(b'#') => (LineKind::Comment, false),
        Some(b'[') => match raw.iter().skip(s + 1).position(|&b| b == b']') {
            Some(p) => (LineKind::Section { name: trim_range(raw, s + 1..s + 1 + p) }, false),
            None => (LineKind::Other, true),
        },
        _ => {
            let Some(eq) = raw.iter().skip(s).position(|&b| b == b'=').map(|p| s + p) else {
                return (LineKind::Other, false);
            };
            let key = trim_range(raw, s..eq);
            if key.is_empty() {
                return (LineKind::Other, false);
            }
            let after = eq + 1;
            let mut vs = after;
            while vs < raw.len() && raw.get(vs).copied().is_some_and(is_ws) {
                vs += 1;
            }
            // A quoted value: a `;` inside the quotes is part of it.
            let scan = if raw.get(vs) == Some(&b'"') {
                raw.iter()
                    .skip(vs + 1)
                    .position(|&b| b == b'"')
                    .map_or(raw.len(), |p| vs + 2 + p)
            } else {
                vs
            };
            let comment_at = (scan.max(vs)..raw.len()).find(|&i| {
                raw.get(i) == Some(&b';') && i > 0 && raw.get(i - 1).copied().is_some_and(|b| b == b' ' || b == b'\t')
            });
            let value_end = comment_at.unwrap_or(raw.len());
            let value = trim_range(raw, vs..value_end);
            let value = if value.is_empty() { after..after } else { value };
            let comment = comment_at.map(|c| trim_range(raw, c..raw.len()));
            (LineKind::Key { key, value, comment }, false)
        }
    }
}

/// The encoding of a body without a UTF-16 BOM (`bom`: the UTF-8 BOM or nothing).
fn encoding_of(bom: &[u8], body: &[u8]) -> Encoding {
    if !bom.is_empty() {
        Encoding::Utf8
    } else if body.is_ascii() {
        Encoding::Ascii
    } else if std::str::from_utf8(body).is_ok() {
        Encoding::Utf8
    } else {
        Encoding::Ansi
    }
}

/// Splits `body` into lines (`\n`, with `\r\n` told apart).
fn split_lines(body: &[u8]) -> Vec<(Vec<u8>, Eol)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (i, &b) in body.iter().enumerate() {
        if b == b'\n' {
            let seg = body.get(start..i).unwrap_or_default();
            match seg.strip_suffix(b"\r") {
                Some(t) => out.push((t.to_vec(), Eol::CrLf)),
                None => out.push((seg.to_vec(), Eol::Lf)),
            }
            start = i + 1;
        }
    }
    if start < body.len() {
        out.push((body.get(start..).unwrap_or_default().to_vec(), Eol::None));
    }
    out
}

/// UTF-16 without a BOM: most bytes at odd (LE) or even (BE) positions are zero.
fn utf16_without_bom(data: &[u8]) -> Option<bool> {
    if data.len() < 4 || !data.len().is_multiple_of(2) {
        return None;
    }
    let pairs = data.len() / 2;
    let odd_zero = data.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
    let even_zero = data.iter().step_by(2).filter(|&&b| b == 0).count();
    if odd_zero * 10 >= pairs * 9 && even_zero * 10 < pairs {
        Some(true)
    } else if even_zero * 10 >= pairs * 9 && odd_zero * 10 < pairs {
        Some(false)
    } else {
        None
    }
}

fn decode_utf16(data: &[u8], le: bool) -> String {
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| if le { u16::from_le_bytes(*pair) } else { u16::from_be_bytes(*pair) })
        .collect();
    String::from_utf16_lossy(&units)
}

impl IniDoc {
    /// Parses `data` (the system ANSI code page for non-UTF-8 files). Never fails.
    pub fn parse(data: &[u8]) -> IniDoc {
        IniDoc::parse_with(data, doryx_core::platform::ansi_code_page())
    }

    /// [`IniDoc::parse`] with an explicit ANSI code page.
    pub fn parse_with(data: &[u8], code_page: u32) -> IniDoc {
        let len = data.len();
        // UTF-16: a decoded copy for reading, the original bytes for writing back.
        let utf16 = if data.starts_with(&[0xFF, 0xFE]) {
            Some((2usize, true))
        } else if data.starts_with(&[0xFE, 0xFF]) {
            Some((2, false))
        } else {
            utf16_without_bom(data).map(|le| (0usize, le))
        };
        if let Some((skip, le)) = utf16 {
            let text = decode_utf16(data.get(skip..).unwrap_or_default(), le);
            let mut doc = IniDoc::parse_with(text.as_bytes(), code_page);
            doc.bom = data.get(..skip).unwrap_or_default().to_vec();
            doc.encoding = Encoding::Utf16;
            if doc.read_only != Some(ReadOnly::TooManyLines) {
                doc.read_only = Some(ReadOnly::Utf16);
            }
            doc.original = Some(data.to_vec());
            doc.len = len;
            return doc;
        }
        let (bom, body) = match data.strip_prefix(&BOM_UTF8[..]) {
            Some(rest) => (BOM_UTF8.to_vec(), rest),
            None => (Vec::new(), data),
        };
        // Too many lines for the line model: facts only, the bytes kept as they are.
        let newlines = body.iter().filter(|&&b| b == b'\n').count();
        let line_count = newlines + usize::from(body.last().is_some_and(|&b| b != b'\n'));
        if line_count > MAX_LINES {
            let crlf = body.windows(2).filter(|w| *w == b"\r\n").count();
            return IniDoc {
                encoding: encoding_of(&bom, body),
                bom,
                lines: Vec::new(),
                read_only: Some(ReadOnly::TooManyLines),
                code_page,
                original: Some(data.to_vec()),
                eol_counts: Some((crlf, newlines.saturating_sub(crlf))),
                len,
            };
        }
        let mut open_section = false;
        let lines: Vec<Line> = split_lines(body)
            .into_iter()
            .map(|(raw, eol)| {
                let (kind, open) = classify(&raw);
                open_section |= open;
                Line { raw, eol, kind }
            })
            .collect();
        let utf8_ok = std::str::from_utf8(body).is_ok();
        let encoding = encoding_of(&bom, body);
        let mixed = (encoding == Encoding::Ansi
            && lines
                .iter()
                .any(|l| !l.raw.is_ascii() && std::str::from_utf8(&l.raw).is_ok() && l.raw.iter().any(|&b| b >= 0xC0)))
            || (!bom.is_empty() && !utf8_ok);
        // A CR that does not start a CRLF (also one at the very end: a line added after it would
        // turn it into a CRLF).
        let lone_cr = body
            .iter()
            .enumerate()
            .any(|(i, &b)| b == b'\r' && body.get(i + 1) != Some(&b'\n'));
        let read_only = if body.contains(&0) {
            Some(ReadOnly::Nul)
        } else if len > MAX_EDIT {
            Some(ReadOnly::TooBig)
        } else if open_section {
            Some(ReadOnly::OpenSection)
        } else if mixed {
            Some(ReadOnly::MixedEncoding)
        } else if lone_cr {
            Some(ReadOnly::LoneCr)
        } else {
            None
        };
        IniDoc {
            bom,
            encoding,
            lines,
            read_only,
            code_page,
            original: None,
            eol_counts: None,
            len,
        }
    }

    /// The file's bytes: exactly the input of [`IniDoc::parse`] when nothing was changed.
    pub fn serialize(&self) -> Vec<u8> {
        if let Some(o) = &self.original {
            return o.clone();
        }
        let mut out = Vec::with_capacity(self.len + 64);
        out.extend_from_slice(&self.bom);
        for l in &self.lines {
            out.extend_from_slice(&l.raw);
            out.extend_from_slice(l.eol.bytes());
        }
        out
    }

    /// Text of some bytes of a line in the file's encoding.
    pub fn text(&self, bytes: &[u8]) -> String {
        match self.encoding {
            Encoding::Ansi => doryx_core::platform::decode_code_page(self.code_page, bytes),
            _ => String::from_utf8_lossy(bytes).into_owned(),
        }
    }

    fn span(&self, line: &Line, r: &Range<usize>) -> String {
        self.text(line.raw.get(r.clone()).unwrap_or_default())
    }

    /// The whole file as text (BOM dropped).
    pub fn full_text(&self) -> String {
        let mut out = String::new();
        for l in &self.lines {
            out.push_str(&self.text(&l.raw));
            out.push_str(match l.eol {
                Eol::CrLf => "\r\n",
                Eol::Lf => "\n",
                Eol::None => "",
            });
        }
        out
    }

    /// Whether the file ends with a line end (an empty file does).
    pub fn final_newline(&self) -> bool {
        self.lines.last().is_none_or(|l| l.eol != Eol::None)
    }

    pub fn line_ends(&self) -> LineEnds {
        let (crlf, lf) = self.eol_counts.unwrap_or_else(|| {
            (
                self.lines.iter().filter(|l| l.eol == Eol::CrLf).count(),
                self.lines.iter().filter(|l| l.eol == Eol::Lf).count(),
            )
        });
        match (crlf, lf) {
            (0, 0) => LineEnds::None,
            (_, 0) => LineEnds::CrLf,
            (0, _) => LineEnds::Lf,
            _ => LineEnds::Mixed,
        }
    }

    /// The line end a new line takes: the file's majority (CRLF on a tie or with none).
    pub fn majority_eol(&self) -> Eol {
        let crlf = self.lines.iter().filter(|l| l.eol == Eol::CrLf).count();
        let lf = self.lines.iter().filter(|l| l.eol == Eol::Lf).count();
        if lf > crlf { Eol::Lf } else { Eol::CrLf }
    }

    /// The section each line belongs to (`None` before the first header), by line index, and
    /// the section names (decoded).
    fn section_of_lines(&self) -> Vec<Option<String>> {
        let mut cur: Option<String> = None;
        self.lines
            .iter()
            .map(|l| {
                if let LineKind::Section { name } = &l.kind {
                    cur = Some(self.span(l, name));
                }
                cur.clone()
            })
            .collect()
    }

    /// Every `key=value` line in file order.
    pub fn keys(&self) -> Vec<KeyLine> {
        let secs = self.section_of_lines();
        self.lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| match &l.kind {
                LineKind::Key { key, value, comment } => Some(KeyLine {
                    section: secs.get(i).cloned().flatten(),
                    key: self.span(l, key),
                    value: self.span(l, value),
                    comment: comment.as_ref().map(|c| self.span(l, c)),
                    line: i,
                }),
                _ => None,
            })
            .collect()
    }

    /// Every value of `[section] key` in file order (`section` `None`: before any header).
    pub fn values_in(&self, section: Option<&str>, key: &str) -> Vec<String> {
        self.keys()
            .into_iter()
            .filter(|k| same_section(k.section.as_deref(), section) && eq_fold(&k.key, key))
            .map(|k| k.value)
            .collect()
    }

    /// Every value of `[section] key` in file order.
    pub fn values(&self, section: &str, key: &str) -> Vec<String> {
        self.values_in(Some(section), key)
    }

    /// The last value of `[section] key`.
    pub fn value(&self, section: &str, key: &str) -> Option<String> {
        self.values(section, key).pop()
    }

    /// The sections in order of their first header (keys before any header first, as `None`).
    pub fn sections(&self) -> Vec<SectionInfo> {
        let mut out: Vec<SectionInfo> = Vec::new();
        let mut by_name: HashMap<String, usize> = HashMap::new();
        let mut keys_of: Vec<HashSet<String>> = Vec::new();
        let mut cur: Option<usize> = None;
        for (i, l) in self.lines.iter().enumerate() {
            match &l.kind {
                LineKind::Section { name } => {
                    let n = self.span(l, name);
                    let folded = fold_case(&n).into_owned();
                    let at = match by_name.get(&folded) {
                        Some(&a) => {
                            if let Some(s) = out.get_mut(a) {
                                s.lines.push(i);
                            }
                            a
                        }
                        None => {
                            out.push(SectionInfo { name: Some(n), lines: vec![i], keys: 0 });
                            keys_of.push(HashSet::new());
                            by_name.insert(folded, out.len() - 1);
                            out.len() - 1
                        }
                    };
                    cur = Some(at);
                }
                LineKind::Key { key, .. } => {
                    // No header yet: only the keys before any section can be in `out` so far.
                    let at = match cur {
                        Some(a) => a,
                        None => match out.iter().position(|s| s.name.is_none()) {
                            Some(a) => a,
                            None => {
                                out.push(SectionInfo { name: None, lines: vec![i], keys: 0 });
                                keys_of.push(HashSet::new());
                                out.len() - 1
                            }
                        },
                    };
                    if let Some(set) = keys_of.get_mut(at) {
                        set.insert(fold_case(&self.span(l, key)).into_owned());
                    }
                }
                _ => {}
            }
        }
        for (s, k) in out.iter_mut().zip(&keys_of) {
            s.keys = k.len();
        }
        out
    }

    /// The last value of every (section, key) by folded names (`""` section: before any
    /// header): one pass, for many lookups.
    pub fn value_map(&self) -> HashMap<(String, String), String> {
        let mut m = HashMap::new();
        for k in self.keys() {
            m.insert(
                (fold_case(k.section.as_deref().unwrap_or("")).into_owned(), fold_case(&k.key).into_owned()),
                k.value,
            );
        }
        m
    }

    /// One row per (section, key), in order of the first occurrence.
    pub fn entries(&self) -> Vec<Entry> {
        let mut out: Vec<Entry> = Vec::new();
        let mut at: HashMap<(Option<String>, String), usize> = HashMap::new();
        for k in self.keys() {
            let id = (k.section.as_deref().map(|s| fold_case(s).into_owned()), fold_case(&k.key).into_owned());
            match at.get(&id).and_then(|&i| out.get_mut(i)) {
                Some(e) => {
                    e.value = k.value.clone();
                    e.values.push(k.value);
                    if k.comment.is_some() {
                        e.inline_comment = k.comment;
                    }
                }
                None => {
                    at.insert(id, out.len());
                    let author_comment = self.comment_above(k.line);
                    out.push(Entry {
                        section: k.section,
                        key: k.key,
                        value: k.value.clone(),
                        values: vec![k.value],
                        line: k.line,
                        inline_comment: k.comment,
                        author_comment,
                    });
                }
            }
        }
        out
    }

    /// Comment lines right above `line` (no blank line between), without `;` / `#`.
    fn comment_above(&self, line: usize) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        let mut i = line;
        while i > 0 && parts.len() < 20 {
            i -= 1;
            let Some(l) = self.lines.get(i) else { break };
            if l.kind != LineKind::Comment {
                break;
            }
            let t = self.text(&l.raw);
            let t = t.trim().trim_start_matches([';', '#']).trim();
            parts.push(t.to_string());
        }
        parts.reverse();
        let text = parts.join("\n").trim().to_string();
        (!text.is_empty()).then(|| text.chars().take(2000).collect())
    }

    /// The bytes of a value in the file's encoding, or why it cannot be written.
    fn encode(&self, key: &str, value: &str) -> Result<Vec<u8>, IniEditError> {
        match self.encoding {
            Encoding::Utf16 => Err(IniEditError::ReadOnly(ReadOnly::Utf16)),
            Encoding::Ascii if !value.is_ascii() => {
                Err(IniEditError::NotEncodable { key: key.to_string(), encoding: Encoding::Ascii })
            }
            Encoding::Ascii | Encoding::Utf8 => Ok(value.as_bytes().to_vec()),
            Encoding::Ansi => doryx_core::platform::encode_code_page(self.code_page, value)
                .ok_or_else(|| IniEditError::NotEncodable { key: key.to_string(), encoding: Encoding::Ansi }),
        }
    }

    /// The separator a new key line takes: ` = ` when most key lines of the file are spaced so.
    fn separator(&self) -> &'static str {
        let (mut spaced, mut tight) = (0usize, 0usize);
        for l in &self.lines {
            if let LineKind::Key { key, value, .. } = &l.kind {
                let eq = l.raw.iter().skip(key.end).position(|&b| b == b'=').map(|p| key.end + p);
                if let Some(eq) = eq {
                    let before = eq > 0 && l.raw.get(eq - 1).copied().is_some_and(|b| b == b' ' || b == b'\t');
                    let after = value.start > eq + 1 || l.raw.get(eq + 1).copied().is_some_and(|b| b == b' ' || b == b'\t');
                    if before && after { spaced += 1 } else { tight += 1 }
                }
            }
        }
        if spaced > tight { " = " } else { "=" }
    }

    /// Line indexes of `[section] key` (every block; `None`: before any header).
    fn key_lines(&self, section: Option<&str>, key: &str) -> Vec<usize> {
        let secs = self.section_of_lines();
        self.lines
            .iter()
            .enumerate()
            .filter(|(i, l)| match &l.kind {
                LineKind::Key { key: k, .. } => {
                    same_section(secs.get(*i).cloned().flatten().as_deref(), section) && eq_fold(&self.span(l, k), key)
                }
                _ => false,
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn set_line(&mut self, i: usize, value: &[u8]) {
        let Some(l) = self.lines.get_mut(i) else { return };
        let LineKind::Key { value: v, .. } = &l.kind else { return };
        let (s, e) = (v.start.min(l.raw.len()), v.end.min(l.raw.len()));
        let mut raw = l.raw.get(..s).unwrap_or_default().to_vec();
        raw.extend_from_slice(value);
        raw.extend_from_slice(l.raw.get(e.max(s)..).unwrap_or_default());
        l.kind = classify(&raw).0;
        l.raw = raw;
    }

    /// Appends `key=value` to the section's last block, or a new section at the end (`key_bytes`
    /// and `section_bytes`: the names in the file's encoding).
    fn add_line(&mut self, section: &str, section_bytes: &[u8], key_bytes: &[u8], value: &[u8]) {
        let eol = self.majority_eol();
        let terminated = self.final_newline();
        let mut raw = key_bytes.to_vec();
        raw.extend_from_slice(self.separator().as_bytes());
        raw.extend_from_slice(value);
        let header = self.lines.iter().enumerate().rev().find_map(|(i, l)| match &l.kind {
            LineKind::Section { name } if eq_fold(&self.span(l, name), section) => Some(i),
            _ => None,
        });
        match header {
            Some(h) => {
                let end = self
                    .lines
                    .iter()
                    .enumerate()
                    .skip(h + 1)
                    .find(|(_, l)| matches!(l.kind, LineKind::Section { .. }))
                    .map_or(self.lines.len(), |(i, _)| i);
                let at = (h + 1..end)
                    .rev()
                    .find(|&i| self.lines.get(i).is_some_and(|l| matches!(l.kind, LineKind::Key { .. } | LineKind::Other)))
                    .map_or(h + 1, |i| i + 1);
                self.insert_line(at, raw, eol, terminated);
            }
            None => {
                let mut header = b"[".to_vec();
                header.extend_from_slice(section_bytes);
                header.push(b']');
                if self.lines.last().is_some_and(|l| l.kind != LineKind::Blank) {
                    let n = self.lines.len();
                    self.insert_line(n, Vec::new(), eol, terminated);
                }
                let n = self.lines.len();
                self.insert_line(n, header, eol, terminated);
                let n = self.lines.len();
                self.insert_line(n, raw, eol, terminated);
            }
        }
    }

    /// Inserts a line at `at`. At the end of a file without a final newline the previous last
    /// line gets `eol` and the new one becomes the unterminated last line.
    fn insert_line(&mut self, at: usize, raw: Vec<u8>, eol: Eol, terminated: bool) {
        let at = at.min(self.lines.len());
        let mut own = eol;
        if at == self.lines.len() && !terminated && !self.lines.is_empty() {
            if let Some(prev) = self.lines.last_mut() {
                prev.eol = eol;
            }
            own = Eol::None;
        }
        let kind = classify(&raw).0;
        self.lines.insert(at, Line { raw, eol: own, kind });
    }

    /// Applies `edits` in order; returns the new document (checked: every edited key reads back
    /// as asked). Nothing changes when an edit is refused.
    pub fn apply_doc(&self, edits: &[Edit]) -> Result<IniDoc, IniEditError> {
        if let Some(r) = self.read_only {
            return Err(IniEditError::ReadOnly(r));
        }
        let mut doc = self.clone();
        for e in edits {
            let (sec, key) = e.target();
            if let Some(section) = sec {
                check_section(section)?;
            }
            let section = sec.unwrap_or("");
            check_key(key)?;
            let lines = doc.key_lines(sec, key);
            match e {
                Edit::SetTop { value, .. } => {
                    check_value(key, value)?;
                    let bytes = doc.encode(key, value)?;
                    if lines.is_empty() {
                        return Err(IniEditError::KeyMissing { section: String::new(), key: key.into() });
                    }
                    for &i in &lines {
                        doc.set_line(i, &bytes);
                    }
                }
                Edit::Remove { .. } => {
                    for &i in lines.iter().rev() {
                        if i < doc.lines.len() {
                            doc.lines.remove(i);
                        }
                    }
                }
                Edit::Set { value, .. } | Edit::Add { value, .. } | Edit::Ensure { value, .. } | Edit::AddIfMissing { value, .. } => {
                    check_value(key, value)?;
                    let bytes = doc.encode(key, value)?;
                    match (e, lines.is_empty()) {
                        (Edit::Set { .. }, true) => {
                            return Err(IniEditError::KeyMissing { section: section.into(), key: key.into() });
                        }
                        (Edit::Add { .. }, false) => {
                            return Err(IniEditError::KeyExists { section: section.into(), key: key.into() });
                        }
                        (Edit::AddIfMissing { .. }, false) => {}
                        (_, false) => {
                            for &i in &lines {
                                doc.set_line(i, &bytes);
                            }
                        }
                        (_, true) => {
                            let key_bytes = doc.encode(key, key)?;
                            let section_bytes = doc.encode(key, section)?;
                            doc.add_line(section, &section_bytes, &key_bytes, &bytes);
                        }
                    }
                }
            }
        }
        // Read back through a fresh parse of the bytes that would be written.
        let back = IniDoc::parse_with(&doc.serialize(), doc.code_page);
        for e in edits {
            let (sec, key) = e.target();
            let got = back.values_in(sec, key);
            let ok = match e {
                Edit::Remove { .. } => got.is_empty(),
                Edit::AddIfMissing { value, .. } => {
                    !got.is_empty() && (self.values_in(sec, key) == got || got.iter().all(|g| g == value.trim()))
                }
                Edit::Set { value, .. } | Edit::Add { value, .. } | Edit::Ensure { value, .. } | Edit::SetTop { value, .. } => {
                    !got.is_empty() && got.iter().all(|g| g == value.trim())
                }
            };
            // A later edit of the same key decides; only the last edit of a key is checked.
            let last = edits.iter().rposition(|x| {
                let (s, k) = x.target();
                same_section(s, sec) && eq_fold(k, key)
            });
            if !ok && last.is_some_and(|l| std::ptr::eq(&edits[l], e)) {
                return Err(IniEditError::ReadBack { section: sec.unwrap_or("").into(), key: key.into(), got });
            }
        }
        Ok(back)
    }

    /// [`IniDoc::apply_doc`] as the bytes to write.
    pub fn apply(&self, edits: &[Edit]) -> Result<Vec<u8>, IniEditError> {
        self.apply_doc(edits).map(|d| d.serialize())
    }
}

fn same_section(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => eq_fold(a, b),
        _ => false,
    }
}

fn check_section(s: &str) -> Result<(), IniEditError> {
    let bad = s.trim().is_empty() || s.trim() != s || s.contains([']', '[', '\r', '\n', '\0']);
    if bad { Err(IniEditError::BadSection(s.to_string())) } else { Ok(()) }
}

fn check_key(k: &str) -> Result<(), IniEditError> {
    let bad = k.trim().is_empty()
        || k.trim() != k
        || k.contains(['=', '\r', '\n', '\0'])
        || k.starts_with(['[', ';', '#']);
    if bad { Err(IniEditError::BadKey(k.to_string())) } else { Ok(()) }
}

fn check_value(key: &str, v: &str) -> Result<(), IniEditError> {
    if v.contains(['\r', '\n', '\0']) {
        return Err(IniEditError::BadValue {
            key: key.to_string(),
            reason: "в значении перевод строки или нулевой символ.".into(),
        });
    }
    if v.len() > 64 * 1024 {
        return Err(IniEditError::BadValue { key: key.to_string(), reason: "значение длиннее 64 КБ.".into() });
    }
    Ok(())
}

/// A value as a number (`1`, `1.0`, `0x10`), for comparisons «по смыслу».
pub fn number(v: &str) -> Option<f64> {
    let t = v.trim().trim_matches('"').trim();
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return u64::from_str_radix(h, 16).ok().map(|n| n as f64);
    }
    t.parse::<f64>().ok().filter(|f| f.is_finite())
}

/// Two values mean the same: equal numbers, else equal text ignoring case and outer spaces.
pub fn same_value(a: &str, b: &str) -> bool {
    match (number(a), number(b)) {
        (Some(x), Some(y)) => (x - y).abs() <= f64::EPSILON * x.abs().max(y.abs()).max(1.0) * 4.0,
        _ => eq_fold(a.trim(), b.trim()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(data: &[u8]) {
        let d = IniDoc::parse_with(data, 1251);
        assert_eq!(d.serialize(), data, "round trip of {:?}", String::from_utf8_lossy(data));
    }

    fn set(s: &str, k: &str, v: &str) -> Edit {
        Edit::Set { section: s.into(), key: k.into(), value: v.into() }
    }

    fn ensure(s: &str, k: &str, v: &str) -> Edit {
        Edit::Ensure { section: s.into(), key: k.into(), value: v.into() }
    }

    fn apply(data: &[u8], edits: &[Edit]) -> String {
        String::from_utf8(IniDoc::parse_with(data, 1251).apply(edits).unwrap()).unwrap()
    }

    #[test]
    fn round_trip_is_byte_exact() {
        for d in [
            &b""[..],
            b"\n",
            b"\r\n\r\n",
            b"\xEF\xBB\xBF[A]\r\nk=1\r\n",
            b"[A]\nk=1\n",
            b"[A]\r\nk=1\nj=2\r\n",
            b"[A]\r\nk=1",
            b"k=before\r\n[A]\r\nx = 1 ; c\r\n",
            b"\t[A] ; head\r\n  key\t=\t v \t; note\r\n#c\r\n;c\r\nplain text\r\n[open\r\n",
            b"[\xCF\xF0\xE8\xE2\xE5\xF2]\r\n\xEA\xEB\xFE\xF7=\xE7\xED\xE0\xF7\xE5\xED\xE8\xE5\r\n",
            "[Привет]\nключ=значение\n".as_bytes(),
            b"[A]\r\nk=1\r\r\n",
            b"=x\r\n==\r\n[]\r\n[A]]\r\n",
            b"a\rb",
            b"[A]\x00\r\n",
        ] {
            rt(d);
        }
        // UTF-16 LE with a BOM and without one: read-only, kept byte for byte.
        let mut u16le = vec![0xFF, 0xFE];
        for c in "[A]\r\nk=1\r\n".encode_utf16() {
            u16le.extend_from_slice(&c.to_le_bytes());
        }
        rt(&u16le);
        let d = IniDoc::parse_with(&u16le, 1251);
        assert_eq!((d.encoding, d.read_only), (Encoding::Utf16, Some(ReadOnly::Utf16)));
        assert_eq!(d.value("A", "k").as_deref(), Some("1"));
        rt(&u16le[2..]);
        assert_eq!(IniDoc::parse_with(&u16le[2..], 1251).encoding, Encoding::Utf16);
        assert!(matches!(d.apply(&[set("A", "k", "2")]), Err(IniEditError::ReadOnly(ReadOnly::Utf16))));
    }

    #[test]
    fn facts_of_a_file() {
        let d = IniDoc::parse_with(b"\xEF\xBB\xBF[A]\r\nk=1\nj=2", 1251);
        assert_eq!(d.encoding, Encoding::Utf8);
        assert_eq!(d.bom, BOM_UTF8);
        assert_eq!(d.line_ends(), LineEnds::Mixed);
        assert!(!d.final_newline());
        let d = IniDoc::parse_with(b"[A]\r\nk=\xE7\r\n", 1251);
        assert_eq!(d.encoding, Encoding::Ansi);
        assert_eq!(d.value("A", "k").as_deref(), Some("з"));
        assert_eq!(IniDoc::parse_with(b"[A]\nk=1\n", 1251).line_ends(), LineEnds::Lf);
        assert_eq!(IniDoc::parse_with(b"k=1", 1251).line_ends(), LineEnds::None);
        assert_eq!(IniDoc::parse_with(b"[A]\r\nk=1\r\n", 1251).encoding, Encoding::Ascii);
        assert_eq!(IniDoc::parse_with(b"[A\r\nk=1\r\n", 1251).read_only, Some(ReadOnly::OpenSection));
        assert_eq!(IniDoc::parse_with(b"[A]\r\nk=\0\r\n", 1251).read_only, Some(ReadOnly::Nul));
        assert_eq!(IniDoc::parse_with(b"[A]\rk=1\r", 1251).read_only, Some(ReadOnly::LoneCr));
        // UTF-8 and cp1251 lines in one file.
        let mixed = [&b"[A]\r\na="[..], "я".as_bytes(), b"\r\nb=\xFF\r\n"].concat();
        assert_eq!(IniDoc::parse_with(&mixed, 1251).read_only, Some(ReadOnly::MixedEncoding));
        let big = vec![b'a'; MAX_EDIT + 1];
        assert_eq!(IniDoc::parse_with(&big, 1251).read_only, Some(ReadOnly::TooBig));
    }

    #[test]
    fn too_many_lines_are_facts_only() {
        // Exactly the cap: still split into lines.
        let at_cap = b"\r\n".repeat(MAX_LINES);
        let d = IniDoc::parse_with(&at_cap, 1251);
        assert_eq!((d.lines.len(), d.read_only), (MAX_LINES, None));
        // One line more (the last one unterminated): no lines kept, read-only, bytes exact.
        let mut over = b"k=1\r\n".repeat(MAX_LINES);
        over.extend_from_slice(b"[A]");
        let d = IniDoc::parse_with(&over, 1251);
        assert_eq!(d.read_only, Some(ReadOnly::TooManyLines));
        assert!(d.lines.is_empty() && d.lines.capacity() == 0, "no line model");
        assert_eq!(d.serialize(), over);
        assert_eq!((d.encoding, d.line_ends()), (Encoding::Ascii, LineEnds::CrLf));
        assert!(d.entries().is_empty() && d.keys().is_empty());
        assert!(matches!(d.apply(&[set("A", "k", "2")]), Err(IniEditError::ReadOnly(ReadOnly::TooManyLines))));
        // LF and mixed line ends are still told; UTF-16 keeps the stronger reason.
        let lf = b"\n".repeat(MAX_LINES + 1);
        assert_eq!(IniDoc::parse_with(&lf, 1251).line_ends(), LineEnds::Lf);
        let mut mixed = b"\n".repeat(MAX_LINES);
        mixed.extend_from_slice(b"\r\n");
        assert_eq!(IniDoc::parse_with(&mixed, 1251).line_ends(), LineEnds::Mixed);
        let mut u16le = vec![0xFF, 0xFE];
        for _ in 0..=MAX_LINES {
            u16le.extend_from_slice(&[b'\n', 0]);
        }
        let d = IniDoc::parse_with(&u16le, 1251);
        assert_eq!((d.encoding, d.read_only), (Encoding::Utf16, Some(ReadOnly::TooManyLines)));
        assert_eq!(d.serialize(), u16le);
    }

    #[test]
    fn keys_values_comments_and_sections() {
        let src = b"top=0\r\n[NavMesh]\r\nfA=1\r\n; about fB\r\n;  second line\r\nfB = 2 ; inline\r\n\r\n[Other]\r\nx=\"a ; b\" ; real\r\ny=;notacomment\r\nz=   \r\nw= ;c\r\n[navmesh]\r\nfA=3\r\n";
        let d = IniDoc::parse_with(src, 1251);
        assert_eq!(d.values("NavMesh", "fa"), ["1", "3"]);
        assert_eq!(d.value("navmesh", "FB").as_deref(), Some("2"));
        assert_eq!(d.values_in(None, "top"), ["0"]);
        assert_eq!(d.value("Other", "x").as_deref(), Some("\"a ; b\""));
        assert_eq!(d.value("Other", "y").as_deref(), Some(";notacomment"));
        assert_eq!(d.value("Other", "z").as_deref(), Some(""));
        assert_eq!(d.value("Other", "w").as_deref(), Some(""));
        let e = d.entries();
        let fa = e.iter().find(|e| e.key == "fA").unwrap();
        assert_eq!((fa.occurrences(), fa.value.as_str(), fa.line), (2, "3", 2));
        let fb = e.iter().find(|e| e.key == "fB").unwrap();
        assert_eq!(fb.inline_comment.as_deref(), Some("; inline"));
        assert_eq!(fb.author_comment.as_deref(), Some("about fB\nsecond line"));
        let s = d.sections();
        assert_eq!(s.len(), 3);
        assert_eq!((s[0].name.as_deref(), s[0].keys), (None, 1));
        assert_eq!((s[1].name.as_deref(), s[1].lines.clone(), s[1].keys), (Some("NavMesh"), vec![1, 12], 2));
        assert_eq!((s[2].name.as_deref(), s[2].keys), (Some("Other"), 4));
    }

    #[test]
    fn set_changes_every_block_and_keeps_the_rest() {
        let src = b"[NavMesh]\r\nfA=1\r\n\r\n[X]\r\nfA=9\r\n[navmesh]\r\nfA = 1 ; same\r\n";
        assert_eq!(
            apply(src, &[set("NavMesh", "FA", "2")]),
            "[NavMesh]\r\nfA=2\r\n\r\n[X]\r\nfA=9\r\n[navmesh]\r\nfA = 2 ; same\r\n"
        );
        // Spacing and tabs kept; an empty value and one before a comment.
        assert_eq!(apply(b"[A]\nk\t=\t\n", &[set("A", "k", "5")]), "[A]\nk\t=5\t\n");
        assert_eq!(apply(b"[A]\nk= ;c\n", &[set("A", "k", "5")]), "[A]\nk=5 ;c\n");
        assert!(matches!(
            IniDoc::parse_with(b"[A]\n", 1251).apply(&[set("A", "k", "1")]),
            Err(IniEditError::KeyMissing { .. })
        ));
    }

    #[test]
    fn add_goes_into_the_last_block_or_a_new_section() {
        // Into the last block of the section, after its last key (not after the next section's
        // comment); LF kept; the file's spacing style.
        assert_eq!(
            apply(b"[A]\nx = 1\n[A]\ny = 2\n; for B\n\n[B]\n", &[Edit::Add { section: "a".into(), key: "z".into(), value: "3".into() }]),
            "[A]\nx = 1\n[A]\ny = 2\nz = 3\n; for B\n\n[B]\n"
        );
        // A new section, after a blank line; an unterminated last line gets the line end and the
        // new last line stays unterminated.
        assert_eq!(apply(b"[A]\r\nx=1", &[ensure("B", "k", "v")]), "[A]\r\nx=1\r\n\r\n[B]\r\nk=v");
        assert_eq!(apply(b"[A]\r\nx=1", &[ensure("A", "k", "v")]), "[A]\r\nx=1\r\nk=v");
        assert_eq!(apply(b"", &[ensure("A", "k", "v")]), "[A]\r\nk=v\r\n");
        assert_eq!(apply(b"[A]\n", &[ensure("A", "k", "v")]), "[A]\nk=v\n");
        assert!(matches!(
            IniDoc::parse_with(b"[A]\nk=1\n", 1251).apply(&[Edit::Add { section: "A".into(), key: "k".into(), value: "2".into() }]),
            Err(IniEditError::KeyExists { .. })
        ));
        // AddIfMissing never changes a value.
        assert_eq!(
            apply(b"[A]\nk=1\n", &[Edit::AddIfMissing { section: "A".into(), key: "K".into(), value: "2".into() }]),
            "[A]\nk=1\n"
        );
    }

    #[test]
    fn remove_and_refusals() {
        assert_eq!(
            apply(b"[A]\r\nk=1\r\n[B]\r\nk=2\r\nj=3\r\n[b]\r\nK=4\r\n", &[Edit::Remove { section: "b".into(), key: "k".into() }]),
            "[A]\r\nk=1\r\n[B]\r\nj=3\r\n[b]\r\n"
        );
        let d = IniDoc::parse_with(b"[A]\r\nk=1\r\n", 1251);
        assert!(matches!(d.apply(&[set("A", "k", "x\ny")]), Err(IniEditError::BadValue { .. })));
        assert!(matches!(d.apply(&[set("A", "k", "я")]), Err(IniEditError::NotEncodable { .. })));
        assert!(matches!(d.apply(&[set("A", "k=", "1")]), Err(IniEditError::BadKey(_))));
        assert!(matches!(d.apply(&[set("A]", "k", "1")]), Err(IniEditError::BadSection(_))));
        // A value that would read back differently (it would become a comment).
        assert!(matches!(d.apply(&[set("A", "k", "1 ;x")]), Err(IniEditError::ReadBack { .. })));
        // cp1251: a Cyrillic value is written in the file's code page; a character it lacks is
        // refused.
        let ansi = IniDoc::parse_with(b"[A]\r\nk=\xE0\r\n", 1251);
        assert_eq!(ansi.apply(&[set("A", "k", "яё")]).unwrap(), b"[A]\r\nk=\xFF\xB8\r\n");
        assert!(matches!(ansi.apply(&[set("A", "k", "日本")]), Err(IniEditError::NotEncodable { .. })));
        // UTF-8: any text.
        assert_eq!(apply("[A]\nk=я\n".as_bytes(), &[set("A", "k", "日本")]), "[A]\nk=日本\n");
        // NUL bytes: read-only.
        assert!(matches!(
            IniDoc::parse_with(b"[A]\nk=\0\n", 1251).apply(&[set("A", "k", "1")]),
            Err(IniEditError::ReadOnly(ReadOnly::Nul))
        ));
    }

    #[test]
    fn numbers_compare_by_meaning() {
        assert!(same_value("100", "100.0000"));
        assert!(same_value(" 1 ", "1.0"));
        assert!(!same_value("96.42", "100"));
        assert!(same_value("TRUE", "true"));
        assert_eq!(number("0x10"), Some(16.0));
        assert_eq!(number("abc"), None);
    }

    /// «Карта клавиш»: a key before any section (`UnsearchedCorpsesIndicator.ini` shape) is set
    /// in place, LF and every other byte kept; a missing one is never added; a same-named key
    /// inside a section is not touched.
    #[test]
    fn keys_before_any_section() {
        let top = |k: &str, v: &str| Edit::SetTop { key: k.into(), value: v.into() };
        let data = b"; toggle key (DX scan code)
iToggleKey = 38
bEnabled=1
[Other]
iToggleKey=5
";
        assert_eq!(
            apply(data, &[top("iToggleKey", "37")]),
            "; toggle key (DX scan code)
iToggleKey = 37
bEnabled=1
[Other]
iToggleKey=5
"
        );
        let doc = IniDoc::parse_with(data, 1251);
        let e = doc.apply(&[top("iMissing", "1")]).unwrap_err();
        assert_eq!(e, IniEditError::KeyMissing { section: String::new(), key: "iMissing".into() });
        assert!(e.to_string().contains("перед первым разделом"), "{e}");
        assert!(matches!(doc.apply(&[top("bad=key", "1")]), Err(IniEditError::BadKey(_))));
        assert_eq!(doc.values_in(None, "itogglekey"), vec!["38".to_string()]);
        // Set and SetTop of the same name stay apart.
        assert_eq!(
            apply(data, &[top("iToggleKey", "1"), set("Other", "iToggleKey", "2")]),
            "; toggle key (DX scan code)
iToggleKey = 1
bEnabled=1
[Other]
iToggleKey=2
"
        );
    }
}
