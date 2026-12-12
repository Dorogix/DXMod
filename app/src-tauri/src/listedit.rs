//! MO2 parity, part 1: the list actions of the contract («MO2 parity, part 1: list actions»):
//! `renameMod`, `createSeparator`, `renameSeparator`, `setSeparatorColor`, `removeSeparator`
//! (in [`crate::uninstall`]), `createEmptyMod`, `setModNotes`, `getModInfo` / `setModInfo`, `setUpdateIgnored`,
//! `backupMod`, `restoreModBackup`, `getModListText` / `saveModList`.
//!
//! **As MO2 2.5 stores it** (`_refs\modorganizer\src`): a mod is a folder of the mods directory
//! with `meta.ini` ([`meta`]); a separator is a folder «<name>_separator» (its line `-` in
//! `modlist.txt`, never switched on); a copy is «<name>_backup<N>» (MO2's backup: never in
//! `modlist.txt`, always last in the list, can't be switched on); an empty mod is
//! `OrganizerCore::createMod`'s `meta.ini`. Names: [`names`].
//!
//! **Refusals** (Russian, nothing changed): every write while the build may not be written
//! ([`Core::build_write_refusal`]: MO2, the game or a tool running, a launch, a restore,
//! «Склад» / «Примерочная» work, a service profile…) or an install runs; unknown ids; rows the
//! action does not fit (a separator for `renameMod`, a game entry without a folder…). The
//! refusals are checked again under the session lock right before the write.
//!
//! **Lists and folders** (rename, separators, empty mod, copies) change with the lists locked
//! (the sort write guard) and record one «Машина времени» event (`edit`; a copy brought back:
//! `update`; `removeSeparator`: `uninstall`). A new folder only the active profile lists
//! (separator, empty mod, an original brought back from its copy) goes into the timeline's
//! `outside.json`, so the other profiles do not take it for a change «вне DXMod». A rename
//! changes every profile's `modlist.txt` (the line keeps its place and flag) and every profile's
//! `settings.ini` `[custom_overwrites]` naming it (a tool's output mod: the launch maps it by name,
//! so a stale name would send the tool's files to Overwrite) — all or nothing with the folder —,
//! then DXMod's own records naming the folder ([`Core::le_follow_rename`]); the timeline keeps it
//! as a rename ([`crate::timeline::edits`]).
//!
//! **Metadata only** (notes, colour, «Сведения», ignored update) writes `meta.ini` alone: no
//! event, no backup; a version set by hand is recorded for the timeline so that it is never
//! taken for an update or a replaced mod.
//!
//! After every write the session follows (`mods-changed`, and for lists the conflict index and
//! the smart sort).
//!
//! MO2 parity, part 2 builds on these rules: Overwrite ([`overwrite`]: show it, make a mod of its
//! files, put them back into their mods, clear it) and hidden files ([`hidden`]: `.mohidden`);
//! part 3 stage 2: «необязательные» plugins ([`optional`]: `<mod>\X.esp` ↔ `<mod>\optional\X.esp`).
//! part 3: Nexus marks and the colour of a mod ([`marks`]).

pub mod categories;
pub mod copy;
pub mod export;
pub mod hidden;
pub mod marks;
pub mod meta;
pub mod names;
pub mod optional;
pub mod overwrite;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, MutexGuard, TryLockError};

use doryx_core::text::{cmp_fold, eq_fold, fold_case};
use doryx_core::{MetaIni, ModEntry, ModKind};

use crate::api::{ModEditResult, ModInfoEdit, ModListExportFormat, TaskOutcome, TimelineEventKind};
use crate::backup::reason;
use crate::error::{AppError, AppResult};
use crate::recovery::instance_data_dir;
use crate::state::{Core, Session, lock};
use crate::timeline::edits;
use crate::timeline::store::durable_rename_dir;
use names::Kind;

/// Task of a copy (`backupMod`, `restoreModBackup`) in `tasks`.
pub const TASK_COPY: &str = "mod-backup";
/// Free space a copy leaves on the disk at least.
pub const COPY_RESERVE: u64 = 1 << 30;
/// Longest short note (characters).
pub const COMMENTS_MAX: usize = 200;
/// Longest long note (characters).
pub const NOTES_MAX: usize = 20_000;
/// Longest version and author.
pub const VERSION_MAX: usize = 64;
pub const AUTHOR_MAX: usize = 120;
/// `lastNexusQuery` after the Nexus id changed (MO2: `QDateTime::fromSecsSinceEpoch(0)`): the
/// next update check asks the new page.
pub const NEVER_ASKED: &str = "1970-01-01T00:00:00Z";

/// What a service profile refusal says DXMod does not do there.
const SERVICE: &str = "список модов в нём DXMod не меняет";
/// Refusals.
pub const HUNT: &str = "Идёт поиск виновника вылета («Охотник»): он проверяет моды по их папкам — переименовать \
     мод или вернуть его из копии можно после окончания поиска.";
pub const NOT_SECTION: &str = "Это не раздел.";
pub const SECTION_FOR_MOD: &str = "Это раздел — переименуйте его через меню раздела.";
pub const SECTION_INFO: &str = "У раздела нет версии, автора и ссылки — это сведения мода.";
pub const SECTION_COPY: &str = "Раздел нельзя скопировать — выберите мод.";
pub const COPY_OF_COPY: &str = "Это уже копия — сделайте копию исходного мода.";
pub const COPY_INFO: &str = "Это копия мода — сведения меняются у исходного мода.";
/// MO2's menu of a backup offers only «Restore» and «Remove» (`modlistcontextmenu.cpp`).
pub const COPY_RENAME: &str = "Это копия мода — её можно вернуть или удалить, но не переименовать.";
pub const NOT_COPY: &str = "Вернуть можно только из копии мода — папки вида «Имя_backup1».";
pub const COLOR: &str = "Цвет должен быть в виде #rrggbb.";
pub const FREE_UNKNOWN: &str = "Не удалось узнать свободное место на диске — копия не сделана. Повторите позже.";

static RENAME_TMP: AtomicU64 = AtomicU64::new(0);

/// Test hooks of the list actions.
#[derive(Default)]
pub struct ListEditRuntime {
    /// Free space of the mods volume (`Some(None)`: it cannot be read).
    #[cfg(test)]
    pub(crate) free_space: std::sync::Mutex<Option<Option<u64>>>,
    /// A copy fails once this many bytes are copied.
    #[cfg(test)]
    pub(crate) fail_copy_after: std::sync::Mutex<Option<u64>>,
    /// A rename fails writing this profile file (`<profile>/<file>`).
    #[cfg(test)]
    pub(crate) fail_profile_write: std::sync::Mutex<Option<String>>,
    /// A hunt counts as active after this many more checks (`Some(0)`: now).
    #[cfg(test)]
    pub(crate) hunt_after: std::sync::Mutex<Option<u32>>,
}

/// A profile file a rename writes: its bytes before and after.
struct ProfileWrite {
    profile: String,
    file: &'static str,
    old: Vec<u8>,
    new: Vec<u8>,
}

/// A row of the open profile.
#[derive(Debug, Clone)]
struct Row {
    name: String,
    display: String,
    kind: ModKind,
    dir: Option<PathBuf>,
    index: usize,
}

fn row_of(s: &Session, id: u32) -> AppResult<Row> {
    let name = s.ids.name(id).ok_or_else(|| AppError::new(crate::uninstall::GONE))?;
    let (index, m) = s
        .profile
        .mods
        .iter()
        .enumerate()
        .find(|(_, m)| eq_fold(&m.name, name))
        .ok_or_else(|| AppError::new(crate::uninstall::GONE))?;
    Ok(Row {
        name: m.name.clone(),
        display: m.display_name.clone(),
        kind: m.kind,
        dir: m.path.clone().filter(|p| p.is_dir()),
        index,
    })
}

/// The refusal of a row without a folder (a game entry, or a folder deleted by hand).
fn no_folder(display: &str) -> AppError {
    AppError::new(format!(
        "У «{display}» нет своей папки в mods (это файл игры — DLC, Creation Club, плагин в папке \
         Data — или папку удалили вручную): это действие для него недоступно."
    ))
}

/// Why a step failed, and whether the build changed anyway (the event then records it).
struct Failure {
    error: AppError,
    changed: bool,
}

impl From<AppError> for Failure {
    fn from(error: AppError) -> Failure {
        Failure { error, changed: false }
    }
}

impl From<doryx_core::Error> for Failure {
    fn from(e: doryx_core::Error) -> Failure {
        Failure::from(AppError::from(e))
    }
}

/// Renames a mod folder with write-through renames; a change of case goes through a temporary
/// name, as MO2 does (`ModInfoRegular::setName`). The temporary name never stays: a second step
/// that fails puts the folder back under its old name; only when even that fails (the folder is
/// held by another program) is it left there, and the error says where — it holds the mod
/// itself, so it is never deleted.
pub(crate) fn rename_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    let same = match (from.file_name(), to.file_name()) {
        (Some(a), Some(b)) => eq_fold(&a.to_string_lossy(), &b.to_string_lossy()),
        _ => false,
    };
    if !same {
        return durable_rename_dir(from, to);
    }
    let tmp = from.with_file_name(format!(
        ".dxmod-rename-{}-{}",
        std::process::id(),
        RENAME_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    durable_rename_dir(from, &tmp)?;
    if let Err(e) = durable_rename_dir(&tmp, to) {
        if let Err(e2) = durable_rename_dir(&tmp, from) {
            return Err(std::io::Error::other(format!(
                "{e}; папка мода осталась под временным именем {} ({e2}) — переименуйте её \
                 обратно в «{}» сами",
                tmp.display(),
                from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            )));
        }
        return Err(e);
    }
    Ok(())
}

/// Where a new row goes: in front of the row with priority `at` (`None`: the end), never into
/// the copies at the end (MO2 keeps them last).
fn insert_index(mods: &[ModEntry], at: Option<i64>) -> usize {
    let end = mods
        .iter()
        .position(|m| m.kind == ModKind::Backup)
        .unwrap_or(mods.len());
    match at {
        None => end,
        Some(p) => mods
            .iter()
            .position(|m| i64::from(m.priority) == p)
            .unwrap_or(end)
            .min(end),
    }
}

/// MO2's `color` of `rgb` (`None`: the key removed, MO2's «Reset Color»); the alpha of a colour
/// MO2 set is kept, else opaque.
pub(crate) fn color_edit(e: &mut meta::Editor, rgb: Option<(u8, u8, u8)>) {
    match rgb {
        Some((r, g, b)) => {
            let a = e
                .variant("color")
                .and_then(|v| doryx_core::metaini::qcolor_rgba(&v))
                .map_or(255, |(_, _, _, a)| a);
            e.set_raw("color", &meta::qcolor_value(r, g, b, a));
        }
        None => e.remove("color"),
    }
}

/// One line: whitespace runs (line breaks too) as one space, trimmed.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The short note: line breaks (with the spaces around them) as one space, trimmed.
fn short_note(s: &str) -> String {
    s.split(['\r', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The long note: CRLF / CR as LF, trailing whitespace cut.
fn long_note(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n").trim_end().to_string()
}

/// A link of «Сведения»: http(s), no whitespace.
fn valid_url(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    let rest = l
        .strip_prefix("https://")
        .or_else(|| l.strip_prefix("http://"));
    rest.is_some_and(|r| !r.is_empty()) && !u.chars().any(char::is_whitespace)
}

/// The rows «Сведения» fit (`getModInfo`, `setModInfo`): regular mods.
fn info_row(r: &Row) -> AppResult<()> {
    match r.kind {
        ModKind::Regular => Ok(()),
        ModKind::Separator => Err(AppError::new(SECTION_INFO)),
        ModKind::Backup => Err(AppError::new(COPY_INFO)),
        ModKind::Foreign => Err(no_folder(&r.display)),
    }
}

impl Core {
    /// The refusals of every write (see the module docs).
    fn le_refusal(&self) -> AppResult<()> {
        match self.build_write_refusal(SERVICE) {
            Some(r) => Err(AppError::new(r)),
            None => Ok(()),
        }
    }

    /// The install lock: list actions never run during an install.
    pub(crate) fn le_install(&self) -> AppResult<MutexGuard<'_, ()>> {
        match self.install.busy.try_lock() {
            Ok(g) => Ok(g),
            Err(TryLockError::Poisoned(e)) => Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) => Err(AppError::new(crate::uninstall::INSTALL_BUSY)),
        }
    }

    /// The refusal again, under the session lock.
    fn le_refusal_in(&self, s: &Session) -> AppResult<()> {
        match self.build_write_refusal_in(&s.instance, &s.profile.name, SERVICE) {
            Some(r) => Err(AppError::new(r)),
            None => Ok(()),
        }
    }

    /// Free space of the volume of `dir` (injected in tests); `None` when it cannot be read.
    fn le_free_space(&self, dir: &Path) -> Option<u64> {
        #[cfg(test)]
        if let Some(v) = *lock(&self.listedit.free_space) {
            return v;
        }
        crate::preflight::checks::free_space(dir)
    }

    /// A hunt of `inst` is active («Охотник» tests mods by their folders): a rename or a swap
    /// from a copy waits (injected in tests).
    fn le_hunt(&self, inst: &doryx_core::Instance) -> bool {
        #[cfg(test)]
        {
            let mut h = lock(&self.listedit.hunt_after);
            if let Some(n) = h.as_mut() {
                if *n == 0 {
                    return true;
                }
                *n -= 1;
                return false;
            }
        }
        self.hunt_active_in(inst)
    }

    /// The UI and the background work follow a change of the lists or folders.
    fn le_changed(self: &Arc<Self>) {
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_list_changed();
    }

    // ------------------------------------------------------------------------- rename

    /// `renameMod`: see the module docs. A separator is refused (`renameSeparator`), and so is a
    /// row without a folder. The same name: nothing happens («Имя не изменилось»).
    pub fn rename_mod(self: &Arc<Self>, id: u32, name: &str) -> AppResult<ModEditResult> {
        self.le_rename(id, name, Kind::Mod)
    }

    /// `renameSeparator`: the folder becomes «<name>_separator»; every profile follows.
    pub fn rename_separator(self: &Arc<Self>, id: u32, name: &str) -> AppResult<ModEditResult> {
        self.le_rename(id, name, Kind::Separator)
    }

    fn le_rename(self: &Arc<Self>, id: u32, raw: &str, kind: Kind) -> AppResult<ModEditResult> {
        self.wait_ready();
        let row = self.with_session(|s| row_of(s, id))?;
        match (kind, row.kind) {
            (Kind::Mod, ModKind::Separator) => return Err(AppError::new(SECTION_FOR_MOD)),
            (Kind::Mod, ModKind::Backup) => return Err(AppError::new(COPY_RENAME)),
            (Kind::Separator, k) if k != ModKind::Separator => return Err(AppError::new(NOT_SECTION)),
            (_, ModKind::Foreign) => return Err(no_folder(&row.display)),
            _ => {}
        }
        if row.dir.is_none() {
            return Err(no_folder(&row.display));
        }
        let clean = names::clean(raw, kind).map_err(AppError::new)?;
        let folder = names::folder_of(&clean, kind);
        if folder == row.name {
            return Ok(ModEditResult {
                id: Some(id),
                message: "Имя не изменилось".into(),
                timeline_event_id: None,
            });
        }
        self.with_session(|s| {
            if names::taken(&s.instance.paths.mods, s.profile.mods.iter().map(|m| m.name.as_str()), &folder, Some(&row.name)) {
                return Err(AppError::new(names::taken_text(&clean, kind)));
            }
            Ok(())
        })?;
        let mut op = self.timeline_op(TimelineEventKind::Edit);
        self.le_refusal()?;
        let inst = self.with_session(|s| Ok(s.instance.clone()))?;
        if self.le_hunt(&inst) {
            return Err(AppError::new(HUNT));
        }
        let _install = self.le_install()?;
        let guard = self.begin_list_write()?;
        let r = self.with_session_mut(|s| Ok(self.le_rename_locked(s, id, &folder, &clean, kind)))?;
        let (old, old_dir, new_dir) = match r {
            Ok(v) => v,
            Err(f) => {
                if f.changed {
                    op.always();
                    drop(op);
                    drop(guard);
                    self.le_changed();
                } else {
                    op.discard();
                }
                return Err(f.error);
            }
        };
        {
            let mut sizes = lock(&self.size_cache);
            if let Some(v) = sizes.remove(&old_dir) {
                sizes.insert(new_dir.clone(), v);
            }
        }
        self.le_follow_rename(&inst, &old, &folder);
        let (title, message) = match kind {
            Kind::Mod => {
                let t = format!("Переименован: «{old}» → «{folder}»");
                (t.clone(), t)
            }
            Kind::Separator => {
                let t = format!("Раздел переименован: «{}» → «{clean}»", row.display);
                (t.clone(), t)
            }
        };
        op.fresh();
        op.set_title(title);
        let event = op.finish();
        drop(guard);
        self.log(&format!("list-edit: renamed «{old}» → «{folder}»"));
        self.le_changed();
        let id = self.with_session(|s| Ok(s.ids.get(&folder))).ok().flatten();
        Ok(ModEditResult {
            id,
            message,
            timeline_event_id: event.map(|e| e.id),
        })
    }

    /// The folder, every profile's `modlist.txt` and every profile's `settings.ini`
    /// `[custom_overwrites]` (a tool's output mod), under the session lock: (old name, old folder,
    /// new folder). A file that cannot be written puts back the files written so far and the
    /// folder.
    fn le_rename_locked(
        &self,
        s: &mut Session,
        id: u32,
        folder: &str,
        clean: &str,
        kind: Kind,
    ) -> Result<(String, PathBuf, PathBuf), Failure> {
        self.le_refusal_in(s)?;
        // Again under the lock: a hunt may have started since the first check.
        if self.le_hunt(&s.instance) {
            return Err(AppError::new(HUNT).into());
        }
        let row = row_of(s, id)?;
        let old_dir = row.dir.clone().ok_or_else(|| no_folder(&row.display))?;
        if names::taken(&s.instance.paths.mods, s.profile.mods.iter().map(|m| m.name.as_str()), folder, Some(&row.name)) {
            return Err(AppError::new(names::taken_text(clean, kind)).into());
        }
        let new_dir = s.instance.paths.mods.join(folder);
        // Every profile's list (MO2's `Profile::renameModInAllProfiles`) and the output mods of its
        // tools (MO2 leaves them naming the old folder, and the tool would write into Overwrite),
        // planned first.
        let map: HashMap<String, String> = HashMap::from([(fold_case(&row.name).into_owned(), folder.to_string())]);
        let mut files: Vec<ProfileWrite> = Vec::new();
        for p in s.instance.profile_names()? {
            let dir = s.instance.profile_dir(&p);
            if let Ok(old) = fs::read(dir.join("modlist.txt")) {
                let new = edits::rename_lines(&old, &map);
                if new != old {
                    files.push(ProfileWrite { profile: p.clone(), file: "modlist.txt", old, new });
                }
            }
            if let Ok(old) = fs::read(dir.join("settings.ini"))
                && let Some(new) = crate::tools::overwrites::rename_custom_overwrites(&old, &row.name, folder)
            {
                files.push(ProfileWrite { profile: p, file: "settings.ini", old, new });
            }
        }
        let backup = self.backup_profile_strict(s, reason::LIST_EDIT)?;
        // The profile backup holds the lists, not `settings.ini`: its copy goes in too.
        if let Some(w) = files.iter().find(|w| w.file == "settings.ini" && eq_fold(&w.profile, &s.profile.name)) {
            fs::write(backup.join("settings.ini"), &w.old).map_err(|e| {
                AppError::new(format!(
                    "Не удалось сохранить копию settings.ini в {}: {e}. Ничего не изменено.",
                    backup.display()
                ))
            })?;
        }
        rename_folder(&old_dir, &new_dir).map_err(|e| {
            AppError::new(format!(
                "Не удалось переименовать папку «{}»: {e}. Возможно, её файлы открыты другой \
                 программой — закройте её и повторите.",
                row.name
            ))
        })?;
        for (i, w) in files.iter().enumerate() {
            #[cfg(test)]
            let fault = lock(&self.listedit.fail_profile_write).as_deref().is_some_and(|f| f == format!("{}/{}", w.profile, w.file));
            #[cfg(not(test))]
            let fault = false;
            let r = if fault {
                Err(AppError::new("тестовый сбой записи"))
            } else {
                s.instance.write_profile_file(&w.profile, w.file, &w.new).map_err(AppError::from)
            };
            if let Err(e) = r {
                let files_back = files[..i].iter().all(|b| {
                    doryx_core::fsutil::atomic_write(&s.instance.profile_dir(&b.profile).join(b.file), &b.old).is_ok()
                });
                let folder_back = rename_folder(&new_dir, &old_dir).is_ok();
                self.log(&format!(
                    "list-edit: rename of «{}»: {} of «{}» not written ({e}); files back: {files_back}, folder back: {folder_back}",
                    row.name, w.file, w.profile
                ));
                let changed = !(files_back && folder_back);
                let note = if changed { self.le_resync_note(s) } else { String::new() };
                return Err(Failure {
                    error: AppError::new(format!(
                        "Не удалось записать {} профиля «{}»: {e}. {}{note}",
                        w.file,
                        w.profile,
                        if changed {
                            "Переименование сделано не полностью — проверьте папку мода и списки."
                        } else {
                            "Ничего не изменено."
                        }
                    )),
                    changed,
                });
            }
        }
        // Committed: the timeline keeps it as a rename, the session follows.
        self.timeline_note_rename(&s.instance, &row.name, folder);
        s.ids.rename(&row.name, folder);
        if let Some(q) = s.quick.remove(fold_case(&row.name).as_ref()) {
            s.quick.insert(fold_case(folder).into_owned(), q);
        }
        if let Err(e) = self.resync(s) {
            self.mark_stale(s, &e);
            return Err(Failure {
                error: AppError::new(format!(
                    "Папка переименована, но профиль не перечитан: {e}. Откройте сборку заново или \
                     переключите профиль."
                )),
                changed: true,
            });
        }
        Ok((row.name, old_dir, new_dir))
    }

    /// After a failed write that changed the build: the session follows the disk (or is marked
    /// stale). A note for the error text.
    fn le_resync_note(&self, s: &mut Session) -> String {
        match self.resync(s) {
            Ok(()) => String::new(),
            Err(e) => {
                self.mark_stale(s, &e);
                " Профиль не перечитан: пока сборка не открыта заново, DXMod не меняет списки.".into()
            }
        }
    }

    /// DXMod's own records naming a renamed folder follow it: the locks of every profile
    /// (`settings.json`), the user sort rules, the auto sort's known names, the «Памятка» card,
    /// the active try-on, «Склад без дублей» (`links.json`, `changes.json`), the outputs declared
    /// for «Автоперегенерация», the recorded FOMOD choices, the timeline's `outside.json`. A
    /// record that cannot be updated is logged (the rename itself is done).
    pub(crate) fn le_follow_rename(&self, inst: &Arc<doryx_core::Instance>, from: &str, to: &str) {
        let dxmod = instance_data_dir(inst);
        let key = crate::settings::instance_key(&inst.dir);
        let locked = self.settings.read(|st| {
            st.instances.get(&key).is_some_and(|i| {
                i.profiles
                    .values()
                    .any(|p| p.locked_mods.iter().any(|n| eq_fold(n, from)))
            })
        });
        if locked
            && let Err(e) = self.settings.update(|st| {
                if let Some(i) = st.instances.get_mut(&key) {
                    for p in i.profiles.values_mut() {
                        let had = p.locked_mods.iter().any(|n| eq_fold(n, from));
                        p.locked_mods.retain(|n| !eq_fold(n, from) && !eq_fold(n, to));
                        if had {
                            p.locked_mods.push(to.to_string());
                            p.locked_mods.sort_by(|a, b| cmp_fold(a, b));
                        }
                    }
                }
            })
        {
            self.log(&format!("list-edit: locks not renamed: {e}"));
        }
        match crate::sort::read_user_rules(inst) {
            Ok(mut rules) => {
                let mut any = false;
                for r in rules.iter_mut().filter(|r| r.kind == doryx_sort::ItemKind::Mod) {
                    for n in [&mut r.subject, &mut r.target] {
                        if eq_fold(n, from) {
                            *n = to.to_string();
                            any = true;
                        }
                    }
                }
                if any && let Err(e) = crate::sort::write_user_rules(inst, &rules) {
                    self.log(&format!("list-edit: sort rules not renamed: {e}"));
                }
            }
            Err(e) => self.log(&format!("list-edit: sort rules not read: {e}")),
        }
        if let Ok(profiles) = inst.profile_names() {
            for p in profiles {
                self.sort_note_installed(&inst.dir, &p, &[to.to_string()], &[]);
            }
        }
        if let Err(e) = crate::helper::cards::rename(&crate::helper::cards::cards_dir(&dxmod), from, to) {
            self.log(&format!("list-edit: mod card not renamed: {e}"));
        }
        if let Err(e) = self.tryon_rename_mod(inst, from, to) {
            self.log(&format!("list-edit: try-on not updated: {e}"));
        }
        if let Err(e) = self.dedup_rename_mod(inst, from, to) {
            self.log(&format!("list-edit: «Склад» records not renamed: {e}"));
        }
        let mut outputs = crate::regen::store::OutputsFile::load(&dxmod);
        let mut any = false;
        for list in outputs.declared.values_mut().chain(outputs.excluded.values_mut()) {
            for n in list.iter_mut().filter(|n| eq_fold(n, from)) {
                *n = to.to_string();
                any = true;
            }
        }
        if any && let Err(e) = outputs.save(&dxmod) {
            self.log(&format!("list-edit: regen outputs not renamed: {e}"));
        }
        if let Err(e) = crate::recipes::fomod_choices::rename(&dxmod, from, to) {
            self.log(&format!("list-edit: FOMOD choices not renamed: {e}"));
        }
        // MO2 parity part 3 stage 2: the BAIN packages of the last install follow too.
        if let Err(e) = crate::install::bain::rename(&dxmod, from, to) {
            self.log(&format!("list-edit: BAIN choices not renamed: {e}"));
        }
        self.timeline_outside_follow(inst, from, to);
    }

    // ------------------------------------------------------------------------- create

    /// `createSeparator`: folder «<name>_separator» with MO2's new `meta.ini` (and the colour),
    /// its line `-` in front of the row with priority `at` (`None`: the end) of the active
    /// profile.
    pub fn create_separator(self: &Arc<Self>, name: &str, at: Option<i64>, color: Option<&str>) -> AppResult<ModEditResult> {
        let rgb = match color {
            Some(c) => Some(meta::parse_hex(c).ok_or_else(|| AppError::new(COLOR))?),
            None => None,
        };
        self.le_create(name, at, Kind::Separator, rgb)
    }

    /// `createEmptyMod`: folder with `OrganizerCore::createMod`'s `meta.ini`, switched on, in
    /// front of the row with priority `at` (`None`: the end) of the active profile.
    pub fn create_empty_mod(self: &Arc<Self>, name: &str, at: Option<i64>) -> AppResult<ModEditResult> {
        self.le_create(name, at, Kind::Mod, None)
    }

    fn le_create(self: &Arc<Self>, raw: &str, at: Option<i64>, kind: Kind, rgb: Option<(u8, u8, u8)>) -> AppResult<ModEditResult> {
        self.wait_ready();
        let clean = names::clean(raw, kind).map_err(AppError::new)?;
        let folder = names::folder_of(&clean, kind);
        self.with_session(|s| {
            if names::taken(&s.instance.paths.mods, s.profile.mods.iter().map(|m| m.name.as_str()), &folder, None) {
                return Err(AppError::new(names::taken_text(&clean, kind)));
            }
            Ok(())
        })?;
        let mut op = self.timeline_op(TimelineEventKind::Edit);
        self.le_refusal()?;
        let _install = self.le_install()?;
        let guard = self.begin_list_write()?;
        let r = self.with_session_mut(|s| {
            Ok(self.le_create_locked(s, &folder, &clean, kind, at, rgb).map(|id| {
                (id, s.instance.clone(), s.profile.name.clone())
            }))
        })?;
        let (id, inst, profile) = match r {
            Ok(v) => v,
            Err(f) => {
                op.discard();
                return Err(f.error);
            }
        };
        self.timeline_folders_outside(&inst, std::slice::from_ref(&folder));
        // Placed by the owner: the auto sort does not place it again.
        self.sort_note_installed(&inst.dir, &profile, std::slice::from_ref(&folder), &[]);
        let message = match kind {
            Kind::Separator => format!("Создан раздел «{clean}»"),
            Kind::Mod => format!("Создан пустой мод «{clean}»"),
        };
        op.fresh();
        op.set_title(message.clone());
        let event = op.finish();
        drop(guard);
        self.log(&format!("list-edit: created «{folder}»"));
        self.le_changed();
        Ok(ModEditResult {
            id: Some(id),
            message,
            timeline_event_id: event.map(|e| e.id),
        })
    }

    fn le_create_locked(
        &self,
        s: &mut Session,
        folder: &str,
        clean: &str,
        kind: Kind,
        at: Option<i64>,
        rgb: Option<(u8, u8, u8)>,
    ) -> Result<u32, Failure> {
        self.le_refusal_in(s)?;
        let mods_dir = s.instance.paths.mods.clone();
        if names::taken(&mods_dir, s.profile.mods.iter().map(|m| m.name.as_str()), folder, None) {
            return Err(AppError::new(names::taken_text(clean, kind)).into());
        }
        let mut text = crate::tools::overwrites::empty_mod_meta_ini().as_bytes().to_vec();
        if let Some((r, g, b)) = rgb {
            let mut e = meta::Editor::new(Some(text.clone()));
            e.set_raw("color", &meta::qcolor_value(r, g, b, 255));
            text = e.finish().unwrap_or(text);
        }
        self.backup_profile_strict(s, reason::LIST_EDIT)?;
        let dir = mods_dir.join(folder);
        fs::create_dir(&dir)
            .map_err(|e| AppError::new(format!("Не удалось создать папку {}: {e}", dir.display())))?;
        let undo = |dir: &Path| {
            let _ = fs::remove_file(dir.join("meta.ini"));
            let _ = fs::remove_dir(dir);
        };
        if let Err(e) = meta::write(&dir, &text) {
            undo(&dir);
            return Err(AppError::new(e).into());
        }
        let separator = kind == Kind::Separator;
        let mut mods = s.profile.mods.clone();
        let at = insert_index(&mods, at);
        mods.insert(
            at,
            ModEntry {
                name: folder.to_string(),
                display_name: clean.to_string(),
                kind: if separator { ModKind::Separator } else { ModKind::Regular },
                is_separator: separator,
                priority: 0,
                enabled: !separator,
                path: Some(dir.clone()),
                reference_file: None,
                in_modlist: true,
                meta: Some(MetaIni::parse(&text)),
                meta_error: None,
            },
        );
        for (i, m) in mods.iter_mut().enumerate() {
            m.priority = i as u32;
        }
        if let Err(e) = s.instance.write_modlist(&s.profile.name, &mods) {
            undo(&dir);
            return Err(AppError::from(e).into());
        }
        s.profile.mods = mods;
        s.generation += 1;
        s.rebuild_plugins();
        Ok(s.ids.assign(folder))
    }

    // ---------------------------------------------------------------------- metadata

    /// Edits `meta.ini` of one row: `check` refuses rows the action does not fit, `edit` changes
    /// the editor. Writes only when the bytes change; the session's metadata follows. No event.
    fn le_meta(
        self: &Arc<Self>,
        id: u32,
        check: &dyn Fn(&Row) -> AppResult<()>,
        edit: &mut dyn FnMut(&Session, &Row, &mut meta::Editor) -> AppResult<()>,
    ) -> AppResult<()> {
        self.le_meta_then(id, check, edit, &mut |_, _| {})
    }

    /// [`Core::le_meta`], then `after` once the new `meta.ini` is on disk (still under the session
    /// lock; not called when nothing changed or the write failed).
    fn le_meta_then(
        self: &Arc<Self>,
        id: u32,
        check: &dyn Fn(&Row) -> AppResult<()>,
        edit: &mut dyn FnMut(&Session, &Row, &mut meta::Editor) -> AppResult<()>,
        after: &mut dyn FnMut(&Session, &Row),
    ) -> AppResult<()> {
        self.wait_ready();
        self.with_session(|s| row_of(s, id).and_then(|r| check(&r)))?;
        self.le_refusal()?;
        let _install = self.le_install()?;
        let changed = self.with_session_mut(|s| {
            self.le_refusal_in(s)?;
            let row = row_of(s, id)?;
            check(&row)?;
            let dir = row.dir.clone().ok_or_else(|| no_folder(&row.display))?;
            let old = meta::read(&dir).map_err(AppError::new)?;
            let mut e = meta::Editor::new(old);
            edit(s, &row, &mut e)?;
            let Some(new) = e.finish() else {
                return Ok(false);
            };
            meta::write(&dir, &new).map_err(AppError::new)?;
            if let Some(m) = s.profile.mods.get_mut(row.index) {
                m.meta = Some(MetaIni::parse(&new));
                m.meta_error = None;
            }
            after(s, &row);
            Ok(true)
        })?;
        if changed {
            self.events.mods_changed();
        }
        Ok(())
    }

    /// `setSeparatorColor`: `color` = `#rrggbb` (the alpha of a colour MO2 set is kept, else
    /// opaque); `None` = MO2's «Reset Color» (the key removed).
    pub fn set_separator_color(self: &Arc<Self>, id: u32, color: Option<&str>) -> AppResult<()> {
        let rgb = match color {
            Some(c) => Some(meta::parse_hex(c).ok_or_else(|| AppError::new(COLOR))?),
            None => None,
        };
        self.le_meta(
            id,
            &|r| {
                if r.kind == ModKind::Separator {
                    Ok(())
                } else {
                    Err(AppError::new(NOT_SECTION))
                }
            },
            &mut |_, _, e| {
                color_edit(e, rgb);
                Ok(())
            },
        )
    }

    /// `setModNotes`: the short note (`comments`, one line, ≤ 200) and the long note (`notes`,
    /// ≤ 20 000, line breaks kept); "" clears. A note that is the one shown now is not rewritten
    /// (MO2's HTML stays). Separators and copies too.
    pub fn set_mod_notes(self: &Arc<Self>, id: u32, comments: &str, notes: &str) -> AppResult<()> {
        let short = short_note(comments);
        if short.chars().count() > COMMENTS_MAX {
            return Err(AppError::new(format!("Короткая заметка длиннее {COMMENTS_MAX} символов")));
        }
        let long = long_note(notes);
        if long.chars().count() > NOTES_MAX {
            return Err(AppError::new("Заметка длиннее 20 000 символов"));
        }
        self.le_meta(
            id,
            &|r| match r.kind {
                ModKind::Foreign => Err(no_folder(&r.display)),
                _ => Ok(()),
            },
            &mut |_, _, e| {
                let now = e.text("comments").unwrap_or_default();
                if now.trim() != short && (e.has("comments") || !short.is_empty()) {
                    e.set("comments", &short);
                }
                let shown = e.text("notes").as_deref().and_then(crate::mods::notes_text);
                if shown != crate::mods::notes_text(&long) {
                    if !long.trim().is_empty() {
                        e.set("notes", &long);
                    } else if e.has("notes") {
                        e.set("notes", "");
                    }
                }
                Ok(())
            },
        )
    }

    /// `getModInfo` («Сведения» opened): `meta.ini`'s own values, the ones the window edits — the
    /// version, the author (not Nexus's `uploader`), the link only when it is the mod's own
    /// (`hasCustomURL`; absent: MO2's inference, a link without a Nexus id) and the Nexus id
    /// `modid` (not the page `ModRow.nexusId` may read from the archive name). `ModRow` shows
    /// computed values (the uploader, the Nexus page as the link, the page id): saved back they
    /// would become the mod's own. Regular mods only (`setModInfo`'s refusals). Read-only.
    pub fn get_mod_info(&self, id: u32) -> AppResult<ModInfoEdit> {
        self.wait_ready();
        let dir = self.with_session(|s| {
            let row = row_of(s, id)?;
            info_row(&row)?;
            row.dir.clone().ok_or_else(|| no_folder(&row.display))
        })?;
        let m = meta::read(&dir)
            .map_err(AppError::new)?
            .map(|b| MetaIni::parse(&b))
            .unwrap_or_default();
        Ok(ModInfoEdit {
            version: m.version.unwrap_or_default(),
            author: m.author.unwrap_or_default(),
            url: if m.has_custom_url { m.url.unwrap_or_default() } else { String::new() },
            nexus_id: m.mod_id,
        })
    }

    /// `setModInfo` («Сведения»): `version`, `author`, `url` (+ `hasCustomURL`), the Nexus id
    /// (`modid`, 0 = not from Nexus; a new id also resets what MO2 learnt from the old page:
    /// `lastNexusQuery` to «never», `newestVersion` / `ignoredVersion` cleared — as MO2's Nexus
    /// tab asks the new page; the same id keeps them, an ignored update too). Only changed keys
    /// are written.
    ///
    /// The link: a link of the mod's own is written with `hasCustomURL=true`. The Nexus page of
    /// the old id (`modid` or the page [`crate::nexus::meta_page_id`] reads) or of the new one is
    /// no link of its own (the list shows the page of the id anyway): it is not written, and a
    /// link of the mod's own it replaces is cleared. "" clears the mod's own link; a link MO2
    /// keeps without `hasCustomURL` (the window does not show it) stays — unless it is the old
    /// page and the id changed (it would keep the old page, see
    /// `doryx_install::archive::layout::installed_nexus_id`).
    ///
    /// A version set here is recorded for the timeline (no update, no replaced mod) once
    /// `meta.ini` is written. Regular mods only.
    pub fn set_mod_info(self: &Arc<Self>, id: u32, info: &ModInfoEdit) -> AppResult<()> {
        let version = one_line(&info.version);
        let author = one_line(&info.author);
        let url = info.url.trim().to_string();
        if version.chars().count() > VERSION_MAX {
            return Err(AppError::new(format!("Версия длиннее {VERSION_MAX} символов")));
        }
        if author.chars().count() > AUTHOR_MAX {
            return Err(AppError::new(format!("Имя автора длиннее {AUTHOR_MAX} символов")));
        }
        if !url.is_empty() && !valid_url(&url) {
            return Err(AppError::new("Ссылка должна начинаться с http:// или https:// и не содержать пробелов"));
        }
        if info.nexus_id.is_some_and(|n| n <= 0 || n > i64::from(i32::MAX)) {
            return Err(AppError::new("Номер на Nexus — целое число больше нуля"));
        }
        let nexus = info.nexus_id;
        // The version change, recorded for the timeline only once `meta.ini` is written.
        let noted: std::cell::RefCell<Option<(Option<String>, String)>> = std::cell::RefCell::new(None);
        self.le_meta_then(
            id,
            &info_row,
            &mut |_, _, e| {
                let before = e.before();
                let old_version = e.text("version");
                if e.set_if_changed("version", &version) {
                    *noted.borrow_mut() = Some((old_version, version.clone()));
                }
                e.set_if_changed("author", &author);
                let old_id = before.mod_id;
                let old_page = crate::nexus::meta_page_id(&before);
                let id_changed = old_id != nexus;
                let page_of = |u: &str, ids: &[Option<i64>]| ids.iter().flatten().any(|&i| crate::nexus::is_sse_page_url(u, i));
                let stored = before.url.as_deref().map(str::trim).filter(|u| !u.is_empty());
                let custom = before.has_custom_url;
                if url.is_empty() || page_of(&url, &[old_id, old_page, nexus]) {
                    // No link of its own: the list shows the Nexus page of the id.
                    let stale = id_changed && stored.is_some_and(|u| page_of(u, &[old_id, old_page]) && !page_of(u, &[nexus]));
                    let kept = !url.is_empty() && stored == Some(url.as_str()) && !stale;
                    if (custom && !kept) || (!custom && stale) {
                        if stored.is_some() {
                            e.set("url", "");
                        }
                        if custom {
                            e.set_raw("hasCustomURL", "false");
                        }
                    }
                } else {
                    let url_changed = e.set_if_changed("url", &url);
                    // MO2's inference (no key: a link without an id is the mod's own) is written
                    // down once something changes: a new id would turn it off.
                    if !custom || (!e.has("hasCustomURL") && (url_changed || id_changed)) {
                        e.set_raw("hasCustomURL", "true");
                    }
                }
                if id_changed {
                    e.set_raw("modid", &nexus.unwrap_or(0).to_string());
                    e.set("lastNexusQuery", NEVER_ASKED);
                    for k in ["newestVersion", "ignoredVersion"] {
                        if !e.text(k).unwrap_or_default().is_empty() {
                            e.set(k, "");
                        }
                    }
                }
                Ok(())
            },
            &mut |s, row| {
                if let Some((from, to)) = noted.borrow_mut().take() {
                    self.timeline_note_version(&s.instance, &row.name, from, Some(to));
                }
            },
        )
    }

    /// `setUpdateIgnored`: `ignoredVersion` = the newest version known (the one `ModRow` shows,
    /// else the update check's); rows without a known update, separators, copies and game entries
    /// are skipped; `false` clears `ignoredVersion`. Unknown ids are refused (nothing written).
    pub fn set_update_ignored(self: &Arc<Self>, ids: &[u32], ignored: bool) -> AppResult<()> {
        self.wait_ready();
        self.with_session(|s| ids.iter().try_for_each(|&id| row_of(s, id).map(drop)))?;
        self.le_refusal()?;
        let _install = self.le_install()?;
        let cache = self.nexus_dir().join(doryx_nexus::updates::CACHE_FILE);
        let changed = self.with_session_mut(|s| {
            self.le_refusal_in(s)?;
            let pack = self.pack_latest_for_list(s);
            let mut changed = false;
            let mut seen: HashSet<usize> = HashSet::new();
            for &id in ids {
                let row = row_of(s, id)?;
                if row.kind != ModKind::Regular || !seen.insert(row.index) {
                    continue;
                }
                let Some(dir) = row.dir.clone() else { continue };
                let m = &s.profile.mods[row.index];
                let target = if ignored {
                    let known = crate::mods::known_newest(m.meta.as_ref(), &pack).or_else(|| {
                        let page = crate::nexus::installed_page_id(m)?;
                        let v = doryx_nexus::updates::cached_version(&cache, page)?;
                        let installed = m.meta.as_ref().and_then(|x| x.version.clone());
                        crate::mods::is_newer(&v, installed.as_deref()).then_some(v)
                    });
                    let Some(k) = known else { continue };
                    k
                } else {
                    String::new()
                };
                let old = meta::read(&dir).map_err(AppError::new)?;
                let mut e = meta::Editor::new(old);
                if ignored {
                    e.set_if_changed("ignoredVersion", &target);
                } else if !e.text("ignoredVersion").unwrap_or_default().is_empty() {
                    e.set("ignoredVersion", "");
                }
                let Some(new) = e.finish() else { continue };
                meta::write(&dir, &new).map_err(AppError::new)?;
                if let Some(m) = s.profile.mods.get_mut(row.index) {
                    m.meta = Some(MetaIni::parse(&new));
                    m.meta_error = None;
                }
                changed = true;
            }
            Ok(changed)
        })?;
        if changed {
            self.events.mods_changed();
        }
        Ok(())
    }

    // ------------------------------------------------------------------------- copies

    /// `backupMod`: see the module docs and [`copy`]. The copy «<name>_backup<N>» (first free N
    /// from 1) is MO2's backup: last in the list, switched off, never in `modlist.txt`.
    pub fn backup_mod(self: &Arc<Self>, id: u32) -> AppResult<ModEditResult> {
        self.wait_ready();
        let row = self.with_session(|s| row_of(s, id))?;
        match row.kind {
            ModKind::Separator => return Err(AppError::new(SECTION_COPY)),
            ModKind::Backup => return Err(AppError::new(COPY_OF_COPY)),
            ModKind::Foreign => return Err(no_folder(&row.display)),
            ModKind::Regular => {}
        }
        let src = row.dir.clone().ok_or_else(|| no_folder(&row.display))?;
        let mut op = self.timeline_op(TimelineEventKind::Edit);
        self.le_refusal()?;
        let _install = self.le_install()?;
        let guard = self.begin_list_write()?;
        let (mods_dir, copy_name) = self.with_session(|s| {
            let mods_dir = s.instance.paths.mods.clone();
            let mut n = 1u32;
            let name = loop {
                let c = format!("{}_backup{n}", row.name);
                if !names::taken(&mods_dir, s.profile.mods.iter().map(|m| m.name.as_str()), &c, None) {
                    break c;
                }
                n += 1;
            };
            Ok((mods_dir, name))
        })?;
        let staged = self.le_stage_copy(&src, &mods_dir, &copy_name, &format!("Копия мода «{}»", row.name))?;
        let r = self.with_session_mut(|s| -> AppResult<u32> {
            self.le_refusal_in(s)?;
            if names::taken(&mods_dir, s.profile.mods.iter().map(|m| m.name.as_str()), &copy_name, None) {
                return Err(AppError::new(format!("Папка «{copy_name}» уже есть — повторите.")));
            }
            durable_rename_dir(&staged.dir, &mods_dir.join(&copy_name))
                .map_err(|e| AppError::new(format!("Копия не поставлена в папку модов: {e}")))?;
            // The lists do not change (MO2 never lists a copy): the operation notes it itself.
            self.timeline_note(s, reason::LIST_EDIT);
            let id = s.ids.assign(&copy_name);
            if let Err(e) = self.resync(s) {
                self.mark_stale(s, &e);
            }
            Ok(id)
        });
        staged.finish();
        let id = match r {
            Ok(id) => id,
            Err(e) => {
                op.discard();
                return Err(e);
            }
        };
        let message = format!("Копия: «{copy_name}»");
        op.fresh();
        op.set_title(message.clone());
        let event = op.finish();
        drop(guard);
        self.log(&format!("list-edit: copy «{}» → «{copy_name}»", row.name));
        self.le_changed();
        Ok(ModEditResult {
            id: Some(id),
            message,
            timeline_event_id: event.map(|e| e.id),
        })
    }

    /// `restoreModBackup`: the original's folder goes to `dxmod\replaced` (as «Удалить мод»
    /// names it), the copy is copied back under the original's name (the copy stays); the lists
    /// are not touched, so the place and state in every profile stay. Without the original, it
    /// comes back right above the copies (MO2 keeps them last), switched off, in the active
    /// profile. One `update` event; «Машина времени» brings the previous folder back.
    pub fn restore_mod_backup(self: &Arc<Self>, backup_id: u32) -> AppResult<ModEditResult> {
        self.wait_ready();
        let row = self.with_session(|s| row_of(s, backup_id))?;
        let original = match (row.kind, crate::mods::backup_original(&row.name)) {
            (ModKind::Backup, Some(o)) => o,
            _ => return Err(AppError::new(NOT_COPY)),
        };
        let src = row.dir.clone().ok_or_else(|| no_folder(&row.display))?;
        let mut op = self.timeline_op(TimelineEventKind::Update);
        self.le_refusal()?;
        // The hunt may be testing the folder that would be swapped (checked again under the lock).
        let (inst, mods_dir) = self.with_session(|s| Ok((s.instance.clone(), s.instance.paths.mods.clone())))?;
        if self.le_hunt(&inst) {
            return Err(AppError::new(HUNT));
        }
        let _install = self.le_install()?;
        let guard = self.begin_list_write()?;
        let staged = self.le_stage_copy(&src, &mods_dir, &original, &format!("Возврат «{original}» из копии"))?;
        let r = self.with_session_mut(|s| Ok(self.le_put_back(s, &original, &staged.dir)));
        staged.finish();
        let (id, kept, inst) = match r? {
            Ok(v) => v,
            Err(f) => {
                if f.changed {
                    op.always();
                    drop(op);
                    drop(guard);
                    self.le_changed();
                } else {
                    op.discard();
                }
                return Err(f.error);
            }
        };
        lock(&self.size_cache).remove(&mods_dir.join(&original));
        let message = match &kept {
            Some(_) => {
                self.timeline_note_swap(&inst, &original, kept.as_deref().unwrap_or(Path::new("")));
                format!(
                    "«{original}» возвращён из копии «{}»; прежняя папка сохранена — вернуть её можно в «Машине времени»",
                    row.name
                )
            }
            None => {
                self.timeline_folders_outside(&inst, std::slice::from_ref(&original));
                format!("«{original}» возвращён из копии «{}» (выключен, над копиями)", row.name)
            }
        };
        op.fresh();
        op.set_title(format!("Восстановлен «{original}» из копии «{}»", row.name));
        let event = op.finish();
        drop(guard);
        self.log(&format!(
            "list-edit: «{original}» put back from «{}» (old folder: {:?})",
            row.name, kept
        ));
        self.le_changed();
        Ok(ModEditResult {
            id: Some(id),
            message,
            timeline_event_id: event.map(|e| e.id),
        })
    }

    /// The copy staged at `staged` goes in as `original`, under the session lock: (its id, where
    /// the old folder went, the instance).
    #[allow(clippy::type_complexity)]
    fn le_put_back(
        &self,
        s: &mut Session,
        original: &str,
        staged: &Path,
    ) -> Result<(u32, Option<PathBuf>, Arc<doryx_core::Instance>), Failure> {
        self.le_refusal_in(s)?;
        // Again under the lock: a hunt may have started during the copy.
        if self.le_hunt(&s.instance) {
            return Err(AppError::new(HUNT).into());
        }
        let mods_dir = s.instance.paths.mods.clone();
        let current = s
            .profile
            .mods
            .iter()
            .find(|m| eq_fold(&m.name, original))
            .and_then(|m| m.path.clone().map(|p| (m.name.clone(), p)))
            .filter(|(_, p)| p.is_dir())
            .or_else(|| {
                let p = mods_dir.join(original);
                p.is_dir().then(|| (original.to_string(), p))
            });
        let inst = s.instance.clone();
        match current {
            Some((name, dir)) => {
                let replaced = instance_data_dir(&s.instance).join(crate::install::REPLACED_DIR);
                let fallback = mods_dir.join(doryx_install::archive::install::REPLACED_FALLBACK);
                let (kept, _) = crate::uninstall::move_aside(&dir, &replaced, &fallback, &name, false).map_err(|e| {
                    AppError::new(format!(
                        "Не удалось убрать папку «{name}» в {}: {e}. Возможно, её файлы открыты другой \
                         программой — закройте её и повторите.",
                        replaced.display()
                    ))
                })?;
                if let Err(e) = durable_rename_dir(staged, &dir) {
                    let back = durable_rename_dir(&kept, &dir).is_ok();
                    let note = if back { String::new() } else { self.le_resync_note(s) };
                    return Err(Failure {
                        error: AppError::new(format!(
                            "Копия не поставлена на место «{name}»: {e}. {}{note}",
                            if back {
                                "Прежняя папка возвращена, ничего не изменено.".to_string()
                            } else {
                                format!("Прежняя папка осталась в {} — верните её в папку mods сами.", kept.display())
                            }
                        )),
                        changed: !back,
                    });
                }
                self.timeline_note(s, reason::LIST_EDIT);
                if let Err(e) = self.resync(s) {
                    self.mark_stale(s, &e);
                }
                let id = s.ids.get(&name).unwrap_or_else(|| s.ids.assign(&name));
                Ok((id, Some(kept), inst))
            }
            None => {
                self.backup_profile_strict(s, reason::LIST_EDIT)?;
                let dir = mods_dir.join(original);
                durable_rename_dir(staged, &dir)
                    .map_err(|e| AppError::new(format!("Копия не поставлена в папку модов: {e}")))?;
                let mut mods = s.profile.mods.clone();
                let at = insert_index(&mods, None);
                let kind = ModKind::from_folder_name(original);
                let text = fs::read(dir.join("meta.ini")).ok();
                mods.insert(
                    at,
                    ModEntry {
                        name: original.to_string(),
                        display_name: original.strip_suffix("_separator").unwrap_or(original).to_string(),
                        kind,
                        is_separator: kind == ModKind::Separator,
                        priority: 0,
                        enabled: false,
                        path: Some(dir.clone()),
                        reference_file: None,
                        in_modlist: true,
                        meta: text.as_deref().map(MetaIni::parse),
                        meta_error: None,
                    },
                );
                for (i, m) in mods.iter_mut().enumerate() {
                    m.priority = i as u32;
                }
                if let Err(e) = s.instance.write_modlist(&s.profile.name, &mods) {
                    let back = durable_rename_dir(&dir, staged).is_ok();
                    return Err(Failure {
                        error: AppError::new(format!(
                            "Не удалось записать список модов: {e}. {}",
                            if back {
                                "Ничего не изменено.".to_string()
                            } else {
                                format!("Папка «{original}» осталась в папке модов (выключена).")
                            }
                        )),
                        changed: !back,
                    });
                }
                s.profile.mods = mods;
                s.generation += 1;
                s.rebuild_plugins();
                Ok((s.ids.assign(original), None, inst))
            }
        }
    }

    /// Copies `src` into a staging run on the mods volume (task «mod-backup»), refused when the
    /// disk lacks the folder's size + 1 GB or its free space cannot be read. The staged folder is
    /// named `name`.
    fn le_stage_copy(&self, src: &Path, mods_dir: &Path, name: &str, title: &str) -> AppResult<Staged> {
        let size = copy::tree_size(src)
            .map_err(|e| AppError::new(format!("Папка {} не прочитана: {e}", src.display())))?;
        let free = self.le_free_space(mods_dir).ok_or_else(|| AppError::new(FREE_UNKNOWN))?;
        if free < size.saturating_add(COPY_RESERVE) {
            return Err(AppError::new(format!(
                "Не хватает места на диске: нужно {} (размер мода и 1 ГБ запаса), свободно {}.",
                crate::nexus::size_text(size.saturating_add(COPY_RESERVE)),
                crate::nexus::size_text(free)
            )));
        }
        let task = self.events.task_with_outcome(TASK_COPY, title, TaskOutcome::Failed);
        let run = copy::staging_run(mods_dir)
            .map_err(|e| AppError::new(format!("Папка для копии не создана: {e}")))?;
        let dir = run.join(name);
        #[cfg(test)]
        let fail_after = *lock(&self.listedit.fail_copy_after);
        #[cfg(not(test))]
        let fail_after: Option<u64> = None;
        let total = size.max(1) as f64;
        let r = copy::copy_tree(
            src,
            &dir,
            &mut |done| {
                self.events.task_progress(
                    TASK_COPY,
                    Some(done as f64 / total),
                    Some(format!(
                        "{} из {}",
                        crate::nexus::size_text(done),
                        crate::nexus::size_text(size)
                    )),
                )
            },
            fail_after,
        );
        if let Err(e) = r {
            copy::finish_run(&run);
            return Err(AppError::new(format!(
                "Копия не сделана: {e}. В папке модов ничего не появилось."
            )));
        }
        task.set_outcome(Some(TaskOutcome::Done));
        Ok(Staged { run, dir })
    }

    // ------------------------------------------------------------------------- export

    /// The build's name for the export: the owner's own, else the instance folder.
    fn le_build_title(&self, inst: &doryx_core::Instance) -> String {
        self.settings
            .read(|st| st.instance(&inst.dir).and_then(|i| i.build_name.as_ref()).map(|b| b.title.clone()))
            .unwrap_or_else(|| {
                inst.dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Сборка".into())
            })
    }

    /// `getModListText`: see [`export`]. Read-only (works while MO2 runs).
    pub fn get_mod_list_text(&self, format: ModListExportFormat, enabled_only: bool) -> AppResult<String> {
        self.wait_ready();
        let rows = self.list_mods()?;
        let (title, profile, copies) = self.with_session(|s| {
            let copies: HashSet<u32> = s
                .profile
                .mods
                .iter()
                .filter(|m| m.kind == ModKind::Backup)
                .filter_map(|m| s.ids.get(&m.name))
                .collect();
            Ok((self.le_build_title(&s.instance), s.profile.name.clone(), copies))
        })?;
        let items = export::items(&rows, &|r| copies.contains(&r.id));
        Ok(match format {
            ModListExportFormat::Text => {
                let date = chrono::Local::now().format("%d.%m.%Y").to_string();
                export::text(&title, &profile, &date, &items, enabled_only)
            }
            ModListExportFormat::Csv => export::csv(&items, enabled_only),
        })
    }

    /// The file name `saveModList` suggests: «<сборка> — <профиль>.txt|.csv».
    pub fn mod_list_file_name(&self, format: ModListExportFormat) -> AppResult<String> {
        self.wait_ready();
        let ext = match format {
            ModListExportFormat::Text => "txt",
            ModListExportFormat::Csv => "csv",
        };
        self.with_session(|s| Ok(export::file_name(&self.le_build_title(&s.instance), &s.profile.name, ext)))
    }

    /// `saveModList` after the dialog: writes the export to `path` (temp file, then rename).
    pub fn write_mod_list(&self, format: ModListExportFormat, enabled_only: bool, path: &Path) -> AppResult<()> {
        let text = self.get_mod_list_text(format, enabled_only)?;
        doryx_core::fsutil::atomic_write(path, text.as_bytes())
            .map_err(|e| AppError::new(format!("Список не сохранён в {}: {e}", path.display())))
    }
}

/// A staged copy: removes its run folder when finished (the staged folder was moved out, or it
/// is not wanted).
struct Staged {
    run: PathBuf,
    dir: PathBuf,
}

impl Staged {
    fn finish(self) {
        copy::finish_run(&self.run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_and_links() {
        assert_eq!(short_note(" Не обновлять\r\n  патч ломается \n"), "Не обновлять патч ломается");
        assert_eq!(long_note("a\r\nb\r\rc  \n\n"), "a\nb\n\nc");
        assert_eq!(one_line(" 1.2 \n 3 "), "1.2 3");
        assert!(valid_url("https://www.nexusmods.com/skyrimspecialedition/mods/1"));
        assert!(valid_url("HTTP://x.ru/путь"));
        assert!(!valid_url("ftp://x"));
        assert!(!valid_url("https://"));
        assert!(!valid_url("https://a b"));
    }
}
