//! A bounds-checked little-endian cursor over one NIF block (never reads past the block).

/// Read error inside a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError(pub String);

pub type R<T> = Result<T, ReadError>;

fn eof() -> ReadError {
    ReadError("данные блока обрываются".into())
}

/// A cursor over `data[pos..end]`.
pub struct Cursor<'a> {
    data: &'a [u8],
    pub pos: usize,
    pub end: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8], pos: usize, end: usize) -> Cursor<'a> {
        Cursor {
            data,
            pos,
            end: end.min(data.len()),
        }
    }

    pub fn left(&self) -> usize {
        self.end.saturating_sub(self.pos)
    }

    pub fn bytes(&mut self, n: usize) -> R<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or_else(eof)?;
        if end > self.end {
            return Err(eof());
        }
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    pub fn skip(&mut self, n: usize) -> R<()> {
        self.bytes(n).map(|_| ())
    }

    /// Skips `count` items of `size` bytes (overflow-safe).
    pub fn skip_n(&mut self, count: usize, size: usize) -> R<()> {
        self.skip(count.checked_mul(size).ok_or_else(eof)?)
    }

    pub fn u8(&mut self) -> R<u8> {
        Ok(self.bytes(1)?[0])
    }

    pub fn u16(&mut self) -> R<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> R<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn i32(&mut self) -> R<i32> {
        Ok(self.u32()? as i32)
    }

    pub fn u64(&mut self) -> R<u64> {
        let b = self.bytes(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_le_bytes(a))
    }

    pub fn f32(&mut self) -> R<f32> {
        Ok(f32::from_bits(self.u32()?))
    }

    pub fn vec3(&mut self) -> R<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    /// `u32` length + bytes (Windows-1252 text in practice; decoded lossily).
    pub fn sized_string(&mut self) -> R<String> {
        let n = self.u32()? as usize;
        if n > self.left() {
            return Err(eof());
        }
        Ok(latin(self.bytes(n)?))
    }

    /// `u8` length (with the NUL) + bytes.
    pub fn export_string(&mut self) -> R<String> {
        let n = self.u8()? as usize;
        let b = self.bytes(n)?;
        Ok(latin(b.strip_suffix(&[0]).unwrap_or(b)))
    }
}

/// Bytes as Windows-1252-ish text: ASCII as is, other bytes as Latin-1 (paths in real meshes
/// are ASCII; nothing is lost for lookups of ASCII paths).
pub fn latin(b: &[u8]) -> String {
    if b.is_ascii() {
        String::from_utf8_lossy(b).into_owned()
    } else {
        b.iter().map(|&c| c as char).collect()
    }
}

/// IEEE 754 half → f32.
pub fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0f32 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1F) as i32;
    let frac = (bits & 0x3FF) as f32;
    match exp {
        0 => sign * frac * (2.0f32).powi(-24),
        31 => {
            if frac == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => sign * (1.0 + frac / 1024.0) * (2.0f32).powi(exp - 15),
    }
}

/// f32 → IEEE 754 half (tests and fixtures; round to nearest, no denormals).
pub fn to_half(v: f32) -> u16 {
    if v == 0.0 {
        return if v.is_sign_negative() { 0x8000 } else { 0 };
    }
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    if exp >= 31 {
        return sign | 0x7C00;
    }
    if exp <= 0 {
        return sign;
    }
    let mant = bits & 0x7F_FFFF;
    let mut h = sign as u32 | ((exp as u32) << 10) | (mant >> 13);
    if mant & 0x1000 != 0 {
        h += 1;
    }
    h as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves() {
        for v in [0.0f32, 1.0, -2.5, 0.333, 1234.0, 65504.0, 0.0001] {
            let back = half(to_half(v));
            assert!((back - v).abs() <= v.abs() * 0.001 + 1e-6, "{v} → {back}");
        }
        assert_eq!(half(0x3C00), 1.0);
        assert_eq!(half(0xC000), -2.0);
    }

    #[test]
    fn cursor_bounds() {
        let d = [1u8, 0, 0, 0, 0xFF, 2, 0, 0, 0, b'a', b'b'];
        let mut c = Cursor::new(&d, 0, 9);
        assert_eq!(c.u32().unwrap(), 1);
        assert_eq!(c.u8().unwrap(), 0xFF);
        assert!(c.sized_string().is_err(), "2 bytes past the block end");
        let mut c = Cursor::new(&d, 5, d.len());
        assert_eq!(c.sized_string().unwrap(), "ab");
        assert!(c.u8().is_err());
        assert!(Cursor::new(&d, 0, 4).skip_n(usize::MAX, 2).is_err());
    }
}
