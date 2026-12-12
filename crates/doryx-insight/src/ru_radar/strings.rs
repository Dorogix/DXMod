//! Strings tables of localized plugins (`strings\<plugin>_<language>.strings / .dlstrings /
//! .ilstrings`): a count, the data size, `count` × (id, offset), then the data. `.strings` hold
//! NUL-terminated text, the other two a `u32` length first. Text is UTF-8 on Skyrim SE (CP1251 is
//! read too). Untrusted input: every offset is checked, nothing panics.

use std::collections::HashMap;

use super::text::{TableKind, decode};

/// The biggest table read (`skyrim_russian.dlstrings` is ≈ 10 MiB).
pub const MAX_TABLE_BYTES: u64 = 128 << 20;
/// Characters kept of one `.dlstrings` / `.ilstrings` string (enough to classify it and show an
/// example). `.strings` entries (names) are kept whole: «Русские названия» writes them back exactly.
const KEEP_CHARS: usize = 400;

/// One parsed table: id → text.
pub type Table = HashMap<u32, Box<str>>;

/// Parses one table. A damaged table gives what could be read.
pub fn parse_table(data: &[u8], kind: TableKind) -> Table {
    let mut out = Table::new();
    let le32 = |at: usize| data.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (Some(count), Some(size)) = (le32(0), le32(4)) else { return out };
    let count = count as usize;
    let dir_end = 8usize.saturating_add(count.saturating_mul(8));
    if dir_end > data.len() {
        return out;
    }
    let base = dir_end;
    let end = base.saturating_add(size as usize).min(data.len());
    out.reserve(count.min(1 << 20));
    for i in 0..count {
        let (Some(id), Some(off)) = (le32(8 + i * 8), le32(12 + i * 8)) else { break };
        let at = base.saturating_add(off as usize);
        if at >= end {
            continue;
        }
        let bytes = match kind {
            TableKind::Strings => {
                let rest = &data[at..end];
                let n = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
                &rest[..n]
            }
            _ => {
                let Some(len) = le32(at) else { continue };
                let from = at + 4;
                let to = from.saturating_add(len as usize).min(end);
                if from > to {
                    continue;
                }
                &data[from..to]
            }
        };
        let text = decode(bytes);
        let kept: String = if kind != TableKind::Strings && text.chars().count() > KEEP_CHARS {
            text.chars().take(KEEP_CHARS).collect()
        } else {
            text.into_owned()
        };
        out.insert(id, kept.into_boxed_str());
    }
    out
}

/// The three tables of a localized plugin in one language; `None` where the file is missing.
#[derive(Debug, Clone, Default)]
pub struct LocalTables {
    pub tables: [Option<Table>; 3],
}

impl LocalTables {
    /// Tables found (0..=3).
    pub fn found(&self) -> u8 {
        self.tables.iter().filter(|t| t.is_some()).count() as u8
    }

    /// The text of `id`: its own table first, then the others (tools put some names elsewhere).
    pub fn get(&self, kind: TableKind, id: u32) -> Option<&str> {
        if let Some(Some(t)) = self.tables.get(kind.index())
            && let Some(s) = t.get(&id)
        {
            return Some(s);
        }
        self.tables.iter().flatten().find_map(|t| t.get(&id)).map(|s| &**s)
    }
}

/// Writes a table (tests and fixtures).
pub fn write_table(kind: TableKind, items: &[(u32, &str)]) -> Vec<u8> {
    let mut data = Vec::new();
    let mut dir = Vec::new();
    for (id, text) in items {
        dir.extend_from_slice(&id.to_le_bytes());
        dir.extend_from_slice(&(data.len() as u32).to_le_bytes());
        match kind {
            TableKind::Strings => {
                data.extend_from_slice(text.as_bytes());
                data.push(0);
            }
            _ => {
                data.extend_from_slice(&((text.len() + 1) as u32).to_le_bytes());
                data.extend_from_slice(text.as_bytes());
                data.push(0);
            }
        }
    }
    let mut out = Vec::new();
    out.extend_from_slice(&(items.len() as u32).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&dir);
    out.extend_from_slice(&data);
    out
}
