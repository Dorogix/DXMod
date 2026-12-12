//! «Умные патчи», stage A «Советы LOOT» (`docs\notes\smart-patches-design.md` §5.1, the owner's
//! decisions §8): `getLootAdvice`, `hideLootAdvice`, `applyLootAdvice` and the preflight's Info
//! issue `loot-advice`.
//!
//! * The evaluation is [`doryx_sort::plugins::advice`] on a snapshot of the session (task
//!   «loot-advice», about a second on 3 700 plugins), never on the UI thread. Files from the
//!   enabled mods' `Root\` folders (and `overwrite\Root`) are seen as the game sees them after the
//!   Root deployment; a mod's Nexus page comes from `meta.ini`, the install archive's name and
//!   the page URL ([`crate::nexus::meta_page_id`]).
//! * The last result is kept and reused while its key is unchanged: the instance, profile and
//!   list generation, every plugin (name, on/off, order, providing mod) and the LOOT metadata
//!   files (masterlist, prelude, userlist: size and time). `refresh` evaluates again. One
//!   evaluation at a time; a second caller waits for it.
//! * Hidden ids are kept per profile in `<dxmod-data>\loot-advice\hidden.json`. An id carries a
//!   hash of LOOT's text and condition, so a hidden item comes back when either changes.
//! * `applyLootAdvice` only switches a plugin on (its disabled mod too) or off: refused while the
//!   game, MO2 or a tool runs, a backup of the lists first, one «Машина времени» event, then the
//!   advice is evaluated again.
//! * The preflight shows the last result of the current list only (the quick checks never
//!   evaluate); the heavy background scan evaluates it when it is stale.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{Instance, LoadedProfile, ModEntry, ModKind, PluginList};
use doryx_sort::plugins::{
    self as sort_plugins, AdviceAction, AdviceInput, AdviceSeverity, LootAdvice, NOTE_NO_INSTANCE, PluginsContext,
};

use crate::api::{TaskOutcome, TimelineEventKind};
use crate::error::{AppError, AppResult};
use crate::plugins::{commit_plugins, with_plugins_active};
use crate::preflight::{Check, Fnv, category, ids, item};
use crate::state::{Core, Session, lock};

/// Task id of an evaluation (shown in `tasks`).
pub const TASK_ADVICE: &str = "loot-advice";
/// What DXMod does not do in a service profile.
const SERVICE: &str = "советы LOOT в нём DXMod не применяет";
/// Characters of LOOT's text kept in a preflight item's note.
const NOTE_CHARS: usize = 160;

/// The last evaluation and the one running.
#[derive(Default)]
pub(crate) struct LootAdviceRuntime {
    st: Mutex<St>,
    done: Condvar,
}

#[derive(Default)]
struct St {
    running: bool,
    last: Option<Cached>,
    /// Evaluations made by this core (tests: the cache is reused).
    evaluations: u64,
}

struct Cached {
    key: u64,
    advice: LootAdvice,
}

/// What one evaluation reads, taken from the session.
struct Job {
    key: u64,
    instance: Arc<Instance>,
    profile: LoadedProfile,
    plugins: PluginList,
    roots: Vec<PathBuf>,
}

/// Clears `running` and wakes the waiters even when the evaluation panics.
struct Running<'a>(&'a LootAdviceRuntime);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        lock(&self.0.st).running = false;
        self.0.done.notify_all();
    }
}

/// `<dxmod-data>\loot-advice\hidden.json`: «instance|profile» (folded) → hidden ids.
fn hidden_file(data_dir: &Path) -> PathBuf {
    data_dir.join("loot-advice").join("hidden.json")
}

fn hidden_key(inst: &Path, profile: &str) -> String {
    format!("{}|{}", fold_case(&inst.to_string_lossy()), fold_case(profile))
}

fn read_hidden_all(data_dir: &Path) -> BTreeMap<String, Vec<String>> {
    std::fs::read(hidden_file(data_dir)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

/// The mod's Nexus page ([`crate::nexus::meta_page_id`]: `modid`, unless the install archive's
/// name and the page URL agree on another id; without `modid` the archive's id when the URL
/// confirms it or, with no URL, the name is a Nexus download's own — `modid=0` is common for
/// archives installed by hand, e.g. kryptopyr's Patch Hub). MO2's `modid=10` read from the date
/// of a Nexus app archive name is no page.
fn nexus_ids(m: &ModEntry) -> Vec<i64> {
    m.meta.as_ref().and_then(crate::nexus::meta_page_id).into_iter().collect()
}

/// `(len, modified)` of a file, zeros when it is missing.
fn stamp(h: &mut Fnv, p: &Path) {
    let (len, t) = std::fs::metadata(p)
        .map(|m| {
            let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
            (m.len(), t)
        })
        .unwrap_or((0, 0));
    h.write(&len.to_le_bytes());
    h.write(&t.to_le_bytes());
}

/// The first line of LOOT's text without markdown, cut for a preflight note.
fn one_line(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let plain = sort_plugins::plain_text(line);
    if plain.chars().count() <= NOTE_CHARS {
        return plain;
    }
    let cut: String = plain.chars().take(NOTE_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

impl Core {
    /// `Root` folders as the deployment layers them, highest priority first: `overwrite\Root`,
    /// then enabled mods by descending priority.
    fn loot_roots(s: &Session) -> Vec<PathBuf> {
        let overwrite = s.instance.paths.overwrite.join("Root");
        let mut roots: Vec<PathBuf> = overwrite.is_dir().then_some(overwrite).into_iter().collect();
        roots.extend(crate::launch::enabled_root_dirs(s).into_iter().rev());
        roots
    }

    /// The cache key of the session's current state (cheap: no plugin is read).
    fn loot_key(&self, s: &Session, roots: &[PathBuf]) -> u64 {
        let mut h = Fnv::new();
        h.write(fold_case(&s.instance.dir.to_string_lossy()).as_bytes());
        h.write(&[0]);
        h.write(fold_case(&s.profile.name).as_bytes());
        h.write(&s.generation.to_le_bytes());
        for p in &s.plugins.plugins {
            h.write(p.name.as_bytes());
            h.write(&[0, u8::from(p.active)]);
            h.write(p.origin_name.as_bytes());
            h.write(&[0]);
        }
        for r in roots {
            h.write(r.to_string_lossy().as_bytes());
            h.write(&[0]);
        }
        let dir = sort_plugins::masterlist_dir(&self.loot_dir());
        stamp(&mut h, &dir.join("masterlist.yaml"));
        stamp(&mut h, &dir.join("prelude.yaml"));
        if let Some(user) = sort_plugins::find_userlist() {
            stamp(&mut h, &user);
        }
        h.finish()
    }

    /// The key of the open session; `None` without one.
    fn loot_current_key(&self) -> Option<u64> {
        self.with_session(|s| Ok(self.loot_key(s, &Self::loot_roots(s)))).ok()
    }

    /// A snapshot for an evaluation; `None` without an open instance.
    fn loot_job(&self) -> Option<Job> {
        self.with_session(|s| {
            let roots = Self::loot_roots(s);
            Ok(Job {
                key: self.loot_key(s, &roots),
                instance: s.instance.clone(),
                profile: s.profile.clone(),
                plugins: s.plugins.clone(),
                roots,
            })
        })
        .ok()
    }

    /// The advice of `job`'s list: the kept one when its key matches (unless `refresh`), else a
    /// new evaluation (or the one running, when it is of the same list).
    fn loot_advice_of(&self, job: Job, refresh: bool) -> LootAdvice {
        let rt = &self.loot_advice;
        let mut st = lock(&rt.st);
        let mut waited = false;
        loop {
            if (!refresh || waited)
                && let Some(c) = st.last.as_ref().filter(|c| c.key == job.key)
            {
                return c.advice.clone();
            }
            if !st.running {
                break;
            }
            st = rt.done.wait(st).unwrap_or_else(PoisonError::into_inner);
            waited = true;
        }
        st.running = true;
        drop(st);
        let running = Running(rt);
        let advice = self.loot_evaluate(&job);
        {
            let mut st = lock(&rt.st);
            st.last = Some(Cached { key: job.key, advice: advice.clone() });
            st.evaluations += 1;
        }
        drop(running);
        advice
    }

    /// One evaluation (task «loot-advice» when there is a masterlist to read).
    fn loot_evaluate(&self, job: &Job) -> LootAdvice {
        let loot = self.loot_dir();
        let ctx = PluginsContext {
            instance: &job.instance,
            profile: &job.profile,
            plugins: &job.plugins,
            rules: &[],
            loot_dir: &loot,
        };
        let input = AdviceInput { roots: &job.roots, nexus_ids: &nexus_ids };
        let present = sort_plugins::masterlist_info(&loot).present;
        let task = present.then(|| self.events.task_with_outcome(TASK_ADVICE, "Советы LOOT", TaskOutcome::Failed));
        let progress = |f: f32, t: &str| {
            if let Some(task) = &task {
                task.progress(Some(f64::from(f)), Some(t.to_owned()));
            }
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sort_plugins::advice(&ctx, &input, &progress)));
        let failed = |why: String| {
            let mut a = LootAdvice::empty(sort_plugins::masterlist_info(&loot), vec![why]);
            a.checked_at = Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
            a
        };
        match result {
            Ok(Ok(a)) => {
                if let Some(task) = &task {
                    task.set_outcome(Some(TaskOutcome::Done));
                    task.set_final_detail(Some(format!(
                        "{} за {:.1} с",
                        crate::ru::count(a.items.len(), ["совет", "совета", "советов"]),
                        a.ms as f64 / 1000.0
                    )));
                }
                self.log(&format!(
                    "loot advice: {} items ({:?}) in {} ms; notes {:?}",
                    a.items.len(),
                    a.counts,
                    a.ms,
                    a.notes
                ));
                a
            }
            Ok(Err(e)) => {
                self.log(&format!("loot advice failed: {e}"));
                failed(format!("LOOT не запустился: {e}"))
            }
            Err(_) => {
                self.log("loot advice panicked");
                failed("Советы LOOT: внутренняя ошибка DXMod — нажмите «Обновить».".to_owned())
            }
        }
    }

    /// Hidden ids of the open profile.
    fn loot_hidden(&self) -> HashSet<String> {
        let Ok((inst, profile)) = self.with_session(|s| Ok((s.instance.dir.clone(), s.profile.name.clone()))) else {
            return HashSet::new();
        };
        read_hidden_all(&self.paths.data_dir).remove(&hidden_key(&inst, &profile)).unwrap_or_default().into_iter().collect()
    }

    /// `getLootAdvice`: the kept evaluation of the current list, a new one when the list or the
    /// masterlist changed or `refresh` is asked.
    pub fn get_loot_advice(&self, refresh: bool) -> AppResult<LootAdvice> {
        self.wait_ready();
        let Some(job) = self.loot_job() else {
            return Ok(LootAdvice::empty(sort_plugins::masterlist_info(&self.loot_dir()), vec![NOTE_NO_INSTANCE.to_owned()]));
        };
        let mut a = self.loot_advice_of(job, refresh);
        a.apply_hidden(&self.loot_hidden());
        Ok(a)
    }

    /// `hideLootAdvice`: «Скрыть» / «Показать» (per profile).
    pub fn hide_loot_advice(&self, id: &str, hidden: bool) -> AppResult<LootAdvice> {
        self.wait_ready();
        let job = self.loot_job().ok_or_else(|| AppError::new(NOTE_NO_INSTANCE))?;
        let mut a = self.loot_advice_of(job, false);
        if hidden && !a.items.iter().any(|i| i.id == id) {
            return Err(AppError::new("Этого совета уже нет — обновите список советов."));
        }
        let (inst, profile) = self.with_session(|s| Ok((s.instance.dir.clone(), s.profile.name.clone())))?;
        let mut all = read_hidden_all(&self.paths.data_dir);
        let key = hidden_key(&inst, &profile);
        let list = all.entry(key.clone()).or_default();
        list.retain(|x| x != id);
        if hidden {
            list.push(id.to_owned());
        }
        list.sort();
        if list.is_empty() {
            all.remove(&key);
        }
        let file = hidden_file(&self.paths.data_dir);
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| AppError::new(format!("Не удалось сохранить список скрытых советов: {e}")))?;
        }
        let data = serde_json::to_vec_pretty(&all).unwrap_or_default();
        doryx_core::fsutil::atomic_write(&file, &data)
            .map_err(|e| AppError::new(format!("Не удалось сохранить список скрытых советов: {e}")))?;
        a.apply_hidden(&self.loot_hidden());
        Ok(a)
    }

    /// `applyLootAdvice`: «Включить» (a disabled patch or requirement; its disabled mod too) or
    /// «Выключить лишний плагин». The click is the consent; refused while the game, MO2 or a tool
    /// runs; a backup of the lists and a «Машина времени» event; then the advice of the new list.
    pub fn apply_loot_advice(self: &Arc<Self>, id: &str) -> AppResult<LootAdvice> {
        self.wait_ready();
        let job = self.loot_job().ok_or_else(|| AppError::new(NOTE_NO_INSTANCE))?;
        let current = self.loot_advice_of(job, false);
        let item = current
            .items
            .iter()
            .find(|i| i.id == id)
            .ok_or_else(|| AppError::new("Этого совета уже нет — список обновился, посмотрите его ещё раз."))?;
        let (plugin, enable) = match &item.action {
            Some(AdviceAction::EnablePlugin { plugin }) => (plugin.clone(), true),
            Some(AdviceAction::DisablePlugin { plugin }) => (plugin.clone(), false),
            _ => {
                return Err(AppError::new(
                    "Этот совет DXMod не применяет сам: откройте страницу мода на Nexus или установщик.",
                ));
            }
        };
        let mut op = self.timeline_op(TimelineEventKind::Plugins);
        if let Some(r) = self.build_write_refusal(SERVICE) {
            op.discard();
            return Err(AppError::new(r));
        }
        let guard = self.begin_list_write()?;
        let enabled_mod = self.with_session_mut(|s| {
            s.instance.ensure_mo2_not_running()?;
            let mut enabled_mod = None;
            match s.plugins.plugins.iter().find(|p| eq_fold(&p.name, &plugin)) {
                Some(p) if p.active == enable => {
                    return Err(AppError::new(if enable {
                        format!("«{plugin}» уже включён — обновите советы.")
                    } else {
                        format!("«{plugin}» уже выключен — обновите советы.")
                    }));
                }
                Some(p) if p.force_loaded => {
                    return Err(AppError::new(format!("«{plugin}» — основной файл игры, его нельзя выключить.")));
                }
                Some(_) => {}
                None if enable => {
                    let m = s
                        .profile
                        .mods
                        .iter()
                        .rev()
                        .filter(|m| !m.enabled && m.kind == ModKind::Regular)
                        .find(|m| m.path.as_ref().is_some_and(|p| p.join(&plugin).is_file()))
                        .ok_or_else(|| {
                            AppError::new(format!("«{plugin}» нет ни в списке, ни в выключенных модах — обновите советы."))
                        })?;
                    enabled_mod = Some(m.name.clone());
                }
                None => return Err(AppError::new(format!("«{plugin}» уже нет в списке — обновите советы."))),
            }
            self.backup_profile_strict(s, crate::backup::reason::PLUGIN_STATE)?;
            if let Some(name) = &enabled_mod {
                let mut mods = s.profile.mods.clone();
                for m in mods.iter_mut().filter(|m| eq_fold(&m.name, name)) {
                    m.enabled = true;
                }
                s.instance.write_modlist(&s.profile.name, &mods)?;
                s.profile.mods = mods;
                s.generation += 1;
                s.rebuild_plugins();
            }
            if let Some(list) = with_plugins_active(&s.plugins, std::slice::from_ref(&plugin), enable) {
                commit_plugins(s, list)?;
            }
            Ok(enabled_mod)
        })?;
        drop(guard);
        op.set_title(if enable {
            format!("Советы LOOT: включён «{plugin}»")
        } else {
            format!("Советы LOOT: выключен лишний «{plugin}»")
        });
        let mut detail = item.title.clone();
        if let Some(m) = &enabled_mod {
            detail.push_str(&format!(". Включён мод «{m}»"));
        }
        op.set_detail(Some(detail));
        drop(op);
        self.log(&format!("loot advice applied: {id} ({} {plugin}; mod enabled: {enabled_mod:?})", if enable { "on" } else { "off" }));
        if enabled_mod.is_some() {
            self.events.mods_changed();
            self.request_rebuild();
        }
        self.sort_list_changed();
        self.plugin_archives_changed();
        self.get_loot_advice(true)
    }

    /// The preflight's Info issue «Советы LOOT: N ошибок, M патчей» from the last evaluation of
    /// the current list (never evaluates: the quick checks stay quick).
    pub(crate) fn loot_advice_preflight(&self) -> Option<Check> {
        let key = self.loot_current_key()?;
        let mut a = {
            let st = lock(&self.loot_advice.st);
            st.last.as_ref().filter(|c| c.key == key)?.advice.clone()
        };
        a.apply_hidden(&self.loot_hidden());
        if a.counts.errors + a.counts.patches == 0 {
            return None;
        }
        let mut parts = Vec::new();
        if a.counts.errors > 0 {
            parts.push(crate::ru::count(a.counts.errors, ["ошибка", "ошибки", "ошибок"]));
        }
        if a.counts.patches > 0 {
            parts.push(crate::ru::count(a.counts.patches, ["патч", "патча", "патчей"]));
        }
        let items = a
            .items
            .iter()
            .filter(|i| !i.hidden && (i.severity == AdviceSeverity::Error || i.counts_as_patch()))
            .map(|i| item(i.title.clone(), i.mod_name.as_deref(), None, Some(one_line(&i.text))))
            .collect();
        Some(
            Check::new(
                ids::LOOT_ADVICE,
                category::PLUGINS,
                "info",
                format!("Советы LOOT: {}", parts.join(", ")),
                "LOOT знает про эти моды сборки: лишние плагины, недостающие патчи и требования. Откройте «Умные \
                 патчи», чтобы посмотреть подробности, включить или скачать патч.",
            )
            .items(items),
        )
    }

    /// The heavy preflight scan finished: evaluate the advice of the current list unless it is
    /// kept already (the preflight then shows it).
    pub(crate) fn loot_advice_after_scan(&self) {
        let Some(key) = self.loot_current_key() else { return };
        {
            let st = lock(&self.loot_advice.st);
            if st.running || st.last.as_ref().is_some_and(|c| c.key == key) {
                return;
            }
        }
        if let Some(job) = self.loot_job() {
            self.loot_advice_of(job, false);
        }
    }

    /// Evaluations made so far (tests: the cache is reused).
    #[cfg(test)]
    pub(crate) fn loot_advice_evaluations(&self) -> u64 {
        lock(&self.loot_advice.st).evaluations
    }
}
