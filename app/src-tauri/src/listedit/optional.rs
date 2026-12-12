//! MO2 parity, part 3 stage 2: «необязательные» plugins (MO2's «Optional ESPs» tab,
//! `_refs\modorganizer\src\modinfodialogesps.cpp`; contract: `listModPlugins`,
//! `setPluginOptional`).
//!
//! A plugin in the root of a mod's folder reaches Data; one in any sub-folder of it does not (it
//! is «необязательный»). MO2 makes a plugin optional by renaming `<mod>\X.esp` to
//! `<mod>\optional\X.esp` (creating `optional`) and brings it back by moving it to the mod root.
//!
//! **`listModPlugins(modId)`** (read-only, works while MO2 runs): every `.esp` / `.esm` / `.esl` of
//! the mod's folder, recursively (hidden files and folders, `*.mohidden`, left out); a root plugin
//! has `optional: false` and `active` = enabled in the active profile's plugin list; a plugin in
//! a sub-folder `optional: true`, `active: null`. Paths are relative with `\`; root plugins first,
//! then by name. Refused (Russian): Overwrite, separators, rows without a folder, unknown ids.
//!
//! **`setPluginOptional(modId, path, optional)`**: `true` moves `<mod>\X.esp` to
//! `<mod>\optional\X.esp`, `false` moves a plugin of a sub-folder to the mod root. Refused (Russian,
//! nothing changed): a path that could leave the folder (`..`, a drive…), a file that is no plugin,
//! a plugin that is not there or already where it should go, a taken name at the target (never
//! written over), and every write refusal of the list edits (MO2, the game or a program running,
//! a service profile, an install, «Охотник»…). The move is a write-through rename (a hard link of
//! «Склад без дублей» stays one and its records follow). The plugin list is rebuilt from the
//! folders and written, as MO2 does: a plugin made optional leaves the list (and `plugins.txt` /
//! `loadorder.txt`); one brought back joins it at the end, switched off (MO2 adds new plugins
//! inactive at the end). A plugin brought back leaves no empty folders behind: the
//! sub-folders it came from (`optional`, `optional\sub`…) that are empty after the move go, up to
//! the mod root (MO2 keeps them; asked for at the live check of 08.12). The session follows
//! (conflict index, «Данные», plugins, `mods-changed`, the smart sort). One «Машина времени» event (`edit`); the move is kept in the timeline's
//! list edits, so a restore of a snapshot from before it puts the plugin back
//! ([`crate::timeline::edits::plugin_moves_since`]).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use doryx_core::ModKind;
use doryx_core::text::fold_case;
use serde::Serialize;

use super::hidden::{SECTION, is_hidden_name, rename_entry};
use super::overwrite::clean_rel;
use super::{no_folder, row_of};
use crate::api::TimelineEventKind;
use crate::backup::reason;
use crate::error::{AppError, AppResult};
use crate::plugins::commit_plugins;
use crate::state::{Core, Session};

/// The folder MO2 moves optional plugins into.
pub const OPTIONAL_DIR: &str = "optional";
/// Refusals.
pub const OVERWRITE: &str = "Overwrite — не мод: «необязательные» плагины бывают только у модов.";
pub const HUNT: &str = "Идёт поиск виновника вылета («Охотник»): он проверяет моды по их папкам — переносить \
     плагины можно после окончания поиска.";

/// `ModPluginFile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModPluginFile {
    /// The file name, e.g. `X.esp`.
    pub name: String,
    /// Relative to the mod's folder, `\`.
    pub path: String,
    /// Not in the mod root.
    pub optional: bool,
    /// Enabled in the active profile's plugin list; `None` for optional plugins.
    pub active: Option<bool>,
}

/// `PluginMoveResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginMoveResult {
    /// The plugin's new path inside the mod, `\`.
    pub path: String,
    pub message: String,
    pub timeline_event_id: Option<String>,
}

/// A plugin file name (`.esp`, `.esm`, `.esl`, any case).
fn is_plugin(name: &str) -> bool {
    let l = name.to_lowercase();
    l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl")
}

/// Every plugin below `dir` (relative, `\`), hidden files and folders left out.
fn plugins_below(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, prefix)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if is_hidden_name(&name) {
                continue;
            }
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}\\{name}") };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push((e.path(), rel));
            } else if is_plugin(&name) && e.path().is_file() {
                out.push(rel);
            }
        }
    }
    out
}

/// The mod's folder name, its shown name and folder, for `mod_id` (refusals: see the module docs).
fn mod_dir(s: &Session, mod_id: i64) -> AppResult<(String, String, PathBuf, bool)> {
    if mod_id < 0 {
        return Err(AppError::new(OVERWRITE));
    }
    let id = u32::try_from(mod_id).map_err(|_| AppError::new(crate::uninstall::GONE))?;
    let row = row_of(s, id)?;
    match row.kind {
        ModKind::Separator => return Err(AppError::new(SECTION)),
        ModKind::Foreign => return Err(no_folder(&row.display)),
        ModKind::Regular | ModKind::Backup => {}
    }
    let dir = row.dir.clone().ok_or_else(|| no_folder(&row.display))?;
    let enabled = s.profile.mods.get(row.index).is_some_and(|m| m.enabled);
    Ok((row.name, row.display, dir, enabled))
}

/// A checked move: the mod, the plugin's path now and where it goes (relative, `\`).
struct Move {
    name: String,
    display: String,
    dir: PathBuf,
    enabled: bool,
    file: String,
    from: String,
    to: String,
}

/// `rel` (an existing path below `dir`, `\`) as its folders and file are spelled on disk.
fn disk_spelling(dir: &Path, rel: &str) -> String {
    let mut cur = dir.to_path_buf();
    let mut out: Vec<String> = Vec::new();
    for part in rel.split('\\') {
        let found = fs::read_dir(&cur)
            .ok()
            .and_then(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .find(|n| fold_case(n) == fold_case(part))
            })
            .unwrap_or_else(|| part.to_string());
        cur = cur.join(&found);
        out.push(found);
    }
    out.join("\\")
}

/// Checks a move against the folder as it is now (see the module docs).
fn check_move(s: &Session, mod_id: i64, path: &str, optional: bool) -> AppResult<Move> {
    let (name, display, dir, enabled) = mod_dir(s, mod_id)?;
    let rel = clean_rel(path).ok_or_else(|| {
        AppError::new(format!(
            "Путь «{path}» указывает за пределы папки мода «{display}» — такой путь не принимается."
        ))
    })?;
    if !is_plugin(rel.rsplit('\\').next().unwrap_or(&rel)) {
        return Err(AppError::new(format!(
            "«{path}» — не плагин: убрать из игры и вернуть можно только файлы .esp, .esm и .esl."
        )));
    }
    if !dir.join(&rel).is_file() {
        return Err(AppError::new(format!(
            "Плагина «{rel}» в моде «{display}» нет — обновите список."
        )));
    }
    // The path as it is spelled on disk (the UI may send another case).
    let rel = disk_spelling(&dir, &rel);
    let file = rel.rsplit('\\').next().unwrap_or(&rel).to_string();
    let in_root = !rel.contains('\\');
    if optional && !in_root {
        return Err(AppError::new(format!("Плагин «{rel}» уже необязательный — он не в корне мода.")));
    }
    if !optional && in_root {
        return Err(AppError::new(format!("Плагин «{rel}» уже в корне мода.")));
    }
    let to = if optional { format!("{OPTIONAL_DIR}\\{file}") } else { file.clone() };
    if fs::symlink_metadata(dir.join(&to)).is_ok() {
        return Err(AppError::new(format!(
            "В моде «{display}» уже есть «{to}» — переименуйте один из файлов вручную."
        )));
    }
    Ok(Move { name, display, dir, enabled, file, from: rel, to })
}

impl Core {
    /// `listModPlugins`: see the module docs. Read-only.
    pub fn list_mod_plugins(&self, mod_id: i64) -> AppResult<Vec<ModPluginFile>> {
        self.wait_ready();
        let (dir, active) = self.with_session(|s| {
            let (_, _, dir, _) = mod_dir(s, mod_id)?;
            let active: Vec<String> = s
                .plugins
                .plugins
                .iter()
                .filter(|p| p.active)
                .map(|p| fold_case(&p.name).into_owned())
                .collect();
            Ok((dir, active))
        })?;
        let mut out: Vec<ModPluginFile> = plugins_below(&dir)
            .into_iter()
            .map(|path| {
                let name = path.rsplit('\\').next().unwrap_or(&path).to_string();
                let optional = path.contains('\\');
                let on = !optional && active.iter().any(|a| a.as_str() == fold_case(&name).as_ref());
                ModPluginFile { active: (!optional).then_some(on), name, path, optional }
            })
            .collect();
        out.sort_by(|a, b| {
            a.optional
                .cmp(&b.optional)
                .then_with(|| fold_case(&a.name).cmp(&fold_case(&b.name)))
                .then_with(|| fold_case(&a.path).cmp(&fold_case(&b.path)))
        });
        Ok(out)
    }

    /// `setPluginOptional`: see the module docs.
    pub fn set_plugin_optional(self: &Arc<Self>, mod_id: i64, path: &str, optional: bool) -> AppResult<PluginMoveResult> {
        self.wait_ready();
        self.with_session(|s| check_move(s, mod_id, path, optional).map(drop))?;
        let mut op = self.timeline_op(TimelineEventKind::Edit);
        let inst = match self.op_refusal() {
            Ok(i) => i,
            Err(e) => {
                op.discard();
                return Err(e);
            }
        };
        let _install = self.le_install()?;
        let guard = self.begin_list_write()?;
        let done = match self.with_session_mut(|s| Ok(self.op_move_locked(s, mod_id, path, optional))) {
            Ok(d) => d,
            Err(e) => Err((e, false)),
        };
        let m = match done {
            Ok(m) => m,
            Err((e, changed)) => {
                if changed {
                    op.always();
                    drop(op);
                    drop(guard);
                    self.le_changed();
                } else {
                    op.discard();
                }
                return Err(e);
            }
        };
        // The restore of an earlier snapshot puts the plugin back (recorded before the event).
        self.timeline_note_move(&inst, &m.name, &m.from, &m.to);
        if let Err(e) = self.dedup_follow_move(&inst, &m.name, &m.from, &m.to) {
            self.log(&format!("optional plugins: «Склад» records not renamed: {e}"));
        }
        let (title, message) = if optional {
            (
                format!("Плагин «{}» убран из игры («{}»)", m.file, m.display),
                format!("«{}» убран из игры: лежит в «{}\\{OPTIONAL_DIR}»", m.file, m.display),
            )
        } else {
            (
                format!("Плагин «{}» возвращён в игру («{}»)", m.file, m.display),
                if m.enabled {
                    format!("«{}» снова в игре — включите его в «Плагинах»", m.file)
                } else {
                    format!("«{}» снова в корне мода — включите мод «{}», и плагин появится в «Плагинах»", m.file, m.display)
                },
            )
        };
        op.fresh();
        op.set_title(title);
        op.set_detail(Some(format!("{}: {} → {}", m.display, m.from, m.to)));
        let event = op.finish();
        drop(guard);
        {
            let mut sizes = crate::state::lock(&self.size_cache);
            sizes.remove(&m.dir);
        }
        self.log(&format!("optional plugins: «{}» {} -> {}", m.name, m.from, m.to));
        self.le_changed();
        Ok(PluginMoveResult { path: m.to, message, timeline_event_id: event.map(|e| e.id) })
    }

    /// The write refusals before the session lock: those of every list edit and «Охотник».
    fn op_refusal(&self) -> AppResult<Arc<doryx_core::Instance>> {
        self.le_refusal()?;
        let inst = self.with_session(|s| Ok(s.instance.clone()))?;
        if self.le_hunt(&inst) {
            return Err(AppError::new(HUNT));
        }
        Ok(inst)
    }

    /// The move under the session lock: refusals and checks again, the profile backup (the
    /// timeline notes the state before), the rename, the session and the plugin files. An error
    /// says whether the build changed anyway (`true`: the rename could not be undone).
    fn op_move_locked(&self, s: &mut Session, mod_id: i64, path: &str, optional: bool) -> Result<Move, (AppError, bool)> {
        let plain = |e: AppError| (e, false);
        self.le_refusal_in(s).map_err(plain)?;
        if self.le_hunt(&s.instance) {
            return Err(plain(AppError::new(HUNT)));
        }
        let m = check_move(s, mod_id, path, optional).map_err(plain)?;
        self.backup_profile_strict(s, reason::LIST_EDIT).map_err(plain)?;
        let (from, to) = (m.dir.join(&m.from), m.dir.join(&m.to));
        let made_dir = optional && !m.dir.join(OPTIONAL_DIR).exists();
        if let Some(parent) = to.parent()
            && let Err(e) = fs::create_dir_all(parent)
        {
            return Err(plain(AppError::new(format!("Не удалось создать папку {}: {e}", parent.display()))));
        }
        if let Err(e) = rename_entry(&from, &to) {
            if made_dir {
                let _ = fs::remove_dir(m.dir.join(OPTIONAL_DIR));
            }
            let why = if e.kind() == io::ErrorKind::AlreadyExists {
                format!("В моде «{}» уже есть «{}» — переименуйте один из файлов вручную.", m.display, m.to)
            } else {
                format!("Плагин «{}» не перенесён: {e} (возможно, файл открыт другой программой).", m.from)
            };
            return Err(plain(AppError::new(why)));
        }
        // The folders changed: plugins rebuilt from them, the lists written as MO2 writes them.
        self.ow_session_follows(s, std::slice::from_ref(&m.dir));
        let list = s.plugins.clone();
        if let Err(e) = commit_plugins(s, list) {
            let back = rename_entry(&to, &from).is_ok();
            if back && made_dir {
                let _ = fs::remove_dir(m.dir.join(OPTIONAL_DIR));
            }
            self.ow_session_follows(s, std::slice::from_ref(&m.dir));
            let text = if back {
                "Плагин возвращён на место, ничего не изменено.".to_string()
            } else {
                format!("Плагин остался в «{}» — верните его сами.", to.display())
            };
            return Err((AppError::new(format!("Не удалось записать список плагинов: {e}. {text}")), !back));
        }
        // Back in the root and the lists written: the sub-folders it left, now empty, go (only
        // after the write, so the move back above always finds its folder).
        if !optional {
            remove_empty_parents(&m.dir, &from);
        }
        Ok(m)
    }
}

/// Removes the folders of `file` (a path below `root`) that are empty now, from its own folder
/// up to `root` itself (never removed). `fs::remove_dir` only removes an empty folder, never
/// recursively; the first folder that stays (not empty, busy, gone) ends it, quietly.
fn remove_empty_parents(root: &Path, file: &Path) {
    let mut cur = file.parent();
    while let Some(dir) = cur {
        if dir == root || !dir.starts_with(root) || fs::remove_dir(dir).is_err() {
            break;
        }
        cur = dir.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_names() {
        assert!(is_plugin("A.ESP") && is_plugin("b.esm") && is_plugin("Мод.esl"));
        assert!(!is_plugin("a.esp.mohidden") && !is_plugin("a.bsa") && !is_plugin("esp"));
    }
}
