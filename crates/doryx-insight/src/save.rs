//! Skyrim save headers (`.ess`): character name, level, location, save number and the game
//! time stamp, read from the uncompressed header that comes before the (possibly compressed)
//! body. Only the first few kilobytes are read; the file is never written.
//!
//! Layout (UESP «Skyrim SE Save File Format», version 12 for SE/AE, 7-9 for LE):
//! `TESV_SAVEGAME` (13 bytes), `u32 headerSize`, then the header: `u32 version`,
//! `u32 saveNumber`, `wstring playerName`, `u32 playerLevel`, `wstring playerLocation`,
//! `wstring gameDate`, `wstring playerRaceEditorId`, `u16 playerSex`, `f32 playerCurExp`,
//! `f32 playerLvlUpExp`, `FILETIME filetime`, `u32 shotWidth`, `u32 shotHeight`, and for
//! version 12 `u16 compressionType` (0 none, 1 zlib, 2 lz4). A `wstring` is a `u16` length
//! followed by that many bytes (UTF-8 in SE/AE saves; Windows-1251/1252 bytes in some LE
//! saves, decoded lossily).

use std::io::Read;
use std::path::Path;

/// The magic at the start of every Skyrim save.
pub const MAGIC: &[u8] = b"TESV_SAVEGAME";

/// What the header says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SaveHeader {
    pub version: u32,
    pub save_number: u32,
    pub character: String,
    pub level: u32,
    pub location: String,
    /// In-game date text (`001.41.00`).
    pub game_date: String,
    pub race: String,
    /// Windows FILETIME of the save, as Unix milliseconds.
    pub saved_ms: Option<i64>,
    /// 0 none, 1 zlib, 2 lz4 (version 12 only).
    pub compression: Option<u16>,
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn wstring(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        let b = self.take(n)?;
        Some(
            String::from_utf8_lossy(b)
                .trim_end_matches('\0')
                .to_string(),
        )
    }
}

/// FILETIME (100 ns since 1601) → Unix ms.
fn filetime_ms(ft: u64) -> Option<i64> {
    const EPOCH_DIFF_MS: i64 = 11_644_473_600_000;
    if ft == 0 {
        return None;
    }
    Some((ft / 10_000) as i64 - EPOCH_DIFF_MS)
}

/// Parses the header from the first bytes of a save. `None` when it is not a Skyrim save or
/// the header is cut short.
pub fn parse_header(data: &[u8]) -> Option<SaveHeader> {
    let rest = data.strip_prefix(MAGIC)?;
    let mut c = Cursor { data: rest, pos: 0 };
    let header_size = c.u32()? as usize;
    if header_size < 16 {
        return None;
    }
    let mut h = SaveHeader {
        version: c.u32()?,
        save_number: c.u32()?,
        character: c.wstring()?,
        level: c.u32()?,
        location: c.wstring()?,
        ..SaveHeader::default()
    };
    // The rest is optional: a header cut after the location still names the character.
    let more = (|| -> Option<()> {
        h.game_date = c.wstring()?;
        h.race = c.wstring()?;
        let _sex = c.u16()?;
        let _cur = c.u32()?;
        let _lvl = c.u32()?;
        h.saved_ms = filetime_ms(c.u64()?);
        let _w = c.u32()?;
        let _hgt = c.u32()?;
        if h.version >= 12 {
            h.compression = Some(c.u16()?);
        }
        Some(())
    })();
    let _ = more;
    Some(h)
}

/// Reads the header of a save file (at most 64 KiB are read).
pub fn read_header(path: &Path) -> Option<SaveHeader> {
    let f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity(4096);
    f.take(64 * 1024).read_to_end(&mut buf).ok()?;
    parse_header(&buf)
}

/// Bytes of a save header (tests, fake saves): version 12, uncompressed, no screenshot.
pub fn test_save(
    number: u32,
    character: &str,
    level: u32,
    location: &str,
    filetime: u64,
) -> Vec<u8> {
    let ws = |s: &str| {
        let mut v = (s.len() as u16).to_le_bytes().to_vec();
        v.extend_from_slice(s.as_bytes());
        v
    };
    let mut h = Vec::new();
    h.extend_from_slice(&12u32.to_le_bytes());
    h.extend_from_slice(&number.to_le_bytes());
    h.extend(ws(character));
    h.extend_from_slice(&level.to_le_bytes());
    h.extend(ws(location));
    h.extend(ws("001.41.00"));
    h.extend(ws("NordRace"));
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&103.0f32.to_le_bytes());
    h.extend_from_slice(&125.0f32.to_le_bytes());
    h.extend_from_slice(&filetime.to_le_bytes());
    h.extend_from_slice(&0u32.to_le_bytes());
    h.extend_from_slice(&0u32.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&(h.len() as u32).to_le_bytes());
    out.extend(h);
    // A body the parser never reads.
    out.extend_from_slice(&[0u8; 32]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_round_trip_and_garbage() {
        // 2026-11-13 23:51:04 UTC as FILETIME.
        let ft = (1_794_613_864_000i64 + 11_644_473_600_000) as u64 * 10_000;
        let data = test_save(41, "Лунарис", 2, "Riverwood Trader", ft);
        let h = parse_header(&data).unwrap();
        assert_eq!(h.version, 12);
        assert_eq!(h.save_number, 41);
        assert_eq!(h.character, "Лунарис");
        assert_eq!(h.level, 2);
        assert_eq!(h.location, "Riverwood Trader");
        assert_eq!(h.game_date, "001.41.00");
        assert_eq!(h.race, "NordRace");
        assert_eq!(h.saved_ms, Some(1_794_613_864_000));
        assert_eq!(
            h.compression,
            Some(2),
            "lz4 body: the header is still plain"
        );
        // Cut after the location: the character is still known.
        let cut =
            &data[..13 + 4 + 4 + 4 + 2 + "Лунарис".len() + 4 + 2 + "Riverwood Trader".len() + 3];
        let h = parse_header(cut).unwrap();
        assert_eq!((h.character.as_str(), h.level), ("Лунарис", 2));
        assert_eq!(h.saved_ms, None);
        assert!(parse_header(b"not a save").is_none());
        assert!(parse_header(&data[..20]).is_none());
    }

    /// Read-only: the owner's local saves (`--ignored`).
    #[test]
    #[ignore]
    fn real_saves() {
        let dir = Path::new(r"D:\TrueAE\TRUEAE_V54_EXT\profiles\V5.4 NO-LORE\saves");
        let mut n = 0;
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ess")))
            .collect();
        names.sort();
        for p in names {
            let h = read_header(&p).unwrap_or_else(|| panic!("{}", p.display()));
            assert!(!h.character.is_empty());
            n += 1;
            println!(
                "{}\t#{}\t{}\tlvl {}\t{}\tcompression {:?}",
                p.file_name().unwrap().to_string_lossy(),
                h.save_number,
                h.character,
                h.level,
                h.location,
                h.compression
            );
        }
        assert!(n > 0);
    }
}
