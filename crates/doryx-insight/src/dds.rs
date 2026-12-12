//! DDS textures for previews («Конфликты наглядно»): the header (legacy and DX10, cube maps,
//! arrays), the byte range of each mip level, and decoding of ONE level to RGBA8 — only the
//! slice of the level that is needed is read, so a 341 MiB 16K map costs about 1 MiB for a
//! 1024-px preview. Block formats are decoded by `image_dds` (pure Rust `bcdec_rs`), in
//! parallel strips; a few legacy uncompressed formats are mapped here.
//!
//! Views ([`View`]) are computed here too, so the UI only shows pictures: colour, colour with
//! alpha, one channel, alpha, and «рельеф» (a normal map lit from the top left). Cube maps are
//! laid out as a 4×3 cross.

use std::io::{Read, Seek, SeekFrom};

use image_dds::{ImageFormat, Surface};
use rayon::prelude::*;

/// Bytes of the legacy header (magic included).
pub const HEADER_LEN: usize = 128;
/// Bytes of the header with the DX10 extension.
pub const HEADER_DX10_LEN: usize = 148;
/// At most this many pixels are decoded at once; a bigger level without smaller copies is
/// sampled block by block (a coarse preview).
pub const MAX_DECODE_PIXELS: u64 = 64 << 20;
/// Largest side of a preview.
pub const MAX_SIZE: u32 = 4096;
/// At most this many bytes of one level are read at once; a bigger level is sampled.
pub const MAX_READ_BYTES: u64 = 256 << 20;
/// Array elements accepted (D3D11 allows 2048).
pub const MAX_ARRAY: u32 = 2048;

/// Pixel formats DXMod knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc4S,
    Bc5,
    Bc5S,
    Bc6hU,
    Bc6hS,
    Bc7,
    Bgra8,
    Bgrx8,
    Rgba8,
    Rgbx8,
    Bgr8,
    Bgr565,
    Bgra4,
    Bgr5a1,
    L8,
    A8,
    A8L8,
    R8,
    Rg8,
    Rgba16F,
    Rgba16,
    Rgba32F,
    /// Not decodable here (the name for the UI).
    Unsupported,
}

impl Format {
    /// Block size in bytes (4×4 blocks) or bytes per pixel.
    fn unit_bytes(self) -> usize {
        use Format::*;
        match self {
            Bc1 | Bc4 | Bc4S => 8,
            Bc2 | Bc3 | Bc5 | Bc5S | Bc6hU | Bc6hS | Bc7 => 16,
            Bgra8 | Bgrx8 | Rgba8 | Rgbx8 => 4,
            Bgr8 => 3,
            Bgr565 | Bgra4 | Bgr5a1 | A8L8 | Rg8 => 2,
            L8 | A8 | R8 => 1,
            Rgba16F | Rgba16 => 8,
            Rgba32F => 16,
            Unsupported => 0,
        }
    }

    /// 4×4 block compressed.
    pub fn is_block(self) -> bool {
        use Format::*;
        matches!(self, Bc1 | Bc2 | Bc3 | Bc4 | Bc4S | Bc5 | Bc5S | Bc6hU | Bc6hS | Bc7)
    }

    /// Short name: "BC7", "B8G8R8A8", …
    pub fn name(self) -> &'static str {
        use Format::*;
        match self {
            Bc1 => "BC1",
            Bc2 => "BC2",
            Bc3 => "BC3",
            Bc4 | Bc4S => "BC4",
            Bc5 | Bc5S => "BC5",
            Bc6hU | Bc6hS => "BC6H",
            Bc7 => "BC7",
            Bgra8 => "B8G8R8A8",
            Bgrx8 => "B8G8R8X8",
            Rgba8 => "R8G8B8A8",
            Rgbx8 => "R8G8B8X8",
            Bgr8 => "B8G8R8",
            Bgr565 => "B5G6R5",
            Bgra4 => "B4G4R4A4",
            Bgr5a1 => "B5G5R5A1",
            L8 => "L8",
            A8 => "A8",
            A8L8 => "A8L8",
            R8 => "R8",
            Rg8 => "R8G8",
            Rgba16F => "R16G16B16A16F",
            Rgba16 => "R16G16B16A16",
            Rgba32F => "R32G32B32A32F",
            Unsupported => "?",
        }
    }

    /// Russian description for the UI.
    pub fn label(self) -> &'static str {
        use Format::*;
        match self {
            Bc1 => "BC1 (DXT1) — сжатая, без плавной прозрачности",
            Bc2 => "BC2 (DXT3) — сжатая, с резкой прозрачностью",
            Bc3 => "BC3 (DXT5) — сжатая, с альфой",
            Bc4 | Bc4S => "BC4 — сжатая, один канал",
            Bc5 | Bc5S => "BC5 — сжатая, два канала (карта нормалей)",
            Bc6hU | Bc6hS => "BC6H — сжатая, HDR",
            Bc7 => "BC7 — сжатая, с альфой",
            Bgra8 | Rgba8 => "без сжатия, с альфой",
            Bgrx8 | Rgbx8 | Bgr8 | Bgr565 => "без сжатия, без альфы",
            Bgra4 | Bgr5a1 => "без сжатия, 16 бит с альфой",
            L8 | R8 => "без сжатия, оттенки серого",
            A8 => "без сжатия, только альфа",
            A8L8 => "без сжатия, серый с альфой",
            Rg8 => "без сжатия, два канала",
            Rgba16F | Rgba32F => "без сжатия, HDR",
            Rgba16 => "без сжатия, 16 бит на канал",
            Unsupported => "формат не поддерживается",
        }
    }

    fn image_dds(self, srgb: bool) -> Option<ImageFormat> {
        use Format::*;
        Some(match (self, srgb) {
            (Bc1, false) => ImageFormat::BC1RgbaUnorm,
            (Bc1, true) => ImageFormat::BC1RgbaUnormSrgb,
            (Bc2, false) => ImageFormat::BC2RgbaUnorm,
            (Bc2, true) => ImageFormat::BC2RgbaUnormSrgb,
            (Bc3, false) => ImageFormat::BC3RgbaUnorm,
            (Bc3, true) => ImageFormat::BC3RgbaUnormSrgb,
            (Bc4, _) => ImageFormat::BC4RUnorm,
            (Bc4S, _) => ImageFormat::BC4RSnorm,
            (Bc5, _) => ImageFormat::BC5RgUnorm,
            (Bc5S, _) => ImageFormat::BC5RgSnorm,
            (Bc6hU, _) => ImageFormat::BC6hRgbUfloat,
            (Bc6hS, _) => ImageFormat::BC6hRgbSfloat,
            (Bc7, false) => ImageFormat::BC7RgbaUnorm,
            (Bc7, true) => ImageFormat::BC7RgbaUnormSrgb,
            (Bgra8, _) => ImageFormat::Bgra8Unorm,
            (Rgba8, _) => ImageFormat::Rgba8Unorm,
            (Bgr8, _) => ImageFormat::Bgr8Unorm,
            (Bgra4, _) => ImageFormat::Bgra4Unorm,
            (Bgr5a1, _) => ImageFormat::Bgr5A1Unorm,
            (R8, _) => ImageFormat::R8Unorm,
            (Rg8, _) => ImageFormat::Rg8Unorm,
            (Rgba16F, _) => ImageFormat::Rgba16Float,
            (Rgba16, _) => ImageFormat::Rgba16Unorm,
            (Rgba32F, _) => ImageFormat::Rgba32Float,
            _ => return None,
        })
    }
}

/// A parsed DDS header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DdsHeader {
    pub width: u32,
    pub height: u32,
    /// Volume depth (1 for 2D textures).
    pub depth: u32,
    pub mips: u32,
    /// Images stored: 6 per cube, times the array size.
    pub layers: u32,
    pub cubemap: bool,
    pub format: Format,
    /// The name when [`Format::Unsupported`] (e.g. "FourCC 113").
    pub format_name: String,
    pub srgb: bool,
    /// Where the data starts (128 or 148).
    pub data_offset: u64,
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn height_of(d: &[u8]) -> u32 {
    u32_at(d, 12)
}

fn width_of(d: &[u8]) -> u32 {
    u32_at(d, 16)
}

fn dxgi_format(code: u32) -> (Format, bool) {
    use Format::*;
    match code {
        71 => (Bc1, false),
        72 => (Bc1, true),
        74 => (Bc2, false),
        75 => (Bc2, true),
        77 => (Bc3, false),
        78 => (Bc3, true),
        80 => (Bc4, false),
        81 => (Bc4S, false),
        83 => (Bc5, false),
        84 => (Bc5S, false),
        95 => (Bc6hU, false),
        96 => (Bc6hS, false),
        98 => (Bc7, false),
        99 => (Bc7, true),
        28 => (Rgba8, false),
        29 => (Rgba8, true),
        87 => (Bgra8, false),
        91 => (Bgra8, true),
        88 => (Bgrx8, false),
        93 => (Bgrx8, true),
        61 => (R8, false),
        65 => (A8, false),
        49 => (Rg8, false),
        10 => (Rgba16F, false),
        11 => (Rgba16, false),
        2 => (Rgba32F, false),
        85 => (Bgr565, false),
        86 => (Bgr5a1, false),
        115 => (Bgra4, false),
        _ => (Unsupported, false),
    }
}

impl DdsHeader {
    /// Parses the first 148 bytes (or the whole file when shorter).
    pub fn parse(d: &[u8]) -> Result<DdsHeader, String> {
        if d.len() < HEADER_LEN || &d[0..4] != b"DDS " || u32_at(d, 4) != 124 {
            return Err("это не DDS (нет заголовка)".into());
        }
        let height = u32_at(d, 12);
        let width = u32_at(d, 16);
        let depth_raw = u32_at(d, 24);
        // A corrupt count must never drive the loops below: at most one level per halving.
        let longest = width_of(d).max(height_of(d)).max(1);
        let mips = u32_at(d, 28).clamp(1, 32 - longest.leading_zeros());
        let pf_flags = u32_at(d, 80);
        let fourcc = &d[84..88];
        let bits = u32_at(d, 88);
        let (rm, gm, bm, am) = (u32_at(d, 92), u32_at(d, 96), u32_at(d, 100), u32_at(d, 104));
        let caps2 = u32_at(d, 112);
        let mut cubemap = caps2 & 0x200 != 0;
        let volume = caps2 & 0x20_0000 != 0;
        let mut array = 1u32;
        let mut data_offset = HEADER_LEN as u64;
        let mut srgb = false;
        let mut name = String::new();
        let format = if pf_flags & 0x4 != 0 {
            match fourcc {
                b"DXT1" => Format::Bc1,
                b"DXT2" | b"DXT3" => Format::Bc2,
                b"DXT4" | b"DXT5" => Format::Bc3,
                b"ATI1" | b"BC4U" => Format::Bc4,
                b"BC4S" => Format::Bc4S,
                b"ATI2" | b"BC5U" => Format::Bc5,
                b"BC5S" => Format::Bc5S,
                b"DX10" => {
                    if d.len() < HEADER_DX10_LEN {
                        return Err("заголовок DX10 обрывается".into());
                    }
                    data_offset = HEADER_DX10_LEN as u64;
                    let code = u32_at(d, 128);
                    if u32_at(d, 136) & 0x4 != 0 {
                        cubemap = true;
                    }
                    array = u32_at(d, 140).max(1);
                    if array > MAX_ARRAY {
                        return Err(format!("файл повреждён: {array} слоёв в заголовке"));
                    }
                    let (f, s) = dxgi_format(code);
                    srgb = s;
                    if f == Format::Unsupported {
                        name = format!("DXGI {code}");
                    }
                    f
                }
                _ => {
                    let code = u32::from_le_bytes([fourcc[0], fourcc[1], fourcc[2], fourcc[3]]);
                    match code {
                        113 => Format::Rgba16F,
                        36 => Format::Rgba16,
                        116 => Format::Rgba32F,
                        _ => {
                            name = if fourcc.iter().all(|c| c.is_ascii_alphanumeric()) {
                                format!("FourCC {}", String::from_utf8_lossy(fourcc))
                            } else {
                                format!("FourCC {code}")
                            };
                            Format::Unsupported
                        }
                    }
                }
            }
        } else if pf_flags & 0x40 != 0 {
            match (bits, rm, gm, bm, am) {
                (32, 0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000) => Format::Bgra8,
                (32, 0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0) => Format::Bgrx8,
                (32, 0x0000_00ff, 0x0000_ff00, 0x00ff_0000, 0xff00_0000) => Format::Rgba8,
                (32, 0x0000_00ff, 0x0000_ff00, 0x00ff_0000, 0) => Format::Rgbx8,
                (24, 0x00ff_0000, 0x0000_ff00, 0x0000_00ff, _) => Format::Bgr8,
                (16, 0xf800, 0x07e0, 0x001f, _) => Format::Bgr565,
                (16, 0x0f00, 0x00f0, 0x000f, 0xf000) => Format::Bgra4,
                (16, 0x7c00, 0x03e0, 0x001f, 0x8000) => Format::Bgr5a1,
                _ => {
                    name = format!("RGB {bits} бит");
                    Format::Unsupported
                }
            }
        } else if pf_flags & 0x2_0000 != 0 {
            match (bits, pf_flags & 0x1 != 0) {
                (8, false) => Format::L8,
                (16, true) => Format::A8L8,
                _ => {
                    name = format!("L{bits}");
                    Format::Unsupported
                }
            }
        } else if pf_flags & 0x2 != 0 && bits == 8 {
            Format::A8
        } else {
            name = format!("неизвестный ({bits} бит)");
            Format::Unsupported
        };
        if name.is_empty() {
            name = format.name().to_string();
        }
        let depth = if volume { depth_raw.max(1) } else { 1 };
        Ok(DdsHeader {
            width,
            height,
            depth,
            mips,
            layers: if cubemap { 6 * array } else { array },
            cubemap,
            format,
            format_name: name,
            srgb,
            data_offset,
        })
    }

    /// Size of one mip level (4×4 blocks or pixels). Saturating: a corrupt header yields a huge
    /// size (and "file too short"), never an overflow.
    pub fn level_size(&self, mip: u32) -> u64 {
        let (w, h) = self.mip_dims(mip);
        let unit = self.format.unit_bytes() as u64;
        let (cols, rows) = if self.format.is_block() {
            (w.div_ceil(4) as u64, h.div_ceil(4) as u64)
        } else {
            (w as u64, h as u64)
        };
        cols.saturating_mul(rows).saturating_mul(unit)
    }

    /// Width and height of a mip level.
    pub fn mip_dims(&self, mip: u32) -> (u32, u32) {
        (
            self.width.checked_shr(mip).unwrap_or(0).max(1),
            self.height.checked_shr(mip).unwrap_or(0).max(1),
        )
    }

    /// Bytes of one layer's whole mip chain.
    pub fn chain_size(&self) -> u64 {
        (0..self.mips.min(32)).fold(0u64, |a, m| a.saturating_add(self.level_size(m)))
    }

    /// Byte range `(offset, len)` of a level of a layer (cube face / array element).
    pub fn level_range(&self, layer: u32, mip: u32) -> (u64, u64) {
        let before = (0..mip.min(32)).fold(0u64, |a, m| a.saturating_add(self.level_size(m)));
        (
            self.data_offset
                .saturating_add((layer as u64).saturating_mul(self.chain_size()))
                .saturating_add(before),
            self.level_size(mip),
        )
    }

    /// Bytes the file must have.
    pub fn expected_len(&self) -> u64 {
        self.data_offset
            .saturating_add((self.layers as u64).saturating_mul(self.chain_size()))
    }

    /// The level to show for a preview whose longest side is `size`: the smallest one whose
    /// longest side is still at least `size` (level 0 when the texture is smaller).
    pub fn pick_mip(&self, size: u32) -> u32 {
        let mut best = 0;
        for m in 0..self.mips {
            let (w, h) = self.mip_dims(m);
            if w.max(h) >= size {
                best = m;
            } else {
                break;
            }
        }
        best
    }

    /// The header describes something DXMod can draw.
    pub fn supported(&self) -> bool {
        self.format != Format::Unsupported
            && self.depth == 1
            && self.width > 0
            && self.height > 0
            && self.width <= 32768
            && self.height <= 32768
    }
}

/// What a preview shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    Rgb,
    Rgba,
    Alpha,
    R,
    G,
    B,
    Relief,
}

impl View {
    pub fn parse(s: &str) -> Option<View> {
        Some(match s {
            "rgb" => View::Rgb,
            "rgba" => View::Rgba,
            "alpha" => View::Alpha,
            "r" => View::R,
            "g" => View::G,
            "b" => View::B,
            "relief" => View::Relief,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            View::Rgb => "rgb",
            View::Rgba => "rgba",
            View::Alpha => "alpha",
            View::R => "r",
            View::G => "g",
            View::B => "b",
            View::Relief => "relief",
        }
    }
}

/// Where the DDS bytes come from: a loose file (seekable), an archive entry (forward only) or
/// memory.
pub trait DdsSource {
    /// Fills `buf` from `offset`. Archive sources only go forward.
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> std::io::Result<()>;
    /// Total unpacked length.
    fn len(&self) -> u64;
    /// Nothing to read.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A loose file.
pub struct FileSource {
    pub file: std::fs::File,
    pub len: u64,
}

impl DdsSource for FileSource {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(buf)
    }
    fn len(&self) -> u64 {
        self.len
    }
}

/// An archive entry.
pub struct EntrySource(pub crate::bsa::EntryReader);

impl DdsSource for EntrySource {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.0.skip_to(offset)?;
        self.0.read_exact(buf)
    }
    fn len(&self) -> u64 {
        self.0.unpacked_size
    }
}

impl DdsSource for &[u8] {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        let s = offset as usize;
        let src = self
            .get(s..s + buf.len())
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::UnexpectedEof))?;
        buf.copy_from_slice(src);
        Ok(())
    }
    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }
}

/// Reads and parses the header of a source: 128 bytes, plus the DX10 extension only when the
/// header announces it, so a forward-only source ends exactly where the data starts.
pub fn read_header(src: &mut dyn DdsSource) -> Result<DdsHeader, String> {
    if src.len() < HEADER_LEN as u64 {
        return Err("это не DDS (файл короче заголовка)".into());
    }
    let mut head = vec![0u8; HEADER_LEN];
    src.read_at(0, &mut head)
        .map_err(|e| format!("не удалось прочитать заголовок: {e}"))?;
    if &head[84..88] == b"DX10" && src.len() >= HEADER_DX10_LEN as u64 {
        let mut ext = [0u8; HEADER_DX10_LEN - HEADER_LEN];
        src.read_at(HEADER_LEN as u64, &mut ext)
            .map_err(|e| format!("не удалось прочитать заголовок: {e}"))?;
        head.extend_from_slice(&ext);
    }
    DdsHeader::parse(&head)
}

/// An RGBA8 picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// A decoded preview.
#[derive(Debug, Clone)]
pub struct Decoded {
    pub image: Rgba,
    /// The level shown.
    pub mip: u32,
    /// Sampled block by block (a level without smaller copies over [`MAX_DECODE_PIXELS`]).
    pub coarse: bool,
    /// The six faces of a cube map laid out as a cross.
    pub cross: bool,
}

/// Options of [`decode_preview`].
#[derive(Debug, Clone, Copy)]
pub struct DecodeOptions {
    /// Longest side wanted (clamped to 16..=[`MAX_SIZE`]).
    pub size: u32,
    pub view: View,
    /// Cube face / array layer to show alone; `None` = the cross for cube maps, layer 0 else.
    pub face: Option<u32>,
    /// Scale to exactly `size` on the longest side, up or down (compare views: both pictures
    /// in the same box). Otherwise only down.
    pub exact: bool,
}

fn decode_err(e: impl std::fmt::Display) -> String {
    format!("не удалось распаковать текстуру: {e}")
}

/// Decodes `level` bytes of `format` (`w`×`h`) to RGBA8, in parallel strips of block rows.
pub fn decode_level(format: Format, srgb: bool, w: u32, h: u32, data: &[u8]) -> Result<Rgba, String> {
    let unit = format.unit_bytes();
    let (row_bytes, rows, row_px) = if format.is_block() {
        (w.div_ceil(4) as usize * unit, h.div_ceil(4) as usize, 4u32)
    } else {
        (w as usize * unit, h as usize, 1u32)
    };
    if unit == 0 || data.len() < row_bytes * rows {
        return Err("данные текстуры короче, чем указано в заголовке".into());
    }
    // ~1 MiB of source per strip.
    let strip_rows = ((1usize << 20) / row_bytes.max(1)).clamp(1, rows.max(1));
    let strips: Vec<(usize, usize)> = (0..rows)
        .step_by(strip_rows)
        .map(|r| (r, (r + strip_rows).min(rows)))
        .collect();
    // One output buffer; each strip decodes into its own slice of it (no second copy).
    let out_row = w as usize * 4;
    let mut out = vec![0u8; out_row * h as usize];
    let mut slices: Vec<(&mut [u8], usize, usize)> = Vec::with_capacity(strips.len());
    let mut rest: &mut [u8] = &mut out;
    for &(r0, r1) in &strips {
        let y0 = r0 as u32 * row_px;
        let sh = ((r1 as u32) * row_px).min(h).saturating_sub(y0) as usize;
        let take = (sh * out_row).min(rest.len());
        let (a, b) = std::mem::take(&mut rest).split_at_mut(take);
        slices.push((a, r0, r1));
        rest = b;
    }
    slices.into_par_iter().try_for_each(|(dst, r0, r1)| {
        let sh = (dst.len() / out_row.max(1)) as u32;
        let px = decode_strip(format, srgb, w, sh, &data[r0 * row_bytes..r1 * row_bytes])?;
        if px.len() != dst.len() {
            return Err("распакованная полоса не совпала по размеру".to_string());
        }
        dst.copy_from_slice(&px);
        Ok(())
    })?;
    Ok(Rgba {
        width: w,
        height: h,
        data: out,
    })
}

fn decode_strip(format: Format, srgb: bool, w: u32, h: u32, data: &[u8]) -> Result<Vec<u8>, String> {
    if let Some(f) = format.image_dds(srgb) {
        let s = Surface {
            width: w,
            height: h,
            depth: 1,
            layers: 1,
            mipmaps: 1,
            image_format: f,
            data,
        };
        let mut out = s.decode_rgba8().map_err(decode_err)?.data;
        if format == Format::Bc5 || format == Format::Bc5S {
            // Two channels: z = √(1 − x² − y²) in blue, so the picture reads as a normal map.
            for px in out.as_chunks_mut::<4>().0 {
                let x = px[0] as f32 / 127.5 - 1.0;
                let y = px[1] as f32 / 127.5 - 1.0;
                let z = (1.0 - x * x - y * y).max(0.0).sqrt();
                px[2] = ((z + 1.0) * 127.5).round() as u8;
            }
        }
        return Ok(out);
    }
    let n = w as usize * h as usize;
    let mut out = vec![0u8; n * 4];
    for i in 0..n {
        let o = &mut out[i * 4..i * 4 + 4];
        match format {
            Format::Bgrx8 => {
                let p = &data[i * 4..i * 4 + 4];
                o.copy_from_slice(&[p[2], p[1], p[0], 255]);
            }
            Format::Rgbx8 => {
                let p = &data[i * 4..i * 4 + 4];
                o.copy_from_slice(&[p[0], p[1], p[2], 255]);
            }
            Format::Bgr565 => {
                let v = u16::from_le_bytes([data[i * 2], data[i * 2 + 1]]);
                let r = ((v >> 11) & 31) as u32;
                let g = ((v >> 5) & 63) as u32;
                let b = (v & 31) as u32;
                o.copy_from_slice(&[(r * 255 / 31) as u8, (g * 255 / 63) as u8, (b * 255 / 31) as u8, 255]);
            }
            Format::L8 => {
                let l = data[i];
                o.copy_from_slice(&[l, l, l, 255]);
            }
            Format::A8 => {
                o.copy_from_slice(&[255, 255, 255, data[i]]);
            }
            Format::A8L8 => {
                let (l, a) = (data[i * 2], data[i * 2 + 1]);
                o.copy_from_slice(&[l, l, l, a]);
            }
            _ => return Err("формат не поддерживается".into()),
        }
    }
    Ok(out)
}

/// Reads one level of one layer: all of it, or every `k`-th block row and column when `k > 1`
/// (a coarse sample). Returns the bytes and the sampled width/height.
fn read_level(
    src: &mut dyn DdsSource,
    h: &DdsHeader,
    layer: u32,
    mip: u32,
    k: u32,
) -> Result<(Vec<u8>, u32, u32), String> {
    let (off, len) = h.level_range(layer, mip);
    if off.saturating_add(len) > src.len() {
        return Err("файл короче, чем указано в заголовке — повреждён или обрезан".into());
    }
    let (w, ht) = h.mip_dims(mip);
    let read_err = |e: std::io::Error| format!("не удалось прочитать текстуру: {e}");
    if k <= 1 {
        let mut buf = vec![0u8; len as usize];
        src.read_at(off, &mut buf).map_err(read_err)?;
        return Ok((buf, w, ht));
    }
    let unit = h.format.unit_bytes();
    let (cols, rows, px) = if h.format.is_block() {
        (w.div_ceil(4) as usize, ht.div_ceil(4) as usize, 4u32)
    } else {
        (w as usize, ht as usize, 1u32)
    };
    let row_bytes = cols * unit;
    let k = k as usize;
    let out_cols = cols.div_ceil(k);
    let out_rows = rows.div_ceil(k);
    let mut out = Vec::with_capacity(out_cols * out_rows * unit);
    let mut row = vec![0u8; row_bytes];
    for r in (0..rows).step_by(k) {
        src.read_at(off + (r * row_bytes) as u64, &mut row)
            .map_err(read_err)?;
        for c in (0..cols).step_by(k) {
            out.extend_from_slice(&row[c * unit..(c + 1) * unit]);
        }
    }
    Ok((out, out_cols as u32 * px, out_rows as u32 * px))
}

/// Box-filter downscale (or nearest upscale) to `nw`×`nh`.
pub fn resize(img: &Rgba, nw: u32, nh: u32) -> Rgba {
    if img.width == nw && img.height == nh {
        return img.clone();
    }
    let (w, h) = (img.width as usize, img.height as usize);
    let (nw_, nh_) = (nw.max(1) as usize, nh.max(1) as usize);
    let mut out = vec![0u8; nw_ * nh_ * 4];
    out.par_chunks_mut(nw_ * 4).enumerate().for_each(|(y, line)| {
        let y0 = y * h / nh_;
        let y1 = ((y + 1) * h / nh_).max(y0 + 1).min(h);
        for x in 0..nw_ {
            let x0 = x * w / nw_;
            let x1 = ((x + 1) * w / nw_).max(x0 + 1).min(w);
            let mut acc = [0u32; 4];
            for yy in y0..y1 {
                let base = yy * w * 4;
                for xx in x0..x1 {
                    let p = &img.data[base + xx * 4..base + xx * 4 + 4];
                    for c in 0..4 {
                        acc[c] += p[c] as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            for c in 0..4 {
                line[x * 4 + c] = ((acc[c] + n / 2) / n) as u8;
            }
        }
    });
    Rgba {
        width: nw_ as u32,
        height: nh_ as u32,
        data: out,
    }
}

/// Target size keeping the aspect: the longest side becomes `size` (only down unless `exact`).
pub fn fit(w: u32, h: u32, size: u32, exact: bool) -> (u32, u32) {
    let long = w.max(h).max(1);
    if !exact && long <= size {
        return (w.max(1), h.max(1));
    }
    let s = size as f64 / long as f64;
    (
        ((w as f64 * s).round() as u32).max(1),
        ((h as f64 * s).round() as u32).max(1),
    )
}

/// Applies a view in place. `two_channel`: the source had no blue (BC5), already rebuilt.
pub fn apply_view(img: &mut Rgba, view: View) {
    // Light from the top left, a bit towards the viewer (tangent space, +Y up).
    let l = {
        let v = [-0.55f32, 0.55, 0.63];
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / n, v[1] / n, v[2] / n]
    };
    img.data.par_chunks_mut(4).for_each(|p| match view {
        View::Rgba => {}
        View::Rgb => p[3] = 255,
        View::Alpha => {
            let a = p[3];
            p.copy_from_slice(&[a, a, a, 255]);
        }
        View::R => {
            let c = p[0];
            p.copy_from_slice(&[c, c, c, 255]);
        }
        View::G => {
            let c = p[1];
            p.copy_from_slice(&[c, c, c, 255]);
        }
        View::B => {
            let c = p[2];
            p.copy_from_slice(&[c, c, c, 255]);
        }
        View::Relief => {
            let x = p[0] as f32 / 127.5 - 1.0;
            let y = p[1] as f32 / 127.5 - 1.0;
            let z = p[2] as f32 / 127.5 - 1.0;
            let n = (x * x + y * y + z * z).sqrt().max(1e-3);
            let d = ((x * l[0] + y * l[1] + z * l[2]) / n).max(0.0);
            let g = (38.0 + 217.0 * d).round().min(255.0) as u8;
            p.copy_from_slice(&[g, g, g, 255]);
        }
    });
}

/// Decodes a preview: the right mip of the right layer (or the cube cross), scaled, with the
/// view applied. Reads only the slices it needs.
pub fn decode_preview(src: &mut dyn DdsSource, h: &DdsHeader, opts: DecodeOptions) -> Result<Decoded, String> {
    if !h.supported() {
        return Err(format!("Формат {} DXMod пока не показывает.", h.format_name));
    }
    if src.len() < h.expected_len() {
        return Err("файл короче, чем указано в заголовке — повреждён или обрезан".into());
    }
    let size = opts.size.clamp(16, MAX_SIZE);
    let cross = h.cubemap && opts.face.is_none();
    let face_target = if cross { (size / 4).max(16) } else { size };
    let mip = h.pick_mip(face_target);
    let (mw, mh) = h.mip_dims(mip);
    let pixels = mw as u64 * mh as u64;
    let k = if pixels > MAX_DECODE_PIXELS {
        // Sample every k-th block so at most MAX_DECODE_PIXELS are decoded, never below the
        // size asked for.
        let by_pixels = ((pixels as f64 / MAX_DECODE_PIXELS as f64).sqrt().ceil()) as u32;
        let by_size = (mw.max(mh) / face_target).max(1);
        by_pixels.min(by_size).max(1)
    } else if !h.format.is_block() && mw.max(mh) >= 2 * face_target {
        // Uncompressed and no smaller copy (e.g. a 4K B8G8R8A8 without mips, 64 MiB): read
        // every k-th row and pixel instead of the whole level.
        mw.max(mh) / face_target
    } else {
        1
    };
    // Never read more than MAX_READ_BYTES of one level (an RGBA32F 8191² is 1 GiB): sample.
    let level_bytes = h.level_size(mip);
    let k = if level_bytes > MAX_READ_BYTES {
        let by_bytes = ((level_bytes as f64 / MAX_READ_BYTES as f64).sqrt().ceil()) as u32;
        k.max(by_bytes.max(2))
    } else {
        k
    };
    let layers: Vec<u32> = if cross {
        (0..6).collect()
    } else {
        vec![opts.face.unwrap_or(0).min(h.layers.saturating_sub(1))]
    };
    let mut faces = Vec::with_capacity(layers.len());
    for &layer in &layers {
        let (bytes, w, ht) = read_level(src, h, layer, mip, k)?;
        let img = decode_level(h.format, h.srgb, w, ht, &bytes)?;
        // A sampled level keeps the original proportions.
        let img = if k > 1 { resize(&img, (mw / k).max(1), (mh / k).max(1)) } else { img };
        faces.push(img);
    }
    let mut image = if cross {
        let (fw, fh) = fit(faces[0].width, faces[0].height, face_target, opts.exact);
        let f = fw.max(fh);
        let mut canvas = Rgba {
            width: f * 4,
            height: f * 3,
            data: vec![0u8; (f * 4 * f * 3 * 4) as usize],
        };
        // DDS order +X, −X, +Y, −Y, +Z, −Z → cross cells (column, row).
        let cells = [(2, 1), (0, 1), (1, 0), (1, 2), (1, 1), (3, 1)];
        for (i, face) in faces.iter().enumerate() {
            let mut sq = resize(face, f, f);
            apply_view(&mut sq, opts.view);
            let (cx, cy) = cells[i];
            for y in 0..f {
                let dst = (((cy * f + y) * canvas.width + cx * f) * 4) as usize;
                let src_row = (y * f * 4) as usize;
                canvas.data[dst..dst + (f * 4) as usize]
                    .copy_from_slice(&sq.data[src_row..src_row + (f * 4) as usize]);
            }
        }
        canvas
    } else {
        let face = faces.pop().expect("one layer");
        let (nw, nh) = fit(face.width, face.height, size, opts.exact);
        let mut img = resize(&face, nw, nh);
        apply_view(&mut img, opts.view);
        img
    };
    if cross && opts.exact && image.width.max(image.height) != size {
        let (nw, nh) = fit(image.width, image.height, size, true);
        image = resize(&image, nw, nh);
    }
    Ok(Decoded {
        image,
        mip,
        coarse: k > 1,
        cross,
    })
}

/// Role of a texture by its file name suffix (`_n`, `_msn`, `_s`, …).
pub fn role_by_name(path: &str) -> &'static str {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_ascii_lowercase();
    let stem = name.strip_suffix(".dds").unwrap_or(&name);
    let suffix = stem.rsplit_once('_').map_or("", |(_, s)| s);
    match suffix {
        "n" => "normal",
        "msn" => "normal-model",
        "s" | "spec" => "specular",
        "m" => "envmask",
        "e" => "env",
        "g" | "glow" => "glow",
        "p" => "parallax",
        "sk" => "skin",
        "b" | "bl" => "backlight",
        "d" => "diffuse",
        "rmaos" => "other",
        _ => {
            if stem.ends_with("_n") {
                "normal"
            } else {
                "diffuse"
            }
        }
    }
}

/// Role by a texture-set slot of a mesh (0 diffuse, 1 normal, 2 glow/skin, 3 parallax, 4 cube
/// map, 5 environment mask, 7 backlight/specular).
pub fn role_by_slot(slot: u32) -> &'static str {
    match slot {
        0 => "diffuse",
        1 => "normal",
        2 => "glow",
        3 => "parallax",
        4 => "env",
        5 => "envmask",
        7 => "backlight",
        _ => "other",
    }
}

/// Writes a DDS file for tests: `format` with `mips` levels of `layers` layers, filled by
/// `fill(layer, mip, byte index)`.
pub fn write_test_dds(
    format: Format,
    w: u32,
    h: u32,
    mips: u32,
    cube: bool,
    dx10: Option<u32>,
    fill: impl Fn(u32, u32, usize) -> u8,
) -> Vec<u8> {
    let mut d = vec![0u8; HEADER_LEN];
    d[0..4].copy_from_slice(b"DDS ");
    let put = |d: &mut Vec<u8>, at: usize, v: u32| d[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(&mut d, 4, 124);
    put(&mut d, 8, 0x1007 | 0x2_0000);
    put(&mut d, 12, h);
    put(&mut d, 16, w);
    put(&mut d, 28, mips);
    put(&mut d, 76, 32);
    match (format, dx10) {
        (_, Some(code)) => {
            put(&mut d, 80, 0x4);
            d[84..88].copy_from_slice(b"DX10");
            let _ = code;
        }
        (Format::Bc1, None) => {
            put(&mut d, 80, 0x4);
            d[84..88].copy_from_slice(b"DXT1");
        }
        (Format::Bc3, None) => {
            put(&mut d, 80, 0x4);
            d[84..88].copy_from_slice(b"DXT5");
        }
        (Format::Bc5, None) => {
            put(&mut d, 80, 0x4);
            d[84..88].copy_from_slice(b"ATI2");
        }
        (Format::Bgra8, None) => {
            put(&mut d, 80, 0x41);
            put(&mut d, 88, 32);
            put(&mut d, 92, 0x00ff_0000);
            put(&mut d, 96, 0x0000_ff00);
            put(&mut d, 100, 0x0000_00ff);
            put(&mut d, 104, 0xff00_0000);
        }
        (Format::Bgr8, None) => {
            put(&mut d, 80, 0x40);
            put(&mut d, 88, 24);
            put(&mut d, 92, 0x00ff_0000);
            put(&mut d, 96, 0x0000_ff00);
            put(&mut d, 100, 0x0000_00ff);
        }
        (Format::L8, None) => {
            put(&mut d, 80, 0x2_0000);
            put(&mut d, 88, 8);
            put(&mut d, 92, 0xff);
        }
        (Format::Unsupported, None) => {
            put(&mut d, 80, 0x4);
            d[84..88].copy_from_slice(&113u32.wrapping_add(1000).to_le_bytes());
        }
        _ => panic!("write_test_dds: {format:?} needs a DX10 code"),
    }
    put(&mut d, 108, 0x1000);
    if cube {
        put(&mut d, 112, 0x200 | 0xFC00);
    }
    if let Some(code) = dx10 {
        let mut ext = [0u8; 20];
        ext[0..4].copy_from_slice(&code.to_le_bytes());
        ext[4..8].copy_from_slice(&3u32.to_le_bytes());
        ext[12..16].copy_from_slice(&1u32.to_le_bytes());
        d.extend_from_slice(&ext);
    }
    let header = DdsHeader::parse(&d).expect("test header parses");
    for layer in 0..header.layers {
        for m in 0..header.mips {
            let n = header.level_size(m) as usize;
            for i in 0..n {
                d.push(fill(layer, m, i));
            }
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A BC1 block of one solid colour (565): colour0 = colour1 = c, indices 0.
    fn bc1_block(c: u16) -> [u8; 8] {
        let b = c.to_le_bytes();
        [b[0], b[1], b[0], b[1], 0, 0, 0, 0]
    }

    #[test]
    fn header_mips_and_ranges() {
        let dds = write_test_dds(Format::Bc1, 256, 128, 9, false, None, |_, m, i| bc1_block(0xF800 >> m.min(4))[i % 8]);
        let h = DdsHeader::parse(&dds).unwrap();
        assert_eq!((h.width, h.height, h.mips, h.layers), (256, 128, 9, 1));
        assert_eq!(h.format, Format::Bc1);
        assert_eq!(h.level_size(0), 64 * 32 * 8);
        assert_eq!(h.level_size(8), 8, "1×1 still one block");
        assert_eq!(h.expected_len(), dds.len() as u64);
        assert_eq!(h.pick_mip(64), 2, "64×32");
        assert_eq!(h.pick_mip(1024), 0);
        assert_eq!(h.pick_mip(1), 8);
        let (off, len) = h.level_range(0, 2);
        assert_eq!(off, 128 + 64 * 32 * 8 + 32 * 16 * 8);
        assert_eq!(len, 16 * 8 * 8);
    }

    #[test]
    fn decode_reads_only_the_mip_it_needs() {
        // Level 0 red, level 1 green, level 2 blue (BC1 565).
        let colours = [0xF800u16, 0x07E0, 0x001F];
        let dds = write_test_dds(Format::Bc1, 64, 64, 3, false, None, |_, m, i| bc1_block(colours[m as usize])[i % 8]);
        let h = DdsHeader::parse(&dds).unwrap();
        // A source that refuses reads of level 0's data.
        struct Guard<'a>(&'a [u8], u64, u64);
        impl DdsSource for Guard<'_> {
            fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
                assert!(offset < self.1 || offset >= self.2, "level 0 must not be read");
                let mut s = self.0;
                s.read_at(offset, buf)
            }
            fn len(&self) -> u64 {
                self.0.len() as u64
            }
        }
        let (l0, l0len) = h.level_range(0, 0);
        let mut src = Guard(&dds, l0, l0 + l0len);
        let d = decode_preview(&mut src, &h, DecodeOptions { size: 16, view: View::Rgb, face: None, exact: false }).unwrap();
        assert_eq!(d.mip, 2);
        assert_eq!((d.image.width, d.image.height), (16, 16));
        assert_eq!(&d.image.data[0..4], &[0, 0, 255, 255], "blue level");
        let d = decode_preview(&mut dds.as_slice(), &h, DecodeOptions { size: 64, view: View::R, face: None, exact: false }).unwrap();
        assert_eq!(d.mip, 0);
        assert_eq!(&d.image.data[0..4], &[255, 255, 255, 255], "red channel as grey");
        let d = decode_preview(&mut dds.as_slice(), &h, DecodeOptions { size: 128, view: View::Rgb, face: None, exact: true }).unwrap();
        assert_eq!((d.image.width, d.image.height), (128, 128), "exact upscales");
    }

    #[test]
    fn coarse_sampling_of_huge_levels() {
        // A 9000×9000 BC1 without mips (81 MP > 64 MP), solid colour: sampled every 2nd block.
        let dds = write_test_dds(Format::Bc1, 9000, 9000, 1, false, None, |_, _, i| bc1_block(0x07E0)[i % 8]);
        let h = DdsHeader::parse(&dds).unwrap();
        let d = decode_preview(&mut dds.as_slice(), &h, DecodeOptions { size: 1024, view: View::Rgb, face: None, exact: false }).unwrap();
        assert!(d.coarse);
        assert_eq!((d.image.width, d.image.height), (1024, 1024));
        assert_eq!(&d.image.data[0..4], &[0, 255, 0, 255]);
    }

    #[test]
    fn uncompressed_cube_cross_and_views() {
        // B8G8R8A8 cube, 8×8 faces, each face its own blue value; alpha 128.
        let dds = write_test_dds(Format::Bgra8, 8, 8, 1, true, None, |layer, _, i| match i % 4 {
            0 => (layer * 40) as u8,
            1 => 0,
            2 => 200,
            _ => 128,
        });
        let h = DdsHeader::parse(&dds).unwrap();
        assert!(h.cubemap);
        assert_eq!(h.layers, 6);
        let d = decode_preview(&mut dds.as_slice(), &h, DecodeOptions { size: 64, view: View::Rgba, face: None, exact: false }).unwrap();
        assert!(d.cross);
        assert_eq!((d.image.width, d.image.height), (32, 24), "8-px faces are not enlarged");
        let w = d.image.width;
        let px = |x: u32, y: u32| &d.image.data[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize];
        assert_eq!(px(0, 0), &[0, 0, 0, 0], "empty corner of the cross");
        assert_eq!(px(8 + 1, 8 + 1), &[200, 0, 4 * 40, 128], "+Z face in the middle");
        assert_eq!(px(16 + 1, 8 + 1), &[200, 0, 0, 128], "+X right of it");
        assert_eq!(px(8 + 1, 1), &[200, 0, 2 * 40, 128], "+Y on top");
        let one = decode_preview(&mut dds.as_slice(), &h, DecodeOptions { size: 8, view: View::Alpha, face: Some(3), exact: false }).unwrap();
        assert!(!one.cross);
        assert_eq!(&one.image.data[0..4], &[128, 128, 128, 255]);
    }

    #[test]
    fn dx10_bc7_and_relief() {
        // BC7 mode 6 block of a flat normal (128,128,255): build it via image_dds' own
        // decode check of an all-zero block instead: just make sure DX10 parsing and decoding run.
        let dds = write_test_dds(Format::Bc7, 16, 16, 1, false, Some(98), |_, _, _| 0);
        let h = DdsHeader::parse(&dds).unwrap();
        assert_eq!(h.format, Format::Bc7);
        assert_eq!(h.data_offset, 148);
        let d = decode_preview(&mut dds.as_slice(), &h, DecodeOptions { size: 16, view: View::Relief, face: None, exact: false }).unwrap();
        assert_eq!(d.image.data.len(), 16 * 16 * 4);
        // Relief of a flat normal is a uniform grey.
        let mut flat = Rgba { width: 1, height: 1, data: vec![128, 128, 255, 255] };
        apply_view(&mut flat, View::Relief);
        assert!(flat.data[0] > 100 && flat.data[0] == flat.data[1]);
        // Tilted towards the light → brighter.
        let mut lit = Rgba { width: 1, height: 1, data: vec![60, 200, 200, 255] };
        apply_view(&mut lit, View::Relief);
        assert!(lit.data[0] > flat.data[0]);
    }

    #[test]
    fn bc5_gets_blue_and_legacy_formats() {
        let dds = write_test_dds(Format::Bc5, 4, 4, 1, false, None, |_, _, i| if i % 8 < 2 { 128 } else { 0 });
        let h = DdsHeader::parse(&dds).unwrap();
        let d = decode_preview(&mut dds.as_slice(), &h, DecodeOptions { size: 4, view: View::Rgb, face: None, exact: false }).unwrap();
        assert!(d.image.data[2] > 240, "z rebuilt: {:?}", &d.image.data[0..4]);
        let l8 = write_test_dds(Format::L8, 4, 2, 1, false, None, |_, _, i| i as u8 * 10);
        let h = DdsHeader::parse(&l8).unwrap();
        assert_eq!(h.format, Format::L8);
        let d = decode_preview(&mut l8.as_slice(), &h, DecodeOptions { size: 4, view: View::Rgb, face: None, exact: false }).unwrap();
        assert_eq!(&d.image.data[4..8], &[10, 10, 10, 255]);
        // Uncompressed without mips, 4× the size asked for: every 4th row and pixel is read.
        let big = write_test_dds(Format::Bgra8, 64, 32, 1, false, None, |_, _, i| [9u8, 8, 7, 255][i % 4]);
        let h = DdsHeader::parse(&big).unwrap();
        let d = decode_preview(&mut big.as_slice(), &h, DecodeOptions { size: 16, view: View::Rgb, face: None, exact: false }).unwrap();
        assert!(d.coarse);
        assert_eq!((d.image.width, d.image.height), (16, 8));
        assert_eq!(&d.image.data[0..4], &[7, 8, 9, 255]);
        let bgr = write_test_dds(Format::Bgr8, 2, 1, 1, false, None, |_, _, i| [1u8, 2, 3][i % 3]);
        let h = DdsHeader::parse(&bgr).unwrap();
        let d = decode_preview(&mut bgr.as_slice(), &h, DecodeOptions { size: 2, view: View::Rgb, face: None, exact: false }).unwrap();
        assert_eq!(&d.image.data[0..4], &[3, 2, 1, 255]);
    }

    #[test]
    fn unsupported_and_broken() {
        let odd = write_test_dds(Format::Unsupported, 4, 4, 1, false, None, |_, _, _| 0);
        let h = DdsHeader::parse(&odd).unwrap();
        assert!(!h.supported());
        assert!(h.format_name.starts_with("FourCC"));
        assert!(decode_preview(&mut odd.as_slice(), &h, DecodeOptions { size: 4, view: View::Rgb, face: None, exact: false }).is_err());
        let dds = write_test_dds(Format::Bc1, 64, 64, 1, false, None, |_, _, _| 0);
        let h = DdsHeader::parse(&dds).unwrap();
        let cut = &dds[..dds.len() - 10];
        let e = decode_preview(&mut &cut[..], &h, DecodeOptions { size: 64, view: View::Rgb, face: None, exact: false }).unwrap_err();
        assert!(e.contains("короче"), "{e}");
        assert!(DdsHeader::parse(b"not a dds").is_err());
    }

    #[test]
    fn roles() {
        assert_eq!(role_by_name(r"textures\armor\iron_n.dds"), "normal");
        assert_eq!(role_by_name("Body_MSN.DDS"), "normal-model");
        assert_eq!(role_by_name("x_s.dds"), "specular");
        assert_eq!(role_by_name("x_sk.dds"), "skin");
        assert_eq!(role_by_name("x_m.dds"), "envmask");
        assert_eq!(role_by_name("x_e.dds"), "env");
        assert_eq!(role_by_name("x_g.dds"), "glow");
        assert_eq!(role_by_name("x_p.dds"), "parallax");
        assert_eq!(role_by_name("x_b.dds"), "backlight");
        assert_eq!(role_by_name("ironarmor.dds"), "diffuse");
        assert_eq!(role_by_slot(1), "normal");
        assert_eq!(fit(4096, 2048, 1024, false), (1024, 512));
        assert_eq!(fit(512, 512, 1024, false), (512, 512));
        assert_eq!(fit(512, 256, 1024, true), (1024, 512));
    }

    fn put(d: &mut [u8], at: usize, v: u32) {
        d[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn hostile_headers_are_bounded() {
        let opts = DecodeOptions { size: 64, view: View::Rgb, face: None, exact: false };
        let start = std::time::Instant::now();
        let base = write_test_dds(Format::Bc1, 4, 4, 1, false, None, |_, _, _| 0);

        // mips = u32::MAX: clamped to the levels a 4×4 can have.
        let mut d = base.clone();
        put(&mut d, 28, u32::MAX);
        let h = DdsHeader::parse(&d).unwrap();
        assert_eq!(h.mips, 3);
        assert!(decode_preview(&mut d.as_slice(), &h, opts).unwrap_err().contains("короче"));

        // Huge width/height and mips: no shift panic, no overflow, a quick refusal.
        let mut d = base.clone();
        put(&mut d, 12, u32::MAX);
        put(&mut d, 16, u32::MAX);
        put(&mut d, 28, u32::MAX);
        let h = DdsHeader::parse(&d).unwrap();
        assert!(h.mips <= 32);
        assert!(!h.supported());
        assert_eq!(h.mip_dims(40), (1, 1));
        assert!(h.expected_len() > 1 << 60, "no overflow, just huge");
        let (off, len) = h.level_range(u32::MAX, 31);
        assert!(off >= len);
        assert!(decode_preview(&mut d.as_slice(), &h, opts).is_err());

        // 32768² (supported size) with a short file: «файл короче», nothing allocated.
        let mut d = base.clone();
        put(&mut d, 12, 32768);
        put(&mut d, 16, 32768);
        put(&mut d, 28, u32::MAX);
        let h = DdsHeader::parse(&d).unwrap();
        assert_eq!(h.mips, 16);
        assert!(decode_preview(&mut d.as_slice(), &h, opts).unwrap_err().contains("короче"));

        // array = u32::MAX in the DX10 header: refused; 2048 accepted, a cube of them too.
        let mut d = write_test_dds(Format::Bc7, 4, 4, 1, false, Some(98), |_, _, _| 0);
        put(&mut d, 140, u32::MAX);
        assert!(DdsHeader::parse(&d).unwrap_err().contains("повреждён"));
        put(&mut d, 140, 2048);
        put(&mut d, 136, 0x4); // TEXTURECUBE
        let h = DdsHeader::parse(&d).unwrap();
        assert_eq!(h.layers, 6 * 2048);
        assert!(decode_preview(&mut d.as_slice(), &h, opts).unwrap_err().contains("короче"));

        // Truncated headers.
        assert!(DdsHeader::parse(&base[..100]).is_err());
        let dx10 = write_test_dds(Format::Bc7, 4, 4, 1, false, Some(98), |_, _, _| 0);
        assert!(DdsHeader::parse(&dx10[..140]).is_err());
        assert!(read_header(&mut &dx10[..60]).is_err());
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
    }

    #[test]
    fn huge_levels_are_sampled_not_read_whole() {
        // An RGBA32F level of 6000×6000 is 549 MiB: never read whole (MAX_READ_BYTES), even
        // though it is under the pixel limit. A source that only knows its length proves it.
        let mut head = write_test_dds(Format::Rgba32F, 4, 4, 1, false, Some(2), |_, _, _| 0)[..HEADER_DX10_LEN].to_vec();
        put(&mut head, 12, 6000);
        put(&mut head, 16, 6000);
        let h = DdsHeader::parse(&head).unwrap();
        assert_eq!(h.format, Format::Rgba32F);
        assert!(h.level_size(0) > MAX_READ_BYTES);
        struct Sparse {
            len: u64,
            biggest: usize,
        }
        impl DdsSource for Sparse {
            fn read_at(&mut self, _offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
                self.biggest = self.biggest.max(buf.len());
                buf.fill(0x3F);
                Ok(())
            }
            fn len(&self) -> u64 {
                self.len
            }
        }
        let mut src = Sparse { len: h.expected_len(), biggest: 0 };
        let d = decode_preview(
            &mut src,
            &h,
            DecodeOptions { size: 4096, view: View::Rgb, face: None, exact: false },
        )
        .unwrap();
        assert!(d.coarse);
        assert!(src.biggest <= 6000 * 16, "row by row: {}", src.biggest);
    }
}
