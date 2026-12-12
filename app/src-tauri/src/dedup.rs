//! «Склад без дублей» (design: `docs\notes\dedup-store-design.md`): identical files of different
//! mods stored once through NTFS hard links, with the engine in `crates\doryx-dedup`.
//!
//! - `getDedupStatus` / event `dedup`; `scanDuplicates` (read-only, background, paused while
//!   the game, MO2 or a program runs) / `cancelDedupScan`; `getDedupPlan` / `getDedupGroup`
//!   (from the last scan, no file touched);
//! - `applyDedup` / `splitLinks` / `resolveDedupChange`: change mod folders, journalled, refused
//!   while the game, MO2 or a program runs, during a launch, a restore or a regen recovery;
//! - `checkLinks` after every run DXMod started, at every open, and on demand;
//! - recovery of an interrupted apply/split at open: until done, edits and launches wait
//!   (preflight `dedup-recovery`).
//!
//! Store: `<instance>\dxmod\dedup\` (`index.bin`, `scan.json`, `links.json`, `journal.jsonl`,
//! `changes.json`, `settings.json`).

pub mod model;
pub mod plan;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{Executable as CoreExecutable, Instance};
use doryx_dedup::check::{self, CheckOptions};
use doryx_dedup::fsops;
use doryx_dedup::links::{ChangeRec, ChangesFile, LinkSet, LinksFile, Via};
use doryx_dedup::ops::{self, ApplyGroup, ApplyOptions, OpControl, OpError, OpReport, SplitTarget, Step, Want};
use doryx_dedup::policy::{self, Kind, Reason};
use doryx_dedup::scan::{self, ScanControl, ScanError, ScanInput, ScanResult};
use doryx_dedup::store::{self, Store};

use self::model::*;
use self::plan::{Built, ModFacts, View};
use crate::api::{TaskOutcome, TimelineEventKind};
use crate::error::{AppError, AppResult};
use crate::preflight::{Check, category, item};
use crate::recovery::instance_data_dir;
use crate::state::{Core, lock};

/// Event name (`DedupStatus`).
pub const EV_DEDUP: &str = "dedup";
const TASK_SCAN: &str = "dedup-scan";
const TASK_OP: &str = "dedup-op";
const TASK_NOTICE: &str = "dedup-notice";
/// Preflight ids.
pub const ID_RECOVERY: &str = "dedup-recovery";
pub const ID_CHANGED: &str = "dedup-changed";
/// `DedupPlan.top` and `DedupPlan.byMod` sizes; members per group in lists.
const TOP: usize = 200;
const MEMBERS_CAP: usize = 50;

/// Programs that rewrite files «in place» (design note §3.1), by exe file name (folded), with
/// the kinds they may rewrite.
const IN_PLACE_WRITERS: [(&str, &str, &[Kind]); 10] = [
    ("outfitstudio x64.exe", "Outfit Studio", &[Kind::Meshes, Kind::Bodyslide]),
    ("outfitstudio.exe", "Outfit Studio", &[Kind::Meshes, Kind::Bodyslide]),
    ("bodyslide x64.exe", "BodySlide", &[Kind::Bodyslide]),
    ("bodyslide.exe", "BodySlide", &[Kind::Bodyslide]),
    ("cathedral assets optimizer.exe", "Cathedral Assets Optimizer", &[Kind::Textures, Kind::Meshes, Kind::Animations, Kind::Sounds]),
    ("cao.exe", "Cathedral Assets Optimizer", &[Kind::Textures, Kind::Meshes, Kind::Animations, Kind::Sounds]),
    ("texconv.exe", "texconv", &[Kind::Textures]),
    ("creationkit.exe", "Creation Kit", &[Kind::Textures, Kind::Meshes]),
    ("sse nif optimizer.exe", "SSE NIF Optimizer", &[Kind::Meshes]),
    ("nifoptimizer.exe", "SSE NIF Optimizer", &[Kind::Meshes]),
];

/// Runtime state of the store.
#[derive(Default)]
pub struct DedupRuntime {
    pub(crate) st: Mutex<RtState>,
    pub(crate) cancel_scan: AtomicBool,
    pub(crate) cancel_op: AtomicBool,
    pub(crate) hooks: Mutex<Hooks>,
}

#[derive(Default)]
pub(crate) struct RtState {
    /// The store folder the cached data below belongs to.
    pub dir: Option<PathBuf>,
    /// `applying` | `splitting` | `checking` | `recovering`.
    pub busy: Option<&'static str>,
    pub scanning: bool,
    pub scan: Option<DedupScan>,
    pub result: Option<Arc<ScanResult>>,
    pub links: Option<Arc<LinksFile>>,
    /// What the default plan frees (status).
    pub available: Option<u64>,
    /// Why an interrupted operation is not recovered yet (Russian).
    pub recovery: Option<String>,
    pub last_check_ms: Option<i64>,
    /// `getDedupChanges` archive answers, by `<set>@<mtime after>`.
    pub restorable: HashMap<String, Vec<Restorable>>,
}

/// Test hooks.
#[derive(Default)]
pub(crate) struct Hooks {
    pub crash: Option<Arc<dyn Fn(Step) -> bool + Send + Sync>>,
    pub threads: Option<usize>,
}

/// Folded relative path → (size, shared mtime ns, own mtime ns, own ctime ns).
pub type LinkedStamps = HashMap<String, (u64, u64, u64, u64)>;

/// Original stamps of linked names for the preflight walk (regen inputs): a link gives a name
/// the keeper's times; the content is the same, so the original times stand.
#[derive(Debug, Default)]
pub struct StampFix {
    /// Folded mod folder path → its linked names.
    by_mod: HashMap<String, LinkedStamps>,
}

impl StampFix {
    pub fn for_origin(&self, dir: &Path) -> Option<&LinkedStamps> {
        if self.by_mod.is_empty() {
            return None;
        }
        self.by_mod.get(fold_case(&dir.to_string_lossy()).as_ref())
    }

    /// The stamps to use for a file of a linked name (`folded` relative path).
    pub fn fix(map: Option<&LinkedStamps>, folded: &str, size: u64, mtime: u64, ctime: u64) -> (u64, u64) {
        match map.and_then(|m| m.get(folded)) {
            Some(&(sz, shared, own_m, own_c)) if sz == size && shared == mtime => (own_m, own_c),
            _ => (mtime, ctime),
        }
    }
}

/// FILETIME (100 ns since 1601) → ns since 1970.
fn ft_ns(ft: u64) -> u64 {
    ft.saturating_sub(116_444_736_000_000_000).saturating_mul(100)
}

fn ft_iso(ft: u64) -> Option<String> {
    let ns = ft_ns(ft);
    (ns > 0).then(|| crate::regen::eval::iso(ns))
}

fn ms_iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|t| t.with_timezone(&chrono::Local).to_rfc3339_opts(chrono::SecondsFormat::Secs, false))
        .unwrap_or_default()
}

/// `20,2 ГБ`.
pub fn gb(bytes: u64) -> String {
    ops::gb(bytes)
}

fn files_word(n: u64) -> &'static str {
    crate::ru::plural(n as usize, ["файл", "файла", "файлов"])
}

/// What a command works on.
#[derive(Clone)]
struct Ctx {
    inst: Arc<Instance>,
    store: Store,
    mods_dir: PathBuf,
}

/// The store folder of an instance.
pub fn store_of(inst: &Instance) -> Store {
    Store::new(instance_data_dir(inst).join("dedup"))
}

fn op_err(e: OpError) -> AppError {
    AppError::new(e.to_string())
}

impl Core {
    fn dedup_ctx(&self) -> AppResult<Ctx> {
        self.with_session(|s| {
            Ok(Ctx { inst: s.instance.clone(), store: store_of(&s.instance), mods_dir: s.instance.paths.mods.clone() })
        })
    }

    /// The runtime state for `ctx` (cleared when another instance is open).
    fn dedup_rt(&self, ctx: &Ctx) -> std::sync::MutexGuard<'_, RtState> {
        let mut st = lock(&self.dedup.st);
        if st.dir.as_deref() != Some(ctx.store.dir.as_path()) {
            let busy = st.busy;
            *st = RtState { dir: Some(ctx.store.dir.clone()), busy, ..RtState::default() };
        }
        st
    }

    fn dedup_settings(&self, ctx: &Ctx) -> DedupSettings {
        ctx.store.read_json(store::SETTINGS).unwrap_or_default()
    }

    fn dedup_links(&self, ctx: &Ctx) -> Arc<LinksFile> {
        if let Some(l) = self.dedup_rt(ctx).links.clone() {
            return l;
        }
        let l = Arc::new(LinksFile::load(&ctx.store));
        self.dedup_rt(ctx).links = Some(l.clone());
        l
    }

    fn dedup_links_changed(&self, ctx: &Ctx) {
        self.dedup_rt(ctx).links = None;
    }

    fn dedup_result(&self, ctx: &Ctx) -> Option<Arc<ScanResult>> {
        if let Some(r) = self.dedup_rt(ctx).result.clone() {
            return Some(r);
        }
        let r = Arc::new(scan::load_last(&ctx.store)?);
        self.dedup_rt(ctx).result = Some(r.clone());
        Some(r)
    }

    /// Why files of mods may not be changed now (Russian), `None` when they may.
    fn dedup_refusal(&self, inst: &Instance) -> Option<String> {
        self.dedup_refusal_with(inst, true, false)
    }

    /// `root`: a Root deployment not cleared yet counts too (the recovery of an interrupted
    /// apply/split does not need that: `Root\` folders are never linked).
    /// `own_hold`: the recovery asks — its own hold does not count (it stays set meanwhile, so no
    /// edit or launch slips in).
    fn dedup_refusal_with(&self, inst: &Instance, root: bool, own_hold: bool) -> Option<String> {
        if !own_hold && let Some(r) = lock(&self.dedup.st).recovery.clone() {
            return Some(r);
        }
        if self.timeline.restoring() || self.timeline_hold().is_some() {
            return Some("Идёт откат сборки «Машиной времени» или он ждёт завершения: склад подождёт.".into());
        }
        if let Some(r) = lock(&self.regen.recovery).clone() {
            return Some(format!("Сначала нужно довести прерванную пересборку: {r}"));
        }
        if let Err(e) = self.archives_writes_allowed() {
            return Some(e.0);
        }
        if crate::regen::flow::game_running(inst) || self.events.game().is_busy() {
            let tool = lock(&self.tools.running)
                .clone()
                .and_then(|id| crate::tools::registry::Registry::embedded().get(&id).map(|s| s.name.clone()));
            return Some(match tool {
                Some(t) => format!("Сначала закройте {t} — DXMod не трогает файлы модов, пока программы открыты."),
                None => "Сначала закройте игру — DXMod не трогает файлы модов, пока они открыты.".into(),
            });
        }
        if inst.mo2_running().unwrap_or(true) {
            return Some("Сначала закройте Mod Organizer 2 — DXMod не трогает файлы модов, пока он открыт.".into());
        }
        if let Some(t) = running_tool_process(&self.procs) {
            return Some(format!("Сначала закройте {t} — DXMod не трогает файлы модов, пока программы открыты."));
        }
        if root && !crate::recovery::stale_deployers(&self.paths.data_dir, inst).is_empty() {
            return Some("Файлы Root прошлого запуска ещё не убраны из папки игры: склад подождёт их уборки.".into());
        }
        None
    }

    /// Marks an operation running unless a launch is active (atomic with `begin_launch`).
    fn dedup_begin(&self, op: &'static str, inst: &Instance) -> AppResult<()> {
        self.dedup_mark_busy(op)?;
        if let Some(r) = self.dedup_refusal(inst) {
            lock(&self.dedup.st).busy = None;
            return Err(AppError::new(r));
        }
        Ok(())
    }

    fn dedup_end(&self) {
        lock(&self.dedup.st).busy = None;
    }

    /// Edits and launches wait while the store works or an interrupted operation is pending.
    pub(crate) fn dedup_writes_allowed(&self) -> AppResult<()> {
        let st = lock(&self.dedup.st);
        if let Some(op) = st.busy
            && op != "checking"
        {
            return Err(AppError::new(match op {
                "recovering" => "DXMod доводит прерванную работу со складом. Подождите несколько секунд.",
                _ => "Идёт работа со складом (связывание или разделение файлов). Дождитесь её окончания.",
            }));
        }
        if let Some(r) = st.recovery.clone() {
            return Err(AppError::new(r));
        }
        Ok(())
    }

    // ------------------------------------------------------------------------------- status

    fn dedup_status_of(&self, ctx: Option<&Ctx>) -> DedupStatus {
        let empty = DedupStatus {
            state: "idle",
            blocked_reason: None,
            linked_groups: 0,
            linked_files: 0,
            saved_bytes: 0,
            available_bytes: None,
            changes: 0,
            protect: true,
            last_scan_at: None,
            last_check_at: None,
            journal_pending: false,
            scan: None,
            kept_bytes: 0,
        };
        let Some(ctx) = ctx else { return empty };
        let links = self.dedup_links(ctx);
        let settings = self.dedup_settings(ctx);
        let changes = ChangesFile::load(&ctx.store).changes.len() as u64;
        let pending = ops::pending(&ctx.store);
        let (busy, scanning, scanst, available, recovery, last_check) = {
            let st = self.dedup_rt(ctx);
            (st.busy, st.scanning, st.scan.clone(), st.available, st.recovery.clone(), st.last_check_ms)
        };
        let last_scan = ctx.store.read_json::<scan::ScanSummary>(store::SCAN);
        let available = available.or_else(|| {
            last_scan.as_ref().and_then(|_| {
                let a = self.dedup_available(ctx);
                self.dedup_rt(ctx).available = a;
                a
            })
        });
        let blocked = recovery.clone().or_else(|| if busy.is_none() && !scanning { self.dedup_refusal(&ctx.inst) } else { None });
        let state = match busy {
            Some(b) => b,
            None if scanning => "scanning",
            None if pending || recovery.is_some() => "blocked",
            None if blocked.is_some() => "blocked",
            None => "idle",
        };
        let last_check = last_check.or_else(|| links.sets.iter().filter_map(|s| s.checked_ms).max());
        DedupStatus {
            state,
            blocked_reason: blocked,
            linked_groups: links.groups(),
            linked_files: links.linked_files(),
            saved_bytes: links.saved(),
            available_bytes: available,
            changes,
            protect: settings.protect,
            last_scan_at: last_scan.as_ref().map(|s| ms_iso(s.finished_ms)),
            last_check_at: last_check.map(ms_iso),
            journal_pending: pending,
            kept_bytes: self.dedup_kept(ctx, false),
            scan: scanst.or_else(|| {
                last_scan.map(|s| DedupScan {
                    state: "ready",
                    started_at: Some(ms_iso(s.started_ms)),
                    finished_at: Some(ms_iso(s.finished_ms)),
                    progress: Some(1.0),
                    files_seen: s.files_seen,
                    files_hashed: s.files_hashed,
                    bytes_read: s.bytes_read,
                    duration_ms: Some(s.duration_ms),
                    message: None,
                })
            }),
        }
    }

    /// `getDedupStatus` (a held recovery is tried again first).
    pub fn get_dedup_status(&self) -> AppResult<DedupStatus> {
        self.wait_ready();
        self.dedup_retry_recovery();
        let ctx = self.dedup_ctx().ok();
        Ok(self.dedup_status_of(ctx.as_ref()))
    }

    /// Tries a held recovery again (the build may be free now).
    pub(crate) fn dedup_retry_recovery(&self) {
        let held = lock(&self.dedup.st).recovery.is_some();
        if held && let Ok(ctx) = self.dedup_ctx() {
            self.dedup_recover_if_needed(&ctx);
        }
    }

    /// Sends `dedup`.
    pub(crate) fn emit_dedup(&self) {
        let ctx = self.dedup_ctx().ok();
        let s = self.dedup_status_of(ctx.as_ref());
        self.events.emit(EV_DEDUP, serde_json::to_value(&s).unwrap_or_default());
    }

    // --------------------------------------------------------------------------------- scan

    /// `scanDuplicates`: starts (or joins) the background scan.
    pub fn scan_duplicates(self: &Arc<Self>) -> AppResult<DedupScan> {
        self.wait_ready();
        let ctx = self.dedup_ctx()?;
        {
            let mut st = self.dedup_rt(&ctx);
            if st.scanning {
                return Ok(st.scan.clone().unwrap_or_default());
            }
            if let Some(b) = st.busy.filter(|b| *b != "checking") {
                return Err(AppError::new(format!("Склад сейчас занят ({}): поиск начнётся после.", busy_label(b))));
            }
            st.scanning = true;
            st.scan = Some(DedupScan { state: "scanning", started_at: Some(ms_iso(scan::now_ms())), progress: Some(0.0), ..DedupScan::default() });
        }
        self.dedup.cancel_scan.store(false, Ordering::SeqCst);
        let settings = self.dedup_settings(&ctx);
        let input = ScanInput {
            mods_dir: ctx.mods_dir.clone(),
            overwrite: Some(ctx.inst.paths.overwrite.clone()),
            generators: generators_of(&ctx.inst),
            kinds: settings.kinds.iter().copied().collect(),
            min: settings.min_size_bytes.clamp(policy::MIN_FLOOR, policy::MAX_MIN),
            threads: lock(&self.dedup.hooks).threads.unwrap_or_else(|| std::thread::available_parallelism().map_or(8, |n| n.get())),
            background: true,
        };
        let core = self.clone();
        let snapshot = self.dedup_rt(&ctx).scan.clone().unwrap_or_default();
        self.emit_dedup();
        std::thread::Builder::new()
            .name("dxmod-dedup-scan".into())
            .spawn(move || core.dedup_scan_run(ctx, input))
            .map_err(|e| AppError::new(format!("Не удалось запустить поиск: {e}")))?;
        Ok(snapshot)
    }

    fn dedup_scan_run(self: Arc<Self>, ctx: Ctx, input: ScanInput) {
        let task = self.events.task_with_outcome(TASK_SCAN, "Склад: ищу одинаковые файлы", TaskOutcome::Failed).cancelled_by(&self.dedup.cancel_scan);
        let t0 = Instant::now();
        let inst = ctx.inst.clone();
        let pause = || -> Option<String> {
            if crate::regen::flow::game_running(&inst) || self.events.game().is_busy() {
                Some("Игра или программа запущена — поиск продолжится после неё.".into())
            } else if inst.mo2_running().unwrap_or(false) {
                Some("Открыт Mod Organizer 2 — поиск продолжится, когда он закроется.".into())
            } else {
                None
            }
        };
        let progress = |p: &scan::ScanProgress| {
            let detail = match &p.paused {
                Some(w) => w.clone(),
                None => format!(
                    "{}: {} {} · прочитано {}",
                    match p.phase {
                        "walk" => "обзор папок",
                        "stat" => "отметки файлов",
                        "partial" => "начало и конец файлов",
                        "full" => "сверка целиком",
                        _ => "сохранение",
                    },
                    p.files_seen,
                    files_word(p.files_seen),
                    gb(p.bytes_read)
                ),
            };
            task.progress(Some(phase_fraction(p.phase, p.fraction)), Some(detail));
            {
                let mut st = self.dedup_rt(&ctx);
                if let Some(s) = st.scan.as_mut() {
                    s.state = if p.paused.is_some() { "paused" } else { "scanning" };
                    s.progress = Some(phase_fraction(p.phase, p.fraction));
                    s.files_seen = p.files_seen;
                    s.files_hashed = p.files_hashed;
                    s.bytes_read = p.bytes_read;
                    s.message = p.paused.clone();
                }
            }
            self.emit_dedup();
        };
        let ctl = ScanControl { cancel: &self.dedup.cancel_scan, pause: &pause, progress: &progress };
        let r = scan::scan(&input, &ctx.store, &ctl);
        let mut st = self.dedup_rt(&ctx);
        st.scanning = false;
        let started = st.scan.as_ref().and_then(|s| s.started_at.clone());
        match r {
            Ok(res) => {
                let s = &res.summary;
                self.log(&format!(
                    "dedup: scan done in {} ms ({:?}): {} eligible, {} hashed, {} read",
                    s.duration_ms, s.phases_ms, s.files_seen, s.files_hashed, gb(s.bytes_read)
                ));
                st.scan = Some(DedupScan {
                    state: "ready",
                    started_at: started,
                    finished_at: Some(ms_iso(s.finished_ms)),
                    progress: Some(1.0),
                    files_seen: s.files_seen,
                    files_hashed: s.files_hashed,
                    bytes_read: s.bytes_read,
                    duration_ms: Some(s.duration_ms),
                    message: None,
                });
                st.result = Some(Arc::new(res));
                st.available = None;
                drop(st);
                let a = self.dedup_available(&ctx);
                self.dedup_rt(&ctx).available = a;
                task.set_outcome(Some(TaskOutcome::Done));
                task.set_final_detail(Some(match a {
                    Some(b) if b > 0 => format!("Можно освободить {}", gb(b)),
                    _ => "Одинаковых файлов, которые можно связать, нет".into(),
                }));
            }
            Err(e) => {
                let cancelled = e == ScanError::Cancelled;
                self.log(&format!("dedup: scan {}: {e}", if cancelled { "cancelled" } else { "failed" }));
                st.scan = Some(DedupScan {
                    state: if cancelled { "idle" } else { "error" },
                    started_at: started,
                    finished_at: Some(ms_iso(scan::now_ms())),
                    progress: None,
                    duration_ms: Some(t0.elapsed().as_millis() as u64),
                    message: Some(e.to_string()),
                    ..st.scan.clone().unwrap_or_default()
                });
                drop(st);
                task.set_final_detail(Some(e.to_string()));
            }
        }
        drop(task);
        self.emit_dedup();
    }

    /// `cancelDedupScan`.
    pub fn cancel_dedup_scan(&self) -> AppResult<()> {
        self.dedup.cancel_scan.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Blocks until no scan runs (tests).
    pub fn wait_dedup_scan(&self, timeout: std::time::Duration) -> bool {
        let t = Instant::now();
        while lock(&self.dedup.st).scanning {
            if t.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        true
    }

    // --------------------------------------------------------------------------------- plan

    fn dedup_view(&self) -> (HashMap<String, ModFacts>, Option<Arc<doryx_core::ConflictIndex>>, Vec<doryx_core::Origin>) {
        self.with_session(|s| {
            let mods = s
                .profile
                .mods
                .iter()
                .map(|m| (fold_case(&m.name).into_owned(), ModFacts { id: s.ids.get(&m.name), enabled: m.enabled, priority: m.priority }))
                .collect();
            let idx = s.index.clone();
            let origins = idx.as_ref().map(|i| i.origins().to_vec()).unwrap_or_default();
            Ok((mods, idx, origins))
        })
        .unwrap_or_default()
    }

    /// Every group the last scan knows, as the open profile sees it.
    fn dedup_groups(&self, ctx: &Ctx, res: &ScanResult, include_disabled: bool) -> Vec<Built> {
        let links = self.dedup_links(ctx);
        let (mods, idx, origins) = self.dedup_view();
        let winner = |folded: &str| -> Option<String> {
            let i = idx.as_ref()?;
            let o = i.winner(folded)?;
            let o = origins.get(o as usize)?;
            (o.kind == doryx_core::OriginKind::Mod).then(|| fold_case(&o.name).into_owned())
        };
        let view = View { mods: &mods, winner: &winner };
        plan::build(res, &links, &view, include_disabled)
    }

    /// What the default plan frees.
    fn dedup_available(&self, ctx: &Ctx) -> Option<u64> {
        let res = self.dedup_result(ctx)?;
        let o = plan::options(&DedupPlanOptions::default(), &self.dedup_settings(ctx));
        let all = self.dedup_groups(ctx, &res, true);
        Some(plan::select(&all, &o).iter().map(|g| g.saving).sum())
    }

    /// `getDedupPlan`.
    pub fn get_dedup_plan(&self, opts: DedupPlanOptions) -> AppResult<DedupPlan> {
        self.wait_ready();
        let ctx = self.dedup_ctx()?;
        let res = self.dedup_result(&ctx).ok_or_else(never_scanned)?;
        let settings = self.dedup_settings(&ctx);
        let o = plan::options(&opts, &settings);
        let all = self.dedup_groups(&ctx, &res, o.include_disabled_mods);
        let sel = plan::select(&all, &o);
        let links = self.dedup_links(&ctx);
        let s = &res.summary;
        let mut warnings = Vec::new();
        if o.min_size_bytes < s.min {
            warnings.push(format!(
                "Поиск был с порогом {}: файлы меньше него не искались — для порога {} нажмите «Найти одинаковые» ещё раз.",
                size_text(s.min),
                size_text(o.min_size_bytes)
            ));
        }
        let missing: Vec<&str> = o.kinds.iter().filter(|k| !s.kinds.contains(k)).map(|k| k.label()).collect();
        if !missing.is_empty() {
            warnings.push(format!("В поиске не было: {} — включите их и запустите поиск ещё раз.", missing.join(", ")));
        }
        let other_volume = sel.iter().filter(|g| g.skipped.iter().any(|(_, r)| *r == Reason::OtherVolume)).count();
        if other_volume > 0 {
            warnings.push(format!(
                "{} с копиями на другом диске: такие копии не связываются.",
                crate::ru::count(other_volume, ["группа", "группы", "групп"])
            ));
        }
        if !s.errors.is_empty() {
            warnings.push(format!(
                "При поиске не прочитано файлов или папок: {} (подробности в dxmod.log).",
                s.errors.len()
            ));
        }
        let changes = ChangesFile::load(&ctx.store).changes.len();
        if changes > 0 {
            warnings.push(format!("{changes} связанных файлов изменились «на месте» — решите, что с ними делать, на вкладке «Изменения»."));
        }
        let saving: u64 = sel.iter().map(|g| g.saving).sum();
        let files: u64 = sel.iter().filter(|g| g.saving > 0).map(|g| g.physical as u64).sum();
        let groups = sel.iter().filter(|g| g.saving > 0).count() as u64;
        let same: u64 = sel.iter().map(|g| g.same_path_bytes).sum();
        let one: u64 = sel.iter().map(|g| g.inside_one_mod_bytes).sum();
        let mut by_kind: HashMap<Kind, ByKind> = HashMap::new();
        let mut by_mod: HashMap<String, ByMod> = HashMap::new();
        for g in sel.iter().filter(|g| g.saving > 0) {
            let k = by_kind.entry(g.kind).or_insert(ByKind { kind: g.kind, groups: 0, files: 0, saving_bytes: 0 });
            k.groups += 1;
            k.files += g.physical as u64;
            k.saving_bytes += g.saving;
            let live: Vec<&plan::BName> = g.eligible().map(|(_, n)| n).collect();
            let share = g.saving / live.len().max(1) as u64;
            for n in live {
                let m = by_mod
                    .entry(fold_case(&n.mod_name).into_owned())
                    .or_insert(ByMod { mod_id: n.mod_id, mod_name: n.mod_name.clone(), files: 0, saving_bytes: 0 });
                m.files += 1;
                m.saving_bytes += share;
            }
        }
        let mut by_kind: Vec<ByKind> = by_kind.into_values().collect();
        by_kind.sort_by_key(|k| std::cmp::Reverse(k.saving_bytes));
        let mut by_mod: Vec<ByMod> = by_mod.into_values().collect();
        by_mod.sort_by(|a, b| b.saving_bytes.cmp(&a.saving_bytes).then(a.mod_name.cmp(&b.mod_name)));
        by_mod.truncate(TOP);
        // What the policy keeps out: the scan's rules, plus the files under the plan's threshold.
        let mut left: HashMap<Reason, (u64, u64)> = s.left_out.iter().map(|l| (l.reason, (l.files, l.bytes))).collect();
        let below = s.sizes.partition_point(|&x| x < o.min_size_bytes);
        if below > 0 {
            let e = left.entry(Reason::Small).or_default();
            e.0 += below as u64;
            e.1 += s.sizes[..below].iter().sum::<u64>();
        }
        let mut left_out: Vec<LeftOutRow> = left.into_iter().map(|(reason, (files, bytes))| LeftOutRow { reason, files, bytes }).collect();
        left_out.sort_by_key(|l| std::cmp::Reverse(l.bytes));
        let mut top: Vec<&Built> = sel.iter().copied().filter(|g| g.saving > 0).collect();
        top.sort_by(|a, b| b.saving.cmp(&a.saving).then(a.id.cmp(&b.id)));
        top.truncate(TOP);
        if top.len() < TOP {
            let mut rest: Vec<&Built> = sel.iter().copied().filter(|g| g.saving == 0).collect();
            rest.sort_by(|a, b| b.size.cmp(&a.size).then(a.id.cmp(&b.id)));
            top.extend(rest.into_iter().take(TOP - top.len()));
        }
        Ok(DedupPlan {
            scanned_at: ms_iso(s.finished_ms),
            options: o,
            groups,
            files,
            saving_bytes: saving,
            already_linked_bytes: links.saved(),
            same_path_bytes: same,
            different_path_bytes: saving.saturating_sub(same),
            inside_one_mod_bytes: one,
            by_kind,
            by_mod,
            left_out,
            top: top.iter().map(|g| g.to_api(MEMBERS_CAP)).collect(),
            free_space_bytes: fsops::free_space(&ctx.mods_dir).unwrap_or(0),
            volume: fsops::volume_root(&ctx.mods_dir).unwrap_or_default(),
            warnings,
        })
    }

    /// `getDedupGroup`: every member.
    pub fn get_dedup_group(&self, id: &str) -> AppResult<DedupGroup> {
        self.wait_ready();
        let ctx = self.dedup_ctx()?;
        let res = self.dedup_result(&ctx).unwrap_or_default();
        self.dedup_groups(&ctx, &res, true)
            .into_iter()
            .find(|g| g.id == id)
            .map(|g| g.to_api(usize::MAX))
            .ok_or_else(|| AppError::new("Такой группы нет в последнем поиске: запустите поиск ещё раз."))
    }

    // -------------------------------------------------------------------------------- apply

    /// Tests: the simulated power cut.
    fn dedup_crash_hook(&self) -> Option<Arc<dyn Fn(Step) -> bool + Send + Sync>> {
        lock(&self.dedup.hooks).crash.clone()
    }

    /// The crash hook as a closure an [`OpControl`] can borrow.
    fn dedup_crash_fn(&self) -> Option<impl Fn(Step) -> bool + Sync + use<>> {
        self.dedup_crash_hook().map(|c| move |s: Step| c(s))
    }

    /// After an operation failed with an error (not a refusal): a journal it left is settled now,
    /// or, while that is refused, it holds edits and launches (`dedup-recovery`).
    fn dedup_settle_after_error(&self, ctx: &Ctx) {
        if ops::pending(&ctx.store) {
            self.dedup_recover_if_needed(ctx);
        }
    }

    /// `applyDedup`: the owner's click is the consent.
    pub fn apply_dedup(self: &Arc<Self>, target: DedupTarget, opts: DedupPlanOptions) -> AppResult<DedupResult> {
        self.wait_ready();
        let ctx = self.dedup_ctx()?;
        let t0 = Instant::now();
        if lock(&self.dedup.st).scanning {
            return Err(AppError::new("Идёт поиск одинаковых файлов: дождитесь его окончания."));
        }
        self.dedup_recover_if_needed(&ctx);
        let res = self.dedup_result(&ctx).ok_or_else(never_scanned)?;
        let fs = fsops::file_system(&ctx.mods_dir).unwrap_or_default();
        if !fs.eq_ignore_ascii_case("NTFS") {
            return Err(AppError::new(format!(
                "Папка модов на диске с файловой системой {fs}: жёсткие ссылки DXMod делает только на NTFS."
            )));
        }
        let settings = self.dedup_settings(&ctx);
        let o = plan::options(&opts, &settings);
        let all = self.dedup_groups(&ctx, &res, o.include_disabled_mods);
        let chosen: Vec<&Built> = match &target {
            DedupTarget::Word(w) if w == "all" => plan::select(&all, &o).into_iter().filter(|g| g.saving > 0).collect(),
            DedupTarget::Ids(ids) => all.iter().filter(|g| ids.contains(&g.id)).collect(),
            _ => return Err(AppError::new("Связать можно список групп или «all».")),
        };
        let jobs: Vec<ApplyGroup> = chosen.iter().filter_map(|g| apply_job(g)).collect();
        let total_files: usize = jobs.iter().map(|j| j.members.len()).sum();
        self.dedup_begin("applying", &ctx.inst)?;
        self.emit_dedup();
        let task = self.events.task_with_outcome(TASK_OP, "Склад: связываю одинаковые файлы", TaskOutcome::Failed).cancelled_by(&self.dedup.cancel_op);
        self.dedup.cancel_op.store(false, Ordering::SeqCst);
        let crash = self.dedup_crash_hook();
        let crash_fn = crash.as_ref().map(|c| move |s: Step| c(s));
        let progress = |f: f64, _: &str| task.progress(Some(f), Some(format!("{total_files} {} в {} группах", files_word(total_files as u64), jobs.len())));
        let ctl = OpControl {
            cancel: &self.dedup.cancel_op,
            progress: &progress,
            crash: crash_fn.as_ref().map(|c| c as &(dyn Fn(Step) -> bool + Sync)),
        };
        let r = ops::apply(&ctx.store, &ctx.mods_dir, &jobs, &ApplyOptions { protect: settings.protect, chunk: ops::CHUNK }, &ctl);
        self.dedup_links_changed(&ctx);
        self.dedup_end();
        let touched: HashSet<String> = jobs.iter().flat_map(|j| std::iter::once(j.keeper.path.clone()).chain(j.members.iter().map(|m| m.path.clone()))).collect();
        self.dedup_refresh(&ctx, &touched, true);
        let rep = match r {
            Ok(rep) => rep,
            Err(e) => {
                self.dedup_record("Склад: связывание прервано".into(), Some(e.to_string()));
                self.dedup_after_files_changed(&ctx);
                if e != OpError::Crashed {
                    self.dedup_settle_after_error(&ctx);
                }
                return Err(op_err(e));
            }
        };
        // Linked groups are no longer «split».
        if !rep.sets.is_empty() {
            let mut links = LinksFile::load(&ctx.store);
            let done: HashSet<&str> = rep.sets.iter().filter_map(|s| s.rsplit_once('#').map(|(g, _)| g)).collect();
            let before = links.split.len();
            links.split.retain(|g| !done.contains(g.as_str()));
            if links.split.len() != before {
                let _ = links.save(&ctx.store);
            }
        }
        let message = if rep.files > 0 {
            format!("Связано {} {}, освобождено {}.", rep.files, files_word(rep.files), gb(rep.bytes))
        } else {
            "Ничего не связано.".to_string()
        } + &skipped_text(&rep);
        if rep.files > 0 {
            self.dedup_record(
                format!("Склад: связано {} {}, освобождено {}", rep.files, files_word(rep.files), gb(rep.bytes)),
                Some(message.clone()),
            );
        }
        task.set_outcome(Some(if rep.interrupted { TaskOutcome::Cancelled } else { TaskOutcome::Done }));
        task.set_final_detail(Some(message.clone()));
        drop(task);
        self.dedup_after_files_changed(&ctx);
        Ok(self.dedup_result_of("apply", &rep, t0, message))
    }

    fn dedup_result_of(&self, op: &'static str, rep: &OpReport, t0: Instant, message: String) -> DedupResult {
        DedupResult {
            op,
            groups: rep.groups,
            files: rep.files,
            bytes: rep.bytes,
            skipped: rep
                .skipped
                .iter()
                .map(|s| {
                    let (m, p) = s.path.split_once('\\').unwrap_or((&s.path, ""));
                    ResultSkip { group_id: s.group.clone(), mod_name: m.to_string(), path: p.to_string(), reason: s.reason, detail: s.detail.clone() }
                })
                .collect(),
            interrupted: rep.interrupted,
            duration_ms: t0.elapsed().as_millis() as u64,
            message,
        }
    }

    /// A «Машина времени» event of kind `dedup` (mod files changed, the lists did not).
    fn dedup_record(&self, title: String, detail: Option<String>) {
        let rec = crate::timeline::Rec {
            title: Some(title),
            detail,
            always: true,
            ..crate::timeline::Rec::new(TimelineEventKind::Dedup)
        };
        self.timeline_record_now(rec);
    }

    /// The scan's records of `paths` read again (ids, stamps), so the plan and the next apply see
    /// the files as they are now; `content_kept`: their bytes are unchanged (else their hashes
    /// are dropped until the next scan).
    fn dedup_refresh(&self, ctx: &Ctx, paths: &HashSet<String>, content_kept: bool) {
        if paths.is_empty() {
            return;
        }
        let Some(old) = self.dedup_result(ctx) else { return };
        let folded: HashSet<String> = paths.iter().map(|p| fold_case(p).into_owned()).collect();
        let mut recs = old.recs.clone();
        let mut changed = false;
        for r in &mut recs {
            if !folded.contains(fold_case(&r.path).as_ref()) {
                continue;
            }
            match fsops::stat(&ctx.mods_dir.join(&r.path)) {
                Ok(s) => {
                    if !content_kept || s.size != r.size {
                        r.partial = None;
                        r.full = None;
                    }
                    r.size = s.size;
                    r.mtime = s.mtime;
                    r.ctime = s.ctime;
                    r.attrs = s.attrs;
                    r.nlink = s.nlink;
                    r.id = s.id;
                }
                Err(_) => {
                    r.partial = None;
                    r.full = None;
                }
            }
            changed = true;
        }
        if !changed {
            return;
        }
        let groups = scan::groups_of(&recs);
        if let Err(e) = doryx_dedup::index::save(&ctx.store.path(store::INDEX), &recs) {
            self.log(&format!("dedup: the scan cache was not updated: {e}"));
        }
        let res = ScanResult { summary: old.summary.clone(), recs, groups };
        let mut st = self.dedup_rt(ctx);
        st.result = Some(Arc::new(res));
        st.available = None;
    }

    /// The names of sets (current and as recorded before an operation).
    fn dedup_names_of(&self, ctx: &Ctx, sets: &[String], before: &LinksFile) -> HashSet<String> {
        let now = LinksFile::load(&ctx.store);
        let mut out = HashSet::new();
        for key in sets {
            for l in [&now, before] {
                if let Some(s) = l.get(key) {
                    out.extend(s.names.iter().map(|n| n.path.clone()));
                }
            }
        }
        out
    }

    /// After mod files changed: the stamps of the replaced names changed, so the conflict index
    /// and the scans see them again; the UI hears it.
    fn dedup_after_files_changed(&self, ctx: &Ctx) {
        self.dedup_links_changed(ctx);
        self.dedup_rt(ctx).available = None;
        let _ = self.with_session_mut(|s| {
            s.generation += 1;
            Ok(())
        });
        if let Some(core) = self.me.upgrade() {
            core.request_rebuild();
            core.preflight_list_changed();
        }
        self.events.mods_changed();
        self.emit_dedup();
    }

    // -------------------------------------------------------------------------------- split

    /// `splitLinks`.
    pub fn split_links(self: &Arc<Self>, target: DedupTarget) -> AppResult<DedupResult> {
        self.wait_ready();
        let ctx = self.dedup_ctx()?;
        self.dedup_recover_if_needed(&ctx);
        let links = LinksFile::load(&ctx.store);
        let mod_name = |id: u32| self.with_session(|s| Ok(s.ids.name(id).map(str::to_owned))).ok().flatten();
        let targets: Vec<SplitTarget> = match &target {
            DedupTarget::Word(w) if w == "all" => links.sets.iter().map(|s| whole(s, false)).collect(),
            DedupTarget::Ids(ids) => links.sets.iter().filter(|s| ids.contains(&s.group)).map(|s| whole(s, false)).collect(),
            DedupTarget::Mod { mod_id } => {
                let m = mod_name(*mod_id).ok_or_else(|| AppError::new("Мод не найден в списке."))?;
                links
                    .sets
                    .iter()
                    .filter_map(|s| {
                        let paths: Vec<String> = s.names.iter().filter(|n| eq_fold(n.mod_name(), &m)).map(|n| n.path.clone()).collect();
                        (!paths.is_empty()).then(|| SplitTarget { set: s.set.clone(), paths, current_times: false })
                    })
                    .collect()
            }
            DedupTarget::Word(_) => return Err(AppError::new("Разделить можно список групп, мод или «all».")),
        };
        let groups: Vec<String> = targets.iter().filter_map(|t| links.get(&t.set).map(|s| s.group.clone())).collect();
        let r = self.dedup_split_run(&ctx, &targets, "Склад: разделяю связи")?;
        if r.files > 0 && !matches!(target, DedupTarget::Mod { .. }) {
            let mut l = LinksFile::load(&ctx.store);
            for g in groups {
                if !l.split.contains(&g) && l.of_group(&g).next().is_none() {
                    l.split.push(g);
                }
            }
            let _ = l.save(&ctx.store);
            self.dedup_links_changed(&ctx);
        }
        Ok(r)
    }

    fn dedup_split_run(self: &Arc<Self>, ctx: &Ctx, targets: &[SplitTarget], title: &str) -> AppResult<DedupResult> {
        let t0 = Instant::now();
        self.dedup_begin("splitting", &ctx.inst)?;
        self.emit_dedup();
        let task = self.events.task_with_outcome(TASK_OP, title, TaskOutcome::Failed).cancelled_by(&self.dedup.cancel_op);
        self.dedup.cancel_op.store(false, Ordering::SeqCst);
        let crash = self.dedup_crash_hook();
        let crash_fn = crash.as_ref().map(|c| move |s: Step| c(s));
        let progress = |f: f64, _: &str| task.progress(Some(f), None);
        let ctl = OpControl {
            cancel: &self.dedup.cancel_op,
            progress: &progress,
            crash: crash_fn.as_ref().map(|c| c as &(dyn Fn(Step) -> bool + Sync)),
        };
        let before = LinksFile::load(&ctx.store);
        let r = ops::split(&ctx.store, &ctx.mods_dir, targets, &ctl);
        self.dedup_end();
        let keys: Vec<String> = targets.iter().map(|t| t.set.clone()).collect();
        let touched = self.dedup_names_of(ctx, &keys, &before);
        let kept = !targets.iter().any(|t| t.current_times);
        self.dedup_refresh(ctx, &touched, kept);
        let rep = match r {
            Ok(r) => r,
            Err(e) => {
                if !matches!(e, OpError::NoSpace { .. } | OpError::Busy | OpError::JournalPending) {
                    self.dedup_record("Склад: разделение прервано".into(), Some(e.to_string()));
                }
                self.dedup_after_files_changed(ctx);
                if e != OpError::Crashed {
                    self.dedup_settle_after_error(ctx);
                }
                return Err(op_err(e));
            }
        };
        let message = if rep.files > 0 {
            format!("Разделено {} {}: каждая копия снова отдельный файл, занято ещё {}.", rep.files, files_word(rep.files), gb(rep.bytes))
        } else {
            "Нечего разделять.".to_string()
        } + &skipped_text(&rep);
        if rep.files > 0 {
            self.dedup_record(format!("Склад: разделено {} {}", rep.files, files_word(rep.files)), Some(message.clone()));
        }
        task.set_outcome(Some(if rep.interrupted { TaskOutcome::Cancelled } else { TaskOutcome::Done }));
        task.set_final_detail(Some(message.clone()));
        drop(task);
        self.dedup_after_files_changed(ctx);
        Ok(self.dedup_result_of("split", &rep, t0, message))
    }

    // -------------------------------------------------------------------------------- check

    /// `checkLinks`.
    pub fn check_links(self: &Arc<Self>, opts: CheckOpts) -> AppResult<DedupStatus> {
        self.wait_ready();
        let ctx = self.dedup_ctx()?;
        self.dedup_recover_if_needed(&ctx);
        self.dedup_check(&ctx, opts.content.unwrap_or(false), None);
        Ok(self.dedup_status_of(Some(&ctx)))
    }

    /// Checks every linked set; records new in-place changes (with the copy they were written
    /// through when that is known). `tool`: the program DXMod ran just before.
    fn dedup_check(&self, ctx: &Ctx, content: bool, tool: Option<&str>) -> usize {
        if ops::pending(&ctx.store) {
            return 0;
        }
        {
            let mut st = self.dedup_rt(ctx);
            if st.busy.is_some() {
                return 0;
            }
            st.busy = Some("checking");
        }
        let _lock = match ctx.store.lock() {
            Ok(l) => l,
            Err(_) => {
                self.dedup_end();
                return 0;
            }
        };
        let mut links = LinksFile::load(&ctx.store);
        if links.sets.is_empty() || ctx.store.unreadable(store::LINKS) {
            let mut st = self.dedup_rt(ctx);
            st.busy = None;
            st.last_check_ms = Some(scan::now_ms());
            return 0;
        }
        let mut changes = ChangesFile::load(&ctx.store);
        let writes = self.dedup_refusal(&ctx.inst).is_none();
        let stop = AtomicBool::new(false);
        let rep = check::check(&ctx.mods_dir, &mut links, &changes.changes, CheckOptions { content, writes }, tool, &stop);
        // Which copy «meant» it: the VFS winner when it is one copy, else the fresh entry.
        let (mods, idx, origins) = self.dedup_view();
        let mut new = rep.changes.clone();
        for c in &mut new {
            let Some(set) = links.get(&c.set) else { continue };
            let winners: Vec<&str> = set
                .names
                .iter()
                .filter(|n| {
                    let enabled = mods.get(fold_case(n.mod_name()).as_ref()).is_some_and(|m| m.enabled);
                    enabled
                        && idx.as_ref().and_then(|i| i.winner(&fold_case(n.rel()))).and_then(|o| origins.get(o as usize)).is_some_and(|o| eq_fold(&o.name, n.mod_name()))
                })
                .map(|n| n.path.as_str())
                .collect();
            let by_entry = c.via.as_ref().map(|v| v.0.clone());
            c.via = match (winners.as_slice(), by_entry) {
                ([w], Some(e)) if *w == e => Some((e, Via::VfsWinner)),
                ([_], Some(e)) | ([], Some(e)) => Some((e, Via::DirectoryEntry)),
                ([w], None) if tool.is_some() => Some((w.to_string(), Via::Tool)),
                ([w], None) => Some((w.to_string(), Via::VfsWinner)),
                _ => None,
            };
        }
        changes.changes.retain(|c| links.get(&c.set).is_some());
        changes.changes.extend(new.iter().cloned());
        let _ = links.save(&ctx.store);
        let _ = changes.save(&ctx.store);
        self.dedup_links_changed(ctx);
        {
            let mut st = self.dedup_rt(ctx);
            st.busy = None;
            st.last_check_ms = Some(scan::now_ms());
            st.available = None;
        }
        self.log(&format!(
            "dedup: check of {} sets ({} names) in {} ms: {} dropped, {} new changes, {} dissolved",
            rep.sets,
            rep.names,
            rep.duration_ms,
            rep.dropped.len(),
            new.len(),
            rep.dissolved.len()
        ));
        if !new.is_empty() {
            let first = &new[0];
            let detail = format!(
                "Связанный файл изменился «на месте»: {}. Изменились все его копии — решите на экране «Склад», что с ними делать.",
                first.set.split('#').next().unwrap_or("")
            );
            let path = links.get(&first.set).and_then(|s| s.names.first()).map(|n| n.path.clone()).unwrap_or_default();
            self.events.task_done(TASK_NOTICE, &format!("Склад: связанный файл изменился «на месте»: {path}"), Some(detail), TaskOutcome::Failed);
            if let Some(core) = self.me.upgrade() {
                core.emit_preflight();
            }
        }
        self.emit_dedup();
        new.len()
    }

    /// After a game or program DXMod started (`title`; `tool`: a program, not the game).
    pub(crate) fn dedup_after_run(&self, title: &str, tool: bool) {
        let Ok(ctx) = self.dedup_ctx() else { return };
        if LinksFile::load(&ctx.store).sets.is_empty() {
            return;
        }
        self.dedup_check(&ctx, false, tool.then_some(title));
    }

    // ------------------------------------------------------------------------------ changes

    /// `getDedupChanges`.
    pub fn get_dedup_changes(&self) -> AppResult<Vec<DedupChange>> {
        self.wait_ready();
        let ctx = self.dedup_ctx()?;
        let links = self.dedup_links(&ctx);
        let changes = ChangesFile::load(&ctx.store);
        let (mods, idx, origins) = self.dedup_view();
        let mut out = Vec::new();
        for c in &changes.changes {
            let Some(set) = links.get(&c.set) else { continue };
            let members: Vec<DedupMember> = set
                .names
                .iter()
                .map(|n| {
                    let f = mods.get(fold_case(n.mod_name()).as_ref());
                    let enabled = f.is_some_and(|f| f.enabled);
                    let wins = enabled
                        && idx.as_ref().and_then(|i| i.winner(&fold_case(n.rel()))).and_then(|o| origins.get(o as usize)).is_some_and(|o| eq_fold(&o.name, n.mod_name()));
                    DedupMember {
                        mod_id: f.and_then(|f| f.id),
                        mod_name: n.mod_name().to_string(),
                        path: n.rel().to_string(),
                        enabled,
                        wins,
                        keeper: n.keeper,
                        linked: true,
                    }
                })
                .collect();
            let restorable = self.dedup_restorable(&ctx, set, c);
            out.push(DedupChange {
                group_id: c.group.clone(),
                detected_at: ms_iso(c.detected_ms),
                path: set.names.iter().find(|n| n.keeper).or(set.names.first()).map(|n| n.rel().to_string()).unwrap_or_default(),
                size_before: c.size_before,
                size_after: c.size_after,
                written_at: ft_iso(c.mtime_after),
                written_via: c.via.as_ref().map(|(p, how)| {
                    let (m, r) = p.split_once('\\').unwrap_or((p, ""));
                    WrittenVia {
                        mod_name: m.to_string(),
                        path: r.to_string(),
                        how: match how {
                            Via::VfsWinner => "vfs-winner",
                            Via::DirectoryEntry => "directory-entry",
                            Via::Tool => "tool",
                        },
                    }
                }),
                members,
                restorable,
            });
        }
        Ok(out)
    }

    /// Members whose old content is in their mod's download archive (BLAKE3 checked; cached).
    fn dedup_restorable(&self, ctx: &Ctx, set: &LinkSet, c: &ChangeRec) -> Vec<Restorable> {
        let key = format!("{}@{}", c.set, c.mtime_after);
        if let Some(r) = self.dedup_rt(ctx).restorable.get(&key) {
            return r.clone();
        }
        let mut out = Vec::new();
        // One look per archive and path (copies inside one mod share both).
        let mut seen: HashMap<(String, String), Option<PathBuf>> = HashMap::new();
        for n in &set.names {
            let file = self
                .with_session(|s| Ok(s.profile.find_mod(n.mod_name()).and_then(|m| m.meta.as_ref()).and_then(|m| m.installation_file.clone())))
                .ok()
                .flatten()
                .unwrap_or_default();
            let key = (fold_case(&file).into_owned(), fold_case(n.rel()).into_owned());
            let found = match seen.get(&key) {
                Some(f) => f.clone(),
                None => {
                    let f = self.dedup_find_in_archive(ctx, set, n.mod_name(), n.rel(), None).map(|(a, _)| a);
                    seen.insert(key, f.clone());
                    f
                }
            };
            if let Some(archive) = found {
                out.push(Restorable { mod_name: n.mod_name().to_string(), path: n.rel().to_string(), archive: archive.display().to_string() });
            }
        }
        self.dedup_rt(ctx).restorable.insert(key, out.clone());
        out
    }

    /// Looks for the set's old content (by size and BLAKE3) in the download archive of `mod`;
    /// extracts it to `into` when given. Returns the archive and the extracted file.
    fn dedup_find_in_archive(&self, ctx: &Ctx, set: &LinkSet, mod_name: &str, rel: &str, into: Option<&Path>) -> Option<(PathBuf, Option<PathBuf>)> {
        use doryx_install::archive::ArchiveSource;
        use doryx_install::source::{ModSource, norm};
        let file = self.with_session(|s| {
            Ok(s.profile.find_mod(mod_name).and_then(|m| m.meta.as_ref()).and_then(|m| m.installation_file.clone()))
        })
        .ok()
        .flatten()
        .filter(|f| !f.trim().is_empty())?;
        let f = file.replace('/', "\\");
        let archive = if Path::new(&f).is_absolute() { PathBuf::from(&f) } else { ctx.inst.paths.downloads.join(&f) };
        if !archive.is_file() {
            return None;
        }
        let src = ArchiveSource::open(&archive).ok()?;
        let want = norm(rel);
        let entries: Vec<String> = src
            .files()
            .iter()
            .filter(|e| e.size == set.size)
            .filter(|e| {
                let p = norm(&e.path);
                p == want || p.ends_with(&format!("/{want}"))
            })
            .map(|e| e.path.clone())
            .collect();
        if entries.is_empty() {
            return None;
        }
        let staging = into.map(Path::to_path_buf).unwrap_or_else(|| ctx.store.path("restore").join(format!("probe-{}", scan::now_ms())));
        let only: HashSet<String> = entries.iter().map(|e| norm(e)).collect();
        let cancel = AtomicBool::new(false);
        let ok = src.extract(&staging, Some(&only), &|_, _| {}, &cancel).is_ok();
        let mut found = None;
        if ok {
            for e in &entries {
                let p = staging.join(e.replace('/', "\\"));
                let d = doryx_dedup::hash::full(&p, set.size, &|| false).ok().flatten();
                if d.map(|d| doryx_dedup::hash::hex(&d)) == Some(set.hash.clone()) {
                    found = Some(p);
                    break;
                }
            }
        }
        match (into, found) {
            (Some(_), Some(p)) => Some((archive, Some(p))),
            (None, Some(_)) => {
                let _ = std::fs::remove_dir_all(&staging);
                Some((archive, None))
            }
            (_, None) => {
                let _ = std::fs::remove_dir_all(&staging);
                None
            }
        }
    }

    /// `resolveDedupChange`.
    pub fn resolve_dedup_change(self: &Arc<Self>, group_id: &str, action: ResolveAction) -> AppResult<DedupResult> {
        self.wait_ready();
        let ctx = self.dedup_ctx()?;
        self.dedup_recover_if_needed(&ctx);
        let mut changes = ChangesFile::load(&ctx.store);
        let Some(c) = changes.changes.iter().find(|c| c.group == group_id).cloned() else {
            return Err(AppError::new("Такого изменения нет (уже решено или файл снова проверен)."));
        };
        let links = LinksFile::load(&ctx.store);
        let set = links.get(&c.set).cloned().ok_or_else(|| AppError::new("Связи этого файла уже нет."))?;
        let result = match action {
            ResolveAction::KeepNew | ResolveAction::Split => {
                let t = SplitTarget { set: set.set.clone(), paths: set.names.iter().map(|n| n.path.clone()).collect(), current_times: true };
                let title = if action == ResolveAction::KeepNew { "Склад: оставляю новый файл у всех копий" } else { "Склад: разделяю изменённый файл" };
                let mut r = self.dedup_split_run(&ctx, &[t], title)?;
                if action == ResolveAction::KeepNew {
                    r.message = format!("Новый файл оставлен у всех копий, связи разделены — следующая правка останется у одной копии. {}", r.message);
                }
                r
            }
            ResolveAction::RestoreFromArchive => self.dedup_restore_run(&ctx, &set, &c)?,
        };
        changes.changes.retain(|x| x.group != group_id);
        let _ = changes.save(&ctx.store);
        self.dedup_rt(&ctx).restorable.clear();
        if let Some(core) = self.me.upgrade() {
            core.emit_preflight();
        }
        self.emit_dedup();
        Ok(result)
    }

    fn dedup_restore_run(self: &Arc<Self>, ctx: &Ctx, set: &LinkSet, c: &ChangeRec) -> AppResult<DedupResult> {
        let t0 = Instant::now();
        let staging = ctx.store.path("restore").join(format!("{}-{}", set.group, scan::now_ms()));
        let mut source = None;
        for n in &set.names {
            if let Some((_, Some(p))) = self.dedup_find_in_archive(ctx, set, n.mod_name(), n.rel(), Some(&staging)) {
                source = Some(p);
                break;
            }
        }
        let Some(source) = source else {
            let _ = std::fs::remove_dir_all(&staging);
            let archive = set.names.first().map(|n| n.mod_name().to_string()).unwrap_or_default();
            return Err(AppError::new(format!(
                "Прежней версии на диске нет: в архиве загрузки мода «{archive}» нет файла с прежним содержимым (или архива нет)."
            )));
        };
        // The copy it was written through keeps the new content only while it is still a name of
        // the set (the engine checks the disk too); the new content is always kept aside first.
        let writer = c.via.as_ref().map(|v| v.0.clone()).filter(|w| set.names.iter().any(|n| &n.path == w));
        let name = set.names.first().map(|n| n.rel().rsplit('\\').next().unwrap_or("file").to_string()).unwrap_or_default();
        let kept = ops::kept_path(&ctx.store, &set.group, &name);
        let settings = self.dedup_settings(ctx);
        let r = (|| -> AppResult<OpReport> {
            self.dedup_begin("applying", &ctx.inst)?;
            let task = self.events.task_with_outcome(TASK_OP, "Склад: возвращаю прежний файл из архива", TaskOutcome::Failed);
            let crash_fn = self.dedup_crash_fn();
            let ctl = OpControl { cancel: &self.dedup.cancel_op, progress: &|_, _| {}, crash: crash_fn.as_ref().map(|c| c as &(dyn Fn(Step) -> bool + Sync)) };
            let r = ops::restore_content(&ctx.store, &ctx.mods_dir, &set.set, &source, writer.as_deref(), &kept, settings.protect, &ctl);
            self.dedup_end();
            let rep = r.map_err(op_err)?;
            self.dedup_record("Склад: прежний файл возвращён из архива".into(), None);
            task.set_outcome(Some(TaskOutcome::Done));
            Ok(rep)
        })();
        let _ = std::fs::remove_dir_all(&staging);
        let touched: HashSet<String> = set.names.iter().map(|n| n.path.clone()).collect();
        self.dedup_refresh(ctx, &touched, false);
        self.dedup_after_files_changed(ctx);
        if r.is_err() {
            self.dedup_settle_after_error(ctx);
        }
        let rep = r?;
        let mut message = format!("Прежний файл возвращён {} {}.", rep.files, crate::ru::plural(rep.files as usize, ["копии", "копиям", "копиям"]));
        if let Some(w) = &rep.writer {
            message.push_str(&format!(" Новый файл остался у «{}».", w.split('\\').next().unwrap_or(w)));
        }
        if kept.is_file() {
            message.push_str(&format!(
                " Копия нового файла сохранена в {} (хранится 30 дней после решения, потом удаляется).",
                kept.display()
            ));
        }
        message.push_str(&skipped_text(&rep));
        Ok(self.dedup_result_of("apply", &rep, t0, message))
    }

    // ----------------------------------------------------------------------------- settings

    /// `setDedupSettings`.
    pub fn set_dedup_settings(self: &Arc<Self>, s: SettingsIn) -> AppResult<DedupStatus> {
        self.wait_ready();
        let ctx = self.dedup_ctx()?;
        let mut cur = self.dedup_settings(&ctx);
        if let Some(m) = s.min_size_bytes {
            cur.min_size_bytes = m.clamp(policy::MIN_FLOOR, policy::MAX_MIN);
        }
        if let Some(k) = s.kinds {
            let mut k: Vec<Kind> = k;
            k.sort();
            k.dedup();
            if k.is_empty() {
                return Err(AppError::new("Выберите хотя бы один вид файлов."));
            }
            cur.kinds = k;
        }
        if let Some(p) = s.protect
            && p != cur.protect
        {
            self.dedup_set_protect(&ctx, p)?;
            cur.protect = p;
        }
        ctx.store.write_json(store::SETTINGS, &cur).map_err(|e| AppError::new(format!("Не удалось сохранить настройки склада: {e}")))?;
        self.dedup_rt(&ctx).available = None;
        self.emit_dedup();
        Ok(self.dedup_status_of(Some(&ctx)))
    }

    /// Puts the read-only flag on (or takes it off) every linked file.
    fn dedup_set_protect(&self, ctx: &Ctx, on: bool) -> AppResult<()> {
        if ops::pending(&ctx.store) {
            return Err(AppError::new("Сначала нужно довести прерванную работу со складом."));
        }
        self.dedup_begin("applying", &ctx.inst)?;
        let r = (|| -> AppResult<usize> {
            let _lock = ctx.store.lock().map_err(|_| op_err(OpError::Busy))?;
            let mut links = LinksFile::load(&ctx.store);
            let mut n = 0;
            for s in &mut links.sets {
                let Some(first) = s.names.first() else { continue };
                let p = ctx.mods_dir.join(&first.path);
                let Ok(st) = fsops::stat(&p) else { continue };
                if st.id != s.id {
                    continue;
                }
                let own = s.keeper().map_or(st.attrs, |k| k.orig.attrs);
                let attrs = if on { st.attrs | fsops::ATTR_READONLY } else { (st.attrs & !fsops::ATTR_READONLY) | (own & fsops::ATTR_READONLY) };
                if attrs != st.attrs {
                    fsops::set_attributes(&p, attrs).map_err(|e| AppError::new(format!("{}: {e}", first.path)))?;
                    n += 1;
                }
                s.protect = on;
            }
            links.save(&ctx.store).map_err(|e| AppError::new(e.to_string()))?;
            Ok(n)
        })();
        self.dedup_end();
        self.dedup_links_changed(ctx);
        let n = r?;
        self.log(&format!("dedup: protection {} on {n} shared files", if on { "set" } else { "removed" }));
        Ok(())
    }

    // ----------------------------------------------------------------------------- recovery

    /// At open: an interrupted apply/split is finished or rolled back now; while MO2 or the game
    /// runs it waits (edits and launches wait with it). Then the links are checked in the
    /// background.
    pub(crate) fn dedup_session_opened(self: &Arc<Self>) {
        let Ok(ctx) = self.dedup_ctx() else { return };
        // A test that opens the live build only reads it (the check saves its link files), as
        // the timeline does (`timeline::allowed`: always true in the app).
        if !crate::timeline::allowed(&ctx.inst.dir) {
            return;
        }
        {
            let mut st = lock(&self.dedup.st);
            if st.dir.as_deref() != Some(ctx.store.dir.as_path()) {
                *st = RtState { dir: Some(ctx.store.dir.clone()), ..RtState::default() };
            }
        }
        self.dedup_recover_if_needed(&ctx);
        let core = self.clone();
        let _ = std::thread::Builder::new().name("dxmod-dedup-check".into()).spawn(move || {
            core.dedup_clean_temps(&ctx);
            core.dedup_kept(&ctx, true);
            if !LinksFile::load(&ctx.store).sets.is_empty() {
                core.dedup_check(&ctx, false, None);
            }
        });
    }

    /// Removes DXMod's own temporary copies (`<name>.dxmod-copy<pid>-<n>`, `.dxmod-write…`) that a
    /// power cut left between a copy and its rename. Its «temp + rename» copies write into mod
    /// folders (Root sync, the hunt's config restore, preflight fixes), `overwrite` and the game
    /// folder (not its Data); only that exact name pattern is removed. Each folder's finds are
    /// deleted under the launch lock and only while nothing runs.
    fn dedup_clean_temps(&self, ctx: &Ctx) {
        let mut roots: Vec<PathBuf> = std::fs::read_dir(&ctx.mods_dir)
            .map(|rd| rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect())
            .unwrap_or_default();
        roots.push(ctx.inst.paths.overwrite.clone());
        roots.push(ctx.inst.game.path.clone());
        let data = fold_case(&ctx.inst.game.data_dir.to_string_lossy()).into_owned();
        let mut removed = 0usize;
        for root in roots {
            let mut found: Vec<PathBuf> = Vec::new();
            let mut stack = vec![root];
            while let Some(d) = stack.pop() {
                if fold_case(&d.to_string_lossy()) == data {
                    continue;
                }
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let Ok(ft) = e.file_type() else { continue };
                    if ft.is_dir() {
                        stack.push(e.path());
                    } else if doryx_vfs::is_dxmod_temp(&e.file_name()) {
                        found.push(e.path());
                    }
                }
            }
            if found.is_empty() {
                continue;
            }
            let done = self.under_launch_lock(|busy| {
                if busy {
                    return None;
                }
                Some(found.iter().filter(|p| fsops::remove_temp(p).is_ok()).count())
            });
            match done {
                Some(n) => removed += n,
                None => break,
            }
        }
        if removed > 0 {
            self.log(&format!("dedup: removed {removed} temporary copies left by an interrupted copy"));
        }
    }

    /// `dxmod\dedup\kept\` (new contents saved before a restore-from-archive): entries older
    /// than 30 days whose change is resolved are removed. Returns what is left (bytes).
    fn dedup_kept(&self, ctx: &Ctx, clean: bool) -> u64 {
        let dir = ctx.store.path(store::KEPT);
        let Ok(rd) = std::fs::read_dir(&dir) else { return 0 };
        let open: HashSet<String> = ChangesFile::load(&ctx.store).changes.into_iter().map(|c| c.group).collect();
        let now = scan::now_ms();
        let mut total = 0u64;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let (group, ms) = name.rsplit_once('-').map(|(g, m)| (g.to_string(), m.parse::<i64>().unwrap_or(now))).unwrap_or((name.clone(), now));
            if clean && now - ms > 30 * 24 * 3600 * 1000 && !open.contains(&group) && std::fs::remove_dir_all(e.path()).is_ok() {
                self.log(&format!("dedup: removed the kept copy {name} (older than 30 days, resolved)"));
                continue;
            }
            total += crate::state::dir_size(&e.path());
        }
        total
    }

    /// Recovers a pending journal unless the build is in use; sets / clears the hold. The hold is
    /// set before anything else and lifted only when the recovery is done, so an edit or a
    /// launch never slips in between.
    fn dedup_recover_if_needed(&self, ctx: &Ctx) {
        if !ops::pending(&ctx.store) {
            lock(&self.dedup.st).recovery = None;
            return;
        }
        let hold = "Работа со складом прервалась (отключение света?) — DXMod доведёт её до конца, как только закроются игра и MO2. До этого правки и запуск недоступны.";
        {
            let mut st = lock(&self.dedup.st);
            if st.recovery.is_none() {
                st.recovery = Some(hold.into());
            }
        }
        if let Some(why) = self.dedup_refusal_with(&ctx.inst, false, true) {
            lock(&self.dedup.st).recovery = Some(format!("{hold} Сейчас: {why}"));
            return;
        }
        // Under the lock `begin_launch` takes: no launch can start while the recovery runs.
        if self.dedup_mark_busy("recovering").is_err() {
            return;
        }
        self.emit_dedup();
        let r = ops::recover(&ctx.store, &ctx.mods_dir);
        {
            let mut st = lock(&self.dedup.st);
            st.busy = None;
            st.links = None;
            if r.is_ok() {
                st.recovery = None;
            }
        }
        match r {
            Ok(Some(rec)) => {
                self.log(&format!(
                    "dedup: recovered an interrupted {:?}: {} sets, {} linked, {} split, {} temporary names removed, notes {:?}",
                    rec.op, rec.sets, rec.linked, rec.split, rec.temps, rec.notes
                ));
                let text = "Работа со складом прервалась (отключение света?) — DXMod довёл её до конца. Файлы не потеряны: заменяется только копия, уже проверенная побайтно.";
                self.events.task_done(TASK_NOTICE, "Склад: прерванная работа доведена", Some(text.into()), TaskOutcome::Done);
                self.dedup_record("Склад: прерванная работа доведена до конца".into(), Some(text.into()));
                self.dedup_after_files_changed(ctx);
            }
            Ok(None) => {}
            Err(e) => {
                self.log(&format!("dedup: recovery failed: {e}"));
                lock(&self.dedup.st).recovery = Some(format!("{hold} Не получилось: {e}"));
            }
        }
        self.emit_dedup();
    }

    // ---------------------------------------------------------------------------- integration

    /// Preflight items: `dedup-recovery` (blocks launches until the interrupted work is done)
    /// and `dedup-changed` (a rewrite waits for a decision).
    pub(crate) fn dedup_checks(&self) -> Vec<Check> {
        let Ok(ctx) = self.dedup_ctx() else { return Vec::new() };
        let mut out = Vec::new();
        if ops::pending(&ctx.store) {
            let why = lock(&self.dedup.st).recovery.clone().unwrap_or_else(|| {
                "Работа со складом прервалась — DXMod доводит её до конца. Файлы не потеряны.".into()
            });
            out.push(Check::new(ID_RECOVERY, category::ENVIRONMENT, "error", "Склад: прерванная работа не доведена", why).sticky());
        }
        let changes = ChangesFile::load(&ctx.store);
        if !changes.changes.is_empty() {
            let links = self.dedup_links(&ctx);
            let items = changes
                .changes
                .iter()
                .map(|c| {
                    let path = links.get(&c.set).and_then(|s| s.names.first()).map(|n| n.path.clone()).unwrap_or_default();
                    let (m, r) = path.split_once('\\').unwrap_or((&path, ""));
                    item(r.to_string(), Some(m), None, c.via.as_ref().map(|v| format!("изменён через «{}»", v.0.split('\\').next().unwrap_or(""))))
                })
                .collect();
            out.push(
                Check::new(
                    ID_CHANGED,
                    category::ENVIRONMENT,
                    "warning",
                    format!("Склад: связанных файлов изменено «на месте»: {}", changes.changes.len()),
                    "Программа переписала связанный файл прямо в моде — изменились все его копии. На экране «Склад» можно вернуть прежний файл из архива, оставить новый у всех или разделить связи.",
                )
                .items(items),
            );
        }
        out
    }

    /// A mod folder renamed (`renameMod`): the names of `links.json` and `changes.json` that are
    /// in `from` now say `to` (the files are the same, only the folder's name changed). Called
    /// when no apply / split runs (`renameMod` is refused then). Returns whether a file changed.
    pub(crate) fn dedup_rename_mod(&self, inst: &Arc<Instance>, from: &str, to: &str) -> std::io::Result<bool> {
        self.dedup_retarget(inst, &|path: &mut String| -> bool {
            match path.split_once('\\') {
                Some((m, rel)) if eq_fold(m, from) => {
                    *path = format!("{to}\\{rel}");
                    true
                }
                _ => false,
            }
        })
    }

    /// Files or folders of mods hidden or shown the MO2 way (`setFilesHidden`, the preflight's
    /// hide fix: `<path>` ↔ `<path>.mohidden`, a rename that keeps the hard link): the names of
    /// `links.json` and `changes.json` at that path or below it follow, so the name stays in its
    /// set. `renames`: (`<mod>\<path>` as it was named before, hidden now), in the order they were
    /// done (each one applies to the names the ones before it left). Called when no apply / split
    /// runs (both are refused then). Returns whether a file changed.
    pub(crate) fn dedup_follow_hidden(&self, inst: &Arc<Instance>, renames: &[(String, bool)]) -> std::io::Result<bool> {
        if renames.is_empty() {
            return Ok(false);
        }
        let wanted: Vec<(Vec<String>, bool)> = renames
            .iter()
            .map(|(p, h)| (p.split('\\').map(|c| fold_case(c).into_owned()).collect(), *h))
            .collect();
        self.dedup_retarget(inst, &|path: &mut String| -> bool {
            let mut parts: Vec<String> = path.split('\\').map(str::to_string).collect();
            // Every rename in the order it was done: a file renamed inside a folder that was
            // renamed next («X.mohidden\Y.mohidden» → «X.mohidden\Y» → «X\Y») follows both.
            let mut moved = false;
            for (from, hide) in &wanted {
                let k = from.len();
                if k == 0 || parts.len() < k || !parts.iter().zip(from).all(|(p, f)| fold_case(p) == f.as_str()) {
                    continue;
                }
                let last = &mut parts[k - 1];
                if *hide {
                    last.push_str(crate::listedit::hidden::HIDDEN_SUFFIX);
                } else {
                    match crate::listedit::hidden::strip_hidden(last) {
                        Some(b) => *last = b.to_string(),
                        None => continue,
                    }
                }
                moved = true;
            }
            if moved {
                *path = parts.join("\\");
            }
            moved
        })
    }

    /// A file of mod `name` moved inside its folder from `from` to `to` (relative, `\`;
    /// `setPluginOptional`, a rename that keeps the hard link): its names in `links.json` and
    /// `changes.json` follow. Returns whether a file changed.
    pub(crate) fn dedup_follow_move(&self, inst: &Arc<Instance>, name: &str, from: &str, to: &str) -> std::io::Result<bool> {
        let before = format!("{name}\\{from}");
        let after = format!("{name}\\{to}");
        self.dedup_retarget(inst, &|path: &mut String| -> bool {
            if eq_fold(path, &before) {
                *path = after.clone();
                true
            } else {
                false
            }
        })
    }

    /// Rewrites the names of `links.json` and `changes.json` through `moved` (true: the name
    /// changed); the store's caches follow. Returns whether a file changed.
    fn dedup_retarget(&self, inst: &Arc<Instance>, moved: &dyn Fn(&mut String) -> bool) -> std::io::Result<bool> {
        let ctx = Ctx { inst: inst.clone(), store: store_of(inst), mods_dir: inst.paths.mods.clone() };
        let mut changed = false;
        if ctx.store.path(store::LINKS).is_file() && !ctx.store.unreadable(store::LINKS) {
            let mut links = LinksFile::load(&ctx.store);
            let mut any = false;
            for s in &mut links.sets {
                for n in &mut s.names {
                    any |= moved(&mut n.path);
                }
            }
            if any {
                links.save(&ctx.store)?;
                changed = true;
            }
        }
        if ctx.store.path(store::CHANGES).is_file() && !ctx.store.unreadable(store::CHANGES) {
            let mut ch = ChangesFile::load(&ctx.store);
            let mut any = false;
            for c in &mut ch.changes {
                if let Some((p, _)) = c.via.as_mut() {
                    any |= moved(p);
                }
                for f in &mut c.fresh {
                    any |= moved(f);
                }
            }
            if any {
                ch.save(&ctx.store)?;
                changed = true;
            }
        }
        if changed {
            self.dedup_links_changed(&ctx);
            self.dedup_rt(&ctx).result = None;
        }
        Ok(changed)
    }

    /// Bytes of `mod` stored once together with other copies (`ModRow.sharedBytes`); `None`
    /// before the store is used.
    pub(crate) fn dedup_shared_bytes(&self) -> Option<HashMap<String, u64>> {
        let ctx = self.dedup_ctx().ok()?;
        let links = self.dedup_links(&ctx);
        if links.sets.is_empty() && !ctx.store.path(store::LINKS).exists() {
            return None;
        }
        let mut out: HashMap<String, u64> = HashMap::new();
        for s in &links.sets {
            let mut per: HashMap<String, u64> = HashMap::new();
            for n in &s.names {
                *per.entry(fold_case(n.mod_name()).into_owned()).or_default() += 1;
            }
            let total = s.names.len() as u64;
            for (m, k) in per {
                // All names in this mod: deleting it frees the file once.
                let shared = if k == total { k.saturating_sub(1) } else { k };
                *out.entry(m).or_default() += shared * s.size;
            }
        }
        Some(out)
    }

    /// The other mods whose file at the same place on disk is `mod`'s `rel` («Данные»).
    pub(crate) fn dedup_shared_with(&self, mod_name: &str, rel: &str) -> Vec<String> {
        let Ok(ctx) = self.dedup_ctx() else { return Vec::new() };
        let links = self.dedup_links(&ctx);
        let key = format!("{mod_name}\\{rel}");
        for s in &links.sets {
            if s.names.iter().any(|n| eq_fold(&n.path, &key)) {
                let mut v: Vec<String> = s.names.iter().filter(|n| !eq_fold(&n.path, &key)).map(|n| n.mod_name().to_string()).collect();
                v.sort();
                v.dedup();
                return v;
            }
        }
        Vec::new()
    }

    /// Original stamps of linked names for the preflight walk.
    pub(crate) fn dedup_stamp_fix(&self) -> Arc<StampFix> {
        let Ok(ctx) = self.dedup_ctx() else { return Arc::default() };
        let links = self.dedup_links(&ctx);
        let mut fix = StampFix::default();
        for s in &links.sets {
            for n in &s.names {
                let dir = fold_case(&ctx.mods_dir.join(n.mod_name()).to_string_lossy()).into_owned();
                fix.by_mod
                    .entry(dir)
                    .or_default()
                    .insert(fold_case(n.rel()).into_owned(), (s.size, ft_ns(s.mtime), ft_ns(n.orig.mtime), ft_ns(n.orig.ctime)));
            }
        }
        Arc::new(fix)
    }

    /// Before a launch: a known in-place writer with linked files of the kinds it rewrites gets a
    /// notice (the UI asks «Разделить и запустить» / «Запустить как есть» before it calls the
    /// launch; with protection on the program fails loudly on linked files).
    pub(crate) fn dedup_before_launch(&self, exe: &CoreExecutable) -> AppResult<()> {
        let file = exe.binary.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
        let Some((_, name, kinds)) = IN_PLACE_WRITERS.iter().find(|(f, _, _)| *f == file) else { return Ok(()) };
        let ctx = self.dedup_ctx()?;
        let links = self.dedup_links(&ctx);
        let hit: Vec<&LinkSet> = links
            .sets
            .iter()
            .filter(|s| s.names.first().and_then(|n| policy::kind_of_path(&fold_case(n.rel()))).is_some_and(|k| kinds.contains(&k)))
            .collect();
        if hit.is_empty() {
            return Ok(());
        }
        // A mod folder named in the arguments: its own linked files.
        let args = fold_case(&exe.arguments).into_owned();
        let mods_dir = fold_case(&ctx.mods_dir.to_string_lossy()).into_owned();
        let named: Option<String> = args.find(&mods_dir).map(|i| {
            let rest = &args[i + mods_dir.len()..];
            rest.trim_start_matches(['\\', '/']).split(['\\', '/', '"']).next().unwrap_or("").to_string()
        });
        let (scope, n) = match named.filter(|m| !m.is_empty()) {
            Some(m) => {
                let n = hit.iter().map(|s| s.names.iter().filter(|x| eq_fold(x.mod_name(), &m)).count()).sum::<usize>();
                (format!("В «{m}» есть {n} связанных файлов"), n)
            }
            None => {
                let n: usize = hit.iter().map(|s| s.names.len()).sum();
                (format!("В сборке {n} связанных файлов этого вида"), n)
            }
        };
        if n == 0 {
            return Ok(());
        }
        // The owner chose in the UI's dialog («Разделить и запустить» / «Запустить как есть»): the
        // core only says what the run may do, and checks the links after it.
        let protect = self.dedup_settings(&ctx).protect;
        let text = if protect {
            format!(
                "{name} меняет файлы прямо в модах. {scope} — их изменение затронуло бы другие моды, поэтому они защищены «только чтение»: если {name} не сможет записать такой файл, разделите связи этого мода на экране «Склад» и запустите снова."
            )
        } else {
            format!(
                "{name} меняет файлы прямо в модах. {scope}, защита «только чтение» выключена: запись «на месте» изменит все копии сразу. DXMod проверит связи после запуска; прежнее содержимое останется только в архиве загрузки."
            )
        };
        self.log(&format!("dedup: launch of {name} with {n} linked files (protection {protect})"));
        self.events.task_done(TASK_NOTICE, &format!("Склад: {name} и связанные файлы"), Some(text), TaskOutcome::Done);
        Ok(())
    }
}

/// Generator outputs among the mod folders: DXMod's rules (names and signature files), the
/// outputs declared for «Автоперегенерация», and the custom overwrites of every profile.
pub fn generators_of(inst: &Instance) -> HashSet<String> {
    let mut out = HashSet::new();
    if let Ok(rd) = std::fs::read_dir(&inst.paths.mods) {
        for e in rd.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let dir = e.path();
            let has = |f: &str| dir.join(f).is_file();
            if doryx_sort::mods::shared::generator_output(&name, &has).is_some() {
                out.insert(fold_case(&name).into_owned());
            }
        }
    }
    let dxmod = instance_data_dir(inst);
    for v in crate::regen::store::OutputsFile::load(&dxmod).declared.values() {
        out.extend(v.iter().map(|m| fold_case(m).into_owned()));
    }
    if let Ok(names) = inst.profile_names() {
        for p in names {
            if let Ok(d) = std::fs::read(inst.profile_dir(&p).join("settings.ini")) {
                for c in doryx_core::ProfileSettings::parse(&d).custom_overwrites {
                    out.insert(fold_case(&c.mod_name).into_owned());
                }
            }
        }
    }
    out
}

/// A group of the plan as an apply job: the keeper and the names not linked yet.
fn apply_job(g: &Built) -> Option<ApplyGroup> {
    if g.saving == 0 {
        return None;
    }
    let k = &g.names[g.keeper];
    let members: Vec<Want> = g
        .eligible()
        .filter(|(i, n)| *i != g.keeper && n.id != k.id && !g.set_ids.contains(&n.id))
        .map(|(_, n)| Want { path: n.path.clone(), size: n.size, mtime: n.mtime, id: n.id })
        .collect();
    (!members.is_empty()).then(|| ApplyGroup {
        group: g.id.clone(),
        hash: g.full,
        size: g.size,
        keeper: Want { path: k.path.clone(), size: k.size, mtime: k.mtime, id: k.id },
        members,
    })
}

fn whole(s: &LinkSet, current_times: bool) -> SplitTarget {
    SplitTarget { set: s.set.clone(), paths: s.names.iter().map(|n| n.path.clone()).collect(), current_times }
}

fn skipped_text(rep: &OpReport) -> String {
    if rep.skipped.is_empty() {
        return String::new();
    }
    let mut by: HashMap<Reason, usize> = HashMap::new();
    for s in &rep.skipped {
        *by.entry(s.reason).or_default() += 1;
    }
    let mut v: Vec<(Reason, usize)> = by.into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1));
    let parts: Vec<String> = v
        .iter()
        .map(|(r, n)| {
            let what = match r {
                Reason::Changed => "изменились после поиска",
                Reason::InUse => "заняты другой программой",
                Reason::Attributes => "другие атрибуты",
                Reason::Security => "другие права доступа",
                Reason::OtherVolume => "на другом диске",
                Reason::LinkLimit => "предел имён одного файла",
                _ => "другая причина",
            };
            format!("{what} — {n}")
        })
        .collect();
    format!(" Пропущено {}: {}.", rep.skipped.len(), parts.join(", "))
}

fn never_scanned() -> AppError {
    AppError::new("Склад ещё не искал одинаковые файлы: нажмите «Найти одинаковые».")
}

fn busy_label(b: &str) -> &'static str {
    match b {
        "applying" => "связывание",
        "splitting" => "разделение",
        "recovering" => "доводит прерванную работу",
        _ => "проверка",
    }
}

fn size_text(b: u64) -> String {
    if b >= 1 << 20 {
        format!("{} МБ", b >> 20)
    } else {
        format!("{} КБ", b >> 10)
    }
}

/// The overall fraction of a scan from its phase.
fn phase_fraction(phase: &str, f: f64) -> f64 {
    let (a, b) = match phase {
        "walk" => (0.0, 0.05),
        "stat" => (0.05, 0.1),
        "partial" => (0.1, 0.35),
        "full" => (0.35, 0.98),
        _ => (0.98, 1.0),
    };
    a + (b - a) * f.clamp(0.0, 1.0)
}

/// A known in-place writer or modding tool running outside DXMod (its exe name).
pub(crate) fn running_tool_process(procs: &crate::procs::Procs) -> Option<String> {
    let names: HashSet<String> = procs.names();
    IN_PLACE_WRITERS
        .iter()
        .map(|(f, n, _)| (*f, *n))
        .chain([("sseedit.exe", "xEdit"), ("sseedit64.exe", "xEdit"), ("dyndolodx64.exe", "DynDOLOD"), ("texgenx64.exe", "TexGen"), ("pandora behaviour engine+.exe", "Pandora"), ("synthesis.exe", "Synthesis")])
        .find(|(f, _)| names.contains(*f))
        .map(|(_, n)| n.to_string())
}
