//! «Рецепты», stage D, part D4 «Сверка с автором» (`verifyRecipeInstall`): the last install of a
//! recipe in this build ([`super::run`]'s journal) laid against the author's prints. OFFLINE and
//! read-only: the build is only read (nothing is written anywhere in it, no lock taken).
//!
//! - **Which install**: the newest journal of the recipe's path; none, an undone one, one still
//!   running or one that did not reach its profile is refused (Russian).
//! - **Which folder** a line has: the folder the install laid out for it (the plan's: the recipe's
//!   name, «<name> (рецепт)», a bundled mod's), else a folder of the recipe's name — the first the
//!   install's profile lists in `modlist.txt` (enabled or not) and the mods folder has. None:
//!   "absent".
//! - **How a folder is compared**: walked as the exporter made the print ([`export::tree_files`]:
//!   every file under it with its size, `/` separators, links to folders not followed, `meta.ini`
//!   at its root aside); DXMod's own files aside on both sides ([`dxmod_own`]: its temporary
//!   copies `*.dxmod-copy<pid>-<n>` / `*.dxmod-write<pid>-<n>`, its work folders `.dxmod-…`). Paths
//!   are matched case-insensitively; a file of the print not in the folder is "missing", of another
//!   size "sized", a file not in the print "extra". A bundled mod (the author's own files, no
//!   print) is laid against its zip entries' sizes the same way.
//! - **FOMOD**: a mod installed with options (the recipe's choices, the install's record in
//!   `fomod-choices.json`, the journal's step); when it differs, a note says whether the choices
//!   were other than the author's or cannot be told.
//! - **Generators**: one per tool of the recipe's «generate» lines, with «Автоперегенерация»'s
//!   tool when it has one.
//!
//! The folders are walked in parallel (task «recipe-verify», «Моды: i из n»).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Instant, SystemTime};

use doryx_core::text::{eq_fold, fold_case};
use rayon::prelude::*;

use super::export::tree_files;
use super::fomod_choices::{self, FomodRecord};
use super::install::{check_path, tool_label};
use super::read::{self, FomodIn, RecipeFile, Source};
use super::run::{FomodHow, Journal, StepKind, StepState};
use crate::api::{
    RecipeInstallRunState as RunState, RecipeVerify, RecipeVerifyCount, RecipeVerifyFiles,
    RecipeVerifyGenerator, RecipeVerifyRow, RecipeVerifyState as State, TaskOutcome,
};
use crate::error::{AppError, AppResult};
use crate::recovery::instance_data_dir;
use crate::regen::model::RegenTool;
use crate::ru;
use crate::state::Core;

/// Task of `verifyRecipeInstall`.
pub const TASK_VERIFY: &str = "recipe-verify";
/// Examples of a row.
pub const MAX_EXAMPLES: usize = 5;

pub const NOT_INSTALLED: &str = "Этот рецепт в сборке не установлен: сверять нечего.";
pub const STILL_RUNNING: &str = "Установка рецепта ещё идёт: сверьте после неё.";
pub const NO_PROFILE_YET: &str = "Установка рецепта не дошла до профиля: продолжите её, потом сверьте.";
pub const NOTE_BUNDLE: &str = "Свои файлы автора: сверены по размерам из рецепта.";
pub const NOTE_FOMOD_OTHER: &str = "FOMOD: другой выбор вариантов даёт другие файлы — у автора выбрано иначе.";
pub const NOTE_FOMOD_UNKNOWN: &str = "FOMOD: файлы зависят от выбранных вариантов — возможно, у автора выбрано иначе.";
pub const NOTE_BY_GAME: &str = "Лишние файлы обычно пишет сама игра (настройки MCM, данные плагинов, журналы).";
pub const NOTE_BY_GAME_SIZED: &str = "Размер таких файлов обычно меняет сама игра (настройки MCM, данные плагинов, журналы).";
pub const NOTE_GENERATED: &str = "Вывод генератора: соберите его заново.";
pub const NOTE_GENERATED_HERE: &str = "Вывод генератора: не сверяется, его собирают заново.";
pub const NOTE_GAME: &str = "Часть игры: не сверяется.";
pub const NOTE_GAME_ABSENT: &str = "Часть игры: в этой сборке её нет.";
pub const NOTE_DXMOD: &str = "Делает DXMod: не сверяется.";
pub const NOTE_BASE: &str = "Мод основной сборки: отпечатка в рецепте нет.";
pub const NOTE_BASE_ABSENT: &str = "Мода основной сборки нет в этой сборке.";
pub const NOTE_NO_PRINT: &str = "Отпечатка в рецепте нет: сверять не с чем.";
pub const NOTE_NO_FILES: &str = "Файлов этого мода в рецепте нет: сверять не с чем.";
pub const NOTE_FAILED: &str = "Не поставился при установке.";
pub const NOTE_NOT_REACHED: &str = "Установка до него не дошла.";
pub const WARN_NOTHING: &str = "Сверять нечего: у модов профиля нет отпечатков в рецепте.";
pub const WARN_UNFINISHED: &str = "Установка не закончена: сверено то, что успело встать.";
pub const WARN_CHANGED: &str = "Файл рецепта изменился после установки: сверено по нынешнему.";

const MODS: [&str; 3] = ["мод", "мода", "модов"];
const FILES: [&str; 3] = ["файл", "файла", "файлов"];
/// «не хватает 1 файла», «… 3 файлов».
const FILES_GEN: [&str; 3] = ["файла", "файлов", "файлов"];
const EXTRA: [&str; 3] = ["лишний файл", "лишних файла", "лишних файлов"];

// ------------------------------------------------------------------------------ comparing

/// A print: (path with `/`, size) of every file.
pub type Print = Vec<(String, u64)>;

/// A print's lines (`path\tsize`): (path with `/`, size); malformed lines are skipped.
pub fn parse_print(data: &[u8]) -> Print {
    String::from_utf8_lossy(data)
        .lines()
        .filter_map(|l| {
            let (path, size) = l.rsplit_once('\t')?;
            let size = size.trim().parse::<u64>().ok()?;
            let path = path.replace('\\', "/");
            (!path.is_empty()).then_some((path, size))
        })
        .collect()
}

/// DXMod's own files in a mod folder (a path with `/`): its temporary copies (`*.dxmod-copy<pid>-<n>`,
/// `*.dxmod-write<pid>-<n>`, left by a power cut) and anything under its work folders `.dxmod-…`.
pub fn dxmod_own(rel: &str) -> bool {
    let mut parts = rel.split('/').peekable();
    while let Some(p) = parts.next() {
        if p.as_bytes().get(..7).is_some_and(|b| b.eq_ignore_ascii_case(b".dxmod-")) {
            return true;
        }
        if parts.peek().is_none() {
            return doryx_vfs::is_dxmod_temp(std::ffi::OsStr::new(p));
        }
    }
    false
}

/// A file the game (or an SKSE plugin) writes as it runs (a folded path with `/`): MCM settings,
/// PapyrusUtil's stored data, logs.
pub fn game_written(folded: &str) -> bool {
    folded.starts_with("mcm/settings/")
        || folded.starts_with("skse/plugins/storageutildata/")
        || folded.ends_with(".log")
}

/// A folder laid against a print (or a bundled mod's files).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diff {
    /// Files of the print.
    pub checked: usize,
    pub missing: usize,
    pub sized: usize,
    pub extra: usize,
    /// At most [`MAX_EXAMPLES`]: the missing first, then of another size, then extra.
    pub examples: Vec<String>,
    /// Every extra file is one the game writes (`false` without extra files).
    pub extra_by_game: bool,
    /// Every file of another size is one the game writes (`false` without such files).
    pub sized_by_game: bool,
}

impl Diff {
    pub fn same(&self) -> bool {
        self.missing == 0 && self.sized == 0 && self.extra == 0
    }
}

/// A path as the user reads it (`\`).
fn shown(path: &str) -> String {
    path.replace('/', "\\")
}

/// `want` (the print: path with `/`, size) against `have` (the folder's files: path with `/`, size).
/// DXMod's own files are left out on both sides.
pub fn compare<'a>(want: &[(String, u64)], have: impl IntoIterator<Item = (&'a str, u64)>) -> Diff {
    let mut index: HashMap<String, usize> = HashMap::with_capacity(want.len());
    for (i, (path, _)) in want.iter().enumerate() {
        if !dxmod_own(path) {
            index.insert(fold_case(path).into_owned(), i);
        }
    }
    let mut d = Diff {
        checked: index.len(),
        extra_by_game: true,
        sized_by_game: true,
        ..Diff::default()
    };
    let mut seen = vec![false; want.len()];
    let (mut sized, mut extra): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for (path, size) in have {
        if dxmod_own(path) {
            continue;
        }
        let folded = fold_case(path);
        match index.get(folded.as_ref()) {
            Some(&i) => {
                seen[i] = true;
                if want[i].1 != size {
                    d.sized += 1;
                    d.sized_by_game &= game_written(&folded);
                    if sized.len() < MAX_EXAMPLES {
                        sized.push(format!("размер: {}", shown(&want[i].0)));
                    }
                }
            }
            None => {
                d.extra += 1;
                d.extra_by_game &= game_written(&folded);
                if extra.len() < MAX_EXAMPLES {
                    extra.push(format!("лишний: {}", shown(path)));
                }
            }
        }
    }
    for (i, (path, _)) in want.iter().enumerate() {
        if !seen[i] && !dxmod_own(path) && index.get(fold_case(path).as_ref()) == Some(&i) {
            d.missing += 1;
            if d.examples.len() < MAX_EXAMPLES {
                d.examples.push(format!("нет: {}", shown(path)));
            }
        }
    }
    for e in sized.into_iter().chain(extra) {
        if d.examples.len() < MAX_EXAMPLES {
            d.examples.push(e);
        }
    }
    d.extra_by_game &= d.extra > 0;
    d.sized_by_game &= d.sized > 0;
    d
}

/// The folder `dir` laid against `want`, walked as the exporter walks a mod for its print.
pub fn folder_diff(dir: &Path, want: &[(String, u64)]) -> Result<Diff, String> {
    let files = tree_files(dir, true)?;
    Ok(compare(want, files.iter().map(|(rel, _, size)| (rel.as_str(), *size))))
}

/// The prints of the recipe at `path` named by `entries` (line, entry): line → its lines. An
/// entry the zip lacks is left out.
pub fn read_prints(path: &Path, entries: &[(usize, String)]) -> Result<HashMap<usize, Print>, String> {
    let mut out = HashMap::with_capacity(entries.len());
    if entries.is_empty() {
        return Ok(out);
    }
    let f = std::fs::File::open(path).map_err(|e| format!("Файл рецепта не открылся: {} — {e}", path.display()))?;
    let mut z: read::Zip = zip::ZipArchive::new(std::io::BufReader::with_capacity(1 << 16, f))
        .map_err(|_| read::NOT_RECIPE.to_string())?;
    let mut total = 0u64;
    for (line, entry) in entries {
        let Some(at) = z.index_for_name(entry) else { continue };
        let data = read::read_capped(&mut z, at, read::MAX_PRINT, &format!("отпечаток «{entry}»"))?;
        total += data.len() as u64;
        if total > read::MAX_PRINTS {
            return Err(read::damaged("отпечатки модов слишком большие"));
        }
        out.insert(*line, parse_print(&data));
    }
    Ok(out)
}

/// Whether the install chose a FOMOD's options as the author did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Same,
    Other,
    Unknown,
}

/// The author's choices (`recipe`) against the folder's record, else what the install did. Step,
/// group and option names match in any case, as the install's replay takes them. When the install
/// found an option by its position (`FomodHow::Index`: a collection's option renamed since), the
/// record holds the archive's name for it: a group whose names differ still counts as the author's
/// when the author's options there all carry a position and their number is the record's.
pub(crate) fn fomod_choice(recipe: Option<&FomodIn>, record: Option<&FomodRecord>, how: Option<FomodHow>) -> Choice {
    if let (Some(a), Some(b)) = (recipe, record) {
        fn set(o: &[String]) -> HashSet<String> {
            o.iter().map(|n| fold_case(n).into_owned()).collect()
        }
        let by_index = how == Some(FomodHow::Index);
        let positions = |i: usize, n: usize| {
            a.option_idx
                .as_ref()
                .and_then(|idx| idx.get(i))
                .is_some_and(|p| p.len() >= n && p[..n].iter().all(|&k| k >= 0))
        };
        let same = a.steps.len() == b.steps.len()
            && a.steps.iter().zip(&b.steps).enumerate().all(|(i, (x, y))| {
                eq_fold(&x.step, &y.step)
                    && eq_fold(&x.group, &y.group)
                    && (set(&x.options) == set(&y.options)
                        || (by_index && x.options.len() == y.options.len() && positions(i, x.options.len())))
            });
        return if same { Choice::Same } else { Choice::Other };
    }
    match how {
        Some(FomodHow::Recipe | FomodHow::Index) => Choice::Same,
        Some(FomodHow::Misfit) => Choice::Other,
        _ => Choice::Unknown,
    }
}

/// What to do about a generator's output.
pub fn generator_note(tool: &str, regen: Option<RegenTool>, active: bool) -> String {
    match regen {
        Some(RegenTool::Pandora | RegenTool::Bodyslide) if active => {
            "Соберите заново: «Пересобрать» в «Автоперегенерации».".into()
        }
        Some(RegenTool::Pandora | RegenTool::Bodyslide) => {
            "Соберите заново: «Пересобрать» в «Автоперегенерации» — когда профиль активен.".into()
        }
        // A long run started by the user from «Автоперегенерация» («Открыть с настройками»), as the plan says.
        Some(RegenTool::Synthesis) => format!(
            "Откройте {} кнопкой «Открыть с настройками» в «Автоперегенерации», когда всё остальное встанет.",
            tool_label(tool)
        ),
        Some(_) => format!(
            "Долгая сборка: откройте {} кнопкой «Открыть с настройками» в «Автоперегенерации», когда всё остальное встанет.",
            tool_label(tool)
        ),
        None => match tool_label(tool) {
            "генератор" => "Соберите этот вывод заново тем же генератором, что у автора.".into(),
            label => format!("Запустите {label} сами, когда всё остальное встанет."),
        },
    }
}

/// The generators of the recipe's «generate» lines, each tool once, in the recipe's order.
pub fn generators(file: &RecipeFile, active: bool) -> Vec<RecipeVerifyGenerator> {
    let mut out: Vec<RecipeVerifyGenerator> = Vec::new();
    for l in file.lines.iter().filter(|l| !l.separator) {
        let Source::Generated { tool } = &l.source else { continue };
        let tool = if tool.trim().is_empty() { "other" } else { tool.as_str() };
        match out.iter_mut().find(|g| g.tool == tool) {
            Some(g) => g.mods.push(l.name.clone()),
            None => {
                let regen = RegenTool::ALL.into_iter().find(|t| eq_fold(t.id(), tool));
                out.push(RecipeVerifyGenerator {
                    tool: tool.to_string(),
                    label: tool_label(tool).to_string(),
                    mods: vec![l.name.clone()],
                    regen_tool: regen,
                    note: generator_note(tool, regen, active),
                });
            }
        }
    }
    out
}

/// The first differing mod in a few words: «не хватает 3 файлов, 1 файл другого размера».
fn differs_words(r: &RecipeVerifyRow) -> String {
    let mut parts = Vec::new();
    if r.missing > 0 {
        parts.push(format!("не хватает {}", ru::count(r.missing, FILES_GEN)));
    }
    if r.sized > 0 {
        parts.push(format!("{} другого размера", ru::count(r.sized, FILES)));
    }
    if r.extra > 0 {
        parts.push(ru::count(r.extra, EXTRA));
    }
    if parts.is_empty() {
        return "папка не прочитана".into();
    }
    parts.join(", ")
}

/// The warnings of a result.
fn warnings(rows: &[RecipeVerifyRow], unfinished: bool, changed: bool) -> Vec<String> {
    let mut out = Vec::new();
    let differs: Vec<&RecipeVerifyRow> = rows.iter().filter(|r| r.state == State::Differs).collect();
    if let Some(first) = differs.first() {
        let fomod = if first.notes.iter().any(|n| n == NOTE_FOMOD_OTHER) {
            " (FOMOD: выбран другой вариант)"
        } else {
            ""
        };
        out.push(format!(
            "Отличаются: {} — у «{}» {}{fomod}.",
            ru::count(differs.len(), MODS),
            first.name,
            differs_words(first)
        ));
    }
    let absent = rows.iter().filter(|r| r.state == State::Absent).count();
    if absent > 0 {
        out.push(format!("Ещё не в профиле: {} — сверка их пропустила.", ru::count(absent, MODS)));
    }
    if !rows.iter().any(|r| matches!(r.state, State::Same | State::Differs)) {
        out.push(WARN_NOTHING.into());
    }
    if unfinished {
        out.push(WARN_UNFINISHED.into());
    }
    if changed {
        out.push(WARN_CHANGED.into());
    }
    out
}

fn counts(rows: &[RecipeVerifyRow]) -> Vec<RecipeVerifyCount> {
    [State::Same, State::Differs, State::NoPrint, State::Absent]
        .into_iter()
        .filter_map(|state| {
            let mods = rows.iter().filter(|r| r.state == state).count();
            (mods > 0).then_some(RecipeVerifyCount { state, mods })
        })
        .collect()
}

fn nanos(t: Option<SystemTime>) -> Option<u64> {
    t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
}

/// The recipe file is not the one the install read (size or time).
fn changed_since(path: &Path, j: &Journal) -> bool {
    match std::fs::metadata(path) {
        Ok(m) => m.len() != j.recipe_len || (j.recipe_modified.is_some() && nanos(m.modified().ok()) != j.recipe_modified),
        Err(_) => true,
    }
}

// ------------------------------------------------------------------------------ the core

/// What a line is laid against: the print of a line, a bundled mod's files.
enum Want {
    Print(usize),
    Bundle(Print),
}

impl Core {
    /// `verifyRecipeInstall` (see the module docs); reads only.
    pub fn verify_recipe_install(&self, path: &str) -> AppResult<RecipeVerify> {
        self.wait_ready();
        let t = Instant::now();
        let file_path = check_path(path)?;
        let given = path.trim();
        let (j, live) = self
            .last_recipe_install(given)?
            .ok_or_else(|| AppError::new(NOT_INSTALLED))?;
        if live {
            return Err(AppError::new(STILL_RUNNING));
        }
        if j.state == RunState::Undone {
            return Err(AppError::new(NOT_INSTALLED));
        }
        if !j.profile_made {
            return Err(AppError::new(NO_PROFILE_YET));
        }
        let (inst, session_profile) = self.with_session(|s| Ok((s.instance.clone(), s.profile.name.clone())))?;
        let profile_dir = inst.profile_dir(&j.profile);
        if !profile_dir.is_dir() {
            return Err(AppError::new(format!(
                "Профиля «{}» этой установки больше нет: сверять нечего.",
                j.profile
            )));
        }
        let listed: HashSet<String> = match std::fs::read(profile_dir.join("modlist.txt")) {
            Ok(d) => doryx_core::modlist::parse_modlist(&d)
                .into_iter()
                .map(|l| fold_case(&l.name).into_owned())
                .collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashSet::new(),
            Err(e) => {
                return Err(AppError::new(format!(
                    "Список модов профиля «{}» не прочитан: {e}",
                    j.profile
                )));
            }
        };
        let task = self
            .events
            .task_with_outcome(TASK_VERIFY, "Сверка с автором", TaskOutcome::Failed);
        task.progress(Some(0.0), Some("Чтение рецепта".into()));
        let (_, _, file) = self.recipe_file(&file_path, &|f, d| task.progress(Some(f * 0.5), Some(d)))?;
        let changed = changed_since(&file_path, &j);
        let mods = &inst.paths.mods;
        let records = fomod_choices::load(&instance_data_dir(&inst));

        // Each line: its folder (the plan's, else the recipe's name) and what it is laid against.
        let mut rows: Vec<RecipeVerifyRow> = Vec::new();
        let mut jobs: Vec<(usize, PathBuf, Want)> = Vec::new();
        let mut prints: Vec<(usize, String)> = Vec::new();
        let mut by_line: Vec<usize> = Vec::new();
        for (i, line) in file.lines.iter().enumerate() {
            if line.separator {
                continue;
            }
            let row_j = j
                .rows
                .get(i)
                .filter(|r| eq_fold(&r.name, &line.name))
                .or_else(|| j.rows.iter().find(|r| eq_fold(&r.name, &line.name)));
            let step = j
                .steps
                .iter()
                .find(|s| s.kind != StepKind::Overwrite && eq_fold(&s.name, &line.name));
            let folder = row_j
                .map(|r| r.folder.as_str())
                .into_iter()
                .chain([line.name.as_str()])
                .find(|f| listed.contains(fold_case(f).as_ref()) && mods.join(f).is_dir())
                .map(str::to_string);
            let mut row = RecipeVerifyRow {
                name: line.name.clone(),
                folder: folder.clone(),
                state: State::NoPrint,
                missing: 0,
                sized: 0,
                extra: 0,
                examples: Vec::new(),
                fomod: false,
                notes: Vec::new(),
            };
            let print = file
                .json
                .mods
                .get(i)
                .and_then(|m| m.print.clone())
                .filter(|_| matches!(line.source, Source::Nexus { .. } | Source::Manual { .. } | Source::Unknown(_) | Source::Broken | Source::None));
            let note = |row: &mut RecipeVerifyRow, s: State, n: &str| {
                row.state = s;
                row.notes.push(n.to_string());
            };
            match (&line.source, &folder) {
                (Source::Generated { .. }, Some(_)) => note(&mut row, State::NoPrint, NOTE_GENERATED_HERE),
                (Source::Generated { .. }, None) => note(&mut row, State::NoPrint, NOTE_GENERATED),
                (Source::Dxmod { .. }, _) => note(&mut row, State::NoPrint, NOTE_DXMOD),
                (Source::Game { .. }, Some(_)) => note(&mut row, State::NoPrint, NOTE_GAME),
                (Source::Game { .. }, None) => note(&mut row, State::Absent, NOTE_GAME_ABSENT),
                (Source::Base, None) => note(&mut row, State::Absent, NOTE_BASE_ABSENT),
                (_, None) => {
                    row.state = State::Absent;
                    match step.map(|s| s.state) {
                        Some(StepState::Failed) => row.notes.push(NOTE_FAILED.into()),
                        Some(StepState::Pending | StepState::Working) => row.notes.push(NOTE_NOT_REACHED.into()),
                        _ => {}
                    }
                }
                (Source::Bundle { files, .. }, Some(f)) => {
                    if files.is_empty() {
                        note(&mut row, State::NoPrint, NOTE_NO_FILES);
                    } else {
                        let want = files.iter().map(|b| (b.rel.clone(), b.size)).collect();
                        jobs.push((rows.len(), mods.join(f), Want::Bundle(want)));
                        row.notes.push(NOTE_BUNDLE.into());
                    }
                }
                (Source::Base, Some(_)) => note(&mut row, State::NoPrint, NOTE_BASE),
                (_, Some(f)) => match print {
                    Some(p) => {
                        prints.push((i, p));
                        jobs.push((rows.len(), mods.join(f), Want::Print(i)));
                    }
                    None => note(&mut row, State::NoPrint, NOTE_NO_PRINT),
                },
            }
            if let Some(f) = &folder {
                let record = records.get(f);
                let how = step.and_then(|s| s.fomod);
                row.fomod = line.fomod.is_some() || record.is_some() || how.is_some();
            }
            by_line.push(i);
            rows.push(row);
        }

        // The prints, then the folders in parallel.
        task.progress(Some(0.5), Some("Отпечатки модов".into()));
        let mut prints = read_prints(&file_path, &prints).map_err(AppError::new)?;
        let jobs: Vec<(usize, PathBuf, Option<Print>)> = jobs
            .into_iter()
            .map(|(r, dir, want)| match want {
                Want::Print(i) => (r, dir, prints.remove(&i)),
                Want::Bundle(v) => (r, dir, Some(v)),
            })
            .collect();
        let total = jobs.len();
        let done = AtomicUsize::new(0);
        task.progress(Some(0.55), Some(format!("Моды: 0 из {total}")));
        let results: Vec<(usize, Option<Result<Diff, String>>)> = jobs
            .par_iter()
            .map(|(r, dir, want)| {
                let out = want.as_ref().map(|w| folder_diff(dir, w));
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                if n.is_multiple_of(32) || n == total {
                    task.progress(
                        Some(0.55 + 0.45 * n as f64 / total.max(1) as f64),
                        Some(format!("Моды: {n} из {total}")),
                    );
                }
                (*r, out)
            })
            .collect();

        let mut files = RecipeVerifyFiles::default();
        for (r, out) in results {
            let row = &mut rows[r];
            let line = &file.lines[by_line[r]];
            match out {
                None => {
                    row.state = State::NoPrint;
                    row.notes.push(NOTE_NO_PRINT.into());
                }
                Some(Err(e)) => {
                    row.state = State::Differs;
                    row.notes.push(e);
                }
                Some(Ok(d)) => {
                    files.checked += d.checked;
                    files.missing += d.missing;
                    files.sized += d.sized;
                    files.extra += d.extra;
                    row.missing = d.missing;
                    row.sized = d.sized;
                    row.extra = d.extra;
                    row.state = if d.same() { State::Same } else { State::Differs };
                    if !d.same() {
                        if row.fomod {
                            let folder = row.folder.as_deref().unwrap_or_default();
                            let step = j
                                .steps
                                .iter()
                                .find(|s| s.kind != StepKind::Overwrite && eq_fold(&s.name, &line.name));
                            match fomod_choice(line.fomod.as_ref(), records.get(folder), step.and_then(|s| s.fomod)) {
                                Choice::Other => row.notes.push(NOTE_FOMOD_OTHER.into()),
                                Choice::Unknown => row.notes.push(NOTE_FOMOD_UNKNOWN.into()),
                                Choice::Same => {}
                            }
                        }
                        if d.extra_by_game {
                            row.notes.push(NOTE_BY_GAME.into());
                        }
                        if d.sized_by_game {
                            row.notes.push(NOTE_BY_GAME_SIZED.into());
                        }
                    }
                    row.examples = d.examples;
                }
            }
        }

        let active = eq_fold(&session_profile, &j.profile);
        let unfinished = !matches!(j.state, RunState::Done);
        let out = RecipeVerify {
            path: given.to_string(),
            profile: j.profile.clone(),
            active,
            counts: counts(&rows),
            files,
            generators: generators(&file, active),
            warnings: warnings(&rows, unfinished, changed),
            rows,
            ms: t.elapsed().as_millis() as u64,
        };
        task.set_outcome(Some(TaskOutcome::Done));
        let n = |s: State| out.rows.iter().filter(|r| r.state == s).count();
        self.log(&format!(
            "recipes: verified the install of «{}» in «{}»: {} same, {} differ, {} without a print, {} absent; {} files checked; {} ms",
            j.recipe,
            j.profile,
            n(State::Same),
            n(State::Differs),
            n(State::NoPrint),
            n(State::Absent),
            out.files.checked,
            out.ms
        ));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipes::fomod_choices::FomodStepChoice;
    use crate::recipes::read::FomodStepIn;

    fn want(v: &[(&str, u64)]) -> Vec<(String, u64)> {
        v.iter().map(|(p, s)| (p.to_string(), *s)).collect()
    }

    #[test]
    fn prints_folders_and_dxmod_own_files() {
        assert_eq!(
            parse_print(b"a.esp\t10\ntextures/b.dds\t5\nbroken\nx\tnope\nmeshes\\c.nif\t7\r\n"),
            want(&[("a.esp", 10), ("textures/b.dds", 5), ("meshes/c.nif", 7)])
        );
        for own in [".dxmod-names-new/x.json", "SKSE/Plugins/.DXMOD-names-old/a.json", "Root/enb.ini.dxmod-copy12-3", "x.ini.dxmod-write7-0"] {
            assert!(dxmod_own(own), "{own}");
        }
        for not in ["a.esp", "notes.dxmod-copy.txt", "dxmod-x/a.esp", "x.ini.dxmod-copy12", "textures/.dxmodx/a.dds", "Текстуры/а.dds", "ab╛cd/x", "."] {
            assert!(!dxmod_own(not), "{not}");
        }
        assert!(game_written("mcm/settings/skyui.ini") && game_written("skse/plugins/storageutildata/a.json") && game_written("skse/plugins/x.log"));
        assert!(!game_written("mcm/config/skyui/settings.ini") && !game_written("skse/plugins/x.ini"));

        let print = want(&[("A.esp", 10), ("textures/b.dds", 5), ("textures/c.dds", 3), ("meshes/d.nif", 4)]);
        let same = compare(&print, [("a.ESP", 10), ("Textures/B.dds", 5), ("textures/c.dds", 3), ("meshes/d.nif", 4), ("x.dds.dxmod-copy1-2", 9)]);
        assert!(same.same() && same.checked == 4 && same.examples.is_empty(), "{same:?}");
        let d = compare(&print, [("A.esp", 11), ("textures/c.dds", 3), ("MCM/Settings/x.ini", 1), ("meshes/d.nif", 4)]);
        assert_eq!((d.missing, d.sized, d.extra, d.checked), (1, 1, 1, 4));
        assert_eq!(d.examples, ["нет: textures\\b.dds", "размер: A.esp", "лишний: MCM\\Settings\\x.ini"]);
        assert!(d.extra_by_game && !d.sized_by_game && !d.same());
        let many = compare(&want(&[("a", 1), ("b", 1), ("c", 1), ("d", 1)]), [("x", 1), ("y", 1), ("z", 1)]);
        assert_eq!((many.missing, many.extra), (4, 3));
        assert_eq!(many.examples, ["нет: a", "нет: b", "нет: c", "нет: d", "лишний: x"]);
        assert!(!many.extra_by_game);
        let sized_only = compare(&want(&[("MCM/Settings/a.ini", 5)]), [("mcm/settings/A.ini", 6)]);
        assert!(sized_only.sized_by_game && !sized_only.extra_by_game);
    }

    #[test]
    fn fomod_choices_generators_and_warnings() {
        let rec = |o: &[&str]| FomodIn {
            from: String::new(),
            archive: String::new(),
            steps: vec![FomodStepIn { step: "Тело".into(), group: "Body".into(), options: o.iter().map(|s| s.to_string()).collect() }],
            option_idx: None,
        };
        let mine = |o: &[&str]| FomodRecord {
            archive: "a.zip".into(),
            at: String::new(),
            steps: vec![FomodStepChoice { step: "Тело".into(), group: "Body".into(), options: o.iter().map(|s| s.to_string()).collect() }],
        };
        assert_eq!(fomod_choice(Some(&rec(&["UNP", "X"])), Some(&mine(&["X", "UNP"])), Some(FomodHow::Misfit)), Choice::Same);
        assert_eq!(fomod_choice(Some(&rec(&["UNP"])), Some(&mine(&["CBBE"])), Some(FomodHow::Recipe)), Choice::Other);
        assert_eq!(fomod_choice(Some(&rec(&["UNP"])), None, Some(FomodHow::Recipe)), Choice::Same);
        assert_eq!(fomod_choice(Some(&rec(&["UNP"])), None, Some(FomodHow::Misfit)), Choice::Other);
        assert_eq!(fomod_choice(None, Some(&mine(&["UNP"])), Some(FomodHow::Auto)), Choice::Unknown);
        assert_eq!(fomod_choice(Some(&rec(&["UNP"])), None, None), Choice::Unknown);
        // Step, group and option names in another case: the author's choice.
        let other_case = FomodRecord {
            archive: "a.zip".into(),
            at: String::new(),
            steps: vec![FomodStepChoice { step: "ТЕЛО".into(), group: "BODY".into(), options: vec!["unp".into(), "x".into()] }],
        };
        assert_eq!(fomod_choice(Some(&rec(&["UNP", "X"])), Some(&other_case), Some(FomodHow::Recipe)), Choice::Same);
        // A collection's option found by its position (renamed since): its record has the
        // archive's name, still the author's choice.
        let by_idx = |idx: Vec<i64>| FomodIn { option_idx: Some(vec![idx]), ..rec(&["UNP"]) };
        assert_eq!(fomod_choice(Some(&by_idx(vec![1])), Some(&mine(&["UNP Special"])), Some(FomodHow::Index)), Choice::Same);
        assert_eq!(fomod_choice(Some(&by_idx(vec![1])), Some(&mine(&["UNP Special"])), Some(FomodHow::Recipe)), Choice::Other);
        assert_eq!(fomod_choice(Some(&by_idx(vec![-1])), Some(&mine(&["UNP Special"])), Some(FomodHow::Index)), Choice::Other, "no position");
        assert_eq!(fomod_choice(Some(&by_idx(vec![1])), Some(&mine(&["A", "B"])), Some(FomodHow::Index)), Choice::Other, "another count");
        assert_eq!(fomod_choice(Some(&rec(&["UNP"])), Some(&mine(&["UNP Special"])), Some(FomodHow::Index)), Choice::Other, "no positions");

        assert_eq!(generator_note("bodyslide", Some(RegenTool::Bodyslide), true), "Соберите заново: «Пересобрать» в «Автоперегенерации».");
        assert_eq!(generator_note("pandora", Some(RegenTool::Pandora), false), "Соберите заново: «Пересобрать» в «Автоперегенерации» — когда профиль активен.");
        assert_eq!(generator_note("dyndolod", Some(RegenTool::Dyndolod), true), "Долгая сборка: откройте DynDOLOD кнопкой «Открыть с настройками» в «Автоперегенерации», когда всё остальное встанет.");
        assert_eq!(generator_note("nemesis", None, true), "Запустите Nemesis сами, когда всё остальное встанет.");
        assert_eq!(generator_note("other", None, true), "Соберите этот вывод заново тем же генератором, что у автора.");

        let row = |name: &str, state: State, m: usize, s: usize, e: usize, notes: &[&str]| RecipeVerifyRow {
            name: name.into(),
            folder: Some(name.into()),
            state,
            missing: m,
            sized: s,
            extra: e,
            examples: Vec::new(),
            fomod: false,
            notes: notes.iter().map(|n| n.to_string()).collect(),
        };
        let rows = [
            row("A", State::Same, 0, 0, 0, &[]),
            row("Ivy", State::Differs, 3, 1, 0, &[NOTE_FOMOD_OTHER]),
            row("B", State::Differs, 0, 0, 2, &[]),
            row("C", State::Absent, 0, 0, 0, &[]),
        ];
        assert_eq!(
            warnings(&rows, false, false),
            [
                "Отличаются: 2 мода — у «Ivy» не хватает 3 файлов, 1 файл другого размера (FOMOD: выбран другой вариант).",
                "Ещё не в профиле: 1 мод — сверка их пропустила.",
            ]
        );
        assert_eq!(differs_words(&rows[2]), "2 лишних файла");
        assert_eq!(
            warnings(&[row("G", State::NoPrint, 0, 0, 0, &[])], true, true),
            [WARN_NOTHING, WARN_UNFINISHED, WARN_CHANGED]
        );
        assert_eq!(
            counts(&rows),
            [
                RecipeVerifyCount { state: State::Same, mods: 1 },
                RecipeVerifyCount { state: State::Differs, mods: 2 },
                RecipeVerifyCount { state: State::Absent, mods: 1 },
            ]
        );
    }
}
