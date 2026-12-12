//! Crash logs v0: `Documents\My Games\Skyrim Special Edition\SKSE\crash-*.log`
//! (Crash Logger SSE AE VR), newest first, with a short Russian probable cause and the
//! plugin / DLL names the log points at.
//!
//! v1 for «Охотник на виновника вылета» (below the v0 code): `listCrashReports` (full parse by
//! `doryx_insight::crashlog`, cached by log name + size + time in `<data>\cache\crashes`,
//! suspects mapped to the mods that provide them), `getCrashGroups` (same signature, merged
//! suspects, the changes between the last game without a crash and the first crash of the
//! group from «Машина времени») and `listSaves` (`.ess` headers of the active profile's saves).

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Local, NaiveDate, SecondsFormat, TimeZone};

use crate::api::CrashSummary;
use crate::error::AppResult;
use crate::state::Core;

/// At most this many logs are listed (newest first).
const MAX_LOGS: usize = 100;
/// Bytes read from each log.
const MAX_READ: u64 = 2 * 1024 * 1024;

/// Modules that are never the culprit by themselves.
const SYSTEM_MODULES: &[&str] = &[
    "skyrimse.exe",
    "ntdll.dll",
    "kernelbase.dll",
    "kernel32.dll",
    "ucrtbase.dll",
    "msvcp140.dll",
    "vcruntime140.dll",
    "vcruntime140_1.dll",
    "user32.dll",
    "win32u.dll",
    "gdi32.dll",
    "combase.dll",
    "ole32.dll",
    "d3d11.dll",
    "dxgi.dll",
];

/// The hunter's first advice for an overload crash on a bad save («Пульс Papyrus», §2.3).
pub const SAVE_FIRST: &str = "Сначала почистите сейв в «Докторе сейвов»: охота по модам на перегруженном сейве проверяет сейв, а не моды.";

/// Base game masters, present in nearly every log.
const BASE_PLUGINS: &[&str] = &[
    "skyrim.esm",
    "update.esm",
    "dawnguard.esm",
    "hearthfires.esm",
    "dragonborn.esm",
];

/// Folder Crash Logger writes to: `<My Games>\SKSE`.
pub fn crash_logs_dir(my_games: &Path) -> PathBuf {
    my_games.join("SKSE")
}

fn is_crash_log(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.starts_with("crash-") && l.ends_with(".log")
}

/// Modification times of the crash logs in `dir`.
pub fn crash_log_times(dir: &Path) -> HashMap<String, SystemTime> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return HashMap::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if !is_crash_log(&name) {
                return None;
            }
            let t = e.metadata().ok()?.modified().ok()?;
            Some((name, t))
        })
        .collect()
}

/// A crash log appeared (or was rewritten) since `before`.
pub fn new_crash_log(dir: &Path, before: &HashMap<String, SystemTime>) -> bool {
    newest_new_crash_log(dir, before).is_some()
}

/// The newest crash log that appeared (or was rewritten) since `before`.
pub fn newest_new_crash_log(dir: &Path, before: &HashMap<String, SystemTime>) -> Option<PathBuf> {
    crash_log_times(dir)
        .into_iter()
        .filter(|(name, t)| before.get(name).is_none_or(|old| t > old))
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
        .map(|(name, _)| dir.join(name))
}

/// The first crash log written at or after `since_ms` (Unix ms) and before `until_ms`, if any:
/// how a game session whose end DXMod did not see is settled.
pub fn crash_log_since(dir: &Path, since_ms: i64, until_ms: Option<i64>) -> Option<PathBuf> {
    let ms = |t: &SystemTime| {
        t.duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64)
    };
    crash_log_times(dir)
        .into_iter()
        .filter(|(_, t)| ms(t) >= since_ms && until_ms.is_none_or(|u| ms(t) < u))
        .min_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
        .map(|(name, _)| dir.join(name))
}

impl Core {
    /// `listCrashes`.
    pub fn list_crashes(&self) -> AppResult<Vec<CrashSummary>> {
        self.wait_ready();
        let dir = match self.with_session(|s| s.user_dirs(self.user_dirs.as_ref())) {
            Ok(u) => crash_logs_dir(&u.my_games),
            Err(_) => return Ok(Vec::new()),
        };
        let mut logs: Vec<(String, SystemTime)> = crash_log_times(&dir).into_iter().collect();
        logs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
        logs.truncate(MAX_LOGS);
        Ok(logs
            .into_iter()
            .map(|(name, mtime)| summarize(&dir.join(&name), &name, mtime))
            .collect())
    }
}

/// Summary of one log.
pub fn summarize(path: &Path, name: &str, mtime: SystemTime) -> CrashSummary {
    let time = time_from_name(name).unwrap_or_else(|| {
        DateTime::<Local>::from(mtime).to_rfc3339_opts(SecondsFormat::Secs, false)
    });
    let mut bytes = Vec::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(MAX_READ).read_to_end(&mut bytes);
    }
    let (probable_cause, suspects) = analyze(&String::from_utf8_lossy(&bytes));
    CrashSummary {
        file: name.to_string(),
        time,
        probable_cause,
        suspects,
    }
}

/// `crash-2026-11-13-22-41-07.log` → local ISO time.
fn time_from_name(name: &str) -> Option<String> {
    let l = name.to_ascii_lowercase();
    let core = l.strip_prefix("crash-")?.strip_suffix(".log")?;
    let n: Vec<u32> = core
        .split(['-', '_', ' '])
        .map(|p| p.parse::<u32>().ok())
        .collect::<Option<Vec<u32>>>()?;
    if n.len() < 6 {
        return None;
    }
    let naive = NaiveDate::from_ymd_opt(n[0] as i32, n[1], n[2])?.and_hms_opt(n[3], n[4], n[5])?;
    let local = Local.from_local_datetime(&naive).earliest()?;
    Some(local.to_rfc3339_opts(SecondsFormat::Secs, false))
}

/// Probable cause (Russian) and suspects from the log text.
pub fn analyze(text: &str) -> (Option<String>, Vec<String>) {
    let mut exception: Option<String> = None;
    let mut fault_module: Option<String> = None;
    let mut stack_modules: Vec<String> = Vec::new();
    let mut plugins: Vec<String> = Vec::new();
    let mut section = "";
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if !raw.starts_with([' ', '\t']) && line.ends_with(':') && line.len() < 40 {
            section = match line {
                "PROBABLE CALL STACK:" => "stack",
                "REGISTERS:" | "STACK:" => "objects",
                "MODULES:" | "SKSE PLUGINS:" | "PLUGINS:" => "end",
                _ => "other",
            };
            continue;
        }
        if section == "end" {
            break;
        }
        if exception.is_none() && line.starts_with("Unhandled exception") {
            exception = line.split('"').nth(1).map(str::to_string);
            fault_module = line
                .split_whitespace()
                .find(|t| module_token(t).is_some())
                .map(str::to_string);
            continue;
        }
        match section {
            "stack" => {
                if let Some(m) = module_token(line)
                    && !stack_modules.iter().any(|x| x.eq_ignore_ascii_case(&m))
                {
                    stack_modules.push(m);
                }
            }
            "objects" => collect_plugins(line, &mut plugins),
            _ => {}
        }
    }

    // Non-system modules from the call stack, then the faulting module. The SKSE runtime
    // DLL is on most call stacks as a caller; it only counts when nothing else is there.
    let is_system = |m: &str| SYSTEM_MODULES.contains(&m.to_ascii_lowercase().as_str());
    let is_skse = |m: &str| m.to_ascii_lowercase().starts_with("skse64_");
    let mut candidates: Vec<String> = stack_modules
        .iter()
        .filter(|m| !is_system(m))
        .cloned()
        .collect();
    if let Some(f) = fault_module.as_deref().and_then(module_token)
        && !is_system(&f)
        && !candidates.iter().any(|c| c.eq_ignore_ascii_case(&f))
    {
        candidates.push(f);
    }
    let culprit = candidates
        .iter()
        .find(|m| !is_skse(m))
        .or_else(|| candidates.first())
        .cloned();
    let kind = exception.as_deref().map(|e| match e {
        "EXCEPTION_ACCESS_VIOLATION" => "Ошибка доступа к памяти".to_string(),
        "EXCEPTION_STACK_OVERFLOW" => "Переполнение стека".to_string(),
        "EXCEPTION_ILLEGAL_INSTRUCTION" => "Недопустимая инструкция процессора".to_string(),
        "EXCEPTION_INT_DIVIDE_BY_ZERO" => "Деление на ноль".to_string(),
        e if e.contains("C++") || e.contains("0xE06D7363") => "Исключение C++".to_string(),
        other => format!("Сбой ({other})"),
    });
    let cause = match (kind, &culprit) {
        (Some(k), Some(m)) => Some(format!("{k} в модуле {m}")),
        (Some(k), None) => Some(match &fault_module {
            Some(m) => format!("{k} в коде игры ({m})"),
            None => k,
        }),
        (None, Some(m)) => Some(format!("Сбой в модуле {m}")),
        (None, None) => None,
    };

    let mut suspects: Vec<String> = Vec::new();
    let mut push = |s: &str| {
        if !suspects.iter().any(|x| x.eq_ignore_ascii_case(s)) {
            suspects.push(s.to_string());
        }
    };
    if let Some(c) = &culprit {
        push(c);
    }
    for m in candidates.iter().filter(|m| !is_skse(m)) {
        push(m);
    }
    for p in &plugins {
        push(p);
    }
    suspects.truncate(8);
    (cause, suspects)
}

/// `hdtSMP64.dll+0012345` / `SkyrimSE.exe+0B3F5B0` → the module name.
fn module_token(line: &str) -> Option<String> {
    line.split_whitespace().find_map(|tok| {
        let (module, _) = tok.split_once('+')?;
        let l = module.to_ascii_lowercase();
        (l.ends_with(".dll") || l.ends_with(".exe")).then(|| module.to_string())
    })
}

/// Plugin names from `File: "X.esp"`, `Modified by: A.esm -> B.esp` and quoted names.
fn collect_plugins(line: &str, out: &mut Vec<String>) {
    let mut add = |name: &str| {
        let name = name.trim().trim_matches('"').trim();
        let l = name.to_ascii_lowercase();
        if (l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl"))
            && !BASE_PLUGINS.contains(&l.as_str())
            && name.len() < 120
            && !out.iter().any(|x| x.eq_ignore_ascii_case(name))
        {
            out.push(name.to_string());
        }
    };
    for (i, part) in line.split('"').enumerate() {
        if i % 2 == 1 {
            add(part);
        }
    }
    if let Some((_, rest)) = line.split_once("Modified by:") {
        for part in rest.split("->") {
            add(part);
        }
    }
}

// ------------------------------------------------------------------------- v1 reports

/// Bump when the cache entry's own shape changes. Changes of the analysis itself are covered by
/// [`doryx_insight::crashlog::ANALYZER_VERSION`] (bump that one in `crashlog.rs`).
const CACHE_VERSION: u32 = 1;

/// A cached analysis of one log (`<data>\cache\crashes\<log name>.json`), valid for this cache
/// format, this analyzer version, and the log's size and time.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct CacheEntry {
    v: u32,
    /// [`doryx_insight::crashlog::ANALYZER_VERSION`] that produced it (0 = before it existed).
    #[serde(default)]
    analyzer: u32,
    size: u64,
    mtime_ms: i64,
    analysis: doryx_insight::crashlog::Analysis,
}

fn ms_of(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// `<data>\cache\crashes`.
pub fn cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("cache").join("crashes")
}

/// The analysis of the log at `path` (name + size + mtime keyed cache under `cache`).
pub fn analysis_cached(
    cache: &Path,
    path: &Path,
) -> Option<(doryx_insight::crashlog::Analysis, SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    let entry_path = cache.join(format!("{name}.json"));
    if let Ok(bytes) = std::fs::read(&entry_path)
        && let Ok(e) = serde_json::from_slice::<CacheEntry>(&bytes)
        && e.v == CACHE_VERSION
        && e.analyzer == doryx_insight::crashlog::ANALYZER_VERSION
        && e.size == meta.len()
        && e.mtime_ms == ms_of(mtime)
    {
        return Some((e.analysis, mtime));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(16 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    let analysis = doryx_insight::crashlog::analyze(&String::from_utf8_lossy(&bytes));
    let entry = CacheEntry {
        v: CACHE_VERSION,
        analyzer: doryx_insight::crashlog::ANALYZER_VERSION,
        size: meta.len(),
        mtime_ms: ms_of(mtime),
        analysis: analysis.clone(),
    };
    if std::fs::create_dir_all(cache).is_ok()
        && let Ok(data) = serde_json::to_vec(&entry)
    {
        let _ = doryx_core::fsutil::atomic_write(&entry_path, &data);
    }
    Some((analysis, mtime))
}

/// Local ISO time of a log: `CRASH TIME`, else the file name, else the file time.
pub fn report_time(crash_time: Option<&str>, name: &str, mtime: SystemTime) -> String {
    if let Some(t) = crash_time
        && let Ok(naive) = chrono::NaiveDateTime::parse_from_str(t.trim(), "%Y-%m-%d %H:%M:%S")
        && let Some(local) = Local.from_local_datetime(&naive).earliest()
    {
        return local.to_rfc3339_opts(SecondsFormat::Secs, false);
    }
    time_from_name(name)
        .unwrap_or_else(|| DateTime::<Local>::from(mtime).to_rfc3339_opts(SecondsFormat::Secs, false))
}

/// The mod providing a suspect in `build` (VFS winner of its path, the plugin's mod, a `Root`
/// file of an enabled mod).
pub fn suspect_mod(
    build: &doryx_insight::BuildView,
    s: &doryx_insight::crashlog::RawSuspect,
) -> Option<String> {
    use doryx_insight::Presence;
    use doryx_insight::crashlog::SuspectKind;
    let enabled = |p: Presence| match p {
        Presence::Enabled(m) => m.filter(|m| m != "Overwrite"),
        _ => None,
    };
    match s.kind {
        SuspectKind::Plugin | SuspectKind::Form => {
            enabled(build.data_file(&s.name)).or_else(|| enabled(build.plugin(&s.name)))
        }
        SuspectKind::Dll => s
            .lookup
            .as_deref()
            .and_then(|l| enabled(build.data_file(l)))
            .or_else(|| enabled(build.root_file(&s.name))),
        _ => s.lookup.as_deref().and_then(|l| enabled(build.data_file(l))),
    }
}

impl Core {
    /// The crash log folders: Crash Logger's `<My Games>\SKSE`, plus .NET Script Framework's
    /// `overwrite\NetScriptFramework\Crash` (written through the VFS).
    /// Waits up to 10 s for the conflict index of the current list (the VFS winners), then
    /// takes the newest one there is.
    pub(crate) fn crash_sources(&self) -> Option<(PathBuf, Option<PathBuf>, doryx_insight::BuildView)> {
        let start = std::time::Instant::now();
        loop {
            let got = self
                .with_session(|s| {
                    let fresh = s.index.is_some() && s.index_generation == s.generation;
                    if !fresh && start.elapsed() < std::time::Duration::from_secs(10) {
                        return Ok(None);
                    }
                    let u = s.user_dirs(self.user_dirs.as_ref())?;
                    let nsf = s.instance.paths.overwrite.join("NetScriptFramework").join("Crash");
                    Ok(Some((
                        crash_logs_dir(&u.my_games),
                        nsf.is_dir().then_some(nsf),
                        crate::insight::build_view(s, true),
                    )))
                })
                .ok()?;
            match got {
                Some(v) => return Some(v),
                None => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
        }
    }

    /// `listCrashReports`: every crash log, newest first, with suspects mapped to the mods of
    /// the active profile and the game session it belongs to.
    pub fn list_crash_reports(&self) -> AppResult<Vec<crate::api::CrashReport>> {
        self.wait_ready();
        let Some((dir, nsf, build)) = self.crash_sources() else {
            return Ok(Vec::new());
        };
        let mut files: Vec<PathBuf> = crash_log_times(&dir)
            .into_keys()
            .map(|n| dir.join(n))
            .collect();
        // .NET Script Framework writes through the VFS: during a try-on into the Overwrite copy.
        for nsf in nsf.into_iter().chain(self.tryon_nsf_dir()) {
            if let Ok(rd) = std::fs::read_dir(&nsf) {
                files.extend(rd.flatten().map(|e| e.path()).filter(|p| {
                    p.file_name().is_some_and(|n| {
                        let n = n.to_string_lossy().to_ascii_lowercase();
                        n.starts_with("crash_") && n.ends_with(".txt")
                    })
                }));
            }
        }
        let cache = cache_dir(&self.paths.data_dir);
        let sessions = self.timeline_game_sessions();
        let badges = self.pulse_badges();
        let mut out: Vec<(SystemTime, crate::api::CrashReport)> = files
            .iter()
            .filter_map(|p| {
                let (a, mtime) = analysis_cached(&cache, p)?;
                let name = p.file_name()?.to_string_lossy().into_owned();
                let time = report_time(a.crash_time.as_deref(), &name, mtime);
                let at_ms = chrono::DateTime::parse_from_rfc3339(&time)
                    .map(|t| t.timestamp_millis())
                    .unwrap_or_else(|_| ms_of(mtime));
                let timeline_event_id = session_of(&sessions, p, at_ms);
                let pulse = badges.of_crash(timeline_event_id.as_deref(), at_ms);
                // «Примерочная»: a crash of a try-on run; its suspects are mapped against the
                // try-on set (the tried mod is off or absent in the active profile).
                let try_on = timeline_event_id
                    .as_deref()
                    .and_then(|id| sessions.iter().find(|g| g.id == id))
                    .and_then(|g| g.try_on.clone());
                let tryon_view = try_on.as_ref().and_then(|t| self.tryon_build_view(&t.id));
                let view = tryon_view.as_deref().unwrap_or(&build);
                let suspects = a
                    .suspects
                    .iter()
                    .map(|s| crate::api::CrashSuspect {
                        kind: s.kind,
                        name: s.name.clone(),
                        r#mod: suspect_mod(view, s),
                        weight: s.weight,
                        evidence: s.evidence.clone(),
                    })
                    .collect();
                Some((
                    mtime,
                    crate::api::CrashReport {
                        id: name,
                        file: p.display().to_string(),
                        time,
                        game_version: a.game_version,
                        signature: a.signature,
                        exception: a.exception,
                        probable_cause: a.probable_cause,
                        suspects,
                        timeline_event_id,
                        pulse,
                        papyrus_overload: a.papyrus_overload,
                        try_on,
                    },
                ))
            })
            .collect();
        out.sort_by(|a, b| b.1.time.cmp(&a.1.time).then_with(|| b.0.cmp(&a.0)));
        out.truncate(MAX_LOGS);
        Ok(out.into_iter().map(|(_, r)| r).collect())
    }

    /// `listSaves`: the active profile's saves, newest first. Local saves
    /// (`LocalSaves=true`) live in `profiles\<p>\saves`; otherwise in `<My Games>\<sLocalSavePath>`
    /// (`Saves\` by default, read from the profile's or My Games' INIs). Read only.
    pub fn list_saves(&self) -> AppResult<Vec<crate::api::SaveSummary>> {
        self.wait_ready();
        let dir = match self.with_session(|s| Ok(saves_dir(s, self.user_dirs.as_ref()))) {
            Ok(Some(d)) => d,
            _ => return Ok(Vec::new()),
        };
        Ok(list_saves_in(&dir))
    }
}

impl Core {
    /// `getCrashGroups`: crashes with the same signature, newest group first, each with the
    /// changes between the last game without a crash and the group's first crash.
    pub fn get_crash_groups(&self) -> AppResult<Vec<crate::api::CrashGroup>> {
        let reports = self.list_crash_reports()?;
        let profile = self
            .with_session(|s| Ok(s.profile.name.clone()))
            .unwrap_or_default();
        let events: Vec<crate::timeline::model::EventRec> = self
            .timeline_all_events()
            .into_iter()
            .filter(|e| doryx_core::text::eq_fold(&e.profile, &profile))
            .collect();
        let mut sigs: Vec<String> = Vec::new();
        for r in &reports {
            if !sigs.contains(&r.signature) {
                sigs.push(r.signature.clone());
            }
        }
        let mut out = Vec::new();
        for sig in sigs {
            let group: Vec<&crate::api::CrashReport> =
                reports.iter().filter(|r| r.signature == sig).collect();
            out.push(self.crash_group(&sig, &group, &events));
        }
        out.sort_by(|a, b| b.last.cmp(&a.last));
        Ok(out)
    }

    fn crash_group(
        &self,
        sig: &str,
        group: &[&crate::api::CrashReport],
        events: &[crate::timeline::model::EventRec],
    ) -> crate::api::CrashGroup {
        use crate::api::{CrashStartedAfter, CrashSuspect, GameOutcome, TimelineEventKind};
        let ms = |t: &str| {
            chrono::DateTime::parse_from_rfc3339(t)
                .map(|t| t.timestamp_millis())
                .unwrap_or(0)
        };
        let first = group.iter().map(|r| r.time.clone()).min().unwrap_or_default();
        let last = group.iter().map(|r| r.time.clone()).max().unwrap_or_default();
        let first_ms = ms(&first);
        // Suspects merged over the group: the strongest piece of evidence, raised when the
        // suspect shows up in more of the group's crashes.
        let n = group.len();
        let mut merged: Vec<(CrashSuspect, usize)> = Vec::new();
        for r in group {
            for s in &r.suspects {
                match merged
                    .iter_mut()
                    .find(|(m, _)| m.kind == s.kind && m.name.eq_ignore_ascii_case(&s.name))
                {
                    Some((m, k)) => {
                        *k += 1;
                        if s.weight > m.weight {
                            let keep = m.r#mod.clone();
                            *m = s.clone();
                            m.r#mod = m.r#mod.clone().or(keep);
                        }
                    }
                    None => merged.push((s.clone(), 1)),
                }
            }
        }
        let mut suspects: Vec<CrashSuspect> = merged
            .into_iter()
            .map(|(mut s, k)| {
                if n > 1 {
                    let share = k as f64 / n as f64;
                    s.weight = ((s.weight * (0.7 + 0.3 * share)) * 100.0).round() / 100.0;
                    s.evidence = format!("в {k} из {n} вылетов; {}", s.evidence);
                }
                s
            })
            .collect();
        suspects.sort_by(|a, b| b.weight.partial_cmp(&a.weight).unwrap_or(std::cmp::Ordering::Equal));
        suspects.truncate(20);

        // The newest game without a crash before the first crash, and the changes since.
        let mut started_after = Vec::new();
        let mut last_good = None;
        let mut note = None;
        let ok = events
            .iter()
            .filter(|e| {
                e.game.as_ref().is_some_and(|g| {
                    g.outcome == GameOutcome::Ok
                        && g.started_ms + g.duration_ms.unwrap_or(0) as i64 <= first_ms
                })
            })
            .max_by_key(|e| e.ms);
        let history_start = events.iter().map(|e| e.ms).min();
        match ok {
            None => {
                note = Some(match history_start {
                    Some(h) if h > first_ms => format!(
                        "История DXMod начинается {} — для более ранних вылетов изменений не видно",
                        crate::timeline::short_time(h)
                    ),
                    Some(_) => "До первого вылета в истории DXMod нет игры без вылета — не с чем сравнить"
                        .to_string(),
                    None => "История DXMod пуста — изменений не видно".to_string(),
                });
            }
            Some(okev) => {
                let g = okev.game.clone().unwrap_or_else(|| unreachable!());
                let good = events
                    .iter()
                    .filter(|e| {
                        e.kind != TimelineEventKind::Game
                            && e.snapshot.is_some()
                            && e.ms <= g.started_ms
                            && (g.launch_snapshot.is_none() || e.snapshot == g.launch_snapshot)
                    })
                    .max_by_key(|e| e.ms);
                last_good = good.map(|e| e.id.clone());
                let mut prev = good.and_then(|e| e.snapshot.clone());
                let changes: Vec<&crate::timeline::model::EventRec> = events
                    .iter()
                    .filter(|e| {
                        e.kind != TimelineEventKind::Game
                            && e.snapshot.is_some()
                            && e.ms > g.started_ms
                            && e.ms <= first_ms
                    })
                    .collect();
                let total = changes.len();
                for (i, e) in changes.iter().enumerate() {
                    let snap = e.snapshot.clone().unwrap_or_default();
                    // `None`: the change cannot be told (no earlier snapshot, or it is unreadable).
                    let known: Option<Vec<String>> = match &prev {
                        Some(p) if p == &snap => Some(Vec::new()),
                        Some(p) => self.diff_snapshots(p, &snap).ok().map(|d| {
                            let mut m: Vec<String> = d
                                .mods_added
                                .iter()
                                .chain(&d.mods_enabled)
                                .chain(&d.mods_disabled)
                                .chain(&d.mods_removed)
                                .cloned()
                                .collect();
                            m.extend(d.mods_updated.iter().map(|u| u.name.clone()));
                            m
                        }),
                        None => None,
                    };
                    let mods = known.clone().unwrap_or_default();
                    prev = Some(snap);
                    let timing = (i + 1) as f64 / total.max(1) as f64;
                    let overlap = suspects
                        .iter()
                        .filter(|s| {
                            s.r#mod
                                .as_deref()
                                .is_some_and(|m| mods.iter().any(|x| x.eq_ignore_ascii_case(m)))
                        })
                        .map(|s| s.weight)
                        .fold(0.0f64, f64::max);
                    let score = match &known {
                        None => 0.05 + 0.05 * timing,
                        Some(m) if m.is_empty() => 0.1 + 0.1 * timing,
                        Some(_) => 0.3 + 0.2 * timing + 0.5 * overlap,
                    };
                    let mut reason = format!(
                        "Изменение между последней игрой без вылета ({}) и первым вылетом ({})",
                        crate::timeline::short_time(g.started_ms),
                        crate::timeline::short_time(first_ms)
                    );
                    if overlap > 0.0 {
                        let names: Vec<String> = suspects
                            .iter()
                            .filter(|s| {
                                s.r#mod.as_deref().is_some_and(|m| {
                                    mods.iter().any(|x| x.eq_ignore_ascii_case(m))
                                })
                            })
                            .take(2)
                            .map(|s| format!("«{}»", s.name))
                            .collect();
                        reason.push_str(&format!(
                            "; в журнале вылета есть улики из этих модов: {}",
                            names.join(", ")
                        ));
                    } else if known.is_none() {
                        reason.push_str("; какие моды изменились, не определить (снимок недоступен)");
                    } else if mods.is_empty() {
                        reason.push_str("; моды не менялись (только списки или INI)");
                    }
                    started_after.push(CrashStartedAfter {
                        event_id: e.id.clone(),
                        at: e.at.clone(),
                        title: e.title.clone(),
                        mods,
                        score: (score.min(1.0) * 100.0).round() / 100.0,
                        reason,
                    });
                }
                started_after.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
                if started_after.is_empty() {
                    note = Some(
                        "Между последней игрой без вылета и первым вылетом сборка не менялась".into(),
                    );
                }
            }
        }
        let mut crash_ids: Vec<(String, String)> =
            group.iter().map(|r| (r.time.clone(), r.id.clone())).collect();
        crash_ids.sort_by(|a, b| b.cmp(a));
        let newest = group.iter().max_by(|a, b| a.time.cmp(&b.time));
        let causes: Vec<&str> = {
            let mut by_time: Vec<&&crate::api::CrashReport> = group.iter().collect();
            by_time.sort_by(|a, b| b.time.cmp(&a.time));
            let mut v: Vec<&str> = Vec::new();
            for r in by_time {
                if let Some(c) = r.probable_cause.as_deref()
                    && !v.contains(&c)
                {
                    v.push(c);
                }
            }
            v
        };
        let mut probable_cause =
            merge_causes(&causes).or_else(|| newest.and_then(|r| r.probable_cause.clone()));
        // «Пульс Papyrus» (design §2.3): an overload crash (Overstressed + a frozen VM) whose
        // session was overloaded or whose newest save before it was «плохо»: the save first.
        let save_first = group.iter().any(|r| {
            r.papyrus_overload
                && (r.pulse.as_ref().is_some_and(|b| b.level == crate::api::PulseLevel::Overloaded)
                    || chrono::DateTime::parse_from_rfc3339(&r.time)
                        .is_ok_and(|t| self.pulse_save_bad_before(t.timestamp_millis())))
        });
        if save_first {
            probable_cause = Some(match probable_cause {
                Some(c) => format!("{SAVE_FIRST} {c}"),
                None => SAVE_FIRST.to_string(),
            });
        }
        crate::api::CrashGroup {
            signature: sig.to_string(),
            count: group.len(),
            first,
            last,
            crash_ids: crash_ids.into_iter().map(|(_, id)| id).collect(),
            probable_cause,
            suspects,
            started_after,
            last_good_event_id: last_good,
            history_note: note,
        }
    }
}

/// One cause for a group's logs (newest first): the same text, or the same text with different
/// «names» (actors, files) — then the names are listed — or the newest one with a note that the
/// others differ.
pub fn merge_causes(causes: &[&str]) -> Option<String> {
    let first = *causes.first()?;
    if causes.len() == 1 {
        return Some(first.to_string());
    }
    // `текст «Кролик»: …` → (`текст: …`, [«Кролик»]).
    fn split(c: &str) -> (String, Vec<String>) {
        let mut plain = String::new();
        let mut names = Vec::new();
        let mut rest = c;
        while let Some(a) = rest.find('«') {
            let Some(b) = rest[a..].find('»') else { break };
            plain.push_str(rest[..a].trim_end_matches(' '));
            names.push(rest[a..a + b + '»'.len_utf8()].to_string());
            rest = &rest[a + b + '»'.len_utf8()..];
        }
        plain.push_str(rest);
        (plain, names)
    }
    // Numbers (stack counts, offsets) are details of one rule, not a different cause.
    fn mask(s: &str) -> String {
        let mut out = String::new();
        let mut digit = false;
        for c in s.chars() {
            if c.is_ascii_digit() {
                if !digit {
                    out.push('#');
                }
                digit = true;
            } else {
                out.push(c);
                digit = false;
            }
        }
        out
    }
    let parts: Vec<(String, Vec<String>)> = causes.iter().map(|c| split(c)).collect();
    let same = parts.iter().all(|(p, _)| mask(p) == mask(&parts[0].0));
    if !same {
        return Some(format!(
            "{first} (в других журналах группы причина описана иначе)"
        ));
    }
    let mut names: Vec<String> = Vec::new();
    for (_, n) in &parts {
        for x in n {
            if !names.contains(x) {
                names.push(x.clone());
            }
        }
    }
    if names.len() <= 1 {
        return Some(first.to_string());
    }
    Some(format!(
        "{} (в журналах группы: {})",
        parts[0].0,
        names.join(", ")
    ))
}

/// The game session (timeline event id) a crash at `at_ms` belongs to: a session whose crash
/// log is this file, else one that ran at that time.
fn session_of(sessions: &[crate::timeline::GameSpan], log: &Path, at_ms: i64) -> Option<String> {
    let name = log.file_name()?.to_string_lossy().to_ascii_lowercase();
    sessions
        .iter()
        .find(|g| {
            g.crash_log.as_deref().is_some_and(|c| {
                Path::new(c)
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase() == name)
            })
        })
        .or_else(|| {
            sessions.iter().find(|g| {
                at_ms >= g.started_ms - 2_000 && g.ended_ms.is_none_or(|e| at_ms <= e + 120_000)
            })
        })
        .map(|g| g.id.clone())
}

/// The folder of the session's saves.
pub fn saves_dir(s: &crate::state::Session, over: Option<&crate::state::UserDirs>) -> Option<PathBuf> {
    if s.profile.settings.local_saves == Some(true) {
        return Some(s.profile.dir.join("saves"));
    }
    let u = s.user_dirs(over).ok()?;
    let ini_dir = if s.profile.settings.local_settings == Some(true) {
        s.profile.dir.clone()
    } else {
        u.my_games.clone()
    };
    let mut rel = "Saves\\".to_string();
    for name in ["skyrim.ini", "skyrimcustom.ini"] {
        if let Some(p) = crate::launch::find_file_ci(&ini_dir, name)
            && let Ok(data) = std::fs::read(&p)
            && let Some(v) = crate::preflight::checks::ini_values(&data, "General", "sLocalSavePath").pop()
            && !v.trim().is_empty()
        {
            rel = v.trim().to_string();
        }
    }
    Some(u.my_games.join(rel.trim_end_matches(['\\', '/'])))
}

/// The `.ess` saves of `dir`, newest first.
pub fn list_saves_in(dir: &Path) -> Vec<crate::api::SaveSummary> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(SystemTime, crate::api::SaveSummary)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ess")) {
                return None;
            }
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            let mtime = meta.modified().ok()?;
            let h = doryx_insight::save::read_header(&p);
            Some((
                mtime,
                crate::api::SaveSummary {
                    file: p.display().to_string(),
                    name: p.file_stem()?.to_string_lossy().into_owned(),
                    time: DateTime::<Local>::from(mtime).to_rfc3339_opts(SecondsFormat::Secs, false),
                    size_bytes: meta.len(),
                    character: h.as_ref().map(|h| h.character.clone()).filter(|c| !c.is_empty()),
                    level: h.as_ref().map(|h| h.level),
                    location: h.as_ref().map(|h| h.location.clone()).filter(|l| !l.is_empty()),
                },
            ))
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.name.cmp(&a.1.name)));
    out.into_iter().map(|(_, s)| s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_causes_are_merged() {
        let rabbit = "Падение при фоновой подгрузке актёра «Кролик»: нулевой указатель (rcx = 0)";
        let deer = "Падение при фоновой подгрузке актёра «Олень»: нулевой указатель (rcx = 0)";
        assert_eq!(
            merge_causes(&[deer, rabbit]).unwrap(),
            "Падение при фоновой подгрузке актёра: нулевой указатель (rcx = 0) (в журналах \
             группы: «Олень», «Кролик»)"
        );
        let a = "Перегрузка Papyrus при сохранении (Overstressed, 225 работающих стеков)";
        let b = "Перегрузка Papyrus при сохранении (Overstressed, 215 работающих стеков)";
        assert_eq!(merge_causes(&[a, b]).unwrap(), a, "numbers are details");
        assert_eq!(merge_causes(&[a]).unwrap(), a);
        assert_eq!(
            merge_causes(&[a, rabbit]).unwrap(),
            format!("{a} (в других журналах группы причина описана иначе)")
        );
        assert_eq!(merge_causes(&[]), None);
    }

    const LOG: &str = "Skyrim SSE v1.6.1170\r\nCrashLoggerSSE v1-15-0-0\r\n\r\n\
Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FF6E3A3F5B0 SkyrimSE.exe+0B3F5B0\tmov rax, [rcx]\r\n\
\r\nSYSTEM SPECS:\r\n\tOS: Microsoft Windows 11\r\n\r\n\
PROBABLE CALL STACK:\r\n\t[ 0] 0x7FF6E3A3F5B0       SkyrimSE.exe+0B3F5B0\tmov rax, [rcx]\r\n\
\t[ 1] 0x7FFB12345678       hdtSMP64.dll+0012345\r\n\t[ 2] 0x7FFB12345679       KERNEL32.DLL+0001234\r\n\r\n\
REGISTERS:\r\n\tRAX 0x0 (size_t)\r\n\tRCX 0x1 (TESObjectREFR*) File: \"Northern Roads.esp\" Modified by: Skyrim.esm -> Update.esm -> USSEP.esp\r\n\r\n\
MODULES:\r\n\tFoo.dll 0x0\r\n\r\nPLUGINS:\r\n\t[ 0] Other.esp\r\n";

    /// A cached analysis from an older analyzer (or from before the analyzer version existed) is
    /// ignored and recomputed; a current one is used as is.
    #[test]
    fn cached_analyses_of_an_older_analyzer_are_recomputed() {
        let dir = std::env::temp_dir().join(format!("dxmod-crash-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = dir.join("cache");
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("crash-2026-11-13-22-12-29.log");
        std::fs::write(&log, LOG).unwrap();
        let entry = cache.join("crash-2026-11-13-22-12-29.log.json");
        let (fresh, _) = analysis_cached(&cache, &log).unwrap();
        let stored: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&entry).unwrap()).unwrap();
        assert_eq!(
            stored["analyzer"],
            doryx_insight::crashlog::ANALYZER_VERSION
        );
        // A current entry is used as is (even a doctored one proves the cache is read).
        let doctor = |analyzer: Option<u32>| {
            let mut v = stored.clone();
            v["analysis"]["signature"] = "STALE".into();
            match analyzer {
                Some(a) => v["analyzer"] = a.into(),
                None => {
                    v.as_object_mut().unwrap().remove("analyzer");
                }
            }
            std::fs::write(&entry, serde_json::to_vec(&v).unwrap()).unwrap();
        };
        doctor(Some(doryx_insight::crashlog::ANALYZER_VERSION));
        assert_eq!(analysis_cached(&cache, &log).unwrap().0.signature, "STALE");
        // An older analyzer, or an entry written before the version existed: recomputed.
        for old in [Some(doryx_insight::crashlog::ANALYZER_VERSION - 1), None] {
            doctor(old);
            let (again, _) = analysis_cached(&cache, &log).unwrap();
            assert_eq!(again, fresh, "{old:?}");
            let stored: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&entry).unwrap()).unwrap();
            assert_eq!(
                stored["analyzer"],
                doryx_insight::crashlog::ANALYZER_VERSION,
                "rewritten"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn crash_logger_format() {
        let (cause, suspects) = analyze(LOG);
        assert_eq!(
            cause.as_deref(),
            Some("Ошибка доступа к памяти в модуле hdtSMP64.dll")
        );
        assert_eq!(
            suspects,
            ["hdtSMP64.dll", "Northern Roads.esp", "USSEP.esp"]
        );
        assert_eq!(analyze("garbage"), (None, Vec::new()));
        let skse_only = "Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x1 SkyrimSE.exe+0B3F5B0\n\
            PROBABLE CALL STACK:\n\t[ 0] 0x1 skse64_1_6_1170.dll+0001\n\t[ 1] 0x2 PapyrusUtil.dll+0002\n";
        assert_eq!(
            analyze(skse_only).0.as_deref(),
            Some("Ошибка доступа к памяти в модуле PapyrusUtil.dll"),
            "the SKSE runtime is only a caller"
        );
        let game =
            "Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x1 SkyrimSE.exe+0B3F5B0\n";
        assert_eq!(
            analyze(game).0.as_deref(),
            Some("Ошибка доступа к памяти в коде игры (SkyrimSE.exe+0B3F5B0)")
        );
        let t = time_from_name("crash-2026-11-13-22-41-07.log").unwrap();
        assert!(t.starts_with("2026-11-13T22:41:07"), "{t}");
        assert!(time_from_name("crash-x.log").is_none());
    }
}
