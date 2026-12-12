//! «Поднять уровень»: the player's real XP and a same-size patch that banks level-ups.
//!
//! The player's XP lives in the change form of the player reference (ACHR, RefID `0x400014` =
//! form `0x00000014`), in its `PlayerSkills` part, which ReSaver does not parse:
//! `f32 xp`, `f32 threshold`, `u32 count = 18`, then 18 skill records of 16 bytes
//! (`f32 level`, `f32 xp`, `f32 threshold`, `u32 legendary`). The header keeps a copy of the
//! first two values. The block is found by the header's `(xp, threshold)` pair, which must
//! occur exactly once inside the (uncompressed) ACHR data and be followed by `u32 18`.
//!
//! The patch adds `Σ_{k=L}^{T-1} (75 + 25·k)` XP (`fXPLevelUpBase` 75 + `fXPLevelUpMult` 25 per
//! level, SKSE `GetExperienceForLevel`) to `PlayerSkills.xp` and to the header copy. The
//! threshold stays, so the game offers the level-ups one by one in the Skills menu (as after
//! Save28 → Save29 of the owner). Level, attributes and perk points are never written. Both
//! fields keep their size, so no offset in the file moves.

use std::collections::HashMap;
use std::fmt;

use super::{Compression, Ess, EssResult, err};

/// RefID of the player reference (`0x00000014`, «default» RefID type).
pub const PLAYER_REF: u32 = 0x40_0014;
/// Change form type of an actor reference.
pub const ACHR_TYPE: u8 = 1;
/// Skills in `PlayerSkills`.
pub const SKILLS: u32 = 18;
/// The highest target level (81 = every skill at 100 without legendary resets).
pub const MAX_LEVEL: u32 = 81;

/// XP the level `level` needs to reach `level + 1` (`fXPLevelUpBase + level·fXPLevelUpMult`).
pub fn xp_for_level(level: u32) -> u64 {
    75 + 25 * level as u64
}

/// XP from the start of `from` to the start of `to`: `Σ_{k=from}^{to-1} xp_for_level(k)`.
pub fn xp_between(from: u32, to: u32) -> u64 {
    (from..to).map(xp_for_level).sum()
}

/// One change form of the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeForm {
    /// The 24-bit RefID as stored (type in the top two bits).
    pub refid: u32,
    pub flags: u32,
    /// Change form type (the low 6 bits of the type byte).
    pub kind: u8,
    pub version: u8,
    /// Body offset of the entry.
    pub start: usize,
    /// Body span of its data.
    pub data: (usize, usize),
    /// `length2`: the uncompressed size of zlib-compressed data, 0 when not compressed.
    pub len2: u32,
}

/// Every change form of a save, by RefID.
#[derive(Debug, Clone, Default)]
pub struct ChangeFormIndex {
    pub forms: Vec<ChangeForm>,
    by_ref: HashMap<u32, Vec<usize>>,
}

impl ChangeFormIndex {
    /// The change forms with this RefID (more than one = an ambiguous save).
    pub fn get(&self, refid: u32) -> Vec<&ChangeForm> {
        self.by_ref
            .get(&refid)
            .map(|v| v.iter().map(|&i| &self.forms[i]).collect())
            .unwrap_or_default()
    }
}

impl Ess {
    /// Indexes the change forms (walks them again; the parse keeps only their span).
    pub fn change_form_index(&self) -> EssResult<ChangeFormIndex> {
        let (a, z) = self.layout.change_forms;
        let mut c = super::Cur::new(&self.body[..z], a);
        let mut idx = ChangeFormIndex::default();
        for i in 0..self.layout.change_form_count {
            let start = c.p;
            let r = c.take(3)?;
            let refid = (r[0] as u32) << 16 | (r[1] as u32) << 8 | r[2] as u32;
            let flags = c.u32()?;
            let tf = c.u8()?;
            let version = c.u8()?;
            let (len1, len2) = match tf >> 6 {
                0 => (c.u8()? as u32, c.u8()? as u32),
                1 => (c.u16()? as u32, c.u16()? as u32),
                2 => (c.u32()?, c.u32()?),
                _ => return err(start, format!("форма изменений {i}: неверный тип {tf}")),
            };
            let d0 = c.p;
            c.skip(len1 as usize)?;
            idx.by_ref.entry(refid).or_default().push(idx.forms.len());
            idx.forms.push(ChangeForm {
                refid,
                flags,
                kind: tf & 0x3f,
                version,
                start,
                data: (d0, c.p),
                len2,
            });
        }
        if c.p != z {
            return err(c.p, "формы изменений кончаются не там, где начинается таблица 3");
        }
        Ok(idx)
    }
}

/// Why the level-up cannot be done (Russian text for the plan's `blocked`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LevelError {
    /// Not an SE/AE save of the known format.
    Version(String),
    /// A compressed save or a compressed player form (not supported in v1).
    Compressed(String),
    /// The player's XP block is not where and what it must be.
    Layout(String),
    /// The save already has a level-up waiting (XP ≥ threshold).
    Banked(String),
    /// The target level is out of range.
    Target(String),
}

impl fmt::Display for LevelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LevelError::Version(m)
            | LevelError::Compressed(m)
            | LevelError::Layout(m)
            | LevelError::Banked(m)
            | LevelError::Target(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for LevelError {}

/// The refusal for a character at [`MAX_LEVEL`] or above: there is no level left to raise to.
pub fn max_level_reached(level: u32) -> LevelError {
    LevelError::Target(format!(
        "Персонаж уже на уровне {level}. DXMod поднимает уровень только до {MAX_LEVEL} — это все \
         навыки на 100."
    ))
}

fn layout(msg: impl Into<String>) -> LevelError {
    LevelError::Layout(format!(
        "Опыт персонажа в этом сейве лежит не так, как DXMod умеет надёжно менять ({}). Сейв \
         не тронут.",
        msg.into()
    ))
}

/// Where the player's XP is (file offsets: valid for an uncompressed save only).
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerXp {
    pub level: u32,
    pub xp: f32,
    pub threshold: f32,
    /// File offset of the header's XP copy.
    pub header_offset: usize,
    /// File offset of `PlayerSkills.xp` in the player's change form.
    pub skills_offset: usize,
    pub form: ChangeForm,
}

fn f32_at(d: &[u8], at: usize) -> f32 {
    f32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

/// Finds the player's XP with every guard: SE header 12 and form version 77–78, a level below
/// [`MAX_LEVEL`] (else [`max_level_reached`], a `Target` refusal), no compression, exactly one
/// uncompressed ACHR `0x400014`, the header pair exactly once in its data followed by `u32 18`
/// and 18 plausible skill records, and the threshold `75 + 25·level` = the header's.
pub fn locate_player_xp(ess: &Ess) -> Result<PlayerXp, LevelError> {
    let h = &ess.header;
    if h.version != 12 {
        return Err(LevelError::Version(format!(
            "Версия сейва {} — DXMod поднимает уровень только в сейвах Skyrim SE/AE (версия 12).",
            h.version
        )));
    }
    if !(77..=78).contains(&ess.form_version) {
        return Err(LevelError::Version(format!(
            "Версия формата сейва {} незнакома DXMod (известны 77 и 78) — сейв не тронут.",
            ess.form_version
        )));
    }
    // Nothing to raise: said first and plainly, whatever else the save is like.
    if h.level >= MAX_LEVEL {
        return Err(max_level_reached(h.level));
    }
    if h.compression != Compression::None {
        return Err(LevelError::Compressed(format!(
            "Сейв сжат ({}). Добавлять опыт в сжатые сейвы DXMod пока не умеет. Можно \
             выключить сжатие в игре (uiCompression=0 в разделе [SaveGame] SkyrimPrefs.ini — \
             или в настройках SSE Engine Fixes), загрузить сейв, сохраниться и выбрать новый сейв.",
            match h.compression {
                Compression::Zlib => "zlib",
                _ => "LZ4",
            }
        )));
    }
    let idx = ess.change_form_index().map_err(|e| layout(format!("формы изменений: {e}")))?;
    let forms = idx.get(PLAYER_REF);
    let form = match forms.as_slice() {
        [f] => **f,
        [] => return Err(layout("в сейве нет формы изменений игрока 00000014")),
        _ => return Err(layout("форма изменений игрока 00000014 встречается несколько раз")),
    };
    if form.kind != ACHR_TYPE {
        return Err(layout(format!("форма 00000014 имеет тип {}, а не ACHR", form.kind)));
    }
    if form.len2 != 0 {
        return Err(LevelError::Compressed(
            "Данные игрока в этом сейве сжаты (zlib) — добавлять опыт в такие сейвы DXMod пока \
             не умеет. Сейв не тронут."
                .into(),
        ));
    }
    let data = &ess.body[form.data.0..form.data.1];
    let mut pair = [0u8; 8];
    pair[..4].copy_from_slice(&h.cur_xp.to_le_bytes());
    pair[4..].copy_from_slice(&h.lvl_xp.to_le_bytes());
    let hits: Vec<usize> = data
        .windows(8)
        .enumerate()
        .filter(|(_, w)| *w == pair)
        .map(|(i, _)| i)
        .collect();
    let at = match hits.as_slice() {
        [i] => *i,
        [] => return Err(layout("опыт из заголовка не найден в данных игрока")),
        _ => {
            return Err(layout(format!(
                "опыт из заголовка встречается в данных игрока {} раз(а)",
                hits.len()
            )));
        }
    };
    let records = at + 12 + 16 * SKILLS as usize;
    if records > data.len() {
        return Err(layout("данные игрока обрываются после опыта"));
    }
    let count = u32_at(data, at + 8);
    if count != SKILLS {
        return Err(layout(format!("после опыта стоит число навыков {count}, а не 18")));
    }
    for k in 0..SKILLS as usize {
        let r = at + 12 + 16 * k;
        let (lv, xp, thr, leg) = (
            f32_at(data, r),
            f32_at(data, r + 4),
            f32_at(data, r + 8),
            u32_at(data, r + 12),
        );
        let ok = |v: f32| v.is_finite() && (0.0..=1.0e6).contains(&v);
        if !ok(lv) || !ok(xp) || !ok(thr) || leg > 10_000 {
            return Err(layout(format!("запись навыка {k} не похожа на навык")));
        }
    }
    let want = xp_for_level(h.level) as f32;
    if h.lvl_xp != want {
        return Err(layout(format!(
            "порог опыта {} не равен 75 + 25 × {} = {want} (в сборке изменены \
             fXPLevelUpBase/fXPLevelUpMult?)",
            h.lvl_xp, h.level
        )));
    }
    if !h.cur_xp.is_finite() || h.cur_xp < 0.0 {
        return Err(layout(format!("опыт {} не похож на опыт", h.cur_xp)));
    }
    if h.level == 0 {
        return Err(layout("уровень 0"));
    }
    Ok(PlayerXp {
        level: h.level,
        xp: h.cur_xp,
        threshold: h.lvl_xp,
        header_offset: h.xp_offset,
        skills_offset: ess.header.head_len + form.data.0 + at,
        form,
    })
}

/// A planned level-up.
#[derive(Debug, Clone, PartialEq)]
pub struct LevelUp {
    pub player: PlayerXp,
    pub target: u32,
    pub xp_to_add: u64,
    pub new_xp: f32,
}

impl LevelUp {
    pub fn level_ups(&self) -> u32 {
        self.target - self.player.level
    }
}

/// Checks the target against the save (no banked level-up, `L < T ≤ 81`) and computes the XP.
pub fn plan(player: &PlayerXp, target: u32) -> Result<LevelUp, LevelError> {
    if player.level >= MAX_LEVEL {
        return Err(max_level_reached(player.level));
    }
    if player.xp >= player.threshold {
        return Err(LevelError::Banked(format!(
            "В этом сейве уже есть неиспользованное повышение уровня (опыт {} из {}): игра \
             предложит его сама. Загрузите сейв, поднимите уровень в меню навыков, сохранитесь \
             и выберите для редактора уже новый сейв.",
            player.xp, player.threshold
        )));
    }
    if target <= player.level {
        return Err(LevelError::Target(format!(
            "Выберите уровень выше текущего ({}).",
            player.level
        )));
    }
    if target > MAX_LEVEL {
        return Err(LevelError::Target(format!(
            "Самый высокий уровень, который поднимает DXMod, — {MAX_LEVEL} (все навыки на 100)."
        )));
    }
    let add = xp_between(player.level, target);
    let new_xp = (player.xp as f64 + add as f64) as f32;
    Ok(LevelUp {
        player: player.clone(),
        target,
        xp_to_add: add,
        new_xp,
    })
}

/// The new file: the save's bytes with the new XP in the header and in `PlayerSkills`.
/// Checks that both places still hold the old value first.
pub fn write(ess: &Ess, up: &LevelUp) -> Result<Vec<u8>, LevelError> {
    if ess.header.compression != Compression::None {
        return Err(LevelError::Compressed("Сейв сжат.".into()));
    }
    let mut out = Vec::with_capacity(ess.head.len() + ess.body.len());
    out.extend_from_slice(&ess.head);
    out.extend_from_slice(&ess.body);
    let old = up.player.xp.to_le_bytes();
    let new = up.new_xp.to_le_bytes();
    for at in [up.player.header_offset, up.player.skills_offset] {
        if out.get(at..at + 4) != Some(&old[..]) {
            return Err(layout(format!("по смещению {at} уже не старый опыт")));
        }
        out[at..at + 4].copy_from_slice(&new);
    }
    Ok(out)
}

/// The new file says what it must: same size, every changed byte inside the two XP fields,
/// both fields hold the new XP, and it parses again with the XP found at the same places and
/// the same threshold, level, change forms and Papyrus status.
pub fn verify(original: &Ess, new: &[u8], up: &LevelUp) -> Result<(), String> {
    let old_len = original.head.len() + original.body.len();
    if new.len() != old_len {
        return Err(format!("размер {} вместо {old_len}", new.len()));
    }
    let fields = [up.player.header_offset, up.player.skills_offset];
    let inside = |i: usize| fields.iter().any(|&a| (a..a + 4).contains(&i));
    let hl = original.head.len();
    let old_byte = |i: usize| {
        if i < hl {
            original.head[i]
        } else {
            original.body[i - hl]
        }
    };
    if let Some(i) = (0..new.len()).find(|&i| new[i] != old_byte(i) && !inside(i)) {
        return Err(format!("изменён байт {i} вне полей опыта"));
    }
    for &a in &fields {
        if new[a..a + 4] != up.new_xp.to_le_bytes() {
            return Err(format!("по смещению {a} не новый опыт"));
        }
    }
    let again = Ess::parse(new.to_vec()).map_err(|e| format!("новый сейв не читается: {e}"))?;
    if again.header.cur_xp != up.new_xp || again.header.lvl_xp != up.player.threshold {
        return Err("опыт в заголовке не тот".into());
    }
    if again.header.level != up.player.level {
        return Err("уровень в заголовке изменился".into());
    }
    if again.layout.change_form_count != original.layout.change_form_count {
        return Err("изменилось число форм изменений".into());
    }
    if again.papyrus.is_ok() != original.papyrus.is_ok() {
        return Err("раздел Papyrus читается не так, как в оригинале".into());
    }
    // The new pair is in the player's data exactly once, right where the old one was.
    let found = locate_player_xp(&again).map_err(|e| e.to_string());
    match found {
        Ok(p) if p.skills_offset == up.player.skills_offset && p.xp == up.new_xp => Ok(()),
        Ok(_) => Err("опыт найден не там".into()),
        Err(e) => Err(format!("опыт не находится снова: {e}")),
    }
}

#[cfg(test)]
#[path = "level_tests.rs"]
mod tests;
