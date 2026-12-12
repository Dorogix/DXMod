//! Which events (and so snapshots) the timeline keeps:
//!
//! - everything from the last [`KEEP_ALL_DAYS`] days;
//! - older, up to [`DAILY_DAYS`]: the newest event of each local day (per profile);
//! - older still: the newest event of each ISO week (per profile);
//! - always: pinned events, game sessions, the newest event of each profile (the reference for
//!   noticing changes made outside DXMod) and every event whose snapshot any game session was
//!   launched with — `ok`, `crash`, and also `unknown` (every session a power cut interrupted
//!   is `unknown`) — so «the last working build» stays restorable and the rule "the snapshot at
//!   a launch = the nearest older event's" keeps holding;
//! - always: the INI tab's edits (`fileEdits`): the before / after copies of a mod INI exist only
//!   there, and «Вернуть» needs them.
//!
//! Objects are removed only when no kept snapshot or kept INI copy uses them
//! ([`super::store::Store::gc_keeping`]).

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Local, TimeZone};

use super::model::EventRec;
use crate::api::TimelineEventKind;

pub const KEEP_ALL_DAYS: i64 = 30;
pub const DAILY_DAYS: i64 = 90;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// The snapshots that must stay: the launch snapshot of every game session (`ok`, `crash`,
/// `unknown`, still `running`).
pub fn protected_snapshots(events: &[EventRec]) -> HashSet<String> {
    events
        .iter()
        .filter_map(|e| e.game.as_ref())
        .filter_map(|g| g.launch_snapshot.clone())
        .collect()
}

/// Ids of the events to drop at `now_ms`.
pub fn to_drop(events: &[EventRec], now_ms: i64) -> HashSet<String> {
    let protected = protected_snapshots(events);
    let mut newest_of_profile: HashMap<&str, (i64, &str)> = HashMap::new();
    for e in events
        .iter()
        .filter(|e| e.snapshot.is_some() && e.kind != TimelineEventKind::Game)
    {
        let slot = newest_of_profile.entry(&e.profile).or_insert((e.ms, &e.id));
        if e.ms >= slot.0 {
            *slot = (e.ms, &e.id);
        }
    }
    let keep_always = |e: &EventRec| {
        e.pinned
            || e.kind == TimelineEventKind::Game
            || !e.file_edits.is_empty()
            || e.snapshot.is_none()
            || e.snapshot.as_ref().is_some_and(|s| protected.contains(s))
            || newest_of_profile
                .get(e.profile.as_str())
                .is_some_and(|(_, id)| *id == e.id)
    };
    // Bucket (profile, year, day or week, daily?) → the newest event in it.
    type Bucket = (String, i32, u32, bool);
    let mut buckets: HashMap<Bucket, (i64, String)> = HashMap::new();
    let mut thinned: Vec<(&EventRec, Bucket)> = Vec::new();
    for e in events {
        let age = now_ms - e.ms;
        if age < KEEP_ALL_DAYS * DAY_MS || keep_always(e) {
            continue;
        }
        let Some(t) = Local.timestamp_millis_opt(e.ms).single() else {
            continue;
        };
        let key = if age < DAILY_DAYS * DAY_MS {
            (e.profile.clone(), t.year(), t.ordinal(), true)
        } else {
            let w = t.iso_week();
            (e.profile.clone(), w.year(), w.week(), false)
        };
        let slot = buckets.entry(key.clone()).or_insert((e.ms, e.id.clone()));
        if e.ms >= slot.0 {
            *slot = (e.ms, e.id.clone());
        }
        thinned.push((e, key));
    }
    thinned
        .into_iter()
        .filter(|(e, key)| buckets.get(key).is_some_and(|(_, id)| *id != e.id))
        .map(|(e, _)| e.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::GameOutcome;
    use crate::timeline::model::GameRec;

    fn ev(id: &str, ms: i64, snap: &str) -> EventRec {
        EventRec {
            id: id.into(),
            ms,
            at: String::new(),
            kind: TimelineEventKind::Enable,
            title: String::new(),
            detail: None,
            profile: "Default".into(),
            snapshot: Some(snap.into()),
            game: None,
            pinned: false,
            label: None,
            source: None,
            regen: None,
            file_edits: Vec::new(),
        }
    }

    #[test]
    fn thinning_by_age() {
        let now = Local
            .with_ymd_and_hms(2026, 11, 15, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        let h = 60 * 60 * 1000;
        let mut events = Vec::new();
        // Recent: 10 events within the last day, all kept.
        for i in 0..10 {
            events.push(ev(&format!("recent{i}"), now - i * h, &format!("r{i}")));
        }
        // 40 days ago: 5 events on one day → 1 kept (the newest of the day).
        let day40 = Local
            .with_ymd_and_hms(2026, 10, 6, 9, 0, 0)
            .unwrap()
            .timestamp_millis();
        for i in 0..5 {
            events.push(ev(&format!("d40-{i}"), day40 + i * h, &format!("a{i}")));
        }
        // 120 days ago: 7 events spread over one ISO week (Mon 2026-07-13 .. Sun 07-19).
        let week = Local
            .with_ymd_and_hms(2026, 7, 13, 10, 0, 0)
            .unwrap()
            .timestamp_millis();
        for i in 0..7 {
            events.push(ev(&format!("w-{i}"), week + i * 24 * h, &format!("w{i}")));
        }
        // Old but pinned, and old but launched by an ok game: kept.
        let mut pinned = ev("pinned", week - 30 * 24 * h, "p");
        pinned.pinned = true;
        events.push(pinned);
        events.push(ev("launched", week + 2 * 24 * h + 1, "launch-snap"));
        let mut game = ev("game", week + 2 * 24 * h + 2, "x");
        game.kind = TimelineEventKind::Game;
        game.snapshot = None;
        game.game = Some(GameRec {
            exe: "SKSE".into(),
            started_ms: week,
            duration_ms: Some(1),
            outcome: GameOutcome::Ok,
            crash_log: None,
            exit_code: Some(0),
            game_seen: Some(true),
            launch_snapshot: Some("launch-snap".into()),
            crash_dir: None,
            hunt_step: None,
            try_on: None,
            steam_fail: None,
            pulse: None,
        });
        events.push(game);
        // Another profile's only (old) event: its newest, kept.
        let mut other = ev("other", week, "o");
        other.profile = "Second".into();
        events.push(other);

        let drop = to_drop(&events, now);
        let mut dropped: Vec<&str> = drop.iter().map(String::as_str).collect();
        dropped.sort_unstable();
        assert_eq!(
            dropped,
            [
                "d40-0", "d40-1", "d40-2", "d40-3", "w-0", "w-1", "w-2", "w-3", "w-4", "w-5"
            ]
        );
        // Every session protects its launch snapshot: a power cut leaves them `unknown`.
        for outcome in [
            GameOutcome::Crash,
            GameOutcome::Unknown,
            GameOutcome::Running,
        ] {
            let mut g2 = events.last().unwrap().clone();
            g2.game = Some(GameRec {
                outcome,
                ..events[events.len() - 2].game.clone().unwrap()
            });
            assert_eq!(protected_snapshots(&[g2]).len(), 1, "{outcome:?}");
        }
    }
}
