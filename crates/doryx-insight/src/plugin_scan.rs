//! Record walk of one plugin («Помощник установки», design note §1.3, §3 #3 / #9): new and
//! override records, the object-id range of the new records (can it be flagged light without
//! renumbering), new CELL / QUST / WRLD records, exterior references and landscape (LOD), and
//! the language of its player-visible text (FULL / DESC, CP1251 aware).
//!
//! Works on the plugin's bytes (an archive entry, ≤ 32 MiB). Untrusted input: every size is
//! bounded by the data, compressed records are inflated with a cap, nothing panics.
//!
//! Range rule as esplugin 6.1.4 `valid_light_form_id_range`: HEDR < 1.71 → object ids
//! 0x800–0xFFF, ≥ 1.71 → 0x000–0xFFF. A new record is one whose master index (the top byte of
//! its FormID) is not one of the plugin's masters.

use std::collections::BTreeMap;
use std::io::Read;

/// Largest plugin the walk reads (bigger ones are only header-read by the caller).
pub const MAX_PLUGIN_BYTES: u64 = 32 << 20;
/// Largest inflated record body.
const MAX_INFLATED: usize = 16 << 20;
/// Inflated bytes per plugin at most (text scan of compressed records).
const MAX_INFLATED_TOTAL: usize = 64 << 20;
/// FULL / DESC strings looked at per plugin.
const MAX_TEXTS: usize = 4000;

const FLAG_MASTER: u32 = 0x1;
const FLAG_LOCALIZED: u32 = 0x80;
const FLAG_LIGHT: u32 = 0x200;
const FLAG_COMPRESSED: u32 = 0x0004_0000;

/// Player-visible text counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextCounts {
    /// FULL / DESC strings with a Cyrillic letter.
    pub cyrillic: u32,
    /// Strings with Latin letters and no Cyrillic.
    pub latin: u32,
}

/// What the walk found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginScan {
    /// The header was read (a TES4 record).
    pub ok: bool,
    /// The whole file was walked without a format error.
    pub complete: bool,
    pub master_flag: bool,
    pub light_flag: bool,
    pub localized: bool,
    /// HEDR version (1.7 / 1.71).
    pub hedr: Option<f32>,
    pub masters: Vec<String>,
    pub records: u32,
    pub new_records: u32,
    pub overrides: u32,
    /// Object ids (low 24 bits) of the new records.
    pub new_min: Option<u32>,
    pub new_max: Option<u32>,
    /// New records with an object id below 0x800 (fit only with HEDR 1.71).
    pub new_below_800: u32,
    /// New records by type (`CELL`, `QUST`, …).
    pub new_by_type: BTreeMap<String, u32>,
    /// Overridden records by type.
    pub overrides_by_type: BTreeMap<String, u32>,
    /// Top-level groups in file order.
    pub top_groups: Vec<String>,
    /// `REFR` / `ACHR`-less exterior references (`REFR` inside the `WRLD` group).
    pub exterior_refs: u32,
    /// `LAND` records inside the `WRLD` group.
    pub land: u32,
    pub text: TextCounts,
}

/// Can the plugin be flagged light without renumbering?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightClass {
    /// Already light (flag or `.esl`).
    Light,
    /// No new records at all.
    NoNewRecords,
    /// Every new object id in 0x800–0xFFF: the flag alone.
    Flag,
    /// Every new object id ≤ 0xFFF, some below 0x800, HEDR already 1.71: the flag alone.
    Flag171,
    /// Like `Flag171` but HEDR 1.70: the flag plus a header bump to 1.71.
    NeedsHedr171,
    /// ≤ 4 096 new records but ids outside the range: renumbering (compaction) needed.
    Renumber,
    /// More than 4 096 new records: can never be light.
    Impossible,
}

impl LightClass {
    /// Flaggable without renumbering.
    pub fn flaggable(self) -> bool {
        matches!(self, LightClass::NoNewRecords | LightClass::Flag | LightClass::Flag171)
    }
}

impl PluginScan {
    /// The light class (see [`LightClass`]); `is_esl_name` = the file has the `.esl` extension.
    pub fn light_class(&self, is_esl_name: bool) -> LightClass {
        if self.light_flag || is_esl_name {
            return LightClass::Light;
        }
        if self.new_records == 0 {
            return LightClass::NoNewRecords;
        }
        if self.new_records > 4096 {
            return LightClass::Impossible;
        }
        let max = self.new_max.unwrap_or(0);
        let hedr171 = self.hedr.is_some_and(|v| v >= 1.705);
        if max > 0xFFF {
            return LightClass::Renumber;
        }
        if self.new_below_800 == 0 {
            LightClass::Flag
        } else if hedr171 {
            LightClass::Flag171
        } else {
            LightClass::NeedsHedr171
        }
    }

    /// New records of a type.
    pub fn new_of(&self, ty: &str) -> u32 {
        self.new_by_type.get(ty).copied().unwrap_or(0)
    }

    /// Language of the player-visible text: `Some("ru")` (mostly Cyrillic), `Some("ru-partial")`,
    /// `Some("en")`, `None` (localized plugin, or no text).
    pub fn language(&self) -> Option<&'static str> {
        if self.localized {
            return None;
        }
        let TextCounts { cyrillic, latin } = self.text;
        if cyrillic == 0 && latin == 0 {
            return None;
        }
        if cyrillic == 0 {
            Some("en")
        } else if cyrillic * 10 >= (cyrillic + latin) * 6 {
            Some("ru")
        } else {
            Some("ru-partial")
        }
    }
}

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    d.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn label(d: &[u8], at: usize) -> String {
    d.get(at..at + 4)
        .map(|b| b.iter().map(|&c| if c.is_ascii_graphic() { c as char } else { '?' }).collect())
        .unwrap_or_default()
}

/// Subrecords of a record body: (type, data). `XXXX` sizes are honoured.
fn subrecords(body: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut big: Option<usize> = None;
    while pos + 6 <= body.len() && out.len() < 100_000 {
        let mut ty = [0u8; 4];
        ty.copy_from_slice(&body[pos..pos + 4]);
        let small = u16_at(body, pos + 4).unwrap_or(0) as usize;
        let size = big.take().unwrap_or(small);
        let start = pos + 6;
        let end = start.saturating_add(size).min(body.len());
        if &ty == b"XXXX" {
            big = u32_at(body, start).map(|v| v as usize);
        } else {
            out.push((ty, &body[start..end]));
        }
        pos = start.saturating_add(size);
    }
    out
}

/// Counts one FULL / DESC string (zero-terminated, CP1251 or UTF-8).
fn count_text(data: &[u8], counts: &mut TextCounts) {
    let data = data.split(|&b| b == 0).next().unwrap_or(data);
    if data.is_empty() {
        return;
    }
    let (mut cyr, mut lat) = (false, false);
    match std::str::from_utf8(data) {
        Ok(s) if !s.is_ascii() => {
            for c in s.chars() {
                if ('\u{0400}'..='\u{04FF}').contains(&c) {
                    cyr = true;
                } else if c.is_ascii_alphabetic() {
                    lat = true;
                }
            }
        }
        _ => {
            for &b in data {
                if b >= 0xC0 || b == 0xA8 || b == 0xB8 {
                    cyr = true;
                } else if b.is_ascii_alphabetic() {
                    lat = true;
                }
            }
        }
    }
    if cyr {
        counts.cyrillic += 1;
    } else if lat {
        counts.latin += 1;
    }
}

/// Inflates a compressed record body (`u32` size + zlib), capped.
fn inflate(body: &[u8], budget: &mut usize) -> Option<Vec<u8>> {
    let size = u32_at(body, 0)? as usize;
    if size > MAX_INFLATED || size > *budget {
        return None;
    }
    let mut out = Vec::with_capacity(size);
    flate2::read::ZlibDecoder::new(body.get(4..)?)
        .take(size as u64)
        .read_to_end(&mut out)
        .ok()?;
    *budget = budget.saturating_sub(out.len());
    Some(out)
}

/// Walks a plugin's bytes. Never panics; a damaged file gives what was read up to the damage
/// (`complete` = false).
pub fn scan(data: &[u8]) -> PluginScan {
    let mut out = PluginScan::default();
    if data.get(0..4) != Some(b"TES4") {
        return out;
    }
    let (Some(size), Some(flags)) = (u32_at(data, 4), u32_at(data, 8)) else { return out };
    let body_end = 24usize.saturating_add(size as usize);
    let Some(body) = data.get(24..body_end) else { return out };
    out.ok = true;
    out.master_flag = flags & FLAG_MASTER != 0;
    out.light_flag = flags & FLAG_LIGHT != 0;
    out.localized = flags & FLAG_LOCALIZED != 0;
    for (ty, d) in subrecords(body) {
        match &ty {
            b"HEDR" if d.len() >= 4 => out.hedr = Some(f32::from_le_bytes([d[0], d[1], d[2], d[3]])),
            b"MAST" => {
                let name = d.split(|&b| b == 0).next().unwrap_or(d);
                out.masters.push(String::from_utf8_lossy(name).into_owned());
            }
            _ => {}
        }
    }
    let masters = out.masters.len() as u32;
    let mut budget = MAX_INFLATED_TOTAL;
    let mut texts = 0usize;
    // (end of the group, inside a WRLD top group)
    let mut stack: Vec<(usize, bool)> = Vec::new();
    let mut pos = body_end;
    let mut ok = true;
    while pos < data.len() {
        while stack.last().is_some_and(|(end, _)| pos >= *end) {
            stack.pop();
        }
        if pos + 24 > data.len() {
            ok = false;
            break;
        }
        let in_world = stack.last().is_some_and(|(_, w)| *w);
        if &data[pos..pos + 4] == b"GRUP" {
            let gsize = u32_at(data, pos + 4).unwrap_or(0) as usize;
            if gsize < 24 || pos.saturating_add(gsize) > data.len() {
                ok = false;
                break;
            }
            let group_type = u32_at(data, pos + 12).unwrap_or(0);
            let world = if stack.is_empty() {
                let l = label(data, pos + 8);
                out.top_groups.push(l.clone());
                group_type == 0 && l == "WRLD"
            } else {
                in_world
            };
            stack.push((pos + gsize, world));
            pos += 24;
            if stack.len() > 64 {
                ok = false;
                break;
            }
            continue;
        }
        let ty = label(data, pos);
        let rsize = u32_at(data, pos + 4).unwrap_or(0) as usize;
        let rflags = u32_at(data, pos + 8).unwrap_or(0);
        let form = u32_at(data, pos + 12).unwrap_or(0);
        let end = pos.saturating_add(24).saturating_add(rsize);
        if end > data.len() {
            ok = false;
            break;
        }
        out.records += 1;
        let new = (form >> 24) >= masters;
        if new {
            out.new_records += 1;
            let id = form & 0x00FF_FFFF;
            out.new_min = Some(out.new_min.map_or(id, |m| m.min(id)));
            out.new_max = Some(out.new_max.map_or(id, |m| m.max(id)));
            if id < 0x800 {
                out.new_below_800 += 1;
            }
            *out.new_by_type.entry(ty.clone()).or_default() += 1;
        } else {
            out.overrides += 1;
            *out.overrides_by_type.entry(ty.clone()).or_default() += 1;
        }
        if in_world {
            match ty.as_str() {
                "REFR" => out.exterior_refs += 1,
                "LAND" => out.land += 1,
                _ => {}
            }
        }
        // Player-visible text of non-localized plugins (FULL / DESC of any record).
        if !out.localized && texts < MAX_TEXTS && ty != "NAVM" && ty != "LAND" && ty != "REFR" {
            let body = &data[pos + 24..end];
            let inflated;
            let body: &[u8] = if rflags & FLAG_COMPRESSED != 0 {
                match inflate(body, &mut budget) {
                    Some(b) => {
                        inflated = b;
                        &inflated
                    }
                    None => &[],
                }
            } else {
                body
            };
            for (sty, d) in subrecords(body) {
                if (&sty == b"FULL" || &sty == b"DESC") && texts < MAX_TEXTS {
                    count_text(d, &mut out.text);
                    texts += 1;
                }
            }
        }
        pos = end;
    }
    out.complete = ok;
    out
}

/// Test helper: a plugin from (record type, FormID, flags, subrecords) records under top groups.
#[cfg(any(test, feature = "test-fixtures"))]
pub mod fixture {
    /// One record.
    pub struct Rec<'a> {
        pub ty: &'a [u8; 4],
        pub form: u32,
        pub compressed: bool,
        pub subs: Vec<(&'a [u8; 4], Vec<u8>)>,
    }

    fn sub(out: &mut Vec<u8>, ty: &[u8; 4], d: &[u8]) {
        out.extend_from_slice(ty);
        out.extend_from_slice(&(d.len() as u16).to_le_bytes());
        out.extend_from_slice(d);
    }

    /// A TES4 header record.
    pub fn header(flags: u32, hedr: f32, masters: &[&str]) -> Vec<u8> {
        let mut body = Vec::new();
        let mut h = hedr.to_le_bytes().to_vec();
        h.extend_from_slice(&0i32.to_le_bytes());
        h.extend_from_slice(&0x800u32.to_le_bytes());
        sub(&mut body, b"HEDR", &h);
        for m in masters {
            let mut z = m.as_bytes().to_vec();
            z.push(0);
            sub(&mut body, b"MAST", &z);
            sub(&mut body, b"DATA", &[0u8; 8]);
        }
        let mut out = b"TES4".to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&[0u8; 8]);
        out.extend_from_slice(&44u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    /// A record.
    pub fn record(r: &Rec) -> Vec<u8> {
        let mut body = Vec::new();
        for (t, d) in &r.subs {
            sub(&mut body, t, d);
        }
        let mut flags = 0u32;
        if r.compressed {
            use std::io::Write;
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(&body).unwrap();
            let packed = z.finish().unwrap();
            let mut b = (body.len() as u32).to_le_bytes().to_vec();
            b.extend_from_slice(&packed);
            body = b;
            flags |= 0x0004_0000;
        }
        let mut out = r.ty.to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&r.form.to_le_bytes());
        out.extend_from_slice(&[0u8; 4]);
        out.extend_from_slice(&44u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    /// A group (type 0 = top group with `label`) around `content`.
    pub fn group(label: &[u8; 4], group_type: u32, content: &[u8]) -> Vec<u8> {
        let mut out = b"GRUP".to_vec();
        out.extend_from_slice(&((content.len() + 24) as u32).to_le_bytes());
        out.extend_from_slice(label);
        out.extend_from_slice(&group_type.to_le_bytes());
        out.extend_from_slice(&[0u8; 8]);
        out.extend_from_slice(content);
        out
    }

    /// FULL text with a trailing zero.
    pub fn z(text: &[u8]) -> Vec<u8> {
        let mut v = text.to_vec();
        v.push(0);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::*;
    use super::*;

    fn plugin(flags: u32, hedr: f32, masters: &[&str], groups: &[Vec<u8>]) -> Vec<u8> {
        let mut d = header(flags, hedr, masters);
        for g in groups {
            d.extend_from_slice(g);
        }
        d
    }

    fn rec(ty: &'static [u8; 4], form: u32, full: Option<&[u8]>) -> Vec<u8> {
        record(&Rec { ty, form, compressed: false, subs: full.map(|f| vec![(b"FULL", z(f))]).unwrap_or_default() })
    }

    #[test]
    fn new_and_override_records_and_light_classes() {
        // Masters: Skyrim.esm (index 0). Own records: index 01.
        let quests = [rec(b"QUST", 0x0100_0900, Some(b"Pet")), rec(b"QUST", 0x0100_0901, None)].concat();
        let cells = [rec(b"CELL", 0x0100_0A00, None), rec(b"CELL", 0x0001_2345, None)].concat();
        let d = plugin(0, 1.7, &["Skyrim.esm"], &[group(b"QUST", 0, &quests), group(b"CELL", 0, &cells)]);
        let s = scan(&d);
        assert!(s.ok && s.complete);
        assert_eq!(s.masters, ["Skyrim.esm"]);
        assert_eq!((s.records, s.new_records, s.overrides), (4, 3, 1));
        assert_eq!((s.new_min, s.new_max), (Some(0x900), Some(0xA00)));
        assert_eq!(s.new_of("QUST"), 2);
        assert_eq!(s.new_of("CELL"), 1);
        assert_eq!(s.overrides_by_type.get("CELL"), Some(&1));
        assert_eq!(s.top_groups, ["QUST", "CELL"]);
        assert_eq!(s.light_class(false), LightClass::Flag);
        assert_eq!(s.light_class(true), LightClass::Light);
        // Ids below 0x800: only with HEDR 1.71.
        let low = plugin(0, 1.7, &["Skyrim.esm"], &[group(b"MISC", 0, &rec(b"MISC", 0x0100_0010, None))]);
        assert_eq!(scan(&low).light_class(false), LightClass::NeedsHedr171);
        let low171 = plugin(0, 1.71, &["Skyrim.esm"], &[group(b"MISC", 0, &rec(b"MISC", 0x0100_0010, None))]);
        assert_eq!(scan(&low171).light_class(false), LightClass::Flag171);
        // Beyond 0xFFF: renumbering; no new record: flag alone.
        let far = plugin(0, 1.71, &["Skyrim.esm"], &[group(b"MISC", 0, &rec(b"MISC", 0x0105_104B, None))]);
        assert_eq!(scan(&far).light_class(false), LightClass::Renumber);
        let none = plugin(0, 1.71, &["Skyrim.esm"], &[group(b"MISC", 0, &rec(b"MISC", 0x0000_0010, None))]);
        assert_eq!(scan(&none).light_class(false), LightClass::NoNewRecords);
        assert_eq!(scan(&plugin(0x200, 1.71, &[], &[])).light_class(false), LightClass::Light);
        // More than 4096 new records.
        let many: Vec<u8> = (0..4097u32).flat_map(|i| rec(b"MISC", 0x0100_0800 + i, None)).collect();
        assert_eq!(scan(&plugin(0, 1.71, &["Skyrim.esm"], &[group(b"MISC", 0, &many)])).light_class(false), LightClass::Impossible);
    }

    #[test]
    fn world_facts_compressed_and_language() {
        let refs = [rec(b"REFR", 0x0100_0900, None), rec(b"LAND", 0x0100_0901, None)].concat();
        let cell_children = group(b"\0\0\0\0", 6, &refs);
        let wrld = [rec(b"WRLD", 0x0000_003C, None), group(b"\x3C\0\0\0", 1, &cell_children)].concat();
        let cyr = record(&Rec { ty: b"ARMO", form: 0x0100_0902, compressed: true, subs: vec![(b"FULL", z(b"\xCE\xE1\xEE\xE4"))] });
        let lat = rec(b"WEAP", 0x0100_0903, Some(b"Sword"));
        let d = plugin(0, 1.71, &["Skyrim.esm"], &[group(b"WRLD", 0, &wrld), group(b"ARMO", 0, &cyr), group(b"WEAP", 0, &lat)]);
        let s = scan(&d);
        assert!(s.complete, "{s:?}");
        assert_eq!((s.exterior_refs, s.land), (1, 1));
        assert_eq!(s.text, TextCounts { cyrillic: 1, latin: 1 });
        assert_eq!(s.language(), Some("ru-partial"));
        // UTF-8 Cyrillic counts too; a localized plugin has no language.
        let utf8 = plugin(0, 1.71, &[], &[group(b"BOOK", 0, &rec(b"BOOK", 0x0000_0900, Some("Книга".as_bytes())))]);
        assert_eq!(scan(&utf8).language(), Some("ru"));
        let loc = plugin(0x80, 1.71, &[], &[group(b"BOOK", 0, &rec(b"BOOK", 0x0000_0900, Some(&[1, 2, 3, 0])))]);
        assert_eq!(scan(&loc).language(), None);
        assert_eq!(scan(&plugin(0, 1.71, &[], &[])).language(), None);
        // Damage: what was read stays, `complete` is false.
        let mut cut = d.clone();
        cut.truncate(d.len() - 3);
        let c = scan(&cut);
        assert!(c.ok && !c.complete);
        assert!(!scan(b"TES3....").ok);
    }
}
