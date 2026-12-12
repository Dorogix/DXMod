//! `<instance>\dxmod\regen\` (design note §3.2):
//!
//! ```text
//! records\<profile>\<tool>--<output mod>.json.deflate   the last good build per profile + tool + output
//! history.jsonl                                          append-only, one line per build attempt
//! run.json                                               journal of a running rebuild (power cut)
//! backups\<tool>-<time>\                                 previous output for undo (last 3 per tool)
//! settings.json                                          RegenSettings
//! outputs.json                                           output mods declared / excluded by the owner
//! ```
//!
//! Every write is durable (temp file + flush + rename, `timeline::store::write_durable`).

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::model::{RegenSettings, RegenTool, RunPhase};
use crate::error::{AppError, AppResult};
use crate::timeline::store::write_durable;

pub const DIR: &str = "regen";
pub const RECORDS: &str = "records";
pub const BACKUPS: &str = "backups";
pub const JOURNAL: &str = "run.json";
pub const HISTORY: &str = "history.jsonl";
/// Backups kept per tool.
pub const KEEP_BACKUPS: usize = 3;
/// Record format version. 2: one FNIS unit per list file (`fnis:<dir>:<f>:<creature>`); a
/// version-1 Pandora record kept one unit for every list of a folder (dog, wolf, canine) and
/// would give false «changed» reasons, so it is not used: its output falls back to the
/// `Engine.log` baseline until the next DXMod build writes a new record.
pub const RECORD_VERSION: u32 = 2;

/// Whether a record's unit ids are this version's.
pub fn record_usable(r: &Record) -> bool {
    !(r.tool == "pandora" && r.version < 2)
}

/// `<instance>\dxmod\regen`.
pub fn dir(dxmod: &Path) -> PathBuf {
    dxmod.join(DIR)
}

fn io(p: &Path, e: impl std::fmt::Display) -> AppError {
    AppError::new(format!("Не удалось записать {}: {e}", p.display()))
}

/// Writes `data` durably, creating the folder.
pub fn put(path: &Path, data: &[u8]) -> AppResult<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| io(d, e))?;
    }
    write_durable(path, data).map_err(|e| io(path, e))
}

/// A name safe as one file name component (MO2 names are already, this is a guard).
pub fn safe_name(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c })
        .collect();
    let t = t.trim().trim_end_matches('.').to_string();
    if t.is_empty() { "_".into() } else { t }
}

// ------------------------------------------------------------------------------ settings

pub fn load_settings(dxmod: &Path) -> RegenSettings {
    std::fs::read(dir(dxmod).join("settings.json"))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

pub fn save_settings(dxmod: &Path, s: &RegenSettings) -> AppResult<()> {
    put(&dir(dxmod).join("settings.json"), &serde_json::to_vec_pretty(s).unwrap_or_default())
}

/// Output mods the owner declared (`setRegenOutputMod`): per tool id, mods that ARE outputs and
/// mods that are NOT (a name-based guess turned off).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputsFile {
    pub declared: BTreeMap<String, Vec<String>>,
    pub excluded: BTreeMap<String, Vec<String>>,
}

impl OutputsFile {
    pub fn load(dxmod: &Path) -> OutputsFile {
        std::fs::read(dir(dxmod).join("outputs.json"))
            .ok()
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dxmod: &Path) -> AppResult<()> {
        put(&dir(dxmod).join("outputs.json"), &serde_json::to_vec_pretty(self).unwrap_or_default())
    }

    pub fn is_declared(&self, tool: RegenTool, m: &str) -> bool {
        self.declared.get(tool.id()).is_some_and(|v| v.iter().any(|x| x.eq_ignore_ascii_case(m) || x.to_lowercase() == m.to_lowercase()))
    }

    pub fn is_excluded(&self, tool: RegenTool, m: &str) -> bool {
        self.excluded.get(tool.id()).is_some_and(|v| v.iter().any(|x| x.to_lowercase() == m.to_lowercase()))
    }

    /// Declares (or un-declares) `m` as an output of `tool`.
    pub fn set(&mut self, tool: RegenTool, m: &str, is_output: bool) {
        let low = m.to_lowercase();
        let d = self.declared.entry(tool.id().to_string()).or_default();
        d.retain(|x| x.to_lowercase() != low);
        let x = self.excluded.entry(tool.id().to_string()).or_default();
        x.retain(|y| y.to_lowercase() != low);
        if is_output {
            d.push(m.to_string());
        } else {
            x.push(m.to_string());
        }
    }
}

// ------------------------------------------------------------------------------- records

/// One unit as recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitRec {
    pub hash: u64,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub providers: Vec<String>,
    #[serde(default)]
    pub files: usize,
    #[serde(default)]
    pub count: u64,
    /// Pandora: the code / the list's log name.
    #[serde(default)]
    pub key: String,
}

/// One plugin as recorded (Synthesis, LOD tools): in load order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRec {
    pub name: String,
    pub size: u64,
    pub mtime: u64,
    pub provider: String,
    #[serde(default)]
    pub wrld: bool,
    #[serde(default)]
    pub land: u32,
    #[serde(default)]
    pub refr: u32,
}

/// The record of the last good build of one tool into one output for one profile (§3.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Record {
    pub version: u32,
    pub tool: String,
    pub tool_version: Option<String>,
    pub exe: Option<String>,
    pub exe_size: Option<u64>,
    pub profile: String,
    pub output_mod: String,
    pub started_at: String,
    pub ended_at: String,
    pub started_ms: i64,
    pub ended_ms: i64,
    pub event_id: Option<String>,
    pub duration_ms: u64,
    pub new_files: usize,
    pub changed_files: usize,
    pub unattended: bool,
    /// Units at the start of the build: id → unit.
    pub units: BTreeMap<String, UnitRec>,
    /// Pandora: `ActiveMods.json` after the build: (code, active, priority).
    pub selection: Option<Vec<(String, bool, i64)>>,
    /// Synthesis / LOD tools: plugins of the run, in order.
    pub plugins: Vec<PluginRec>,
    /// BodySlide: the sets built into this output (lower-case set names).
    pub sets: Vec<String>,
    pub preset: Option<String>,
    pub preset_hash: Option<u64>,
    /// The tool's log after the build (Engine.log / Log_BS.txt / its own log): mtime ns, so a
    /// later run outside DXMod is seen.
    pub log_mtime: Option<u64>,
    /// Engine.log: «FNIS Mod» and «Pandora Mod» lines of the build.
    pub log_fnis: Option<usize>,
    pub log_patches: Option<usize>,
    /// Units that changed while the tool ran («во время сборки изменился …»).
    pub changed_during: Vec<String>,
    /// DynDOLOD Resources version (`meta.ini`).
    pub resources: Option<String>,
}

pub fn record_path(dxmod: &Path, profile: &str, tool: RegenTool, output: &str) -> PathBuf {
    dir(dxmod)
        .join(RECORDS)
        .join(safe_name(profile))
        .join(format!("{}--{}.json.deflate", tool.id(), safe_name(output)))
}

/// Reads a record (`None`: none, or unreadable — then it is as if there were none).
pub fn read_record(path: &Path) -> Option<Record> {
    let data = std::fs::read(path).ok()?;
    let mut d = flate2::read::DeflateDecoder::new(&data[..]);
    let mut json = Vec::new();
    d.read_to_end(&mut json).ok()?;
    serde_json::from_slice(&json).ok()
}

pub fn write_record(path: &Path, r: &Record) -> AppResult<()> {
    let json = serde_json::to_vec(r).map_err(|e| io(path, e))?;
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(&json).map_err(|e| io(path, e))?;
    let data = e.finish().map_err(|e| io(path, e))?;
    put(path, &data)
}

/// Every record of a profile: (tool, output mod) → record.
pub fn records_of(dxmod: &Path, profile: &str) -> HashMap<(RegenTool, String), (PathBuf, Record)> {
    let mut out = HashMap::new();
    let d = dir(dxmod).join(RECORDS).join(safe_name(profile));
    let Ok(rd) = std::fs::read_dir(&d) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".json.deflate") else { continue };
        let Some((tool, _)) = stem.split_once("--") else { continue };
        let Some(tool) = RegenTool::from_id(tool) else { continue };
        if let Some(r) = read_record(&p).filter(record_usable) {
            out.insert((tool, r.output_mod.to_lowercase()), (p, r));
        }
    }
    out
}

/// One line of `history.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryLine {
    pub at: String,
    pub tool: String,
    pub profile: String,
    pub output: Option<String>,
    /// `"ok" | "failed" | "interrupted" | "undone"`.
    pub result: String,
    pub duration_ms: u64,
    pub unattended: bool,
    pub message: String,
}

/// Appends a line (flushed to disk).
pub fn append_history(dxmod: &Path, line: &HistoryLine) {
    let p = dir(dxmod).join(HISTORY);
    let _ = std::fs::create_dir_all(dir(dxmod));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let mut s = serde_json::to_string(line).unwrap_or_default();
        s.push('\n');
        let _ = f.write_all(s.as_bytes());
        let _ = f.sync_all();
    }
}

/// The history (unreadable lines skipped).
pub fn read_history(dxmod: &Path) -> Vec<HistoryLine> {
    std::fs::read_to_string(dir(dxmod).join(HISTORY))
        .map(|t| t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

// ------------------------------------------------------------------------------- journal

/// `run.json`: a rebuild in progress (§5.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Journal {
    pub tool: RegenTool,
    pub profile: String,
    pub output_mod: Option<String>,
    /// The output's real folder.
    pub output_dir: PathBuf,
    pub phase: RunPhase,
    pub started_ms: i64,
    pub unattended: bool,
    /// The copy of the output before the run ([`backup_tree`]): restored when the run did not
    /// finish (tools that write straight into their output: Pandora).
    pub backup: Option<PathBuf>,
    /// A staged tool's folder (BodySlide): the output is not touched before `merging`.
    pub staging: Option<PathBuf>,
    /// Where the merge puts the files it replaces.
    pub merge_backup: Option<PathBuf>,
    /// The tool's exe file name (a recovery waits while it still runs).
    pub exe_name: Option<String>,
    /// A staged build in `merging`: what the merge brings in and what its record says, so a
    /// recovery that finishes the merge also writes the undo manifest and the record.
    #[serde(default)]
    pub staged: Vec<String>,
    #[serde(default)]
    pub bs_sets: Vec<String>,
    #[serde(default)]
    pub bs_preset: Option<String>,
    #[serde(default)]
    pub bs_preset_hash: Option<u64>,
    /// An undo in progress (`undoRebuild`): the backup being brought back, where the rebuild's
    /// output goes, and the step done (0/1: taking the current output out, 2: bringing the
    /// previous one back). A recovery finishes it.
    #[serde(default)]
    pub undo_of: Option<PathBuf>,
    #[serde(default)]
    pub undo_aside: Option<PathBuf>,
    #[serde(default)]
    pub undo_step: u8,
}

/// A record that a recovery could not write yet (a merge it finished): written by the next scan
/// from the units it sees (`pending-record.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingRecord {
    pub tool: RegenTool,
    pub profile: String,
    pub output_mod: String,
    pub sets: Vec<String>,
    pub preset: Option<String>,
    pub preset_hash: Option<u64>,
    pub ended_at: String,
}

pub fn pending_path(dxmod: &Path) -> PathBuf {
    dir(dxmod).join("pending-record.json")
}

pub fn write_pending(dxmod: &Path, p: &PendingRecord) -> AppResult<()> {
    put(&pending_path(dxmod), &serde_json::to_vec_pretty(p).unwrap_or_default())
}

pub fn read_pending(dxmod: &Path) -> Option<PendingRecord> {
    std::fs::read(pending_path(dxmod)).ok().and_then(|d| serde_json::from_slice(&d).ok())
}

pub fn journal_path(dxmod: &Path) -> PathBuf {
    dir(dxmod).join(JOURNAL)
}

pub fn read_journal(dxmod: &Path) -> Option<Journal> {
    std::fs::read(journal_path(dxmod)).ok().and_then(|d| serde_json::from_slice(&d).ok())
}

pub fn write_journal(dxmod: &Path, j: &Journal) -> AppResult<()> {
    put(&journal_path(dxmod), &serde_json::to_vec_pretty(j).unwrap_or_default())
}

pub fn remove_journal(dxmod: &Path) {
    let _ = std::fs::remove_file(journal_path(dxmod));
}

// ------------------------------------------------------------------------------- backups

/// What a backup holds: the output folder's files (relative path, size, mtime ns) when the copy
/// was made, and, once a rebuild finished, the output as the rebuild left it (undo only when the
/// output is still exactly that).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupManifest {
    pub tool: String,
    pub profile: String,
    pub output_mod: Option<String>,
    pub output_dir: PathBuf,
    pub at: String,
    pub complete: bool,
    pub files: Vec<(String, u64, u64)>,
    pub after: Option<Vec<(String, u64, u64)>>,
    /// The record that was current before the rebuild (file name inside the backup), if any.
    pub prev_record: Option<String>,
    /// Undo done.
    pub undone: bool,
    /// `"copy"`: `files\` holds the previous output; `"merge"`: `merged` came in from a staging
    /// folder and the files they replaced are in `aside`; `"aside"`: the whole previous output
    /// was moved to `aside` (`dxmod\replaced\<mod> <time>`) by the run.
    pub kind: String,
    pub merged: Vec<String>,
    pub aside: Option<PathBuf>,
    /// The output as the rebuild left it, summed up (also for outputs too large to list):
    /// FNV of the sorted list, number of files, bytes.
    pub after_hash: Option<u64>,
    pub after_count: usize,
    pub after_bytes: u64,
    /// When the previous output was built (ISO), when known.
    pub prev_built_at: Option<String>,
}

pub const MANIFEST: &str = "manifest.json";
/// Outputs with more files than this keep only the summary of their state after a rebuild.
pub const MAX_AFTER_LIST: usize = 20_000;

/// FNV of a sorted file list, the number of files and their bytes.
pub fn tree_summary(list: &[(String, u64, u64)]) -> (u64, usize, u64) {
    let mut h = doryx_insight::regen::Fnv::new();
    let mut bytes = 0;
    for (r, s, t) in list {
        h.write(r.to_lowercase().as_bytes());
        h.write(&[0]);
        h.write_u64(*s);
        h.write_u64(*t);
        bytes += s;
    }
    (h.finish(), list.len(), bytes)
}

impl BackupManifest {
    /// Keeps the output's state after a rebuild (the list itself only for small outputs).
    pub fn set_after(&mut self, list: Vec<(String, u64, u64)>) {
        let (h, n, b) = tree_summary(&list);
        self.after_hash = Some(h);
        self.after_count = n;
        self.after_bytes = b;
        self.after = (list.len() <= MAX_AFTER_LIST).then_some(list);
    }

    /// The files that tell whether the output is untouched since the rebuild: the merged ones
    /// of a staged build, else the whole output.
    pub fn current(&self) -> Vec<(String, u64, u64)> {
        let all = list_tree(&self.output_dir);
        if self.kind == "merge" {
            all.into_iter().filter(|(r, _, _)| self.merged.iter().any(|x| x.eq_ignore_ascii_case(r))).collect()
        } else {
            all
        }
    }

    /// The output is exactly as the rebuild left it (reads the folder).
    pub fn untouched(&self) -> bool {
        self.after_hash.is_some_and(|h| tree_summary(&self.current()).0 == h)
    }
}

/// Why undo is not possible for a backup, before reading the output (`None`: it may be).
fn undo_blocker(m: &BackupManifest) -> Option<&'static str> {
    if m.after_hash.is_none() {
        return Some("Пересборка не закончилась: прежнего вывода для возврата нет.");
    }
    if m.kind == "aside" && !m.aside.as_ref().is_some_and(|a| a.is_dir()) {
        return Some("Папки прежнего вывода в dxmod\\replaced больше нет.");
    }
    None
}

/// The newest backup of `tool` for `profile` and `output` that undo would use, and whether it
/// can (`summary`: (files, bytes) of the output as the scan saw it, without its `meta.ini` —
/// used instead of reading the folder for outputs too large to list).
pub fn undo_state(
    dxmod: &Path,
    profile: &str,
    tool: RegenTool,
    output: Option<&str>,
    summary: Option<(usize, u64)>,
) -> (Option<(PathBuf, BackupManifest)>, crate::regen::model::RegenUndo) {
    use crate::regen::model::RegenUndo;
    // A copy without the state after its rebuild is no undo (a failed or unfinished rebuild),
    // except the one a live journal is working with (its rebuild or undo is not finished).
    let live = read_journal(dxmod).and_then(|j| j.backup.or(j.undo_of));
    let mine: Vec<(PathBuf, BackupManifest)> = backups_of(dxmod, tool)
        .into_iter()
        .filter(|(p, m)| m.complete && m.profile == profile && (m.after_hash.is_some() || live.as_deref() == Some(p.as_path())))
        .filter(|(_, m)| match (output, &m.output_mod) {
            (Some(o), Some(x)) => o.eq_ignore_ascii_case(x),
            _ => false,
        })
        .collect();
    let Some((dir, m)) = mine.iter().find(|(_, m)| !m.undone).cloned() else {
        let why = if mine.is_empty() {
            "DXMod этот вывод не пересобирал: прежнего вывода у него нет."
        } else {
            "Прежний вывод уже возвращён."
        };
        return (None, RegenUndo::no(why));
    };
    if let Some(b) = undo_blocker(&m) {
        return (None, RegenUndo::no(b));
    }
    let untouched = match (&m.after, summary) {
        // Large outputs: compare the scan's numbers (no second walk).
        (None, Some((files, bytes))) if m.kind != "merge" => files == m.after_count && bytes == m.after_bytes,
        _ => m.untouched(),
    };
    if !untouched {
        return (
            None,
            RegenUndo {
                available: false,
                built_at: m.prev_built_at.clone(),
                reason: Some("Вывод изменился после пересборки: DXMod его не трогает.".into()),
            },
        );
    }
    let built_at = m.prev_built_at.clone();
    (Some((dir, m)), RegenUndo { available: true, built_at, reason: None })
}
const FILES: &str = "files";

fn ns(t: std::io::Result<std::time::SystemTime>) -> u64 {
    t.ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

/// Every file of `dir` except its root `meta.ini`: (relative path, size, mtime ns), sorted.
pub fn list_tree(dir: &Path) -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, prefix)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}\\{name}") };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push((e.path(), rel));
            } else if ft.is_file() && !(prefix.is_empty() && name.eq_ignore_ascii_case("meta.ini")) {
                let m = e.metadata().ok();
                out.push((rel, m.as_ref().map_or(0, |m| m.len()), m.map_or(0, |m| ns(m.modified()))));
            }
        }
    }
    out.sort();
    out
}

fn copy_synced(from: &Path, to: &Path, mtime: u64) -> std::io::Result<()> {
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = to.with_extension(format!(
        "{}dxmod-tmp",
        to.extension().map(|e| format!("{}.", e.to_string_lossy())).unwrap_or_default()
    ));
    {
        let mut src = std::fs::File::open(from)?;
        let mut dst = std::fs::File::create(&tmp)?;
        std::io::copy(&mut src, &mut dst)?;
        if mtime > 0 {
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_nanos(mtime);
            let _ = dst.set_times(std::fs::FileTimes::new().set_modified(t));
        }
        dst.sync_all()?;
    }
    // Renamed over the target (a read-only one too), never written through it.
    doryx_dedup::fsops::rename_replace(&tmp, to, true)
}

/// Copies the output folder `src` (not its `meta.ini`) into `<backup>\files`, then writes the
/// manifest with `complete: true` (a backup without it is unfinished and never restored).
pub fn backup_tree(src: &Path, backup: &Path, mut manifest: BackupManifest) -> AppResult<BackupManifest> {
    let files = list_tree(src);
    for (rel, _, mtime) in &files {
        let to = backup.join(FILES).join(rel);
        copy_synced(&src.join(rel), &to, *mtime).map_err(|e| io(&to, e))?;
    }
    manifest.files = files;
    manifest.complete = true;
    put(&backup.join(MANIFEST), &serde_json::to_vec_pretty(&manifest).unwrap_or_default())?;
    Ok(manifest)
}

pub fn read_manifest(backup: &Path) -> Option<BackupManifest> {
    std::fs::read(backup.join(MANIFEST)).ok().and_then(|d| serde_json::from_slice(&d).ok())
}

pub fn write_manifest(backup: &Path, m: &BackupManifest) -> AppResult<()> {
    put(&backup.join(MANIFEST), &serde_json::to_vec_pretty(m).unwrap_or_default())
}

/// Makes `dir` exactly what `backup` holds (all or nothing, and safe to repeat after a power
/// cut): files the backup does not have go to `aside` (never deleted), files that differ are
/// copied back (temp file + rename, original mtime). Returns (moved aside, restored).
pub fn restore_tree(backup: &Path, dir: &Path, aside: &Path) -> AppResult<(usize, usize)> {
    let m = read_manifest(backup)
        .filter(|m| m.complete)
        .ok_or_else(|| AppError::new(format!("Копия {} неполная: возвращать из неё нельзя.", backup.display())))?;
    let want: HashMap<String, (u64, u64)> = m.files.iter().map(|(r, s, t)| (r.to_lowercase(), (*s, *t))).collect();
    let mut moved = 0;
    for (rel, _, _) in list_tree(dir) {
        if !want.contains_key(&rel.to_lowercase()) {
            let to = aside.join(&rel);
            if let Some(p) = to.parent() {
                std::fs::create_dir_all(p).map_err(|e| io(p, e))?;
            }
            let from = dir.join(&rel);
            if std::fs::rename(&from, &to).is_err() {
                // Temp + rename: a leftover `to` of an interrupted run is replaced, never
                // written through.
                doryx_dedup::fsops::copy_replace(&from, &to).map_err(|e| io(&to, e))?;
                std::fs::remove_file(&from).map_err(|e| io(&from, e))?;
            }
            moved += 1;
            prune_empty_parents(dir, &from);
        }
    }
    let now = list_tree(dir);
    let have: HashMap<String, (u64, u64)> = now.iter().map(|(r, s, t)| (r.to_lowercase(), (*s, *t))).collect();
    let mut restored = 0;
    for (rel, size, mtime) in &m.files {
        if have.get(&rel.to_lowercase()) == Some(&(*size, *mtime)) {
            continue;
        }
        let to = dir.join(rel);
        copy_synced(&backup.join(FILES).join(rel), &to, *mtime).map_err(|e| io(&to, e))?;
        restored += 1;
    }
    Ok((moved, restored))
}

/// Moves every file of `from` to the same place in `to` (folders created), skipping files `to`
/// already has; `from` is removed once empty. File by file, so it can be repeated after a power
/// cut (unlike moving top-level folders, it never skips a folder that exists in `to`). Returns
/// the files moved.
pub fn move_files_back(from: &Path, to: &Path) -> AppResult<usize> {
    let mut n = 0;
    for (rel, _, _) in list_tree(from) {
        let src = from.join(&rel);
        let dest = to.join(&rel);
        if dest.exists() {
            continue;
        }
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p).map_err(|e| io(p, e))?;
        }
        if std::fs::rename(&src, &dest).is_err() {
            doryx_dedup::fsops::copy_replace(&src, &dest).map_err(|e| io(&dest, e))?;
            std::fs::remove_file(&src).map_err(|e| io(&src, e))?;
        }
        prune_empty_parents(from, &src);
        n += 1;
    }
    // Only `meta.ini`-less leftovers: the folder goes when nothing is left in it.
    let _ = std::fs::remove_dir(from);
    Ok(n)
}

/// Removes the folders above `file` that a move left empty, up to (not including) `root`.
pub fn prune_empty_parents(root: &Path, file: &Path) {
    let mut d = file.parent();
    while let Some(p) = d {
        if p == root || !p.starts_with(root) || std::fs::remove_dir(p).is_err() {
            break;
        }
        d = p.parent();
    }
}

/// Backups of `tool` (newest first): `(folder, manifest)`.
pub fn backups_of(dxmod: &Path, tool: RegenTool) -> Vec<(PathBuf, BackupManifest)> {
    let mut v: Vec<(PathBuf, BackupManifest)> = std::fs::read_dir(dir(dxmod).join(BACKUPS))
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(&format!("{}-", tool.id())))
                .filter_map(|e| Some((e.path(), read_manifest(&e.path())?)))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v
}

/// Keeps the newest [`KEEP_BACKUPS`] backups of `tool` (unfinished ones go too).
pub fn prune_backups(dxmod: &Path, tool: RegenTool, profile: &str) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir(dxmod).join(BACKUPS))
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(&format!("{}-", tool.id())))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    all.sort();
    all.reverse();
    // The backup of a rebuild (or an undo) that is still in its journal is never removed.
    let live = read_journal(dxmod).and_then(|j| j.backup.or(j.undo_of));
    let mut gone = Vec::new();
    let mut kept = 0;
    for p in all {
        if live.as_deref() == Some(p.as_path()) {
            continue;
        }
        let m = read_manifest(&p);
        // Another profile's backups are its own undo: never pruned by this profile's rebuilds.
        if m.as_ref().is_some_and(|m| m.complete && m.profile != profile) {
            continue;
        }
        if m.as_ref().is_some_and(|m| m.complete) && kept < KEEP_BACKUPS {
            kept += 1;
            continue;
        }
        if std::fs::remove_dir_all(&p).is_ok() {
            gone.push(p);
        }
    }
    gone
}

/// `Journal` phase text for logs.
pub fn phase_name(p: RunPhase) -> &'static str {
    match p {
        RunPhase::Queued => "queued",
        RunPhase::Preparing => "preparing",
        RunPhase::Running => "running",
        RunPhase::Verifying => "verifying",
        RunPhase::Merging => "merging",
        RunPhase::Done => "done",
        RunPhase::Failed => "failed",
        RunPhase::Interrupted => "interrupted",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_round_trip_deflated() {
        let base = std::env::temp_dir().join(format!("dxmod-regen-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let p = record_path(&base, "V5.4 NO-LORE", RegenTool::Pandora, "Pandora_Output OSTIM");
        assert!(p.ends_with(r"regen\records\V5.4 NO-LORE\pandora--Pandora_Output OSTIM.json.deflate"), "{}", p.display());
        let mut r = Record { version: RECORD_VERSION, tool: "pandora".into(), output_mod: "Pandora_Output OSTIM".into(), ..Record::default() };
        r.units.insert("patch:tkds".into(), UnitRec { hash: 7, label: "TK".into(), providers: vec!["TK Dodge RE".into()], files: 3, count: 0, key: "tkds".into() });
        write_record(&p, &r).unwrap();
        assert_eq!(read_record(&p), Some(r.clone()));
        let all = records_of(&base, "V5.4 NO-LORE");
        assert_eq!(all.get(&(RegenTool::Pandora, "pandora_output ostim".into())).map(|x| &x.1), Some(&r));
        assert_eq!(safe_name("a/b:c?"), "a_b_c_");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_backup_restores_the_folder_exactly_and_repeatably() {
        let base = std::env::temp_dir().join(format!("dxmod-regen-backup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (out, bk, aside) = (base.join("out"), base.join("bk"), base.join("aside"));
        let w = |p: PathBuf, t: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        w(out.join("meta.ini"), "meta");
        w(out.join(r"meshes\a.hkx"), "old a");
        w(out.join("Engine.log"), "old log");
        let m = backup_tree(&out, &bk, BackupManifest::default()).unwrap();
        assert_eq!(m.files.len(), 2, "meta.ini is not copied");
        // A half-done run: one file rewritten, one new, one deleted.
        w(out.join(r"meshes\a.hkx"), "new a, longer");
        w(out.join(r"meshes\b.hkx"), "new b");
        std::fs::remove_file(out.join("Engine.log")).unwrap();
        assert_eq!(restore_tree(&bk, &out, &aside).unwrap(), (1, 2));
        assert_eq!(std::fs::read_to_string(out.join(r"meshes\a.hkx")).unwrap(), "old a");
        assert_eq!(std::fs::read_to_string(out.join("Engine.log")).unwrap(), "old log");
        assert!(!out.join(r"meshes\b.hkx").exists());
        assert_eq!(std::fs::read_to_string(aside.join(r"meshes\b.hkx")).unwrap(), "new b", "set aside, not deleted");
        assert_eq!(std::fs::read_to_string(out.join("meta.ini")).unwrap(), "meta");
        // Repeating it changes nothing.
        assert_eq!(restore_tree(&bk, &out, &aside).unwrap(), (0, 0));
        assert_eq!(list_tree(&out), m.files, "same sizes and times as before");
        // The state after a rebuild: untouched until a file changes.
        let mut m3 = read_manifest(&bk).unwrap();
        m3.output_dir = out.clone();
        m3.set_after(list_tree(&out));
        assert!(m3.untouched());
        w(out.join("Engine.log"), "edited log");
        assert!(!m3.untouched());
        assert!(m3.after.is_some(), "small outputs keep the list");
        // An unfinished backup is never used.
        let mut m2 = read_manifest(&bk).unwrap();
        m2.complete = false;
        write_manifest(&bk, &m2).unwrap();
        assert!(restore_tree(&bk, &out, &aside).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}


#[cfg(test)]
mod prune_tests {
    use super::*;

    #[test]
    fn backups_are_kept_per_profile_and_the_live_one_is_never_pruned() {
        let base = std::env::temp_dir().join(format!("dxmod-regen-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mk = |name: &str, profile: &str| {
            let d = dir(&base).join(BACKUPS).join(name);
            let m = BackupManifest { tool: "pandora".into(), profile: profile.into(), complete: true, ..BackupManifest::default() };
            write_manifest(&d, &m).unwrap();
            d
        };
        let lore = mk("pandora-2026-11-01_00-00-00", "LORE");
        let mut nolore = Vec::new();
        for i in 0..5 {
            nolore.push(mk(&format!("pandora-2026-11-1{i}_00-00-00"), "NO-LORE"));
        }
        let gone = prune_backups(&base, RegenTool::Pandora, "NO-LORE");
        assert_eq!(gone.len(), 2, "{gone:?}");
        assert!(lore.is_dir(), "another profile's undo stays");
        assert!(!nolore[0].exists() && !nolore[1].exists() && nolore[4].is_dir());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn undo_state_says_why_not() {
        let base = std::env::temp_dir().join(format!("dxmod-regen-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (b, u) = undo_state(&base, "P", RegenTool::Dyndolod, Some("Out"), None);
        assert!(b.is_none() && !u.available);
        assert_eq!(u.reason.as_deref(), Some("DXMod этот вывод не пересобирал: прежнего вывода у него нет."));
        let out = base.join("Out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("a.esp"), "a").unwrap();
        let mut m = BackupManifest {
            tool: "dyndolod".into(),
            profile: "P".into(),
            output_mod: Some("Out".into()),
            output_dir: out.clone(),
            complete: true,
            kind: "copy".into(),
            prev_built_at: Some("2026-10-31T17:46:47+02:00".into()),
            ..BackupManifest::default()
        };
        m.set_after(list_tree(&out));
        write_manifest(&dir(&base).join(BACKUPS).join("dyndolod-x"), &m).unwrap();
        let (b, u) = undo_state(&base, "P", RegenTool::Dyndolod, Some("Out"), None);
        assert!(b.is_some() && u.available && u.built_at.as_deref() == Some("2026-10-31T17:46:47+02:00"));
        assert!(!undo_state(&base, "Other", RegenTool::Dyndolod, Some("Out"), None).1.available, "per profile");
        std::fs::write(out.join("a.esp"), "changed").unwrap();
        let (_, u) = undo_state(&base, "P", RegenTool::Dyndolod, Some("Out"), None);
        assert_eq!(u.reason.as_deref(), Some("Вывод изменился после пересборки: DXMod его не трогает."));
        let _ = std::fs::remove_dir_all(&base);
    }
}
