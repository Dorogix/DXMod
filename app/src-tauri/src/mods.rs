//! Mod list commands: `listMods`, `setModsEnabled`, `moveMods`, `setModLocked`,
//! `getModConflicts`. `modlist.txt` writes follow a throttled profile backup.
//!
//! `ModRow.newestVersion` (the update badge) is MO2's `meta.ini` `newestVersion`, except for
//! starter-pack mods whose pack file for the build's game version has a known version
//! (`crate::starter::pack_latest`): a runtime-specific one (SKSE, USSEP…) shows only that
//! version, so a `newestVersion` written for another game version (SKSE 2.3.1, 1.7.104 only,
//! on 1.6.1170) shows no update; another pack mod shows the newer of the two. An update MO2's
//! «Ignore update» (or `setUpdateIgnored`) ignores keeps its `newestVersion` and has
//! `updateIgnored` = true (`ignoredVersion` equals it); a copy («_backup») has no update. `meta.ini`
//! is only read here (the list actions write it: [`crate::listedit`]).
//!
//! `ModRow.notes` is `meta.ini` `notes` as text (MO2's HTML stripped, a plain note as written);
//! `comments` the short note; `color` the colour of a separator or a mod (`#rrggbb` of MO2's
//! `QColor`); `endorsed` / `tracked` the Nexus marks MO2 keeps in `meta.ini` (`null` = unknown);
//! `backupOf` the original of a copy «<name>_backup<N>».
//!
//! `ModRow.nexusId` is the mod's Nexus page ([`crate::nexus::meta_page_id`]: `modid`, unless the
//! archive name and the page URL agree on another id); when MO2's `modid` names another page
//! (the date of a Nexus app archive name), its `newestVersion` is not shown.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use doryx_core::text::fold_case;
use doryx_core::{ModEntry, ModKind, OriginKind};


use crate::api::{FileConflict, ModConflicts, ModRow};
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};

/// Maximum entries per conflict list sent to the UI.
pub const CONFLICT_LIST_CAP: usize = 2000;

impl Core {
    /// `listMods`: every mod in ascending priority (row 0 loads first).
    pub fn list_mods(&self) -> AppResult<Vec<ModRow>> {
        self.wait_ready();
        // «Склад без дублей»: the shared bytes per mod (folded name); before the session lock.
        let shared = self.dedup_shared_bytes();
        // «Примерочная»: the roles of the active try-on's set (folded name), for its profile.
        let roles = self.tryon_roles();
        let guard = lock(&self.session);
        let Some(s) = guard.as_ref() else {
            return Ok(Vec::new());
        };
        let locked: HashSet<String> = self.settings.read(|st| {
            st.profile(&s.instance.dir, &s.profile.name)
                .map(|p| {
                    p.locked_mods
                        .iter()
                        .map(|n| fold_case(n).into_owned())
                        .collect()
                })
                .unwrap_or_default()
        });
        // Starter-pack mods: the version of the pack's file for this game version.
        let pack = self.pack_latest_for_list(s);
        let sizes = lock(&self.size_cache);
        let mut section: Option<u32> = None;
        let mut rows = Vec::with_capacity(s.profile.mods.len());
        for m in &s.profile.mods {
            let Some(id) = s.ids.get(&m.name) else {
                continue;
            };
            let key = fold_case(&m.name);
            if m.is_separator {
                section = Some(id);
            }
            let meta = m.meta.as_ref();
            let stats = if m.enabled {
                s.origin_stats
                    .get(key.as_ref())
                    .copied()
                    .unwrap_or_default()
            } else {
                Default::default()
            };
            let quick = s.quick(&m.name);
            let version = meta.and_then(|x| x.version.clone());
            // The mod's Nexus page (`meta.ini` `modid`, unless the archive name and the URL agree
            // on another id); MO2's `newestVersion` only when MO2 asked that page.
            let nexus_id = meta.and_then(crate::nexus::meta_page_id);
            // A copy (MO2's backup) has no update (`ModInfoBackup::updateAvailable`).
            let newest_version = (m.kind != ModKind::Backup)
                .then(|| known_newest(meta, &pack))
                .flatten();
            let update_ignored = is_ignored(meta, newest_version.as_deref());
            let url = meta.and_then(|x| x.url.clone()).or_else(|| nexus_id.map(crate::nexus::sse_page_url));
            rows.push(ModRow {
                id,
                priority: m.priority,
                name: m.name.clone(),
                display_name: m.display_name.clone(),
                enabled: m.enabled,
                is_separator: m.is_separator,
                section_id: if m.is_separator { None } else { section },
                category: meta
                    .and_then(|x| x.primary_category)
                    .map(|c| s.categories.name(c)),
                category_ids: match (m.kind, meta) {
                    (ModKind::Regular | ModKind::Backup, Some(x)) if m.path.is_some() => x.categories.clone(),
                    _ => Vec::new(),
                },
                version,
                newest_version,
                nexus_id,
                url,
                author: meta.and_then(|x| x.author.clone().or_else(|| x.uploader.clone())),
                size_bytes: m.path.as_ref().and_then(|p| sizes.get(p).copied()),
                overwrites: stats.overwrites_count,
                overwritten: stats.overwritten_count,
                fully_overwritten: stats.fully_overwritten,
                has_plugins: quick.plugins,
                has_root: quick.has_root,
                locked: locked.contains(key.as_ref()),
                notes: meta.and_then(|x| x.notes.as_deref()).and_then(notes_text),
                comments: meta
                    .and_then(|x| x.comments.as_deref())
                    .map(str::trim)
                    .filter(|c| !c.is_empty())
                    .map(str::to_string),
                color: meta.and_then(|x| x.color.clone()),
                endorsed: meta
                    .filter(|_| matches!(m.kind, ModKind::Regular | ModKind::Backup))
                    .and_then(|x| endorse_state(x.endorsed)),
                tracked: meta
                    .filter(|_| matches!(m.kind, ModKind::Regular | ModKind::Backup))
                    .and_then(|x| x.tracked),
                update_ignored,
                backup_of: (m.kind == ModKind::Backup)
                    .then(|| backup_original(&m.name))
                    .flatten(),
                shared_bytes: shared.as_ref().map(|m| m.get(key.as_ref()).copied().unwrap_or(0)),
                try_on: roles
                    .as_ref()
                    .filter(|(p, _)| doryx_core::text::eq_fold(p, &s.profile.name))
                    .and_then(|(_, r)| r.get(key.as_ref()).copied()),
            });
        }
        Ok(rows)
    }

    /// `setModsEnabled`: separators, foreign and backup entries are left alone.
    pub fn set_mods_enabled(self: &Arc<Self>, ids: &[u32], enabled: bool) -> AppResult<()> {
        self.wait_ready();
        self.ensure_not_busy()?;
        let changed = self.with_session_mut(|s| {
            let targets = names_of(&s.ids, ids);
            let mut mods = s.profile.mods.clone();
            let mut changed = false;
            for m in &mut mods {
                if m.kind == ModKind::Regular
                    && targets.contains(fold_case(&m.name).as_ref())
                    && m.enabled != enabled
                {
                    m.enabled = enabled;
                    changed = true;
                }
            }
            if !changed {
                return Ok(false);
            }
            let why = if enabled {
                crate::backup::reason::MOD_ON
            } else {
                crate::backup::reason::MOD_OFF
            };
            self.backup_profile(s, false, why);
            s.instance.write_modlist(&s.profile.name, &mods)?;
            s.profile.mods = mods;
            s.generation += 1;
            s.rebuild_plugins();
            Ok(true)
        })?;
        if changed {
            self.events.mods_changed();
            self.request_rebuild();
            self.sort_list_changed();
        }
        Ok(())
    }

    /// `moveMods`: moves the mods as one block (in their current order) so that it starts
    /// before the mod that currently has `target_priority` (MO2 drag-and-drop). Locked
    /// mods do not move; separators only move when the selection has nothing else;
    /// backups always stay last.
    pub fn move_mods(self: &Arc<Self>, ids: &[u32], target_priority: u32) -> AppResult<()> {
        self.wait_ready();
        self.ensure_not_busy()?;
        let locked: HashSet<String> = self.with_session(|s| {
            Ok(self.settings.read(|st| {
                st.profile(&s.instance.dir, &s.profile.name)
                    .map(|p| {
                        p.locked_mods
                            .iter()
                            .map(|n| fold_case(n).into_owned())
                            .collect()
                    })
                    .unwrap_or_default()
            }))
        })?;
        let changed = self.with_session_mut(|s| {
            let targets = names_of(&s.ids, ids);
            let selected: Vec<&ModEntry> = s
                .profile
                .mods
                .iter()
                .filter(|m| {
                    let k = fold_case(&m.name);
                    targets.contains(k.as_ref())
                        && m.kind != ModKind::Backup
                        && !locked.contains(k.as_ref())
                })
                .collect();
            let only_separators = selected.iter().all(|m| m.is_separator);
            let moving: HashSet<String> = selected
                .iter()
                .filter(|m| only_separators || !m.is_separator)
                .map(|m| fold_case(&m.name).into_owned())
                .collect();
            if moving.is_empty() {
                return Ok(false);
            }
            let target = s
                .profile
                .mods
                .iter()
                .position(|m| m.priority >= target_priority)
                .unwrap_or(s.profile.mods.len());
            let new_order = reorder(&s.profile.mods, &moving, target);
            if new_order
                .iter()
                .zip(&s.profile.mods)
                .all(|(a, b)| a.name == b.name)
            {
                return Ok(false);
            }
            self.backup_profile(s, false, crate::backup::reason::MOD_ORDER);
            s.instance.write_modlist(&s.profile.name, &new_order)?;
            s.profile.mods = new_order;
            s.generation += 1;
            s.rebuild_plugins();
            Ok(true)
        })?;
        if changed {
            self.events.mods_changed();
            self.request_rebuild();
            self.sort_list_changed();
        }
        Ok(())
    }

    /// `setModLocked`: DXMod-only locks, stored per profile in `dxmod-data`.
    pub fn set_mod_locked(self: &Arc<Self>, ids: &[u32], locked: bool) -> AppResult<()> {
        self.wait_ready();
        let (dir, profile, names) = self.with_session(|s| {
            let names: Vec<String> = ids
                .iter()
                .filter_map(|&id| s.ids.name(id).map(str::to_string))
                .collect();
            Ok((s.instance.dir.clone(), s.profile.name.clone(), names))
        })?;
        if names.is_empty() {
            return Ok(());
        }
        self.settings.update(|st| {
            let p = st.profile_mut(&dir, &profile);
            for name in &names {
                let k = fold_case(name);
                p.locked_mods.retain(|n| fold_case(n) != k);
                if locked {
                    p.locked_mods.push(name.clone());
                }
            }
            p.locked_mods
                .sort_by(|a, b| doryx_core::text::cmp_fold(a, b));
        })?;
        self.events.mods_changed();
        self.sort_list_changed();
        Ok(())
    }

    /// `getModConflicts`: files this mod wins / loses, each list capped at
    /// [`CONFLICT_LIST_CAP`]. Waits (up to two minutes) for the first conflict index.
    pub fn get_mod_conflicts(&self, id: u32) -> AppResult<ModConflicts> {
        self.wait_ready();
        let start = Instant::now();
        let (index, ids, name) = loop {
            let got = self.with_session(|s| {
                let name = s
                    .ids
                    .name(id)
                    .ok_or_else(|| AppError::new("Мод не найден (список устарел, обновите его)"))?
                    .to_string();
                Ok((s.index.clone(), s.ids.clone(), name))
            })?;
            match got {
                (Some(idx), ids, name) => break (idx, ids, name),
                _ if start.elapsed() > Duration::from_secs(120) => {
                    return Err(AppError::new(
                        "Карта конфликтов ещё строится. Попробуйте чуть позже.",
                    ));
                }
                _ => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        let empty = ModConflicts {
            mod_id: id,
            overwrites: Vec::new(),
            overwritten_by: Vec::new(),
            non_conflicting: 0,
            overwrites_total: 0,
            overwritten_by_total: 0,
            truncated: false,
        };
        let Some(origin) = index
            .origins()
            .iter()
            .position(|o| o.kind == OriginKind::Mod && doryx_core::text::eq_fold(&o.name, &name))
        else {
            return Ok(empty); // disabled mods are not part of the virtual Data folder
        };
        let origin = origin as u32;
        let other = |o: u32| -> (i64, String) {
            let org = &index.origins()[o as usize];
            match org.kind {
                OriginKind::Mod => (
                    ids.get(&org.name).map_or(-1, i64::from),
                    display_name(&org.name),
                ),
                OriginKind::GameData => (-1, "Файлы игры (Data)".into()),
                OriginKind::Overwrite => (-1, "Overwrite".into()),
            }
        };
        let to_rows = |files: Vec<doryx_core::conflicts::ConflictFile>| -> Vec<FileConflict> {
            files
                .into_iter()
                .take(CONFLICT_LIST_CAP)
                .map(|f| {
                    // For overwrites, `others` are the losers (ascending): show the one
                    // directly below. For overwritten files it is the winner.
                    let (other_mod_id, other_mod_name) = f
                        .others
                        .last()
                        .map(|&o| other(o))
                        .unwrap_or((-1, String::new()));
                    FileConflict {
                        path: f.path.replace('\\', "/"),
                        other_mod_id,
                        other_mod_name,
                    }
                })
                .collect()
        };
        let stats = index.stats(origin);
        let over = index.overwrites(origin);
        let under = index.overwritten_by(origin);
        let (over_total, under_total) = (over.len() as u32, under.len() as u32);
        Ok(ModConflicts {
            mod_id: id,
            truncated: over.len() > CONFLICT_LIST_CAP || under.len() > CONFLICT_LIST_CAP,
            overwrites: to_rows(over),
            overwritten_by: to_rows(under),
            non_conflicting: stats
                .file_count
                .saturating_sub(stats.overwrites_count)
                .saturating_sub(stats.overwritten_count),
            overwrites_total: over_total,
            overwritten_by_total: under_total,
        })
    }
}

/// Folded names of the given ids.
fn names_of(ids: &crate::state::ModIds, wanted: &[u32]) -> HashSet<String> {
    wanted
        .iter()
        .filter_map(|&id| ids.name(id))
        .map(|n| fold_case(n).into_owned())
        .collect()
}

/// Separators are shown without their `_separator` suffix.
fn display_name(name: &str) -> String {
    name.strip_suffix("_separator").unwrap_or(name).to_string()
}

/// New order after moving `moving` (folded names) as a block before position `target`
/// of the current order. Backups stay at the end. Priorities are renumbered.
pub fn reorder(mods: &[ModEntry], moving: &HashSet<String>, target: usize) -> Vec<ModEntry> {
    let first_backup = mods
        .iter()
        .position(|m| m.kind == ModKind::Backup)
        .unwrap_or(mods.len());
    let target = target.min(first_backup);
    let is_moving = |m: &ModEntry| moving.contains(fold_case(&m.name).as_ref());
    let insertion = mods[..target].iter().filter(|m| !is_moving(m)).count();
    let (block, mut rest): (Vec<ModEntry>, Vec<ModEntry>) =
        mods.iter().cloned().partition(|m| is_moving(m));
    let tail = rest.split_off(insertion);
    let mut out = rest;
    out.extend(block);
    out.extend(tail);
    for (i, m) in out.iter_mut().enumerate() {
        m.priority = i as u32;
    }
    out
}

/// The newest version DXMod knows of a mod, when newer than its installed `version`: MO2's
/// `newestVersion` (only when MO2 asked the mod's own Nexus page), or for a starter-pack mod the
/// pack's file for the build's game version (runtime-specific mods: only that; others: the newer
/// of the two). The ignored version is NOT taken out here ([`is_ignored`]).
pub(crate) fn known_newest(
    meta: Option<&doryx_core::MetaIni>,
    pack: &std::collections::BTreeMap<i64, doryx_nexus::updates::PackPin>,
) -> Option<String> {
    let version = meta.and_then(|x| x.version.clone());
    let nexus_id = meta.and_then(crate::nexus::meta_page_id);
    let pin = nexus_id
        .filter(|_| crate::nexus::is_skyrim_se(meta.and_then(|x| x.game_name.as_deref())))
        .and_then(|id| pack.get(&id));
    let raw = meta
        .filter(|x| !crate::nexus::mo2_asked_another_page(x))
        .and_then(|x| x.newest_version.clone());
    let newer = |nv: &String| is_newer(nv, version.as_deref());
    match pin {
        // Runtime-specific (SKSE, USSEP…): only the pack's file for this game version;
        // `meta.ini` may name a build for another game (SKSE 2.3.1).
        Some(p) if p.runtime_specific && p.version.is_some() => p.version.clone().filter(newer),
        // Another pack mod: the newer of the pack's file and Nexus' newest.
        Some(p) => match (p.version.clone().filter(newer), raw.filter(newer)) {
            (Some(a), Some(b)) => Some(if is_newer(&b, Some(a.as_str())) { b } else { a }),
            (a, b) => a.or(b),
        },
        None => raw.filter(newer),
    }
}

/// MO2's «Ignore update» (`ModInfoRegular::updateIgnored`): `ignoredVersion` is the newest
/// version known (case-insensitive, as the update check compares it).
pub(crate) fn is_ignored(meta: Option<&doryx_core::MetaIni>, newest: Option<&str>) -> bool {
    match (meta.and_then(|x| x.ignored_version.as_deref()), newest) {
        (Some(i), Some(n)) => i.trim().eq_ignore_ascii_case(n.trim()),
        _ => false,
    }
}

/// `ModRow.endorsed` of `meta.ini` `endorsed` (MO2's 0 / 1 / 3; 2 and other numbers are unknown).
pub(crate) fn endorse_state(e: Option<doryx_core::metaini::Endorsement>) -> Option<crate::api::EndorseState> {
    use crate::api::EndorseState as S;
    use doryx_core::metaini::Endorsement as E;
    match e? {
        E::Yes => Some(S::Yes),
        E::No => Some(S::No),
        E::Never => Some(S::Never),
        E::Unknown => None,
    }
}

/// The original of a copy «<name>_backup<N>» (MO2's `(.*)_backup[0-9]*$`); `None` for any other
/// name.
pub(crate) fn backup_original(name: &str) -> Option<String> {
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
    base.strip_suffix("_backup")
        .filter(|o| !o.is_empty())
        .map(str::to_string)
}

/// `ModRow.notes` of `meta.ini` `notes`: MO2's HTML (written by its notes editor) as plain
/// text; a plain note (DXMod's, other tools') as written, line breaks and blank lines kept;
/// `None` when empty.
pub(crate) fn notes_text(raw: &str) -> Option<String> {
    if looks_like_html(raw) {
        return strip_html(raw);
    }
    let t = raw.replace("\r\n", "\n").replace('\r', "\n");
    let t = t.trim_end();
    let t = t.trim_start_matches(['\n', ' ', '\t']);
    (!t.trim().is_empty()).then(|| t.to_string())
}

/// Text Qt's `mightBeRichText` would take for HTML: it starts with a tag.
fn looks_like_html(s: &str) -> bool {
    let t = s.trim_start();
    let mut c = t.chars();
    c.next() == Some('<') && matches!(c.next(), Some(n) if n == '!' || n == '/' || n.is_ascii_alphabetic()) && t.contains('>')
}

/// Whether `newest` is a newer version than `current` (numeric segments compared,
/// trailing zeros ignored; non-numeric versions count as newer when they differ).
pub fn is_newer(newest: &str, current: Option<&str>) -> bool {
    let newest = newest.trim().trim_start_matches(['v', 'V']);
    let Some(current) = current.map(|c| c.trim().trim_start_matches(['v', 'V'])) else {
        return false;
    };
    if newest.is_empty() || newest == current {
        return false;
    }
    let parse = |s: &str| -> Option<Vec<u64>> {
        let mut v: Vec<u64> = s
            .split(['.', '-', '_'])
            .map(|p| p.parse::<u64>().ok())
            .collect::<Option<Vec<u64>>>()?;
        while v.len() > 1 && v.last() == Some(&0) {
            v.pop();
        }
        Some(v)
    };
    match (parse(newest), parse(current)) {
        (Some(a), Some(b)) => a > b,
        _ => !newest.eq_ignore_ascii_case(current),
    }
}

/// Plain text of MO2's HTML notes (QTextEdit output); `None` when empty.
pub fn strip_html(html: &str) -> Option<String> {
    // ASCII lower-casing keeps byte offsets identical to `html`.
    let lower = html.to_ascii_lowercase();
    let mut text = String::with_capacity(html.len());
    let mut i = 0usize;
    let bytes = html.as_bytes();
    while i < html.len() {
        if bytes[i] == b'<' {
            let rest = &lower[i..];
            // Skip whole <head>/<style>/<script> blocks.
            let mut skipped = false;
            for tag in ["head", "style", "script"] {
                if rest.starts_with(&format!("<{tag}")) {
                    let close = format!("</{tag}>");
                    i = match rest.find(&close) {
                        Some(p) => i + p + close.len(),
                        None => html.len(),
                    };
                    skipped = true;
                    break;
                }
            }
            if skipped {
                continue;
            }
            let end = rest.find('>').map_or(html.len(), |p| i + p + 1);
            let tag = &lower[i..end];
            if tag.starts_with("<br")
                || tag.starts_with("</p")
                || tag.starts_with("</div")
                || tag.starts_with("</li")
            {
                text.push('\n');
            }
            i = end;
        } else {
            let next = html[i..].find('<').map_or(html.len(), |p| i + p);
            text.push_str(&html[i..next]);
            i = next;
        }
    }
    let decoded = text
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    let lines: Vec<&str> = decoded
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_notes_are_stripped() {
        let html = r#"<!DOCTYPE HTML PUBLIC "-//W3C//DTD HTML 4.0//EN"><html><head><meta name="qrichtext" content="1" /><style type="text/css">p, li { white-space: pre-wrap; }</style></head><body style=" font-family:'Segoe UI';"><p style=" margin:0px;">Нужен патч &amp; ESL</p><p>вторая<br/>строка</p></body></html>"#;
        assert_eq!(
            strip_html(html).as_deref(),
            Some("Нужен патч & ESL\nвторая\nстрока")
        );
        assert_eq!(strip_html("<p> </p>"), None);
        assert_eq!(strip_html("plain").as_deref(), Some("plain"));
    }

    #[test]
    fn version_comparison() {
        assert!(is_newer("2.2.7", Some("2.2.6.0")));
        assert!(!is_newer("2.2.6", Some("2.2.6.0")));
        assert!(!is_newer("1.0", Some("1.1")));
        assert!(is_newer("1.1b", Some("1.1a")));
        assert!(!is_newer("1.0", None));
        assert!(!is_newer("v3", Some("3")));
    }
}
