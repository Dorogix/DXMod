//! «Русификатор-радар», stage A (design: `docs\notes\ru-radar-design.md` §3, decisions §8): which
//! mods of the ACTIVE profile show English text in a Russian game, which MCM menus show `$keys`,
//! and where a later plugin brings English names back over Russian ones. The pure part is
//! `doryx_insight::ru_radar`; [`collect`] gathers the files (conflict index + the loaded archives
//! of «Виртуальный Data») and runs the scan; [`write`] makes and removes the MCM copies.
//!
//! - `getRuRadar` (fast: the last report; the first call starts a scan), `scanRuRadar` (starts or
//!   joins the background task «ru-radar»), `setRuRadarHidden` («Не показывать», kept per profile
//!   in `<dxmod-data>\ru-radar\hidden.json`), `planRussianMenus` (read-only), `makeRussianMenus` /
//!   `removeRussianMenus` (the only writes; see [`write`]);
//! - event `ru-radar` (`RuRadarReport`): progress at most twice a second, the finished scan, a
//!   hide, a menu copy;
//! - once the radar was asked for, every new conflict index (a mod toggled, an install, a profile
//!   switch) reruns it; walks are cached by plugin path + size + mtime in
//!   `<dxmod-data>\cache\ru-radar\plugins.bin`, so a rescan of an unchanged build only re-reads
//!   the menus.
//!
//! A game whose `sLanguage` is not `RUSSIAN` gets an empty report with the notice «Игра не на
//! русском (sLanguage=…)».
//!
//! Stage B ([`search`]): `findTranslations` / `stopTranslationSearch`, the Nexus search of the
//! rows' translations (task «ru-search»); every report this module hands out carries the cached
//! results on its rows, the search status and `nexusConnected` ([`Core::ru_merge`]).
//!
//! Stage C ([`install`]): `planTranslationInstall` (read-only), `installTranslation` and
//! `removeTranslation`; every report carries the translations DXMod installed in the profile
//! (`translations`, from `<dxmod-data>\ru-radar\translations.json`).
//!
//! Stage D ([`names`]): `planRussianNames` (read-only), `buildRussianNames` and
//! `removeRussianNames` — «Русские названия» through Dynamic String Distributor. Every scan reads
//! the other mods' DSD files into the final-name pass and fills `names` (DXMod's own files against
//! the regressions; `<dxmod-data>\ru-radar\names.json` keeps the unticked plugins and `builtAt`).

pub mod collect;
pub mod install;
pub mod names;
pub mod search;
pub mod write;

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use doryx_core::text::fold_case;
use doryx_insight::ru_radar::{self as rr, RuMenuCopyPlan, RuProgress, RuRadarReport};

use crate::api::TaskOutcome;
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};
use collect::{Hidden, ScanJob, ScanStats, WalkCache};

/// The `ru-radar` event (`RuRadarReport`; must match `app/src/api/tauri.ts`).
pub const EV_RU_RADAR: &str = "ru-radar";
/// The background scan's task id.
pub const TASK_SCAN: &str = "ru-radar";
/// Progress events at most this often.
const EMIT_EVERY: Duration = Duration::from_millis(500);
/// How long a scan waits for the conflict index of the current mod list.
const INDEX_WAIT: Duration = Duration::from_secs(180);

/// State of the radar in the core.
#[derive(Default)]
pub(crate) struct RuRadarRuntime {
    st: Mutex<RtState>,
    /// One scan at a time.
    scan_lock: Mutex<()>,
    /// One menu write at a time.
    pub(crate) write_lock: Mutex<()>,
    cache: Mutex<WalkCache>,
    /// The background worker: (running, another scan wanted).
    worker: Mutex<(bool, bool)>,
    /// Stage B: the Nexus search (see [`search`]).
    pub(crate) search: search::SearchRuntime,
    /// Tests: a translation install fails after `installMod` (the rollback is checked).
    #[cfg(test)]
    pub(crate) fail_place: std::sync::atomic::AtomicBool,
    /// Tests: called right after `installMod` of a translation install.
    #[cfg(test)]
    pub(crate) after_install: Mutex<Option<std::sync::Arc<dyn Fn() + Send + Sync>>>,
}

#[derive(Default)]
struct RtState {
    /// The session the report belongs to.
    session: Option<u64>,
    report: Option<RuRadarReport>,
    scanning: bool,
    progress: Option<RuProgress>,
    /// The radar was asked for: new indexes rerun it.
    wanted: bool,
    last_emit: Option<Instant>,
    /// The last scan's facts (logs, tests).
    stats: Option<ScanStats>,
    /// `sLanguage` read when the scan started (the report before the first scan says it).
    language: String,
}

fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// `<dxmod-data>\ru-radar\hidden.json`: «instance|profile» (folded) → hidden mod names.
fn hidden_file(data_dir: &std::path::Path) -> PathBuf {
    data_dir.join("ru-radar").join("hidden.json")
}

fn hidden_key(inst: &std::path::Path, profile: &str) -> String {
    format!("{}|{}", fold_case(&inst.to_string_lossy()), fold_case(profile))
}

fn read_hidden_all(data_dir: &std::path::Path) -> BTreeMap<String, Vec<String>> {
    std::fs::read(hidden_file(data_dir)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

impl Core {
    /// Hidden mods of the active profile (folded names).
    fn ru_hidden(&self, inst: &std::path::Path, profile: &str) -> Hidden {
        read_hidden_all(&self.paths.data_dir)
            .get(&hidden_key(inst, profile))
            .map(|v| v.iter().map(|n| fold_case(n).into_owned()).collect())
            .unwrap_or_default()
    }

    /// The scan job of the active profile, once its conflict index is current (waits up to
    /// `wait`): (session id, job).
    pub(crate) fn ru_job(&self, wait: Duration) -> AppResult<(u64, ScanJob)> {
        let start = Instant::now();
        loop {
            let got = self.with_session(|s| {
                let fresh = s.index.is_some() && s.index_generation == s.generation;
                if !fresh && start.elapsed() < wait {
                    return Ok(None);
                }
                let Some(index) = s.index.clone() else {
                    return Err(AppError::new("Карта файлов сборки ещё строится — радар запустится, когда она будет готова."));
                };
                let ini_dir = if s.profile.settings.local_settings == Some(true) {
                    Some(s.profile.dir.clone())
                } else {
                    s.user_dirs(self.user_dirs.as_ref()).ok().map(|u| u.my_games)
                };
                let hidden = self.ru_hidden(&s.instance.dir, &s.profile.name);
                let mut job = ScanJob::of(&s.profile, &s.plugins, index, &s.ids, ini_dir, &hidden);
                job.generation = s.index_generation;
                let rec = names::names_record(&self.paths.data_dir, &s.instance.dir, &s.profile.name);
                job.names_excluded = rec.excluded;
                job.names_built_at = rec.built_at;
                Ok(Some((s.id, job)))
            })?;
            match got {
                Some(j) => return Ok(j),
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    fn ru_cache(&self) -> std::sync::MutexGuard<'_, WalkCache> {
        let mut c = lock(&self.ru_radar.cache);
        if c.file.is_none() {
            *c = WalkCache::new(Some(self.paths.data_dir.join("cache").join("ru-radar").join("plugins.bin")));
        }
        c
    }

    /// The report as the UI gets it (`scanning`, `progress`).
    fn ru_view(&self, st: &RtState, profile: &str) -> RuRadarReport {
        let mut r = match &st.report {
            Some(r) => r.clone(),
            None => rr::empty_report(profile, &st.language, None),
        };
        r.scanning = st.scanning;
        r.progress = if st.scanning { st.progress } else { None };
        r
    }

    fn ru_emit(&self, r: &RuRadarReport) {
        self.events.emit(EV_RU_RADAR, serde_json::to_value(r).unwrap_or_default());
    }

    /// The current view of the active profile (an empty report before its first scan).
    fn ru_current(&self) -> AppResult<RuRadarReport> {
        let (id, profile, ini_dir) = self.with_session(|s| {
            let ini_dir = if s.profile.settings.local_settings == Some(true) {
                Some(s.profile.dir.clone())
            } else {
                s.user_dirs(self.user_dirs.as_ref()).ok().map(|u| u.my_games)
            };
            Ok((s.id, s.profile.name.clone(), ini_dir))
        })?;
        let st = lock(&self.ru_radar.st);
        let own = st.session == Some(id) && (st.report.is_some() || !st.language.is_empty());
        let mut r = if own {
            self.ru_view(&st, &profile)
        } else {
            let mut r = rr::empty_report(&profile, &collect::read_language(ini_dir.as_deref()), None);
            r.scanning = st.scanning;
            r
        };
        if !own {
            r.progress = None;
        }
        drop(st);
        // Stage B: the Nexus search results of the rows (takes the session: after the lock).
        self.ru_merge(&mut r);
        Ok(r)
    }

    // ------------------------------------------------------------------------------ commands

    /// `getRuRadar`: the last report of the active profile; the first call starts a scan.
    pub fn get_ru_radar(&self) -> AppResult<RuRadarReport> {
        self.wait_ready();
        let id = self.with_session(|s| Ok(s.id))?;
        let need = {
            let mut st = lock(&self.ru_radar.st);
            st.wanted = true;
            st.session != Some(id) || st.report.is_none()
        };
        // A scan already asked for (it may be waiting for the conflict index) is not asked again.
        if need && !lock(&self.ru_radar.worker).0 {
            self.ru_request_scan();
        }
        let mut r = self.ru_current()?;
        if need {
            r.scanning = true;
        }
        Ok(r)
    }

    /// `scanRuRadar`: starts the background scan, or joins the running one.
    pub fn scan_ru_radar(&self) -> AppResult<RuRadarReport> {
        self.wait_ready();
        self.with_session(|_| Ok(()))?;
        lock(&self.ru_radar.st).wanted = true;
        self.ru_request_scan();
        let mut r = self.ru_current()?;
        r.scanning = true;
        Ok(r)
    }

    /// `setRuRadarHidden`: «Не показывать» / «Показать снова» (per profile).
    pub fn set_ru_radar_hidden(&self, mod_ids: &[u32], hidden: bool) -> AppResult<RuRadarReport> {
        self.wait_ready();
        let (inst, profile, names) = self.with_session(|s| {
            let names: Vec<String> = mod_ids.iter().filter_map(|id| s.ids.name(*id).map(str::to_string)).collect();
            Ok((s.instance.dir.clone(), s.profile.name.clone(), names))
        })?;
        if names.len() != mod_ids.len() {
            return Err(AppError::new("Список модов обновился — откройте радар заново."));
        }
        let mut all = read_hidden_all(&self.paths.data_dir);
        let key = hidden_key(&inst, &profile);
        let list = all.entry(key.clone()).or_default();
        for n in &names {
            let f = fold_case(n).into_owned();
            list.retain(|x| fold_case(x) != f);
            if hidden {
                list.push(n.clone());
            }
        }
        list.sort_by_key(|x| x.to_lowercase());
        if list.is_empty() {
            all.remove(&key);
        }
        let file = hidden_file(&self.paths.data_dir);
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| AppError::new(format!("Не удалось сохранить список скрытых: {e}")))?;
        }
        let data = serde_json::to_vec_pretty(&all).unwrap_or_default();
        doryx_core::fsutil::atomic_write(&file, &data).map_err(|e| AppError::new(format!("Не удалось сохранить список скрытых: {e}")))?;
        let set = self.ru_hidden(&inst, &profile);
        let id = self.with_session(|s| Ok(s.id))?;
        let mut r = {
            let mut st = lock(&self.ru_radar.st);
            if st.session == Some(id)
                && let Some(rep) = st.report.as_mut()
            {
                rep.apply_hidden(&set);
            }
            self.ru_view(&st, &profile)
        };
        self.ru_merge(&mut r);
        self.ru_emit(&r);
        Ok(r)
    }

    /// `planRussianMenus`: read-only.
    pub fn plan_russian_menus(&self, bases: &[String]) -> AppResult<RuMenuCopyPlan> {
        self.wait_ready();
        let (_, job) = self.ru_job(Duration::from_secs(10))?;
        let copy_dir = self.with_session(|s| Ok(s.instance.paths.mods.join(rr::COPY_MOD)))?;
        let arch = collect::ArchiveFiles::read(&job, &self.vdata.bsa_cache);
        let (sources, _) = collect::copy_sources(&job, &arch, &copy_dir);
        let mut plan = rr::copy_plan(&sources, bases, job.copy_mod.is_some() || copy_dir.is_dir());
        plan.blocked = self.ru_write_refusal();
        Ok(plan)
    }

    // ------------------------------------------------------------------------------ the scan

    /// Asks the worker for a scan of the active profile (a running one is followed by another).
    pub(crate) fn ru_request_scan(&self) {
        {
            let mut w = lock(&self.ru_radar.worker);
            w.1 = true;
            if w.0 {
                return;
            }
            w.0 = true;
        }
        let Some(core) = self.me.upgrade() else {
            lock(&self.ru_radar.worker).0 = false;
            return;
        };
        let spawned = std::thread::Builder::new().name("dxmod-ru-radar".into()).spawn(move || {
            loop {
                {
                    let mut w = lock(&core.ru_radar.worker);
                    if !w.1 {
                        w.0 = false;
                        return;
                    }
                    w.1 = false;
                }
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| core.ru_scan_now()));
                match r {
                    Ok(Err(e)) => core.log(&format!("ru-radar: scan failed: {e}")),
                    Err(_) => {
                        core.log("ru-radar: scan panicked");
                        lock(&core.ru_radar.st).scanning = false;
                    }
                    Ok(Ok(_)) => {}
                }
            }
        });
        if spawned.is_err() {
            lock(&self.ru_radar.worker).0 = false;
        }
    }

    /// A new conflict index: rerun the radar when it was asked for.
    pub(crate) fn ru_radar_index_installed(&self) {
        if lock(&self.ru_radar.st).wanted {
            self.ru_request_scan();
        }
    }

    /// Runs one scan of the active profile on this thread (one at a time) and publishes it.
    pub(crate) fn ru_scan_now(&self) -> AppResult<RuRadarReport> {
        let _one = lock(&self.ru_radar.scan_lock);
        let (session, job) = self.ru_job(INDEX_WAIT)?;
        let language = collect::read_language(job.ini_dir.as_deref());
        {
            let mut st = lock(&self.ru_radar.st);
            if st.session != Some(session) {
                st.report = None;
                st.stats = None;
            }
            st.session = Some(session);
            st.language = language;
            st.scanning = true;
            st.progress = Some(RuProgress { done: 0, total: job.active.len() as u32 });
            st.last_emit = None;
        }
        let task = self.events.task_with_outcome(TASK_SCAN, "Русификатор: проверяю язык модов", TaskOutcome::Failed);
        let progress = |done: u32, total: u32| {
            let mut r = {
                let mut st = lock(&self.ru_radar.st);
                if st.session != Some(session) {
                    return;
                }
                st.progress = Some(RuProgress { done, total });
                let due = st.last_emit.is_none_or(|t| t.elapsed() >= EMIT_EVERY);
                if !due {
                    return;
                }
                st.last_emit = Some(Instant::now());
                self.ru_view(&st, &job.profile)
            };
            task.progress(
                Some(if total == 0 { 0.0 } else { f64::from(done) / f64::from(total) }),
                Some(format!("Плагины: {} из {}", rr::text::num(u64::from(done)), rr::text::num(u64::from(total)))),
            );
            self.ru_merge(&mut r);
            self.ru_emit(&r);
        };
        let (report, stats) = {
            let cache = &self.ru_radar.cache;
            drop(self.ru_cache());
            collect::run_scan(&job, &self.vdata.bsa_cache, cache, now_iso(), &progress)
        };
        let saved = self.ru_cache().save();
        if let Some(Err(e)) = saved {
            self.log(&format!("ru-radar: cache not saved: {e}"));
        }
        self.log(&format!(
            "ru-radar: {} plugins ({} copies, cache {} hits / {} walked, {} MB read), {} archives, {} menus, {} configs; \
             нет русского {} · частично {} · есть {} · нечего {}; {} regressions in {} plugins; \
             DSD files {} (broken {}, inactive folders {}), names they make Russian {}, change otherwise {}; \
             archives {:.0} ms, walk {:.0} ms, menus {:.0} ms, names {:.0} ms, total {:.0} ms",
            stats.plugins,
            stats.copies,
            stats.cache_hits,
            stats.cache_misses,
            stats.bytes_walked >> 20,
            stats.archives,
            stats.menus,
            stats.configs,
            report.counts.none,
            report.counts.partial,
            report.counts.ru,
            report.counts.nothing,
            stats.final_names.regressions,
            report.regressions.len(),
            stats.dsd.files,
            stats.dsd.broken,
            stats.dsd.inactive,
            stats.final_names.dsd_russian,
            stats.final_names.dsd_other,
            stats.archives_ms,
            stats.walk_ms,
            stats.menus_ms,
            stats.names_ms,
            stats.total_ms
        ));
        let current = self.with_session(|s| Ok(s.id == session)).unwrap_or(false);
        let mut view = {
            let mut st = lock(&self.ru_radar.st);
            st.scanning = false;
            st.progress = None;
            if current && st.session == Some(session) {
                st.report = Some(report.clone());
                st.stats = Some(stats);
            }
            self.ru_view(&st, &job.profile)
        };
        self.ru_merge(&mut view);
        task.set_outcome(Some(TaskOutcome::Done));
        task.set_final_detail(Some(match report.notice.as_deref() {
            Some(n) => n.to_string(),
            None => format!(
                "Нет русского: {} · Частично: {} · Есть русский: {}",
                report.counts.none, report.counts.partial, report.counts.ru
            ),
        }));
        drop(task);
        if current {
            self.ru_emit(&view);
        }
        let mut report = report;
        self.ru_merge(&mut report);
        Ok(report)
    }

    /// Waits until no scan runs or waits (tests).
    pub fn wait_ru_radar(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        loop {
            let w = *lock(&self.ru_radar.worker);
            if !w.0 && !w.1 {
                return true;
            }
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The facts of the last scan (tests).
    pub fn ru_radar_stats(&self) -> Option<ScanStats> {
        lock(&self.ru_radar.st).stats.clone()
    }

    /// Folded names of the hidden set as a sorted list (tests).
    pub fn ru_radar_hidden_names(&self) -> AppResult<Vec<String>> {
        let (inst, profile) = self.with_session(|s| Ok((s.instance.dir.clone(), s.profile.name.clone())))?;
        let mut v: Vec<String> = self.ru_hidden(&inst, &profile).into_iter().collect::<HashSet<_>>().into_iter().collect();
        v.sort();
        Ok(v)
    }
}
