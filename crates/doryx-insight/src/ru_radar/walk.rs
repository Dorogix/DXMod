//! The text walk of one plugin (§3.1 #3): per record type the Cyrillic and Latin strings of the
//! player-visible text subrecords, a few English examples, and — for the final-name pass — the
//! `FULL` of every record of a visible type with the record's owner and FormID.
//!
//! Streaming: one record at a time through a buffered reader, so plugins of any size are read
//! (`skyrim.esm`, `akavir.esm` and `bsheartland.esm` are far above `plugin_scan`'s 32 MiB).
//! Skipped types (`NAVM`, `LAND`, references) and the hidden types are passed by a seek and never
//! read or inflated. Untrusted input: sizes are checked against the file, compressed records are
//! inflated with a cap, nothing panics; a damaged file gives what was read (`complete` = false).

use std::collections::HashMap;
use std::io::{BufReader, Read, Seek, SeekFrom};

use super::strings::LocalTables;
use super::text::{self, StrClass, classify, decode, is_chargen, is_hidden, is_skipped, is_visible, text_sub};

const FLAG_MASTER: u32 = 0x1;
const FLAG_LOCALIZED: u32 = 0x80;
const FLAG_LIGHT: u32 = 0x200;
const FLAG_COMPRESSED: u32 = 0x0004_0000;
/// The biggest record body read (stored bytes).
const MAX_RECORD: usize = 64 << 20;
/// The biggest inflated record body.
const MAX_INFLATED: usize = 64 << 20;
/// English examples kept per plugin.
pub const EXAMPLES: usize = 3;
/// Characters of an example.
const EXAMPLE_CHARS: usize = 100;

/// The record's own plugin in [`NameRec::master`].
pub const SELF: u16 = u16::MAX;

/// The name of one record of a visible type, for the final-name pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameRec {
    /// Index into the plugin's masters ([`SELF`]: a record the plugin adds).
    pub master: u16,
    /// Object id (low 24 bits of the FormID).
    pub id: u32,
    pub ty: [u8; 4],
    /// 0 = no name (or no letters), 1 = Cyrillic, 2 = Latin.
    pub code: u8,
    /// The name when it has letters: the exact decoded `FULL` (UTF-8 / CP1251, or the localized
    /// plugin's table string), not clipped or whitespace-folded — «Русские названия» writes it
    /// back as it is. Examples clip it ([`super::names::EXAMPLE_CHARS`]).
    pub text: Option<Box<str>>,
}

/// Text counts of one record type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TypeText {
    pub ty: [u8; 4],
    pub cyr: u32,
    pub lat: u32,
}

/// What the walk of one plugin found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginText {
    /// A TES4 header was read.
    pub ok: bool,
    /// The whole file was walked without a format error.
    pub complete: bool,
    pub localized: bool,
    pub light: bool,
    pub master: bool,
    pub masters: Vec<String>,
    /// Records walked (skipped types included).
    pub records: u32,
    /// Per record type, sorted by type (hidden types are never read).
    pub by_type: Vec<TypeText>,
    /// ≤ [`EXAMPLES`] English strings of visible types.
    pub examples: Vec<([u8; 4], String)>,
    /// Localized: lstring ids referenced, ids found in no table, ids of visible types found in
    /// no table.
    pub ids_used: u32,
    pub ids_missing: u32,
    pub missing_visible: u32,
    /// The walk kept names (asked for).
    pub has_names: bool,
    pub names: Vec<NameRec>,
}

impl PluginText {
    /// Visible (cyrillic, latin): every type but the hidden and character-creation ones.
    pub fn visible(&self) -> (u32, u32) {
        self.by_type.iter().filter(|t| is_visible(&t.ty)).fold((0, 0), |(c, l), t| (c + t.cyr, l + t.lat))
    }

    /// Latin strings of hair / eyes / head parts.
    pub fn chargen_latin(&self) -> u32 {
        self.by_type.iter().filter(|t| is_chargen(&t.ty)).map(|t| t.lat).sum()
    }

    /// The class of the visible text.
    pub fn class(&self) -> text::RuTextClass {
        let (c, l) = self.visible();
        text::text_class(c, l)
    }
}

/// What to collect.
#[derive(Debug, Clone, Copy, Default)]
pub struct WalkOptions<'a> {
    /// The plugin's tables in the game's language (localized plugins).
    pub tables: Option<&'a LocalTables>,
    /// Keep the names of visible records (final-name pass).
    pub names: bool,
}

fn le32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Subrecords of a record body: (type, data). `XXXX` sizes are honoured.
pub(crate) fn subrecords(body: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut pos = 0usize;
    let mut big: Option<usize> = None;
    std::iter::from_fn(move || {
        loop {
            if pos + 6 > body.len() {
                return None;
            }
            let mut ty = [0u8; 4];
            ty.copy_from_slice(&body[pos..pos + 4]);
            let small = u16::from_le_bytes([body[pos + 4], body[pos + 5]]) as usize;
            let size = big.take().unwrap_or(small);
            let start = pos + 6;
            let end = start.saturating_add(size).min(body.len());
            pos = start.saturating_add(size);
            if &ty == b"XXXX" {
                big = le32(body, start).map(|v| v as usize);
                continue;
            }
            return Some((ty, &body[start..end]));
        }
    })
}

fn inflate(body: &[u8]) -> Option<Vec<u8>> {
    let size = le32(body, 0)? as usize;
    if size > MAX_INFLATED {
        return None;
    }
    let mut out = Vec::with_capacity(size);
    flate2::read::ZlibDecoder::new(body.get(4..)?).take(size as u64).read_to_end(&mut out).ok()?;
    Some(out)
}

/// Reads up to `buf.len()` bytes; the count read (short only at the end of the stream).
fn read_full<R: Read>(r: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

struct Acc<'a> {
    opts: WalkOptions<'a>,
    by_type: HashMap<[u8; 4], (u32, u32)>,
    out: PluginText,
}

impl Acc<'_> {
    /// One record of a type that is read.
    fn record(&mut self, ty: [u8; 4], form: u32, body: &[u8]) {
        let visible = is_visible(&ty);
        // The final-name pass looks at every type the player sees (character creation included,
        // as the research pass did), dialogue lines aside.
        let wants_name = self.opts.names && (visible || is_chargen(&ty)) && &ty != b"INFO";
        let mut name: Option<(u8, Option<Box<str>>)> = None;
        for (sub, d) in subrecords(body) {
            let Some(kind) = text_sub(&ty, &sub) else { continue };
            let text: Option<std::borrow::Cow<'_, str>> = if self.out.localized {
                if d.len() < 4 {
                    continue;
                }
                let id = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
                if id == 0 {
                    continue;
                }
                self.out.ids_used += 1;
                match self.opts.tables.and_then(|t| t.get(kind, id)) {
                    Some(s) => Some(std::borrow::Cow::Borrowed(s)),
                    None => {
                        self.out.ids_missing += 1;
                        if visible {
                            self.out.missing_visible += 1;
                        }
                        None
                    }
                }
            } else {
                Some(decode(d))
            };
            let Some(text) = text else { continue };
            let class = classify(&text);
            if let Some(c) = class {
                let e = self.by_type.entry(ty).or_default();
                match c {
                    StrClass::Cyr => e.0 += 1,
                    StrClass::Lat => {
                        e.1 += 1;
                        if visible && self.out.examples.len() < EXAMPLES {
                            let ex = text::clip(&text, EXAMPLE_CHARS);
                            if !self.out.examples.iter().any(|(_, x)| *x == ex) {
                                self.out.examples.push((ty, ex));
                            }
                        }
                    }
                }
            }
            if wants_name && &sub == b"FULL" && name.is_none() {
                name = Some(match class {
                    Some(StrClass::Cyr) => (1, Some(text.into_owned().into_boxed_str())),
                    Some(StrClass::Lat) => (2, Some(text.into_owned().into_boxed_str())),
                    None => (0, None),
                });
            }
        }
        if wants_name {
            let mi = form >> 24;
            let master = if (mi as usize) < self.out.masters.len() { mi as u16 } else { SELF };
            let (code, text) = name.unwrap_or((0, None));
            // A new record without a name never decides a final name.
            if master != SELF || code != 0 {
                self.out.names.push(NameRec { master, id: form & 0x00FF_FFFF, ty, code, text });
            }
        }
    }
}

/// Walks a plugin from a reader (a file, or bytes in a `Cursor`).
pub fn walk<R: Read + Seek>(reader: R, opts: WalkOptions<'_>) -> PluginText {
    let mut acc = Acc { opts, by_type: HashMap::new(), out: PluginText { has_names: opts.names, ..PluginText::default() } };
    let mut r = BufReader::with_capacity(256 << 10, reader);
    let len = match r.seek(SeekFrom::End(0)).and_then(|l| r.seek(SeekFrom::Start(0)).map(|_| l)) {
        Ok(l) => l,
        Err(_) => return acc.out,
    };
    let mut head = [0u8; 24];
    if read_full(&mut r, &mut head).unwrap_or(0) < 24 || &head[0..4] != b"TES4" {
        return acc.out;
    }
    let hsize = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
    let flags = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);
    if 24 + hsize > len || hsize > MAX_RECORD as u64 {
        return acc.out;
    }
    let mut hbody = vec![0u8; hsize as usize];
    if read_full(&mut r, &mut hbody).unwrap_or(0) < hbody.len() {
        return acc.out;
    }
    acc.out.ok = true;
    acc.out.master = flags & FLAG_MASTER != 0;
    acc.out.localized = flags & FLAG_LOCALIZED != 0;
    acc.out.light = flags & FLAG_LIGHT != 0;
    for (ty, d) in subrecords(&hbody) {
        if &ty == b"MAST" {
            acc.out.masters.push(decode(d).into_owned());
        }
    }
    let mut pos = 24 + hsize;
    let mut buf: Vec<u8> = Vec::new();
    let mut complete = true;
    while pos < len {
        let n = read_full(&mut r, &mut head).unwrap_or(0);
        if n < 24 {
            complete = false;
            break;
        }
        pos += 24;
        let mut ty = [0u8; 4];
        ty.copy_from_slice(&head[0..4]);
        let size = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        if &ty == b"GRUP" {
            if size < 24 || pos - 24 + size > len {
                complete = false;
                break;
            }
            continue;
        }
        let rflags = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);
        let form = u32::from_le_bytes([head[12], head[13], head[14], head[15]]);
        if pos + size > len {
            complete = false;
            break;
        }
        acc.out.records += 1;
        let read_it = !is_skipped(&ty) && !is_hidden(&ty) && (size as usize) <= MAX_RECORD;
        if !read_it {
            if r.seek_relative(size as i64).is_err() {
                complete = false;
                break;
            }
            pos += size;
            continue;
        }
        buf.resize(size as usize, 0);
        if read_full(&mut r, &mut buf).unwrap_or(0) < buf.len() {
            complete = false;
            break;
        }
        pos += size;
        if rflags & FLAG_COMPRESSED != 0 {
            if let Some(inflated) = inflate(&buf) {
                acc.record(ty, form, &inflated);
            }
        } else {
            acc.record(ty, form, &buf);
        }
    }
    acc.out.complete = complete;
    let mut by_type: Vec<TypeText> = acc.by_type.into_iter().map(|(ty, (cyr, lat))| TypeText { ty, cyr, lat }).collect();
    by_type.sort_by_key(|t| t.ty);
    acc.out.by_type = by_type;
    acc.out
}

/// Walks a plugin file.
pub fn walk_file(path: &std::path::Path, opts: WalkOptions<'_>) -> std::io::Result<PluginText> {
    let f = std::fs::File::open(path)?;
    Ok(walk(f, opts))
}

/// Walks plugin bytes.
pub fn walk_bytes(data: &[u8], opts: WalkOptions<'_>) -> PluginText {
    walk(std::io::Cursor::new(data), opts)
}
