//! «Поднять уровень»: `planLevelUp` and `applyLevelUp` (see `doryx_insight::ess::level`).
//!
//! DXMod adds the player's real XP to a NEW copy of the save; the original is never changed.
//! The new save gets the next free number and EXACTLY the game's own name format,
//! `Save<N>_<the original's fields after "Save<M>_">.ess` (ASCII only), with no field of
//! DXMod's own: the game reads the character's ID from the file name, and an extra field
//! (`…_DXModLv5`, 16.11) made it read `00000000`, so the next in-game save left the character's
//! group in the load menu. A byte copy of the original's `.skse` goes with it, and DXMod's
//! marker lives in a record next to the save, `<stem>.dxmod.json`
//! (`{kind:"levelup", source, targetLevel, xpAdded, sha256, createdAt}`; the save doctor's
//! clean records live in `dxmod\saves-backup\<profile>\` and have no `kind`). Writing is
//! crash-safe, like the save doctor's:
//!
//! 1. everything is computed and checked in memory (the patched file parses again, only the two
//!    XP fields differ, the new XP is read back);
//! 2. the journal (`op = "levelup"`, stage `prepare`) names the temp files, the new files and
//!    their SHA-256; the temp `.ess`, `.skse` and record are written next to the save and
//!    flushed;
//! 3. the journal says `commit`; the `.skse`, then the `.ess` are renamed to their new names
//!    WITHOUT ever replacing a file (`MoveFileExW` without `REPLACE_EXISTING`), so the save
//!    shows up in the game only once it is complete; then the record (DXMod's own file, so a
//!    stale record of that name is replaced);
//! 4. a «Машина времени» note is recorded and the journal goes.
//!
//! A power cut before 3 leaves only temp files, which the next start removes; after it, the
//! next start finishes the renames (each only while its SHA-256 is the recorded one). A record
//! whose save is gone (trashed by hand, overwritten in the game) is ignored and removed.
//! Saves made before the record existed are still recognized by their old `_DXModLv<T>` name,
//! and a level-up save renamed since gets its record from the «Машина времени» note (the
//! level-up is computed again from the note's source save and matched by SHA-256).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Local, SecondsFormat};
use doryx_insight::ess::{self, Ess, SaveFacts, level};
use serde::{Deserialize, Serialize};

use super::{
    HashState, Journal, Loc, hash_state, hex, io_err, lock, rename_no_replace, skse_of, test_hooks,
    why, write_durable_tmp,
};
use crate::api::{LevelUpPlan, SaveHealth, SaveInfo, SaveLevelUp};
use crate::error::{AppError, AppResult};
use crate::ru;
use crate::state::Core;
use crate::timeline::store::{durable_rename, write_durable};

/// The journal's operation name.
pub(super) const OP: &str = "levelup";
/// The record's `kind`.
pub(super) const KIND: &str = "levelup";
/// The «Машина времени» note of a level-up (the title goes on with the new save's stem).
const NOTE_TITLE: &str = "Сейв с повышением уровня: ";
/// The plan's warning for a source whose name is not the game's.
pub(super) const NAME_WARNING: &str = "Имя исходного сейва не в формате игры — в меню загрузки \
     новый сейв может оказаться отдельно от персонажа.";

/// The record of a level-up save, `<save folder>\<stem>.dxmod.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Record {
    /// Always [`KIND`].
    pub kind: String,
    /// The source save's file name (`Save41_….ess`).
    pub source: String,
    pub target_level: u32,
    pub xp_added: u64,
    /// SHA-256 of the `.ess` DXMod wrote.
    pub sha256: String,
    /// Local ISO time.
    pub created_at: String,
}

/// `<dir>\<stem>.dxmod.json` of a save.
pub(super) fn record_path(save: &Path) -> PathBuf {
    save.with_extension("dxmod.json")
}

/// The level-up record of a save (another kind, or an unreadable file: `None`).
pub(super) fn read_record(save: &Path) -> Option<Record> {
    let r: Record = serde_json::from_slice(&std::fs::read(record_path(save)).ok()?).ok()?;
    (r.kind == KIND).then_some(r)
}

/// Whether the fields after `Save<N>_` are the game's own: `<8 hex>_<digit>_<hex name>_<location>_
/// <6 digits>_<14 digits>_<digits>_<digits>`. The game's locations have no `_`, but the
/// fields are counted from both ends, so one with `_` still passes.
pub(super) fn game_format(tail: &str) -> bool {
    let f: Vec<&str> = tail.split('_').collect();
    if f.len() < 8 {
        return false;
    }
    let hex = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit());
    let digits = |s: &str, n: Option<usize>| {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && n.is_none_or(|n| s.len() == n)
    };
    let n = f.len();
    let location = &f[3..n - 4];
    f[0].len() == 8
        && hex(f[0])
        && digits(f[1], Some(1))
        && hex(f[2])
        && location.iter().all(|p| !p.is_empty())
        && digits(f[n - 4], Some(6))
        && digits(f[n - 3], Some(14))
        && digits(f[n - 2], None)
        && digits(f[n - 1], None)
}

/// The target level of an old DXMod name `…_DXModLv<T>` (before the record existed).
pub(super) fn legacy_target(stem: &str) -> Option<u32> {
    let at = stem.to_ascii_lowercase().rfind("_dxmodlv")?;
    let t = &stem[at + "_dxmodlv".len()..];
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse().ok()
}

/// `levelUp` of a save: its record, else its old `_DXModLv<T>` name. `others` = (file, header
/// save number) of the folder's saves: the source of an old name is the save with the same
/// fields and header number (the header is the source's copy), else `Save<number>`.
pub(super) fn level_up_of(
    save: &Path,
    records: &HashSet<String>,
    number: Option<u32>,
    others: &[(PathBuf, Option<u32>)],
) -> Option<SaveLevelUp> {
    let stem = save.file_stem()?.to_string_lossy().into_owned();
    let rec_name = format!("{stem}.dxmod.json").to_lowercase();
    if records.contains(&rec_name)
        && let Some(r) = read_record(save)
    {
        return Some(SaveLevelUp {
            source: r.source,
            target_level: r.target_level,
        });
    }
    let target = legacy_target(&stem)?;
    let tail = tail_of(&stem);
    let source = others
        .iter()
        .find(|(p, n)| {
            p != save
                && *n == number
                && legacy_target(&p.file_stem().unwrap_or_default().to_string_lossy()).is_none()
                && tail_of(&p.file_stem().unwrap_or_default().to_string_lossy()) == tail
        })
        .and_then(|(p, _)| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .or_else(|| number.map(|n| format!("Save{n}")))
        .unwrap_or_default();
    Some(SaveLevelUp {
        source,
        target_level: target,
    })
}

/// The save number of a manual save's file name `Save<N>_…`. Autosaves and quicksaves
/// (`Autosave<N>_`, `Quicksave<N>_`) give `None`: their N is a slot (0–3), not a save number,
/// and their real number is in the header, which [`new_save_path`] takes into account anyway.
fn number_of(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let rest = lower.strip_prefix("save")?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || !rest[digits.len()..].starts_with('_') {
        return None;
    }
    digits.parse().ok()
}

/// The fields after `<prefix><N>_` of a game-made name (or the whole stem), ASCII only, without
/// DXMod's own trailing `_DXModLv<T>` (a DXMod save levelled again gets one tag, not a chain).
fn tail_of(stem: &str) -> String {
    let letters = stem.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let digits = stem[letters..].chars().take_while(|c| c.is_ascii_digit()).count();
    let rest = if letters > 0 && digits > 0 && stem[letters + digits..].starts_with('_') {
        &stem[letters + digits + 1..]
    } else {
        stem
    };
    let mut tail: String = rest
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    // ASCII only from here, so byte offsets are char offsets.
    while let Some(at) = tail.to_ascii_lowercase().rfind("dxmodlv") {
        let level = &tail[at + "dxmodlv".len()..];
        let tagged = !level.is_empty() && level.bytes().all(|b| b.is_ascii_digit());
        if !tagged || (at > 0 && tail.as_bytes()[at - 1] != b'_') {
            break;
        }
        tail.truncate(at.saturating_sub(1));
    }
    tail
}

/// The new save's path: exactly the game's `Save<N>_<tail>.ess` (no field of DXMod's own) with
/// N above every save number in the folder and above the source's header number, and neither
/// the `.ess` nor the `.skse` taken.
fn new_save_path(dir: &Path, source: &Path, header_number: u32) -> PathBuf {
    let mut n = header_number;
    for p in super::ess_files(dir) {
        if let Some(k) = p.file_name().and_then(|s| number_of(&s.to_string_lossy())) {
            n = n.max(k);
        }
    }
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let tail = tail_of(&stem);
    loop {
        n += 1;
        let name = if tail.is_empty() {
            format!("Save{n}.ess")
        } else {
            format!("Save{n}_{tail}.ess")
        };
        let p = dir.join(name);
        if !p.exists() && !skse_of(&p).exists() && !foreign_record(&p) {
            return p;
        }
    }
}

/// A `.dxmod.json` at a save's name that is not a level-up record (another kind, or not
/// readable): that name is taken, so the commit (which replaces a stale level-up record) never
/// overwrites it.
fn foreign_record(save: &Path) -> bool {
    record_path(save).exists() && read_record(save).is_none()
}

/// Whether `name` is a temp file `write_durable` left behind for a record next to the saves
/// (`.<stem>.dxmod.json.dxmod-tmp.<pid>.<n>`), not of this process (it may be writing it now).
fn record_tmp_leftover(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('.') else {
        return false;
    };
    let Some((record, tail)) = rest.rsplit_once(".dxmod-tmp.") else {
        return false;
    };
    let Some((pid, n)) = tail.split_once('.') else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    record.len() > ".dxmod.json".len()
        && record.to_ascii_lowercase().ends_with(".dxmod.json")
        && digits(pid)
        && digits(n)
        && pid != std::process::id().to_string()
}

/// Whether the source's name is the game's (its fields after `<prefix><N>_`).
fn source_in_game_format(source: &Path) -> bool {
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let letters = stem.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let digits = stem[letters..].chars().take_while(|c| c.is_ascii_digit()).count();
    letters > 0 && digits > 0 && stem[letters + digits..].starts_with('_') && game_format(&tail_of(&stem))
}

/// Everything about a level-up, computed in memory.
struct Prepared {
    up: level::LevelUp,
    bytes: Vec<u8>,
    facts: SaveFacts,
}

fn prepare(data: Vec<u8>, target: u32) -> Result<Prepared, String> {
    let ess = Ess::parse(data).map_err(|e| format!("Сейв не читается: {e}."))?;
    let player = level::locate_player_xp(&ess).map_err(|e| e.to_string())?;
    let up = level::plan(&player, target).map_err(|e| e.to_string())?;
    let bytes = level::write(&ess, &up).map_err(|e| e.to_string())?;
    level::verify(&ess, &bytes, &up)
        .map_err(|e| format!("Новый сейв не прошёл проверку ({e}) — ничего не записано."))?;
    drop(ess);
    let again = Ess::parse(bytes.clone()).map_err(|e| format!("Новый сейв не читается: {e}."))?;
    let facts = SaveFacts::of(&again);
    Ok(Prepared { up, bytes, facts })
}

fn warnings(levels: u32, number: u32, new_name: &str, has_skse: bool, game_name: bool) -> Vec<String> {
    let mut w = vec![
        format!(
            "Ваш сейв не меняется: DXMod создаст рядом новый — {new_name}{}.",
            if has_skse { " (с копией его .skse)" } else { "" }
        ),
        format!(
            "Уровни поднимаются в меню навыков по одному: загрузите новый сейв, откройте меню \
             навыков (Tab → Навыки), и игра предложит повысить уровень {} — каждый раз выбор \
             здоровья, магии или запаса сил и очко перка, как при обычной игре.",
            ru::count(levels as usize, ["раз", "раза", "раз"])
        ),
        "После повышений сохранитесь в новую ячейку.".to_string(),
        // The header is copied (only the XP changes), so the game's list shows it as the
        // original.
        format!(
            "В меню загрузки игры новый сейв выглядит точно как исходный: «Сохранение {number}», \
             тот же уровень, место и время. Узнать его можно так: после загрузки откройте меню \
             навыков — у нового сейва игра сразу предложит повысить уровень."
        ),
    ];
    if !game_name {
        w.push(NAME_WARNING.into());
    }
    if !has_skse {
        w.push(
            "У исходного сейва нет файла .skse — новый тоже будет без него, как исходный.".into(),
        );
    }
    w
}

impl Core {
    /// `planLevelUp`: nothing is written.
    pub fn plan_level_up(&self, file: &str, target_level: u32) -> AppResult<LevelUpPlan> {
        self.wait_ready();
        let (loc, p) = self.saves_target(file)?;
        self.saves_repair(&loc);
        let mut plan = LevelUpPlan {
            file: p.to_string_lossy().into_owned(),
            current_level: 0,
            current_xp: 0.0,
            threshold: 0.0,
            target_level,
            xp_to_add: 0,
            new_xp: 0.0,
            level_ups: 0,
            new_file: String::new(),
            warnings: Vec::new(),
            blocked: None,
        };
        let data = match std::fs::read(&p) {
            Ok(d) => d,
            Err(e) => {
                plan.blocked = Some(format!("Сейв не читается: {}.", why(&e)));
                return Ok(plan);
            }
        };
        let header = match ess::parse_header(&data) {
            Ok(h) => h,
            Err(e) => {
                plan.blocked = Some(format!("Сейв не читается: {e}."));
                return Ok(plan);
            }
        };
        plan.current_level = header.level;
        plan.current_xp = header.cur_xp as f64;
        plan.threshold = header.lvl_xp as f64;
        // Nothing is added until the plan holds: the new save would have the same XP.
        plan.new_xp = plan.current_xp;
        if header.level >= level::MAX_LEVEL {
            // No new save can exist for this character: no file name for it.
            plan.blocked = Some(level::max_level_reached(header.level).to_string());
            return Ok(plan);
        }
        let new_path = new_save_path(&loc.dir, &p, header.save_number);
        plan.new_file = new_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let found = Ess::parse(data)
            .map_err(|e| format!("Сейв не читается: {e}."))
            .and_then(|ess| level::locate_player_xp(&ess).map_err(|e| e.to_string()));
        let up = found.and_then(|px| level::plan(&px, target_level).map_err(|e| e.to_string()));
        match up {
            Ok(up) => {
                plan.xp_to_add = up.xp_to_add;
                plan.new_xp = up.new_xp as f64;
                plan.level_ups = up.level_ups();
                plan.warnings = warnings(
                    plan.level_ups,
                    header.save_number,
                    &plan.new_file,
                    skse_of(&p).is_file(),
                    source_in_game_format(&p),
                );
            }
            Err(e) => plan.blocked = Some(e),
        }
        if plan.blocked.is_none() {
            plan.blocked = self.saves_refusal(&loc).or_else(|| self.saves_pending(&loc));
        }
        if plan.blocked.is_some() {
            // Nothing will be created: no file name and no notes about
            // a new save.
            plan.new_file.clear();
            plan.warnings.clear();
        }
        Ok(plan)
    }

    /// `applyLevelUp`: writes the NEW save (and a copy of the `.skse`) and returns it.
    pub fn apply_level_up(self: &Arc<Self>, file: &str, target_level: u32) -> AppResult<SaveInfo> {
        self.wait_ready();
        let (loc, p) = self.saves_target(file)?;
        let _op = lock(&self.saves.op);
        self.saves_writable_locked(&loc)?;
        let data = std::fs::read(&p).map_err(|e| {
            io_err("сейв не читается (занят другой программой?) — повторите позже", why(&e))
        })?;
        let old_hash = hex(&data);
        let header = ess::parse_header(&data).map_err(|e| AppError::new(format!("Сейв не читается: {e}.")))?;
        let prepared = prepare(data, target_level).map_err(AppError::new)?;
        let skse = skse_of(&p);
        let skse_data = match std::fs::read(&skse) {
            Ok(d) => Some(d),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                return Err(io_err(".skse не читается (занят другой программой?) — повторите позже", why(&e)));
            }
        };
        let new = new_save_path(&loc.dir, &p, header.save_number);
        let new_name = new.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let new_stem = new.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let tmp = p.with_file_name(format!(".{new_name}.dxmod-levelup.tmp"));
        let skse_tmp = skse_data.as_ref().map(|_| {
            p.with_file_name(format!(
                ".{}.dxmod-levelup.tmp",
                skse_of(&new).file_name().unwrap_or_default().to_string_lossy()
            ))
        });
        let new_hash = hex(&prepared.bytes);
        let skse_hash = skse_data.as_ref().map(|d| hex(d));
        let up = &prepared.up;
        // DXMod's marker: the record next to the new save (never a field in its name).
        let record = Record {
            kind: KIND.into(),
            source: p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            target_level: up.target,
            xp_added: up.xp_to_add,
            sha256: new_hash.clone(),
            created_at: Local::now().to_rfc3339_opts(SecondsFormat::Secs, false),
        };
        let record_bytes = serde_json::to_vec_pretty(&record)
            .map_err(|e| AppError::new(format!("Запись о новом сейве не составлена: {e}.")))?;
        let record_tmp = p.with_file_name(format!(
            ".{}.dxmod-levelup.tmp",
            record_path(&new).file_name().unwrap_or_default().to_string_lossy()
        ));
        let record_hash = hex(&record_bytes);
        let mut j = Journal {
            op: OP.into(),
            stage: "prepare".into(),
            save: new.clone(),
            profile: loc.profile.clone(),
            tmp: Some(tmp.clone()),
            skse_tmp: skse_tmp.clone(),
            skse_hash: skse_hash.clone(),
            record_tmp: Some(record_tmp.clone()),
            record_hash: Some(record_hash.clone()),
            original: Some(p.clone()),
            old_hash: old_hash.clone(),
            new_hash: new_hash.clone(),
            title: format!("Сейв с повышением уровня: {new_stem}"),
            detail: Some(format!(
                "из {stem}: уровень {} → {} (+{} опыта, было {} из {}); игра предложит {} в \
                 меню навыков",
                up.player.level,
                up.target,
                up.xp_to_add,
                up.player.xp,
                up.player.threshold,
                ru::count(up.level_ups() as usize, ["повышение", "повышения", "повышений"])
            )),
            ..Journal::default()
        };
        self.saves_journal_write(&loc, &j)?;
        test_hooks::power_cut("levelup:prepared")?;
        let r = (|| -> AppResult<()> {
            write_durable_tmp(&tmp, &prepared.bytes)?;
            if let (Some(t), Some(d)) = (&skse_tmp, &skse_data) {
                write_durable_tmp(t, d)?;
            }
            write_durable_tmp(&record_tmp, &record_bytes)?;
            test_hooks::power_cut("levelup:tmp")?;
            if !hash_state(&record_tmp).is(&record_hash) {
                return Err(AppError::new("Запись о новом сейве записалась с ошибкой — ничего не создано."));
            }
            if !hash_state(&tmp).is(&new_hash) {
                return Err(AppError::new("Новый сейв записался с ошибкой — ничего не создано."));
            }
            if let (Some(t), Some(h)) = (&skse_tmp, &skse_hash)
                && !hash_state(t).is(h)
            {
                return Err(AppError::new("Копия .skse записалась с ошибкой — ничего не создано."));
            }
            if !hash_state(&p).is(&old_hash) {
                return Err(AppError::new("Сейв изменился во время работы — ничего не создано."));
            }
            Ok(())
        })();
        if let Err(e) = r {
            if !test_hooks::is_power_cut(&e) {
                self.saves_rollback(&loc, &j);
            }
            return Err(e);
        }
        j.stage = "commit".into();
        self.saves_journal_write(&loc, &j)?;
        test_hooks::power_cut("levelup:commit")?;
        if let Err(e) = self.levelup_commit(&loc, &mut j) {
            if test_hooks::is_power_cut(&AppError::new(e.clone())) {
                return Err(AppError::new(e));
            }
            return Err(AppError::new(format!(
                "Новый сейв не создан до конца: {e} (DXMod доведёт это при следующем обращении к \
                 сейвам)."
            )));
        }
        test_hooks::power_cut("levelup:renamed")?;
        self.saves_finish(&loc, &j);
        self.saves_store_facts(&new, prepared.facts);
        self.levelup_result(&loc, &new)
    }

    /// The commit: `.skse`, then `.ess`, each renamed to its new name without replacing
    /// anything (already there with the recorded SHA-256 = done before a power cut); then the
    /// record (DXMod's own file: a stale record of that name is replaced; a lost temp record
    /// leaves the complete save without it, never undoes it).
    fn levelup_commit(&self, loc: &Loc, j: &mut Journal) -> Result<(), String> {
        self.levelup_commit_save(loc, j)?;
        test_hooks::power_cut("levelup:ess").map_err(|e| e.0)?;
        let (Some(t), Some(h)) = (j.record_tmp.clone(), j.record_hash.clone()) else {
            return Ok(());
        };
        let dst = record_path(&j.save);
        match (hash_state(&dst), hash_state(&t)) {
            (HashState::Is(x), _) if x == h => {
                let _ = std::fs::remove_file(&t);
            }
            (HashState::Unreadable(e), _) | (_, HashState::Unreadable(e)) => {
                self.saves_journal_reason(loc, j, e.clone());
                return Err(e);
            }
            (_, HashState::Is(x)) if x == h => {
                if let Err(e) = durable_rename(&t, &dst) {
                    let r = format!("{} не встал на место: {}", dst.display(), why(&e));
                    self.saves_journal_reason(loc, j, r.clone());
                    return Err(r);
                }
            }
            _ => {
                self.log(&format!(
                    "saves: the record of {} is lost (its temp file is gone or changed); the save is complete",
                    j.save.display()
                ));
                let _ = std::fs::remove_file(&t);
            }
        }
        Ok(())
    }

    /// The `.skse` and `.ess` of the commit.
    fn levelup_commit_save(&self, loc: &Loc, j: &mut Journal) -> Result<(), String> {
        let mut steps: Vec<(PathBuf, PathBuf, String)> = Vec::new();
        if let (Some(t), Some(h)) = (&j.skse_tmp, &j.skse_hash) {
            steps.push((t.clone(), skse_of(&j.save), h.clone()));
        }
        if let Some(t) = &j.tmp {
            steps.push((t.clone(), j.save.clone(), j.new_hash.clone()));
        }
        for (k, (tmp, dst, h)) in steps.iter().enumerate() {
            match (hash_state(dst), hash_state(tmp)) {
                (HashState::Is(x), _) if &x == h => {}
                (HashState::Is(_), _) => {
                    let r = format!(
                        "файл {} уже существует и он не от DXMod — его DXMod не заменяет",
                        dst.display()
                    );
                    self.saves_journal_reason(loc, j, r.clone());
                    return Err(r);
                }
                (HashState::Unreadable(e), _) | (_, HashState::Unreadable(e)) => {
                    self.saves_journal_reason(loc, j, e.clone());
                    return Err(e);
                }
                (HashState::Missing, HashState::Is(x)) if &x == h => {
                    test_hooks::before_rename(dst);
                    if let Err(e) = rename_no_replace(tmp, dst) {
                        let r = format!("{} не встал на место: {}", dst.display(), why(&e));
                        self.saves_journal_reason(loc, j, r.clone());
                        return Err(r);
                    }
                }
                (HashState::Missing, _) => {
                    let r = format!("временный файл {} пропал или изменился", tmp.display());
                    self.saves_journal_reason(loc, j, r.clone());
                    return Err(r);
                }
            }
            if k == 0 && steps.len() == 2 {
                test_hooks::power_cut("levelup:skse").map_err(|e| e.0)?;
            }
        }
        Ok(())
    }

    /// Repairs an interrupted level-up (journal op `levelup`): `prepare` → the temp files go;
    /// `commit` → the renames are finished (a temp file that is gone or changed, or a foreign
    /// file at the new name, ends it without creating anything more).
    pub(super) fn levelup_repair(&self, loc: &Loc, mut j: Journal) {
        if j.stage != "commit" {
            self.saves_rollback(loc, &j);
            self.log(&format!("saves: interrupted level-up to {} rolled back", j.save.display()));
            return;
        }
        match self.levelup_commit(loc, &mut j) {
            Ok(()) => {
                j.title.push_str(" (доведено после сбоя)");
                self.saves_finish(loc, &j);
            }
            Err(e) if e.contains("пропал") || e.contains("не от DXMod") => {
                // Nothing more can be done safely: tidy up, record what is there.
                self.log(&format!("saves: level-up to {} not finished: {e}", j.save.display()));
                if !hash_state(&j.save).is(&j.new_hash) {
                    j.title = format!(
                        "Сейв с повышением уровня не создан: {}",
                        j.save.file_stem().unwrap_or_default().to_string_lossy()
                    );
                    j.detail = Some(e);
                    // A .skse that was already renamed for it stays (never deleted); the note says so.
                    if skse_of(&j.save).is_file()
                        && let Some(d) = j.detail.as_mut()
                    {
                        d.push_str(&format!(
                            "; его .skse остался: {}",
                            skse_of(&j.save).display()
                        ));
                    }
                    j.save = PathBuf::new();
                }
                self.saves_finish(loc, &j);
            }
            // In use or another transient cause: the journal stays with the reason.
            Err(_) => {}
        }
    }

    /// The new save's `SaveInfo`, after sending the whole list.
    fn levelup_result(self: &Arc<Self>, loc: &Loc, new: &Path) -> AppResult<SaveInfo> {
        let list = self.saves_infos(loc);
        self.saves_emit(&list);
        if list.iter().any(|s| s.health == SaveHealth::Unknown) {
            self.saves_scan_start();
        }
        list.into_iter()
            .find(|s| super::same_path(Path::new(&s.file), new))
            .ok_or_else(|| AppError::new(format!("Новый сейв {} не виден в папке сейвов.", new.display())))
    }

    /// Temp files of records that a power cut left next to the saves (only DXMod's own pattern,
    /// see [`record_tmp_leftover`]): removed.
    pub(super) fn levelup_tmp_tidy(&self, loc: &Loc) {
        let Ok(rd) = std::fs::read_dir(&loc.dir) else {
            return;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if record_tmp_leftover(&name) && e.path().is_file() {
                match std::fs::remove_file(e.path()) {
                    Ok(()) => self.log(&format!("saves: leftover temp file removed: {name}")),
                    Err(err) => self.log(&format!("saves: leftover temp file {name} not removed: {err}")),
                }
            }
        }
    }

    /// Records whose save is gone (trashed by hand, overwritten in the game): removed. Only
    /// level-up records, and only while no write is unfinished (a level-up that a power cut
    /// interrupted is finished first).
    pub(super) fn levelup_tidy(&self, loc: &Loc) {
        if orphan_records(&loc.dir).is_empty() {
            return;
        }
        let _op = lock(&self.saves.op);
        if Self::saves_journal_path(loc).is_file() {
            return;
        }
        for r in orphan_records(&loc.dir) {
            match std::fs::remove_file(&r) {
                Ok(()) => self.log(&format!("saves: level-up record without its save removed: {}", r.display())),
                Err(e) => self.log(&format!("saves: level-up record {} not removed: {e}", r.display())),
            }
        }
    }

    /// Level-up saves made before the record existed and renamed since (their old
    /// `_DXModLv<T>` name gone, e.g. to the game's own format): each «Машина времени» note of a
    /// level-up is computed again from the note's source save (the writer is deterministic), and
    /// a save of the same size without a record whose SHA-256 is the result gets its record.
    /// Each note once per run of DXMod; not while the game or MO2 runs (the next scan does it).
    /// Returns `false` when it has to be tried again.
    pub(super) fn levelup_migrate(&self, loc: &Loc) -> bool {
        if self.saves_refusal(loc).is_some() {
            return false;
        }
        let notes: Vec<(String, String, Note)> = self
            .timeline_all_events()
            .into_iter()
            .filter_map(|e| {
                let n = parse_note(&e.title, e.detail.as_deref()?)?;
                Some((e.id, e.at, n))
            })
            .collect();
        let mut all = true;
        for (id, at, n) in notes {
            if lock(&self.saves.migrated).contains(&id) {
                continue;
            }
            if self.levelup_migrate_one(loc, &at, &n) {
                lock(&self.saves.migrated).insert(id);
            } else {
                all = false;
            }
        }
        all
    }

    /// One note (see [`Core::levelup_migrate`]); `false` = try again later.
    fn levelup_migrate_one(&self, loc: &Loc, at: &str, n: &Note) -> bool {
        let source = loc.dir.join(format!("{}.ess", n.source_stem));
        let Some(st) = super::stamp_of(&source) else {
            return true; // the source is gone: nothing to compute from
        };
        let candidates = |dir: &Path| -> Vec<PathBuf> {
            super::ess_files(dir)
                .into_iter()
                .filter(|p| {
                    !super::same_path(p, &source)
                        && super::stamp_of(p).is_some_and(|s| s.0 == st.0)
                        && !record_path(p).exists()
                })
                .collect()
        };
        if candidates(&loc.dir).is_empty() {
            return true;
        }
        let Ok(data) = std::fs::read(&source) else {
            return false;
        };
        let Ok(prepared) = prepare(data, n.target) else {
            return true; // the source is not what it was (or no longer levels up)
        };
        if prepared.up.xp_to_add != n.xp {
            return true;
        }
        let want = hex(&prepared.bytes);
        drop(prepared);
        let _op = lock(&self.saves.op);
        if Self::saves_journal_path(loc).is_file() {
            return false;
        }
        for c in candidates(&loc.dir) {
            match hash_state(&c) {
                HashState::Is(h) if h == want => {}
                HashState::Unreadable(_) => return false,
                _ => continue,
            }
            let rec = Record {
                kind: KIND.into(),
                source: format!("{}.ess", n.source_stem),
                target_level: n.target,
                xp_added: n.xp,
                sha256: want.clone(),
                created_at: at.to_string(),
            };
            let Ok(data) = serde_json::to_vec_pretty(&rec) else { continue };
            match write_durable(&record_path(&c), &data) {
                Ok(()) => self.log(&format!(
                    "saves: level-up record written for {} (the «Машина времени» note of {}, same SHA-256)",
                    c.display(),
                    n.source_stem
                )),
                Err(e) => {
                    self.log(&format!("saves: level-up record for {} not written: {e}", c.display()));
                    return false;
                }
            }
        }
        true
    }
}

/// A level-up note of «Машина времени»: «из <source>: уровень A → T (+X опыта, …».
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Note {
    pub source_stem: String,
    pub target: u32,
    pub xp: u64,
}

pub(super) fn parse_note(title: &str, detail: &str) -> Option<Note> {
    title.strip_prefix(NOTE_TITLE)?;
    let rest = detail.strip_prefix("из ")?;
    let (source, rest) = rest.split_once(": уровень ")?;
    let (_, rest) = rest.split_once(" → ")?;
    let num = |s: &str| s.chars().take_while(char::is_ascii_digit).collect::<String>();
    let target: u32 = num(rest).parse().ok()?;
    let (_, rest) = rest.split_once("(+")?;
    let xp: u64 = num(rest).parse().ok()?;
    (!source.is_empty()).then(|| Note {
        source_stem: source.to_string(),
        target,
        xp,
    })
}

/// Level-up records of a folder whose `.ess` is gone.
fn orphan_records(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let Some(stem) = name
                        .len()
                        .checked_sub(".dxmod.json".len())
                        .filter(|&k| name.is_char_boundary(k) && name[k..].eq_ignore_ascii_case(".dxmod.json"))
                        .map(|k| name[..k].to_string())
                    else {
                        return false;
                    };
                    let save = dir.join(format!("{stem}.ess"));
                    !save.exists()
                        && std::fs::read(p)
                            .ok()
                            .and_then(|d| serde_json::from_slice::<Record>(&d).ok())
                            .is_some_and(|r| r.kind == KIND)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_keep_the_game_format() {
        assert_eq!(number_of("Save41_2ABE283C_0_D0_Riverwood_000141_20261113235104_2_1.ess"), Some(41));
        assert_eq!(number_of("save7_x.ess"), Some(7));
        assert_eq!(number_of("Save_x.ess"), None);
        assert_eq!(number_of("quicksave.ess"), None);
        // Autosave / quicksave slots are not save numbers.
        assert_eq!(number_of("Autosave3_2ABE283C_0_AB_X_000001_20261113235104_1_1.ess"), None);
        assert_eq!(number_of("Quicksave0_2ABE283C_0_AB_X_000001_20261113235104_1_1.ess"), None);
        assert_eq!(
            tail_of("Save41_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000141_20261113235104_2_1"),
            "2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000141_20261113235104_2_1"
        );
        assert_eq!(tail_of("Quicksave0_2ABE283C_0_AB_X_000001_20261113235104_1_1"), "2ABE283C_0_AB_X_000001_20261113235104_1_1");
        assert_eq!(tail_of("Мой сейв 1"), "1");
        assert_eq!(tail_of("my save"), "mysave");
        // A DXMod save levelled again: one tag, never a chain.
        let src = "Save42_2ABE283C_0_D09BD183_RiverwoodTrader_000141_20261113235104_2_1_DXModLv5";
        assert_eq!(
            tail_of(src),
            "2ABE283C_0_D09BD183_RiverwoodTrader_000141_20261113235104_2_1"
        );
        assert_eq!(tail_of("Save9_x_DXModLv5_DXModLv6"), "x", "an old chain goes too");
        assert_eq!(tail_of("Save8_dxmodlv12"), "", "only the tag");
        // Not DXMod's tag: kept.
        assert_eq!(tail_of("Save8_x_DXModLv"), "x_DXModLv");
        assert_eq!(tail_of("Save8_x_DXModLv5a"), "x_DXModLv5a");
        assert_eq!(tail_of("Save8_xDXModLv5"), "xDXModLv5");

        let dir = std::env::temp_dir().join(format!("dxmod-levelup-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The owner's 16.11: Save41 → the game's own format, no DXMod field (the game read the
        // character ID 00000000 from «…_2_1_DXModLv5»).
        let s41 = "Save41_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000141_20261113235104_2_1";
        let source = dir.join(format!("{s41}.ess"));
        std::fs::write(&source, "x").unwrap();
        let next = new_save_path(&dir, &source, 41);
        assert_eq!(
            next.file_name().unwrap().to_string_lossy(),
            "Save42_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000141_20261113235104_2_1.ess"
        );
        assert!(source_in_game_format(&source));
        // An old DXMod save levelled again: its tag goes, the name is the game's.
        let old = dir.join(format!("{src}.ess"));
        std::fs::write(&old, "x").unwrap();
        let next = new_save_path(&dir, &old, 42);
        assert_eq!(
            next.file_name().unwrap().to_string_lossy(),
            "Save43_2ABE283C_0_D09BD183_RiverwoodTrader_000141_20261113235104_2_1.ess"
        );
        assert!(source_in_game_format(&old), "the old tag is not a field of the game's name");
        // A taken number (its .skse alone) is skipped; a name without fields stays «Save<N>».
        std::fs::write(dir.join("Save43.skse"), "x").unwrap();
        let mine = dir.join("Мой сейв.ess");
        std::fs::write(&mine, "x").unwrap();
        assert_eq!(new_save_path(&dir, &mine, 1).file_name().unwrap().to_string_lossy(), "Save44.ess");
        std::fs::write(dir.join("Save44.skse"), "x").unwrap();
        assert_eq!(new_save_path(&dir, &mine, 1).file_name().unwrap().to_string_lossy(), "Save45.ess");
        assert!(!source_in_game_format(&mine));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn foreign_records_take_the_name_and_only_dxmod_temp_files_are_leftovers() {
        let dir = std::env::temp_dir().join(format!("dxmod-levelup-foreign-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("Save41_2ABE283C_0_AB_Tamriel_000141_20261113235104_2_1.ess");
        std::fs::write(&source, "x").unwrap();
        let name = |n: u32| format!("Save{n}_2ABE283C_0_AB_Tamriel_000141_20261113235104_2_1");
        // Another program's .dxmod.json (or one that does not read) at Save42's name: taken.
        std::fs::write(dir.join(format!("{}.dxmod.json", name(42))), r#"{"kind":"other"}"#).unwrap();
        let next = new_save_path(&dir, &source, 41);
        assert_eq!(next.file_name().unwrap().to_string_lossy(), format!("{}.ess", name(43)));
        std::fs::write(dir.join(format!("{}.dxmod.json", name(43))), "{ torn").unwrap();
        let next = new_save_path(&dir, &source, 41);
        assert_eq!(next.file_name().unwrap().to_string_lossy(), format!("{}.ess", name(44)));
        // A stale level-up record of DXMod's own (its save is gone): the name is free.
        let own = Record {
            kind: KIND.into(),
            source: "Save41.ess".into(),
            target_level: 5,
            xp_added: 450,
            sha256: "00".into(),
            created_at: "2026-11-17T00:00:00+02:00".into(),
        };
        std::fs::write(dir.join(format!("{}.dxmod.json", name(44))), serde_json::to_vec(&own).unwrap()).unwrap();
        let next = new_save_path(&dir, &source, 41);
        assert_eq!(next.file_name().unwrap().to_string_lossy(), format!("{}.ess", name(44)));
        let _ = std::fs::remove_dir_all(&dir);

        assert!(record_tmp_leftover(".Save43_x.dxmod.json.dxmod-tmp.999999.0"));
        assert!(record_tmp_leftover(".Save43_x.DXMOD.JSON.dxmod-tmp.1.22"));
        let mine = format!(".Save43_x.dxmod.json.dxmod-tmp.{}.0", std::process::id());
        assert!(!record_tmp_leftover(&mine), "this process may be writing it now");
        for other in [
            ".Save43_x.ess.dxmod-tmp.999999.0",
            "Save43_x.dxmod.json.dxmod-tmp.999999.0",
            ".Save43_x.dxmod.json.dxmod-tmp.99a.0",
            ".Save43_x.dxmod.json.dxmod-tmp.999999",
            ".Save43_x.dxmod.json.dxmod-levelup.tmp",
            "..dxmod.json.dxmod-tmp.1.2",
            ".Save43_x.dxmod.json",
        ] {
            assert!(!record_tmp_leftover(other), "{other}");
        }
    }

    #[test]
    fn the_game_format_is_checked_from_both_ends() {
        let ok = "2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000141_20261113235104_2_1";
        assert!(game_format(ok));
        assert!(game_format("2ABE283C_0_D09BD183_Tamriel_000142_20261116215259_2_1"));
        assert!(game_format("00000000_1_AB_Tamriel_000142_20261116215259_12_34"));
        // A location with «_» (not the game's own, but tolerated: fields counted from both ends).
        assert!(game_format("2ABE283C_0_D09B_Riverwood_Trader_000141_20261113235104_2_1"));
        for bad in [
            "",
            "mysave",
            "1",
            // An extra field at the end (DXMod's old tag kept): the counts from the end break.
            "2ABE283C_0_D09B_Riverwood_000141_20261113235104_2_1_DXModLv5",
            "2ABE283C_0_D09B_000141_20261113235104_2_1",       // no location
            "2ABE283_0_D09B_Riverwood_000141_20261113235104_2_1", // 7 hex
            "2ABE283X_0_D09B_Riverwood_000141_20261113235104_2_1",
            "2ABE283C_10_D09B_Riverwood_000141_20261113235104_2_1",
            "2ABE283C_0_ZZ_Riverwood_000141_20261113235104_2_1",
            "2ABE283C_0_D09B_Riverwood_00141_20261113235104_2_1",
            "2ABE283C_0_D09B_Riverwood_000141_2026111323510_2_1",
            "2ABE283C_0_D09B_Riverwood_000141_20261113235104__1",
            "2ABE283C_0_D09B__000141_20261113235104_2_1",
        ] {
            assert!(!game_format(bad), "{bad}");
        }
        assert_eq!(legacy_target("Save42_x_2_1_DXModLv5"), Some(5));
        assert_eq!(legacy_target("Save42_x_2_1_dxmodlv12"), Some(12));
        assert_eq!(legacy_target("Save42_x_2_1"), None);
        assert_eq!(legacy_target("Save42_x_DXModLv5a"), None);
        assert_eq!(legacy_target("Save42_xDXModLv5"), None);
    }

    #[test]
    fn notes_of_the_time_machine_name_the_source() {
        let title = "Сейв с повышением уровня: Save42_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000141_20261113235104_2_1_DXModLv5";
        let detail = "из Save41_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000141_20261113235104_2_1: уровень 2 → 5 (+450 опыта, было 103 из 125); игра предложит 3 повышения в меню навыков";
        assert_eq!(
            parse_note(title, detail),
            Some(Note {
                source_stem: "Save41_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000141_20261113235104_2_1".into(),
                target: 5,
                xp: 450,
            })
        );
        assert!(parse_note(&format!("{title} (доведено после сбоя)"), detail).is_some());
        assert_eq!(parse_note("Сейв с повышением уровня не создан: Save42_x", detail), None);
        assert_eq!(parse_note("Сейв очищен: Save41", detail), None);
        assert_eq!(parse_note(title, "из Save41: что-то другое"), None);
    }

    #[test]
    fn warnings_tell_the_truth_about_the_load_menu() {
        let w = warnings(3, 41, "Save42_x.ess", true, true);
        assert_eq!(
            w[3],
            "В меню загрузки игры новый сейв выглядит точно как исходный: «Сохранение 41», тот \
             же уровень, место и время. Узнать его можно так: после загрузки откройте меню \
             навыков — у нового сейва игра сразу предложит повысить уровень."
        );
        assert!(
            !w.iter().any(|s| s.contains("различают")),
            "the old false claim is gone: {w:?}"
        );
        assert_eq!(w.len(), 4);
        assert_eq!(
            w[0],
            "Ваш сейв не меняется: DXMod создаст рядом новый — Save42_x.ess (с копией его .skse)."
        );
        let w = warnings(1, 7, "Save8.ess", false, false);
        assert_eq!(w.len(), 6);
        assert!(w[1].contains("1 раз —"), "{}", w[1]);
        assert_eq!(
            w[4],
            "Имя исходного сейва не в формате игры — в меню загрузки новый сейв может оказаться \
             отдельно от персонажа."
        );
        assert!(w[5].starts_with("У исходного сейва нет файла .skse"));
    }
}
