//! Full reader (and ReSaver-exact cleaner) of Skyrim SE/AE saves: `.ess`, header version 12.
//!
//! The format is ported from ReSaver (FallrimTools by Mark Fairchild, Apache-2.0,
//! `resaver.ess.*` and `resaver.ess.papyrus.*`), read field by field in the same order:
//!
//! * header ([`Header`]): `TESV_SAVEGAME`, header size, version, save number, player name,
//!   level, location, game date, race, sex, XP, FILETIME, screenshot size and, for SE,
//!   the compression type (0 none, 1 zlib, 2 LZ4);
//! * the screenshot (4 bytes per pixel in SE, RGBA);
//! * for compressed saves `u32 uncompressed`, `u32 compressed` and the compressed body;
//! * the body: form version, the plugin lists (full + light), the file location table, global
//!   data tables 1 and 2, the change forms, global data table 3 (type 1001 = Papyrus), the
//!   form id array, the visited worldspaces and a trailing block.
//!
//! The Papyrus section ([`Papyrus`]) is parsed completely enough to count and to rewrite:
//! string table, script definitions, script instances, references, arrays, active scripts
//! (threads) with every stack frame and opcode, function messages, suspended stacks 1/2,
//! unknown ids and queued unbinds. Everything keeps its byte span in the body, so the writer
//! ([`clean`]) re-emits the file exactly the way ReSaver's `ESS.writeESS` does.
//!
//! Reading never writes. LE saves (version 7–9) get their header and screenshot only.

pub mod facts;
#[doc(hidden)]
pub mod fixture;
pub mod level;
pub mod lz4;
mod papyrus;
#[cfg(test)]
mod real;
#[cfg(test)]
mod tests;
mod write;

use std::fmt;
use std::io::Read;
use std::path::Path;

pub use facts::{FACTS_VERSION, RunningFacts, SaveFacts, ScriptFacts, ThreadGroupFacts, script_key};
pub use papyrus::{
    ArrayElem, FnMessage, Frame, Instance, MsgRef, NATIVE_SCRIPTS, Papyrus, RefElem, ScriptDef,
    Stack, Thread,
};
pub use write::{CleanError, CleanSpec, Cleaned, Selection, clean, select};

/// The magic at the start of every Skyrim save.
pub const MAGIC: &[u8] = b"TESV_SAVEGAME";

/// Where and why reading failed (`offset` = in the body for body errors, else in the file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EssError {
    pub offset: usize,
    pub msg: String,
}

impl fmt::Display for EssError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (смещение {})", self.msg, self.offset)
    }
}

impl std::error::Error for EssError {}

pub type EssResult<T> = Result<T, EssError>;

pub(crate) fn err<T>(offset: usize, msg: impl Into<String>) -> EssResult<T> {
    Err(EssError {
        offset,
        msg: msg.into(),
    })
}

/// A little-endian reader over a byte slice.
#[derive(Clone)]
pub(crate) struct Cur<'a> {
    pub d: &'a [u8],
    pub p: usize,
}

impl<'a> Cur<'a> {
    pub fn new(d: &'a [u8], p: usize) -> Cur<'a> {
        Cur { d, p }
    }
    #[inline]
    pub fn take(&mut self, n: usize) -> EssResult<&'a [u8]> {
        match self.p.checked_add(n) {
            Some(end) if end <= self.d.len() => {
                let s = &self.d[self.p..end];
                self.p = end;
                Ok(s)
            }
            _ => err(self.p, format!("данные обрываются (нужно ещё {n} байт)")),
        }
    }
    #[inline]
    pub fn skip(&mut self, n: usize) -> EssResult<()> {
        self.take(n).map(|_| ())
    }
    #[inline]
    pub fn u8(&mut self) -> EssResult<u8> {
        Ok(self.take(1)?[0])
    }
    #[inline]
    pub fn u16(&mut self) -> EssResult<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    #[inline]
    pub fn u32(&mut self) -> EssResult<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    #[inline]
    pub fn i32(&mut self) -> EssResult<i32> {
        Ok(self.u32()? as i32)
    }
    #[inline]
    pub fn u64(&mut self) -> EssResult<u64> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes(b.try_into().unwrap_or([0; 8])))
    }
    /// `u16` length + bytes.
    pub fn wstring(&mut self) -> EssResult<&'a [u8]> {
        let n = self.u16()? as usize;
        self.take(n)
    }
}

/// Body compression of an SE save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Compression {
    None,
    Zlib,
    Lz4,
}

/// The save header.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub version: u32,
    pub save_number: u32,
    pub character: String,
    pub level: u32,
    pub location: String,
    /// In-game date text (`001.41.00` or a localized line).
    pub game_date: String,
    pub race: String,
    pub sex: u16,
    /// The player's XP towards the next level (a copy of `PlayerSkills.xp`, see [`level`]).
    pub cur_xp: f32,
    /// The XP the next level needs (a copy of `PlayerSkills` threshold).
    pub lvl_xp: f32,
    /// File offset of `cur_xp` (`lvl_xp` follows it).
    pub xp_offset: usize,
    /// Windows FILETIME of the save.
    pub filetime: u64,
    pub shot_width: u32,
    pub shot_height: u32,
    /// Bytes per screenshot pixel: 4 in SE (RGBA), 3 in LE (RGB).
    pub shot_bpp: u32,
    pub compression: Compression,
    /// End of the screenshot = start of the body (or of the two compression lengths).
    pub head_len: usize,
}

impl Header {
    /// File offset of the screenshot.
    pub fn shot_offset(&self) -> usize {
        self.head_len - self.shot_len()
    }
    /// Screenshot bytes.
    pub fn shot_len(&self) -> usize {
        self.shot_bpp as usize * self.shot_width as usize * self.shot_height as usize
    }
    /// The save time as Unix milliseconds.
    pub fn saved_ms(&self) -> Option<i64> {
        const EPOCH_DIFF_MS: i64 = 11_644_473_600_000;
        (self.filetime != 0).then(|| (self.filetime / 10_000) as i64 - EPOCH_DIFF_MS)
    }
    /// An SE/AE save (the body is readable).
    pub fn is_se(&self) -> bool {
        self.version >= 12
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_end_matches('\0').to_string()
}

/// Parses the header (ReSaver `Header`). `data` must hold at least the header fields; the
/// screenshot need not be there.
pub fn parse_header(data: &[u8]) -> EssResult<Header> {
    if !data.starts_with(MAGIC) {
        return err(0, "это не сейв Skyrim (нет TESV_SAVEGAME)");
    }
    let mut c = Cur::new(data, MAGIC.len());
    let header_size = c.u32()? as usize;
    if header_size >= 256 {
        return err(c.p - 4, format!("неверный размер заголовка {header_size}"));
    }
    let fields_start = c.p;
    let version = c.u32()?;
    let se = match version {
        0..=9 => false,
        12.. => true,
        v => return err(fields_start, format!("неизвестная версия сейва {v}")),
    };
    let save_number = c.u32()?;
    let character = text(c.wstring()?);
    let level = c.u32()?;
    let location = text(c.wstring()?);
    let game_date = text(c.wstring()?);
    let race = text(c.wstring()?);
    let sex = c.u16()?;
    let xp_offset = c.p;
    let cur_xp = f32::from_le_bytes(c.take(4)?.try_into().unwrap_or([0; 4]));
    let lvl_xp = f32::from_le_bytes(c.take(4)?.try_into().unwrap_or([0; 4]));
    let filetime = c.u64()?;
    let shot_width = c.u32()?;
    let shot_height = c.u32()?;
    let compression = if se {
        match c.u16()? {
            0 => Compression::None,
            1 => Compression::Zlib,
            2 => Compression::Lz4,
            n => return err(c.p - 2, format!("неизвестное сжатие {n}")),
        }
    } else {
        Compression::None
    };
    if c.p - fields_start != header_size {
        return err(
            fields_start,
            format!(
                "размер заголовка {header_size}, а прочитано {}",
                c.p - fields_start
            ),
        );
    }
    let shot_bpp = if se { 4 } else { 3 };
    let shot = shot_bpp as usize * shot_width as usize * shot_height as usize;
    Ok(Header {
        version,
        save_number,
        character,
        level,
        location,
        game_date,
        race,
        sex,
        cur_xp,
        lvl_xp,
        xp_offset,
        filetime,
        shot_width,
        shot_height,
        shot_bpp,
        compression,
        head_len: c.p + shot,
    })
}

/// The header and the raw screenshot of a save (reads only those bytes).
pub fn read_header_and_shot(path: &Path) -> EssResult<(Header, Vec<u8>)> {
    let f = std::fs::File::open(path).map_err(|e| EssError {
        offset: 0,
        msg: format!("не открывается: {e}"),
    })?;
    let mut f = std::io::BufReader::new(f);
    let mut head = vec![0u8; 512];
    let mut got = 0;
    while got < head.len() {
        match f.read(&mut head[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) => return err(got, format!("не читается: {e}")),
        }
    }
    head.truncate(got);
    let h = parse_header(&head)?;
    let shot_len = h.shot_len();
    if shot_len > 64 * 1024 * 1024 {
        return err(h.shot_offset(), "слишком большой снимок экрана");
    }
    let mut shot = Vec::with_capacity(shot_len);
    let off = h.shot_offset();
    if off < head.len() {
        shot.extend_from_slice(&head[off..head.len().min(off + shot_len)]);
    }
    let rest = shot_len - shot.len();
    (&mut f)
        .take(rest as u64)
        .read_to_end(&mut shot)
        .map_err(|e| EssError {
            offset: off,
            msg: format!("снимок не читается: {e}"),
        })?;
    if shot.len() != shot_len {
        return err(off, "снимок экрана обрывается");
    }
    Ok((h, shot))
}

/// A downscaled RGB thumbnail (box filter) of a screenshot: `(rgb, width, height)`, at most
/// `max_w` wide. `None` for an empty screenshot.
pub fn thumbnail(h: &Header, shot: &[u8], max_w: u32) -> Option<(Vec<u8>, u32, u32)> {
    let (w, ht, bpp) = (h.shot_width as usize, h.shot_height as usize, h.shot_bpp as usize);
    if w == 0 || ht == 0 || shot.len() < w * ht * bpp {
        return None;
    }
    let tw = (max_w as usize).min(w).max(1);
    let th = ((ht * tw) / w).max(1);
    let mut out = vec![0u8; tw * th * 3];
    for ty in 0..th {
        let y0 = ty * ht / th;
        let y1 = ((ty + 1) * ht / th).max(y0 + 1);
        for tx in 0..tw {
            let x0 = tx * w / tw;
            let x1 = ((tx + 1) * w / tw).max(x0 + 1);
            let mut sum = [0u32; 3];
            let mut n = 0u32;
            for y in y0..y1 {
                let row = y * w;
                for x in x0..x1 {
                    let i = (row + x) * bpp;
                    sum[0] += shot[i] as u32;
                    sum[1] += shot[i + 1] as u32;
                    sum[2] += shot[i + 2] as u32;
                    n += 1;
                }
            }
            let o = (ty * tw + tx) * 3;
            for k in 0..3 {
                out[o + k] = (sum[k] / n.max(1)) as u8;
            }
        }
    }
    Some((out, tw as u32, th as u32))
}

/// A global data block: `u32 type`, `u32 length`, data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    pub kind: u32,
    /// Body offset of the type field.
    pub start: usize,
    /// Data length (without the 8 bytes of type and length).
    pub len: usize,
}

impl Block {
    pub fn data_start(&self) -> usize {
        self.start + 8
    }
    pub fn end(&self) -> usize {
        self.start + 8 + self.len
    }
}

/// Where the body's parts are (body offsets).
#[derive(Debug, Clone)]
pub struct Layout {
    /// The plugin info (from its `u32` size field).
    pub plugins: (usize, usize),
    /// The 100-byte file location table.
    pub flt: usize,
    pub table1: Vec<Block>,
    pub table2: Vec<Block>,
    /// The change forms.
    pub change_forms: (usize, usize),
    pub change_form_count: u32,
    pub table3: Vec<Block>,
    /// Form id array, visited worldspaces and the trailing block: `[tail, body.len())`.
    pub tail: usize,
    pub form_ids: u32,
    pub visited_worldspaces: u32,
}

/// A parsed save.
pub struct Ess {
    pub header: Header,
    /// File bytes before the body: header + screenshot.
    pub head: Vec<u8>,
    /// The (uncompressed) body.
    pub body: Vec<u8>,
    /// Size of the file on disk.
    pub file_len: usize,
    pub form_version: u8,
    pub plugins: Vec<String>,
    pub light_plugins: Vec<String>,
    pub layout: Layout,
    /// The Papyrus section, or why it could not be read.
    pub papyrus: EssResult<Papyrus>,
}

impl fmt::Debug for Ess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ess")
            .field("header", &self.header)
            .field("body", &self.body.len())
            .field("plugins", &self.plugins.len())
            .field("light_plugins", &self.light_plugins.len())
            .finish()
    }
}

impl Ess {
    /// Reads and parses a save file (read only).
    pub fn read(path: &Path) -> EssResult<Ess> {
        let data = std::fs::read(path).map_err(|e| EssError {
            offset: 0,
            msg: format!("не читается: {e}"),
        })?;
        Ess::parse(data)
    }

    /// Parses a whole save (consumes the bytes).
    pub fn parse(mut data: Vec<u8>) -> EssResult<Ess> {
        let header = parse_header(&data)?;
        if !header.is_se() {
            return err(
                0,
                "сейв Skyrim LE (версия заголовка до 9): разбирается только заголовок",
            );
        }
        if data.len() < header.head_len {
            return err(data.len(), "файл обрывается в снимке экрана");
        }
        let file_len = data.len();
        let mut body = data.split_off(header.head_len);
        let head = data;
        match header.compression {
            Compression::None => {}
            c => {
                let mut cc = Cur::new(&body, 0);
                let un = cc.u32()? as usize;
                let comp = cc.u32()? as usize;
                if un > 0x7fff_ffff || comp > 0x7fff_ffff {
                    return err(
                        header.head_len,
                        "ошибка сжатия (размеры отрицательные; uiCompression?)",
                    );
                }
                let src = &body[8..];
                if src.len() > comp {
                    return err(header.head_len + 8, "часть данных не сжата");
                }
                let out = match c {
                    Compression::Lz4 => lz4::decompress(src, un).map_err(|m| EssError {
                        offset: header.head_len + 8,
                        msg: format!("LZ4: {m}"),
                    })?,
                    _ => {
                        let mut out = Vec::with_capacity(un);
                        flate2::read::ZlibDecoder::new(src)
                            .take(un as u64)
                            .read_to_end(&mut out)
                            .map_err(|e| EssError {
                                offset: header.head_len + 8,
                                msg: format!("zlib: {e}"),
                            })?;
                        if out.len() != un {
                            return err(header.head_len + 8, "zlib: данные обрываются");
                        }
                        out
                    }
                };
                body = out;
            }
        }
        Ess::parse_body(header, head, body, file_len)
    }

    fn parse_body(header: Header, head: Vec<u8>, body: Vec<u8>, file_len: usize) -> EssResult<Ess> {
        let hl = header.head_len;
        let mut c = Cur::new(&body, 0);
        let form_version = c.u8()?;
        if form_version < 77 {
            return err(0, format!("неверная версия формата {form_version}"));
        }
        // Plugin info (ReSaver PluginInfo).
        let p0 = c.p;
        let info_size = c.u32()? as usize;
        let full = c.u8()? as usize;
        let mut plugins = Vec::with_capacity(full);
        for _ in 0..full {
            plugins.push(text(c.wstring()?));
        }
        let mut light_plugins = Vec::new();
        if form_version >= 78 {
            let n = c.u16()? as i16;
            if !(0..4096).contains(&n) {
                return err(c.p - 2, format!("неверное число лёгких плагинов {n}"));
            }
            for _ in 0..n {
                light_plugins.push(text(c.wstring()?));
            }
        }
        if info_size + 4 != c.p - p0 {
            return err(
                p0,
                format!(
                    "размер списка плагинов {info_size}, а прочитано {}",
                    c.p - p0 - 4
                ),
            );
        }
        if full < 1 {
            return err(p0, "в сейве нет плагинов (переполнение списка?)");
        }
        let plugins_span = (p0, c.p);
        // File location table (ReSaver FileLocationTable).
        let flt = c.p;
        let form_id_array_off = c.u32()? as usize;
        let _unknown_table3_off = c.u32()?;
        let table1_off = c.u32()? as usize;
        let table2_off = c.u32()? as usize;
        let change_forms_off = c.u32()? as usize;
        let table3_off = c.u32()? as usize;
        let t1n = c.u32()?;
        let t2n = c.u32()?;
        let t3n = c.u32()?.wrapping_add(1);
        let cfn = c.u32()?;
        c.skip(60)?;
        let at = |name: &str, off: usize, pos: usize| -> EssResult<()> {
            if off != hl + pos {
                return err(
                    flt,
                    format!("таблица смещений: {name} = {off}, а ожидалось {}", hl + pos),
                );
            }
            Ok(())
        };
        at("table1", table1_off, c.p)?;
        let blocks = |c: &mut Cur, n: u32, lo: u32, hi: u32, name: &str| -> EssResult<Vec<Block>> {
            if n > 10_000 {
                return err(flt, format!("{name}: неверное число блоков {n}"));
            }
            let mut v = Vec::with_capacity(n as usize);
            for _ in 0..n {
                let start = c.p;
                let kind = c.u32()?;
                let len = c.u32()? as usize;
                if kind < lo || kind > hi {
                    return err(start, format!("{name}: неверный тип блока {kind}"));
                }
                c.skip(len)?;
                v.push(Block { kind, start, len });
            }
            Ok(v)
        };
        let table1 = blocks(&mut c, t1n, 0, 100, "таблица 1")?;
        // ReSaver seeks only to table 1 and to the form id array; the other offsets are
        // recomputed when it writes (FileLocationTable.rebuild).
        let _ = (table2_off, change_forms_off, table3_off);
        let table2 = blocks(&mut c, t2n, 100, 1000, "таблица 2")?;
        let cf0 = c.p;
        for i in 0..cfn {
            let start = c.p;
            c.skip(3 + 4)?;
            let tf = c.u8()?;
            c.skip(1)?;
            let len1 = match tf >> 6 {
                0 => {
                    let a = c.u8()? as usize;
                    c.skip(1)?;
                    a
                }
                1 => {
                    let a = c.u16()? as usize;
                    c.skip(2)?;
                    a
                }
                2 => {
                    let a = c.i32()?;
                    let b = c.i32()?;
                    if a < 0 || b < 0 {
                        return err(start, format!("форма изменений {i}: неверный размер"));
                    }
                    a as usize
                }
                _ => return err(start, format!("форма изменений {i}: неверный тип {tf}")),
            };
            c.skip(len1)?;
        }
        let change_forms = (cf0, c.p);
        let table3 = blocks(&mut c, t3n, 1000, 1100, "таблица 3")?;
        at("formIDArray", form_id_array_off, c.p)?;
        let tail = c.p;
        let form_ids = c.u32()?;
        c.skip(4 * form_ids as usize)?;
        let visited_worldspaces = c.u32()?;
        c.skip(4 * visited_worldspaces as usize)?;
        let layout = Layout {
            plugins: plugins_span,
            flt,
            table1,
            table2,
            change_forms,
            change_form_count: cfn,
            table3,
            tail,
            form_ids,
            visited_worldspaces,
        };
        let papyrus = match layout.table3.iter().find(|b| b.kind == 1001) {
            Some(b) => papyrus::parse(&body, b.data_start(), b.len),
            None => err(tail, "раздела Papyrus нет"),
        };
        Ok(Ess {
            header,
            head,
            body,
            file_len,
            form_version,
            plugins,
            light_plugins,
            layout,
            papyrus,
        })
    }

    /// Papyrus string `i` (lossy UTF-8).
    pub fn string(&self, i: u32) -> std::borrow::Cow<'_, str> {
        match &self.papyrus {
            Ok(p) => p.string(&self.body, i),
            Err(_) => std::borrow::Cow::Borrowed(""),
        }
    }
}
