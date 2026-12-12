//! MO2 parity part 3, stage 1: Nexus marks and the colour of a mod.
//!
//! **Marks** (`setNexusMark`, `syncNexusMarks`) are stored as MO2 2.5 stores them, in `meta.ini`
//! `[General]`: `endorsed` (0 not endorsed, 1 endorsed, 3 «не буду одобрять»; MO2's 2 «unknown» is
//! never written) and `tracked` (0 / 1). Requests go out only on the user's click, through
//! `doryx_nexus::marks` (MO2's requests): endorse / abstain with the mod's `meta.ini` `version` as is
//! (MO2 sends its parsed `canonicalString`), track / untrack. A mod is a row's Nexus page
//! ([`crate::nexus::meta_page_id`], the id `ModRow.nexusId` shows) in its game
//! ([`doryx_nexus::marks::game_domain`] of `meta.ini` `gameName`).
//!
//! `setNexusMark` sends a request only where the mark changes, as MO2's `ModInfoRegular::endorse()` /
//! `track()`: endorse unless the row is endorsed (1), abstain only from an endorsed row, track unless
//! tracked, untrack only a tracked row (a missing key is «no», as MO2 reads it). Rows already so count
//! as `unchanged` (one per Nexus mod; nothing sent, no key needed). Selected rows of one Nexus mod
//! share one request (the version of the first row that needs it), and the answer goes to every
//! regular row of that mod (MO2's `nxmEndorsementToggled` / `nxmTrackingToggled`). «Не буду
//! одобрять» is local (no request, no key) and marks the selected rows only, as MO2's «Won't
//! endorse» (`modlistviewactions.cpp`). Separators, rows without a folder (DLC, Creation Club, files
//! in Data), copies («_backupN») and rows without a Nexus page are skipped by name. A refusal of one
//! mod (Nexus codes, a missing page…) is that mod's Russian reason and the rest go on; the key, the
//! limit or the network stop the batch: every mod not sent yet gets the reason. More than one
//! request shows the task `nexus-marks` with its progress.
//!
//! `syncNexusMarks` reads the account's two lists and writes only what they say, as MO2's
//! `nxmEndorsementsAvailable` / `nxmTrackedModsAvailable` ([`synced`]): a mod in the endorsement list
//! gets 1 for «Endorsed», 3 for «Abstained», 0 for another status — a local 3 gives way only to
//! «Endorsed» (unlike MO2, which never touches a local «Won't endorse»: Nexus is the truth once the
//! user endorsed there); a mod endorsed here (1) but no longer in the list gets 0; any other mod
//! not in the list is left alone. `tracked`: 1 in the list, 0 only where it is 1 now and the mod is
//! not in the list (a missing key is «no», as MO2 reads it, so nothing is written for it). Only
//! values that change are written, in batches (the list stays readable meanwhile).
//!
//! **Colour** (`setModColor`): `meta.ini` `color` as MO2's `QColor` for regular mods and separators
//! (the alpha of a colour MO2 set is kept); `null` removes the key (MO2's «Reset Color»). Copies and
//! rows without a folder are skipped.
//!
//! Every write is refused (Russian, before any request) while MO2, the game or a tool runs, during
//! an install and in DXMod's service profiles ([`Core::build_write_refusal`]); other keys, their
//! order, the BOM and the line ends of `meta.ini` stay ([`meta::Editor`]). Metadata only: no
//! «Машина времени» event (its snapshots hold the version, the Nexus id and the archive, none of
//! these), so nothing shows up «вне DXMod» later.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard, TryLockError};

use doryx_core::text::fold_case;
use doryx_core::{MetaIni, ModEntry, ModKind};
use doryx_nexus::marks::{self, ABSTAINED, ENDORSED};

use super::{COLOR, color_edit, meta, row_of};
use crate::api::{NexusMarkAction, NexusMarkFailure, NexusMarkResult};
use crate::error::{AppError, AppResult};
use crate::events::TaskGuard;
use crate::state::{Core, lock};

/// The task shown while `syncNexusMarks` runs, or `setNexusMark` sends more than one request.
pub const TASK_MARKS: &str = "nexus-marks";
/// Refusal of a second marks call while one runs.
pub const BUSY: &str = "Отметки Nexus уже обновляются — дождитесь окончания и повторите.";
/// Rows written per session lock.
const BATCH: usize = 200;
/// MO2's `endorsed` values.
pub const ENDORSED_NO: u8 = 0;
pub const ENDORSED_YES: u8 = 1;
pub const ENDORSED_NEVER: u8 = 3;

/// A Nexus mod: (game domain, page id).
type Key = (String, i64);

/// A row's `endorsed` / `tracked` (`None` = no key).
type Marks = (Option<u8>, Option<bool>);

/// What a row's marks should be, given its key and its current marks: `(endorsed, tracked)`,
/// `None` = leave that key alone.
type Want<'a> = dyn Fn(&Key, Option<u8>, Option<bool>) -> Marks + 'a;

/// One Nexus mod of `setNexusMark` to send (the first selected row of it that needs the request).
struct Target {
    key: Key,
    row: u32,
    name: String,
    version: String,
}

/// A selected row of `setNexusMark`.
struct Selected {
    key: Key,
    row: u32,
    name: String,
    version: String,
    folded: String,
    dir: PathBuf,
    /// The marks the session knows (used when the file cannot be read).
    known: Marks,
}

/// The new state of a Nexus mod after its request.
#[derive(Clone, Copy)]
enum Mark {
    Endorsed(u8),
    Tracked(bool),
}

/// Which rows [`Core::marks_write`] looks at.
enum Scope<'a> {
    /// Every regular row of these Nexus mods (read from the disk).
    Keys(&'a HashSet<Key>),
    /// These rows (folded folder names; read from the disk).
    Rows(&'a HashSet<String>),
    /// Every regular row with a Nexus page whose marks the session shows as not wanted.
    All,
}

/// The Nexus mod of a row the marks apply to: a regular mod with a folder and a Nexus page in a
/// game with a known domain.
fn mark_key(m: &ModEntry) -> Option<Key> {
    if m.kind != ModKind::Regular || m.is_separator || m.path.is_none() {
        return None;
    }
    let meta = m.meta.as_ref()?;
    Some((marks::game_domain(meta.game_name.as_deref())?, crate::nexus::meta_page_id(meta)?))
}

/// `endorsed` of an endorse / abstain answer (MO2's `nxmEndorsementToggled`).
fn endorsed_of(status: &str) -> u8 {
    if status.eq_ignore_ascii_case(ENDORSED) {
        ENDORSED_YES
    } else if status.eq_ignore_ascii_case(ABSTAINED) {
        ENDORSED_NEVER
    } else {
        ENDORSED_NO
    }
}

/// The current marks of `meta.ini`.
fn current(meta: Option<&MetaIni>) -> Marks {
    meta.map_or((None, None), |m| (m.endorsed.and_then(|e| e.code()), m.tracked))
}

/// Whether `want` changes `cur`.
fn differs(want: Marks, cur: Marks) -> bool {
    want.0.is_some_and(|w| Some(w) != cur.0) || want.1.is_some_and(|w| Some(w) != cur.1)
}

/// Whether `action` changes a row with the marks `cur` (MO2's `ModInfoRegular::endorse()` /
/// `track()`: a missing `tracked` is «no»).
fn needs(action: NexusMarkAction, cur: Marks) -> bool {
    match action {
        NexusMarkAction::Endorse => cur.0 != Some(ENDORSED_YES),
        NexusMarkAction::Unendorse => cur.0 == Some(ENDORSED_YES),
        NexusMarkAction::Never => cur.0 != Some(ENDORSED_NEVER),
        NexusMarkAction::Track => cur.1 != Some(true),
        NexusMarkAction::Untrack => cur.1 == Some(true),
    }
}

/// What `syncNexusMarks` writes to a row with the marks `cur` whose Nexus mod has `status` in the
/// account's endorsements (`None`: not in the list) and is (`tracked`) or is not tracked there.
pub(crate) fn synced(status: Option<&str>, tracked: bool, cur: Marks) -> Marks {
    let endorsed = match status {
        Some(s) if s.eq_ignore_ascii_case(ENDORSED) => Some(ENDORSED_YES),
        Some(_) if cur.0 == Some(ENDORSED_NEVER) => None,
        Some(s) if s.eq_ignore_ascii_case(ABSTAINED) => Some(ENDORSED_NEVER),
        Some(_) => Some(ENDORSED_NO),
        None if cur.0 == Some(ENDORSED_YES) => Some(ENDORSED_NO),
        None => None,
    };
    let tracked = if tracked {
        Some(true)
    } else {
        (cur.1 == Some(true)).then_some(false)
    };
    (endorsed, tracked)
}

/// Writes the marks `want` gives into `dir`'s `meta.ini`: the new bytes, `None` when nothing
/// changed (or the file is gone: it is never created here).
fn write_marks(dir: &Path, key: &Key, want: &Want) -> Result<Option<Vec<u8>>, String> {
    let Some(old) = meta::read(dir)? else {
        return Ok(None);
    };
    let cur = current(Some(&MetaIni::parse(&old)));
    let (e, t) = want(key, cur.0, cur.1);
    let mut ed = meta::Editor::new(Some(old));
    if let Some(v) = e.filter(|&v| Some(v) != cur.0) {
        ed.set_raw("endorsed", &v.to_string());
    }
    if let Some(v) = t.filter(|&v| Some(v) != cur.1) {
        ed.set_raw("tracked", if v { "1" } else { "0" });
    }
    let Some(new) = ed.finish() else {
        return Ok(None);
    };
    meta::write(dir, &new)?;
    Ok(Some(new))
}

/// `setNexusMark`'s summary label.
fn label(action: NexusMarkAction) -> &'static str {
    match action {
        NexusMarkAction::Endorse => "Одобрено на Nexus",
        NexusMarkAction::Unendorse => "Одобрение убрано",
        NexusMarkAction::Never => "Отмечено «не буду одобрять»",
        NexusMarkAction::Track => "Отслеживается на Nexus",
        NexusMarkAction::Untrack => "Больше не отслеживается",
    }
}

impl Core {
    /// One marks call at a time.
    fn marks_busy(&self) -> AppResult<MutexGuard<'_, ()>> {
        match self.nexus.marks.try_lock() {
            Ok(g) => Ok(g),
            Err(TryLockError::Poisoned(e)) => Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) => Err(AppError::new(BUSY)),
        }
    }

    /// The refusals before any request: the build may not be written, or an install runs.
    fn marks_refusal(&self) -> AppResult<()> {
        self.le_refusal()?;
        drop(self.le_install()?);
        Ok(())
    }

    /// `setNexusMark(ids, action)`: see the module docs. Unknown ids are refused (nothing sent).
    pub fn set_nexus_mark(self: &Arc<Self>, ids: &[u32], action: NexusMarkAction) -> AppResult<NexusMarkResult> {
        self.wait_ready();
        let _busy = self.marks_busy()?;
        let mut selected: Vec<Selected> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        let mut failed: Vec<NexusMarkFailure> = Vec::new();
        self.with_session(|s| {
            let mut rows: HashSet<usize> = HashSet::new();
            for &id in ids {
                let row = row_of(s, id)?;
                if !rows.insert(row.index) {
                    continue;
                }
                let m = &s.profile.mods[row.index];
                let meta = m.meta.as_ref().filter(|_| row.kind == ModKind::Regular);
                let page = meta.and_then(|x| Some((x, crate::nexus::meta_page_id(x)?)));
                let (Some((meta, page)), Some(dir)) = (page, row.dir.clone()) else {
                    skipped.push(row.display);
                    continue;
                };
                let Some(domain) = marks::game_domain(meta.game_name.as_deref()) else {
                    failed.push(NexusMarkFailure {
                        mod_id: id,
                        name: row.display,
                        reason: format!(
                            "Неизвестная игра «{}» в meta.ini (gameName) — DXMod не знает её раздел на Nexus",
                            meta.game_name.as_deref().unwrap_or("").trim()
                        ),
                    });
                    continue;
                };
                selected.push(Selected {
                    key: (domain, page),
                    row: id,
                    name: row.display,
                    version: meta.version.clone().unwrap_or_default(),
                    folded: fold_case(&row.name).into_owned(),
                    dir,
                    known: current(Some(meta)),
                });
            }
            Ok(())
        })?;
        self.marks_refusal()?;
        // What each row has now (its file; the session's view when it cannot be read), and what
        // goes to Nexus: one request per Nexus mod that a selected row needs changed.
        let mut unchanged: u32 = 0;
        let mut targets: Vec<Target> = Vec::new();
        let mut never_rows: HashSet<String> = HashSet::new();
        let mut order: Vec<Key> = Vec::new();
        let mut needed: HashMap<Key, Option<usize>> = HashMap::new();
        for (i, sel) in selected.iter().enumerate() {
            let cur = match meta::read(&sel.dir) {
                Ok(Some(b)) => current(Some(&MetaIni::parse(&b))),
                _ => sel.known,
            };
            let need = needs(action, cur);
            if action == NexusMarkAction::Never {
                if need {
                    never_rows.insert(sel.folded.clone());
                } else {
                    unchanged += 1;
                }
                continue;
            }
            let slot = needed.entry(sel.key.clone()).or_insert_with(|| {
                order.push(sel.key.clone());
                None
            });
            if need && slot.is_none() {
                *slot = Some(i);
            }
        }
        for key in &order {
            match needed.get(key).copied().flatten() {
                Some(i) => {
                    let sel = &selected[i];
                    targets.push(Target { key: key.clone(), row: sel.row, name: sel.name.clone(), version: sel.version.clone() });
                }
                None => unchanged += 1,
            }
        }
        let mut outcomes: HashMap<Key, Mark> = HashMap::new();
        if !targets.is_empty() {
            let client = self.nexus_client()?;
            let task = (targets.len() > 1).then(|| self.events.task(TASK_MARKS, label(action)));
            let mut stop: Option<String> = None;
            for (n, t) in targets.iter().enumerate() {
                if let Some(task) = &task {
                    task.progress(Some(n as f64 / targets.len() as f64), Some(format!("Nexus: {} из {}", n + 1, targets.len())));
                }
                let fail = |reason: String| NexusMarkFailure { mod_id: t.row, name: t.name.clone(), reason };
                if let Some(reason) = &stop {
                    failed.push(fail(format!("Не отправлено: {reason}")));
                    continue;
                }
                let (domain, page) = (&t.key.0, t.key.1);
                let r = match action {
                    NexusMarkAction::Endorse | NexusMarkAction::Unendorse => client
                        .endorse(domain, page, &t.version, action == NexusMarkAction::Endorse)
                        .map(|status| Mark::Endorsed(endorsed_of(&status))),
                    NexusMarkAction::Track | NexusMarkAction::Untrack => client
                        .set_tracked(domain, page, action == NexusMarkAction::Track)
                        .map(Mark::Tracked),
                    NexusMarkAction::Never => unreachable!("local"),
                };
                match r {
                    Ok(m) => {
                        outcomes.insert(t.key.clone(), m);
                    }
                    Err(e) => {
                        let text = e.to_string();
                        if marks::stops_the_rest(&e) {
                            stop = Some(text.clone());
                        }
                        failed.push(fail(text));
                    }
                }
            }
        }
        let mut changed = 0;
        let ok = if action == NexusMarkAction::Never {
            // A row whose meta.ini could not be written is «не вышло», not counted as marked too.
            let mut not_written = 0;
            if !never_rows.is_empty() {
                let want = |_: &Key, _: Option<u8>, _: Option<bool>| (Some(ENDORSED_NEVER), None);
                let (n, write_failed) = self.marks_write(Scope::Rows(&never_rows), &want, None, false)?;
                changed = n;
                not_written = write_failed.len();
                failed.extend(write_failed);
            }
            never_rows.len().saturating_sub(not_written)
        } else {
            if !outcomes.is_empty() {
                let only: HashSet<Key> = outcomes.keys().cloned().collect();
                let want = |key: &Key, _: Option<u8>, _: Option<bool>| match outcomes.get(key) {
                    Some(Mark::Endorsed(v)) => (Some(*v), None),
                    Some(Mark::Tracked(v)) => (None, Some(*v)),
                    None => (None, None),
                };
                let (n, write_failed) = self.marks_write(Scope::Keys(&only), &want, None, true)?;
                changed = n;
                failed.extend(write_failed);
            }
            outcomes.len()
        };
        let mut message = format!("{}: {ok}", label(action));
        if unchanged > 0 {
            message.push_str(&format!(", уже так: {unchanged}"));
        }
        if !failed.is_empty() {
            message.push_str(&format!(", не вышло: {}", failed.len()));
        }
        if !skipped.is_empty() {
            message.push_str(&format!(", пропущено: {}", skipped.len()));
        }
        self.log(&format!(
            "nexus-marks: {action:?}: {} request(s), {ok} done, {unchanged} unchanged, {} failed, {} skipped, {changed} row(s) written",
            targets.len(),
            failed.len(),
            skipped.len()
        ));
        Ok(NexusMarkResult { changed, unchanged, failed, skipped, message })
    }

    /// `syncNexusMarks()`: see the module docs. Both lists are read before anything is written; an
    /// error of either writes nothing.
    pub fn sync_nexus_marks(self: &Arc<Self>) -> AppResult<NexusMarkResult> {
        self.wait_ready();
        let _busy = self.marks_busy()?;
        self.with_session(|_| Ok(()))?;
        self.marks_refusal()?;
        let client = self.nexus_client()?;
        let task = self.events.task(TASK_MARKS, "Сверка отметок с Nexus");
        task.progress(None, Some("Списки одобрений и отслеживания…".into()));
        let endorsements = client.endorsements()?;
        let tracked = client.tracked_mods()?;
        let endorsed_n = endorsements.iter().filter(|e| e.status.eq_ignore_ascii_case(ENDORSED)).count();
        let by_key: HashMap<Key, String> = endorsements.into_iter().map(|e| ((e.domain, e.mod_id), e.status)).collect();
        let tracked: HashSet<Key> = tracked.into_iter().map(|t| (t.domain, t.mod_id)).collect();
        let want = |key: &Key, endorsed: Option<u8>, is_tracked: Option<bool>| {
            synced(by_key.get(key).map(String::as_str), tracked.contains(key), (endorsed, is_tracked))
        };
        let (changed, failed) = self.marks_write(Scope::All, &want, Some(&task), false)?;
        let mut message = format!(
            "Сверено с Nexus: одобрено {endorsed_n}, отслеживается {}; изменено отметок: {changed}",
            tracked.len()
        );
        if !failed.is_empty() {
            message.push_str(&format!(", не записано: {}", failed.len()));
        }
        self.log(&format!(
            "nexus-marks: synced ({endorsed_n} endorsed, {} tracked on Nexus), {changed} row(s) written, {} failed",
            tracked.len(),
            failed.len()
        ));
        Ok(NexusMarkResult { changed, unchanged: 0, failed, skipped: Vec::new(), message })
    }

    /// Writes the marks `want` gives to the rows of `scope`, in batches under the session lock
    /// (the refusals checked again in each; the install lock held throughout — waiting for a
    /// running install). [`Scope::All`] leaves out rows whose marks the session already shows as
    /// wanted; the others are read from the disk every time. A file that cannot be written is that
    /// row's failure. `after_nexus`: a refusal in the middle says the marks on Nexus already changed.
    fn marks_write(
        self: &Arc<Self>,
        scope: Scope<'_>,
        want: &Want,
        task: Option<&TaskGuard<'_>>,
        after_nexus: bool,
    ) -> AppResult<(u32, Vec<NexusMarkFailure>)> {
        let _install = lock(&self.install.busy);
        let candidates: Vec<(String, Key)> = self.with_session(|s| {
            Ok(s.profile
                .mods
                .iter()
                .filter_map(|m| {
                    let key = mark_key(m)?;
                    match scope {
                        Scope::Keys(o) => o.contains(&key),
                        Scope::Rows(r) => r.contains(fold_case(&m.name).as_ref()),
                        Scope::All => {
                            let cur = current(m.meta.as_ref());
                            differs(want(&key, cur.0, cur.1), cur)
                        }
                    }
                    .then(|| (m.name.clone(), key))
                })
                .collect())
        })?;
        let total = candidates.len();
        let mut changed: u32 = 0;
        let mut failed: Vec<NexusMarkFailure> = Vec::new();
        for (n, chunk) in candidates.chunks(BATCH).enumerate() {
            let r = self.with_session_mut(|s| {
                self.le_refusal_in(s)?;
                let index: HashMap<String, usize> = s
                    .profile
                    .mods
                    .iter()
                    .enumerate()
                    .map(|(i, m)| (fold_case(&m.name).into_owned(), i))
                    .collect();
                for (name, key) in chunk {
                    let Some(&i) = index.get(fold_case(name).as_ref()) else { continue };
                    let m = &s.profile.mods[i];
                    if mark_key(m).as_ref() != Some(key) {
                        continue;
                    }
                    let Some(dir) = m.path.clone().filter(|p| p.is_dir()) else { continue };
                    match write_marks(&dir, key, want) {
                        Ok(Some(new)) => {
                            let m = &mut s.profile.mods[i];
                            m.meta = Some(MetaIni::parse(&new));
                            m.meta_error = None;
                            changed += 1;
                        }
                        Ok(None) => {}
                        Err(e) => failed.push(NexusMarkFailure {
                            mod_id: s.ids.get(&m.name).unwrap_or(0),
                            name: m.display_name.clone(),
                            reason: if after_nexus { format!("На Nexus изменено, но {e}") } else { e },
                        }),
                    }
                }
                Ok(())
            });
            if let Err(e) = r {
                if changed > 0 {
                    self.events.mods_changed();
                }
                return Err(if after_nexus {
                    AppError::new(format!(
                        "{} Отметки на Nexus уже изменены — когда будет можно, нажмите «Сверить с Nexus».",
                        e.0
                    ))
                } else {
                    e
                });
            }
            if let Some(t) = task {
                let done = ((n + 1) * BATCH).min(total);
                t.progress(Some(done as f64 / total.max(1) as f64), Some(format!("Записано отметок: {done} из {total}")));
            }
        }
        if changed > 0 {
            self.events.mods_changed();
        }
        Ok((changed, failed))
    }

    /// `setModColor(ids, color)`: `#rrggbb` for regular mods and separators (MO2's `QColor`, the
    /// alpha of a colour MO2 set kept); `None` = MO2's «Reset Color» (the key removed). Copies and
    /// rows without a folder are skipped; unknown ids are refused (nothing written).
    pub fn set_mod_color(self: &Arc<Self>, ids: &[u32], color: Option<&str>) -> AppResult<()> {
        let rgb = match color {
            Some(c) => Some(meta::parse_hex(c).ok_or_else(|| AppError::new(COLOR))?),
            None => None,
        };
        self.wait_ready();
        self.with_session(|s| ids.iter().try_for_each(|&id| row_of(s, id).map(drop)))?;
        self.le_refusal()?;
        let _install = self.le_install()?;
        let changed = self.with_session_mut(|s| {
            self.le_refusal_in(s)?;
            let mut changed = false;
            let mut seen: HashSet<usize> = HashSet::new();
            for &id in ids {
                let row = row_of(s, id)?;
                if matches!(row.kind, ModKind::Foreign | ModKind::Backup) || !seen.insert(row.index) {
                    continue;
                }
                let Some(dir) = row.dir.clone() else { continue };
                let mut e = meta::Editor::new(meta::read(&dir).map_err(AppError::new)?);
                color_edit(&mut e, rgb);
                let Some(new) = e.finish() else { continue };
                meta::write(&dir, &new).map_err(AppError::new)?;
                if let Some(m) = s.profile.mods.get_mut(row.index) {
                    m.meta = Some(MetaIni::parse(&new));
                    m.meta_error = None;
                }
                changed = true;
            }
            Ok(changed)
        })?;
        if changed {
            self.events.mods_changed();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_and_wanted_marks() {
        assert_eq!(endorsed_of("Endorsed"), 1);
        assert_eq!(endorsed_of("endorsed"), 1);
        assert_eq!(endorsed_of("Abstained"), 3);
        assert_eq!(endorsed_of("Undecided"), 0);
        assert_eq!(endorsed_of(""), 0);
        assert!(differs((Some(1), None), (Some(0), Some(true))));
        assert!(differs((Some(0), None), (None, None)), "unknown → 0 is a change");
        assert!(!differs((None, Some(true)), (Some(3), Some(true))));
        assert!(!differs((None, None), (None, None)));
        assert_eq!(current(Some(&MetaIni::parse(b"[General]\r\nendorsed=3\r\ntracked=1\r\n"))), (Some(3), Some(true)));
        assert_eq!(current(Some(&MetaIni::parse(b"[General]\r\nendorsed=2\r\n"))), (None, None));
        assert_eq!(current(None), (None, None));
    }

    #[test]
    fn only_what_changes_is_sent() {
        use NexusMarkAction as A;
        assert!(needs(A::Endorse, (None, None)) && needs(A::Endorse, (Some(0), None)) && needs(A::Endorse, (Some(3), None)));
        assert!(!needs(A::Endorse, (Some(1), None)));
        assert!(needs(A::Unendorse, (Some(1), None)));
        assert!(!needs(A::Unendorse, (None, None)) && !needs(A::Unendorse, (Some(0), None)) && !needs(A::Unendorse, (Some(3), None)));
        assert!(needs(A::Never, (Some(1), None)) && !needs(A::Never, (Some(3), None)));
        assert!(needs(A::Track, (None, None)) && needs(A::Track, (None, Some(false))) && !needs(A::Track, (None, Some(true))));
        assert!(needs(A::Untrack, (None, Some(true))) && !needs(A::Untrack, (None, None)) && !needs(A::Untrack, (None, Some(false))));
    }

    #[test]
    fn the_sync_writes_what_the_lists_say() {
        // In the endorsement list: its status; a local 3 gives way only to «Endorsed».
        assert_eq!(synced(Some("Endorsed"), false, (None, None)).0, Some(1));
        assert_eq!(synced(Some("Endorsed"), false, (Some(3), None)).0, Some(1));
        assert_eq!(synced(Some("Abstained"), false, (None, None)).0, Some(3));
        assert_eq!(synced(Some("Undecided"), false, (None, None)).0, Some(0));
        assert_eq!(synced(Some("Undecided"), false, (Some(1), None)).0, Some(0));
        assert_eq!(synced(Some("Undecided"), false, (Some(3), None)).0, None);
        // Not in the list: only an endorsement made here goes.
        assert_eq!(synced(None, false, (Some(1), None)).0, Some(0));
        for e in [None, Some(0), Some(3)] {
            assert_eq!(synced(None, false, (e, None)).0, None, "{e:?}");
        }
        // Tracked: 1 in the list, 0 only where it is 1 now.
        assert_eq!(synced(None, true, (None, None)).1, Some(true));
        assert_eq!(synced(None, false, (None, Some(true))).1, Some(false));
        assert_eq!(synced(None, false, (None, None)).1, None);
        assert_eq!(synced(None, false, (None, Some(false))).1, None);
    }
}
