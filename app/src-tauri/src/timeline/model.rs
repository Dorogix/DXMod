//! Records of the timeline's event log (`events.jsonl`, one JSON object per line).
//!
//! The log is append-only: a new event is an `ev` line; a later change of an event (the end of a
//! game session, a pin) is a `game` / `pin` line naming the event. [`fold`] replays the lines into
//! the current events. Retention rewrites the whole file (temp file + rename) with the folded
//! events only.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::api::{GameOutcome, PulseBadge, TimelineEvent, TimelineEventKind, TimelineGame};

/// A game session of an event of kind `game`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameRec {
    /// Executable title.
    pub exe: String,
    /// Unix ms of the start.
    pub started_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    pub outcome: GameOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crash_log: Option<String>,
    /// Exit code of the game itself (`SkyrimSE.exe`, not its loader), when read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// `SkyrimSE.exe` ran (`false`: only its loader did); unknown for older or stale sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_seen: Option<bool>,
    /// The snapshot that was current at the launch. The contract's `snapshotId` is `null` for
    /// game events; this link keeps that snapshot alive (retention) and equals the `snapshotId`
    /// of the nearest older event, which is how the UI finds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_snapshot: Option<String>,
    /// Crash Logger's folder, to settle a session whose end DXMod did not see.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crash_dir: Option<String>,
    /// A session of «Охотник на виновника вылета» (its step), recorded under the test profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hunt_step: Option<u32>,
    /// A «Примерочная» run (the try-on id and title), recorded under the try-on profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub try_on: Option<crate::tryon::model::TryOnTag>,
    /// The game did not start because of Steam (an `unknown` session with its own title).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_fail: Option<SteamFail>,
    /// «Пульс Papyrus» of the session (set when its summary is written).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pulse: Option<PulseBadge>,
}

/// Why a game did not start because of Steam (see `timeline::steam_fail`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SteamFail {
    /// The game opened Steam itself and closed; DXMod had not checked Steam before the launch
    /// (no `steam_api64.dll` / `steam_api.dll` in the game folder, so it does not open Steam).
    NotChecked,
    /// The game opened Steam itself and closed, although Steam was running (or DXMod had just
    /// opened it): Steam was not ready yet.
    NotReady,
    /// The game closed with Steam's restart code right after DXMod opened Steam.
    JustOpened,
}

/// One event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventRec {
    pub id: String,
    /// Unix ms (order, retention).
    pub ms: i64,
    /// Local ISO time for the UI.
    pub at: String,
    pub kind: TimelineEventKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// MO2 profile the event belongs to (the timeline shows the active profile's events).
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<GameRec>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// `backup:<folder>` for an event imported from an old profile backup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// «Автоперегенерация»: the rebuild this event records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regen: Option<crate::regen::model::TimelineRegen>,
    /// Вкладка «INI» (kind `ini`): the files the event changed, with their bytes before and
    /// after as blobs of the store (live refs for GC; older logs have none).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_edits: Vec<FileEditRec>,
}

/// One file an `ini` event changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEditRec {
    /// Full path.
    pub path: String,
    /// Russian, «SSEDisplayTweaks.ini мода «SSE Display Tweaks»».
    pub label: String,
    /// `profile` | `my-games` | `mod` | `overwrite` (profile INIs are also in the snapshot and
    /// are not listed in the contract's `fileEdits`).
    pub scope: String,
    /// Blob reference of the bytes before.
    pub before: String,
    /// Blob reference of the bytes written.
    pub after: String,
    /// SHA-256 (hex) of the bytes written: «Вернуть» applies while the file still has them.
    pub after_sha256: String,
}

impl FileEditRec {
    /// The file still holds what this edit wrote.
    pub fn still_written(&self) -> bool {
        std::fs::metadata(&self.path)
            .ok()
            .filter(|m| m.len() <= doryx_insight::ini::MAX_EDIT as u64)
            .and_then(|_| std::fs::read(&self.path).ok())
            .is_some_and(|d| crate::ini::sha256_hex(&d) == self.after_sha256)
    }
}

impl EventRec {
    /// The contract shape.
    pub fn to_api(&self) -> TimelineEvent {
        TimelineEvent {
            id: self.id.clone(),
            at: self.at.clone(),
            kind: self.kind,
            title: self.title.clone(),
            detail: self.detail.clone(),
            snapshot_id: match self.kind {
                TimelineEventKind::Game => None,
                _ => self.snapshot.clone(),
            },
            game: self.game.as_ref().map(|g| TimelineGame {
                exe: g.exe.clone(),
                duration_ms: g.duration_ms,
                outcome: g.outcome,
                crash_log: g.crash_log.clone(),
                pulse: g.pulse.clone(),
                try_on: g.try_on.as_ref().map(|t| t.title.clone()),
            }),
            pinned: self.pinned,
            label: self.label.clone(),
            regen: self.regen.clone(),
            file_edits: self
                .file_edits
                .iter()
                .filter(|f| f.scope != "profile")
                .map(|f| crate::api::TimelineFileEdit {
                    path: f.path.clone(),
                    label: f.label.clone(),
                    undoable: f.still_written(),
                })
                .collect(),
        }
    }
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum LogRecord {
    /// A new event.
    #[serde(rename = "ev")]
    Event(EventRec),
    /// A game session changed (ended, crash found later).
    #[serde(rename = "game")]
    Game {
        id: String,
        title: String,
        #[serde(default)]
        detail: Option<String>,
        game: GameRec,
    },
    /// Pinned / unpinned, with its label.
    #[serde(rename = "pin")]
    Pin {
        id: String,
        pinned: bool,
        #[serde(default)]
        label: Option<String>,
    },
}

/// Replays the log lines into events, in log order. Updates of unknown events are ignored.
pub fn fold(records: Vec<LogRecord>) -> Vec<EventRec> {
    let mut events: Vec<EventRec> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for r in records {
        match r {
            LogRecord::Event(e) => match at.get(&e.id) {
                Some(&i) => events[i] = e,
                None => {
                    at.insert(e.id.clone(), events.len());
                    events.push(e);
                }
            },
            LogRecord::Game {
                id,
                title,
                detail,
                game,
            } => {
                if let Some(&i) = at.get(&id) {
                    let e = &mut events[i];
                    e.title = title;
                    e.detail = detail;
                    e.game = Some(game);
                }
            }
            LogRecord::Pin { id, pinned, label } => {
                if let Some(&i) = at.get(&id) {
                    events[i].pinned = pinned;
                    events[i].label = label;
                }
            }
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str, ms: i64) -> EventRec {
        EventRec {
            id: id.into(),
            ms,
            at: "2026-11-15T10:00:00+02:00".into(),
            kind: TimelineEventKind::Game,
            title: "Игра запущена".into(),
            detail: None,
            profile: "Default".into(),
            snapshot: Some("ab".repeat(16)),
            game: Some(GameRec {
                exe: "SKSE".into(),
                started_ms: ms,
                duration_ms: None,
                outcome: GameOutcome::Running,
                crash_log: None,
                exit_code: None,
                game_seen: None,
                launch_snapshot: Some("ab".repeat(16)),
                crash_dir: None,
                hunt_step: None,
                try_on: None,
                steam_fail: None,
                pulse: None,
            }),
            pinned: false,
            label: None,
            source: None,
            regen: None,
            file_edits: Vec::new(),
        }
    }

    #[test]
    fn records_round_trip_and_fold() {
        let e = ev("a", 1);
        let line = serde_json::to_string(&LogRecord::Event(e.clone())).unwrap();
        assert!(line.starts_with(r#"{"t":"ev","id":"a""#), "{line}");
        assert!(!line.contains("pinned"), "false is left out: {line}");
        let back: LogRecord = serde_json::from_str(&line).unwrap();
        assert_eq!(back, LogRecord::Event(e.clone()));

        // A Steam failure round-trips; older lines without the field read as `None`.
        let mut steam = e.game.clone().unwrap();
        steam.steam_fail = Some(SteamFail::NotChecked);
        let line = serde_json::to_string(&steam).unwrap();
        assert!(line.contains(r#""steamFail":"notChecked""#), "{line}");
        assert_eq!(serde_json::from_str::<GameRec>(&line).unwrap(), steam);
        let old = serde_json::to_string(&e.game.clone().unwrap()).unwrap();
        assert!(!old.contains("steamFail"), "{old}");
        assert_eq!(
            serde_json::from_str::<GameRec>(&old).unwrap().steam_fail,
            None
        );

        let mut done = e.game.clone().unwrap();
        done.outcome = GameOutcome::Crash;
        done.duration_ms = Some(60_000);
        let folded = fold(vec![
            LogRecord::Event(e.clone()),
            LogRecord::Event(ev("b", 2)),
            LogRecord::Game {
                id: "a".into(),
                title: "Игра: вылет через 1 мин".into(),
                detail: None,
                game: done.clone(),
            },
            LogRecord::Pin {
                id: "b".into(),
                pinned: true,
                label: Some("Рабочая сборка".into()),
            },
            LogRecord::Pin {
                id: "zzz".into(),
                pinned: true,
                label: None,
            },
        ]);
        assert_eq!(folded.len(), 2);
        assert_eq!(folded[0].game.as_ref().unwrap(), &done);
        assert_eq!(folded[0].title, "Игра: вылет через 1 мин");
        assert!(folded[1].pinned);
        assert_eq!(folded[1].label.as_deref(), Some("Рабочая сборка"));

        // The contract: game events carry no snapshotId; camelCase names.
        let api = serde_json::to_value(folded[0].to_api()).unwrap();
        assert_eq!(api["snapshotId"], serde_json::Value::Null);
        assert_eq!(api["kind"], "game");
        assert_eq!(api["game"]["outcome"], "crash");
        assert_eq!(api["game"]["durationMs"], 60_000);
        assert_eq!(api["game"]["crashLog"], serde_json::Value::Null);
        let kinds =
            serde_json::to_value([TimelineEventKind::PreflightFix, TimelineEventKind::External])
                .unwrap();
        assert_eq!(kinds, serde_json::json!(["preflight-fix", "external"]));
    }
}
