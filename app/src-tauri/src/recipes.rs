//! «Рецепты» (design note `docs\notes\recipes-design.md`). Stage A «Сравнение»: two states of
//! the build side by side, read-only — `listCompareSources` (the profiles and the snapshots of
//! «Машина времени» of every profile, one entry per snapshot) and `compareBuilds`
//! ([`compare`]).
//!
//! A side is a profile as it is on disk now (any profile of the instance: its profile files and
//! the mod set of the shared mods folder, as a snapshot would capture them) or a stored snapshot
//! of any profile. Nothing is written: no snapshot is recorded, no pending change of the
//! timeline is flushed, no profile file is touched.
//!
//! Stage B «Экспорт рецепта» (offline; the build is only read): `planRecipeExport` — the
//! profile's mods with class, default decision, notes and warnings ([`scan`] once per state of
//! the build, task «recipe-plan»; then [`plan`] per options, from memory); `exportRecipe` — the
//! `.dxrecipe` zip where the user chose ([`export`], task «recipe-export», `cancelRecipeExport`);
//! `pickRecipeSavePath` — the save dialog, in `<instance>\dxmod\recipes`. Since stage B every
//! FOMOD install records its choices ([`fomod_choices`]).
//!
//! Stage C «Проверка перед публикацией» ([`check`], [`match_file`]): `getRecipeCheck` (kept answers,
//! no request), `checkRecipe` (on a press, API v2, ≤ 40 requests, task «recipe-check»),
//! `stopRecipeCheck`; an export takes what is kept.
//!
//! Stage D «Установка рецепта», part D1 «План установки» (offline, read-only): `pickRecipeFile`,
//! `planRecipeInstall` — a `.dxrecipe` read ([`read`]) and laid against this build ([`install`],
//! task «recipe-open»), `openRecipeLink`. Part D2 «Установка из скачанного» ([`run`]):
//! `installRecipe` (task «recipe-install»), `getRecipeInstall`, `resumeRecipeInstall`,
//! `stopRecipeInstall`, `undoRecipeInstall` — a new profile of this build from the recipe. Part D4
//! «Сверка с автором» ([`verify`], offline, read-only): `verifyRecipeInstall` — the last install of a
//! recipe laid against the author's prints (task «recipe-verify»).
//!
//! Stage E1 «Коллекции Nexus» ([`collection`], [`collection_recipe`]): `getCollectionInfo` (one public
//! GraphQL request), `importCollection` (the collection's archive → a `.dxrecipe` in
//! `<instance>\dxmod\collections\<slug>-r<n>`, task «collection-import»), `cancelCollectionImport`.

pub mod check;
pub mod collection;
pub mod collection_recipe;
pub mod compare;
pub mod copies;
pub mod export;
pub mod fomod_choices;
pub mod install;
pub mod match_file;
pub mod plan;
pub mod read;
pub mod run;
pub mod scan;
pub mod verify;

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Instant;

use doryx_core::ModKind;
use doryx_core::mods::ForeignMod;
use doryx_core::text::{eq_fold, fold_case};

use self::compare::SideInput;
use crate::api::{
    BuildCompare, CompareProfile, CompareSide, CompareSnapshotOption, CompareSources,
    RecipeDecisionCount, RecipeExportOptions, RecipeExportPlan, RecipeExportResult,
    RecipeModDecision, TaskOutcome, TimelineEventKind,
};
use crate::error::{AppError, AppResult};
use crate::state::{Core, Session, is_test_profile, lock};
use crate::timeline::capture::{ModFp, State, read_profile_files};
use crate::timeline::model::EventRec;
use crate::timeline::short_time;

/// Most snapshots `listCompareSources` offers.
pub const MAX_SNAPSHOTS: usize = 500;

/// A snapshot no event names (or no longer stored).
pub const SNAPSHOT_GONE: &str = "Снимок не найден: его могли удалить при очистке истории.";

/// Whether an event offers its snapshot (game sessions do not: their `snapshotId` is null).
fn offers_snapshot(e: &EventRec) -> bool {
    e.kind != TimelineEventKind::Game && e.snapshot.is_some()
}

/// Which of the events recorded with one snapshot shows it (the greatest key): the one the
/// user pinned with a label, else the newest. A snapshot id is a hash of the content, so
/// several events can share one (an unchanged state recorded again).
fn shown_key(i: usize, e: &EventRec) -> (bool, i64, usize) {
    (e.pinned && e.label.is_some(), e.ms, i)
}

/// The event that shows a snapshot ([`shown_key`]).
fn snapshot_event<'a>(events: &'a [EventRec], id: &str) -> Option<&'a EventRec> {
    events
        .iter()
        .enumerate()
        .filter(|(_, e)| offers_snapshot(e) && e.snapshot.as_deref() == Some(id))
        .max_by_key(|(i, e)| shown_key(*i, e))
        .map(|(_, e)| e)
}

/// A side, loaded.
#[derive(Clone)]
struct Loaded {
    side: CompareSide,
    title: String,
    at: Option<String>,
    when: Option<String>,
    state: Arc<State>,
}

impl Loaded {
    fn input(&self) -> SideInput<'_> {
        SideInput {
            side: self.side.clone(),
            title: self.title.clone(),
            at: self.at.clone(),
            when: self.when.clone(),
            state: &self.state,
        }
    }
}

fn profiles_of(s: &Session) -> AppResult<Vec<String>> {
    s.instance
        .profile_names()
        .map_err(|e| AppError::new(format!("Профили сборки не прочитаны: {e}")))
}

impl Core {
    /// `listCompareSources`: the active profile, the profiles with their counts and the
    /// snapshots of every profile, one entry per snapshot ([`shown_key`]), newest first. DXMod's
    /// test profiles and their snapshots are left out, unless the test profile is the active one.
    pub fn list_compare_sources(&self) -> AppResult<CompareSources> {
        self.wait_ready();
        self.with_session(|s| {
            let offered = |n: &str| !is_test_profile(n) || eq_fold(n, &s.profile.name);
            // The mods folder: a folder without a line counts as a disabled mod of a profile.
            let set = self.timeline_scan_mods(s).map_or_else(
                |e| {
                    self.log(&format!("recipes: mods folder not read: {e}"));
                    None
                },
                Some,
            );
            let profiles = profiles_of(s)?
                .into_iter()
                .filter(|n| offered(n))
                .map(|name| {
                    // No list at all: every folder is a disabled mod, as in a comparison.
                    let modlist = std::fs::read(s.instance.profile_dir(&name).join("modlist.txt"))
                        .unwrap_or_default();
                    let (mods, enabled) = compare::mod_counts(&modlist, set.as_deref());
                    CompareProfile {
                        name,
                        mods,
                        enabled,
                    }
                })
                .collect();
            let events = self.timeline_read_events(s).unwrap_or_else(|e| {
                self.log(&format!("recipes: timeline not read: {e}"));
                Vec::new()
            });
            // One entry per snapshot, shown by the event `compareBuilds` titles it with.
            let mut shown: HashMap<&str, (usize, &EventRec)> = HashMap::new();
            for (i, e) in events.iter().enumerate() {
                let Some(id) = e.snapshot.as_deref() else {
                    continue;
                };
                if !offers_snapshot(e) || !offered(&e.profile) {
                    continue;
                }
                let better = shown
                    .get(id)
                    .is_none_or(|(j, o)| shown_key(i, e) > shown_key(*j, o));
                if better {
                    shown.insert(id, (i, e));
                }
            }
            let mut evs: Vec<(usize, &EventRec)> = shown.into_values().collect();
            evs.sort_by_key(|(i, e)| Reverse((e.ms, *i)));
            let snapshots = evs
                .into_iter()
                .take(MAX_SNAPSHOTS)
                .map(|(_, e)| CompareSnapshotOption {
                    snapshot_id: e.snapshot.clone().unwrap_or_default(),
                    event_id: e.id.clone(),
                    profile: e.profile.clone(),
                    at: e.at.clone(),
                    title: e.title.clone(),
                    pinned: e.pinned,
                    label: e.label.clone(),
                })
                .collect();
            Ok(CompareSources {
                active_profile: s.profile.name.clone(),
                profiles,
                snapshots,
            })
        })
    }

    /// `compareBuilds`: `left` → `right`; rejects an unknown profile or snapshot (Russian).
    pub fn compare_builds(
        &self,
        left: &CompareSide,
        right: &CompareSide,
    ) -> AppResult<BuildCompare> {
        self.wait_ready();
        let t = Instant::now();
        let mut out = self.with_session(|s| {
            let profiles = profiles_of(s)?;
            // Profile names as the folders spell them.
            let canon = |side: &CompareSide| -> AppResult<CompareSide> {
                match side {
                    CompareSide::Profile { profile } => profiles
                        .iter()
                        .find(|p| eq_fold(p, profile))
                        .map(|p| CompareSide::Profile { profile: p.clone() })
                        .ok_or_else(|| AppError::new(format!("Профиль «{profile}» не найден."))),
                    CompareSide::Snapshot { .. } => Ok(side.clone()),
                }
            };
            let (lc, rc) = (canon(left)?, canon(right)?);
            let snapshots = [&lc, &rc]
                .iter()
                .any(|c| matches!(c, CompareSide::Snapshot { .. }));
            let events = if snapshots {
                self.timeline_read_events(s)?
            } else {
                Vec::new()
            };
            let mut mods_now: Option<Vec<ModFp>> = None;
            let mut load = |side: &CompareSide| -> AppResult<Loaded> {
                match side {
                    CompareSide::Profile { profile } => {
                        let files =
                            read_profile_files(&s.instance.profile_dir(profile)).map_err(|e| {
                                AppError::new(format!("Профиль «{profile}» не прочитан: {e}"))
                            })?;
                        let mods = match &mods_now {
                            Some(m) => m.clone(),
                            None => mods_now.insert(self.timeline_scan_mods(s)?).clone(),
                        };
                        Ok(Loaded {
                            side: side.clone(),
                            title: format!("Профиль «{profile}» сейчас"),
                            at: None,
                            when: None,
                            state: Arc::new(State {
                                profile: profile.clone(),
                                files,
                                mods: Some(mods),
                                partial: false,
                            }),
                        })
                    }
                    CompareSide::Snapshot { snapshot_id } => {
                        let ev = snapshot_event(&events, snapshot_id)
                            .ok_or_else(|| AppError::new(SNAPSHOT_GONE))?;
                        // Its objects gone (cleaned up meanwhile): the same words.
                        let state = self.timeline_read_snapshot(s, snapshot_id).map_err(|e| {
                            if e.0.starts_with("Снимок не найден") {
                                AppError::new(SNAPSHOT_GONE)
                            } else {
                                e
                            }
                        })?;
                        let when = short_time(ev.ms);
                        let what = ev
                            .label
                            .as_deref()
                            .filter(|l| !l.is_empty())
                            .unwrap_or(&ev.title);
                        Ok(Loaded {
                            side: side.clone(),
                            title: format!("Снимок {when} — {what}"),
                            at: Some(ev.at.clone()),
                            when: Some(when),
                            state,
                        })
                    }
                }
            };
            let l = load(&lc)?;
            let r = if rc == lc { l.clone() } else { load(&rc)? };
            // The game's own entries the «Моды» screen lists (shown at the top when the list
            // does not name them); the same for every profile of the instance.
            let foreign: Vec<ForeignMod> = s
                .profile
                .mods
                .iter()
                .filter(|m| m.kind == ModKind::Foreign)
                .filter_map(|m| {
                    Some(ForeignMod {
                        name: m.name.clone(),
                        reference_file: m.reference_file.clone()?,
                    })
                })
                .collect();
            Ok(compare::compare(
                &l.input(),
                &r.input(),
                &foreign,
                &s.instance.paths.mods,
            ))
        })?;
        out.ms = t.elapsed().as_millis() as u64;
        Ok(out)
    }
}

// ------------------------------------------------------------ stage B «Экспорт рецепта»

/// Task of the first plan of a state of the build.
pub const TASK_PLAN: &str = "recipe-plan";
/// Task of an export (progress in steps).
pub const TASK_EXPORT: &str = "recipe-export";
/// Where the save dialog starts, in `<instance>\dxmod`.
pub const SAVE_DIR: &str = "recipes";
pub const EXPORT_BUSY: &str = "Уже идёт экспорт рецепта. Дождитесь его окончания.";
pub const OUTSIDE_BUILD: &str = "Рецепт не сохраняется внутрь сборки (в папку модов, Overwrite, профилей, загрузок или игры) — выберите другую папку.";
pub const BAD_FILE_NAME: &str = "Такое имя файла рецепта не годится: без двоеточия и знаков < > \" | ? *, не CON, PRN, AUX, NUL, COM или LPT.";

/// «Рецепты» B: the last scan, the walk cache, the running export.
#[derive(Default)]
pub struct RecipesRuntime {
    scan: Mutex<ScanState>,
    /// Cancels asked for so far: an export ends when one came after its own start
    /// ([`Core::recipe_export_ticket`]), however long it waits before its work begins.
    cancels: AtomicU64,
    export: Mutex<()>,
    /// Stage C: the kept answers, the running press.
    check: check::CheckRuntime,
    /// Stage D: the last recipe read, the bundle comparisons.
    install: install::InstallRuntime,
    /// Stage D2: the running install.
    run: run::RunRuntime,
    /// «Коллекции Nexus» E1: the running import.
    pub(crate) collection: collection::CollectionRuntime,
    /// Tests: the export cancels itself when its progress reaches this step.
    #[cfg(test)]
    pub(crate) cancel_at: Mutex<Option<String>>,
}

#[derive(Default)]
struct ScanState {
    last: Option<Arc<scan::Scan>>,
    facts: scan::FactsCache,
}

/// `path` is inside folder `dir` (case-insensitive, no links resolved).
fn within(path: &Path, dir: &Path) -> bool {
    let p = fold_case(&doryx_core::paths::absolute(path).to_string_lossy()).into_owned();
    let d = fold_case(&doryx_core::paths::absolute(dir).to_string_lossy()).into_owned();
    let d = d.trim_end_matches(['\\', '/']);
    !d.is_empty()
        && p.len() > d.len()
        && p.starts_with(d)
        && matches!(p.as_bytes()[d.len()], b'\\' | b'/')
}

/// Which folder `dir` really is, links followed (file index, creation time): every spelling of one
/// folder — a junction, `\\localhost\D$\…`, `\\?\…`, a SUBST drive, a short name — gives the same.
/// The volume is left out: a share names it its own way.
fn folder_id(dir: &Path) -> Option<(u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let f = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)
        .ok()?;
    let s = doryx_dedup::fsops::stat_handle(&f).ok()?;
    Some((s.id.lo, s.ctime))
}

/// A folder that is there itself, not a link to one (a junction, a symbolic link).
fn plain_folder(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_dir())
}

/// Whether the name of `p` is one Windows keeps as a plain file: no stream (`name:stream`), no
/// forbidden characters, no device name.
fn plain_file_name(p: &Path) -> bool {
    use std::path::Component;
    let clean = p.components().all(|c| match c {
        Component::Normal(n) => !n
            .to_string_lossy()
            .contains(|c: char| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')),
        _ => true,
    });
    clean
        && p.file_name()
            .is_some_and(|n| !export::device_name(&n.to_string_lossy()))
}

impl Core {
    /// What a scan of `profile` needs; rejects an unknown profile.
    fn recipe_input(&self, profile: &str) -> AppResult<scan::ScanInput> {
        let (instance, name, runtime, active) = self.with_session(|s| {
            let name = profiles_of(s)?
                .into_iter()
                .find(|p| eq_fold(p, profile.trim()))
                .ok_or_else(|| AppError::new(format!("Профиль «{profile}» не найден.")))?;
            let active = eq_fold(&name, &s.profile.name);
            Ok((
                s.instance.clone(),
                name,
                scan::runtime_of(s.game_version.as_deref()),
                active,
            ))
        })?;
        // «Автоперегенерация» knows the outputs of the open profile only.
        let regen = if active {
            self.regen_output_tools()
                .into_iter()
                .map(|(k, t)| (k, t.id()))
                .collect()
        } else {
            HashMap::new()
        };
        Ok(scan::ScanInput {
            instance,
            profile: name,
            runtime,
            regen,
        })
    }

    /// The scan of `profile`: the kept one while the build is unchanged ([`scan::key`]), else a
    /// new one (task «recipe-plan»; folders whose times stayed are not walked again).
    pub(crate) fn recipe_scan(&self, profile: &str) -> AppResult<Arc<scan::Scan>> {
        let input = self.recipe_input(profile)?;
        let mut st = lock(&self.recipes.scan);
        let (key, stamps) = scan::key(&input);
        if let Some(s) = st.last.as_ref().filter(|s| s.key == key) {
            return Ok(s.clone());
        }
        let task = self.events.task(TASK_PLAN, "Рецепт: разбор сборки");
        let progress = |done: usize, total: usize| {
            task.progress(
                Some(done as f64 / total.max(1) as f64),
                Some(format!("Папки модов: {done} из {total}")),
            );
        };
        let walk = scan::Walk {
            progress: &progress,
            cancelled: &|| false,
        };
        self.recipe_scan_into(&mut st, &input, key, &stamps, &walk)
    }

    /// A new scan of `profile` with every folder walked again: what an export writes is of now,
    /// changes deep inside a mod included. A cancel stops the walk.
    pub(crate) fn recipe_scan_fresh(
        &self,
        profile: &str,
        walk: &scan::Walk<'_>,
    ) -> AppResult<Arc<scan::Scan>> {
        let input = self.recipe_input(profile)?;
        // A plan's scan may be running: its end is waited for.
        let mut st = lock(&self.recipes.scan);
        if (walk.cancelled)() {
            return Err(AppError::new(export::CANCELLED));
        }
        let (key, stamps) = scan::key(&input);
        st.facts.clear();
        self.recipe_scan_into(&mut st, &input, key, &stamps, walk)
    }

    fn recipe_scan_into(
        &self,
        st: &mut ScanState,
        input: &scan::ScanInput,
        key: u64,
        stamps: &scan::FolderStamps,
        walk: &scan::Walk<'_>,
    ) -> AppResult<Arc<scan::Scan>> {
        let t = Instant::now();
        let out = Arc::new(
            scan::scan(input, key, stamps, &mut st.facts, walk).map_err(AppError::new)?,
        );
        self.log(&format!(
            "recipes: scanned «{}» in {} ms ({} entries)",
            out.profile,
            t.elapsed().as_millis(),
            out.mods.len()
        ));
        st.last = Some(out.clone());
        Ok(out)
    }

    /// `planRecipeExport`: read-only; rejects an unknown profile or a malformed base day.
    pub fn plan_recipe_export(&self, opts: &RecipeExportOptions) -> AppResult<RecipeExportPlan> {
        self.wait_ready();
        let t = Instant::now();
        let scan = self.recipe_scan(&opts.profile)?;
        // The look at the copies is the same task, shown by the plan that looks (the others wait).
        let task = Mutex::new(None);
        let run = copies::Run {
            cancelled: &|| false,
            progress: &|what, done, total| {
                let mut task = lock(&task);
                let task = task
                    .get_or_insert_with(|| self.events.task(TASK_PLAN, "Рецепт: разбор сборки"));
                task.progress(
                    Some(done as f64 / total.max(1) as f64),
                    Some(format!("{what}: {done} из {total}")),
                );
            },
        };
        let mut out = plan::plan(&scan, opts, &run).map_err(AppError::new)?;
        out.ms = t.elapsed().as_millis() as u64;
        Ok(out)
    }

    /// Where a recipe may be written: a full path whose folder exists, always a `.dxrecipe` (the
    /// extension is added to another name, so no other file is ever replaced), never inside the
    /// build.
    fn recipe_target(&self, path: &str) -> AppResult<PathBuf> {
        let path = path.trim();
        let mut p = PathBuf::from(path);
        if path.is_empty() || !p.is_absolute() {
            return Err(AppError::new(
                "Укажите, куда сохранить рецепт: полный путь к файлу.",
            ));
        }
        if path.ends_with(['\\', '/']) || p.is_dir() {
            return Err(AppError::new(format!(
                "«{}» — это папка, а не файл.",
                p.display()
            )));
        }
        if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case(export::EXTENSION)) {
            let mut named = p.into_os_string();
            named.push(".");
            named.push(export::EXTENSION);
            p = named.into();
        }
        if p.is_dir() {
            return Err(AppError::new(format!(
                "«{}» — это папка, а не файл.",
                p.display()
            )));
        }
        if !plain_file_name(&p) {
            return Err(AppError::new(BAD_FILE_NAME));
        }
        let Some(folder) = p.parent().filter(|d| d.is_dir()) else {
            return Err(AppError::new(format!(
                "Папки для рецепта нет: {}",
                p.parent().unwrap_or(&p).display()
            )));
        };
        let inst = self.with_session(|s| Ok(s.instance.clone()))?;
        let dxmod = crate::recovery::instance_data_dir(&inst);
        let paths = &inst.paths;
        // Where the folder really is: every folder above it, links resolved, by its identity.
        let real = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        let real_above: Vec<(u64, u64)> = real.ancestors().filter_map(folder_id).collect();
        let above: Vec<(u64, u64)> = folder
            .ancestors()
            .filter_map(folder_id)
            .chain(real_above.iter().copied())
            .collect();
        let inside = |dir: &Path| {
            within(&p, dir) || folder_id(dir).is_some_and(|id| above.contains(&id))
        };
        let build: [&Path; 5] = [
            &paths.mods,
            &paths.overwrite,
            &paths.profiles,
            &paths.downloads,
            &inst.game.path,
        ];
        // The save dialog's folder is fine wherever the instance lies (inside the game's folder,
        // say), but only when it really is that folder: not a link itself, nor through a link in
        // it; a `dxmod` that is a link must not lead into the build.
        let save = dxmod.join(SAVE_DIR);
        let real_build = || {
            build
                .iter()
                .filter_map(|d| folder_id(d))
                .any(|id| real_above.contains(&id))
        };
        let ours = plain_folder(&save)
            && folder_id(&save).is_some_and(|id| real_above.contains(&id))
            && (plain_folder(&dxmod) || !real_build());
        if !ours && (build.iter().any(|d| inside(d)) || inside(&dxmod)) {
            return Err(AppError::new(OUTSIDE_BUILD));
        }
        Ok(p)
    }

    /// The moment an export starts: a cancel after it stops that export, also one that still
    /// waits for the startup or for a scan. The command takes it before anything waits.
    pub fn recipe_export_ticket(&self) -> u64 {
        self.recipes.cancels.load(Ordering::SeqCst)
    }

    /// `exportRecipe`: the click is the consent. Writes `path` only (a temp file next to it, then
    /// a rename over it); task «recipe-export»; `cancelRecipeExport` stops it with no file left.
    pub fn export_recipe(
        &self,
        opts: &RecipeExportOptions,
        path: &str,
    ) -> AppResult<RecipeExportResult> {
        self.export_recipe_since(opts, path, self.recipe_export_ticket())
    }

    /// [`Core::export_recipe`] started at `ticket`.
    pub fn export_recipe_since(
        &self,
        opts: &RecipeExportOptions,
        path: &str,
        ticket: u64,
    ) -> AppResult<RecipeExportResult> {
        let cancelled = || self.recipes.cancels.load(Ordering::SeqCst) != ticket;
        self.wait_ready();
        if cancelled() {
            return Err(AppError::new(export::CANCELLED));
        }
        let _busy = match self.recipes.export.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(AppError::new(EXPORT_BUSY)),
        };
        let target = self.recipe_target(path)?;
        let task = self
            .events
            .task_with_outcome(TASK_EXPORT, "Экспорт рецепта", TaskOutcome::Failed);
        let done = self.recipe_export_into(opts, &target, &task, &cancelled);
        match &done {
            Ok(_) => {
                task.set_final_detail(Some(target.display().to_string()));
                task.set_outcome(Some(TaskOutcome::Done));
            }
            Err(_) if cancelled() => task.set_outcome(Some(TaskOutcome::Cancelled)),
            Err(_) => {}
        }
        done
    }

    fn recipe_export_into(
        &self,
        opts: &RecipeExportOptions,
        target: &Path,
        task: &crate::events::TaskGuard<'_>,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> AppResult<RecipeExportResult> {
        let t = Instant::now();
        #[cfg(test)]
        let at = |step: &str| {
            if lock(&self.recipes.cancel_at).as_deref() == Some(step) {
                self.cancel_recipe_export();
            }
        };
        task.progress(Some(0.0), Some("Список модов".into()));
        let walked = |done: usize, total: usize| {
            #[cfg(test)]
            at("walk");
            task.progress(
                Some(0.02 * done as f64 / total.max(1) as f64),
                Some(format!("Список модов: {done} из {total}")),
            );
        };
        let walk = scan::Walk {
            progress: &walked,
            cancelled,
        };
        let scan = self.recipe_scan_fresh(&opts.profile, &walk)?;
        let run = copies::Run {
            cancelled,
            progress: &|what, done, total| {
                task.progress(Some(0.02), Some(format!("{what}: {done} из {total}")));
            },
        };
        let plan = plan::plan(&scan, opts, &run).map_err(AppError::new)?;
        let report = |f: f64, d: &str| {
            #[cfg(test)]
            at(d);
            task.progress(Some(f), Some(d.to_string()));
        };
        let progress = export::Progress {
            cancelled,
            report: &report,
        };
        // What is kept of the check of stage C goes along (nothing is asked here).
        let check = self.recipe_check_of(&plan, opts, false);
        let bytes = export::write(&scan, &plan, opts, &check, target, &progress)
            .map_err(AppError::new)?;
        let counts = plan
            .decided
            .iter()
            .filter(|d| d.decision != RecipeModDecision::LeaveOut)
            .map(|d| RecipeDecisionCount {
                decision: d.decision,
                mods: d.mods,
            })
            .collect();
        let mods = plan
            .rows
            .iter()
            .filter(|r| r.decision != RecipeModDecision::LeaveOut)
            .count();
        self.log(&format!(
            "recipes: exported «{}» ({mods} mods, {bytes} bytes) in {} ms",
            scan.profile,
            t.elapsed().as_millis()
        ));
        Ok(RecipeExportResult {
            path: target.display().to_string(),
            bytes,
            mods,
            counts,
            nexus_page: export::nexus_page(&plan, opts, &check),
            warnings: plan
                .warnings
                .iter()
                .cloned()
                .chain(check::export_warnings(&check))
                .collect(),
            ms: t.elapsed().as_millis() as u64,
        })
    }

    /// Tests: holds the lock a running export holds.
    #[cfg(test)]
    pub(crate) fn recipes_export_lock_for_test(&self) -> std::sync::MutexGuard<'_, ()> {
        lock(&self.recipes.export)
    }

    /// `cancelRecipeExport`: every export started before now stops — while it waits, walks the mod
    /// folders or copies files (at the next chunk).
    pub fn cancel_recipe_export(&self) {
        self.recipes.cancels.fetch_add(1, Ordering::SeqCst);
    }

    /// `<instance>\dxmod\recipes`, created: where the save dialog starts (`None` without an
    /// instance, when it cannot be made or is a link: a recipe is not saved through one).
    pub fn recipe_save_dir(&self) -> Option<PathBuf> {
        let dir = self
            .with_session(|s| Ok(crate::recovery::instance_data_dir(&s.instance).join(SAVE_DIR)))
            .ok()?;
        std::fs::create_dir_all(&dir).ok()?;
        plain_folder(&dir).then_some(dir)
    }
}
