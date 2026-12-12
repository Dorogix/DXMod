//! Address Library for SKSE Plugins: the build's own `versionlib-<runtime>.bin` (AE, format 2)
//! or `version-<runtime>.bin` (SE, format 1), read at run time to translate a game offset
//! (`SkyrimSE.exe+02B789A`) into the function's Address Library ID (`18978+0x5A`) for a log that
//! does not print IDs (.NET Script Framework, an old Crash Logger). The database is never
//! shipped with DXMod («База известных вылетов», design note §2.2 / §2.4).
//!
//! The file is a header (format, the four version numbers, the module name, the pointer size and
//! the entry count) followed by delta-coded `(id, offset)` pairs, as read by the Address
//! Library's own `versionlibdb.h` and CommonLibSSE's `IDDatabase`.

/// The parsed table: function starts sorted by offset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddressTable {
    /// `1.6.1170.0`.
    pub version: String,
    /// `(offset, id)`, ascending offset.
    by_offset: Vec<(u64, u64)>,
}

/// Why a database did not read (English, for the log).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddrLibError(pub String);

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], AddrLibError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|e| *e <= self.data.len())
            .ok_or_else(|| AddrLibError(format!("truncated at byte {}", self.pos)))?;
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u64, AddrLibError> {
        Ok(u64::from(self.take(1)?[0]))
    }
    fn u16(&mut self) -> Result<u64, AddrLibError> {
        let b = self.take(2)?;
        Ok(u64::from(u16::from_le_bytes([b[0], b[1]])))
    }
    fn u32(&mut self) -> Result<u64, AddrLibError> {
        let b = self.take(4)?;
        Ok(u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
    }
    fn i32(&mut self) -> Result<i32, AddrLibError> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Result<u64, AddrLibError> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_le_bytes(a))
    }
}

impl AddressTable {
    /// Reads a database file's bytes.
    pub fn parse(data: &[u8]) -> Result<AddressTable, AddrLibError> {
        let mut r = Reader { data, pos: 0 };
        let format = r.i32()?;
        if format != 1 && format != 2 {
            return Err(AddrLibError(format!("unknown format {format}")));
        }
        let mut v = [0i32; 4];
        for x in &mut v {
            *x = r.i32()?;
        }
        let name_len = r.i32()?;
        if !(0..=1024).contains(&name_len) {
            return Err(AddrLibError(format!("bad module name length {name_len}")));
        }
        r.take(name_len as usize)?;
        let ptr_size = r.i32()?;
        if !(1..=16).contains(&ptr_size) {
            return Err(AddrLibError(format!("bad pointer size {ptr_size}")));
        }
        let ptr = ptr_size as u64;
        let count = r.i32()?;
        if count < 0 || count as usize > data.len() {
            return Err(AddrLibError(format!("bad entry count {count}")));
        }
        let mut by_offset = Vec::with_capacity(count as usize);
        let (mut prev_id, mut prev_off) = (0u64, 0u64);
        for _ in 0..count {
            let ty = r.u8()?;
            let lo = ty & 0xF;
            let hi = ty >> 4;
            let id = match lo {
                0 => r.u64()?,
                1 => prev_id.wrapping_add(1),
                2 => prev_id.wrapping_add(r.u8()?),
                3 => prev_id.wrapping_sub(r.u8()?),
                4 => prev_id.wrapping_add(r.u16()?),
                5 => prev_id.wrapping_sub(r.u16()?),
                6 => r.u16()?,
                7 => r.u32()?,
                _ => return Err(AddrLibError(format!("bad id code {lo}"))),
            };
            let scaled = hi & 8 != 0;
            let base = if scaled { prev_off / ptr } else { prev_off };
            let mut off = match hi & 7 {
                0 => r.u64()?,
                1 => base.wrapping_add(1),
                2 => base.wrapping_add(r.u8()?),
                3 => base.wrapping_sub(r.u8()?),
                4 => base.wrapping_add(r.u16()?),
                5 => base.wrapping_sub(r.u16()?),
                6 => r.u16()?,
                _ => r.u32()?,
            };
            if scaled {
                off = off.wrapping_mul(ptr);
            }
            by_offset.push((off, id));
            prev_id = id;
            prev_off = off;
        }
        by_offset.sort_unstable();
        by_offset.dedup_by_key(|e| e.0);
        Ok(AddressTable {
            version: format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3]),
            by_offset,
        })
    }

    /// Reads a database file.
    pub fn load(path: &std::path::Path) -> Result<AddressTable, AddrLibError> {
        let data = std::fs::read(path).map_err(|e| AddrLibError(e.to_string()))?;
        AddressTable::parse(&data)
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.by_offset.len()
    }

    /// No entries.
    pub fn is_empty(&self) -> bool {
        self.by_offset.is_empty()
    }

    /// The ID whose address is the nearest one at or below `offset`, and the distance to it
    /// (`02B789A` → `(18978, 0x5A)`), as Crash Logger prints it. Farther than 1 MiB: `None`.
    pub fn id_of(&self, offset: u64) -> Option<(u32, u32)> {
        let i = self.by_offset.partition_point(|(o, _)| *o <= offset);
        let (start, id) = *self.by_offset.get(i.checked_sub(1)?)?;
        let delta = offset - start;
        if delta > 0x10_0000 {
            return None;
        }
        Some((u32::try_from(id).ok()?, delta as u32))
    }

    /// The function a **return address** belongs to: a frame below the top of the call stack
    /// points just after its `call`, which may be the first byte of the next function when the
    /// call is the last instruction. Looks up `offset - 1` and counts the distance from there + 1,
    /// as Crash Logger prints it (`SkyrimSE.exe+0A17640` → `55680+0x10`, not `55681+0x0`).
    pub fn id_of_return(&self, offset: u64) -> Option<(u32, u32)> {
        let (id, d) = self.id_of(offset.checked_sub(1)?)?;
        Some((id, d + 1))
    }

    /// Writes a table in the simplest form of the format (tests: a fake database).
    pub fn encode(version: [i32; 4], entries: &[(u32, u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&2i32.to_le_bytes());
        for v in version {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let name = b"SkyrimSE.exe";
        out.extend_from_slice(&(name.len() as i32).to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(&8i32.to_le_bytes());
        out.extend_from_slice(&(entries.len() as i32).to_le_bytes());
        for (id, off) in entries {
            out.push(0x77); // id: u32, offset: u32
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&off.to_le_bytes());
        }
        out
    }
}

/// `1.6.1170` → the database file names of that runtime (AE `versionlib-1-6-1170-0.bin`, SE
/// `version-1-5-97-0.bin`).
pub fn database_file(runtime: &str) -> Option<String> {
    crate::buildview::address_library_file(runtime)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_and_delta_coded_tables() {
        let bin = AddressTable::encode([1, 6, 1170, 0], &[(18978, 0x2B7840), (13355, 0x1A0920)]);
        let t = AddressTable::parse(&bin).unwrap();
        assert_eq!(t.version, "1.6.1170.0");
        assert_eq!(t.len(), 2);
        assert_eq!(t.id_of(0x2B789A), Some((18978, 0x5A)));
        assert_eq!(t.id_of(0x1A0ACE), Some((13355, 0x1AE)));
        assert_eq!(t.id_of(0x100), None, "below the first entry");
        // A return address right at the start of the next function belongs to the caller.
        assert_eq!(t.id_of(0x2B7840), Some((18978, 0)));
        let t3 = AddressTable::parse(&AddressTable::encode([1, 6, 1170, 0], &[(500, 0x2B7800), (18978, 0x2B7840)])).unwrap();
        assert_eq!(t3.id_of_return(0x2B7840), Some((500, 0x40)));
        assert_eq!(t.id_of_return(0x2B789A), Some((18978, 0x5A)));

        // Delta codes: id +1 / +u8, offset +u8 / scaled by the pointer size.
        let mut bin = Vec::new();
        bin.extend_from_slice(&1i32.to_le_bytes());
        for v in [1i32, 5, 97, 0] {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        bin.extend_from_slice(&0i32.to_le_bytes());
        bin.extend_from_slice(&8i32.to_le_bytes());
        bin.extend_from_slice(&3i32.to_le_bytes());
        bin.push(0x77);
        bin.extend_from_slice(&100u32.to_le_bytes());
        bin.extend_from_slice(&0x1000u32.to_le_bytes());
        bin.push(0x21); // id + 1, offset + u8
        bin.push(0x10);
        bin.push(0xA2); // id + u8, offset (scaled) + u8: (0x1010 / 8 + 2) * 8
        bin.push(5);
        bin.push(2);
        let t = AddressTable::parse(&bin).unwrap();
        assert_eq!(t.version, "1.5.97.0");
        assert_eq!(t.id_of(0x1005), Some((100, 5)));
        assert_eq!(t.id_of(0x1012), Some((101, 2)));
        assert_eq!(t.id_of(0x1020), Some((106, 0)));

        assert!(AddressTable::parse(&bin[..bin.len() - 1]).is_err(), "truncated");
        assert!(AddressTable::parse(b"\x07\0\0\0").is_err(), "unknown format");
        assert!(AddressTable::parse(&[]).is_err());
    }
}
