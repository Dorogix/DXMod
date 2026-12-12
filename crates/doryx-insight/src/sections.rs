//! Automatic sections: which separator a mod of a category goes to, creating MO2
//! separators, and placing a mod at the end of a section.
//!
//! MO2's format (`OrganizerCore::createMod` + `ModListViewActions::createSeparator`): a
//! separator is a mod folder `<mods>\<Name>_separator` (name cleaned like
//! `MOBase::fixDirectoryName`) with a `meta.ini` written by `QSettings`, and a modlist line.
//! New separators are written disabled (`-<Name>_separator`), as MO2 does.

use std::path::Path;

use doryx_core::text::eq_fold;
use doryx_core::{MetaIni, ModEntry, ModKind};

use crate::classify::{CATEGORIES, CategoryDef, category_def, has_pattern, words_of};
use crate::types::{AutoSectionsSettings, Category, Confidence, SectionTarget};

/// Display name of a separator folder (shared with smart sort).
pub fn section_display(folder: &str) -> String {
    doryx_sort::mods::shared::section_display(folder)
}

/// A section (separator) of the mod list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionInfo {
    /// Display name (see [`section_display`]).
    pub name: String,
    /// Index of the separator in the list (`LoadedProfile::mods`).
    pub index: usize,
    /// A group header: its folder name is decorated (`---- ГРАФИКА ----_separator`).
    pub header: bool,
    /// Display name of the group header this section is under, if any.
    pub group: Option<String>,
}

impl From<(String, usize)> for SectionInfo {
    fn from((name, index): (String, usize)) -> SectionInfo {
        SectionInfo {
            name,
            index,
            header: false,
            group: None,
        }
    }
}

/// A separator folder name decorated as a group header: a run of at least 3 of `-=~*#_` or
/// box-drawing characters in the name.
pub fn is_header_name(folder: &str) -> bool {
    let base = folder.strip_suffix("_separator").unwrap_or(folder);
    let deco = |c: char| {
        matches!(
            c,
            '-' | '=' | '~' | '*' | '#' | '_' | '\u{2500}'..='\u{257F}'
        )
    };
    let mut run = 0;
    for c in base.chars() {
        if deco(c) {
            run += 1;
            if run >= 3 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// The separators of a mod list with their group headers.
pub fn sections_of(mods: &[ModEntry]) -> Vec<SectionInfo> {
    let mut out = Vec::new();
    let mut group: Option<String> = None;
    for (i, m) in mods.iter().enumerate().filter(|(_, m)| m.is_separator) {
        let name = section_display(&m.name);
        let header = is_header_name(&m.name);
        if header {
            group = Some(name.clone());
        }
        out.push(SectionInfo {
            group: if header { None } else { group.clone() },
            name,
            index: i,
            header,
        });
    }
    out
}

/// How strongly a section name says `cat`: the highest weight of its synonyms found (more
/// synonyms do not make `IDLE-АНИМАЦИИ` a better «animations» section than `АНИМАЦИИ`).
fn weight_for(cat: &CategoryDef, words: &[String]) -> i32 {
    cat.section_words
        .iter()
        .filter(|(p, _)| has_pattern(p, words))
        .map(|(_, w)| i32::from(*w))
        .max()
        .unwrap_or(0)
}

/// The strongest other category's weight in `words`.
fn other_weight(cat: &CategoryDef, words: &[String]) -> i32 {
    CATEGORIES
        .iter()
        .filter(|c| c.id != cat.id)
        .map(|c| weight_for(c, words))
        .max()
        .unwrap_or(0)
}

/// The category a section name stands for, if one stands out: `(category id, score)`.
pub fn section_category(display: &str) -> Option<(&'static str, i32)> {
    match section_categories(display).as_slice() {
        [one] => Some(*one),
        _ => None,
    }
}

/// Every category a section name says most strongly (several on a tie:
/// `БОЕВЫЕ АНИМАЦИИ` is animations and gameplay).
pub fn section_categories(display: &str) -> Vec<(&'static str, i32)> {
    let words = words_of(display);
    let scores: Vec<(&'static str, i32)> = CATEGORIES
        .iter()
        .map(|c| (c.id, weight_for(c, &words)))
        .filter(|(_, w)| *w > 0)
        .collect();
    let best = scores.iter().map(|s| s.1).max().unwrap_or(0);
    scores.into_iter().filter(|s| s.1 == best).collect()
}

/// Section score for `cat`: its own synonyms count double, the best other category's once
/// against it (`ФИКСЫ АНИМАЦИЙ` is a weaker «animations» section than `АНИМАЦИИ`). A group
/// header that clearly says the category (weight 2) gets 3 more (the most general place); a section under a
/// header gains what the header says for the category and loses what it says for another
/// (`НПС` under `АНИМАЦИИ` is a weak «characters» section).
fn score(cat: &CategoryDef, s: &SectionInfo) -> i32 {
    let words = words_of(&s.name);
    let own = weight_for(cat, &words);
    if own == 0 {
        return 0;
    }
    let mut score = own * 2 - other_weight(cat, &words);
    if s.header {
        if own >= 2 {
            score += 3;
        }
    } else if let Some(g) = &s.group {
        let gw = words_of(g);
        score += weight_for(cat, &gw) - other_weight(cat, &gw);
    }
    score
}

/// A new section's name in the style of the list: upper case when most sections are.
fn styled_title(title: &str, sections: &[SectionInfo]) -> String {
    let lettered: Vec<&String> = sections
        .iter()
        .map(|s| &s.name)
        .filter(|n| n.chars().any(char::is_alphabetic))
        .collect();
    let upper = lettered
        .iter()
        .filter(|n| {
            n.chars()
                .filter(|c| c.is_alphabetic())
                .all(char::is_uppercase)
        })
        .count();
    if !lettered.is_empty() && upper * 10 >= lettered.len() * 7 {
        title.to_uppercase()
    } else {
        title.to_owned()
    }
}

/// Where a mod of `category` goes, among `sections` (see [`sections_of`]).
///
/// 1. The user's choice in `settings.map` for the category (created when missing and
///    `createMissing` is on).
/// 2. The best-matching existing section by Russian/English synonyms (see
///    [`CategoryDef::section_words`] and the group rules of `score`); ties go to the shorter
///    (more general) name, then to the earlier section.
/// 3. Otherwise, with `createMissing`, a new section named after the category (`Анимации`,
///    upper case when the list's sections are).
///
/// Steps 2 and 3 need at least medium confidence. `None`: the category is never sectioned
/// (generator outputs, «other»), a low-confidence guess, nothing matched and nothing may be
/// created, or auto sections are off.
pub fn match_section(
    category: &Category,
    sections: &[SectionInfo],
    settings: &AutoSectionsSettings,
) -> Option<SectionTarget> {
    if !settings.enabled {
        return None;
    }
    let def = category_def(category.id)?;
    if !def.auto_section {
        return None;
    }
    // A guess is not enough to move a mod by itself (only the user's choice below counts).
    let sure = category.confidence >= Confidence::Medium;
    let target = |section: String, exists: bool, why: &str| SectionTarget {
        category: def.id.to_owned(),
        title: def.title.to_owned(),
        section,
        exists,
        confidence: category.confidence,
        reason: if category.reason.is_empty() {
            why.to_owned()
        } else {
            format!("{}; {why}", category.reason)
        },
    };
    if let Some(chosen) = settings.chosen(def.id) {
        if let Some(sec) = sections.iter().find(|s| eq_fold(&s.name, chosen)) {
            return Some(target(sec.name.clone(), true, "раздел выбран в настройках"));
        }
        if settings.create_missing {
            return Some(target(
                chosen.trim().to_owned(),
                false,
                "раздел из настроек будет создан",
            ));
        }
    }
    // Best score; then more of the category's synonyms (`ФИКСЫ БАГОВ` over `ФИКСЫ`); then the
    // shorter name; then the earlier section.
    if !sure {
        return None;
    }
    let best = sections
        .iter()
        .map(|s| {
            let words = words_of(&s.name);
            let hits: i32 = def
                .section_words
                .iter()
                .filter(|(p, _)| has_pattern(p, &words))
                .map(|(_, w)| i32::from(*w))
                .sum();
            (s, score(def, s), hits, words.len())
        })
        .filter(|(_, sc, ..)| *sc > 0)
        .min_by(|a, b| {
            b.1.cmp(&a.1)
                .then(b.2.cmp(&a.2))
                .then(a.3.cmp(&b.3))
                .then(a.0.index.cmp(&b.0.index))
        });
    if let Some((sec, ..)) = best {
        return Some(target(
            sec.name.clone(),
            true,
            &format!("подходит раздел «{}»", sec.name),
        ));
    }
    if settings.create_missing {
        let title = styled_title(def.title, sections);
        return Some(target(
            title.clone(),
            false,
            &format!("будет создан раздел «{title}»"),
        ));
    }
    None
}

// Cleans a separator name like MO2's `fixDirectoryName`: whitespace collapsed, trailing
/// dots and `<>:"/\|?*` removed, reserved device names refused.
pub fn clean_section_name(name: &str) -> Option<String> {
    let collapse = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut t = collapse(name);
    while t.ends_with('.') {
        t.pop();
    }
    t.retain(|c| {
        !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && !c.is_control()
    });
    let reserved = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if reserved.contains(&t.as_str()) {
        return None;
    }
    let t = collapse(&t);
    (!t.is_empty()).then_some(t)
}

/// `meta.ini` of a new separator, as MO2's `createMod` writes it (QSettings, CRLF).
pub const SEPARATOR_META_INI: &str = "[General]\r\nmodid=0\r\nversion=\r\nnewestVersion=\r\ncategory=0\r\ninstallationFile=\r\n\r\n[installedFiles]\r\nsize=0\r\n";

/// A section made sure to exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnsuredSection {
    /// Display name.
    pub name: String,
    /// Separator folder name (`<Name>_separator`).
    pub folder: String,
    /// Index of the separator in `mods` after the call.
    pub index: usize,
    /// The separator was created by this call (it was not in the list).
    pub created: bool,
}

/// First index of the backups at the end of the list (they always stay last).
fn first_backup(mods: &[ModEntry]) -> usize {
    mods.iter()
        .position(|m| m.kind == ModKind::Backup)
        .unwrap_or(mods.len())
}

fn renumber(mods: &mut [ModEntry]) {
    for (i, m) in mods.iter_mut().enumerate() {
        m.priority = i as u32;
    }
}

/// Makes sure a section named `title` exists in `mods` (ascending priority, as
/// `LoadedProfile::mods`). An existing separator with that display name is returned as is.
/// Otherwise the folder `<mods_dir>\<Name>_separator` with MO2's `meta.ini` is created
/// (an existing folder is reused, its `meta.ini` kept) and the separator is inserted, disabled,
/// right above the bottom block of generator outputs (`block_start`, an index in `mods`, see
/// `doryx_sort::mods::shared::output_block_start`) or at the end of the list (before backups).
///
/// Only the folder is written here: write the new list with `Instance::write_modlist`
/// (after a profile backup) to add the modlist line. Callers that must not leave a folder
/// behind when a later step fails use [`plan_section`] + [`create_section_folder`] (and
/// [`remove_section_folder`]) instead.
pub fn ensure_section(
    mods_dir: &Path,
    mods: &mut Vec<ModEntry>,
    title: &str,
    block_start: Option<usize>,
) -> Result<EnsuredSection, String> {
    let made = plan_section(mods_dir, mods, title, block_start)?;
    if made.created {
        create_section_folder(mods_dir, &made.folder)?;
    }
    Ok(made)
}

/// [`ensure_section`] without touching the disk: the separator is found, or inserted into
/// `mods` (its `meta.ini` read from an existing folder, else MO2's new one). Create the folder
/// with [`create_section_folder`] right before the new list is written.
pub fn plan_section(
    mods_dir: &Path,
    mods: &mut Vec<ModEntry>,
    title: &str,
    block_start: Option<usize>,
) -> Result<EnsuredSection, String> {
    let name =
        clean_section_name(title).ok_or_else(|| format!("Недопустимое имя раздела «{title}»"))?;
    if let Some((i, m)) = mods.iter().enumerate().find(|(_, m)| {
        m.is_separator
            && (eq_fold(&section_display(&m.name), &name)
                || eq_fold(&m.name, &format!("{name}_separator")))
    }) {
        return Ok(EnsuredSection {
            name: section_display(&m.name),
            folder: m.name.clone(),
            index: i,
            created: false,
        });
    }
    let folder = format!("{name}_separator");
    if mods.iter().any(|m| eq_fold(&m.name, &folder)) {
        return Err(format!(
            "Мод с именем «{folder}» уже есть, но это не разделитель"
        ));
    }
    let dir = mods_dir.join(&folder);
    let meta = std::fs::read(dir.join("meta.ini"))
        .unwrap_or_else(|_| SEPARATOR_META_INI.as_bytes().to_vec());
    let end = first_backup(mods);
    let at = block_start.filter(|&b| b <= end).unwrap_or(end);
    mods.insert(
        at,
        ModEntry {
            display_name: name.clone(),
            name: folder.clone(),
            kind: ModKind::Separator,
            is_separator: true,
            priority: at as u32,
            enabled: false,
            path: Some(dir),
            reference_file: None,
            in_modlist: true,
            meta: Some(MetaIni::parse(&meta)),
            meta_error: None,
        },
    );
    renumber(mods);
    Ok(EnsuredSection {
        name,
        folder,
        index: at,
        created: true,
    })
}

/// Creates the separator folder `<mods_dir>\<folder>` with MO2's `meta.ini` when missing (an
/// existing folder and its `meta.ini` are kept). Returns `true` when this call made the folder:
/// the caller may then take it away again with [`remove_section_folder`] when a later step
/// fails, so MO2 never finds a separator folder that is not in the list.
pub fn create_section_folder(mods_dir: &Path, folder: &str) -> Result<bool, String> {
    let dir = mods_dir.join(folder);
    let made = !dir.exists();
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать папку раздела {}: {e}", dir.display()))?;
    let meta_path = dir.join("meta.ini");
    if !meta_path.exists()
        && let Err(e) = std::fs::write(&meta_path, SEPARATOR_META_INI)
    {
        if made {
            let _ = std::fs::remove_dir(&dir);
        }
        return Err(format!("Не удалось записать {}: {e}", meta_path.display()));
    }
    Ok(made)
}

/// Removes a separator folder that [`create_section_folder`] made, but only while it holds
/// nothing except MO2's new `meta.ini` ([`SEPARATOR_META_INI`]): a folder anyone put something
/// into is kept. Returns whether it is gone.
pub fn remove_section_folder(mods_dir: &Path, folder: &str) -> bool {
    let dir = mods_dir.join(folder);
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return !dir.exists();
    };
    let entries: Vec<std::fs::DirEntry> = rd.flatten().collect();
    let pristine = entries.iter().all(|e| {
        e.file_name().eq_ignore_ascii_case("meta.ini")
            && std::fs::read(e.path()).is_ok_and(|d| d == SEPARATOR_META_INI.as_bytes())
    });
    if !pristine {
        return false;
    }
    for e in &entries {
        let _ = std::fs::remove_file(e.path());
    }
    std::fs::remove_dir(&dir).is_ok()
}

/// Display name of the section the mod `mod_name` is in (the nearest separator above it);
/// `None` when it is above every separator or not in the list.
pub fn section_containing(mods: &[ModEntry], mod_name: &str) -> Option<String> {
    let at = mods.iter().position(|m| eq_fold(&m.name, mod_name))?;
    mods[..at].iter().rev().find(|m| m.is_separator).map(|m| section_display(&m.name))
}

/// End of the section headed by the separator at `section_index`: the index of the next
/// separator, of the bottom block of generator outputs (`block_start`) or of the first backup,
/// whichever comes first. A mod inserted at this index is the last mod of the section.
pub fn section_end(mods: &[ModEntry], section_index: usize, block_start: Option<usize>) -> usize {
    let mut end = mods
        .iter()
        .enumerate()
        .skip(section_index + 1)
        .find(|(_, m)| m.is_separator || m.kind == ModKind::Backup)
        .map_or(mods.len(), |(i, _)| i);
    if let Some(b) = block_start
        && b > section_index
    {
        end = end.min(b);
    }
    end
}

/// Moves the mod `mod_name` to the end of the section headed by `section_index` (see
/// [`section_end`]). Returns the mod's new index, or `None` when it is not in the list.
pub fn place_in_section(
    mods: &mut Vec<ModEntry>,
    mod_name: &str,
    section_index: usize,
    block_start: Option<usize>,
) -> Option<usize> {
    let from = mods.iter().position(|m| eq_fold(&m.name, mod_name))?;
    let section_name = mods.get(section_index)?.name.clone();
    // The block start is an index of the list before the move.
    let block_name = block_start
        .and_then(|b| mods.get(b))
        .map(|m| m.name.clone());
    let entry = mods.remove(from);
    let section_index = mods.iter().position(|m| m.name == section_name)?;
    let block = block_name.and_then(|n| mods.iter().position(|m| m.name == n));
    let at = section_end(mods, section_index, block);
    mods.insert(at, entry);
    renumber(mods);
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat(id: &'static str, confidence: Confidence) -> Category {
        let d = category_def(id).unwrap();
        Category {
            id: d.id,
            title: d.title,
            confidence,
            reason: "тест".into(),
        }
    }

    fn secs(names: &[&str]) -> Vec<SectionInfo> {
        names
            .iter()
            .enumerate()
            .map(|(i, n)| SectionInfo::from((n.to_string(), i * 10)))
            .collect()
    }

    /// `(name, header?, group)`.
    fn grouped(items: &[(&str, bool, Option<&str>)]) -> Vec<SectionInfo> {
        items
            .iter()
            .enumerate()
            .map(|(i, (n, h, g))| SectionInfo {
                name: n.to_string(),
                index: i,
                header: *h,
                group: g.map(str::to_owned),
            })
            .collect()
    }

    #[test]
    fn group_headers() {
        assert!(is_header_name(
            "--------------------- АНИМАЦИИ ---------------------_separator"
        ));
        assert!(!is_header_name("- ПОДДЕРЖКА_separator"));
        assert!(!is_header_name("IDLE-АНИМАЦИИ_separator"));
        let s = grouped(&[
            ("БАЗОВЫЕ МОДЫ", true, None),
            ("ФИКСЫ БАГОВ ВАНИЛИ", false, Some("БАЗОВЫЕ МОДЫ")),
            ("ГРАФИКА - ОСТАЛЬНОЕ", true, None),
            ("ФИКСЫ", false, Some("ГРАФИКА - ОСТАЛЬНОЕ")),
            ("ГГ & НПС & СУЩЕСТВА", true, None),
            ("АНИМАЦИИ", true, None),
            ("НПС", false, Some("АНИМАЦИИ")),
            ("IDLE-АНИМАЦИИ", false, Some("АНИМАЦИИ")),
            ("ЭКИПИРОВКА", true, None),
            ("БРОНЯ", false, Some("ЭКИПИРОВКА")),
            ("ОРУЖИЕ И ЗАКЛИНАНИЯ", true, None),
            ("ОРУЖИЕ", false, Some("ОРУЖИЕ И ЗАКЛИНАНИЯ")),
        ]);
        let set = AutoSectionsSettings::default();
        let m = |id: &'static str| {
            match_section(&cat(id, Confidence::High), &s, &set)
                .unwrap()
                .section
        };
        assert_eq!(m("animations"), "АНИМАЦИИ");
        assert_eq!(
            m("characters-npc"),
            "ГГ & НПС & СУЩЕСТВА",
            "not НПС under АНИМАЦИИ"
        );
        assert_eq!(m("fixes"), "ФИКСЫ БАГОВ ВАНИЛИ");
        assert_eq!(m("armor-weapons"), "ЭКИПИРОВКА");
    }

    #[test]
    fn russian_section_names() {
        let s = secs(&[
            "БАЗОВЫЕ МОДЫ",
            "SKSE",
            "ГРАФИКА - ОСНОВНОЕ",
            "ГРАФИКА - ГОРОДА И ПОСЕЛЕНИЯ",
            "ТРАВА",
            "АНИМАЦИИ",
            "ФИКСЫ АНИМАЦИЙ",
            "IDLE-АНИМАЦИИ",
            "БОЕВЫЕ АНИМАЦИИ ОТ ТРЕТЬЕГО ЛИЦА",
            "БРОНЯ",
            "ОРУЖИЕ И ЗАКЛИНАНИЯ",
            "ИНТЕРФЕЙС",
            "ЗВУК",
            "ПРЕСЕТЫ ТЕЛ И BODYSLIDE",
            "ПРЕСЕТЫ ЛИЦ СООБЩЕСТВА",
            "ПОГОДА И ЦВЕТОКОРРЕКЦИЯ",
            "РАЗНЫЕ ПАТЧИ",
            "ФИКСЫ БАГОВ ВАНИЛИ",
            "НОВЫЕ КВЕСТЫ",
            "ВАЙТРАН",
        ]);
        let set = AutoSectionsSettings::default();
        let m = |id: &'static str| {
            match_section(&cat(id, Confidence::High), &s, &set)
                .unwrap()
                .section
        };
        assert_eq!(m("animations"), "АНИМАЦИИ");
        assert_eq!(m("armor-weapons"), "БРОНЯ");
        assert_eq!(m("ui"), "ИНТЕРФЕЙС");
        assert_eq!(m("audio"), "ЗВУК");
        assert_eq!(m("body-physics"), "ПРЕСЕТЫ ТЕЛ И BODYSLIDE");
        assert_eq!(m("characters-npc"), "ПРЕСЕТЫ ЛИЦ СООБЩЕСТВА");
        assert_eq!(m("lighting-weather"), "ПОГОДА И ЦВЕТОКОРРЕКЦИЯ");
        assert_eq!(m("patches"), "РАЗНЫЕ ПАТЧИ");
        assert_eq!(m("fixes"), "ФИКСЫ БАГОВ ВАНИЛИ");
        assert_eq!(m("quests"), "НОВЫЕ КВЕСТЫ");
        assert_eq!(m("frameworks"), "SKSE");
        assert_eq!(m("landscape-environment"), "ТРАВА");
        assert_eq!(m("cities-locations"), "ГРАФИКА - ГОРОДА И ПОСЕЛЕНИЯ");
        assert_eq!(m("textures"), "ГРАФИКА - ОСНОВНОЕ");
        // Nothing matches: a new section in the list's style (upper case).
        let t = match_section(&cat("translations", Confidence::Medium), &s, &set).unwrap();
        assert_eq!(
            (t.section.as_str(), t.exists, t.title.as_str()),
            ("ПЕРЕВОДЫ", false, "Переводы")
        );
        // Low confidence or createMissing off: nothing.
        assert!(match_section(&cat("translations", Confidence::Low), &s, &set).is_none());
        let off = AutoSectionsSettings {
            create_missing: false,
            ..Default::default()
        };
        assert!(match_section(&cat("translations", Confidence::High), &s, &off).is_none());
        // Outputs and «other» are never sectioned; disabled settings give nothing.
        assert!(match_section(&cat("generator-output", Confidence::High), &s, &set).is_none());
        let disabled = AutoSectionsSettings {
            enabled: false,
            ..Default::default()
        };
        assert!(match_section(&cat("animations", Confidence::High), &s, &disabled).is_none());
    }

    #[test]
    fn english_names_settings_override_and_case() {
        let s = secs(&[
            "Animations",
            "Textures & Visuals",
            "Armor and Weapons",
            "Bug Fixes",
            "Patches",
            "UI",
        ]);
        let mut set = AutoSectionsSettings::default();
        let m = |id: &'static str, set: &AutoSectionsSettings| {
            match_section(&cat(id, Confidence::High), &s, set).unwrap()
        };
        assert_eq!(m("animations", &set).section, "Animations");
        assert_eq!(m("textures", &set).section, "Textures & Visuals");
        assert_eq!(m("armor-weapons", &set).section, "Armor and Weapons");
        assert_eq!(m("fixes", &set).section, "Bug Fixes");
        assert_eq!(m("ui", &set).section, "UI");
        // Mixed-case list: the new section keeps the Russian title as is.
        assert_eq!(m("audio", &set).section, "Звук и музыка");
        set.map.push(crate::types::SectionMapEntry {
            category: "animations".into(),
            title: "Анимации".into(),
            section: Some("patches".into()),
        });
        let t = m("animations", &set);
        assert_eq!((t.section.as_str(), t.exists), ("Patches", true));
        set.map[0].section = Some("Мои анимации".into());
        let t = m("animations", &set);
        assert_eq!((t.section.as_str(), t.exists), ("Мои анимации", false));
    }

    #[test]
    fn section_categories() {
        assert_eq!(section_category("АНИМАЦИИ").unwrap().0, "animations");
        assert_eq!(section_category("БОЕВАЯ СИСТЕМА").unwrap().0, "gameplay");
        assert_eq!(section_category("ENB LIGHT").unwrap().0, "lighting-weather");
        assert_eq!(section_category("ВАЙТРАН").unwrap().0, "cities-locations");
        assert_eq!(section_category("БОЕВЫЕ АНИМАЦИИ ОТ ТРЕТЬЕГО ЛИЦА"), None);
        assert_eq!(section_category("АУТПУТЫ").unwrap().0, "generator-output");
    }

    #[test]
    fn clean_names() {
        assert_eq!(
            clean_section_name("  Анимации  и  позы. ").unwrap(),
            "Анимации и позы"
        );
        assert_eq!(clean_section_name("a<b>:c").unwrap(), "abc");
        assert!(clean_section_name("CON").is_none());
        assert!(clean_section_name(" ... ").is_none());
    }
}
