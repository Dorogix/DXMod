//! Applying a [`MappingPlan`] to the VFS (MO2 `UsvfsConnector::updateMapping`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::plan::{Mapping, MappingPlan};
use crate::vfs::Vfs;
use crate::wide::is_within;

/// Progress report passed to the callback.
#[derive(Clone, Copy, Debug)]
pub struct ApplyProgress<'a> {
    pub done: usize,
    pub total: usize,
    pub current: &'a Mapping,
}

/// A mapping usvfs rejected. MO2 ignores these; DXMod reports them.
#[derive(Debug)]
pub struct ApplyFailure {
    pub index: usize,
    pub mapping: Mapping,
    pub error: String,
}

/// Result of applying a plan.
#[derive(Debug, Default)]
pub struct ApplyStats {
    pub dirs: usize,
    pub files: usize,
    pub elapsed: Duration,
    /// Real folders created because a link destination's parent was missing.
    pub created_dirs: Vec<PathBuf>,
    pub failures: Vec<ApplyFailure>,
}

impl Vfs {
    /// Clears the mappings and links every entry in order, on the calling thread.
    ///
    /// Refuses while hooked processes are alive. Before each link the destination's parent is
    /// created physically if it is missing and not covered by an earlier directory mapping
    /// (MO2 creates `%LOCALAPPDATA%\<game>` and `My Games\<game>` the same way). On cancel the
    /// mappings are cleared again and [`Error::Cancelled`] is returned.
    pub fn apply_plan(
        &self,
        plan: &MappingPlan,
        progress: &mut dyn FnMut(ApplyProgress<'_>),
        cancel: &AtomicBool,
    ) -> Result<ApplyStats> {
        let start = Instant::now();
        self.clear_mappings()?;
        let mut stats = ApplyStats::default();
        let total = plan.entries.len();
        let mut dir_dests: Vec<&Path> = Vec::new();
        for (i, m) in plan.entries.iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                self.clear_mappings()?;
                return Err(Error::Cancelled);
            }
            progress(ApplyProgress {
                done: i,
                total,
                current: m,
            });
            if let Some(parent) = m.destination.parent()
                && !parent.exists()
                && !dir_dests.iter().any(|d| is_within(parent, d))
            {
                match std::fs::create_dir_all(parent) {
                    Ok(()) => stats.created_dirs.push(parent.to_path_buf()),
                    Err(e) => {
                        stats.failures.push(ApplyFailure {
                            index: i,
                            mapping: m.clone(),
                            error: e.to_string(),
                        });
                        continue;
                    }
                }
            }
            let r = if m.is_dir {
                stats.dirs += 1;
                dir_dests.push(&m.destination);
                self.link_directory(
                    &m.source,
                    &m.destination,
                    Vfs::directory_flags(m.create_target),
                )
            } else {
                stats.files += 1;
                // MO2 passes 0 for files; create-target has no meaning for a single file.
                self.link_file(&m.source, &m.destination, 0)
            };
            if let Err(e) = r {
                stats.failures.push(ApplyFailure {
                    index: i,
                    mapping: m.clone(),
                    error: e.to_string(),
                });
            }
        }
        if let Some(last) = plan.entries.last() {
            progress(ApplyProgress {
                done: total,
                total,
                current: last,
            });
        }
        stats.elapsed = start.elapsed();
        Ok(stats)
    }

    /// Runs [`Vfs::apply_plan`] on a worker thread so the UI stays responsive.
    pub fn apply_plan_async(
        self: &Arc<Self>,
        plan: MappingPlan,
        on_progress: impl Fn(usize, usize) + Send + 'static,
    ) -> ApplyTask {
        let cancel = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicUsize::new(0));
        let total = plan.entries.len();
        let (vfs, cancel2, done2) = (self.clone(), cancel.clone(), done.clone());
        let thread = std::thread::Builder::new()
            .name("vfs-apply".into())
            .spawn(move || {
                let mut cb = |p: ApplyProgress<'_>| {
                    done2.store(p.done, Ordering::Relaxed);
                    on_progress(p.done, p.total);
                };
                vfs.apply_plan(&plan, &mut cb, &cancel2)
            })
            .expect("spawn vfs-apply thread");
        ApplyTask {
            thread: Some(thread),
            cancel,
            done,
            total,
        }
    }
}

/// Handle of a background [`Vfs::apply_plan_async`] run.
#[derive(Debug)]
pub struct ApplyTask {
    thread: Option<JoinHandle<Result<ApplyStats>>>,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicUsize>,
    total: usize,
}

impl ApplyTask {
    /// Requests cancellation; the worker clears the mappings and returns [`Error::Cancelled`].
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// `(done, total)` mappings.
    pub fn progress(&self) -> (usize, usize) {
        (self.done.load(Ordering::Relaxed), self.total)
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Waits for the worker and returns its result.
    pub fn join(mut self) -> Result<ApplyStats> {
        match self.thread.take().map(JoinHandle::join) {
            Some(Ok(r)) => r,
            _ => Err(Error::WorkerPanicked),
        }
    }
}
