//! «Доктор сейвов»: the diagnosis of one save from its facts (`doryx_insight::ess::SaveFacts`)
//! and the current build (which scripts still have a `.pex`, which plugins are enabled), with
//! honest Russian texts. Pure: no files, no session.
//!
//! Health thresholds (chosen from the owner's 41 real saves and ReSaver's `Worrier`):
//! * ReSaver's `Worrier` warns «Stack count … may indicate a serious problem, but it can also
//!   just mean that Papyrus is overloaded» above 50 stacks or 150 frames (the frames of every
//!   stack plus the suspended stacks); above 200 stacks or 1000 frames it only adds the two
//!   most frequent frames to that warning. A stack of 100 frames or more is its separate «Stack
//!   depth» warning. The owner's calm saves have 8–29 threads, a busy moment 114 (Save40, back
//!   to 11 a minute later), the start of a new game 371 (Save1, mods initialising). So: more
//!   than [`THREADS_WARN`] threads or more than [`FRAMES_WARN`] frames = warning (Worrier's frame
//!   limit as is; its stack limit raised from 50 to 100, which none of the owner's ordinary
//!   saves reaches); a stack of [`DEPTH_WARN`] frames = warning, as in Worrier. More than
//!   [`THREADS_BAD`] threads = bad is DXMod's own call (Worrier has no «bad» level for counts).
//! * The real trouble of 14.11 was one event piling up as suspended stacks while a running
//!   thread of the same mod held its script: 28 → 193 `OCollectorMCM.OnConfigManagerReady`
//!   over Save2…Save35, then crashes on saving. A group with [`STUCK_WARN`] suspended stacks =
//!   warning; with [`STUCK_BAD`] while a running thread of that script is in the save = bad
//!   (its fix is `zero-threads` of those running threads, as Save35 was cleaned). Without such
//!   a running thread the queue drains after loading (as it did after the cleaning): warning.
//! * ReSaver «undefined threads» (running code of a script the game saved without its `.pex`)
//!   is «a serious problem» there: bad. Undefined scripts and scripts whose `.pex` is not in the
//!   current Data: warning. Plugins of the save that are not enabled now: warning.
//! * Unattached instances: ReSaver mentions any; they are leftovers of removed objects and the
//!   owner's saves carry 0–15: info, warning from [`UNATTACHED_WARN`].
//! * Size drop of more than 5 % against the previous save of the character (ReSaver «Data
//!   drop»): info.

use std::collections::{HashMap, HashSet};

use doryx_insight::ess::{SaveFacts, script_key};

use crate::api::{
    ProblemSeverity, SaveCounts, SaveDiagnosis, SaveFix, SaveGrowth, SaveHealth, SaveProblem,
    SaveThreadGroup, UndefinedScript,
};
use crate::ru;

pub const THREADS_WARN: u32 = 100;
/// Stack frames of all threads plus suspended stacks (Worrier's 150).
pub const FRAMES_WARN: u32 = 150;
pub const THREADS_BAD: u32 = 500;
pub const DEPTH_WARN: u32 = 100;
pub const STUCK_WARN: u32 = 10;
pub const STUCK_BAD: u32 = 50;
pub const UNATTACHED_WARN: u32 = 100;
pub const SIZE_DROP_PCT: f64 = 5.0;

/// The build's files are not known yet (no conflict index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataUnknown;

/// What the current build says about scripts and plugins.
pub trait Build {
    /// The mod that provides `Scripts\<script>.pex` (VFS winner, loose or in a BSA), `None` =
    /// no `.pex`.
    fn script_provider(&self, script: &str) -> Result<Option<String>, DataUnknown>;
    /// Whether the plugin (any case) is enabled now. `None` = unknown.
    fn plugin_enabled(&self, name: &str) -> Option<bool>;
}

/// No build known: nothing is judged against Data or the load order.
pub struct NoBuild;

impl Build for NoBuild {
    fn script_provider(&self, _: &str) -> Result<Option<String>, DataUnknown> {
        Err(DataUnknown)
    }
    fn plugin_enabled(&self, _: &str) -> Option<bool> {
        None
    }
}

fn n(x: u32) -> usize {
    x as usize
}

/// `SaveCounts` of the facts; `undefined` = instances of undefined scripts.
pub fn counts(f: &SaveFacts, undefined: u32) -> SaveCounts {
    SaveCounts {
        script_instances: f.instances,
        unattached_instances: f.unattached,
        references: f.references,
        arrays: f.arrays,
        active_threads: f.threads,
        suspended_stacks: f.suspended_stacks,
        function_messages: f.function_messages,
        undefined_scripts: undefined,
    }
}

fn threads_word(k: u32) -> &'static str {
    ru::plural(n(k), ["поток", "потока", "потоков"])
}

fn instances_word(k: u32) -> &'static str {
    ru::plural(n(k), ["экземпляр", "экземпляра", "экземпляров"])
}

fn mb(bytes: i64) -> String {
    let v = bytes as f64 / 1_048_576.0;
    format!("{v:.1} МБ").replace('.', ",")
}

/// A group's display name: `Script.Event`.
fn gname(script: &str, event: Option<&str>) -> String {
    match event {
        Some(e) => format!("{script}.{e}"),
        None => script.to_string(),
    }
}

/// Scripts with no `.pex` now: `(name, instances)`, biggest first; ReSaver's undefined ones are
/// always in. `None` when the build is unknown (then only ReSaver's are listed).
fn undefined_scripts(f: &SaveFacts, build: &dyn Build) -> (Vec<UndefinedScript>, bool) {
    let mut known = true;
    let mut out: Vec<UndefinedScript> = Vec::new();
    for s in &f.scripts {
        let missing = if s.undefined {
            true
        } else if doryx_insight::ess::NATIVE_SCRIPTS
            .iter()
            .any(|n| n.eq_ignore_ascii_case(&s.name))
        {
            false
        } else {
            match build.script_provider(&s.name) {
                Ok(p) => p.is_none(),
                Err(DataUnknown) => {
                    known = false;
                    false
                }
            }
        };
        if missing {
            out.push(UndefinedScript {
                script: s.name.clone(),
                instances: s.instances,
            });
        }
    }
    out.sort_by(|a, b| {
        b.instances
            .cmp(&a.instances)
            .then_with(|| a.script.to_lowercase().cmp(&b.script.to_lowercase()))
    });
    (out, known)
}

/// The diagnosis. `prev` = the previous save of the same character (its file and facts).
pub fn diagnose(
    file: &str,
    f: &SaveFacts,
    prev: Option<(&str, &SaveFacts)>,
    build: &dyn Build,
) -> SaveDiagnosis {
    let mut problems: Vec<SaveProblem> = Vec::new();
    let mut push = |id: &str, severity, title: String, detail: String, fix| {
        problems.push(SaveProblem {
            id: id.to_string(),
            severity,
            title,
            detail,
            fix,
        })
    };
    if let Some(e) = &f.error {
        push(
            "unreadable",
            ProblemSeverity::Error,
            "Сейв не читается".into(),
            format!(
                "DXMod не смог разобрать файл: {e}. Скорее всего, сохранение оборвалось (вылет \
                 или отключение света во время записи). Загружать такой сейв не стоит — возьмите \
                 предыдущий."
            ),
            None,
        );
        return SaveDiagnosis {
            file: file.to_string(),
            size_bytes: f.file_size,
            papyrus_bytes: 0,
            counts: SaveCounts::default(),
            thread_groups: Vec::new(),
            undefined_scripts: Vec::new(),
            missing_plugins: Vec::new(),
            growth: None,
            problems,
        };
    }

    let (undefined, data_known) = undefined_scripts(f, build);
    let undefined_instances: u32 = undefined.iter().map(|u| u.instances).sum();
    // In load order; each name once (any case).
    let mut seen_plugins: HashSet<String> = HashSet::new();
    let missing_plugins: Vec<String> = f
        .plugins
        .iter()
        .chain(&f.light_plugins)
        .filter(|p| build.plugin_enabled(p) == Some(false))
        .filter(|p| seen_plugins.insert(p.to_lowercase()))
        .cloned()
        .collect();

    if let Some(e) = &f.papyrus_error {
        push(
            "papyrus-unreadable",
            ProblemSeverity::Error,
            "Раздел скриптов (Papyrus) не читается".into(),
            format!(
                "{e}. Так бывает, когда Papyrus был перегружен в момент сохранения: часть \
                 данных скриптов могла не записаться. Загружать такой сейв опасно — возьмите \
                 предыдущий. Очистка этого сейва недоступна."
            ),
            None,
        );
    }

    // Stuck queues: suspended stacks of one event, and the running threads that hold it.
    for g in f.groups.iter().filter(|g| g.suspended >= STUCK_WARN) {
        let key = script_key(&g.script);
        let holders: Vec<&doryx_insight::ess::RunningFacts> = f
            .running_threads
            .iter()
            .filter(|r| r.scripts.contains(&key))
            .collect();
        let name = gname(&g.script, g.event.as_deref());
        let title = format!(
            "{} {} {name}",
            g.suspended,
            ru::plural(n(g.suspended), ["зависший поток", "зависших потока", "зависших потоков"])
        );
        if holders.is_empty() {
            push(
                &format!("stuck:{}", gname(&key, g.event.as_deref()).to_lowercase()),
                ProblemSeverity::Warning,
                title,
                format!(
                    "Эти вызовы стоят в очереди Papyrus. Работающих потоков скрипта {} в сейве \
                     нет, поэтому очередь должна разойтись сама после загрузки: загрузите \
                     сейв, подождите минуту и сохраните в новый слот.",
                    g.script
                ),
                None,
            );
        } else {
            let mut names: Vec<String> = holders
                .iter()
                .map(|r| format!("{}.{}", r.script, r.event))
                .collect();
            names.sort();
            names.dedup();
            let list = names.join(", ");
            push(
                &format!("stuck:{}", gname(&key, g.event.as_deref()).to_lowercase()),
                if g.suspended >= STUCK_BAD {
                    ProblemSeverity::Error
                } else {
                    ProblemSeverity::Warning
                },
                title,
                format!(
                    "Пока в сейве работает {list}, эти вызовы ждут своей очереди и копятся с \
                     каждым сохранением; такая очередь может довести игру до вылета при \
                     сохранении. Остановите работающие потоки ({list}), как это делает ReSaver: \
                     после загрузки очередь обычно расходится."
                ),
                Some(SaveFix::ZeroThreads),
            );
        }
    }

    if f.max_depth >= DEPTH_WARN {
        let g = f
            .groups
            .iter()
            .max_by_key(|g| g.max_depth)
            .map(|g| gname(&g.script, g.event.as_deref()))
            .unwrap_or_default();
        push(
            "deep-stack",
            ProblemSeverity::Warning,
            format!("Очень глубокий стек: {} кадров ({g})", f.max_depth),
            format!(
                "В одном потоке {} вложенных вызовов. Так бывает, когда функция снова и снова \
                 вызывает сама себя или длинную цепочку других; ReSaver тоже предупреждает о \
                 стеках от 100 кадров. Если глубина растёт от сейва к сейву, этот поток можно \
                 остановить.",
                f.max_depth
            ),
            Some(SaveFix::ZeroThreads),
        );
    }

    let frames = f.frames + f.suspended_stacks;
    if f.threads > THREADS_WARN || frames > FRAMES_WARN {
        push(
            "threads",
            if f.threads > THREADS_BAD {
                ProblemSeverity::Error
            } else {
                ProblemSeverity::Warning
            },
            if f.threads > THREADS_WARN {
                format!(
                    "Много активных потоков: {} ({} работают)",
                    f.threads, f.running
                )
            } else {
                format!(
                    "Papyrus загружен: {} {}, {frames} кадров стека",
                    f.threads,
                    threads_word(f.threads)
                )
            },
            "В спокойной игре их 10–30. Столько бывает, когда Papyrus перегружен (низкий FPS, \
             много модов работают одновременно) или сразу после начала новой игры, пока моды \
             запускаются. Если число растёт от сейва к сейву, смотрите, какой скрипт копится, \
             в таблице потоков."
                .into(),
            None,
        );
    }

    if f.undefined_threads > 0 {
        push(
            "undefined-threads",
            ProblemSeverity::Error,
            format!(
                "{} {} скриптов удалённых модов",
                f.undefined_threads,
                ru::plural(
                    n(f.undefined_threads),
                    ["работающий поток", "работающих потока", "работающих потоков"]
                )
            ),
            "Поток выполняет код скрипта, которого игра при сохранении уже не нашла. ReSaver \
             называет это серьёзной проблемой. Очистка «скриптов удалённых модов» его \
             останавливает."
                .into(),
            Some(SaveFix::RemoveUndefined),
        );
    }

    let saved_undefined: Vec<&UndefinedScript> = undefined
        .iter()
        .filter(|u| {
            f.scripts
                .iter()
                .any(|s| s.undefined && s.name == u.script)
        })
        .collect();
    if !saved_undefined.is_empty() {
        let k = saved_undefined.len() as u32;
        let inst: u32 = saved_undefined.iter().map(|u| u.instances).sum();
        let list = saved_undefined
            .iter()
            .take(6)
            .map(|u| format!("{} ({})", u.script, u.instances))
            .collect::<Vec<_>>()
            .join(", ");
        push(
            "undefined-saved",
            ProblemSeverity::Warning,
            format!(
                "{} {} без определения, {} {}",
                k,
                ru::plural(n(k), ["скрипт", "скрипта", "скриптов"]),
                inst,
                instances_word(inst)
            ),
            format!(
                "Игра сохранила их без файла .pex — мод удалили или обновили: {list}. ReSaver \
                 предлагает убрать такие скрипты вместе с их экземплярами; DXMod делает то же \
                 самое."
            ),
            Some(SaveFix::RemoveUndefined),
        );
    }
    let data_missing: Vec<&UndefinedScript> = undefined
        .iter()
        .filter(|u| !saved_undefined.iter().any(|s| s.script == u.script))
        .collect();
    if !data_missing.is_empty() {
        let k = data_missing.len() as u32;
        let inst: u32 = data_missing.iter().map(|u| u.instances).sum();
        let list = data_missing
            .iter()
            .take(6)
            .map(|u| format!("{} ({})", u.script, u.instances))
            .collect::<Vec<_>>()
            .join(", ");
        push(
            "undefined-data",
            ProblemSeverity::Warning,
            format!(
                "Нет в сборке: {} ({} {})",
                ru::count(n(k), ["скрипт", "скрипта", "скриптов"]),
                inst,
                instances_word(inst)
            ),
            format!(
                "Файла .pex этих скриптов нет ни в модах, ни в архивах BSA сборки: {list}. \
                 Скорее всего, мод выключен или удалён после этого сохранения. Если он нужен — \
                 включите его; если удалён намеренно, загрузите сейв и сохраните в новый слот, \
                 а потом уберите оставшееся очисткой «скриптов удалённых модов»."
            ),
            None,
        );
    }

    if !missing_plugins.is_empty() {
        let k = missing_plugins.len() as u32;
        let list = missing_plugins
            .iter()
            .take(8)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        push(
            "missing-plugins",
            ProblemSeverity::Warning,
            format!(
                "{} {} из сейва не {} сейчас",
                k,
                ru::plural(n(k), ["плагин", "плагина", "плагинов"]),
                if k == 1 { "включён" } else { "включены" }
            ),
            format!(
                "{list}{}. Игра загрузит сейв без их содержимого и предупредит об этом; \
                 предметы, персонажи и скрипты этих плагинов пропадут из этого прохождения.",
                if k > 8 { " и другие" } else { "" }
            ),
            None,
        );
    }

    if f.unattached > 0 {
        push(
            "unattached",
            if f.unattached >= UNATTACHED_WARN {
                ProblemSeverity::Warning
            } else {
                ProblemSeverity::Info
            },
            format!(
                "{} {} без привязки",
                f.unattached,
                instances_word(f.unattached)
            ),
            "Экземпляры скриптов, чей объект в игре уже удалён — обычно след удалённого или \
             обновлённого мода. Почти всегда безвредны; ReSaver умеет их убирать, DXMod тоже."
                .into(),
            Some(SaveFix::RemoveUnattached),
        );
    }

    if f.duplicates {
        push(
            "duplicates",
            ProblemSeverity::Info,
            "В сейве повторяются идентификаторы скриптов".into(),
            "Игра записала два элемента с одним номером. ReSaver при записи склеил бы их, \
             поэтому DXMod этот сейв не переписывает; почистить его можно в ReSaver."
                .into(),
            None,
        );
    }

    let growth = prev.map(|(pf, p)| SaveGrowth {
        prev_file: pf.to_string(),
        size_delta: f.file_size as i64 - p.file_size as i64,
        threads_delta: f.threads as i64 - p.threads as i64,
        instances_delta: f.instances as i64 - p.instances as i64,
    });
    if let Some((_, p)) = prev
        && p.papyrus_bytes > 0
        && f.papyrus_error.is_none()
    {
        let (a, b) = (p.papyrus_bytes as f64, f.papyrus_bytes as f64);
        let diff = 200.0 * (b - a) / (a + b);
        if diff < -SIZE_DROP_PCT {
            push(
                "size-drop",
                ProblemSeverity::Info,
                format!(
                    "Данных скриптов на {:.1} % меньше, чем в прошлом сейве",
                    -diff
                )
                .replace('.', ","),
                format!(
                    "Было {}, стало {}. Чаще всего это нормально — закончен большой квест или \
                     покинута локация со множеством объектов. Изредка так выглядит потеря \
                     данных при сохранении.",
                    mb(p.papyrus_bytes as i64),
                    mb(f.papyrus_bytes as i64)
                ),
                None,
            );
        }
    }
    if !data_known {
        push(
            "data-unknown",
            ProblemSeverity::Info,
            "Сборка ещё не проверена".into(),
            "DXMod ещё строит список файлов сборки, поэтому скрипты, которых нет в модах, \
             пока не видны. Откройте сейв ещё раз через несколько секунд."
                .into(),
            None,
        );
    }
    problems.sort_by_key(|p| std::cmp::Reverse(p.severity));

    let mods: HashMap<String, Option<String>> = f
        .groups
        .iter()
        .map(|g| {
            let m = build.script_provider(&g.script).ok().flatten();
            (g.script.clone(), m)
        })
        .collect();
    let thread_groups = f
        .groups
        .iter()
        .map(|g| SaveThreadGroup {
            script: g.script.clone(),
            event: g.event.clone(),
            count: g.count,
            suspended: g.suspended,
            r#mod: mods.get(&g.script).cloned().flatten(),
        })
        .collect();

    SaveDiagnosis {
        file: file.to_string(),
        size_bytes: f.file_size,
        papyrus_bytes: f.papyrus_bytes,
        counts: counts(f, undefined_instances),
        thread_groups,
        undefined_scripts: undefined,
        missing_plugins,
        growth,
        problems,
    }
}

/// Health and its one-line note from a diagnosis.
pub fn health(d: &SaveDiagnosis) -> (SaveHealth, Option<String>) {
    let worst = d
        .problems
        .iter()
        .filter(|p| p.id != "data-unknown")
        .map(|p| p.severity)
        .max();
    let top = d
        .problems
        .iter()
        .find(|p| p.id != "data-unknown" && Some(p.severity) == worst);
    match worst {
        Some(ProblemSeverity::Error) => (SaveHealth::Bad, top.map(|p| p.title.clone())),
        Some(ProblemSeverity::Warning) => (SaveHealth::Warning, top.map(|p| p.title.clone())),
        _ => {
            let t = d.counts.active_threads;
            (
                SaveHealth::Ok,
                Some(format!("{t} {}, зависших нет", threads_word(t))),
            )
        }
    }
}

/// The scripts whose running threads `zero-threads` would stop for the problems of a
/// diagnosis: the stuck queues' holders and the threads with a very deep stack (by their
/// frame-0 script, the key `zero-threads` matches on).
pub fn suggested_thread_scripts(f: &SaveFacts) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for g in f.groups.iter().filter(|g| g.suspended >= STUCK_WARN) {
        let key = script_key(&g.script);
        for r in f.running_threads.iter().filter(|r| r.scripts.contains(&key)) {
            if seen.insert(script_key(&r.script)) {
                out.push(r.script.clone());
            }
        }
    }
    for r in f.running_threads.iter().filter(|r| r.depth >= DEPTH_WARN) {
        if seen.insert(script_key(&r.script)) {
            out.push(r.script.clone());
        }
    }
    out
}
