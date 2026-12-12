//! «Пульс Papyrus» on disk: `<instance>\dxmod\pulse\` (design §2.8). Every write is
//! crash-safe: whole files go through a temp file, a flush and a write-through rename
//! (`timeline::store::write_durable`); `sessions.jsonl` is append-only (a torn last line is cut
//! off before the next append) and is only ever rewritten as a whole, durably, by retention.
//!
//! - `sessions.jsonl` — one [`Stored`] line per finished session;
//! - `sessions\<folder>\detail.json` — [`StoredDetail`] (the session's lists with the mod
//!   attribution frozen, and its error kinds for «Сравнить с прошлой игрой»);
//! - `sessions\<folder>\papyrus.log.deflate` + `meta.json` — the archived log;
//! - `live.json` — the tail of the running session ([`LiveFile`]), written every 10 s and at
//!   phase changes; after a power cut or a restart the tail resumes from it, or the session is
//!   finished from the log as it is.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::tail::LogIdentity;
use crate::api::{PulseLaunchedBy, PulseSessionDetail, PulseSessionSummary};
use crate::timeline::store::write_durable;

pub const SESSIONS: &str = "sessions.jsonl";
pub const SESSIONS_DIR: &str = "sessions";
pub const DETAIL: &str = "detail.json";
pub const ARCHIVE: &str = "papyrus.log.deflate";
pub const META: &str = "meta.json";
pub const LIVE: &str = "live.json";

/// Sessions kept (crash sessions and sessions of pinned timeline events are kept anyway).
pub const KEEP_SESSIONS: usize = 30;
/// Bytes kept in `sessions\` (the same exceptions).
pub const KEEP_BYTES: u64 = 300 * 1024 * 1024;

/// A line of `sessions.jsonl`: the contract's summary plus what DXMod needs itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stored {
    #[serde(flatten)]
    pub summary: PulseSessionSummary,
    /// Folder below `sessions\`.
    pub folder: String,
    pub started_ms: i64,
    #[serde(default)]
    pub ended_ms: Option<i64>,
    /// A crash hunter step (never «прошлая игра» of the real profile).
    #[serde(default)]
    pub hunt_step: Option<u32>,
    /// The first line of the archived log (the same log is never imported twice).
    #[serde(default)]
    pub log_key: Option<String>,
    /// The badge's top holder text.
    #[serde(default)]
    pub top_holder_text: Option<String>,
    /// Size of the session's folder.
    #[serde(default)]
    pub bytes: u64,
    /// The timeline event this session was wrongly bound to before a repair (its badge there is
    /// removed, also by a repair that a power cut interrupted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebound_from: Option<String>,
}

/// `detail.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredDetail {
    #[serde(flatten)]
    pub detail: PulseSessionDetail,
    /// Error kinds `category|script` of the session.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// The session whose error kinds «Новые ошибки» was measured against (the previous play
    /// session); `None`: no comparison, or a session stored before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<String>,
}

/// `repairs.json`: one-shot repairs of the store already done (each runs again after a power cut
/// until its marker is written).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repairs {
    /// «Новые ошибки» of sessions an earlier DXMod measured against a main-menu-only session.
    #[serde(default)]
    pub new_errors_baseline: u32,
}

pub const REPAIRS: &str = "repairs.json";

pub fn read_repairs(dir: &Path) -> Repairs {
    fs::read(dir.join(REPAIRS))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

pub fn write_repairs(dir: &Path, r: &Repairs) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let data = serde_json::to_vec_pretty(r).map_err(io::Error::other)?;
    write_durable(&dir.join(REPAIRS), &data)
}

/// `meta.json` of an archived log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveMeta {
    pub original_path: String,
    pub size: u64,
    pub first_line: String,
    pub sha256: String,
    pub compressed: u64,
}

/// `live.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveFile {
    pub id: Option<String>,
    pub timeline_event_id: Option<String>,
    pub instance: String,
    pub profile: Option<String>,
    pub hunt_step: Option<u32>,
    pub launched_by: PulseLaunchedBy,
    pub started_ms: i64,
    /// The game process (sessions outside DXMod): resumed only while it still runs.
    pub pid: Option<u32>,
    pub pid_created_ms: Option<i64>,
    pub log_dir: String,
    pub saves_dir: Option<String>,
    pub identity: Option<LogIdentity>,
    pub offset: u64,
    pub entries: u64,
    pub dumps: u64,
    pub phase: String,
    pub snapshots: Vec<String>,
    pub full: Vec<String>,
    pub light: Vec<String>,
    pub updated_ms: i64,
}

/// A session id as a folder name.
pub fn folder_of(id: &str) -> String {
    let s: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    if s.is_empty() { "_".into() } else { s }
}

fn cut_torn_tail(f: &mut fs::File) -> io::Result<u64> {
    let len = f.metadata()?.len();
    let mut pos = len;
    let mut buf = vec![0u8; 64 * 1024];
    while pos > 0 {
        let n = buf.len().min(pos as usize);
        f.seek(SeekFrom::Start(pos - n as u64))?;
        f.read_exact(&mut buf[..n])?;
        if let Some(i) = buf[..n].iter().rposition(|&b| b == b'\n') {
            return Ok(pos - n as u64 + i as u64 + 1);
        }
        pos -= n as u64;
    }
    Ok(0)
}

/// Appends one JSON line after cutting off a torn last line, and flushes it to disk.
pub fn append_line(path: &Path, line: &[u8]) -> io::Result<()> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    let keep = cut_torn_tail(&mut f)?;
    if keep != f.metadata()?.len() {
        f.set_len(keep)?;
    }
    f.seek(SeekFrom::Start(keep))?;
    let mut data = line.to_vec();
    data.push(b'\n');
    f.write_all(&data)?;
    f.sync_data()
}

/// Every readable line of `sessions.jsonl`, in file order (later lines of the same id win).
pub fn read_sessions(dir: &Path) -> Vec<Stored> {
    let Ok(data) = fs::read(dir.join(SESSIONS)) else {
        return Vec::new();
    };
    let mut out: Vec<Stored> = Vec::new();
    for line in data.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if let Ok(s) = serde_json::from_slice::<Stored>(line) {
            out.retain(|o| o.summary.id != s.summary.id);
            out.push(s);
        }
    }
    out
}

pub fn append_session(dir: &Path, s: &Stored) -> io::Result<()> {
    let line = serde_json::to_vec(s).map_err(io::Error::other)?;
    append_line(&dir.join(SESSIONS), &line)
}

/// Rewrites `sessions.jsonl` with `list` (durably, as a whole).
pub fn rewrite_sessions(dir: &Path, list: &[Stored]) -> io::Result<()> {
    let mut data = Vec::new();
    for s in list {
        data.extend(serde_json::to_vec(s).map_err(io::Error::other)?);
        data.push(b'\n');
    }
    fs::create_dir_all(dir)?;
    write_durable(&dir.join(SESSIONS), &data)
}

pub fn session_dir(dir: &Path, folder: &str) -> PathBuf {
    dir.join(SESSIONS_DIR).join(folder)
}

pub fn write_detail(dir: &Path, folder: &str, d: &StoredDetail) -> io::Result<()> {
    let sd = session_dir(dir, folder);
    fs::create_dir_all(&sd)?;
    let data = serde_json::to_vec(d).map_err(io::Error::other)?;
    write_durable(&sd.join(DETAIL), &data)
}

pub fn read_detail(dir: &Path, folder: &str) -> Option<StoredDetail> {
    let data = fs::read(session_dir(dir, folder).join(DETAIL)).ok()?;
    serde_json::from_slice(&data).ok()
}

/// Archives the log `src` as `papyrus.log.deflate` (raw deflate) with `meta.json`: written to
/// temp files, flushed, renamed. Reads with full sharing, in chunks.
pub fn archive_log(dir: &Path, folder: &str, src: &Path) -> io::Result<ArchiveMeta> {
    let sd = session_dir(dir, folder);
    fs::create_dir_all(&sd)?;
    // Unique per process and per call: two archives of the same folder never share a temp file.
    static TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = sd.join(format!(
        ".{ARCHIVE}.dxmod-tmp.{}.{}",
        std::process::id(),
        TMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let result = (|| {
        let mut f = super::tail::open_shared(src)?;
        let first_line = super::tail::read_first_line(&mut f)?.unwrap_or_default();
        f.seek(SeekFrom::Start(0))?;
        let out = fs::File::create(&tmp)?;
        let mut enc = DeflateEncoder::new(io::BufWriter::new(out), Compression::default());
        let mut hash = Sha256::new();
        let mut size = 0u64;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            enc.write_all(&buf[..n])?;
            size += n as u64;
        }
        drop(f);
        let w = enc.finish()?;
        let file = w.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        let compressed = file.metadata()?.len();
        drop(file);
        crate::timeline::store::durable_rename(&tmp, &sd.join(ARCHIVE))?;
        let meta = ArchiveMeta {
            original_path: src.display().to_string(),
            size,
            first_line,
            sha256: hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
            compressed,
        };
        write_durable(
            &sd.join(META),
            &serde_json::to_vec_pretty(&meta).map_err(io::Error::other)?,
        )?;
        Ok(meta)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// The last timestamped line of the archived log of `folder` (the time the game last wrote).
pub fn archived_last_stamp(dir: &Path, folder: &str) -> Option<String> {
    let src = fs::File::open(session_dir(dir, folder).join(ARCHIVE)).ok()?;
    let mut dec = DeflateDecoder::new(io::BufReader::new(src));
    let mut data = Vec::new();
    dec.read_to_end(&mut data).ok()?;
    let text = String::from_utf8_lossy(&data);
    text.lines()
        .rev()
        .map(|l| l.trim_end_matches('\r'))
        .find(|l| doryx_insight::papyrus_log::parse_stamp(l).is_some())
        .map(str::to_string)
}

/// Unpacks the archived log of `folder` into `out` (checked against `meta.json`).
pub fn unpack_log(dir: &Path, folder: &str, out: &Path) -> io::Result<()> {
    let sd = session_dir(dir, folder);
    let meta: Option<ArchiveMeta> = fs::read(sd.join(META))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok());
    let src = fs::File::open(sd.join(ARCHIVE))?;
    let mut dec = DeflateDecoder::new(io::BufReader::new(src));
    let mut data = Vec::new();
    dec.read_to_end(&mut data)?;
    if let Some(m) = meta {
        let h: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        if h != m.sha256 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "архив журнала повреждён (контрольная сумма не совпала)",
            ));
        }
    }
    if let Some(d) = out.parent() {
        fs::create_dir_all(d)?;
    }
    write_durable(out, &data)
}

pub fn write_live(dir: &Path, l: &LiveFile) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let data = serde_json::to_vec(l).map_err(io::Error::other)?;
    write_durable(&dir.join(LIVE), &data)
}

pub fn read_live(dir: &Path) -> Option<LiveFile> {
    let data = fs::read(dir.join(LIVE)).ok()?;
    serde_json::from_slice(&data).ok()
}

pub fn remove_live(dir: &Path) {
    let _ = fs::remove_file(dir.join(LIVE));
}

/// Size of a folder (files only).
pub fn folder_bytes(p: &Path) -> u64 {
    crate::state::dir_size(p)
}

/// Retention (§2.8): the newest [`KEEP_SESSIONS`] sessions within [`KEEP_BYTES`], plus every
/// session `keep_always` says yes to (crashes, pinned timeline events). `list` is in file order
/// (oldest first). Rewrites `sessions.jsonl` first, then removes the folders of dropped sessions
/// and folders no session names (left by a power cut), except `busy` (the running session).
/// Returns the dropped ids.
pub fn retain(
    dir: &Path,
    list: &[Stored],
    keep_always: impl Fn(&Stored) -> bool,
    busy: Option<&str>,
) -> io::Result<Vec<String>> {
    let mut keep = vec![false; list.len()];
    let mut count = 0usize;
    let mut bytes = 0u64;
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(list[i].started_ms));
    for &i in &order {
        if keep_always(&list[i]) {
            keep[i] = true;
            continue;
        }
        if count < KEEP_SESSIONS && bytes + list[i].bytes <= KEEP_BYTES {
            keep[i] = true;
            count += 1;
            bytes += list[i].bytes;
        }
    }
    let kept: Vec<Stored> = list
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(s, _)| s.clone())
        .collect();
    let dropped: Vec<String> = list
        .iter()
        .zip(&keep)
        .filter(|(_, k)| !**k)
        .map(|(s, _)| s.summary.id.clone())
        .collect();
    if !dropped.is_empty() {
        rewrite_sessions(dir, &kept)?;
    }
    let live_folders: std::collections::HashSet<String> =
        kept.iter().map(|s| s.folder.to_lowercase()).collect();
    if let Ok(rd) = fs::read_dir(dir.join(SESSIONS_DIR)) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if live_folders.contains(&name.to_lowercase())
                || busy.is_some_and(|b| b.eq_ignore_ascii_case(&name))
            {
                continue;
            }
            let _ = fs::remove_dir_all(e.path());
        }
    }
    Ok(dropped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{PulseLevel, PulseOutcome};

    fn summary(id: &str) -> PulseSessionSummary {
        PulseSessionSummary {
            id: id.into(),
            timeline_event_id: None,
            profile: Some("Default".into()),
            launched_by: PulseLaunchedBy::Dxmod,
            started_at: "2026-11-16T17:35:02+02:00".into(),
            ended_at: None,
            outcome: PulseOutcome::Ok,
            crash_id: None,
            level: PulseLevel::Calm,
            loads: 1,
            saves: 0,
            lines: 10,
            error_count: 2,
            dumps: 0,
            max_dumps_per_min: 0,
            max_suspended: None,
            top_holder: None,
            new_error_kinds: 0,
            log_archived: false,
            try_on: None,
        }
    }

    fn stored(id: &str, ms: i64, bytes: u64) -> Stored {
        Stored {
            summary: summary(id),
            folder: folder_of(id),
            started_ms: ms,
            ended_ms: None,
            hunt_step: None,
            log_key: None,
            top_holder_text: None,
            bytes,
            rebound_from: None,
        }
    }

    #[test]
    fn sessions_append_survive_a_torn_line_and_retention_keeps_crashes() {
        let d = std::env::temp_dir().join(format!("dxmod-pulse-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        append_session(&d, &stored("a", 1, 10)).unwrap();
        // A power cut in the middle of the next append left half a line.
        let mut f = OpenOptions::new().append(true).open(d.join(SESSIONS)).unwrap();
        f.write_all(b"{\"id\":\"torn").unwrap();
        drop(f);
        append_session(&d, &stored("b", 2, 10)).unwrap();
        let all = read_sessions(&d);
        assert_eq!(all.iter().map(|s| s.summary.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        // The flattened summary keeps the contract's field names.
        let data = fs::read(d.join(SESSIONS)).unwrap();
        let first = data.split(|&b| b == b'\n').next().unwrap();
        let v: serde_json::Value = serde_json::from_slice(first).unwrap();
        assert_eq!(v["errorCount"], 2);
        assert_eq!(v["launchedBy"], "dxmod");

        let mut list: Vec<Stored> = (0..40).map(|i| stored(&format!("s{i}"), i, 1)).collect();
        list[0].summary.outcome = PulseOutcome::Crash;
        for s in &list {
            fs::create_dir_all(session_dir(&d, &s.folder)).unwrap();
        }
        fs::create_dir_all(session_dir(&d, "orphan")).unwrap();
        fs::create_dir_all(session_dir(&d, "running")).unwrap();
        rewrite_sessions(&d, &list).unwrap();
        let dropped = retain(&d, &list, |s| s.summary.outcome == PulseOutcome::Crash, Some("running")).unwrap();
        assert_eq!(dropped.len(), 9, "40 - 30 newest - the crash");
        let left = read_sessions(&d);
        assert_eq!(left.len(), 31);
        assert!(left.iter().any(|s| s.summary.id == "s0"), "the crash is kept");
        assert!(!session_dir(&d, "s1").exists());
        assert!(!session_dir(&d, "orphan").exists());
        assert!(session_dir(&d, "running").exists());
        assert!(session_dir(&d, "s39").exists());

        // The size limit.
        let big: Vec<Stored> = (0..5).map(|i| stored(&format!("b{i}"), i, KEEP_BYTES / 2)).collect();
        rewrite_sessions(&d, &big).unwrap();
        let dropped = retain(&d, &big, |_| false, None).unwrap();
        assert_eq!(dropped, ["b0", "b1", "b2"]);

        // The archive round trip.
        let src = d.join("Papyrus.0.log");
        let text = "[11/16/2026 - 05:36:33PM] Papyrus log opened (PC)\nline\n".repeat(200);
        fs::write(&src, &text).unwrap();
        let meta = archive_log(&d, "x", &src).unwrap();
        assert_eq!(meta.size, text.len() as u64);
        assert!(meta.compressed < meta.size / 5, "{meta:?}");
        let out = d.join("out").join("x.log");
        unpack_log(&d, "x", &out).unwrap();
        assert_eq!(fs::read_to_string(&out).unwrap(), text);
        // The last timestamped line (a continuation line after it does not count).
        assert_eq!(
            archived_last_stamp(&d, "x").as_deref(),
            Some("[11/16/2026 - 05:36:33PM] Papyrus log opened (PC)")
        );
        assert_eq!(archived_last_stamp(&d, "missing"), None);
        let _ = fs::remove_dir_all(&d);
    }
}
