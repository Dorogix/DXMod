//! «Проверить архив» / «Проверить все» (design note §3.4): the background task
//! `archive-check` over `doryx_insight::bsa::check` (archives in parallel, each read through one
//! handle in offset order), cancellable; results cached in `<data>\cache\archives\checks.json` by
//! (path, size, time), so the badge «Проверен: цел» survives restarts and goes stale by itself
//! when the file changes. Read-only towards the build.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use doryx_core::text::fold_case;
use doryx_insight::bsa::check::{CheckReport, check};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::model::*;
use super::{EV_ARCHIVES, ListState, TASK_CHECK};
use crate::api::TaskOutcome;
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};

const CACHE_VERSION: u32 = 1;

/// One cached result.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cached {
    len: u64,
    mtime_ms: i64,
    checked_at: String,
    ok: bool,
    errors: u64,
    warnings: u64,
}

/// The check results of every archive ever checked, by folded path.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct CheckCache {
    v: u32,
    entries: HashMap<String, Cached>,
}

fn cache_path(data_dir: &Path) -> PathBuf {
    data_dir.join("cache").join("archives").join("checks.json")
}

fn key(p: &Path) -> String {
    fold_case(&p.to_string_lossy()).into_owned()
}

impl CheckCache {
    pub fn load(data_dir: &Path) -> CheckCache {
        std::fs::read(cache_path(data_dir))
            .ok()
            .and_then(|d| serde_json::from_slice::<CheckCache>(&d).ok())
            .filter(|c| c.v == CACHE_VERSION)
            .unwrap_or(CheckCache {
                v: CACHE_VERSION,
                entries: HashMap::new(),
            })
    }

    fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        let p = cache_path(data_dir);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let data = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        doryx_core::fsutil::atomic_write(&p, &data).map_err(|e| std::io::Error::other(e.to_string()))
    }

    /// The badge of a file: the last result, `stale` when the file changed since.
    pub fn summary(&self, p: &Path, len: u64, mtime_ms: i64) -> Option<ArchiveCheckSummary> {
        let c = self.entries.get(&key(p))?;
        Some(ArchiveCheckSummary {
            checked_at: c.checked_at.clone(),
            ok: c.ok,
            errors: c.errors,
            warnings: c.warnings,
            stale: c.len != len || c.mtime_ms != mtime_ms,
        })
    }
}

fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

fn mtime_ms(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// The contract form of a report.
fn to_api(archive_id: &str, rep: &CheckReport, checked_at: &str, ms: u64) -> ArchiveCheck {
    ArchiveCheck {
        archive_id: archive_id.to_string(),
        summary: ArchiveCheckSummary {
            checked_at: checked_at.to_string(),
            ok: rep.ok(),
            errors: rep.errors,
            warnings: rep.warnings,
            stale: false,
        },
        entries: rep.entries,
        unpacked_bytes: rep.unpacked_bytes,
        checksums: rep.checksums,
        problems: rep
            .problems
            .iter()
            .map(|p| ArchiveProblem {
                kind: p.kind.into(),
                severity: p.severity.into(),
                path: p.path.clone(),
                text: p.text.clone(),
            })
            .collect(),
        ms,
    }
}

/// The Russian line of a finished check (the task's final detail).
pub(crate) fn result_text(rep: &CheckReport) -> String {
    if rep.ok() {
        let sums = if rep.checksums > 0 {
            format!(", контрольные суммы сходятся ({})", rep.checksums)
        } else {
            String::new()
        };
        format!(
            "Архив цел: {} без ошибок{sums}.",
            crate::ru::count(rep.read_ok as usize, ["файл распакован", "файла распакованы", "файлов распакованы"])
        )
    } else {
        format!("Найдено ошибок: {}, предупреждений: {}.", rep.errors, rep.warnings)
    }
}

impl Core {
    /// `checkArchive`: one archive (its id) or every BSA of the list (`"all"`); resolves when
    /// done. A cancelled run returns the archives finished before the stop (none: an error).
    pub fn check_archive(&self, archive_id: &str) -> AppResult<Vec<ArchiveCheck>> {
        let st = self.archives_state()?;
        let all = archive_id == "all";
        let targets: Vec<usize> = if all {
            (0..st.rows.len()).filter(|&n| st.rows[n].format == ArchiveFormat::Bsa).collect()
        } else {
            let (s2, n) = self.resolve_archive(archive_id)?;
            if s2.generation != st.generation {
                return Err(super::stale_list());
            }
            if st.rows[n].format == ArchiveFormat::Ba2 {
                return Err(AppError::new("Это архив Fallout 4/Starfield (BA2) — DXMod его не проверяет."));
            }
            vec![n]
        };
        let _busy = self.archives_begin("check")?;
        let title = if all {
            format!("Проверка архивов ({})", targets.len())
        } else {
            format!("Проверка «{}»", st.rows[targets[0]].name)
        };
        let task = self
            .events
            .task_with_outcome(TASK_CHECK, &title, TaskOutcome::Failed)
            .cancelled_by(&self.archives.cancel);
        let total: u64 = targets.iter().map(|&n| st.items[n].len).sum::<u64>().max(1);
        let done = AtomicU64::new(0);
        let finished = std::sync::atomic::AtomicUsize::new(0);
        let cancel = &self.archives.cancel;
        let results: Vec<(usize, CheckReport, u64, u64, i64)> = targets
            .par_iter()
            .map(|&n| {
                let item = &st.items[n];
                let (len, mtime) = std::fs::metadata(&item.path)
                    .map(|m| (m.len(), mtime_ms(&m)))
                    .unwrap_or((item.len, item.mtime_ms));
                let last = Cell::new(0u64);
                let shown = Cell::new(Instant::now());
                let t0 = Instant::now();
                let rep = check(&item.path, cancel, &|d, _| {
                    let prev = last.replace(d);
                    let all_done = done.fetch_add(d.saturating_sub(prev), Ordering::Relaxed) + d.saturating_sub(prev);
                    if shown.get().elapsed().as_millis() >= 250 {
                        shown.set(Instant::now());
                        task.progress(
                            Some(all_done as f64 / total as f64),
                            Some(format!(
                                "Проверено {} из {} · {}",
                                finished.load(Ordering::Relaxed),
                                crate::ru::count(targets.len(), ["архива", "архивов", "архивов"]),
                                item.name
                            )),
                        );
                    }
                });
                finished.fetch_add(1, Ordering::Relaxed);
                (n, rep, t0.elapsed().as_millis() as u64, len, mtime)
            })
            .collect();
        let cancelled = cancel.load(Ordering::SeqCst);
        let checked_at = now_iso();
        let mut out = Vec::new();
        let mut errors = 0u64;
        {
            let mut guard = lock(&self.archives.checks);
            let cache = guard.get_or_insert_with(|| CheckCache::load(&self.paths.data_dir));
            for (n, rep, ms, len, mtime) in &results {
                if rep.cancelled {
                    continue;
                }
                let item = &st.items[*n];
                cache.entries.insert(
                    key(&item.path),
                    Cached {
                        len: *len,
                        mtime_ms: *mtime,
                        checked_at: checked_at.clone(),
                        ok: rep.ok(),
                        errors: rep.errors,
                        warnings: rep.warnings,
                    },
                );
                errors += rep.errors;
                self.log(&format!(
                    "archives: check {}: {} entries, {} errors, {} warnings, {} checksums, {ms} ms",
                    item.path.display(),
                    rep.entries,
                    rep.errors,
                    rep.warnings,
                    rep.checksums
                ));
                out.push(to_api(&st.rows[*n].id, rep, &checked_at, *ms));
            }
            if !out.is_empty()
                && let Err(e) = cache.save(&self.paths.data_dir)
            {
                self.log(&format!("archives: check results not saved: {e}"));
            }
        }
        // The list shows the new badges (same generation).
        self.archives_refresh_checks(&st);
        if cancelled {
            task.set_final_detail(Some(format!("Проверка остановлена: проверено {} из {}.", out.len(), targets.len())));
            if out.is_empty() {
                return Err(AppError::new("Проверка остановлена."));
            }
            return Ok(out);
        }
        task.set_final_detail(Some(match (all, results.first()) {
            (false, Some((_, rep, ..))) => result_text(rep),
            _ if errors == 0 => format!("Проверено архивов: {} — все целы.", out.len()),
            _ => format!("Проверено архивов: {}; ошибок: {errors}.", out.len()),
        }));
        task.set_outcome(Some(TaskOutcome::Done));
        Ok(out)
    }

    /// Puts the cached check badges into the list (same generation) and announces it.
    fn archives_refresh_checks(&self, st: &Arc<ListState>) {
        let rows: Vec<ArchiveRow> = {
            let mut guard = lock(&self.archives.checks);
            let cache = guard.get_or_insert_with(|| CheckCache::load(&self.paths.data_dir));
            st.rows
                .iter()
                .zip(&st.items)
                .map(|(r, i)| {
                    let mut r = r.clone();
                    if r.format == ArchiveFormat::Bsa {
                        r.check = cache.summary(&i.path, i.len, i.mtime_ms);
                    }
                    r
                })
                .collect()
        };
        let next = Arc::new(ListState {
            generation: st.generation,
            session: st.session,
            index_generation: st.index_generation,
            profile: st.profile.clone(),
            rows,
            items: st.items.clone(),
            missing_in_ini: st.missing_in_ini.clone(),
            tree: st.tree.clone(),
        });
        let published = {
            let mut cur = lock(&self.archives.list);
            match cur.as_ref() {
                Some(c) if c.generation == st.generation && c.session == st.session => {
                    *cur = Some(next.clone());
                    true
                }
                _ => false,
            }
        };
        if published {
            self.events.emit(EV_ARCHIVES, serde_json::to_value(next.api()).unwrap_or_default());
        }
    }
}
