//! Header checks of animation (`.hkx`) and mesh (`.nif`) files: is the file in the format of
//! Skyrim Special Edition, or left over from Skyrim LE (Oldrim)?
//!
//! * **HKX** (Havok packfile): magic `57 E0 E0 57 10 C0 C0 10`, user tag, file version, then the
//!   layout rules at byte 16: pointer size (`4` = 32-bit Skyrim LE, `8` = 64-bit SE), little
//!   endian, reuse padding, empty base class; the contents version (`hk_2010.2.0-r1`) at byte 40.
//!   Skyrim SE loads 64-bit packfiles only: a 32-bit one (LE) or an XML export (`<?xml`) does
//!   not play (T-pose, missing animation, or a crash for behaviours). A 0-byte file is usually an
//!   author's placeholder.
//! * **NIF**: `Gamebryo File Format, Version 20.2.0.7\n`, version, endianness, user version,
//!   block count, then the Bethesda stream version: `83` = Skyrim LE, `100` = Skyrim SE, `130` =
//!   Fallout 4; then the export info (three short strings) and the block type names. Skyrim SE
//!   does not draw `NiTriStrips` geometry at all (the mesh is invisible); other LE meshes
//!   mostly load, which is why only strips are judged ([`nif_info`]).

/// How many bytes of a file the checks need.
pub const HEAD_BYTES: usize = 64;

/// What an `.hkx` file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HkxKind {
    /// 64-bit packfile (Skyrim SE).
    Se,
    /// 32-bit packfile (Skyrim LE).
    Le,
    /// Havok XML export.
    Xml,
    /// 0 bytes.
    Empty,
    /// Something else (tagfile, damaged, unknown): not judged.
    Other,
}

/// Classifies an `.hkx` from its first bytes and its size.
pub fn hkx_kind(head: &[u8], size: u64) -> HkxKind {
    if size == 0 {
        return HkxKind::Empty;
    }
    if head.starts_with(&[0x57, 0xE0, 0xE0, 0x57, 0x10, 0xC0, 0xC0, 0x10]) {
        return match head.get(16) {
            Some(4) => HkxKind::Le,
            Some(8) => HkxKind::Se,
            _ => HkxKind::Other,
        };
    }
    let text = head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head);
    let start = text
        .iter()
        .position(|c| !c.is_ascii_whitespace())
        .unwrap_or(text.len());
    if text[start..].starts_with(b"<?xml") || text[start..].starts_with(b"<hkpackfile") {
        return HkxKind::Xml;
    }
    HkxKind::Other
}

/// What a `.nif` file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NifKind {
    /// Bethesda stream 100.
    Se,
    /// Bethesda stream 83 (Skyrim LE).
    Le,
    /// Another stream version, another header or a damaged file: not judged.
    Other,
}

/// Classifies a `.nif` from its first bytes.
pub fn nif_kind(head: &[u8]) -> NifKind {
    if !head.starts_with(b"Gamebryo File Format, Version 20.2.0.7") {
        return NifKind::Other;
    }
    let Some(nl) = head.iter().position(|&c| c == b'\n') else {
        return NifKind::Other;
    };
    let u = |o: usize| -> Option<u32> {
        Some(u32::from_le_bytes(head.get(o..o + 4)?.try_into().ok()?))
    };
    // version u32, endian u8, user version u32, blocks u32, Bethesda stream version u32.
    let p = nl + 1;
    if u(p) != Some(0x1402_0007) || head.get(p + 4) != Some(&1) {
        return NifKind::Other;
    }
    if u(p + 5) != Some(12) {
        return NifKind::Other;
    }
    match u(p + 13) {
        Some(83) => NifKind::Le,
        Some(100) => NifKind::Se,
        _ => NifKind::Other,
    }
}

/// How many bytes [`nif_info`] needs: the header up to the block type names.
pub const NIF_HEAD_BYTES: usize = 8192;

/// A NIF header: its kind and the geometry it uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NifInfo {
    pub kind: NifKind,
    /// Has `NiTriStrips` blocks (never drawn by Skyrim SE).
    pub strips: bool,
    /// Has skinning (`NiSkinInstance` / `BSDismemberSkinInstance`).
    pub skinned: bool,
}

/// Reads the kind and the block type names of a NIF (at least [`NIF_HEAD_BYTES`] of it, or
/// the whole file when smaller). Block types are only judged when the list is complete.
pub fn nif_info(head: &[u8]) -> NifInfo {
    let kind = nif_kind(head);
    let mut info = NifInfo {
        kind,
        strips: false,
        skinned: false,
    };
    if kind == NifKind::Other {
        return info;
    }
    let Some(nl) = head.iter().position(|&c| c == b'\n') else {
        return info;
    };
    // version, endian, user version, blocks, stream version, then 3 short strings.
    let mut p = nl + 1 + 4 + 1 + 4 + 4 + 4;
    for _ in 0..3 {
        let Some(&len) = head.get(p) else { return info };
        p += 1 + len as usize;
    }
    let Some(n) = head
        .get(p..p + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
    else {
        return info;
    };
    p += 2;
    let mut names = Vec::with_capacity(n);
    for _ in 0..n {
        let Some(len) = head
            .get(p..p + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
        else {
            return info;
        };
        let Some(name) = head.get(p + 4..p + 4 + len) else {
            return info;
        };
        names.push(name);
        p += 4 + len;
    }
    info.strips = names
        .iter()
        .any(|n| *n == b"NiTriStrips" || *n == b"NiTriStripsData");
    info.skinned = names
        .iter()
        .any(|n| *n == b"NiSkinInstance" || *n == b"BSDismemberSkinInstance");
    info
}

/// Reads up to `n` bytes of a file.
pub fn read_prefix(path: &std::path::Path, n: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; n];
    let mut got = 0;
    while got < n {
        let k = f.read(&mut buf[got..])?;
        if k == 0 {
            break;
        }
        got += k;
    }
    buf.truncate(got);
    Ok(buf)
}

/// Reads up to [`HEAD_BYTES`] of a file.
pub fn read_head(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; HEAD_BYTES];
    let mut n = 0;
    while n < HEAD_BYTES {
        let k = f.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    buf.truncate(n);
    Ok(buf)
}

/// Test helpers: headers of the kinds above.
pub mod sample {
    /// A packfile header with the given pointer size.
    pub fn hkx(pointer: u8) -> Vec<u8> {
        let mut h = vec![0x57, 0xE0, 0xE0, 0x57, 0x10, 0xC0, 0xC0, 0x10];
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(&8u32.to_le_bytes());
        h.extend_from_slice(&[pointer, 1, 0, 1]);
        h.resize(40, 0);
        h.extend_from_slice(b"hk_2010.2.0-r1\0\0");
        h.resize(80, 0xFF);
        h
    }

    /// A NIF header with the given Bethesda stream version (one `NiNode` block type).
    pub fn nif(stream: u32) -> Vec<u8> {
        nif_with(stream, &["NiNode"])
    }

    /// A NIF header with the given stream version and block type names.
    pub fn nif_with(stream: u32, blocks: &[&str]) -> Vec<u8> {
        let mut h = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
        h.extend_from_slice(&0x1402_0007u32.to_le_bytes());
        h.push(1);
        h.extend_from_slice(&12u32.to_le_bytes());
        h.extend_from_slice(&3u32.to_le_bytes());
        h.extend_from_slice(&stream.to_le_bytes());
        for s in ["author\0", "\0", "\0"] {
            h.push(s.len() as u8);
            h.extend_from_slice(s.as_bytes());
        }
        h.extend_from_slice(&(blocks.len() as u16).to_le_bytes());
        for b in blocks {
            h.extend_from_slice(&(b.len() as u32).to_le_bytes());
            h.extend_from_slice(b.as_bytes());
        }
        h.resize(h.len() + 32, 0);
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hkx_kinds() {
        assert_eq!(hkx_kind(&sample::hkx(8), 100), HkxKind::Se);
        assert_eq!(hkx_kind(&sample::hkx(4), 100), HkxKind::Le);
        assert_eq!(hkx_kind(b"", 0), HkxKind::Empty);
        assert_eq!(
            hkx_kind(b"\xEF\xBB\xBF<?xml version=\"1.0\"?><hkpackfile", 50),
            HkxKind::Xml
        );
        assert_eq!(
            hkx_kind(b"  \r\n<hkpackfile classversion", 50),
            HkxKind::Xml
        );
        assert_eq!(hkx_kind(&[0x1E, 0x0D, 0xB0, 0xCA], 10), HkxKind::Other);
        assert_eq!(
            hkx_kind(&sample::hkx(4)[..12], 12),
            HkxKind::Other,
            "cut header"
        );
    }

    #[test]
    fn nif_kinds() {
        assert_eq!(nif_kind(&sample::nif(100)), NifKind::Se);
        assert_eq!(nif_kind(&sample::nif(83)), NifKind::Le);
        assert_eq!(nif_kind(&sample::nif(130)), NifKind::Other);
        assert_eq!(
            nif_kind(b"NetImmerse File Format, Version 4.0.0.2\n"),
            NifKind::Other
        );
        assert_eq!(
            nif_kind(&sample::nif(83)[..45]),
            NifKind::Other,
            "cut header"
        );
    }

    #[test]
    fn nif_block_types() {
        let strips = nif_info(&sample::nif_with(
            83,
            &[
                "NiNode",
                "NiTriStrips",
                "NiTriStripsData",
                "BSDismemberSkinInstance",
            ],
        ));
        assert_eq!(
            strips,
            NifInfo {
                kind: NifKind::Le,
                strips: true,
                skinned: true
            }
        );
        let shape = nif_info(&sample::nif_with(
            83,
            &["NiNode", "NiTriShape", "NiSkinInstance"],
        ));
        assert!(!shape.strips && shape.skinned);
        let se = nif_info(&sample::nif_with(100, &["BSFadeNode", "BSTriShape"]));
        assert_eq!(se.kind, NifKind::Se);
        assert!(!se.strips && !se.skinned);
        // A cut list is not judged.
        let full = sample::nif_with(83, &["NiNode", "NiTriStrips"]);
        assert!(!nif_info(&full[..full.len() - 40]).strips);
    }
}
