//! «Разбор вылета», «База известных вылетов» (design note `docs\notes\crash-explain-design.md` §2,
//! §5, §6; owner's decisions of 19.11.2026: free, only on the «Объяснить» click, a weak match is
//! shown as «возможно…», the Gemini part is deferred).
//!
//! `explainCrash` is instant and offline:
//! - the log's facts ([`doryx_insight::crash_explain::Facts`]) are cached per log SHA-256 in
//!   `<data>\cache\crash-explain\<sha256>.json`, valid for this cache format,
//!   [`doryx_insight::crashlog::ANALYZER_VERSION`], the facts version and the dataset hash (a
//!   dataset update recomputes them); the file also keeps the last base result;
//! - the context is computed on every call from the PC and the build now: the background DLLs
//!   and the same-event logs over all crash logs, the repeat bonus of the signature group, the
//!   mods that provide the DLLs and files (placeholders), the fixes enabled now (`fixedBy`), the
//!   build facts (`skse64.log` refusals, missing masters, plugin headers 1.71), the build's
//!   Address Library for a log without IDs, and SKSE fix logs that name the crash function;
//! - the actions are mapped to DXMod's screens and checked against the build: a button whose
//!   mod or file is not in the build is dropped.
//!
//! Settings: `crashExplain: {source}` in DXMod's global `settings.json`, `base` by default; `off`
//! makes `explainCrash` refuse with a Russian text. No network, nothing is sent anywhere.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use doryx_insight::crash_explain::{self, Context, Facts, KnownCrashMatch};
use doryx_insight::crash_signatures::{FixDef, SignatureSet};
use doryx_insight::{BuildView, Presence};
use chrono::TimeZone;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult};
use crate::state::Core;

/// The refusal of `explainCrash` when the feature is off.
pub const EXPLAIN_OFF: &str = "Разбор вылета выключен в настройках.";
/// The refusal when the log is gone (the list was refreshed in the meantime).
pub const CRASH_GONE: &str = "Вылет не найден — список вылетов обновился.";

/// Bump when the cache file's own shape changes.
const CACHE_VERSION: u32 = 1;
/// Bytes read from one log.
const MAX_READ: u64 = 16 * 1024 * 1024;

/// `CrashExplainSettings.source`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExplainSource {
    Off,
    #[default]
    Base,
}

/// `CrashExplainSettings`: global (not per build), in DXMod's `settings.json` as `crashExplain`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CrashExplainSettings {
    pub source: ExplainSource,
}

/// `CrashBaseResult`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashBaseResult {
    pub crash_id: String,
    pub log_sha256: String,
    pub primary: Option<KnownCrashMatch>,
    pub alternatives: Vec<KnownCrashMatch>,
    pub secondary: Vec<KnownCrashMatch>,
    pub same_event_as: Option<String>,
    pub dataset_version: u64,
    pub unchecked: usize,
}

/// `<data>\cache\crash-explain\<sha256>.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CacheEntry {
    v: u32,
    analyzer: u32,
    facts_version: u32,
    dataset: String,
    dataset_version: u64,
    facts: Facts,
    /// The last base result for this log (for a later «история разборов»).
    #[serde(default)]
    base: Option<CrashBaseResult>,
}

/// `<data>\cache\crash-explain`.
pub fn cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("cache").join("crash-explain")
}

#[cfg(test)]
thread_local! {
    /// Tests: the dataset to use instead of the embedded one (e.g. every entry checked).
    pub(crate) static TEST_SET: std::cell::RefCell<Option<Arc<SignatureSet>>> = const { std::cell::RefCell::new(None) };
}

/// The dataset in use.
fn signature_set() -> Arc<SignatureSet> {
    #[cfg(test)]
    if let Some(s) = TEST_SET.with(|t| t.borrow().clone()) {
        return s;
    }
    static SET: OnceLock<Arc<SignatureSet>> = OnceLock::new();
    SET.get_or_init(|| Arc::new(doryx_insight::crash_signatures::signatures().clone()))
        .clone()
}

/// A crash log file and its facts.
struct LogFacts {
    id: String,
    sha: String,
    mtime: SystemTime,
    facts: Arc<Facts>,
}

/// Facts in memory, keyed by (path, size, mtime, dataset hash): a second «Объяснить» reads
/// nothing but the explained log's cache entry.
type Memo = HashMap<(PathBuf, u64, i64, String), (String, Arc<Facts>)>;

fn memo() -> &'static Mutex<Memo> {
    static M: OnceLock<Mutex<Memo>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

fn ms_of(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

pub(crate) fn sha_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn cache_valid(e: &CacheEntry, set: &SignatureSet) -> bool {
    e.v == CACHE_VERSION
        && e.analyzer == doryx_insight::crashlog::ANALYZER_VERSION
        && e.facts_version == crash_explain::FACTS_VERSION
        && e.dataset == set.hash
}

/// Facts of the log at `path`: memory, else the cache file of its hash, else a fresh parse
/// (written to the cache).
fn facts_of(cache: &Path, path: &Path, set: &SignatureSet) -> Option<(String, Arc<Facts>, SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?;
    let key = (path.to_path_buf(), meta.len(), ms_of(mtime), set.hash.clone());
    if let Some((sha, f)) = crate::state::lock(memo()).get(&key) {
        return Some((sha.clone(), f.clone(), mtime));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(MAX_READ).read_to_end(&mut bytes).ok()?;
    let sha = sha_hex(&bytes);
    let file = cache.join(format!("{sha}.json"));
    let cached = std::fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice::<CacheEntry>(&b).ok())
        .filter(|e| cache_valid(e, set));
    let facts = match cached {
        Some(e) => Arc::new(e.facts),
        None => {
            let log = doryx_insight::crashlog::parse(&String::from_utf8_lossy(&bytes));
            let f = Facts::from_log(&log, set);
            let entry = CacheEntry {
                v: CACHE_VERSION,
                analyzer: doryx_insight::crashlog::ANALYZER_VERSION,
                facts_version: crash_explain::FACTS_VERSION,
                dataset: set.hash.clone(),
                dataset_version: set.version,
                facts: f.clone(),
                base: None,
            };
            if std::fs::create_dir_all(cache).is_ok()
                && let Ok(data) = serde_json::to_vec(&entry)
            {
                let _ = doryx_core::fsutil::atomic_write(&file, &data);
            }
            Arc::new(f)
        }
    };
    let mut m = crate::state::lock(memo());
    if m.len() > 2000 {
        m.clear();
    }
    m.insert(key, (sha.clone(), facts.clone()));
    Some((sha, facts, mtime))
}

/// Keeps the last base result next to the facts.
fn store_base(cache: &Path, set: &SignatureSet, facts: &Facts, r: &CrashBaseResult) {
    let file = cache.join(format!("{}.json", r.log_sha256));
    let entry = CacheEntry {
        v: CACHE_VERSION,
        analyzer: doryx_insight::crashlog::ANALYZER_VERSION,
        facts_version: crash_explain::FACTS_VERSION,
        dataset: set.hash.clone(),
        dataset_version: set.version,
        facts: facts.clone(),
        base: Some(r.clone()),
    };
    if std::fs::create_dir_all(cache).is_ok()
        && let Ok(data) = serde_json::to_vec(&entry)
    {
        let _ = doryx_core::fsutil::atomic_write(&file, &data);
    }
}

/// The SKSE plugin logs of `<My Games>\SKSE` with «fix» in the name that name the function `id`
/// as a whole number (a fact of this PC, shown next to the answer, never a claimed fix).
fn fix_logs_naming(skse_dir: &Path, id: u32) -> Vec<(String, Vec<u32>)> {
    let Ok(rd) = std::fs::read_dir(skse_dir) else {
        return Vec::new();
    };
    let needle = id.to_string();
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let l = name.to_ascii_lowercase();
        if !l.ends_with(".log") || !l.contains("fix") || l.starts_with("crash-") || l.starts_with("skse64") {
            continue;
        }
        if e.metadata().map_or(true, |m| m.len() > 2 * 1024 * 1024) {
            continue;
        }
        let Ok(bytes) = std::fs::read(e.path()) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        let whole = text.match_indices(&needle).any(|(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + needle.len()..].chars().next();
            !before.is_some_and(|c| c.is_ascii_alphanumeric()) && !after.is_some_and(|c| c.is_ascii_alphanumeric())
        });
        if whole {
            out.push((name, vec![id]));
        }
    }
    out.sort();
    out
}

/// The build facts of the dataset's `buildFact` predicates: (name, Russian evidence).
fn build_facts(s: &crate::state::Session, skse_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let list = |v: &[String]| {
        let mut t = v.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        if v.len() > 3 {
            t.push_str(&format!(" и ещё {}", v.len() - 3));
        }
        t
    };
    // SKSE refused plugins on the last start (`skse64.log`).
    if let Ok(bytes) = std::fs::read(skse_dir.join("skse64.log")) {
        let log = doryx_insight::skselog::parse(&String::from_utf8_lossy(&bytes));
        let refused: Vec<String> = log
            .plugins
            .iter()
            .filter(|p| p.status.contains("incompatible"))
            .map(|p| p.dll.clone())
            .collect();
        if !refused.is_empty() {
            out.push((
                "skse-refused-plugin".to_string(),
                format!("skse64.log: SKSE не загрузил {} — несовместимо с версией игры", list(&refused)),
            ));
        }
    }
    // Active plugins without their masters.
    let missing: Vec<String> = s
        .plugins
        .problems
        .iter()
        .filter_map(|p| match p {
            doryx_core::plugins::PluginProblem::MissingMaster { plugin, master }
            | doryx_core::plugins::PluginProblem::InactiveMaster { plugin, master } => Some(format!("{plugin} → {master}")),
            _ => None,
        })
        .collect();
    if !missing.is_empty() {
        out.push(("missing-master".to_string(), format!("в сборке у плагинов нет мастеров: {}", list(&missing))));
    }
    // Active plugins with the 1.71 header.
    let h171: Vec<String> = s
        .plugins
        .plugins
        .iter()
        .filter(|p| p.active && p.header_version.is_some_and(|v| v > 1.705))
        .map(|p| p.name.clone())
        .collect();
    if !h171.is_empty() {
        out.push((
            "plugin-header-171".to_string(),
            format!("включены плагины с заголовком 1.71: {} (всего {})", list(&h171), h171.len()),
        ));
    }
    out
}

/// Checks an action against the build and maps its target: mod buttons need a mod of the active
/// profile (enabled for «без мода»), a Data file must exist in the build, an INI key is
/// `Section|key`, a URL is https. Anything else is dropped.
pub(crate) fn checked_action(
    a: crash_explain::CrashAction,
    mods: &[(String, bool)],
    build: &BuildView,
) -> Option<crash_explain::CrashAction> {
    let find_mod = |t: &str, enabled_only: bool| {
        mods.iter()
            .find(|(n, on)| doryx_core::text::eq_fold(n, t) && (*on || !enabled_only))
            .map(|(n, _)| n.clone())
    };
    let target = match a.kind.as_str() {
        "show-mod" | "update-mod" | "reinstall-mod" => Some(find_mod(a.target.as_deref()?, false)?),
        "try-on-without" => Some(find_mod(a.target.as_deref()?, true)?),
        "vdata" => match a.target.as_deref() {
            None => None,
            Some(p) => match build.data_file(p) {
                Presence::Enabled(_) => Some(p.to_string()),
                _ => return None,
            },
        },
        "ini" => {
            let t = a.target.as_deref()?;
            let (sec, key) = t.split_once('|')?;
            if sec.trim().is_empty() || key.trim().is_empty() {
                return None;
            }
            Some(t.to_string())
        }
        "open-url" => Some(a.target.filter(|u| u.starts_with("https://"))?),
        // Only folders a crash can point at; an unknown one drops the button.
        "folders" => match a.target.as_deref() {
            None => None,
            Some(k @ ("instance" | "mods" | "myGames" | "skseLogs" | "crashLogs")) => Some(k.to_string()),
            Some(_) => return None,
        },
        _ => None,
    };
    Some(crash_explain::CrashAction { target, ..a })
}

/// The Address Library database of a runtime in the build, read once per file.
fn address_table(build: &BuildView, runtime: &str) -> Option<Arc<doryx_insight::addrlib::AddressTable>> {
    let file = doryx_insight::addrlib::database_file(runtime)?;
    let path = build.data_file_path(&format!("SKSE\\Plugins\\{file}"))?;
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok().map(ms_of)?;
    type Tables = Mutex<Option<(PathBuf, i64, Arc<doryx_insight::addrlib::AddressTable>)>>;
    static LAST: OnceLock<Tables> = OnceLock::new();
    let last = LAST.get_or_init(|| Mutex::new(None));
    if let Some((p, t, table)) = crate::state::lock(last).as_ref()
        && *p == path
        && *t == mtime
    {
        return Some(table.clone());
    }
    let table = Arc::new(doryx_insight::addrlib::AddressTable::load(&path).ok()?);
    *crate::state::lock(last) = Some((path, mtime, table.clone()));
    Some(table)
}

impl Core {
    /// `getCrashExplainSettings`.
    pub fn get_crash_explain_settings(&self) -> CrashExplainSettings {
        self.settings.read(|s| s.crash_explain)
    }

    /// `setCrashExplainSettings`: stores and returns the settings.
    pub fn set_crash_explain_settings(&self, s: CrashExplainSettings) -> AppResult<CrashExplainSettings> {
        self.settings.update(|st| st.crash_explain = s)?;
        Ok(s)
    }

    /// `explainCrash`: the base's answer for the crash log `crash_id` (a `CrashReport.id`).
    pub fn explain_crash(&self, crash_id: &str) -> AppResult<CrashBaseResult> {
        if self.get_crash_explain_settings().source == ExplainSource::Off {
            return Err(AppError::new(EXPLAIN_OFF));
        }
        self.wait_ready();
        let set = signature_set();
        self.log_dataset_once(&set);
        let Some((dir, nsf, build)) = self.crash_sources() else {
            return Err(AppError::new(CRASH_GONE));
        };
        // Every crash log the hunter lists (the context needs them all).
        let mut files: Vec<PathBuf> = crate::crashes::crash_log_times(&dir).into_keys().map(|n| dir.join(n)).collect();
        for d in nsf.into_iter().chain(self.tryon_nsf_dir()) {
            if let Ok(rd) = std::fs::read_dir(&d) {
                files.extend(rd.flatten().map(|e| e.path()).filter(|p| {
                    p.file_name().is_some_and(|n| {
                        let n = n.to_string_lossy().to_ascii_lowercase();
                        n.starts_with("crash_") && n.ends_with(".txt")
                    })
                }));
            }
        }
        if !files.iter().any(|p| p.file_name().is_some_and(|n| n.to_string_lossy() == crash_id)) {
            return Err(AppError::new(CRASH_GONE));
        }
        let cache = cache_dir(&self.paths.data_dir);
        let logs: Vec<LogFacts> = files
            .iter()
            .filter_map(|p| {
                let (sha, facts, mtime) = facts_of(&cache, p, &set)?;
                Some(LogFacts { id: p.file_name()?.to_string_lossy().into_owned(), sha, mtime, facts })
            })
            .collect();
        let Some(me) = logs.iter().find(|l| l.id == crash_id) else {
            return Err(AppError::new(CRASH_GONE));
        };
        // `CRASH TIME` is local time; NSF logs carry another format: the file time then.
        let at = |l: &LogFacts| {
            l.facts
                .crash_time
                .as_deref()
                .and_then(|t| chrono::NaiveDateTime::parse_from_str(t.trim(), "%Y-%m-%d %H:%M:%S").ok())
                .and_then(|n| chrono::Local.from_local_datetime(&n).earliest())
                .map_or_else(|| ms_of(l.mtime) / 1000, |d| d.timestamp())
        };

        // Over all logs: background DLLs, same event, the newest log, the signature group.
        let refs: Vec<&Facts> = logs.iter().map(|l| l.facts.as_ref()).collect();
        let background = crash_explain::background_dlls(&refs);
        let times: Vec<(String, i64)> = logs.iter().map(|l| (l.id.clone(), at(l))).collect();
        let same_event_as = crash_explain::same_events(&times).remove(crash_id);
        let newest = logs.iter().all(|l| (at(l), &l.id) <= (at(me), &me.id));
        let plain = Context { background: &background, ..Context::default() };
        let group_hits: Vec<String> = logs
            .iter()
            .filter(|l| l.id != me.id && l.facts.signature == me.facts.signature)
            .flat_map(|l| crash_explain::explain(&l.facts, &set, &plain).matched)
            .collect();

        // The build now.
        let (mods, facts_now) = self
            .with_session(|s| {
                let mods: Vec<(String, bool)> = s
                    .profile
                    .mods
                    .iter()
                    .filter(|m| !m.is_separator)
                    .map(|m| (m.name.clone(), m.enabled))
                    .collect();
                Ok((mods, build_facts(s, &dir)))
            })
            .unwrap_or_default();
        let mod_of = |kind: &str, name: &str| -> Option<String> {
            let enabled = |p: Presence| match p {
                Presence::Enabled(m) => m.filter(|m| m != "Overwrite"),
                _ => None,
            };
            match kind {
                "dll" => enabled(build.data_file(&format!("SKSE\\Plugins\\{name}"))).or_else(|| enabled(build.root_file(name))),
                _ => enabled(build.data_file(name)),
            }
        };
        let enabled_now = |fx: &FixDef| -> Option<Option<String>> {
            match fx {
                FixDef::Dll { name, .. } => {
                    let rel = format!("SKSE\\Plugins\\{name}");
                    matches!(build.data_file(&rel), Presence::Enabled(_))
                        .then(|| build.data_file_path(&rel).and_then(|p| crate::runtime::file_version(&p)))
                }
                FixDef::Plugin { name } => matches!(build.plugin(name), Presence::Enabled(_)).then_some(None),
            }
        };
        // The build's Address Library, only for a log that prints no IDs.
        let needs_ids = me.facts.crash_al.is_none()
            && me.facts.module.as_deref().is_some_and(doryx_insight::crashlog::is_game_module)
            || me.facts.frames.iter().any(|f| f.al_id.is_none() && f.module.as_deref().is_some_and(doryx_insight::crashlog::is_game_module));
        let table = needs_ids
            .then(|| me.facts.game_version.as_deref().and_then(|v| address_table(&build, v)))
            .flatten();
        let fix_logs = me.facts.crash_al.map(|(id, _)| fix_logs_naming(&dir, id)).unwrap_or_default();
        let cx = Context {
            background: &background,
            group_hits: &group_hits,
            build_facts: &facts_now,
            address_table: table.as_deref(),
            newest,
            enabled_now: Some(&enabled_now),
            mod_of: Some(&mod_of),
            fix_logs: &fix_logs,
        };
        let e = crash_explain::explain(&me.facts, &set, &cx);
        let fix = |mut m: KnownCrashMatch| {
            m.actions = std::mem::take(&mut m.actions)
                .into_iter()
                .filter_map(|a| checked_action(a, &mods, &build))
                .collect();
            m
        };
        let result = CrashBaseResult {
            crash_id: crash_id.to_string(),
            log_sha256: me.sha.clone(),
            primary: e.primary.map(fix),
            alternatives: e.alternatives.into_iter().map(fix).collect(),
            secondary: e.secondary.into_iter().map(fix).collect(),
            same_event_as,
            dataset_version: set.version,
            unchecked: set.unchecked,
        };
        store_base(&cache, &set, &me.facts, &result);
        Ok(result)
    }

    /// Writes the dataset's rejected entries to the DXMod log once per run.
    fn log_dataset_once(&self, set: &SignatureSet) {
        static LOGGED: OnceLock<()> = OnceLock::new();
        if LOGGED.set(()).is_err() {
            return;
        }
        if let Some(e) = &set.error {
            self.log(&format!("crash signatures: {e}"));
        }
        for r in &set.rejected {
            self.log(&format!("crash signatures: entry ignored: {r}"));
        }
        self.log(&format!(
            "crash signatures: version {}, {} checked entries, {} waiting for the fact check, {} dropped",
            set.version,
            set.entries.len(),
            set.unchecked,
            set.dropped
        ));
    }
}
