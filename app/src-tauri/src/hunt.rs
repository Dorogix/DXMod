//! «Охотник на виновника вылета»: autobisection in a separate test profile.
//!
//! [`plan`]: the bisection itself (dependency closure, halves, answers, pair search), pure and
//! persisted in `<instance>\dxmod\hunt.json`.
//!
//! **The test profile** «DXMod — Охотник» ([`build_test_profile`]) is a copy of the active
//! profile's files with `LocalSaves=true` / `LocalSettings=true`, the game INIs (copied from My
//! Games when the real profile has none) and its own `saves\` holding only the chosen save and
//! its `.skse` co-save. It is built in `<instance>\dxmod\hunt\staging` and moved into
//! `profiles\` with one write-through rename; `hunt.json` is written last (the commit point), so
//! a power cut never leaves half a profile or a hunt without its profile. The real profile and
//! its saves are only read. The real profile's lists are kept in `dxmod\hunt\base`; every step
//! writes the test profile's lists from them with the step's mods disabled.
//!
//! **Launches** ([`Core::hunt_launch`]) run the primary game executable with the test profile's
//! own session through the normal VFS path (`launch.rs`, profile override): the user's session,
//! active profile and files are never switched or written, and preflight does not gate it. The
//! session is recorded in the timeline under the test profile («Охота: шаг N — …»), so it never
//! counts as a «last working build» of the real profile. At the exit DXMod suggests an answer
//! (`detected`): a new crash log with the hunted signature → crash; another signature → unsure,
//! said in `message`; a normal exit after the minimum session → no crash. The user always
//! answers ([`Core::hunt_answer`]).
//!
//! **Nothing a test run writes stays in the build**: new files go to the step's own overwrite
//! `dxmod\hunt\overwrite\step-N` (the only VFS create target besides the test profile's saves;
//! the instance's `overwrite\` stays visible read-only), the Root deploy is isolated (config files
//! copied, every change of the game folder kept in `step-N\Root`), and files changed in place
//! (usvfs writes an existing file where it lies, like MO2) are put back by the [`guard`] after the
//! run, their run versions kept in `dxmod\hunt\changed\step-N`.
//!
//! **Candidates** ([`HuntCandidates`]): `since-last-good` = mods changed between the last game
//! without a crash and the group's first crash (`getCrashGroups`); `suspects` = the mods of the
//! group's suspects plus those; `all-enabled` = every enabled mod. Never candidates: separators,
//! SKSE itself (a `Root` with `skse64_loader.exe` / `skse64_*.dll`), Address Library
//! (`SKSE\Plugins\versionlib-*.bin`) — the game would not start without them — and mods that
//! hold only sound, music, video, strings or documents (they cannot crash the game). Texture mods
//! stay candidates: a broken texture can crash.
//!
//! **Persistence**: `<instance>\dxmod\hunt.json` (temp file + flush + write-through rename) after
//! every change, before a launch starts. On open an active hunt is resumed (the real profile is
//! made active if the test profile was), and a launch DXMod did not see end is settled from the
//! crash logs written since it started.

pub mod guard;
pub mod plan;

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{Local, SecondsFormat, TimeZone};
use doryx_core::text::{eq_fold, fold_case};
use serde::{Deserialize, Serialize};

use crate::api::{HuntCandidates, HuntOptions, HuntOutcome, HuntState, HuntStep};
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};
use plan::{Answer, Graph, Phase, Plan};

/// Name of the test profile.
pub const TEST_PROFILE: &str = "DXMod — Охотник";
/// `<instance>\dxmod\hunt.json`.
pub const HUNT_FILE: &str = "hunt.json";
/// `<instance>\dxmod\hunt\` (base lists, staging).
pub const HUNT_DIR: &str = "hunt";
/// Profile list files rebuilt for every step from the base copy.
pub const LISTS: [&str; 4] = [
    "modlist.txt",
    "plugins.txt",
    "loadorder.txt",
    "lockedorder.txt",
];
/// The game INIs a profile with `LocalSettings` has.
const GAME_INIS: [&str; 3] = ["Skyrim.ini", "SkyrimPrefs.ini", "SkyrimCustom.ini"];

/// (`hunt.json`, base lists folder, staging folder) of an instance's `dxmod` folder.
pub fn hunt_paths(instance_dxmod: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let dir = instance_dxmod.join(HUNT_DIR);
    (
        instance_dxmod.join(HUNT_FILE),
        dir.join("base"),
        dir.join("staging"),
    )
}

/// `settings.ini` with `[General] LocalSaves=true` and `LocalSettings=true` through the shared
/// INI model: every other byte kept (a missing key goes after the last key of `[General]`; a
/// file without `[General]` gets it at the top, as before). Refused (Russian) when the model
/// cannot edit the file — UTF-16, NUL bytes…: a second `[General]`, or UTF-8 bytes in front of
/// UTF-16 ones, would make a profile MO2 and DXMod read differently. A file that already has
/// both flags is returned as it is.
pub fn set_general_flags(data: &[u8]) -> Result<Vec<u8>, String> {
    use doryx_insight::ini::{Edit, Eol, IniDoc, same_value};
    let doc = IniDoc::parse(data);
    let flags = ["LocalSaves", "LocalSettings"];
    if flags.iter().all(|k| doc.value("General", k).is_some_and(|v| same_value(&v, "true"))) {
        return Ok(data.to_vec());
    }
    if let Some(r) = doc.read_only {
        return Err(format!("settings.ini профиля: {}", r.text()));
    }
    let has_general = doc.sections().iter().any(|s| s.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("General")));
    if !has_general && !data.is_empty() {
        let eol = if doc.majority_eol() == Eol::Lf { "\n" } else { "\r\n" };
        let body = data.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(data);
        let mut out = data.get(..data.len() - body.len()).unwrap_or_default().to_vec();
        out.extend_from_slice(format!("[General]{eol}LocalSaves=true{eol}LocalSettings=true{eol}").as_bytes());
        out.extend_from_slice(body);
        return Ok(out);
    }
    let edits: Vec<Edit> = flags
        .iter()
        .map(|k| Edit::Ensure { section: "General".into(), key: (*k).into(), value: "true".into() })
        .collect();
    doc.apply(&edits).map_err(|e| format!("settings.ini профиля: {e}"))
}

/// Builds the test profile in `staging` (emptied first: only DXMod's own leftovers live
/// there) from the real profile folder `real`: every top-level file, `settings.ini` with the
/// local flags, the game INIs from `my_games` when the real profile has none, and `saves\` with
/// only `save` (+ its `.skse`). Reads `real`, `my_games` and `save`; writes only `staging`.
pub fn build_test_profile(
    real: &Path,
    my_games: &Path,
    staging: &Path,
    save: Option<&Path>,
) -> io::Result<()> {
    if staging.exists() {
        std::fs::remove_dir_all(staging)?;
    }
    std::fs::create_dir_all(staging.join("saves"))?;
    let mut has_ini = false;
    for e in std::fs::read_dir(real)?.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case("settings.ini") {
            continue;
        }
        has_ini |= GAME_INIS.iter().any(|n| name.eq_ignore_ascii_case(n));
        std::fs::copy(&p, staging.join(&name))?;
    }
    if !has_ini {
        for n in GAME_INIS {
            if let Some(p) = crate::launch::find_file_ci(my_games, n) {
                std::fs::copy(&p, staging.join(n))?;
            }
        }
    }
    let settings = std::fs::read(real.join("settings.ini")).unwrap_or_default();
    std::fs::write(staging.join("settings.ini"), set_general_flags(&settings).map_err(io::Error::other)?)?;
    if let Some(s) = save {
        let name = s
            .file_name()
            .ok_or_else(|| io::Error::other("сохранение без имени файла"))?;
        std::fs::copy(s, staging.join("saves").join(name))?;
        let co = s.with_extension("skse");
        if co.is_file()
            && let Some(n) = co.file_name()
        {
            std::fs::copy(&co, staging.join("saves").join(n))?;
        }
    }
    Ok(())
}

/// Makes room for a test profile `name` («DXMod — Охотник», «DXMod — Примерочная»): a leftover
/// `profiles\<name>` (an older test of the same kind) goes to `dxmod\replaced\<name>-<stamp>`
/// with one write-through rename; nothing is deleted. The caller then moves its staging folder
/// (built by [`build_test_profile`]) to `inst.profile_dir(name)` the same way.
pub fn clear_test_profile(inst: &doryx_core::Instance, dxmod: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let target = inst.profile_dir(name);
    if !target.exists() {
        return Ok(None);
    }
    let replaced = dxmod.join(crate::install::REPLACED_DIR);
    std::fs::create_dir_all(&replaced)?;
    let to = free_name(&replaced, name);
    crate::timeline::store::durable_rename_dir(&target, &to)?;
    Ok(Some(to))
}

/// The dependency graph of the session's enabled mods for the closure of a step:
/// - every root plugin of an enabled mod provides `master:<name>`; each one needs its masters
///   (TES4 header); a plugin the game's Data folder has too is never lost;
/// - `needs` (mod name → hard framework ids, from the preflight data or doryx-insight) adds
///   `fw:<id>` needs; a framework is provided by enabled mods that have one of its files (Data
///   or `Root`), or by the game folder (never lost). Frameworks of an any-of group count each
///   member's providers.
pub fn dependency_graph(
    s: &crate::state::Session,
    needs: &std::collections::HashMap<String, Vec<String>>,
) -> plan::Graph {
    use doryx_core::ModKind;
    use doryx_core::text::fold_case;
    let mods: Vec<(&str, &Path)> = s
        .profile
        .enabled_mod_folders()
        .filter(|m| m.kind == ModKind::Regular)
        .filter_map(|m| m.path.as_deref().map(|p| (m.name.as_str(), p)))
        .collect();
    let mut g = plan::Graph::new(mods.iter().map(|(n, _)| n.to_string()).collect());
    let data = &s.instance.game.data_dir;
    // Plugins: who provides them, and what they need.
    for (i, (_, dir)) in mods.iter().enumerate() {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !doryx_insight::crashlog::is_plugin_file(&name) || !e.path().is_file() {
                continue;
            }
            let r = g.resource(&format!("master:{}", fold_case(&name)));
            g.provide(i as u32, r);
            if crate::launch::find_file_ci(data, &name).is_some() {
                g.fixed[r as usize] = true;
            }
            let masters = doryx_insight::files::read_plugin_header(&e.path())
                .and_then(|h| doryx_insight::plugin::masters(&name, &h).ok())
                .unwrap_or_default();
            for m in masters {
                let r = g.resource(&format!("master:{}", fold_case(&m)));
                if crate::launch::find_file_ci(data, &m).is_some() {
                    g.fixed[r as usize] = true;
                }
                g.require(i as u32, r);
            }
        }
    }
    // Frameworks.
    let providers_of = |id: &str| -> (Vec<u32>, bool) {
        let mut out = Vec::new();
        let mut fixed = false;
        let Some(fw) = doryx_insight::data::framework(id) else {
            return (out, true); // unknown: never pulls anything
        };
        let ids: Vec<&str> = if fw.any_of.is_empty() {
            vec![id]
        } else {
            fw.any_of.iter().map(String::as_str).collect()
        };
        for id in ids {
            let Some(f) = doryx_insight::data::framework(id) else {
                continue;
            };
            if f.provided_by.special.is_some()
                || (f.provided_by.data.is_empty() && f.provided_by.root.is_empty())
            {
                fixed = true; // checked another way (Address Library, executables): not ours to pull
                continue;
            }
            for rel in &f.provided_by.data {
                let rel = rel.replace('/', "\\");
                if data.join(&rel).is_file() {
                    fixed = true;
                }
                for (i, (_, dir)) in mods.iter().enumerate() {
                    if dir.join(&rel).is_file() && !out.contains(&(i as u32)) {
                        out.push(i as u32);
                    }
                }
            }
            for name in &f.provided_by.root {
                if s.instance.game.path.join(name).is_file() {
                    fixed = true;
                }
                for (i, (_, dir)) in mods.iter().enumerate() {
                    if dir.join("Root").join(name).is_file() && !out.contains(&(i as u32)) {
                        out.push(i as u32);
                    }
                }
            }
        }
        (out, fixed)
    };
    let mut known: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    for (i, (name, _)) in mods.iter().enumerate() {
        let Some(ids) = needs.get(&fold_case(name).into_owned()) else {
            continue;
        };
        for id in ids {
            let r = match known.get(id) {
                Some(&r) => r,
                None => {
                    let r = g.resource(&format!("fw:{id}"));
                    let (ps, fixed) = providers_of(id);
                    for p in ps {
                        g.provide(p, r);
                    }
                    g.fixed[r as usize] = fixed;
                    known.insert(id.clone(), r);
                    r
                }
            };
            // A mod that provides the framework itself does not need it.
            if !g.providers[r as usize].contains(&(i as u32)) {
                g.require(i as u32, r);
            }
        }
    }
    g
}

// ------------------------------------------------------------------------------ the hunt

/// Event name (payload `HuntState`).
pub const EV_HUNT: &str = "hunt";
/// Version of `hunt.json`.
const FILE_VERSION: u32 = 1;
/// A crash log written this long after a step's exit still counts for it.
const LATE_CRASH_MS: i64 = 120_000;

/// The hunt state of the core.
#[derive(Default)]
pub struct HuntRuntime {
    /// One hunt operation at a time (start, launch bookkeeping, answer, stop).
    op: Mutex<()>,
    /// A hunt launch is being started (until the launch has registered as `preparing`).
    launching: std::sync::atomic::AtomicBool,
    /// The loaded `hunt.json`: (instance folder, file).
    cache: Mutex<Option<(PathBuf, HuntFile)>>,
}

/// The launch of the current step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Launched {
    pub started_ms: i64,
    /// `None` until DXMod saw the exit.
    pub ended_ms: Option<i64>,
    /// Crash Logger's folder.
    pub crash_dir: String,
    /// Crash logs there at the launch (name, mtime Unix ms): older ones never count.
    #[serde(default)]
    pub before: Vec<(String, i64)>,
    /// A normal launch started then: later crash logs belong to it, never to this step.
    #[serde(default)]
    pub cutoff_ms: Option<i64>,
}

/// `hunt.json`: everything needed to resume after a restart or a power cut.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HuntFile {
    pub version: u32,
    pub active: bool,
    /// The instance folder.
    pub instance: String,
    /// The user's profile the test profile was copied from.
    pub real_profile: String,
    pub profile: String,
    pub signature: Option<String>,
    pub mode: HuntCandidates,
    /// File name of the save copied into the test profile.
    pub save: Option<String>,
    pub graph: Graph,
    pub plan: Plan,
    /// Number of the current (or last) step.
    pub step: u32,
    pub current: Option<HuntStep>,
    pub history: Vec<HuntStep>,
    pub launched: Option<Launched>,
    pub message: String,
    /// What DXMod saw in the current step (another crash, a short session...).
    pub note: Option<String>,
    pub started_at: String,
    /// The test profile was kept by `stopHunt(true)`.
    #[serde(default)]
    pub kept: bool,
}

fn now_ms() -> i64 {
    crate::runtime::now_ms()
}

fn iso(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, false))
        .unwrap_or_default()
}

fn stamp() -> String {
    Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()
}

fn io_err(what: &str, e: impl std::fmt::Display) -> AppError {
    AppError::new(format!("Охотник: {what}: {e}"))
}

/// A free `<dir>\<name>-<stamp>` (then `_2`, `_3`...).
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let base = format!("{name}-{}", stamp());
    let mut p = dir.join(&base);
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{base}_{n}"));
        n += 1;
    }
    p
}

/// Why a mod is never a candidate (SKSE, Address Library, sound / music / text only).
pub fn excluded_reason(dir: &Path) -> Option<&'static str> {
    let root = dir.join("Root");
    if let Ok(rd) = std::fs::read_dir(&root) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            if n == "skse64_loader.exe" || (n.starts_with("skse64_") && n.ends_with(".dll")) {
                return Some("SKSE");
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(dir.join("SKSE").join("Plugins")) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            if (n.starts_with("versionlib-") || n.starts_with("version-")) && n.ends_with(".bin") {
                return Some("Address Library");
            }
        }
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return None;
    };
    let harmless_dirs = [
        "sound",
        "music",
        "video",
        "strings",
        "docs",
        "fomod",
        "readme",
        "screenshots",
        "images",
    ];
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_ascii_lowercase();
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
        if is_dir {
            if !harmless_dirs.contains(&n.as_str()) {
                return None;
            }
        } else if [
            ".esp", ".esm", ".esl", ".bsa", ".ba2", ".dll", ".exe", ".ini",
        ]
        .iter()
        .any(|x| n.ends_with(x))
            && n != "meta.ini"
        {
            return None;
        }
    }
    Some("только звуки, музыка или тексты")
}

/// `SkyrimSE.exe` or its loader runs (started by anyone).
fn game_running(procs: &crate::procs::Procs) -> bool {
    crate::launch::GAME_PROCESSES
        .iter()
        .any(|n| !procs.pids_by_name(n).is_empty())
}

/// The guard folder and the step's folders under `<instance>\dxmod\hunt`.
fn guard_dir(dxmod: &Path) -> PathBuf {
    dxmod.join(HUNT_DIR).join("guard")
}

/// A restore of the hunt's guard is due (a run may have changed mod configs and they are not
/// put back yet): an edit of a mod config now would be undone by that restore.
pub(crate) fn guard_pending(dxmod: &Path) -> bool {
    guard::load(&guard_dir(dxmod)).pending
}

/// `<instance>\dxmod\hunt\overwrite\step-N`: new files of the step's run.
pub fn step_overwrite(dxmod: &Path, step: u32) -> PathBuf {
    dxmod
        .join(HUNT_DIR)
        .join("overwrite")
        .join(format!("step-{step}"))
}

/// `<instance>\dxmod\hunt\changed`: the run's versions of files DXMod put back (`step-N\`).
pub fn changed_root(dxmod: &Path) -> PathBuf {
    dxmod.join(HUNT_DIR).join("changed")
}

/// What DXMod suggests for a finished step: (`detected`, a Russian note). `steam_fail`: the
/// game did not start because of Steam (`timeline::steam_fail`), which the note names.
pub fn judge(
    target: Option<&str>,
    new_signatures: &[String],
    exit_code: Option<u32>,
    game_seen: bool,
    duration_ms: i64,
    ok_min_ms: i64,
    steam_fail: bool,
) -> (Option<HuntOutcome>, Option<String>) {
    let same = |s: &String| target.is_none_or(|t| eq_fold(t, s));
    if new_signatures.iter().any(same) {
        return (Some(HuntOutcome::Crash), None);
    }
    if let Some(other) = new_signatures.first() {
        return (
            Some(HuntOutcome::Unsure),
            Some(format!(
                "Был другой вылет ({other}), не тот, который ищем. Если до места вылета вы не \
                 дошли, ответьте «Не уверен»."
            )),
        );
    }
    if exit_code.is_some_and(|c| c >= 0xC000_0000) {
        return if target.is_none() {
            (Some(HuntOutcome::Crash), None)
        } else {
            (
                Some(HuntOutcome::Unsure),
                Some(
                    "Игра упала, но журнала Crash Logger нет — нельзя сказать, тот ли это вылет."
                        .into(),
                ),
            )
        };
    }
    if steam_fail {
        return (
            None,
            Some("Игра не запустилась из-за Steam — проверка не считается. Ответьте сами.".into()),
        );
    }
    if game_seen && exit_code == Some(0) && duration_ms >= ok_min_ms {
        return (
            Some(HuntOutcome::NoCrash),
            Some("Игра закрылась без вылета.".into()),
        );
    }
    let why = if !game_seen {
        "Игра не запустилась (SkyrimSE.exe не появился)."
    } else if duration_ms < ok_min_ms {
        "Игра закрылась слишком быстро — проверка не считается."
    } else {
        "DXMod не видел, как закончилась игра."
    };
    (None, Some(format!("{why} Ответьте сами.")))
}

impl HuntFile {
    fn name(&self, id: u32) -> String {
        self.graph
            .mods
            .get(id as usize)
            .cloned()
            .unwrap_or_default()
    }

    fn names(&self, ids: &[u32]) -> Vec<String> {
        ids.iter().map(|&i| self.name(i)).collect()
    }

    /// The culprit names, when found.
    fn culprit(&self) -> Option<Vec<String>> {
        self.plan.culprit.as_ref().map(|c| self.names(c))
    }

    /// Mods still suspected.
    fn candidates(&self) -> Vec<String> {
        let mut ids: Vec<u32> = self.plan.keep.clone();
        match self.plan.phase {
            Phase::Search | Phase::Confirm => ids.extend(self.plan.pool.iter().copied()),
            Phase::Sufficiency => ids.extend(self.plan.assumed.iter().copied()),
            Phase::Done => {}
        }
        if let Some(c) = &self.plan.culprit {
            ids.extend(c.iter().copied());
        }
        let set: BTreeSet<u32> = ids.into_iter().collect();
        set.into_iter().map(|i| self.name(i)).collect()
    }

    /// Mods out of suspicion (proven, or for a single culprit).
    fn cleared(&self) -> Vec<String> {
        let cand: BTreeSet<String> = self.candidates().into_iter().collect();
        let mut ids: Vec<u32> = self.plan.cleared.clone();
        // Mods dropped by «no crash» answers are innocent only if the culprit set found is
        // enough for the crash: listed once that is known, never before.
        let confirmed = self.plan.phase == Phase::Done
            && self.plan.culprit.as_ref().is_some_and(|c| !c.is_empty())
            && !self.plan.capped
            && !self.plan.unchecked
            && !self.plan.inseparable;
        if confirmed {
            ids.extend(self.plan.assumed.iter().copied());
        }
        let set: BTreeSet<u32> = ids.into_iter().collect();
        set.into_iter()
            .map(|i| self.name(i))
            .filter(|n| !cand.contains(n))
            .collect()
    }

    /// Puts the plan's next step into `current` with its message.
    fn next_step(&mut self) {
        self.launched = None;
        self.note = None;
        match self.plan.current.clone() {
            Some(sp) => {
                self.step += 1;
                self.current = Some(HuntStep {
                    step: self.step,
                    disabled: self.names(&sp.disabled),
                    outcome: None,
                    detected: None,
                    at: iso(now_ms()),
                });
            }
            None => self.current = None,
        }
        self.message = self.compose_message();
    }

    fn compose_message(&self) -> String {
        let quote = |v: &[String]| {
            v.iter()
                .map(|n| format!("«{n}»"))
                .collect::<Vec<_>>()
                .join(" и ")
        };
        let how = "Нажмите «Запустить игру для проверки», загрузите тестовое сохранение и \
                   играйте там, где обычно вылетает. Не сохраняйтесь. Потом ответьте, был ли вылет.";
        let mut msg = match (&self.plan.current, self.plan.phase) {
            (_, Phase::Done) => {
                if self.plan.not_found {
                    "Вылет повторялся при любых проверках: виновник не среди выбранных кандидатов. \
                     Завершите охоту и начните новую со всех включённых модов."
                        .to_string()
                } else if self.plan.inseparable {
                    format!(
                        "Эти моды нельзя проверить по отдельности (одни не загружаются без других), \
                         виновник среди них: {}.",
                        quote(&self.culprit().unwrap_or_default())
                    )
                } else {
                    let culprit = self.culprit().unwrap_or_default();
                    let verdict = match culprit.as_slice() {
                        [one] if self.plan.unchecked => format!(
                            "Вылет пропадает без «{one}». Проверить, хватает ли его одного, не \
                             получилось."
                        ),
                        [one] => format!(
                            "Виновник найден: «{one}». Его можно выключить в основном профиле."
                        ),
                        many if self.plan.capped => format!(
                            "Для вылета нужны все эти моды: {}. Возможно, нужен и ещё один: DXMod \
                             ищет не больше {} модов, которые вызывают вылет только вместе.",
                            quote(many),
                            plan::MAX_SET
                        ),
                        many if self.plan.unchecked => format!(
                            "Вылет пропадает без любого из них: {}. Хватает ли их без остальных, \
                             проверить не получилось.",
                            quote(many)
                        ),
                        many => format!(
                            "Вылет вызывают только вместе: {}. Достаточно выключить один из них.",
                            quote(many)
                        ),
                    };
                    let co = self.co_disabled();
                    let co = if co.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " Вместе с {} каждый раз выключались зависящие моды (без {} они не \
                             загружаются): {}. Если они не менялись, виновником может быть и один из \
                             них.",
                            if culprit.len() == 1 {
                                "ним"
                            } else {
                                "ними"
                            },
                            if culprit.len() == 1 {
                                "него"
                            } else {
                                "них"
                            },
                            co.iter()
                                .take(5)
                                .map(|n| format!("«{n}»"))
                                .collect::<Vec<_>>()
                                .join(", ")
                                + &if co.len() > 5 {
                                    format!(" и ещё {}", co.len() - 5)
                                } else {
                                    String::new()
                                }
                        )
                    };
                    format!("{verdict}{co} Нажмите «Завершить», чтобы вернуться к своему профилю.")
                }
            }
            (Some(sp), Phase::Confirm) => format!(
                "Остался один кандидат — {}. Проверка: выключен только он (и то, что без него не \
                 загрузится). {how}",
                quote(&self.names(&sp.tested))
            ),
            (Some(sp), Phase::Sufficiency) if self.plan.keep.len() == 1 => format!(
                "Найден {}. Проверим, хватает ли его одного: выключены остальные подозреваемые ({}), \
                 он включён. {how}",
                quote(&self.names(&self.plan.keep)),
                sp.tested.len()
            ),
            (Some(sp), Phase::Sufficiency) => format!(
                "Найдены {}. Проверим, хватает ли их без остальных: выключены остальные \
                 подозреваемые ({}), они включены. {how}",
                quote(&self.names(&self.plan.keep)),
                sp.tested.len()
            ),
            (Some(sp), _) => {
                let lead = if self.plan.unsure_streak > 0 && self.plan.unsure_streak % 2 == 1 {
                    "Повторите этот же шаг. "
                } else if sp.other_half {
                    "Пробуем другую половину. "
                } else {
                    ""
                };
                let intro = if self.step == 1 && self.history.is_empty() {
                    "Охота идёт в отдельном профиле «DXMod — Охотник»: ваш профиль и сохранения не \
                     меняются. Новые файлы игры попадают в dxmod\\hunt\\overwrite. Файлы настроек \
                     (.ini, .json, .toml, .yaml, .txt, .xml, .cfg) в SKSE\\Plugins и MCM\\Settings \
                     включённых модов и файлы overwrite, которые игра меняет на месте, DXMod после \
                     каждого запуска возвращает как были; изменение, при котором у файла не \
                     меняются ни размер, ни время записи, не заметно. "
                } else {
                    ""
                };
                format!(
                    "{intro}{lead}Шаг {}: выключено {}, из них подозреваемых {} из {}. {how}",
                    self.step,
                    crate::ru::count(sp.disabled.len(), ["мод", "мода", "модов"]),
                    sp.tested.len(),
                    self.plan.pool.len()
                )
            }
            (None, _) => "Охота остановлена.".to_string(),
        };
        if !self.active && self.plan.phase != Phase::Done {
            msg = "Охота прервана.".into();
        }
        if let Some(n) = &self.note {
            msg = format!("{n} {msg}");
        }
        msg
    }

    /// Mods that had to be disabled together with the culprit (they cannot load without it) and
    /// were never proven innocent on their own.
    fn co_disabled(&self) -> Vec<String> {
        let Some(c) = &self.plan.culprit else {
            return Vec::new();
        };
        let culprit: BTreeSet<u32> = c.iter().copied().collect();
        let cleared: BTreeSet<u32> = self.plan.cleared.iter().copied().collect();
        let mut out: BTreeSet<u32> = BTreeSet::new();
        for &x in c {
            let one: BTreeSet<u32> = [x].into_iter().collect();
            out.extend(
                self.graph
                    .closure(&one)
                    .into_iter()
                    .filter(|m| !culprit.contains(m) && !cleared.contains(m)),
            );
        }
        out.into_iter().map(|i| self.name(i)).collect()
    }

    fn to_api(&self) -> HuntState {
        HuntState {
            active: self.active,
            signature: self.signature.clone(),
            profile: (self.active || self.kept).then(|| self.profile.clone()),
            save: self.save.clone(),
            candidates: self.candidates(),
            cleared: self.cleared(),
            step: self.step,
            steps_left_estimate: if self.active {
                self.plan.steps_left()
            } else {
                0
            },
            current: if self.active {
                self.current.clone()
            } else {
                None
            },
            history: self.history.clone(),
            culprit: self.culprit(),
            message: self.message.clone(),
        }
    }
}

/// The state shown when there is no hunt.
fn idle_state() -> HuntState {
    HuntState {
        active: false,
        signature: None,
        profile: None,
        save: None,
        candidates: Vec::new(),
        cleared: Vec::new(),
        step: 0,
        steps_left_estimate: 0,
        current: None,
        history: Vec::new(),
        culprit: None,
        message: "Охота не идёт. Выберите вылет и начните поиск виновника.".into(),
    }
}

/// The profile to open: the real one when an active hunt's test profile was remembered.
pub fn profile_on_open(inst: &doryx_core::Instance, profile: &str) -> String {
    if eq_fold(profile, TEST_PROFILE) {
        let (file, _, _) = hunt_paths(&crate::recovery::instance_data_dir(inst));
        if let Some(f) = std::fs::read(&file)
            .ok()
            .and_then(|d| serde_json::from_slice::<HuntFile>(&d).ok())
            && f.active
            && inst.profile_dir(&f.real_profile).is_dir()
        {
            return f.real_profile;
        }
    }
    profile.to_string()
}

impl Core {
    /// The open instance and its `dxmod` folder.
    fn hunt_where(&self) -> AppResult<(Arc<doryx_core::Instance>, PathBuf)> {
        self.with_session(|s| {
            Ok((
                s.instance.clone(),
                crate::recovery::instance_data_dir(&s.instance),
            ))
        })
    }

    /// The hunt of the instance (cached; `None` = none started there).
    fn hunt_load(&self, inst_dir: &Path, dxmod: &Path) -> Option<HuntFile> {
        {
            let c = lock(&self.hunt.cache);
            if let Some((d, f)) = c.as_ref()
                && eq_fold(&d.to_string_lossy(), &inst_dir.to_string_lossy())
            {
                return Some(f.clone());
            }
        }
        let (file, _, _) = hunt_paths(dxmod);
        let data = std::fs::read(&file).ok()?;
        match serde_json::from_slice::<HuntFile>(&data) {
            Ok(f) => {
                *lock(&self.hunt.cache) = Some((inst_dir.to_path_buf(), f.clone()));
                Some(f)
            }
            Err(e) => {
                self.log(&format!("hunt: {} unreadable: {e}", file.display()));
                None
            }
        }
    }

    /// Writes `hunt.json` durably and caches it.
    fn hunt_save(&self, inst_dir: &Path, dxmod: &Path, f: &HuntFile) -> AppResult<()> {
        let (file, _, _) = hunt_paths(dxmod);
        let data = serde_json::to_vec_pretty(f).map_err(|e| io_err("состояние не записано", e))?;
        std::fs::create_dir_all(dxmod).map_err(|e| io_err("папка dxmod", e))?;
        crate::timeline::store::write_durable(&file, &data)
            .map_err(|e| io_err("hunt.json не записан", e))?;
        *lock(&self.hunt.cache) = Some((inst_dir.to_path_buf(), f.clone()));
        Ok(())
    }

    /// A hunt of `inst` is active (its plan names mod folders: a rename waits for its end).
    pub(crate) fn hunt_active_in(&self, inst: &doryx_core::Instance) -> bool {
        let dxmod = crate::recovery::instance_data_dir(inst);
        self.hunt_load(&inst.dir, &dxmod).is_some_and(|f| f.active)
    }

    fn hunt_emit(&self, st: &HuntState) {
        self.events.emit(
            EV_HUNT,
            serde_json::to_value(st).unwrap_or(serde_json::Value::Null),
        );
    }

    /// Forgets the cached hunt (another instance was opened).
    pub(crate) fn hunt_session_changed(&self) {
        *lock(&self.hunt.cache) = None;
    }

    /// `getHunt`: the current hunt; a launch DXMod did not see end (a restart, a power cut) is
    /// settled from the crash logs written since it started, and a crash log written shortly
    /// after a step's exit still counts.
    pub fn get_hunt(&self) -> AppResult<HuntState> {
        self.wait_ready();
        let Ok((inst, dxmod)) = self.hunt_where() else {
            return Ok(idle_state());
        };
        let _op = lock(&self.hunt.op);
        let Some(mut f) = self.hunt_load(&inst.dir, &dxmod) else {
            return Ok(idle_state());
        };
        if f.active && self.hunt_settle(&mut f, &dxmod, true) {
            self.hunt_save(&inst.dir, &dxmod, &f)?;
        }
        Ok(f.to_api())
    }

    /// See [`Core::get_hunt`]. Returns whether `f` changed.
    fn hunt_settle(&self, f: &mut HuntFile, dxmod: &Path, restore: bool) -> bool {
        let busy = self.hunt_busy();
        let Some(l) = f.launched.clone() else {
            return false;
        };
        let Some(cur) = f.current.as_mut() else {
            return false;
        };
        let now = now_ms();
        let dir = PathBuf::from(&l.crash_dir);
        let since = |until: Option<i64>| -> Vec<String> {
            let cache = crate::crashes::cache_dir(&self.paths.data_dir);
            let mut logs: Vec<(String, std::time::SystemTime)> =
                crate::crashes::crash_log_times(&dir).into_iter().collect();
            logs.sort_by_key(|l| std::cmp::Reverse(l.1));
            logs.into_iter()
                .filter(|(n, t)| {
                    let ms = t
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as i64);
                    // Only logs written since the launch: not there before (or rewritten).
                    let fresh = l
                        .before
                        .iter()
                        .find(|(b, _)| b.eq_ignore_ascii_case(n))
                        .is_none_or(|(_, old)| ms > *old);
                    fresh && until.is_none_or(|u| ms <= u)
                })
                .filter_map(|(n, _)| crate::crashes::analysis_cached(&cache, &dir.join(n)))
                .map(|(a, _)| a.signature)
                .collect()
        };
        match l.ended_ms {
            None if !busy => {
                let sigs = since(None);
                let (det, note) = judge(
                    f.signature.as_deref(),
                    &sigs,
                    None,
                    false,
                    0,
                    i64::MAX,
                    false,
                );
                cur.detected = det;
                // The run's in-place changes are put back now (the guard is durable), unless the
                // caller does it itself (`hunt_close_run`).
                let guarded = if restore && guard::load(&guard_dir(dxmod)).pending {
                    guard::note(&guard::restore(&guard_dir(dxmod), &changed_root(dxmod)))
                } else {
                    None
                };
                f.note = Some(match (det, note) {
                    (Some(HuntOutcome::Crash), _) => {
                        "DXMod не видел конца игры, но нашёл журнал этого вылета.".to_string()
                    }
                    (_, Some(n)) if det.is_some() => n,
                    _ => {
                        "DXMod не видел, как закончилась игра (перезапуск или отключение питания). \
                          Ответьте сами."
                            .to_string()
                    }
                });
                if let Some(g) = guarded {
                    f.note = Some(format!("{} {g}", f.note.clone().unwrap_or_default()));
                }
                if let Some(l) = f.launched.as_mut() {
                    l.ended_ms = Some(now);
                }
                f.message = f.compose_message();
                true
            }
            Some(end)
                if cur.detected != Some(HuntOutcome::Crash)
                    && now - end < LATE_CRASH_MS
                    && l.cutoff_ms.is_none_or(|c| c > end) =>
            {
                let until = (end + LATE_CRASH_MS).min(l.cutoff_ms.unwrap_or(i64::MAX));
                let sigs = since(Some(until));
                if sigs
                    .iter()
                    .any(|s| f.signature.as_deref().is_none_or(|t| eq_fold(t, s)))
                {
                    cur.detected = Some(HuntOutcome::Crash);
                    f.note = Some("Журнал вылета появился после выхода из игры.".into());
                    f.message = f.compose_message();
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// Before an answer, a stop or a launch (not busy): a run DXMod did not see end is settled,
    /// and a restore that is due ([`guard`]: after a power cut, or one that failed) is done now.
    /// Returns the restore report when one ran.
    fn hunt_close_run(&self, f: &mut HuntFile, dxmod: &Path) -> Option<guard::Report> {
        let open = f.launched.as_ref().is_some_and(|l| l.ended_ms.is_none());
        if open {
            // Settles `detected`; the restore follows below.
            self.hunt_settle(f, dxmod, false);
        }
        let gdir = guard_dir(dxmod);
        if !guard::load(&gdir).pending {
            return None;
        }
        let r = guard::restore(&gdir, &changed_root(dxmod));
        if let Some(n) = guard::note(&r) {
            self.log(&format!(
                "hunt: due restore: restored {:?}, failed {:?}, no backup {:?}",
                r.restored, r.failed, r.no_backup
            ));
            f.note = Some(match f.note.take() {
                Some(old) if !old.contains(&n) => format!("{old} {n}"),
                Some(old) => old,
                None => n,
            });
        }
        Some(r)
    }

    /// Before a normal launch (ИГРАТЬ): a hunt run DXMod did not see end is settled now and its
    /// in-place changes put back, and its crash-log window is closed, so the normal session's
    /// crash logs never count for the hunt step. Refused while such a restore keeps failing (also
    /// after a stopped hunt), naming the files.
    pub(crate) fn hunt_before_normal_launch(&self) -> AppResult<()> {
        let Ok((inst, dxmod)) = self.hunt_where() else {
            return Ok(());
        };
        let _op = lock(&self.hunt.op);
        let gdir = guard_dir(&dxmod);
        let pending = guard::load(&gdir).pending;
        let mut f = self.hunt_load(&inst.dir, &dxmod).filter(|f| f.active);
        if (f.is_none() && !pending) || self.hunt_busy() {
            return Ok(()); // nothing to do, or the launch refuses by itself
        }
        let failed = match f.as_mut() {
            Some(f) => {
                let r = self.hunt_close_run(f, &dxmod);
                if let Some(l) = f.launched.as_mut() {
                    l.cutoff_ms = Some(now_ms());
                }
                f.message = f.compose_message();
                self.hunt_save(&inst.dir, &dxmod, f)?;
                self.hunt_emit(&f.to_api());
                r.filter(|r| !r.failed.is_empty())
            }
            None => {
                // A stopped hunt whose restore failed: tried again first.
                let r = guard::restore(&gdir, &changed_root(&dxmod));
                (!r.failed.is_empty()).then_some(r)
            }
        };
        match failed {
            Some(r) => Err(AppError::new(format!(
                "Игра не запущена: DXMod не смог вернуть файлы, изменённые проверкой охоты: {}. \
                 Закройте программы, которые могут их держать открытыми, и повторите. Оригиналы \
                 сохранены в {}.",
                guard::names(&r.failed),
                r.backups.display()
            ))),
            None => Ok(()),
        }
    }

    /// A hunt launch is starting, a program runs through DXMod, or the game runs at all.
    fn hunt_busy(&self) -> bool {
        self.hunt
            .launching
            .load(std::sync::atomic::Ordering::SeqCst)
            || self.events.game().is_busy()
            || game_running(&self.procs)
    }

    /// Refusals of `startHunt` / `huntLaunch`: MO2 or the game running, a restore or its repair,
    /// a launch in progress.
    fn hunt_refusals(&self, inst: &doryx_core::Instance) -> AppResult<()> {
        self.ensure_not_busy()?;
        self.archives_writes_allowed()?;
        if let Some(pid) = inst.mo2_process()? {
            return Err(doryx_core::Error::Mo2Running { pid }.into());
        }
        for name in crate::launch::GAME_PROCESSES {
            if !self.procs.pids_by_name(name).is_empty() {
                return Err(AppError::new(format!(
                    "{name} уже запущен. Закройте игру и повторите."
                )));
            }
        }
        Ok(())
    }

    /// `startHunt`: builds the test profile and the first step.
    pub fn start_hunt(&self, opts: &HuntOptions) -> AppResult<HuntState> {
        self.wait_ready();
        let (inst, dxmod) = self.hunt_where()?;
        let _op = lock(&self.hunt.op);
        if self.hunt_load(&inst.dir, &dxmod).is_some_and(|f| f.active) {
            return Err(AppError::new(
                "Охота уже идёт. Завершите или прервите её, прежде чем начинать новую.",
            ));
        }
        self.hunt_refusals(&inst)?;
        // «Примерочная»: one test profile, guard and after-launch hook at a time.
        if let Some(title) = self.tryon_active_title(&inst) {
            return Err(AppError::new(format!(
                "Идёт примерка «{title}». Решите её судьбу, затем начинайте охоту."
            )));
        }
        // The group: its suspects and the changes since the last good game.
        let groups = if opts.candidates == HuntCandidates::AllEnabled {
            Vec::new()
        } else {
            self.get_crash_groups()?
        };
        let group = match &opts.signature {
            Some(sig) => groups.iter().find(|g| eq_fold(&g.signature, sig)),
            None => groups.first(),
        };
        // The build: enabled mods, their needs, the dependency graph.
        let (profile, real_dir, my_games, mods) = self.with_session(|s| {
            if eq_fold(&s.profile.name, TEST_PROFILE) {
                return Err(AppError::new(
                    "Сейчас открыт тестовый профиль охоты. Переключитесь на свой профиль и начните снова.",
                ));
            }
            let u = s.user_dirs(self.user_dirs.as_ref())?;
            let mods: Vec<(String, PathBuf, Option<i64>)> = s
                .profile
                .enabled_mod_folders()
                .filter(|m| m.kind == doryx_core::ModKind::Regular)
                .filter_map(|m| {
                    let nexus = m.meta.as_ref().and_then(crate::nexus::meta_page_id);
                    m.path.clone().map(|p| (m.name.clone(), p, nexus))
                })
                .collect();
            Ok((s.profile.name.clone(), s.profile.dir.clone(), u.my_games, mods))
        })?;
        let needs = crate::preflight::scan::hard_needs(&self.paths.data_dir, &inst.dir, &mods);
        let graph = self.with_session(|s| Ok(dependency_graph(s, &needs)))?;
        let dir_of: HashMap<String, PathBuf> = mods
            .iter()
            .map(|(n, p, _)| (fold_case(n).into_owned(), p.clone()))
            .collect();
        let allowed = |name: &str| {
            dir_of
                .get(fold_case(name).as_ref())
                .is_some_and(|d| excluded_reason(d).is_none())
        };
        let changed: Vec<String> = group
            .map(|g| {
                g.started_after
                    .iter()
                    .flat_map(|e| e.mods.iter().cloned())
                    .collect()
            })
            .unwrap_or_default();
        let wanted: Vec<String> = match opts.candidates {
            HuntCandidates::AllEnabled => graph.mods.clone(),
            HuntCandidates::SinceLastGood => changed,
            HuntCandidates::Suspects => {
                let mut v: Vec<String> = group
                    .map(|g| g.suspects.iter().filter_map(|s| s.r#mod.clone()).collect())
                    .unwrap_or_default();
                v.extend(changed);
                v
            }
        };
        let ids: Vec<u32> = graph
            .mods
            .iter()
            .enumerate()
            .filter(|(_, n)| wanted.iter().any(|w| eq_fold(w, n)) && allowed(n))
            .map(|(i, _)| i as u32)
            .collect();
        if ids.is_empty() {
            return Err(AppError::new(match opts.candidates {
                HuntCandidates::SinceLastGood => {
                    "С последней игры без вылета включённые моды не менялись (или истории ещё нет). \
                     Выберите «подозреваемые из логов» или «все включённые моды»."
                }
                HuntCandidates::Suspects => {
                    "У этого вылета нет подозреваемых модов, которые можно выключить. Выберите «все \
                     включённые моды»."
                }
                HuntCandidates::AllEnabled => "Нет модов, которые можно проверить.",
            }));
        }
        // The save: one of the active profile's saves.
        let save = match &opts.save {
            Some(p) => {
                let p = PathBuf::from(p);
                let ok = self
                    .with_session(|s| Ok(crate::crashes::saves_dir(s, self.user_dirs.as_ref())))?
                    .is_some_and(|d| {
                        p.parent()
                            .is_some_and(|pp| eq_fold(&pp.to_string_lossy(), &d.to_string_lossy()))
                    });
                if !ok || !p.is_file() {
                    return Err(AppError::new(
                        "Сохранение не найдено среди сохранений профиля.",
                    ));
                }
                Some(p)
            }
            None => None,
        };
        // The test profile: staging, then one rename into `profiles\`; the base lists.
        let (file, base, staging) = hunt_paths(&dxmod);
        build_test_profile(&real_dir, &my_games, &staging, save.as_deref())
            .map_err(|e| io_err("тестовый профиль не создан", e))?;
        std::fs::create_dir_all(&base).map_err(|e| io_err("папка hunt", e))?;
        for name in LISTS {
            if let Some(src) = crate::launch::find_file_ci(&real_dir, name) {
                let data = std::fs::read(&src).map_err(|e| io_err("список не прочитан", e))?;
                crate::timeline::store::write_durable(&base.join(name), &data)
                    .map_err(|e| io_err("список не сохранён", e))?;
            } else {
                let _ = std::fs::remove_file(base.join(name));
            }
        }
        clear_test_profile(&inst, &dxmod, TEST_PROFILE)
            .map_err(|e| io_err("старый тестовый профиль не убран", e))?;
        crate::timeline::store::durable_rename_dir(&staging, &inst.profile_dir(TEST_PROFILE))
            .map_err(|e| io_err("тестовый профиль не перенесён", e))?;
        // An older finished hunt is kept next to the new one.
        if file.exists() {
            let hist = dxmod.join(HUNT_DIR).join("history");
            let _ = std::fs::create_dir_all(&hist);
            let _ = std::fs::rename(&file, hist.join(format!("hunt-{}.json", stamp())));
        }
        let plan = Plan::new(&graph, &ids);
        let mut f = HuntFile {
            version: FILE_VERSION,
            active: true,
            instance: inst.dir.display().to_string(),
            real_profile: profile.clone(),
            profile: TEST_PROFILE.into(),
            signature: group
                .map(|g| g.signature.clone())
                .or_else(|| opts.signature.clone()),
            mode: opts.candidates,
            save: save
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned()),
            graph,
            plan,
            step: 0,
            current: None,
            history: Vec::new(),
            launched: None,
            message: String::new(),
            note: None,
            started_at: iso(now_ms()),
            kept: false,
        };
        f.next_step();
        self.hunt_save(&inst.dir, &dxmod, &f)?;
        self.log(&format!(
            "hunt started: {} candidates of {} mods, signature {:?}",
            ids.len(),
            f.graph.mods.len(),
            f.signature
        ));
        let st = f.to_api();
        self.hunt_emit(&st);
        Ok(st)
    }

    /// `huntLaunch`: writes the test profile's lists for the current step and launches the
    /// primary game executable with that profile.
    pub fn hunt_launch(self: &Arc<Self>) -> AppResult<()> {
        self.wait_ready();
        let (inst, dxmod) = self.hunt_where()?;
        let (title, hunt_session, step) = {
            let _op = lock(&self.hunt.op);
            if self
                .hunt
                .launching
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                return Err(AppError::new("Проверка уже запускается."));
            }
            let Some(mut f) = self.hunt_load(&inst.dir, &dxmod).filter(|f| f.active) else {
                return Err(AppError::new("Охота не идёт."));
            };
            let Some(cur) = f.current.clone() else {
                return Err(AppError::new("Проверять больше нечего: охота закончена."));
            };
            self.hunt_refusals(&inst)?;
            // The previous run first: settled and its in-place changes put back. While a file
            // cannot be put back, no new run starts (its backup must stay the original).
            if let Some(r) = self.hunt_close_run(&mut f, &dxmod) {
                f.message = f.compose_message();
                self.hunt_save(&inst.dir, &dxmod, &f)?;
                if !r.failed.is_empty() {
                    self.hunt_emit(&f.to_api());
                    return Err(AppError::new(guard::blocked_text(&r)));
                }
            }
            let test_dir = inst.profile_dir(TEST_PROFILE);
            if !test_dir.is_dir() {
                return Err(AppError::new(
                    "Тестовый профиль охоты пропал. Прервите охоту и начните её заново.",
                ));
            }
            // The step's lists: the real profile's lists with the step's mods disabled.
            let (_, base, _) = hunt_paths(&dxmod);
            for name in LISTS {
                let src = base.join(name);
                if let Ok(data) = std::fs::read(&src) {
                    doryx_core::fsutil::atomic_write(&test_dir.join(name), &data)?;
                }
            }
            let mut hs = self.build_session(inst.clone(), TEST_PROFILE)?;
            let off: BTreeSet<String> = cur
                .disabled
                .iter()
                .map(|n| fold_case(n).into_owned())
                .collect();
            for m in &mut hs.profile.mods {
                if m.kind == doryx_core::ModKind::Regular
                    && off.contains(fold_case(&m.name).as_ref())
                {
                    m.enabled = false;
                }
            }
            inst.write_modlist(TEST_PROFILE, &hs.profile.mods)?;
            let hs = self.build_session(inst.clone(), TEST_PROFILE)?;
            // Files the run could change in place are backed up first (see [`guard`]).
            let mods: Vec<PathBuf> = hs
                .profile
                .enabled_mod_folders()
                .filter_map(|m| m.path.clone())
                .collect();
            let mut watched = guard::watched(&inst.paths.overwrite, &mods);
            // Files of these mods the game was seen rewriting in place (`dxmod\game-writes.json`,
            // shared with «Примерочная»): backed up whatever their kind.
            let named: Vec<(String, PathBuf)> = hs
                .profile
                .enabled_mod_folders()
                .filter_map(|m| Some((m.name.clone(), m.path.clone()?)))
                .collect();
            let learned = crate::tryon::writes::watched_files(&dxmod, &named);
            let always: std::collections::HashSet<String> =
                learned.iter().map(|p| p.display().to_string().to_lowercase()).collect();
            watched.extend(learned);
            guard::prepare_with(&guard_dir(&dxmod), &watched, &always, cur.step, None)
                .map_err(|e| io_err("резервные копии настроек не сделаны", e))?;
            let exes: Vec<&doryx_core::Executable> =
                inst.executables.iter().filter(|e| !e.hide).collect();
            let title = crate::launch::primary_index(&exes)
                .map(|i| exes[i].title.clone())
                .ok_or_else(|| AppError::new("В списке программ MO2 нет игры."))?;
            let crash_dir =
                crate::crashes::crash_logs_dir(&hs.user_dirs(self.user_dirs.as_ref())?.my_games);
            let before = crate::crashes::crash_log_times(&crash_dir)
                .into_iter()
                .map(|(n, t)| {
                    let ms = t
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as i64);
                    (n, ms)
                })
                .collect();
            f.launched = Some(Launched {
                started_ms: now_ms(),
                ended_ms: None,
                crash_dir: crash_dir.display().to_string(),
                before,
                cutoff_ms: None,
            });
            if let Some(c) = f.current.as_mut() {
                c.detected = None;
            }
            f.note = None;
            f.message = format!(
                "Шаг {}: игра запускается с тестовым профилем. Не сохраняйтесь в игре.",
                cur.step
            );
            // Durable before the game starts: a power cut during the game is settled on open.
            self.hunt_save(&inst.dir, &dxmod, &f)?;
            // Answers wait until the launch has registered (see `hunt_busy`).
            self.hunt
                .launching
                .store(true, std::sync::atomic::Ordering::SeqCst);
            (title, hs, cur.step)
        };
        let r = self.launch_test(
            &title,
            crate::launch::TestLaunch {
                session: hunt_session,
                kind: crate::launch::TestKind::Hunt { step },
                overwrite: crate::launch::TestOverwrite::Above(step_overwrite(&dxmod, step)),
                hide: Vec::new(),
                swap: Vec::new(),
            },
        );
        self.hunt
            .launching
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let _op = lock(&self.hunt.op);
        if let Some(mut f) = self.hunt_load(&inst.dir, &dxmod) {
            if r.is_err() {
                f.launched = None;
                f.message = f.compose_message();
                self.hunt_save(&inst.dir, &dxmod, &f)?;
            }
            self.hunt_emit(&f.to_api());
        }
        r
    }

    /// After a hunt step's game exited (Root cleared, before `exited` is announced): what DXMod
    /// saw becomes `current.detected`.
    pub(crate) fn hunt_after_launch(
        &self,
        step: u32,
        exit: crate::timeline::GameExit,
        crash_dir: &Path,
        crash_before: &HashMap<String, std::time::SystemTime>,
        root_changed: &[PathBuf],
    ) {
        let Ok((inst, dxmod)) = self.hunt_where() else {
            return;
        };
        let _op = lock(&self.hunt.op);
        let Some(mut f) = self.hunt_load(&inst.dir, &dxmod) else {
            return;
        };
        if !f.active || f.current.as_ref().is_none_or(|c| c.step != step) {
            return;
        }
        let cache = crate::crashes::cache_dir(&self.paths.data_dir);
        let mut new_logs: Vec<(String, std::time::SystemTime)> =
            crate::crashes::crash_log_times(crash_dir)
                .into_iter()
                .filter(|(n, t)| crash_before.get(n).is_none_or(|old| t > old))
                .collect();
        new_logs.sort_by_key(|l| std::cmp::Reverse(l.1));
        let sigs: Vec<String> = new_logs
            .iter()
            .filter_map(|(n, _)| crate::crashes::analysis_cached(&cache, &crash_dir.join(n)))
            .map(|(a, _)| a.signature)
            .collect();
        let now = now_ms();
        let started = f.launched.as_ref().map_or(now, |l| l.started_ms);
        // The game's own run time (not Steam's, should the game have opened Steam), as in the
        // timeline.
        let ran = exit
            .game_ms
            .map_or(now - started, |ms| i64::try_from(ms).unwrap_or(i64::MAX));
        let steam = crate::timeline::steam_fail(&exit, u64::try_from(ran).unwrap_or(0)).is_some();
        let (det, note) = judge(
            f.signature.as_deref(),
            &sigs,
            exit.code,
            exit.game_seen,
            ran,
            self.timeline_ok_min().as_millis() as i64,
            steam,
        );
        if let Some(c) = f.current.as_mut() {
            c.detected = det;
        }
        if let Some(l) = f.launched.as_mut() {
            l.ended_ms = Some(now);
        }
        // In-place changes of the run are put back (see [`guard`]).
        let report = guard::restore(&guard_dir(&dxmod), &changed_root(&dxmod));
        if !report.restored.is_empty() || !report.failed.is_empty() || !report.no_backup.is_empty()
        {
            self.log(&format!(
                "hunt step {step}: guard restored {:?}, failed {:?}, no backup {:?}",
                report.restored, report.failed, report.no_backup
            ));
        }
        let root_note = (!root_changed.is_empty()).then(|| {
            let list: Vec<String> = root_changed
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            format!(
                "Игра изменила файлы в папке игры, которые DXMod вернуть не может (это не файлы \
                 настроек): {}. Их изменённые версии — в {}.",
                guard::names(&list),
                step_overwrite(&dxmod, step).join("Root").display()
            )
        });
        f.note = [note, guard::note(&report), root_note]
            .into_iter()
            .flatten()
            .reduce(|a, b| format!("{a} {b}"));
        f.message = f.compose_message();
        if let Err(e) = self.hunt_save(&inst.dir, &dxmod, &f) {
            self.log(&format!("hunt: step {step} not saved: {e}"));
        }
        self.log(&format!(
            "hunt step {step}: detected {det:?}, logs {sigs:?}"
        ));
        self.hunt_emit(&f.to_api());
    }

    /// `huntAnswer`: the user's answer for the current step.
    pub fn hunt_answer(&self, outcome: HuntOutcome) -> AppResult<HuntState> {
        self.wait_ready();
        let (inst, dxmod) = self.hunt_where()?;
        let _op = lock(&self.hunt.op);
        let Some(mut f) = self.hunt_load(&inst.dir, &dxmod).filter(|f| f.active) else {
            return Err(AppError::new("Охота не идёт."));
        };
        if self.hunt_busy() {
            return Err(AppError::new(
                "Игра ещё запущена. Ответьте после её завершения.",
            ));
        }
        let restored = self
            .hunt_close_run(&mut f, &dxmod)
            .and_then(|r| guard::note(&r));
        let Some(mut cur) = f.current.take() else {
            return Err(AppError::new("Отвечать не на что: охота закончена."));
        };
        cur.outcome = Some(outcome);
        f.history.push(cur);
        let a = match outcome {
            HuntOutcome::Crash => Answer::Crash,
            HuntOutcome::NoCrash => Answer::NoCrash,
            HuntOutcome::Unsure => Answer::Unsure,
        };
        let graph = f.graph.clone();
        f.plan.answer(&graph, a);
        f.next_step();
        if restored.is_some() {
            f.note = restored;
            f.message = f.compose_message();
        }
        self.hunt_save(&inst.dir, &dxmod, &f)?;
        let st = f.to_api();
        self.hunt_emit(&st);
        Ok(st)
    }

    /// `stopHunt`: ends the hunt. Nothing is deleted: the test profile goes to `dxmod\replaced`
    /// unless kept; the real profile is made active; a timeline note is recorded.
    pub fn stop_hunt(self: &Arc<Self>, keep_profile: bool) -> AppResult<HuntState> {
        self.wait_ready();
        let (inst, dxmod) = self.hunt_where()?;
        let _op = lock(&self.hunt.op);
        let Some(mut f) = self.hunt_load(&inst.dir, &dxmod) else {
            return Ok(idle_state());
        };
        if !f.active {
            return Ok(f.to_api());
        }
        if self.hunt_busy() {
            return Err(AppError::new(
                "Игра ещё запущена. Завершите её, затем завершите охоту.",
            ));
        }
        let guard_report = self.hunt_close_run(&mut f, &dxmod);
        let on_test = self
            .with_session(|s| Ok(eq_fold(&s.profile.name, TEST_PROFILE)))
            .unwrap_or(false);
        if on_test && inst.profile_dir(&f.real_profile).is_dir() {
            self.set_active_profile(&f.real_profile)?;
        }
        let test = inst.profile_dir(TEST_PROFILE);
        if !keep_profile && test.is_dir() {
            if let Some(pid) = inst.mo2_process()? {
                return Err(doryx_core::Error::Mo2Running { pid }.into());
            }
            let replaced = dxmod.join(crate::install::REPLACED_DIR);
            std::fs::create_dir_all(&replaced).map_err(|e| io_err("папка replaced", e))?;
            crate::timeline::store::durable_rename_dir(&test, &free_name(&replaced, TEST_PROFILE))
                .map_err(|e| io_err("тестовый профиль не убран", e))?;
        }
        let found = f.culprit().filter(|c| !c.is_empty());
        let title = match &found {
            Some(c) if c.len() == 1 => format!("Охота завершена: виновник «{}»", c[0]),
            Some(c) => format!(
                "Охота завершена: вылет вызывают вместе {}",
                c.iter()
                    .map(|n| format!("«{n}»"))
                    .collect::<Vec<_>>()
                    .join(" и ")
            ),
            None if f.plan.not_found => "Охота завершена: виновник не среди кандидатов".into(),
            None => "Охота прервана".into(),
        };
        let detail = Some(format!(
            "Проверок: {}; вылет {}",
            f.history
                .iter()
                .filter(|h| h.outcome != Some(HuntOutcome::Unsure))
                .count(),
            f.signature.clone().unwrap_or_else(|| "любой".into())
        ));
        self.timeline_note_event(&inst, &f.real_profile, &title, detail);
        f.active = false;
        f.kept = keep_profile;
        f.current = None;
        f.launched = None;
        f.note = None;
        f.message = match &found {
            Some(_) => format!(
                "{title}. Тестовый профиль {}.",
                if keep_profile {
                    "оставлен"
                } else {
                    "убран в dxmod\\replaced"
                }
            ),
            None => format!("{title}."),
        };
        if let Some(n) = guard_report.as_ref().and_then(guard::note) {
            f.message = format!("{} {n}", f.message);
        }
        self.hunt_save(&inst.dir, &dxmod, &f)?;
        let st = f.to_api();
        self.hunt_emit(&st);
        Ok(st)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hunt file around `plan` over the mods A, B (needs A's master), C, D.
    fn file(plan: Plan) -> HuntFile {
        let mut graph = Graph::new(["A", "B", "C", "D"].iter().map(|s| s.to_string()).collect());
        let r = graph.resource("master:a.esm");
        graph.provide(0, r);
        graph.require(1, r);
        HuntFile {
            version: FILE_VERSION,
            active: true,
            instance: String::new(),
            real_profile: "Default".into(),
            profile: TEST_PROFILE.into(),
            signature: None,
            mode: HuntCandidates::AllEnabled,
            save: None,
            graph,
            plan,
            step: 3,
            current: None,
            history: Vec::new(),
            launched: None,
            message: String::new(),
            note: None,
            started_at: String::new(),
            kept: false,
        }
    }

    #[test]
    fn verdicts_say_what_is_known() {
        // A found: B was always disabled with it and never cleared on its own.
        let f = file(Plan {
            phase: Phase::Done,
            culprit: Some(vec![0]),
            cleared: vec![2],
            assumed: vec![3],
            ..Plan::default()
        });
        let m = f.compose_message();
        assert!(m.starts_with("Виновник найден: «A»."), "{m}");
        assert!(
            m.contains("Вместе с ним каждый раз выключались зависящие моды (без него они не загружаются): «B»"),
            "{m}"
        );
        assert!(m.contains("виновником может быть и один из них"), "{m}");
        // A confirmed culprit set: the assumed ones are cleared now.
        assert_eq!(f.cleared(), ["C", "D"]);
        // During the search only proven ones are cleared.
        let f = file(Plan {
            phase: Phase::Search,
            pool: vec![0, 1],
            cleared: vec![2],
            assumed: vec![3],
            ..Plan::default()
        });
        assert_eq!(f.cleared(), ["C"], "D is only assumed innocent");
        assert_eq!(f.candidates(), ["A", "B"]);
        // Stopped at MAX_SET without the check: said so.
        let f = file(Plan {
            phase: Phase::Done,
            culprit: Some(vec![2, 3, 1]),
            capped: true,
            assumed: vec![0],
            ..Plan::default()
        });
        let m = f.compose_message();
        assert!(
            m.starts_with(
                "Для вылета нужны все эти моды: «C» и «D» и «B». Возможно, нужен и ещё один"
            ),
            "{m}"
        );
        assert!(
            f.cleared().is_empty(),
            "nothing is proven: {:?}",
            f.cleared()
        );
        // The check for two found members.
        let f = file(Plan {
            phase: Phase::Sufficiency,
            keep: vec![2, 3],
            assumed: vec![0, 1],
            current: Some(plan::StepPlan {
                phase: Phase::Sufficiency,
                seed: vec![0],
                tested: vec![0, 1],
                disabled: vec![0, 1],
                other_half: false,
            }),
            ..Plan::default()
        });
        let m = f.compose_message();
        assert!(
            m.starts_with("Найдены «C» и «D». Проверим, хватает ли их без остальных"),
            "{m}"
        );
    }

    #[test]
    fn settings_flags_are_set_and_the_rest_kept() {
        let s = |b: &[u8]| String::from_utf8(set_general_flags(b).unwrap()).unwrap();
        assert_eq!(
            s(b"[General]\r\nLocalSaves=false\r\nAutomaticArchiveInvalidation=false\r\n\r\n[custom_overwrites]\r\nTexGen=Out\r\n"),
            "[General]\r\nLocalSaves=true\r\nAutomaticArchiveInvalidation=false\r\nLocalSettings=true\r\n\r\n\
             [custom_overwrites]\r\nTexGen=Out\r\n"
        );
        assert_eq!(
            s(b"[General]\r\nLocalSaves=true\r\nLocalSettings=true\r\n"),
            "[General]\r\nLocalSaves=true\r\nLocalSettings=true\r\n"
        );
        assert_eq!(
            s(b""),
            "[General]\r\nLocalSaves=true\r\nLocalSettings=true\r\n"
        );
        // No [General]: put at the top (after a BOM), the rest kept.
        assert_eq!(
            s(b"\xEF\xBB\xBF[custom_overwrites]\nTexGen=Out\n"),
            "\u{feff}[General]\nLocalSaves=true\nLocalSettings=true\n[custom_overwrites]\nTexGen=Out\n"
        );
        // A file the model cannot edit: refused — never a second [General], never UTF-8 bytes
        // in front of UTF-16 — unless both flags are already there.
        let utf16 = |text: &str| {
            let mut v = vec![0xFF, 0xFE];
            for c in text.encode_utf16() {
                v.extend_from_slice(&c.to_le_bytes());
            }
            v
        };
        for bad in [
            utf16("[General]\r\nLocalSaves=false\r\n"),
            utf16("[Other]\r\nx=1\r\n"),
            b"[General]\r\nLocalSaves=false\r\nx=\0\r\n".to_vec(),
        ] {
            let e = set_general_flags(&bad).unwrap_err();
            assert!(e.starts_with("settings.ini профиля: "), "{e}");
        }
        let done = utf16("[General]\r\nLocalSaves=true\r\nLocalSettings=true\r\n");
        assert_eq!(set_general_flags(&done).unwrap(), done);
        // The test profile is not built from such a file (nothing half-made is left behind as
        // the profile's settings).
        let base = std::env::temp_dir().join(format!("dxmod-hunt-flags-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("real")).unwrap();
        std::fs::write(base.join(r"real\settings.ini"), utf16("[General]\r\nLocalSaves=false\r\n")).unwrap();
        let e = build_test_profile(&base.join("real"), &base.join("mg"), &base.join("staging"), None).unwrap_err();
        assert!(e.to_string().contains("UTF-16"), "{e}");
        assert!(!base.join(r"staging\settings.ini").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_profile_is_a_copy_with_only_the_chosen_save() {
        let base = std::env::temp_dir().join(format!("dxmod-hunt-profile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("real");
        let my_games = base.join("mygames");
        let staging = base.join("staging");
        let w = |p: PathBuf, d: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, d).unwrap();
        };
        w(real.join("modlist.txt"), "+A\r\n");
        w(real.join("plugins.txt"), "*A.esp\r\n");
        w(
            real.join("settings.ini"),
            "[General]\r\nLocalSaves=false\r\n",
        );
        w(real.join(r"saves\Save1.ess"), "one");
        w(real.join(r"saves\Save1.skse"), "co");
        w(real.join(r"saves\Save2.ess"), "two");
        w(
            my_games.join("Skyrim.ini"),
            "[General]\r\nsLanguage=RUSSIAN\r\n",
        );
        w(staging.join("leftover.txt"), "old");
        let before = walk(&real);
        build_test_profile(
            &real,
            &my_games,
            &staging,
            Some(&real.join(r"saves\Save1.ess")),
        )
        .unwrap();
        assert_eq!(walk(&real), before, "the real profile is only read");
        let got: Vec<String> = walk(&staging)
            .into_iter()
            .map(|(p, _)| p.strip_prefix(&staging).unwrap().display().to_string())
            .collect();
        assert_eq!(
            got,
            [
                "modlist.txt",
                "plugins.txt",
                r"saves\Save1.ess",
                r"saves\Save1.skse",
                "settings.ini",
                "Skyrim.ini",
            ]
        );
        let settings = std::fs::read_to_string(staging.join("settings.ini")).unwrap();
        assert!(settings.contains("LocalSaves=true") && settings.contains("LocalSettings=true"));
        let _ = std::fs::remove_dir_all(&base);
    }

    fn walk(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    let data = std::fs::read(&p).unwrap();
                    out.push((p, data));
                }
            }
        }
        out.sort_by_key(|a| a.0.to_string_lossy().to_lowercase());
        out
    }
}
