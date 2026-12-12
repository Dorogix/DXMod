//! «Рецепты», stage B: a [`Scan`] and the user's options → the export plan (`RecipeExportPlan`).
//! Fast: every option change is answered from the same scan (only the small files of the mods that
//! go in whole are compared, once per scan, [`super::copies`]).
//!
//! - Scope "full": every mod is in the recipe with its class. Scope "addon": the mods whose
//!   folders appeared after the base day (the given one, else the day most folders appeared) plus
//!   `include` are in it with their class; the other mods are `base` (the player has them from
//!   the base build); a later mod in `exclude` is `base` too but left out of the recipe.
//! - Default decisions by class: nexus → link, generated → rebuild, game → requirement, dxmod →
//!   dxmod, other-site / unknown → manual, base → base; a disabled mod with `onlyEnabled` →
//!   leave-out. The user's decision counts only when it is one of the row's `choices` (a generator
//!   judged by the folder's name alone may also be manual or bundled).
//! - Rights, in both scopes: a mod without a Nexus page that appeared on or before the DETECTED base
//!   day (or on an unknown one) is the authored build's: going along by hand or whole (manual,
//!   bundle) it needs its author's permission, louder when its files go in.

use std::collections::{HashMap, HashSet};

use doryx_core::text::fold_case;

use super::copies;
use super::scan::{Scan, ScanMod, web_link};
use crate::api::{
    RecipeClassTotal, RecipeDay, RecipeDecisionTotal, RecipeEditedFiles, RecipeExportOptions,
    RecipeExportPlan, RecipeFomod, RecipeForeignCopies, RecipeGame, RecipeModClass as Cls, RecipeModDecision as Dec,
    RecipeModRow, RecipeScope,
};
use crate::nexus::size_text;
use crate::ru;

/// Days listed in the plan.
pub const MAX_DAYS: usize = 12;
/// Examples of edited files per row.
pub const EDITED_EXAMPLES: usize = 5;

pub const NOTE_LINKLESS: &str =
    "Нет ссылки: впишите, где игроку взять этот мод, или отметьте «Мой — целиком».";
pub const NOTE_BAD_LINK: &str =
    "Ссылка не похожа на адрес сайта (нужно http:// или https://): в рецепт она не попадёт.";
pub const NOTE_AUTHORED: &str = "Файл основной сборки: на выкладку нужно разрешение её автора.";
pub const NOTE_AUTHORED_BUNDLE: &str = "Файлы этого мода кладутся в рецепт целиком: без письменного разрешения автора основной сборки выкладывать такой рецепт нельзя.";
pub const NO_BASE_NAME: &str =
    "Основная сборка не названа: игрок не узнает, что поставить первым.";
pub const NO_BASE_DAY: &str = "День основной сборки не найден: у папок модов нет даты появления. Укажите день основы.";
pub const NOTE_SKSE_INI: &str = "Среди изменённых есть INI: SKSE-плагины переписывают свои INI при каждом запуске игры — это не обязательно ваши правки.";
pub const NOTE_OTHER_SITE_BUNDLE: &str =
    "Мод с другого сайта кладётся целиком: на это нужно разрешение его автора.";
/// What the check of copies covered, with every bundled mod.
pub const CHECKED: &str = "Копии чужих файлов искались среди файлов от 64 КБ по индексу «Склада» и среди мелких с тем же путём: остальное проверьте сами.";
pub const CHECKED_NO_INDEX: &str = "Индекса «Склада без дублей» у сборки нет: копии чужих файлов искались только среди файлов с тем же путём. Запустите в «Складе» поиск дублей, остальное проверьте сами.";

/// Mods named in a warning.
const MAX_NAMES: usize = 10;

const MODS: [&str; 3] = ["мод", "мода", "модов"];
const FILES: [&str; 3] = ["файл", "файла", "файлов"];

/// What the user may pick for a mod of class `cls` (`Base`: its base mods); a generator `guessed`
/// by the folder's name may be an ordinary mod after all.
pub fn choices_of(cls: Cls, guessed: bool) -> Vec<Dec> {
    match cls {
        Cls::Nexus => vec![Dec::Link, Dec::LeaveOut],
        Cls::Generated if guessed => vec![Dec::Rebuild, Dec::Manual, Dec::Bundle, Dec::LeaveOut],
        Cls::Generated => vec![Dec::Rebuild, Dec::LeaveOut],
        Cls::Game => vec![Dec::Requirement, Dec::LeaveOut],
        Cls::Dxmod => vec![Dec::Dxmod, Dec::LeaveOut],
        Cls::OtherSite | Cls::Unknown => vec![Dec::Manual, Dec::Bundle, Dec::LeaveOut],
        Cls::Base => vec![Dec::Base],
    }
}

/// The default decision of class `cls`.
pub fn default_of(cls: Cls) -> Dec {
    match cls {
        Cls::Nexus => Dec::Link,
        Cls::Generated => Dec::Rebuild,
        Cls::Game => Dec::Requirement,
        Cls::Dxmod => Dec::Dxmod,
        Cls::OtherSite | Cls::Unknown => Dec::Manual,
        Cls::Base => Dec::Base,
    }
}

/// `YYYY-MM-DD`.
pub fn valid_day(d: &str) -> bool {
    chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok() && d.len() == 10
}

/// `31.10` of `2026-10-31`.
fn short_day(d: &str) -> String {
    let p: Vec<&str> = d.split('-').collect();
    match p.as_slice() {
        [_, m, day] => format!("{day}.{m}"),
        _ => d.to_string(),
    }
}

/// «А, Б» or «А, Б и ещё 3».
fn names<'a>(list: impl Iterator<Item = &'a str>) -> String {
    let all: Vec<&str> = list.collect();
    let shown = all[..all.len().min(MAX_NAMES)].join(", ");
    match all.len().saturating_sub(MAX_NAMES) {
        0 => shown,
        more => format!("{shown} и ещё {more}"),
    }
}

fn folded_set(v: &[String]) -> HashSet<String> {
    v.iter().map(|s| fold_case(s.trim()).into_owned()).collect()
}

/// The decision of every row of `plan` by folded mod name (the export's view of it).
pub fn decisions(plan: &RecipeExportPlan) -> HashMap<String, Dec> {
    plan.rows
        .iter()
        .map(|r| (fold_case(&r.name).into_owned(), r.decision))
        .collect()
}

/// Whether an edited file is an SKSE plugin's INI (those are rewritten by the plugins).
fn is_skse_ini(path: &str) -> bool {
    let l = path.to_ascii_lowercase();
    l.ends_with(".ini") && l.contains(r"skse\plugins\")
}

/// The recipe's plugin lists: (load order, active, locked) without the plugins only left-out
/// mods provide (a plugin of the game's Data folder or of no mod stays).
pub fn recipe_plugins(
    scan: &Scan,
    decided: &HashMap<String, Dec>,
) -> (Vec<String>, Vec<String>, Vec<(String, u32)>) {
    let mut providers: HashMap<String, Vec<bool>> = HashMap::new();
    for m in scan.mods.iter().filter(|m| m.is_mod()) {
        let out = decided.get(fold_case(&m.name).as_ref()) == Some(&Dec::LeaveOut);
        for p in &m.plugins {
            providers.entry(fold_case(p).into_owned()).or_default().push(out);
        }
    }
    let keep = |p: &str| {
        let f = fold_case(p);
        scan.data_plugins.contains(f.as_ref())
            || providers
                .get(f.as_ref())
                .is_none_or(|v| v.iter().any(|out| !out))
    };
    let order: Vec<String> = match &scan.loadorder {
        Some(l) if !l.is_empty() => l.clone(),
        _ => scan.plugins_txt.iter().map(|(n, _)| n.clone()).collect(),
    };
    let loadorder = order.into_iter().filter(|p| keep(p)).collect();
    let active = scan
        .plugins_txt
        .iter()
        .filter(|(n, a)| *a && keep(n))
        .map(|(n, _)| n.clone())
        .collect();
    let locked = scan
        .locked
        .iter()
        .filter(|(n, _)| keep(n))
        .cloned()
        .collect();
    (loadorder, active, locked)
}

/// A mod of the authored build that goes along by hand or whole: no Nexus page, its folder there on
/// or before the detected base day (or at an unknown time). A left-out one is in no recipe.
fn authored(m: &ScanMod, cls: Cls, decision: Dec, detected: Option<&str>) -> bool {
    cls != Cls::Base
        && m.nexus.is_none()
        && matches!(decision, Dec::Manual | Dec::Bundle)
        && detected.is_none_or(|b| m.day.as_deref().is_none_or(|d| d <= b))
}

/// The options as the rows need them (names folded).
struct Ctx<'a> {
    opts: &'a RecipeExportOptions,
    /// The base day in use (`None`: a full recipe).
    base_day: Option<&'a str>,
    /// The detected one: whose files are the authored build's.
    detected: Option<&'a str>,
    include: HashSet<String>,
    exclude: HashSet<String>,
    own: HashMap<String, Dec>,
    links: HashMap<String, String>,
}

/// What becomes of one mod.
struct Decided {
    cls: Cls,
    choices: Vec<Dec>,
    default: Dec,
    decision: Dec,
}

fn decide(m: &ScanMod, ctx: &Ctx<'_>) -> Decided {
    let opts = ctx.opts;
    let key = fold_case(&m.name).into_owned();
    // Unknown day: counted with the base build.
    let later = ctx
        .base_day
        .is_none_or(|b| m.day.as_deref().is_some_and(|d| d > b));
    let (in_addon, excluded) = match ctx.base_day {
        None => (true, false),
        Some(_) => {
            let out = ctx.exclude.contains(&key);
            ((later || ctx.include.contains(&key)) && !out, later && out)
        }
    };
    let cls = if in_addon { m.class } else { Cls::Base };
    let choices = if excluded { vec![Dec::LeaveOut] } else { choices_of(cls, m.guessed) };
    let mut def = if excluded { Dec::LeaveOut } else { default_of(cls) };
    if !m.enabled && opts.only_enabled && cls != Cls::Base {
        def = Dec::LeaveOut;
    }
    let decision = ctx
        .own
        .get(&key)
        .copied()
        .filter(|d| choices.contains(d))
        .unwrap_or(def);
    Decided {
        cls,
        choices,
        default: def,
        decision,
    }
}

/// The row of one mod (`copies`: those inside a mod that goes in whole).
fn row(
    m: &ScanMod,
    decided: Decided,
    copies: Option<RecipeForeignCopies>,
    ctx: &Ctx<'_>,
) -> RecipeModRow {
    let Decided {
        cls,
        choices,
        default: def,
        decision,
    } = decided;
    let key = fold_case(&m.name).into_owned();
    // The user's own link counts as it stands in its field: emptied = no link; not a web address
    // (a local path, «file:») = none either, said in a note.
    let given = ctx.links.get(&key);
    let url = match given {
        Some(l) => web_link(Some(l)),
        None => m.url.clone(),
    };
    let mut notes = Vec::new();
    if decision == Dec::Manual && url.is_none() {
        let bad = given.is_some_and(|l| !l.is_empty());
        notes.push(if bad { NOTE_BAD_LINK } else { NOTE_LINKLESS }.to_string());
    }
    if m.guessed && cls == Cls::Generated {
        notes.push(format!(
            "Считается выводом генератора по имени папки ({}): игрок пересоберёт его сам. Если это обычный мод, выберите «вручную» или «целиком» — иначе игрок его не получит.",
            m.tool.as_deref().unwrap_or("генератор")
        ));
    }
    if authored(m, cls, decision, ctx.detected) {
        notes.push(NOTE_AUTHORED.to_string());
        if decision == Dec::Bundle {
            notes.push(NOTE_AUTHORED_BUNDLE.to_string());
        }
    }
    if m.page_files > 1 {
        notes.push(format!(
            "В мод поставлено несколько файлов этой страницы Nexus ({}): в рецепте — последний, остальное DXMod игрока подберёт по отпечатку.",
            m.page_files
        ));
    }
    let edited = (m.class == Cls::Nexus && m.facts.edited_count > 0).then(|| RecipeEditedFiles {
        files: m.facts.edited_count,
        examples: m.facts.edited.iter().take(EDITED_EXAMPLES).cloned().collect(),
    });
    if let Some(e) = &edited {
        notes.push(if cls == Cls::Base {
            format!(
                "Изменено после установки: {} — дополнение эти правки не переносит.",
                ru::count(e.files as usize, FILES)
            )
        } else {
            format!(
                "Изменено после установки: {} — не перенесётся: игрок получит файлы как на Nexus.",
                ru::count(e.files as usize, FILES)
            )
        });
        if m.facts.edited.iter().any(|p| is_skse_ini(p)) {
            notes.push(NOTE_SKSE_INI.to_string());
        }
    }
    let foreign = match decision {
        Dec::Bundle => copies,
        _ if choices.contains(&Dec::Bundle) => m.foreign.clone(),
        _ => None,
    };
    if decision == Dec::Bundle {
        if let Some(f) = &foreign {
            notes.push(format!(
                "Внутри — копии файлов модов с Nexus: {} ({}). Класть их можно только с разрешения авторов.",
                ru::count(f.files as usize, FILES),
                size_text(f.bytes)
            ));
        }
        if m.class == Cls::OtherSite {
            notes.push(NOTE_OTHER_SITE_BUNDLE.to_string());
        }
    }
    RecipeModRow {
        name: m.name.clone(),
        priority: m.priority,
        section: m.section.clone(),
        enabled: m.enabled,
        cls,
        decision,
        default_decision: def,
        choices,
        nexus: m.nexus.clone(),
        url,
        installed_at: m.installed_at.clone(),
        bytes: m.facts.bytes,
        files: m.facts.files,
        fomod: if m.fomod.is_some() {
            RecipeFomod::Recorded
        } else {
            RecipeFomod::None
        },
        foreign_copies: foreign,
        edited_files: edited,
        notes,
    }
}

/// The plan of `opts` over `scan` (`ms` is the caller's). Rejects a malformed base day, an addon
/// without one, and ends early when `run` is cancelled.
pub fn plan(
    scan: &Scan,
    opts: &RecipeExportOptions,
    run: &copies::Run<'_>,
) -> Result<RecipeExportPlan, String> {
    let given = opts
        .base_day
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty());
    if let Some(d) = given
        && !valid_day(d)
    {
        return Err(format!("День основы указан неверно: «{d}» (нужно ГГГГ-ММ-ДД)."));
    }
    let detected = scan.detected_base_day.as_deref();
    let base_day = match opts.scope {
        RecipeScope::Full => None,
        RecipeScope::Addon => Some(given.or(detected).ok_or(NO_BASE_DAY)?),
    };
    let ctx = Ctx {
        opts,
        base_day,
        detected,
        include: folded_set(&opts.include),
        exclude: folded_set(&opts.exclude),
        own: opts
            .decisions
            .iter()
            .map(|(k, v)| (fold_case(k.trim()).into_owned(), *v))
            .collect(),
        links: opts
            .manual_links
            .iter()
            .map(|(k, v)| (fold_case(k.trim()).into_owned(), v.trim().to_string()))
            .collect(),
    };
    let decided: Vec<(&ScanMod, Decided)> = scan
        .mods
        .iter()
        .filter(|m| m.is_mod())
        .map(|m| (m, decide(m, &ctx)))
        .collect();
    let whole: Vec<&ScanMod> = decided
        .iter()
        .filter(|(_, d)| d.decision == Dec::Bundle)
        .map(|(m, _)| *m)
        .collect();
    let mut copied = copies::of_whole(scan, &whole, run).ok_or(super::export::CANCELLED)?;
    let rows: Vec<RecipeModRow> = decided
        .into_iter()
        .map(|(m, d)| row(m, d, copied.remove(m.name.as_str()), &ctx))
        .collect();

    let mut totals: Vec<RecipeClassTotal> = Vec::new();
    let mut decided: Vec<RecipeDecisionTotal> = Vec::new();
    for r in &rows {
        match totals.iter_mut().find(|t| t.cls == r.cls) {
            Some(t) => {
                t.mods += 1;
                t.bytes += r.bytes;
            }
            None => totals.push(RecipeClassTotal {
                cls: r.cls,
                mods: 1,
                bytes: r.bytes,
            }),
        }
        match decided.iter_mut().find(|t| t.decision == r.decision) {
            Some(t) => {
                t.mods += 1;
                t.bytes += r.bytes;
            }
            None => decided.push(RecipeDecisionTotal {
                decision: r.decision,
                mods: 1,
                bytes: r.bytes,
            }),
        }
    }
    totals.sort_by_key(|t| t.cls);
    decided.sort_by_key(|t| t.decision);

    let linkless = rows
        .iter()
        .filter(|r| r.decision == Dec::Manual && r.url.is_none())
        .count();
    let bundled: Vec<&RecipeModRow> = rows.iter().filter(|r| r.decision == Dec::Bundle).collect();
    let bundle_bytes = bundled.iter().map(|r| r.bytes).sum::<u64>()
        + if opts.overwrite { scan.overwrite_bytes } else { 0 };
    let by_name: HashMap<String, Dec> = rows
        .iter()
        .map(|r| (fold_case(&r.name).into_owned(), r.decision))
        .collect();
    let (loadorder, _, _) = recipe_plugins(scan, &by_name);

    let mut warnings = Vec::new();
    let authored: Vec<&RecipeModRow> = rows
        .iter()
        .filter(|r| r.notes.iter().any(|n| n == NOTE_AUTHORED))
        .collect();
    let authored_whole: Vec<&str> = authored
        .iter()
        .filter(|r| r.decision == Dec::Bundle)
        .map(|r| r.name.as_str())
        .collect();
    if !authored_whole.is_empty() {
        warnings.push(format!(
            "ВНИМАНИЕ: файлы основной сборки кладутся в рецепт целиком ({}): {}. Без письменного разрешения её автора выкладывать такой рецепт нельзя.",
            ru::count(authored_whole.len(), MODS),
            names(authored_whole.iter().copied())
        ));
    }
    if linkless > 0 {
        warnings.push(format!(
            "Без ссылки: {linkless} — игрок не узнает, где {} взять.",
            if linkless == 1 { "его" } else { "их" }
        ));
    }
    let foreign: Vec<&&RecipeModRow> = bundled.iter().filter(|r| r.foreign_copies.is_some()).collect();
    if !foreign.is_empty() {
        let files: u64 = foreign
            .iter()
            .filter_map(|r| r.foreign_copies.as_ref())
            .map(|f| f.files)
            .sum();
        warnings.push(format!(
            "В модах, которые вы кладёте целиком, есть копии чужих файлов: {files} ({}). На них нужно разрешение авторов.",
            names(foreign.iter().map(|r| r.name.as_str()))
        ));
    }
    let other_site = bundled.iter().filter(|r| r.cls == Cls::OtherSite).count();
    if other_site > 0 {
        warnings.push(format!(
            "Моды с других сайтов кладутся целиком ({other_site}): на это нужно разрешение их авторов."
        ));
    }
    let edited: Vec<&RecipeModRow> = rows
        .iter()
        .filter(|r| r.decision == Dec::Link && r.edited_files.is_some())
        .collect();
    if !edited.is_empty() {
        let ini = edited.iter().any(|r| r.notes.iter().any(|n| n == NOTE_SKSE_INI));
        warnings.push(format!(
            "Правки внутри скачанных модов не перенесутся ({}): игрок получит файлы как на Nexus. Важные правки вынесите в свой мод — его рецепт переносит целиком.{}",
            edited.len(),
            if ini {
                " Изменённые INI SKSE-плагинов — часто не правки: плагины переписывают их при каждом запуске игры."
            } else {
                ""
            }
        ));
    }
    if opts.scope == RecipeScope::Addon {
        let base_edited = rows
            .iter()
            .filter(|r| r.decision == Dec::Base && r.edited_files.is_some())
            .count();
        if base_edited > 0 {
            warnings.push(format!(
                "В модах основной сборки есть правки после её установки ({}): дополнение их не переносит.",
                ru::count(base_edited, MODS)
            ));
        }
    }
    if !authored.is_empty() {
        warnings.push(match opts.scope {
            RecipeScope::Full => format!(
                "Полный рецепт повторяет основную сборку: {} без страницы Nexus из дня её распаковки ({}). Выкладывать — только с письменного разрешения её автора.",
                ru::count(authored.len(), MODS),
                detected.map(short_day).unwrap_or_default()
            ),
            RecipeScope::Addon => format!(
                "В дополнении есть моды основной сборки без страницы Nexus ({}): на их выкладку нужно разрешение её автора.",
                names(authored.iter().map(|r| r.name.as_str()))
            ),
        });
    }
    if !bundled.is_empty() {
        warnings.push(if scan.dedup_index { CHECKED } else { CHECKED_NO_INDEX }.into());
    }
    if opts.scope == RecipeScope::Addon && opts.base_name.trim().is_empty() {
        warnings.push(NO_BASE_NAME.into());
    }
    if opts.overwrite {
        warnings.push(format!(
            "Overwrite кладётся в рецепт целиком ({}): проверьте, что там нет чужих файлов и журналов с путями вашего компьютера.",
            size_text(scan.overwrite_bytes)
        ));
    }
    if opts.profile_ini && !scan.personal_inis.is_empty() {
        warnings.push(format!(
            "В настройках профиля есть путь к папке пользователя Windows (в нём имя учётной записи) — {}. Он попадёт в рецепт: поправьте эти ключи или снимите «Настройки профиля (INI)».",
            scan.personal_inis
                .iter()
                .map(|(file, keys)| format!("{file}: {}", names(keys.iter().map(String::as_str))))
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }

    Ok(RecipeExportPlan {
        profile: scan.profile.clone(),
        scope: opts.scope,
        base_day: base_day.map(str::to_string),
        detected_base_day: scan.detected_base_day.clone(),
        days: scan
            .days
            .iter()
            .take(MAX_DAYS)
            .map(|(day, mods)| RecipeDay {
                day: day.clone(),
                mods: *mods,
            })
            .collect(),
        game: RecipeGame {
            runtime: scan.runtime.clone(),
            needs_anniversary: scan.needs_anniversary,
        },
        rows,
        totals,
        decided,
        linkless_manual: linkless,
        bundle_bytes,
        overwrite_bytes: scan.overwrite_bytes,
        plugins: loadorder.len(),
        warnings,
        ms: 0,
    })
}
