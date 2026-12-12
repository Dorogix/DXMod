//! MO2 parity, part 2: hidden files (contract «MO2 parity, part 2»: `setFilesHidden`,
//! `listHiddenFiles`).
//!
//! MO2 hides a file or a folder of a mod by renaming it to `<name>.mohidden` and back
//! (`FileTree::toggleVisibility`, the mod's «Filetree» tab). The VFS (`skip_file_suffixes`,
//! default `.mohidden`), the conflict index and so «Данные», the plugin list and the preflight
//! walk with the instance's skip suffixes, so a hidden file is not there for the game. A hidden
//! folder keeps its files under the folder's new name, as in MO2 (the game no longer finds them
//! at their path). The preflight's «скрыть файлы» fix hides the same way ([`rename_entry`]).
//!
//! **`setFilesHidden(items, hidden)`**: `path` is relative to the mod's folder, without
//! `.mohidden`. Refused (Russian, nothing changed): an empty selection, Overwrite (`modId` < 0:
//! its files are moved, not hidden), separators, rows without a folder, unknown ids, a path that
//! could leave the mod's folder (`..`, a drive…), and every write refusal of the list edits (MO2,
//! the game, a tool…, «Охотник»). Skipped and named (`<mod>\<path>`): a target that exists
//! already (never renamed over), a path that is not there, the mod's `meta.ini`, an entry another
//! program holds. An entry already in the wanted state is left as it is. The rename is
//! write-through and keeps a hard link a hard link: «Склад без дублей» learns the new names
//! ([`Core::dedup_follow_hidden`]). Deeper paths are renamed first, so a file hidden inside a
//! hidden folder and the folder come back together. No «Машина времени» event (the lists do not
//! change); the session follows: conflict index, «Данные», plugins, `mods-changed`, the smart
//! sort.
//!
//! **`listHiddenFiles(modId)`** (read-only): the mod's hidden files and folders, relative, without
//! the suffix, sorted; `[]` for a row without a folder and for Overwrite.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use doryx_core::ModKind;
use doryx_core::text::{eq_fold, fold_case};
use serde::{Deserialize, Serialize};

use super::overwrite::clean_rel;
use super::{no_folder, row_of};
use crate::error::{AppError, AppResult};
use crate::state::Core;
use crate::timeline::store::durable_rename_dir;

/// MO2's hidden files and folders (`ModInfo::s_HiddenExt`).
pub const HIDDEN_SUFFIX: &str = ".mohidden";
/// Names a message lists per reason before «и ещё N».
const NAMES_IN_TEXT: usize = 5;
/// `skipped` at most.
pub const SKIPPED_MAX: usize = 20;
/// `ERROR_ALREADY_EXISTS`, `ERROR_FILE_EXISTS`: the target appeared meanwhile.
const EXISTS: [i32; 2] = [183, 80];

/// Refusals.
pub const OVERWRITE: &str = "Файлы Overwrite не скрывают — перенесите их в мод или уберите кнопками Overwrite.";
pub const SECTION: &str = "Это раздел — у него нет своих файлов.";
pub const NOTHING: &str = "Не выбран ни один файл.";

/// One row of `setFilesHidden`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HiddenItem {
    /// `ModRow.id`; Overwrite's -1 is refused.
    pub mod_id: i64,
    /// Relative to the mod's folder, without `.mohidden`.
    pub path: String,
}

/// What `setFilesHidden` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HiddenResult {
    pub changed: usize,
    pub skipped: Vec<String>,
    pub message: String,
}

/// Whether MO2 hides `name` (ends with `.mohidden`, any case).
pub(crate) fn is_hidden_name(name: &str) -> bool {
    let n = name.len();
    n >= HIDDEN_SUFFIX.len()
        && name.is_char_boundary(n - HIDDEN_SUFFIX.len())
        && name[n - HIDDEN_SUFFIX.len()..].eq_ignore_ascii_case(HIDDEN_SUFFIX)
}

/// `name` without `.mohidden` (`None`: not hidden, or nothing before the suffix).
pub(crate) fn strip_hidden(name: &str) -> Option<&str> {
    (is_hidden_name(name) && name.len() > HIDDEN_SUFFIX.len()).then(|| &name[..name.len() - HIDDEN_SUFFIX.len()])
}

/// `<path>.mohidden`.
pub(crate) fn hidden_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(HIDDEN_SUFFIX);
    PathBuf::from(s)
}

/// Renames the file or folder `from` to `to` the MO2 way, never over an existing entry
/// (`AlreadyExists`): write-through; a hard link stays a hard link.
pub(crate) fn rename_entry(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    durable_rename_dir(from, to).map_err(|e| {
        if e.raw_os_error().is_some_and(|c| EXISTS.contains(&c)) {
            io::Error::new(io::ErrorKind::AlreadyExists, e)
        } else {
            e
        }
    })
}

/// «a, b, c и ещё N».
fn names_text(list: &[String]) -> String {
    let shown: Vec<&str> = list.iter().take(NAMES_IN_TEXT).map(String::as_str).collect();
    let mut s = shown.join(", ");
    if list.len() > NAMES_IN_TEXT {
        s.push_str(&format!(" и ещё {}", list.len() - NAMES_IN_TEXT));
    }
    s
}

/// A checked row: the mod's folder name and folder, the cleaned path.
struct Item {
    name: String,
    dir: PathBuf,
    rel: String,
}

/// Why entries were left as they were.
#[derive(Default)]
struct Skips {
    clash: Vec<String>,
    missing: Vec<String>,
    meta: Vec<String>,
    failed: Vec<(String, String)>,
}

impl Skips {
    fn paths(&self) -> Vec<String> {
        self.clash
            .iter()
            .chain(self.failed.iter().map(|(p, _)| p))
            .chain(&self.missing)
            .chain(&self.meta)
            .take(SKIPPED_MAX)
            .cloned()
            .collect()
    }

    fn text(&self, hidden: bool) -> String {
        let mut parts = Vec::new();
        let mut add = |list: &[String], why: &str| {
            if !list.is_empty() {
                parts.push(format!("{} — {why} ({})", list.len(), names_text(list)));
            }
        };
        add(
            &self.clash,
            if hidden {
                "рядом уже есть скрытый файл с тем же именем"
            } else {
                "рядом уже есть файл с тем же именем"
            },
        );
        add(&self.missing, "их нет в папке мода");
        add(&self.meta, "meta.ini — сведения мода для MO2, его не скрывают");
        let failed: Vec<String> = self.failed.iter().map(|(p, e)| format!("{p}: {e}")).collect();
        add(&failed, "не удалось переименовать, возможно, файл открыт другой программой");
        if parts.is_empty() {
            String::new()
        } else {
            format!(" Не тронуты: {}.", parts.join("; "))
        }
    }
}

impl Core {
    /// The rows of `items`, checked (see the module docs).
    fn hf_check(&self, s: &crate::state::Session, items: &[HiddenItem]) -> AppResult<Vec<Item>> {
        items
            .iter()
            .map(|it| {
                if it.mod_id < 0 {
                    return Err(AppError::new(OVERWRITE));
                }
                let id = u32::try_from(it.mod_id).map_err(|_| AppError::new(crate::uninstall::GONE))?;
                let row = row_of(s, id)?;
                match row.kind {
                    ModKind::Separator => return Err(AppError::new(SECTION)),
                    ModKind::Foreign => return Err(no_folder(&row.display)),
                    ModKind::Regular | ModKind::Backup => {}
                }
                let dir = row.dir.clone().ok_or_else(|| no_folder(&row.display))?;
                let rel = clean_rel(&it.path).ok_or_else(|| {
                    AppError::new(format!(
                        "Путь «{}» указывает за пределы папки мода «{}» — такой путь не принимается.",
                        it.path, row.display
                    ))
                })?;
                Ok(Item { name: row.name, dir, rel })
            })
            .collect()
    }

    /// `setFilesHidden`: see the module docs.
    pub fn set_files_hidden(self: &Arc<Self>, items: &[HiddenItem], hidden: bool) -> AppResult<HiddenResult> {
        self.wait_ready();
        if items.is_empty() {
            return Err(AppError::new(NOTHING));
        }
        self.with_session(|s| self.hf_check(s, items).map(drop))?;
        self.ow_refusal()?;
        let _install = self.le_install()?;
        let (changed, skips, renames, inst) = self.with_session_mut(|s| {
            self.ow_refusal_in(s)?;
            let mut checked = self.hf_check(s, items)?;
            // Deep paths first: a file inside a hidden folder («X.mohidden\Y», as
            // `listHiddenFiles` names it) is renamed before its folder, so «Вернуть все» brings
            // both back (the folder first would take the file's path away); `renames` keeps this
            // order for «Склад».
            checked.sort_by_key(|it| std::cmp::Reverse(it.rel.split('\\').count()));
            let mut skips = Skips::default();
            let mut changed = 0usize;
            // (`<mod>\<path>` as it was named before, hidden now).
            let mut renames: Vec<(String, bool)> = Vec::new();
            let mut touched: Vec<PathBuf> = Vec::new();
            for it in &checked {
                let base = match strip_hidden(&it.rel) {
                    // Already a hidden name: hiding it again would make `.mohidden.mohidden`.
                    Some(_) if hidden => continue,
                    Some(b) => b.to_string(),
                    None => it.rel.clone(),
                };
                let shown = format!("{}\\{base}", it.name);
                if eq_fold(&base, "meta.ini") {
                    skips.meta.push(shown);
                    continue;
                }
                let plain = it.dir.join(&base);
                let hid = hidden_path(&plain);
                let (from, to) = if hidden { (&plain, &hid) } else { (&hid, &plain) };
                let from_here = fs::symlink_metadata(from).is_ok();
                let to_here = fs::symlink_metadata(to).is_ok();
                match (from_here, to_here) {
                    // Already in the wanted state.
                    (false, true) => {}
                    (false, false) => skips.missing.push(shown),
                    (true, true) => skips.clash.push(shown),
                    (true, false) => match rename_entry(from, to) {
                        Ok(()) => {
                            changed += 1;
                            let before = if hidden { base.clone() } else { format!("{base}{HIDDEN_SUFFIX}") };
                            renames.push((format!("{}\\{before}", it.name), hidden));
                            if !touched.contains(&it.dir) {
                                touched.push(it.dir.clone());
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => skips.clash.push(shown),
                        Err(e) => skips.failed.push((shown, e.to_string())),
                    },
                }
            }
            if changed > 0 {
                self.ow_session_follows(s, &touched);
            }
            Ok((changed, skips, renames, s.instance.clone()))
        })?;
        if changed > 0 {
            if let Err(e) = self.dedup_follow_hidden(&inst, &renames) {
                self.log(&format!("hidden files: «Склад» records not renamed: {e}"));
            }
            self.log(&format!("hidden files: {changed} {}", if hidden { "hidden" } else { "shown" }));
            self.le_changed();
        }
        let head = match (hidden, changed) {
            (true, 0) => "Ничего не скрыто".to_string(),
            (false, 0) => "Ничего не возвращено".to_string(),
            (true, n) => format!("Скрыто файлов: {n} — игра и конфликты их больше не видят"),
            (false, n) => format!("Возвращено файлов: {n} — игра снова их видит"),
        };
        Ok(HiddenResult {
            changed,
            skipped: skips.paths(),
            message: format!("{head}.{}", skips.text(hidden)),
        })
    }

    /// `listHiddenFiles`: see the module docs. Read-only.
    pub fn list_hidden_files(&self, mod_id: i64) -> AppResult<Vec<String>> {
        self.wait_ready();
        if mod_id < 0 {
            return Ok(Vec::new());
        }
        let id = u32::try_from(mod_id).map_err(|_| AppError::new(crate::uninstall::GONE))?;
        let dir = self.with_session(|s| Ok(row_of(s, id)?.dir))?;
        Ok(dir.map(|d| hidden_below(&d)).unwrap_or_default())
    }
}

/// The hidden files and folders below `dir` (relative, `\`, without the suffix), sorted.
pub(crate) fn hidden_below(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, prefix)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = |n: &str| if prefix.is_empty() { n.to_string() } else { format!("{prefix}\\{n}") };
            if let Some(base) = strip_hidden(&name) {
                out.push(rel(base));
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push((e.path(), rel(&name)));
            }
        }
    }
    out.sort_by(|a, b| fold_case(a).cmp(&fold_case(b)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_names() {
        assert!(is_hidden_name("a.dds.mohidden"));
        assert!(is_hidden_name("A.DDS.MOHIDDEN"));
        assert!(!is_hidden_name("a.dds"));
        assert!(!is_hidden_name("мод.mohiddeн"));
        assert_eq!(strip_hidden("Папка.MoHidden"), Some("Папка"));
        assert_eq!(strip_hidden(".mohidden"), None);
        assert_eq!(strip_hidden("a.esp"), None);
        assert_eq!(hidden_path(Path::new(r"C:\m\a.esp")), PathBuf::from(r"C:\m\a.esp.mohidden"));
    }
}
