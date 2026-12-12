//! Plugin headers: the masters of an `.esp/.esm/.esl` from its bytes (the whole file or
//! only its TES4 record, see [`crate::files::read_plugin_header`]).

use std::io::Cursor;
use std::path::Path;

use esplugin::{GameId, ParseOptions, Plugin};

/// Masters listed in the plugin's TES4 header.
pub fn masters(file_name: &str, data: &[u8]) -> Result<Vec<String>, String> {
    if data.get(0..4) != Some(b"TES4") {
        return Err("не плагин TES4".into());
    }
    let mut plugin = Plugin::new(GameId::SkyrimSE, Path::new(file_name));
    plugin
        .parse_reader(Cursor::new(data), ParseOptions::header_only())
        .map_err(|e| e.to_string())?;
    plugin.masters().map_err(|e| e.to_string())
}

/// Top-level groups of a plugin as `(record type, bytes)`: from the whole file or from a
/// skeleton (TES4 record + group headers only, see [`crate::files::read_plugin_skeleton`]).
pub fn top_groups(data: &[u8]) -> Vec<([u8; 4], u64)> {
    let mut out = Vec::new();
    if data.get(0..4) != Some(b"TES4") {
        return out;
    }
    let le = |at: usize| {
        data.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let Some(size) = le(4) else { return out };
    let mut pos = 24 + size as usize;
    while data.get(pos..pos + 4) == Some(b"GRUP") && out.len() < 512 {
        let Some(gsize) = le(pos + 4) else { break };
        let gsize = gsize as usize;
        if gsize < 24 {
            break;
        }
        let mut label = [0u8; 4];
        label.copy_from_slice(&data[pos + 8..pos + 12]);
        out.push((label, gsize as u64));
        // Whole file: the next group starts after this one's contents; skeleton: right after
        // the 24-byte header.
        let next = pos + gsize;
        pos = if next <= data.len()
            && (next == data.len() || data.get(next..next + 4) == Some(b"GRUP"))
        {
            next
        } else {
            pos + 24
        };
    }
    out
}

/// Base game masters that every build has; they are not listed as requirements while the
/// build has them.
pub const BASE_MASTERS: [&str; 5] = [
    "skyrim.esm",
    "update.esm",
    "dawnguard.esm",
    "hearthfires.esm",
    "dragonborn.esm",
];

/// Whether `name` is a plugin file name (`.esp/.esm/.esl`).
pub fn is_plugin_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl")
}

/// Test helper: a header-only TES4 plugin.
#[cfg(test)]
pub(crate) fn tes4(masters: &[&str]) -> Vec<u8> {
    let mut sub = Vec::new();
    sub.extend_from_slice(b"HEDR");
    sub.extend_from_slice(&12u16.to_le_bytes());
    sub.extend_from_slice(&1.71f32.to_le_bytes());
    sub.extend_from_slice(&0i32.to_le_bytes());
    sub.extend_from_slice(&0x800u32.to_le_bytes());
    for m in masters {
        let mut z = m.as_bytes().to_vec();
        z.push(0);
        sub.extend_from_slice(b"MAST");
        sub.extend_from_slice(&(z.len() as u16).to_le_bytes());
        sub.extend_from_slice(&z);
        sub.extend_from_slice(b"DATA");
        sub.extend_from_slice(&8u16.to_le_bytes());
        sub.extend_from_slice(&0u64.to_le_bytes());
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"TES4");
    out.extend_from_slice(&(sub.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&44u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&sub);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_masters_from_bytes() {
        let data = tes4(&["Skyrim.esm", "SexLab.esm"]);
        assert_eq!(
            masters("Mod.esp", &data).unwrap(),
            ["Skyrim.esm", "SexLab.esm"]
        );
        // A whole file with records after the header reads the same.
        let mut whole = data.clone();
        whole.extend_from_slice(b"GRUP\x18\0\0\0WEAP\0\0\0\0\0\0\0\0\0\0\0\0");
        assert_eq!(
            masters("Mod.esp", &whole).unwrap(),
            ["Skyrim.esm", "SexLab.esm"]
        );
        assert!(masters("x.esp", b"garbage").is_err());
        // Groups from a whole file and from a skeleton.
        let grup = |label: &[u8; 4], size: u32| {
            let mut g = b"GRUP".to_vec();
            g.extend_from_slice(&size.to_le_bytes());
            g.extend_from_slice(label);
            g.extend_from_slice(&[0; 12]);
            g
        };
        let mut file = data.clone();
        file.extend(grup(b"CELL", 40));
        file.extend_from_slice(&[7; 16]);
        file.extend(grup(b"QUST", 24));
        assert_eq!(top_groups(&file), [(*b"CELL", 40), (*b"QUST", 24)]);
        let mut skeleton = data.clone();
        skeleton.extend(grup(b"CELL", 4000));
        skeleton.extend(grup(b"NPC_", 900));
        assert_eq!(top_groups(&skeleton), [(*b"CELL", 4000), (*b"NPC_", 900)]);
        assert!(is_plugin_name("A.ESL") && !is_plugin_name("a.bsa"));
    }
}
