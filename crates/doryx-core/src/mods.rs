//! Mods: folder scan, `meta.ini` loading and MO2's priority resolution
//! (`ModInfo::updateFromDisc` + `Profile::refreshModStatus`).

use std::path::{Path, PathBuf};

use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;

use crate::metaini::MetaIni;
use crate::modlist::{ModListLine, ModListPrefix};
use crate::text::{cmp_fold, eq_fold, fold_case};
use crate::{Error, Result};

/// What kind of entry a mod is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ModKind {
    /// A normal mod folder.
    Regular,
    /// A folder named `*_separator` (case-sensitive, like MO2's regex). Separators
    /// are mapped into the VFS like regular mods when enabled.
    Separator,
    /// A folder named `*backup` / `*backupN` (case-sensitive). Never written to
    /// `modlist.txt`, always disabled, placed above all regular mods.
    Backup,
    /// An unmanaged plugin found directly in the game's Data folder
    /// (`DLC: X`, `Creation Club: X`, `Unmanaged: X`); always enabled.
    Foreign,
}

impl ModKind {
    /// MO2's folder classification: backup first, then separator.
    pub fn from_folder_name(name: &str) -> ModKind {
        if is_backup_name(name) {
            ModKind::Backup
        } else if name.ends_with("_separator") {
            ModKind::Separator
        } else {
            ModKind::Regular
        }
    }
}

/// `.*backup[0-9]*` (anchored, case-sensitive).
pub fn is_backup_name(name: &str) -> bool {
    name.trim_end_matches(|c: char| c.is_ascii_digit())
        .ends_with("backup")
}

/// One mod as shown in the mod list.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModEntry {
    /// Folder name (the key used in `modlist.txt`).
    pub name: String,
    /// Name for display: separators without the `_separator` suffix.
    pub display_name: String,
    /// Entry kind.
    pub kind: ModKind,
    /// Convenience flag for `kind == Separator`.
    pub is_separator: bool,
    /// Priority: 0 is the lowest (the last line of `modlist.txt`); a higher priority
    /// wins file conflicts.
    pub priority: u32,
    /// Enabled in this profile.
    pub enabled: bool,
    /// Mod folder; `None` for foreign mods.
    pub path: Option<PathBuf>,
    /// For foreign mods: the plugin file in the game's Data folder.
    pub reference_file: Option<PathBuf>,
    /// Listed in `modlist.txt` (false = new mod inserted at the top).
    pub in_modlist: bool,
    /// Parsed `meta.ini`; `None` when the file does not exist.
    pub meta: Option<MetaIni>,
    /// Read error for an existing but unreadable `meta.ini`.
    pub meta_error: Option<String>,
}

/// What `modlist.txt` resolution found.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModListReport {
    /// Mod lines in the file (after skipping comments).
    pub lines: usize,
    /// Names in the file with no matching mod (dropped; MO2 rewrites the file).
    pub unknown: Vec<String>,
    /// Exact duplicate lines (ignored).
    pub duplicates: Vec<String>,
    /// Lines naming a backup or `overwrite` (ignored: automatic priority).
    pub automatic: Vec<String>,
    /// Mods on disk missing from the file, inserted at the top (highest priority).
    pub inserted: Vec<String>,
    /// MO2 would rewrite `modlist.txt` after loading.
    pub needs_rewrite: bool,
}

/// A mod folder found on disk, before priority resolution.
#[derive(Debug, Clone, Serialize)]
pub struct ModFolder {
    /// Folder name.
    pub name: String,
    /// Full path.
    pub path: PathBuf,
}

/// Lists mod folders like `QDir(Dirs | NoDotAndDotDot)`: directories only, hidden
/// ones skipped.
pub fn scan_mod_folders(mods_dir: &Path) -> Result<Vec<ModFolder>> {
    let rd = std::fs::read_dir(mods_dir).map_err(|e| Error::io(mods_dir, e))?;
    let mut out = Vec::new();
    for entry in rd {
        let entry = entry.map_err(|e| Error::io(mods_dir, e))?;
        let Ok(ft) = entry.file_type() else { continue };
        let path = entry.path();
        let is_dir = ft.is_dir() || (ft.is_symlink() && path.is_dir());
        // DXMod's own service folders inside the mods dir (e.g. `.dxmod-replaced`, the
        // cross-volume backup of replaced mods) are never mods, even if the hidden flag is lost.
        let service = entry.file_name().to_string_lossy().starts_with(".dxmod-");
        if !is_dir || service || is_hidden(&entry) {
            continue;
        }
        out.push(ModFolder {
            name: entry.file_name().to_string_lossy().into_owned(),
            path,
        });
    }
    Ok(out)
}

#[cfg(windows)]
fn is_hidden(entry: &std::fs::DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    entry
        .metadata()
        .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
}

#[cfg(not(windows))]
fn is_hidden(entry: &std::fs::DirEntry) -> bool {
    entry.file_name().to_string_lossy().starts_with('.')
}

/// A foreign (unmanaged) mod derived from a plugin in the game's Data folder.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForeignMod {
    /// Internal name: `DLC: X`, `Creation Club: X` or `Unmanaged: X`.
    pub name: String,
    /// The plugin file.
    pub reference_file: PathBuf,
}

/// Unmanaged plugins in the game's Data folder (`SkyrimSEUnmangedMods::mods`): every
/// `*.esp/esm/esl` except `Skyrim.esm` and `Update.esm`. DLC and CC plugins get the
/// `DLC: ` / `Creation Club: ` prefix, others `Unmanaged: `.
pub fn scan_foreign_mods(data_dir: &Path, dlc: &[&str], cc: &[String]) -> Vec<ForeignMod> {
    let Ok(rd) = std::fs::read_dir(data_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let file_name = entry.file_name().to_string_lossy().into_owned();
        let lower = fold_case(&file_name);
        if !(lower.ends_with(".esp") || lower.ends_with(".esm") || lower.ends_with(".esl")) {
            continue;
        }
        if lower == "skyrim.esm" || lower == "update.esm" {
            continue;
        }
        let base = file_name
            .rsplit_once('.')
            .map_or(file_name.as_str(), |(b, _)| b);
        let prefix = if dlc.iter().any(|d| eq_fold(d, &file_name)) {
            "DLC: "
        } else if cc.iter().any(|c| eq_fold(c, &file_name)) {
            "Creation Club: "
        } else {
            "Unmanaged: "
        };
        out.push(ForeignMod {
            name: format!("{prefix}{base}"),
            reference_file: entry.path(),
        });
    }
    out
}

/// Reads `meta.ini` of every folder in parallel.
pub fn load_meta(folders: &[ModFolder]) -> Vec<(Option<MetaIni>, Option<String>)> {
    folders
        .par_iter()
        .map(|f| {
            let p = f.path.join("meta.ini");
            match std::fs::read(&p) {
                Ok(data) => (Some(MetaIni::parse(&data)), None),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (None, None),
                Err(e) => (None, Some(e.to_string())),
            }
        })
        .collect()
}

struct Candidate {
    name: String,
    kind: ModKind,
    path: Option<PathBuf>,
    reference_file: Option<PathBuf>,
    meta: Option<MetaIni>,
    meta_error: Option<String>,
}

/// Port of `Profile::refreshModStatus`. `lines` is `modlist.txt` in file order.
/// Returns the mods sorted by ascending priority and a report.
///
/// * Lines are matched to mods case-insensitively; exact duplicates are ignored
///   (a case-variant duplicate only updates the enabled flag, as in MO2).
/// * The first listed line gets the highest priority.
/// * Mods missing from the file go above all listed ones, in name order; foreign
///   mods missing from the file go below everything.
/// * Backups always come last (above regular mods) and are disabled.
pub fn resolve_mod_list(
    lines: &[ModListLine],
    folders: Vec<ModFolder>,
    metas: Vec<(Option<MetaIni>, Option<String>)>,
    foreign: Vec<ForeignMod>,
) -> (Vec<ModEntry>, ModListReport) {
    let mut collection: Vec<Candidate> = folders
        .into_iter()
        .zip(metas)
        .map(|(f, (meta, meta_error))| Candidate {
            kind: ModKind::from_folder_name(&f.name),
            name: f.name,
            path: Some(f.path),
            reference_file: None,
            meta,
            meta_error,
        })
        .chain(foreign.into_iter().map(|f| Candidate {
            name: f.name,
            kind: ModKind::Foreign,
            path: None,
            reference_file: Some(f.reference_file),
            meta: None,
            meta_error: None,
        }))
        .collect();
    collection.sort_by(|a, b| cmp_fold(&a.name, &b.name));

    let mut by_name: FxHashMap<String, usize> = FxHashMap::default();
    for (i, c) in collection.iter().enumerate() {
        by_name.insert(fold_case(&c.name).into_owned(), i);
    }

    let n = collection.len();
    let mut enabled = vec![false; n];
    let mut prio: Vec<i64> = vec![-1; n];
    let mut report = ModListReport {
        lines: lines.len(),
        ..ModListReport::default()
    };
    let mut names_read: FxHashSet<&str> = FxHashSet::default();
    let mut index: i64 = 0;

    for line in lines {
        if !names_read.insert(line.name.as_str()) {
            report.duplicates.push(line.name.clone());
            continue;
        }
        if eq_fold(&line.name, "overwrite") {
            report.automatic.push(line.name.clone());
            report.needs_rewrite = true;
            continue;
        }
        let Some(&i) = by_name.get(fold_case(&line.name).as_ref()) else {
            report.unknown.push(line.name.clone());
            report.needs_rewrite = true;
            continue;
        };
        if collection[i].kind == ModKind::Backup {
            report.automatic.push(line.name.clone());
            report.needs_rewrite = true;
            continue;
        }
        enabled[i] = line.prefix != ModListPrefix::Disabled;
        if prio[i] == -1 {
            prio[i] = index;
            index += 1;
        }
    }

    let num_known = index;
    let mut top_insert: i64 = 0;
    let mut in_modlist = vec![true; n];
    for (i, c) in collection.iter().enumerate() {
        if c.kind == ModKind::Foreign {
            enabled[i] = true;
        }
        if prio[i] != -1 {
            prio[i] = num_known - prio[i] - 1;
            continue;
        }
        in_modlist[i] = false;
        match c.kind {
            ModKind::Foreign => {
                top_insert -= 1;
                prio[i] = top_insert;
            }
            ModKind::Backup => continue,
            _ => {
                prio[i] = index;
                index += 1;
            }
        }
        report.inserted.push(c.name.clone());
        report.needs_rewrite = true;
    }
    if top_insert < 0 {
        for (i, c) in collection.iter().enumerate() {
            if c.kind != ModKind::Backup {
                prio[i] -= top_insert;
            }
        }
    }
    let mut backup_prio = collection
        .iter()
        .filter(|c| c.kind != ModKind::Backup)
        .count() as i64;
    for (i, c) in collection.iter().enumerate() {
        if c.kind == ModKind::Backup {
            prio[i] = backup_prio;
            backup_prio += 1;
            enabled[i] = false;
        }
    }

    let mut mods: Vec<ModEntry> = collection
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let display_name = match c.kind {
                ModKind::Separator => c.name.trim_end_matches("_separator").to_string(),
                _ => c.name.clone(),
            };
            ModEntry {
                display_name,
                is_separator: c.kind == ModKind::Separator,
                kind: c.kind,
                priority: prio[i].max(0) as u32,
                enabled: enabled[i],
                path: c.path,
                reference_file: c.reference_file,
                in_modlist: in_modlist[i],
                meta: c.meta,
                meta_error: c.meta_error,
                name: c.name,
            }
        })
        .collect();
    mods.sort_by_key(|m| m.priority);
    (mods, report)
}

/// The `modlist.txt` lines MO2 would write for `mods` (highest priority first,
/// backups skipped).
pub fn modlist_lines(mods: &[ModEntry]) -> Vec<(&str, ModListPrefix)> {
    let mut sorted: Vec<&ModEntry> = mods.iter().filter(|m| m.kind != ModKind::Backup).collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.priority));
    sorted
        .into_iter()
        .map(|m| {
            let prefix = match (m.kind, m.enabled) {
                (ModKind::Foreign, _) => ModListPrefix::Foreign,
                (_, true) => ModListPrefix::Enabled,
                (_, false) => ModListPrefix::Disabled,
            };
            (m.name.as_str(), prefix)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modlist::{parse_modlist, serialize_modlist};

    fn folder(name: &str) -> ModFolder {
        ModFolder {
            name: name.into(),
            path: PathBuf::from(format!("C:/mods/{name}")),
        }
    }

    fn resolve(file: &str, names: &[&str], foreign: &[&str]) -> (Vec<ModEntry>, ModListReport) {
        let folders: Vec<ModFolder> = names.iter().map(|n| folder(n)).collect();
        let metas = vec![(None, None); folders.len()];
        let foreign = foreign
            .iter()
            .map(|n| ForeignMod {
                name: n.to_string(),
                reference_file: PathBuf::from(n),
            })
            .collect();
        resolve_mod_list(&parse_modlist(file.as_bytes()), folders, metas, foreign)
    }

    fn order(mods: &[ModEntry]) -> Vec<(&str, u32, bool)> {
        mods.iter()
            .map(|m| (m.name.as_str(), m.priority, m.enabled))
            .collect()
    }

    #[test]
    fn classification() {
        assert_eq!(
            ModKind::from_folder_name("Mods_separator"),
            ModKind::Separator
        );
        assert_eq!(
            ModKind::from_folder_name("Mods_Separator"),
            ModKind::Regular
        );
        assert_eq!(ModKind::from_folder_name("SkyUI_backup2"), ModKind::Backup);
        assert_eq!(
            ModKind::from_folder_name("x_separator_backup"),
            ModKind::Backup
        );
        assert_eq!(ModKind::from_folder_name("Backup Tool"), ModKind::Regular);
    }

    #[test]
    fn top_line_is_highest_priority() {
        let (mods, report) = resolve("# header\r\n+A\r\n-B\r\n+C\r\n", &["C", "B", "A"], &[]);
        assert_eq!(
            order(&mods),
            [("C", 0, true), ("B", 1, false), ("A", 2, true)]
        );
        assert!(!report.needs_rewrite);
    }

    #[test]
    fn unknown_duplicate_overwrite_and_new_mods() {
        let (mods, report) = resolve(
            "+A\r\n+Ghost\r\n-A\r\n+overwrite\r\n+b\r\n-Sep_separator\r\n",
            &["A", "B", "New2", "New1", "Sep_separator", "Old_backup"],
            &["DLC: Dawnguard"],
        );
        assert_eq!(report.unknown, ["Ghost"]);
        assert_eq!(report.duplicates, ["A"]);
        assert_eq!(report.automatic, ["overwrite"]);
        assert_eq!(report.inserted, ["DLC: Dawnguard", "New1", "New2"]);
        assert!(report.needs_rewrite);
        // Foreign at the bottom, then the file (reversed), then new mods in name order
        // on top, then backups.
        assert_eq!(
            order(&mods),
            [
                ("DLC: Dawnguard", 0, true),
                ("Sep_separator", 1, false),
                ("B", 2, true),
                ("A", 3, true),
                ("New1", 4, false),
                ("New2", 5, false),
                ("Old_backup", 6, false),
            ]
        );
        assert!(mods[1].is_separator && mods[1].display_name == "Sep");
        assert!(!mods[4].in_modlist && mods[3].in_modlist);
    }

    #[test]
    fn write_round_trip_matches_mo2() {
        let file = "# This file was automatically generated by Mod Organizer.\r\n\
                    *DLC: Dawnguard\r\n+Top\r\n-- Mid_separator\r\n+Bottom\r\n";
        let (mods, report) = resolve(
            file,
            &["Bottom", "- Mid_separator", "Top", "Zip_backup"],
            &["DLC: Dawnguard"],
        );
        assert!(!report.needs_rewrite, "{report:?}");
        let bytes = serialize_modlist(modlist_lines(&mods)).unwrap();
        assert_eq!(String::from_utf8(bytes).unwrap(), file);
    }
}
