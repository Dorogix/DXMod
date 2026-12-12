//! The binary form of walk results, for the app's cache (`dxmod-data\cache\ru-radar`): entries
//! keyed by the plugin's path, size, mtime and a stamp of what else went into the walk (the strings
//! tables of a localized plugin). A file of another version, or a damaged one, reads as empty.

use super::walk::{NameRec, PluginText, TypeText};

const MAGIC: &[u8; 4] = b"DXRR";
/// Bumped whenever the walk or this format changes (old caches are dropped). 2: names are the
/// exact `FULL` text (stage D), written with a `u32` length.
pub const VERSION: u32 = 2;

/// What a cached walk is valid for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CacheKey {
    /// Folded physical path.
    pub path: String,
    pub size: u64,
    pub mtime_ms: i64,
    /// The strings tables used (0 = none).
    pub stamp: u64,
}

struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        // Cut on a character boundary, so the text always reads back.
        let mut n = s.len().min(u16::MAX as usize - 1);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        self.u16(n as u16);
        self.0.extend_from_slice(&s.as_bytes()[..n]);
    }
    /// A name: any length.
    fn opt_long_str(&mut self, s: Option<&str>) {
        match s {
            Some(s) => {
                let n = s.len().min(u32::MAX as usize - 1);
                self.u32(n as u32);
                self.0.extend_from_slice(&s.as_bytes()[..n]);
            }
            None => self.u32(u32::MAX),
        }
    }
}

struct R<'a> {
    d: &'a [u8],
    at: usize,
}

impl R<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.d.get(self.at..end)?;
        self.at = end;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Option<u64> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Some(u64::from_le_bytes(a))
    }
    fn ty(&mut self) -> Option<[u8; 4]> {
        let b = self.take(4)?;
        Some([b[0], b[1], b[2], b[3]])
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u16()?;
        if n == u16::MAX {
            return None;
        }
        String::from_utf8(self.take(n as usize)?.to_vec()).ok()
    }
    fn opt_long_str(&mut self) -> Option<Option<String>> {
        let n = self.u32()?;
        if n == u32::MAX {
            return Some(None);
        }
        Some(Some(String::from_utf8(self.take(n as usize)?.to_vec()).ok()?))
    }
}

fn put_text(w: &mut W, t: &PluginText) {
    let flags = u8::from(t.ok)
        | u8::from(t.complete) << 1
        | u8::from(t.localized) << 2
        | u8::from(t.light) << 3
        | u8::from(t.master) << 4
        | u8::from(t.has_names) << 5;
    w.u8(flags);
    w.u32(t.records);
    w.u16(t.masters.len().min(u16::MAX as usize) as u16);
    for m in t.masters.iter().take(u16::MAX as usize) {
        w.str(m);
    }
    w.u16(t.by_type.len().min(u16::MAX as usize) as u16);
    for b in t.by_type.iter().take(u16::MAX as usize) {
        w.0.extend_from_slice(&b.ty);
        w.u32(b.cyr);
        w.u32(b.lat);
    }
    w.u8(t.examples.len().min(255) as u8);
    for (ty, s) in t.examples.iter().take(255) {
        w.0.extend_from_slice(ty);
        w.str(s);
    }
    w.u32(t.ids_used);
    w.u32(t.ids_missing);
    w.u32(t.missing_visible);
    w.u32(t.names.len() as u32);
    for n in &t.names {
        w.u16(n.master);
        w.u32(n.id);
        w.0.extend_from_slice(&n.ty);
        w.u8(n.code);
        w.opt_long_str(n.text.as_deref());
    }
}

fn get_text(r: &mut R<'_>) -> Option<PluginText> {
    let flags = r.u8()?;
    let mut t = PluginText {
        ok: flags & 1 != 0,
        complete: flags & 2 != 0,
        localized: flags & 4 != 0,
        light: flags & 8 != 0,
        master: flags & 16 != 0,
        has_names: flags & 32 != 0,
        records: r.u32()?,
        ..PluginText::default()
    };
    for _ in 0..r.u16()? {
        t.masters.push(r.str()?);
    }
    for _ in 0..r.u16()? {
        t.by_type.push(TypeText { ty: r.ty()?, cyr: r.u32()?, lat: r.u32()? });
    }
    for _ in 0..r.u8()? {
        let ty = r.ty()?;
        t.examples.push((ty, r.str()?));
    }
    t.ids_used = r.u32()?;
    t.ids_missing = r.u32()?;
    t.missing_visible = r.u32()?;
    let n = r.u32()? as usize;
    // Each name takes at least 15 bytes: a count beyond the data is damage.
    if n > r.d.len().saturating_sub(r.at) / 15 {
        return None;
    }
    t.names.reserve(n);
    for _ in 0..n {
        t.names.push(NameRec {
            master: r.u16()?,
            id: r.u32()?,
            ty: r.ty()?,
            code: r.u8()?,
            text: r.opt_long_str()?.map(String::into_boxed_str),
        });
    }
    Some(t)
}

/// Encodes cache entries.
pub fn encode<'a>(entries: impl IntoIterator<Item = (&'a CacheKey, &'a PluginText)>) -> Vec<u8> {
    let mut w = W(Vec::with_capacity(1 << 20));
    w.0.extend_from_slice(MAGIC);
    w.u32(VERSION);
    let count_at = w.0.len();
    w.u32(0);
    let mut n = 0u32;
    for (k, t) in entries {
        w.str(&k.path);
        w.u64(k.size);
        w.u64(k.mtime_ms as u64);
        w.u64(k.stamp);
        put_text(&mut w, t);
        n += 1;
    }
    w.0[count_at..count_at + 4].copy_from_slice(&n.to_le_bytes());
    w.0
}

/// Decodes cache entries; empty for another version or a damaged file (entries before the damage
/// are kept).
pub fn decode(data: &[u8]) -> Vec<(CacheKey, PluginText)> {
    let mut out = Vec::new();
    if data.get(0..4) != Some(MAGIC) {
        return out;
    }
    let mut r = R { d: data, at: 4 };
    if r.u32() != Some(VERSION) {
        return out;
    }
    let Some(n) = r.u32() else { return out };
    for _ in 0..n {
        let entry = (|| {
            let key = CacheKey { path: r.str()?, size: r.u64()?, mtime_ms: r.u64()? as i64, stamp: r.u64()? };
            Some((key, get_text(&mut r)?))
        })();
        match entry {
            Some(e) => out.push(e),
            None => break,
        }
    }
    out
}
