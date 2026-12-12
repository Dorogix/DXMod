//! `runStarterPack`, `cancelStarterPack`, `getStarterProgress`.
//!
//! [`Core::run_starter_pack`] checks the request (known runtime, ids of the pack, no game or
//! MO2 running, Nexus connected when something must be downloaded), adds the missing
//! dependencies of the chosen items (`requires` whose plan state is `install`), then works in
//! the background thread `dxmod-starter`, item by item in install order. Every change goes to
//! the UI as the `starter-progress` event (the whole [`StarterProgress`]) and as the task
//! `starter` in `tasks`; a notice `starter-done` sums the run up.
//!
//! Per item:
//! 1. `installed` → `skipped`; `unavailable` → `skipped`; no Nexus file → `failed`.
//! 2. Every archive of the runtime (`fileIds`): one already in the downloads folder (MO2 /
//!    DXMod `.meta`) is used as it is. Premium: `downloadNexusFile` through the download
//!    manager. Free account: `needs-link` — the file page opens in the browser and the item
//!    waits (about 10 minutes, or until cancel) for the nxm link of that file to reach the
//!    download manager (`startNxmDownload`).
//! 3. Before the first write: the game / MO2 guards and ONE profile backup for the whole run;
//!    the installs of the run make none of their own (`crate::backup::CoveredBackups`), so a
//!    long run cannot prune the backup that undoes it. Install through the normal pipeline
//!    (`analyzeArchive`, the simple plan or the FOMOD wizard with [`auto_select`], `installMod` with automatic
//!    sections, enabled): a new mod, or `replace` into the installed folder for `update`;
//!    further archives of the item are merged into the same folder. A FOMOD group DXMod cannot
//!    decide stops that item with «Нужен ручной выбор — установите этот мод через Загрузки»
//!    (the archive stays downloaded).
//! 4. Items with `rootFiles`: loose game-folder files at the top of the mod folder go to
//!    `Root\` (layout detection already does that for normal archives) and the expected files
//!    (`skse64_loader.exe`, the SKSE DLL of the game version, `d3dx9_42.dll`) are checked.
//!
//! An update (`replace` into the installed folder) keeps the mod's enabled state: a disabled
//! mod stays disabled. A new item that failed (or was skipped for that) makes the items that
//! require it `skipped` («Пропущен: не установлен …»); an update that failed or was skipped
//! leaves the old version, so its dependants go on ([`NotInBuild`]). The plan puts every
//! dependency before what requires it, so this is decided before the dependants run. After Address Library the `.bin` of the game version is checked;
//! after a generator tool (Pandora) the item says that it must be run.
//!
//! A failed item does not stop the run; a refused Nexus key, no connection, a rate limit, a
//! started game or MO2, or a profile switch do. `cancelStarterPack` stops after the current
//! step (a download in progress finishes; a wait for an nxm link ends at once). A run that
//! ends early — cancelled, or stopped after such an error — says so in
//! `StarterProgress::cancelled` (kept by `getStarterProgress`, reset by the next run). The
//! final notice's `outcome`: `cancelled` after «Остановить», `failed` after a stop on an error
//! or when some items failed, `done` otherwise.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use doryx_core::text::fold_case;
use doryx_install::archive::{Layout, layout::is_root_file};
use doryx_nexus::{DownloadState, NexusError};
use serde_json::Value;

use super::{
    GameRt, ItemInfo, StarterPlanItem, StarterProgress, StarterProgressItem, UNKNOWN_RUNTIME,
    address_library_bin, auto_select, game_rt, runtime_label, skse_dll,
};
use crate::api::TaskOutcome;
use crate::backup::CoveredBackups;
use crate::error::{AppError, AppResult};
use crate::events::EV_STARTER_PROGRESS;
use crate::install::{FomodNext, InstallModeArg, InstallRequest, InstallResult};
use crate::state::{Core, lock};

/// Task of a running starter pack (in `tasks`).
pub const TASK_STARTER: &str = "starter";
/// Notice after a run.
pub const TASK_STARTER_DONE: &str = "starter-done";
/// Message of the items a stopped run did not reach.
pub const RUN_STOPPED: &str = "Не выполнено: установка набора остановлена.";
/// The item message of a FOMOD that needs the user.
pub const MANUAL_CHOICE: &str = "Нужен ручной выбор — установите этот мод через Загрузки";
const NOT_CONNECTED: &str = "Nexus Mods не подключён: подключите аккаунт в «Настройках», чтобы \
     DXMod скачал файлы набора.";
const POLL: Duration = Duration::from_millis(200);
const EMIT_EVERY: Duration = Duration::from_millis(250);
/// An install waits this many polls for another install to finish.
const BUSY_RETRIES: u32 = 600;
const BUSY_TEXT: &str = "Уже идёт установка другого мода";

/// One item of a run.
#[derive(Debug, Clone)]
struct RunItem {
    plan: StarterPlanItem,
    info: ItemInfo,
}

/// What the run thread knows.
#[derive(Debug, Clone)]
struct RunCtx {
    session: u64,
    rt: GameRt,
    rt_key: &'static str,
    game_version: Option<String>,
    premium: bool,
}

/// How a step ended badly.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// This item failed; the run goes on.
    Item(String),
    /// The whole run stops.
    Stop(String),
    /// Cancelled by the user.
    Cancelled(String),
}

/// A finished item.
enum Outcome {
    Done { mod_name: String, message: String },
    Skipped(String),
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// The items of a run (flags over `items`): the `chosen` ones plus, transitively, the
/// `requires` whose plan state is `install`. An `installed` or `update` dependency is already
/// in the build; an `unverified` or `unavailable` one is never added on its own.
pub(crate) fn run_closure(items: &[StarterPlanItem], chosen: &[usize]) -> Vec<bool> {
    let index: HashMap<&str, usize> = items
        .iter()
        .enumerate()
        .map(|(i, it)| (it.id.as_str(), i))
        .collect();
    let mut flags = vec![false; items.len()];
    let mut stack: Vec<usize> = chosen.to_vec();
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut flags[i], true) {
            continue;
        }
        for r in &items[i].requires {
            if let Some(&j) = index.get(r.as_str())
                && !flags[j]
                && items[j].state == "install"
            {
                stack.push(j);
            }
        }
    }
    flags
}

/// Items of a run that are not in the build after their step (id -> name), so the items that
/// require them are skipped. Only a NEW item counts: a failed or skipped `update` leaves its
/// old version in the build, and what requires it goes on.
#[derive(Debug, Default)]
pub(crate) struct NotInBuild(HashMap<String, String>);

impl NotInBuild {
    /// The name of a dependency of `item` that is not in the build.
    pub(crate) fn lacking(&self, item: &StarterPlanItem) -> Option<String> {
        item.requires.iter().find_map(|r| self.0.get(r.as_str()).cloned())
    }

    /// `item` was not installed by this run (it failed, or was skipped for a missing
    /// dependency).
    pub(crate) fn not_installed(&mut self, item: &StarterPlanItem) {
        if item.state != "update" {
            self.0.insert(item.id.clone(), item.name.clone());
        }
    }
}

/// The Nexus page of one file (`&category=archived` for a file of the archive section).
pub(crate) fn file_page_url(mod_id: i64, file_id: i64, archived: bool) -> String {
    let mut url = doryx_nexus::mod_page_url(mod_id, true);
    url.push_str(&format!("&file_id={file_id}"));
    if archived {
        url.push_str("&category=archived");
    }
    url
}

/// The part of an item's progress bar archive `k` covers: (start, width). By size when the
/// sizes of all archives are known (so it matches the plan's summed size), else equal parts.
fn progress_span(info: &ItemInfo, k: usize) -> (f64, f64) {
    let n = info.file_ids.len().max(1);
    match info.sizes.as_ref().filter(|s| s.len() == n) {
        Some(sizes) if sizes.iter().sum::<u64>() > 0 => {
            let total = sizes.iter().sum::<u64>() as f64;
            let before: u64 = sizes[..k.min(n)].iter().sum();
            let own = sizes.get(k).copied().unwrap_or(0);
            (before as f64 / total, own as f64 / total)
        }
        _ => (k as f64 / n as f64, 1.0 / n as f64),
    }
}

fn decapitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

/// `name`, else `name (2)`, `name (3)`… that is free in `mods`.
fn free_name(mods: &Path, wanted: &str) -> String {
    let base = doryx_install::archive::layout::fix_directory_name(wanted)
        .unwrap_or_else(|| "Мод стартового набора".to_string());
    if !mods.join(&base).exists() {
        return base;
    }
    (2..1000)
        .map(|n| format!("{base} ({n})"))
        .find(|n| !mods.join(n).exists())
        .unwrap_or(base)
}

/// Clears `running` (and announces it) when the run thread ends, also by a panic.
struct RunningGuard<'a>(&'a Core);

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        let core = self.0;
        {
            let mut p = lock(&core.starter.progress);
            p.running = false;
            if std::thread::panicking() {
                p.cancelled = true;
                if p.error.is_none() {
                    p.error = Some("Внутренняя ошибка DXMod: установка набора прервана.".into());
                }
            }
        }
        core.events.task_finish(TASK_STARTER);
        core.emit_starter(true);
        // Last: a new run may start only after the final event of this one.
        core.starter.running.store(false, Ordering::SeqCst);
    }
}

impl Core {
    /// `getStarterProgress`.
    pub fn get_starter_progress(&self) -> StarterProgress {
        lock(&self.starter.progress).clone()
    }

    /// `cancelStarterPack`: the run stops after its current step (what is installed stays).
    pub fn cancel_starter_pack(&self) {
        if self.starter.running.load(Ordering::SeqCst) {
            self.starter.cancel.store(true, Ordering::SeqCst);
            self.log("starter: cancel requested");
        }
    }

    /// Sends `starter-progress` (download progress at most every 250 ms unless `force`).
    pub(crate) fn emit_starter(&self, force: bool) {
        {
            let mut last = lock(&self.starter.last_emit);
            if !force && last.is_some_and(|t| t.elapsed() < EMIT_EVERY) {
                return;
            }
            *last = Some(Instant::now());
        }
        let p = self.get_starter_progress();
        self.events.emit(
            EV_STARTER_PROGRESS,
            serde_json::to_value(&p).unwrap_or(Value::Null),
        );
    }

    fn set_item(&self, i: usize, force: bool, f: impl FnOnce(&mut StarterProgressItem)) {
        if let Some(x) = lock(&self.starter.progress).items.get_mut(i) {
            f(x);
        }
        self.emit_starter(force);
    }

    fn item_state(&self, i: usize, state: &'static str, message: Option<String>) {
        self.set_item(i, true, |x| {
            x.state = state;
            x.message = message;
            if !matches!(state, "downloading") {
                x.progress = None;
            }
        });
    }

    /// `runStarterPack`: checks the request and starts the run in the background (see the
    /// module docs). Refused while a run is going.
    pub fn run_starter_pack(self: &Arc<Self>, ids: &[String]) -> AppResult<()> {
        self.wait_ready();
        if ids.is_empty() {
            return Err(AppError::new(
                "Ничего не выбрано: отметьте моды стартового набора.",
            ));
        }
        if self.starter.running.swap(true, Ordering::SeqCst) {
            return Err(AppError::new("Стартовый набор уже устанавливается."));
        }
        let prepared = self.prepare_run(ids);
        let (items, ctx) = match prepared {
            Ok(p) => p,
            Err(e) => {
                self.starter.running.store(false, Ordering::SeqCst);
                return Err(e);
            }
        };
        self.starter.cancel.store(false, Ordering::SeqCst);
        {
            let mut p = lock(&self.starter.progress);
            *p = StarterProgress {
                running: true,
                total: items.len(),
                items: items
                    .iter()
                    .map(|it| StarterProgressItem {
                        id: it.plan.id.clone(),
                        name: it.plan.name.clone(),
                        state: "waiting",
                        progress: None,
                        message: None,
                        mod_name: None,
                        url: None,
                    })
                    .collect(),
                done: 0,
                cancelled: false,
                error: None,
            };
        }
        // Dependencies added by the run say for whom.
        for (i, it) in items.iter().enumerate() {
            if !ids.contains(&it.plan.id) {
                let users: Vec<String> = items
                    .iter()
                    .filter(|x| x.plan.requires.contains(&it.plan.id))
                    .map(|x| format!("«{}»", x.plan.name))
                    .collect();
                if let Some(x) = lock(&self.starter.progress).items.get_mut(i) {
                    x.message = Some(format!(
                        "Добавлен как зависимость: нужен для {}",
                        users.join(", ")
                    ));
                }
            }
        }
        self.log(&format!(
            "starter: run of {} items on {} ({}): {:?}",
            items.len(),
            ctx.rt_key,
            if ctx.premium { "premium" } else { "free/none" },
            items.iter().map(|i| i.plan.id.as_str()).collect::<Vec<_>>()
        ));
        self.emit_starter(true);
        let core = self.clone();
        let spawned = std::thread::Builder::new()
            .name("dxmod-starter".into())
            .spawn(move || core.run_loop(items, ctx));
        if let Err(e) = spawned {
            lock(&self.starter.progress).running = false;
            self.starter.running.store(false, Ordering::SeqCst);
            self.emit_starter(true);
            return Err(AppError::new(format!(
                "Не удалось запустить установку набора: {e}"
            )));
        }
        Ok(())
    }

    /// The items of a run (chosen + missing dependencies, in install order) and its context.
    fn prepare_run(self: &Arc<Self>, ids: &[String]) -> AppResult<(Vec<RunItem>, RunCtx)> {
        self.ensure_not_busy()?;
        self.archives_writes_allowed()?;
        let session = self.with_session(|s| {
            s.instance.ensure_mo2_not_running()?;
            Ok(s.id)
        })?;
        let (plan, infos) = self.starter_plan(false)?;
        let Some(rt) = game_rt(plan.runtime).filter(|_| plan.runtime != UNKNOWN_RUNTIME) else {
            return Err(AppError::new(format!(
                "Версия игры не определена — стартовый набор не ставится. {}",
                plan.notes.first().cloned().unwrap_or_default()
            )));
        };
        let index: HashMap<&str, usize> = plan
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| (it.id.as_str(), i))
            .collect();
        for id in ids {
            if !index.contains_key(id.as_str()) {
                return Err(AppError::new(format!(
                    "Неизвестный пункт стартового набора: «{id}»."
                )));
            }
        }
        let picked: Vec<usize> = ids.iter().map(|id| index[id.as_str()]).collect();
        let chosen = run_closure(&plan.items, &picked);
        let items: Vec<RunItem> = plan
            .items
            .iter()
            .zip(infos)
            .zip(&chosen)
            .filter(|(_, c)| **c)
            .map(|((p, info), _)| RunItem {
                plan: p.clone(),
                info,
            })
            .collect();
        // Nexus is needed only for archives that are not in the downloads folder yet.
        let downloads = self
            .downloads_dir()
            .ok_or_else(|| AppError::new("Сборка MO2 не открыта."))?;
        let needs_nexus = items
            .iter()
            .filter(|it| matches!(it.plan.state, "install" | "update" | "unverified"))
            .any(|it| {
                it.info.mod_id.is_some_and(|m| {
                    it.info
                        .file_ids
                        .iter()
                        .any(|&f| doryx_nexus::meta::find_download(&downloads, m, f).is_none())
                })
            });
        let account = self.starter_account();
        if needs_nexus {
            if !account.connected {
                return Err(AppError::new(NOT_CONNECTED));
            }
            if let Some(e) = &account.error {
                return Err(AppError::new(format!("Nexus Mods сейчас недоступен: {e}")));
            }
        }
        Ok((
            items,
            RunCtx {
                session,
                rt,
                rt_key: plan.runtime,
                game_version: plan.game_version.clone(),
                premium: account.usable() && account.premium,
            },
        ))
    }

    fn run_loop(self: Arc<Self>, items: Vec<RunItem>, ctx: RunCtx) {
        let _guard = RunningGuard(&self);
        // One timeline event for the whole run (its installs are part of it).
        let mut op = self.timeline_op(crate::api::TimelineEventKind::Starter);
        let total = items.len();
        self.events.task_start(
            TASK_STARTER,
            "Стартовый набор",
            Some(format!("0 из {total}")),
        );
        // The run's one backup (before its first write) and the guard that stops its installs
        // from making their own (see `crate::backup`).
        let mut cover: Option<CoveredBackups> = None;
        let mut stop: Option<String> = None;
        let mut cancelled = false;
        let (mut ok, mut skipped, mut failed) = (0usize, 0usize, 0usize);
        let mut worked = 0usize;
        let mut missing = NotInBuild::default();
        for (i, it) in items.iter().enumerate() {
            if stop.is_none() && !cancelled && self.starter.cancel.load(Ordering::SeqCst) {
                cancelled = true;
            }
            let lacking = missing.lacking(&it.plan);
            if let Some(why) = &stop {
                self.item_state(i, "skipped", Some(format!("{RUN_STOPPED} {why}")));
                skipped += 1;
            } else if cancelled {
                self.item_state(i, "skipped", Some("Отменено.".into()));
                skipped += 1;
            } else if let Some(dep) = lacking {
                self.log(&format!("starter: {} skipped: {dep} missing", it.plan.id));
                self.item_state(
                    i,
                    "skipped",
                    Some(format!("Пропущен: не установлен «{dep}».")),
                );
                skipped += 1;
                missing.not_installed(&it.plan);
            } else {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    self.run_item(i, it, &ctx, &mut cover)
                }))
                .unwrap_or_else(|_| {
                    Err(Step::Item("Внутренняя ошибка DXMod при установке.".into()))
                });
                match result {
                    Ok(Outcome::Done { mod_name, message }) => {
                        self.set_item(i, true, |x| {
                            x.state = "done";
                            x.progress = None;
                            x.message = Some(message);
                            x.mod_name = Some(mod_name);
                        });
                        ok += 1;
                    }
                    Ok(Outcome::Skipped(m)) => {
                        self.item_state(i, "skipped", Some(m));
                        skipped += 1;
                    }
                    Err(Step::Item(e)) => {
                        self.log(&format!("starter: {} failed: {e}", it.plan.id));
                        self.item_state(i, "failed", Some(e));
                        failed += 1;
                        missing.not_installed(&it.plan);
                    }
                    Err(Step::Stop(e)) => {
                        self.log(&format!("starter: run stopped at {}: {e}", it.plan.id));
                        self.item_state(i, "failed", Some(e.clone()));
                        failed += 1;
                        stop = Some(e);
                    }
                    Err(Step::Cancelled(m)) => {
                        self.item_state(i, "skipped", Some(m));
                        skipped += 1;
                        cancelled = true;
                    }
                }
            }
            {
                let mut p = lock(&self.starter.progress);
                p.done = i + 1;
            }
            // The task bar counts only items the run worked on: an item skipped by a cancel or
            // a stop (and the item that stopped it) does not move it, so a run that ended early
            // never reaches «N из N».
            if stop.is_none() && !cancelled {
                worked += 1;
                self.events.task_progress(
                    TASK_STARTER,
                    Some(worked as f64 / total.max(1) as f64),
                    Some(format!("{worked} из {total}")),
                );
            }
            self.emit_starter(true);
        }
        let (title, mut detail, outcome) = match (&stop, cancelled, failed) {
            // Stopped by an error (key refused, no connection, a game started…): failed.
            (Some(_), _, _) => (
                "Стартовый набор: установка остановлена",
                String::new(),
                TaskOutcome::Failed,
            ),
            (None, true, _) => (
                "Стартовый набор: установка отменена",
                String::new(),
                TaskOutcome::Cancelled,
            ),
            (None, false, 0) => ("Стартовый набор установлен", String::new(), TaskOutcome::Done),
            // Every item was tried, some failed: not «Готово».
            _ => (
                "Стартовый набор установлен с ошибками",
                String::new(),
                TaskOutcome::Failed,
            ),
        };
        detail.push_str(&format!(
            "Установлено: {ok}, пропущено: {skipped}, ошибок: {failed}."
        ));
        if let Some(e) = &stop {
            detail.push(' ');
            detail.push_str(e);
        }
        self.log(&format!("starter: finished: {title}. {detail}"));
        op.set_title(title);
        op.set_detail(Some(format!("установлено: {ok}, пропущено: {skipped}, ошибок: {failed}")));
        {
            let mut p = lock(&self.starter.progress);
            p.error = stop.clone();
            // Ended early: «Остановить» or a stop after an error (the UI must not show a
            // finished install).
            p.cancelled = cancelled || stop.is_some();
        }
        self.announce_done(TASK_STARTER_DONE, title, Some(detail), outcome);
    }

    fn run_item(
        self: &Arc<Self>,
        i: usize,
        it: &RunItem,
        ctx: &RunCtx,
        cover: &mut Option<CoveredBackups>,
    ) -> Result<Outcome, Step> {
        match it.plan.state {
            "installed" => return Ok(Outcome::Skipped(capitalize(&it.plan.reason))),
            "unavailable" => return Ok(Outcome::Skipped(capitalize(&it.plan.reason))),
            _ => {}
        }
        let Some(mod_id) = it.info.mod_id else {
            return Err(Step::Item("У этого пункта нет номера мода Nexus.".into()));
        };
        if it.info.file_ids.is_empty() {
            return Err(Step::Item(format!(
                "Номер файла на Nexus не известен: скачайте мод сами со страницы {} и установите \
                 его через «Загрузки».",
                doryx_nexus::mod_page_url(mod_id, true)
            )));
        }
        // 1. Archives.
        let mut archives = Vec::new();
        for (k, &fid) in it.info.file_ids.iter().enumerate() {
            let span = progress_span(&it.info, k);
            archives.push(self.obtain(i, mod_id, fid, span, it, ctx)?);
            if self.starter.cancel.load(Ordering::SeqCst) {
                return Err(Step::Cancelled(
                    "Отменено: скачанные архивы остались в загрузках.".into(),
                ));
            }
        }
        // 2. Guards, one backup, install.
        self.ensure_not_busy().map_err(|e| Step::Stop(e.0))?;
        self.with_session(|s| {
            if s.id != ctx.session {
                return Err(AppError::new(
                    "Сборка или профиль сменились во время установки набора.",
                ));
            }
            s.instance.ensure_mo2_not_running()?;
            if cover.is_none() {
                let dir = self.backup_profile_strict(s, crate::backup::reason::STARTER)?;
                // From now on the installs of this run (this thread) make no backups of their
                // own: this one undoes the whole run, and pruning cannot push it out.
                *cover = Some(CoveredBackups::new(s.profile.dir.clone(), dir));
            }
            Ok(())
        })
        .map_err(|e| Step::Stop(e.0))?;
        self.item_state(i, "installing", None);
        let mut name: Option<String> = match it.plan.state {
            "update" => it.plan.installed_as.clone(),
            _ => None,
        };
        let first_mode = if name.is_some() {
            InstallModeArg::Replace
        } else {
            InstallModeArg::New
        };
        // A new mod is enabled; an updated one keeps its state (a disabled mod stays disabled;
        // an enabled one gets its new plugins enabled, as a new install does).
        let enable = match &name {
            None => true,
            Some(n) => self
                .with_session(|s| {
                    Ok(s.profile
                        .mods
                        .iter()
                        .find(|m| fold_case(&m.name) == fold_case(n))
                        .is_some_and(|m| m.enabled))
                })
                .map_err(|e| Step::Stop(e.0))?,
        };
        let mut notes: Vec<String> = Vec::new();
        let mut placement: Option<String> = None;
        for (k, archive) in archives.iter().enumerate() {
            let mode = if k == 0 {
                first_mode
            } else {
                InstallModeArg::Merge
            };
            let (res, picks) =
                self.install_archive(archive, name.as_deref(), mode, enable, it, ctx)?;
            if !picks.is_empty() {
                notes.push(format!(
                    "FOMOD под {}: {}",
                    runtime_label(ctx.rt_key),
                    picks.join("; ")
                ));
            }
            if k == 0 {
                placement = res
                    .section
                    .map(|s| format!("раздел «{s}»"))
                    .or(res.placement);
            }
            name = Some(res.mod_name);
        }
        let mod_name = name.unwrap_or_default();
        // 3. Root files.
        if !it.info.root_files.is_empty()
            && let Some(note) = self.check_root_files(&mod_name, &it.info.root_files, ctx)
        {
            notes.push(note);
        }
        // 4. Address Library: the file of this game version.
        if it.plan.id == "address-library"
            && let Some(note) = self.check_address_library(&mod_name, ctx)
        {
            notes.push(note);
        }
        if let Some(note) = &it.info.tool_note {
            notes.push(capitalize(note));
        }
        let mut message = match (first_mode, archives.len()) {
            (InstallModeArg::Replace, _) if !enable => {
                format!("Обновлён: «{mod_name}» (остался выключенным, как был)")
            }
            (InstallModeArg::Replace, _) => format!("Обновлён: «{mod_name}»"),
            (_, 1) => format!("Установлен как «{mod_name}»"),
            (_, n) => format!("Установлен как «{mod_name}» ({n} архива в одной папке)"),
        };
        if let Some(p) = placement.filter(|p| !p.is_empty()) {
            message.push_str(&format!(", {}", decapitalize(&p)));
        }
        message.push('.');
        for n in notes {
            message.push(' ');
            message.push_str(&n);
            if !n.ends_with('.') {
                message.push('.');
            }
        }
        Ok(Outcome::Done { mod_name, message })
    }

    /// The archive of one Nexus file: already downloaded, downloaded now (Premium), or
    /// downloaded from the nxm link the user sends (free account).
    fn obtain(
        self: &Arc<Self>,
        i: usize,
        mod_id: i64,
        fid: i64,
        span: (f64, f64),
        it: &RunItem,
        ctx: &RunCtx,
    ) -> Result<PathBuf, Step> {
        let dir = self
            .downloads_dir()
            .ok_or_else(|| Step::Stop("Сборка MO2 не открыта.".into()))?;
        if let Some(name) = doryx_nexus::meta::find_download(&dir, mod_id, fid) {
            self.log(&format!("starter: {}: using downloaded {name}", it.plan.id));
            return Ok(dir.join(name));
        }
        if let Some(p) = self.finished_download(mod_id, fid) {
            return Ok(p);
        }
        if !ctx.premium {
            return self.wait_for_link(i, mod_id, fid, span, it);
        }
        self.set_item(i, true, |x| {
            x.state = "downloading";
            x.progress = Some(span.0);
            x.message = None;
        });
        match self.download_nexus_file(mod_id, fid) {
            Ok(job) => self.wait_download(i, &job.id, span),
            Err(e) => {
                if let Some(name) = doryx_nexus::meta::find_download(&dir, mod_id, fid) {
                    return Ok(dir.join(name));
                }
                if let Some(p) = self.finished_download(mod_id, fid) {
                    return Ok(p);
                }
                Err(self.classify_failure(e.0))
            }
        }
    }

    /// A finished job of this file whose archive is still there.
    fn finished_download(self: &Arc<Self>, mod_id: i64, fid: i64) -> Option<PathBuf> {
        self.nexus_downloads()
            .list()
            .into_iter()
            .filter(|j| j.mod_id == Some(mod_id) && j.file_id == Some(fid))
            .filter(|j| j.state == DownloadState::Done)
            .filter_map(|j| j.path.map(PathBuf::from))
            .find(|p| p.is_file())
    }

    /// A failed download: the whole run stops when Nexus refuses the key, is unreachable or
    /// rate-limits (one `users/validate` request tells).
    fn classify_failure(&self, text: String) -> Step {
        let check = match self.nexus_client() {
            Ok(c) => c.validate().err(),
            Err(e) => Some(NexusError::Message(e.0)),
        };
        match check {
            Some(e) if e.is_auth() || e.is_network() || matches!(e, NexusError::RateLimited(_)) => {
                Step::Stop(format!("{text} Nexus Mods: {e}"))
            }
            Some(NexusError::Message(m)) => Step::Stop(format!("{text} {m}")),
            _ => Step::Item(text),
        }
    }

    /// Follows a download job to its end; the item's progress is `span.0 + span.1 * job
    /// progress` (see [`progress_span`]).
    fn wait_download(
        self: &Arc<Self>,
        i: usize,
        job_id: &str,
        span: (f64, f64),
    ) -> Result<PathBuf, Step> {
        let manager = self.nexus_downloads();
        let mut paused_note = false;
        loop {
            let Some(j) = manager.get(job_id) else {
                return Err(Step::Item("Загрузка пропала из очереди загрузок.".into()));
            };
            match j.state {
                DownloadState::Done => {
                    return j
                        .path
                        .map(PathBuf::from)
                        .filter(|p| p.is_file())
                        .ok_or_else(|| Step::Item("Архив скачан, но его нет в загрузках.".into()));
                }
                DownloadState::Failed => {
                    return Err(self.classify_failure(
                        j.error.unwrap_or_else(|| "Загрузка не удалась.".into()),
                    ));
                }
                DownloadState::Canceled => {
                    return Err(Step::Item("Загрузку отменили в очереди загрузок.".into()));
                }
                DownloadState::Queued | DownloadState::Paused
                    if self.starter.cancel.load(Ordering::SeqCst) =>
                {
                    return Err(Step::Cancelled(
                        "Отменено: загрузка осталась в очереди загрузок.".into(),
                    ));
                }
                DownloadState::Paused => {
                    if !paused_note {
                        paused_note = true;
                        self.set_item(i, true, |x| {
                            x.message =
                                Some("Загрузка на паузе — продолжите её в «Загрузках».".into());
                        });
                    }
                }
                DownloadState::Queued | DownloadState::Downloading => {
                    let progress = j
                        .size_bytes
                        .filter(|&s| s > 0)
                        .map(|s| (j.done_bytes as f64 / s as f64).clamp(0.0, 1.0));
                    let resumed = std::mem::take(&mut paused_note);
                    self.set_item(i, resumed, |x| {
                        x.state = "downloading";
                        x.progress = Some(span.0 + span.1 * progress.unwrap_or(0.0));
                        if resumed {
                            x.message = None;
                        }
                    });
                }
            }
            std::thread::sleep(POLL);
        }
    }

    /// Free account: opens the file page and waits for the nxm link of this file.
    fn wait_for_link(
        self: &Arc<Self>,
        i: usize,
        mod_id: i64,
        fid: i64,
        span: (f64, f64),
        it: &RunItem,
    ) -> Result<PathBuf, Step> {
        let manager = self.nexus_downloads();
        let dir = self
            .downloads_dir()
            .ok_or_else(|| Step::Stop("Сборка MO2 не открыта.".into()))?;
        let is_file =
            |j: &doryx_nexus::DownloadJob| j.mod_id == Some(mod_id) && j.file_id == Some(fid);
        let before: HashMap<String, DownloadState> = manager
            .list()
            .into_iter()
            .filter(|j| is_file(j))
            .map(|j| (j.id, j.state))
            .collect();
        let url = file_page_url(mod_id, fid, it.info.is_archived(fid));
        let opened = self.starter.open_url(&url);
        if let Err(e) = &opened {
            self.log(&format!("starter: page not opened: {e}"));
        }
        let handler = match self.get_nxm_handler() {
            Ok(h) if !h.registered => " Сейчас nxm-ссылки открывает другая программа.",
            _ => "",
        };
        let page = match opened {
            Ok(()) => "Страница файла открыта в браузере".to_string(),
            Err(_) => format!("Откройте страницу файла {url}"),
        };
        let archived = if it.info.is_archived(fid) {
            " Файл лежит в архиве файлов мода (Archived files)."
        } else {
            ""
        };
        self.set_item(i, true, |x| {
            x.state = "needs-link";
            x.progress = None;
            x.url = Some(url.clone());
            x.message = Some(format!(
                "{page}: нажмите там «Mod Manager Download».{archived} Ссылку должен принять DXMod: \
                 включите обработчик nxm-ссылок в «Настройках», иначе её откроет другой менеджер \
                 модов.{handler}"
            ));
        });
        let timeout = *lock(&self.starter.link_timeout);
        let start = Instant::now();
        loop {
            if self.starter.cancel.load(Ordering::SeqCst) {
                return Err(Step::Cancelled("Отменено: ссылка Nexus не пришла.".into()));
            }
            if let Some(name) = doryx_nexus::meta::find_download(&dir, mod_id, fid) {
                return Ok(dir.join(name));
            }
            let arrived = manager
                .list()
                .into_iter()
                .find(|j| is_file(j) && before.get(&j.id) != Some(&j.state));
            if let Some(job) = arrived {
                self.log(&format!(
                    "starter: nxm link for {mod_id}/{fid} arrived (job {})",
                    job.id
                ));
                self.set_item(i, true, |x| {
                    x.state = "downloading";
                    x.progress = Some(span.0);
                    x.message = None;
                });
                return self.wait_download(i, &job.id, span);
            }
            if start.elapsed() >= timeout {
                let mins = timeout.as_secs().div_ceil(60).max(1);
                return Err(Step::Item(format!(
                    "Ссылка Nexus для этого файла не пришла за {mins} мин. Запустите установку \
                     набора снова или скачайте файл через «Загрузки»."
                )));
            }
            std::thread::sleep(POLL);
        }
    }

    /// `installMod`, waiting while another install runs.
    fn install_waiting(self: &Arc<Self>, req: InstallRequest) -> AppResult<InstallResult> {
        let mut tries = 0;
        loop {
            match self.install_mod(req.clone()) {
                Err(e) if e.0.starts_with(BUSY_TEXT) && tries < BUSY_RETRIES => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(500));
                }
                r => return r,
            }
        }
    }

    /// Installs one archive (simple plan or FOMOD with automatic choices) as `name` (`None`:
    /// a new free name). Returns the install result and the FOMOD version picks.
    fn install_archive(
        self: &Arc<Self>,
        archive: &Path,
        name: Option<&str>,
        mode: InstallModeArg,
        enable: bool,
        it: &RunItem,
        ctx: &RunCtx,
    ) -> Result<(InstallResult, Vec<String>), Step> {
        self.install_archive_auto(archive, name, &it.plan.name, mode, enable, Some(ctx.rt))
            .map_err(|(stop, text)| if stop { Step::Stop(text) } else { Step::Item(text) })
    }

    /// Installs one archive like the starter pack (simple plan, or FOMOD with the automatic
    /// choices for the game `rt`; without one a FOMOD needs the user) as `name` (`None`: a new
    /// free name from the archive, else `fallback`). Errors: (whether the whole run must stop,
    /// Russian text). Returns the install result and the FOMOD version picks.
    pub(crate) fn install_archive_auto(
        self: &Arc<Self>,
        archive: &Path,
        name: Option<&str>,
        fallback: &str,
        mode: InstallModeArg,
        enable: bool,
        rt: Option<GameRt>,
    ) -> Result<(InstallResult, Vec<String>), (bool, String)> {
        let item = |e: AppError| (false, e.0);
        let path = archive.display().to_string();
        let an = self.analyze_archive(&path).map_err(item)?;
        let target = match name {
            Some(n) => n.to_string(),
            None => {
                let mods = self
                    .with_session(|s| Ok(s.instance.paths.mods.clone()))
                    .map_err(|e| (true, e.0))?;
                let wanted = if an.analysis.suggested_name.trim().is_empty() {
                    fallback.to_string()
                } else {
                    an.analysis.suggested_name.clone()
                };
                free_name(&mods, &wanted)
            }
        };
        let mut req = InstallRequest {
            archive: path.clone(),
            name: target,
            mode,
            fomod_session: None,
            enable,
            section: None,
            version: None,
            // A batch of frameworks: no «Памятка» cards for the starter pack.
            card: Some(false),
            bain_packages: None,
        };
        let mut picks = Vec::new();
        if an.analysis.layout == Layout::Fomod {
            let mut next = self.fomod_start(&path).map_err(item)?;
            let mut steps = 0;
            let session = loop {
                match next {
                    FomodNext::Done { summary } => break summary.session,
                    FomodNext::Step { step } => {
                        steps += 1;
                        let choice = match (steps > 64, rt) {
                            (true, _) => Err("у установщика слишком много шагов".to_string()),
                            (false, Some(rt)) => auto_select(&step.step, rt),
                            (false, None) => Err("версия игры не определена".to_string()),
                        };
                        let choice = match choice {
                            Ok(c) => c,
                            Err(why) => {
                                let _ = self.fomod_cancel(&step.session);
                                return Err((false, format!("{MANUAL_CHOICE} ({why}).")));
                            }
                        };
                        picks.extend(choice.picks);
                        next = match self.fomod_next(&step.session, &choice.selections) {
                            Ok(n) => n,
                            Err(e) => {
                                let _ = self.fomod_cancel(&step.session);
                                return Err((false, format!("{MANUAL_CHOICE} ({}).", e.0)));
                            }
                        };
                    }
                }
            };
            req.fomod_session = Some(session.clone());
            let res = self.install_waiting(req);
            let _ = self.fomod_cancel(&session);
            return res.map(|r| (r, picks)).map_err(item);
        }
        self.install_waiting(req).map(|r| (r, picks)).map_err(item)
    }

    /// After Address Library: its `.bin` of this game version must be in the mod. Returns a
    /// Russian warning when it is not.
    fn check_address_library(self: &Arc<Self>, mod_name: &str, ctx: &RunCtx) -> Option<String> {
        let bin = address_library_bin(ctx.game_version.as_deref(), ctx.rt_key)?;
        let dir = self
            .with_session(|s| Ok(s.instance.paths.mods.join(mod_name)))
            .ok()?;
        let rel = Path::new("SKSE").join("Plugins").join(&bin);
        (!dir.join(&rel).is_file()).then(|| {
            self.log(&format!("starter: {mod_name} has no {}", rel.display()));
            format!(
                "Внимание: в моде нет SKSE\\Plugins\\{bin} для этой версии игры — SKSE-плагины \
                 не запустятся; проверьте, тот ли файл Address Library скачан"
            )
        })
    }

    /// Moves loose game-folder files at the top of the mod into `Root\` and checks the files
    /// the pack expects there. Returns a Russian note, if any.
    fn check_root_files(
        self: &Arc<Self>,
        mod_name: &str,
        root_files: &[String],
        ctx: &RunCtx,
    ) -> Option<String> {
        let dir = self
            .with_session(|s| Ok(s.instance.paths.mods.join(mod_name)))
            .ok()?;
        let mut moved = Vec::new();
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !e.file_type().is_ok_and(|t| t.is_file()) || !is_root_file(&name) {
                continue;
            }
            let root = dir.join("Root");
            if root.join(&name).exists() || std::fs::create_dir_all(&root).is_err() {
                continue;
            }
            if std::fs::rename(e.path(), root.join(&name)).is_ok() {
                moved.push(name);
            }
        }
        if !moved.is_empty() {
            self.log(&format!("starter: moved to {mod_name}\\Root: {moved:?}"));
            let _ = self.with_session_mut(|s| {
                s.quick.insert(
                    fold_case(mod_name).into_owned(),
                    crate::install::quick_info(&dir),
                );
                s.generation += 1;
                Ok(())
            });
            self.events.mods_changed();
            self.request_rebuild();
        }
        let expected: Vec<String> = root_files
            .iter()
            .filter_map(|r| {
                if r.contains("<runtime>") {
                    skse_dll(ctx.game_version.as_deref())
                } else {
                    Some(r.clone())
                }
            })
            .collect();
        let missing: Vec<&String> = expected
            .iter()
            .filter(|n| !dir.join("Root").join(n).is_file())
            .collect();
        let mut note = Vec::new();
        if !moved.is_empty() {
            note.push(format!(
                "Файлы для папки игры перенесены в Root: {}",
                moved.join(", ")
            ));
        }
        if !missing.is_empty() {
            let names: Vec<&str> = missing.iter().map(|s| s.as_str()).collect();
            note.push(format!(
                "Внимание: в папке Root мода нет {} — проверьте архив",
                names.join(", ")
            ));
        }
        (!note.is_empty()).then(|| note.join(". "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan_item(id: &str, state: &'static str, requires: &[&str]) -> StarterPlanItem {
        StarterPlanItem {
            id: id.into(),
            name: id.to_uppercase(),
            tier: "recommended",
            state,
            installed_as: None,
            reason: String::new(),
            file: None,
            fomod: false,
            root_files: false,
            requires: requires.iter().map(|r| r.to_string()).collect(),
            selected: false,
            disabled: false,
        }
    }

    #[test]
    fn the_closure_adds_only_dependencies_to_install() {
        let items = [
            plan_item("a", "install", &["b", "upd", "have", "unv", "gone", "nope"]),
            plan_item("b", "install", &["a"]),
            plan_item("upd", "update", &["c"]),
            plan_item("have", "installed", &["c"]),
            plan_item("unv", "unverified", &["c"]),
            plan_item("gone", "unavailable", &[]),
            plan_item("c", "install", &[]),
            plan_item("f", "install", &["a"]),
        ];
        let ids = |flags: Vec<bool>| -> Vec<&str> {
            items
                .iter()
                .zip(flags)
                .filter(|(_, f)| *f)
                .map(|(i, _)| i.id.as_str())
                .collect()
        };
        // Install dependencies are added (a cycle is fine); update / installed / unverified /
        // unavailable ones are not, nor their own dependencies.
        assert_eq!(ids(run_closure(&items, &[0])), ["a", "b"]);
        assert_eq!(ids(run_closure(&items, &[7])), ["a", "b", "f"]);
        // An outdated (or unverified) item the user ticks brings its install dependencies.
        assert_eq!(ids(run_closure(&items, &[2])), ["upd", "c"]);
        assert_eq!(ids(run_closure(&items, &[4, 2])), ["upd", "unv", "c"]);
        assert!(ids(run_closure(&items, &[])).is_empty());
    }

    #[test]
    fn a_skipped_update_does_not_skip_its_dependants() {
        // new (fails) <- upd (update: its old version stays) <- dep (install).
        let items = [
            plan_item("new", "install", &[]),
            plan_item("upd", "update", &["new"]),
            plan_item("dep", "install", &["upd"]),
            plan_item("dep2", "install", &["new"]),
        ];
        let mut missing = NotInBuild::default();
        assert_eq!(missing.lacking(&items[0]), None);
        missing.not_installed(&items[0]); // the new item failed
        // The update is skipped (its dependency is missing)…
        assert_eq!(missing.lacking(&items[1]).as_deref(), Some("NEW"));
        missing.not_installed(&items[1]);
        // …but its old version is still in the build: its dependant goes on.
        assert_eq!(missing.lacking(&items[2]), None);
        // What needs the missing new item is skipped, and so is a chain of new items.
        assert_eq!(missing.lacking(&items[3]).as_deref(), Some("NEW"));
        missing.not_installed(&items[3]);
        assert_eq!(
            missing.lacking(&plan_item("dep3", "install", &["dep2"])).as_deref(),
            Some("DEP2")
        );
        // A failed update does not count as missing either.
        let mut m2 = NotInBuild::default();
        m2.not_installed(&items[1]);
        assert_eq!(m2.lacking(&items[2]), None);
    }

    #[test]
    fn progress_spans_and_file_pages() {
        let info = |ids: &[i64], sizes: Option<Vec<u64>>| ItemInfo {
            file_ids: ids.to_vec(),
            sizes,
            ..ItemInfo::default()
        };
        assert_eq!(progress_span(&info(&[1], None), 0), (0.0, 1.0));
        let two = info(&[1, 2], Some(vec![300, 100]));
        assert_eq!(progress_span(&two, 0), (0.0, 0.75));
        assert_eq!(progress_span(&two, 1), (0.75, 0.25));
        let unknown = info(&[1, 2], None);
        assert_eq!(progress_span(&unknown, 1), (0.5, 0.5));
        assert_eq!(
            file_page_url(266, 733846, true),
            "https://www.nexusmods.com/skyrimspecialedition/mods/266?tab=files&file_id=733846&category=archived"
        );
        assert_eq!(
            file_page_url(59818, 825684, false),
            "https://www.nexusmods.com/skyrimspecialedition/mods/59818?tab=files&file_id=825684"
        );
    }
}
