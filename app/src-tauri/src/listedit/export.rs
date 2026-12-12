//! «Экспорт списка» (`getModListText` / `saveModList`): the active profile's list in list order,
//! as readable text by sections or as a CSV table. Read-only.
//!
//! - **text**: a header line (the build's name — the owner's own, else the instance folder —,
//!   the profile, the date), the counts, then `== Раздел ==` blocks (mods before the first
//!   separator under «Без раздела»); a mod is `  [x] Name` / `  [ ] Name` (with `enabledOnly`
//!   only switched-on mods, without the box), then ` — <version> · <link>` when known (the
//!   custom link, else the Nexus page). Sections without a mod left are not written. CRLF.
//! - **csv**: UTF-8 with a BOM (Excel opens Cyrillic right), `;` between cells, CRLF, RFC 4180
//!   quoting (a cell with `;`, `"` or a line break in quotes, `"` doubled), a cell starting with
//!   `=` `+` `-` `@` (or a tab / CR) prefixed with `'` against formula injection; columns
//!   Приоритет; Раздел; Мод; Включён; Версия; Автор; Nexus ID; Ссылка; Заметка (the short note).
//!
//! A section is named as the list shows it ([`section_name`]: «------ ГРАФИКА -----» → «ГРАФИКА»).
//! Mods are the regular rows and the game's own entries the list shows (DLC, Creation Club);
//! copies («_backup») are left out — MO2 never lists them in `modlist.txt` either.

use crate::api::ModRow;

/// Section of the mods above the first separator.
pub const NO_SECTION: &str = "Без раздела";
/// The CSV header.
pub const CSV_HEADER: &str = "Приоритет;Раздел;Мод;Включён;Версия;Автор;Nexus ID;Ссылка;Заметка";

/// One mod of the export.
#[derive(Debug, Clone)]
pub struct Item<'a> {
    pub row: &'a ModRow,
    /// The section's name as the list shows it ([`section_name`]); `None` = above every
    /// separator.
    pub section: Option<String>,
}

/// Characters a section name is framed with («------ ГРАФИКА -----»).
fn frame(c: char) -> bool {
    matches!(c, '-' | '_' | '=' | '~' | '*' | '.') || c.is_whitespace()
}

/// The name of a section as the list shows it (`app/src/format.ts` `sectionName`): the folder
/// without a trailing `_separator` (any case) and the framing characters after it, then without
/// the framing characters `- _ = ~ * .` and spaces at both ends; «Раздел» when nothing is left.
/// «------ ГРАФИКА -----_separator» → «ГРАФИКА».
pub fn section_name(folder: &str) -> String {
    let lower = folder.to_ascii_lowercase();
    const SUFFIX: &str = "_separator";
    let mut cut = folder.len();
    let mut from = 0;
    while let Some(p) = lower[from..].find(SUFFIX) {
        let at = from + p;
        if folder[at + SUFFIX.len()..].chars().all(frame) {
            cut = at;
            break;
        }
        from = at + 1;
    }
    let name = folder[..cut].trim_matches(frame);
    if name.is_empty() {
        "Раздел".into()
    } else {
        name.to_string()
    }
}

/// The mods of `rows` (list order) with their section names; `skip` = rows left out (copies).
pub fn items<'a>(rows: &'a [ModRow], skip: &dyn Fn(&ModRow) -> bool) -> Vec<Item<'a>> {
    let mut out = Vec::new();
    let mut section: Option<String> = None;
    for r in rows {
        if r.is_separator {
            section = Some(section_name(&r.name));
            continue;
        }
        if skip(r) {
            continue;
        }
        out.push(Item { row: r, section: section.clone() });
    }
    out
}

fn link(r: &ModRow) -> String {
    r.url.clone().unwrap_or_default()
}

/// The text export (see the module docs).
pub fn text(title: &str, profile: &str, date: &str, items: &[Item], enabled_only: bool) -> String {
    let on = items.iter().filter(|i| i.row.enabled).count();
    let mut out: Vec<String> = vec![
        format!("{title} · профиль «{profile}» · {date}"),
        format!("Модов: {}, включено: {on}", items.len()),
    ];
    let mut section: Option<Option<&str>> = None;
    for i in items.iter().filter(|i| !enabled_only || i.row.enabled) {
        let cur = i.section.as_deref();
        if section != Some(cur) {
            section = Some(cur);
            out.push(String::new());
            out.push(format!("== {} ==", cur.unwrap_or(NO_SECTION)));
        }
        let extra: Vec<String> = [i.row.version.clone().unwrap_or_default(), link(i.row)]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect();
        let mark = if enabled_only {
            "  "
        } else if i.row.enabled {
            "  [x] "
        } else {
            "  [ ] "
        };
        let tail = if extra.is_empty() {
            String::new()
        } else {
            format!(" — {}", extra.join(" · "))
        };
        out.push(format!("{mark}{}{tail}", i.row.name));
    }
    let mut s = out.join("\r\n");
    s.push_str("\r\n");
    s
}

/// One CSV cell (RFC 4180). A value that starts with `=` `+` `-` `@`, a tab or CR gets a leading
/// `'` first, so Excel never takes it for a formula (OWASP «CSV Injection»): «- ГРАФИКА -» is
/// shown as text.
pub fn cell(v: &str) -> String {
    let v: std::borrow::Cow<str> = if v.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{v}").into()
    } else {
        v.into()
    };
    if v.contains([';', '"', '\r', '\n']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.into_owned()
    }
}

/// The CSV export (see the module docs).
pub fn csv(items: &[Item], enabled_only: bool) -> String {
    let mut s = String::from("\u{feff}");
    s.push_str(CSV_HEADER);
    s.push_str("\r\n");
    for i in items.iter().filter(|i| !enabled_only || i.row.enabled) {
        let r = i.row;
        let cells = [
            r.priority.to_string(),
            i.section.as_deref().unwrap_or(NO_SECTION).to_string(),
            r.name.clone(),
            if r.enabled { "да" } else { "нет" }.to_string(),
            r.version.clone().unwrap_or_default(),
            r.author.clone().unwrap_or_default(),
            r.nexus_id.map(|n| n.to_string()).unwrap_or_default(),
            link(r),
            r.comments.clone().unwrap_or_default(),
        ];
        s.push_str(&cells.iter().map(|c| cell(c)).collect::<Vec<_>>().join(";"));
        s.push_str("\r\n");
    }
    s
}

/// A file name for the save dialog: `<build> — <profile>.<ext>` without the characters Windows
/// does not allow (as `_`), at most 150 characters before the extension.
pub fn file_name(title: &str, profile: &str, ext: &str) -> String {
    let base = format!("{title} — {profile}");
    let mapped: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cut: String = mapped.trim().chars().take(150).collect();
    let mut base = cut.trim_end_matches(['.', ' ']).to_string();
    if base.is_empty() {
        base = "Список модов".into();
    }
    format!("{base}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u32, name: &str, sep: bool, on: bool) -> ModRow {
        ModRow {
            id,
            priority: id,
            name: if sep { format!("{name}_separator") } else { name.into() },
            display_name: name.into(),
            enabled: on,
            is_separator: sep,
            section_id: None,
            category: None,
            category_ids: Vec::new(),
            version: None,
            newest_version: None,
            nexus_id: None,
            url: None,
            author: None,
            size_bytes: None,
            overwrites: 0,
            overwritten: 0,
            fully_overwritten: false,
            has_plugins: 0,
            has_root: false,
            locked: false,
            notes: None,
            comments: None,
            color: None,
            endorsed: None,
            tracked: None,
            update_ignored: false,
            backup_of: None,
            shared_bytes: None,
            try_on: None,
        }
    }

    fn sample() -> Vec<ModRow> {
        let mut first = row(0, "Без секции; мод", false, true);
        first.version = Some("1.0".into());
        let sec = row(1, "Графика", true, false);
        let mut a = row(2, "SkyUI", false, true);
        a.version = Some("5.2".into());
        a.nexus_id = Some(12604);
        a.url = Some("https://www.nexusmods.com/skyrimspecialedition/mods/12604".into());
        a.author = Some("schlangster".into());
        a.comments = Some("Не трогать, \"важно\"".into());
        let off = row(3, "Off \"Mod\"", false, false);
        let empty = row(4, "Пустой раздел", true, false);
        let only_off = row(5, "Только выключенные", true, false);
        let off2 = row(6, "Выключенный", false, false);
        let mut copy = row(7, "SkyUI_backup1", false, false);
        copy.backup_of = Some("SkyUI".into());
        vec![first, sec, a, off, empty, only_off, off2, copy]
    }

    #[test]
    fn text_by_sections() {
        let rows = sample();
        let it = items(&rows, &|r| r.backup_of.is_some());
        let t = text("Моя сборка", "Default", "30.11.2026", &it, false);
        assert_eq!(
            t,
            "Моя сборка · профиль «Default» · 30.11.2026\r\nМодов: 4, включено: 2\r\n\r\n\
             == Без раздела ==\r\n  [x] Без секции; мод — 1.0\r\n\r\n\
             == Графика ==\r\n  [x] SkyUI — 5.2 · https://www.nexusmods.com/skyrimspecialedition/mods/12604\r\n  [ ] Off \"Mod\"\r\n\r\n\
             == Только выключенные ==\r\n  [ ] Выключенный\r\n"
        );
        let t = text("Моя сборка", "Default", "30.11.2026", &it, true);
        assert_eq!(
            t,
            "Моя сборка · профиль «Default» · 30.11.2026\r\nМодов: 4, включено: 2\r\n\r\n\
             == Без раздела ==\r\n  Без секции; мод — 1.0\r\n\r\n\
             == Графика ==\r\n  SkyUI — 5.2 · https://www.nexusmods.com/skyrimspecialedition/mods/12604\r\n"
        );
    }

    #[test]
    fn csv_with_bom_semicolons_and_quotes() {
        let rows = sample();
        let it = items(&rows, &|r| r.backup_of.is_some());
        let c = csv(&it, false);
        assert!(c.starts_with("\u{feff}Приоритет;Раздел;Мод;Включён;Версия;Автор;Nexus ID;Ссылка;Заметка\r\n"));
        let lines: Vec<&str> = c.trim_start_matches('\u{feff}').split("\r\n").collect();
        assert_eq!(lines[1], "0;Без раздела;\"Без секции; мод\";да;1.0;;;;");
        assert_eq!(
            lines[2],
            "2;Графика;SkyUI;да;5.2;schlangster;12604;https://www.nexusmods.com/skyrimspecialedition/mods/12604;\"Не трогать, \"\"важно\"\"\""
        );
        assert_eq!(lines[3], "3;Графика;\"Off \"\"Mod\"\"\";нет;;;;;");
        assert_eq!(lines[4], "6;Только выключенные;Выключенный;нет;;;;;");
        assert_eq!(lines.len(), 6, "a copy is not exported; the file ends with CRLF");
        let on = csv(&it, true);
        assert_eq!(on.trim_start_matches('\u{feff}').split("\r\n").count(), 4);
        assert_eq!(cell("a\nb"), "\"a\nb\"");
    }

    #[test]
    fn csv_cells_are_never_formulas() {
        assert_eq!(cell("=HYPERLINK(\"x\")"), "\"'=HYPERLINK(\"\"x\"\")\"");
        assert_eq!(cell("+1"), "'+1");
        assert_eq!(cell("-- ГРАФИКА --"), "'-- ГРАФИКА --");
        assert_eq!(cell("@SUM(A1)"), "'@SUM(A1)");
        assert_eq!(cell("\tx"), "'\tx");
        assert_eq!(cell("\rx"), "\"'\rx\"");
        assert_eq!(cell("Mod-Name = 1"), "Mod-Name = 1", "only a leading character counts");
        assert_eq!(cell("12604"), "12604");
        // The text format keeps the names as they are; a section is shown by its clean name.
        let mut r = row(1, "=cmd", false, true);
        r.priority = 1;
        let rows = vec![row(0, "------ ГРАФИКА -----", true, false), r];
        let it = items(&rows, &|_| false);
        assert!(text("t", "p", "d", &it, false).contains("== ГРАФИКА ==\r\n  [x] =cmd\r\n"));
        assert!(csv(&it, false).contains("\r\n1;ГРАФИКА;'=cmd;да;;;;;\r\n"));
    }

    #[test]
    fn section_names_as_the_list_shows_them() {
        assert_eq!(section_name("------ ГРАФИКА -----_separator"), "ГРАФИКА");
        assert_eq!(section_name("- ПОДДЕРЖКА ОСУЩЕСТВЛЯЕТСЯ НА СЛЕДУЮЩИХ РЕСУРСАХ_separator"), "ПОДДЕРЖКА ОСУЩЕСТВЛЯЕТСЯ НА СЛЕДУЮЩИХ РЕСУРСАХ");
        assert_eq!(section_name("Графика_SEPARATOR ~~"), "Графика");
        assert_eq!(section_name("a_separator_separator"), "a_separator");
        assert_eq!(section_name("Звук_separator"), "Звук");
        assert_eq!(section_name("== *. _ =_separator"), "Раздел");
        assert_eq!(section_name("Без суффикса"), "Без суффикса");
    }

    #[test]
    fn safe_file_names() {
        assert_eq!(file_name("Моя: сборка", "V5.5 NO-LORE", "csv"), "Моя_ сборка — V5.5 NO-LORE.csv");
        assert_eq!(file_name("a/b", "p?", "txt"), "a_b — p_.txt");
    }
}
