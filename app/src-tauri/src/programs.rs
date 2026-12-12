//! MO2 parity, part 2: own programs — MO2's list `ModOrganizer.ini` `[customExecutables]`
//! (`addExecutable`, `updateExecutable`, `removeExecutable`, `getExecutable`), written as MO2
//! 2.5's `ExecutablesList::store` + Qt `QSettings` write it ([`crate::mo2ini`]): the array keeps
//! its order, a new program is the last entry, every entry's keys stay (the ones DXMod does not
//! know too); a new entry has the keys of the owner's file (`arguments`, `binary` with forward
//! slashes, `hide`, `ownicon`, `steamAppID`, `title`, `toolbar`, `workingDirectory` as typed).
//! A binary or folder left as it was keeps its value as written (a relative `./tools/…` stays).
//!
//! The output mod (MO2's «Create files in mod instead of overwrite») is MO2's: the active
//! profile's `settings.ini` `[custom_overwrites] <title>=<mod>` (MO2 2.5 has no flag of its own
//! in `[customExecutables]` — `EditExecutablesDialog::commitChanges`); it must be a mod of the
//! list (MO2's `checkOutputMods`). A new title moves the program's `[custom_overwrites]` line and
//! `[forced_libraries]` keys with it — in every profile, since the title is the build's (MO2
//! does it in the current one only); a removed program loses them everywhere. Each profile whose
//! `settings.ini` changed gets a «Машина времени» event (no «изменено вне DXMod» later).
//!
//! A `.jar` is run by Java, as MO2's dialog sets it up: `javaw.exe` (`JAVA_HOME`, else `PATH`)
//! is the binary, `-jar "<file>"` goes in front of the arguments, the jar's folder is the working
//! folder. The primary «Играть» entry (`Executable.isPrimary`) cannot be removed.
//!
//! Every write is refused (Russian) while MO2, the game or a tool runs, DXMod is busy, or the open
//! profile is a service one. After a write the session's instance is read again, so
//! `listExecutables`, the launch and the tools' detection see the new list at once.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use doryx_core::Instance;
use doryx_core::profile::ProfileSettings;
use doryx_core::text::eq_fold;
use doryx_install::archive::ini::{IniDoc, escape_value};

use crate::api::{Executable, ExecutableEdit, TimelineEventKind};
use crate::backup::reason;
use crate::error::{AppError, AppResult};
use crate::mo2ini::{ExeEntry, Mo2Ini, entry_set, entry_value};
use crate::state::{Core, Session, is_test_profile};
use crate::timeline::Rec;
use crate::timeline::store::write_durable;
use crate::tools::overwrites::{SECTION as OVERWRITES, escape_key, set_custom_overwrite};

/// Longest title, in characters.
pub const TITLE_MAX: usize = 80;
/// What a program can be.
pub const EXTENSIONS: [&str; 4] = ["exe", "bat", "cmd", "jar"];
/// The section of the forced libraries (`<title>\…` keys).
const FORCED: &str = "forced_libraries";
/// What a service profile refusal says DXMod does not do there.
const SERVICE: &str = "список программ DXMod сейчас не меняет";

pub const PRIMARY: &str = "Это главная кнопка «Играть» — её нельзя убрать";
pub const NO_TITLE: &str = "Введите название программы";
pub const NO_BINARY: &str = "Укажите файл программы";
pub const NOT_PROGRAM: &str = "Это не программа: нужен файл .exe, .bat, .cmd или .jar";
pub const NO_JAVA: &str = "Для .jar нужна Java: установите её или выберите javaw.exe из её папки, а в аргументах \
                           укажите -jar \"<путь к .jar>\"";

fn missing(title: &str) -> AppError {
    AppError::new(format!("Программы «{title}» нет"))
}

/// The index of the entry titled `title` (exact, else ignoring case).
fn find(entries: &[ExeEntry], title: &str) -> Option<usize> {
    let titles: Vec<String> = entries.iter().map(|e| entry_value(e, "title").unwrap_or_default()).collect();
    titles
        .iter()
        .position(|t| t == title)
        .or_else(|| titles.iter().position(|t| eq_fold(t, title)))
}

/// `javaw.exe` of `JAVA_HOME`, else the first one on `PATH`.
fn find_javaw() -> Option<PathBuf> {
    let home = std::env::var_os("JAVA_HOME").map(|h| PathBuf::from(h).join("bin").join("javaw.exe"));
    home.filter(|p| p.is_file()).or_else(|| {
        std::env::var_os("PATH")
            .and_then(|p| std::env::split_paths(&p).map(|d| d.join("javaw.exe")).find(|p| p.is_file()))
    })
}

/// One line, inner whitespace runs as one space, trimmed.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Arguments on one line: a line break (with the spaces around it) becomes one space, the ends
/// are trimmed; spaces inside a line stay as typed (`-title "A  B"` keeps both spaces).
fn args_line(s: &str) -> String {
    s.split(['\r', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A path typed in the editor: absolute, or relative to the instance folder (MO2's working
/// folder).
fn typed_path(inst: &Instance, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw.trim());
    if p.is_absolute() { p } else { inst.dir.join(p) }
}

fn same_path(a: &Path, b: &Path) -> bool {
    eq_fold(
        &doryx_core::paths::absolute(a).to_string_lossy(),
        &doryx_core::paths::absolute(b).to_string_lossy(),
    )
}

/// Profile `settings.ini` bytes with the keys of program `from` in `[custom_overwrites]` and
/// `[forced_libraries]` renamed to `to` (only those keys change, every other byte stays). `None`
/// when there is none.
fn retitle(settings: &[u8], from: &str, to: &str) -> Option<Vec<u8>> {
    let (old, new) = (escape_key(from), escape_key(to));
    let old_prefix = format!("{old}\\").to_ascii_lowercase();
    let mut out = Vec::with_capacity(settings.len() + 16);
    let mut section = String::new();
    let mut changed = false;
    for raw in settings.split_inclusive(|&c| c == b'\n') {
        let text = String::from_utf8_lossy(raw);
        let t = text.trim().trim_start_matches('\u{feff}');
        if t.starts_with('[') && t.ends_with(']') {
            section = t[1..t.len() - 1].trim().to_ascii_lowercase();
            out.extend_from_slice(raw);
            continue;
        }
        let Some(eq) = raw.iter().position(|&c| c == b'=') else {
            out.extend_from_slice(raw);
            continue;
        };
        let lead = raw.iter().take_while(|c| c.is_ascii_whitespace()).count();
        let key = String::from_utf8_lossy(&raw[lead..eq]).trim_end().to_string();
        let renamed = if section == OVERWRITES && key.eq_ignore_ascii_case(&old) {
            Some(new.clone())
        } else if section == FORCED && key.to_ascii_lowercase().starts_with(&old_prefix) {
            Some(format!("{new}\\{}", &key[old_prefix.len()..]))
        } else {
            None
        };
        match renamed {
            Some(k) => {
                out.extend_from_slice(&raw[..lead]);
                out.extend_from_slice(k.as_bytes());
                out.extend_from_slice(&raw[eq..]);
                changed = true;
            }
            None => out.extend_from_slice(raw),
        }
    }
    changed.then_some(out)
}

/// Profile `settings.ini` bytes without the keys of program `title` (`[custom_overwrites]` and
/// `[forced_libraries]`; a section left empty goes). `None` when there is none.
fn untitle(settings: &[u8], title: &str) -> Option<Vec<u8>> {
    let mut doc = IniDoc::parse(settings);
    let key = escape_key(title);
    let mut changed = doc.remove_key(OVERWRITES, &key);
    let prefix = format!("{key}\\").to_ascii_lowercase();
    for (k, _) in doc.section_keys(FORCED) {
        if k.to_ascii_lowercase().starts_with(&prefix) {
            changed |= doc.remove_key(FORCED, &k);
        }
    }
    changed.then(|| doc.to_bytes_keep_eol())
}

/// A cleaned editor entry.
struct Clean {
    title: String,
    binary: PathBuf,
    arguments: String,
    working_directory: String,
    output_mod: Option<String>,
    hide: bool,
    toolbar: bool,
}

/// What a write does to the profiles' `settings.ini`: (profile, new bytes).
type ProfileWrites = Vec<(String, Vec<u8>)>;

/// An edit of the list: changes the entries, says what the profiles' `settings.ini` get and the
/// event's title.
type ListEdit<'a> = dyn FnMut(&Session, &mut Vec<ExeEntry>) -> AppResult<(ProfileWrites, String)> + 'a;

impl Core {
    fn pg_refusal(&self) -> AppResult<()> {
        match self.build_write_refusal(SERVICE) {
            Some(r) => Err(AppError::new(r)),
            None => Ok(()),
        }
    }

    /// The editor's entry checked against the list (`own`: the entry being edited, its index and
    /// entry) and the open profile's mods. The binary and folder must exist when they change.
    fn pg_clean(&self, s: &Session, e: &ExecutableEdit, entries: &[ExeEntry], own: Option<(usize, &ExeEntry)>) -> AppResult<Clean> {
        let inst = &s.instance;
        let title = one_line(&e.title);
        if title.is_empty() {
            return Err(AppError::new(NO_TITLE));
        }
        if title.chars().count() > TITLE_MAX {
            return Err(AppError::new(format!("Название длиннее {TITLE_MAX} символов")));
        }
        if title.chars().any(char::is_control) {
            return Err(AppError::new("В названии не может быть служебных символов"));
        }
        let taken = entries.iter().enumerate().any(|(i, x)| {
            own.is_none_or(|(o, _)| o != i) && entry_value(x, "title").is_some_and(|t| eq_fold(&t, &title))
        });
        if taken {
            return Err(AppError::new(format!("Программа «{title}» уже есть")));
        }
        if e.binary.trim().is_empty() {
            return Err(AppError::new(NO_BINARY));
        }
        let mut binary = typed_path(inst, &e.binary);
        // Arguments sent back as the entry has them stay exactly as written.
        let mut arguments = match own.and_then(|(_, o)| entry_value(o, "arguments")) {
            Some(now) if now == e.arguments => now,
            _ => args_line(&e.arguments),
        };
        let mut working_directory = e.working_directory.trim().to_string();
        let ext = binary.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if !EXTENSIONS.contains(&ext.as_str()) && !own.is_some_and(|(_, o)| same_binary(inst, o, &binary)) {
            return Err(AppError::new(NOT_PROGRAM));
        }
        let unchanged = own.is_some_and(|(_, o)| same_binary(inst, o, &binary));
        if !unchanged && !binary.is_file() {
            return Err(AppError::new(format!("Файл программы не найден: {}", binary.display())));
        }
        if ext == "jar" && !unchanged {
            let java = find_javaw().ok_or_else(|| AppError::new(NO_JAVA))?;
            let jar = binary.clone();
            arguments = format!("-jar \"{}\"{}", jar.display(), if arguments.is_empty() { String::new() } else { format!(" {arguments}") });
            if working_directory.is_empty() {
                working_directory = jar.parent().map(|p| p.display().to_string()).unwrap_or_default();
            }
            binary = java;
        }
        if !working_directory.is_empty() {
            let wd = typed_path(inst, &working_directory);
            let same = own
                .and_then(|(_, o)| entry_value(o, "workingDirectory"))
                .filter(|w| !w.trim().is_empty())
                .is_some_and(|w| same_path(&doryx_core::paths::resolve_relative(&inst.dir, &w), &wd));
            if !same && !wd.is_dir() {
                return Err(AppError::new(format!("Папка не найдена: {}", wd.display())));
            }
        }
        let output_mod = match e.output_mod.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            None => None,
            Some(m) => {
                let row = s.profile.mods.iter().find(|x| eq_fold(&x.name, m) || eq_fold(&x.display_name, m));
                match row {
                    Some(x) if x.is_separator => return Err(AppError::new("Раздел не может быть модом вывода — выберите мод")),
                    Some(x) if x.path.as_ref().is_some_and(|p| p.is_dir()) && x.kind != doryx_core::ModKind::Foreign => {
                        Some(x.name.clone())
                    }
                    _ => return Err(AppError::new(format!("Мода «{m}» нет в списке — выберите существующий мод"))),
                }
            }
        };
        Ok(Clean { title, binary, arguments, working_directory, output_mod, hide: e.hide, toolbar: e.toolbar })
    }

    /// Reads the list, lets `edit` change it (and say what the profiles' `settings.ini` get and
    /// the event's title), writes the profiles' files then `ModOrganizer.ini` (the files written
    /// first go back when it fails), reads the instance again. Returns `listExecutables`.
    fn pg_write(
        self: &Arc<Self>,
        edit: &mut ListEdit<'_>,
    ) -> AppResult<Vec<Executable>> {
        self.wait_ready();
        self.pg_refusal()?;
        let mut op = self.timeline_op(TimelineEventKind::Tool);
        let r = self.with_session_mut(|s| -> AppResult<(ProfileWrites, String, Arc<Instance>, String)> {
            if let Some(r) = self.build_write_refusal_in(&s.instance, &s.profile.name, SERVICE) {
                return Err(AppError::new(r));
            }
            let data = std::fs::read(&s.instance.ini_path)
                .map_err(|e| AppError::new(format!("ModOrganizer.ini не прочитан: {e}")))?;
            let mut ini = Mo2Ini::parse(&data).map_err(AppError::new)?;
            let mut entries = ini.executables();
            let (writes, title) = edit(s, &mut entries)?;
            ini.set_executables(&entries);
            s.instance.ensure_mo2_not_running()?;
            let mut done: Vec<(String, Option<Vec<u8>>)> = Vec::new();
            let undo = |done: &[(String, Option<Vec<u8>>)]| {
                for (p, old) in done.iter().rev() {
                    let path = s.instance.profile_dir(p).join("settings.ini");
                    match old {
                        Some(b) => {
                            let _ = doryx_core::fsutil::atomic_write(&path, b);
                        }
                        None => {
                            let _ = std::fs::remove_file(&path);
                        }
                    }
                }
            };
            for (p, new) in &writes {
                let path = s.instance.profile_dir(p).join("settings.ini");
                let old = doryx_core::fsutil::read_optional(&path)?;
                if eq_fold(p, &s.profile.name) {
                    let backup = self.backup_profile_strict(s, reason::TOOL_OUTPUT)?;
                    if let Some(b) = &old
                        && let Err(e) = std::fs::write(backup.join("settings.ini"), b)
                    {
                        undo(&done);
                        return Err(AppError::new(format!(
                            "Не удалось сохранить копию settings.ini в {}: {e}. Ничего не изменено.",
                            backup.display()
                        )));
                    }
                }
                if let Err(e) = s.instance.write_profile_file(p, "settings.ini", new) {
                    undo(&done);
                    return Err(AppError::new(format!("Не удалось записать settings.ini профиля «{p}»: {e}. Ничего не изменено.")));
                }
                done.push((p.clone(), old));
            }
            if let Err(e) = write_durable(&s.instance.ini_path, &ini.to_bytes()) {
                undo(&done);
                return Err(AppError::new(format!("ModOrganizer.ini не записан: {e}. Ничего не изменено.")));
            }
            if let Some((_, new)) = writes.iter().find(|(p, _)| eq_fold(p, &s.profile.name)) {
                s.profile.settings = ProfileSettings::parse(new);
            }
            match Instance::open(&s.instance.ini_path) {
                Ok(i) => s.instance = Arc::new(i),
                Err(e) => self.log(&format!("programs: ModOrganizer.ini not read again: {e}")),
            }
            Ok((writes, title, s.instance.clone(), s.profile.name.clone()))
        });
        let (writes, title, inst, active) = match r {
            Ok(v) => v,
            Err(e) => {
                op.discard();
                return Err(e);
            }
        };
        op.set_title(title.clone());
        op.always();
        op.finish();
        for (p, _) in writes.iter().filter(|(p, _)| !eq_fold(p, &active)) {
            let rec = Rec { title: Some(title.clone()), always: true, ..Rec::new(TimelineEventKind::Tool) };
            self.timeline_record_profile(&inst, p, rec);
        }
        self.log(&format!("programs: {title}"));
        self.tools_changed();
        self.preflight_list_changed();
        self.list_executables()
    }

    /// `getExecutable`: the editor's fields of an entry (binary and folder as full paths).
    pub fn get_executable(&self, title: &str) -> AppResult<ExecutableEdit> {
        self.wait_ready();
        self.with_session(|s| {
            let data = std::fs::read(&s.instance.ini_path)
                .map_err(|e| AppError::new(format!("ModOrganizer.ini не прочитан: {e}")))?;
            let entries = Mo2Ini::parse(&data).map_err(AppError::new)?.executables();
            let i = find(&entries, title).ok_or_else(|| missing(title))?;
            let e = &entries[i];
            let get = |k: &str| entry_value(e, k).unwrap_or_default();
            let flag = |k: &str| entry_value(e, k).is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
            let real_title = get("title");
            let wd = get("workingDirectory");
            let outputs = &s.profile.settings.custom_overwrites;
            let output_mod = outputs
                .iter()
                .find(|c| c.executable == real_title)
                .or_else(|| outputs.iter().find(|c| eq_fold(&c.executable, &real_title)))
                .map(|c| c.mod_name.clone());
            Ok(ExecutableEdit {
                binary: doryx_core::paths::resolve_relative(&s.instance.dir, &get("binary")).display().to_string(),
                arguments: get("arguments"),
                working_directory: if wd.trim().is_empty() {
                    String::new()
                } else {
                    doryx_core::paths::resolve_relative(&s.instance.dir, &wd).display().to_string()
                },
                output_mod,
                hide: flag("hide"),
                toolbar: flag("toolbar"),
                title: real_title,
            })
        })
    }

    /// `addExecutable`: the program becomes the last entry of MO2's list.
    pub fn add_executable(self: &Arc<Self>, e: &ExecutableEdit) -> AppResult<Vec<Executable>> {
        self.pg_write(&mut |s, entries| {
            let c = self.pg_clean(s, e, entries, None)?;
            let mut entry: ExeEntry = Vec::new();
            entry_set(&mut entry, "arguments", escape_value(&c.arguments));
            entry_set(&mut entry, "binary", escape_value(&c.binary.display().to_string().replace('\\', "/")));
            entry_set(&mut entry, "hide", c.hide.to_string());
            entry_set(&mut entry, "ownicon", "false".into());
            entry_set(&mut entry, "steamAppID", String::new());
            entry_set(&mut entry, "title", escape_value(&c.title));
            entry_set(&mut entry, "toolbar", c.toolbar.to_string());
            entry_set(&mut entry, "workingDirectory", escape_value(&c.working_directory));
            entries.push(entry);
            let mut writes = ProfileWrites::new();
            if let Some(m) = &c.output_mod {
                let old = std::fs::read(s.profile.dir.join("settings.ini")).unwrap_or_default();
                if let Some(new) = set_custom_overwrite(&old, &c.title, Some(m)) {
                    writes.push((s.profile.name.clone(), new));
                }
            }
            Ok((writes, format!("Добавлена программа «{}»", c.title)))
        })
    }

    /// `updateExecutable`: `title` = the current title. Keys DXMod does not edit stay.
    pub fn update_executable(self: &Arc<Self>, title: &str, e: &ExecutableEdit) -> AppResult<Vec<Executable>> {
        self.pg_write(&mut |s, entries| {
            let i = find(entries, title).ok_or_else(|| missing(title))?;
            let old_title = entry_value(&entries[i], "title").unwrap_or_default();
            let c = self.pg_clean(s, e, entries, Some((i, &entries[i])))?;
            let inst = &s.instance;
            let entry = &mut entries[i];
            if !same_binary(inst, entry, &c.binary) {
                entry_set(entry, "binary", escape_value(&c.binary.display().to_string().replace('\\', "/")));
            }
            // Arguments that did not change keep their key as written.
            if entry_value(entry, "arguments").unwrap_or_default() != c.arguments {
                entry_set(entry, "arguments", escape_value(&c.arguments));
            }
            let wd_now = entry_value(entry, "workingDirectory").unwrap_or_default();
            let keep_wd = if c.working_directory.is_empty() {
                wd_now.trim().is_empty()
            } else {
                !wd_now.trim().is_empty()
                    && same_path(
                        &doryx_core::paths::resolve_relative(&inst.dir, &wd_now),
                        &typed_path(inst, &c.working_directory),
                    )
            };
            if !keep_wd {
                entry_set(entry, "workingDirectory", escape_value(&c.working_directory));
            }
            entry_set(entry, "hide", c.hide.to_string());
            entry_set(entry, "toolbar", c.toolbar.to_string());
            if c.title != old_title {
                entry_set(entry, "title", escape_value(&c.title));
            }
            let mut writes = ProfileWrites::new();
            for p in inst.profile_names()?.into_iter().filter(|p| !is_test_profile(p)) {
                let old = std::fs::read(inst.profile_dir(&p).join("settings.ini")).unwrap_or_default();
                let mut now = old.clone();
                if c.title != old_title
                    && let Some(b) = retitle(&now, &old_title, &c.title)
                {
                    now = b;
                }
                if eq_fold(&p, &s.profile.name)
                    && let Some(b) = set_custom_overwrite(&now, &c.title, c.output_mod.as_deref())
                {
                    now = b;
                }
                if now != old {
                    writes.push((p, now));
                }
            }
            let what = if c.title != old_title {
                format!("Программа «{old_title}» теперь «{}»", c.title)
            } else {
                format!("Изменена программа «{}»", c.title)
            };
            Ok((writes, what))
        })
    }

    /// `removeExecutable`: refused for the primary «Играть» entry.
    pub fn remove_executable(self: &Arc<Self>, title: &str) -> AppResult<Vec<Executable>> {
        self.pg_write(&mut |s, entries| {
            let i = find(entries, title).ok_or_else(|| missing(title))?;
            let real = entry_value(&entries[i], "title").unwrap_or_default();
            let visible: Vec<&doryx_core::Executable> = s.instance.executables.iter().filter(|x| !x.hide).collect();
            if crate::launch::primary_index(&visible).is_some_and(|p| visible[p].title == real) {
                return Err(AppError::new(PRIMARY));
            }
            entries.remove(i);
            let mut writes = ProfileWrites::new();
            for p in s.instance.profile_names()?.into_iter().filter(|p| !is_test_profile(p)) {
                let old = std::fs::read(s.instance.profile_dir(&p).join("settings.ini")).unwrap_or_default();
                if let Some(new) = untitle(&old, &real) {
                    writes.push((p, new));
                }
            }
            Ok((writes, format!("Убрана программа «{real}»")))
        })
    }

    /// Where «Выбрать программу» starts: the instance's `tools` folder, else the instance.
    pub fn program_pick_dir(&self) -> Option<PathBuf> {
        self.with_session(|s| {
            let tools = s.instance.dir.join("tools");
            Ok(if tools.is_dir() { tools } else { s.instance.dir.clone() })
        })
        .ok()
    }
}

/// Whether entry `e`'s binary is `binary` (resolved as MO2 does).
fn same_binary(inst: &Instance, e: &ExeEntry, binary: &Path) -> bool {
    entry_value(e, "binary")
        .filter(|b| !b.trim().is_empty())
        .is_some_and(|b| same_path(&doryx_core::paths::resolve_relative(&inst.dir, &b), binary))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_title_moves_its_keys_and_a_removed_one_takes_them() {
        let s = "[General]\r\nLocalSaves=true\r\n\r\n[custom_overwrites]\r\nPandora%20Behaviour%20Engine%2B=Pandora_Output OSTIM\r\n\
                 Other=X\r\n\r\n[forced_libraries]\r\nPandora%20Behaviour%20Engine%2B\\enabled=true\r\n\
                 Pandora%20Behaviour%20Engine%2B\\1\\library=a.dll\r\nPandora%20Behaviour%20Engine%2B\\size=1\r\n";
        let out = retitle(s.as_bytes(), "pandora behaviour engine+", "Пандора").unwrap();
        let k = escape_key("Пандора");
        assert_eq!(String::from_utf8(out.clone()).unwrap(), s.replace("Pandora%20Behaviour%20Engine%2B", &k));
        let ps = ProfileSettings::parse(&out);
        assert_eq!(ps.custom_overwrites[0].executable, "Пандора");
        assert_eq!(ps.forced_libraries[0].executable, "Пандора");
        assert!(retitle(s.as_bytes(), "Nope", "X").is_none());
        let gone = untitle(&out, "Пандора").unwrap();
        assert_eq!(String::from_utf8(gone).unwrap(), "[General]\r\nLocalSaves=true\r\n\r\n[custom_overwrites]\r\nOther=X\r\n");
        assert!(untitle(s.as_bytes(), "Nope").is_none());
        // LF stays LF.
        let lf = "[custom_overwrites]\nTool=A\nB=C\n";
        assert_eq!(untitle(lf.as_bytes(), "tool").unwrap(), b"[custom_overwrites]\nB=C\n");
    }
}
