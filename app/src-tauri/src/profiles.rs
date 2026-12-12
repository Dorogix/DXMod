//! MO2 parity, part 2: profiles (`listProfiles`, `createProfile`, `renameProfile`,
//! `removeProfile`, `setProfileOptions`), as MO2 2.5 keeps them (`profile.cpp`,
//! `profilesdialog.cpp`, the game plugin's `initializeProfile`): a profile is the folder
//! `<profiles>\<name>` with `modlist.txt`, `plugins.txt`, `loadorder.txt`, `lockedorder.txt`,
//! `archives.txt` and `settings.ini` (`[General] LocalSaves / LocalSettings /
//! AutomaticArchiveInvalidation`), its own `Skyrim.ini` / `SkyrimPrefs.ini` /
//! `SkyrimCustom.ini` when `LocalSettings`, its own `saves\` when `LocalSaves`.
//!
//! - **New** ([`Core::create_profile`]): a copy is MO2's `createPtrFrom` (every file and
//!   folder) — without the saves unless asked (and both profiles have their own); an empty
//!   profile is MO2's `new Profile`: every mod off (DXMod keeps the active profile's order and
//!   sections, where MO2 would sort an empty list by name), only the game's own plugins,
//!   `archives.txt` touched; with own INIs the profile gets copies of the INIs the game uses now
//!   (MO2 copies My Games' — the same when the open profile has none). Built next to `profiles`
//!   and renamed in at once; one «Машина времени» event in the new profile («Создан профиль»).
//!   A copy also takes DXMod's own mod locks and sort mode of the profile; an empty one starts
//!   without any (a record a removed profile of the same name left is dropped).
//! - **Rename** ([`Core::rename_profile`]): the folder (a change of case through a temporary
//!   name); `ModOrganizer.ini` `selected_profile` follows; DXMod's own records follow
//!   ([`follow`]); the open profile is opened again under its new name.
//! - **Remove** ([`Core::remove_profile`]): the folder (with its own saves) goes to
//!   `<instance>\dxmod\replaced\profiles\<name>-<time>` — refused for the open profile, MO2's
//!   selected one and the last regular profile. DXMod's own mod locks and sort mode of the
//!   profile are dropped. (Its «Машина времени» events stay in the log, keyed by the name: a new
//!   profile of the same name shows them.)
//! - **Options** ([`Core::set_profile_options`]): `LocalSaves` on creates `saves\` (the saves of
//!   My Games are not moved); `LocalSettings` on copies the INIs the game uses now into the
//!   profile unless it has its own; off leaves the files where they are, unused. Only the two
//!   lines of `settings.ini` change ([`files::set_flags`]). One «Машина времени» event of that
//!   profile.
//!
//! Every write is refused (Russian) while MO2, the game or a tool runs, DXMod is busy, an install
//! runs, and for DXMod's service profiles («Охотник», «Примерочная»); a crash hunt or a try-on of
//! the profile refuses its rename and removal. Names: [`names`]. `listProfiles` only reads and
//! works while MO2 runs.

pub mod files;
pub mod follow;
pub mod names;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use doryx_core::Instance;
use doryx_core::profile::ProfileSettings;
use doryx_core::qsettings::QSettings;
use doryx_core::text::eq_fold;
use doryx_core::{ModKind, platform};

use crate::api::{ProfileCreate, ProfileInfo, ProfileOptions, TimelineEventKind};
use crate::backup::reason;
use crate::error::{AppError, AppResult};
use crate::launch::find_file_ci;
use crate::mo2ini::{Mo2Ini, bytearray_value};
use crate::recovery::instance_data_dir;
use crate::state::{Core, Session, is_test_profile};
use crate::timeline::Rec;
use crate::timeline::store::{durable_rename_dir, write_durable};

/// What a service profile refusal says DXMod does not do there.
const SERVICE: &str = "профили сборки DXMod сейчас не меняет";
pub const SERVICE_PROFILE: &str = "Это служебный профиль DXMod — его меняет только сама примерочная или «Охотник»";
pub const ACTIVE: &str = "Это активный профиль — сначала переключитесь на другой";
pub const MO2_SELECTED: &str = "Этот профиль сейчас выбран в MO2 — сначала выберите в MO2 другой";
pub const LAST: &str = "Это последний профиль сборки";
pub const HUNT: &str = "Идёт поиск виновника вылета («Охотник») — профили можно менять после его окончания.";
pub const TRY_ON: &str = "В этом профиле идёт примерка («Примерочная») — сначала оставьте или отмените её.";
/// Task of a new profile in `tasks`.
pub const TASK_CREATE: &str = "profile-create";

/// The refusal of a profile that is not there.
fn missing(name: &str) -> AppError {
    AppError::new(format!("Профиля «{name}» нет"))
}

/// `ModOrganizer.ini` `selected_profile` as written now (`None`: none, or the file unreadable).
pub fn mo2_selected(inst: &Instance) -> Option<String> {
    let data = std::fs::read(&inst.ini_path).ok()?;
    QSettings::parse(&data).string("selected_profile").filter(|s| !s.trim().is_empty())
}

/// The profile folder named `name` (its exact spelling; ignoring case when no exact match).
fn find(inst: &Instance, name: &str) -> AppResult<String> {
    let name = name.trim();
    let all = inst.profile_names()?;
    all.iter()
        .find(|p| p.as_str() == name)
        .or_else(|| all.iter().find(|p| eq_fold(p, name)))
        .cloned()
        .ok_or_else(|| missing(name))
}

fn guard_service(name: &str) -> AppResult<()> {
    if is_test_profile(name) {
        Err(AppError::new(SERVICE_PROFILE))
    } else {
        Ok(())
    }
}

/// The real profile of a try-on that is not finished (`tryon.json`, phase not `done`).
fn tryon_real(inst: &Instance) -> Option<String> {
    let path = crate::tryon::tryon_dir(&instance_data_dir(inst)).join(crate::tryon::FILE);
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if v.get("phase")?.as_str()? == "done" {
        return None;
    }
    v.get("realProfile")?.as_str().map(str::to_string)
}

/// Writes `ModOrganizer.ini` `selected_profile` = `to` when it names `from` now. Returns whether
/// it was written.
fn follow_selected(inst: &Instance, from: &str, to: &str) -> AppResult<bool> {
    let data = std::fs::read(&inst.ini_path)
        .map_err(|e| AppError::new(format!("ModOrganizer.ini не прочитан: {e}")))?;
    if !QSettings::parse(&data).string("selected_profile").is_some_and(|s| eq_fold(&s, from)) {
        return Ok(false);
    }
    let mut ini = Mo2Ini::parse(&data).map_err(AppError::new)?;
    ini.set_general_raw("selected_profile", &bytearray_value(to.as_bytes()));
    inst.ensure_mo2_not_running()?;
    write_durable(&inst.ini_path, &ini.to_bytes())
        .map_err(|e| AppError::new(format!("ModOrganizer.ini не записан: {e}")))?;
    Ok(true)
}

/// The lists of an empty profile: every mod of `s` off (foreign entries stay as MO2 lists them),
/// its order kept; `plugins.txt` with no plugin (the game's own load always).
fn empty_lists(s: &Session) -> AppResult<(Vec<u8>, Vec<u8>)> {
    let mut mods = s.profile.mods.clone();
    for m in &mut mods {
        if m.kind != ModKind::Foreign {
            m.enabled = false;
        }
    }
    let modlist = doryx_core::modlist::serialize_modlist(doryx_core::mods::modlist_lines(&mods))?;
    let plugins =
        doryx_core::pluginlists::serialize_plugins_txt(std::iter::empty::<(&str, bool)>(), platform::ansi_code_page())?;
    Ok((modlist, plugins.bytes))
}

/// What a new profile is made of (also the first profile of «Новая сборка», [`crate::new_instance`]).
pub(crate) struct Plan<'a> {
    pub from: Option<&'a Path>,
    pub copy_saves: bool,
    /// `modlist.txt` and `plugins.txt` of an empty profile (`from` = `None`).
    pub lists: Option<(Vec<u8>, Vec<u8>)>,
    pub local_saves: bool,
    pub local_settings: bool,
    /// `AutomaticArchiveInvalidation` of an empty profile's `settings.ini`.
    pub archive_invalidation: bool,
    pub ini_from: Vec<PathBuf>,
    pub game_dir: PathBuf,
}

/// Builds the new profile in the empty folder `dir`.
pub(crate) fn build(dir: &Path, p: &Plan) -> AppResult<()> {
    let io = |what: &str, e: std::io::Error| AppError::new(format!("{what}: {e}"));
    let settings = match p.from {
        Some(src) => {
            files::copy_profile(src, dir, p.copy_saves).map_err(|e| io("Профиль не скопирован", e))?;
            let old = std::fs::read(dir.join("settings.ini")).unwrap_or_default();
            let flags = [("LocalSaves", p.local_saves), ("LocalSettings", p.local_settings)];
            files::set_flags(&old, &flags).map_err(AppError::new)?.unwrap_or(old)
        }
        None => {
            let (modlist, plugins) = p.lists.as_ref().ok_or_else(|| AppError::new("Внутренняя ошибка: нет списков"))?;
            std::fs::write(dir.join("modlist.txt"), modlist).map_err(|e| io("modlist.txt не записан", e))?;
            std::fs::write(dir.join("plugins.txt"), plugins).map_err(|e| io("plugins.txt не записан", e))?;
            std::fs::write(dir.join("archives.txt"), b"").map_err(|e| io("archives.txt не записан", e))?;
            files::new_settings(p.local_saves, p.local_settings, p.archive_invalidation)
        }
    };
    std::fs::write(dir.join("settings.ini"), settings).map_err(|e| io("settings.ini не записан", e))?;
    if p.local_saves {
        std::fs::create_dir_all(dir.join(files::SAVES)).map_err(|e| io("Папка сохранений не создана", e))?;
    }
    if p.local_settings {
        files::fill_inis(dir, &p.ini_from, &p.game_dir).map_err(|e| io("INI профиля не скопированы", e))?;
    }
    Ok(())
}

impl Core {
    fn pf_refusal(&self) -> AppResult<()> {
        match self.build_write_refusal(SERVICE) {
            Some(r) => Err(AppError::new(r)),
            None => Ok(()),
        }
    }

    fn pf_refusal_in(&self, s: &Session) -> AppResult<()> {
        match self.build_write_refusal_in(&s.instance, &s.profile.name, SERVICE) {
            Some(r) => Err(AppError::new(r)),
            None => Ok(()),
        }
    }

    /// A crash hunt, or a try-on of `name`, refuses its rename and removal.
    fn pf_busy(&self, inst: &Instance, name: &str) -> AppResult<()> {
        if self.hunt_active_in(inst) {
            return Err(AppError::new(HUNT));
        }
        if tryon_real(inst).is_some_and(|r| eq_fold(&r, name)) {
            return Err(AppError::new(TRY_ON));
        }
        Ok(())
    }

    /// The open instance and the active profile's name.
    fn pf_inst(&self) -> AppResult<(Arc<Instance>, String)> {
        self.with_session(|s| Ok((s.instance.clone(), s.profile.name.clone())))
    }

    /// Where the INIs the game uses now are: the open profile's own (when it has them), then My
    /// Games (MO2's source, also for a file the open profile lacks).
    pub(crate) fn pf_current_inis(&self, s: &Session) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if s.profile.settings.local_settings == Some(true) {
            out.push(s.profile.dir.clone());
        }
        if let Ok(u) = s.user_dirs(self.user_dirs.as_ref()) {
            out.push(u.my_games);
        }
        out
    }

    /// `ProfileInfo` of one profile as it is now.
    fn pf_info(&self, name: &str) -> AppResult<ProfileInfo> {
        let (inst, active) = self.pf_inst()?;
        Ok(files::info(&inst, name, &active, mo2_selected(&inst).as_deref(), files::primaries_present(&inst)))
    }

    /// `listProfiles`: every profile folder, the regular ones first (by name), then DXMod's
    /// service ones. Read-only.
    pub fn list_profiles(&self) -> AppResult<Vec<ProfileInfo>> {
        self.wait_ready();
        let (inst, active) = self.pf_inst()?;
        let selected = mo2_selected(&inst);
        let primaries = files::primaries_present(&inst);
        let mut all = inst.profile_names()?;
        all.sort_by_key(|n| is_test_profile(n));
        Ok(all
            .iter()
            .map(|n| files::info(&inst, n, &active, selected.as_deref(), primaries))
            .collect())
    }

    /// `createProfile`: see the module docs.
    pub fn create_profile(self: &Arc<Self>, opts: &ProfileCreate) -> AppResult<ProfileInfo> {
        self.wait_ready();
        let (inst, _) = self.pf_inst()?;
        let name = names::clean(&opts.name, None, &inst.profile_names()?).map_err(AppError::new)?;
        let from = match opts.from.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            Some(f) => {
                let f = find(&inst, f)?;
                guard_service(&f)?;
                Some(f)
            }
            None => None,
        };
        self.pf_refusal()?;
        let _install = self.le_install()?;
        let _guard = self.begin_list_write()?;
        let src = from.as_ref().map(|f| inst.profile_dir(f));
        let copy_saves = opts.copy_saves
            && opts.local_saves
            && src.as_deref().is_some_and(|d| files::settings_of(d).local_saves == Some(true));
        let (ini_from, game_dir, lists) = self.with_session(|s| {
            let lists = if from.is_none() { Some(empty_lists(s)?) } else { None };
            Ok((self.pf_current_inis(s), s.instance.game.path.clone(), lists))
        })?;
        if let Some(d) = &src {
            let size = files::copy_size(d, copy_saves);
            let free = crate::preflight::checks::free_space(&inst.paths.profiles);
            if free.is_some_and(|f| f < size.saturating_add(64 << 20)) {
                return Err(AppError::new(format!(
                    "Не хватает места на диске: нужно {}, свободно {}.",
                    crate::nexus::size_text(size),
                    crate::nexus::size_text(free.unwrap_or(0))
                )));
            }
        }
        let plan = Plan {
            from: src.as_deref(),
            copy_saves,
            lists,
            local_saves: opts.local_saves,
            local_settings: opts.local_settings,
            archive_invalidation: false,
            ini_from,
            game_dir,
        };
        let task = self.events.task(TASK_CREATE, &format!("Новый профиль «{name}»"));
        let staging = files::staging_dir(&inst)
            .map_err(|e| AppError::new(format!("Папка для нового профиля не создана: {e}")))?;
        let target = inst.profile_dir(&name);
        let r = build(&staging, &plan).and_then(|()| {
            self.with_session(|s| {
                self.pf_refusal_in(s)?;
                names::clean(&name, None, &s.instance.profile_names()?).map_err(AppError::new)?;
                durable_rename_dir(&staging, &target)
                    .map_err(|e| AppError::new(format!("Профиль не перенесён в папку профилей: {e}")))
            })
        });
        drop(task);
        if let Err(e) = r {
            // Only the folder this call made.
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e);
        }
        // DXMod's own records (mod locks, sort mode): a copy takes the source's, an empty profile
        // starts clean — never a record left by a removed profile of the same name.
        {
            let key = crate::settings::instance_key(&inst.dir);
            if let Err(e) = self.settings.update(|st| {
                if let Some(i) = st.instances.get_mut(&key) {
                    let state = from
                        .as_ref()
                        .and_then(|f| i.profiles.iter().find(|(k, _)| eq_fold(k, f)).map(|(_, v)| v.clone()));
                    i.profiles.retain(|k, _| !eq_fold(k, &name));
                    if let Some(state) = state {
                        i.profiles.insert(name.clone(), state);
                    }
                }
            }) {
                self.log(&format!("profiles: DXMod settings of «{name}» not set: {e}"));
            }
        }
        let detail = match &from {
            Some(f) if copy_saves => format!("Копия профиля «{f}» вместе с его сохранениями"),
            Some(f) => format!("Копия профиля «{f}»"),
            None => "Пустой профиль: все моды выключены, только плагины игры".to_string(),
        };
        let rec = Rec {
            title: Some(format!("Создан профиль «{name}»")),
            detail: Some(detail),
            always: true,
            ..Rec::new(TimelineEventKind::Edit)
        };
        self.timeline_record_profile(&inst, &name, rec);
        self.log(&format!("profiles: created «{name}» (from {from:?}, saves copied: {copy_saves})"));
        self.events.mods_changed();
        self.pf_info(&name)
    }

    /// `renameProfile`: see the module docs. The same name: nothing happens.
    pub fn rename_profile(self: &Arc<Self>, name: &str, new_name: &str) -> AppResult<ProfileInfo> {
        self.wait_ready();
        let (inst, active) = self.pf_inst()?;
        let old = find(&inst, name)?;
        guard_service(&old)?;
        let clean = names::clean(new_name, Some(&old), &inst.profile_names()?).map_err(AppError::new)?;
        if clean == old {
            return self.pf_info(&old);
        }
        self.pf_refusal()?;
        self.pf_busy(&inst, &old)?;
        let install = self.le_install()?;
        let guard = self.begin_list_write()?;
        let is_active = eq_fold(&active, &old);
        if is_active {
            // A burst of edits is recorded while its folder still has the old name.
            self.timeline_flush_now();
        }
        let from_dir = inst.profile_dir(&old);
        let to_dir = inst.profile_dir(&clean);
        // `Some`: renamed, but the open profile could not be read again (the session is stale).
        let not_opened = self.with_session_mut(|s| -> AppResult<Option<AppError>> {
            self.pf_refusal_in(s)?;
            names::clean(&clean, Some(&old), &s.instance.profile_names()?).map_err(AppError::new)?;
            crate::listedit::rename_folder(&from_dir, &to_dir).map_err(|e| {
                AppError::new(format!(
                    "Не удалось переименовать папку профиля «{old}»: {e}. Возможно, его файлы открыты \
                     другой программой — закройте её и повторите."
                ))
            })?;
            if let Err(e) = follow_selected(&s.instance, &old, &clean) {
                let back = crate::listedit::rename_folder(&to_dir, &from_dir).is_ok();
                return Err(AppError::new(format!(
                    "{e}. {}",
                    if back {
                        "Профиль не переименован.".to_string()
                    } else {
                        format!("Папка профиля уже называется «{clean}» — в MO2 выберите его заново.")
                    }
                )));
            }
            let fresh = match Instance::open(&s.instance.ini_path) {
                Ok(i) => Arc::new(i),
                Err(e) => {
                    self.log(&format!("profiles: ModOrganizer.ini not read again: {e}"));
                    s.instance.clone()
                }
            };
            if !is_active {
                s.instance = fresh;
                return Ok(None);
            }
            match self.build_session(fresh, &clean) {
                Ok(n) => {
                    *s = n;
                    Ok(None)
                }
                Err(e) => {
                    self.mark_stale(s, &e);
                    Ok(Some(e))
                }
            }
        })?;
        self.pf_follow_rename(&inst, &old, &clean, is_active);
        drop(guard);
        drop(install);
        if let Some(e) = not_opened {
            self.events.mods_changed();
            return Err(AppError::new(format!(
                "Профиль переименован, но не открыт заново: {e}. Откройте сборку заново."
            )));
        }
        if is_active {
            self.timeline_session_opened();
            self.vdata_session_changed();
            self.request_rebuild();
            self.sort_session_changed();
            self.saves_session_changed();
            self.pulse_session_changed();
        }
        self.log(&format!("profiles: renamed «{old}» → «{clean}» (active: {is_active})"));
        self.events.mods_changed();
        self.pf_info(&clean)
    }

    /// `removeProfile`: see the module docs. Returns where the folder went.
    pub fn remove_profile(self: &Arc<Self>, name: &str) -> AppResult<String> {
        self.wait_ready();
        let (inst, active) = self.pf_inst()?;
        let p = find(&inst, name)?;
        guard_service(&p)?;
        let check = |active: &str, inst: &Instance| -> AppResult<()> {
            if eq_fold(&p, active) {
                return Err(AppError::new(ACTIVE));
            }
            if mo2_selected(inst).is_some_and(|s| eq_fold(&s, &p)) {
                return Err(AppError::new(MO2_SELECTED));
            }
            if inst.profile_names()?.iter().filter(|n| !is_test_profile(n)).count() <= 1 {
                return Err(AppError::new(LAST));
            }
            Ok(())
        };
        check(&active, &inst)?;
        self.pf_refusal()?;
        self.pf_busy(&inst, &p)?;
        let _install = self.le_install()?;
        let dir = inst.profile_dir(&p);
        let replaced = instance_data_dir(&inst).join(crate::install::REPLACED_DIR).join("profiles");
        let fallback = inst
            .paths
            .profiles
            .parent()
            .map_or_else(|| inst.dir.join(".dxmod-replaced-profiles"), |b| b.join(".dxmod-replaced-profiles"));
        let (to, _) = self.with_session(|s| {
            self.pf_refusal_in(s)?;
            check(&s.profile.name, &s.instance)?;
            s.instance.ensure_mo2_not_running()?;
            crate::uninstall::move_aside(&dir, &replaced, &fallback, &p, false).map_err(|e| {
                AppError::new(format!(
                    "Не удалось убрать папку профиля «{p}»: {e}. Возможно, его файлы открыты другой \
                     программой — закройте её и повторите."
                ))
            })
        })?;
        // DXMod's own records of the profile (mod locks, sort mode) go with it: a new profile of
        // the same name must not take them over.
        let key = crate::settings::instance_key(&inst.dir);
        if let Err(e) = self.settings.update(|st| {
            if let Some(i) = st.instances.get_mut(&key) {
                i.profiles.retain(|k, _| !eq_fold(k, &p));
            }
        }) {
            self.log(&format!("profiles: DXMod settings of «{p}» not removed: {e}"));
        }
        self.log(&format!("profiles: removed «{p}» → {}", to.display()));
        self.events.mods_changed();
        Ok(to.display().to_string())
    }

    /// `setProfileOptions`: see the module docs.
    pub fn set_profile_options(self: &Arc<Self>, name: &str, opts: ProfileOptions) -> AppResult<ProfileInfo> {
        self.wait_ready();
        let (inst, active) = self.pf_inst()?;
        let p = find(&inst, name)?;
        guard_service(&p)?;
        self.pf_refusal()?;
        let _install = self.le_install()?;
        let is_active = eq_fold(&p, &active);
        let dir = inst.profile_dir(&p);
        let op = is_active.then(|| self.timeline_op(TimelineEventKind::Edit));
        let r = self.with_session_mut(|s| -> AppResult<Option<String>> {
            self.pf_refusal_in(s)?;
            let path = dir.join("settings.ini");
            let old = doryx_core::fsutil::read_optional(&path)?.unwrap_or_default();
            let before = ProfileSettings::parse(&old);
            let flags = [("LocalSaves", opts.local_saves), ("LocalSettings", opts.local_settings)];
            let new = files::set_flags(&old, &flags).map_err(AppError::new)?;
            let make_saves = opts.local_saves && !dir.join(files::SAVES).is_dir();
            // Own INIs are filled in when they are switched on (the ones the profile has stay).
            let make_inis = opts.local_settings
                && before.local_settings != Some(true)
                && files::GAME_INIS.iter().any(|n| find_file_ci(&dir, n).is_none());
            if new.is_none() && !make_saves && !make_inis {
                return Ok(None);
            }
            // The INIs the game uses now: read before the open profile's flags change.
            let ini_from = self.pf_current_inis(s);
            if is_active && new.is_some() {
                let backup = self.backup_profile_strict(s, reason::LIST_EDIT)?;
                if path.is_file() {
                    std::fs::copy(&path, backup.join("settings.ini")).map_err(|e| {
                        AppError::new(format!(
                            "Не удалось сохранить копию settings.ini в {}: {e}. Ничего не изменено.",
                            backup.display()
                        ))
                    })?;
                }
            }
            s.instance.ensure_mo2_not_running()?;
            if make_saves {
                std::fs::create_dir_all(dir.join(files::SAVES))
                    .map_err(|e| AppError::new(format!("Папка сохранений не создана: {e}")))?;
            }
            if make_inis {
                files::fill_inis(&dir, &ini_from, &s.instance.game.path)
                    .map_err(|e| AppError::new(format!("INI профиля не скопированы: {e}")))?;
            }
            if let Some(new) = &new {
                s.instance.write_profile_file(&p, "settings.ini", new)?;
                if is_active {
                    s.profile.settings = ProfileSettings::parse(new);
                }
            }
            let mut parts = Vec::new();
            if (before.local_saves == Some(true)) != opts.local_saves {
                parts.push(if opts.local_saves { "свои сохранения включены" } else { "свои сохранения выключены" });
            } else if make_saves {
                parts.push("создана папка своих сохранений");
            }
            if (before.local_settings == Some(true)) != opts.local_settings {
                parts.push(if opts.local_settings { "свои INI включены" } else { "свои INI выключены" });
            } else if make_inis {
                parts.push("добавлены свои INI");
            }
            Ok(Some(format!("Профиль «{p}»: {}", parts.join(", "))))
        });
        let title = match r {
            Ok(Some(t)) => t,
            Ok(None) => {
                if let Some(op) = op {
                    op.discard();
                }
                return self.pf_info(&p);
            }
            Err(e) => {
                if let Some(op) = op {
                    op.discard();
                }
                return Err(e);
            }
        };
        match op {
            Some(mut op) => {
                op.always();
                op.set_title(title.clone());
                op.finish();
                self.saves_session_changed();
            }
            None => {
                let rec = Rec { title: Some(title.clone()), always: true, ..Rec::new(TimelineEventKind::Edit) };
                self.timeline_record_profile(&inst, &p, rec);
            }
        }
        self.log(&format!("profiles: {title}"));
        self.events.mods_changed();
        self.pf_info(&p)
    }
}
