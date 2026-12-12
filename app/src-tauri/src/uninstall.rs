//! «Удалить мод» (`removeMods`): mods leave the build, and nothing is deleted.
//!
//! **Refused** (Russian `AppError`, nothing changed, no timeline event) for an empty selection,
//! an id that is not a mod of the open profile any more, a separator, a DLC / Creation Club entry,
//! and whenever the build may not be written ([`Core::build_write_refusal`]: MO2, the game or a
//! tool running, a launch, a restore or its repair, «Склад без дублей» / «Примерочная» work, an
//! archive extraction, a service profile), while an install runs or a sort write is busy. The
//! build's refusals are checked once more under the session lock, right before the backup.
//!
//! **In order**, with the lists locked (the sort write guard), installs held off and the session
//! lock held:
//! 1. the profile lists are backed up ([`crate::backup::reason::UNINSTALL`], strict: without a
//!    backup nothing is done);
//! 2. every mod folder moves with one write-through rename (never a copy, never a delete) to
//!    `<instance>\dxmod\replaced\<mod>-<YYYY-MM-DD_HH-MM-SS>` — the name «Машина времени» looks
//!    for when it brings a mod back ([`crate::timeline::restore::kept_stamp`]) — or, when that
//!    folder is on another volume, to the hidden `<mods>\.dxmod-replaced\<mod>-<time>` (the
//!    installer's fallback). `overwrite` is never touched. When a folder cannot be moved (its
//!    files are open in another program), the folders moved so far are put back and nothing
//!    changes;
//! 3. `modlist.txt` loses the mods' lines; the plugins they have at their root (or that the plugin
//!    list has from them) leave `plugins.txt` and `loadorder.txt` unless a layer that stays still
//!    provides the same file — another enabled mod, the game's Data or Overwrite: those lines stay
//!    (`keptPlugins`). Every other line keeps its order and flag; the files are written by the
//!    core writers (MO2's format: header, CRLF, `plugins.txt` in the ANSI code page).
//!    `lockedorder.txt` stays as it is (MO2 keeps the pin of a missing plugin). When a write
//!    fails, the old list bytes and the folders are put back;
//! 4. the session is reloaded (new generation: conflict index, VFS plan, plugin list), one
//!    «Машина времени» event `uninstall` is recorded, `mods-changed` is sent, and the smart sort
//!    and the preflight run again.
//!
//! A mod whose folder was deleted by hand after the list was read only loses its lines (its
//! plugins are the ones the plugin list had from it); `movedTo` is then empty.
//!
//! **A failure that leaves the build changed** (a folder that cannot be put back, old lists that
//! cannot be written back, a profile that cannot be read after the write) still records the event
//! and sends `mods-changed`, and the session is read again from the disk, so the next list write
//! never brings the removed lines back. When even that read fails, the session is marked stale:
//! every profile writer ([`Core::ensure_not_busy`]) first tries to read it again and is refused
//! ([`STALE`]) until that works or the build / another profile is opened.
//!
//! **Undo**: «Откатить сюда» on the event before the removal brings every folder back from
//! `dxmod\replaced` (picked by its fingerprint: the rename keeps the folder's time and files) and
//! writes that snapshot's lists byte for byte.
//!
//! **Left as they are**: sort rules naming the mod (they belong to the whole instance, other
//! profiles may still use the mod, the sort skips a rule naming a missing mod with an info line,
//! and an undo keeps them valid), its «Памятка» card (the installer's reconcile handles cards of
//! gone folders), the «Склад без дублей» records (its link check drops missing names), and the
//! lines of other profiles (MO2 and DXMod drop a line without a folder when they load a profile).
//!
//! [`drop_plugin_lines`] is shared with the preflight fix of «Включены плагины без файла» (a mod
//! folder deleted by hand: its line drops at load, its plugin's checked line stays).

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, TryLockError};

use doryx_core::pluginlists::PluginsTxtLine;
use doryx_core::text::{cmp_fold, eq_fold, fold_case};
use doryx_core::vfs::walk_options;
use doryx_core::walk::scan_root_files;
use doryx_core::{ModEntry, ModKind};
use rayon::prelude::*;

use crate::api::{RemoveModsResult, RemovedMod, TimelineEventKind};
use crate::backup::reason;
use crate::error::{AppError, AppResult};
use crate::install::REPLACED_DIR;
use crate::recovery::instance_data_dir;
use crate::state::{Core, Session, lock};
use crate::timeline::journal::free_path;
use crate::timeline::store::durable_rename_dir;

/// Refusal of an empty selection.
pub const NOTHING_SELECTED: &str = "Не выбран ни один мод для удаления.";
/// Refusal of an id that is not a mod of the open profile (any more).
pub const GONE: &str =
    "Мод больше не существует: список модов устарел. Обновите список и повторите.";
/// Refusal of a separator.
pub const SEPARATOR: &str = "Разделитель нельзя удалить как мод — выберите сами моды.";
/// `removeSeparator`: refusal of a row that is not a separator.
pub const NOT_SEPARATOR: &str = "Это не раздел — удалить его как раздел нельзя.";
/// Refusal while an install runs.
pub const INSTALL_BUSY: &str = "Идёт установка мода. Дождитесь её окончания и повторите.";
/// Refusal of profile writes while the session's lists are stale (see [`UninstallRuntime`]).
pub const STALE: &str = "После ошибки удаления мода DXMod не смог перечитать профиль, и списки \
     в памяти устарели. Откройте сборку заново или переключите профиль, затем повторите.";
/// What a service profile («Охотник», «Примерочная») refusal says DXMod does not do there.
const SERVICE: &str = "моды в нём DXMod не удаляет";
/// `ERROR_NOT_SAME_DEVICE`: `dxmod\replaced` is on another volume than the mods folder.
const NOT_SAME_DEVICE: i32 = 17;
/// The profile files a removal may write.
const LISTS: [&str; 3] = ["modlist.txt", "plugins.txt", "loadorder.txt"];
/// Names listed in a timeline detail before «и ещё N».
const DETAIL_NAMES: usize = 10;

/// Removal state of the core.
#[derive(Default)]
pub struct UninstallRuntime {
    /// Id of a session whose profile could not be read again after a removal changed the build
    /// (0 = none): its lists in memory are old, and a list write from them would bring the
    /// removed lines back. Every profile writer checks it ([`Core::uninstall_writes_allowed`]).
    stale: AtomicU64,
    #[cfg(test)]
    pub(crate) hooks: std::sync::Mutex<Hooks>,
}

/// Test hooks of `removeMods` (fault injection).
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct Hooks {
    /// The next N profile reloads fail.
    pub fail_reloads: u32,
    /// Moving a folder back fails (it stays aside).
    pub fail_put_back: bool,
    /// The list write fails after `modlist.txt` was written.
    pub fail_lists: bool,
    /// `dxmod\replaced` acts as another volume.
    pub cross_device: bool,
}

/// A mod being removed.
struct Target {
    /// Folder name (the `modlist.txt` key).
    name: String,
    /// Its folder; `None` when it is gone already (deleted by hand since the list was read).
    dir: Option<PathBuf>,
    /// Its plugins (the lists' spelling when listed).
    plugins: Vec<String>,
}

/// A folder moved aside.
struct Moved {
    /// Index into the targets.
    target: usize,
    from: PathBuf,
    to: PathBuf,
    /// Moved to `<mods>\.dxmod-replaced` (`dxmod\replaced` is on another volume).
    fallback: bool,
}

/// The plugin lines a removal takes out.
#[derive(Default)]
struct ListEdit {
    /// The new `plugins.txt` lines; `None` = the file is not written.
    plugins_txt: Option<Vec<PluginsTxtLine>>,
    /// The new `loadorder.txt` names; `None` = the file is not written.
    loadorder: Option<Vec<String>>,
    /// Folded names taken out of at least one of the two files.
    removed: HashSet<String>,
}

/// What the locked part did.
struct Done {
    targets: Vec<Target>,
    moved: Vec<Moved>,
    /// Folded names taken out of the lists.
    removed: HashSet<String>,
    /// Plugins of the removed mods that stay (another layer provides them), deduplicated.
    kept: Vec<String>,
    backup: PathBuf,
}

/// Why the locked part stopped: `changed` = the build is not as it was (a folder could not be put
/// back), so the timeline records what happened.
struct Failure {
    error: AppError,
    changed: bool,
}

impl Failure {
    fn unchanged(error: AppError) -> Failure {
        Failure {
            error,
            changed: false,
        }
    }
}

impl Core {
    /// `removeMods`: see the module docs.
    pub fn remove_mods(self: &Arc<Self>, ids: &[u32]) -> AppResult<RemoveModsResult> {
        self.remove_entries(ids, false)
    }

    /// `removeSeparator` (MO2 parity, part 1): the same path for one separator — its folder to
    /// `dxmod\replaced`, its line out of the active profile's list (a backup and one `uninstall`
    /// event first); the mods under it stay where they are (now in the section above). Refused for
    /// a row that is not a separator.
    pub fn remove_separator(self: &Arc<Self>, id: u32) -> AppResult<RemoveModsResult> {
        self.remove_entries(&[id], true)
    }

    /// [`Core::remove_mods`] (`separators` = false) or [`Core::remove_separator`].
    fn remove_entries(self: &Arc<Self>, ids: &[u32], separators: bool) -> AppResult<RemoveModsResult> {
        self.wait_ready();
        // One event for the whole removal; untouched (a refusal) it records nothing.
        let mut op = self.timeline_op(TimelineEventKind::Uninstall);
        // The selection first: its answer is the most useful one.
        self.with_session(|s| targets_of(s, ids, separators).map(drop))?;
        if let Some(r) = self.build_write_refusal(SERVICE) {
            return Err(AppError::new(r));
        }
        let _install = match self.install.busy.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(AppError::new(INSTALL_BUSY)),
        };
        let guard = self.begin_list_write()?;
        let done = match self.with_session_mut(|s| Ok(self.remove_locked(s, ids, separators)))? {
            Ok(d) => d,
            Err(f) => {
                if f.changed {
                    // The build is not as it was: the event shows the state as it is, and the
                    // session was read again (or marked stale) — the UI and the index follow.
                    op.always();
                    drop(op);
                    drop(guard);
                    self.events.mods_changed();
                    self.request_rebuild();
                    self.sort_list_changed();
                } else {
                    op.discard();
                }
                return Err(f.error);
            }
        };
        {
            let mut sizes = lock(&self.size_cache);
            for m in &done.moved {
                sizes.remove(&m.from);
            }
        }

        // The result, the event, the log.
        let removed: Vec<RemovedMod> = done
            .targets
            .iter()
            .enumerate()
            .map(|(i, t)| RemovedMod {
                name: t.name.clone(),
                moved_to: done
                    .moved
                    .iter()
                    .find(|m| m.target == i)
                    .map(|m| m.to.display().to_string())
                    .unwrap_or_default(),
                plugins: t
                    .plugins
                    .iter()
                    .filter(|p| done.removed.contains(fold_case(p).as_ref()))
                    .cloned()
                    .collect(),
            })
            .collect();
        let taken_out = taken_out_names(&removed);
        if separators {
            // A separator is no mod of the diff: the event keeps the state without it.
            op.fresh();
        } else {
            op.always();
        }
        op.set_title(match removed.as_slice() {
            [one] if separators => format!("Удалён раздел «{}»", section_name(&one.name)),
            [one] => format!("Удалён «{}»", one.name),
            many => format!("Удалено модов: {}", many.len()),
        });
        op.set_detail(Some(detail(&removed, &done.moved, &done.kept)));
        let event = op.finish();
        drop(guard);
        self.log(&format!(
            "remove-mods: {} removed (moved: {}; plugins out: {taken_out:?}; kept: {:?}; backup {})",
            removed.len(),
            done.moved
                .iter()
                .map(|m| m.to.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
            done.kept,
            done.backup.display()
        ));
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_list_changed();
        Ok(RemoveModsResult {
            message: if separators {
                separator_message(&removed, &done.moved)
            } else {
                message(&removed, &done.moved, taken_out.len())
            },
            removed,
            kept_plugins: done.kept,
            backup: Some(done.backup.display().to_string()),
            timeline_event_id: event.map(|e| e.id),
        })
    }

    /// Steps 1–4 of the module docs, under the session lock.
    fn remove_locked(&self, s: &mut Session, ids: &[u32], separators: bool) -> Result<Done, Failure> {
        // Again under the lock: the game, MO2 or a tool may have started since the first check.
        if let Some(r) = self.build_write_refusal_in(&s.instance, &s.profile.name, SERVICE) {
            return Err(Failure::unchanged(AppError::new(r)));
        }
        #[cfg(test)]
        let (fail_put_back, fail_lists, cross_device) = {
            let h = lock(&self.uninstall.hooks);
            (h.fail_put_back, h.fail_lists, h.cross_device)
        };
        #[cfg(not(test))]
        let (fail_put_back, fail_lists, cross_device) = (false, false, false);
        let targets = targets_of(s, ids, separators).map_err(Failure::unchanged)?;
        let gone: HashSet<String> = targets
            .iter()
            .map(|t| fold_case(&t.name).into_owned())
            .collect();
        // Plugins: the ones a staying layer provides stay, the others leave the lists.
        let wanted: HashSet<String> = targets
            .iter()
            .flat_map(|t| t.plugins.iter())
            .map(|p| fold_case(p).into_owned())
            .collect();
        let provided = still_provided(s, &gone, &wanted);
        let out: HashSet<String> = wanted.difference(&provided).cloned().collect();
        let edit = edit_lists(s, &out);
        let mut kept: Vec<String> = Vec::new();
        for p in targets.iter().flat_map(|t| t.plugins.iter()) {
            if provided.contains(fold_case(p).as_ref()) && !kept.iter().any(|k| eq_fold(k, p)) {
                kept.push(p.clone());
            }
        }
        let mut mods: Vec<ModEntry> = s
            .profile
            .mods
            .iter()
            .filter(|m| !gone.contains(fold_case(&m.name).as_ref()))
            .cloned()
            .collect();
        for (i, m) in mods.iter_mut().enumerate() {
            m.priority = i as u32;
        }
        // The bytes put back when a write fails.
        let old: Vec<(PathBuf, Option<Vec<u8>>)> = LISTS
            .iter()
            .map(|n| {
                let p = s.profile.dir.join(n);
                let data = fs::read(&p).ok();
                (p, data)
            })
            .collect();

        // 1. Backup.
        let backup = self
            .backup_profile_strict(s, reason::UNINSTALL)
            .map_err(Failure::unchanged)?;

        // 2. Folders.
        let replaced = instance_data_dir(&s.instance).join(REPLACED_DIR);
        let fallback = s
            .instance
            .paths
            .mods
            .join(doryx_install::archive::install::REPLACED_FALLBACK);
        let mut moved: Vec<Moved> = Vec::new();
        for (i, t) in targets.iter().enumerate() {
            let Some(dir) = &t.dir else { continue };
            match move_aside(dir, &replaced, &fallback, &t.name, cross_device) {
                Ok((to, fb)) => moved.push(Moved {
                    target: i,
                    from: dir.clone(),
                    to,
                    fallback: fb,
                }),
                Err(e) => {
                    let stuck = put_back(&moved, fail_put_back);
                    self.log(&format!(
                        "remove-mods: «{}» not moved ({e}); put back, stuck: {stuck:?}",
                        t.name
                    ));
                    let changed = !stuck.is_empty();
                    let note = if changed {
                        self.resync_after_change(s)
                    } else {
                        String::new()
                    };
                    return Err(Failure {
                        error: AppError::new(format!(
                            "Не удалось перенести папку мода «{}» в {}: {e}. Возможно, её файлы \
                             открыты другой программой — закройте её и повторите.{}{note}",
                            t.name,
                            replaced.display(),
                            stuck_text(&stuck)
                        )),
                        changed,
                    });
                }
            }
        }

        // 3. Lists.
        if let Err(e) = write_lists(self, s, &mods, &edit, fail_lists) {
            let lists_back = put_old_bytes(&old);
            let stuck = put_back(&moved, fail_put_back);
            self.log(&format!(
                "remove-mods: lists not written ({e}); old lists back: {lists_back}, stuck: {stuck:?}"
            ));
            let changed = !stuck.is_empty() || !lists_back;
            let note = if changed {
                self.resync_after_change(s)
            } else {
                String::new()
            };
            return Err(Failure {
                error: AppError::new(format!(
                    "Не удалось записать списки профиля: {e}. {}{}{note}",
                    if changed {
                        format!(
                            "Сборка изменена частично: прежние списки — в резервной копии {}.",
                            backup.display()
                        )
                    } else {
                        "Ничего не изменено: папки и списки на месте.".to_string()
                    },
                    stuck_text(&stuck)
                )),
                changed,
            });
        }

        // 4. Session.
        if let Err(e) = self.resync(s) {
            self.mark_stale(s, &e);
            return Err(Failure {
                error: AppError::new(format!(
                    "Мод удалён, но профиль не перечитан: {e}. Пока сборка не открыта заново, \
                     DXMod не меняет списки — откройте её заново или переключите профиль."
                )),
                changed: true,
            });
        }
        Ok(Done {
            targets,
            moved,
            removed: edit.removed,
            kept,
            backup,
        })
    }

    /// Reads the session's profile again: new generation (conflict index, VFS plan), plugin
    /// list, sizes.
    pub(crate) fn resync(&self, s: &mut Session) -> AppResult<()> {
        #[cfg(test)]
        {
            let mut h = lock(&self.uninstall.hooks);
            if h.fail_reloads > 0 {
                h.fail_reloads -= 1;
                return Err(AppError::new("тестовый сбой чтения профиля"));
            }
        }
        s.profile = s.instance.load_profile(Some(&s.profile.name))?;
        s.generation += 1;
        s.rebuild_plugins();
        s.sizes_done = false;
        Ok(())
    }

    /// The session's lists in memory are old: no list write until it is read again.
    pub(crate) fn mark_stale(&self, s: &Session, why: &AppError) {
        self.uninstall.stale.store(s.id, Ordering::SeqCst);
        self.log(&format!(
            "remove-mods: profile not read again ({why}); session {} stale",
            s.id
        ));
    }

    /// After a failed removal changed the build: the session follows the disk, or is marked
    /// stale. Returns a note for the error text (empty when it was read again).
    fn resync_after_change(&self, s: &mut Session) -> String {
        match self.resync(s) {
            Ok(()) => String::new(),
            Err(e) => {
                self.mark_stale(s, &e);
                " Профиль не перечитан: пока сборка не открыта заново, DXMod не меняет списки."
                    .to_string()
            }
        }
    }

    /// Part of [`Core::ensure_not_busy`] (every profile writer): refused while the open session
    /// is stale after a failed removal. The profile is read again first — then the write may go
    /// ahead. Never waits for the session lock (a caller may hold it: then refused).
    pub(crate) fn uninstall_writes_allowed(&self) -> AppResult<()> {
        let id = self.uninstall.stale.load(Ordering::SeqCst);
        if id == 0 {
            return Ok(());
        }
        let mut guard = None;
        for _ in 0..20 {
            match self.session.try_lock() {
                Ok(g) => {
                    guard = Some(g);
                    break;
                }
                Err(TryLockError::Poisoned(e)) => {
                    guard = Some(e.into_inner());
                    break;
                }
                Err(TryLockError::WouldBlock) => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
            }
        }
        let Some(mut guard) = guard else {
            return Err(AppError::new(STALE));
        };
        let reread = match guard.as_mut() {
            Some(s) if s.id == id => {
                if self.resync(s).is_err() {
                    return Err(AppError::new(STALE));
                }
                true
            }
            // Another session (opened again, another profile) or none: nothing stale.
            _ => false,
        };
        drop(guard);
        let _ = self
            .uninstall
            .stale
            .compare_exchange(id, 0, Ordering::SeqCst, Ordering::SeqCst);
        if reread {
            self.log(&format!("remove-mods: session {id} read again"));
            self.events.mods_changed();
            if let Some(core) = self.me.upgrade() {
                core.request_rebuild();
            }
        }
        Ok(())
    }
}

/// Takes `names` (plugins without a file anywhere) out of `plugins.txt` and `loadorder.txt` of
/// the session's profile (core writers; every other line keeps its order and flag) and follows
/// in memory. Returns the names taken out, in the lists' spelling. The caller made the backup.
pub(crate) fn drop_plugin_lines(
    core: &Core,
    s: &mut Session,
    names: &[String],
) -> AppResult<Vec<String>> {
    let out: HashSet<String> = names.iter().map(|n| fold_case(n).into_owned()).collect();
    let edit = edit_lists(s, &out);
    if edit.removed.is_empty() {
        return Ok(Vec::new());
    }
    let spelled: Vec<String> = s
        .profile
        .plugins_txt
        .iter()
        .flatten()
        .map(|l| &l.name)
        .chain(s.profile.loadorder.iter().flatten())
        .fold(Vec::new(), |mut v: Vec<String>, n| {
            if edit.removed.contains(fold_case(n).as_ref()) && !v.iter().any(|x| eq_fold(x, n)) {
                v.push(n.clone());
            }
            v
        });
    write_plugin_files(core, s, &edit)?;
    if let Some(l) = edit.plugins_txt {
        s.profile.plugins_txt = Some(l);
    }
    if let Some(l) = edit.loadorder {
        s.profile.loadorder = Some(l);
    }
    s.rebuild_plugins();
    Ok(spelled)
}

/// The mods of `ids` in the open profile, refused as the module docs say; duplicates once.
/// `separators`: `removeSeparator` — only separators, nothing else.
fn targets_of(s: &Session, ids: &[u32], separators: bool) -> AppResult<Vec<Target>> {
    if ids.is_empty() {
        return Err(AppError::new(NOTHING_SELECTED));
    }
    let mut out: Vec<Target> = Vec::new();
    for &id in ids {
        let m = s
            .ids
            .name(id)
            .and_then(|n| s.profile.find_mod(n))
            .ok_or_else(|| AppError::new(GONE))?;
        if separators {
            if !m.is_separator {
                return Err(AppError::new(NOT_SEPARATOR));
            }
            if !out.iter().any(|t| eq_fold(&t.name, &m.name)) {
                out.push(Target {
                    name: m.name.clone(),
                    dir: m.path.clone().filter(|p| p.is_dir()),
                    plugins: plugins_of(s, m),
                });
            }
            continue;
        }
        match m.kind {
            ModKind::Separator => return Err(AppError::new(SEPARATOR)),
            ModKind::Foreign => {
                return Err(AppError::new(format!(
                    "«{}» — файл игры (DLC, Creation Club или плагин в папке Data), а не мод из \
                     папки mods: удалить его как мод нельзя.",
                    m.display_name
                )));
            }
            ModKind::Regular | ModKind::Backup => {}
        }
        if m.is_separator {
            return Err(AppError::new(SEPARATOR));
        }
        if out.iter().any(|t| eq_fold(&t.name, &m.name)) {
            continue;
        }
        out.push(Target {
            name: m.name.clone(),
            dir: m.path.clone().filter(|p| p.is_dir()),
            plugins: plugins_of(s, m),
        });
    }
    Ok(out)
}

/// The plugins of mod `m`: what the plugin list has from it (also when its folder is gone) and
/// the plugin files at its folder's root, in the lists' spelling when listed.
fn plugins_of(s: &Session, m: &ModEntry) -> Vec<String> {
    // Origin ids: 0 = the game's Data, 1..=n the enabled mod folders, n + 1 = Overwrite.
    let n = s.profile.enabled_mod_folders().count() as u32;
    let mut names: Vec<String> = s
        .plugins
        .plugins
        .iter()
        .filter(|p| (1..=n).contains(&p.origin) && eq_fold(&p.origin_name, &m.name))
        .map(|p| p.name.clone())
        .collect();
    if let Some(dir) = m.path.as_deref() {
        for f in root_plugin_files(dir) {
            if !names.iter().any(|x| eq_fold(x, &f)) {
                names.push(listed_spelling(s, &f).unwrap_or(f));
            }
        }
    }
    names.sort_by(|a, b| cmp_fold(a, b));
    names
}

/// `.esp` / `.esm` / `.esl` files directly in `dir`.
fn root_plugin_files(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| {
            let f = fold_case(n);
            f.ends_with(".esp") || f.ends_with(".esm") || f.ends_with(".esl")
        })
        .collect()
}

/// The spelling of plugin `name` in `plugins.txt` or `loadorder.txt`.
fn listed_spelling(s: &Session, name: &str) -> Option<String> {
    s.profile
        .plugins_txt
        .iter()
        .flatten()
        .map(|l| &l.name)
        .chain(s.profile.loadorder.iter().flatten())
        .find(|n| eq_fold(n, name))
        .cloned()
}

/// The folded names of `wanted` that a layer staying in the virtual Data folder has at its root:
/// the game's Data, every enabled mod folder that is not removed (separators too, as MO2 maps
/// them), Overwrite.
fn still_provided(
    s: &Session,
    gone: &HashSet<String>,
    wanted: &HashSet<String>,
) -> HashSet<String> {
    if wanted.is_empty() {
        return HashSet::new();
    }
    let mut roots: Vec<PathBuf> = vec![
        s.instance.game.data_dir.clone(),
        s.instance.paths.overwrite.clone(),
    ];
    roots.extend(
        s.profile
            .enabled_mod_folders()
            .filter(|m| !gone.contains(fold_case(&m.name).as_ref()))
            .filter_map(|m| m.path.clone()),
    );
    let opts = walk_options(&s.instance);
    roots
        .par_iter()
        .flat_map_iter(|r| {
            scan_root_files(r, &opts)
                .into_iter()
                .map(|n| fold_case(&n).into_owned())
                .filter(|n| wanted.contains(n))
                .collect::<Vec<String>>()
        })
        .collect()
}

/// `plugins.txt` and `loadorder.txt` without the lines of `out` (folded names); a file that does
/// not exist or keeps every line is not written.
fn edit_lists(s: &Session, out: &HashSet<String>) -> ListEdit {
    let mut e = ListEdit::default();
    if out.is_empty() {
        return e;
    }
    if let Some(lines) = &s.profile.plugins_txt {
        let mut keep = Vec::with_capacity(lines.len());
        for l in lines {
            let f = fold_case(&l.name).into_owned();
            if out.contains(&f) {
                e.removed.insert(f);
            } else {
                keep.push(l.clone());
            }
        }
        if keep.len() != lines.len() {
            e.plugins_txt = Some(keep);
        }
    }
    if let Some(names) = &s.profile.loadorder {
        let mut keep = Vec::with_capacity(names.len());
        for n in names {
            let f = fold_case(n).into_owned();
            if out.contains(&f) {
                e.removed.insert(f);
            } else {
                keep.push(n.clone());
            }
        }
        if keep.len() != names.len() {
            e.loadorder = Some(keep);
        }
    }
    e
}

/// Writes `modlist.txt` for `mods` and the plugin files `edit` changes (core writers); `fail`
/// (tests) fails after `modlist.txt`.
fn write_lists(
    core: &Core,
    s: &Session,
    mods: &[ModEntry],
    edit: &ListEdit,
    fail: bool,
) -> AppResult<()> {
    s.instance.write_modlist(&s.profile.name, mods)?;
    if fail {
        return Err(AppError::new("тестовый сбой записи списков"));
    }
    write_plugin_files(core, s, edit)
}

/// Writes the plugin files `edit` changes (core writers: MO2's header, CRLF, `plugins.txt` in
/// the ANSI code page).
fn write_plugin_files(core: &Core, s: &Session, edit: &ListEdit) -> AppResult<()> {
    let profile = &s.profile.name;
    if let Some(lines) = &edit.plugins_txt {
        let lines: Vec<(&str, bool)> = lines.iter().map(|l| (l.name.as_str(), l.active)).collect();
        let lost = s.instance.write_plugins_txt(profile, &lines)?;
        if !lost.is_empty() {
            core.log(&format!(
                "remove-mods: plugins.txt names not representable in the ANSI code page: {lost:?}"
            ));
        }
    }
    if let Some(names) = &edit.loadorder {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        s.instance.write_loadorder(profile, &names)?;
    }
    Ok(())
}

/// Puts the list files back as they were (a file that did not exist is removed again). `true`
/// when every one is back.
fn put_old_bytes(old: &[(PathBuf, Option<Vec<u8>>)]) -> bool {
    let mut ok = true;
    for (path, data) in old {
        let now = fs::read(path).ok();
        if now == *data {
            continue;
        }
        let back = match data {
            Some(d) => doryx_core::fsutil::atomic_write(path, d).is_ok(),
            None => fs::remove_file(path).is_ok(),
        };
        ok &= back;
    }
    ok
}

/// Moves mod folder `dir` aside with one write-through rename (never a copy): into
/// `<replaced>\<name>-<time>`, or, when that is on another volume, into the hidden `fallback`
/// (`<mods>\.dxmod-replaced`, on the mods folder's own volume). Returns where it went and
/// whether that is the fallback. `cross_device` (tests) makes `<replaced>` act as another volume.
pub(crate) fn move_aside(
    dir: &Path,
    replaced: &Path,
    fallback: &Path,
    name: &str,
    cross_device: bool,
) -> io::Result<(PathBuf, bool)> {
    fs::create_dir_all(replaced)?;
    let to = free_path(replaced, name);
    let first = if cross_device {
        Err(io::Error::from_raw_os_error(NOT_SAME_DEVICE))
    } else {
        durable_rename_dir(dir, &to)
    };
    match first {
        Ok(()) => return Ok((to, false)),
        Err(e) if e.raw_os_error() != Some(NOT_SAME_DEVICE) => return Err(e),
        Err(_) => {}
    }
    fs::create_dir_all(fallback)?;
    set_hidden(fallback);
    let to = free_path(fallback, name);
    durable_rename_dir(dir, &to)?;
    Ok((to, true))
}

/// Moves the folders back, newest first; returns the ones that could not be (where they are).
/// `fail` (tests): none can.
fn put_back(moved: &[Moved], fail: bool) -> Vec<PathBuf> {
    moved
        .iter()
        .rev()
        .filter(|m| fail || durable_rename_dir(&m.to, &m.from).is_err())
        .map(|m| m.to.clone())
        .collect()
}

/// « Не удалось вернуть на место: …» for folders that stayed aside.
fn stuck_text(stuck: &[PathBuf]) -> String {
    if stuck.is_empty() {
        return String::new();
    }
    format!(
        " Не удалось вернуть на место (лежат здесь, верните их в папку mods сами): {}.",
        stuck
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("; ")
    )
}

#[cfg(windows)]
pub(crate) fn set_hidden(path: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_HIDDEN, GetFileAttributesW, SetFileAttributesW,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 path that outlives both calls.
    unsafe {
        let attrs = GetFileAttributesW(wide.as_ptr());
        if attrs != u32::MAX && attrs & FILE_ATTRIBUTE_HIDDEN == 0 {
            SetFileAttributesW(wide.as_ptr(), attrs | FILE_ATTRIBUTE_HIDDEN);
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn set_hidden(_path: &Path) {}

/// Where the folders went, for the message and the event: `dxmod\replaced`, the hidden
/// fallback, or both.
fn place_text(moved: &[Moved]) -> &'static str {
    const FALLBACK: &str = ".dxmod-replaced в папке модов (dxmod\\replaced на другом диске)";
    match (
        moved.iter().any(|m| !m.fallback),
        moved.iter().any(|m| m.fallback),
    ) {
        (_, false) => "dxmod\\replaced",
        (false, true) => FALLBACK,
        (true, true) => "dxmod\\replaced и .dxmod-replaced в папке модов",
    }
}

/// The Russian message of the result.
fn message(removed: &[RemovedMod], moved: &[Moved], plugins_out: usize) -> String {
    let place = place_text(moved);
    match removed {
        [one] if one.moved_to.is_empty() => format!(
            "Удалён «{}»: папки уже не было, строки убраны из списков, плагинов убрано: {plugins_out}",
            one.name
        ),
        [one] => format!(
            "Удалён «{}»: папка перенесена в {place}, плагинов убрано: {plugins_out}",
            one.name
        ),
        many => {
            let missing = many.iter().filter(|r| r.moved_to.is_empty()).count();
            let folders = match (moved.is_empty(), missing) {
                (true, _) => "папок уже не было".to_string(),
                (false, 0) => format!("папки перенесены в {place}"),
                (false, k) => format!("папки перенесены в {place} (папок уже не было: {k})"),
            };
            format!(
                "Удалено модов: {}; {folders}, плагинов убрано: {plugins_out}",
                many.len()
            )
        }
    }
}

/// The name of a section: its folder without `_separator`.
fn section_name(folder: &str) -> &str {
    folder.strip_suffix("_separator").unwrap_or(folder)
}

/// The Russian message of `removeSeparator`.
fn separator_message(removed: &[RemovedMod], moved: &[Moved]) -> String {
    let Some(one) = removed.first() else {
        return String::new();
    };
    if one.moved_to.is_empty() {
        format!(
            "Раздел «{}» удалён: папки уже не было, строка убрана из списка; моды остались на месте",
            section_name(&one.name)
        )
    } else {
        format!(
            "Раздел «{}» удалён: папка перенесена в {}, моды остались на месте",
            section_name(&one.name),
            place_text(moved)
        )
    }
}

/// The plugins taken out, each once, in the order of the mods.
fn taken_out_names(removed: &[RemovedMod]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in removed.iter().flat_map(|r| r.plugins.iter()) {
        if !out.iter().any(|x| eq_fold(x, p)) {
            out.push(p.clone());
        }
    }
    out
}

/// `A, B, C и ещё N`.
fn names_text(names: &[String]) -> String {
    let shown: Vec<&str> = names
        .iter()
        .take(DETAIL_NAMES)
        .map(String::as_str)
        .collect();
    let rest = names.len().saturating_sub(DETAIL_NAMES);
    if rest > 0 {
        format!("{} и ещё {rest}", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

/// The timeline detail: the mods (several), where the folders went and the plugins that stay.
/// The timeline adds the diff itself (the mods and plugins taken out).
fn detail(removed: &[RemovedMod], moved: &[Moved], kept: &[String]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if removed.len() > 1 {
        let names: Vec<String> = removed.iter().map(|r| r.name.clone()).collect();
        parts.push(format!("Моды: {}", names_text(&names)));
    }
    let folders = match (moved.len(), removed.len()) {
        (0, 1) => "папки уже не было".to_string(),
        (0, _) => "папок уже не было".to_string(),
        (1, 1) => format!("папка перенесена в {}", place_text(moved)),
        _ => format!("папки перенесены в {}", place_text(moved)),
    };
    parts.push(folders);
    if !kept.is_empty() {
        parts.push(format!(
            "остались в списках (есть в других модах или в Data): {}",
            names_text(kept)
        ));
    }
    let text = parts.join("; ");
    let mut chars = text.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => text,
    }
}
