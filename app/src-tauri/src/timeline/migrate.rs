//! Day-one history: the profile backups DXMod made before the timeline existed
//! (`<instance>\dxmod\backups\<yyyy-MM-dd_HH-mm-ss[_n]>\`, see [`crate::backup`]) become
//! historical events. The folders are only read.
//!
//! - A backup holds the state *before* a change, so an imported event is titled «Копия перед
//!   …»; its kind comes from the reason in DXMod's log (`profile backup (<reason>): <folder>`),
//!   when the log still has the line.
//! - Backups hold the list files and the game INIs, never the mod folders: an imported snapshot
//!   is partial (no mod versions, no `settings.ini` unless the backup has one).
//! - Backups do not say which profile they are of. They are given to the profile open at the
//!   first start of the timeline, except a backup whose `modlist.txt` shares less than half of
//!   its mods with that profile (another profile's).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::Path;

use chrono::{Local, NaiveDateTime, SecondsFormat, TimeZone};
use doryx_core::modlist::parse_modlist;
use doryx_core::text::{eq_fold, fold_case};

use super::capture::{PROFILE_FILES, State, store_state};
use super::diff;
use super::model::EventRec;
use super::store::Store;
use crate::api::TimelineEventKind;
use crate::backup::{backup_key, reason};

/// What an import made and skipped.
#[derive(Debug, Default)]
pub struct Imported {
    /// Oldest first.
    pub events: Vec<EventRec>,
    /// (folder, Russian reason) of backups not imported.
    pub skipped: Vec<(String, String)>,
}

/// Backup folder (folded file name) → reason, from DXMod's log lines
/// `[time] profile backup (<reason>): <folder>` naming a folder in `backups_dir`. The first
/// DXMod builds logged `profile backup: <folder>` without a reason; such a backup followed by
/// a Root deployment or a VFS mapping within the next lines was made for a launch.
pub fn backup_reasons(log: &str, backups_dir: &Path) -> HashMap<String, String> {
    let dir = fold_case(&backups_dir.to_string_lossy())
        .trim_end_matches('\\')
        .to_string();
    let mut out = HashMap::new();
    let lines: Vec<&str> = log.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let (why, path) = if let Some(rest) = line.split_once("profile backup (").map(|(_, r)| r) {
            match rest.split_once("): ") {
                Some((why, path)) => (why.to_string(), path),
                None => continue,
            }
        } else if let Some((_, path)) = line.split_once("profile backup: ") {
            let launch = lines[i + 1..]
                .iter()
                .take(3)
                .any(|l| l.contains("] Root deployed:") || l.contains("] VFS mapped:"));
            if !launch {
                continue;
            }
            (reason::LAUNCH.to_string(), path)
        } else {
            continue;
        };
        let path = Path::new(path.trim());
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            continue;
        };
        if fold_case(&parent.to_string_lossy()).trim_end_matches('\\') == dir {
            out.insert(fold_case(&name.to_string_lossy()).into_owned(), why);
        }
    }
    out
}

/// The event kind of a backup reason (also the kind of a burst noted with it).
pub fn kind_of_reason(why: &str) -> TimelineEventKind {
    use TimelineEventKind as K;
    match why {
        reason::INSTALL => K::Install,
        reason::UNINSTALL => K::Uninstall,
        reason::STARTER => K::Starter,
        reason::MOD_ON | reason::MOD_STATE => K::Enable,
        reason::MOD_OFF => K::Disable,
        reason::MOD_ORDER | reason::SECTION => K::Order,
        reason::PLUGIN_STATE | reason::PLUGIN_ORDER | reason::PLUGIN_LOCKS => K::Plugins,
        reason::SORT | reason::SORT_UNDO => K::Sort,
        reason::TOOL_OUTPUT => K::Tool,
        reason::PREFLIGHT => K::PreflightFix,
        reason::RESTORE => K::Restore,
        reason::INI => K::Ini,
        reason::LIST_EDIT => K::Edit,
        _ => K::Manual,
    }
}

/// «перед …» text of a reason.
fn before_text(why: &str) -> Option<&'static str> {
    Some(match why {
        reason::LAUNCH => "запуском игры",
        reason::INSTALL => "установкой мода",
        reason::UNINSTALL => "удалением мода",
        reason::STARTER => "стартовым набором",
        reason::MOD_STATE => "включением или выключением модов",
        reason::MOD_ON => "включением модов",
        reason::MOD_OFF => "выключением модов",
        reason::MOD_ORDER => "перестановкой модов",
        reason::PLUGIN_STATE => "включением или выключением плагинов",
        reason::PLUGIN_ORDER => "перестановкой плагинов",
        reason::PLUGIN_LOCKS => "закреплением плагинов",
        reason::SECTION => "созданием раздела",
        reason::TOOL_OUTPUT => "настройкой мода вывода",
        reason::PREFLIGHT => "исправлением перед запуском",
        reason::SORT => "умной сортировкой",
        reason::SORT_UNDO => "отменой сортировки",
        reason::RESTORE => "откатом",
        reason::LIST_EDIT => "правкой списка модов",
        _ => return None,
    })
}

/// The profile files of a backup folder (its top level; the `My Games` copies are not
/// profile files).
fn backup_files(dir: &Path) -> io::Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if PROFILE_FILES.iter().any(|w| eq_fold(w, &name)) && e.path().is_file() {
            out.push((name, fs::read(e.path())?));
        }
    }
    out.sort_by(|a, b| doryx_core::text::cmp_fold(&a.0, &b.0));
    Ok(out)
}

fn mod_names(modlist: &[u8]) -> HashSet<String> {
    parse_modlist(modlist)
        .into_iter()
        .filter(|l| diff::is_mod_name(&l.name))
        .map(|l| fold_case(&l.name).into_owned())
        .collect()
}

/// Imports the backups of `backups_dir` (oldest first) into `store` as events of `profile`.
/// `current_modlist`: the profile's `modlist.txt` now (for the other-profile check); `new_id`
/// makes event ids from their time.
pub fn import(
    store: &Store,
    backups_dir: &Path,
    reasons: &HashMap<String, String>,
    profile: &str,
    current_modlist: Option<&[u8]>,
    new_id: &mut dyn FnMut(i64) -> String,
) -> io::Result<Imported> {
    let mut out = Imported::default();
    let Ok(rd) = fs::read_dir(backups_dir) else {
        return Ok(out);
    };
    let mut dirs: Vec<((String, u32), String, std::path::PathBuf)> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            backup_key(&name).map(|k| (k, name, e.path()))
        })
        .collect();
    dirs.sort();
    let current = current_modlist.map(mod_names);
    let mut prev: Option<State> = None;
    for ((stamp, _), name, path) in dirs {
        let files = backup_files(&path)?;
        if files.is_empty() {
            out.skipped
                .push((name, "в копии нет файлов профиля".into()));
            continue;
        }
        let st = State {
            profile: profile.to_string(),
            files,
            mods: None,
            partial: true,
        };
        if let (Some(cur), Some(ml)) = (&current, st.file("modlist.txt")) {
            let names = mod_names(ml);
            let shared = names.iter().filter(|n| cur.contains(*n)).count();
            if !names.is_empty() && shared * 2 < names.len() {
                out.skipped
                    .push((name, "похоже, это копия другого профиля".into()));
                continue;
            }
        }
        let Some(local) = NaiveDateTime::parse_from_str(&stamp, "%Y-%m-%d_%H-%M-%S")
            .ok()
            .and_then(|t| Local.from_local_datetime(&t).earliest())
        else {
            continue;
        };
        let (snap, _) = store_state(store, &st)?;
        let why = reasons
            .get(&fold_case(&name).into_owned())
            .map(String::as_str);
        let kind = why.map_or(TimelineEventKind::Manual, kind_of_reason);
        let title = match why.and_then(before_text) {
            Some(t) => format!("Копия перед {t}"),
            None => "Резервная копия профиля".to_string(),
        };
        let detail = match &prev {
            None => Some("Самая ранняя сохранённая копия профиля".to_string()),
            Some(p) => Some(
                diff::detail(&diff::diff(p, &st, "", ""))
                    .unwrap_or_else(|| "Без изменений в списках".into()),
            ),
        };
        let ms = local.timestamp_millis();
        out.events.push(EventRec {
            id: new_id(ms),
            ms,
            at: local.to_rfc3339_opts(SecondsFormat::Secs, false),
            kind,
            title,
            detail,
            profile: profile.to_string(),
            snapshot: Some(snap),
            game: None,
            pinned: false,
            label: None,
            source: Some(format!("backup:{name}")),
            regen: None,
            file_edits: Vec::new(),
        });
        prev = Some(st);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::capture::load_state;

    #[test]
    fn backups_become_events() {
        let d = std::env::temp_dir().join(format!("dxmod-tl-migrate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let backups = d.join(r"inst\dxmod\backups");
        let mk = |name: &str, modlist: &str| {
            let p = backups.join(name);
            fs::create_dir_all(p.join("My Games")).unwrap();
            fs::write(p.join("modlist.txt"), modlist).unwrap();
            fs::write(p.join("plugins.txt"), "*A.esp\r\n").unwrap();
            fs::write(p.join("Skyrim.ini"), "[General]\r\n").unwrap();
            fs::write(p.join(r"My Games\Skyrim.ini"), "not a profile file").unwrap();
        };
        mk("2026-11-14_10-43-12", "+A\r\n+B\r\n");
        mk("2026-11-14_10-43-12_2", "+A\r\n-B\r\n");
        mk("2026-11-13_09-00-00", "+A\r\n+B\r\n+C\r\n");
        mk("2026-11-14_12-00-00", "+X\r\n+Y\r\n+Z\r\n"); // another profile
        fs::create_dir_all(backups.join("notes")).unwrap();
        fs::create_dir_all(backups.join("2026-11-14_13-00-00")).unwrap(); // empty
        let log = format!(
            "[2026-11-14 10:43:12] profile backup (launch): {}\n\
             [2026-11-14 10:43:12] profile backup (mods on/off): {}\n\
             [2026-11-13 09:00:00] profile backup (install): D:\\elsewhere\\2026-11-13_09-00-00\n",
            backups.join("2026-11-14_10-43-12").display(),
            backups.join("2026-11-14_10-43-12_2").display()
        );
        let reasons = backup_reasons(&log, &backups);
        assert_eq!(reasons.len(), 2, "{reasons:?}");
        // The first DXMod builds logged no reason: a backup right before a Root deployment
        // was a launch's, another one stays unknown.
        let old = format!(
            "[2026-11-14 08:08:40] profile backup: {}\n\
             [2026-11-14 08:08:41] Root deployed: 1256 linked, 0 copied, 0 backed up, warnings []\n\
             [2026-11-14 09:00:00] profile backup: {}\n\
             [2026-11-14 09:00:01] something else\n",
            backups.join("2026-11-14_08-08-40").display(),
            backups.join("2026-11-14_09-00-00").display()
        );
        let old = backup_reasons(&old, &backups);
        assert_eq!(old.len(), 1, "{old:?}");
        assert_eq!(
            old.get("2026-11-14_08-08-40").map(String::as_str),
            Some(reason::LAUNCH)
        );
        let store = Store::new(d.join(r"inst\dxmod\timeline"));
        let mut n = 0;
        let got = import(
            &store,
            &backups,
            &reasons,
            "Default",
            Some(b"+A\r\n+B\r\n+New\r\n"),
            &mut |ms| {
                n += 1;
                format!("ev-{ms}-{n}")
            },
        )
        .unwrap();
        let titles: Vec<(&str, TimelineEventKind)> = got
            .events
            .iter()
            .map(|e| (e.title.as_str(), e.kind))
            .collect();
        assert_eq!(
            titles,
            [
                ("Резервная копия профиля", TimelineEventKind::Manual),
                ("Копия перед запуском игры", TimelineEventKind::Manual),
                (
                    "Копия перед включением или выключением модов",
                    TimelineEventKind::Enable
                ),
            ]
        );
        assert_eq!(
            got.events[0].detail.as_deref(),
            Some("Самая ранняя сохранённая копия профиля")
        );
        assert_eq!(got.events[1].detail.as_deref(), Some("убран «C»"));
        assert_eq!(got.events[2].detail.as_deref(), Some("выключен «B»"));
        assert!(got.events.iter().all(|e| {
            e.source
                .as_deref()
                .is_some_and(|s| s.starts_with("backup:"))
        }));
        assert!(got.events[0].ms < got.events[1].ms);
        assert_eq!(got.skipped.len(), 2, "{:?}", got.skipped);
        // The snapshot is the backup, partial, without the My Games copy.
        let st = load_state(&store, got.events[2].snapshot.as_ref().unwrap()).unwrap();
        assert!(st.partial && st.mods.is_none());
        assert_eq!(st.files.len(), 3);
        assert_eq!(st.file("modlist.txt"), Some(&b"+A\r\n-B\r\n"[..]));
        // The backup folders are untouched.
        assert!(
            backups
                .join(r"2026-11-14_10-43-12\My Games\Skyrim.ini")
                .is_file()
        );
        let _ = fs::remove_dir_all(&d);
    }
}
