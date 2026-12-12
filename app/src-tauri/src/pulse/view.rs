//! The contract's shapes of a session (state, signals with their Russian texts, summary and
//! detail) and the pre-launch view of the newest saves. Texts follow the design note §2.4:
//! «перегружен», «растёт», «в этой сборке так уже было…» — never a promise to predict a crash.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use doryx_insight::ess::SaveFacts;
use doryx_insight::papyrus_log::{self as plog, LogSignal, Phase, Thresholds};

use super::store::{Stored, StoredDetail};
use super::{End, Live, Snap, iso, ms_of, ms_of_naive, naive_of_ms, sort_signals};
use crate::api::{
    PulseLevel, PulseLevelSource, PulseLoadNoise, PulseLogging, PulseMark, PulseMinute,
    PulseOutcome, PulsePhase, PulseRates, PulseScript, PulseSessionDetail, PulseSessionSummary,
    PulseSignal, PulseSignalId, PulseSignalLevel, PulseSnapshot, PulseSnapshotTop, PulseState,
    SaveHealth,
};
use crate::ru;
use crate::saves::doctor::{self, Build, NoBuild, STUCK_BAD, STUCK_WARN, THREADS_WARN};
use crate::saves::sources::ScriptSources;
use crate::state::Core;

/// At most this many holders / errors go to the UI.
const TOP: usize = 50;
/// A dump this recent (log time) means «перегружен» now.
const RECENT_DUMP_SECS: i64 = 300;
/// Saves of the character looked at for a growing queue.
const HISTORY: usize = 12;

/// The pre-launch view: the newest save of the active profile and its character's history.
#[derive(Default, Clone)]
pub(crate) struct Prelaunch {
    pub signals: Vec<PulseSignal>,
    pub newest: Option<Snap>,
    /// Facts of the newest character's saves before the session, oldest first.
    pub history: Vec<(std::path::PathBuf, Arc<SaveFacts>)>,
}

/// «Save35» from `Save35_2ABE283C_0_…_2_1.ess`; other names as they are.
pub(crate) fn save_name(p: &Path) -> String {
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let first = stem.split('_').next().unwrap_or(&stem);
    let lower = first.to_ascii_lowercase();
    if ["save", "autosave", "quicksave", "exitsave"]
        .iter()
        .any(|p| lower.starts_with(p))
    {
        first.to_string()
    } else {
        stem
    }
}

fn provider(sources: Option<&ScriptSources>, script: &str) -> Option<String> {
    sources?.script_provider(script).ok().flatten()
}

fn mod_text(m: Option<&str>) -> String {
    match m {
        Some(m) => format!("мод «{m}»"),
        None => "мод не определён".into(),
    }
}

fn group_name(script: &str, event: Option<&str>) -> String {
    match event {
        Some(e) if !e.is_empty() => format!("{script}.{e}"),
        _ => script.to_string(),
    }
}

/// «4 ч 01 мин» / «12 мин» / «40 с».
fn span_text(ms: i64) -> String {
    let s = (ms / 1000).max(0);
    if s < 60 {
        return format!("{s} с");
    }
    let m = s / 60;
    if m < 60 {
        return format!("{m} мин");
    }
    format!("{} ч {:02} мин", m / 60, m % 60)
}

fn snapshot_level(health: SaveHealth, f: &SaveFacts) -> PulseLevel {
    match health {
        SaveHealth::Bad => PulseLevel::Overloaded,
        SaveHealth::Warning
            if f.groups.iter().any(|g| g.suspended >= STUCK_WARN) || f.threads > THREADS_WARN =>
        {
            PulseLevel::Busy
        }
        SaveHealth::Unknown => PulseLevel::Unknown,
        _ => PulseLevel::Calm,
    }
}

/// A snapshot of a save without a session (pre-launch, the hunter).
pub(crate) fn snap_basic(p: &Path, facts: Arc<SaveFacts>, sources: Option<&ScriptSources>) -> Snap {
    let build: &dyn Build = match sources {
        Some(s) if s.data_known() => s,
        _ => &NoBuild,
    };
    let d = doctor::diagnose(&p.to_string_lossy(), &facts, None, build);
    let (health, _) = doctor::health(&d);
    let saved_ms = facts.saved_ms.unwrap_or_else(|| {
        std::fs::metadata(p)
            .ok()
            .and_then(|m| m.modified().ok())
            .map_or(0, ms_of)
    });
    let top = facts.groups.first().map(|g| PulseSnapshotTop {
        script: g.script.clone(),
        event: g.event.clone(),
        count: g.count,
        r#mod: provider(sources, &g.script),
    });
    Snap {
        file: p.to_path_buf(),
        api: PulseSnapshot {
            file: p.display().to_string(),
            at: iso(saved_ms),
            threads: facts.threads,
            suspended: facts.suspended_stacks,
            top,
            health,
        },
        level: snapshot_level(health, &facts),
        facts,
        saved_ms,
        overloaded_write: false,
        in_session: false,
    }
}

/// A snapshot of a save of the session: written while overloaded when the log showed a dump
/// in the 5 minutes before it, or the previous snapshot was «плохо».
pub(crate) fn snap_of(
    p: &Path,
    facts: Arc<SaveFacts>,
    sources: Option<&ScriptSources>,
    in_session: bool,
    live: &Live,
) -> Snap {
    let mut s = snap_basic(p, facts, sources);
    s.in_session = in_session;
    let t = naive_of_ms(s.saved_ms);
    let dumping = live
        .agg
        .last_dump
        .is_some_and(|d| d <= t + 2 && t - d <= RECENT_DUMP_SECS);
    let prev_bad = live
        .snapshots
        .iter()
        .filter(|x| x.saved_ms < s.saved_ms)
        .max_by_key(|x| x.saved_ms)
        .or(live.setup.pre.newest.as_ref())
        .is_some_and(|x| x.api.health == SaveHealth::Bad);
    s.overloaded_write = in_session && (dumping || prev_bad);
    s
}

/// The pre-launch view of the saves in `dir`. Returns the path of the newest save when its
/// facts are not cached yet (the caller parses it in the background).
pub(crate) fn prelaunch(
    core: &Core,
    dir: &Path,
    sources: Option<&ScriptSources>,
    _now: Option<i64>,
) -> (Prelaunch, Option<std::path::PathBuf>) {
    let mut files: Vec<(std::path::PathBuf, (u64, std::time::SystemTime))> = crate::saves::ess_files(dir)
        .into_iter()
        .filter_map(|p| crate::saves::stamp_of(&p).map(|s| (p, s)))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.1.1));
    let mut out = Prelaunch::default();
    let Some((newest, st)) = files.first().cloned() else {
        return (out, None);
    };
    let Some(facts) = core.saves_cached_facts(&newest, st) else {
        return (out, Some(newest));
    };
    let character = facts.character.clone();
    let mut history: Vec<(std::path::PathBuf, Arc<SaveFacts>)> = files
        .iter()
        .filter_map(|(p, st)| core.saves_cached_facts(p, *st).map(|f| (p.clone(), f)))
        .filter(|(_, f)| f.character == character && f.error.is_none())
        .take(HISTORY)
        .collect();
    history.sort_by_key(|(_, f)| f.saved_ms.unwrap_or(0));
    let snap = snap_basic(&newest, facts, sources);
    let mut signals = Vec::new();
    if let Some(s) = save_bad(&snap, sources, None) {
        signals.push(s);
    }
    let refs: Vec<&SaveFacts> = history.iter().map(|(_, f)| f.as_ref()).collect();
    if let Some(s) = queue_signal(&refs, &history.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(), sources, None) {
        signals.push(s);
    }
    out.signals = signals;
    out.newest = Some(snap);
    out.history = history;
    (out, None)
}

/// Whether the newest save before Unix ms `ms` (cached facts) was «плохо».
pub(crate) fn bad_save_before(core: &Core, dir: &Path, ms: i64) -> bool {
    let sources = core.saves_sources_now();
    let mut best: Option<(i64, std::path::PathBuf, Arc<SaveFacts>)> = None;
    for p in crate::saves::ess_files(dir) {
        let Some(st) = crate::saves::stamp_of(&p) else { continue };
        let Some(f) = core.saves_cached_facts(&p, st) else { continue };
        let t = f.saved_ms.unwrap_or_else(|| ms_of(st.1));
        if t <= ms && best.as_ref().is_none_or(|b| t > b.0) {
            best = Some((t, p, f));
        }
    }
    best.is_some_and(|(_, p, f)| snap_basic(&p, f, sources.as_deref()).api.health == SaveHealth::Bad)
}

fn signal(
    id: PulseSignalId,
    level: PulseSignalLevel,
    title: String,
    detail: String,
    scripts: Vec<String>,
    save: Option<String>,
    at: String,
) -> PulseSignal {
    PulseSignal {
        id,
        level,
        title,
        detail,
        scripts,
        save,
        at,
    }
}

/// `save-bad` of a snapshot that is «плохо».
fn save_bad(s: &Snap, sources: Option<&ScriptSources>, at: Option<String>) -> Option<PulseSignal> {
    if s.api.health != SaveHealth::Bad {
        return None;
    }
    let name = save_name(&s.file);
    let f = &s.facts;
    let top = f.groups.iter().filter(|g| g.suspended > 0).max_by_key(|g| g.suspended);
    let detail = match top {
        Some(g) if f.suspended_stacks > 0 => {
            let m = provider(sources, &g.script);
            format!(
                "В сейве «{name}» {} {} ({} ×{}, {}). Если загрузить его, Papyrus будет перегружен \
                 с первой минуты — по журналу это может быть не видно.",
                f.suspended_stacks,
                ru::plural(f.suspended_stacks as usize, ["зависший стек", "зависших стека", "зависших стеков"]),
                group_name(&g.script, g.event.as_deref()),
                g.suspended,
                mod_text(m.as_deref()),
            )
        }
        _ => format!(
            "«Доктор сейвов» считает сейв «{name}» плохим ({} {}). Загружать его без проверки не \
             стоит — откройте его в «Докторе сейвов».",
            f.threads,
            ru::plural(f.threads as usize, ["поток", "потока", "потоков"])
        ),
    };
    Some(signal(
        PulseSignalId::SaveBad,
        PulseSignalLevel::Danger,
        format!("Сейв «{name}» перегружен"),
        detail,
        top.map(|g| vec![group_name(&g.script, g.event.as_deref())]).unwrap_or_default(),
        Some(s.file.display().to_string()),
        at.unwrap_or_else(|| iso(s.saved_ms)),
    ))
}

/// `queue-growth` over a character's saves (`files` parallel to `saves`, oldest first).
fn queue_signal(
    saves: &[&SaveFacts],
    files: &[std::path::PathBuf],
    sources: Option<&ScriptSources>,
    at: Option<String>,
) -> Option<PulseSignal> {
    let g = plog::queue_growth(saves, STUCK_WARN).into_iter().next()?;
    let a = *g.counts.first()?;
    let b = *g.counts.last()?;
    let dur = match (g.from_ms, g.to_ms) {
        (Some(x), Some(y)) => span_text(y - x),
        _ => "несколько сейвов".into(),
    };
    let name = group_name(&g.script, g.event.as_deref());
    let m = provider(sources, &g.script);
    let newest = g.saves.last().and_then(|&i| files.get(i)).cloned();
    Some(signal(
        PulseSignalId::QueueGrowth,
        if b >= STUCK_BAD {
            PulseSignalLevel::Danger
        } else {
            PulseSignalLevel::Warning
        },
        format!("Очередь {name} растёт от сейва к сейву"),
        format!(
            "Очередь {name} растёт от сейва к сейву: ×{a} → ×{b} за {dur} ({} {} подряд), а поток \
             этого мода ({}), который её держит, ещё работает. Сама она не рассосётся. «Доктор \
             сейвов» может остановить этот поток.",
            g.counts.len(),
            ru::plural(g.counts.len(), ["сейв", "сейва", "сейвов"]),
            mod_text(m.as_deref()),
        ),
        vec![name],
        newest.map(|p| p.display().to_string()),
        at.unwrap_or_else(|| g.to_ms.map(iso).unwrap_or_default()),
    ))
}

/// The idle state: before a game.
pub(crate) fn idle(pre: &Prelaunch, logging: PulseLogging) -> PulseState {
    let mut signals = pre.signals.clone();
    if logging == PulseLogging::Off {
        signals.push(logging_off(String::new()));
    }
    sort_signals(&mut signals);
    let (level, source) = match &pre.newest {
        Some(s) if s.level != PulseLevel::Unknown => (s.level, Some(PulseLevelSource::Save)),
        _ => (PulseLevel::Unknown, None),
    };
    let message = match &pre.newest {
        Some(s) if s.api.health == SaveHealth::Bad => format!(
            "Игра не запущена. Последний сейв «{}» перегружен — загляните в сигналы перед игрой.",
            save_name(&s.file)
        ),
        Some(s) => format!(
            "Игра не запущена. Последний сейв «{}»: {} {}, зависших {}.",
            save_name(&s.file),
            s.api.threads,
            ru::plural(s.api.threads as usize, ["поток", "потока", "потоков"]),
            s.api.suspended
        ),
        None => "Игра не запущена.".into(),
    };
    PulseState {
        session_id: None,
        phase: PulsePhase::Idle,
        level,
        level_source: source,
        started_at: None,
        log_opened_at: None,
        launched_by: None,
        logging,
        live: false,
        rates: PulseRates::default(),
        minutes: Vec::new(),
        holders: Vec::new(),
        errors: Vec::new(),
        snapshots: pre.newest.iter().map(|s| s.api.clone()).collect(),
        signals,
        message,
    }
}

fn logging_off(at: String) -> PulseSignal {
    signal(
        PulseSignalId::LoggingOff,
        PulseSignalLevel::Info,
        "Журнал Papyrus выключен".into(),
        "Журнал Papyrus выключен — «Пульс» видит только сейвы и журналы вылетов. Включить?".into(),
        Vec::new(),
        None,
        at,
    )
}

/// The phase of a session now.
pub(crate) fn phase(l: &Live) -> PulsePhase {
    if l.identity.is_none() {
        return PulsePhase::WaitingLog;
    }
    match l.agg.phase_at(naive_of_ms(super::now_ms())) {
        Phase::Waiting | Phase::MainMenu => PulsePhase::MainMenu,
        Phase::Frozen => {
            let freeze = l.agg.open_window().map_or(i64::MAX, |w| w.freeze);
            if l
                .save_times
                .iter()
                .any(|(_, ms)| naive_of_ms(*ms) >= freeze - 2)
            {
                PulsePhase::Saving
            } else {
                PulsePhase::Loading
            }
        }
        Phase::PostLoad | Phase::Playing => PulsePhase::Playing,
    }
}

/// The level the log shows.
fn log_level(l: &Live) -> PulseLevel {
    let a = &l.agg;
    if l.identity.is_none() || a.entries == 0 {
        return PulseLevel::Unknown;
    }
    let now = a.last_ts.unwrap_or(0);
    match a.last_dump {
        Some(d) if now - d <= RECENT_DUMP_SECS => PulseLevel::Overloaded,
        Some(_) => PulseLevel::Busy,
        None => PulseLevel::Calm,
    }
}

/// The snapshot that tells the save side: the newest save of the session, else — once a save was
/// loaded — the newest save before the session (most likely the one loaded).
fn relevant_snap(l: &Live) -> Option<&Snap> {
    l.snapshots
        .iter()
        .filter(|s| s.in_session)
        .max_by_key(|s| s.saved_ms)
        .or_else(|| {
            (l.agg.loads().count() > 0)
                .then_some(l.setup.pre.newest.as_ref())
                .flatten()
        })
}

fn fuse(log: PulseLevel, save: Option<PulseLevel>) -> (PulseLevel, Option<PulseLevelSource>) {
    let save = save.unwrap_or(PulseLevel::Unknown);
    match (log, save) {
        (PulseLevel::Unknown, PulseLevel::Unknown) => (PulseLevel::Unknown, None),
        (l, s) if l == s => (l, Some(PulseLevelSource::Both)),
        (l, s) if l > s => (l, Some(PulseLevelSource::Log)),
        (_, s) => (s, Some(PulseLevelSource::Save)),
    }
}

fn holders(l: &Live) -> Vec<PulseScript> {
    let src = l.sources();
    let mut out: Vec<PulseScript> = Vec::new();
    let play_errors = |script: &str| -> u32 {
        l.agg
            .counters
            .values()
            .filter(|c| c.script.eq_ignore_ascii_case(script))
            .map(|c| c.play)
            .sum()
    };
    for h in l.agg.holders_sorted().into_iter().take(TOP) {
        out.push(PulseScript {
            script: h.script.clone(),
            event: (!h.function.is_empty()).then(|| h.function.clone()),
            r#mod: provider(src, &h.script),
            plugin: None,
            dumps: h.stacks.max(h.summary),
            dump_share: (l.agg.dump_share(h) * 1000.0).round() / 1000.0,
            suspended: None,
            errors: play_errors(&h.script),
            every_sec: None,
            sample: None,
            is_new: false,
        });
    }
    if let Some(s) = relevant_snap(l) {
        for g in s.facts.groups.iter().filter(|g| g.suspended > 0).take(TOP) {
            let key = group_name(&g.script, g.event.as_deref()).to_lowercase();
            match out
                .iter_mut()
                .find(|p| group_name(&p.script, p.event.as_deref()).to_lowercase() == key)
            {
                Some(p) => p.suspended = Some(g.suspended),
                None => out.push(PulseScript {
                    script: g.script.clone(),
                    event: g.event.clone(),
                    r#mod: provider(src, &g.script),
                    plugin: None,
                    dumps: 0,
                    dump_share: 0.0,
                    suspended: Some(g.suspended),
                    errors: play_errors(&g.script),
                    every_sec: None,
                    sample: None,
                    is_new: false,
                }),
            }
        }
    }
    out.sort_by(|a, b| {
        b.dumps
            .cmp(&a.dumps)
            .then(b.suspended.unwrap_or(0).cmp(&a.suspended.unwrap_or(0)))
    });
    out.truncate(TOP);
    out
}

fn errors(l: &Live) -> Vec<PulseScript> {
    let src = l.sources();
    let prev = l.setup.prev.as_ref().filter(|p| !p.kinds.is_empty());
    // One row per script.function (its kinds of errors together, the biggest kind's sample).
    let mut rows: Vec<PulseScript> = Vec::new();
    let all = l.agg.play_errors_sorted().into_iter().map(|c| PulseScript {
            script: if c.script.is_empty() {
                NO_SCRIPT.into()
            } else {
                c.script.clone()
            },
            event: c.function.clone(),
            r#mod: if c.script.is_empty() { None } else { provider(src, &c.script) },
            plugin: c
                .form
                .and_then(|f| plog::plugin_of_form(f, &l.full, &l.light))
                .map(str::to_string),
            dumps: 0,
            dump_share: 0.0,
            suspended: None,
            errors: c.play,
            every_sec: plog::regular_period(c),
            sample: c.samples.first().cloned(),
            is_new: prev.is_some_and(|p| !p.kinds.contains(&plog::kind_of(c.category, &c.script))),
    });
    for e in all {
        let key = |p: &PulseScript| (p.script.to_lowercase(), p.event.as_deref().map(str::to_lowercase));
        match rows.iter_mut().find(|r| key(r) == key(&e)) {
            Some(r) => {
                r.errors += e.errors;
                r.is_new |= e.is_new;
                r.plugin = r.plugin.take().or(e.plugin);
                r.every_sec = r.every_sec.or(e.every_sec);
            }
            None => rows.push(e),
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.errors));
    rows.truncate(TOP);
    rows
}

/// «1 раз» / «2 раза» / «5 раз».
fn times(n: usize) -> String {
    format!("{n} {}", ru::plural(n, ["раз", "раза", "раз"]))
}

fn crash_dates(ms: &[i64]) -> String {
    let mut v: Vec<String> = ms.iter().map(|m| crate::timeline::short_time(*m)).collect();
    v.dedup();
    if v.len() > 4 {
        let n = v.len();
        v = v[n - 4..].to_vec();
        v.insert(0, "…".into());
    }
    v.join(", ")
}

fn signals(l: &mut Live) -> Vec<PulseSignal> {
    let mut out: Vec<PulseSignal> = Vec::new();
    let at_naive = |t: i64| iso(ms_of_naive(t));
    let started = iso(l.started_ms);
    if l.setup.logging == Some(PulseLogging::Off) {
        out.push(logging_off(started.clone()));
    }
    let prev_dumps = l.setup.prev.as_ref().map(|p| p.dumps);
    let src = l.setup.sources.clone();
    let src = src.as_deref();
    let timeout = l.setup.dump_timeout_ms.unwrap_or(5_000) / 1000;
    for s in plog::log_signals(&l.agg, prev_dumps, &Thresholds::default()) {
        match s {
            LogSignal::StackDumps {
                dumps,
                first,
                minutes,
                sustained,
                more_than_prev,
                danger,
                ..
            } => {
                let at = l.first_seen("stack-dumps", at_naive(first));
                out.push(signal(
                    PulseSignalId::StackDumps,
                    PulseSignalLevel::Warning,
                    "Papyrus перегружен".into(),
                    format!(
                        "Papyrus перегружен: движок скриптов {} сбросил в журнал зависшие стеки за {minutes} \
                         мин. Это значит, что скрипты не успевают отработать дольше {} подряд.",
                        times(dumps as usize),
                        ru::count(timeout as usize, ["секунды", "секунд", "секунд"])
                    ),
                    Vec::new(),
                    None,
                    at,
                ));
                if danger {
                    let (title, mut d) = match (sustained, more_than_prev) {
                        // The sustained run: at least 30 a minute, never a rate that rounds to 0.
                        (Some((m, rate)), more) => {
                            let mut d = format!(
                                "Перегрузка держится уже {m} мин ({} в минуту)",
                                ru::count(rate.round().max(1.0) as usize, ["дамп", "дампа", "дампов"])
                            );
                            if let Some(p) = more {
                                d.push_str(&format!(", больше, чем в прошлой игре ({p})"));
                            }
                            (format!("Перегрузка Papyrus держится {m} мин"), d)
                        }
                        // Only «more than the previous game»: the count, not a rate.
                        (None, Some(p)) => (
                            "Дампов больше, чем в прошлой игре".to_string(),
                            format!(
                                "С первого дампа прошло {minutes} мин, всего {} — больше, чем в прошлой \
                                 игре ({p})",
                                ru::count(dumps as usize, ["дамп", "дампа", "дампов"])
                            ),
                        ),
                        (None, None) => (
                            "Papyrus перегружен".to_string(),
                            format!(
                                "С первого дампа прошло {minutes} мин, всего {}",
                                ru::count(dumps as usize, ["дамп", "дампа", "дампов"])
                            ),
                        ),
                    };
                    d.push('.');
                    let k = l.setup.overload_crashes.len();
                    if k > 0 {
                        // Crash Logger's «Overstressed + frozen VM»: during a save or a load.
                        d.push_str(&format!(
                            " В этой сборке в таком состоянии игра уже падала при сохранении или \
                             загрузке: {} ({}).",
                            times(k),
                            crash_dates(&l.setup.overload_crashes)
                        ));
                    }
                    d.push_str(" Предсказать вылет нельзя. Если сохраняетесь, то в новый слот, не поверх старого.");
                    let at = l.first_seen("stack-dumps-danger", iso(super::now_ms()));
                    out.push(signal(
                        PulseSignalId::StackDumps,
                        PulseSignalLevel::Danger,
                        title,
                        d,
                        Vec::new(),
                        None,
                        at,
                    ));
                }
            }
            LogSignal::Dominant {
                script,
                function,
                share,
                at,
            } => {
                let name = group_name(&script, Some(&function));
                let m = provider(src, &script);
                let at = l.first_seen(&format!("dominant:{}", name.to_lowercase()), at_naive(at));
                out.push(signal(
                    PulseSignalId::DominantEvent,
                    PulseSignalLevel::Warning,
                    format!("Главный в очереди — {name}"),
                    format!(
                        "Чаще всего в очереди — {name} ({} % дампов), {}.",
                        (share * 100.0).round() as u32,
                        mod_text(m.as_deref())
                    ),
                    vec![name],
                    None,
                    at,
                ));
            }
            LogSignal::Repeat { key, every, count: _, at } => {
                let Some(c) = l.agg.counters.get(&key) else { continue };
                let script = c.script.clone();
                let sample = c.samples.first().cloned().unwrap_or_default();
                let name = group_name(&script, c.function.as_deref());
                let m = provider(src, &script);
                let at = l.first_seen(&format!("repeat:{}", name.to_lowercase()), at_naive(at));
                out.push(signal(
                    PulseSignalId::RepeatOffender,
                    PulseSignalLevel::Info,
                    format!("{script} повторяет одну ошибку"),
                    format!(
                        "{script} ({}) каждые ~{every} с пишет одну и ту же ошибку: «{sample}». Обычно \
                         это шум, а не причина вылета.",
                        mod_text(m.as_deref())
                    ),
                    vec![name],
                    None,
                    at,
                ));
            }
            LogSignal::LoadNoise { entries, seconds, at } => {
                let at = l.first_seen(&format!("load-noise:{at}"), at_naive(at));
                out.push(signal(
                    PulseSignalId::LoadNoise,
                    PulseSignalLevel::Info,
                    "Шум загрузки сейва".into(),
                    format!(
                        "Загрузка сейва: {} за {seconds} с. Это обычный шум загрузки (свойства, которых \
                         уже нет в скриптах, проверки модов) — на вылеты он не указывает.",
                        ru::count(entries as usize, ["строка", "строки", "строк"])
                    ),
                    Vec::new(),
                    None,
                    at,
                ));
            }
            LogSignal::SaveWriteFailed { at } => {
                let prev = newest_whole_save(l);
                let at = l.first_seen("save-write-failed", at_naive(at));
                out.push(signal(
                    PulseSignalId::SaveFailed,
                    PulseSignalLevel::Danger,
                    "Сейв записан не полностью".into(),
                    format!(
                        "Игра написала в журнал «Failed to write suspended stack to save game»: часть \
                         стеков Papyrus не попала в сейв. Последний целый сейв — «{prev}»."
                    ),
                    Vec::new(),
                    None,
                    at,
                ));
            }
        }
    }
    for (name, ms) in l.failed_tmp.clone() {
        let prev = newest_whole_save(l);
        let base = name
            .trim_end_matches(".tmp")
            .trim_end_matches(".TMP")
            .trim_end_matches(".ess")
            .trim_end_matches(".ESS")
            .to_string();
        let at = l.first_seen(&format!("tmp:{name}"), iso(ms));
        out.push(signal(
            PulseSignalId::SaveFailed,
            PulseSignalLevel::Danger,
            "Игра не смогла записать сейв".into(),
            format!(
                "Игра не смогла записать сейв: в папке остался пустой «{base}.ess.tmp». Последний \
                 целый сейв — «{prev}»."
            ),
            Vec::new(),
            None,
            at,
        ));
    }
    let snaps: Vec<Snap> = l.snapshots.iter().filter(|s| s.in_session).cloned().collect();
    for s in &snaps {
        if s.overloaded_write {
            let name = save_name(&s.file);
            out.push(signal(
                PulseSignalId::SavedOverloaded,
                PulseSignalLevel::Warning,
                format!("Сейв «{name}» записан при перегрузке"),
                format!(
                    "Сейв «{name}» записан, пока Papyrus был перегружен. Он может унести перегрузку в \
                     следующую игру — проверьте его в «Докторе сейвов»."
                ),
                Vec::new(),
                Some(s.file.display().to_string()),
                iso(s.saved_ms),
            ));
        }
    }
    let bad = snaps
        .iter()
        .max_by_key(|s| s.saved_ms)
        .or(l.setup.pre.newest.as_ref())
        .and_then(|s| save_bad(s, src, None));
    out.extend(bad);
    // A queue growing over the character's saves: before the session and in it.
    let character = snaps
        .iter()
        .max_by_key(|s| s.saved_ms)
        .map(|s| s.facts.character.clone())
        .or_else(|| l.setup.pre.newest.as_ref().map(|s| s.facts.character.clone()));
    if let Some(ch) = character {
        let mut all: Vec<(std::path::PathBuf, Arc<SaveFacts>, i64)> = l
            .setup
            .pre
            .history
            .iter()
            .map(|(p, f)| (p.clone(), f.clone(), f.saved_ms.unwrap_or(0)))
            .collect();
        for s in &snaps {
            if !all.iter().any(|(p, _, _)| p == &s.file) {
                all.push((s.file.clone(), s.facts.clone(), s.saved_ms));
            }
        }
        all.retain(|(_, f, _)| f.character == ch && f.error.is_none());
        all.sort_by_key(|x| x.2);
        let refs: Vec<&SaveFacts> = all.iter().map(|(_, f, _)| f.as_ref()).collect();
        let files: Vec<std::path::PathBuf> = all.iter().map(|(p, _, _)| p.clone()).collect();
        out.extend(queue_signal(&refs, &files, src, None));
    }
    if let Some(prev) = l.setup.prev.clone().filter(|p| !p.kinds.is_empty()) {
        let kinds: HashSet<String> = l.agg.kinds().into_iter().collect();
        let mut new: Vec<&String> = kinds.difference(&prev.kinds).collect();
        new.sort();
        if !new.is_empty() {
            let sample = l
                .agg
                .counters
                .values()
                .find(|c| plog::kind_of(c.category, &c.script) == *new[0])
                .and_then(|c| c.samples.first().cloned());
            let at = l.first_seen("new-errors", iso(super::now_ms()));
            out.push(new_errors_signal(new.len(), sample.as_deref(), at));
        }
    }
    if l.end.is_some() && l.identity.is_none() && l.setup.logging != Some(PulseLogging::Off) {
        out.push(signal(
            PulseSignalId::LogMissing,
            PulseSignalLevel::Info,
            "Журнала этой игры нет".into(),
            "Журнал Papyrus этой игры не появился: игра закрылась раньше, чем запустился движок \
             скриптов (он стартует примерно через 90 с после запуска)."
                .into(),
            Vec::new(),
            None,
            iso(l.end.as_ref().map_or(l.started_ms, |e| e.ended_ms)),
        ));
    }
    sort_signals(&mut out);
    out
}

/// The `new-errors` signal: `n` kinds of errors the previous play session did not have.
fn new_errors_signal(n: usize, sample: Option<&str>, at: String) -> PulseSignal {
    signal(
        PulseSignalId::NewErrors,
        PulseSignalLevel::Info,
        NEW_ERRORS_TITLE.into(),
        new_errors_text(n, sample),
        Vec::new(),
        None,
        at,
    )
}

const NEW_ERRORS_TITLE: &str = "Новые ошибки по сравнению с прошлой игрой";
/// The rows of errors without a script.
const NO_SCRIPT: &str = "(без скрипта)";

fn new_errors_text(n: usize, sample: Option<&str>) -> String {
    let kinds = ru::count(n, ["вид ошибок", "вида ошибок", "видов ошибок"]);
    match sample.filter(|s| !s.is_empty()) {
        Some(s) => format!("Новое по сравнению с прошлой игрой: {kinds}, например «{s}»."),
        None => format!("Новое по сравнению с прошлой игрой: {kinds}."),
    }
}

/// The error kind of a stored row (its sample's category with its script); `None` without a
/// sample.
fn row_kind(r: &PulseScript) -> Option<String> {
    let sample = r.sample.as_deref()?;
    let script = if r.script == NO_SCRIPT { "" } else { r.script.as_str() };
    Some(plog::kind_of(plog::classify(sample), script))
}

/// Whether a stored row has an error kind `base` did not have. The stored kinds are per category
/// and script, the rows per script.function: when the row's script has several kinds, the row's
/// own sample (its biggest kind) decides.
fn row_is_new(r: &PulseScript, kinds: &[String], base: &HashSet<String>) -> bool {
    let script = if r.script == NO_SCRIPT { String::new() } else { r.script.to_lowercase() };
    let of_script: Vec<&String> = kinds
        .iter()
        .filter(|k| k.split_once('|').is_some_and(|(_, s)| s == script))
        .collect();
    match row_kind(r) {
        Some(k) if of_script.len() > 1 && of_script.contains(&&k) => !base.contains(&k),
        _ => of_script.iter().any(|k| !base.contains(*k)),
    }
}

/// «Новые ошибки» of a stored session made again against `base` (the error kinds of the
/// previous play session; `None` or empty: no comparison) from the session's stored kinds: the
/// count, the rows' marks and the `new-errors` signal (its time kept; a signal that was not
/// there gets `at`). Only when the count differs (16.11 23:48: 273 against the main-menu-only
/// 18:45, 11 against 17:35), so a session measured right stays byte for byte. Returns whether
/// anything changed.
pub(crate) fn renew_new_errors(d: &mut StoredDetail, base: Option<&HashSet<String>>, at: &str) -> bool {
    let base = base.filter(|b| !b.is_empty());
    let mut new: Vec<&String> = match base {
        Some(b) => d.kinds.iter().filter(|k| !b.contains(*k)).collect(),
        None => Vec::new(),
    };
    new.sort();
    new.dedup();
    let count = new.len() as u32;
    if count == d.detail.summary.new_error_kinds {
        return false;
    }
    let kinds = d.kinds.clone();
    for r in &mut d.detail.errors {
        r.is_new = base.is_some_and(|b| row_is_new(r, &kinds, b));
    }
    let pos = d.detail.signals.iter().position(|s| s.id == PulseSignalId::NewErrors);
    if new.is_empty() {
        if let Some(i) = pos {
            d.detail.signals.remove(i);
        }
    } else {
        // An example of a new kind from the stored rows (the first new kind that has one).
        let sample = new.iter().find_map(|k| {
            d.detail
                .errors
                .iter()
                .find(|r| row_kind(r).as_ref() == Some(*k))
                .and_then(|r| r.sample.clone())
        });
        match pos {
            Some(i) => d.detail.signals[i].detail = new_errors_text(new.len(), sample.as_deref()),
            None => {
                d.detail
                    .signals
                    .push(new_errors_signal(new.len(), sample.as_deref(), at.to_string()));
                sort_signals(&mut d.detail.signals);
            }
        }
    }
    d.detail.summary.new_error_kinds = count;
    true
}

fn newest_whole_save(l: &Live) -> String {
    l.save_times
        .iter()
        .filter(|(p, _)| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ess")))
        .max_by_key(|(_, ms)| *ms)
        .map(|(p, _)| save_name(p))
        .or_else(|| l.setup.pre.newest.as_ref().map(|s| save_name(&s.file)))
        .unwrap_or_else(|| "не найден".into())
}

fn minutes(l: &Live) -> Vec<PulseMinute> {
    let crashed = l
        .end
        .as_ref()
        .is_some_and(|e| e.outcome == PulseOutcome::Crash);
    let n = l.agg.minutes.len();
    l.agg
        .minutes
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let mut marks = Vec::new();
            if m.load {
                marks.push(PulseMark::Load);
            }
            if m.save {
                marks.push(PulseMark::Save);
            }
            if crashed && i + 1 == n {
                marks.push(PulseMark::Crash);
            }
            PulseMinute {
                at: iso(ms_of_naive(m.start)),
                lines: m.lines,
                errors: m.errors,
                dumps: m.dumps,
                marks,
            }
        })
        .collect()
}

fn message(l: &Live, phase: PulsePhase, level: PulseLevel, source: Option<PulseLevelSource>) -> String {
    if l.identity.is_some() && !l.live_read {
        return "Журнал сейчас занят — прочитаю его после игры.".into();
    }
    if l.launched_by == crate::api::PulseLaunchedBy::Other
        && matches!(phase, PulsePhase::WaitingLog | PulsePhase::MainMenu)
    {
        return "Игра запущена не из DXMod: «Пульс» читает журнал, но не знает, с каким профилем она \
                запущена; моды показаны по текущей сборке."
            .into();
    }
    let a = &l.agg;
    match phase {
        PulsePhase::WaitingLog => {
            if l.setup.logging == Some(PulseLogging::Off) {
                "Журнал Papyrus выключен — «Пульс» следит только за сейвами и журналами вылетов.".into()
            } else {
                "Ждём журнал Papyrus: движок скриптов запускается примерно через 90 с после старта игры."
                    .into()
            }
        }
        PulsePhase::MainMenu => format!(
            "Главное меню: {} журнала.",
            ru::count(a.entries as usize, ["строка", "строки", "строк"])
        ),
        PulsePhase::Loading => "Загрузка сейва…".into(),
        PulsePhase::Saving => "Сохранение…".into(),
        _ => match (level, source) {
            (PulseLevel::Overloaded, Some(PulseLevelSource::Save)) => {
                let name = relevant_snap(l).map(|s| save_name(&s.file)).unwrap_or_default();
                format!("Papyrus перегружен по сейву «{name}»: зависшие стеки в нём не видны в журнале.")
            }
            (PulseLevel::Overloaded, _) => format!(
                "Papyrus перегружен: {} стеков за сеанс.",
                ru::count(a.dumps as usize, ["дамп", "дампа", "дампов"])
            ),
            (PulseLevel::Busy, _) => format!(
                "Есть нагрузка: {} стеков за сеанс, последний — больше 5 минут назад.",
                ru::count(a.dumps as usize, ["дамп", "дампа", "дампов"])
            ),
            _ => {
                let (lines, errs, _) = a.rates(a.last_ts.unwrap_or(0), 5);
                format!(
                    "Спокойно: {:.0} строк и {:.0} ошибок в минуту за последние 5 минут игры.",
                    lines, errs
                )
            }
        },
    }
}

/// The state of a running session.
pub(crate) fn state(l: &mut Live, _now: i64) -> PulseState {
    let phase = phase(l);
    let log = log_level(l);
    let save = relevant_snap(l).map(|s| s.level);
    let (level, source) = fuse(log, save);
    if level > l.max_level {
        l.max_level = level;
    }
    let (lp, ep, dp) = if l.identity.is_some() {
        l.agg.rates(l.agg.last_ts.unwrap_or(0), 5)
    } else {
        (0.0, 0.0, 0.0)
    };
    let round = |x: f64| (x * 10.0).round() / 10.0;
    let mut snapshots: Vec<PulseSnapshot> = l
        .snapshots
        .iter()
        .filter(|s| s.in_session)
        .map(|s| s.api.clone())
        .collect();
    if l.agg.loads().count() > 0
        && let Some(p) = &l.setup.pre.newest
        && !snapshots.iter().any(|s| s.file == p.api.file)
    {
        snapshots.insert(0, p.api.clone());
    }
    let signals = signals(l);
    PulseState {
        session_id: (l.id.is_some() || l.agg.opened.is_some()).then(|| l.session_id()),
        phase,
        level,
        level_source: source,
        started_at: Some(iso(l.started_ms)),
        log_opened_at: l.agg.opened.map(|t| iso(ms_of_naive(t))),
        launched_by: Some(l.launched_by),
        logging: l.setup.logging.unwrap_or(if l.identity.is_some() {
            PulseLogging::On
        } else {
            PulseLogging::Unknown
        }),
        live: l.live_read && l.identity.is_some(),
        rates: PulseRates {
            lines_per_min: round(lp),
            errors_per_min: round(ep),
            dumps_per_min: round(dp),
        },
        minutes: minutes(l),
        holders: holders(l),
        errors: errors(l),
        snapshots,
        signals,
        message: message(l, phase, level, source),
    }
}

/// The text of a finished session.
pub(crate) fn ended_message(s: &Stored) -> String {
    let dur = s
        .ended_ms
        .map(|e| span_text(e - s.started_ms))
        .unwrap_or_else(|| "?".into());
    let outcome = match s.summary.outcome {
        PulseOutcome::Crash => "вылет",
        PulseOutcome::Ok => "без вылета",
        PulseOutcome::Unknown => "итог неясен",
    };
    let level = match s.summary.level {
        PulseLevel::Overloaded => "Papyrus был перегружен",
        PulseLevel::Busy => "была нагрузка",
        PulseLevel::Calm => "спокойно",
        PulseLevel::Unknown => "нет данных",
    };
    format!("Игра закончена: {dur}, {outcome}; {level}.")
}

/// The summary and the detail of a finished session.
pub(crate) fn finish(l: &mut Live) -> (Stored, StoredDetail) {
    let st = state(l, super::now_ms());
    let id = l.session_id();
    let end = l.end.clone().unwrap_or(End {
        ended_ms: super::now_ms(),
        outcome: PulseOutcome::Unknown,
        crash_log: None,
    });
    let a = &l.agg;
    let holders = st.holders.clone();
    let top = holders
        .first()
        .filter(|h| h.dumps > 0 || h.suspended.is_some_and(|s| s >= STUCK_WARN))
        .cloned();
    let top_text = top.as_ref().map(|h| match &h.r#mod {
        Some(m) => format!("{} ({m})", group_name(&h.script, h.event.as_deref())),
        None => group_name(&h.script, h.event.as_deref()),
    });
    let kinds = a.kinds();
    let new_kinds = l
        .setup
        .prev
        .as_ref()
        .filter(|p| !p.kinds.is_empty())
        .map_or(0, |p| kinds.iter().filter(|k| !p.kinds.contains(*k)).count() as u32);
    let in_session = l.snapshots.iter().filter(|s| s.in_session).count();
    let saves = (l.save_times.len().max(in_session) as u32).max(a.saves().count() as u32);
    let summary = PulseSessionSummary {
        id: id.clone(),
        timeline_event_id: l.timeline_event_id.clone(),
        profile: l.profile.clone(),
        launched_by: l.launched_by,
        started_at: iso(l.started_ms),
        ended_at: Some(iso(end.ended_ms)),
        outcome: end.outcome,
        crash_id: end
            .crash_log
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned()),
        level: l.max_level,
        loads: a.loads().count() as u32,
        saves,
        lines: a.entries,
        error_count: a.play_errors,
        dumps: a.dumps,
        max_dumps_per_min: a.max_dumps_per_minute(),
        max_suspended: l
            .snapshots
            .iter()
            .filter(|s| s.in_session)
            .map(|s| s.facts.suspended_stacks)
            .max(),
        top_holder: top,
        new_error_kinds: new_kinds,
        log_archived: false,
        try_on: None,
    };
    let detail = PulseSessionDetail {
        summary: summary.clone(),
        minutes: st.minutes,
        holders,
        errors: st.errors,
        snapshots: st.snapshots,
        signals: st.signals,
        load_noise: a
            .loads()
            .filter(|w| w.thaw.is_some())
            .map(|w| PulseLoadNoise {
                entries: w.entries,
                seconds: w.seconds().max(0) as u32,
            })
            .collect(),
    };
    let stored = Stored {
        summary,
        folder: store_folder(&id),
        started_ms: l.started_ms,
        ended_ms: Some(end.ended_ms),
        hunt_step: l.hunt_step,
        log_key: l.identity.as_ref().map(|i| i.first_line.clone()),
        top_holder_text: top_text,
        bytes: 0,
        rebound_from: None,
    };
    let baseline = l.setup.prev.as_ref().and_then(|p| p.kinds_from.clone());
    (stored, StoredDetail { detail, kinds, baseline })
}

fn store_folder(id: &str) -> String {
    super::store::folder_of(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_spans() {
        assert_eq!(
            save_name(Path::new(r"C:\s\Save35_2ABE283C_0_D09BD183_RiverwoodRiverwoodTrader_000134_20261113220634_2_1.ess")),
            "Save35"
        );
        assert_eq!(save_name(Path::new(r"C:\s\my save.ess")), "my save");
        assert_eq!(span_text(14_460_000), "4 ч 01 мин");
        assert_eq!(span_text(720_000), "12 мин");
        assert_eq!(times(2), "2 раза");
        assert_eq!(fuse(PulseLevel::Calm, Some(PulseLevel::Overloaded)), (PulseLevel::Overloaded, Some(PulseLevelSource::Save)));
        assert_eq!(fuse(PulseLevel::Busy, Some(PulseLevel::Busy)), (PulseLevel::Busy, Some(PulseLevelSource::Both)));
        assert_eq!(fuse(PulseLevel::Unknown, None), (PulseLevel::Unknown, None));
        assert_eq!(fuse(PulseLevel::Calm, None), (PulseLevel::Calm, Some(PulseLevelSource::Log)));
    }
}
