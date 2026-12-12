//! «Безопасное обновление», part 3 «откат пачки» (`getUpdateBatch`, `InstallResult.updateBatch`;
//! contract block `UpdateBatch`).
//!
//! - **Open**: right before the first install that REPLACES a mod in a profile (mode «replace», the
//!   folder exists) while that profile has no open batch, a «Машина времени» snapshot is marked
//!   with the label «Перед обновлениями · ДД.ММ ЧЧ:ММ» (a labelled snapshot is pinned: pruning
//!   never drops it). The batch is written only once the install has put the new folder in
//!   place; an install that fails or is cancelled before that writes no batch and unpins that
//!   snapshot again (it stays an ordinary snapshot of the timeline), as does a batch whose file
//!   could not be written.
//! - **Join**: a later replace in the same profile adds its mod (once, oldest first).
//! - **Closed** when 12 hours passed since its last update (seen on read and at the next replace,
//!   which then opens a new batch and unpins the closed one's snapshot: the event stays in the
//!   timeline as an ordinary «Снимок вручную», its label goes with the pin), and when the build is
//!   restored to the batch's snapshot (that snapshot stays pinned). Another profile's batch is kept
//!   but never returned for the active one.
//! - **Kept** in `<instance>\dxmod\update-batch.json`, one record per profile, replaced
//!   crash-safely (temp file, write-through rename). Readers never write.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use doryx_core::text::eq_fold;
use serde::{Deserialize, Serialize};

use crate::error::AppResult;
use crate::recovery::instance_data_dir;
use crate::state::{Core, lock};

/// The file inside `<instance>\dxmod`.
pub const FILE: &str = "update-batch.json";
pub const FORMAT: &str = "dxmod-update-batch";
/// A batch closes this long after its last update.
pub const IDLE: Duration = Duration::from_secs(12 * 3600);
/// The snapshot label before its time.
pub const LABEL: &str = "Перед обновлениями";

/// `UpdateBatch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateBatch {
    pub snapshot_id: String,
    /// ISO, when that snapshot was made.
    pub since: String,
    pub profile: String,
    /// Mods replaced in this batch, oldest first, each once.
    pub mods: Vec<String>,
}

/// One profile's batch in the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BatchRecord {
    #[serde(flatten)]
    pub batch: UpdateBatch,
    /// ISO, the last update of the batch.
    pub last: String,
    /// The timeline event of the snapshot (pinned).
    #[serde(default)]
    pub event_id: String,
}

/// `update-batch.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BatchFile {
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub batches: Vec<BatchRecord>,
}

/// Writers of this process.
static WRITE: Mutex<()> = Mutex::new(());

pub(crate) fn path(dxmod: &Path) -> PathBuf {
    dxmod.join(FILE)
}

/// The batches; a missing or unreadable file has none.
pub(crate) fn load(dxmod: &Path) -> BatchFile {
    std::fs::read(path(dxmod))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

fn save(dxmod: &Path, mut file: BatchFile) -> io::Result<()> {
    file.format = FORMAT.into();
    file.version = 1;
    std::fs::create_dir_all(dxmod)?;
    let data = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
    crate::timeline::store::write_durable(&path(dxmod), &data)
}

fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// The record's last update was [`IDLE`] ago or more (an unreadable time counts as old).
fn expired(r: &BatchRecord, now: chrono::DateTime<chrono::Local>) -> bool {
    chrono::DateTime::parse_from_rfc3339(&r.last)
        .map(|t| now.signed_duration_since(t).to_std().is_ok_and(|d| d >= IDLE))
        .unwrap_or(true)
}

/// The open batch of `profile`.
fn open_of<'a>(file: &'a BatchFile, profile: &str, now: chrono::DateTime<chrono::Local>) -> Option<&'a BatchRecord> {
    file.batches.iter().find(|r| eq_fold(&r.batch.profile, profile) && !expired(r, now))
}

/// The snapshot label: «Перед обновлениями · 30.11 14:05».
pub(crate) fn label_now() -> String {
    format!("{LABEL} · {}", chrono::Local::now().format("%d.%m %H:%M"))
}

/// A batch an install is about to open or join ([`Core::update_batch_prepare`]). Dropped
/// without a written [`Core::update_batch_commit`] (the install failed before its folder was in
/// place, or the file could not be written), it unpins the snapshot it marked.
pub(crate) struct PendingBatch<'a> {
    core: &'a Core,
    dxmod: PathBuf,
    profile: String,
    /// A new batch and the event of its snapshot; `None` = join the open one.
    new: Option<(UpdateBatch, String)>,
    done: bool,
}

impl Drop for PendingBatch<'_> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        if let Some((b, event)) = &self.new {
            match self.core.pin_snapshot(event, false, None) {
                Ok(_) => self.core.log(&format!("update batch: no batch recorded, snapshot {} unpinned", b.snapshot_id)),
                Err(e) => self.core.log(&format!("update batch: snapshot {} not unpinned: {}", b.snapshot_id, e.0)),
            }
        }
    }
}

impl Core {
    /// `getUpdateBatch`: the open batch of the active profile (read-only).
    pub fn get_update_batch(&self) -> AppResult<Option<UpdateBatch>> {
        self.wait_ready();
        let (dxmod, profile) = self.with_session(|s| Ok((instance_data_dir(&s.instance), s.profile.name.clone())))?;
        Ok(open_of(&load(&dxmod), &profile, chrono::Local::now()).map(|r| r.batch.clone()))
    }

    /// Before an install that replaces a mod of the active profile writes anything: joins the
    /// profile's open batch, or marks the pinned snapshot of a new one. `None` when the snapshot
    /// could not be made (the install goes on without a batch).
    pub(crate) fn update_batch_prepare(&self) -> Option<PendingBatch<'_>> {
        let (dxmod, profile) = self
            .with_session(|s| Ok((instance_data_dir(&s.instance), s.profile.name.clone())))
            .ok()?;
        if open_of(&load(&dxmod), &profile, chrono::Local::now()).is_some() {
            return Some(PendingBatch { core: self, dxmod, profile, new: None, done: false });
        }
        let ev = match self.mark_snapshot(&label_now()) {
            Ok(ev) => ev,
            Err(e) => {
                self.log(&format!("update batch: no snapshot before the update: {}", e.0));
                return None;
            }
        };
        let Some(snapshot_id) = ev.snapshot_id.clone() else {
            self.log("update batch: the snapshot event has no snapshot");
            let _ = self.pin_snapshot(&ev.id, false, None);
            return None;
        };
        let batch = UpdateBatch { snapshot_id, since: ev.at.clone(), profile: profile.clone(), mods: Vec::new() };
        Some(PendingBatch { core: self, dxmod, profile, new: Some((batch, ev.id)), done: false })
    }

    /// The replace of `mod_name` is in place: the batch is written (a new one, or `mod_name`
    /// added to the open one) and returned. `None` when it could not be written (logged; the
    /// snapshot a new batch marked is unpinned again, see [`PendingBatch`]).
    pub(crate) fn update_batch_commit(&self, mut pending: PendingBatch<'_>, mod_name: &str) -> Option<UpdateBatch> {
        let g = lock(&WRITE);
        let mut file = load(&pending.dxmod);
        let now = chrono::Local::now();
        // The snapshots of the batches a new one replaces (closed: 12 hours idle).
        let mut unpin: Vec<String> = Vec::new();
        // A new batch stays in `pending` until it is written: dropped unwritten, its snapshot is
        // unpinned.
        let batch = match pending.new.clone() {
            Some((mut batch, event_id)) => {
                batch.mods.push(mod_name.to_string());
                // A new batch replaces the profile's closed one.
                unpin.extend(
                    file.batches
                        .iter()
                        .filter(|r| eq_fold(&r.batch.profile, &pending.profile) && !r.event_id.is_empty())
                        .map(|r| r.event_id.clone()),
                );
                file.batches.retain(|r| !eq_fold(&r.batch.profile, &pending.profile));
                file.batches.push(BatchRecord { batch: batch.clone(), last: now_iso(), event_id });
                batch
            }
            None => {
                let Some(r) = file
                    .batches
                    .iter_mut()
                    .find(|r| eq_fold(&r.batch.profile, &pending.profile) && !expired(r, now))
                else {
                    self.log("update batch: the open batch is gone; this update joins none");
                    return None;
                };
                if !r.batch.mods.iter().any(|m| eq_fold(m, mod_name)) {
                    r.batch.mods.push(mod_name.to_string());
                }
                r.last = now_iso();
                r.batch.clone()
            }
        };
        let saved = save(&pending.dxmod, file);
        drop(g);
        match saved {
            Ok(()) => {
                pending.done = true;
                // A closed batch's snapshot is an ordinary one again: the event stays in the
                // timeline (kept like any other: all of the last 30 days, then thinned), its pin
                // and with it its label «Перед обновлениями · …» go (a label belongs to a pinned
                // snapshot). One closed by a restore to it was removed already and stays pinned.
                for ev in unpin {
                    if let Err(e) = self.pin_snapshot(&ev, false, None) {
                        self.log(&format!("update batch: the closed batch's snapshot {ev} not unpinned: {}", e.0));
                    }
                }
                Some(batch)
            }
            Err(e) => {
                self.log(&format!("update batch: {} not written: {e}", FILE));
                None
            }
        }
    }

    /// The build was restored to snapshot `snapshot_id`: a batch made before it is closed.
    pub(crate) fn update_batch_restored(&self, snapshot_id: &str) {
        let Ok(dxmod) = self.with_session(|s| Ok(instance_data_dir(&s.instance))) else { return };
        let _g = lock(&WRITE);
        let mut file = load(&dxmod);
        let before = file.batches.len();
        file.batches.retain(|r| r.batch.snapshot_id != snapshot_id);
        if file.batches.len() != before
            && let Err(e) = save(&dxmod, file)
        {
            self.log(&format!("update batch: {FILE} not written after a restore: {e}"));
        }
    }
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    fn rec(profile: &str, last: chrono::DateTime<chrono::Local>) -> BatchRecord {
        BatchRecord {
            batch: UpdateBatch { snapshot_id: "a".repeat(64), since: last.to_rfc3339(), profile: profile.into(), mods: vec!["M".into()] },
            last: last.to_rfc3339(),
            event_id: "e".into(),
        }
    }

    #[test]
    fn a_batch_is_open_for_its_profile_until_twelve_hours_after_its_last_update() {
        let now = chrono::Local::now();
        let file = BatchFile {
            batches: vec![rec("Default", now - chrono::Duration::hours(11)), rec("Old", now - chrono::Duration::hours(13))],
            ..BatchFile::default()
        };
        assert!(open_of(&file, "default", now).is_some());
        assert!(open_of(&file, "Old", now).is_none());
        assert!(open_of(&file, "Other", now).is_none());
        let mut bad = rec("Bad", now);
        bad.last = "вчера".into();
        assert!(expired(&bad, now));
        let json = serde_json::to_value(&file.batches[0].batch).unwrap();
        let mut keys: Vec<String> = json.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["mods", "profile", "since", "snapshotId"]);
        assert!(label_now().starts_with("Перед обновлениями · "));
    }
}
